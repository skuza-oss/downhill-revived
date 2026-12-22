//! NGX ABI, parameter layout probe and feature 15 bindings adapted from
//! VODKA larp-gpu dlss.rs and framewarp.rs (GPL-3.0-or-later, finding 285).
use super::{c_void, log, GetProcAddress, Gpu, LoadLibraryExW, Mutex};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::PathBuf,
    ptr::null_mut,
};
use wgpu_hal::api::Dx12;
use windows::core::Interface;

pub(crate) fn succeeded(result: u32) -> bool {
    result & 0xFFF0_0000 != 0xBAD0_0000
}

// The core's exports (`nvsdk_ngx.h`; `__cdecl`, the Win64 convention).
type InitProjectId = unsafe extern "C" fn(
    project: *const u8,
    engine: i32,
    engine_version: *const u8,
    data_path: *const u16,
    device: *mut c_void,
    version: u32,
    info: *const CommonInfo,
) -> u32;
pub(crate) type GetParams = unsafe extern "C" fn(out: *mut *mut Params) -> u32;
pub(crate) type DestroyParams = unsafe extern "C" fn(params: *mut Params) -> u32;
pub(crate) type CreateFeature = unsafe extern "C" fn(
    list: *mut c_void,
    feature: i32,
    params: *mut Params,
    handle: *mut *mut c_void,
) -> u32;
pub(crate) type EvaluateFeature = unsafe extern "C" fn(
    list: *mut c_void,
    handle: *const c_void,
    params: *const Params,
    progress: *const c_void,
) -> u32;
pub(crate) type ReleaseFeature = unsafe extern "C" fn(handle: *mut c_void) -> u32;
type Shutdown = unsafe extern "C" fn() -> u32;
type LogCallback = unsafe extern "C" fn(message: *const u8, level: u32, feature: i32);

/// `NVSDK_NGX_FeatureCommonInfo`.
#[repr(C)]
struct CommonInfo {
    paths: *const *const u16,
    path_count: u32,
    internal: *mut c_void,
    log: Option<LogCallback>,
    log_level: u32,
    other_sinks_off: bool,
}

/// `NVSDK_NGX_Parameter`: a C++ object, its virtual function table first.
#[repr(C)]
pub(crate) struct Params {
    vtable: *const usize,
}

/// Where each `Set` and `Get` overload of `NVSDK_NGX_Parameter` is in its
/// table. Declared: `Set` for u64, f32, f64, u32, i32, D3D11, D3D12,
/// pointer, the same eight `Get`, then `Reset`. MSVC places the overloads
/// of one name in reverse order of declaration; which layout the core has
/// is found at start ([`probe`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    set_u32: usize,
    set_i32: usize,
    set_f32: usize,
    set_d3d12: usize,
    set_pointer: usize,
    get_u32: usize,
    get_f32: usize,
    name: &'static str,
}

const LAYOUTS: [Layout; 2] = [
    Layout {
        set_u32: 4,
        set_i32: 3,
        set_f32: 6,
        set_d3d12: 1,
        set_pointer: 0,
        get_u32: 12,
        get_f32: 14,
        name: "overloads in reverse order",
    },
    Layout {
        set_u32: 3,
        set_i32: 4,
        set_f32: 1,
        set_d3d12: 6,
        set_pointer: 7,
        get_u32: 11,
        get_f32: 9,
        name: "overloads in declared order",
    },
];

/// A parameter map of NGX's and the layout of its table.
#[derive(Clone, Copy)]
pub(crate) struct Map {
    pub(crate) params: *mut Params,
    pub(crate) layout: Layout,
}

impl Map {
    fn slot(&self, index: usize) -> usize {
        // SAFETY: a live map from the core; its table has 17 entries and
        // every index here is below that.
        unsafe { (*self.params).vtable.add(index).read() }
    }

    pub(crate) fn set_u32(&self, name: &std::ffi::CStr, value: u32) {
        // SAFETY: the table's entry for this overload ([`Layout`]).
        let f: unsafe extern "C" fn(*mut Params, *const u8, u32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_u32)) };
        // SAFETY: a live map and a terminated name.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_i32(&self, name: &std::ffi::CStr, value: i32) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, i32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_i32)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_f32(&self, name: &std::ffi::CStr, value: f32) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, f32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_f32)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_resource(&self, name: &std::ffi::CStr, value: *mut c_void) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, *mut c_void) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_d3d12)) };
        // SAFETY: as `set_u32`; NGX holds no reference to the resource.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_pointer(&self, name: &std::ffi::CStr, value: *const c_void) {
        // SAFETY: this is the void-pointer setter, with a live map and a terminated name.
        let f: unsafe extern "C" fn(*mut Params, *const u8, *const c_void) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_pointer)) };
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    /// A `Get` overload into eight bytes (wider than any of the kinds read).
    fn get(&self, index: usize, name: &std::ffi::CStr) -> Option<u64> {
        let mut out = 0u64;
        // SAFETY: the table's entry; every overload takes a pointer to at
        // most eight bytes.
        let f: unsafe extern "C" fn(*const Params, *const u8, *mut u64) -> u32 =
            unsafe { std::mem::transmute(self.slot(index)) };
        // SAFETY: a live map, a terminated name and eight writable bytes.
        let result = unsafe { f(self.params, name.as_ptr().cast(), &mut out) };
        succeeded(result).then_some(out)
    }

    pub(crate) fn get_i32(&self, name: &std::ffi::CStr) -> Option<i32> {
        // Get overloads follow the eight Set overloads in the same order.
        self.get(self.layout.set_i32 + 8, name).map(|v| v as i32)
    }

    pub(crate) fn get_u32(&self, name: &std::ffi::CStr) -> Option<u32> {
        self.get(self.layout.get_u32, name).map(|v| v as u32)
    }
}

fn probe(allocate: GetParams, destroy: DestroyParams) -> Option<Layout> {
    for layout in LAYOUTS {
        let mut params = std::ptr::null_mut();
        // SAFETY: the core's export; it writes the map's pointer.
        if !succeeded(unsafe { allocate(&mut params) }) || params.is_null() {
            return None;
        }
        let map = Map { params, layout };
        map.set_u32(c"dhd.probe.u32", 0x1234_5678);
        map.set_f32(c"dhd.probe.f32", 2.5);
        let whole = map.get_u32(c"dhd.probe.u32") == Some(0x1234_5678)
            && map.get(layout.get_f32, c"dhd.probe.f32").map(|v| v as u32)
                == Some(2.5f32.to_bits());
        // SAFETY: a map from `allocate`.
        unsafe { destroy(params) };
        if whole {
            return Some(layout);
        }
    }
    None
}

windows_link::link!("advapi32.dll" "system" fn RegGetValueW(key: isize, subkey:*const u16, name:*const u16, flags:u32, kind:*mut u32, data:*mut c_void, len:*mut u32)->i32);

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn core() -> Option<usize> {
    for (key, value) in [
        (
            r"SYSTEM\CurrentControlSet\Services\nvlddmkm\Parameters\NGXCore",
            "NGXPath",
        ),
        (
            r"SYSTEM\CurrentControlSet\Services\nvlddmkm\NGXCore",
            "NGXPath",
        ),
        (r"SOFTWARE\NVIDIA Corporation\Global\NGXCore", "FullPath"),
    ] {
        let mut buf = [0u16; 1024];
        let mut bytes = 2048;
        // SAFETY: HKLM, REG_SZ only. No DLL lookup in the working directory.
        if unsafe {
            RegGetValueW(
                -2147483646,
                wide(key).as_ptr(),
                wide(value).as_ptr(),
                2,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        } != 0
        {
            continue;
        }
        let path = PathBuf::from(String::from_utf16_lossy(
            &buf[..buf.iter().position(|&x| x == 0)?],
        ))
        .join("_nvngx.dll");
        if !path.is_absolute() {
            continue;
        }
        let module = unsafe { LoadLibraryExW(wide(path).as_ptr(), 0, 0x900) };
        if module != 0 {
            return Some(module);
        }
    }
    None
}

struct Engine {
    map: Map,
    create: CreateFeature,
    evaluate: EvaluateFeature,
    release: ReleaseFeature,
    handle: *mut c_void,
    images: Option<Images>,
    count: u32,
    failed: bool,
}
// The process device and NGX module live until exit. One render thread records
// against the parameter map and handle, serialized with initialization.
unsafe impl Send for Engine {}
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

pub fn init(device: usize) -> bool {
    match open(device) {
        Ok(engine) => {
            *ENGINE.lock().unwrap() = Some(engine);
            true
        }
        Err(e) => {
            log(&format!("Frame Warp unavailable: {e}"));
            false
        }
    }
}

unsafe extern "C" fn diagnostic(message: *const u8, _: u32, _: i32) {
    if !message.is_null() {
        let text = unsafe { std::ffi::CStr::from_ptr(message.cast()) };
        log(&format!("NGX: {}", text.to_string_lossy()));
    }
}

/// One NGX project per process device. Register the verified search paths together:
/// initialization of one feature must not hide the other's path from the driver.
pub(crate) struct Core {
    _files: Vec<std::fs::File>,
    shutdown: Shutdown,
    layout: Layout,
    allocate: GetParams,
    pub(crate) destroy: DestroyParams,
    pub(crate) create: CreateFeature,
    pub(crate) evaluate: EvaluateFeature,
    pub(crate) release: ReleaseFeature,
    pub(crate) capabilities: GetParams,
    pub(crate) sr: bool,
    pub(crate) nr: bool,
    warp: bool,
}

impl Core {
    pub(crate) fn map(&self, allocate: GetParams) -> Option<Map> {
        let mut params = null_mut();
        // SAFETY: both AllocateParameters and GetCapabilityParameters take this out pointer.
        let result = unsafe { allocate(&mut params) };
        (succeeded(result) && !params.is_null()).then_some(Map {
            params,
            layout: self.layout,
        })
    }

    pub(crate) fn parameters(&self) -> Option<Map> {
        self.map(self.allocate)
    }
}

static CORE: std::sync::OnceLock<Result<Core, String>> = std::sync::OnceLock::new();

pub(crate) fn shared(device: usize, sr: bool, warp: bool) -> Result<&'static Core, String> {
    CORE.get_or_init(|| load_core(device, sr, warp))
        .as_ref()
        .map_err(Clone::clone)
}

fn load_core(device: usize, sr: bool, warp: bool) -> Result<Core, String> {
    let data = std::env::var_os("DHD_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut files = Vec::new();
    let mut paths = Vec::new();
    let mut verify = |relative: PathBuf, hash: &str| -> bool {
        let Ok(dll) = std::path::absolute(data.join(relative)) else {
            return false;
        };
        // Retain read-only sharing locks through deferred feature creation.
        let Ok(mut file) = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&dll)
        else {
            return false;
        };
        let mut digest = Sha256::new();
        let mut chunk = [0u8; 32768];
        loop {
            match std::io::Read::read(&mut file, &mut chunk) {
                Ok(0) => break,
                Ok(n) => digest.update(&chunk[..n]),
                Err(_) => return false,
            }
        }
        if digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            != hash
        {
            return false;
        }
        let Some(dir) = dll.parent() else {
            return false;
        };
        if !paths.iter().any(|d| d == dir) {
            paths.push(dir.to_owned());
        }
        files.push(file);
        true
    };
    let warp = warp && verify(dhd_settings::WARP_DLL.into(), dhd_settings::WARP_SHA256);
    let dlss = PathBuf::from("dlss");
    let sr = sr && verify(dlss.join(dhd_settings::DLSS_DLL), dhd_settings::DLSS_SHA256);
    let nr = dhd_settings::experimental::DLSS_NR && sr
        && std::env::var("DHD_DLSS_NR").as_deref() == Ok("1")
        && verify(
            dlss.join(dhd_settings::DLSS_NR_DLL),
            dhd_settings::DLSS_NR_SHA256,
        );
    if paths.is_empty() {
        return Err("missing or unverified runtime, use Play in the launcher".into());
    }
    let module = core().ok_or("no NVIDIA NGX driver core")?;
    macro_rules! export {
        ($name:literal,$ty:ty) => {{
            let addr = unsafe {
                GetProcAddress(module, concat!("NVSDK_NGX_D3D12_", $name, "\0").as_ptr())
            };
            if addr.is_null() {
                return Err(format!("missing NGX {}", $name));
            }
            // SAFETY: checked NGX export and its Win64 signature.
            unsafe { std::mem::transmute::<*mut c_void, $ty>(addr) }
        }};
    }
    let init = export!("Init_ProjectID", InitProjectId);
    let allocate = export!("AllocateParameters", GetParams);
    let destroy = export!("DestroyParameters", DestroyParams);
    let capabilities = export!("GetCapabilityParameters", GetParams);
    let create = export!("CreateFeature", CreateFeature);
    let evaluate = export!("EvaluateFeature", EvaluateFeature);
    let release = export!("ReleaseFeature", ReleaseFeature);
    // This process owns one NGX project on one device. The device-specific
    // Shutdown1 faults inside the driver even after Init alone on 621.47.
    // The process-wide export releases the same project cleanly (finding 291).
    let shutdown = export!("Shutdown", Shutdown);
    // NGX retains search paths beyond init. One context per process device.
    let paths = Box::leak(
        paths
            .iter()
            .map(|path| Box::leak(wide(path).into_boxed_slice()).as_ptr())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let info = Box::leak(Box::new(CommonInfo {
        paths: paths.as_ptr(),
        path_count: paths.len() as u32,
        internal: null_mut(),
        log: std::env::var_os("DHD_NGX_LOG").map(|_| diagnostic as LogCallback),
        log_level: u32::from(std::env::var_os("DHD_NGX_LOG").is_some()),
        other_sinks_off: false,
    }));
    let result = unsafe {
        init(
            c"28f0658a-bbaa-4978-8d65-a959828834f1".as_ptr().cast(),
            0,
            c"1.0".as_ptr().cast(),
            paths[0],
            device as _,
            0x15,
            info,
        )
    };
    if !succeeded(result) {
        return Err(format!("NGX init {result:#x}"));
    }
    let Some(layout) = probe(allocate, destroy) else {
        // SAFETY: Init succeeded but no client can use this layout.
        unsafe { shutdown() };
        return Err("unknown NGX parameter layout".into());
    };
    Ok(Core {
        _files: files,
        shutdown,
        layout,
        allocate,
        destroy,
        capabilities,
        create,
        evaluate,
        release,
        sr,
        nr,
        warp,
    })
}

fn open(device: usize) -> Result<Engine, String> {
    let core = shared(device, false, true)?;
    if !core.warp {
        return Err("missing or unverified runtime, use Play in the launcher".into());
    }
    let map = core.parameters().ok_or("no NGX parameters")?;
    log(&format!(
        "Frame Warp: verified 310.7, NGX ready ({})",
        core.layout.name
    ));
    Ok(Engine {
        map,
        create: core.create,
        evaluate: core.evaluate,
        release: core.release,
        handle: null_mut(),
        images: None,
        count: 0,
        failed: false,
    })
}

/// The host has stopped its render thread. Release features before shutting
/// down NGX, while the original D3D device and the driver plugins are live.
pub(crate) fn shutdown(gpu: &Gpu) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static CLOSED: AtomicBool = AtomicBool::new(false);
    let Some(Ok(core)) = CORE.get() else { return };
    if CLOSED.swap(true, Ordering::AcqRel) {
        return;
    }
    if crate::dlss::fg::enabled() {
        crate::dlss::fg::no_frame();
    }
    if gpu.device.poll(wgpu::PollType::wait_indefinitely()).is_err() {
        log("NGX: device unavailable during shutdown");
        return;
    }
    if let Some(engine) = ENGINE.lock().unwrap().take() {
        // SAFETY: the queue is idle and this map and handle belong to Warp.
        unsafe {
            if !engine.handle.is_null() {
                (core.release)(engine.handle);
            }
            (core.destroy)(engine.map.params);
        }
    }
    crate::dlss::shutdown(gpu);
    // Streamline owns a separate FG handle in the same NGX process. Free it
    // while its backend is live, after the queue and direct features drain.
    crate::dlss::fg::free_resources();
    // SAFETY: exactly one shutdown for this successful Init_ProjectID.
    let result = unsafe { (core.shutdown)() };
    if !succeeded(result) {
        log(&format!("NGX shutdown failed: {result:#x}"));
    } else {
        log("NGX: shutdown complete");
    }
}

#[no_mangle]
pub extern "C" fn dhd_ngx_shutdown() {
    if let Some(gpu) = crate::device::gpu() {
        shutdown(gpu);
        crate::dlss::fg::shutdown();
    }
}

struct Images {
    depth: wgpu::Texture,
    output: wgpu::Texture,

    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    source: wgpu::Texture,
    scene: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Images {
    fn new(gpu: &Gpu, src: &wgpu::Texture, scene: &wgpu::Texture) -> Self {
        use wgpu::TextureUsages as U;
        let size = src.size();
        let make = |format, usage| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Reflex 2"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: usage | U::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        // Pure rotation has no parallax. A constant depth plane avoids touching
        // the GS depth buffer (including its gameplay-visible Z probe).
        let depth = make(wgpu::TextureFormat::R32Float, U::COPY_DST);
        let output = make(src.format(), U::STORAGE_BINDING | U::COPY_DST);
        let composite = make(src.format(), U::STORAGE_BINDING | U::COPY_SRC);
        let bytes = 0.5f32
            .to_ne_bytes()
            .repeat((size.width * size.height) as usize);
        // wgpu must know the foreign UAV has been initialized before its first read.
        for t in [&depth, &output] {
            gpu.queue.write_texture(
                t.as_image_copy(),
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size.width * 4),
                    rows_per_image: None,
                },
                size,
            );
        }
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Frame Warp HUD composite"),
                source: wgpu::ShaderSource::Wgsl(include_str!("composite.wgsl").into()),
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Frame Warp composite"),
                layout: None,
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        let view = composite.create_view(&Default::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Frame Warp"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &src.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &output.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(
                        &scene.create_view(&Default::default()),
                    ),
                },
            ],
        });
        Self {
            depth,
            output,
            pipeline,
            group,
            source: src.clone(),
            scene: scene.clone(),
            view,
        }
    }
}

pub fn record(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    src: &wgpu::Texture,
    scene: &wgpu::Texture,
    yaw: f32,
    focal: [f32; 2],
) -> Option<wgpu::TextureView> {
    let mut locked = ENGINE.lock().unwrap();
    let engine = locked.as_mut()?;
    if engine.failed {
        return None;
    }
    let size = src.size();
    if size.width > 8192
        || size.height > 8192
        || scene.size() != size
        || scene.format() != src.format()
    {
        return None;
    }
    if engine
        .images
        .as_ref()
        .is_none_or(|i| i.source != *src || i.scene != *scene)
    {
        if !engine.handle.is_null() {
            // Wait only on a new scanout allocation. Never release a feature in flight.
            gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
            unsafe { (engine.release)(engine.handle) };
            engine.handle = null_mut();
        }
        engine.images = Some(Images::new(gpu, src, scene));
    }
    let images = engine.images.as_ref()?;
    use wgpu::TextureUses as T;
    // wgpu 29 forbids mixing portable and raw recording on one encoder.
    // Submit the tracked transitions and the foreign list together, in order.
    let mut before = gpu.device.create_command_encoder(&Default::default());
    let mut raw = gpu.device.create_command_encoder(&Default::default());
    before.transition_resources(
        std::iter::empty(),
        [
            (scene, T::RESOURCE),
            (&images.depth, T::RESOURCE),
            (&images.output, T::STORAGE_WRITE_ONLY),
        ]
        .into_iter()
        .map(|(texture, state)| wgpu::TextureTransition {
            texture,
            state,
            selector: None,
        }),
    );
    let map = engine.map;
    let (w, h) = (size.width, size.height);
    let (s, c) = yaw.sin_cos();
    // Row-vector RH view, looking down -Z. Only relative rotation matters.
    let target = [c, 0., -s, 0., 0., 1., 0., 0., s, 0., c, 0., 0., 0., 0., 1.];
    let rendered = [
        1f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let projection = [
        focal[0], 0., 0., 0., 0., focal[1], 0., 0., 0., 0., -1.0001, -1., 0., 0., -0.10001, 0.,
    ];

    // SAFETY: strong texture handles and their HAL guards outlive recording.
    // NGX uses the open list between passes and leaves all three states intact.
    let result = unsafe {
        // NGX warps the scene alone; the HUD is never handed to it (composite.wgsl keeps it).
        let color = scene.as_hal::<Dx12>()?;
        let depth = images.depth.as_hal::<Dx12>()?;
        let output = images.output.as_hal::<Dx12>()?;
        raw.as_hal_mut::<Dx12, _, _>(|hal| {
            let list = hal?.raw_open_list()?.as_raw();
            if engine.handle.is_null() {
                map.set_u32(c"Latewarp.Output.Width", w);
                map.set_u32(c"Latewarp.Output.Height", h);
                let code = (engine.create)(list, 15, map.params, &mut engine.handle);
                if !succeeded(code) || engine.handle.is_null() {
                    return Some(Err(("CreateFeature", code)));
                }
            }
            map.set_resource(c"Latewarp.HudlessColor", color.raw_resource().as_raw());
            map.set_resource(c"Depth", depth.raw_resource().as_raw());
            map.set_resource(c"Output", output.raw_resource().as_raw());
            for key in [
                c"Latewarp.Backbuffer",
                c"Latewarp.UIColorAlpha",
                c"MotionVectors",
                c"Latewarp.NoWarpMask",
                c"Latewarp.MatrixBuffer",
            ] {
                map.set_resource(key, null_mut());
            }
            map.set_pointer(c"Latewarp.WorldToViewMatrix", target.as_ptr().cast());
            map.set_pointer(c"Latewarp.ViewToClipMatrix", projection.as_ptr().cast());
            map.set_pointer(
                c"Latewarp.PrevRenderedWorldToViewMatrix",
                rendered.as_ptr().cast(),
            );
            map.set_pointer(
                c"Latewarp.PrevRenderedViewToClipMatrix",
                projection.as_ptr().cast(),
            );
            macro_rules! rect {
                ($prefix:literal) => {{
                    macro_rules! key {
                        ($suffix:literal) => {
                            std::ffi::CStr::from_bytes_with_nul_unchecked(
                                concat!($prefix, ".Subrect.", $suffix, "\0").as_bytes(),
                            )
                        };
                    }
                    map.set_u32(key!("Base.X"), 0);
                    map.set_u32(key!("Base.Y"), 0);
                    map.set_u32(key!("Width"), w);
                    map.set_u32(key!("Height"), h);
                }};
            }
            rect!("Latewarp.HudlessColor");
            rect!("Latewarp.Output");
            rect!("Latewarp.Depth");
            map.set_i32(c"Latewarp.DepthInverted", 0);
            map.set_i32(c"Latewarp.IsRenderedFrame", 0);
            map.set_u32(c"Latewarp.EvalFlags", 0);
            map.set_u32(c"Latewarp.UsePremultiplyUIAlpha", 0);
            engine.count = engine.count.wrapping_add(1);
            map.set_u32(c"Latewarp.FrameID", engine.count);
            let code = (engine.evaluate)(list, engine.handle, map.params, std::ptr::null());
            Some(if succeeded(code) {
                Ok(())
            } else {
                Err(("EvaluateFeature", code))
            })
        })?
    };
    if let Err((step, code)) = result {
        log(&format!("Frame Warp disabled: {step} {code:#x}"));
        engine.failed = true;
        return None;
    }
    gpu.queue.submit([before.finish(), raw.finish()]);
    if engine.count == 1 {
        log(&format!("Frame Warp: NGX feature 15 evaluated at {w}x{h}"))
    }
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("Frame Warp HUD composite"),
        timestamp_writes: None,
    });
    pass.set_pipeline(&images.pipeline);
    pass.set_bind_group(0, &images.group, &[]);
    pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
    Some(images.view.clone())
}

#[test]
#[ignore = "requires RTX DX12 and the pinned runtime under DHD_DATA_DIR"]
fn gpu_turn_keeps_hud_and_moves_scene() {
    let gpu = Gpu::create(&crate::device::DeviceOptions {
        dxc_path: std::env::var("DHDR_TEST_DXC").ok(),
        ..Default::default()
    })
    .unwrap();
    let device = unsafe { gpu.device.as_hal::<Dx12>() }
        .unwrap()
        .raw_device()
        .as_raw() as usize;
    let api = super::load(device, true).unwrap();
    assert_eq!(api.mode(true, false), 0);
    assert_eq!(api.mode(false, false), 0);
    assert!(init(device));
    // A scene split at the middle, and over it a HUD as the game draws one: a centred marker
    // across the split, race text in a corner and a translucent panel at the side.
    for width in [640u32, 1280] {
        let size = wgpu::Extent3d {
            width,
            height: 480,
            depth_or_array_layers: 1,
        };
        let make = || {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let (texture, scene) = (make(), make());
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: None,
        };
        let w = width;
        let huds = [
            [w / 2 - w / 16, 200, w / 2 + w / 16, 236], // centred marker
            [w - w / 5, 20, w - 12, 44],                // race text
            [8, 120, 8 + w / 12, 420],                  // panel
        ];
        let in_hud = |x: u32, y: u32| {
            huds.iter()
                .position(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
        };
        let backdrop: Vec<u8> = (0..w * 480)
            .flat_map(|i| [if i % w >= w / 2 { 255 } else { 0 }, 100, 40, 255])
            .collect();
        let pixels: Vec<u8> = (0..w * 480)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let s = &backdrop[i as usize * 4..i as usize * 4 + 4];
                match in_hud(x, y) {
                    Some(0) => [250, 250, 30, 255],
                    Some(1) => [255, 255, 255, 255],
                    Some(_) => [s[0] / 2 + 60, s[1] / 2 + 60, s[2] / 2 + 60, 255],
                    None => [s[0], s[1], s[2], s[3]],
                }
            })
            .collect();
        gpu.queue
            .write_texture(texture.as_image_copy(), &pixels, layout, size);
        gpu.queue
            .write_texture(scene.as_image_copy(), &backdrop, layout, size);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: pixels.len() as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for turn in [0.02, -0.02] {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let view = record(&gpu, &mut encoder, &texture, &scene, turn, [1.25, 1.7]).unwrap();
            encoder.copy_texture_to_buffer(
                view.texture().as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout,
                },
                size,
            );
            gpu.queue.submit([encoder.finish()]);
            buf.map_async(wgpu::MapMode::Read, .., |x| x.unwrap());
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let bytes = buf.get_mapped_range(..);
            // Every HUD pixel is the picture's own, byte for byte.
            for y in 0..480 {
                for x in 0..w {
                    if in_hud(x, y).is_some() {
                        let i = ((y * w + x) * 4) as usize;
                        assert_eq!(&bytes[i..i + 4], &pixels[i..i + 4], "HUD moved at {x},{y}");
                    }
                }
            }
            // The scene beside and below the marker moved with the turn.
            for row in [240u32, 300] {
                let edge = (0..w)
                    .find(|x| {
                        in_hud(*x, row).is_none() && bytes[((row * w + x) * 4) as usize] > 127
                    })
                    .unwrap();
                eprintln!("width {w}, yaw {turn}, row {row}, edge {edge}");
                assert!(((w / 2) as f32 - edge as f32) * turn > 0.);
                assert!(edge.abs_diff(w / 2) < w / 20);
            }
            drop(bytes);
            buf.unmap();
        }
    }
    shutdown(&gpu);
}
