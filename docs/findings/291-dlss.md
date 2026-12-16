# 291: DLSS Super Resolution and DLAA on native DX12

Status: in progress

Branch `feat/graphics-controls` from `870c87c6`, started 2026-12-16.

## Goal and acceptance

On a supported NVIDIA driver, evaluate NGX feature 1 on the race scene before drawing the HUD.
Check renderer tests with `python port/tools/rustgs.py test -- --lib dlss::` and the port gate.
In live races verify input and output dimensions for each mode, a successful NGX evaluation,
HUD stability and ordinary presentation with a missing runtime. Gameplay and the exact renderer
must be unchanged. Timing and image quality require separate measurements.
