# 288: Interactive controller diagram in the launcher

Status: current
Checked: 2026-12-22

Branch `feat/graphics-controls` from `main` 15f0cccc, started 2026-12-16. GitHub issue #94.

## Goal and acceptance

In the desktop launcher's Controls tab, show which game buttons a key or pad press reaches,
including alternate bindings, and let players check the sticks and triggers without starting a
race. Every layout must keep its own bindings, shoulder swaps, resets and protection for buttons
the game's menus need. The game's controls and save format stay unchanged.

## Progress

- [x] 2026-12-16: Controls opens with all five layouts, a diagram and the selected action's two
  bindings. The full list, stick dead zone, live stick plots, swap and invert options remain.
- [x] 2026-12-16: Test controller gives players 15 seconds to try every button, including Start,
  without navigating or launching the game. Stop or Esc ends it early. Held buttons stay consumed
  until release. Leaving the page, changing layout or losing focus cancels the test and capture.
- [x] 2026-12-16: Node checks and a Chromium check with simulated input passed.

## Decisions

- Use the [standard mapping](https://www.w3.org/TR/gamepad/#remapping) and
  [Gamepad API polling](https://developer.mozilla.org/en-US/docs/Web/API/Gamepad_API/Using_the_Gamepad_API)
  already used by the launcher. The diagram shows the game's buttons after mapping, with the
  stronger of the two input pressures as in `gamepad_apply`. Stick plots apply the layout's axis
  inversion before the stick swap. The keyboard also lights up the picture.
- When one controller is connected it can test any player layout. With several, use the chosen
  player's pad in browser order for capture, the picture, labels and stick plots. The name beside
  Test controller identifies the device. The browser's order may differ from SDL's in the game.
- Keep the existing Rust edit command and five-second capture. One row of details next to the
  picture fits the launcher's fixed 960 by 600 window. The list below retains the keyboard's
  additional eight stick directions and every alternate binding.

## Surprises

The old capture combined button presses across devices and used the first connected pad for
labels. This could show one controller's labels and take another's input. Capture now stops when
its controller disappears.

## Result

`node port/launcher/test_controls.js` passed both alone and with the schema exported by the Rust
`schema_for_the_page` test. `node port/launcher/test_launcher_ui.js`,
`node port/launcher/test_handoff.js` and `python tools/lang_check.py` passed. A local Chromium
test with that schema exercised keyboard feedback, analog travel, partial trigger pressure,
Start suppression through release, Controller 4's alternate binding and all eight languages at the
launcher's window size. Physical controller testing remains open.
