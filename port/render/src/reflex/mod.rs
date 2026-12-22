//! Windows native DX12. NVAPI declarations adapted from VODKA's larp-gpu
//! reflex.rs (GPL-3.0-or-later). See finding 285.
use crate::{device::Gpu, guard::Guard, host::log};
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Mutex, OnceLock,
    },
};
use windows::core::Interface;
pub(crate) mod ngx;

windows_link::link!("kernel32.dll" "system" fn LoadLibraryExW(name: *const u16, file: usize, flags: u32) -> usize);
windows_link::link!("kernel32.dll" "system" fn GetProcAddress(module: usize, name: *const u8) -> *mut c_void);

/// NVAPI's functions, by their numbers for `nvapi_QueryInterface`.
const INITIALIZE: u32 = 0x0150_E828;
const SET_SLEEP_MODE: u32 = 0xAC1C_A9E0;
const SLEEP: u32 = 0x852C_D1D2;
const SET_LATENCY_MARKER: u32 = 0xD998_4C05;

/// `NV_SET_SLEEP_MODE_PARAMS_V1`.
#[repr(C)]
struct SleepMode {
    version: u32,
    low_latency: u8,
    boost: u8,
    /// The shortest frame the driver's sleep allows, 0 for no limit.
    minimum_interval_us: u32,
    use_markers: u8,
    use_min_queue_time: u8,
    reserved: [u8; 30],
}

/// `NV_LATENCY_MARKER_PARAMS_V1`.
#[repr(C)]
struct Marker {
    version: u32,
    frame: u64,
    kind: u32,
    reserved0: u64,
    reserved: [u8; 56],
}

const _: () = assert!(size_of::<SleepMode>() == 44 && size_of::<Marker>() == 88);

/// A structure's version word: its size, and version 1 above it.
pub(crate) const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// `NV_LATENCY_MARKER_TYPE`.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Kind {
    SimulationStart = 0,
    SimulationEnd = 1,
    SubmitStart = 2,
    SubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
}

struct Api {
    /// The host device (it lives as long as the process), as NVAPI takes it.
    device: usize,
    set_sleep_mode: unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32,
    sleep: unsafe extern "C" fn(*mut c_void) -> i32,
    marker: unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32,
}

static API: OnceLock<Api> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static SIM: AtomicU64 = AtomicU64::new(0);
static RENDER: AtomicU64 = AtomicU64::new(0);
static REACH: OnceLock<f32> = OnceLock::new();
static FRAMES: Mutex<[Option<Frame>; 16]> = Mutex::new([None; 16]);
static CAMERA: Mutex<Camera> = Mutex::new(Camera {
    previous: None,
    turn: 0.,
    correction: 0.,
});

#[derive(Copy, Clone)]
struct Frame {
    id: u64,
    stamp: f64,
    heading: Option<f32>,
    focal: [f32; 2],
}

struct Camera {
    previous: Option<Frame>,
    turn: f32,
    correction: f32,
}
impl Camera {
    fn update(&mut self, frame: Option<Frame>, reach: f32) {
        let old = self.previous;
        self.previous = frame;
        self.correction = 0.;
        let prior = std::mem::take(&mut self.turn);
        let (Some(a), Some(b)) = (old, frame) else {
            return;
        };
        let (Some(x), Some(y)) = (a.heading, b.heading) else {
            return;
        };
        let dt = b.stamp - a.stamp;
        if b.id != a.id + 1 || !(0.001..0.06).contains(&dt) {
            return;
        }
        let turn = (y - x).sin().atan2((y - x).cos());
        if !turn.is_finite() || turn.abs() > 0.12 {
            return;
        }
        self.turn = turn;
        // Two consecutive turns must agree. Never carry momentum through a
        // stop, reversal, skipped picture, camera cut or pause.
        if turn * prior > 0. {
            self.correction = turn.signum() * (turn.abs().min(prior.abs()) * 0.75).min(reach);
        }
    }
}

fn load(device: usize, boost: bool) -> Result<Api, String> {
    let name: Vec<_> = "nvapi64.dll\0".encode_utf16().collect();
    // SAFETY: system directory only. Keep the module for the process device's lifetime.
    unsafe {
        let dll = LoadLibraryExW(name.as_ptr(), 0, 0x800);
        if dll == 0 {
            return Err("no NVIDIA driver".into());
        }
        let p = GetProcAddress(dll, c"nvapi_QueryInterface".as_ptr().cast());
        if p.is_null() {
            return Err("NVAPI unavailable".into());
        }
        let query: unsafe extern "C" fn(u32) -> *mut c_void = std::mem::transmute(p);
        let find =
            |id| std::ptr::NonNull::new(query(id)).ok_or_else(|| format!("missing NVAPI {id:x}"));
        let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(find(INITIALIZE)?);
        if init() != 0 {
            return Err("NVAPI initialization failed".into());
        }
        let api = Api {
            device,
            set_sleep_mode: std::mem::transmute(find(SET_SLEEP_MODE)?),
            sleep: std::mem::transmute(find(SLEEP)?),
            marker: std::mem::transmute(find(SET_LATENCY_MARKER)?),
        };
        let status = api.mode(true, boost);
        if status != 0 {
            return Err(format!("SetSleepMode failed ({status})"));
        }
        Ok(api)
    }
}

impl Api {
    fn mode(&self, on: bool, boost: bool) -> i32 {
        let mut mode = SleepMode {
            version: version::<SleepMode>(),
            low_latency: on.into(),
            boost: boost.into(),
            minimum_interval_us: 0,
            use_markers: on.into(),
            use_min_queue_time: 0,
            reserved: [0; 30],
        };
        unsafe { (self.set_sleep_mode)(self.device as _, &mut mode) }
    }
    fn check(&self, status: i32) {
        if status != 0 && ACTIVE.swap(false, Relaxed) {
            self.mode(false, false);
            log(&format!("Reflex disabled: NVAPI returned {status}"));
        }
    }
    fn mark(&self, frame: u64, kind: Kind) {
        if frame == 0 || !ACTIVE.load(Relaxed) {
            return;
        }
        if crate::dlss::fg::marker(kind as u32, frame) { return; }
        let mut data = Marker {
            version: version::<Marker>(),
            frame,
            kind: kind as u32,
            reserved0: 0,
            reserved: [0; 56],
        };
        self.check(unsafe { (self.marker)(self.device as _, &mut data) });
    }
}

pub fn init(gpu: &Gpu) {
    crate::dlss::init(gpu);
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let mode = env("DHD_REFLEX");
    let warp = dhd_settings::experimental::REFLEX2 && env("DHD_FRAME_WARP") == "1";
    if !warp && !crate::dlss::fg::active() && !matches!(mode.as_str(), "on" | "boost") {
        return;
    }
    if gpu.info.vendor != 0x10de
        || gpu.info.backend != wgpu::Backend::Dx12
        || env("DHD_RENDER") != "native"
        || env("DHD_LATENCY") == "0"
        || ["DHD_FRAME_CLOCK", "DHD_HEADLESS", "DHD_INTERP"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| v != "0"))
    {
        log("Reflex skipped: requires live native NVIDIA DX12");
        return;
    }
    let Some(hal) = (unsafe { gpu.device.as_hal::<wgpu_hal::api::Dx12>() }) else {
        return;
    };
    let device = hal.raw_device().as_raw() as usize;
    drop(hal);
    match load(device, mode == "boost") {
        Ok(api) => {
            if API.set(api).is_err() {
                return;
            }
            if crate::dlss::fg::active() {
                crate::dlss::fg::start_reflex(mode == "boost");
            }
            log(if mode == "boost" {
                "Reflex: On + Boost (NVAPI)"
            } else {
                "Reflex: On (NVAPI)"
            });
            if warp {
                let reach = env("DHD_WARP_REACH")
                    .parse::<f32>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .unwrap_or(1.)
                    .clamp(0.5, 1.9);
                if ngx::init(device) {
                    let _ = REACH.set(reach.to_radians());
                }
            }
            ACTIVE.store(true, Relaxed);
        }
        Err(e) => log(&format!("Reflex unavailable: {e}")),
    }
}

#[no_mangle]
pub extern "C" fn dhd_reflex_active() -> i32 {
    ACTIVE.load(Relaxed) as i32
}

#[no_mangle]
pub extern "C" fn dhd_reflex_begin() -> i32 {
    if !ACTIVE.load(Relaxed) {
        return 0;
    }
    let _guard = Guard::enter("dhd_reflex_begin");
    let api = API.get().unwrap();
    let id = SIM.fetch_add(1, Relaxed) + 1;
    if !crate::dlss::fg::reflex_sleep(id) {
        api.check(unsafe { (api.sleep)(api.device as _) });
    }
    api.mark(id, Kind::SimulationStart);
    1
}

#[no_mangle]
pub unsafe extern "C" fn dhd_reflex_end(stamp: f64, rotation: *const f32, projection: *const f32) {
    let _guard = Guard::enter("dhd_reflex_end");
    let id = SIM.load(Relaxed);
    if id == 0 {
        return;
    }
    let mut frames = FRAMES.lock().unwrap();
    let slot = &mut frames[id as usize % 16];
    if slot.is_some_and(|f| f.id == id) {
        return;
    }
    // 0023D460 maps the camera's forward row to row 2 (Z-up world).
    let mut focal = [0.; 2];
    let heading = if !rotation.is_null() && REACH.get().is_some() {
        let (x, y) = unsafe { (*rotation.add(8), *rotation.add(9)) };
        focal = unsafe { [*projection, *projection.add(5)] };
        if !focal.iter().all(|v| (0.15..8.).contains(v)) {
            focal = [0.; 2]
        }
        ((0.1..=1.01).contains(&(x * x + y * y))).then(|| x.atan2(y))
    } else {
        None
    };
    *slot = Some(Frame {
        id,
        stamp,
        heading,
        focal,
    });
    drop(frames);
    API.get().unwrap().mark(id, Kind::SimulationEnd);
}

#[no_mangle]
pub extern "C" fn dhd_reflex_submit(stamp: f64) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let _guard = Guard::enter("dhd_reflex_submit");
    let frame = FRAMES
        .lock()
        .unwrap()
        .iter()
        .flatten()
        .find(|f| f.stamp == stamp)
        .copied();
    let id = frame.map_or(0, |f| f.id);
    RENDER.store(id, Relaxed);
    API.get().unwrap().mark(id, Kind::SubmitStart);
    if let Some(&reach) = REACH.get() {
        CAMERA.lock().unwrap().update(frame, reach)
    }
}

#[no_mangle]
pub extern "C" fn dhd_reflex_submitted() {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let _guard = Guard::enter("dhd_reflex_submitted");
    API.get()
        .unwrap()
        .mark(RENDER.load(Relaxed), Kind::SubmitEnd);
}

#[no_mangle]
pub extern "C" fn dhd_reflex_present(start: i32) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let _guard = Guard::enter("dhd_reflex_present");
    let id = RENDER.load(Relaxed);
    if start == 0 && id != 0 {
        static FIRST: AtomicBool = AtomicBool::new(true);
        if FIRST.swap(false, Relaxed) {
            log("Reflex: simulation, submit and present connected");
        }
    }
    API.get().unwrap().mark(
        id,
        if start != 0 {
            Kind::PresentStart
        } else {
            Kind::PresentEnd
        },
    );
}

/// Match Streamline's frame tags to the submitted simulation, including skipped frames.
pub(crate) fn render_id() -> u64 { RENDER.load(Relaxed) }

/// Frame Warp's runtime is ready: pictures copy their scene before the HUD (native/hud.rs).
pub fn hud_wanted() -> bool {
    ACTIVE.load(Relaxed) && REACH.get().is_some()
}

pub fn will_warp() -> bool {
    ACTIVE.load(Relaxed)
        && REACH.get().is_some()
        && CAMERA.lock().unwrap().correction.abs() >= 0.0001
}

/// The picture `src` turned by the chase camera's late yaw: NGX warps `scene` (the same picture
/// without its HUD, native/hud.rs) and every pixel the HUD drew keeps `src`'s.
pub fn warp(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    src: &wgpu::Texture,
    scene: &wgpu::Texture,
) -> Option<wgpu::TextureView> {
    if !ACTIVE.load(Relaxed) || REACH.get().is_none() {
        return None;
    }
    let camera = CAMERA.lock().unwrap();
    let mut yaw = camera.correction;
    let current = camera.previous?;
    let focal = current.focal;
    drop(camera);
    // The EE may have completed another field during acquire. Prefer its
    // actual view to extrapolation, including an immediate stop or reversal.
    // Never read guest memory from this thread.
    if let Some(next) =
        FRAMES.lock().unwrap()[(current.id as usize + 1) % 16].filter(|f| f.id == current.id + 1)
    {
        let angle = next.heading? - current.heading?;
        let delta = angle.sin().atan2(angle.cos());
        if delta * yaw <= 0. || delta.abs() > 0.12 || next.stamp - current.stamp > 0.06 {
            return None;
        }
        let reach = *REACH.get()?;
        yaw = delta.clamp(-reach, reach);
    }
    if focal[0] == 0. {
        return None;
    }
    if yaw.abs() < 0.0001 {
        return None;
    }
    ngx::record(gpu, encoder, src, scene, yaw, focal)
}

#[test]
fn chase_camera_resets_and_caps() {
    let mut c = Camera {
        previous: None,
        turn: 0.,
        correction: 0.,
    };
    for (i, x) in [3.10, 3.14, -3.10, -3.10, -3.12, 0., 0.03, 0.06]
        .into_iter()
        .enumerate()
    {
        c.update(
            Some(Frame {
                id: i as u64,
                stamp: i as f64 / 60.,
                heading: Some(x),
                focal: [1.; 2],
            }),
            0.01,
        );
        assert_eq!(c.correction, if i == 2 || i == 7 { 0.01 } else { 0. });
    }
    c.update(None, 0.01);
    assert_eq!(c.correction, 0.);
}
