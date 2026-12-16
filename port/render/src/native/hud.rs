//! Frame Warp's HUD (finding 285): the scene without its HUD, for the warp, and only while Frame
//! Warp may run (Windows NVIDIA DX12, opted in).
//!
//! The race HUD is drawn into the frame itself: the speedometer, the track bar and the place
//! (3D pieces in front of the camera, finding 056), the font engine's text (speed, times, PUNCH,
//! centred race messages) and the 2D markers. A race capture (field 4200 of the `race` recipe)
//! shows the frame cleared, then the scene, every draw depth-tested (GEQUAL, GREATER), then the
//! HUD, every draw with the depth test off (ZTE off or ZTST ALWAYS). So the HUD begins at the first
//! colour draw with the depth test off after a depth-tested one, on a surface the display shows.
//! There the frame is copied (`snapshot`): its scene without the HUD. At the scanout that copy is
//! scanned out as the picture is (`scan_out`); the warp moves it and keeps the picture's own
//! pixels wherever they differ from it (reflex/composite.wgsl). Both are pixels of the surface at
//! its own scale, so the mask needs no layout and holds at any resolution or scale.
//!
//! Only the first boundary of a surface in a picture counts: anything drawn after it is kept
//! unwarped (a late effect stays still, never the HUD moves). A shown surface with no boundary
//! since its last depth-tested draw has no copy, and the picture is not warped.
use crate::device::Gpu;
use crate::native::arenas::Arenas;
use crate::native::scanout::{Display, ScanoutObjects};

/// What one colour surface's drawing has reached.
#[derive(Default)]
struct State {
    /// Depth-tested colour drawing since the last boundary.
    scene: bool,
    /// `copy` holds the surface's scene under the HUD drawn on it since.
    valid: bool,
    /// The picture (`Hud::serial`) that took the copy.
    taken: u64,
    copy: Option<(wgpu::Texture, wgpu::TextureView)>,
    // The last tested draw's Z attachment, not the HUD's (which can be absent).
    #[cfg(all(windows, feature = "native"))]
    depth_slot: Option<usize>,
    #[cfg(all(windows, feature = "native"))]
    depth: crate::dlss::guides::Capture,
}

impl State {
    /// A colour draw on the surface in picture `serial`: true at the HUD boundary (copy now).
    fn draw(&mut self, tested: bool, serial: u64) -> bool {
        if tested {
            // A new scene, unless it is drawn after this picture's boundary (kept unwarped then).
            if self.taken != serial {
                self.valid = false;
            }
            self.scene = true;
            return false;
        }
        let boundary = self.scene && self.taken != serial;
        self.scene = false;
        boundary
    }
}

pub struct Hud {
    on: bool,
    serial: u64,
    /// Surfaces the display showed lately (bit per index): only those are copied.
    shown: u64,
    states: Vec<State>,
    /// The copy scanned out as the picture: the warp's input.
    display: Display,
    ready: bool,
    found: bool,
    #[cfg(all(windows, feature = "native"))]
    shown_depth: Option<(usize, u32, [u32; 12])>,
}

impl Default for Hud {
    fn default() -> Hud {
        Hud::new()
    }
}

/// Whether Frame Warp can run (its runtime is ready): then pictures track their HUD.
fn wanted() -> bool {
    #[cfg(all(windows, feature = "native"))]
    return crate::reflex::hud_wanted() || crate::dlss::hud_wanted();
    #[cfg(not(all(windows, feature = "native")))]
    false
}

impl Hud {
    pub fn new() -> Hud {
        Hud { on: false, serial: 0, shown: 0, states: Vec::new(), display: Display::new(), ready: false, found: false,
              #[cfg(all(windows, feature = "native"))]
              shown_depth: None }
    }

    /// A picture begins; `display_surface` is the surface it will show (or < 0).
    pub fn begin(&mut self, display_surface: i32) {
        self.on = wanted();
        if !self.on {
            if !self.states.is_empty() {
                *self = Hud::new();
            }
            return;
        }
        self.serial += 1;
        if (0..64).contains(&display_surface) {
            self.shown |= 1 << display_surface;
        }
    }

    #[cfg(all(windows, feature = "native"))]
    pub(crate) fn was_shown(&self, target: usize) -> bool {
        self.on && target < 64 && self.shown >> target & 1 != 0
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// A colour draw on surface `target`, before it is recorded: true when the frame must be copied
    /// now (`snapshot`). `depth_key` and `color_mask` as `DhdrCommand`'s.
    pub fn draw(&mut self, target: usize, depth_key: u8, color_mask: u8, _depth: i16) -> bool {
        if !self.on || target >= 64 || color_mask & 7 == 0 {
            return false;
        }
        // Depth-tested: a depth surface and a test other than ALWAYS (native_core.inc's depth_key).
        let tested = depth_key & 8 != 0 && depth_key & 3 >= 2;
        if self.states.len() <= target {
            self.states.resize_with(target + 1, State::default);
        }
        #[cfg(all(windows, feature = "native"))]
        if tested {
            self.states[target].depth_slot = usize::try_from(_depth).ok();
        }
        self.states[target].draw(tested, self.serial) && self.shown >> target & 1 != 0
    }

    /// Take Z before the HUD can write it. A double-buffered colour surface may be
    /// displayed after a later picture has already reused its Z attachment.
    #[cfg(all(windows, feature = "native"))]
    pub fn snapshot_depth(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: usize,
                          surfaces: &crate::native::surfaces::Surfaces, size: wgpu::Extent3d) {
        let s = &mut self.states[target];
        let z = s.depth_slot.and_then(|slot| surfaces.get(slot)).and_then(|z| z.texture.as_ref());
        s.depth.record(gpu, encoder, z, size);
    }

    #[cfg(all(windows, feature = "native"))]
    pub(crate) fn guide_source(&self) -> Option<(&crate::dlss::guides::Capture, u32, [u32; 12])> {
        let (target, scale, words) = self.shown_depth?;
        self.ready.then_some((&self.states.get(target)?.depth, scale, words))
    }

    /// The HUD boundary on surface `target`: its texture copied (no pass may be open).
    pub fn snapshot(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, target: usize, texture: &wgpu::Texture) {
        let Some(s) = self.states.get_mut(target) else { return };
        let size = texture.size();
        if s.copy.as_ref().is_none_or(|(t, _)| t.size() != size || t.format() != texture.format()) {
            let copy = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Frame Warp scene"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: texture.format(),
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = copy.create_view(&wgpu::TextureViewDescriptor::default());
            s.copy = Some((copy, view));
        }
        let (copy, _) = s.copy.as_ref().expect("copy made above");
        encoder.copy_texture_to_texture(texture.as_image_copy(), copy.as_image_copy(), size);
        s.valid = true;
        s.taken = self.serial;
        if !self.found {
            self.found = true;
            crate::host::log("Frame Warp: race HUD found, kept unwarped");
        }
    }

    /// The picture shows nothing of a surface (a movie, the display off): no warp input.
    pub fn hide(&mut self) {
        self.ready = false;
    }

    /// The picture's scanout of `surface` (its texture of `size`, at `scale`, through `words`):
    /// its copy scanned out the same way, when it has one of this texture. Recorded into
    /// `encoder` after the picture's own scanout.
    #[allow(clippy::too_many_arguments)]
    pub fn scan_out(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, arenas: &mut Arenas,
                    o: &ScanoutObjects, uniform_layout: &wgpu::BindGroupLayout, surface: i32, size: wgpu::Extent3d,
                    scale: u32, words: &[u32; 12]) {
        self.ready = false;
        if !self.on {
            return;
        }
        let Some(s) = usize::try_from(surface).ok().and_then(|i| self.states.get(i)) else { return };
        let Some((_, view)) = s.copy.as_ref().filter(|(t, _)| s.valid && t.size() == size) else { return };
        if self.display.scanout(gpu, encoder, arenas, o, view, scale, words) {
            // The copy is taken again by a later picture: never present it in place.
            self.display.materialize(gpu, encoder, o, uniform_layout);
            #[cfg(all(windows, feature = "native"))]
            { self.shown_depth = Some((surface as usize, scale, *words)); }
            self.ready = true;
        }
    }

    /// The last shown picture's scene without its HUD (display texture pixels), or None: then it
    /// must not be warped.
    pub fn scene(&self) -> Option<&wgpu::Texture> {
        if self.ready { self.display.texture() } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The capture's order: clear (no test), scene (tested), HUD (no test), next picture again.
    #[test]
    fn the_first_untested_draw_after_the_scene_is_the_boundary() {
        let mut s = State::default();
        assert!(!s.draw(false, 1), "the clear before any scene");
        assert!(!s.draw(true, 1));
        assert!(!s.draw(true, 1));
        assert!(s.draw(false, 1), "the HUD's first draw");
        s.valid = true;
        s.taken = 1;
        assert!(!s.draw(false, 1), "the rest of the HUD");
        // Tested again in the same picture: drawn after the boundary, kept, no second copy.
        assert!(!s.draw(true, 1));
        assert!(!s.draw(false, 1));
        assert!(s.valid);
        // The next picture's scene makes the copy stale until its own boundary.
        assert!(!s.draw(false, 2), "its clear");
        assert!(!s.draw(true, 2));
        assert!(!s.valid);
        assert!(s.draw(false, 2));
    }

    #[test]
    fn only_shown_surfaces_with_colour_writes_count() {
        let mut h = Hud::new();
        h.on = true;
        h.serial = 1;
        h.shown = 1 << 3;
        // depth_key: 8 | ztst | zwrite << 2; GEQUAL is 2, ALWAYS 1.
        assert!(!h.draw(5, 8 | 2, 15, 1));
        assert!(!h.draw(5, 8 | 1 | 4, 15, 1), "a surface never shown");
        assert!(!h.draw(3, 8 | 2, 15, 1));
        assert!(!h.draw(3, 8 | 1 | 4, 8, 1), "a Z or alpha only draw");
        assert!(h.draw(3, 8 | 1 | 4, 15, 1), "ALWAYS with a Z write");
        (h.states[3].valid, h.states[3].taken) = (true, 1); // as `snapshot`
        assert!(!h.draw(3, 8 | 3, 15, 1));
        assert!(!h.draw(3, 0, 15, 1), "no depth surface: ZTE off, still this picture");
    }
}
