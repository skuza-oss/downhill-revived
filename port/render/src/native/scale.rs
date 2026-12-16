//! Resolution scale codes (finding 287), as `port/gs/native_scale.h` makes them: 1 to 8 for the
//! whole scales, [`QUARTERS`] | q for a fractional one of q quarters (1.25x is 5, 1.5x 6, 1.75x 7).
//! A surface's `scale` and the picture's are codes. A whole scale's code is its number and every
//! function here gives what the integer arithmetic before it gave, so 1x to 8x draw the same pixels.
//!
//! At a fractional scale GS pixel x starts at texture pixel floor((x * q + 1) / 4): the first pixel
//! whose centre is at or past x * q / 4, where draws put the GS pixel's edge (native.wgsl:
//! `target_size` is the texture's size over the factor), so a GS pixel's texture pixels are the
//! ones the rasteriser gives it. Each GS pixel is one or two whole texture pixels, so copies,
//! reads and the scanout keep whole pixels.

/// A fractional scale's flag in a code.
pub const QUARTERS: u32 = 0x100;

/// A draw's `scale` constant whose three bytes count quarters (native.wgsl `scale_quarters`): set
/// when the target's or the texture's scale is fractional. Without it the bytes are whole scales.
pub const DRAW_QUARTERS: u32 = 1 << 24;

/// Whether the code is a whole scale (1x to 8x, or 0 for none).
pub fn whole(code: u32) -> bool {
    code & QUARTERS == 0
}

/// The code's scale in quarters: four times a whole scale.
pub fn quarters(code: u32) -> u32 {
    if whole(code) { code.wrapping_mul(4) } else { code & 0xFF }
}

/// The code's scale as a factor (1.5 for 1.5x).
pub fn factor(code: u32) -> f32 {
    if whole(code) { code as f32 } else { (code & 0xFF) as f32 / 4.0 }
}

/// GS pixel coordinate `gs` in texture pixels: `(gs as u32).wrapping_mul(scale)` for a whole scale
/// (the arithmetic before fractional scales), floor((gs * q + 1) / 4) else.
pub fn px(gs: i32, code: u32) -> u32 {
    px_i(gs, code) as u32
}

/// `px` as a signed number: `gs.wrapping_mul(scale)` for a whole scale.
pub fn px_i(gs: i32, code: u32) -> i32 {
    if whole(code) {
        gs.wrapping_mul(code as i32)
    } else {
        (gs as i64 * (code & 0xFF) as i64 + 1).div_euclid(4) as i32
    }
}

/// The whole GS pixels `px` texture pixels hold: px / scale, floor(px * 4 / q) (exact for the sizes
/// `px` gives a multiple of 4 GS pixels, as surfaces' are). 0 for code 0.
pub fn gs(px: u32, code: u32) -> u32 {
    let q = quarters(code);
    if q == 0 {
        0
    } else if whole(code) {
        px / code
    } else {
        (px as u64 * 4 / q as u64) as u32
    }
}

/// The texture pixels of GS pixels `gs .. gs + n`: their first one and how many.
pub fn span(gs: i32, n: i32, code: u32) -> (u32, u32) {
    let start = px(gs, code);
    (start, px(gs.wrapping_add(n), code).wrapping_sub(start))
}

/// Whether moving by `d` GS pixels moves every GS pixel's texels by the same whole number of texels
/// (always at a whole scale; at q quarters when d * q is a multiple of 4), so a copy between
/// such places is a texel copy.
pub fn same_texels(d: i32, code: u32) -> bool {
    whole(code) || (d as i64 * quarters(code) as i64).rem_euclid(4) == 0
}

/// A draw's `scale` constant (native.wgsl `Native::scale`) for target code `t` and texture code
/// `s`: target | texture << 8 | sampled << 16 (the sampled scale, the smaller one), as whole
/// scales when both are whole, else in quarters with [`DRAW_QUARTERS`].
pub fn draw_word(t: u32, s: u32) -> u32 {
    if whole(t) && whole(s) {
        t | s << 8 | s.min(t) << 16
    } else {
        let (qt, qs) = (quarters(t), quarters(s));
        qt | qs << 8 | qs.min(qt) << 16 | DRAW_QUARTERS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q125: u32 = QUARTERS | 5;
    const Q15: u32 = QUARTERS | 6;
    const Q175: u32 = QUARTERS | 7;

    #[test]
    fn whole_scales_keep_their_arithmetic() {
        for s in 1..=8u32 {
            assert!(whole(s));
            assert_eq!(quarters(s), 4 * s);
            assert_eq!(factor(s), s as f32);
            for x in [-3i32, 0, 1, 7, 63, 640, 2047, 2048] {
                assert_eq!(px(x, s), (x as u32).wrapping_mul(s));
                assert_eq!(px_i(x, s), x.wrapping_mul(s as i32));
            }
            for p in [0u32, 1, 63, 640, 1280, 16384] {
                assert_eq!(gs(p, s), p / s);
            }
            for t in 1..=8u32 {
                assert_eq!(draw_word(t, s), t | s << 8 | s.min(t) << 16);
            }
        }
        assert_eq!(gs(100, 0), 0);
    }

    #[test]
    fn fractional_pixels() {
        assert_eq!(factor(Q125), 1.25);
        assert_eq!(factor(Q15), 1.5);
        assert_eq!(factor(Q175), 1.75);
        // GS pixel starts: one or two texture pixels each
        let starts = |code| (0..8).map(|x| px(x, code)).collect::<Vec<u32>>();
        assert_eq!(starts(Q125), [0, 1, 2, 4, 5, 6, 7, 9]);
        assert_eq!(starts(Q15), [0, 1, 3, 4, 6, 7, 9, 10]);
        assert_eq!(starts(Q175), [0, 2, 3, 5, 7, 9, 10, 12]);
        assert_eq!(px(640, Q125), 800);
        assert_eq!(px(640, Q15), 960);
        assert_eq!(px(640, Q175), 1120);
        assert_eq!(px(2048, Q175), 3584);
        assert_eq!(px_i(-1, Q15), -2); // floor, not truncation
        assert_eq!(gs(960, Q15), 640);
        assert_eq!(gs(961, Q15), 640);
        assert_eq!(gs(1120, Q175), 640);
        for code in [Q125, Q15, Q175] {
            let f = factor(code) as f64;
            for x in 0..2048 {
                // at least one texture pixel and at most two
                let (start, n) = span(x, 1, code);
                assert!((1..=2).contains(&n), "{code:#x} {x}");
                // the rasteriser's: each of them has its centre inside the GS pixel's edges
                for p in start..start + n {
                    assert_eq!(((p as f64 + 0.5) / f).floor() as i32, x, "{code:#x} {x} {p}");
                }
            }
            // a surface's size (64-pixel steps) holds as many GS pixels as were asked for
            for want in (64..=2048).step_by(64) {
                assert_eq!(gs(px(want, code), code), want as u32);
            }
        }
    }

    #[test]
    fn texel_copies() {
        for s in 1..=8 {
            assert!(same_texels(3, s));
        }
        assert!(same_texels(2, Q15) && same_texels(-2, Q15) && !same_texels(1, Q15));
        assert!(same_texels(4, Q125) && !same_texels(2, Q125) && !same_texels(2, Q175));
        // what it promises: the spans line up texel for texel
        for code in [Q125, Q15, Q175] {
            for d in -8i32..8 {
                if same_texels(d, code) {
                    for x in 0..64 {
                        assert_eq!(px_i(x + d, code) - px_i(x, code), d * quarters(code) as i32 / 4);
                    }
                }
            }
        }
    }

    #[test]
    fn draw_words() {
        // a 1x texture into a 1.5x target: quarters, the sampled scale 1x (4)
        assert_eq!(draw_word(Q15, 1), 6 | 4 << 8 | 4 << 16 | DRAW_QUARTERS);
        // a 1.5x frame read by a 1x draw (the shadow's blur): sampled at 1x
        assert_eq!(draw_word(1, Q15), 4 | 6 << 8 | 4 << 16 | DRAW_QUARTERS);
        assert_eq!(draw_word(Q175, Q175), 7 | 7 << 8 | 7 << 16 | DRAW_QUARTERS);
    }
}
