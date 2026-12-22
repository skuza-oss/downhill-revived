//! NVIDIA reconstruction on the native, pre-HUD scanout (finding 291).
//! Features share one driver core with Reflex but own their maps and histories.
pub(crate) mod camera;
mod composite;
pub(crate) mod fg;
pub(crate) mod guides;
mod nr;
mod sr;

use crate::{
    device::Gpu,
    host::log,
    native::hud::Hud,
    reflex::ngx::{self, succeeded, Core, Map},
};
use sr::Mode;
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Mutex, OnceLock,
    },
    time::Instant,
};
use wgpu::Texture;
use wgpu_hal::api::Dx12;
use windows::core::Interface;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static MODE: OnceLock<Mode> = OnceLock::new();
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

pub(crate) fn hud_wanted() -> bool {
    ACTIVE.load(Relaxed)
}

#[no_mangle]
pub extern "C" fn dhd_dlss_active() -> i32 {
    i32::from(hud_wanted())
}

/// The C scale chooser uses the same target as the reconstruction pass.
#[no_mangle]
pub extern "C" fn dhd_dlss_render_size(w: u32, h: u32, axis: u32) -> u32 {
    if !hud_wanted() || w == 0 || h == 0 || axis > 1 {
        return 0;
    }
    MODE.get()
        .map_or(0, |mode| mode.input([w, h])[axis as usize])
}

pub(crate) fn init(gpu: &Gpu) {
    let env = |key: &str| {
        std::env::var(key).ok().filter(|v| dhd_settings::experimental::allowed(key, v)).unwrap_or_default()
    };
    let want_nr = env("DHD_DLSS_NR") == "1";
    // Direct launches follow the launcher's dependency rule. NR and Frame
    // Generation need a reconstructed scene even without an upscale preset.
    let selected =
        Mode::parse(&env("DHD_DLSS")).or_else(|| (want_nr || fg::active()).then_some(Mode::Dlaa));
    let Some(mode) = selected else {
        return;
    };
    if gpu.info.vendor != 0x10de
        || gpu.info.backend != wgpu::Backend::Dx12
        || env("DHD_RENDER") != "native"
        || ["DHD_HEADLESS", "DHD_FRAME_CLOCK", "DHD_INTERP"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| v != "0"))
    {
        log("DLSS skipped: requires live native NVIDIA DX12");
        return;
    }
    // SAFETY: the process GPU outlives all features and their command lists.
    let Some(hal) = (unsafe { gpu.device.as_hal::<Dx12>() }) else {
        return;
    };
    let device = hal.raw_device().as_raw() as usize;
    drop(hal);
    match Session::new(device, mode, env("DHD_FRAME_WARP") == "1", want_nr) {
        Ok(session) => {
            *SESSION.lock().unwrap() = Some(session);
            let _ = MODE.set(mode);
            ACTIVE.store(true, Relaxed);
            log(&format!(
                "DLSS: {mode:?}, verified runtime and NGX capability"
            ));
        }
        Err(reason) => log(&format!("DLSS unavailable: {reason}")),
    }
}

pub(crate) struct Inputs<'a> {
    pub color: &'a Texture,
    pub depth: &'a Texture,
    pub motion: &'a Texture,
    pub jitter: [f32; 2],
    pub camera: camera::Camera,
}

pub(crate) fn raw(texture: &Texture) -> *mut c_void {
    // SAFETY: the owning textures live through submission. All inputs are
    // created on the same DX12 device checked at initialization.
    unsafe {
        texture
            .as_hal::<Dx12>()
            .expect("DLSS device")
            .raw_resource()
            .as_raw()
    }
}

struct Feature {
    id: i32,
    map: Map,
    handle: *mut c_void,
    previous: Option<Instant>,
}

impl Feature {
    fn new(core: &Core, id: i32) -> Option<Self> {
        Some(Self {
            id,
            map: core.parameters()?,
            handle: null_mut(),
            previous: None,
        })
    }

    fn release(&mut self, core: &Core) {
        if !self.handle.is_null() {
            // SAFETY: resize waits for all previous submissions.
            unsafe { (core.release)(self.handle) };
            self.handle = null_mut();
        }
        self.previous = None;
    }

    /// Permanently retire a failed feature. On device loss, keep outstanding
    /// driver references alive until process exit instead of freeing in-flight data.
    fn retire(&mut self, gpu: &Gpu, core: &Core) {
        if gpu.device.poll(wgpu::PollType::wait_indefinitely()).is_ok() {
            self.release(core);
            // SAFETY: the map is ours and cannot be used after this failure.
            unsafe { (core.destroy)(self.map.params) };
        }
    }

    fn run(
        &mut self,
        gpu: &Gpu,
        core: &Core,
        mode: Mode,
        input: &Inputs<'_>,
        output: &Texture,
        reset: bool,
    ) -> Result<(), String> {
        use wgpu::TextureUses as T;
        let render = [input.color.width(), input.color.height()];
        let target = [output.width(), output.height()];
        let mut before = gpu.device.create_command_encoder(&Default::default());
        let mut foreign = gpu.device.create_command_encoder(&Default::default());
        before.transition_resources(
            std::iter::empty(),
            [
                (input.color, T::RESOURCE),
                (input.depth, T::RESOURCE),
                (input.motion, T::RESOURCE),
                (output, T::STORAGE_WRITE_ONLY),
            ]
            .into_iter()
            .map(|(texture, state)| wgpu::TextureTransition {
                texture,
                state,
                selector: None,
            }),
        );
        let first = self.handle.is_null();
        let now = Instant::now();
        let ms = self
            .previous
            .map_or(1000. / 60., |t| now.duration_since(t).as_secs_f32() * 1000.);
        let reset = first || reset || ms > 250.;
        let map = self.map;
        if first {
            if self.id == nr::FEATURE {
                nr::create(map, target[0], target[1]);
            } else {
                mode.create(map, render, target);
            }
            // The model may upload weights on creation. Let the creation list
            // retire before evaluation, once per feature and resolution.
            let mut create = gpu.device.create_command_encoder(&Default::default());
            // SAFETY: a separate open DX12 list and a map this feature owns.
            let code = unsafe {
                create.as_hal_mut::<Dx12, _, _>(|hal| {
                    let list = hal?.raw_open_list()?.as_raw();
                    Some((core.create)(list, self.id, map.params, &mut self.handle))
                })
            }
            .ok_or("no DX12 creation list")?;
            if !succeeded(code) || self.handle.is_null() {
                return Err(format!("CreateFeature {code:#x}"));
            }
            gpu.queue.submit([create.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| e.to_string())?;
        }
        // SAFETY: isolated DX12 encoder, wgpu tracks the transitions on the
        // preceding one. NGX receives only resources retained by this frame.
        let recorded = unsafe {
            foreign.as_hal_mut::<Dx12, _, _>(|hal| {
                let list = hal?.raw_open_list()?.as_raw();
                if self.id == nr::FEATURE {
                    nr::evaluate(map, input, output, reset);
                } else {
                    sr::evaluate(map, input, output, reset, ms);
                }
                let code = (core.evaluate)(list, self.handle, map.params, std::ptr::null());
                Some(if succeeded(code) {
                    Ok(())
                } else {
                    Err(format!("EvaluateFeature {code:#x}"))
                })
            })
        };
        recorded.ok_or("no DX12 command list")??;
        gpu.queue.submit([before.finish(), foreign.finish()]);
        if first {
            log(&format!(
                "DLSS: NGX feature {} evaluated at {}x{} -> {}x{} ({mode:?})",
                self.id, render[0], render[1], target[0], target[1]
            ));
        }
        self.previous = Some(now);
        Ok(())
    }
}

struct Images {
    input: Texture,
    sr: Texture,
    nr: Option<Texture>,
    full: Texture,
}

impl Images {
    fn new(gpu: &Gpu, input: [u32; 2], target: [u32; 2], nr: bool) -> Self {
        use wgpu::TextureUsages as U;
        let make = |label: &'static str, [width, height]: [u32; 2], external: bool| {
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: U::TEXTURE_BINDING | U::STORAGE_BINDING | U::COPY_SRC | U::COPY_DST,
                view_formats: &[],
            });
            if external {
                // Mark the foreign UAV initialized before wgpu's first read.
                gpu.queue.write_texture(
                    tex.as_image_copy(),
                    &vec![0; (width * height * 4) as usize],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(height),
                    },
                    size,
                );
            }
            tex
        };
        Self {
            input: make("DLSS color", input, false),
            sr: make("DLSS scene", target, true),
            nr: nr.then(|| make("DLSS NR scene", target, true)),
            full: make("DLSS with HUD", target, false),
        }
    }
}

struct Session {
    core: &'static Core,
    mode: Mode,
    sr: Feature,
    nr: Option<Feature>,
    images: Option<Images>,
    serial: Option<u64>,
}

// One rendering thread uses the device, features and maps, serialized with initialization.
unsafe impl Send for Session {}

impl Session {
    fn new(device: usize, mode: Mode, warp: bool, want_nr: bool) -> Result<Self, String> {
        let core = ngx::shared(device, true, warp)?;
        if !core.sr {
            return Err("missing or unverified runtime, use Play in the launcher".into());
        }
        let caps = core
            .map(core.capabilities)
            .ok_or("no NGX capability parameters")?;
        let available = caps.get_i32(c"SuperSampling.Available");
        let error = caps.get_i32(c"SuperSampling.FeatureInitResult");
        let old_driver = caps
            .get_i32(c"SuperSampling.NeedsUpdatedDriver")
            .unwrap_or(0)
            != 0;
        let nr_ok = core.nr && nr::available(caps);
        // SAFETY: this capability map belongs to this call only.
        unsafe { (core.destroy)(caps.params) };
        if available != Some(1) || old_driver {
            return Err(format!("SuperSampling.Available {available:?}, FeatureInitResult {error:?}, needs driver update {old_driver}"));
        }
        let sr = Feature::new(core, 1).ok_or("cannot allocate DLSS parameters")?;
        let nr = nr_ok.then(|| Feature::new(core, nr::FEATURE)).flatten();
        if want_nr && nr.is_none() {
            log("DLSS NR unavailable: check the pinned runtime and driver support. Continuing with DLSS.");
        }
        Ok(Self {
            core,
            mode,
            sr,
            nr,
            images: None,
            serial: None,
        })
    }
}

/// Called after presentation has stopped and all submitted work is complete.
pub(crate) fn shutdown(gpu: &Gpu) {
    ACTIVE.store(false, Relaxed);
    if let Some(mut session) = SESSION.lock().unwrap().take() {
        if let Some(nr) = session.nr.as_mut() {
            nr.retire(gpu, session.core);
        }
        session.sr.retire(gpu, session.core);
    }
}

/// Flush normal wgpu work before a separate NGX command list consumes its results.
pub(crate) fn submit(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
    let next = gpu.device.create_command_encoder(&Default::default());
    crate::startup::submit(&gpu.queue, [std::mem::replace(encoder, next).finish()]);
}

pub(crate) struct Picture {
    pub scene: Texture,
    pub full: Texture,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn reconstruct(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    original: &Texture,
    scene: &Texture,
    hud: &Hud,
    target: [u32; 2],
    sharp: bool,
) -> Option<Picture> {
    if !hud_wanted()
        || scene.size() != original.size()
        || target
            .iter()
            .any(|&v| v == 0 || v > 8192 || v > gpu.device.limits().max_texture_dimension_2d)
    {
        return None;
    }
    let mut guard = SESSION.lock().unwrap();
    let Session {
        core,
        mode,
        sr,
        nr,
        images,
        serial,
    } = guard.as_mut()?;
    let size = mode.input(target);
    let guides = guides::prepare(gpu, encoder, scene, hud, size[0], size[1])?;
    if images
        .as_ref()
        .is_none_or(|i| [i.sr.width(), i.sr.height()] != target)
    {
        if images.is_some() {
            gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
            sr.release(core);
            if let Some(feature) = nr.as_mut() {
                feature.release(core);
            }
        }
        *images = Some(Images::new(gpu, size, target, nr.is_some()));
        *serial = None;
    }
    let images = images.as_ref()?;
    let color = if [scene.width(), scene.height()] == size {
        scene
    } else {
        composite::resample(gpu, encoder, scene, &images.input);
        &images.input
    };
    let input = Inputs {
        color,
        depth: &guides.depth,
        motion: &guides.motion,
        jitter: guides.jitter,
        camera: guides.camera,
    };
    let reset =
        guides.reset || serial.is_none_or(|last| last.wrapping_add(1) != guides.camera.serial);
    submit(gpu, encoder);
    if let Err(err) = sr.run(gpu, core, *mode, &input, &images.sr, reset) {
        ACTIVE.store(false, Relaxed);
        sr.retire(gpu, core);
        if let Some(feature) = nr.as_mut() {
            feature.retire(gpu, core);
        }
        *guard = None;
        log(&format!(
            "DLSS disabled: {err}. Using the ordinary picture."
        ));
        return None;
    }
    *serial = Some(guides.camera.serial);
    let mut enhanced = &images.sr;
    if let (Some(feature), Some(output)) = (nr.as_mut(), images.nr.as_ref()) {
        let nr_input = Inputs {
            color: enhanced,
            ..input
        };
        match feature.run(gpu, core, *mode, &nr_input, output, reset) {
            Ok(()) => enhanced = output,
            Err(err) => {
                log(&format!("DLSS NR disabled: {err}. Continuing with DLSS."));
                feature.retire(gpu, core);
                *nr = None;
            }
        }
    }
    composite::overlay(gpu, encoder, original, scene, enhanced, &images.full, sharp);
    if fg::enabled() {
        fg::prepare(gpu, encoder, &input, enhanced, &images.full, reset);
    }
    Some(Picture {
        scene: enhanced.clone(),
        full: images.full.clone(),
    })
}

/// Run by itself on an RTX adapter with the launcher's model in DHD_DATA_DIR.
/// One project and device, one NGX feature at a time. Uniform patches on each
/// side of the edge catch stale, cleared or unsubmitted output UAVs.
#[test]
#[ignore = "requires RTX DX12 and the verified DLSS runtime"]
fn gpu_all_presets_reconstruct_the_scene() {
    use wgpu::{TextureFormat as F, TextureUsages as U};
    let gpu = Gpu::create(&crate::device::DeviceOptions {
        dxc_path: std::env::var("DHDR_TEST_DXC").ok(),
        ..Default::default()
    })
    .unwrap();
    let device = unsafe { gpu.device.as_hal::<Dx12>() }
        .unwrap()
        .raw_device()
        .as_raw() as usize;
    let mut session = Session::new(device, Mode::Dlaa, false, false).unwrap();
    let output = [1920, 1080];
    let [ow, oh] = output;
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("DLSS test readback"),
        size: (ow * oh * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let layout = |width| wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(width * 4),
        rows_per_image: None,
    };
    for mode in [
        Mode::Quality,
        Mode::Balanced,
        Mode::Performance,
        Mode::Ultra,
        Mode::Dlaa,
    ] {
        let [w, h] = mode.input(output);
        let images = Images::new(&gpu, [w, h], output, false);
        let guide = |format, values: [u8; 4]| {
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("DLSS test guide"),
                size: images.input.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: U::TEXTURE_BINDING | U::COPY_DST,
                view_formats: &[],
            });
            gpu.queue.write_texture(
                tex.as_image_copy(),
                &values.repeat((w * h) as usize),
                layout(w),
                tex.size(),
            );
            tex
        };
        let depth = guide(F::R32Float, 0.5f32.to_ne_bytes());
        let motion = guide(F::Rg16Float, [0; 4]);
        let camera = camera::Camera {
            serial: 1,
            view_to_clip: [0.; 16],
            clip_to_prev: [0.; 16],
            position: [0.; 3],
            right: [1., 0., 0.],
            up: [0., 1., 0.],
            forward: [0., 0., 1.],
            near: 1.,
            far: 16384.,
            fov_y: 1.,
            jitter: [0.; 2],
            reset: true,
        };
        let input = Inputs {
            color: &images.input,
            depth: &depth,
            motion: &motion,
            jitter: [0.; 2],
            camera,
        };
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if i % w < w / 2 {
                    [32, 32, 32, 255]
                } else {
                    [224, 224, 224, 255]
                }
            })
            .collect();
        gpu.queue.write_texture(
            images.input.as_image_copy(),
            &pixels,
            layout(w),
            images.input.size(),
        );
        for reset in [true, false] {
            session
                .sr
                .run(&gpu, session.core, mode, &input, &images.sr, reset)
                .unwrap();
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            images.sr.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: layout(ow),
            },
            images.sr.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = readback.get_mapped_range(..);
        let sample = |x| data[((oh / 2 * ow + x) * 4) as usize];
        let (left, right) = (sample(ow / 4), sample(3 * ow / 4));
        eprintln!("{mode:?} {w}x{h} -> {ow}x{oh}, left {left}, right {right}");
        assert!(left < 80 && right > 170);
        drop(data);
        readback.unmap();
        session.sr.release(session.core);
    }
    session.sr.retire(&gpu, session.core);
    ngx::shutdown(&gpu);
}
