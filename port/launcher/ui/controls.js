// The Controls tab's bindings (finding 157): which key or controller button stands for each of the
// PS2 pad's buttons, for the keyboard (player 1's) and each of the four players' controllers
// (finding 251). The rules and the dhd.ini lines (keyboard, pad1 to pad4) are dhd_settings'
// (port/render/settings/src/controls.rs; schema.devices lists the layouts):
// the Rust side (src-tauri/src/controls.rs) makes every change and saves it; this file draws the
// layouts and waits for the key or button pressed. Uses app.js's call, el, icon, flash and state
// and i18n.js's t.
'use strict';

const bind = {
  schema: null,     // controls_schema: targets, keys, pads, devices, buttons, swaps
  layouts: null,    // controls_state: per device { inputs: [[main, alternate]...], swap_sticks, invert, swap_shoulders }
  device: 0,        // the layout shown: 0 keyboard, 1 to 4 Controller 1 to 4 (schema.devices)
  capture: null,    // waiting: { device, target, slot, since, held: Set of pad buttons down at the start }
  taken: new Set(), // the pad buttons down when a binding took one: pad.js ignores them until let go
  note: '',         // what the last change did (moved from, or why not)
  bad: false,
  target: 0,        // action shown next to the pad
  testUntil: 0,     // while testing, a press must never launch the game or change tabs
  keys: new Set(),
};
const CAPTURE_MS = 5000;
const INVERTS = [[1, 'bind.invertLX'], [2, 'bind.invertLY'], [4, 'bind.invertRX'], [8, 'bind.invertRY']];
// Swap L1/L2 and Swap R1/R2 (finding 189): schema.swaps' bits
const SHOULDERS = [[1, 'bind.swapL', 'bind.swapL.hint'], [2, 'bind.swapR', 'bind.swapR.hint']];

// A controller's kind by its name, as the game's PAD_KIND_* (1 PlayStation, 2 Xbox, 3 Nintendo): the
// words its buttons print.
function padKind(id) {
  if (/xbox|045e/i.test(id || '')) return 2;
  if (/054c|playstation|dualsense|dualshock|^wireless controller/i.test(id || '')) return 1;  // a DualShock 4: "Wireless Controller"
  if (/057e|nintendo|pro controller|joy-con/i.test(id || '')) return 3;
  return 2;
}

// The player number chooses a layout, not a permanent hardware pairing. With one pad a
// player can edit and try all four layouts. Never combine inputs from several pads.
function bindingPad(device, pads = [...(navigator.getGamepads?.() ?? [])].filter(Boolean)) {
  return pads[device - 1] ?? (pads.length === 1 || !device ? pads[0] : null) ?? null;
}

function connectedKind() {
  return padKind(bindingPad(bind.device)?.id);
}

function bindingAxes(pad, layout) {
  // gamepad_apply in gamepad.c inverts the physical axes before swapping the sticks.
  return [0, 1, 2, 3].map((i) => {
    const source = layout?.swap_sticks ? i ^ 2 : i;
    const v = pad?.axes[source] || 0;
    return (layout?.invert & (1 << source)) && v ? -v : v;
  });
}

// The higher pressure of a target's two bindings wins. The same swap is its own inverse.
function bindingLevels(schema, layout, device, pad, keys) {
  const values = new Map();
  if (device && pad) for (const p of schema.pads) {
    const b = pad.buttons[p.web];
    if (b) values.set(placeOf(schema, layout, p.id), b.value ?? Number(b.pressed));
  }
  const level = (id) => device ? values.get(id) || 0 : Number(keys.has(id));
  return layout.inputs.map(([a, b]) => Math.max(level(a), level(b)));
}

function controllerTesting() {
  return bind.testUntil > performance.now() && tabs[state.tab]?.[0] === 'controls' && !$('page-settings').hidden;
}

function stopBindingInput() {
  bind.testUntil = 0;
  bind.keys.clear();
  bind.capture = null;
}

addEventListener('blur', () => {
  const waiting = bind.capture;
  stopBindingInput();
  if (waiting) renderRows();
});
addEventListener('keyup', (e) => {
  if (bind.schema) bind.keys.delete(keyOfCode(bind.schema, e.code));
}, true);

// The word for an input of a device's layout ('' none): a key's label, a controller button's by kind.
function inputWord(schema, device, code, kind) {
  if (!code) return '';
  if (device === 0) return schema.keys.find((k) => k.vk === code)?.label ?? '?';
  const p = schema.pads.find((q) => q.id === code);
  return p ? p.labels[kind === 1 ? 1 : kind === 3 ? 2 : 0] : '?';
}

// The key a KeyboardEvent.code names, as the layouts keep it (its vk), or null (not one the game uses).
function keyOfCode(schema, code) {
  if (code === 'NumpadEnter') code = 'Enter';  // the game takes both Enters as one key
  return schema.keys.find((k) => k.code === code)?.vk ?? null;
}

// The standard-mapping buttons pressed now (a trigger past half way counts).
function padButtonsDown(pads) {
  const down = new Set();
  for (const p of pads) p.buttons.forEach((b, i) => { if (b.pressed || b.value > 0.5) down.add(i); });
  return down;
}

// The place of a controller input with a layout's shoulder swaps (finding 189): with Swap L1/L2 the
// left trigger counts as the left shoulder and the other way round, as the game reads it, so the
// button pressed for a binding is the one the binding then reads.
function placeOf(schema, layout, id) {
  for (const w of schema.swaps ?? []) {
    if (!((layout?.swap_shoulders ?? 0) & w.bit)) continue;
    if (id === w.inputs[0]) return w.inputs[1];
    if (id === w.inputs[1]) return w.inputs[0];
  }
  return id;
}

// The controller input newly pressed (down now, not when the wait began), by its place through
// `layout`'s swaps, or null.
function padInputPressed(schema, held, down, layout) {
  for (const i of down) {
    if (held.has(i)) continue;
    const p = schema.pads.find((q) => q.web === i);
    if (p) return placeOf(schema, layout, p.id);
  }
  return null;
}

// The rows a device shows: each target it can bind, with its words.
function bindingRows(schema, layout, device, kind) {
  const count = device === 0 ? schema.targets.length : schema.buttons;
  return schema.targets.slice(0, count).map((t, i) => ({
    target: i, label: t.label, race: t.race,
    words: layout.inputs[i].map((code) => inputWord(schema, device, code, kind)),
  }));
}

async function loadBindings() {
  if (!bind.schema) bind.schema = await call('controls_schema');
  bind.layouts = (await call('controls_state')).layouts;
}

// A change through the launcher's Rust side (it saves dhd.ini); the note says what happened.
async function bindEdit(device, edit) {
  try {
    const r = await call('controls_edit', { device, edit: { target: 0, slot: 0, input: 0, on: false, ...edit }, kind: connectedKind() });
    bind.layouts = r.layouts;
    bind.note = r.message;
    bind.bad = r.outcome === 'refused';
    if (r.outcome === 'changed') {
      const name = bind.schema.devices[device].label;
      flash(r.message ? t('bind.savedMessage', { device: name, message: r.message }) : t('bind.saved', { device: name }));
    }
  } catch (e) {
    bind.note = String(e);
    bind.bad = true;
  }
  renderRows();
}

function endCapture() {
  bind.capture = null;
  renderRows();
}

// A wait counts only while its prompt is on screen (the settings page's Controls tab, the device
// it began on) and for five seconds: leaving it gives up, so a key typed elsewhere is never taken.
function captureLive(c) {
  return c === bind.capture && tabs[state.tab]?.[0] === 'controls' && !$('page-settings').hidden
    && bind.device === c.device && performance.now() - c.since <= CAPTURE_MS;
}

function startCapture(device, target, slot) {
  bind.testUntil = 0;
  if (target < bind.schema.buttons) bind.target = target;
  const pad = bindingPad(device);
  const c = { device, target, slot, since: performance.now(), held: padButtonsDown(pad ? [pad] : []),
    index: pad?.index };
  bind.capture = c;
  bind.note = '';
  renderRows();
  if (device > 0) requestAnimationFrame(() => pollCapture(c));
  else setTimeout(() => { if (bind.capture === c) endCapture(); }, CAPTURE_MS + 50);
}

// A controller's wait: the first button pressed after it began; five seconds without one give up.
function pollCapture(c) {
  if (c !== bind.capture) return;
  if (!captureLive(c)) return endCapture();
  const pad = bindingPad(c.device);
  if (c.index != null && c.index !== pad?.index) return endCapture();
  const down = padButtonsDown(pad ? [pad] : []);
  for (const i of c.held) if (!down.has(i)) c.held.delete(i);
  const input = padInputPressed(bind.schema, c.held, down, bind.layouts[c.device]);
  if (input) {
    bind.taken = down;  // the press is the binding's, not a Start, Back or tab change as well
    bind.capture = null;
    return bindEdit(c.device, { edit: 'assign', target: c.target, slot: c.slot, input });
  }
  requestAnimationFrame(() => pollCapture(c));
}

// The keyboard's wait (any device: Esc gives up).
addEventListener('keydown', (e) => {
  const c = bind.capture;
  if (!c) {
    if (e.code === 'Escape') bind.testUntil = 0;
    if (bind.schema && !bind.device && tabs[state.tab]?.[0] === 'controls' && !$('page-settings').hidden) {
      const key = keyOfCode(bind.schema, e.code);
      if (key !== null) bind.keys.add(key);
    }
    return;
  }
  if (!captureLive(c)) { endCapture(); return; }  // the key goes where it was typed
  e.preventDefault();
  e.stopPropagation();
  if (e.code === 'Escape') return endCapture();
  if (c.device > 0 || e.repeat) return;
  const input = keyOfCode(bind.schema, e.code);
  if (input === null) {
    bind.note = t('bind.badKey');
    bind.bad = true;
    return renderRows();
  }
  bind.capture = null;
  bindEdit(0, { edit: 'assign', target: c.target, slot: c.slot, input });
}, true);

// pad.js: no navigation while a controller button is awaited, nor from the buttons that answered
// it until they are let go
function bindCapturing() {
  if (bind.capture || controllerTesting()) return true;
  if (!bind.taken.size) return false;
  const down = padButtonsDown([...(navigator.getGamepads?.() ?? [])].filter(Boolean));
  for (const i of bind.taken) if (!down.has(i)) bind.taken.delete(i);
  return bind.taken.size > 0;
}

// Centers on a 320 x 180 pad. Index = the target in controls.rs (also the binding row).
const PAD_SPOTS = [
  [255, 115, 'face', '×'], [283, 87, 'face', '○'], [227, 87, 'face', '□'], [255, 59, 'face', '△'],
  [65, 36, 'shoulder'], [255, 36, 'shoulder'], [65, 12, 'shoulder'], [255, 12, 'shoulder'],
  [115, 130, 'thumb'], [205, 130, 'thumb'], [188, 74, 'menu'], [132, 74, 'menu'],
  [65, 63, 'arrow', '↑'], [65, 111, 'arrow', '↓'], [41, 87, 'arrow', '←'], [89, 87, 'arrow', '→'],
];

function bindingSlot(device, r, slot) {
  const waiting = bind.capture && bind.capture.target === r.target && bind.capture.slot === slot;
  const word = waiting ? t(device === 0 ? 'bind.pressKey' : 'bind.pressButton') : r.words[slot] || '—';
  return el('button', { class: `btn slot${waiting ? ' waiting' : ''}${r.words[slot] ? '' : ' empty'}`,
    'aria-label': t(slot ? 'bind.slotAlternate' : 'bind.slotMain', { button: r.label, input: waiting ? word : r.words[slot] || t('bind.none') }),
    onclick: () => (waiting ? endCapture() : startCapture(device, r.target, slot)),
    oncontextmenu: (e) => { e.preventDefault(); bind.capture = null; bindEdit(device, { edit: 'clear', target: r.target, slot }); },
  }, word);
}

function bindingDiagram(rows, device, layout) {
  const shell = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  shell.setAttribute('viewBox', '0 0 320 180');
  shell.setAttribute('aria-hidden', 'true');
  const body = document.createElementNS(shell.namespaceURI, 'path');
  body.setAttribute('d', 'M65 27 Q99 27 109 39 H211 Q221 27 255 27 Q291 27 303 74 L316 145 ' +
    'C322 177 295 188 275 166 L241 130 Q215 159 184 144 H136 Q105 159 79 130 L45 166 ' +
    'C25 188 -2 177 4 145 L17 74 Q29 27 65 27Z');
  shell.append(body);
  const buttons = PAD_SPOTS.map(([x, y, shape, glyph], i) => {
    const r = rows[i];
    return el('button', { class: `pad-spot ${shape}`, style: `left:${x / 3.2}%;top:${y / 1.8}%`,
      'aria-label': [r.label, r.race].filter(Boolean).join(', '), 'aria-pressed': String(i === bind.target),
      title: [r.label, ...r.words.filter(Boolean)].join(' · '),
      onclick: () => { bind.target = i; bind.capture = null; bind.note = ''; renderRows(); },
    }, el('span', {}, glyph || r.label));
  });
  const action = rows[bind.target];
  const test = el('button', { class: 'btn pad-test', onclick: () => {
    bind.testUntil = controllerTesting() ? 0 : performance.now() + 15000;
    if (bind.capture) endCapture();
  } }, t('bind.test'));
  const status = el('small', { class: 'pad-connected' });
  const hint = el('small', { class: 'pad-hint' }, t('bind.diagram'));
  const diagram = el('div', { class: 'row pad-view' },
    el('div', { class: 'pad-shell', role: 'group', 'aria-label': t('bind.title') }, shell, buttons),
    el('div', { class: 'l' },
      el('div', { 'aria-live': 'polite' }, el('strong', {}, action.label), el('small', {}, action.race)),
      el('div', { class: 'pad-slots' }, bindingSlot(device, action, 0), bindingSlot(device, action, 1)),
      hint,
      device ? el('div', { class: 'pad-trial' }, test, status) : null));
  const levels = [], axes = [], kind = connectedKind();
  const frame = () => {
    if (!diagram.isConnected) return;
    if (!$('page-settings').hidden) {
      const pad = device ? bindingPad(device) : null;
      const pressure = bindingLevels(bind.schema, layout, device, pad, bind.keys);
      const pressed = (i) => pressure[i] * 255 > 30;  // gamepad.c's PRESSED
      if (device) {
        if (padKind(pad?.id) !== kind) return renderRows();  // a hot plug changed the labels
        const testing = controllerTesting();
        const label = testing ? t('bind.stopTest', { seconds: Math.ceil((bind.testUntil - performance.now()) / 1000) }) : t('bind.test');
        if (test.textContent !== label) test.textContent = label;
        test.classList.toggle('testing', testing);
        const name = pad ? pad.id : t('stick.none');
        if (status.textContent !== name) status.textContent = status.title = name;
        const active = testing ? rows.filter((r) => pressed(r.target)) : [];
        const description = active.length ? active.map((r) => [r.label, r.race].filter(Boolean).join(' · ')).join(' / ') : t('bind.diagram');
        if (hint.textContent !== description) hint.textContent = description;
      }
      buttons.forEach((b, i) => {
        if (levels[i] === pressure[i]) return;
        levels[i] = pressure[i];
        b.classList.toggle('down', pressed(i));
        b.style.setProperty('--pressure', `${100 * pressure[i]}%`);
      });
      const travel = device ? bindingAxes(pad, layout) :
        [pressure[19] - pressure[18], pressure[17] - pressure[16], pressure[23] - pressure[22], pressure[21] - pressure[20]];
      for (let i = 0; i < 4; i += 2) {
        if (travel[i] === axes[i] && travel[i + 1] === axes[i + 1]) continue;
        axes[i] = travel[i]; axes[i + 1] = travel[i + 1];
        buttons[8 + i / 2].firstChild.style.transform = `translate(${8 * travel[i]}px, ${8 * travel[i + 1]}px)`;
      }
    }
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
  return diagram;
}

function bindingsHeader() {
  if (!bind.layouts) {
    loadBindings().then(renderRows).catch((e) => { bind.note = String(e); bind.bad = true; });
    return [];
  }
  const s = bind.schema, device = bind.device, layout = bind.layouts[device];
  const out = [el('div', { class: 'row bind-devices' },
    el('div', { class: 'seg', role: 'radiogroup', 'aria-label': t('bind.title') }, s.devices.map((d, i) => el('button', {
      class: i === device ? 'on' : '', role: 'radio', 'aria-checked': String(i === device),
      onclick: () => { stopBindingInput(); bind.device = i; bind.note = ''; renderRows(); },
    }, d.label))))];
  if (bind.note) out.push(el('div', { class: `row bind-note${bind.bad ? ' bad' : ''}`, role: 'status' }, bind.note));
  out.push(bindingDiagram(bindingRows(s, layout, device, connectedKind()), device, layout));
  return out;
}

// The full list also includes the keyboard's stick directions and the layout switches.
function bindingsBlock() {
  if (!bind.layouts) return [];
  const s = bind.schema, device = bind.device, layout = bind.layouts[device];
  const out = [el('div', { class: 'row bind-intro' },
    el('div', { class: 'l' }, t('bind.title'), el('small', {}, t(device === 0 ? 'bind.keysHint' : 'bind.padHint'))))];
  for (const r of bindingRows(s, layout, device, connectedKind())) {
    const waitingHere = bind.capture && bind.capture.target === r.target;
    out.push(el('div', { class: 'row bind' },
      el('div', { class: 'l' }, r.label, r.race ? el('small', {}, r.race) : null),
      waitingHere ? el('button', { class: 'link quiet', onclick: () => { const { slot } = bind.capture; bind.capture = null;
        bindEdit(device, { edit: 'clear', target: r.target, slot }); } }, t('bind.clear')) : null,
      bindingSlot(device, r, 0), bindingSlot(device, r, 1)));
  }
  if (device > 0) {
    const option = (key, on, edit) => el('div', { class: 'row' }, el('div', { class: 'l' }, t(key)),
      el('button', { class: 'sw', role: 'switch', 'aria-checked': String(on), 'aria-label': t(key),
        onclick: () => bindEdit(device, { ...edit, on: !on }) }));
    out.push(option('bind.swapSticks', layout.swap_sticks, { edit: 'swap' }));
    for (const [bit, label, help] of SHOULDERS) {
      const on = !!((layout.swap_shoulders ?? 0) & bit);
      out.push(el('div', { class: 'row' }, el('div', { class: 'l' }, t(label), el('small', {}, t(help))),
        el('button', { class: 'sw', role: 'switch', 'aria-checked': String(on), 'aria-label': t(label),
          onclick: () => bindEdit(device, { edit: 'shoulders', input: bit, on: !on }) })));
    }
    for (const [bit, label] of INVERTS) out.push(option(label, !!(layout.invert & bit), { edit: 'invert', input: bit }));
  }
  out.push(el('div', { class: 'row' }, el('div', { class: 'l' }, el('small', {}, t('bind.howTo'))),
    el('button', { class: 'btn', onclick: () => bindEdit(device, { edit: 'reset' }) }, icon('i-undo'), t('bind.reset', { device: s.devices[device].label }))));
  return out;
}

// The tab's Reset: every layout back to the defaults.
async function resetBindings() {
  if (!bind.schema) await loadBindings();
  for (let d = 0; d < bind.schema.devices.length; d++) await bindEdit(d, { edit: 'reset' });
  bind.note = '';
}

if (typeof module !== 'undefined') module.exports = { padKind, inputWord, keyOfCode, padInputPressed, placeOf, bindingRows, resetBindings, bind,
  bindingPad, bindingAxes, bindingLevels, PAD_SPOTS, bindCapturing, stopBindingInput };
