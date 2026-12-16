# 293: DLSS 5 Neural Rendering

Status: in progress

Branch `feat/graphics-controls` at 870c87c6, started 2026-12-16.

## Goal and acceptance

On Windows DX12, optionally run Neural Rendering on a race scene after DLAA or
Super Resolution and before restoring the HUD. Keep the current picture if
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
- [ ] Confirm successful feature 18 evaluation and image quality on supported hardware.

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
  No unsigned compatibility runtime is used.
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
fallback. Feature 18 evaluation and image quality still need supported hardware.

In a separate DX12 probe on the same RTX 3070, the unmodified community
runtime from [dlss-unlocked](https://github.com/ShyVortex/dlss-unlocked)
returned `0xbad00002` from `Init_Ext` before feature creation. The cause was
not established. The launcher does not install that model or its proxy loader.
The RTX 20/30 Frame Generation provider (finding 294) does not enable Neural
Rendering.
