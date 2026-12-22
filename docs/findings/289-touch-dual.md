# 289: Touch steering with the stick and D-pad together (#130, #131)

Status: current
Checked: 2026-12-22

Branch `feat/graphics-controls` from `main` 15f0cccc, started 2026-12-16.

## Goal and acceptance

Keep analog steering available while a second finger taps the real directional buttons.
Offer the existing sensitivity and transparency controls before starting a race, on both mobile
platforms. The default stays Stick. The original Stick, Tilt and D-pad settings keep their meanings.

- `python tools/check.py port` runs the touch suite. Look for `test_touch: all passed`.
- `python port/tools/rustgs.py test -- -p dhd_settings --test corpus touch_steering_choices` checks
  the choices and the environment variable.
- `node port/launcher/test_handoff.js` checks availability and dimming.
- `python tools/lang_check.py` checks the launcher languages.

## Progress

- [x] 2026-12-16: added Stick + D-pad to Steer With in the game and the shared launcher. Added
  Stick Range and Opacity to the launcher, with short explanations in all eight languages.
- [x] 2026-12-16: checked simultaneous directions and analog input, releases, a repeated direction,
  switching modes, the editor and saved layouts. Tested both presets, both hands, three sizes and
  nine screen geometries in the host tests.

## Decisions

- `touch_steer=both` reuses the digital pad from 214, including how it holds a tap across pad reads
  and releases it between repeated presses. Each finger keeps its job until it lifts. This follows
  the [Android multi-touch guidance](https://developer.android.com/develop/ui/views/touch-and-input/gestures/multi)
  on tracking by finger identity, using the existing shared touch code. The game decides how to
  combine digital and analog input. There are no macros or changes to the game's code reader.
- The old D-pad-only position is still stored under `stick`. The extra control has its own
  `dpad` edit per preset. The editor can move or resize it. Choosing Stick removes it.
- Stick Range is the distance to full deflection. Moving from 12 mm to 8 mm increases sensitivity
  without changing the steering curve. Opacity still ranges from 25% to 100%.

## Surprises

On a 104 by 58.5 mm screen, putting the cross between L3 and R3 overlapped the side arms by
up to 2.69 mm. The narrow Classic layout now puts those arms above L3 and R3. Thumb zones
keeps the cross on the stick side of the screen, clear of the airborne trick area.

## Result

The host tests exercise the same touch model used on Android and iOS. A physical phone test
is still useful for thumb reach and feel.
