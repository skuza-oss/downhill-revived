# 298: graphics experiments in Windows development builds

Status: current
Checked: 2026-12-22

Branch `feat/graphics-controls` at 73adc932, started 2026-12-22.

## Goal and acceptance

Ordinary builds offer Reflex and Boost on Windows Direct3D 12. They hide experimental
controls and ignore saved or environment requests for them, including a direct game start.
Play and `--play` must leave the optional runtime cache alone. Check with
`python tools/check.py port` and `node port/launcher/test_handoff.js`. Test a settings
file from an experimental build with both launch paths. No Frame Warp or DLSS session
should start. Check that ordinary Reflex, scale and filtering can still be selected.

## Progress

- [x] 2026-12-22: separate build switches for each experiment in `dhd_settings`.

## Decisions

Keep the switches in `port/render/settings/Cargo.toml`. Build the launcher and game with
the same selection. Each enabled feature still needs its player setting, a supported
driver and the native Direct3D 12 renderer. Keep the compatibility packages developer-only.

| Cargo feature | What it enables |
|---|---|
| `reflex2` | Frame Warp and reach (285) |
| `dlss` | Super Resolution presets (291) |
| `dlaa` | Native-resolution DLAA (291) |
| `dlss_nr` | Neural Rendering and its DLAA prerequisite (293) |
| `dlss_fg` | Frame Generation and its DLAA prerequisite (294) |
| `nr_compat` | Community Neural Rendering and model resolution (293, 297), including `dlss_nr` |
| `fg_compat` | Community Frame Generation provider (294), including `dlss_fg` |

For example, to test Frame Warp and DLAA together on Windows, run from the checkout root
with the launcher dependencies installed:

```powershell
python port/tools/build.py -- --experimental reflex2,dlaa
Set-Location port/launcher
npx tauri build --no-bundle --features dhd_settings/reflex2,dhd_settings/dlaa
```

## Surprises

DLAA and Super Resolution share one setting. A build that enables only one must filter
the other choices. Neural Rendering and Frame Generation can use DLAA when no upscaling
preset is selected, so they enable that choice too.

## Result

The standard build and packaging commands select no experiments. A developer can opt into
one path without enabling the community downloads. Findings 291-297 describe those
experimental paths and their test results.
