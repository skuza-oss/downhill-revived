# 286: RecompLauncher data folders and managed updates

Status: current
Checked: 2026-12-22

Branch `feat/graphics-controls` from `main` 15f0cccc, started 2026-12-16.

## Goal and acceptance

When RecompLauncher manages the game, its disc choice reaches the game and its updater owns
installation. Standalone installs retain their normal data and update paths. Run the desktop
launcher tests, the handoff tests and check the packaged manifest on each supported platform.

## Progress

- [x] 2026-12-16: integrated the contributor's [PR 134](https://github.com/skuza-oss/downhill-revived/pull/134)
  through 924f0b21. Linux and macOS use the absolute data folder from the launcher. The Windows
  portable folder stays in place. The in-game and desktop update actions respect managed updates.
- [ ] Try an unpacked AppImage and Mac bundle under RecompLauncher.

## Decisions and surprises

Existing Linux beta saves can live in the old unpacked AppImage. Never overwrite a player's
current saves automatically. Copy them to the new data folder before uninstalling the old package.

## Result

Managed desktop launches defer updates to RecompLauncher. The player guide covers the
Linux beta save locations and manual migration. Standalone launches keep their updater.
