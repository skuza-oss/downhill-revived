// The launcher's handoff gate (port/launcher/ui/bridge.js, finding 228) and the page's own handlers
// that use it, without a window:
// - the gate itself (orderedCalls): a setting operation with several writes is one unit, PLAY waits
//   for it and for every pending write, looking again after each change; a second handoff during
//   the transition is the same one; nothing new is written once PLAY went out; a save that never
//   answers cancels the handoff after the deadline instead of starting the game over it;
// - the same with slow saves over each transport the page runs on: the desktop's Tauri invoke,
//   Android's posted MessagePort, iOS's injected bridge_ios.js: the native side sees every write
//   before `play`, and one `play` only;
// - app.js itself (its resetTab, play and discAnswer, run with stand-ins for the drawing): a reset
//   of a tab with Performance mode followed at once by PLAY; PLAY over a save that never answers:
//   cancelled with its message and a retry; a delete of the original disc file that the native
//   side refuses (false) or fails (a rejected call): asked again, never said deleted.
//     node port/launcher/test_handoff.js
'use strict';
const fs = require('fs');
const path = require('path');
const vm = require('vm');
const assert = require('assert');

const ui = (f) => fs.readFileSync(path.join(__dirname, 'ui', f), 'utf8');
const root = path.join(__dirname, '..', '..');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const timers = { setTimeout, clearTimeout, setImmediate };

// ---- the gate on its own, with a fake native side that answers when told
function fakeNative() {
  const seen = [], open = [];
  const call = (name, args) => new Promise((resolve, reject) => { seen.push(name); open.push({ name, args, resolve, reject }); });
  return { seen, open, call };
}

async function gateAlone() {
  const { orderedCalls } = (() => { const s = { module: { exports: {} }, console, ...timers }; vm.runInNewContext(ui('bridge.js'), s); return s.module.exports; })();
  // a multi-write operation (Performance mode's three keys), then PLAY at once
  {
    const n = fakeNative();
    const call = orderedCalls(n.call, 2000);
    const op = call.operation(async () => {
      for (const k of ['shadows', 'lens_flare', 'particles']) await call('save_setting', { key: k, value: '0' });
    });
    const played = call('play', {});
    const editor = call('play', { edit_touch_layout: true });   // the editor row during the transition
    assert.strictEqual(editor, played, 'a second handoff is the same one');
    for (let i = 0; i < 3; i++) {
      await sleep(5);
      assert.ok(!n.seen.includes('play'), `play waits: write ${i + 1} of 3 still to come`);
      n.open[i].resolve(null);
    }
    await op;
    await sleep(5);
    assert.deepStrictEqual(n.seen, ['save_setting', 'save_setting', 'save_setting', 'play']);
    // once PLAY went out: no new operation, no write
    await call.operation(async () => {}).then(() => assert.fail('no operation after the handoff began'), (e) => assert.strictEqual(e.code, 'footer.handoffBusy'));
    await call('save_setting', { key: 'fps', value: '60' }).then(() => assert.fail('no write after play went out'), (e) => assert.strictEqual(e.code, 'footer.handoffBusy'));
    n.open[3].resolve(null);
    assert.strictEqual(await played, null);
    assert.deepStrictEqual(n.seen, ['save_setting', 'save_setting', 'save_setting', 'play'], 'one play');
    // after the handoff (the desktop's launcher stays): settings can be changed again
    const later = call('save_setting', { key: 'fps', value: '60' });
    n.open[4].resolve(null);
    await later;
  }
  // a failed write counts as answered; a read is never held back
  {
    const n = fakeNative();
    const call = orderedCalls(n.call, 2000);
    call('save_setting', { key: 'fps', value: '120' }).catch(() => {});
    const played = call('play', {});
    call('snapshot');
    await sleep(5);
    assert.deepStrictEqual(n.seen, ['save_setting', 'snapshot']);
    n.open[0].reject({ code: 'x' });
    await sleep(5);
    assert.deepStrictEqual(n.seen, ['save_setting', 'snapshot', 'play']);
    n.open[2].resolve(null);
    await played;
  }
  // a save that never answers: the handoff is cancelled after the deadline, not performed; the save
  // stays pending, and the next PLAY waits for it again
  {
    const n = fakeNative();
    const call = orderedCalls(n.call, 120);
    call('save_setting', { key: 'fps', value: '120' });
    const t0 = Date.now();
    await call('play', {}).then(() => assert.fail('no game over an unfinished write'), (e) => assert.strictEqual(e.code, 'footer.handoffStuck'));
    assert.ok(Date.now() - t0 >= 110, 'cancelled at the deadline');
    assert.deepStrictEqual(n.seen, ['save_setting'], 'play never went out');
    const again = call('play', {});
    await sleep(20);
    assert.deepStrictEqual(n.seen, ['save_setting'], 'the retry waits for the same save');
    n.open[0].resolve(null);
    await sleep(5);
    assert.deepStrictEqual(n.seen, ['save_setting', 'play']);
    n.open[1].resolve(null);
    await again;
    // an operation stuck between two writes is waited for the same way
    const stuck = call.operation(() => new Promise(() => {}));
    await call('install_update', {}).then(() => assert.fail(), (e) => assert.strictEqual(e.code, 'footer.handoffStuck'));
    assert.ok(stuck);
  }
}

// ---- each transport with slow saves: a three-write operation, then PLAY and the editor row at once
const SLOW = 25;
async function transportCase(name, bridge, seen) {
  const op = bridge.operation(async () => {
    for (const k of ['shadows', 'lens_flare', 'particles']) await bridge.call('save_setting', { key: k, value: '0' });
  });
  const played = bridge.call('play', {});
  bridge.call('play', { edit_touch_layout: true });
  await op;
  await played;
  await sleep(SLOW * 2);
  assert.deepStrictEqual(seen.filter((c) => c !== 'snapshot'), ['save_setting', 'save_setting', 'save_setting', 'play'], `${name}: every write before play, one play`);
}

async function tauri() {
  const seen = [];
  const page = {
    window: { __TAURI__: { core: { invoke: async (name) => { seen.push(name); await sleep(SLOW); return null; } }, event: { listen: async () => () => {} } } },
    module: { exports: {} }, console, ...timers,
  };
  vm.createContext(page);
  vm.runInContext(ui('bridge.js'), page);
  const bridge = vm.runInContext('bridge', page);
  assert.strictEqual(bridge.kind, 'tauri');
  await transportCase('desktop (Tauri)', bridge, seen);
}

async function android() {
  const seen = [];
  const listeners = [];
  const window = { addEventListener: (type, f) => listeners.push(f) };
  const page = { window, module: { exports: {} }, console, ...timers };
  vm.runInNewContext(ui('bridge.js'), page);
  const bridge = page.module.exports.messageBridge(window);
  // LauncherBridge: answers each call after SLOW ms, in arrival order (its settings queue)
  const port = {
    start() {},
    postMessage(text) {
      const m = JSON.parse(text);
      seen.push(m.call);
      setTimeout(() => port.onmessage({ data: JSON.stringify({ id: m.id, ok: true, value: null }) }), SLOW);
    },
  };
  listeners.forEach((f) => f({ data: 'dhd-bridge', ports: [port] }));
  await bridge.ready;
  await transportCase('Android (MessagePort)', bridge, seen);
}

async function ios() {
  const seen = [];
  const listeners = [];
  let deliver = null;
  const window = {
    addEventListener: (type, f) => { if (type === 'message') listeners.push(f); },
    postMessage: (data, origin, ports) => setImmediate(() => listeners.forEach((f) => f({ data, ports }))),
    webkit: { messageHandlers: { dhd: { postMessage: (text) => {
      const m = JSON.parse(text);
      seen.push(m.call);
      setTimeout(() => deliver(JSON.stringify({ id: m.id, ok: true, value: null })), SLOW);
    } } } },
  };
  const page = { window, module: { exports: {} }, console, ...timers };
  vm.runInNewContext(ui('bridge.js'), page);
  const bridge = page.module.exports.messageBridge(window);
  const appWorld = { window, MessageChannel, console };
  vm.runInNewContext(fs.readFileSync(path.join(root, 'port/ios/app/bridge_ios.js'), 'utf8'), appWorld);
  deliver = appWorld.dhdDeliver;
  await bridge.ready;
  await transportCase('iOS (bridge_ios.js)', bridge, seen);
}

// ---- app.js's own handlers, the page's scripts loaded as index.html loads them, with stand-ins for
// the drawing (every DOM call answers a do-nothing element) and a Tauri stand-in as the native side
function pageWithApp(invoke) {
  const nothing = new Proxy(function () {}, {
    get: (target, key) => (key === Symbol.toPrimitive ? () => '' : key === Symbol.iterator ? function* () {} : key === 'then' ? undefined : nothing),
    apply: () => nothing,
    set: () => true,
  });
  const window = {
    __TAURI__: { core: { invoke }, event: { listen: async () => () => {} } },
    addEventListener() {}, matchMedia: () => nothing,
  };
  const page = {
    window, document: nothing, navigator: { languages: ['en'] }, addEventListener() {}, getComputedStyle: () => nothing,
    requestAnimationFrame: () => 0, console: { ...console, warn() {} }, Intl, ...timers,
  };
  vm.createContext(page);
  const order = [...ui('index.html').matchAll(/<script src="([^"]+)"><\/script>/g)].map((m) => m[1]).filter((f) => f !== 'pad.js');
  for (const f of order) vm.runInContext(ui(f), page, { filename: f });
  // the drawing and the footer's words are stand-ins; the logic under test is app.js's
  vm.runInContext(`renderAll = renderRows = renderFooter = renderTabs = () => {};
    globalThis.flashed = []; globalThis.failed = [];
    flash = (text) => flashed.push(text); fail = (text, fix) => failed.push({ text, fix });
    t = (key) => key;`, page);
  return page;
}

async function appHandlers() {
  // Both writes are part of the same handoff. Managed installs make no update request.
  {
    const seen = [];
    const page = pageWithApp(async (name, args) => {
      if (name === 'snapshot') return new Promise(() => {});
      seen.push(name === 'save_setting' ? [args.key, args.value] : name);
      return true;
    });
    await vm.runInContext(`caps = new Set(['graphics-api', 'managed-updates']);
      state.settings = { reflex: 'off', frame_warp: '0', auto_update: 'on' };
      (async () => {
        await checkUpdate();
        await save('frame_warp', '1', 'warp');
        await save('reflex', 'off', 'reflex');
      })()`, page);
    assert.deepStrictEqual(seen, [['reflex', 'on'], ['frame_warp', '1'], ['frame_warp', '0'], ['reflex', 'off']]);
  }
  // A single action sets prerequisites before PLAY. Respect existing SR, Boost and AA.
  {
    const seen = [];
    const page = pageWithApp(async (name, args) => {
      if (name === 'snapshot') return new Promise(() => {});
      seen.push(name === 'save_setting' ? [args.key, args.value] : name);
      await sleep(SLOW);
      return name === 'play' ? ['row.fg'] : null;
    });
    vm.runInContext(`caps = new Set(['graphics-api', 'close-game', 'nr-scale']);
      state.settings = { graphics_api: 'dx12', renderer: 'native', dlss: 'off', dlss_nr: '0',
        dlss_fg: '0', aa: 'smaa', reflex: 'off' };`, page);
    const save = (key, value) => vm.runInContext(`save('${key}', '${value}', 'label')`, page);
    const on = (key) => vm.runInContext(`TABS[0][1].find((r) => r.key === '${key}').when()`, page);
    assert.ok(on('aa') && on('scale'));
    await Promise.all([save('dlss_fg', '1'), vm.runInContext('play()', page)]);
    assert.deepStrictEqual(seen, [['dlss', 'dlaa'], ['reflex', 'on'], ['dlss_fg', '1'], 'play']);
    assert.strictEqual(vm.runInContext('state.unavailable[0]', page), 'row.fg');
    assert.strictEqual(vm.runInContext('state.preparing', page), null);
    assert.ok(!on('aa') && !on('scale'));
    assert.strictEqual(vm.runInContext("get('aa')", page), 'smaa');
    await save('reflex', 'off');
    assert.deepStrictEqual(seen.slice(-2), [['dlss_fg', '0'], ['reflex', 'off']]);
    await save('dlss', 'off');
    assert.ok(!on('dlss_nr_scale'));
    await save('dlss_nr', '1');
    assert.deepStrictEqual(seen.slice(-2), [['dlss', 'dlaa'], ['dlss_nr', '1']]);
    assert.ok(on('dlss_nr_scale'));
    const beforeScale = seen.length;
    for (const value of ['0.5', 'auto']) await save('dlss_nr_scale', value);
    assert.deepStrictEqual(seen.slice(beforeScale), [['dlss_nr_scale', '0.5'], ['dlss_nr_scale', 'auto']]);
    assert.strictEqual(vm.runInContext("get('dlss')", page), 'dlaa');
    await save('dlss', 'quality');
    await save('reflex', 'boost');
    await save('dlss_fg', '1');
    assert.deepStrictEqual(seen.slice(-3), [['dlss', 'quality'], ['reflex', 'boost'], ['dlss_fg', '1']]);
    await save('graphics_api', 'vulkan');
    assert.ok(on('aa') && on('scale') && !on('dlss') && !on('dlss_nr') && !on('dlss_fg') && !on('dlss_nr_scale'));
    await save('graphics_api', 'dx12');
    assert.ok(on('dlss') && on('dlss_nr') && on('dlss_fg') && on('dlss_nr_scale'));
    assert.strictEqual(vm.runInContext("get('dlss_nr_scale')", page), 'auto');
    await save('dlss', 'off');
    assert.deepStrictEqual(seen.slice(-3), [['dlss_nr', '0'], ['dlss_fg', '0'], ['dlss', 'off']]);
    assert.ok(on('aa') && on('scale'));
    vm.runInContext("state.settings.renderer = 'exact'", page);
    assert.ok(!on('dlss') && !on('dlss_nr') && !on('dlss_fg') && !on('dlss_nr_scale'));
  }
  // Reset of a tab whose rows are a setting and Performance mode (three keys), then PLAY at once
  {
    const seen = [];
    const page = pageWithApp(async (name) => {
      if (name === 'snapshot') return new Promise(() => {});   // the page's own start waits for ever
      seen.push(name);
      await sleep(SLOW);
      return null;
    });
    vm.runInContext(`tabs = [['graphics', [{ key: 'fps', type: 'select' }, { key: 'shadows', type: 'performance' }]]];
      state.tab = 0;
      state.schema = { fps: { default: '60' }, shadows: { default: '1' }, lens_flare: { default: '1' }, particles: { default: '1' } };
      caps = new Set(['touch-settings']);`, page);
    const reset = vm.runInContext('resetTab()', page);
    const played = vm.runInContext('play()', page);
    vm.runInContext('play({ editTouchLayout: true })', page);
    await reset;
    await played;
    await sleep(SLOW * 2);
    assert.deepStrictEqual(seen, ['save_setting', 'save_setting', 'save_setting', 'save_setting', 'play'], 'resetTab: its four writes, then one play');
    assert.strictEqual(vm.runInContext('JSON.stringify(failed)', page), '[]');
  }
  // a save that never answers: PLAY is cancelled at the gate's deadline with its message and a
  // retry; the retry, once the save has answered, starts the game
  {
    const seen = [];
    let answerSave = null;
    const page = pageWithApp((name) => {
      if (name === 'snapshot') return new Promise(() => {});
      seen.push(name);
      if (name === 'save_setting') return new Promise((resolve) => { answerSave = resolve; });
      return Promise.resolve(null);
    });
    vm.runInContext(`caps = new Set(['touch-settings']); save('fps', '120', 'x');`, page);
    await vm.runInContext('play()', page);
    assert.deepStrictEqual(seen, ['save_setting'], 'no play over an unfinished write');
    const failure = vm.runInContext('failed[0]', page);
    assert.strictEqual(failure.text, 'footer.handoffStuck', 'the message is shown');
    assert.strictEqual(failure.fix.label, 'footer.tryAgain', 'with a retry');
    answerSave(null);
    await failure.fix.onclick();
    assert.deepStrictEqual(seen, ['save_setting', 'play']);
  }
  // discAnswer(true): the native side answers false, then a rejected call: the question is asked
  // again and nothing says the file is gone; then true: kept, and the deletion is said
  for (const [answer, why] of [[false, 'refused'], [new Error('provider threw'), 'rejected']]) {
    const page = pageWithApp(async (name) => {
      if (name === 'snapshot') return new Promise(() => {});
      if (name === 'delete_original') { if (answer instanceof Error) throw answer; return answer; }
      return null;
    });
    vm.runInContext(`state.disc = { stage: 'done', job: 7, deletable: true, size: 2600000000 };`, page);
    await vm.runInContext('discAnswer(true)', page);
    const disc = vm.runInContext('state.disc', page);
    assert.strictEqual(disc.stage, 'done', `${why}: asked again`);
    assert.strictEqual(disc.deleteFailed, true, `${why}: says it failed`);
    assert.strictEqual(vm.runInContext('JSON.stringify(flashed)', page), '[]', `${why}: never "deleted"`);
  }
  {
    const page = pageWithApp(async (name) => (name === 'snapshot' ? new Promise(() => {}) : name === 'delete_original' ? true : null));
    vm.runInContext(`state.disc = { stage: 'done', job: 7, deletable: true, size: 2600000000 };`, page);
    await vm.runInContext('discAnswer(true)', page);
    assert.strictEqual(vm.runInContext('state.disc.stage', page), 'kept');
    assert.strictEqual(vm.runInContext('JSON.stringify(flashed)', page), '["disc.deleted"]');
  }
}

// The rows a platform's caps give (finding 284): Graphics API on Windows' launcher only (cap
// graphics-api), next to Resolution; Stick on a touch device's Touch tab, dimmed while the D-pad
// steers, as the game's TOUCH CONTROLS page dims it.
async function capsRows() {
  const page = pageWithApp(async () => new Promise(() => {}));
  const rowsOf = (caps, tab) => JSON.parse(vm.runInContext(`caps = new Set(${JSON.stringify(caps)});
    JSON.stringify((TABS.find(([k]) => k === '${tab}') || [0, []])[1].filter((r) => !r.needs || has(r.needs)).map((r) => r.key || r.label))`, page));
  const windows = ['window', 'pc-settings', 'graphics-api'];
  assert.deepStrictEqual(rowsOf(windows, 'graphics').slice(0, 2), ['scale', 'graphics_api'], 'Windows: Graphics API after Resolution');
  for (const caps of [['window', 'pc-settings'], ['touch-settings']]) {
    assert.ok(!rowsOf(caps, 'graphics').includes('graphics_api'), `no Graphics API with ${caps}`);
  }
  assert.ok(!rowsOf(windows, 'graphics').includes('dlss_nr_scale'), 'no NR sizing without the community runtime');
  const experimental = [...windows, 'dlss', 'dlss-nr', 'dlss-fg', 'frame-warp'];
  const community = rowsOf([...experimental, 'nr-scale'], 'graphics');
  assert.strictEqual(community.indexOf('dlss_nr_scale'), community.indexOf('dlss_nr') + 1);
  assert.strictEqual(vm.runInContext("TABS[0][1].find(r => r.key === 'dlss_nr_scale').hideOff", page), true);
  for (const key of ['dlss', 'dlss_nr', 'dlss_fg', 'reflex', 'frame_warp', 'warp_reach']) {
    assert.strictEqual(rowsOf(windows, 'graphics').includes(key), key === 'reflex');
    assert.ok(rowsOf(experimental, 'graphics').includes(key));
    assert.ok(!rowsOf(['touch-settings'], 'graphics').includes(key));
    assert.ok(!rowsOf(['window', 'pc-settings'], 'graphics').includes(key));
  }
  for (const key of ['aa', 'af']) assert.ok(rowsOf(['touch-settings'], 'graphics').includes(key));
  const touch = rowsOf(['touch-settings'], 'touch');
  assert.deepStrictEqual(touch.slice(0, 4), ['touch_preset', 'touch_hand', 'touch_steer', 'touch_stick'], 'Stick after Steer With');
  assert.ok(!rowsOf(windows, 'touch').includes('touch_stick'), 'no Touch rows on a PC');
  const alive = (steer) => vm.runInContext(`state.settings = { touch_steer: '${steer}' };
    TABS.find(([k]) => k === 'touch')[1].find((r) => r.key === 'touch_stick').when()`, page);
  assert.strictEqual(alive('stick'), true);
  assert.strictEqual(alive('tilt'), true);
  assert.strictEqual(alive('both'), true);
  assert.ok(touch.includes('touch_stick_range') && touch.includes('touch_opacity'));
  for (const steer of ['both', 'stick', 'tilt', 'dpad'])
    assert.strictEqual(vm.runInContext(`state.settings = { touch_steer: '${steer}' };
      TABS.find(([k]) => k === 'touch')[1].find((r) => r.key === 'touch_stick_range').when()`, page), steer !== 'dpad');
  assert.strictEqual(alive('dpad'), false, 'dimmed while the D-pad steers');
  // a dimmed segmented row's buttons are disabled and save nothing, even when one is activated
  // (a focused option the redraw put the focus back on); alive, they save
  vm.runInContext(`globalThis.saved = [];
    save = async (key, value) => { saved.push(key + '=' + value); };
    state.schema = { touch_stick: { choices: [['floating', 'Floating'], ['fixed', 'Fixed']] } };
    state.settings = { touch_steer: 'dpad', touch_stick: 'floating' };
    globalThis.fakeEl = (tag) => ({ tag, attrs: {}, on: {}, kids: [], setAttribute(k, v) { this.attrs[k] = v; },
      addEventListener(k, f) { this.on[k] = f; }, append(k) { this.kids.push(k); } });
    document = { createElement: fakeEl, createElementNS: (ns, tag) => fakeEl(tag) };`, page);
  const press = (off) => vm.runInContext(`(() => { saved = [];
    const seg = control(TABS.find(([k]) => k === 'touch')[1].find((r) => r.key === 'touch_stick'), ${off});
    for (const b of seg.kids) b.on.click();
    return JSON.stringify({ disabled: seg.kids.map((b) => 'disabled' in b.attrs), saved }); })()`, page);
  assert.deepStrictEqual(JSON.parse(press(true)), { disabled: [true, true], saved: [] }, 'a dimmed Stick row saves nothing');
  assert.deepStrictEqual(JSON.parse(press(false)), { disabled: [false, false], saved: ['touch_stick=floating', 'touch_stick=fixed'] });
  // Changing a select refreshes other rows immediately, even when its own hint is static.
  // Starting on D-pad, choosing both must enable the two stick rows without changing tabs.
  vm.runInContext(`state.schema.touch_steer = { choices: [['dpad', 'D-pad'], ['both', 'Stick + D-pad']] };
    const touchRows = TABS.find(([k]) => k === 'touch')[1];
    globalThis.refreshes = [];
    save = async (key, value) => { state.settings[key] = value; };
    renderRows = () => refreshes.push(['touch_stick', 'touch_stick_range'].every((key) => touchRows.find((r) => r.key === key).when()));
    const steering = control(touchRows.find((r) => r.key === 'touch_steer'), false).kids[0];
    steering.on.change({ target: { value: 'both' } });`, page);
  await new Promise(setImmediate);
  assert.strictEqual(vm.runInContext('JSON.stringify(refreshes)', page), '[true]', 'Stick + D-pad refreshes the stick rows');
}

(async () => {
  await capsRows();
  await gateAlone();
  await tauri();
  await android();
  await ios();
  await appHandlers();
  console.log('test_handoff: ok');
  process.exit(0);   // iOS's MessageChannel ports would keep node waiting
})().catch((e) => { console.error(e); process.exit(1); });
