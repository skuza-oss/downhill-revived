//! Super Sampling feature 1. NGX parameter names and quality values adapted
//! from VODKA larp-gpu dlss.rs (GPL-3.0-or-later, finding 291).
use super::{raw, Inputs, Map};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Dlaa,
    Quality,
    Balanced,
    Performance,
    Ultra,
}

impl Mode {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_lowercase().as_str() {
            "dlaa" => Self::Dlaa,
            "quality" => Self::Quality,
            "balanced" => Self::Balanced,
            "performance" => Self::Performance,
            "ultra" => Self::Ultra,
            _ => return None,
        })
    }

    pub fn input(self, output: [u32; 2]) -> [u32; 2] {
        let (n, d) = match self {
            Self::Dlaa => (1, 1),
            Self::Quality => (2, 3),
            Self::Balanced => (58, 100),
            Self::Performance => (1, 2),
            Self::Ultra => (1, 3),
        };
        output.map(|v| ((v.saturating_mul(n).saturating_add(d / 2)) / d).max(1))
    }

    pub fn create(self, p: Map, [w, h]: [u32; 2], [ow, oh]: [u32; 2]) {
        let quality = match self {
            Self::Dlaa => 5,
            Self::Quality => 2,
            Self::Balanced => 1,
            Self::Performance => 0,
            Self::Ultra => 3,
        };
        p.set_u32(c"CreationNodeMask", 1);
        p.set_u32(c"VisibilityNodeMask", 1);
        p.set_u32(c"Width", w);
        p.set_u32(c"Height", h);
        p.set_u32(c"OutWidth", ow);
        p.set_u32(c"OutHeight", oh);
        p.set_i32(c"PerfQualityValue", quality);
        // SDR, motion at input resolution without jitter, reversed depth, auto exposure.
        p.set_i32(c"DLSS.Feature.Create.Flags", (1 << 1) | (1 << 3) | (1 << 6));
        p.set_i32(c"DLSS.Enable.Output.Subrects", 0);
        p.set_i32(c"FreeMemOnReleaseFeature", 1);
    }
}

pub(super) fn evaluate(p: Map, input: &Inputs<'_>, output: &wgpu::Texture, reset: bool, ms: f32) {
    p.set_resource(c"Color", raw(input.color));
    p.set_resource(c"Depth", raw(input.depth));
    p.set_resource(c"MotionVectors", raw(input.motion));
    p.set_resource(c"Output", raw(output));
    p.set_resource(c"ExposureTexture", std::ptr::null_mut());
    p.set_f32(c"Jitter.Offset.X", input.jitter[0]);
    p.set_f32(c"Jitter.Offset.Y", input.jitter[1]);
    p.set_f32(c"MV.Scale.X", 1.);
    p.set_f32(c"MV.Scale.Y", 1.);
    p.set_i32(c"Reset", i32::from(reset));
    p.set_f32(c"Sharpness", 0.);
    p.set_u32(c"DLSS.Render.Subrect.Dimensions.Width", input.color.width());
    p.set_u32(
        c"DLSS.Render.Subrect.Dimensions.Height",
        input.color.height(),
    );
    p.set_f32(c"DLSS.Pre.Exposure", 1.);
    p.set_f32(c"DLSS.Exposure.Scale", 1.);
    p.set_f32(c"FrameTimeDeltaInMsec", ms);
}

#[cfg(test)]
mod tests {
    use super::Mode;
    #[test]
    fn modes_size_the_viewport_not_the_backbuffer_or_the_gs_surface() {
        for (name, input) in [
            ("dlaa", [1920, 1080]),
            ("quality", [1280, 720]),
            ("balanced", [1114, 626]),
            ("performance", [960, 540]),
            ("ultra", [640, 360]),
        ] {
            let mode = Mode::parse(name).unwrap();
            assert_eq!(mode.input([1920, 1080]), input);
            assert_eq!(mode.input([1, 1]), [1, 1]);
        }
        assert_eq!(Mode::parse("DLAA"), Some(Mode::Dlaa));
        assert_eq!(Mode::Quality.input([1440, 1080]), [960, 720]);
        assert_eq!(Mode::Dlaa.input([801, 603]), [801, 603]);
        for key in ["off", "", "auto", "1"] {
            assert!(Mode::parse(key).is_none());
        }
    }
}
