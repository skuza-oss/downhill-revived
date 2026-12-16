//! View zero and its GS picture (finding 296). The C queue owns the snapshot
//! until submit. Only the render thread consumes it, exactly once, at draw time.
//! Guide capture then keeps the camera with the colour surface, even when the
//! display circuit selects that buffer a field later.
use crate::abi::{DhdrCommand, DhdrNativeConstants, DHDR_CMD_DRAW};
use crate::native::{hud::Hud, Picture};
use std::cell::Cell;

type Mat = [f32; 16];
type Vec3 = [f32; 3];

/// DhdCamera in dlss_camera.h. A non-race or non-perspective view is all zero.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Snapshot {
    neg_position: Vec3,
    right: Vec3,
    down: Vec3,
    forward: Vec3,
    fx: f32,
    fy: f32,
    cx: f32,
    cy: f32,
    depth_a: f32,
    depth_b: f32,
}
const _: () = assert!(std::mem::size_of::<Snapshot>() == 72);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Camera {
    pub serial: u64,
    /// Column major, unjittered, +Y up, +Z forward. After division by W,
    /// depth is the reversed GS integer times 2^-bits, as in native_set.
    pub view_to_clip: Mat,
    pub clip_to_prev: Mat,
    pub position: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub near: f32,
    pub far: f32,
    pub fov_y: f32,
    /// Actual geometry displacement in scaled display pixels, +Y down.
    pub jitter: [f32; 2],
    pub reset: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Grid {
    size: [u32; 2],
    scale: u32,
    doubled: bool,
    zpsm: u32,
}

thread_local! {
    static PENDING: Cell<Option<(u64, Snapshot)>> = const { Cell::new(None) };
    static HISTORY: Cell<Option<(Grid, Camera)>> = const { Cell::new(None) };
    static DISABLED: Cell<bool> = const { Cell::new(false) };
}

/// # Safety
/// The native render thread supplies a live, aligned DhdCamera for this call.
#[no_mangle]
pub(crate) unsafe extern "C" fn dhd_dlss_camera_submit(serial: u64, snapshot: *const Snapshot) {
    let _guard = crate::guard::Guard::enter("dhd_dlss_camera_submit");
    PENDING.set(unsafe { snapshot.as_ref() }.map(|s| (serial, *s)));
}

pub(crate) fn current() -> Option<Camera> {
    HISTORY.get().map(|(_, c)| c)
}

/// A failed guide pipeline cannot consume any more jittered frames.
pub(crate) fn disable() {
    DISABLED.set(true);
    HISTORY.set(None);
}

const IDENTITY: Mat = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn mul(a: Mat, b: Mat) -> Mat {
    std::array::from_fn(|i| {
        (0..4).map(|k| a[4 * k + i % 4] * b[4 * (i / 4) + k]).sum()
    })
}

fn halton(mut n: u64, base: u64) -> f32 {
    let mut result = -0.5;
    let mut weight = 1.;
    while n != 0 {
        weight /= base as f32;
        result += weight * (n % base) as f32;
        n /= base;
    }
    result
}

impl Camera {
    fn project(serial: u64, s: Snapshot, grid: Grid, centre: [f32; 2]) -> Option<Self> {
        let up = s.down.map(|x| -x);
        let axes = [s.right, up, s.forward];
        for (i, &axis) in axes.iter().enumerate() {
            if !(0.98..=1.02).contains(&dot(axis, axis))
                || axes[..i].iter().any(|&other| dot(axis, other).abs() > 0.01)
            {
                return None;
            }
        }
        // 0023D8D8 uses a 24-bit projection even when stored in a wider Z buffer.
        // A 16-bit target would saturate at the near end, so decline it.
        let z_unit = match grid.zpsm {
            0x30 => 1. / 4294967296.,
            0x31 => 1. / 16777216.,
            _ => return None,
        };
        let [w, h] = grid.size;
        let dx = 2. / w as f32;
        let dy = if grid.doubled { 4. } else { 2. } / h as f32;
        let (fx, fy) = (dx * s.fx, dy * s.fy);
        let (cx, cy) = (dx * centre[0] - 1., 1. - dy * centre[1]);
        let (a, b) = (s.depth_a * z_unit, s.depth_b * z_unit);
        if ![fx, fy].iter().all(|f| (0.05..32.).contains(f))
            || ![cx, cy].iter().all(|c| (-1.0..=1.0).contains(c))
            || !s.neg_position.iter().all(|x| x.is_finite())
            || !(-1030.0..-1020.0).contains(&s.depth_a)
            || !(16_770_000.0..16_790_000.0).contains(&s.depth_b)
        {
            return None;
        }
        // The GS projection is in target pixels. Its Y row points down, as
        // does GS screen space, so both signs reverse for a +Y-up view.
        let view_to_clip = [
            fx, 0., 0., 0., 0., fy, 0., 0., cx, cy, a, 1., 0., 0., b, 0.,
        ];
        // Phase zero of a Halton sequence is a corner, so start at one.
        let phase = 1 + serial % 64;
        Some(Self {
            serial, view_to_clip, clip_to_prev: IDENTITY,
            position: s.neg_position.map(|x| -x), right: s.right, up, forward: s.forward,
            near: 1., far: 16384., fov_y: 2. * (1. / fy).atan(),
            jitter: [halton(phase, 2), halton(phase, 3)], reset: true,
        })
    }

    fn follow(&mut self, prev: Self) {
        let p = self.view_to_clip;
        let delta = std::array::from_fn(|i| self.position[i] - prev.position[i]);
        if prev.serial.checked_add(1) != Some(self.serial) || dot(delta, delta) > 64. * 64.
            || dot(self.forward, prev.forward) < 0.75 || dot(self.up, prev.up) < 0.75
            || [0, 5].iter().any(|&i| !(0.8..=1.25).contains(&(p[i] / prev.view_to_clip[i])))
        {
            return;
        }
        // Pprev * Vprev * inverse(Vnow) * inverse(Pnow). Form the relative
        // view directly to avoid cancelling two large world translations.
        let mut relative = IDENTITY;
        for (row, axis) in [prev.right, prev.up, prev.forward].into_iter().enumerate() {
            for (col, vector) in [self.right, self.up, self.forward, delta].into_iter().enumerate() {
                relative[col * 4 + row] = dot(axis, vector);
            }
        }
        let unproject = [
            1. / p[0], 0., 0., 0., 0., 1. / p[5], 0., 0.,
            0., 0., 0., 1. / p[14], -p[8] / p[0], -p[9] / p[5], 1., -p[10] / p[14],
        ];
        self.clip_to_prev = mul(prev.view_to_clip, mul(relative, unproject));
        self.reset = false;
    }
}

pub(crate) struct Scene {
    target: i16,
    boundary: usize,
    offset: [f32; 2],
}

fn tested(k: &DhdrCommand) -> bool {
    k.depth_key & 8 != 0 && k.depth_key & 3 >= 2
}

impl Scene {
    pub(crate) fn jitter_draw(&self, i: usize, k: &DhdrCommand, c: &mut DhdrNativeConstants) {
        if i < self.boundary && k.target == self.target && tested(k) {
            // The two fourth lanes are unused by both fog equations. Offsets
            // are in attachment NDC, not the often smaller display rectangle.
            [c.fog[3], c.mesh_fog[3]] = self.offset;
        }
    }
}

/// Preflight the HUD boundary before shifting any geometry. The drawing
/// buffer can differ from the one scanned out this field (finding 285).
pub(crate) fn begin(p: &Picture, hud: &Hud) -> Option<Scene> {
    let previous = HISTORY.take();
    let (serial, snapshot) = PENDING.take()?;
    if DISABLED.get() || !super::hud_wanted() || p.movie.is_some() || p.display_surface < 0
        || p.display[7] > 1 || snapshot.fx <= 0.
    {
        return None;
    }
    let mut draws = p.commands.iter().enumerate().filter(|(_, k)| {
        k.kind == DHDR_CMD_DRAW && k.count != 0 && k.color_mask & 7 != 0 && hud.was_shown(k.target as usize)
    });
    let (_, first) = draws.find(|(_, k)| tested(k))?;
    let target = first.target;
    let (boundary, _) = draws.find(|(_, k)| k.target == target && !tested(k))?;
    let color = p.surfaces.get(target as usize)?;
    let depth = p.surfaces.get(first.depth as usize)?;
    if color.depth != 0 || depth.depth == 0 || color.size != depth.size
        || color.size.contains(&0) || color.scale == 0
    {
        return None;
    }
    let grid = Grid {
        size: [p.display[5], p.display[6]], scale: color.scale,
        doubled: p.display[7] != 0, zpsm: depth.zpsm,
    };
    // Same origin and half-pixel placement as native_record/native_mesh_vertex.
    let xy = first.constants.mesh_offset;
    let centre = [
        snapshot.cx - xy[0] / 16. + 0.5 - p.display[3] as f32,
        snapshot.cy - xy[1] / 16. + 0.5 - p.display[4] as f32,
    ];
    let mut camera = Camera::project(serial, snapshot, grid, centre)?;
    if let Some((_, old)) = previous.filter(|(g, _)| *g == grid) {
        camera.follow(old);
    }
    HISTORY.set(Some((grid, camera)));
    let [w, h] = color.size.map(|x| x as f32);
    // Interlaced frame mode duplicates each target row during scanout.
    let lines = if grid.doubled { 2. } else { 1. };
    let offset = [2. * camera.jitter[0] / w, -2. * camera.jitter[1] / (h * lines)];
    Some(Scene { target, boundary, offset })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRID: Grid = Grid { size: [640, 448], scale: 2, doubled: true, zpsm: 0x31 };

    fn race() -> Snapshot {
        Snapshot {
            right: [1., 0., 0.], down: [0., 0., -1.], forward: [0., 1., 0.],
            fx: 320., fy: 112., depth_a: -1024.0625, depth_b: 16778240.,
            ..Snapshot::default()
        }
    }

    fn project(s: Snapshot, serial: u64) -> Camera {
        Camera::project(serial, s, GRID, [320., 112.]).unwrap()
    }

    fn transform(m: Mat, v: [f32; 4]) -> [f32; 4] {
        std::array::from_fn(|i| (0..4).map(|k| m[k * 4 + i] * v[k]).sum())
    }

    #[test]
    fn reversed_depth_and_interlaced_vertical_fov() {
        let c = project(race(), 1);
        assert!((c.fov_y - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(c.up, [0., 0., 1.]);
        let near = transform(c.view_to_clip, [1., 1., c.near, 1.]);
        assert_eq!(&near[..2], &[1., 1.]);
        assert!((near[2] - 1.).abs() < 2e-7);
        let far = transform(c.view_to_clip, [0., 0., c.far, 1.]);
        assert!(far[2].abs() < 1e-5);
        let z32 = Camera::project(1, race(), Grid { zpsm: 0x30, ..GRID }, [320., 112.]).unwrap();
        assert_eq!(z32.view_to_clip[14] * 256., c.view_to_clip[14]);
    }

    #[test]
    fn current_to_previous_with_yaw_translation_zoom_and_off_centre_projection() {
        let old = project(race(), 30);
        let (sin, cos) = 0.1f32.sin_cos();
        let s = Snapshot {
            right: [cos, -sin, 0.], forward: [sin, cos, 0.], neg_position: [-2., -1., -3.],
            fx: 340., fy: 118., ..race()
        };
        let mut now = Camera::project(31, s, GRID, [315., 110.]).unwrap();
        now.follow(old);
        assert!(!now.reset);
        // A static world point at (4, 11, 6) seen from both eyes.
        let here = transform(now.view_to_clip, [2. * cos - 10. * sin, 3., 2. * sin + 10. * cos, 1.]);
        let there = transform(old.view_to_clip, [4., 6., 11., 1.]);
        let mapped = transform(now.clip_to_prev, here);
        for i in 0..4 {
            assert!((mapped[i] - there[i]).abs() < 3e-5, "{mapped:?} vs {there:?}");
        }
    }

    #[test]
    fn no_jitter_in_motion_and_no_history_across_cuts() {
        let old = project(race(), 3);
        let mut now = project(race(), 4);
        now.follow(old);
        assert_ne!(now.jitter, old.jitter);
        assert!(!now.reset);
        for (actual, expected) in now.clip_to_prev.into_iter().zip(IDENTITY) {
            assert!((actual - expected).abs() < 1e-6);
        }
        for mut cut in [
            project(race(), 5),
            project(Snapshot { neg_position: [200., 0., 0.], ..race() }, 4),
            project(Snapshot { fx: 640., ..race() }, 4),
            project(Snapshot { right: [-1., 0., 0.], forward: [0., -1., 0.], ..race() }, 4),
        ] {
            cut.follow(old);
            assert!(cut.reset);
            assert_eq!(cut.clip_to_prev, IDENTITY);
        }
        for invalid in [Snapshot::default(), Snapshot { fx: f32::NAN, ..race() },
                        Snapshot { forward: race().right, ..race() }] {
            assert!(Camera::project(4, invalid, GRID, [320., 112.]).is_none());
        }
    }

    #[test]
    fn only_tested_geometry_before_the_hud_moves() {
        let scene = Scene { target: 2, boundary: 5, offset: [0.0001, -0.0002] };
        for (i, target, depth_key, shifted) in [
            (0, 2, 13, false), (1, 2, 14, true), (2, 3, 15, false),
            (3, 2, 11, true), (5, 2, 13, false), (6, 2, 14, false),
        ] {
            // The ABI command consists of numeric fields and nullable raw pointers.
            let mut k: DhdrCommand = unsafe { std::mem::zeroed() };
            k.target = target;
            k.depth_key = depth_key;
            let mut c = k.constants;
            scene.jitter_draw(i, &k, &mut c);
            assert_eq!([c.fog[3], c.mesh_fog[3]], if shifted { scene.offset } else { [0.; 2] });
        }
    }
}
