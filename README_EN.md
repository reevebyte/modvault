<div align="center">
  <img src="public/app-icon.png" alt="ModVault" width="76" height="76" />
  <h1>ModVault</h1>
  <p><strong>All-in-one Windows Mod, Patch &amp; Local Save Manager for Steam &amp; PC Games</strong></p>
  <p>Zero-Residue Reversible Toggles | Same-Drive NTFS Hardlinks | Auto Save Snapshots | WebDAV Cross-Device Sync</p>
  <p>
    <a href="https://github.com/reevebyte/modvault/releases"><img src="https://img.shields.io/github/v/release/reevebyte/modvault?style=flat-square&label=Release" alt="Release" /></a>
    <a href="https://github.com/reevebyte/modvault/releases"><img src="https://img.shields.io/github/downloads/reevebyte/modvault/total?style=flat-square&label=Downloads" alt="Downloads" /></a>
    <a href="https://github.com/reevebyte/modvault/stargazers"><img src="https://img.shields.io/github/stars/reevebyte/modvault?style=flat-square&label=Stars" alt="Stars" /></a>
    <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-262522?style=flat-square" alt="Windows 10/11" />
    <img src="https://img.shields.io/badge/Built%20with-Tauri%20v2%20%2B%20Rust-3a3733?style=flat-square" alt="Tauri v2 + Rust" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-2f855a?style=flat-square" alt="MIT License" /></a>
  </p>
  <p>
    <a href="README.md">简体中文</a> | <strong>English</strong>
  </p>
  <p>
    <a href="#why-modvault">Why ModVault</a> |
    <a href="#screenshots">Screenshots</a> |
    <a href="#key-features">Features</a> |
    <a href="#download--installation">Download</a> |
    <a href="#faq">FAQ</a> |
    <a href="#local-development">Development</a>
  </p>
</div>

<p align="center">
  <img src="docs/images/hero-patches-light.png" alt="ModVault Main UI Preview" width="100%" />
</p>

---

## Why ModVault?

Built with **Tauri v2 + React + Rust**, **ModVault** solves the everyday headaches of managing PC game mods, localization patches, and local save files — with a lightweight native footprint and zero leftover clutter.

| Common Pain Point | How ModVault Solves It |
| :--- | :--- |
| **Messy game folders after installing mods or translation patches** | Automatically backs up original files before overwriting; disabling restores files in strict reverse order so the game directory stays clean. |
| **Multi-GB mods taking double the disk space** | Uses **read-only NTFS hardlinks** for immutable files `>= 4 KB` on the same drive — instant switching with virtually zero extra disk usage. |
| **Traditional `.exe` patch installers can't be managed reversibly** | Built-in **directory snapshot capture** tracks every added/modified file during `.exe` installation and turns it into a toggleable patch. |
| **Corrupted saves or lost progress after reinstalling Windows** | Lightweight background process monitoring creates deduplicated snapshots at intervals and on game exit, plus automatic pre-restore safety backups. |
| **Playing across desktop, laptop, and Windows handhelds** | Built-in **WebDAV** and local sync-folder support syncs saves, patches, and enable order with portable path remapping across drives and users. |

---

## Screenshots

<p align="center">
  <strong>Dark Mode — Save Detection, Snapshots &amp; Safe Rollback</strong><br />
  <img src="docs/images/saves-dark.png" alt="ModVault Save Management Dark Mode" width="100%" />
</p>

<p align="center">
  <strong>Storage Governance — Space Breakdown &amp; One-Click Hardlink Deduplication</strong><br />
  <img src="docs/images/settings-storage-light.png" alt="ModVault Storage Governance" width="100%" />
</p>

<p align="center">
  <strong>Cross-Device Sync — WebDAV &amp; Sync Folder Configuration (Dark Mode)</strong><br />
  <img src="docs/images/settings-sync-dark.png" alt="ModVault WebDAV Sync" width="100%" />
</p>

---

## Key Features

### 1. Unified Steam & Local Game Library
- **Multi-drive Steam scanning**: Reads `libraryfolders.vdf` and `appmanifest_*.acf` to discover installed Steam games and local artwork automatically.
- **Non-Steam / local games**: Add standalone games with custom cover art, custom launch scripts (`.bat` / `.cmd`), and launch arguments.
- **Workspace & drag-to-group**: Synchronized sidebar tree and poster wall views with drag-and-drop grouping, inline renaming, and live running-process status.

### 2. Zero-Residue Mod & Patch Engine
- **Every format supported**: Drag and drop `.zip` / `.7z` / `.rar` archives, folders, or `.exe` patch installers (captured via directory diff snapshot).
- **Same-drive NTFS hardlinks + original backup**:
  - Automatically backs up vanilla files on first overwrite;
  - Links immutable assets `>= 4 KB` on the same NTFS volume as read-only hardlinks while isolating mutable configs (`.ini`, `.json`, `.cfg`);
  - Disabling or running Pre-Uninstall Cleanup restores vanilla files cleanly in reverse enable order.
- **Conflict preview & anti-cheat guard**: Preview file overlaps before enabling, relocate target subdirectories, verify integrity via multi-threaded SHA-256, and receive an online safety prompt when EasyAntiCheat / BattlEye is detected with active patches.

### 3. Smart Local & Auto Save Manager
- **Multi-engine save discovery**: Automatically locates Steam userdata, `AppData (Roaming / Local / LocalLow)`, Unity `app.info`, RPG Maker (`www/save`), and Documents saves, with custom/ignored path rules and empty-shell filtering.
- **Hands-free auto backup**: Detects running games in the background for scheduled interval backups and exit backups, deduplicating by content fingerprint and rotating old snapshots automatically.
- **Pre-restore safety & `.sl2` support**: Keeps a `_pre_restore` safety backup before every restore or import, and supports SteamID64 rewriting + BND4 MD5 recalculation when importing `.sl2` saves.

### 4. Cross-Device Sync & Portable `.mvpack` Bundles
- **WebDAV & Sync Folder**: Connect standard WebDAV providers or a synced directory to keep save snapshots, mod/patch archives, enable order, and deletion tombstones aligned across machines.
- **`.mvpack` single-game migration**: Export a game's patches, active load order, and save snapshots into one portable file and drop it onto another PC to restore everything.

### 5. Storage Governance & Signed Auto-Updater
- **Disk usage breakdown**: Inspect patch repo, original backups, save snapshots, safety rollbacks, cover cache, and database size in **Settings → Storage**, with cross-drive hardlink migration hints.
- **One-click maintenance**: Re-link migrated files with **Same-Drive Hardlink Dedup**, purge temporary caches + `VACUUM` SQLite, and clean up leftover archives from uninstalled Steam games.
- **Signed in-app updates**: Built-in GitHub Releases updater with Tauri public-key signature verification.

---

## Download & Installation

1. Download the latest `ModVault_<version>_x64-setup.exe` installer from [GitHub Releases](https://github.com/reevebyte/modvault/releases/latest).
2. Run the installer. Future releases can be checked and installed directly inside **Settings → About → Check for Updates**.

---

## Architecture & Data Safety

ModVault cleanly separates portable sync assets from machine-local state:

| Path / Storage | Purpose |
| :--- | :--- |
| `<AppData>/modvault.db` | Local SQLite database (WAL mode) storing game index, file hashes, original mappings, and preferences |
| `<RepoRoot>/patches/` | Per-game isolated patch archives (can be migrated to the same drive as your games in one click) |
| `<RepoRoot>/originals/` | Vanilla game file backups captured before first patch overwrite |
| `<SaveRoot>/custom/` | Compressed ZIP save snapshots and `_pre_restore` safety backups |
| WebDAV credentials | Encrypted at rest using Windows **DPAPI** — never stored in plaintext |

---

## FAQ

<details>
<summary>Windows SmartScreen says "Windows protected your PC" on first launch — is this safe?</summary>

As an independent open-source project without a commercial EV code-signing certificate, Windows SmartScreen may show an unknown publisher warning on new releases. As long as you downloaded the installer from this repository's official [Releases](https://github.com/reevebyte/modvault/releases) page, click **More info → Run anyway**. All subsequent in-app updates are cryptographically verified using Tauri's updater public key.

</details>

<details>
<summary>Why should the Mod / Patch Repo live on the same drive as my games?</summary>

On the same NTFS partition, ModVault creates hardlinks so the game directory and the repo share the exact same underlying data blocks on disk. Even multi-GB texture or localization packs take virtually zero extra space when enabled. If ModVault detects your repo is on a different drive from most games, it will offer a one-click migration in **Settings → Storage**.

</details>

<details>
<summary>Can I delete the original `.exe` installer after capturing it with ModVault?</summary>

Yes. Once capture finishes, ModVault has stored all changed files in its own repository and backed up the vanilla files, so the original `.exe` installer is no longer needed.

</details>

---

## Tech Stack

- **Desktop & Backend**: [Tauri v2](https://v2.tauri.app/) · Rust · SQLite (`rusqlite`) · `zip` / `sevenz-rust2` / `unrar` · `reqwest` (WebDAV)
- **Frontend**: React 19 · TypeScript · Zustand · Tailwind CSS v4 · shadcn/ui · DaisyUI v5 · Motion

---

## Local Development

### Prerequisites
- Windows 10 / 11
- Node.js 22+ and pnpm 11+
- Rust stable (with Visual Studio C++ Build Tools)

### Commands

```powershell
# Install frontend dependencies
pnpm install

# Start desktop dev environment (Vite + Tauri)
pnpm tauri dev

# Type check, UI lint gate, and production frontend build
pnpm typecheck
pnpm check:ui:strict
pnpm build

# Run all Rust backend unit tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build Windows NSIS installer
pnpm tauri build --bundles nsis
```

---

## License

Released under the [MIT License](LICENSE).

If ModVault saves you time or keeps your game folders clean, consider giving the repo a **Star** — issues and suggestions are always welcome in [Issues](https://github.com/reevebyte/modvault/issues)!