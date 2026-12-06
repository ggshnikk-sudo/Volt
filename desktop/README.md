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

## Branch

Desktop work lives on the `desktop` branch. Core changes land on `main` first and
are merged into `desktop`; see `docs/adr/0017-terminal-and-desktop-branches.md`.
