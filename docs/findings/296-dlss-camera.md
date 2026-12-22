# 296: DLSS race camera and projection jitter

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` from 870c87c6, started 2026-12-16.

## Goal and acceptance

Pair the camera, Z and scene colour of each rendered single-view race picture. Apply a
subpixel offset before rasterization, keeping the HUD and game-visible readbacks still.
Run `python port/tools/rustgs.py test -- --lib dlss::camera` and the port gate. In a live
race check for changing depth and motion, successful reconstruction and steady HUD text.
Check the ordinary path with DLSS unavailable.

## Progress

- [x] 2026-12-16. Copy the view through deferred and direct presentation, reconstruct
  the GS projection, track the previous render and move the scene in both vertex paths.
- [x] 2026-12-16. Focused tests cover the projection, relative camera motion, resets
  and draw classification. Check both native WGSL modules and the Windows C bridge.
- [x] 2026-12-16. Verify live DLAA and Quality output. See 293 and 294 for hardware limits.

## Decisions

- On the EE thread, `host_dlss_camera` copies view zero only for a single-view race
  with the verified Windows native DX12 runtime active. The 72-byte value travels
  in `PresentMark` and `NativeFrame`. The renderer consumes it once with the field
  number. The guide capture (292) owns a copy with each colour surface, since the
  game can show one surface while drawing the other. No guest pointer leaves the EE.
- 0023CB00 stores minus the eye and 0023D460's world-to-view rows (right, down,
  forward). Negating down gives a +Y-up, +Z-forward view. Use the GS projection
  built by 0023D8D8 and 00222170. Its focal lengths include widescreen and zoom.
  Its centre is relative to the draw's corrected XYOFFSET and the display origin,
  with the same half-pixel placement as `native_record`. Account for line doubling.
  The vertical field of view in radians is twice atan of the reciprocal vertical
  NDC focal length. The near and far planes are 1 and 16384 game units.
- Matrices are column-major, acting on column vectors. For camera-space distance Z,
  depth is (A + B / Z) times 2 to the power minus the GS depth width. A and B are
  the two coefficients of the game's reversed 24-bit projection. A 32-bit surface
  stores the same integer at a different scale. Decline a saturating 16-bit surface.
  The unjittered transform from current clip to previous clip uses the relative
  rotation and eye displacement between views, with the inverse current projection
  on the right and the previous projection on the left. Missing fields, invalid views,
  grid changes, jumps over 64 units, large turns and abrupt zoom changes reset history.
- A 64-sample Halton sequence in bases 2 and 3 offsets geometry in rendered display
  pixels, positive right and down. Convert to attachment NDC and halve the vertical
  shift when scanout duplicates rows. The unused fourth lanes of the two fog vectors
  carry the offset without changing the draw ABI. Both vertex shaders apply it after
  GS snapping, multiplied by clip W for native meshes. The guides scale this same
  displacement to the reconstruction input and exclude it from motion.
- Preflight the same colour boundary used for Frame Warp (285). Only depth-tested
  draws on the scene surface before that boundary move. Clears, the HUD, later
  effects and offscreen targets keep zero offsets. A missing boundary, invalid
  depth, failed guide pipeline or unsupported viewport disables the shift.

## Surprises

Native depth can supply the game's lens flare probe (097). A presentation offset would
then affect a readback. When DLSS is active at native installation, select the existing
exact probe before the VU chooses its packet path. This keeps the probe unshifted at
the cost of the extra work of that path. The game camera and the exact shaders are
unchanged.

## Sources

NVIDIA's [Streamline constants](https://github.com/NVIDIA-RTX/Streamline/blob/main/include/sl_consts.h)
and [DLSS guide](https://github.com/NVIDIA-RTX/Streamline/blob/main/docs/ProgrammingGuideDLSS.md)
describe the unjittered camera transforms, pixel offsets and history reset. The camera
layout and projection come from the game's functions above.

## Result

All four camera tests passed on Windows. In a live DX12 race the camera
and guide passes supplied Quality at 768x672 to 1152x1008 and DLAA at
1024x896 to 1024x896. Both runs logged successful NGX feature 1 evaluations
and changing motion and depth (292). Without the runtime the ordinary
1152x1008 SMAA path ran and the game exited successfully.

Across 80 matched DLAA race fields, the pre-reconstruction scanout and the
presented frame agreed on every RGB value sampled in the PUNCH label
(99,280 pixels) and the speed display (206,080 pixels). The sampled scene
changed at 7,462,769 of 9,825,600 pixels. These are two HUD regions in a
single view. The captures do not establish image quality for every HUD layout
or performance under normal play.
