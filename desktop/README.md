# Volt Desktop

Desktop client for [Volt](../../README.md), built on Tauri 2, React and the shared
`volt` core library.

## What it does now

- Reads and writes its own settings file at `~/.voltconfig/desktop.toml`.
- Exposes the shared global config (language, theme, sounds, progress) through a
  native IPC bridge, so the terminal client and the desktop client never touch
  each other's config.
- Shows the runtime config path, platform and version, and can reveal the config
  file in the system file manager.

Repository operations are the next milestone: the GUI will call the same core
engine as the CLI instead of shelling out to `volt`.

## Development

Requires Node 20+, Rust 1.85+ and the Tauri 2 prerequisites for your platform.

```sh
npm install
npm run tauri dev
```

Frontend-only build:

```sh
npm run build
```

Release bundles:

```sh
npm run tauri build
```

## Releases

Published builds live in [Releases](https://github.com/ggshnikk-sudo/Volt/releases)
under `desktop-v*` tags:

- `volt-desktop_<version>_x64-setup.exe` — Windows NSIS installer
- `volt-desktop_<version>_x64.msi` — Windows MSI package
- `volt-desktop_<version>_amd64.deb` — Debian package
- `volt-desktop_<version>_x86_64.AppImage` — portable Linux AppImage

`.github/workflows/desktop-release.yml` builds Windows and Linux bundles on a
`desktop-v*` tag and publishes them as a prerelease. The version comes from
`src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `package.json`; bump all
three before tagging:

```sh
volt tag desktop-v0.1.0 -a -m "Volt Desktop 0.1.0"
volt git push <URL> --source desktop --branch desktop --email <you>
```

## Branch

Desktop work lives on the `desktop` branch. Core changes land on `main` first and
are merged into `desktop`; see `docs/adr/0017-terminal-and-desktop-branches.md`.
