# 290: anti-aliasing and anisotropic filtering

Status: current
Checked: 2026-12-22

Branch `feat/graphics-controls` from `main` 15f0cccc, started 2026-12-16.

## Goal and acceptance

Issues #33 and #133 request smoother edges and clearer textures. Keep the default
picture and the Exact GS reads unchanged. With a native GPU, run
`python port/tools/rustgs.py test -- --lib native::aa:: -- --include-ignored --nocapture --test-threads=1`.
It must validate all stages and lookup sizes, then read back an oblique black/white
edge with intermediate shades along the edge and unchanged flat areas for each filter.
Run `python tools/check.py port` for the renderer, including the ordinary presentation path.

## Progress

- [x] 2026-12-16: Add opt-in FXAA, SMAA 1x and anisotropic texture filtering.
- [x] Add shader validation, lookup checks and a GPU readback test.

## Decisions

- The native renderer presents into a window-sized texture only when AA is requested.
  The normal direct scanout, materialized picture and Frame Warp paths all feed this
  pass. Touch buttons, counters and later overlays stay sharp. The game's own text and
  HUD share its picture and are filtered with it. AA off allocates no new GPU objects.
  A failed AA allocation or validation logs the error and disables AA for the session.
- FXAA is an original WGSL implementation of the directional filter described in
  [Filtering Approaches for Real-Time Anti-Aliasing](https://iryoku.com/aacourse/downloads/Filtering-Approaches-for-Real-Time-Anti-Aliasing.pdf).
  SMAA is the three-pass spatial algorithm with luma edge detection, diagonal searches
  and corner handling. Its WGSL and two lookup tables come from
  [shaders-smaa at 677b0f0](https://github.com/dmnsgn/shaders-smaa/tree/677b0f0fad4fa105f64011223d93865da0ff1500)
  under MIT. The license accompanies the files and the release notices. The shaders
  use global textures to avoid the Mali compiler failure in finding 153. Only SMAA 1x
  is built. No depth, motion vectors or frame history are required.
- The game stores decoded textures as packed unsigned words. Filtering those requires
  manual bilinear taps along the major axis of the projected texel footprint, retaining
  GS address modes. A draw specialization caps samples at 2, 4, 8 or 16. Sprites and
  point-filtered draws keep their original sampling. The selected cap also applies to
  the HD texture pack's trilinear samplers. Off retains the pack's prior 16x default.
- Read the settings at renderer startup. The browser and Exact renderer do not offer
  these enhancements.

The in-game Graphics tab fits ten rows between its tabs and legend. On hosts with both filters,
the existing Scaling control moves to Display. With ten value rows the Performance heading is
omitted. Performance Mode and the three individual effects remain available. A host check using
the actual choices, row builder and spacing arithmetic placed the first and last row centres at
76 and 166 for the desktop and phone Graphics tabs. The browser keeps its nine rows.

## Surprises

The two gradients of a sloping surface can have the same length. Using only the
longer gradient misses those surfaces. The shader uses the principal axis and the
ratio of the two singular values, with a one-texel floor on the minor axis.

## Result

Both focused tests passed on an RTX 3070 with DX12. A 128 by 64 diagonal edge
produced 127 mixed pixels with FXAA and 85 with SMAA. The flat regions stayed
unchanged. Device cost varies with output size for AA and the texture footprint
for anisotropy.
