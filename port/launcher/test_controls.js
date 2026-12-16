// The Controls tab's page logic (ui/controls.js, finding 157) without a window: a pad's kind, the
// words for a layout's inputs, a key and a controller button pressed while a binding waits, the
// tab's Reset of every layout (four controllers, finding 251).
//     node port/launcher/test_controls.js [schema.json]
// schema.json: the launcher's controls_schema and the default layouts, as its test writes them
// (DHD_CONTROLS_SCHEMA=schema.json cargo test schema_for_the_page in port/launcher/src-tauri);
// without it the test uses a small schema of the same shape.
'use strict';
const fs = require('fs');
const path = require('path');
const vm = require('vm');
const assert = require('assert');

const calls = [];  // the launcher's commands the page sent (app.js's call, mocked)
const sandbox = {
  module: { exports: {} }, addEventListener: () => {}, navigator: {}, performance: { now: () => 0 }, console,
  call: async (name, args) => { calls.push([name, args]); return { outcome: 'changed', message: '', layouts: [] }; },
  flash: () => {}, renderRows: () => {}, t: (key) => key,
};
vm.runInNewContext(fs.readFileSync(path.join(__dirname, 'ui', 'controls.js'), 'utf8'), sandbox);
const c = sandbox.module.exports;

const given = process.argv[2] ? JSON.parse(fs.readFileSync(process.argv[2], 'utf8')) : null;
const schema = {  // a small one for the rules below; the launcher's own is checked at the end
  targets: [{ label: 'Cross', race: 'Pedal' }, { label: 'Circle', race: 'Kick' }, { label: 'Left Stick Up', race: 'Lean' }],
  buttons: 2,
  keys: [{ vk: 0x20, label: 'Space', code: 'Space' }, { vk: 0x58, label: 'X', code: 'KeyX' }, { vk: 0x0D, label: 'Enter', code: 'Enter' }],
  pads: [{ id: 1, labels: ['A', 'Cross', 'B'], web: 0 }, { id: 2, labels: ['B', 'Circle', 'A'], web: 1 },
         { id: 21, labels: ['LT', 'L2', 'ZL'], web: 6 }, { id: 15, labels: ['Share', 'Mic', 'Capture'], web: -1 }],
  devices: [{ label: 'Keyboard' }, { label: 'Controller 1' }, { label: 'Controller 2' }, { label: 'Controller 3' },
            { label: 'Controller 4' }],
  swaps: [{ bit: 1, inputs: [9, 21] }, { bit: 2, inputs: [10, 22] }],
};

// the kind by the browser's pad name: the words the pad prints
assert.strictEqual(c.padKind('DualSense Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)'), 1);
assert.strictEqual(c.padKind('Xbox Wireless Controller (STANDARD GAMEPAD Vendor: 045e Product: 0b13)'), 2);
assert.strictEqual(c.padKind('Pro Controller (STANDARD GAMEPAD Vendor: 057e Product: 2009)'), 3);
assert.strictEqual(c.padKind(''), 2);

// words: a key's label, a controller button's by kind, '' for nothing
assert.strictEqual(c.inputWord(schema, 0, 0x20, 2), 'Space');
assert.strictEqual(c.inputWord(schema, 1, 1, 1), 'Cross');
assert.strictEqual(c.inputWord(schema, 2, 1, 3), 'B');
assert.strictEqual(c.inputWord(schema, 2, 21, 2), 'LT');
assert.strictEqual(c.inputWord(schema, 0, 0, 2), '');

// a key by KeyboardEvent.code (the place), the keypad's Enter as Enter; Esc and others: none
assert.strictEqual(c.keyOfCode(schema, 'KeyX'), 0x58);
assert.strictEqual(c.keyOfCode(schema, 'NumpadEnter'), 0x0D);
assert.strictEqual(c.keyOfCode(schema, 'Escape'), null);
assert.strictEqual(c.keyOfCode(schema, 'ControlLeft'), null);

// a controller button: the first one pressed since the wait began (one held then doesn't count)
assert.strictEqual(c.padInputPressed(schema, new Set([0]), new Set([0])), null);
assert.strictEqual(c.padInputPressed(schema, new Set([0]), new Set([0, 1])), 2);
assert.strictEqual(c.padInputPressed(schema, new Set(), new Set([6])), 21);
assert.strictEqual(c.padInputPressed(schema, new Set(), new Set([16])), null, 'Guide is not bound');
// with Swap L1/L2 (finding 189) the left trigger pressed is the left shoulder's place, as the game reads it
assert.strictEqual(c.padInputPressed(schema, new Set(), new Set([6]), { swap_shoulders: 1 }), 9);
assert.strictEqual(c.padInputPressed(schema, new Set(), new Set([6]), { swap_shoulders: 2 }), 21, 'Swap R1/R2 leaves the left side');
assert.strictEqual(c.placeOf(schema, { swap_shoulders: 3 }, 10), 22);
assert.strictEqual(c.placeOf(schema, { swap_shoulders: 3 }, 1), 1);
assert.strictEqual(c.placeOf(schema, null, 9), 9);

// the rows: a controller has the buttons only, the keyboard the stick directions too
const layout = { inputs: [[0x20, 0x58], [0, 0], [0x0D, 0]] };
const keys = c.bindingRows(schema, layout, 0, 2);
assert.strictEqual(keys.length, 3);
assert.deepStrictEqual([...keys[0].words], ['Space', 'X']);
assert.deepStrictEqual([...keys[1].words], ['', '']);
const pad = c.bindingRows(schema, { inputs: [[2, 0], [1, 21], [0, 0]] }, 1, 1);
assert.strictEqual(pad.length, 2);
assert.deepStrictEqual([...pad[1].words], ['Cross', 'L2']);

// The live diagram shows the mapped game buttons and their actual pressure, even if a
// trigger is an alternate or the shoulder positions have been swapped.
const p1 = { id: 'Xbox', axes: [0.6, -0.25, -1, 0], buttons: [{ value: 0 }, { value: 1 }] };
const p2 = { id: 'PlayStation', axes: [], buttons: [] };
p1.buttons[6] = { value: 0.42 };
assert.strictEqual(c.bindingPad(2, [p1, p2]), p2);
assert.strictEqual(c.bindingPad(4, [p1, p2]), null);
assert.strictEqual(c.bindingPad(4, [p1]), p1);
assert.strictEqual(c.bindingPad(1, []), null);
assert.deepStrictEqual([...c.bindingAxes(p1, { invert: 1, swap_sticks: true })], [-1, 0, -0.6, -0.25]);
assert.deepStrictEqual([...c.bindingAxes(null, {})], [0, 0, 0, 0]);
const mapped = { inputs: [[1, 9], [21, 2], [0, 0]], swap_shoulders: 1 };
assert.deepStrictEqual([...c.bindingLevels(schema, mapped, 1, p1)], [0.42, 1, 0]);
assert.deepStrictEqual([...c.bindingLevels(schema, mapped, 1, null)], [0, 0, 0]);
assert.deepStrictEqual([...c.bindingLevels(schema, layout, 0, null, new Set([0x58]))], [1, 0, 0]);
assert.strictEqual(c.PAD_SPOTS.length, 16);
sandbox.tabs = [['controls', []], ['graphics', []]];
sandbox.state = { tab: 0 };
sandbox.$ = () => ({ hidden: false });
c.bind.testUntil = 15000;
assert.strictEqual(c.bindCapturing(), true, 'testing blocks launcher navigation');
sandbox.state.tab = 1;
assert.strictEqual(c.bindCapturing(), false, 'other tabs stay usable');
sandbox.state.tab = 0;
sandbox.performance.now = () => 15000;
assert.strictEqual(c.bindCapturing(), false, 'test times out');
c.bind.testUntil = 20000;
c.stopBindingInput();
assert.strictEqual(c.bindCapturing(), false, 'test can be stopped early');

// the launcher's own tables: the default layouts read as the game's old ones (docs/PLAYING.md)
if (given) {
  const [keyboard, pad1] = given.state.layouts;
  const kb = c.bindingRows(given.schema, keyboard, 0, 2), p1 = c.bindingRows(given.schema, pad1, 1, 1);
  assert.strictEqual(kb.length, 24);
  assert.strictEqual(p1.length, 16);
  assert.deepStrictEqual(p1.map((r) => r.label).join(' '),
    'Cross Circle Square Triangle L1 R1 L2 R2 L3 R3 START SELECT Up Down Left Right', 'pad diagram order');
  assert.deepStrictEqual([...kb[0].words], ['Space', 'X']);
  assert.deepStrictEqual([...kb[3].words], ['S', 'Backspace']);
  assert.deepStrictEqual([...kb[15].words], ['Right', '']);
  assert.deepStrictEqual([...p1[0].words], ['Cross', '']);
  assert.deepStrictEqual([...c.bindingRows(given.schema, pad1, 1, 2)[6].words], ['LT', '']);
  assert.strictEqual(c.keyOfCode(given.schema, 'Numpad5'), 0x65);
  assert.strictEqual(c.keyOfCode(given.schema, 'Escape'), null);
  assert.strictEqual(c.padInputPressed(given.schema, new Set(), new Set([7])), 22, 'RT');
  assert.strictEqual(pad1.swap_shoulders, 0, 'no swap by default');
  assert.strictEqual(c.padInputPressed(given.schema, new Set(), new Set([7]), { swap_shoulders: 2 }), 10, 'RT with Swap R1/R2: RB');
  assert.strictEqual(c.padInputPressed(given.schema, new Set(), new Set([4]), { swap_shoulders: 1 }), 21, 'LB with Swap L1/L2: LT');
  // four controllers (finding 251): the keyboard, then Controller 1 to 4, each with the same defaults
  assert.deepStrictEqual(given.schema.devices.map((d) => d.label), ['Keyboard', 'Controller 1', 'Controller 2', 'Controller 3', 'Controller 4']);
  for (const pad of given.state.layouts.slice(2)) assert.deepStrictEqual(pad, pad1);
}

// the tab's Reset: one reset per layout the schema lists, the keyboard and each controller
(async () => {
  c.bind.schema = given ? given.schema : schema;
  await c.resetBindings();
  const devices = calls.filter(([name]) => name === 'controls_edit').map(([, a]) => [a.device, a.edit.edit]);
  assert.deepStrictEqual(devices, [[0, 'reset'], [1, 'reset'], [2, 'reset'], [3, 'reset'], [4, 'reset']]);
  console.log(`test_controls: ok${given ? " (the launcher's schema)" : ''}`);
})().catch((e) => { console.error(e); process.exit(1); });
