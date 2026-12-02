# ByteMap

A native Windows 11 disk-space analyzer: scan a folder or a whole drive, see where the space
actually went, and clean up safely.

Everything runs locally. No telemetry, no network calls, no accounts.

## What it does

- **Scan a folder** with a fast parallel walker, or **a whole drive** through an elevated helper that
  reads the NTFS `$MFT` directly (several times faster than walking).
- **See the space** as an orbit (sunburst) or a strata (treemap) view, plus a sortable folder list
  with the largest children first and the rest folded into "N small items".
- **Understand it**: every item gets a category (Code, Media, Archives, Apps, System, …) and a safety
  tier (Safe / Review / Protected) from an embedded rule set.
- **Clean up safely**: stage items in a basket, run a dry run that re-checks each path, then recycle,
  archive (`.bma`), or permanently delete (typed confirmation). Every action is journaled and can be
  undone; protected paths are refused.
- **Track change**: save snapshots and refresh them from the NTFS USN journal, or diff two snapshots.

## Install

Requires Windows 11 (WebView2 is included with it). The app itself installs per-user without admin;
a whole-drive scan asks for elevation once, for the helper process.

- **Installer** — run `ByteMap-<version>-x64-setup.exe`. It installs to
  `%LOCALAPPDATA%\Programs\ByteMap` with Desktop and Start Menu shortcuts.
- **Portable** — extract `ByteMap-<version>-portable-x64.zip` anywhere and run `bytemap.exe`. Keep
  `bytemap-helper.exe` beside it.

The v0.1.0 binaries are **unsigned**, so Windows SmartScreen shows "unknown publisher" on first run
(*More info* → *Run anyway*).

Snapshots and CSV exports are written to `%LOCALAPPDATA%\ByteMap` in both cases; the program folder
holds only the executables, the README and the licences.

## Build from source

Prerequisites: Rust (stable, see `rust-toolchain.toml`), Node.js 20+, and the Visual Studio C++
build tools.

```powershell
npm ci
npm run tauri dev          # dev app (Vite + Tauri)
npx tauri build            # release app + NSIS installer
npm run build:portable     # portable zip (builds the app and the helper)
```

Checks:

```powershell
powershell -File scripts/check.ps1     # fmt, check, clippy -D warnings, cargo test, build, vitest
cargo test --workspace
npm run build
npx vitest run
```

The release reopen gate (1M nodes, target < 1 s) is `#[ignore]`d by default:

```powershell
cargo test --release -p bytemap-core --test reopen_1m -- --ignored --nocapture
```

## Layout

| Path | Contents |
|---|---|
| `src/` | React 19 + TypeScript frontend (zustand store, orbit/strata views, Action Hub) |
| `src-tauri/` | Tauri shell: commands, session state, snapshots, export, backdrop |
| `crates/bytemap-core` | Arena tree, roll-ups, categorizer, view/orbit/strata codecs, snapshot format |
| `crates/bytemap-scan` | Folder walker, MFT client, benches |
| `crates/bytemap-helper` | Elevated `$MFT` reader served over a named pipe |
| `crates/bytemap-actions` | Basket safety gates, dry run, recycle/archive/delete, undo journal |
| `docs/agent/` | Engineering memory: status, decisions, open questions, session log |

## Licence

Dual-licensed under either of

- Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))
- MIT license ([`LICENSE-MIT`](LICENSE-MIT))

at your option. SPDX: `MIT OR Apache-2.0`.
