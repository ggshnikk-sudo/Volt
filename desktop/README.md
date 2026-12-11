# Volt Desktop

Desktop client for [Volt](../../README.md), built on Tauri 2, React and the shared
`volt` core library.

## What it does now

- Opens or creates a Volt repository and shows the branch, HEAD and clean state.
- Changes view: staged, unstaged, untracked and conflicted paths, stage-all, commit
  with a message, and a merge banner with keep-ours/keep-theirs, continue and abort.
- History view: every commit with its file list; any file opens from the commit tree
  even after it was deleted from disk.
- Branches and tags: create, check out, delete, merge, annotated or lightweight tags.
- Files view: browse the committed tree at HEAD or the current index, filter by path,
  open text previews, open the file on disk or reveal it in the file manager.
- Settings: language, theme, sounds and progress, stored in `~/.voltconfig/desktop.toml`
  next to the terminal client's own config.

The GUI calls the `volt` core library directly and never shells out to `volt.exe`.
Previews read blobs from the chunk store, so history stays readable after files are
removed from the working tree.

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

`0.2.0` is the first full desktop client release (the `desktop-v0.1.0` build only
had settings). Desktop releases are published as regular releases with
`make_latest: false`, so the terminal `v1.0.0` keeps the GitHub "Latest" badge.

| Asset | Size | SHA256 |
| --- | --- | --- |
| `Volt Desktop_0.2.0_x64-setup.exe` | 3.1 MiB | `3ab0a694b9c36e809680b2c23e4691f66c10df31692c552e0b8cd6fa4a16f63d` |

`.github/workflows/desktop-release.yml` builds the Windows MSI and the Linux
`.deb`/AppImage alongside the NSIS installer on a `desktop-v*` tag. The version
comes from `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and
`package.json`; bump all three before tagging:

```sh
volt tag desktop-v0.2.0 -a -m "Volt Desktop 0.2.0"
volt git push <URL> --source desktop --branch desktop --email <you>
```

## Branch

Desktop work lives on the `desktop` branch. Core changes land on `main` first and
are merged into `desktop`; see `docs/adr/0017-terminal-and-desktop-branches.md`.
