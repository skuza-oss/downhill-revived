# 287: fractional rendering scales

Status: current
Checked: 2026-12-22

Branch `feat/graphics-controls` from `main` 15f0cccc, started 2026-12-16.

## Goal and acceptance

The native renderer draws at 1.25x, 1.5x and 1.75x as well as 1x to 8x: `DHD_SCALE=1.25`, `1.5`
or `1.75` (dhd.ini `scale`), for GPUs where 2x is too slow and 1x too soft (a 1080p window wants
about 2.4x; a phone at 1.5x draws 56 % of 2x's pixels). Real native rendering: the frame and Z
buffers are made at that size and every draw is rasterised there, not drawn at 2x and shrunk.

Acceptance:
- 1x to 8x draw the same pixels as before: every changed computation gives the integer
  arithmetic's result for a whole scale (unit tests below; replay goldens and the state trace
  against the base build at the merge, `docs/TESTING.md`).
- `python port/tools/rustgs.py test --target x86_64-pc-windows-msvc -- --lib -- native::scale
  native::scanout native::surface_read native::init` and `-- --test native_spirv` pass;
  `python port/tools/test_runtime.py` runs `native-scale` (port/gs/test_native_scale.c).
- A race at `DHD_SCALE=1.5` shows a 960 x 672 picture (dhd.log `perf: render native scale=1.5
  picture=960x672`) with no seams, offsets or holes against 1x and 2x (owner's look, PC and phone).

The Exact renderer still uses 1x. Other fractional inputs keep their whole part, as `atoi` did.

## Progress

- [x] 2026-12-16: scale codes in C (`port/gs/native_scale.h`) and Rust
  (`port/render/src/native/scale.rs`); DHD_SCALE parsing (`native_core.inc` `native_scale_setting`,
  shared by the browser's live rescale); surface sizes, the device limit, dhd.log and perf lines;
  draws, scissors, copies, blits, imports, alpha uploads, self-sampling, conversions, the Z probe,
  EE surface reads and the scanout, native.wgsl and unit tests in Rust and C.
- [x] 2026-12-16: wired the in-game settings, the launcher and the browser status report.
- [ ] Look at 1.25x / 1.5x / 1.75x in a race and a menu on PC and a phone; replay goldens and the
  state trace at 2x against the base build.

## Decisions

- One number, the scale code: 1 to 8 for the whole scales (unchanged everywhere: ABI, logs, PC
  SETTINGS, the browser), `0x100 | q` for q quarters (1.25x = 0x105, 1.5x = 0x106, 1.75x = 0x107).
  Every surface, the picture's `scale` and `host_service_gs_scale` carry it. A plain
  quarters-everywhere unit would have changed the meaning of every integer consumer; the flag
  keeps them all valid for whole scales, and every place that computes with the scale goes
  through the helpers (`native_scale_px/gs/quarters/text`, `scale::px/px_i/gs/span/factor`).
- GS pixel x starts at texture pixel floor((x * q + 1) / 4): the first pixel whose centre is at or
  past x * q / 4. That is the rasteriser's pixel-centre rule (D3D, Vulkan, Metal and WebGPU sample
  coverage at pixel centres), so the texels copies, reads and the scanout give a GS pixel are the
  ones draws gave it. Each GS pixel is 1 or 2 whole texels (1.5x: 1, 2, 1, 2; 1.25x: 1, 1, 2, 1;
  1.75x: 2, 1, 2, 2). For a whole scale s the formula is x * s.
- Draws need no rounding: `target_size` is the texture's size over the factor, so a vertex at GS x
  lands at x * q / 4 exactly; the scissor is the pixel-start of its GS edges.
- The draw constant `Native::scale` keeps its three whole-scale bytes (target, texture, sampled) when
  both scales are whole, so whole-scale draws and their specialised pipelines (`native_texel_scale`)
  are unchanged. When either is fractional the bytes count quarters and bit 24 says so
  (`scale::draw_word`); native.wgsl's `scale_quarters()` is then true and `texel_xy_quarters` reads
  the texel under the sample's centre (area rule, floats), the sprite snap and the sampling grid
  use the factor (T / 4, E / 4). Specialised pipelines are never made for such draws (render.rs
  gates `texel_scale` on the flag), and `scale_quarters()` folds to false in them.
- Conversions and the Z probe always get the scale in quarters and read the texel at a GS
  pixel's middle, (2 g q + q) / 8, which is g * s + s / 2 for q = 4s: the same texel as before.
- The scanout's fast path takes the quarters in display word 11 (zero before, unused): the
  origin's first pixel is (o * q + 1) >> 2 and the wrap 2048 * q / 4, the same numbers for a whole
  scale. A fractional scale always takes the fast path (its sizes are far under its bound); the
  slow path stays whole-scale only.
- A same-scale COPY whose GS offset moves the texel pattern (d * q not a multiple of 4: an odd
  offset at 1.5x) is drawn through the blit (each texel from the source texel under its centre;
  through the scratch texture onto itself) instead of a texel copy that would shift by part of a
  GS pixel. Aligned copies (every offset at a whole scale) stay texel copies.
- EE surface reads (finding 250) average each GS pixel's 1-4 texels; the same rounded mean as the
  s x s blocks at a whole scale.
- The device limit (`native_scale_hold`) stays whole (at least 1); a fractional setting compares in
  quarters, so 1.75x is held to 1x only on a device whose largest texture is under 4096.
- DHD_SCALE parsing accepts any spelling of the three quarters (`1.5`, `1.50`); other fractions
  keep their whole part, as `atoi` gave; "window" still matches the window in whole steps.

## Surprises

- Another lane's anisotropic filter in `fetch_u` scaled the UV footprint by `f32(E)`; with quarter
  bytes that is 4x too large, so it now uses the same `E_factor` as the sampling grid (no change at
  whole scales).
- The Z probe (`zread.rs`, finding 097) reads native depth for the lens flare: at a fractional scale
  it reads the texel at each GS pixel's middle as at every scale, so the flare follows the same
  picture it always did; still, its answer is game state, so the state trace at the merge covers
  1.5x too, not only 2x.

## Result

The shared resolution choices include 1.25x, 1.5x and 1.75x. The game compares scale codes
in quarters and formats the number for the player. The launcher parses fractional scale reports
and keeps the GPU limit in whole steps. Both browser workers exchange integer quarter counts for
the scale statistic. Dividing by four before the status message gives the actual multiplier.
The in-game menu hides the fractional choices in Exact mode.

The C scale test covers oversized settings from 256 to 1000. Before conversion to a scale code
these saturate at 255, safely above the renderer limit, so no number typed into a settings file
can masquerade as a tagged scale. The generated settings table, the launcher's fractional
report tests and the game menu's capped and automatic scale labels were also checked.
