# 285: NVIDIA Reflex and chase-camera Frame Warp

Status: current
Checked: 2026-12-22

Public builds offer Reflex and Boost. Only experimental builds with `reflex2` offer Frame Warp and reach (finding 298).

Branch `feat/graphics-controls` from `main` 15f0cccc, started 2026-12-16. Adapted from a2d09ae9.

## Goal and acceptance

Windows native DX12 players can choose Reflex or Boost and opt into a bounded
camera correction. No separate installer, no change to EE data or network packets.
Run `python tools/check.py port`, compare boot and race with state_trace_run.py
and state_diff.py, then run a paced single-player race on RTX. Check dhd.log for
NVAPI and a successful NGX evaluation. A driver accepting a call does not measure
input-to-photon latency.

## Progress

- [x] 2026-12-15: launcher settings and verified runtime acquisition. The launcher's
  ignored runtime_roundtrip test fetches the release, verifies the pin and checks
  that a second launch leaves the file alone.
- [x] 2026-12-15: Windows pacing, frame markers, view snapshots and NGX integration.
- [x] 2026-12-15: verified camera direction, resize, missing-runtime fallback and a live race.
- [x] 2026-12-16: the race HUD stays still. Players saw the gauges, the centred markers and the
  race text move with a turn: only a feathered border was kept. The renderer now finds the HUD
  in the GS draws and warps the scene without it (below, "The HUD").

## Decisions

- Adapted NVAPI structures and NGX parameter ABI, layout probe and latewarp
  feature bindings from VODKA larp-gpu (reflex.rs, dlss.rs and framewarp.rs,
  be43410, GPL-3.0-or-later). Its get-runtimes.ps1 supplies the NVIDIA 310.7 pin.
  [NVIDIA's overview](https://www.nvidia.com/en-us/geforce/news/reflex-2-even-lower-latency-gameplay-with-frame-warp/)
  describes the late camera update. The
  [Reflex integration guide](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideReflex.md)
  describes the sleep and marker sequence. We call the installed driver's NVAPI.
- The existing just-in-time wait stays in charge of the game's clock. Sleep just
  before pad_refresh. Match simulation, render and present by the input timestamp
  the picture already carries. Skip deterministic, headless and interpolated runs.
- Use view zero's forward row (0023CB00, 0023D460) and focal scales (0023D8D8,
  00222170) only in a single-view race. Extrapolate consistent yaw for less than
  a frame. At display acquisition, use the next actual view if already available.
  Reject cuts, reversals, gaps and stops. Rotation only, so the NGX
  depth plane can be constant. The native view changes only during presentation.
- The launcher downloads only after opt-in, to a versioned folder under the
  game's data directory. Both sides verify the digest. Refusal leaves normal
  presentation available. No NVIDIA binary in the tree.

## Surprises

The right stick pedals and brakes. There is no separate mouse-look sample to
apply as in VODKA. HUD geometry is baked into GS scanout. The first version kept
only a feathered border unwarped, so the speedometer's inner part, the centred
markers and the race text moved with every turn.

wgpu 29 requires a separate raw encoder. Submit the tracked resource
transitions and the NGX command list in order before compositing. NGX could
initialize but failed feature creation with 0xbad0000b when given a verbatim
Windows path. The same directory with an ordinary absolute path worked.

## The HUD

A GS dump of the `race` recipe at field 4200 (`DHD_GS_CAPTURE_FRAME`, hidden desktop,
`gs_census.py` with a per-draw listing; kept outside the tree) shows each field's frame (FBP 038
or 070, CT24, Z24) drawn in three parts:

1. a full-frame clear sprite, depth test off;
2. the scene: sky, track, riders, the projected shadow, rain and flare sprites, every draw
   depth-tested (ZTST GEQUAL or GREATER);
3. the HUD: the track bar, the speedometer and the place (PATH1 triangle strips, finding 056's 3D
   pieces), then the font engine's text (PATH3 sprites), every draw with ZTST ALWAYS (and Z writes).

The 64x64 shadow targets (FBP 1FC) draw with ALWAYS too, but no display shows them.

`port/render/src/native/hud.rs` follows this per colour surface. The first draw writing colour
with the depth test off (ZTE off or ZTST ALWAYS) after a depth-tested one, on a surface the
display has shown, is the HUD boundary. There the surface is copied to a texture of its own (one
copy of the target, no wait). Z-only and alpha-only draws do not count. Only the first boundary of
a surface in a picture counts. Anything drawn after it stays unwarped, including a late effect.
At scanout the copy goes through the same
12 display words as the picture, so it lines up at every resolution scale (fractional ones too),
interlace and offset.

Frame Warp now hands NGX the copy, the scene alone, as `Latewarp.HudlessColor`. The composite
(`reflex/composite.wgsl`) compares the shown picture with the copy pixel by pixel. Wherever any
colour channel differs by at least one 8-bit step, and one pixel around it, the picture's own
value is kept. That covers gauges, text, centred messages and markers, whatever their place,
shape or size. Elsewhere the warped scene is shown. A band of 3.5 percent of the width at the left
and right eases back to the picture, where a turn uncovers pixels nobody drew. The old top and
bottom bands are gone. A picture whose shown surface has no boundary since its last scene is not
warped at all. With Frame Warp off nothing is tracked, copied
or scanned twice. Markers, pacing and the picture's timing are unchanged.

With Sharp scaling, switching from direct scanout on a straight to a copied picture in a turn
could make the HUD shimmer at small window sizes. The two paths can select different rows when
a sample falls exactly halfway between texels. While Frame Warp has a valid HUD snapshot, Sharp
now samples the copied picture on both straights and turns. NGX still runs only when the camera
needs correction. Smooth scaling and the path with Frame Warp off are unchanged.

Limits: the scene under a translucent HUD panel stays unwarped with the panel, so its edge
shows a seam of up to the warp's shift (at most about 2 percent of the width at the 1.9 degree
reach). A full-screen overlay drawn after the scene (a fade or flash) keeps the whole picture
unwarped for that picture. A world marker drawn depth-tested inside the scene would move with
the scene, which is where it belongs. None was seen in the capture.

## Result

The renderer test `gpu_turn_keeps_hud_and_moves_scene` checks both NVAPI modes
and uses NGX on a synthetic two-color frame at two sizes. On an RTX 3070,
positive and negative 0.02 radian turns moved the center edge by 8 pixels
at width 640 and 16 pixels at 1280. Since the HUD work it draws a HUD over that scene: a
centred marker across the split, race text in a corner and a translucent side panel. Every HUD
pixel must come back byte for byte while the edge above and below the marker moves. On the RTX
3070 on 2026-12-16 every HUD pixel was identical at both sizes and both turns, and the edge moved
8 pixels at 640 and 16 at 1280, as before.
`native::hud`'s unit tests check the boundary rule in the capture's order.
For a repeat, set DHD_DATA_DIR to the data folder from a launcher run with
Frame Warp enabled, then run
`python port/tools/rustgs.py test -- --lib reflex:: -- --include-ignored --test-threads=1`.
Use `DHD_NGX_LOG=1` only for driver diagnostics.

In a live Direct3D 12 race at 1.5x with Boost, Frame Warp, 16x anisotropic filtering and
anti-aliasing off, nine paired frames showed active scene correction. All 97,398 sampled HUD
pixels matched between the two images in each pair, counting 15,525 on the PUNCH panel, 55,728
on the speed display and 26,145 on the place digits across the nine pairs. In the background,
204,816 of 209,979 sampled pixels changed. The live comparison did not verify a moving centred
race marker. Only the synthetic test covered a centred marker.

The Sharp regression test used a 256 by 224 window and 4x resolution. Before the fix, 60 of
192 pixels in a 24 by 8 speed display sample differed from an unwarped, copied reference on
61 of 93 visible frames. After the fix all 18,048 sampled pixels matched across 94 visible
frames. The comparison excluded three fade frames. NGX ran at 2048 by 1792.

A second check with Sharp at 1.5x, 16x anisotropic filtering and anti-aliasing off captured 29
raw and presented pairs. In seven active turns at 768 by 672 all 75,754 sampled HUD pixels
matched (12,075 on PUNCH, 43,344 on the speed display and 20,335 on the place digits), while
158,936 of 163,317 sampled background pixels changed.

## Earlier checks before HUD separation

A launcher `--play` race with Boost and Frame Warp enabled confirmed matching
input, submit and present IDs and a successful NGX evaluation at 1024 by 896
during race phase 3. The 60 fps run displayed 59.8 fps over fields 3700 to
4250. With no runtime file, a direct game launch logged the missing runtime,
kept Reflex On and presented the menu successfully. This is a functional
check only. End-to-end latency and visual quality across tracks remain unmeasured.

The deterministic playtest build matched the previous executable on all
600 boot fields and all 5000 race fields with state_diff.py. Deterministic
traces skip driver pacing. They check the unchanged game path, while the
paced test exercises the optional renderer.
