# 293: DLSS 5 Neural Rendering

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` at 870c87c6, started 2026-12-16.

## Goal and acceptance

On Windows DX12, optionally run Neural Rendering on a race scene before restoring
the HUD. The signed renderer path runs after DLAA or Super Resolution. The
community package can process the scene before reconstruction. Keep the current picture if
the runtime is missing, NGX declines the feature or an evaluation fails.
The setting is off by default. The exact GS and game state stay unchanged.

Run `python port/tools/rustgs.py test -- --lib dlss::nr::` on Windows and
`python tools/check.py port`. With `DHD_DLSS=dlaa` and `DHD_DLSS_NR=1`,
test a race without the model, with an unsupported GPU, and with a supported
GPU and the verified model. Require a successful feature 18 evaluation in
the log before counting a rendered frame. Compare paired captures for the
scene, HUD and race transitions. A successful SR or DLAA call alone proves
nothing about Neural Rendering.

## Progress

- [x] 2026-12-16: Add the signed-runtime capability gate, creation and evaluation
  parameters, and tests for feature rejection and mixed-resolution guides.
- [x] 2026-12-16: Test the complete community package during a race on an RTX 3070.
- [ ] Confirm the signed path on supported hardware and compare image quality.

## Decisions

- Adapted the parameter names and defaults from VODKA
  [nr.rs](https://github.com/skuza-oss/vodka/blob/d494eb0d5ba5cdc3d08b133d662d0ebb1fbc7940/crates/larp-gpu/src/dlss/nr.rs)
  and [runtime.rs](https://github.com/skuza-oss/vodka/blob/d494eb0d5ba5cdc3d08b133d662d0ebb1fbc7940/crates/larp-gpu/src/dlss/nr/runtime.rs)
  (GPL-3.0-or-later). Upstream credits bangforyourbuck-sudo, somacoder,
  Git-Uzair, morphberry, Giuseppe Barchetta and Jx275.
- The shared NGX integration owns model verification, command submission and
  resource lifetimes. The Neural Rendering model is `dlss/nvngx_dlssnr.dll`,
  a separate file from Super Resolution's `dlss/nvngx_dlss.dll`. Accept only
  the pinned NVIDIA-signed model and an affirmative NGX capability result.
  These checks apply to the renderer's own feature 18 calls.
- For GeForce RTX 20, 30 and 40 series, the launcher can start a separate game
  copy with the [DLSS Unlocked release](https://github.com/ShyVortex/dlss-unlocked/releases/tag/NR-v0.10.11)
  and its [OptiScaler fork](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG).
  The launcher's per-process override disables the game's own NR pass. OptiScaler
  receives depth, motion and colour from the game's DLSS calls before the HUD.
  The package uses an unsigned compatibility model matching
  [openNR's 310.9.16 reference hash](https://github.com/clshortfuse/openNR).
  Its [loader](https://github.com/ShyVortex/OptiScaler-NR-PreSR-MFG/blob/a4e0b154f98af99e326d2610b6a8670b7f4b86cd/OptiScaler/dlssnr/DlssNr_CompatibilityRuntime.cpp)
  handles caller identification internally. Downhill does not patch the driver.
  Finding 295 covers staging, selection and cleanup.
- The scene already has the model's SDR RGBA8 format. Give the model a separate
  full-size output, the same frame's reversed depth and current-to-previous
  motion in render pixels, and a history reset after discontinuities. Report
  each guide's own dimensions. Feeding the HUD-free scene lets the renderer
  restore the HUD after evaluation without asking the model to redraw text.

## Surprises

[NVIDIA's launch announcement](https://www.nvidia.com/en-gb/geforce/news/dlss-5-3d-guided-neural-rendering/)
describes the effect. [NVIDIA's developer forum](https://forums.developer.nvidia.com/t/official-dlss-5-neural-rendering-plugin-access-for-unreal-engine-5-8-2/382731/11)
reported partner-only SDK access in November 2026. The public NGX headers
reserve feature 18. The community-documented parameter contract may change.

## Result

The Windows module tests passed for driver rejection and separate colour, depth
and motion extents. The launcher-installed 310.9.16.0 model matched the pin and
Windows reported a valid NVIDIA Corporation signature. In an RTX 3070 race with
Neural Rendering requested, the renderer reported it unavailable once and
continued with Quality reconstruction at 768x672 to 1152x1008. This confirms the
fallback. The signed path still needs a successful evaluation on supported hardware.

In a separate DX12 probe on the same RTX 3070, the unmodified community
runtime from [dlss-unlocked](https://github.com/ShyVortex/dlss-unlocked)
returned `0xbad00002` from `Init_Ext` before feature creation. The cause was
not established. The [NGX result definition](https://github.com/NVIDIA/DLSS/blob/main/include/nvsdk_ngx_defs.h#L99-L104)
describes a generic platform error. Loading a model alone differs from running
the complete package.

In a separate race, the full NR-v0.10.11 package processed the game's Quality
input on an RTX 3070 with driver 621.47. The game sent 768x576 colour, reversed
depth and motion to reconstruct 1152x864. The package's direct compatibility
runtime returned success for initialization and creation of feature 18. The first
pre-SR dispatch failed. On the next frame the mod reported one effective model
pass and composition at 768x576. Its debug log recorded 70 pre-SR routes and 70
downstream SR calls, one skip and one explicit composition report. Those counts
show continued routing but do not prove every output changed. The benchmark
exited with code 0. Its slowest field took 2.17 seconds during startup. This
run used the mod's NR alone with Frame Generation off. A benchmark exit does
not test a normal window close.

A second, focused race combined the same model with the game's RTX 30 series
Frame Generation provider (finding 294). OptiScaler left Frame Generation to
the game. After the initial skipped NR dispatch it again reported one effective
pass and composition. At frames 3693, 3694, 3706, 3722, 3754 and 3818 the
game recorded status zero and two presents per render. A normal window close
released Frame Generation, logged both NGX and Streamline shutdown and exited
with code 0 in 207 ms. Both tests used manually staged, isolated game copies.
