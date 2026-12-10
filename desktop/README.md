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

The first build, [desktop-v0.1.0](https://github.com/ggshnikk-sudo/Volt/releases/tag/desktop-v0.1.0),
is published as a prerelease so the terminal `v1.0.0` stays the latest stable release:

| Asset | Size | SHA256 |
| --- | --- | --- |
| `volt-desktop_0.1.0_x64-setup.exe` | 1.5 MiB | `994b77db5356a00ced5b1b10d4393b1ea373666d3708af4297f176ec406478e4` |
| `volt-desktop_0.1.0_x64.msi` | 2.2 MiB | `a6c50aec8d1b8d92f8ebd5be042b0cb7da3d994d1507013553bdc7a635fc8a13` |
| `volt-desktop_0.1.0_amd64.deb` | 3.7 MiB | `e5b432a5f0707bcb6a26078b2ac637fc10a03aedf9d1c2a9ee581c46907ce32b` |
| `volt-desktop_0.1.0_x86_64.AppImage` | 83.2 MiB | `f8a7b311a4bc42d012477fae18b76aa94ebed2973d15028291b4c399971016e1` |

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
