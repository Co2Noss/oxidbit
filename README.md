<div align="center">

<img src="assets/oxidbit-logo.png" width="340" alt="OxidBit logo">

<h2>A fast Rust BitTorrent client for Windows, with a VPN gate and peer privacy tools. Linux and macOS builds are in progress; Android is not supported yet.</h2>

[![GitHub release](https://img.shields.io/github/v/release/Co2Noss/oxidbit?color=blue&label=release)](https://github.com/Co2Noss/oxidbit/releases/latest)
[![GitHub license](https://img.shields.io/github/license/Co2Noss/oxidbit?color=green)](LICENSE)
[![GitHub issues](https://img.shields.io/github/issues/Co2Noss/oxidbit?color=red)](https://github.com/Co2Noss/oxidbit/issues)
[![GitHub stars](https://img.shields.io/github/stars/Co2Noss/oxidbit?color=yellow)](https://github.com/Co2Noss/oxidbit/stargazers)
[![GitHub forks](https://img.shields.io/github/forks/Co2Noss/oxidbit?color=orange)](https://github.com/Co2Noss/oxidbit/network/members)
[![Platforms](https://img.shields.io/badge/platform-Windows%20x64%20%C2%B7%20Linux%20x64%20%C2%B7%20macOS-0078D4)](#-platform-support)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange?logo=rust)](#-build-and-run)

A native Rust BitTorrent client built on `librqbit`. It runs on a direct connection or behind a VPN gate, encrypts peer traffic, shows peer countries, blocks listed peers, sets per-file download priorities, and keeps a dark desktop UI.

<img src="docs/screenshots/transfers.png" width="760" alt="OxidBit Transfers page">

</div>

## 🗺️ Map

- [<code>🧲 Why the Name OxidBit?</code>](#-why-the-name-oxidbit)
- [<code>🛠️ What OxidBit Does</code>](#-what-oxidbit-does)
- [<code>📥 Download</code>](#-download)
- [<code>🌍 Platform Support</code>](#-platform-support)
- [<code>📦 Installer and Updates</code>](#-installer-and-updates)
- [<code>🖼️ Screenshots</code>](#-screenshots)
- [<code>🧰 Features</code>](#-features)
- [<code>⚙️ Requirements</code>](#-requirements)
- [<code>🚀 Quick Start</code>](#-quick-start)
- [<code>🛡️ How the VPN Gate Protects You</code>](#-how-the-vpn-gate-protects-you)
- [<code>📡 Status Bar External IP</code>](#-status-bar-external-ip)
- [<code>📂 Torrents and Data</code>](#-torrents-and-data)
- [<code>📋 Tracker Lists</code>](#-tracker-lists)
- [<code>🚧 PeerBlocker</code>](#-peerblocker)
- [<code>💻 Command Line</code>](#-command-line)
- [<code>🔨 Build and Run</code>](#-build-and-run)
- [<code>🗂️ Project Layout</code>](#-project-layout)
- [<code>✅ Verification Status</code>](#-verification-status)
- [<code>📝 Notes and Limits</code>](#-notes-and-limits)
- [<code>📄 License</code>](#-license)

## 🧲 Why the Name OxidBit?

Rust is what iron becomes when it oxidizes. OxidBit is built from the ground up in Rust, and a torrent client moves bits between peers. The name joins **oxide** and **bit**: a Rust-built client that keeps the bits under control with a VPN gate, peer encryption, country lookup and blocklists.

The orange and cyan mark nods to hot metal and cool network lights. OxidBit ships as a portable `.exe` and a per-user Windows installer built on GitHub Actions and published on GitHub Releases. It has no web view and no telemetry.

## 🛠️ What OxidBit Does

| Area | What it does |
| --- | --- |
| **Engine** | Real BitTorrent engine built on `librqbit`: DHT, local peer discovery, fast resume, session persistence, download and upload limits, TCP peers, IPv4-only mode. |
| **Connection modes** | **Direct connection** (default, no VPN; Windows, with Linux and macOS builds in progress), **NordVPN app** (verifies NordLynx / OpenVPN DCO / TAP; Windows only), or **Built-in WireGuard** (a native Rust tunnel using an official NordVPN `.conf`; Windows only). |
| **VPN gate** | In a VPN mode, checks the adapter, default route, DNS, exit IP sources and NordVPN network before any torrent traffic starts. If the path breaks, the engine stops and a fresh one replaces it. VPN modes are Windows-only in this version. |
| **Client identity** | Tells trackers and peers it is OxidBit: peer ID `-OX0302-`, extended handshake name `OxidBit/0.3.2`, and HTTP User-Agent `OxidBit/0.3.2`. |
| **Peer encryption** | MSE/PE protocol encryption with qBittorrent-style **Off / On / Forced** modes. **On** is the default. |
| **Peer countries and progress** | Every connected peer and seed in the Peers tab shows a country flag and country name from the bundled DB-IP IP to Country Lite data. A `% DONE` column shows each peer's completion from its bitfield: `100%` for seeds, one decimal for partial peers (never rounded up to `100%`) and `—` when unknown. The Role column shows `Seed` or `Peer` from real peer data. Your own client is listed first as **You** with your verified external address, listen port, OxidBit version, country flag, torrent progress and transfer totals. For each remote user, DOWN and UP show that user's live download and upload rates, and DOWNLOADED and UPLOADED show that user's totals. Your own row shows your own side. Click any column header to sort; your own row always stays first. Lookup is local and offline. |
| **Torrent Health column** | Optional **Health** column in the transfers table, off by default. Turn it on from the **Columns** button in the toolbar or by right-clicking the table header. A torrent is **Healthy** (5 or more seeders), **Good** (1 to 4 seeders), **Low** (no seeders, but the swarm holds every piece), **Dead** (no seeders and not enough pieces) or **Unknown** (not active, or no data yet). Hover a value to see the seeders and availability behind it. The setting is saved and kept between sessions. |
| **Statistics** | Top-bar **Statistics** page: all-time downloaded and uploaded totals, share ratio, current speed, torrent state mix, library progress, connected seeds and peers, engine and network health, recent peak speeds and the top torrents by downloaded bytes with `% done`. |
| **Torrent controls** | Resume, Pause and Remove act on the selected rows. **Ctrl+click** toggles rows and **Shift+click** selects a range. **Completed** torrents resume to seeding. |
| **File priorities** | Right-click a file in the torrent **Files** tab and choose **Do Not Download**, **Very Low**, **Low**, **Normal** (default), **High**, **Very High** or **Highest**. Higher-priority files are queued first, **Do Not Download** files are skipped, and the levels are saved across restarts. |
| **App icon** | The executable, installer, taskbar and window use the OxidBit mark (`assets/oxidbit.ico`). |
| **Updates** | In-app updater from GitHub Releases (Windows only): checks the latest stable release, downloads `OxidBit-Setup-<version>.exe` with progress, installs it silently and reopens OxidBit. Settings → Updates and top-bar update pill. |
| **Windows installer** | Inno Setup installer built on GitHub Actions. Per-user install with no admin rights, Start Menu shortcut, optional Desktop shortcut and Add/Remove Programs entry. |
| **PeerBlocker** | Merges PeerBlock P2P lists and refuses listed peers in both directions. Includes a generated reserved/bogon list and GitHub mirrors. |
| **Trackers** | Merges tracker lists from GitHub sources, refreshes them on a timer, and lets you add or remove sources. Each torrent's **Trackers** tab shows every tracker's Working / Error status, seeds, peers, supplied peer addresses and next announce timer. Trackers reannounce automatically, including a one-time `completed` announce when a download finishes; right-click one tracker or a torrent row, or click **Reannounce All**, to reannounce now. HTTP announces accept replies that leave out `peers` or `interval`, and UDP announces retry for up to 15 seconds, so one lost packet does not fail the announce. |
| **Interface** | Dark slate-and-rust `egui`/`eframe` UI with the orange/cyan OxidBit mark and a borderless custom title bar (minimize, maximize/restore, close, drag and resize handles): title row with live telemetry, Transfers action toolbar, command-rail sidebar (search, drop target, throughput sparkline, smart views, workspaces, tracker health, engine/disk card, VPN strip), full-bleed transfers table, tabbed inspector (General, Speed Graph, Pieces, Peers, Trackers, Files), status bar, Statistics page, VPN Gate page, PeerBlocker page, Trackers page and Settings with an Updates card. |
| **Windows integration** | Per-user magnet and `.torrent` handlers (`HKCU`), single-instance named mutex with second-launch restore and focus, external IP chip, tray icon with Minimize to tray and Close to tray settings, and optional start minimized in the tray or taskbar. |
| **Linux and macOS (in progress)** | Target: **Direct connection** mode with the same GUI, engine, trackers, PeerBlocker and file priorities, plus XDG desktop handlers on Linux. Not available there: NordVPN gate verification, built-in WireGuard, in-app updater and macOS file handlers. No Linux or macOS GUI window has been run in a live session yet; tests, release builds and `--version` pass in CI. Android is not supported yet. |

## 📥 Download

New releases on the [Releases page](https://github.com/Co2Noss/oxidbit/releases/latest) contain two files:

- **`OxidBit-Setup-<version>.exe`** (recommended): per-user Windows installer. It needs no administrator rights. It installs to `%LOCALAPPDATA%\Programs\OxidBit`, adds a Start Menu shortcut, an optional Desktop shortcut and an Add/Remove Programs entry.
- **`oxidbit.exe`**: portable single file. Nothing to install.

You can also download the portable file directly:

```powershell
Invoke-WebRequest https://github.com/Co2Noss/oxidbit/releases/latest/download/oxidbit.exe -OutFile oxidbit.exe -UseBasicParsing # saves oxidbit.exe to the current folder
```

Releases, including the installer, are built and packaged on GitHub Actions. The latest release is [v0.3.2](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.2) and includes both the installer (`OxidBit-Setup-0.3.2.exe`) and the portable `oxidbit.exe`. The older [v0.3.1](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.1), [v0.3.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.0) and [v0.2.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.2.0) releases also include both files; [v0.1.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.1.0) has only the portable `oxidbit.exe`. The files are not code signed, so Windows SmartScreen may ask for confirmation. Release assets are currently Windows-only. Linux and macOS run **Direct connection** mode from source; their tests and release builds pass on GitHub Actions, but no Linux or macOS release assets are published yet (see below).

## 🌍 Platform Support

| Platform | Status in this version |
| --- | --- |
| **Windows x64** | Full feature set: Direct connection, NordVPN app gate, built-in WireGuard tunnel, in-app updater, Windows installer and Windows integration. |
| **Linux x64** | **Direct connection** mode supported from source; no prebuilt release asset yet. Tests and release build pass in GitHub Actions (`ubuntu-latest`). Feature set: engine, GUI, trackers, PeerBlocker, file priorities, and magnet/`.torrent` handlers through a per-user XDG desktop entry and `xdg-mime`. Not available: NordVPN gate verification, built-in WireGuard tunnel, in-app updater and Windows installer. |
| **macOS** | **Direct connection** mode supported from source; no prebuilt release asset yet. Tests and release build pass in GitHub Actions (`macos-latest`, arm64). Feature set: engine, GUI, trackers, PeerBlocker and file priorities. Same limits as Linux; magnet/`.torrent` handler registration needs an app bundle `Info.plist`, so the handler switch is hidden in Settings. |
| **Android** | Not supported. There is no Android target yet: packaging (Gradle + `android-activity`), an NDK cross-build, TLS dependencies and a touch layout for phones still need work. |

What is verified so far: the Windows workspace compiles and all tests pass, and target checks (`cargo check --locked --target ...`) pass for `oxidbit-gui` on Linux and macOS and for `oxidbit-platform` and `oxidbit-wireguard` on Linux and macOS. The full `oxidbit-app` build for Linux/macOS could not run on this Windows host because `openssl-sys` needs a native C toolchain for the target. `.github/workflows/linux-macos-build.yml` runs `cargo test --workspace --locked`, a release build and the `oxidbit --version` check on `ubuntu-latest` and `macos-latest` (arm64); both jobs passed on GitHub Actions for commit `5a138c3` (run [52149804641](https://github.com/Co2Noss/oxidbit/actions/runs/52149804641)) and it does not publish release assets. No Linux or macOS window, installer or VPN session was run; CI runs tests, the release build and `--version` only. VPN modes fail closed with a clear "network inspection" message (use **Direct connection**), in-app update actions show a Windows-only notice, and built-in WireGuard returns an explicit unsupported error. The Windows-only code is kept behind target gates so unsupported features report real errors instead of pretending to work.

## 📦 Installer and Updates

- **Installer:** GitHub Actions compiles `installer/oxidbit.iss` with Inno Setup 6.7.4 to `OxidBit-Setup-<version>.exe`. It installs for the current user only into `%LOCALAPPDATA%\Programs\OxidBit` (no admin rights). It uses a stable AppId, the OxidBit icon, a Start Menu shortcut, an optional Desktop shortcut and an Add/Remove Programs entry. The installer closes a running OxidBit through the Windows Restart Manager before it replaces files.
- **Silent install:** `OxidBit-Setup-<version>.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS` installs or updates without prompts and starts the new version again. Add `/launch=0` to suppress the restart (used by the CI smoke test).
- **In-app updater:** Open **Settings → Updates** and click **Check for updates**. A small update pill in the top bar also opens the card when an update is available, ready or downloading. The updater reads `https://api.github.com/repos/Co2Noss/oxidbit/releases/latest`, ignores drafts and pre-releases, compares versions numerically and needs the exact `OxidBit-Setup-<normalized-version>.exe` asset for the release. It does not fall back to an older installer. It checks about 8 seconds after startup and then every 6 hours. `OXIDBIT_DISABLE_UPDATE_CHECK=1` disables automatic checks; `--smoke` skips them. It never installs an update without a click.
- **Download and install:** **Download update** saves the installer to `%APPDATA%\OxidBit\updates\` with download progress. It accepts only GitHub release URLs, caps the size at 160 MiB, requires the installer's SHA-256 digest from the GitHub release asset, hashes the download while it streams, rejects a missing or mismatched digest, validates the `MZ` header and removes partial files and old installers. The release workflow records the installer SHA-256 after the build and checks it again before publishing. **Install and restart** starts a hidden PowerShell helper. The helper waits for the old OxidBit process to exit (up to 45 seconds), then starts the installer silently with `-PassThru` (no `-Wait` on child processes). It waits up to 5 minutes for the installer process only, checks its exit code, kills a stuck installer and removes the installer after success. OxidBit closes cleanly, and the installer starts the new version. The helper writes a short log to `%APPDATA%\OxidBit\updates\update.log`. If the install fails or times out, the helper logs the error and tries to start the previous executable again.
- **First update is manual:** The older `v0.1.0` release has no installer and no updater code. If you use `v0.1.0`, install `v0.2.0` or newer by hand from the Releases page once. After that, new releases are offered in the app through Settings → Updates.
- **Tested in CI, not live in the app:** The GitHub Actions release run compiles the installer and smoke-tests a silent per-user install, the installed version and uninstall. The in-app updater's live release fetch, download, silent update and relaunch were not run live; unit tests cover parsing, SHA-256 digest validation and mismatch rejection, version comparison, asset selection, the state machine, the helper command and the PowerShell helper syntax. There is no code signing yet, so SmartScreen may warn.

## 🖼️ Screenshots

These screenshots come from the built-in demo harness (`crates/oxidbit-gui/examples/demo.rs`) at 1440×900. The torrents, peers and speeds are sample data, not a live transfer. Click a screenshot or its caption to enlarge it in place.

<details>
<summary><picture><img src="docs/screenshots/transfers.png" alt="OxidBit Transfers page" width="440"></picture><br>Transfers — click to enlarge</summary>

<picture><img src="docs/screenshots/transfers.png" alt="OxidBit Transfers page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/peers.png" alt="OxidBit Peers tab with country flags, % DONE and your own row" width="440"></picture><br>Peers — country flags, % DONE, your own row and peer details — click to enlarge</summary>

<picture><img src="docs/screenshots/peers.png" alt="OxidBit Peers tab with country flags, % DONE and your own row" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/vpn-gate.png" alt="OxidBit VPN Gate page" width="440"></picture><br>VPN Gate — verified path and connection modes — click to enlarge</summary>

<picture><img src="docs/screenshots/vpn-gate.png" alt="OxidBit VPN Gate page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/peerblocker.png" alt="OxidBit PeerBlocker page" width="440"></picture><br>PeerBlocker — merged lists and IP check — click to enlarge</summary>

<picture><img src="docs/screenshots/peerblocker.png" alt="OxidBit PeerBlocker page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/settings.png" alt="OxidBit Settings page" width="440"></picture><br>Settings — downloads, peer encryption, updates, trackers and Windows integration — click to enlarge</summary>

<picture><img src="docs/screenshots/settings.png" alt="OxidBit Settings page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/trackers.png" alt="OxidBit Trackers page" width="440"></picture><br>Trackers — GitHub sources and refresh controls — click to enlarge</summary>

<picture><img src="docs/screenshots/trackers.png" alt="OxidBit Trackers page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/torrent-trackers.png" alt="OxidBit torrent Trackers tab with tracker health, seeds, peers, supplied addresses and next announce timer" width="440"></picture><br>Torrent Trackers tab — health, seeds, peers, supplied addresses and timer reannounce — click to enlarge</summary>

<picture><img src="docs/screenshots/torrent-trackers.png" alt="OxidBit torrent Trackers tab with tracker health, seeds, peers, supplied addresses and next announce timer" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/statistics.png" alt="OxidBit Statistics page" width="440"></picture><br>Statistics — totals, torrent mix, engine health and top torrents — click to enlarge</summary>

<picture><img src="docs/screenshots/statistics.png" alt="OxidBit Statistics page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/add-modal.png" alt="OxidBit Add Magnet or Torrent dialog" width="440"></picture><br>Add Magnet / Torrent dialog — click to enlarge</summary>

<picture><img src="docs/screenshots/add-modal.png" alt="OxidBit Add Magnet or Torrent dialog" width="100%"></picture>

</details>

## 🧰 Features

> OxidBit does not take your VPN connection from NordVPN. In a VPN mode, you connect with the NordVPN app (or with the built-in WireGuard mode), and OxidBit verifies the path. If verification fails, the torrent engine stops and is replaced. It stays off until verification passes again. In **Direct connection** mode, no VPN is required, and the VPN checks and leak guard do not apply.

- **Real BitTorrent engine** built on `librqbit`: DHT, local peer discovery, fast resume, session persistence, download and upload limits, IPv4-only mode for VPN safety.
- **OxidBit identity on the network**: peer ID `-OX0302-`, extended handshake name `OxidBit/0.3.2` and HTTP User-Agent `OxidBit/0.3.2`. See [Client identity on the network](#client-identity-on-the-network).
- **Peer encryption (MSE/PE)** with **Off**, **On** (default) and **Forced** modes. See [Peer encryption (MSE/PE)](#peer-encryption-msepe).
- **Peer countries, `% DONE` and your own row** in the **Peers** tab, with country flags, local offline lookup from bundled DB-IP data, per-peer completion percentages and real `Seed` / `Peer` roles. See [Peer countries](#peer-countries).
- **Smooth speeds and per-peer rates**: session, torrent and per-peer download and upload speeds are averaged over a 3-second window, so speeds no longer flicker to `0 B/s` between engine updates. The Peers tab shows your own DOWN and UP rates and totals, and each connected peer's own rates and totals. A seed that uploads to you shows that traffic in its UP rate. When you upload to a peer, its DOWN rate shows it.
- **Saved upload totals across restarts**: each torrent keeps its uploaded total and share ratio across app restarts, updates, VPN gate cycles and pause/resume. The engine reports uploaded bytes only for the live session, so OxidBit adds every new session's growth to `torrent-stats.json` in the config folder and shows the saved total in the transfers table, the General tab and the Statistics page. Uploads from before this version were never saved on disk, so after the update each existing torrent starts at 0 and grows from there. Removing a torrent or choosing Clear finished clears its saved total.
- **Per-file download priorities**: right-click a file in the torrent **Files** tab and choose **Do Not Download**, **Very Low**, **Low**, **Normal** (default), **High**, **Very High** or **Highest**. The engine queues pieces from higher-priority files first, removes **Do Not Download** files from the download selection, and saves the levels in `file-priorities.json` in the config folder so they survive restarts. Pieces already in flight when you change a level finish normally. The Files tab STATUS column shows a pill for the current level (`Skipped` for **Do Not Download**).
- **Pre-download safety check**: every new magnet link, `.torrent` URL or local `.torrent` file is checked before it is added. OxidBit reads metadata only (no payload data) and compares the files and name with where it came from. It stops risky torrents for review: programs and scripts (`.exe`, `.bat`, `.ps1`, `.msi`, `.dll`, `.msc`, `.inf`, `.url`, and others), double extensions such as `Show.S01E01.mp4.exe` or `Movie.mp4.zip`, macro-enabled or legacy Office documents (`.docm`, `.doc`, `.xls`, `.ppt`, and others), archives and disk images (`.zip`, `.rar`, `.7z`, `.iso`, `.img`, `.vhd`, and others; with a stronger warning when the name looks like a video but the torrent holds a container and no video, as in the EZTV malware incident), a name that looks like a TV show or movie with no video file, a `.torrent` or magnet display name that does not match the torrent name, and plain HTTP `.torrent` URLs. A **Safety check** dialog shows where it came from, the torrent name, file list, source/tracker/web-seed hosts and each warning. Choose **Add anyway** to add it or **Remove** to drop it; the pending row stays as **Needs review** until you decide. Click the row, or choose **Review safety** from its right-click menu, to open the dialog again. A right-click on the row opens the row menu only and does not open the dialog by itself. The assessment runs locally: it contacts no scanning service, uploads nothing and sends no telemetry. Fetching a `.torrent` URL or resolving a magnet still uses the network, but no payload data is downloaded for the check. It is a warning system, not a virus scanner; archives are not opened and a clean result is not a guarantee.
- **Optional Torrent Health column**: a **Health** column in the transfers table, off by default. Turn it on from the **Columns** button in the toolbar or right-click the table header. **Healthy** means 5 or more seeders, **Good** 1 to 4 seeders, **Low** no seeders but the swarm holds every piece, **Dead** no seeders and not enough pieces, and **Unknown** means the torrent is not active or there is no tracker or peer data yet. A complete torrent counts you as one seeder. A tracker that reports only leechers, without a seeder count, leaves the rating **Unknown** until a peer connects. Hover a value for the seeders and availability behind it. The rating is an estimate from tracker seeder counts, connected peers and piece availability, not a guarantee. OxidBit saves the column setting, so it stays on or off between sessions.
- **Multi-select rows**: **Ctrl+click** toggles a row and **Shift+click** selects a range in the current filtered and sorted order. Toolbar and context-menu Resume, Pause and Remove act on every selected row. **Completed** torrents resume to seeding.
- **App icon**: `oxidbit.exe` and the installer embed `assets/oxidbit.ico`; the borderless window sets the same mark as its taskbar icon. Brand assets: `assets/oxidbit-logo.png` (transparent lockup for README/docs), `assets/oxidbit-icon.png` (256×256 transparent square mark for the window icon, top bar and Settings About card) and `assets/oxidbit.ico` (9 PNG sizes, 16-256).
- **GitHub Releases updater**: **Settings → Updates** checks the latest stable release, downloads the setup and installs it silently, then reopens OxidBit. See [Installer and Updates](#-installer-and-updates).
- **Custom borderless window and tray (Windows)**: the native title bar is removed. The top bar has custom minimize, maximize/restore and close buttons. Drag the empty top bar to move the window; double-click it to maximize or restore. Thin edge and corner handles resize the window because Windows removes native borders from undecorated windows. On Windows a notification-area icon is added at startup. **Minimize to tray** and **Close to tray** in **Settings → Windows integration** are on by default: Minimize (title-bar button, taskbar button or Win+Down) and Close (title-bar button, Alt+F4 or taskbar Close) hide the window in the tray and remove its taskbar button; the engine, VPN gate and transfers keep running. Turn **Minimize to tray** off to minimize to the taskbar instead. Turn **Close to tray** off to exit when you close the window. Changes apply at once without a restart. Click the tray icon, choose **Show OxidBit** in its right-click menu, or launch OxidBit again to bring the window back. **Exit OxidBit** in the tray menu shuts the engine down and exits. Without a tray icon (other platforms and fallback) Close exits the app and Minimize keeps the normal taskbar behavior. The tray icon is removed on exit and added again if Explorer restarts.
- **Statistics page**: the top-bar **Statistics** tab shows all-time transfer totals, share ratio, current speed, torrent state mix, library progress, connected seeds and peers, network and engine health, recent peak speeds and the top torrents with `% done`.
- **Optional VPN gate that fails closed** (NordVPN app and Built-in WireGuard modes):
  1. A NordVPN adapter (NordLynx, OpenVPN DCO, TAP) or the OxidBit WireGuard adapter is up with an IPv4 address.
  2. The winning IPv4 default route uses that adapter.
  3. DNS is set on the VPN adapter.
  4. Independent public-IP sources agree on one exit IP.
  5. The exit IP belongs to a NordVPN network (ASN and organisation, not just a country).
  6. The exit IP differs from your direct-connection IP.
  - In **Direct connection** mode the gate opens at once and none of these checks run.
- **Fast local loop and full loop** (VPN modes only, Windows): local checks read adapters, addresses, DNS and routes directly from the Windows IP Helper API (`GetAdaptersAddresses`, `GetIpForwardTable2`, `GetIpInterfaceEntry`), with no PowerShell process or helper. A debug-build probe measured 3–6 ms per local check; the loop still sleeps 250 ms between checks. A full check runs after every local change, every 12 seconds and on demand. If the local path breaks, the gate closes in under a second.
- **No command prompt window** (Windows release build): the release executable uses the Windows GUI subsystem, so launch does not open a console window. CLI flags (`--help`, `--version`, `--smoke`, `--check-vpn`) attach to the parent terminal when one exists and print there. Elevation is checked with the process token (`TokenElevation`), not PowerShell.
- **Engine replacement on gate close**: the old engine is stopped and a new, fresh engine is created. In-flight additions from the old engine are rejected and put back in the queue. There are no sockets or tasks that can survive.
- **Pending queue**: magnets, URLs and files added while the gate is closed wait in a saved queue. Up to two resolves run at a time after the gate opens.
- **Three connection modes** (VPN Gate → Connection mode):
  - **Direct connection** (default for new installs): no VPN. Torrents use your normal internet connection. Your IP address is not hidden.
  - **NordVPN app** (Windows only): use NordLynx, OpenVPN DCO or TAP from the official NordVPN Windows app.
  - **Built-in WireGuard** (Windows only): import an official NordVPN WireGuard `.conf` file. OxidBit runs a real userspace WireGuard tunnel with BoringTun and Wintun. On Linux and macOS the built-in tunnel returns an explicit unsupported error.
  - Saved settings from older versions keep their saved VPN mode. Select **Direct connection** on the VPN Gate page to switch.
- **GitHub tracker lists**: seven verified raw GitHub lists (ngosang and XIU2). The best lists are enabled by default. Refresh runs on a timer (6 hours by default) and on demand. Extra lists accept GitHub blob, raw and gist URLs. Cached lists are kept when the network fails.
- **Per-torrent tracker health, stats and reannounce**: the **Trackers** tab for a torrent shows each tracker's Working, Error, Checking… or Waiting status, seeds, peers, supplied peer addresses and next announce countdown. Trackers reannounce automatically on their timer. Right-click a tracker to reannounce just it, right-click selected torrent rows to reannounce all their trackers, or use **Reannounce All** in the tab. See [Tracker Lists](#-tracker-lists).
- **PeerBlocker with PeerBlock P2P lists**: one master switch blocks listed IP ranges for incoming and outgoing peer connections inside the torrent engine. Three sources are on by default: a generated reserved/bogon list bundled in the binary plus two daily community mirrors. Two more lists are optional and off by default. Lists refresh every 24 hours and on demand, accept PeerBlock P2P, CIDR and single-IP formats (plain or gzip), can be added by URL or imported from a local file, and can be tested against any IP in the UI. When the merged list changes, the engine restarts through the VPN gate.
- **Magnet, `.torrent` URL and local `.torrent` support**, including drag and drop. **Per-user (`HKCU`) file handlers (Windows):** one switch in **Settings → Windows integration** registers OxidBit for `magnet:` links and `.torrent` files, and adds OxidBit to the `.torrent` "Open with" list (`OxidBit.torrent` under `.torrent\OpenWithProgids`). The card shows a separate status pill for magnet links and for `.torrent` files. Registration is never automatic; it only happens when you turn it on in Settings or run `scripts\register-magnet.ps1` (registers both by default; `-SkipTorrent` registers magnet links only). On Linux the same switch writes `~/.local/share/applications/oxidbit.desktop` and calls `xdg-mime`; on macOS handler registration is not available yet and the switch shows an explicit notice.
- **External IP in the status bar** (on by default): shows the verified VPN exit IP when the gate is open in a VPN mode, or the direct-connection IP when a VPN mode is closed and no VPN adapter is usable. In Direct connection mode the chip shows `External IP <ip> · direct` when the direct-mode public IP is known. See [Status bar external IP](#-status-bar-external-ip).
- **Single instance**: only one GUI copy can run. OxidBit takes a Windows named mutex (`Global\OxidBit.SingleInstance`) and falls back to a session-local mutex (`Local\OxidBit.SingleInstance`) if Windows denies access to the global name. A second launch forwards magnet links and existing `.torrent` paths to the primary window, restores it from the tray or brings it to the front, then exits. The forward listener on `127.0.0.1:47823` uses a small `OXIDBIT-FORWARD/1` / `OXIDBIT-READY/1` handshake. If an unrelated process holds that port, OxidBit still starts as the primary but has no forward listener. If an older OxidBit build holds the port, the new launch detects its window and exits instead of opening a second window. `--help`, `--version`, `--check-vpn` and `--smoke` do not take the GUI mutex. On Linux and macOS the TCP listener bind on `127.0.0.1:47823` is the single-instance lock; a second launch forwards magnets and `.torrent` paths to the primary, and restoring or focusing the primary window is Windows-only.
- **Polished dark UI** that follows the mockup: custom borderless title bar and window controls, transfers table, speed graph, pieces, peers with `% DONE`, tracker health list with reannounce, files, Statistics page, VPN gate page, PeerBlocker page, trackers page, settings with an Updates card, sidebar counts and engine metrics.

### Client identity on the network

OxidBit names itself on tracker announces and peer connections. It does not use the upstream `librqbit` peer identity.

| Where | Value |
| --- | --- |
| Peer ID in tracker announces and peer handshakes | `-OX0302-` plus 12 random bytes, generated when the engine starts. `OX` is the OxidBit client code; `0302` is version 0.3.2. |
| Extended BitTorrent handshake (BEP 10) `v` field | `OxidBit/0.3.2` |
| HTTP User-Agent (tracker announces, `.torrent` URLs, web seeds) | `OxidBit/0.3.2` |
| DHT node ID | Not changed: `librqbit-dht` uses its `-rQ...` default for a fresh DHT store, or the node ID saved in `dht.json`. |

What other people see:

- Tracker operators see the `-OX0302-` peer ID in announces, and `OxidBit/0.3.2` in the HTTP User-Agent for HTTP trackers. UDP tracker announces carry the peer ID but no client name.
- Peers that support the extended handshake read `OxidBit/0.3.2` from the `v` field. The client column in their UI can then show OxidBit instead of an unknown client.
- `OX` is OxidBit's own two-letter client code. Clients with an old, fixed client-code list may show `OX 0.3.2`, `OX0302`, or an unknown client. The peer ID still carries OxidBit's code and version.
- DHT is not changed yet. DHT messages carry no extended handshake, and the DHT node ID keeps the upstream `librqbit-dht` identity (`-rQ...` for a new DHT store, or the ID in a saved routing table). DHT observers can therefore see an rqbit-style node ID instead of an OxidBit code.
- When one OxidBit client connects to another, the connected peer row shows `OxidBit 0.3.2` in the client column, read from the extended handshake.

A raw TCP test (`engine_handshake_advertises_oxidbit_peer_id`) completes the BitTorrent handshake and the extended handshake with the engine. It asserts `-OX0302-` in the 68-byte peer handshake and `OxidBit/0.3.2` in the extended handshake. This is a loopback test against the local engine, not a live transfer with another client.

### Peer encryption (MSE/PE)

OxidBit supports MSE/PE protocol encryption with the same three choices as qBittorrent in **Settings → Connection → Peer encryption**:

| Mode | Behavior |
| --- | --- |
| **Off** | Plain connections only. Peers that require encryption cannot connect. |
| **On** (default) | Prefer encrypted connections. Fall back to a plain connection when a peer does not support MSE/PE. |
| **Forced** | Encrypted connections only. Peers that cannot use MSE/PE are dropped, in both directions. |

The setting is saved and applies after the engine restarts. MSE/PE uses a 768-bit Diffie-Hellman key exchange and RC4 stream encryption keyed with the torrent info hash. It hides the BitTorrent handshake and peer stream from simple traffic filters. It is **not** a VPN and does not hide your IP address. Tracker announces, DHT traffic, local peer discovery, web seeds and the bundled blocklists do not use MSE/PE. See [Notes and limits](#-notes-and-limits) for the security caveats.

Covered by two-engine loopback tests: forced peers transfer, an On leecher falls back to a plain Off seeder, an Off leecher connects to an On seeder, and an On seeder accepts a plain Off leecher. The vendored `librqbit` crate also has MSE unit tests; see [Testing](#testing).

### Peer countries

Every connected peer and seed in the **Peers** tab shows a country flag and a country name. Your own client is listed first, highlighted and marked **You**, with your verified external IP and listen port, `OxidBit <version>` as the client, your country flag and the torrent's transfer totals. Lookup is local and offline with the bundled **DB-IP IP to Country Lite** database (December 2026, CC BY 4.0) embedded in the executable. No peer IP goes to a web service.

The **`% DONE`** column sits between CLIENT and DOWN. It shows how much of the torrent each peer has. The engine reads the peer's bitfield and counts the pieces it has over the torrent's real piece count. Seeds or exact full peers show `100%`; partial peers show one decimal (for example `74.0%`) and never round up to `100%`; a peer that has not sent a bitfield or have message yet shows `—`. Your own row shows the current torrent's progress. The Role column uses the same real peer data: remote seeds show `Seed`, other peers show `Peer`. Each remote row shows that user's own DOWN and UP rates (averaged over a 3-second window from the engine's per-peer byte counters) and DOWNLOADED and UPLOADED totals. A peer's download is what you upload to it; its upload is what you download from it. The own row shows your own download and upload. Click any column header to sort the remote rows by Address, Country, Client, `% DONE`, Down, Up, Downloaded, Uploaded or Role; click the active header again to reverse the order. Your own row stays first in every sort.

- The database is compressed and embedded in the binary (`crates/oxidbit-torrent/assets/dbip-country-lite-2026-12.mmdb.gz`). The engine prewarms it off the snapshot path at start.
- Flags are embedded PNGs in `crates/oxidbit-gui/assets/flags/` (250 ISO 3166-1 alpha-2 country and territory codes from Flagpedia.net, public domain). They load from the executable, so the app does not download flag images at runtime. See the folder `README.md` for the source URL, archive SHA-256 and license.
- Your own row is added while the engine runs. It uses the verified external IP in VPN modes, or your public IP looked up in Direct mode, plus the live listen port. If no public IP is known, it shows `127.0.0.1:<listen port>` and `—` in the country column.
- Private, reserved, loopback or unlisted addresses show `—`.
- DB-IP Lite has reduced coverage and accuracy compared with paid databases. A VPN, relay or mobile network can make an IP show a country that differs from the user's location. Use the country as a hint, not proof.
- Attribution: [IP Geolocation by DB-IP](https://db-ip.com), CC BY 4.0, and [Flagpedia.net](https://flagpedia.net) for the flag images. The Peers panel shows “IP Geolocation by DB-IP (db-ip.com) · CC BY 4.0”, and hover shows the source and license links. Both asset folders have a `README.md` with source URLs, SHA-256 values and licenses.
- To update the monthly database, replace the `.mmdb.gz` file in `crates/oxidbit-torrent/assets/`, update the `include_bytes!` path in `geoip.rs` and the details in the asset `README.md`, then run the tests.
- The demo screenshots use sample peer addresses and countries. They do not come from a live third-party peer session.

## ⚙️ Requirements

- Windows 10 or 11 (x64).
- [Rust](https://rustup.rs) 1.90 or newer to build from source.
- The MSVC Rust toolchain and Windows SDK (`rc.exe`) to embed the executable icon. The standard Visual Studio Build Tools for Rust include both.
- **Direct connection mode**: no VPN app, WireGuard config or administrator rights are needed.
- To use the **NordVPN app mode**: the official NordVPN app, connected with **NordLynx** (recommended) or **OpenVPN (DCO/TAP)**. OxidBit does not need administrator rights in this mode.
- To use the **built-in WireGuard mode**: administrator rights (Wintun adapter creation and routes) and an official NordVPN WireGuard configuration file. You can get one from your Nord Account dashboard: **NordVPN → Set up NordVPN manually → WireGuard configuration**. Choose a server location and download the `.conf` file.
- NordVPN does not offer port forwarding on shared IPs. Incoming connections can be limited. Outgoing connections work normally. Do not forward ports on your router for a VPN interface.

## 🚀 Quick Start

New installs start in **Direct connection** mode (no VPN). Saved settings from older versions keep their saved mode.

### Direct connection (no VPN)

1. Start OxidBit: run the installed shortcut, the downloaded installer, or the portable `oxidbit.exe` (`.\oxidbit.exe`). Building from source is optional and only for development: use `cargo run -p oxidbit-app --release` or `.\scripts\build-release.ps1` and start `target\release\oxidbit.exe`.
2. Open the **VPN Gate** page. If the mode is not **Direct connection**, click **Direct connection**. The gate opens and the engine starts at once.
3. Add a magnet link, a `.torrent` URL or a `.torrent` file.

Direct mode does not hide your IP address. Peer encryption can hide the BitTorrent stream, but use a VPN mode if you need the leak guard and IP protection.

### NordVPN app

1. On **VPN Gate**, click **NordVPN app**.
2. Start NordVPN and connect with **NordLynx**. Wait until NordVPN says it is connected.
3. Open the **VPN Gate** page. It shows each check with its detail. When all checks pass, the gate opens and the engine starts.
4. Add a magnet link, a `.torrent` URL or a `.torrent` file.
5. Optional: in **Settings → Windows integration**, turn on **Open magnets and .torrent files with OxidBit**. This registers `magnet:` links and `.torrent` files for your user account only. The same card has **Show external IP in status bar** (on by default) and, on Windows, **Minimize to tray**, **Close to tray** and **Start minimized**.

If NordVPN is disconnected or drops in a VPN mode, the gate closes, the engine stops, and active torrents are shown as held (paused). When NordVPN is verified again, the engine starts and the torrents resume from the saved session.

### Built-in WireGuard mode (optional)

1. Start OxidBit **as Administrator**. The built-in tunnel creates a Wintun adapter and changes routes and DNS while it runs.
2. Open **VPN Gate**, switch the mode to **Built-in WireGuard**.
3. Click **Choose .conf** (or drop the file on the window) and pick your official NordVPN WireGuard `.conf`. OxidBit parses and validates it, then stores a copy in its config folder. The private key is never shown in the UI or in logs.
4. Click **Connect**. OxidBit creates the tunnel adapter, sets routes and DNS, and runs the full gate check through the tunnel.
5. **Disconnect** stops the tunnel and removes the adapter, routes and DNS that OxidBit added.

If you leave Built-in mode while the tunnel is active, OxidBit disconnects the tunnel. On exit, it disconnects the tunnel too. A full-tunnel config that routes `0.0.0.0/0` must also route `::/0` when Windows has an IPv6 default route; otherwise Connect refuses the config so IPv6 traffic cannot bypass the tunnel. If setup fails partway, OxidBit removes the routes, DNS, addresses and adapter changes it made. When OxidBit starts in Built-in mode as Administrator, it also removes stale state left only by the OxidBit WireGuard adapter after a crash. Do not edit the WireGuard config's `Address`, `Endpoint` or keys unless you know what you change.

## 🛡️ How the VPN Gate Protects You

The table below applies to **NordVPN app** and **Built-in WireGuard** modes. In **Direct connection** mode the gate is open and the engine starts without a VPN.

| Moment | What happens |
| --- | --- |
| Startup (VPN mode) | Gate is closed. Engine is not started. Local check runs at once, then the full check. |
| Gate opens | Only after local checks and the full exit check pass. The engine starts with a fresh session and the pending queue starts. |
| Local check fails | At the next local check (about every 0.25 s): gate closes, the engine is stopped and replaced, in-flight additions go back to the queue. |
| Exit IP changes or disagrees | The next full check (at most 12 seconds later, or on Refresh VPN) closes the gate. |
| NordVPN reconnects | The local transition bumps the check epoch, so old results are ignored. A fresh full check must pass before the engine restarts. |
| Engine start fails | The gate stays closed. Use **Refresh VPN** to retry after fixing the cause (for example a port conflict). |
| App closes | The engine is stopped, totals and pending items are saved, and the built-in tunnel is disconnected. |

**Direct-connection baseline.** While the gate is closed and no usable VPN adapter exists, OxidBit asks the same public-IP services for your direct IP once a minute (and on refresh). It stores this IP so it can reject an exit IP that is really just your direct connection. This lookup is the only network activity while the VPN is off; it carries no torrent data. When a usable VPN adapter exists, OxidBit does not record a baseline, because that IP could be the VPN exit. In **Direct connection** mode this baseline probe does not run, because no VPN check needs it; a separate direct-mode probe learns your public IP for the VPN tab, the Peers own row and the status bar.

**What the gate does not do.** In NordVPN app mode, OxidBit does not add firewall rules or change routes. It relies on the NordVPN adapter and the winning default route. If NordVPN disconnects, Windows can send new connections over your normal network. OxidBit's ~0.25 s local loop stops the engine quickly, but it is not a kernel-level kill switch. For strict blocking at all times, use NordVPN's own kill switch or firewall rules. **Direct connection** mode has no leak guard: if you want one, use a VPN mode.

## 📡 Status Bar External IP

The status bar shows an IP chip at the bottom right, between the speed readouts and the VPN pill. Turn **Show external IP in status bar** off in **Settings → Windows integration** to hide it. The chip shows only verified data:

| Gate state | Chip | Meaning |
| --- | --- | --- |
| Open in a VPN mode | `External IP 186.247.175.112` (blue) | The verified VPN exit IP from the full gate check. |
| Open in Direct connection mode | `External IP 73.187.11.109 · direct` (yellow) | The public IP found by the direct-mode probe. Direct mode runs no VPN exit check. |
| Closed, local check confirmed no usable VPN adapter | `External IP 73.187.11.109 · direct` (yellow) | The direct-connection baseline IP. The VPN is off. |
| Closed before the first local check, VPN adapter present, or no baseline yet | `External IP —` (grey) | No safe IP to show. An old direct IP is never shown while a VPN adapter may carry traffic. |

In Direct connection mode the probe runs every 5 minutes while the direct gate is open, even when the torrent engine is stopped. The VPN Gate tab shows the same IP in its PUBLIC IP key fact and in the DIRECT CONNECTION card (`YOUR PUBLIC IP`), and skips the verification steps while no VPN is connected (direct mode, or a VPN mode with no usable VPN adapter; while a check is still running it shows the pending steps instead of claiming the VPN is disconnected).

## 📂 Torrents and Data

- **Downloads** go to `%USERPROFILE%\Downloads\OxidBit` by default. Change it in Settings.
- **Config** is in `%APPDATA%\OxidBit` (`settings.json`, `trackers.json`, `blocklists\`, `logs\`, the copied WireGuard config and the engine session folder). Set `OXIDBIT_CONFIG_DIR` to use a different folder.
- **Local log**: OxidBit writes a rotating log at `%APPDATA%\OxidBit\logs\oxidbit.log` (2 MiB per file, with three old files). It redacts WireGuard keys, magnet links and secret query values. The log stays on the local disk; OxidBit sends no telemetry.
- **Magnet links**: `magnet:?xt=urn:btih:…` with a 40-character hex or 32-character Base32 info hash. Bare info hashes work too. BitTorrent v2 (`urn:btmh`) magnets are not supported yet. Conflicting `xt` hashes in one magnet are rejected; OxidBit also checks resolved metadata against the requested info hash and removes the torrent if it differs.
- **Resolving magnets and `.torrent` links** can take a while. A pending row shows the state (`Checking safety…`, `Needs review`, `Adding torrent…`, or waiting for the VPN/engine). Local `.torrent` files and URLs are fetched or resolved once; the cached metadata is reused for the add. Use the × button on the row, or select the row and press **Remove**, to cancel a pending add at any stage, including while it waits for review. If resolution or the safety check takes longer than 180 seconds, it fails with a notice. If the gate closes while resolving or adding, the item goes back to the queue, and an approved torrent skips the safety check again when the engine is ready. Clean torrents are added automatically; risky ones wait as **Needs review** until you choose **Add anyway** or **Remove** in the Safety check dialog.
- **When the gate is closed**, the library from the last running session is shown as held, with zero speeds. Pause, resume, remove and clear actions are refused with a notice. Open a VPN mode or wait for Direct connection to start to change the library.

## 📋 Tracker Lists

The Trackers page lists the built-in GitHub sources, their tracker counts, last refresh time and any error. You can enable, disable, add or remove lists and refresh on demand. Trackers are merged into new torrents when they are added. Changing sources is blocked during a refresh. A refresh that fails keeps the last good cached lists.

### Per-torrent tracker health and reannounce

Open a torrent and select the **Trackers** tab in the detail panel. Each row shows:

- **Status**: `Working` (green), `Error` (red), `Checking…` (an announce is in flight) or `Waiting` (not running yet).
- **Seeds** and **Peers**: the seeders and leechers the tracker reported in its last successful announce.
- **Supplied**: the number of peer addresses the tracker returned in that reply.
- **Next**: the countdown to the next automatic announce or error retry (`now`, `in 12s`, `in 4m`, and so on).

A failed tracker shows its error line under the URL. Hover a row for the full URL, the completed/downloaded count when the tracker reports it, the timer interval, the last success time and the last error. `—` means the tracker has not supplied a value. An HTTP reply without a seed or peer count shows `—`, not `0`. Paused or held torrents show `Waiting` with no stale counts.

Trackers reannounce automatically on their timer. HTTP trackers use the `min interval` or `interval` in the tracker reply (1800 seconds when zero). UDP trackers use the returned interval with a 5-second minimum. Failed HTTP announces retry with backoff from 10 seconds up to 10 minutes. Failed UDP announces retry from 30 seconds up to 10 minutes. A manual reannounce wakes the tracker at once and then resumes the normal timer.

On completion, OxidBit sends `event=completed` once, right away, and keeps the normal periodic announces running with no event. A torrent that is already complete when it starts (a resumed seed) sends `started` with `left=0` and does not send `completed`. UDP trackers follow the same rule, so `started` and `completed` are not repeated on every announce.

Seeding after completion: a finished torrent stays live. It still queues new peers from tracker replies, and failed outgoing connections keep retrying with the normal backoff, so it can reach tracker-supplied leechers after completion. If the **Trackers** tab shows `Working` and **Next** counts down but uploads stay at 0, check that your listen port is reachable through Windows Firewall, NAT/router port forwarding and any VPN. Trackers return the port OxidBit announces; an unreachable port still allows outbound connections, but incoming peers cannot connect.

- **Right-click a tracker row** → **Reannounce This Tracker**, **Reannounce All Trackers** or **Copy Tracker URL**.
- **Right-click selected torrent rows** in the Transfers table → **Reannounce Trackers** reannounces all trackers for every selected torrent.
- **Reannounce All** in the Trackers tab header reannounces all trackers for the selected torrent.

A manual reannounce shows a notice with how many trackers were asked. It is refused with a notice while the engine is stopped or the torrent is paused.

## 🚧 PeerBlocker

The PeerBlocker page has one master switch (**Block listed peers**, on by default). When it is on, OxidBit merges all enabled blocklist sources into one sorted, de-duplicated P2P file at `%APPDATA%\OxidBit\blocklists\merged.p2p` and gives it to the torrent engine. The engine checks every incoming and outgoing **peer** connection against the list and drops listed peers before data moves. Dropped peers are counted in the **Blocked peers** stat on the page (`in` and `out` since the last engine start). Tracker and web-seed HTTP requests are not peer connections and are not filtered by the blocklist.

**Supported formats.** PeerBlock P2P lines (`name:startIP-endIP`, IPv4 and IPv6), CIDR lines (`1.2.3.0/24`, `2001:db8::/32`), one IP per line, and `#` comments (full-line, or inline after whitespace when the direct parse fails). Files may be plain text or gzip. Invalid UTF-8 bytes in a description are replaced with `�` instead of rejecting the whole list. OxidBit writes the merged file as `oxidbit:start-end` / `oxidbit6:start-end` lines without spaces, which is the format `librqbit` 9.1.0 parses.

**Built-in sources:**

| ID | Source | Default | Details |
| --- | --- | --- | --- |
| `oxidbit-reserved` | OxidBit Reserved & Bogon (generated) | On | Generated by OxidBit from IANA special-purpose IPv4 and IPv6 ranges (private, loopback, link-local, CGNAT, documentation, benchmark, multicast, future-use and more). 29 entries merge to 27 ranges. Bundled inside the executable. |
| `naunter` | BT_BlockLists community merge | On | `https://raw.githubusercontent.com/Naunter/BT_BlockLists/master/bt_blocklists.gz`. PeerBlock P2P list rebuilt daily on GitHub. Live check on 2026-12-26: 8.5 MB gzip download, 690,514 entries, 396,868 ranges. |
| `robertoschiavone` | I-Blocklist merged (community mirror) | On | `https://github.com/robertoschiavone/blocklist/releases/download/latest/blocklist.p2p`. Daily I-Blocklist P2P merge without reserved and Tor ranges. Live check: about 27 MB plain, 516,679 entries, 302,747 ranges. |
| `colindean` | Community P2P merge (large, optional) | Off | `https://github.com/colindean/transmission-blocklist/releases/latest/download/blocklist.gz`. Weekly, very large (about 1.06 million ranges, 10.6 MB gzip, ~954 MB decompressed). Off by default because parsing it costs seconds and memory. |
| `f1lby-unassigned` | Unallocated IPv4 ranges | Off | `https://raw.githubusercontent.com/f1lby/p2pblocklists/main/UNASSIGNED.p2p`. Small, rebuilt daily. Useful as an extra bogon-style list. |

**Why these sources.** `https://www.iblocklist.com/lists` describes the original PeerBlock lists, but direct script downloads from that site now stop at a browser check (HTTP 401/403). The gist `https://gist.github.com/johntyree/3331662` documents P2P list parsing. OxidBit therefore uses daily or weekly GitHub mirrors of PeerBlock P2P lists that can be fetched without a browser. You can still paste any direct `http(s)` link to a P2P list in **Add a P2P list**, or import a local `.p2p`, `.txt` or `.gz` file. Built-in lists cannot be removed, only disabled.

**Our generated list.** `scripts\generate-bogon-list.ps1` writes `crates\oxidbit-blocklist\lists\oxidbit-reserved.p2p`. The crate embeds that file at compile time, so every build ships the reserved-range list and enables it by default. Run the script again when IANA changes a special-purpose registry, then rebuild. To check or update the generated file in one step: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\generate-bogon-list.ps1`.

**Refresh and cache.** Enabled remote lists refresh automatically every 24 hours (on app start when the cache is missing or old, and from the background loop), and at once with **Refresh Now**. If a source failed, or an enabled remote source has no ranges yet, it is retried after 15 minutes instead of waiting a full day. A refresh downloads at most 64 MB per source with a 150 s timeout, parses off the UI thread, and stores canonical copies in `blocklists\cache\<id>.p2p`. Imported files are copied to `blocklists\local\<id>.p2p`, so the original file can be moved. Source state, errors and the last refresh time live in `blocklists\sources.json`. A failed refresh keeps the old cached ranges and shows the error on the source row.

**Applying changes.** Enabling or disabling a source, the master switch, adding, removing, importing or a refresh that changes the merged ranges triggers an engine restart through the VPN gate if the gate is open. If the gate is closed, the change is saved and applies when the engine next starts. The engine restart is the same path as a settings change: torrents resume from the persisted session.

**Test an IP.** The PeerBlocker page checks an IPv4 or IPv6 address against all enabled lists and lists the matching source names. It does not need a running engine.

**Safe defaults and limits.** The bundled reserved list blocks LAN, loopback, CGNAT, documentation and multicast ranges by design; P2P peers should never use those addresses. The engine runs in IPv4-only mode by default (Settings), so IPv6 peers are not used unless you turn that option off; IPv6 ranges are still merged and tested. Lists are third-party data and can contain false positives. PeerBlocker does not replace the VPN gate and does not filter trackers.

## 💻 Command Line

```text
oxidbit [OPTIONS] [MAGNET | TORRENT_URL | TORRENT_FILE ...]

  --check-vpn          Run one gate check with the saved connection mode, print the JSON
                       report and exit. Direct mode reports the gate open without VPN
                       checks. Exit code 0 = gate open, 1 = gate closed.
  --smoke              Headless diagnostic (no window). Uses a temporary config folder
                       unless OXIDBIT_CONFIG_DIR is set. Prints gate, engine, queue and
                       tracker state and exits. Exit code 0 when the final state matches
                       the mode: Direct needs gate open + engine running; VPN modes need
                       gate closed + engine stopped.
  --smoke-seconds=N    Duration of --smoke (3 to 600, default 10).
  --minimized          Start minimized. On Windows, starts in the tray when Minimize to tray is on.
  -h, --help           Show help.
  -V, --version        Show the version.
```

Examples:

```powershell
.\target\release\oxidbit.exe --check-vpn
.\target\release\oxidbit.exe --smoke --smoke-seconds=12
.\target\release\oxidbit.exe "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
```

`--help`, `--version`, `--check-vpn` and `--smoke` do not take the GUI single-instance mutex. A normal GUI launch takes the mutex; later launches forward magnet and `.torrent` inputs to the primary window and exit. `--smoke` skips updater checks.

On Windows the release executable uses the GUI subsystem, so a normal launch opens no console window. With a CLI flag it attaches to the parent terminal when one exists and prints the output there; in CI the smoke step uses `Start-Process -Wait` with redirected output to capture the text and exit code.

## 🔨 Build and Run

Normal installs and updates come from GitHub Releases. You do not need to build on your PC. Local builds are optional and only for development.

### Build from source (optional, development only)

Install Rust 1.90 or newer with the MSVC toolchain (Visual Studio Build Tools with **Desktop development with C++**). Then run from the repository root in PowerShell:

```powershell
git clone https://github.com/Co2Noss/oxidbit.git
cd oxidbit
cargo build --release --locked -p oxidbit-app
.\target\release\oxidbit.exe
```

Use `cargo run -p oxidbit-app` for a debug build. The release profile uses `opt-level = 3`, thin LTO, 16 codegen units, stripped symbols and unwinding panics. A local build produces one executable: `target\release\oxidbit.exe`. To get a normal install or an update, use the GitHub Release installer or the in-app updater instead.

On **Linux**, install Rust 1.90 or newer, a C compiler, `pkg-config` and OpenSSL headers (`sudo apt-get install -y build-essential pkg-config libssl-dev` on Debian/Ubuntu), then run:

```bash
git clone https://github.com/Co2Noss/oxidbit.git
cd oxidbit
cargo build --release --locked -p oxidbit-app
./target/release/oxidbit --version
```

On **macOS**, install Rust, `pkg-config` and OpenSSL 3 (`brew install pkg-config openssl@3`), then build with:

```bash
export PKG_CONFIG_PATH="$(brew --prefix openssl@3)/lib/pkgconfig"
cargo build --release --locked -p oxidbit-app
./target/release/oxidbit --version
```

Linux and macOS builds are intended for **Direct connection** mode; their instructions above have not been run yet on this machine. See [Platform Support](#-platform-support) for the feature differences. Android is not supported yet.

### GitHub Actions build, releases and installer

All normal builds, the Windows installer and releases run on GitHub Actions in `.github/workflows/windows-build.yml`.

1. **Build job** (`windows-latest`, on every `push` and on manual `workflow_dispatch`):
   - checks out the repository and installs stable Rust with the `x86_64-pc-windows-msvc` target;
   - reads the workspace version from the root `Cargo.toml` and checks that it is numeric `major.minor.patch`;
   - runs `cargo test --workspace --locked`;
   - runs `cargo build --release --locked -p oxidbit-app`;
   - runs the release smoke test (`--smoke --smoke-seconds=10`) through `Start-Process -Wait` with redirected output, because the release executable uses the Windows GUI subsystem and has no console window; it checks the Direct connection gate, engine start and clean shutdown;
   - downloads pinned Inno Setup 6.7.4, checks its SHA-256, and compiles `installer\oxidbit.iss` to `dist\OxidBit-Setup-<version>.exe`;
   - smoke-tests the installer: silent per-user install to a temporary folder with `/launch=0`, checks the installed `oxidbit.exe --version`, confirms the installer did not start `oxidbit.exe`, then silently uninstalls;
   - stages `oxidbit.exe` and `OxidBit-Setup-<version>.exe` and uploads them as artifact `oxidbit-windows-x64`.

Ordinary pushes do **not** publish a release. They only run the build job and upload the artifact.

`.github/workflows/linux-macos-build.yml` runs on every push and manual run on `ubuntu-latest` and `macos-latest`. It installs OpenSSL headers (Linux) or points `PKG_CONFIG_PATH` at Homebrew OpenSSL (macOS), runs `cargo test --workspace --locked`, builds the release executable and checks `oxidbit --version`. Both jobs (Linux x64 and macOS arm64) passed for commit `5a138c3`. It does not publish releases or upload artifacts yet.

2. **Release job** (after the build job passes) publishes a GitHub Release only when:
   - a tag `v<Cargo.toml version>` is pushed (for example `v0.2.0`), or
   - the workflow is run manually on `main` with `release=true`. Optional inputs: `tag` (must be `v<version>`) and `prerelease` (`true` marks the release as a pre-release).

   The release job downloads the artifact, checks that the tag matches the workspace version and that both assets exist, then creates a new GitHub Release `OxidBit <tag>` with generated notes and both assets. It rejects a release that already exists for the tag (bump `[workspace.package] version` before another release) and rejects a tag that already points at a different commit. It never overwrites existing release assets. `prerelease=true` marks a new release as a pre-release. It uses pinned action commits and the automatic `GITHUB_TOKEN`: `contents: read` for the build job, and `contents: write` plus `actions: read` only for the release job. No extra secret is needed.

**Publishing a release happens only when the user says so.** Do not bump the version or publish a release automatically. To release when asked:

1. Set a new numeric version in `[workspace.package] version` in the root `Cargo.toml`. Use a higher version than any existing release; an existing release or tag is rejected. All crates inherit it with `version.workspace = true`, so the binary version, the peer ID digits, the client name, the installer name and the release tag stay in step. Update `Cargo.lock` if Cargo needs it.
2. Commit and push to `main`.
3. Publish the release in one of two ways:
   - push a matching tag: `git tag v<version>` and `git push origin v<version>`; or
   - run the workflow manually on `main`: `gh workflow run windows-build.yml -f release=true` (optional: `-f tag=v<version> -f prerelease=true`).

The release tag must be `v<version>`. The latest release is [v0.3.2](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.2) and includes both `oxidbit.exe` and `OxidBit-Setup-0.3.2.exe`. The older [v0.3.1](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.1), [v0.3.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.0) and [v0.2.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.2.0) releases also include both files; [v0.1.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.1.0) has only the portable `oxidbit.exe` and predates the installer and updater. The portable download URL is:

```text
https://github.com/Co2Noss/oxidbit/releases/latest/download/oxidbit.exe
```

The GitHub Actions workflow compiles the installer and smoke-tests a silent per-user install, the installed version and uninstall. The in-app updater's live release fetch, download, silent update and relaunch are not covered by CI and still need a live release test.

### Testing

```powershell
cargo test --workspace --locked
```

The workspace has **342 unit tests and 1 doc test**; 6 tests are ignored by design: 4 live tests and 2 on-demand soak/performance tests (app 84, blocklist 17, gui 73 with 1 ignored benchmark, platform 29, torrent 43 plus 1 ignored integration soak test, trackers 23 with 1 ignored, vpn 41 with 1 ignored, wireguard 32 with 2 ignored). The pre-download safety check adds app +8 (7 offline scanner tests and 1 backend review/approve/stale-result flow), gui +4 (safety dialog/approve, held-row review request, held-row right-click menu without a dialog, and the remove-only menu for a row without review), and torrent +6 (metadata summary parser, magnet info parsing, and list-only inspection of bytes and URLs). Loopback tests start local engines, trackers and MSE peers on `127.0.0.1`; they do not change VPN settings, routes or registry keys. `cargo check --workspace` and `cargo check -p oxidbit-gui --examples` also pass, with only existing workspace manifest warnings. The demo example adds 1 test: `cargo test -p oxidbit-gui --example demo`. Saved upload totals and the persisted Health column setting add 9 tests: app +7 (settings round trip, saved-total store round trip, new-live-session counting, model total and ratio, saved total across a real engine restart and removal, Clear finished and cancelled-add cleanup, Health column save without engine restart) and gui +2 (Health column sync from the model without overriding a local toggle, and Settings draft sync when the column changes). The tray icon and hide-to-tray behavior add 8 tests: app +5 (`TrayWindowState` state-machine tests for title-bar minimize, native minimize, close, show/restore and tray exit), gui +1 (title-bar minimize/close requests clear after the shell handles them), and platform +2 (single-instance activation request taken once, and tray tooltip UTF-16 fill/truncation). The tray settings add 4 tests: app +3 (Minimize to tray and Close to tray defaults for old settings, round trip and no engine restart; `TrayWindowState` taskbar minimize and close-to-exit behavior; close-to-exit latches quit for system and title-bar Close) and gui +1 (settings draft sync for both tray switches).

| Crate | Unit tests | Ignored by design |
| --- | ---: | ---: |
| `oxidbit-app` | 84 | 0 |
| `oxidbit-blocklist` | 17 | 0 |
| `oxidbit-gui` | 73 | 1 |
| `oxidbit-platform` | 29 | 0 |
| `oxidbit-torrent` | 43 | 0 |
| `oxidbit-trackers` | 23 | 1 |
| `oxidbit-vpn` | 41 | 1 |
| `oxidbit-wireguard` | 32 | 2 |

`crates/oxidbit-torrent/tests/soak.rs` adds 1 ignored integration test. Run the on-demand performance and soak checks with:

```powershell
cargo run --release -p oxidbit-blocklist --locked --example bench_merge -- 1000000
cargo test -p oxidbit-gui --locked perf_bench_1000_torrents -- --ignored --nocapture
cargo test -p oxidbit-torrent --locked --test soak -- --ignored --nocapture
```

The vendored MSE code has its own tests:

```powershell
cargo test --manifest-path vendor/librqbit/Cargo.toml --lib mse
```

This command passes **20 tests**. Cargo creates `vendor/librqbit/target` and `vendor/librqbit/Cargo.lock`; delete them afterwards if you do not want local build files there.

The patched vendored tracker client has its own tests:

```powershell
cargo test --manifest-path vendor/librqbit-tracker-comms/Cargo.toml --lib
```

This command passes **16 tests** with 1 ignored: the 4 tracker-status tests (reannounce with no receivers returns 0, snapshots are sorted and target matching works, only active loops are counted and stale guards are ignored, and status transitions record counts and errors, with completion wake-up asserted in the same test), 2 announce-event state tests (`started` and `completed` are sent once; an already-complete torrent never sends `completed`), 7 HTTP/UDP parser, response and retry tests (missing `complete`/`incomplete` counts stay `None`; replies without `peers`, with only `peers6`, or without `interval` parse; a lost UDP packet is resent until the reply arrives; a UDP timeout names the tracker address, request kind and try count), and 3 dual-stack UDP race tests (the first family to succeed wins without waiting for the other, a failed family falls back to the other, and two failures report both errors). Cargo may create `vendor/librqbit-tracker-comms/target` and `vendor/librqbit-tracker-comms/Cargo.lock`; delete them afterwards if you do not want local build files there.

To run the release smoke test after a build:

```powershell
.\target\release\oxidbit.exe --smoke --smoke-seconds=12
```

The UI demo and screenshot harness is also useful for visual checks:

```powershell
cargo run -p oxidbit-gui --example demo
cargo run -p oxidbit-gui --example demo -- --size 1440x900 --screenshot-all .tmp\shots
```

### Helper scripts

Run these from the repository root in PowerShell:

| Script | Purpose |
| --- | --- |
| `.\scripts\build-release.ps1` | Optional development helper: build the release `oxidbit.exe` locally and print its path. Normal builds and installers come from GitHub Actions. |
| `.\scripts\run-dev.ps1 [args]` | Run the debug build and pass arguments to it. |
| `.\scripts\register-magnet.ps1 [-SkipTorrent] [-IncludeTorrent] [-ExePath <path>]` | Register `magnet:` links and `.torrent` files under `HKCU` (both by default). `-SkipTorrent` registers magnet links only; `-IncludeTorrent` is kept for compatibility. |
| `.\scripts\unregister-magnet.ps1` | Remove only the handlers and `OpenWithProgids` value OxidBit owns. |
| `.\scripts\generate-bogon-list.ps1 [-OutputPath <path>]` | Regenerate the bundled reserved/bogon P2P list (`crates\oxidbit-blocklist\lists\oxidbit-reserved.p2p` by default). |

## 🗂️ Project Layout

| Crate | What it contains |
| --- | --- |
| `crates/oxidbit-app` | Binary `oxidbit`: backend coordinator, VPN gate state machine, pending queue, settings, PeerBlocker wiring, GitHub Releases updater (`updater.rs`), CLI, single-instance startup, custom borderless viewport, icon build script (`build.rs`), eframe wrapper. |
| `crates/oxidbit-gui` | egui/eframe user interface with borderless custom title bar and window controls, Statistics page (`statistics.rs`), Peers `% DONE` column, Settings Updates card, flag cache. Backend-agnostic: the app sends `UiModel` snapshots and receives `UiAction` values. |
| `crates/oxidbit-blocklist` | PeerBlock P2P parser and merger, built-in source catalog, the bundled generated reserved list, remote refresh with cache, local import, IP test. |
| `crates/oxidbit-torrent` | `librqbit` wrapper: engine lifecycle, persistence, fast resume, limits, blocklist file loading, peer encryption mode, per-peer progress and seed state, per-tracker health and reannounce, per-file download priorities (`FilePriority`, `set_file_priority`), offline peer country lookup (bundled DB-IP Lite data in `crates/oxidbit-torrent/assets`), snapshots, pause, resume, remove. |
| `vendor/librqbit` | Vendored `librqbit` 9.1.0 (Apache-2.0) with MSE/PE peer encryption, live per-file priority levels and ordering (`FilePriority`, `ManagedTorrent::update_file_priorities`, queued-piece order), peer snapshot progress/seed fields (`PeerStats::from_peer` counts the peer bitfield over the torrent piece count), tracker status/reannounce hooks (`ManagedTorrent::tracker_statuses`, `reannounce_trackers`), completion wake-up for the tracker client, and bounded retry for failed outgoing peers while seeding. The encryption code is ported from upstream rqbit PR #633 by lingdiansr. See `vendor/librqbit/OXIDBIT.md`. |
| `vendor/librqbit-tracker-comms` | Vendored `librqbit-tracker-comms` 9.1.0 (Apache-2.0), used as a path dependency by vendored `librqbit`: per-torrent `TrackerCommsMonitor`, per-tracker announce status, seed/peer/supplied counts, one-time `started`/`completed` announce events, completion wake-up, automatic timer and manual reannounce. |
| `crates/oxidbit-vpn` | Native Windows IP Helper network inspection (no PowerShell helper), gate checks, exit-IP consensus, NordVPN network classifier, built-in WireGuard controller. On non-Windows platforms VPN modes fail closed with an explicit inspection error; Direct mode works. |
| `crates/oxidbit-wireguard` | BoringTun and Wintun userspace WireGuard client (Windows-only tunnel), `.conf` parsing and validation (all platforms), route/DNS setup and cleanup. Non-Windows builds keep config parsing and key generation and return `WgError::Unsupported` from `connect`. The `wintun.dll` (amd64, Wintun 0.14.1) is embedded in the Windows binary; its license and provenance are in `crates/oxidbit-wireguard/assets/`. |
| `crates/oxidbit-trackers` | GitHub tracker source parsing, refresh, cache and export. |
| `crates/oxidbit-platform` | Per-OS paths, elevation (Windows token check / Unix `geteuid`), Windows registry handlers and named-mutex single instance, Linux XDG desktop entry and `xdg-mime` handlers, macOS app detection, file dialogs, NordVPN detection, forwarding. |

`installer/oxidbit.iss` defines the Windows installer. `.github/workflows/windows-build.yml` builds the executable and installer on GitHub Actions and publishes releases only when requested. `.github/workflows/linux-macos-build.yml` tests and builds on Linux x64 and macOS arm64 (passed for commit `5a138c3`; Direct connection mode only). `docs/CONTRACTS.md` records the interfaces between the crates.

## ✅ Verification Status

Checks that ran locally on the build machine (Windows, x64), plus GitHub Actions results for `v0.1.0`, `v0.2.0`, `v0.3.0`, `v0.3.1` and `v0.3.2`:

- **OxidBit client identity and current build:**
  - `cargo test --workspace --locked`: **342 unit tests and 1 doc test pass**; 6 tests are ignored by design (4 live tests plus the GUI performance benchmark and the torrent integration soak test). Per crate: app 84, blocklist 17, gui 73 (1 ignored benchmark), platform 29, torrent 43 plus 1 ignored integration test, trackers 23 (1 ignored), vpn 41 (1 ignored), wireguard 32 (2 ignored). The tray icon and hide-to-tray behavior add 8 tests: app +5 (`TrayWindowState` state-machine tests), gui +1 (title-bar minimize/close requests clear after the shell handles them), platform +2 (single-instance activation request taken once, tray tooltip fill/truncation). The tray settings add 4 tests: app +3 (Minimize to tray and Close to tray defaults for old settings and round trip without an engine restart; `TrayWindowState` taskbar minimize and close-to-exit behavior; close-to-exit latches quit for system and title-bar Close), gui +1 (settings draft sync for both tray switches). Pre-download safety adds 18 workspace tests: app +8 (seven offline scanner tests for programs, double extensions, macro-capable documents, archives and disk images instead of video, legacy documents, shortcuts, trailing dots, disguised archives, source-name mismatch/HTTP links, archive caps and normal video pass; plus one backend test for stale-result ignore, hold → approve → cached add), gui +4 (safety dialog Add anyway action, held pending-row primary-click review request, held pending-row right-click menu with Review safety that does not open the dialog, and the remove-only menu for a pending row without review), and torrent +6 (3 metadata summary parser tests, magnet info parsing, and list-only inspection of bytes and a loopback URL without adding or downloading). Peer sorting adds 3 GUI tests: one checks every Peers column in both directions with the own row first; one covers invalid/empty address fallbacks and numeric ties; one clicks all 9 headers and checks default direction and toggling. Latest reliability/speed pass added: updater SHA-256 verification, local redacted rotating log, atomic state writes with settings backup, WireGuard transactional cleanup/stale cleanup/IPv6 full-tunnel guard, k-way blocklist merge with parallel fetch and safe failure handling, lightweight engine summary snapshots with detail caching, UI model Arc/dedup, virtualized transfer rows, cached table ordering, event-driven UI wakeups and reduced repaint timers. Vpn adds 2 gate tests (`cleartext_owner_source_alone_cannot_pass_nord_check`, `public_ip_requires_unique_majority`); gui adds 1 `external_ip_chip_formats_vpn_direct_and_unknown_ips` test plus the VPN-tab phase test. File priorities add 9 workspace tests: `oxidbit-torrent` priority labels/serde plus a real local 3-file test (pause, set priorities, resume, live change, pause, full restore, invalid index/length, selected bytes), four backend tests (store round-trip/corruption, UI-to-engine mapping, live set → Do Not Download → restart re-applies levels from disk → remove cleanup, held-engine update) and two GUI tests (menu labels/pills and a real egui pointer test: right-click file 0 → Highest emits `SetFilePriority`, right-click file 1 → Do Not Download emits it). The app also adds one test for the non-Windows update-capability message. The vendored `librqbit` adds 4 standalone tests outside the workspace (`cargo test --manifest-path vendor/librqbit/Cargo.toml --lib -- priority_tests` and `iter_queued_pieces_follows`): priority ordering helpers, selection mapping, and queued-piece order following a runtime reorder with Do Not Download files never queued. Vpn stayed at 39: the two PowerShell snapshot tests were replaced by `sockaddr_conversion_handles_ipv4_and_ipv6` and `native_snapshot_is_internally_consistent`. `cargo test -p oxidbit-gui --example demo` adds 1 test. The GUI tests now include synthetic pointer-click tests for the redesigned Transfers toolbar (Add, Resume, Pause, Remove, Settings, and the Columns menu that toggles the Torrent Health column), the table header right-click menu, and sidebar (drop/Add, smart view, category, tracker health row, gear, VPN strip) plus a sidebar layout check that the drop button clears the throughput card. Engine tests cover the 3-second speed window and a loopback seeding snapshot that lists the uploading peer with a live upload speed. `cargo check --workspace` and `cargo check -p oxidbit-gui --examples` pass, with only existing workspace manifest warnings.
  - **This update (saved upload totals and Health column setting):** app +7 (`health_column_setting_defaults_off_and_round_trips`, `torrent_stats_store_round_trips_and_accumulates`, `upload_growth_counts_new_live_sessions`, `model_shows_saved_upload_total_and_ratio`, `saved_upload_total_survives_restart_and_clears_on_remove` and `clear_finished_and_cancelled_adds_remove_saved_totals` on a loopback engine, `set_health_column_saves_setting_without_engine_restart`) and gui +2 (`health_column_setting_syncs_from_model_and_keeps_local_toggle`, `health_column_change_syncs_into_the_settings_draft`) pass. The app was not launched for this fix, so the restored Health column and upload totals are verified by unit tests only and were not viewed in a live window.
  - **This update (tray icon and hide to tray, Windows):** a debug build was viewed live at 1600×900 on a 100% DPI 1920×1080 display with an isolated config folder. The OxidBit tray icon appeared in the Windows 11 notification-area overflow. The title-bar Minimize and Close buttons each hid the window to the tray (no visible window, taskbar button removed, process still running), clicking the tray icon restored the window, and a second launch restored the hidden window. Right-clicking the tray icon showed **Show OxidBit** and **Exit OxidBit**; choosing Exit shut the app down cleanly (`GUI exited normally`), ended the process and removed the tray icon. With `--minimized` the app started with no visible window and restored from the tray icon. Win+Down native minimize and Alt+F4 were also driven live on the rebuilt debug build: both hid the window to the tray (no visible window, process still running) and the window came back after a second launch. Minimize from the taskbar button and the taskbar Close command were not driven separately; they use the same `TrayWindowState` paths and are covered by unit tests.
  - **This update (Minimize to tray and Close to tray settings, Windows):** a debug build was viewed live at 1600×900 on a 100% DPI 1920×1080 display with an isolated config folder. **Settings → Windows integration** showed **Minimize to tray** and **Close to tray** switches, both on by default, with the start-minimized hint "Launch OxidBit in the tray instead of showing the main window." Turning **Minimize to tray** off changed the hint to "Launch OxidBit minimized to the taskbar instead of showing the main window." Clicking **Save Changes** showed the "Settings saved." notice and wrote `"minimize_to_tray": false` (`settings_rev` 2); the title-bar Minimize button then minimized the window to the taskbar (window reported `minimized: true` at -32000, -32000, process still running, not hidden) and a second launch restored it. Turning **Close to tray** off and saving wrote `"close_to_tray": false` (`settings_rev` 3); the title-bar Close button then exited the app cleanly (`GUI exited normally`, exit code 0, no window left). A second debug run with an isolated settings file that had `"minimize_to_tray": false` and `"close_to_tray": false` (log: `minimize to tray: false, close to tray: false`) was also driven live: Win+Down minimized the window to the taskbar (`minimized: true` at -32000, -32000, process still running), a second launch restored it, and Alt+F4 exited the app cleanly (`GUI exited normally`, exit code 0, no window left). Tray hiding with both switches on (title-bar Minimize/Close, Win+Down, Alt+F4, tray Show/Exit) was verified live in the tray update above. Mixed combinations (one switch on, one off), tray Exit with the switches off, `--minimized` on the taskbar, and toggling a switch while the window is hidden were not driven live; they use the same `TrayWindowState` paths and are covered by unit tests.
  - **This update (file priorities, native VPN checks, console fix, Linux/macOS groundwork):**
    - File priorities: the 9 workspace tests and 4 vendored `librqbit` tests above pass. The GUI was not opened in a live window; the Files tab right-click menu was exercised by the egui pointer test only, so its on-screen appearance is not visually verified.
    - Native VPN inspection: `sockaddr_conversion_handles_ipv4_and_ipv6` and `native_snapshot_is_internally_consistent` pass. A live snapshot on this PC matched the old PowerShell output (`Get-NetAdapter`, `Get-NetIPInterface`, `Get-NetRoute`, `Get-DnsClientServerAddress`): the same adapters (NordLynx disconnected with `10.5.0.2` and DNS `103.86.96.100, 103.86.99.100` and metric 5; Ethernet Up with `10.0.0.160`, DNS `1.1.1.1, 1.0.0.1`, metric 20; OpenVPN DCO, TAP-NordVPN and Wi-Fi disconnected), and the same single IPv4 default route (Ethernet ifIndex 5, next hop `10.0.0.1`, route metric 0, interface metric 20, effective metric 20). `cargo run -q -p oxidbit-vpn --example gate_latency` measured 6, 3, 3, 3 and 3 ms per local check with no PowerShell process. `is_elevated()` now uses `OpenProcessToken`/`TokenElevation` instead of PowerShell.
    - Console: the release Windows executable is built with the Windows GUI subsystem (`#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`), so launch opens no console window. CLI flags keep a redirected stdout (pipe or file) and otherwise call `AttachConsole(ATTACH_PARENT_PROCESS)` and `SetStdHandle` before printing. The rebuilt `target\release\oxidbit.exe` (0.3.0) is reported by `file` as `PE32+ executable for MS Windows 6.00 (GUI), x86-64`; locally `oxidbit.exe --version` printed `oxidbit 0.3.0` into a bash file redirect, and in CI the installed `v0.3.0` executable printed `oxidbit 0.3.0` through PowerShell `Start-Process -Wait -RedirectStandardOutput` (exit code 0). The earlier 0.2.0 build printed `oxidbit 0.2.0` through both paths. The first build without the redirect check printed nothing when stdout was redirected; the check fixed that. The GUI launch itself was not opened in a live window in this session, and the interactive-terminal `AttachConsole` path was not observed separately.
    - Cross-platform: `cargo check --locked --target x86_64-unknown-linux-gnu -p oxidbit-gui -p oxidbit-platform -p oxidbit-wireguard` passed. macOS target checks passed for `x86_64-apple-darwin` and `aarch64-apple-darwin` on `oxidbit-platform` and `oxidbit-wireguard`, and for `x86_64-apple-darwin` on `oxidbit-gui`. Full Linux/macOS app cross-checks could not run on this Windows host because `openssl-sys` (from the vendored SHA-1 wrapper on Unix) needs a Linux/macOS C toolchain; they now run in GitHub Actions. The first Linux job failed in `file_priorities_change_selection_order_and_survive_pause_resume` because the test assumed alphabetical file order (Linux lists the files in a different order); the test already looked up each file by name, and it now builds the restored level array from those indices instead of fixed positions (commit `9fa429c`). Run [52149804641](https://github.com/Co2Noss/oxidbit/actions/runs/52149804641) on commit `5a138c3` passed both jobs: Linux x64 (`ubuntu-latest`) and macOS arm64 (`macos-latest`) ran `cargo test --workspace --locked` (242 unit tests pass; 2 ignored; app 47, blocklist 10, gui 56, platform 20, torrent 36, trackers 23, vpn 37, wireguard 13; Windows-only tests are compiled out), built the release executable and checked `oxidbit --version`. No Linux or macOS window, installer or VPN session was run; no Linux, macOS or Android binary was built or run on this Windows machine. Android has no target files yet.
  - Client identity tests (`oxidbit-torrent`): `oxidbit_peer_id_uses_oxidbit_client_code_and_version` checks the `-OX0302-` prefix for version 0.3.2 and checks that the 12-byte tail is random. `engine_handshake_advertises_oxidbit_peer_id` starts a real engine, opens a raw TCP peer connection with BEP 10 enabled, and asserts `-OX0302-` in the 68-byte BitTorrent handshake and `OxidBit/0.3.2` in the extended handshake `v` field. These are loopback tests, not a live transfer with a third-party client.
  - Vendored MSE tests (`cargo test --manifest-path vendor/librqbit/Cargo.toml --lib mse`): **20 passed**, covering DH-768 external bigint vectors, SHA-1/RC4 key derivation with independent constants, duplex MSE handshake, fragmented plaintext prefix replay, responder after sniff, pad/VC abort, plaintext stall timeout, RC4 writer short-write state, outgoing Disabled / Enabled / Forced paths, incoming Forced rejection of a plaintext peer, and incoming On acceptance of a plaintext peer with payload preserved.
  - Engine tests (real engines over loopback, 96,000-byte file): `mse_forced_peers_transfer_between_two_engines` passes with both sides **Forced** (encrypted outgoing and incoming handshakes plus RC4 payload); `mse_on_leecher_falls_back_to_plain_off_seeder` passes with **On** leecher against **Off** seeder; `mse_on_seeder_accepts_plain_off_leecher` passes with **On** seeder against **Off** leecher. All three MSE tests assert that a live engine snapshot reports the remote seeder with `progress == Some(1.0)` and `is_seed == Some(true)`. `partial_peer_progress_is_reported_from_live_bitfield` connects an observer engine to a leecher that holds only some pieces; the observer snapshot reports the live leecher with `is_seed == Some(false)` and `0 < progress < 1`. The partial test passed 4 of 4 repeated runs.
  - Settings tests cover **Off / On / Forced** mapping to the engine, old settings files defaulting to **On**, JSON round-trip (`off`, `on`, `forced`), and engine restart when the choice changes. Direct mode tests cover the open gate without a VPN and the new defaults.
  - Peer country and own-row tests (`oxidbit-torrent`, `oxidbit-app`, `oxidbit-gui`): the 4 `geoip::tests` tests check the bundled DB-IP database and address parsing. `own_peer_row_uses_verified_address_listen_port_and_country` checks the own row's IPv4/IPv6 address, listen port, country lookup, OxidBit client name, transfer totals, torrent progress and loopback fallback. `own_row_ip_prefers_verified_vpn_exit_and_falls_back_in_direct_mode` and `own_ip_probe_updates_direct_mode_row_only_for_current_epoch` check the Direct-mode public-IP fallback and stale-result rejection. `flags::tests::bundled_flags_decode_and_cover_common_countries` decodes bundled flag PNGs. `window_icon_png_decodes_to_square_rgba` checks the embedded window icon data. The existing two-engine MSE tests still poll live snapshots for connected peer rows with `IP:port` addresses and no country on loopback. The own row is added by `build_model`; the backend helpers are unit-tested, but no live GUI session was run against a real torrent with a verified VPN exit IP or Direct-mode probe for this update.
  - Peer `% DONE` and Statistics tests (`oxidbit-gui`, `oxidbit-app`, `oxidbit-torrent`, vendored `librqbit`): `format_peer_done` and column-layout tests cover `100%` seeds, one-decimal partial peers, a non-seed near the end showing `99.9%` (never rounded up to `100%`), `—` for missing or non-finite values, clamping and the nine-column layout at 1180 px. Backend `peer_rows_show_peer_side_rates_totals_completion_and_role` and the extended own-peer test cover `progress` and `is_seed` mapping, the swapped peer-side down/up rates and totals for remote rows, and own-row torrent progress. `PeerStats::from_peer` counts the peer bitfield bits over the torrent's real piece count (byte padding excluded), returns `100%` and seed for full seeds, and returns `None` for an empty bitfield or non-live peer. Live engine tests cover a seeder at 100% and an observed partial peer (see the engine tests above). Statistics tests cover `StatsSummary::from_model` from existing `UiModel` data only (empty model, mixed states and bytes, sidebar-aligned states with queued/prep counted as Downloading and finished paused torrents counted as Completed, zero-download ratio, top-five ordering and percent formatting) plus the `View::Statistics` nav entry and `set_view_by_name` aliases. Demo screenshots `peers.png` (now with `% DONE`: own row 76.8%, UK 74.0%, Australia 52.0%, Canada 100% Seed, Cyprus 88.0%, rqbit 9.1.0 31.0%) and `statistics.png` (KPI cards, Transfers, Network & engine, Top torrents) were viewed at 1440×900; Statistics also rendered at 1180×720 without clipping (Top torrents scrolls below the fold). These are demo data, not live transfers. No live GUI session was run for the Statistics page or real peer bitfield percentages.
  - Per-torrent tracker health, stats and reannounce tests (`vendor/librqbit-tracker-comms`, `oxidbit-torrent`, `oxidbit-app`, `oxidbit-gui`): the standalone patched tracker client passes **16 tests** with 1 ignored, including the 4 tracker-status tests (now also checking completion wake-up), 2 announce-event tests, optional `peers`/`peers6`/`interval` HTTP response parsing, UDP retransmit and timeout-message tests, and 3 dual-stack race tests (`cargo test --manifest-path vendor/librqbit-tracker-comms/Cargo.toml --lib`). Live loopback HTTP tracker engine tests in `oxidbit-torrent` cover: Working state with tracker-reported seeds, peers, optional downloaded count, supplied peer addresses, interval and next announce; targeted reannounce of one URL versus reannounce-all; automatic timer reannounce; unknown tracker URL returning 0; and paused torrents showing Idle trackers with no stale counts and reannounce returning 0. Three further loopback tests cover an HTTP 503 error (Error state, error text and retry time) with manual recovery, two trackers where targeted reannounce reaches only the chosen tracker, and an HTTP reply that omits the seed and peer counts so they stay `None` instead of `0`. Three new loopback seeding tests cover completion and seeding after completion: `completed_torrent_reannounces_and_seeds_new_leecher` checks one `started`, one prompt `completed` with `left=0`, continued timer reannounces with no repeated event, and a fresh leecher that learns the completed target from the tracker and downloads the full payload from it; `completed_seeder_retries_failed_outgoing_peer` checks a finished seed retries a tracker-supplied peer after a failed handshake and that a torrent already complete at start never sends `completed`; `udp_tracker_sends_completed_once_and_keeps_announcing` checks the same one-time event, prompt completion and continuing timer announces through a loopback UDP tracker whose peer list the target uses to find the source. Backend tests map tracker details into the GUI model, reset held torrents to Idle, and check the stopped-engine and no-active-tracker warning notices. GUI unit tests cover status labels and colors, count formatting, next-announce countdown text and the narrow tracker column layout; three egui pointer-click tests drive the **Reannounce All** button, the tracker row menu (**Reannounce This Tracker** and **Reannounce All Trackers**) and the torrent-row **Reannounce Trackers** item with a multi-selection into `UiAction::ReannounceTrackers`. Demo screenshot `docs/screenshots/torrent-trackers.png` shows the Ubuntu Trackers (5) tab: 3 Working rows (seeds 128/64/37, peers 42/18/11, supplied 50/40/30), 1 Error row (`HTTP 503 Service Unavailable`, retry in about 45s) and 1 Checking… row. It was viewed at 1440×900 and rendered at 1180×720 (four rows visible; the fifth/error row scrolls below the fold; no horizontal clipping). These are demo data and loopback tracker tests only; the real app with live public trackers and a live GUI session was not viewed.
  - Completed-resume and multi-select tests: `completed_torrent_can_resume_to_seeding` uses a real finished torrent, pauses it (engine snapshot maps to `Completed`), resumes it with both `resume_all()` and `resume(id)`, and checks it returns to `Seeding`. GUI tests check `Completed.can_resume()`, Ctrl+click toggle, Shift+click ranges, context-menu group retention, multi-row remove labels, selection pruning and removal. Backend test `pause_resume_and_remove_many_apply_to_each_selected_torrent` runs `PauseMany`, `ResumeMany` and `RemoveMany` on two real local torrents. Synthetic pointer clicks with Ctrl/Shift were not driven through a live window; the click helper and UI wiring are tested separately.
  - Updater tests (`oxidbit-app`, `oxidbit-gui`): version parsing and numeric comparison, GitHub release JSON parsing, draft/prerelease rejection, exact installer asset matching (`OxidBit-Setup-<normalized-version>.exe`; no fallback to an older installer), trusted GitHub release URL check, size cap, HTTP/rate-limit error handling, update state machine (check, download progress, ready, install, error and retry), installer `MZ` validation, old installer cleanup, version-bump-safe next-version tests, and the relaunch helper command contract. The helper script writes `update.log`, checks the installer exit code, removes the installer on success and relaunches the previous executable on failure; a test parses the PowerShell script with Windows PowerShell 5.1. GUI tests cover update status styles, top-bar update pill text, download progress text, error actions, release-notes scrolling, badge drag exclusion, badge click opening Settings and close-on-`exit_requested`. No live GitHub release fetch, installer download, installer launch or relaunch was run in this session. On non-Windows builds `UPDATES_SUPPORTED` is false and the backend answers update checks, downloads and installs with the Windows-only notice; `update_capability_and_unsupported_message_are_consistent` covers the message. The PowerShell relaunch-helper tests run only on Windows.
  - Custom title bar tests (`oxidbit-gui`): window-control layout and click commands (minimize, maximize/restore, close), the title-bar minimize/close requests clearing after the shell handles them, maximized icon state, drag start, double-click maximize, edge/corner resize handle coverage and non-overlap, caption buttons not covered by resize handles, and top-bar widgets kept clear at 1180 px and 1600 px widths. The release notes box shows complete lines with a visible scrollbar when notes overflow. The demo harness rendered the borderless top bar at 1440×900 and 1180×720. A real debug window was viewed at 1600×900 on a 100% DPI 1920×1080 display; title-bar Minimize and Close, tray restore, tray Exit and `--minimized` in the tray were driven live with the tray build (see the tray bullet above). Drag-to-move, double-click maximize, maximize/restore, edge resize and high-DPI scaling were not driven in a live window.
  - Single-instance tests (`oxidbit-platform`): named mutex exclusivity and release on drop, stale last-error handling (`SetLastError(0)` before `CreateMutexW`), second launch forwarding and exiting while the primary holds the mutex, and session-local mutex fallback when the global mutex is denied. A live second launch restored the hidden OxidBit window from the tray; foreground focus when another app was active was not measured.
  - README screenshots are fresh renders from the demo harness in `docs/screenshots/` after the UI redesign (new orange/cyan mark, slate palette, command-rail sidebar, full-bleed transfers table, tabbed inspector, status bar) at 1440×900 with demo data. `transfers.png`, `settings.png`, `statistics.png`, `trackers.png`, `peerblocker.png` and `add-modal.png` were viewed during the redesign; `transfers.png` was also rendered at 1180×720 (the table and inspector fit and the sidebar scrolls to the remaining tracker rows). `peers.png` and `torrent-trackers.png` were regenerated from the new UI. A real debug window was also viewed at 1600×900 with a live public torrent; its Trackers tab showed live Working tracker rows (see Live transfers in the GUI below).
  - App icon: `build.rs` embeds `assets/oxidbit.ico` with `winresource`, and `run_gui` passes `oxidbit_gui::window_icon()` to `ViewportBuilder::with_icon`. The new logo mark is visible in the top bar of the real debug window and in the demo renders. `System.Drawing.Icon::ExtractAssociatedIcon` on the downloaded `v0.2.0` portable executable returned the new orange and cyan mark at 32×32. The downloaded `v0.3.0` release executable reports `FileVersion=0.3.0`, `ProductVersion=0.3.0`, `ProductName=OxidBit`, `FileDescription=OxidBit - Rust BitTorrent client for Windows`, `OriginalFilename=oxidbit.exe` and `Copyright=Copyright (c) 2026 Co2Noss`; the `v0.3.0` installer reports `OxidBit Setup`, file version `0.3.0.0`, product version `0.3.0`, company `Co2Noss`. The taskbar icon of the native window was not viewed separately.
  - Release build: the `v0.3.2` release executable and installer were compiled by GitHub Actions from tag `v0.3.2` (commit `d9f17ba`). `oxidbit.exe` is **36,384,768 bytes** (SHA-256 `e13c0ea5507866b3843cc8be8772416bdb746f81a9742d44be98bf2ca7faf08c`) and `OxidBit-Setup-0.3.2.exe` is **15,119,412 bytes** (SHA-256 `72940e2d60341578539513e89137a3e99a73b38bb1d3ab79c326e93425bc3471`); both SHA-256 values match the GitHub release asset digests, and the downloaded files re-hashed to the same values. The downloaded `v0.3.2` portable asset prints `oxidbit 0.3.2` (exit code 0). For `v0.3.1`, the release executable is **36,334,080 bytes** (SHA-256 `9cdbec5290cee517e1dbde53c85e18e2d6f6ce8ea9d8d6bef872b3419eeb80c1`) and `OxidBit-Setup-0.3.1.exe` is **15,113,915 bytes** (SHA-256 `542527b39264902982dc5ad0e5d6863d9686b56a12f8dc77ea0414f32e53443f`); both SHA-256 values match the GitHub release asset digests, and the downloaded files re-hashed to the same values. The downloaded `v0.3.1` portable asset prints `oxidbit 0.3.1` (exit code 0). For `v0.3.0`, the release executable is **35,784,704 bytes** (SHA-256 `c26b6de3ede0ab7cc063d7c3ffca3a1d19f4ac12c7a2d88c9f3c32da321a0cdc`) and `OxidBit-Setup-0.3.0.exe` is **14,982,498 bytes** (SHA-256 `be6436f34652e129dd74a630406ec7a1a535529654bb749c549eb54b615e7c98`); the previous `v0.2.0` release: `oxidbit.exe` **35,798,528 bytes** (SHA-256 `b9b9dbace333540283a699005a1a366a8036a72c3081dd94c6285d7930a1b9c3`) and `OxidBit-Setup-0.2.0.exe` **14,965,259 bytes** (SHA-256 `aa6df5083bb33e7f9a0fab94457eceea5d89117d0103ec6f7c4521dae5f67fd8`). The `v0.1.0` release asset is **34,769,920 bytes** and has only `oxidbit.exe`.
  - Release smoke: the GitHub Actions build runs the release smoke test before packaging. The Windows workflow step starts the GUI-subsystem executable with `Start-Process -Wait` and redirected output to capture the output and exit code; it passed on GitHub Actions for the `v0.3.0` tag run [52152168021](https://github.com/Co2Noss/oxidbit/actions/runs/52152168021), the main push run 52149804647 (gate OPEN, engine running, clean shutdown), the `v0.3.1` tag run [52536937634](https://github.com/Co2Noss/oxidbit/actions/runs/52536937634) and the `v0.3.2` tag run [52550474862](https://github.com/Co2Noss/oxidbit/actions/runs/52550474862). Local smoke runs (`oxidbit --smoke`, fresh isolated config folder) exited 0 with the Direct gate OPEN, engine running on port 51413 and clean shutdown. Version `0.1.0` printed `oxidbit 0.1.0`; the downloaded `v0.2.0` portable asset prints `oxidbit 0.2.0`; the downloaded `v0.3.0` portable asset prints `oxidbit 0.3.0`; the downloaded `v0.3.1` portable asset prints `oxidbit 0.3.1` (exit code 0); the downloaded `v0.3.2` portable asset prints `oxidbit 0.3.2` (exit code 0).
  - Versioning: the root `Cargo.toml` `[workspace.package] version` is the single owner. All eight crates use `version.workspace = true`; `oxidbit --version` prints `oxidbit 0.3.2`. The identity tests derive the expected `-OX...-` prefix and `OxidBit/<version>` name from `CARGO_PKG_VERSION`, so a version bump does not break them. Version `0.3.2` is the release version for tag `v0.3.2`.
  - Known identity limit: DHT still uses `librqbit-dht`'s node ID (its `-rQ...` default on a fresh DHT store, or the ID saved in `dht.json`). The DHT crate is not patched. Tracker announces and peer handshakes use the OxidBit peer ID and name.
  - Installer and workflow checks: the `v0.3.0` GitHub Actions tag run compiles the installer with pinned Inno Setup 6.7.4 and runs the silent per-user install, installed `--version` check and uninstall smoke test before publishing. The installed `--version` check now uses `Start-Process -Wait` with redirected output and checks the text `oxidbit 0.3.0`; the first `v0.3.0` tag run failed at this step because PowerShell `&` does not wait for a GUI-subsystem executable. The workflow was fixed in commit `5a138c3`, verified by the main push run 52149804647, and the tag was moved to that commit. The `v0.3.1` tag run [52536937634](https://github.com/Co2Noss/oxidbit/actions/runs/52536937634) passed the same installer compile with Inno Setup 6.7.4, silent per-user install, installed `oxidbit 0.3.1` version check and uninstall smoke test, and its release job re-checked the installer SHA-256 before publishing. The `v0.3.2` tag run [52550474862](https://github.com/Co2Noss/oxidbit/actions/runs/52550474862) passed the same installer compile with Inno Setup 6.7.4, silent per-user install, installed `oxidbit 0.3.2` version check and uninstall smoke test, and its release job re-checked the installer SHA-256 before publishing. The downloaded `OxidBit-Setup-0.3.2.exe` reports FileVersion `0.3.2.0` and ProductVersion `0.3.2`. The in-app updater's live release fetch, download, silent update and relaunch are not covered by CI and were not run in this session.
  - GitHub Actions release run: [Windows build run 52032318836](https://github.com/Co2Noss/oxidbit/actions/runs/52032318836) passed on the first push to `main` (commit `9e5d317`). The build job passed the tests, release build, smoke test and artifact upload. The release job created [OxidBit v0.1.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.1.0) with only `oxidbit.exe` attached; that run predates the installer and updater. The download URL returned HTTP 200, and the downloaded file prints `oxidbit 0.1.0` (SHA-256 `4da7201dc2bb04237a5ec705b0a786820d8a23e8ec8f866241af873b72fc97e6`). For `v0.2.0`, the tag run [Windows build run 52118764892](https://github.com/Co2Noss/oxidbit/actions/runs/52118764892) passed on commit `2c71427`: tests, release build, release smoke, installer compile and the silent install / installed-version / uninstall smoke test all passed, and the release job created [OxidBit v0.2.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.2.0) with `oxidbit.exe` and `OxidBit-Setup-0.2.0.exe`. The main push build run 52118761815 also passed. The latest-download URLs for both assets returned HTTP 200 after redirects. For `v0.3.0`, the first tag run ([Windows build run 52147922373](https://github.com/Co2Noss/oxidbit/actions/runs/52147922373), commit `13f5a43`) failed in the installer smoke step before publishing, and its Linux/macOS run failed one torrent priority test on file order. After the workflow fix (commit `5a138c3`) and test fix (commit `9fa429c`), the push runs [Windows build run 52149804647](https://github.com/Co2Noss/oxidbit/actions/runs/52149804647) and [Linux and macOS run 52149804641](https://github.com/Co2Noss/oxidbit/actions/runs/52149804641) passed. The tag was moved to `5a138c3`, and [Windows build run 52152168021](https://github.com/Co2Noss/oxidbit/actions/runs/52152168021) passed tests, release build, release smoke, installer compile and the silent install / installed-version / uninstall smoke test; the release job created [OxidBit v0.3.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.0) with `oxidbit.exe` and `OxidBit-Setup-0.3.0.exe`. The tag's [Linux and macOS run 52152168032](https://github.com/Co2Noss/oxidbit/actions/runs/52152168032) passed on Linux x64; its macOS arm64 job was cancelled twice while queued without starting (after 15 minutes each time: once in the first try and once in a rerun), so that tag run is marked failed. The same commit's macOS arm64 job passed in the main run 52149804641. On 2026-12-27 the messages of the five `v0.3.0` commits were rewritten to remove an AI attribution footer; the commit hashes above are the rewritten ones, and the code trees match the commits those CI runs tested. For `v0.3.1`, the tag run [Windows build run 52536937634](https://github.com/Co2Noss/oxidbit/actions/runs/52536937634) on commit `124f462` passed on the first try: tests, release build, release smoke, installer compile and the silent install / installed-version / uninstall smoke test, then the release job created [OxidBit v0.3.1](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.1) with `oxidbit.exe` and `OxidBit-Setup-0.3.1.exe`. The main push Windows run 52536907906 passed. The main push Linux and macOS run 52536908105 passed on Linux x64; its macOS arm64 job was cancelled while queued without starting, then passed on a rerun. For `v0.3.2`, the tag run [Windows build run 52550474862](https://github.com/Co2Noss/oxidbit/actions/runs/52550474862) on commit `d9f17ba` passed on the first try: tests, release build, release smoke, installer compile and the silent install / installed-version / uninstall smoke test, then the release job created [OxidBit v0.3.2](https://github.com/Co2Noss/oxidbit/releases/tag/v0.3.2) with `oxidbit.exe` and `OxidBit-Setup-0.3.2.exe`. The main push Windows run 52550437672 passed, and the earlier push Windows run 52549920574 for commits `22f7883` through `a0d7009` also passed. The main push Linux and macOS run 52550437414 passed on Linux x64; its macOS arm64 job was cancelled twice while queued without starting (after 15 minutes each time: once in the first try and once in a rerun). The earlier main push Linux and macOS run 52549920420 for commits `22f7883` through `a0d7009` also passed on Linux x64; its macOS arm64 job was cancelled while queued without starting after 15 minutes. The GitHub API `releases/latest` endpoint returns `v0.3.2` (not draft, not prerelease), and both release assets carry a `sha256:` digest, so the updater in 0.3.1 accepts `v0.3.2` as a newer release and its exact `OxidBit-Setup-0.3.2.exe` installer asset.
  - Not yet checked against a live qBittorrent, libtorrent or Transmission peer, or a public swarm. A remote client did not yet observe the peer ID or extended handshake name. The implementation follows the standard MSE/PE handshake (DH-768 key exchange, RC4 with 1024-byte drop, SHA-1 key derivation, spec prime) and passes the protocol tests above.
- Earlier baseline (before Direct mode and peer encryption): `cargo test --workspace`: 146 unit tests and 1 doc test pass; 4 live tests are ignored by design. Engine tests create a real local torrent, stop, restart and check port release; magnet tests cover conflicting hashes, malformed non-ASCII `xt` values, hash normalization, real-handle metadata checks and rollback guards; pending-add tests cover row removal, selection and task cancellation. Gate and tracker tests use local fixtures and fake observations. Blocklist tests run offline (one unreachable loopback URL for failures) and cover P2P, CIDR, gzip, merge, enable/disable, local import, custom URL validation and cache retention.
- Gate latency (`cargo run -q -p oxidbit-vpn --example gate_latency`, debug build, after the native IP Helper rewrite): local checks took 6, 3, 3, 3 and 3 ms. Before the rewrite the first check took 4,116 ms (hidden PowerShell helper start) and the next checks 235–265 ms. The gate loop sleeps 250 ms after each local check.
- Engine blocklist test (`oxidbit-torrent`, `engine_starts_with_canonical_blocklist_file`): starts a real `librqbit` engine with a canonical `oxidbit:start-end` / `oxidbit6:start-end` file that blocks `127.0.0.0/8`, opens a loopback TCP connection to the engine port, and observes `blocked_incoming >= 1` with `blocked_outgoing == 0`. This confirms the engine loads the merged file format and refuses a listed peer.
- `oxidbit --smoke --smoke-seconds=25` (before Direct mode was added: default mode was NordVPN app, debug, fresh isolated config folder), NordVPN disconnected:
  - at start the bundled list gives 27 merged ranges; auto refresh downloads both default lists and, by t+10.1 s in the debug build, the page has 348,641 merged ranges and 1,207,222 entries;
  - `blocklists\merged.p2p` is 12,656,169 bytes (348,641 lines); `cache\naunter.p2p` is 14,365,734 bytes (396,868 ranges from 690,514 entries); `cache\robertoschiavone.p2p` is 10,977,965 bytes (302,747 ranges from 516,679 entries); no source errors;
  - gate stays closed, engine stays stopped, the real blockers are shown, tracker refresh fetches 125 trackers, the direct baseline (`73.187.11.109`) is saved, and shutdown saves settings and caches.
- Release smoke (`--smoke --smoke-seconds=12`, fresh isolated config folder, run before the DNS fix while NordLynx was up): the auto refresh completed by t+4 s with the same counts and files, 125 trackers, and shutdown saved settings and caches. That run showed a false DNS blocker (see the DNS fix below).
- Live GUI session for the status bar IP and file handlers (debug and release builds, isolated config folders; the test did not change VPN state):
  - After the first local check confirmed that NordVPN had no usable adapter, the status bar showed `External IP 73.187.11.109 · direct` in yellow at the bottom right (VPN Closed). Before the first local check the adapter state is unknown, so the chip shows `External IP —` (covered by the `external_ip_view_only_shows_verified_ips` unit test).
  - Turning **Show external IP in status bar** off and clicking **Save Changes** set `"show_external_ip": false` (`settings_rev` 3) and removed the chip. Turning it on again set `"show_external_ip": true` (`settings_rev` 4) and the chip returned.
  - Later in the session NordLynx came up and the gate stayed closed with the false “No DNS server” blocker (caused by the DNS lookup bug below). The chip changed to `External IP —` in grey, because a VPN adapter was present and no exit IP was verified.
  - In Settings, turning on **Open magnets and .torrent files with OxidBit** (debug build) wrote `HKCU\Software\Classes\magnet` (`URL Protocol`, command `"...\target\debug\oxidbit.exe" "%1"`), the `.torrent` default `OxidBit.torrent`, `.torrent\OpenWithProgids\OxidBit.torrent` (empty `REG_NONE` value) and the `OxidBit.torrent` command. Both status pills turned green after the model refreshed.
  - `scripts\unregister-magnet.ps1` removed the magnet key, the `.torrent` default value, the OpenWithProgids value and the `OxidBit.torrent` key. `scripts\register-magnet.ps1` then registered the release executable for both; the release app showed both green pills.
  - With the release handlers active, opening a `magnet:` URI and a `.torrent` file with `Start-Process` (Windows shell association) each started a short-lived second `oxidbit.exe` that forwarded the argument to the running release window. Both rows appeared in Transfers with **Waiting for VPN** and both were saved in `pending_inputs`. The second processes exited on their own; the primary window closed with exit code 0 and no leftover process.
  - The Settings handler switch was not clicked off in the live window; the unregister script and the ON path through the UI were exercised.
- Live GUI session (debug build, isolated config folder pre-filled by the smoke refresh), NordVPN disconnected:
  - the top bar shows the **PeerBlocker** tab at 1600×900;
  - the PeerBlocker page showed 348,641 active ranges, 1,207,222 entries, 3 / 5 sources enabled, merged size 12.1 MB, source rows with live URLs and counts, “Enabled · starts with engine”, and “engine not running” for blocked peers (gate closed, truthful);
  - testing `10.1.2.3` showed **BLOCKED** and matched in “OxidBit Reserved & Bogon (generated)” and “BT_BlockLists community merge”;
  - disabling the I-Blocklist source saved `enabled: false`, dropped the page to 2 / 5 sources and 396,879 merged intervals, and rewrote `merged.p2p`; re-enabling it restored 3 / 5, 348,641 intervals and rewrote `merged.p2p` back to 12,656,169 bytes;
  - the master switch changed to Off (page showed “Off”, ranges greyed, “No blocklist is loaded into the engine”, `peerblock_enabled: false` in `settings.json`) and back to On (`peerblock_enabled: true`, `settings_rev: 3`);
  - **Refresh Now** showed “Refreshing…”, rewrote both cache files, rebuilt the merged file, cleared errors and updated `last_refresh_unix` in `sources.json`;
  - closing with the title-bar X ran the shutdown handshake and the process exited with code 0.
- **DNS check fix and live gate-open session** (release build, VPN connected to NordLynx, Ashburn US, isolated config folder; OxidBit did not change VPN state):
  - Cause: `Get-DnsClientServerAddress` objects have an `InterfaceIndex` property, not the `ifIndex` alias. The snapshot script keyed every adapter's DNS under index 0, so the last adapter (with no DNS) overwrote the map and every adapter came back with `dns: []`. The fix first read `InterfaceIndex` in the PowerShell snapshot script (the original `snapshot_script_reads_dns_by_interface_index` test guarded that script). The PowerShell snapshot was later replaced by native IP Helper reads, which return each adapter's DNS list with the adapter itself; `native_snapshot_is_internally_consistent` now guards the live snapshot.
  - Before the fix: `oxidbit --check-vpn` exited 1 with “No DNS server is set on VPN adapter 'NordLynx'”. PowerShell showed NordLynx DNS `100.127.215.139` and Ethernet DNS `1.0.0.1, 1.1.1.1` at the same time.
  - After the fix: `oxidbit --check-vpn` exited 0 with `open: true`, DNS `100.127.215.139`, exit IP `186.247.171.254` agreed by 6 independent sources, AS147049 PacketHub S.A. recognized by 3 of 3 ownership sources, and the baseline check as Warn (“No direct-connection baseline saved yet”).
  - Headless debug smoke with the VPN connected: the gate became OPEN at about t+6 s, the engine started on port 51413, and the notices said “VPN gate open. Starting the torrent engine on the verified VPN path.” and “VPN verified. Torrent engine started on port 51413.” (`--smoke` exits 2 when the gate is open by design; shutdown was complete.)
  - Live release window: VPN Gate showed **OPEN**, 5 passed and 0 failed, DNS pass with `100.127.215.139`, exit IP `186.247.171.254` (United States), network `AS147049 PacketHub S.A.`, engine **Listening** on port 51413, **VPN Verified**, **Leak guard: armed**, and the bottom-right chip showed `External IP 186.247.171.254` in blue. The window closed with exit code 0 and no leftover process.
- **Add dialog growth fix** (`crates/oxidbit-gui/src/app.rs`, tests and release rebuild):
  - Cause: the Add dialog header and the button row used `ui.with_layout(Layout::right_to_left(Align::Center), ...)` inside the self-sizing `egui::Modal`. That layout takes all available height, so the dialog grew every frame while it was open (about 3 px per frame in the debug log) and quickly filled the window and clipped. Clicking the text box made the growth easy to trigger.
  - Fix: the Add dialog header, the Add dialog button row and the Remove dialog button row now use fixed-height rows. The magnet input sits in a vertical scroll area capped at 132 px, so long magnets wrap and scroll inside the input instead of growing the dialog.
  - Regression tests: `add_modal_stays_inside_small_window_with_long_magnet` clicks the text box, runs 120 frames with a 40-tracker magnet in a 1180×720 window, and checks the dialog stays inside the window and keeps its settled height; `remove_modal_stays_inside_small_window` runs the same size and height check for the Remove dialog.
  - Live release window (isolated config, NordLynx connected): opened Add Magnet / Torrent, clicked the text box, waited 3 s, then typed a 237-character magnet (wrapped to four lines) and a further 546 characters (12 trackers total). The dialog stayed centred and inside the window. The process closed with exit code 0. Demo screenshots `add-modal.png` and `remove-modal.png` were regenerated after the fix; the older images included the extra per-frame height. That session also ended with an unrelated real torrent (Yellowjackets S04E06 zip, info hash `1ad50e043ecd5418a162fc0ac1aab853d28dbe3c`) in the isolated config folder while the fake-hash magnet was in the field. The cause was not reproduced; no files were downloaded and the isolated folder was deleted.
- **Magnet metadata hash check** (`crates/oxidbit-torrent/src/magnet.rs`, `crates/oxidbit-app/src/parse.rs`):
  - librqbit 9.1 checks the SHA-1 of received metadata against the requested hash in `peer_info_reader` (`info checksum invalid`). OxidBit did not re-check the added handle, and its label parser took the first `xt=urn:btih:` substring anywhere while librqbit uses the last parsed `xt` value. A magnet with two different `xt` values could show one hash and request another.
  - Fix: `prepare_magnet_link` normalizes a magnet to one canonical lowercase v1 `xt`, rejects conflicting `xt=urn:btih:` values, and feeds the same hash to the pending label and the engine. `TorrentManager::add` checks the returned handle and recomputes the info hash from the resolved metadata; on a mismatch it removes the torrent and returns an error. It only deletes a torrent that this add created, never an `AlreadyManaged` handle.
  - Tests: `magnet_preparation_and_hash_verification` covers conflict rejection, case normalization, fake `xt=` substrings, malformed non-ASCII `xt` values and a metadata hash mismatch; `magnet_verification_uses_real_handle_and_guards_rollback` uses a real engine handle and checks that a mismatch removes a new torrent but keeps an already-managed one; `rejects_conflicting_magnet_hashes_and_fake_xt_matches` covers the app parser; `add_rejects_bad_inputs_while_running` confirms the engine rejects a conflicting magnet and adds nothing.
  - Release smoke (new build, fresh isolated config on port 51417, NordLynx connected): `magnet:?xt=ééééé` returned “Magnet link has an unsupported xt value.” without a crash; a magnet with two different `xt=urn:btih:` values was rejected with “Magnet link has conflicting info hashes…”; both left `pending=0` and `torrents=0`. A single-xt fake-hash magnet stayed at “Resolving magnet metadata…”, `torrents=0`. Earlier release smoke let that single-xt fake hash run to the 180 s add timeout without adding a torrent.
- **Pending add removal** (`crates/oxidbit-gui/src/transfers.rs`, `crates/oxidbit-gui/src/app.rs`, `crates/oxidbit-app/src/backend.rs`):
  - Pending rows (magnets, URLs and files that wait or resolve) can now be removed. Each pending row has an × button with the tooltip “Remove from queue” and a right-click menu item. Clicking the row selects it; the toolbar **Remove** button then cancels it. Removal is immediate because no files exist yet.
  - The backend removes the saved pending input, aborts the resolving task, and starts the next queued item. `TorrentManager::add` now reports whether the torrent was new (`Added`) or already existed (`AlreadyManaged`), and a guard deletes a new torrent if the add task is aborted. A cancelled add only removes a torrent that the same add created. A duplicate add never deletes the existing torrent.
  - If the add finished just before the Remove click reached the backend, a short-lived recent-add record cancels that torrent. If the engine was stopped or replaced at that moment, the info hash is queued and the restored torrent is removed after the next engine start.
  - Tests: `pending_row_remove_button_emits_remove_pending` renders the Transfers view in a 1000×700 test window and clicks the × button; `remove_selected_handles_pending_and_torrent_rows` checks the toolbar target for pending and torrent rows; `sync_selection_keeps_pending_target_until_it_is_removed` checks selection fallback; `take_pending_entry_aborts_resolving_task` checks that the entry is removed, the resolving task is cancelled and the abort handle is cleared; `cancelled_pending_add_races_only_roll_back_its_own_torrent` uses a real temporary engine and checks that a cancelled duplicate keeps the existing torrent, a cancelled new add is rolled back, a stale cancel removes the just-added torrent, and a cancel while the engine is stopped removes the restored torrent after restart; `local_engine_add_pause_limits_persist_remove` also checks the duplicate outcome (`was_added = false`) and the dropped add-guard rollback. These checks use the egui test renderer and unit tests, not a live window.
- `oxidbit --check-vpn` returns exit code 1 and a closed report while the VPN is off; with NordVPN connected it returns exit code 0 and the open report described above.
- Previous release build (before peer encryption): `target\release\oxidbit.exe`, 30,870,528 bytes (about 29.4 MiB). The published `v0.1.0` asset is **34,769,920 bytes** and has only `oxidbit.exe`. The `v0.2.0` release adds `OxidBit-Setup-0.2.0.exe`; its asset sizes and checks are listed in the release run above.

Not verified live on the build machine:

- **Windows installer and GitHub updater**: GitHub Actions compiles `installer/oxidbit.iss` and smoke-tests a silent per-user install, the installed version and uninstall for `v0.3.2`, `v0.3.1`, `v0.3.0` and `v0.2.0`. The in-app updater's live GitHub release fetch, download, silent update and relaunch were not tested live. Unit tests cover release parsing, version comparison, asset selection, the update state machine and the relaunch helper command. The older `v0.1.0` release has no installer or updater, so `v0.1.0` users install a newer release by hand once. No code signing is configured, so SmartScreen may warn.
- **Custom borderless window**: a real borderless debug window was viewed at 1600×900 on a 100% DPI 1920×1080 display; title-bar Minimize and Close to tray, tray restore, tray Exit and `--minimized` in the tray were driven live with the tray build (see the tray bullet above). Win+Down minimize and Alt+F4 close-to-tray were driven live (see the tray bullet above); with **Minimize to tray** off the title-bar Minimize button and Win+Down were driven live to a taskbar minimize, and with **Close to tray** off the title-bar Close button and Alt+F4 were driven live to a clean exit (see the tray settings bullet above); minimize from the taskbar button, the taskbar Close command, maximize/restore, drag-to-move, double-click maximize, edge/corner resize handles, high-DPI scaling, Windows snap layouts and window shadow behavior were tested with egui tests, the window-state unit tests and the demo harness only, not driven in a live window.
- **Single-instance foreground restore**: mutex exclusivity, second-launch forwarding and the session-local fallback are covered by unit tests. A live second launch restored and focused the hidden OxidBit window from the tray; a second launch while another app holds the foreground was not measured separately.
- **Peer encryption with other clients**: no live qBittorrent, libtorrent, Transmission or public-swarm transfer was run (no compatible client was installed on the build machine). MSE/PE is covered by the 20 protocol tests and the three two-engine tests: Forced to Forced, On leecher falling back to an Off seeder, and On seeder accepting an Off leecher. Incoming Forced rejection was tested at the acceptor boundary with a plaintext handshake.
- **Peer encryption in the live GUI**: the Settings Off / On / Forced buttons compile and are covered by settings model tests, but were not clicked through in a live window.
- **Live torrent transfer through NordVPN**: the verified gate-open path is now observed live (engine start, listening port and the blue verified exit IP chip). A real torrent download or upload through the NordVPN path was not run in this session. The engine restart on a blocklist change while the gate is open and the live **Blocked peers** counters with real peers were not observed. These paths are covered by unit tests, the engine blocklist test and logic review only.
- **Outgoing blocklist refusal**: the engine test observes an inbound listed peer refused and counted. Outgoing refusal uses the same `librqbit` blocklist check in the connect path but was not observed end to end.
- **PeerBlocker add-URL and import-file flows in the live GUI**: the add form, file picker and import task were not clicked through in the live window. Source validation, local import, persistence and merge are covered by `oxidbit-blocklist` unit tests. The optional `colindean` and `f1lby-unassigned` lists were not downloaded live (off by default).
- **Built-in WireGuard tunnel**: no NordVPN `.conf` was available and the session was not elevated. The BoringTun/Wintun code compiles and its non-admin error path returns cleanly. Real Wintun adapter creation, routes, DNS, handshake and cleanup were not run on this machine. The live tunnel tests in `oxidbit-wireguard` are marked ignored; run them as Administrator with a real config to verify.
- **Windows default-app picker and handler switch-off in Settings**: the handlers were verified in `HKCU` and by launching a magnet URI and a `.torrent` file from the shell. The Windows "Open with" menu, the default-app picker and `UserChoice` entries were not inspected. The Settings handler switch-off path was not clicked live; the unregister script was run instead.
- **Live transfers in the GUI**: no complete torrent download was run through the real UI in these sessions. A real debug window at 1600×900 in Direct mode loaded the Ubuntu 24.04.5.1 desktop torrent from the command line; the Trackers tab showed both public trackers as Working with live seeds, peers and supplied counts (755 seeds, 31 peers, 1 supplied). No peer connection or data transfer followed in that session. The README images in `docs/screenshots/` (`transfers.png`, `peers.png`, `vpn-gate.png`, `peerblocker.png`, `settings.png`, `trackers.png`, `torrent-trackers.png`, `statistics.png`, `add-modal.png`) were rendered from demo data in `crates/oxidbit-gui/examples/demo.rs` at 1440×900. `torrent-trackers.png` is new for this update; it was rendered with `OXIDBIT_DEMO_VIEW=transfers OXIDBIT_DEMO_TAB=trackers` and also rendered at 1180×720 (the fifth/error tracker row scrolls below the fold, no horizontal clipping). `peers.png` and `statistics.png` are from the previous update; the Statistics page was also rendered at 1180×720 without clipping. Earlier demo renders remain in `crates/oxidbit-gui/screenshots/`. All of them show demo data, not live transfers. The real Statistics page and live peer bitfield percentages were not viewed in a live GUI session. The live GUI sessions covered the closed-gate state, pending queue, VPN Gate page (closed and open), PeerBlocker page actions, status bar IP states, Add dialog layout, file-handler registration, shell association launch, single-instance forwarding, live public tracker rows and clean close only.

## 📝 Notes and Limits

- The gate checks DNS on the selected VPN adapter. DNS servers set only on Ethernet or Wi-Fi do not count. NordVPN normally sets DNS on NordLynx (for example `100.127.215.139`).
- The top bar and sidebar label the throughput readout `Disk:` (as in the mockup). Its value comes from `session.disk_mb_s`, which the backend fills from Windows process I/O counters. Those counters include network I/O, so the value is I/O throughput and can be higher than pure disk throughput.
- The top bar also shows **Tokio** and a worker count. Tokio is the background task runner (async runtime) for network, VPN checks and torrent work. The count is its worker thread pool: 2 to 16 threads, based on the CPU count. It is only a status readout.
- **Window frame**: OxidBit uses a borderless window with custom minimize, maximize/restore and close buttons. Drag the empty top bar to move the window; double-click it to maximize or restore. Thin edge and corner handles resize the window. Native Windows snap layouts and shadow behavior on undecorated windows were not verified live.
- **Single instance**: only one GUI copy runs at a time. OxidBit takes the Windows named mutex `Global\OxidBit.SingleInstance`; if Windows denies access to the global name, it falls back to `Local\OxidBit.SingleInstance` for the current session. A second launch forwards magnet and `.torrent` inputs to the primary window, asks it to restore and come to the front, then exits. If exclusivity cannot be established, the GUI prints an error and exits with code 1 instead of opening a second window. `--help`, `--version`, `--check-vpn` and `--smoke` do not take the GUI mutex.
- **Updates**: the updater reads the latest non-draft, non-prerelease GitHub Release and needs the exact `OxidBit-Setup-<normalized-version>.exe` asset with a valid `sha256:` digest; it does not fall back to an older installer, and it refuses a release with a missing or malformed digest. It checks about 8 seconds after startup and every 6 hours; `OXIDBIT_DISABLE_UPDATE_CHECK` disables automatic checks, and `--smoke` skips them. Unauthenticated GitHub API rate limits or network failures show an update error; the app keeps working. Downloaded installers stay in `%APPDATA%\OxidBit\updates\`; old installers are cleaned up on the next download, and the helper removes the installer after a successful install. The helper writes `update.log` in that folder. On failure it logs the error and tries to start the previous executable again. The updater never installs without a click. On Linux and macOS in-app update checks and installs are disabled with an explicit notice; the release-page link still opens. The older `v0.1.0` release has no installer asset, so `v0.1.0` users install `v0.2.0` or newer by hand once; later releases can update in the app.
- For local VPN checks on Windows, OxidBit reads the network state in-process with the IP Helper API (`GetAdaptersAddresses`, `GetIpForwardTable2`, `GetIpInterfaceEntry`). There is no PowerShell helper process and no console window. Elevation uses the process token (`TokenElevation`). PowerShell is still used, hidden, only for built-in WireGuard network setup/teardown (adapter IP, routes, DNS), stale OxidBit adapter cleanup in Built-in mode, and the updater relaunch helper. If inspection fails, the gate fails closed.
- **File priorities**: levels are stored per torrent info hash in `file-priorities.json` in the config folder (`%APPDATA%\OxidBit\file-priorities.json` on Windows). **Do Not Download** removes the file from the engine's download selection. Higher levels are queued first (Highest, Very High, High, Normal, Low, Very Low). Pieces already in flight finish normally. Removing a torrent removes its saved levels. The setting changes new piece requests, so a running download follows the new order at its next piece pick.
- **Console and CLI output**: the Windows release build opens no console window. With a CLI flag it attaches to the parent terminal when one exists; without a terminal the flag still runs and returns its exit code (for example with `Start-Process -Wait`).
- **Platform limits**: Linux and macOS builds support **Direct connection** mode only in this version; VPN modes fail closed with a network-inspection message, built-in WireGuard returns an explicit unsupported error, and in-app update actions show a Windows-only notice. Android is not supported yet. On Linux, handler registration writes a per-user `oxidbit.desktop` marked `X-OxidBit-Owned=true` and calls `xdg-mime`; unregistering removes only that owned file.
- The bundled blocklist is embedded at compile time. The remote lists are third-party data fetched from GitHub; OxidBit does not control their content.
- Magnet metadata resolution uses the torrent engine, so it only starts after the gate is open. OxidBit rejects a magnet with conflicting v1 hashes, then checks resolved metadata against the requested hash and removes the torrent if it differs.
- BitTorrent v2-only magnets are rejected with a clear message.
- The engine uses TCP peer connections. uTP is disabled by `librqbit` configuration used here.
- **Peer encryption (MSE/PE)** hides the BitTorrent handshake and peer stream. It is obfuscation, not strong transport security: the estimated strength is about 60–80 bits, and other peers can always decrypt the data they receive. It does not hide your IP address. Use a VPN mode or your own VPN for IP privacy.
  - **Off** sends plaintext peer traffic. **On** tries MSE/PE first and falls back to plain when a peer does not support it. **Forced** keeps only encrypted peer connections. The mode applies to TCP peer connections, including incoming and outgoing connections.
  - Tracker announces, DHT, web seeds and blocklist or tracker-list downloads do not use MSE/PE. In a VPN mode the VPN tunnel encrypts all traffic between your PC and the VPN server. In Direct connection mode, traffic is not tunnelled.
- OxidBit sends no telemetry. Network traffic goes to: GitHub (tracker lists, blocklist mirrors, update checks and installer downloads), public-IP and IP-info services (gate checks in VPN modes, the direct baseline when a VPN mode is closed, and the direct public-IP lookup for the VPN tab, own row and status bar in Direct mode), NordVPN (WireGuard endpoint in Built-in mode), and torrent peers and trackers only after the gate opens. Blocklist downloads happen while the gate is closed too, because they carry no torrent traffic. Update checks and downloads also contact GitHub API and release asset hosts; they do not carry torrent data.
- **Client identity**: OxidBit sends peer ID `-OX0302-` (version 0.3.2, plus 12 random bytes for each engine start), extended handshake name `OxidBit/0.3.2` and HTTP User-Agent `OxidBit/0.3.2`. Tracker or peer UIs with a fixed client-code list may show `OX`, `OX0302` or an unknown client. DHT is separate: its node ID still comes from `librqbit-dht` (the `-rQ...` default for a fresh DHT store, or the saved `dht.json` ID), and DHT messages do not carry the extended handshake name. The peer ID version digits and the name string follow the workspace version (`0.3.2`).
- **Peer countries** come from the bundled DB-IP IP to Country Lite database (December 2026), licensed under CC BY 4.0. The lookup runs locally; peer IPs are not sent to DB-IP or any other service. Lite data is smaller and less accurate than DB-IP's paid database, and VPNs, relays or mobile networks can make an IP show a country that differs from the user's location. Private, reserved and unlisted addresses show `—`. The dataset lives in `crates/oxidbit-torrent/assets/`; see its `README.md` for the source URL, SHA-256 and license. Replace that file and the `include_bytes!` path in `geoip.rs` to update it each month.
- **Country flags** are 40-pixel-wide PNGs from Flagpedia.net's FlagCDN set (public domain), embedded from `crates/oxidbit-gui/assets/flags/`. They do not need attribution, but the app credits Flagpedia.net in this README and in the asset folder. The own row shows `127.0.0.1:<listen port>` when no verified public IP is available (for example before the Direct-mode probe returns); its country cell is then `—`.
- **Peer `% DONE`** comes from the pieces a peer advertises in its bitfield and have messages, counted over the torrent's real piece count. It shows `—` until the peer sends a bitfield or have message. A seed shows `100%`; a partial peer shows one decimal. The own row shows the local torrent's progress. Role `Seed` / `Peer` comes from the same peer seed state. `% DONE` is the peer's share of this torrent, not its speed or trust level.
- **Statistics** is calculated from the current app snapshot plus one small saved file, `torrent-stats.json` in the config folder, which holds each torrent's cumulative uploaded bytes (see **Saved upload totals across restarts** above). All-time downloaded and uploaded totals include saved totals from earlier sessions plus the running session. Recent peak speeds come from the rolling speed history buffer. Library totals, state counts and top torrents come from the current torrent list (uploaded bytes and ratio come from `torrent-stats.json` when a torrent is not live), so they change as torrents are added or removed.
- **Demo harness views**: `OXIDBIT_DEMO_VIEW` accepts `transfers`, `vpn`, `peerblock`, `trackers`, `statistics`, `settings` and `add`; the Statistics aliases `stats` and `stats_overview` also open the Statistics view. `OXIDBIT_DEMO_TAB=trackers` opens the per-torrent Trackers detail tab (used for `docs/screenshots/torrent-trackers.png` with `OXIDBIT_DEMO_VIEW=transfers`). The demo Ubuntu torrent has five sample tracker rows: three Working, one Error (`HTTP 503 Service Unavailable`) and one Checking…; other active torrents get Working rows with an Error row on even IDs, and Paused/Completed torrents get Waiting rows. `--screenshot-all` writes `statistics.png` with the other demo screens.

## 📄 License

OxidBit is released under the [MIT License](LICENSE). Copyright (c) 2026 Co2Noss.

Third-party components keep their own licenses:

- **librqbit 9.1.0** (vendored in `vendor/librqbit`, with MSE/PE changes): Apache-2.0. See `vendor/librqbit/LICENSE` and `vendor/librqbit/OXIDBIT.md` for the OxidBit changes and upstream PR credit.
- **librqbit-tracker-comms 9.1.0** (vendored in `vendor/librqbit-tracker-comms`, with tracker status and reannounce changes): Apache-2.0. See `vendor/librqbit-tracker-comms/LICENSE` and `vendor/librqbit-tracker-comms/OXIDBIT.md` for the OxidBit changes.
- **DB-IP IP to Country Lite** (December 2026): CC BY 4.0. Attribution: [IP Geolocation by DB-IP](https://db-ip.com). See `crates/oxidbit-torrent/assets/README.md` for the source URL, SHA-256 and license.
- **Wintun 0.14.1** (`wintun.dll`, embedded from `crates/oxidbit-wireguard/assets/`): WireGuard LLC, Prebuilt Binaries License. The DLL matches the upstream 0.14.1 AMD64 file byte for byte. See `crates/oxidbit-wireguard/assets/wintun-LICENSE.txt` and `crates/oxidbit-wireguard/assets/README.md` for the license text, source URL and SHA-256 values, and [wintun.net](https://www.wintun.net/) for the project page.
- **Country flag images** (`crates/oxidbit-gui/assets/flags/`): Flagpedia.net / FlagCDN, public domain. See `crates/oxidbit-gui/assets/flags/README.md` for the source URL, archive SHA-256 and license note.
- **Rust dependencies**: listed in `Cargo.lock`; each crate keeps its own license. Run `cargo metadata` or `cargo deny` if you need a full dependency license report.

