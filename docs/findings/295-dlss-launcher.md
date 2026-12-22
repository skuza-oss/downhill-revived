# 295: DLSS settings and launcher downloads

Status: current
Checked: 2026-12-22

This finding describes experimental Windows builds only. See finding 298 for the build switches.

Branch `feat/graphics-controls` at 870c87c6, started 2026-12-16.

## Goal and acceptance

Offer DLSS Super Resolution, DLAA, DLSS 5 Neural Rendering and Frame Generation
in the Windows launcher for the native Direct3D 12 renderer. Play and `--play`
prepare the selected runtimes automatically. With DLSS off, Play skips the DLSS cache and
does not contact its download hosts. A failed download must still start the game.

Run `python port/tools/rustgs.py test -- -p dhd_settings`, the launcher tests
(`node port/launcher/test_handoff.js`, `node port/launcher/test_launcher_ui.js`,
`node port/launcher/test_controls.js` and the tests in the launcher's Rust crate), `python tools/check.py docs` and
`python port/tools/build_launcher.py`. Check that all pass. Rendering and GPU
support checks belong to the renderer findings.

## Progress

- [x] 2026-12-16: Add the settings, shared runtime pins, generated header and web corpus.
- [x] 2026-12-16: Add Windows graphics controls, progress and failure messages in eight
  languages, and automatic runtime downloads. Check the release launcher.
- [x] 2026-12-16: Separate the community NR package from the normal executable
  and keep Frame Generation under the game's control.

## Decisions

Keep the player's ordinary anti-aliasing choice for fallback. DLAA or Super Resolution
replaces it while active. Enabling either additional feature selects DLAA if needed.
Frame Generation also enables Reflex. Disabling Reflex clears Frame Generation,
and disabling DLSS clears both dependent features. The Windows settings loader
also applies the prerequisites to hand-edited files without writing them back.
Explicit environment variables retain precedence. All three settings default to off.

Play rechecks cached SHA-256 hashes before connecting. Download into a temporary
file in the destination folder with a fixed size limit. Verify the download before
opening a ZIP and verify every selected member before replacing any DLL. The
launcher reports download failures in the footer and `launcher.log`, keeps the
player's preferences and tries again on the next Play. A failure in either
optional enhancement still allows the other to install when the base DLL is ready.

The launcher's download list follows VODKA's runtime manifest. The SHA-256 pins live
in `dhd_settings` for both the launcher and renderer. Store the
[NVIDIA DLSS release](https://github.com/NVIDIA/DLSS/tree/9981c6350dc58c0ce21f024fd65e31e851c31689)
and signed Neural Rendering libraries in the player's `dlss` folder. The six
[Streamline 2.14.16](https://github.com/NVIDIA-RTX/Streamline/releases/tag/v2.14.16)
release libraries go in `dlss/streamline`. The
[Streamline build manifest](https://github.com/NVIDIA-RTX/Streamline/blob/v2.14.16/CMakeLists.txt)
lists the common, Reflex and Frame Generation dependencies.

With Frame Generation selected, DXGI checks for consumer RTX 20 or 30 cards.
An integrated GPU can coexist with the RTX adapter. An unknown NVIDIA model or a
mixed NVIDIA configuration skips the community download. The renderer checks its
actual adapter before selecting a provider. On a matching machine, install the
[dlssg_for_sm86 0.4.3-bugfix2 release](https://github.com/sdli1995/dlssg_for_sm86/releases/tag/0.4.3-bugfix2)
alongside Streamline. The 145,644,848-byte archive and four FG binaries plus
third-party notices use the pins in VODKA's runtime manifest. The launcher stores
the entry library as `dlss/sm86/dlssg_sm86.dll` for explicit loading. It installs
neither an application-directory proxy nor the SR and RR replacements for FG alone. The release
notices reproduce the MIT license for the project's C++ source and distinguish
the binary kernel pack and original NVIDIA runtime.

## Surprises

The [NR-v0.10.11 archive](https://github.com/ShyVortex/dlss-unlocked/releases/tag/NR-v0.10.11)
contains two files with the same base name. Only
`OptiScaler/streamline/nvngx_dlssnr.dll` matches the NVIDIA-signed 310.9.16 pin.
For the signed path, extract only that file. The top-level DLL is the unsigned
community model and needs the accompanying OptiScaler package (finding 293).

On a matching RTX 20, 30 or 40 series system, the launcher stages a private
game copy for Neural Rendering. Other GPUs and ambiguous combinations retain
the signed path. Keep the cache and the per-run copy under
`dlss-nr/NR-v0.10.11` in the data folder. The app-local DXGI proxy belongs
only beside the private copy. The normal executable directory stays untouched.
The game keeps its ordinary data and settings. Disable its own NR pass for
this child process only. OptiScaler runs NR before reconstruction and leaves
Frame Generation and Reflex to the game. The two providers are independent.
Temporary runs use separate settings for the mod. The launcher checks the
copies of the game executable and DXC library against the originals. It links
cached binaries into the temporary directory where supported, or verifies
copies otherwise. It keeps the last OptiScaler log beside the cache on normal
exit. Turning NR off returns to the ordinary executable on the next launch.

## Result

The settings, launcher UI, handoff, controller and launcher Rust tests passed.
The Windows release launcher passed the version and path checks. The opt-in test
`cargo test --manifest-path port/launcher/src-tauri/Cargo.toml --locked dlss::tests::runtime_roundtrip -- --ignored --nocapture`
downloaded all three packages into a temporary folder and verified the eight
release DLLs. The second pass used the cache without a download. The ordinary
tests use a small synthetic ZIP to check wrong hashes, oversized input and a
duplicate base name in a different directory. No runtime is bundled with the launcher.

The separate opt-in `dlss::tests::community_roundtrip` test detected a GeForce RTX
3070 through DXGI, downloaded the pinned community FG release, verified the five
selected files and reused the cache. It checked that no proxy or SR directory was
installed. This tests launcher setup only. Game-side evaluation is a separate check.

On the RTX 3070, the Windows release launcher's `--play` path reused a
prepopulated 79-file cache and staged a byte-identical private game copy.
The first pre-SR dispatch missed, then the model logged one effective pass
and composition at 768x576 before Quality reconstruction to 1152x864.
After an ordinary window close the launcher exited with code zero, removed
the temporary directory and retained the diagnostic log. This hidden run
suspended Frame Generation as expected. Finding 293 records the separate
focused race with both features active.
