//! DLSS 5 Neural Rendering on the HUD-free SDR picture. The shared NGX session
//! owns the verified NVIDIA runtime, resources, queue and history (finding 293).
//!
//! Parameter names and defaults adapted from VODKA larp-gpu dlss/nr.rs and
//! nr/runtime.rs, d494eb0, GPL-3.0-or-later. VODKA credits bangforyourbuck-sudo,
//! somacoder, Git-Uzair, morphberry, Giuseppe Barchetta and Jx275.
//! Feature 18 is reserved in the public NGX headers. The community-documented
//! ABI is experimental, so require a positive answer from the installed driver.

use super::{raw, Inputs, Map};
use std::ffi::CStr;

pub(super) const FEATURE: i32 = 18;

fn supported(available: Option<i32>, needs_driver: Option<i32>, init: Option<i32>) -> bool {
    available == Some(1)
        && needs_driver.unwrap_or(0) == 0
        && init.is_none_or(|result| super::succeeded(result as u32))
}

pub(super) fn available(p: Map) -> bool {
    supported(
        p.get_i32(c"DLSSNR.Available"),
        p.get_i32(c"DLSSNR.NeedsUpdatedDriver"),
        p.get_i32(c"DLSSNR.FeatureInitResult"),
    )
}

// The model reads these at creation and again on each evaluation.
fn settings(p: Map, width: u32, height: u32) {
    p.set_u32(c"DLSSNR.Enabled", 1);
    p.set_u32(c"DLSSNR.Width", width);
    p.set_u32(c"DLSSNR.Height", height);
    p.set_f32(c"DLSSNR.Intensity", 1.0);
    p.set_u32(c"DLSSNR.Style", 0);
    p.set_f32(c"DLSSNR.LocalStructureStrength", 1.0);
    p.set_f32(c"DLSSNR.LocalToneStrength", 0.0);
    p.set_f32(c"DLSSNR.SkinStructureStrength", -1.0);
    p.set_u32(c"DLSSNR.UseAutoMask", 1);
}

pub(super) fn create(p: Map, width: u32, height: u32) {
    settings(p, width, height);
    p.set_u32(c"CreationNodeMask", 1);
    p.set_u32(c"VisibilityNodeMask", 1);
    p.set_u32(c"DLSSNR.Hint.Render.Preset", 0);
    // The HUD is composited later. Explicitly omit every optional UI plane.
    p.set_u32(c"DLSSNR.UICorrection", 1);
    for name in [
        c"DLSSNR.ControlMask",
        c"DLSSNR.UI",
        c"DLSSNR.UIAlpha",
        c"DLSSNR.Backbuffer",
    ] {
        p.set_resource(name, std::ptr::null_mut());
    }
    for name in [
        c"DLSSNR.UISubrectBaseX",
        c"DLSSNR.UISubrectBaseY",
        c"DLSSNR.UISubrectWidth",
        c"DLSSNR.UISubrectHeight",
        c"DLSSNR.UIAlphaSubrectBaseX",
        c"DLSSNR.UIAlphaSubrectBaseY",
        c"DLSSNR.UIAlphaSubrectWidth",
        c"DLSSNR.UIAlphaSubrectHeight",
        c"DLSSNR.BackbufferSubrectBaseX",
        c"DLSSNR.BackbufferSubrectBaseY",
        c"DLSSNR.BackbufferSubrectWidth",
        c"DLSSNR.BackbufferSubrectHeight",
    ] {
        p.set_u32(name, 0);
    }
}

// The guides can be smaller than the finished picture when SR ran first.
// Each is an entire texture, with origin (0, 0) in its own texel coordinates.
fn regions(
    color: [u32; 2],
    depth: [u32; 2],
    motion: [u32; 2],
    mut set: impl FnMut(&'static CStr, u32),
) {
    for (x, y, w, h, size) in [
        (
            c"DLSSNR.ColorSubrectBaseX",
            c"DLSSNR.ColorSubrectBaseY",
            c"DLSSNR.ColorSubrectWidth",
            c"DLSSNR.ColorSubrectHeight",
            color,
        ),
        (
            c"DLSSNR.OutputSubrectBaseX",
            c"DLSSNR.OutputSubrectBaseY",
            c"DLSSNR.OutputSubrectWidth",
            c"DLSSNR.OutputSubrectHeight",
            color,
        ),
        (
            c"DLSSNR.DepthSubrectBaseX",
            c"DLSSNR.DepthSubrectBaseY",
            c"DLSSNR.DepthSubrectWidth",
            c"DLSSNR.DepthSubrectHeight",
            depth,
        ),
        (
            c"DLSSNR.MVecSubrectBaseX",
            c"DLSSNR.MVecSubrectBaseY",
            c"DLSSNR.MVecSubrectWidth",
            c"DLSSNR.MVecSubrectHeight",
            motion,
        ),
    ] {
        set(x, 0);
        set(y, 0);
        set(w, size[0]);
        set(h, size[1]);
    }
}

pub(super) fn evaluate(p: Map, input: &Inputs<'_>, output: &wgpu::Texture, reset: bool) {
    let size = |t: &wgpu::Texture| [t.width(), t.height()];
    let [width, height] = size(input.color);
    debug_assert_eq!(size(output), [width, height]);
    settings(p, width, height);
    p.set_resource(c"DLSSNR.Color", raw(input.color));
    p.set_resource(c"DLSSNR.Depth", raw(input.depth));
    p.set_resource(c"DLSSNR.MVec", raw(input.motion));
    p.set_resource(c"DLSSNR.Output", raw(output));
    p.set_u32(c"DLSSNR.Reset", u32::from(reset));
    // GS depth increases toward the camera. Vectors point to the previous
    // frame and are already in render pixels, not normalised coordinates.
    p.set_u32(c"DLSSNR.DepthInverted", 1);
    p.set_f32(c"DLSSNR.MVecScaleX", 1.0);
    p.set_f32(c"DLSSNR.MVecScaleY", 1.0);
    regions(
        [width, height],
        size(input.depth),
        size(input.motion),
        |name, value| p.set_u32(name, value),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_driver_support_for_feature_18() {
        assert!(supported(Some(1), Some(0), Some(1)));
        assert!(supported(Some(1), None, None));
        assert!(!supported(None, None, None));
        assert!(!supported(Some(0), Some(0), Some(1)));
        assert!(!supported(Some(1), Some(1), Some(1)));
        for failure in [0xbad0_000cu32, 0xbad0_0001] {
            assert!(!supported(Some(1), Some(0), Some(failure as i32)));
        }
    }

    #[test]
    fn full_size_color_and_lower_resolution_guides() {
        let mut params = std::collections::HashMap::new();
        regions([1536, 1344], [768, 672], [512, 448], |key, value| {
            assert!(params.insert(key, value).is_none());
        });
        assert_eq!(params.len(), 16);
        assert_eq!(params[c"DLSSNR.ColorSubrectWidth"], 1536);
        assert_eq!(params[c"DLSSNR.OutputSubrectHeight"], 1344);
        assert_eq!(params[c"DLSSNR.DepthSubrectWidth"], 768);
        assert_eq!(params[c"DLSSNR.DepthSubrectHeight"], 672);
        assert_eq!(params[c"DLSSNR.MVecSubrectWidth"], 512);
        assert_eq!(params[c"DLSSNR.MVecSubrectHeight"], 448);
        assert_eq!(params.values().filter(|&&v| v == 0).count(), 8);
    }
}
