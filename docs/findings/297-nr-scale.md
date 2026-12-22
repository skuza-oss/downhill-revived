# 297: Independent model resolution for community Neural Rendering

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` at 32da814a, started 2026-12-16.

## Goal and acceptance

Let a player lower the cost of community Neural Rendering without changing the
game's render resolution, DLSS preset or display resolution. Show the control
only for the Windows native DX12 community path with NR enabled (findings 293
and 295). Keep existing settings at 100%. Leave the signed NVIDIA path unchanged.

Run `node port/launcher/test_launcher_ui.js`, `node port/launcher/test_handoff.js`,
the launcher Rust tests and `python tools/check.py docs`. Check that the selected
value reaches the private copy of OptiScaler.ini and that the game still owns
Frame Generation. For a live race, compare the model dimensions in OptiScaler.log
with the DLSS input and output in dhd.log. A successful initialization alone
does not show that a frame was processed.

## Progress

- [x] 2026-12-16: Check the published package's supported model sizes and placement.
- [x] 2026-12-16: Add the setting, capability check, private configuration and launcher controls.

## Decisions

- `dlss_nr_scale` (`DHD_DLSS_NR_SCALE`) accepts `auto`, `1` (default), `0.75`,
  `0.666667`, `0.5`, `0.375` and `0.25`. Each number scales both axes of the
  picture entering DLSS. At 1920x1080 DLAA, 50% uses a 960x540 model. With
  Quality at the same output, a 1280x720 input gives a 640x360 model at 50%.
  The smaller model uses a quarter of the pixels in either case. Total frame
  time also includes rendering, reconstruction and presentation.
- Auto estimates the input height once when Play starts. It uses the configured
  height in windowed mode or the primary display height, assuming 1080 when unknown. It aims
  for at most 720 model lines within the supported 25% to 100% range. Resizing
  the game or moving it to another display does not recalculate the scale.
- Set `WorkingScale` in the mod's `[DlssNr]` section. Keep one model pass before
  reconstruction, match the depth and motion guides and use matched residual
  composition (`Transfer=1`). This keeps the original picture at full input
  size and applies the model's changes there. The mod's
  [DX12 implementation](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.11/OptiScaler/shaders/dlssnr/DlssNr_Dx12_Run.cpp#L129-L136)
  rounds the two dimensions independently. Its
  [extra DLSS enlargement](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.11/OptiScaler/shaders/dlssnr/DlssNr_Dx12_Enlarge.cpp#L45-L48)
  requires post-upscale NR.

## Surprises

The [published settings](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/v0.10.11/OptiScaler.ini#L1840-L1853)
can reuse a change in a later pass on the same frame. They provide no option
to reuse the previous frame's NR output every other frame. The first pass
still runs for each eligible frame.

## Result

Settings tests, six focused launcher Rust tests and the UI and handoff tests
passed. The public documentation checks passed.

Use 50% or 66.7% as a starting point for 1080p DLAA on an RTX 3070. Check
performance and detail in motion. Actual frame time depends on the GPU and scene.
