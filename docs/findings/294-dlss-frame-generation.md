# 294: DLSS Frame Generation on native Windows DX12

Status: in progress

Branch `feat/graphics-controls` from 870c87c6, started 2026-12-16.

## Goal and acceptance

Offer NVIDIA 2x Frame Generation through the real Streamline swap chain, with driver checks,
synchronised Reflex markers and a fallback to normal presentation.

Run `python port/tools/rustgs.py check` and the renderer tests filtered to `dlss::`.
For live acceptance, select native DX12, DLAA or a DLSS preset, and Frame Generation.
Use a supported RTX 40/50 GPU with hardware-accelerated GPU scheduling and a current driver.
Drive a race through a turn, pause and resume, resize, and check that the HUD stays anchored.
The evidence is `DLSS-G: Streamline reports 2 frames presented for one render` in the log.
The adapter and factory setup messages alone cannot establish that interpolation ran.
Repeat on unsupported hardware. The ordinary picture and supported DLSS features must continue.

## Progress

- [x] 2026-12-16: Integrated the Streamline DX12 factory, shared Reflex timing,
  projection and resource tags. Added camera inverse and viewport unit tests.
- [x] 2026-12-16: The joint renderer check and 13 focused DLSS tests passed, including both
  Frame Generation math tests. The available RTX 3070 cannot verify generated frames.
- [ ] Verify the presentation counter and visual quality on a supported adapter.

## Decisions

- `DHD_DLSS_FG=1` requests one interpolated frame per rendered picture. The game
  clock, input, simulation and online traffic advance only for real frames. The launcher
  supplies the pinned DLLs in the data directory under `dlss/streamline`.
- The native GPU starts Streamline before other NGX features. The runtime hashes
  the loaded package, queries the actual adapter LUID and checks V-Sync support.
  A failed initialization releases its interposer and file handles. After a successful
  start, Streamline lives as long as the process GPU, including window replacements.
  A surface drop disables generation before wgpu releases the swap chain. The host
  stops its render thread and calls `slShutdown` after direct NGX teardown. The
  interposer stays mapped for residual DXGI references until the process exits
  without static destructors (finding 210).
- A small change in the vendored wgpu-hal installs the Streamline proxy only for
  the game window. If swap-chain creation fails, retry with the system DXGI factory.
  Do not keep trying a rejected proxy each time the window changes.
- The simulation, submission, present markers, camera constants and input tags
  use the same frame number. The pre-HUD scene, reverse depth and pixel motion are
  tagged on an ordered DX12 list with immediate-copy lifetimes. The final presented
  image includes the HUD. A centered subregion accounts for letterboxing.
- The presentation path suspends Frame Warp for frames with generation enabled.
  A late camera shift would break the agreement between depth, motion and final color.
  Reflex stays on. If generation cannot start, normal Frame Warp remains available.
- Based on the GPL-3.0-or-later VODKA larp-gpu `streamline.rs` ABI and
  [NVIDIA’s Frame Generation guide](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS_G.md)
  and [core types](https://github.com/NVIDIA-RTX/Streamline/blob/main/include/sl_core_types.h).
  Only the standard 2x option is exposed.

## Surprises

The presentation count covers the interval since the last state query. Query once
before the first active present so previous menu frames do not count as interpolation.
Log a successful count only when the status is zero and more than one frame was presented.

## Result

On the RTX 3070, Streamline reported no supported GPU (result 6) once.
The [2.14.16 result enum](https://github.com/NVIDIA-RTX/Streamline/blob/v2.14.16/include/sl_result.h)
and [support check](https://github.com/NVIDIA-RTX/Streamline/blob/v2.14.16/source/core/sl.api/sl.cpp)
identify an empty adapter support mask before the scheduling and LUID checks.
The log also recorded NVIDIA signature verification for the Frame Generation plugin. Reflex and
DLSS Quality continued in the race. Missing camera data, unmatched pictures, menus
and resizes suspend generation and reset history. Live interpolation and HUD quality
still need a supported GPU. Rider motion depends on the guides in finding 292.
