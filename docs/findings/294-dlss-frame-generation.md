# 294: DLSS Frame Generation on native Windows DX12

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` from 870c87c6, started 2026-12-16.

## Goal and acceptance

Offer NVIDIA 2x Frame Generation through the real Streamline swap chain, with driver checks,
synchronised Reflex markers and a fallback to normal presentation.

Run `python port/tools/rustgs.py check` and the renderer tests filtered to `dlss::`.
For live acceptance, select native DX12, DLAA or a DLSS preset, and Frame Generation.
Use a supported RTX 40/50 GPU or a compatible RTX 20/30 with the optional provider.
Keep the game in the foreground with hardware-accelerated GPU scheduling and a current driver.
Drive a race through a turn, pause and resume, resize, and check that the HUD stays anchored.
The evidence is `DLSS-G: Streamline reports 2 frames presented for one render` in the log.
The adapter and factory setup messages alone cannot establish that interpolation ran.
Repeat on unsupported hardware. The ordinary picture and supported DLSS features must continue.

## Progress

- [x] 2026-12-16: Integrated the Streamline DX12 factory, shared Reflex timing,
  projection and resource tags. Added camera inverse and viewport unit tests.
- [x] 2026-12-16: The joint renderer check and 13 focused DLSS tests passed, including both
  Frame Generation math tests. The stock NVIDIA SDK rejects the RTX 3070.
- [x] 2026-12-16: Added the optional RTX 20/30 provider used by VODKA.
- [x] 2026-12-16: The foreground RTX 3070 race returned two actual presents and status zero.
  The provider independently logged 212 evaluations, one FG feature and zero creation failures.
- [ ] Verify the official path on an RTX 40/50 and visually inspect the interpolated HUD.

## Decisions

- `DHD_DLSS_FG=1` requests one interpolated frame per rendered picture. The game
  clock, input, simulation and online traffic advance only for real frames. The launcher
  supplies the pinned DLLs in the data directory under `dlss/streamline`.
- For a selected RTX 20/30 adapter, an explicit Frame Generation request also
  loads the app-local [dlssg_for_sm86 0.4.3-bugfix2 provider](https://github.com/sdli1995/dlssg_for_sm86/releases/tag/0.4.3-bugfix2)
  before Streamline. This is an experimental third-party compatibility path.
  VODKA's `larp-gpu/src/streamline.rs` describes a conflict if this and Universal
  MFG Unlocker are loaded together. Use only the former, with SR and ray reconstruction
  acceleration off. Other adapters use the standard NVIDIA path. A missing or
  mismatched package leaves ordinary presentation available.
- The native GPU starts Streamline before other NGX features. The runtime hashes
  the loaded package, queries the actual adapter LUID and checks V-Sync support.
  A failed initialization releases its interposer and file handles. After a successful
  start, Streamline lives as long as the process GPU, including window replacements.
  A surface drop disables generation before wgpu releases the swap chain. The host
  drains the render queue and calls `slFreeResources` before direct NGX teardown.
  It calls `slShutdown` afterwards. The
  interposer stays mapped for residual DXGI references until the process exits
  without static destructors (finding 210).
- A small change in the vendored wgpu-hal installs the Streamline proxy only for
  the game window. If swap-chain creation fails, retry with the system DXGI factory.
  Do not keep trying a rejected proxy each time the window changes. When Streamline
  explicitly reports that V-Sync is unavailable during generation, use interval zero
  for that present only. Ordinary frames resume the configured interval without changing
  the saved setting. Hardware scheduling is checked by the SDK and never changed.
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

A hidden game can create the feature and still generate nothing. In the unfocused
race Streamline logged `DLSS-G disabled: window not focused`, status zero and one
present per render. The foreground race with the same executable reached two.
`DHD_DLSS_GUIDE_STATS=1` forwards SDK messages and samples the frame IDs,
resets, driver status, V-Sync support and actual presentations into the game log.

## Result

Without an app-local provider the RTX 3070 returned no supported GPU (result 6).
The [2.14.16 result enum](https://github.com/NVIDIA-RTX/Streamline/blob/v2.14.16/include/sl_result.h)
and [support check](https://github.com/NVIDIA-RTX/Streamline/blob/v2.14.16/source/core/sl.api/sl.cpp)
identify an empty adapter support mask before the scheduling and LUID checks.
The log also recorded NVIDIA signature verification for the Frame Generation plugin. Reflex and
DLSS Quality continued in the race.

With the compatibility provider, an RTX 3070 on driver 621.47 ran Quality at
768x672 into 1152x1008. Frames 3698, 3714, 3746 and 3810 each reported two
presents with status zero. The driver reported V-Sync support. The ordinary capture
hook sees only real frames, so this result establishes interpolation and its cadence
at those samples, not the visual quality of the generated HUD. Missing camera data,
unmatched pictures, menus and resizes suspend generation and reset history.
Rider motion depends on the guides in finding 292.
