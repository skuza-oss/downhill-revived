# The launcher's bridge

One launcher page (`ui/`) runs on every platform (finding 225). Everything that touches files, the
network or the game goes through one interface, `ui/bridge.js`: `bridge.call(name, args)` returns a
promise, `bridge.on(event, handler)` hears events. The names, arguments and results are the same on
every platform; the page learns what a platform can do only from the snapshot's `caps`.

| Platform | Native side | Transport |
|---|---|---|
| Windows, macOS, Linux | `src-tauri/src/main.rs` (Tauri commands and events) | `window.__TAURI__` |
| Android | `port/android/.../LauncherActivity.java`, `LauncherBridge.java`, `port/host/android_launcher.c` | a `MessagePort` |
| iOS | `port/ios/app/launcher.m` (the web view, UIKit's parts), `port/ios/host/launcher_calls.c` (the calls) | a `MessagePort` that `port/ios/app/bridge_ios.js` posts |

## Transport on a phone

The page is the app's own files, served under one origin (Android:
`https://appassets.androidplatform.net/launcher/`, from the APK's `assets/launcher/`). After the page
has loaded, the app posts the text `"dhd-bridge"` with one `MessagePort` to that origin only. The page
sends JSON text `{"id": n, "call": "name", "args": {...}}`; the app answers
`{"id": n, "ok": true, "value": ...}` or `{"id": n, "ok": false, "error": ...}`, and sends events as
`{"event": "name", "payload": {...}}`. No other page can reach the bridge, the web view loads nothing
else (every other request is refused, navigation is blocked), and the page's content security policy
allows its own files only (`default-src 'self'`, no inline script, no network).

**The oldest WebView (finding 273).** The page runs on Chromium 80 (Android System WebView 80);
`test_launcher_ui.js` refuses the syntax, APIs and CSS newer than that. `ui/boot.js`, the first
script and the only ES5 one, puts a phone's layout on before anything draws (the title bar and
Patch notes stay hidden until the snapshot's caps show them); on an older Android WebView it shows
"Update Android System WebView" with the version found and a Play Store button (`open_link`
`webview`, sent over the same port); any other start that fails before `app.js` says it started
shows its error in one line. Android logs the WebView's package and version (launcher.log, Share
log's `device:` line).

An error is either a string (shown as it is) or `{"code": "<string table key>", "params": {...}}`,
which the page words in the player's language (`ui/lang/en.json`).

**Order of the settings writes (finding 228).** `bridge.js`'s handoff gate: a setting change the
page makes is one operation from its first write to its last (`bridge.operation`: Performance mode's
three keys, a tab's reset, the rider name's check and save). `play` and `install_update` are sent
only when no operation is in progress and no `save_setting` / `controls_edit` is unanswered,
looked at again after every change; once a handoff has begun, a new operation is refused
(`footer.handoffBusy`), no write is sent after the handoff went out, and a second handoff (PLAY twice,
the editor row during the transition) is the same one. So a game never starts on a dhd.ini the
launcher is still writing, or with only part of a change applied. A handoff that can't go within 5 s
(a save that never answers: a stuck native call, a broken port) is cancelled, not performed: its
promise rejects with `{code: "footer.handoffStuck"}`, the page says so with a Try again, and the
outstanding save stays pending, so the next try waits for it again. A phone's native side runs `snapshot`
(which may save `iso`), `save_setting` and `play` one at a time in the order they arrived (Android:
`LauncherBridge.ordered`, one single-thread queue) and keeps long calls (`check_disc`'s hashing,
`check_update`, the picker) off that queue; the settings crate's `save` is itself one transaction at
a time per process, with a temporary file of its own. iOS does the same with a ticket per dhd.ini
call, served in arrival order (`launcher_calls.h`, finding 227).

## Capabilities (`snapshot().caps`)

| Cap | The page then | Desktop | Phone |
|---|---|---|---|
| `window` | draws its own title bar (minimize, close) | yes | |
| `pc-settings` | shows the PC's settings rows (display, window size, V-Sync, texture pack, server, Discord) | yes | |
| `graphics-api` | shows Graphics API (Direct3D 12 or Vulkan, setting `graphics_api`) and Reflex on the Graphics tab | Windows |
| `frame-warp`, `dlss`, `dlss-nr`, `nr-scale`, `dlss-fg` | experimental Frame Warp and reach, DLSS modes, Neural Rendering, its working resolution on compatible hardware, and Frame Generation respectively | Windows experimental builds only | |
| `bindings` | shows the Controls tab (keys and controller buttons, the stick picture) | yes | |
| `server` | asks `server_status` and shows the race server's line | yes | |
| `install-update` | installs a newer release itself (`install_update`) | yes | |
| `managed-updates` | asks no `check_update` and hides the Updates row: RecompLauncher installs the releases (started with `RECOMPLAUNCHER=1`; the desktop then has no `install-update` or `patch-notes`) | from RecompLauncher | |
| `patch-notes` | shows the Patch notes page and the release notes on Play | yes | |
| `close-game` | stays open while the game runs (`game-exited`, `stop_game`) | yes | |
| `touch-settings` | shows a touch device's settings (resolution up to `scale_max`, performance mode, widescreen, the Touch tab) | | yes |
| `disc-import` | imports the disc image into the app (`pick_disc` starts a copy; `disc-import` events) | | yes |
| `direct-start` | shows "Open the launcher at every start" (setting `launcher`) | | yes |
| `share-log` | offers Share log (Help page, the crash note) | | yes |
| `help` | shows the Help page (version, links, licences) and drops the footer's links | | yes |
| `files-folder` | says on the first-start page that an .iso moved into the app's folder in Files is found under any name | | iOS |
| `touch-editor` | shows "Edit the touch layout" (`play` with `edit_touch_layout`; what each phone does: "`play` with `edit_touch_layout`" below) | | yes |

## Calls

| Call | Args | Value | Notes |
|---|---|---|---|
| `snapshot` | | `{version, caps, native_window_controls, settings, game_found, running, disc_problem, texture_pack, played, scale, scale_max?, disc_size?, free_space?, last_exit?, start_note?, reopen?}` | `settings`: every setting's value (dhd.ini's, else its default), the settings crate's `values_json`. `disc_problem`: why the disc can't be used, else null. `scale`: the last run's resolution report or null. Phones add `scale_max`, `disc_size`, `free_space` (bytes), `last_exit` (`{why}` once after a run that closed unexpectedly, else null), `start_note` (Android: `"performance"` once when this start turned Performance Mode on for a known weak GPU, finding 263, else null) and `reopen` (`"touch-editor"` once when the launcher shows again after the layout editor alone, else null: the page opens Settings at the Touch tab). |
| `settings_schema` | | `[{key, default, choices: [[value, label]], rule}]` | the settings crate's `schema_json`; `rule` is the rider name's `{letters, max, hint}` |
| `save_setting` | `{key, value}` | null | through the settings crate (`dhd_settings::save`): the other lines kept |
| `rider_name` | `{text}` | the name saved (`""` none) | `dhd_settings::name::normalise` |
| `check_update` | | `{release: {version, page, notes?, published?, size?} or null, newer}` | phones: the game's own check (`update_find`, `port/net/update_check.c`); an error `footer.checkFailed` when no source answers |
| `check_disc` | | `{path, usa}` | the online check (`dhd_disc`, with the game's `iso-check.txt`); desktop sends `disc-progress` while it hashes |
| `pick_disc` | | desktop: the path chosen, or null; phones: `{job}`, or null when cancelled | phones then send `disc-import` events for that job |
| `play` | phones: `{edit_touch_layout?}` | desktop: string array, phones: null | desktop: the row label keys for any optional DLSS or Frame Warp runtimes that failed to download or verify. The game starts without them and retries on the next Play. The launcher waits for `game-exited`; phones: the game takes the launcher's place. With `edit_touch_layout`: the touch layout editor, then the launcher again on Android, the game's menus on iOS ("`play` with `edit_touch_layout`" below) |
| `open_link` | `{url}` | null | `"discord"`, `"kofi"`, `"webview"` (Android System WebView's Play Store page, `ui/boot.js`) or a page of this repository (`launcher_link`, below) |
| `install_update` | `{release}` | | desktop (`install-update`) |
| `stop_game` | | | desktop (`close-game`) |
| `server_status` | | `{races, riders, min_version}` | desktop (`server`) |
| `open_folder` | | | desktop: the game's folder |
| `controls_schema`, `controls_state`, `controls_edit` | | | desktop (`bindings`), finding 157 |
| `retry_import` | `{job}` | `{job}` (a new job) | phones (`disc-import`): the same document again, after "not enough space" |
| `delete_original` | `{job}` | true when deleted | phones: the document the copy came from, when its provider allows |
| `share_log` | | null | phones (`share-log`): the system share sheet with the logs |
| `licences` | | text | phones (`help`): the licence texts the app carries |

## Events

| Event | Payload | From |
|---|---|---|
| `dlss-progress` | `[label, {done, total}]` | Windows, the row label key and bytes for each optional DLSS download during Play |
| `update-progress` | `{done, total}` | desktop, while `install_update` downloads |
| `disc-progress` | `{path, done, total}` | desktop, while `check_disc` hashes |
| `game-exited` | `{code, wants_update, played}` | desktop |
| `disc-import` | `{job, stage: "checking"}`, `{job, stage: "copying", done, total}`, `{job, stage: "done", deletable, size}`, `{job, stage: "problem", problem}` | phones (`ui/disc_flow.js` follows them) |
| `resumed` | | phones: the app came back to the front (the page reads the snapshot again) |

## iOS (finding 227)

The iOS app shows `ui/` in a `WKWebView` the same way: the files from the app bundle's `launcher/`
folder under one origin of its own, `dhd-launcher://app/` (a `WKURLSchemeHandler` that sends the
content security policy above as a response header and answers 403 to anything else), no other
loads, no navigation, a non-persistent data store. WKWebView has no call to post a port to a page,
so the app injects `bridge_ios.js` at the document's end in a content world of its own: it makes
the `MessageChannel`, posts one end to the page's window with `"dhd-bridge"` (the page's `bridge.js`
is the same as on Android) and carries the page's messages to the app's `dhd` message handler of
that world, and the app's answers and events back (`dhdDeliver`, called in that world). The page's
scripts see neither.

It reports `["touch-settings", "disc-import", "direct-start", "share-log", "help", "touch-editor", "files-folder"]`
and implements the phone calls in `launcher_calls.c`, over the code Android's launcher calls:

- `snapshot`, `settings_schema`, `save_setting`, `rider_name`: `dhd_settings_values_json`,
  `dhd_settings_schema_json`, `dhd_settings_save`, `dhd_settings_rider_name` on the app's
  Documents/dhd.ini; `scale_max` 6; `last_exit` once after a run that closed unexpectedly (the
  app's own run record, `port/ios/host/run_record.c`: iOS keeps no exit record an app can read).
- `pick_disc`, `retry_import`, `delete_original` and the `disc-import` events: the document picker
  for any file (opened in place), the boot check before and after (`host_disc_check`), the room,
  the copy with progress, the phones' shared import rules (`port/host/disc_import.c`: room,
  completeness, the copy's verdict, which import lands; Android's too), the rename over the old
  copy; a file already in the app's Documents is moved into place instead of copied.
  The same import, with its `disc-import` events, also starts without `pick_disc` (finding 240): for a
  document opened in the app ("Open in Downhill Revived", Info.plist's `.iso` type), and for an
  `.iso` under any name in Documents or Documents/Inbox that passes the boot check, looked for once
  the page listens (its first `check_update`) and at each return to the front while no accepted
  `SCUS-97177.iso` is there. Each step is logged to Documents/launcher.log, which Share log includes.
- `check_disc`: `dhd_disc_check` with `iso-check.txt` beside dhd.ini.
- `check_update`: `phone_update_find` (`port/host/phone.c`, the same as Android's) with latest.json's
  `ios` key.
- `play`: the game in the launcher's place (`DHD_LAUNCHER_CHECKED=1` when the page showed the update
  line). With `edit_touch_layout` iOS sets `DHD_TOUCH_EDIT_AT_START=1`: the editor opens over the
  game's menus and the game goes on after Done, because the editor alone would end the process,
  which closes an iOS app (it can't start itself again). This is where the phones differ: see
  "`play` with `edit_touch_layout`" below. `open_link` (`launcher_link`, the desktop's and Android's rule),
  `share_log` (the share sheet with one text file, written by `port/host/log_bundle.c` as on
  Android: the device, dhd-exit.txt, launcher.log, dhd.log, dhd-previous.log), `licences` (the
  app's LICENSE.txt and THIRD-PARTY-NOTICES.txt).
- `resumed` when the app becomes active again with the page on screen.

## `play` with `edit_touch_layout` (findings 226, 227, 228)

One call, one row on both phones; what follows Done differs, because only Android can bring a
launcher back after the game's process has ended:

- **Android**: the game starts as the layout editor alone (`--touch-editor` among the activity's
  arguments, `DhdActivity.getArguments`; finding 226: muted, no movies, the editor over a plain
  background). Its Done or Back saves `touch_edits` and ends the game as EXIT GAME does
  (`host_end`). `LauncherActivity` stays behind the game for this start only (the game's
  activity is `singleInstance`, a task of its own); when the game's process ends, Android brings the
  launcher's task back and starts it from its saved state, and the next snapshot's `reopen` is
  `"touch-editor"` once, so the page opens Settings at the Touch tab. That return is Android's own
  behaviour, not guaranteed on every maker's Android or when the task was removed: then the player
  is at the home screen, and a durable mark written before the game started
  (`LauncherActivity.editorMark`) makes the next start open the launcher at Touch all the same.
- **iOS**: the game starts with `DHD_TOUCH_EDIT_AT_START=1`: the editor opens over the game's menus
  once the start's movies are over (`touch_host.c`), and the game goes on after Done. An iOS app
  can't start itself again, so the editor alone's end would close the app; `reopen` is never set.
- The desktop has no `touch-editor` cap; `--touch-editor` / `DHD_TOUCH_EDITOR=1` also serve the
  tests (`docs/TESTING.md`).

## Boot-disc acceptance (finding 234)

Every native launcher and game boot uses `port/host/disc_check.c`: an ISO 9660 volume,
SYSTEM.CNF naming SCUS_971.77, and a file holding the whole nonzero declared volume.
Tauri compiles this C file and supplies a Rust file reader; Android's `DiscImage.check`
uses `disc_check_jni.c` with positional FileChannel reads (including seekable documents);
iOS and game boot use `host_disc_check`. Platform adapters retain player diagnostics,
including desktop's other-release table. This is separate from the online file hash.
The phones' import rules after the check (room, completeness against the source's size and the
volume, the copy's verdict, which import lands) are `port/host/disc_import.c` on both phones
(finding 242): Android reaches it through `DiscImage`'s natives in `disc_check_jni.c`.
The shared synthetic corpus is generated by `port/host/disc_fixtures.py` for C, Rust and JNI tests.

## Rules written once

- **Links** (`open_link`): `port/host/launcher_link.h` decides, for all three bridges (the desktop
  through `src-tauri/launcher_link.c`, Android through `Native.launcherLink`, iOS in
  `launcher_calls.c`); only the OS call that opens the link is per platform. It takes the aliases
  `discord`, `kofi` and `webview` and the pages of `https://github.com/skuza-oss/downhill-revived` (Help, release
  pages, the notes fallback, the disc problem's More link: every link the page sends), and refuses
  whitespace, controls, quotes, angle brackets, backslashes and dot segments (`..`, `%2e`). Its
  fixtures: `port/host/test_launcher_link.c`. The update's URLs keep their own, narrower rule
  (`net/update_check.c`, `update.rs`).
- **Phone update lookup**: the phone launchers' `check_update` and Android's direct-start notice
  (`port/host/android_update.c`, daily, not with `auto_update = off`) both use `port/host/phone.c`.
- **Phone scale limit**: `snapshot.scale_max` on phones is `NATIVE_PHONE_SCALE_MAX`
  (`port/render/include/dhd_limits.h`), the limit the renderer clamps to.
