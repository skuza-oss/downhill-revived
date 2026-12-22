# 292: DLSS depth and motion from the pre-HUD scene

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` from 870c87c6, started 2026-12-16.

## Goal and acceptance

Use the real native scene depth and the matching race camera for temporal rendering. Keep
the game's own Z reads unchanged. Check the WGSL, then exercise the guide render passes on
a GPU and read back the depth and motion textures.

## Decisions

- Copy the tested colour draws' depth attachment at the HUD boundary (285), before the HUD
  can overwrite depth. A colour surface and its snapshot stay paired across deferred display.
  Apply the display origin, row doubling, 2048-pixel wrap and fractional scale rules (287)
  to the depth lookup, then output reversed depth and current-to-previous pixel vectors.
- History is the last displayed HUD-free scene. Its camera and jitter are paired with that
  surface. A change of size, gap, cut or new history invalidates temporal reuse. Projection
  jitter affects the image correspondence search and is excluded from the output vectors.
- The GS stream has no object identities. A 4 by 4 tile search estimates residual image motion
  from colour near the camera prediction. Only confident matches can override the camera,
  and each pixel checks its depth and colour. This is an approximation. It cannot guarantee
  exact motion for particles, repeated textures, transparent effects or disocclusions.

## Progress

- 2026-12-16. Added the pre-HUD depth copy, reprojection and colour matching. The render
  targets are reused at a fixed resolution and the binding cache holds at most four pairs.
  For a race check, set `DHD_DLSS_GUIDE_STATS=1`. On eligible frames 2, 30, 120 and 360
  this reads back three rows asynchronously and logs the depth range and number of pixels
  with motion of at least 1/16 pixel on either axis. Default play does no readback.

## Result

The WGSL validation and layout test passed. The DX12 GPU test on an RTX 3070 recovered
0.25 depth and a displacement of four pixels on each axis from a synthetic projection.
After a reset both motion components were zero. This checks the sign, jitter convention
and format. A Quality race then produced depth from 0 to 0.1179599 and motion
above the threshold in 2304 of 2304 sampled pixels. In a DLAA race, three
1024-pixel rows showed motion and the sampled depth maximum varied from
0.1160302 to 0.1853590. These sparse samples show that the guides change
during play. They do not measure how well the colour search follows riders.

## References

[NVIDIA Streamline DLSS guide](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS.md)
and [frame constants](https://github.com/NVIDIA-RTX/Streamline/blob/main/include/sl_consts.h).
