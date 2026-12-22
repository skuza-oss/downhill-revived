//! Streamline 2.14.16 DX12 ABI. Adapted from VODKA larp-gpu's streamline.rs
//! (GPL-3.0-or-later). Only pinned official files are accepted. See finding 294.
use crate::host::log;
use sha2::{Digest, Sha256};
use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;
use std::{io::Read, os::windows::fs::OpenOptionsExt, path::Path};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::{
    ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::IDXGIFactory2;

/// Streamline 2.14.16, the SDK these structures are from.
const SDK_VERSION: u64 = (2 << 48) | (14 << 32) | (16 << 16) | 0xfedc;

const FEATURE_REFLEX: u32 = 3;
const FEATURE_PCL: u32 = 4;
const FEATURE_DLSS_G: u32 = 1000;

/// `PreferenceFlags`.
const DISABLE_CL_STATE_TRACKING: u64 = 1 << 0;
const USE_MANUAL_HOOKING: u64 = 1 << 2;
/// Needed for slSetTagForFrame (tags by frame token); without it every tag is refused.
const USE_FRAME_BASED_RESOURCE_TAGGING: u64 = 1 << 7;
/// `PreferenceFlags::eDisableDebugText`: keep Streamline's on-screen debug text off.
const DISABLE_DEBUG_TEXT: u64 = 1 << 8;

const RESULT_OK: i32 = 0;
/// `sl::Result::eWarnOutOfVRAM` in Streamline v2.14.16 (`sl_result.h`: 39; 24 is `eErrorExceptionHandler`).
const RESULT_WARN_OUT_OF_VRAM: i32 = 39;

/// A low-VRAM warning can accompany a valid state. Log warnings once and
/// rely on the actual presentation count to confirm interpolation.
#[inline]
const fn dlssg_result_ok(result: i32) -> bool {
    result == RESULT_OK || result == RESULT_WARN_OUT_OF_VRAM
}

const BUFFER_DEPTH: u32 = 0;
const BUFFER_MOTION_VECTORS: u32 = 1;
const BUFFER_HUDLESS: u32 = 2;

/// `ResourceLifecycle::eOnlyValidNow`: Streamline copies the resource on
/// the list it is tagged with.
const ONLY_VALID_NOW: u32 = 0;

/// `DLSSGFlags::eRetainResourcesWhenOff`.
const RETAIN_RESOURCES_WHEN_OFF: u32 = 1 << 3;

const INVALID_FLOAT: f32 = f32::MAX;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid(u32, u16, u16, [u8; 8]);

/// `sl::BaseStructure`.
#[repr(C)]
struct Base {
    next: *mut c_void,
    kind: Guid,
    version: usize,
}

impl Base {
    const fn new(kind: Guid, version: usize) -> Self {
        Base {
            next: std::ptr::null_mut(),
            kind,
            version,
        }
    }
}

#[repr(C)]
struct Preferences {
    base: Base,
    show_console: bool,
    log_level: u32,
    paths_to_plugins: *const *const u16,
    num_paths_to_plugins: u32,
    path_to_logs_and_data: *const u16,
    allocate_callback: *const c_void,
    release_callback: *const c_void,
    log_message_callback: Option<unsafe extern "C" fn(u32, *const c_char)>,
    flags: u64,
    features_to_load: *const u32,
    num_features_to_load: u32,
    application_id: u32,
    engine: u32,
    engine_version: *const c_char,
    project_id: *const c_char,
    render_api: u32,
}

/// `sl::AdapterInfo`.
#[repr(C)]
struct AdapterInfo {
    base: Base,
    device_luid: *mut u8,
    device_luid_size_in_bytes: u32,
    vk_physical_device: *mut c_void,
}

#[repr(C)]
struct Viewport {
    base: Base,
    value: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Extent {
    pub top: u32,
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
struct Resource {
    base: Base,
    kind: u8,
    native: *mut c_void,
    memory: *mut c_void,
    view: *mut c_void,
    state: u32,
    width: u32,
    height: u32,
    native_format: u32,
    mip_levels: u32,
    array_layers: u32,
    gpu_virtual_address: u64,
    flags: u32,
    usage: u32,
    internal_flags: u16,
    reserved: u16,
}

#[repr(C)]
struct ResourceTag {
    base: Base,
    resource: *mut Resource,
    kind: u32,
    lifecycle: u32,
    extent: Extent,
}

/// `sl::Constants` (version 2). Matrices are row-major, without jitter.
#[repr(C)]
pub(crate) struct Constants {
    base: Base,
    pub view_to_clip: [[f32; 4]; 4],
    pub clip_to_view: [[f32; 4]; 4],
    pub clip_to_lens_clip: [[f32; 4]; 4],
    pub clip_to_prev_clip: [[f32; 4]; 4],
    pub prev_clip_to_clip: [[f32; 4]; 4],
    /// In render pixels.
    pub jitter: [f32; 2],
    pub mvec_scale: [f32; 2],
    pub pinhole_offset: [f32; 2],
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub right: [f32; 3],
    pub forward: [f32; 3],
    pub near: f32,
    pub far: f32,
    /// Vertical, radians.
    pub fov: f32,
    pub aspect: f32,
    motion_vectors_invalid_value: f32,
    pub depth_inverted: u8,
    pub camera_motion_included: u8,
    pub motion_vectors_3d: u8,
    pub reset: u8,
    pub orthographic: u8,
    pub motion_vectors_dilated: u8,
    pub motion_vectors_jittered: u8,
    pub min_relative_linear_depth_object_separation: f32,
}

impl Default for Constants {
    fn default() -> Self {
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        Constants {
            base: Base::new(
                Guid(
                    0xdcd35ad7,
                    0x4e4a,
                    0x4bad,
                    [0xa9, 0x0c, 0xe0, 0xc4, 0x9e, 0xb2, 0x3a, 0xfe],
                ),
                2,
            ),
            view_to_clip: identity,
            clip_to_view: identity,
            clip_to_lens_clip: identity,
            clip_to_prev_clip: identity,
            prev_clip_to_clip: identity,
            jitter: [0.0; 2],
            mvec_scale: [1.0; 2],
            pinhole_offset: [0.0; 2],
            position: [0.0; 3],
            up: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            forward: [0.0, 0.0, 1.0],
            near: INVALID_FLOAT,
            far: INVALID_FLOAT,
            fov: INVALID_FLOAT,
            aspect: INVALID_FLOAT,
            motion_vectors_invalid_value: INVALID_FLOAT,
            depth_inverted: 0,
            camera_motion_included: 1,
            motion_vectors_3d: 0,
            reset: 0,
            orthographic: 0,
            motion_vectors_dilated: 0,
            motion_vectors_jittered: 0,
            min_relative_linear_depth_object_separation: 40.0,
        }
    }
}

/// `sl::DLSSGOptions` (version 5).
#[repr(C)]
struct DlssgOptions {
    base: Base,
    mode: u32,
    num_frames_to_generate: u32,
    flags: u32,
    dynamic_res_width: u32,
    dynamic_res_height: u32,
    num_back_buffers: u32,
    mvec_depth_width: u32,
    mvec_depth_height: u32,
    color_width: u32,
    color_height: u32,
    color_buffer_format: u32,
    mvec_buffer_format: u32,
    depth_buffer_format: u32,
    hudless_buffer_format: u32,
    ui_buffer_format: u32,
    on_error_callback: *const c_void,
    reserved15: u8,
    queue_parallelism_mode: u32,
    enable_user_interface_recomposition: u8,
    dynamic_target_frame_rate: f32,
}

/// `sl::DLSSGState` (version 4).
#[repr(C)]
struct DlssgState {
    base: Base,
    estimated_vram_usage_in_bytes: u64,
    status: u32,
    min_width_or_height: u32,
    num_frames_actually_presented: u32,
    num_frames_to_generate_max: u32,
    reserved4: u8,
    is_vsync_support_available: u8,
    inputs_processing_completion_fence: *mut c_void,
    last_present_inputs_processing_completion_fence_value: u64,
    is_dynamic_mfg_supported: u8,
}

/// `sl::ReflexOptions`.
#[repr(C)]
struct ReflexOptions {
    base: Base,
    mode: u32,
    frame_limit_us: u32,
    use_markers_to_optimize: bool,
    virtual_key: u16,
    id_thread: u32,
}

const _: () = {
    assert!(size_of::<Base>() == 32);
    assert!(size_of::<Preferences>() == 144);
    assert!(size_of::<Viewport>() == 40);
    assert!(size_of::<AdapterInfo>() == 56);
    assert!(size_of::<Resource>() == 112);
    assert!(size_of::<ResourceTag>() == 64);
    assert!(size_of::<Constants>() == 456);
    assert!(size_of::<DlssgOptions>() == 120);
    assert!(size_of::<DlssgState>() == 88);
    assert!(size_of::<ReflexOptions>() == 48);
};

type Token = *const c_void;

struct Api {
    free_resources: unsafe extern "C" fn(u32, *const Viewport) -> i32,
    shutdown: unsafe extern "C" fn() -> i32,
    upgrade_interface: unsafe extern "C" fn(*mut *mut c_void) -> i32,
    new_frame_token: unsafe extern "C" fn(*mut Token, *const u32) -> i32,
    set_constants: unsafe extern "C" fn(*const Constants, Token, *const Viewport) -> i32,
    set_tag_for_frame:
        unsafe extern "C" fn(Token, *const Viewport, *const ResourceTag, u32, *mut c_void) -> i32,
    dlssg_set_options: unsafe extern "C" fn(*const Viewport, *const DlssgOptions) -> i32,
    dlssg_get_state:
        unsafe extern "C" fn(*const Viewport, *mut DlssgState, *const DlssgOptions) -> i32,
    reflex_set_options: unsafe extern "C" fn(*const ReflexOptions) -> i32,
    reflex_sleep: unsafe extern "C" fn(Token) -> i32,
    pcl_set_marker: unsafe extern "C" fn(u32, Token) -> i32,
}

// SAFETY: function pointers into a library loaded for the whole run.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get()?.as_ref().ok()
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(Some(0)).collect()
}

pub(crate) const SUPPORT_RESULT: &str = "slIsFeatureSupported result ";

pub(crate) fn support_error(result: i32) -> String {
    // Streamline v2.14.16, sl_result.h. This check runs before the driver
    // reports a maximum multiplier.
    let advice = match result {
        2 => "Update the NVIDIA driver and relaunch the game",
        3 => "Update Windows and restart the PC",
        4 => "Enable hardware-accelerated GPU scheduling and reboot",
        6 => "Streamline did not find a compatible Frame Generation adapter",
        7 => "Selected GPU unsupported. Verify the GPU in dhd.log",
        _ => "Check the Streamline details in dhd.log",
    };
    format!("{SUPPORT_RESULT}{result} - {advice}")
}

windows_link::link!("kernel32.dll" "system" fn LoadLibraryExW(name: *const u16, file: usize, flags: u32) -> usize);
windows_link::link!("kernel32.dll" "system" fn GetProcAddress(module: usize, name: *const u8) -> *mut c_void);

windows_link::link!("kernel32.dll" "system" fn FreeLibrary(module: usize) -> i32);

/// On rejected startup release the module after slShutdown. On success the live
/// API owns it until process exit alongside the static GPU and all NGX features.
struct Interposer(usize);

impl Drop for Interposer {
    fn drop(&mut self) {
        // SAFETY: the reference from our successful LoadLibraryExW.
        unsafe { FreeLibrary(self.0) };
    }
}

fn checked_file(path: &Path, hash: &str) -> Result<std::fs::File, String> {
    let f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut bytes = [0u8; 32768];
    let mut reader = &f;
    loop {
        let n = reader.read(&mut bytes).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&bytes[..n]);
    }
    if h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        != hash
    {
        return Err(format!(
            "{} does not match the launcher pin",
            path.display()
        ));
    }
    Ok(f)
}

/// VODKA's private, app-local RTX 20/30 provider. Leave our SR and DLAA path
/// alone. Never mix the two different MFG providers in the same process.
fn compatibility_provider(data: &Path) -> Result<(), String> {
    let dir = data.join(dhd_settings::SM86_DIR);
    let mut held = Vec::new();
    for &(name, hash) in dhd_settings::SM86_DLLS {
        held.push(checked_file(&dir.join(name), hash)?);
    }
    // Keep this version's configuration in the managed directory. The provider
    // locates it beside its own module. One generated picture per simulation.
    let ini = dir.join("dlssg_sm86.ini");
    let config = b"; Generated by Downhill Revived for Frame Generation\n\
        [General]\nEnabled=1\n\
        [FrameGeneration]\nEngine=DLSS\nMaxGeneratedFrames=1\n\
        [DLSSG]\nMode=Quality\n\
        [SuperResolution]\nMode=Off\n\
        [RayReconstruction]\nMode=Off\n\
        [Logging]\nLevel=2\nDirectory=dlssg_sm86\\logs\n";
    if std::fs::read(&ini).as_deref().ok() != Some(config.as_slice()) {
        std::fs::write(&ini, config).map_err(|e| format!("provider configuration: {e}"))?;
    }
    let path = wide(dir.join("dlssg_sm86.dll").as_os_str());
    // SAFETY: absolute path to the pinned app module, restricted dependency
    // search. Its callbacks can live past an unsuccessful Streamline startup.
    let module = unsafe { LoadLibraryExW(path.as_ptr(), 0, 0x100 | 0x800) };
    if module == 0 {
        return Err(format!(
            "RTX 20/30 provider: {}",
            std::io::Error::last_os_error()
        ));
    }
    static PROVIDER: OnceLock<(Interposer, Vec<std::fs::File>)> = OnceLock::new();
    let _ = PROVIDER.set((Interposer(module), held));
    log("DLSS-G: RTX 20/30 compatibility provider loaded");
    Ok(())
}

pub(super) fn init(device: &ID3D12Device, legacy: bool) -> Result<(), String> {
    API.get_or_init(|| load(device, legacy))
        .as_ref()
        .map(|_| ())
        .map_err(Clone::clone)
}

/// Forward the SDK's own diagnostics only when explicitly requested for QA.
unsafe extern "C" fn log_message(level: u32, message: *const c_char) {
    if message.is_null() {
        return;
    }
    // SAFETY: Streamline passes a NUL-terminated string valid for the callback.
    let line = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    log(&format!("Streamline[{level}]: {}", line.trim_end()));
}

fn load(device: &ID3D12Device, legacy: bool) -> Result<Api, String> {
    let data = std::path::absolute(std::env::var_os("DHD_DATA_DIR").unwrap_or_else(|| ".".into()))
        .map_err(|e| e.to_string())?;
    let dir = data.join(dhd_settings::STREAMLINE_DIR);
    let interposer = dir.join("sl.interposer.dll");
    let mut held = Vec::new();
    for &(name, hash) in dhd_settings::STREAMLINE_DLLS {
        held.push(checked_file(&dir.join(name), hash)?);
    }
    let mut folders = vec![dir.clone()];
    // Streamline initialises NGX for this process. Share its model paths with SR and NR.
    let models = data.join("dlss");
    for (file, hash) in [
        (dhd_settings::DLSS_DLL, dhd_settings::DLSS_SHA256),
        (dhd_settings::DLSS_NR_DLL, dhd_settings::DLSS_NR_SHA256),
    ] {
        let path = models.join(file);
        if path.exists() {
            held.push(checked_file(&path, hash)?);
        }
    }
    folders.push(models);
    let warp = data.join(dhd_settings::WARP_DLL);
    if dhd_settings::experimental::REFLEX2 && warp.exists() && std::env::var("DHD_FRAME_WARP").as_deref() == Ok("1") {
        held.push(checked_file(&warp, dhd_settings::WARP_SHA256)?);
        folders.push(warp.parent().unwrap().to_owned());
    }
    if legacy && dhd_settings::experimental::FG_COMPAT {
        compatibility_provider(&data)?;
    }
    let path = wide(interposer.as_os_str());
    // SAFETY: only the pinned library's directory and the Windows system directory.
    let module = unsafe { LoadLibraryExW(path.as_ptr(), 0, 0x100 | 0x800) };
    if module == 0 {
        return Err("cannot load sl.interposer.dll".into());
    }
    let library = Interposer(module);
    let export = |name: &CStr| {
        let p = unsafe { GetProcAddress(module, name.as_ptr().cast()) };
        if p.is_null() {
            Err(format!("no export {}", name.to_string_lossy()))
        } else {
            Ok(p)
        }
    };
    type Init = unsafe extern "C" fn(*const Preferences, u64) -> i32;
    type SetDevice = unsafe extern "C" fn(*mut c_void) -> i32;
    type FeatureFunction = unsafe extern "C" fn(u32, *const c_char, *mut *mut c_void) -> i32;
    type FeatureSupported = unsafe extern "C" fn(u32, *const AdapterInfo) -> i32;
    type Shutdown = unsafe extern "C" fn() -> i32;
    // SAFETY: each export is Streamline's function of that name, with its
    // signature from the SDK's `sl_core_api.h`.
    let (
        sl_init,
        shutdown,
        supported,
        set_device,
        feature_function,
        upgrade_interface,
        new_frame_token,
        set_constants,
        set_tag_for_frame,
    ) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Init>(export(c"slInit")?),
            std::mem::transmute::<*mut c_void, Shutdown>(export(c"slShutdown")?),
            std::mem::transmute::<*mut c_void, FeatureSupported>(export(c"slIsFeatureSupported")?),
            std::mem::transmute::<*mut c_void, SetDevice>(export(c"slSetD3DDevice")?),
            std::mem::transmute::<*mut c_void, FeatureFunction>(export(c"slGetFeatureFunction")?),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut *mut c_void) -> i32>(
                export(c"slUpgradeInterface")?,
            ),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut Token, *const u32) -> i32>(
                export(c"slGetNewFrameToken")?,
            ),
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*const Constants, Token, *const Viewport) -> i32,
            >(export(c"slSetConstants")?),
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(
                    Token,
                    *const Viewport,
                    *const ResourceTag,
                    u32,
                    *mut c_void,
                ) -> i32,
            >(export(c"slSetTagForFrame")?),
        )
    };

    // Keep all strings stable while the Streamline proxy is in use.
    let paths: &'static [*const u16] = Box::leak(
        folders
            .iter()
            .map(|p| Box::leak(wide(p.as_os_str()).into_boxed_slice()).as_ptr())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let features: &'static [u32; 3] = &[FEATURE_DLSS_G, FEATURE_REFLEX, FEATURE_PCL];
    let preferences = Preferences {
        base: Base::new(
            Guid(
                0x1ca10965,
                0xbf8e,
                0x432b,
                [0x8d, 0xa1, 0x67, 0x16, 0xd8, 0x79, 0xfb, 0x14],
            ),
            1,
        ),
        show_console: false,
        log_level: 1,
        paths_to_plugins: paths.as_ptr(),
        num_paths_to_plugins: paths.len() as u32,
        path_to_logs_and_data: std::ptr::null(),
        allocate_callback: std::ptr::null(),
        release_callback: std::ptr::null(),
        log_message_callback: super::diagnostics().then_some(log_message),
        // No over-the-air updates: only the signed files in the folder.
        flags: USE_MANUAL_HOOKING
            | DISABLE_CL_STATE_TRACKING
            | USE_FRAME_BASED_RESOURCE_TAGGING
            | DISABLE_DEBUG_TEXT,
        features_to_load: features.as_ptr(),
        num_features_to_load: features.len() as u32,
        application_id: 0,
        engine: 0,
        engine_version: c"1.0".as_ptr(),
        project_id: c"28f0658a-bbaa-4978-8d65-a959828834f1".as_ptr(),
        render_api: 1,
    };
    // SAFETY: preferences of the SDK's layout, alive for the call (its
    // pointers for the run).
    let result = unsafe { sl_init(&preferences, SDK_VERSION) };
    if result != 0 {
        return Err(format!("slInit: result {result} (sl_result.h)"));
    }
    // From here Streamline is initialised: all of it is there, or it is
    // shut down again and the run goes on without it.
    let set_up = || -> Result<Api, String> {
        // Frame generation on this card, system and driver, before anything
        // is made for it: the card the host device is on.
        // SAFETY: the host device.
        let mut luid = unsafe { device.GetAdapterLuid() };
        let adapter = AdapterInfo {
            base: Base::new(
                Guid(
                    0x0677315f,
                    0xa746,
                    0x4492,
                    [0x9f, 0x42, 0xcb, 0x61, 0x42, 0xc9, 0xc3, 0xd4],
                ),
                1,
            ),
            device_luid: std::ptr::from_mut(&mut luid).cast(),
            device_luid_size_in_bytes: size_of_val(&luid) as u32,
            vk_physical_device: std::ptr::null_mut(),
        };
        // SAFETY: an adapter description of the SDK's layout, alive for the call.
        let result = unsafe { supported(FEATURE_DLSS_G, &adapter) };
        if result != 0 {
            return Err(support_error(result));
        }
        // SAFETY: the host device, which lives as long as the process.
        let result = unsafe { set_device(device.as_raw()) };
        if result != 0 {
            return Err(format!("slSetD3DDevice: result {result}"));
        }
        let function = |feature: u32, name: &CStr| {
            let mut f = std::ptr::null_mut();
            // SAFETY: a feature number, a terminated name and the out pointer.
            let result = unsafe { feature_function(feature, name.as_ptr(), &mut f) };
            if result != 0 || f.is_null() {
                Err(format!(
                    "{}: result {result} (is its plugin in the folder?)",
                    name.to_string_lossy()
                ))
            } else {
                Ok(f)
            }
        };
        // SAFETY: each is the feature's function of that name, with its
        // signature from the SDK's `sl_dlss_g.h`, `sl_reflex.h` and `sl_pcl.h`.
        let api = unsafe {
            Api {
                free_resources: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(u32, *const Viewport) -> i32,
                >(export(c"slFreeResources")?),
                shutdown,
                upgrade_interface,
                new_frame_token,
                set_constants,
                set_tag_for_frame,
                dlssg_set_options: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*const Viewport, *const DlssgOptions) -> i32,
                >(function(
                    FEATURE_DLSS_G,
                    c"slDLSSGSetOptions",
                )?),
                dlssg_get_state: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(
                        *const Viewport,
                        *mut DlssgState,
                        *const DlssgOptions,
                    ) -> i32,
                >(function(FEATURE_DLSS_G, c"slDLSSGGetState")?),
                reflex_set_options: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*const ReflexOptions) -> i32,
                >(function(
                    FEATURE_REFLEX,
                    c"slReflexSetOptions",
                )?),
                reflex_sleep: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Token) -> i32>(
                    function(FEATURE_REFLEX, c"slReflexSleep")?,
                ),
                pcl_set_marker: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(u32, Token) -> i32,
                >(function(FEATURE_PCL, c"slPCLSetMarker")?),
            }
        };
        Ok(api)
    };
    let api = set_up();
    if api.is_err() {
        // SAFETY: Streamline's own shutdown, after its init; nothing of ours holds anything of it.
        unsafe { shutdown() };
    } else {
        static SESSION: OnceLock<(Interposer, Vec<std::fs::File>)> = OnceLock::new();
        let _ = SESSION.set((library, held));
    }
    api
}

pub(super) fn free_resources() {
    let Some(api) = api() else { return };
    if GIVEN.load(Relaxed) == 0 {
        return;
    }
    // SAFETY: FG is off, this viewport has no pending commands, and NGX and the
    // device remain active. Release the retained history before global shutdown.
    let result = unsafe { (api.free_resources)(FEATURE_DLSS_G, &viewport()) };
    said("slFreeResources", result);
    if result == 0 {
        log("DLSS-G: released Frame Generation resources");
    }
}

pub(super) fn shutdown() {
    if let Some(api) = api() {
        // SAFETY: the host-end hook runs once, after render and simulation have stopped.
        let result = unsafe { (api.shutdown)() };
        said("slShutdown", result);
        if result == 0 {
            log("DLSS-G: Streamline shutdown complete");
        }
    }
}

pub(crate) fn upgrade_factory(factory: &IDXGIFactory2) -> Option<IDXGIFactory2> {
    let api = api()?;
    // The proxy takes over this reference.
    let mut raw = factory.clone().into_raw();
    // SAFETY: a DXGI factory's pointer with a reference of its own.
    let result = unsafe { (api.upgrade_interface)(&mut raw) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: on success the proxy, else the factory, each with that reference.
    let upgraded = unsafe { IDXGIFactory2::from_raw(raw) };
    if result != 0 {
        said("slUpgradeInterface", result);
        return None;
    }
    (raw != factory.as_raw()).then_some(upgraded)
}

fn token(api: &Api, frame: u64) -> Option<Token> {
    let index = (frame as u32).max(1);
    let mut token: Token = std::ptr::null();
    // SAFETY: the out pointer and the frame's number.
    let result = unsafe { (api.new_frame_token)(&mut token, &index) };
    (result == 0 && !token.is_null()).then_some(token)
}

fn viewport() -> Viewport {
    Viewport {
        base: Base::new(
            Guid(
                0x171b6435,
                0x9b3c,
                0x4fc8,
                [0x99, 0x94, 0xfb, 0xe5, 0x25, 0x69, 0xaa, 0xa4],
            ),
            1,
        ),
        value: 0,
    }
}

/// Results other than success, said once each per call.
fn said(call: &'static str, result: i32) {
    use std::sync::Mutex;
    static SAID: Mutex<Vec<(&str, i32)>> = Mutex::new(Vec::new());
    if result == 0 {
        return;
    }
    let mut seen = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(call, result)) {
        seen.push((call, result));
        log(&format!(
            "Streamline: {call} returned {result} (sl_result.h)"
        ));
    }
}

/// Reflex's mode through Streamline: 0 off, 1 low latency, 2 with boost.
/// False if Streamline refused it.
pub(crate) fn reflex_mode(mode: u32) -> bool {
    let Some(api) = api() else { return false };
    let options = ReflexOptions {
        base: Base::new(
            Guid(
                0xf03af81a,
                0x6d0b,
                0x4902,
                [0xa6, 0x51, 0xc4, 0x96, 0x5e, 0x21, 0x54, 0x34],
            ),
            1,
        ),
        mode,
        frame_limit_us: 0,
        use_markers_to_optimize: true,
        virtual_key: 0,
        id_thread: 0,
    };
    // SAFETY: options of the SDK's layout, alive for the call.
    let result = unsafe { (api.reflex_set_options)(&options) };
    said("slReflexSetOptions", result);
    result == 0
}

/// Reflex's sleep before the simulation of frame `frame`.
pub(crate) fn reflex_sleep(frame: u64) -> bool {
    let Some(api) = api() else { return false };
    let Some(token) = token(api, frame) else {
        return false;
    };
    // SAFETY: a token Streamline gave.
    let result = unsafe { (api.reflex_sleep)(token) };
    said("slReflexSleep", result);
    result == 0
}

/// A latency marker (`PCLMarker`: 0 simulation start .. 5 present end) for
/// frame `frame`.
pub(crate) fn marker(kind: u32, frame: u64) -> bool {
    let Some(api) = api() else { return false };
    let Some(token) = token(api, frame) else {
        return false;
    };
    // SAFETY: a marker of the enum and a token Streamline gave.
    let result = unsafe { (api.pcl_set_marker)(kind, token) };
    said("slPCLSetMarker", result);
    result == 0
}

/// The camera of frame `frame`.
pub(crate) fn set_constants(frame: u64, constants: &Constants) -> bool {
    let Some(api) = api() else { return false };
    let Some(token) = token(api, frame) else {
        return false;
    };
    let viewport = viewport();
    // SAFETY: constants of the SDK's layout and a token Streamline gave.
    let result = unsafe { (api.set_constants)(constants, token, &viewport) };
    said("slSetConstants", result);
    result == 0
}

/// One of frame `frame`'s inputs: a texture of ours in legacy state
/// `state`, and the part of it the frame uses.
pub(crate) struct Tag<'a> {
    pub texture: &'a ID3D12Resource,
    pub state: u32,
    pub extent: Extent,
}

/// Tags frame `frame`'s depth, motion vectors and its
/// HUD-less picture on `list`, which runs before its present: Streamline
/// copies each there.
pub(crate) fn tag(
    frame: u64,
    list: &ID3D12GraphicsCommandList,
    depth: Tag,
    vectors: Tag,
    hudless: Tag,
    region: Option<Extent>,
) -> bool {
    let Some(api) = api() else { return false };
    let Some(token) = token(api, frame) else {
        return false;
    };
    let resource = |t: &Tag| {
        // SAFETY: a live texture of ours.
        let desc = unsafe { t.texture.GetDesc() };
        Resource {
            base: Base::new(
                Guid(
                    0x3a9d70cf,
                    0x2418,
                    0x4b72,
                    [0x83, 0x91, 0x13, 0xf8, 0x72, 0x1c, 0x72, 0x61],
                ),
                1,
            ),
            kind: 0,
            native: t.texture.as_raw(),
            memory: std::ptr::null_mut(),
            view: std::ptr::null_mut(),
            state: t.state,
            width: desc.Width as u32,
            height: desc.Height,
            native_format: desc.Format.0 as u32,
            mip_levels: u32::from(desc.MipLevels),
            array_layers: u32::from(desc.DepthOrArraySize),
            gpu_virtual_address: 0,
            flags: desc.Flags.0 as u32,
            usage: 0,
            internal_flags: 0,
            reserved: 0,
        }
    };
    let mut inputs = [
        (resource(&depth), BUFFER_DEPTH, depth.extent),
        (resource(&vectors), BUFFER_MOTION_VECTORS, vectors.extent),
        (resource(&hudless), BUFFER_HUDLESS, hudless.extent),
    ];
    let mut tags = std::array::from_fn::<ResourceTag, 4, _>(|_| ResourceTag {
        base: Base::new(
            Guid(
                0x4c6a5aad,
                0xb445,
                0x496c,
                [0x87, 0xff, 0x1a, 0xf3, 0x84, 0x5b, 0xe6, 0x53],
            ),
            1,
        ),
        resource: std::ptr::null_mut(),
        kind: 0,
        lifecycle: ONLY_VALID_NOW,
        extent: Extent::default(),
    });
    let mut count = 0usize;
    for (r, kind, extent) in &mut inputs {
        tags[count] = ResourceTag {
            base: Base::new(
                Guid(
                    0x4c6a5aad,
                    0xb445,
                    0x496c,
                    [0x87, 0xff, 0x1a, 0xf3, 0x84, 0x5b, 0xe6, 0x53],
                ),
                1,
            ),
            resource: r,
            kind: *kind,
            lifecycle: ONLY_VALID_NOW,
            extent: *extent,
        };
        count += 1;
    }
    if let Some(extent) = region {
        // kBufferTypeBackbuffer with no resource names a centered swap-chain subrect.
        tags[count].kind = 53;
        tags[count].extent = extent;
        count += 1;
    }
    let viewport = viewport();
    // SAFETY: tags of the SDK's layout over stack resources alive for the call;
    // an open list of ours.
    let result = unsafe {
        (api.set_tag_for_frame)(token, &viewport, tags.as_ptr(), count as u32, list.as_raw())
    };
    said("slSetTagForFrame", result);
    result == 0
}

/// 0 before the first options call, 1 off, 2 on.
static GIVEN: AtomicU32 = AtomicU32::new(0);

/// One generated frame between two rendered ones. Disable on a missing guide or a resize.
pub(super) fn set_generation(on: bool) -> bool {
    let Some(api) = api() else { return false };
    let key = 1 + u32::from(on);
    if GIVEN.load(Relaxed) == key {
        return true;
    }
    let viewport = viewport();
    let options = DlssgOptions {
        base: Base::new(
            Guid(
                0xfac5f1cb,
                0x2dfd,
                0x4f36,
                [0xa1, 0xe6, 0x3a, 0x9e, 0x86, 0x52, 0x56, 0xc5],
            ),
            5,
        ),
        mode: u32::from(on),
        num_frames_to_generate: 1,
        flags: RETAIN_RESOURCES_WHEN_OFF,
        dynamic_res_width: 0,
        dynamic_res_height: 0,
        num_back_buffers: 0,
        mvec_depth_width: 0,
        mvec_depth_height: 0,
        color_width: 0,
        color_height: 0,
        color_buffer_format: 0,
        mvec_buffer_format: 0,
        depth_buffer_format: 0,
        hudless_buffer_format: 0,
        ui_buffer_format: 0,
        on_error_callback: std::ptr::null(),
        reserved15: 2,
        queue_parallelism_mode: 0,
        enable_user_interface_recomposition: 0,
        dynamic_target_frame_rate: 0.0,
    };
    // SAFETY: options of the SDK's layout, alive for the call.
    let result = unsafe { (api.dlssg_set_options)(&viewport, &options) };

    said("slDLSSGSetOptions", result);
    if !dlssg_result_ok(result) {
        return false;
    }
    GIVEN.store(key, Relaxed);
    true
}
pub(crate) fn dlssg_state() -> Option<(u32, u32, u32)> {
    let api = api()?;
    let mut state = DlssgState {
        base: Base::new(
            Guid(
                0xcc8ac8e1,
                0xa179,
                0x44f5,
                [0x97, 0xfa, 0xe7, 0x41, 0x12, 0xf9, 0xbc, 0x61],
            ),
            4,
        ),
        estimated_vram_usage_in_bytes: 0,
        status: 0,
        min_width_or_height: 0,
        num_frames_actually_presented: 0,
        num_frames_to_generate_max: 0,
        reserved4: 0,
        is_vsync_support_available: 0,
        inputs_processing_completion_fence: std::ptr::null_mut(),
        last_present_inputs_processing_completion_fence_value: 0,
        is_dynamic_mfg_supported: 0,
    };
    let viewport = viewport();
    // SAFETY: a state of the SDK's layout for it to write; no options.
    let result = unsafe { (api.dlssg_get_state)(&viewport, &mut state, std::ptr::null()) };
    said("slDLSSGGetState", result);
    if dlssg_result_ok(result) {
        Some((
            state.status,
            state.num_frames_actually_presented,
            state.is_vsync_support_available as u32,
        ))
    } else {
        None
    }
}
