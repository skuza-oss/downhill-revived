//! NVIDIA DLSS Frame Generation, Windows DX12 (finding 294).
//! The game's simulation, frame clock and input count remain those of rendered pictures.
//! One active window, as for the native renderer and Reflex.
mod streamline;
use super::Inputs;
use crate::{device::Gpu, host::log};
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{AcqRel, Acquire, Release},
};
use streamline as sl;
use wgpu_hal::api::Dx12;
use windows::{
    core::Interface,
    Win32::Graphics::{Direct3D12::*, Dxgi::IDXGIFactory2},
};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static REFLEX: AtomicBool = AtomicBool::new(false);
static PROXY: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static FIFO: AtomicBool = AtomicBool::new(false);
static SKIP_VSYNC: AtomicBool = AtomicBool::new(false);
static FRESH: AtomicBool = AtomicBool::new(true);
static SIZE: AtomicU64 = AtomicU64::new(0);
static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
static PREPARED: AtomicBool = AtomicBool::new(false);

fn diagnostics() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("DHD_DLSS_GUIDE_STATS").as_deref() == Ok("1"))
}

/// Initialize first, before direct NGX and before presentation. The Streamline support
/// query uses this device's LUID, not the adapter the launcher guessed was in use.
pub(crate) fn init(gpu: &Gpu) {
    if !dhd_settings::experimental::DLSS_FG || std::env::var("DHD_DLSS_FG").as_deref() != Ok("1") {
        return;
    }
    if gpu.info.vendor != 0x10de
        || gpu.info.backend != wgpu::Backend::Dx12
        || std::env::var("DHD_RENDER").as_deref() != Ok("native")
        || std::env::var("DHD_LATENCY").as_deref() == Ok("0")
        || ["DHD_FRAME_CLOCK", "DHD_HEADLESS", "DHD_INTERP"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| v != "0"))
    {
        log("DLSS-G skipped: requires live native NVIDIA DX12 and Reflex");
        return;
    }
    // SAFETY: DX12 device and its wgpu owner live for the process.
    let Some(hal) = (unsafe { gpu.device.as_hal::<Dx12>() }) else {
        return;
    };
    match sl::init(hal.raw_device(), dhd_settings::legacy_rtx(&gpu.info.name)) {
        Ok(()) => {
            ACTIVE.store(true, Release);
            log("DLSS-G: Streamline 2.14.16 accepted the game adapter");
        }
        Err(e) => log(&format!("DLSS-G unavailable: {e}")),
    }
}

pub(crate) fn active() -> bool {
    ACTIVE.load(Acquire)
}
pub(crate) fn enabled() -> bool {
    PROXY.load(Acquire) && REFLEX.load(Acquire)
}

pub(crate) fn running() -> bool {
    RUNNING.load(Acquire) && enabled()
}

fn fail() {
    FAILED.store(true, Release);
    PROXY.store(false, Release);
}

/// Stop generating before wgpu releases this window's swap chain. The device, NGX,
/// Streamline and Reflex live across surface replacement, just like the game GPU.
pub(crate) fn detach() {
    if !active() {
        return;
    }
    no_frame();
    PROXY.store(false, Release);
    SIZE.store(0, Release);
    LAST_FRAME.store(0, Release);
}

/// Called after the render queue is drained and before direct NGX shutdown.
/// The swap chain retains its FG resources across menus until this call.
pub(crate) fn free_resources() {
    if active() {
        no_frame();
        sl::free_resources();
    }
}

/// Host end only, after workers, the presenter and all direct NGX work have stopped.
/// Leave the interposer module mapped for any remaining DXGI COM references.
pub(crate) fn shutdown() {
    if !ACTIVE.swap(false, AcqRel) {
        return;
    }
    no_frame();
    PROXY.store(false, Release);
    if REFLEX.swap(false, AcqRel) {
        sl::reflex_mode(0);
    }
    sl::shutdown();
}

pub(crate) fn start_reflex(boost: bool) {
    if sl::reflex_mode(if boost { 2 } else { 1 }) {
        REFLEX.store(true, Release);
        log("DLSS-G: Reflex markers and sleep use Streamline");
    } else {
        log("DLSS-G disabled: Reflex setup failed");
    }
}

fn pacing(result: bool) -> bool {
    if !result && REFLEX.swap(false, AcqRel) {
        log("DLSS-G disabled: Streamline pacing failed, continuing with NVAPI");
    }
    result
}

pub(crate) fn reflex_sleep(id: u64) -> bool {
    REFLEX.load(Acquire) && pacing(sl::reflex_sleep(id))
}
pub(crate) fn marker(kind: u32, id: u64) -> bool {
    REFLEX.load(Acquire) && pacing(sl::marker(kind, id))
}

pub(crate) fn attach(gpu: &Gpu, surface: &wgpu::Surface<'_>, mode: wgpu::PresentMode) {
    if !REFLEX.load(Acquire) || FAILED.load(Acquire) || !super::hud_wanted() {
        return;
    }
    FIFO.store(mode == wgpu::PresentMode::Fifo, Release);
    SKIP_VSYNC.store(false, Release);
    // SAFETY: the instance owns this factory and the surface keeps its own reference to
    // the proxy. No queue or D3D12 device wrapping. Only the game's HWND chain goes through SL.
    let installed = unsafe {
        gpu.instance.as_hal::<Dx12>().and_then(|instance| {
            let factory = instance.raw_factory4().cast::<IDXGIFactory2>().ok()?;
            let proxy = sl::upgrade_factory(&factory)?;
            Some(surface.as_hal::<Dx12>()?.set_presentation_factory(proxy))
        })
    }
    .unwrap_or(false);
    PROXY.store(installed, Release);
    if !installed {
        fail();
        log("DLSS-G unavailable: using the original DXGI swap chain");
    }
}

pub(crate) fn configured(surface: &wgpu::Surface<'_>, w: u32, h: u32) {
    if !PROXY.load(Acquire) {
        return;
    }
    // A failed proxy creation automatically retried the system DXGI factory in wgpu-hal.
    if !unsafe { surface.as_hal::<Dx12>() }.is_some_and(|s| s.has_presentation_factory()) {
        fail();
        log("DLSS-G disabled: the swap chain used DXGI fallback");
        return;
    }
    SIZE.store((u64::from(w) << 32) | u64::from(h), Release);
    FRESH.store(true, Release);
}

pub(crate) fn no_frame() {
    PREPARED.store(false, Release);
    FRESH.store(true, Release);
    if RUNNING.swap(false, AcqRel) && !sl::set_generation(false) {
        log("DLSS-G: failed to suspend interpolation");
        fail();
    }
}

pub(crate) fn before_present(surface: &wgpu::Surface<'_>) {
    if RUNNING.load(Acquire) && (!enabled() || !PREPARED.swap(false, AcqRel)) {
        no_frame();
    }
    if running() && SKIP_VSYNC.load(Acquire) {
        // SAFETY: this surface has a live DX12 chain and retains the configured
        // interval. This override is consumed by just the following Present.
        if let Some(hal) = unsafe { surface.as_hal::<Dx12>() } {
            hal.skip_vsync_for_next_present();
        }
    }
}

fn vsync(supported: u32) {
    let skip = FIFO.load(Acquire) && supported == 0;
    if skip && !SKIP_VSYNC.swap(true, AcqRel) {
        log("DLSS-G: driver lacks V-Sync support during Frame Generation. Suspending V-Sync for generated frames only. Saved setting unchanged.");
    } else if !skip {
        SKIP_VSYNC.store(false, Release);
    }
}

pub(crate) fn presented() {
    if !RUNNING.load(Acquire) {
        return;
    }
    static CONFIRMED: AtomicBool = AtomicBool::new(false);
    static PREVIOUS: AtomicU32 = AtomicU32::new(0);
    let Some((status, presented, supported)) = sl::dlssg_state() else {
        log("DLSS-G disabled: could not query the frame counter");
        no_frame();
        fail();
        return;
    };
    vsync(supported);
    if diagnostics() {
        static SAMPLES: AtomicU32 = AtomicU32::new(0);
        let n = SAMPLES.fetch_add(1, AcqRel);
        if n < 4 || matches!(n, 15 | 31 | 63 | 127) {
            log(&format!("DLSS-G sample: frame={} status={status:#x} presented={presented} vsync={supported}",
                LAST_FRAME.load(Acquire)));
        }
    }
    if PREVIOUS.swap(status, AcqRel) != status && status != 0 {
        log(&format!(
            "DLSS-G: driver status {status:#x}, presented {presented} frames"
        ));
    }
    if presented > 1 && status == 0 && !CONFIRMED.swap(true, AcqRel) {
        log(&format!(
            "DLSS-G: Streamline reports {presented} frames presented for one render"
        ));
    }
}

// The guest supplies column-major matrices for column vectors. Streamline uses row-major
// matrices for row vectors, so grouping each consecutive column as a row transposes it.
type Matrix = [[f32; 4]; 4];
fn rows(m: [f32; 16]) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| m[i * 4 + j]))
}
fn inverse(m: Matrix) -> Option<Matrix> {
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            if j < 4 {
                f64::from(m[i][j])
            } else {
                f64::from(u8::from(j == i + 4))
            }
        })
    });
    for i in 0..4 {
        let p = (i..4).max_by(|&a0, &a1| a[a0][i].abs().total_cmp(&a[a1][i].abs()))?;
        a.swap(i, p);
        let pivot = a[i][i];
        if !pivot.is_finite() || pivot.abs() < 1e-12 {
            return None;
        }
        for x in &mut a[i] {
            *x /= pivot;
        }
        let row = a[i];
        for (j, r) in a.iter_mut().enumerate() {
            if i == j {
                continue;
            }
            let k = r[i];
            for (x, y) in r.iter_mut().zip(row) {
                *x -= y * k;
            }
        }
    }
    let result: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| a[i][4 + j] as f32));
    result
        .iter()
        .flatten()
        .all(|v| v.is_finite())
        .then_some(result)
}

fn constants(inputs: &Inputs<'_>, reset: bool) -> Option<sl::Constants> {
    let cam = inputs.camera;
    let w = inputs.motion.width() as f32;
    let h = inputs.motion.height() as f32;
    let mut c = sl::Constants::default();
    c.view_to_clip = rows(cam.view_to_clip);
    c.clip_to_view = inverse(c.view_to_clip)?;
    c.clip_to_prev_clip = rows(cam.clip_to_prev);
    c.prev_clip_to_clip = inverse(c.clip_to_prev_clip)?;
    c.jitter = inputs.jitter;
    c.mvec_scale = [1. / w, 1. / h];
    c.position = cam.position;
    c.up = cam.up;
    c.right = cam.right;
    c.forward = cam.forward;
    c.near = cam.near;
    c.far = cam.far;
    c.fov = cam.fov_y;
    c.aspect = (c.view_to_clip[1][1] / c.view_to_clip[0][0]).abs();
    c.depth_inverted = 1;
    c.reset = u8::from(reset || cam.reset);
    if !c.aspect.is_finite()
        || ![c.near, c.far, c.fov, c.aspect]
            .iter()
            .all(|&x| x > 0. && x.is_finite())
    {
        return None;
    }
    Some(c)
}

/// The HUD-less post-processed color uses the same viewport as the full picture.
/// If viewport geometry cannot be reproduced, suspend interpolation for this frame.
fn region(screen: [u32; 2], color: [u32; 2]) -> Option<Option<sl::Extent>> {
    let [w, h] = screen;
    let [cw, ch] = color;
    if cw == 0 || ch == 0 || cw > w || ch > h {
        return None;
    }
    Some((screen != color).then_some(sl::Extent {
        left: (w - cw) / 2,
        top: (h - ch) / 2,
        width: cw,
        height: ch,
    }))
}

fn tag(texture: &ID3D12Resource) -> sl::Tag<'_> {
    // SAFETY: the texture's HAL guard remains alive through the Streamline call.
    let desc = unsafe { texture.GetDesc() };
    sl::Tag {
        texture,
        state: (D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE
            | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)
            .0 as u32,
        extent: sl::Extent {
            width: desc.Width as u32,
            height: desc.Height,
            ..Default::default()
        },
    }
}

/// Keep driver commands on an isolated list, in order after all rendering and guide writes.
/// Streamline copies these inputs as part of that list (eOnlyValidNow).
pub(crate) fn prepare(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    inputs: &Inputs<'_>,
    scene: &wgpu::Texture,
    full: &wgpu::Texture,
    reset: bool,
) {
    if !enabled() {
        return;
    }
    let id = crate::reflex::render_id();
    let prev = LAST_FRAME.swap(id, AcqRel);
    let size = SIZE.load(Acquire);
    let Some(rect) = region(
        [(size >> 32) as u32, size as u32],
        [scene.width(), scene.height()],
    ) else {
        return no_frame();
    };
    if id == 0
        || prev == id
        || scene.size() != full.size()
        || inputs.depth.size() != inputs.motion.size()
    {
        return no_frame();
    }
    let reset = FRESH.swap(false, AcqRel) || reset || prev.wrapping_add(1) != id;
    let Some(camera) = constants(inputs, reset) else {
        return no_frame();
    };
    if diagnostics() {
        static SAMPLES: AtomicU32 = AtomicU32::new(0);
        let n = SAMPLES.fetch_add(1, AcqRel);
        if n < 4 || matches!(n, 15 | 31 | 63 | 127) {
            log(&format!(
                "DLSS-G guides: frame={id} previous={prev} serial={} reset={}",
                inputs.camera.serial, camera.reset
            ));
        }
    }
    if !sl::set_constants(id, &camera) {
        fail();
        return no_frame();
    }
    let tex = [inputs.depth, inputs.motion, scene];
    if tex
        .iter()
        .any(|t| !t.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING))
    {
        return no_frame();
    }
    encoder.transition_resources(
        std::iter::empty(),
        tex.into_iter().map(|texture| wgpu::TextureTransition {
            texture,
            state: wgpu::TextureUses::RESOURCE,
            selector: None,
        }),
    );
    let mut raw = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("DLSS-G resource tags"),
        });
    // SAFETY: the list remains open for tagging. No portable passes use this list, and
    // all three texture handles and their HAL guards outlive the immediate copy recording.
    let tagged = unsafe {
        raw.as_hal_mut::<Dx12, _, _>(|hal| {
            let list = hal?.raw_open_list()?;
            let depth = inputs.depth.as_hal::<Dx12>()?;
            let motion = inputs.motion.as_hal::<Dx12>()?;
            let color = scene.as_hal::<Dx12>()?;
            Some(sl::tag(
                id,
                list,
                tag(depth.raw_resource()),
                tag(motion.raw_resource()),
                tag(color.raw_resource()),
                rect,
            ))
        })
    }
    .unwrap_or(false);
    if !tagged {
        fail();
        return no_frame();
    }
    let before = std::mem::replace(
        encoder,
        gpu.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("presentation after DLSS-G"),
            }),
    );
    gpu.queue.submit([before.finish(), raw.finish()]);
    if !RUNNING.load(Acquire) {
        if !sl::set_generation(true) {
            log("DLSS-G disabled: driver rejected two-frame presentation");
            fail();
            return;
        }
        // GetState counts presents since the previous query, including suspended menus.
        // Start a fresh interval before interpreting the first post-enable count.
        if let Some((_, _, supported)) = sl::dlssg_state() {
            vsync(supported);
        }
        RUNNING.store(true, Release);
        static WARP_NOTE: AtomicBool = AtomicBool::new(false);
        if crate::reflex::hud_wanted() && !WARP_NOTE.swap(true, AcqRel) {
            log("DLSS-G: Frame Warp suspended during generation to keep camera and motion aligned");
        }
    }
    PREPARED.store(true, Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_inverse_and_invalid_frames() {
        let projection = rows([
            1.5, 0., 0., 0., 0., 2., 0., 0., 0., 0., -0.0001, 1., 0., 0., 1.0001, 0.,
        ]);
        let inv = inverse(projection).unwrap();
        for i in 0..4 {
            for j in 0..4 {
                let v: f32 = (0..4).map(|k| projection[i][k] * inv[k][j]).sum();
                assert!((v - f32::from(u8::from(i == j))).abs() < 1e-5);
            }
        }
        assert!(inverse([[0.; 4]; 4]).is_none());
        assert!(inverse([[f32::NAN; 4]; 4]).is_none());
    }
    #[test]
    fn viewport_tags() {
        assert!(region([1920, 1080], [1920, 1080]).unwrap().is_none());
        let e = region([1920, 1080], [1440, 1080]).unwrap().unwrap();
        assert_eq!((e.left, e.top, e.width, e.height), (240, 0, 1440, 1080));
        assert!(region([960, 540], [1024, 540]).is_none());
        assert!(region([960, 540], [0, 0]).is_none());
    }
}
