# 291: DLSS Super Resolution and DLAA on native DX12

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` from `870c87c6`, started 2026-12-16.

## Goal and acceptance

On a supported NVIDIA driver, evaluate NGX feature 1 on the race scene before drawing the HUD.
Check renderer tests with `python port/tools/rustgs.py test -- --lib dlss::` and the port gate.
In live races verify input and output dimensions for each mode, a successful NGX evaluation,
HUD stability and ordinary presentation with a missing runtime. Gameplay and the exact renderer
must be unchanged. Timing and image quality require separate measurements.

## Progress

- [x] 2026-12-16: mode ratios, shared NGX project and parameter maps.
- [x] 2026-12-16: connect the native viewport, camera, depth, motion and HUD composite.
- [x] 2026-12-16: verify all five presets on an RTX adapter and check live output.

## Decisions

The existing Frame Warp loader owns the NGX project. It registers the verified plugin paths
together and keeps the checked files open through delayed feature creation. The launcher supplies
the optional runtimes. Each feature gets its own parameter map and handle.

The target is the game viewport, excluding letterbox bars. DLAA uses full target dimensions.
Quality uses two thirds, Balanced 58 percent, Performance half and Ultra Performance one third
on both axes, rounded to the nearest pixel. The GS still draws only at supported scales. Resample
the HUD-free scanout to the exact NGX dimensions and map depth and motion to the same grid.
The ordinary output AA remains available when reconstruction does not run.

Use a dedicated D3D12 command list for NGX and wait for model creation before first evaluation.
The render queue orders subsequent frames without waiting for CPU readback. On a resize retire
the old feature after its last submission. The guide capture supplies the matching camera serial,
jitter, reversed depth and current-to-previous motion in input pixels. A cut, frame gap, resize or
pause of more than 250 ms resets temporal history. The optional NR pass processes the reconstructed
scene. If it fails, keep the Super Resolution result. If feature 1 fails, stop jitter and restore
the configured scale on the next frame.

Composite the original HUD over the enhanced scene, using the difference from the pre-HUD
snapshot (finding 285). Frame Warp receives this pair and can still protect gauges and text.
With active Frame Generation, skip late yaw on rendered frames to avoid alternating camera views.
The original image stays visible in the absence of a matching scene, depth and camera.

For the hardware regression test, set `DHD_DATA_DIR` to a data folder with the verified runtime.
Run `python port/tools/rustgs.py test -- --lib dlss::gpu_all_presets_reconstruct_the_scene -- --ignored --exact --nocapture`
in its own process. It requests two evaluations per preset at 1920 by 1080, then checks both
sides of a dark-to-light edge in the output readback.

## Shutdown

After the host has stopped the render thread, drain the queue, release the features and their
parameter maps and call the process-wide `NVSDK_NGX_D3D12_Shutdown()` once. The process owns
one device and one NGX project. On driver 621.47 the device-specific `Shutdown1(device)` caused
an access violation inside the NVIDIA driver during D3D12 cleanup. A menu close reproduced it
before the race, and a separate renderer test reproduced it after initialization alone. Adding
another device reference or changing capability discovery did not help. A debugger masked the
failure, so check normal process exit as well as readback assertions. The process-wide export
completed cleanly in a capability-only probe and in two runs with all five presets.

## Sources

Adapted feature 1 setup and evaluation from VODKA larp-gpu `dlss.rs` (GPL-3.0-or-later).
See also NVIDIA's [NGX helper interface](https://github.com/NVIDIA/DLSS/blob/main/include/nvsdk_ngx_helpers.h).
No NVIDIA binaries or SDK headers are in the repository.

## Result

On 2026-12-16 an RTX 3070 on DX12 (driver 621.47) reconstructed the 1920 by 1080 test image
from 1280 by 720 (Quality), 1114 by 626 (Balanced), 960 by 540 (Performance), 640 by 360
(Ultra Performance) and 1920 by 1080 (DLAA). Both runs returned 32 and 224 for the two red
samples in every mode and exited with code zero.

In live races, Quality evaluated at 768 by 672 to 1152 by 1008 and DLAA at 1024 by 896 to
1024 by 896. The depth and motion samples varied. The DLAA comparison found no changes in
99,280 sampled PUNCH pixels or 206,080 speed display pixels across 80 frame pairs while
7,462,769 of 9,825,600 background samples changed. These are functional checks. They do not
measure input delay or frame rate gains. The 3070 did not support NR or Frame Generation,
and Quality continued to run when both were requested.
