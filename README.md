<div align="center">

<img src="assets/oxidbit-logo.svg" width="420" alt="OxidBit logo">

<h2>A fast Rust BitTorrent client for Windows, with a VPN gate and peer privacy tools.</h2>

[![GitHub release](https://img.shields.io/github/v/release/Co2Noss/oxidbit?color=blue&label=release)](https://github.com/Co2Noss/oxidbit/releases/latest)
[![GitHub license](https://img.shields.io/github/license/Co2Noss/oxidbit?color=green)](LICENSE)
[![GitHub issues](https://img.shields.io/github/issues/Co2Noss/oxidbit?color=red)](https://github.com/Co2Noss/oxidbit/issues)
[![GitHub stars](https://img.shields.io/github/stars/Co2Noss/oxidbit?color=yellow)](https://github.com/Co2Noss/oxidbit/stargazers)
[![GitHub forks](https://img.shields.io/github/forks/Co2Noss/oxidbit?color=orange)](https://github.com/Co2Noss/oxidbit/network/members)
[![Windows x64](https://img.shields.io/badge/platform-Windows%20x64-0078D4)](#-requirements)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-orange?logo=rust)](#-build-and-run)

A native Rust BitTorrent client built on `librqbit`. It runs on a direct connection or behind a VPN gate, encrypts peer traffic, shows peer countries, blocks listed peers, and keeps a dark Windows desktop UI.

<img src="docs/screenshots/transfers.png" width="760" alt="OxidBit Transfers page">

</div>

## 🗺️ Map

- [<code>🧲 Why the Name OxidBit?</code>](#-why-the-name-oxidbit)
- [<code>🛠️ What OxidBit Does</code>](#-what-oxidbit-does)
- [<code>📥 Download</code>](#-download)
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

The orange and teal mark nods to hot metal and cool network lights. OxidBit is one native `.exe` with no installer, no web view and no telemetry.

## 🛠️ What OxidBit Does

| Area | What it does |
| --- | --- |
| **Engine** | Real BitTorrent engine built on `librqbit`: DHT, local peer discovery, fast resume, session persistence, download and upload limits, TCP peers, IPv4-only mode. |
| **Connection modes** | **Direct connection** (default, no VPN), **NordVPN app** (verifies NordLynx / OpenVPN DCO / TAP), or **Built-in WireGuard** (a native Rust tunnel using an official NordVPN `.conf`). |
| **VPN gate** | In a VPN mode, checks the adapter, default route, DNS, exit IP sources and NordVPN network before any torrent traffic starts. If the path breaks, the engine stops and a fresh one replaces it. |
| **Client identity** | Tells trackers and peers it is OxidBit: peer ID `-OX0100-`, extended handshake name `OxidBit/0.1.0`, and HTTP User-Agent `OxidBit/0.1.0`. |
| **Peer encryption** | MSE/PE protocol encryption with qBittorrent-style **Off / On / Forced** modes. **On** is the default. |
| **Peer countries** | Every connected peer and seed in the Peers tab shows a two-letter country badge and country name from the bundled DB-IP IP to Country Lite data. Lookup is local and offline. |
| **PeerBlocker** | Merges PeerBlock P2P lists and refuses listed peers in both directions. Includes a generated reserved/bogon list and GitHub mirrors. |
| **Trackers** | Merges tracker lists from GitHub sources, refreshes them on a timer, and lets you add or remove sources. |
| **Interface** | Dark `egui`/`eframe` UI: transfers table, speed graph, piece map, peer list, trackers, files, VPN Gate page, PeerBlocker page, Trackers page and Settings. |
| **Windows integration** | Per-user magnet and `.torrent` handlers (`HKCU`), single-instance handoff, external IP chip, and optional start minimized. |

## 📥 Download

$${\color{orange}Download \space \color{gray}oxidbit.exe}$$

```powershell
Invoke-WebRequest https://github.com/Co2Noss/oxidbit/releases/latest/download/oxidbit.exe -OutFile oxidbit.exe -UseBasicParsing # saves oxidbit.exe to the current folder
```

Or grab the latest `oxidbit.exe` from the [Releases page](https://github.com/Co2Noss/oxidbit/releases/latest). It is one portable file, so there is nothing to install. Every release is built from source by the workflow in `.github/workflows/windows-build.yml`. The executable is not code signed, so Windows SmartScreen may ask for confirmation the first time you run it.

## 🖼️ Screenshots

These screenshots come from the built-in demo harness (`crates/oxidbit-gui/examples/demo.rs`) at 1440×900. The torrents, peers and speeds are sample data, not a live transfer. Click a screenshot or its caption to enlarge it in place.

<details>
<summary><picture><img src="docs/screenshots/transfers.png" alt="OxidBit Transfers page" width="440"></picture><br>Transfers — click to enlarge</summary>

<picture><img src="docs/screenshots/transfers.png" alt="OxidBit Transfers page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/peers.png" alt="OxidBit Peers tab with peer countries" width="440"></picture><br>Peers — country lookup and peer details — click to enlarge</summary>

<picture><img src="docs/screenshots/peers.png" alt="OxidBit Peers tab with peer countries" width="100%"></picture>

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
<summary><picture><img src="docs/screenshots/settings.png" alt="OxidBit Settings page" width="440"></picture><br>Settings — downloads, peer encryption, trackers and Windows integration — click to enlarge</summary>

<picture><img src="docs/screenshots/settings.png" alt="OxidBit Settings page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/trackers.png" alt="OxidBit Trackers page" width="440"></picture><br>Trackers — GitHub sources and refresh controls — click to enlarge</summary>

<picture><img src="docs/screenshots/trackers.png" alt="OxidBit Trackers page" width="100%"></picture>

</details>

<details>
<summary><picture><img src="docs/screenshots/add-modal.png" alt="OxidBit Add Magnet or Torrent dialog" width="440"></picture><br>Add Magnet / Torrent dialog — click to enlarge</summary>

<picture><img src="docs/screenshots/add-modal.png" alt="OxidBit Add Magnet or Torrent dialog" width="100%"></picture>

</details>

## 🧰 Features

> OxidBit does not take your VPN connection from NordVPN. In a VPN mode, you connect with the NordVPN app (or with the built-in WireGuard mode), and OxidBit verifies the path. If verification fails, the torrent engine stops and is replaced. It stays off until verification passes again. In **Direct connection** mode, no VPN is required, and the VPN checks and leak guard do not apply.

- **Real BitTorrent engine** built on `librqbit`: DHT, local peer discovery, fast resume, session persistence, download and upload limits, IPv4-only mode for VPN safety.
- **OxidBit identity on the network**: peer ID `-OX0100-`, extended handshake name `OxidBit/0.1.0` and HTTP User-Agent `OxidBit/0.1.0`. See [Client identity on the network](#client-identity-on-the-network).
- **Peer encryption (MSE/PE)** with **Off**, **On** (default) and **Forced** modes. See [Peer encryption (MSE/PE)](#peer-encryption-msepe).
- **Peer countries** in the **Peers** tab, with local offline lookup from bundled DB-IP data. See [Peer countries](#peer-countries).
- **Optional VPN gate that fails closed** (NordVPN app and Built-in WireGuard modes):
  1. A NordVPN adapter (NordLynx, OpenVPN DCO, TAP) or the OxidBit WireGuard adapter is up with an IPv4 address.
  2. The winning IPv4 default route uses that adapter.
  3. DNS is set on the VPN adapter.
  4. Independent public-IP sources agree on one exit IP.
  5. The exit IP belongs to a NordVPN network (ASN and organisation, not just a country).
  6. The exit IP differs from your direct-connection IP.
  - In **Direct connection** mode the gate opens at once and none of these checks run.
- **Fast local loop and full loop** (VPN modes only): local checks reuse a hidden PowerShell helper and take about 235–265 ms each after a one-time ~4 s helper start (debug-build measurement). The loop sleeps 250 ms between checks, so the local cycle is about 0.5 s. A full check runs after every local change, every 12 seconds and on demand. If the local path breaks, the gate closes in under a second.
- **Engine replacement on gate close**: the old engine is stopped and a new, fresh engine is created. In-flight additions from the old engine are rejected and put back in the queue. There are no sockets or tasks that can survive.
- **Pending queue**: magnets, URLs and files added while the gate is closed wait in a saved queue. Up to two resolves run at a time after the gate opens.
- **Three connection modes** (VPN Gate → Connection mode):
  - **Direct connection** (default for new installs): no VPN. Torrents use your normal internet connection. Your IP address is not hidden.
  - **NordVPN app**: use NordLynx, OpenVPN DCO or TAP from the official NordVPN Windows app.
  - **Built-in WireGuard**: import an official NordVPN WireGuard `.conf` file. OxidBit runs a real userspace WireGuard tunnel with BoringTun and Wintun.
  - Saved settings from older versions keep their saved VPN mode. Select **Direct connection** on the VPN Gate page to switch.
- **GitHub tracker lists**: seven verified raw GitHub lists (ngosang and XIU2). The best lists are enabled by default. Refresh runs on a timer (6 hours by default) and on demand. Extra lists accept GitHub blob, raw and gist URLs. Cached lists are kept when the network fails.
- **PeerBlocker with PeerBlock P2P lists**: one master switch blocks listed IP ranges for incoming and outgoing peer connections inside the torrent engine. Three sources are on by default: a generated reserved/bogon list bundled in the binary plus two daily community mirrors. Two more lists are optional and off by default. Lists refresh every 24 hours and on demand, accept PeerBlock P2P, CIDR and single-IP formats (plain or gzip), can be added by URL or imported from a local file, and can be tested against any IP in the UI. When the merged list changes, the engine restarts through the VPN gate.
- **Magnet, `.torrent` URL and local `.torrent` support**, including drag and drop. **Per-user (`HKCU`) file handlers:** one switch in **Settings → Windows integration** registers OxidBit for `magnet:` links and `.torrent` files, and adds OxidBit to the `.torrent` "Open with" list (`OxidBit.torrent` under `.torrent\OpenWithProgids`). The card shows a separate status pill for magnet links and for `.torrent` files. Registration is never automatic; it only happens when you turn it on in Settings or run `scripts\register-magnet.ps1` (registers both by default; `-SkipTorrent` registers magnet links only).
- **External IP in the status bar** (on by default): shows the verified VPN exit IP when the gate is open in a VPN mode, or the direct-connection IP when a VPN mode is closed and no VPN adapter is usable. In Direct connection mode the chip shows `External IP —`. See [Status bar external IP](#-status-bar-external-ip).
- **Single instance**: a second launch forwards magnet links and existing `.torrent` paths to the running window.
- **Polished dark UI** that follows the mockup: transfers table, speed graph, pieces, peers, trackers, files, VPN gate page, PeerBlocker page, trackers page, settings, sidebar counts and engine metrics.

### Client identity on the network

OxidBit names itself on tracker announces and peer connections. It does not use the upstream `librqbit` peer identity.

| Where | Value |
| --- | --- |
| Peer ID in tracker announces and peer handshakes | `-OX0100-` plus 12 random bytes, generated when the engine starts. `OX` is the OxidBit client code; `0100` is version 0.1.0. |
| Extended BitTorrent handshake (BEP 10) `v` field | `OxidBit/0.1.0` |
| HTTP User-Agent (tracker announces, `.torrent` URLs, web seeds) | `OxidBit/0.1.0` |
| DHT node ID | Not changed: `librqbit-dht` uses its `-rQ...` default for a fresh DHT store, or the node ID saved in `dht.json`. |

What other people see:

- Tracker operators see the `-OX0100-` peer ID in announces, and `OxidBit/0.1.0` in the HTTP User-Agent for HTTP trackers. UDP tracker announces carry the peer ID but no client name.
- Peers that support the extended handshake read `OxidBit/0.1.0` from the `v` field. The client column in their UI can then show OxidBit instead of an unknown client.
- `OX` is OxidBit's own two-letter client code. Clients with an old, fixed client-code list may show `OX 0.1.0`, `OX0100`, or an unknown client. The peer ID still carries OxidBit's code and version.
- DHT is not changed yet. DHT messages carry no extended handshake, and the DHT node ID keeps the upstream `librqbit-dht` identity (`-rQ...` for a new DHT store, or the ID in a saved routing table). DHT observers can therefore see an rqbit-style node ID instead of an OxidBit code.
- When one OxidBit client connects to another, the connected peer row shows `OxidBit 0.1.0` in the client column, read from the extended handshake.

A raw TCP test (`engine_handshake_advertises_oxidbit_peer_id`) completes the BitTorrent handshake and the extended handshake with the engine. It asserts `-OX0100-` in the 68-byte peer handshake and `OxidBit/0.1.0` in the extended handshake. This is a loopback test against the local engine, not a live transfer with another client.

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

Every connected peer and seed in the **Peers** tab shows a two-letter country code badge and a country name. Lookup is local and offline with the bundled **DB-IP IP to Country Lite** database (December 2026, CC BY 4.0) embedded in the executable. No peer IP goes to a web service.

- The database is compressed and embedded in the binary (`crates/oxidbit-torrent/assets/dbip-country-lite-2026-12.mmdb.gz`). The engine prewarms it off the snapshot path at start.
- Private, reserved, loopback or unlisted addresses show `—`.
- DB-IP Lite has reduced coverage and accuracy compared with paid databases. A VPN, relay or mobile network can make an IP show a country that differs from the user's location. Use the country as a hint, not proof.
- Attribution: [IP Geolocation by DB-IP](https://db-ip.com), CC BY 4.0. The Peers panel shows “IP Geolocation by DB-IP (db-ip.com) · CC BY 4.0”, and hover shows the source and license links. The asset folder has a `README.md` with the source URL, SHA-256 and license.
- To update the monthly database, replace the `.mmdb.gz` file in `crates/oxidbit-torrent/assets/`, update the `include_bytes!` path in `geoip.rs` and the details in the asset `README.md`, then run the tests.
- The demo screenshots use sample peer addresses and countries. They do not come from a live third-party peer session.

## ⚙️ Requirements

- Windows 10 or 11 (x64).
- [Rust](https://rustup.rs) 1.90 or newer to build from source.
- **Direct connection mode**: no VPN app, WireGuard config or administrator rights are needed.
- To use the **NordVPN app mode**: the official NordVPN app, connected with **NordLynx** (recommended) or **OpenVPN (DCO/TAP)**. OxidBit does not need administrator rights in this mode.
- To use the **built-in WireGuard mode**: administrator rights (Wintun adapter creation and routes) and an official NordVPN WireGuard configuration file. You can get one from your Nord Account dashboard: **NordVPN → Set up NordVPN manually → WireGuard configuration**. Choose a server location and download the `.conf` file.
- NordVPN does not offer port forwarding on shared IPs. Incoming connections can be limited. Outgoing connections work normally. Do not forward ports on your router for a VPN interface.

## 🚀 Quick Start

New installs start in **Direct connection** mode (no VPN). Saved settings from older versions keep their saved mode.

### Direct connection (no VPN)

1. Start OxidBit: run the downloaded `oxidbit.exe` (`.\oxidbit.exe`). From source, use `cargo run -p oxidbit-app --release` or run `.\scripts\build-release.ps1` and start `target\release\oxidbit.exe`.
2. Open the **VPN Gate** page. If the mode is not **Direct connection**, click **Direct connection**. The gate opens and the engine starts at once.
3. Add a magnet link, a `.torrent` URL or a `.torrent` file.

Direct mode does not hide your IP address. Peer encryption can hide the BitTorrent stream, but use a VPN mode if you need the leak guard and IP protection.

### NordVPN app

1. On **VPN Gate**, click **NordVPN app**.
2. Start NordVPN and connect with **NordLynx**. Wait until NordVPN says it is connected.
3. Open the **VPN Gate** page. It shows each check with its detail. When all checks pass, the gate opens and the engine starts.
4. Add a magnet link, a `.torrent` URL or a `.torrent` file.
5. Optional: in **Settings → Windows integration**, turn on **Open magnets and .torrent files with OxidBit**. This registers `magnet:` links and `.torrent` files for your user account only. The same card has **Show external IP in status bar** (on by default).

If NordVPN is disconnected or drops in a VPN mode, the gate closes, the engine stops, and active torrents are shown as held (paused). When NordVPN is verified again, the engine starts and the torrents resume from the saved session.

### Built-in WireGuard mode (optional)

1. Start OxidBit **as Administrator**. The built-in tunnel creates a Wintun adapter and changes routes and DNS while it runs.
2. Open **VPN Gate**, switch the mode to **Built-in WireGuard**.
3. Click **Choose .conf** (or drop the file on the window) and pick your official NordVPN WireGuard `.conf`. OxidBit parses and validates it, then stores a copy in its config folder. The private key is never shown in the UI or in logs.
4. Click **Connect**. OxidBit creates the tunnel adapter, sets routes and DNS, and runs the full gate check through the tunnel.
5. **Disconnect** stops the tunnel and removes the adapter, routes and DNS that OxidBit added.

If you leave Built-in mode while the tunnel is active, OxidBit disconnects the tunnel. On exit, it disconnects the tunnel too. Do not edit the WireGuard config's `Address`, `Endpoint` or keys unless you know what you change.

## 🛡️ How the VPN Gate Protects You

The table below applies to **NordVPN app** and **Built-in WireGuard** modes. In **Direct connection** mode the gate is open and the engine starts without a VPN.

| Moment | What happens |
| --- | --- |
| Startup (VPN mode) | Gate is closed. Engine is not started. Local check runs at once, then the full check. |
| Gate opens | Only after local checks and the full exit check pass. The engine starts with a fresh session and the pending queue starts. |
| Local check fails | At the next local check (about every 0.5 s after the helper is ready): gate closes, the engine is stopped and replaced, in-flight additions go back to the queue. |
| Exit IP changes or disagrees | The next full check (at most 12 seconds later, or on Refresh VPN) closes the gate. |
| NordVPN reconnects | The local transition bumps the check epoch, so old results are ignored. A fresh full check must pass before the engine restarts. |
| Engine start fails | The gate stays closed. Use **Refresh VPN** to retry after fixing the cause (for example a port conflict). |
| App closes | The engine is stopped, totals and pending items are saved, and the built-in tunnel is disconnected. |

**Direct-connection baseline.** While the gate is closed and no usable VPN adapter exists, OxidBit asks the same public-IP services for your direct IP once a minute (and on refresh). It stores this IP so it can reject an exit IP that is really just your direct connection. This lookup is the only network activity while the VPN is off; it carries no torrent data. When a usable VPN adapter exists, OxidBit does not record a baseline, because that IP could be the VPN exit. In **Direct connection** mode this probe does not run, because no VPN check needs it.

**What the gate does not do.** In NordVPN app mode, OxidBit does not add firewall rules or change routes. It relies on the NordVPN adapter and the winning default route. If NordVPN disconnects, Windows can send new connections over your normal network. OxidBit's ~0.5 s local loop stops the engine quickly, but it is not a kernel-level kill switch. For strict blocking at all times, use NordVPN's own kill switch or firewall rules. **Direct connection** mode has no leak guard: if you want one, use a VPN mode.

## 📡 Status Bar External IP

The status bar shows an IP chip at the bottom right, between the speed readouts and the VPN pill. Turn **Show external IP in status bar** off in **Settings → Windows integration** to hide it. The chip shows only verified data:

| Gate state | Chip | Meaning |
| --- | --- | --- |
| Open in a VPN mode | `External IP 186.247.175.112` (teal) | The verified VPN exit IP from the full gate check. |
| Open in Direct connection mode | `External IP —` (grey) | Direct mode does not verify or show an exit IP. |
| Closed, local check confirmed no usable VPN adapter | `External IP 73.187.11.109 · direct` (yellow) | The direct-connection baseline IP. The VPN is off. |
| Closed before the first local check, VPN adapter present, or no baseline yet | `External IP —` (grey) | No safe IP to show. An old direct IP is never shown while a VPN adapter may carry traffic. |

## 📂 Torrents and Data

- **Downloads** go to `%USERPROFILE%\Downloads\OxidBit` by default. Change it in Settings.
- **Config** is in `%APPDATA%\OxidBit` (`settings.json`, `trackers.json`, `blocklists\`, the copied WireGuard config and the engine session folder). Set `OXIDBIT_CONFIG_DIR` to use a different folder.
- **Magnet links**: `magnet:?xt=urn:btih:…` with a 40-character hex or 32-character Base32 info hash. Bare info hashes work too. BitTorrent v2 (`urn:btmh`) magnets are not supported yet. Conflicting `xt` hashes in one magnet are rejected; OxidBit also checks resolved metadata against the requested info hash and removes the torrent if it differs.
- **Resolving magnets** can take a while. A pending row shows the state. Use the × button on the row, or select the row and press **Remove**, to cancel a pending add, whether it is waiting or resolving. If resolution takes longer than 180 seconds, it fails with a notice. If the gate closes while resolving, the item goes back to the queue.
- **When the gate is closed**, the library from the last running session is shown as held, with zero speeds. Pause, resume, remove and clear actions are refused with a notice. Open a VPN mode or wait for Direct connection to start to change the library.

## 📋 Tracker Lists

The Trackers page lists the built-in GitHub sources, their tracker counts, last refresh time and any error. You can enable, disable, add or remove lists and refresh on demand. Trackers are merged into new torrents when they are added. Changing sources is blocked during a refresh. A refresh that fails keeps the last good cached lists.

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
  --minimized          Start with the main window minimized.
  -h, --help           Show help.
  -V, --version        Show the version.
```

Examples:

```powershell
.\target\release\oxidbit.exe --check-vpn
.\target\release\oxidbit.exe --smoke --smoke-seconds=12
.\target\release\oxidbit.exe "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"
```

## 🔨 Build and Run

### Build from source

Install Rust 1.90 or newer with the MSVC toolchain (Visual Studio Build Tools with **Desktop development with C++**). Then run from the repository root in PowerShell:

```powershell
git clone https://github.com/Co2Noss/oxidbit.git
cd oxidbit
cargo build --release --locked -p oxidbit-app
.\target\release\oxidbit.exe
```

Use `cargo run -p oxidbit-app` for a debug build. The release profile uses `opt-level = 3`, thin LTO, 16 codegen units, stripped symbols and unwinding panics. The build produces one executable: `target\release\oxidbit.exe`.

### GitHub Actions build and releases

`.github/workflows/windows-build.yml` builds and publishes OxidBit:

1. **Build job** (`windows-latest`, on every `push` and on manual `workflow_dispatch`):
   - checks out the repository and installs the stable Rust toolchain with the `x86_64-pc-windows-msvc` target;
   - runs `cargo test --workspace --locked`;
   - runs `cargo build --release --locked -p oxidbit-app`;
   - runs `.\target\release\oxidbit.exe --smoke --smoke-seconds=10` to check the Direct connection gate, engine start and clean shutdown;
   - uploads `target/release/oxidbit.exe` as the workflow artifact `oxidbit-windows-x64`.
2. **Release job** (only on `refs/heads/main`, after the build job passes):
   - downloads `oxidbit.exe` from the artifact;
   - reads the version from the first `version = "..."` line in the root `Cargo.toml` and sets the tag to `v<version>`;
   - creates a GitHub Release `OxidBit v<version>` with `oxidbit.exe` attached and generated release notes;
   - if that release already exists without `oxidbit.exe`, it uploads the asset; if the asset is already there, it skips the upload.

To publish a new release, bump `version` once in the root `Cargo.toml` under `[workspace.package]`, push to `main`, and wait for the workflow. Every crate inherits the version with `version.workspace = true`, so the binary version, the peer ID digits, the client name and the release tag stay in step. Version `0.1.0` is published as [v0.1.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.1.0). The release download URL is:

```text
https://github.com/Co2Noss/oxidbit/releases/latest/download/oxidbit.exe
```

The workflow uses pinned action commits, `contents: read` for the build job and `contents: write` plus `actions: read` only for the release job. It uses the automatic `GITHUB_TOKEN`; no extra secret is needed.

### Testing

```powershell
cargo test --workspace --locked
```

The workspace has **160 unit tests and 1 doc test**; 4 live tests are ignored by design. Loopback tests start local engines, trackers and MSE peers on `127.0.0.1`; they do not change VPN settings, routes or registry keys.

| Crate | Unit tests | Ignored live tests |
| --- | ---: | ---: |
| `oxidbit-app` | 18 | 0 |
| `oxidbit-blocklist` | 10 | 0 |
| `oxidbit-gui` | 5 | 0 |
| `oxidbit-platform` | 18 | 0 |
| `oxidbit-torrent` | 20 | 0 |
| `oxidbit-trackers` | 23 | 1 |
| `oxidbit-vpn` | 39 | 1 |
| `oxidbit-wireguard` | 27 | 2 |

The vendored MSE code has its own tests:

```powershell
cargo test --manifest-path vendor/librqbit/Cargo.toml --lib mse
```

This command passes **20 tests**. Cargo creates `vendor/librqbit/target` and `vendor/librqbit/Cargo.lock`; delete them afterwards if you do not want local build files there.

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
| `.\scripts\build-release.ps1` | Build the release `oxidbit.exe` and print its path. |
| `.\scripts\run-dev.ps1 [args]` | Run the debug build and pass arguments to it. |
| `.\scripts\register-magnet.ps1 [-SkipTorrent] [-IncludeTorrent] [-ExePath <path>]` | Register `magnet:` links and `.torrent` files under `HKCU` (both by default). `-SkipTorrent` registers magnet links only; `-IncludeTorrent` is kept for compatibility. |
| `.\scripts\unregister-magnet.ps1` | Remove only the handlers and `OpenWithProgids` value OxidBit owns. |
| `.\scripts\generate-bogon-list.ps1 [-OutputPath <path>]` | Regenerate the bundled reserved/bogon P2P list (`crates\oxidbit-blocklist\lists\oxidbit-reserved.p2p` by default). |

## 🗂️ Project Layout

| Crate | What it contains |
| --- | --- |
| `crates/oxidbit-app` | Binary `oxidbit`: backend coordinator, VPN gate state machine, pending queue, settings, PeerBlocker wiring, CLI, eframe wrapper. |
| `crates/oxidbit-gui` | egui/eframe user interface. Backend-agnostic: the app sends `UiModel` snapshots and receives `UiAction` values. |
| `crates/oxidbit-blocklist` | PeerBlock P2P parser and merger, built-in source catalog, the bundled generated reserved list, remote refresh with cache, local import, IP test. |
| `crates/oxidbit-torrent` | `librqbit` wrapper: engine lifecycle, persistence, fast resume, limits, blocklist file loading, peer encryption mode, offline peer country lookup (bundled DB-IP Lite data in `crates/oxidbit-torrent/assets`), snapshots, pause, resume, remove. |
| `vendor/librqbit` | Vendored `librqbit` 9.1.0 (Apache-2.0) with MSE/PE peer encryption. The encryption code is ported from upstream rqbit PR #633 by lingdiansr. See `vendor/librqbit/OXIDBIT.md`. |
| `crates/oxidbit-vpn` | Network inspection, gate checks, exit-IP consensus, NordVPN network classifier, built-in WireGuard controller. |
| `crates/oxidbit-wireguard` | BoringTun and Wintun userspace WireGuard client, `.conf` parsing and validation, route/DNS setup and cleanup. The `wintun.dll` (amd64, Wintun 0.14.1) is embedded in the binary; its license and provenance are in `crates/oxidbit-wireguard/assets/`. |
| `crates/oxidbit-trackers` | GitHub tracker source parsing, refresh, cache and export. |
| `crates/oxidbit-platform` | Windows paths, elevation, registry handlers, file dialogs, NordVPN detection, single-instance forwarding. |

`docs/CONTRACTS.md` records the interfaces between the crates.

## ✅ Verification Status

Checks that ran locally on the build machine (Windows, x64) and in GitHub Actions:

- **OxidBit client identity and current build:**
  - `cargo test --workspace --locked`: **160 unit tests and 1 doc test pass**; 4 live tests are ignored by design. Per crate: app 18, blocklist 10, gui 5, platform 18, torrent 20, trackers 23 (1 ignored), vpn 39 (1 ignored), wireguard 27 (2 ignored).
  - Client identity tests (`oxidbit-torrent`): `oxidbit_peer_id_uses_oxidbit_client_code_and_version` checks the `-OX0100-` prefix for version 0.1.0 and checks that the 12-byte tail is random. `engine_handshake_advertises_oxidbit_peer_id` starts a real engine, opens a raw TCP peer connection with BEP 10 enabled, and asserts `-OX0100-` in the 68-byte BitTorrent handshake and `OxidBit/0.1.0` in the extended handshake `v` field. These are loopback tests, not a live transfer with a third-party client.
  - Vendored MSE tests (`cargo test --manifest-path vendor/librqbit/Cargo.toml --lib mse`): **20 passed**, covering DH-768 external bigint vectors, SHA-1/RC4 key derivation with independent constants, duplex MSE handshake, fragmented plaintext prefix replay, responder after sniff, pad/VC abort, plaintext stall timeout, RC4 writer short-write state, outgoing Disabled / Enabled / Forced paths, incoming Forced rejection of a plaintext peer, and incoming On acceptance of a plaintext peer with payload preserved.
  - Engine tests (two real engines over loopback, 96,000-byte file): `mse_forced_peers_transfer_between_two_engines` passes with both sides **Forced** (encrypted outgoing and incoming handshakes plus RC4 payload); `mse_on_leecher_falls_back_to_plain_off_seeder` passes with **On** leecher against **Off** seeder; `mse_on_seeder_accepts_plain_off_leecher` passes with **On** seeder against **Off** leecher.
  - Settings tests cover **Off / On / Forced** mapping to the engine, old settings files defaulting to **On**, JSON round-trip (`off`, `on`, `forced`), and engine restart when the choice changes. Direct mode tests cover the open gate without a VPN and the new defaults.
  - Peer country lookup tests (`oxidbit-torrent`): the 4 `geoip::tests` tests check that the bundled `DBIP-Country-Lite` database opens, IPv4 (`8.8.8.8` → US, `1.1.1.1` → AU) and IPv6 (`2001:4860:4860::8888` → CA) addresses resolve, `IP:port` peer forms parse, and private/reserved addresses return no country. `peer_view_resolves_country_from_address` checks the `PeerView` mapping for public IPv4/IPv6 and private/documentation addresses. The three two-engine transfer tests now also poll live engine snapshots while data moves and assert that the connected loopback peer row appears with an `IP:port` address and no country.
  - README screenshots are fresh 1440×900 renders from the demo harness in `docs/screenshots/` (demo data, not live transfers). `docs/screenshots/peers.png` shows country code badges with names (GB, AU, CA, CY, SE, US), `—` for an unlisted address, and the "IP Geolocation by DB-IP (db-ip.com) · CC BY 4.0" credit. These are demo data, not a live third-party peer; the three engine tests above cover the live snapshot row path.
  - Release build (local machine): `target\release\oxidbit.exe`, **35,375,616 bytes** (about 33.7 MiB). The GitHub Actions release asset is **34,769,920 bytes** (about 33.2 MiB). The increase over the earlier 31 MB build is the compressed DB-IP Lite database embedded in the executable.
  - Release smoke (`oxidbit --smoke --smoke-seconds=6`, fresh isolated config folder): exit code 0, Direct gate OPEN, engine running on port 51413, 124 trackers, 348,641 merged blocklist ranges, clean shutdown.
  - Versioning: the root `Cargo.toml` `[workspace.package] version` is the single owner. All eight crates use `version.workspace = true`; `oxidbit --version` prints `oxidbit 0.1.0`. The identity tests derive the expected `-OX...-` prefix and `OxidBit/<version>` name from `CARGO_PKG_VERSION`, so a version bump does not break them.
  - Known identity limit: DHT still uses `librqbit-dht`'s node ID (its `-rQ...` default on a fresh DHT store, or the ID saved in `dht.json`). The DHT crate is not patched. Tracker announces and peer handshakes use the OxidBit peer ID and name.
  - GitHub Actions release run: [Windows build run 52032318836](https://github.com/Co2Noss/oxidbit/actions/runs/52032318836) passed on the first push to `main` (commit `9e5d317`). The build job passed the tests, release build, smoke test and artifact upload. The release job created [OxidBit v0.1.0](https://github.com/Co2Noss/oxidbit/releases/tag/v0.1.0) with `oxidbit.exe` attached. The download URL returned HTTP 200, and the downloaded file prints `oxidbit 0.1.0` (SHA-256 `4da7201dc2bb04237a5ec705b0a786820d8a23e8ec8f866241af873b72fc97e6`).
  - Not yet checked against a live qBittorrent, libtorrent or Transmission peer, or a public swarm. A remote client did not yet observe the peer ID or extended handshake name. The implementation follows the standard MSE/PE handshake (DH-768 key exchange, RC4 with 1024-byte drop, SHA-1 key derivation, spec prime) and passes the protocol tests above.
- Earlier baseline (before Direct mode and peer encryption): `cargo test --workspace`: 146 unit tests and 1 doc test pass; 4 live tests are ignored by design. Engine tests create a real local torrent, stop, restart and check port release; magnet tests cover conflicting hashes, malformed non-ASCII `xt` values, hash normalization, real-handle metadata checks and rollback guards; pending-add tests cover row removal, selection and task cancellation. Gate and tracker tests use local fixtures and fake observations. Blocklist tests run offline (one unreachable loopback URL for failures) and cover P2P, CIDR, gzip, merge, enable/disable, local import, custom URL validation and cache retention.
- Gate latency (`cargo run -q -p oxidbit-vpn --example gate_latency`, debug build): first local check 4,116 ms (hidden PowerShell helper start); next checks 265, 254, 235 and 257 ms. The gate loop sleeps 250 ms after each local check.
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
  - the top bar shows the fifth tab **PeerBlocker** at 1600×900;
  - the PeerBlocker page showed 348,641 active ranges, 1,207,222 entries, 3 / 5 sources enabled, merged size 12.1 MB, source rows with live URLs and counts, “Enabled · starts with engine”, and “engine not running” for blocked peers (gate closed, truthful);
  - testing `10.1.2.3` showed **BLOCKED** and matched in “OxidBit Reserved & Bogon (generated)” and “BT_BlockLists community merge”;
  - disabling the I-Blocklist source saved `enabled: false`, dropped the page to 2 / 5 sources and 396,879 merged intervals, and rewrote `merged.p2p`; re-enabling it restored 3 / 5, 348,641 intervals and rewrote `merged.p2p` back to 12,656,169 bytes;
  - the master switch changed to Off (page showed “Off”, ranges greyed, “No blocklist is loaded into the engine”, `peerblock_enabled: false` in `settings.json`) and back to On (`peerblock_enabled: true`, `settings_rev: 3`);
  - **Refresh Now** showed “Refreshing…”, rewrote both cache files, rebuilt the merged file, cleared errors and updated `last_refresh_unix` in `sources.json`;
  - closing with the title-bar X ran the shutdown handshake and the process exited with code 0.
- **DNS check fix and live gate-open session** (release build, VPN connected to NordLynx, Ashburn US, isolated config folder; OxidBit did not change VPN state):
  - Cause: `Get-DnsClientServerAddress` objects have an `InterfaceIndex` property, not the `ifIndex` alias. The snapshot script keyed every adapter's DNS under index 0, so the last adapter (with no DNS) overwrote the map and every adapter came back with `dns: []`. The fix reads `InterfaceIndex`; a unit test (`snapshot_script_reads_dns_by_interface_index`) guards it.
  - Before the fix: `oxidbit --check-vpn` exited 1 with “No DNS server is set on VPN adapter 'NordLynx'”. PowerShell showed NordLynx DNS `100.127.215.139` and Ethernet DNS `1.0.0.1, 1.1.1.1` at the same time.
  - After the fix: `oxidbit --check-vpn` exited 0 with `open: true`, DNS `100.127.215.139`, exit IP `186.247.171.254` agreed by 6 independent sources, AS147049 PacketHub S.A. recognized by 3 of 3 ownership sources, and the baseline check as Warn (“No direct-connection baseline saved yet”).
  - Headless debug smoke with the VPN connected: the gate became OPEN at about t+6 s, the engine started on port 51413, and the notices said “VPN gate open. Starting the torrent engine on the verified VPN path.” and “VPN verified. Torrent engine started on port 51413.” (`--smoke` exits 2 when the gate is open by design; shutdown was complete.)
  - Live release window: VPN Gate showed **OPEN**, 5 passed and 0 failed, DNS pass with `100.127.215.139`, exit IP `186.247.171.254` (United States), network `AS147049 PacketHub S.A.`, engine **Listening** on port 51413, **VPN Verified**, **Leak guard: armed**, and the bottom-right chip showed `External IP 186.247.171.254` in teal. The window closed with exit code 0 and no leftover process.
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
- Previous release build (before peer encryption): `target\release\oxidbit.exe`, 30,870,528 bytes (about 29.4 MiB). The current local release build is 35,375,616 bytes; the published `v0.1.0` asset is 34,769,920 bytes, listed above.

Not verified live on the build machine:

- **Peer encryption with other clients**: no live qBittorrent, libtorrent, Transmission or public-swarm transfer was run (no compatible client was installed on the build machine). MSE/PE is covered by the 20 protocol tests and the three two-engine tests: Forced to Forced, On leecher falling back to an Off seeder, and On seeder accepting an Off leecher. Incoming Forced rejection was tested at the acceptor boundary with a plaintext handshake.
- **Peer encryption in the live GUI**: the Settings Off / On / Forced buttons compile and are covered by settings model tests, but were not clicked through in a live window.
- **Live torrent transfer through NordVPN**: the verified gate-open path is now observed live (engine start, listening port and the teal verified exit IP chip). A real torrent download or upload through the NordVPN path was not run in this session. The engine restart on a blocklist change while the gate is open and the live **Blocked peers** counters with real peers were not observed. These paths are covered by unit tests, the engine blocklist test and logic review only.
- **Outgoing blocklist refusal**: the engine test observes an inbound listed peer refused and counted. Outgoing refusal uses the same `librqbit` blocklist check in the connect path but was not observed end to end.
- **PeerBlocker add-URL and import-file flows in the live GUI**: the add form, file picker and import task were not clicked through in the live window. Source validation, local import, persistence and merge are covered by `oxidbit-blocklist` unit tests. The optional `colindean` and `f1lby-unassigned` lists were not downloaded live (off by default).
- **Built-in WireGuard tunnel**: no NordVPN `.conf` was available and the session was not elevated. The BoringTun/Wintun code compiles and its non-admin error path returns cleanly. Real Wintun adapter creation, routes, DNS, handshake and cleanup were not run on this machine. The live tunnel tests in `oxidbit-wireguard` are marked ignored; run them as Administrator with a real config to verify.
- **Windows default-app picker and handler switch-off in Settings**: the handlers were verified in `HKCU` and by launching a magnet URI and a `.torrent` file from the shell. The Windows "Open with" menu, the default-app picker and `UserChoice` entries were not inspected. The Settings handler switch-off path was not clicked live; the unregister script was run instead.
- **Live transfers in the GUI**: no torrent was downloaded through the real UI in these sessions. The README images in `docs/screenshots/` (`transfers.png`, `peers.png`, `vpn-gate.png`, `peerblocker.png`, `settings.png`, `trackers.png`, `add-modal.png`) were rendered from demo data in `crates/oxidbit-gui/examples/demo.rs` at 1440×900. Earlier demo renders remain in `crates/oxidbit-gui/screenshots/`. All of them show demo data, not live transfers. The live GUI sessions covered the closed-gate state, pending queue, VPN Gate page (closed and open), PeerBlocker page actions, status bar IP states, Add dialog layout, file-handler registration, shell association launch, single-instance forwarding and clean close only.

## 📝 Notes and Limits

- The gate checks DNS on the selected VPN adapter. DNS servers set only on Ethernet or Wi-Fi do not count. NordVPN normally sets DNS on NordLynx (for example `100.127.215.139`).
- The top bar shows **I/O MB/s**, not disk MB/s. Windows process I/O counters include network I/O, so the label says I/O to stay accurate.
- The top bar also shows **Tokio** and a worker count. Tokio is the background task runner (async runtime) for network, VPN checks and torrent work. The count is its worker thread pool: 2 to 16 threads, based on the CPU count. It is only a status readout.
- For fast local VPN checks, OxidBit keeps one hidden PowerShell helper process alive and queries it over a pipe. The helper is restarted on error and ends with the app. If PowerShell is blocked by policy, the local checks fail closed and the gate stays closed.
- The bundled blocklist is embedded at compile time. The remote lists are third-party data fetched from GitHub; OxidBit does not control their content.
- Magnet metadata resolution uses the torrent engine, so it only starts after the gate is open. OxidBit rejects a magnet with conflicting v1 hashes, then checks resolved metadata against the requested hash and removes the torrent if it differs.
- BitTorrent v2-only magnets are rejected with a clear message.
- The engine uses TCP peer connections. uTP is disabled by `librqbit` configuration used here.
- **Peer encryption (MSE/PE)** hides the BitTorrent handshake and peer stream. It is obfuscation, not strong transport security: the estimated strength is about 60–80 bits, and other peers can always decrypt the data they receive. It does not hide your IP address. Use a VPN mode or your own VPN for IP privacy.
  - **Off** sends plaintext peer traffic. **On** tries MSE/PE first and falls back to plain when a peer does not support it. **Forced** keeps only encrypted peer connections. The mode applies to TCP peer connections, including incoming and outgoing connections.
  - Tracker announces, DHT, web seeds and blocklist or tracker-list downloads do not use MSE/PE. In a VPN mode the VPN tunnel encrypts all traffic between your PC and the VPN server. In Direct connection mode, traffic is not tunnelled.
- OxidBit sends no telemetry. Network traffic goes to: GitHub (tracker lists and blocklist mirrors), public-IP and IP-info services (gate checks in VPN modes and the direct baseline when a VPN mode is closed), NordVPN (WireGuard endpoint in Built-in mode), and torrent peers and trackers only after the gate opens. Blocklist downloads happen while the gate is closed too, because they carry no torrent traffic.
- **Client identity**: OxidBit sends peer ID `-OX0100-` (version 0.1.0, plus 12 random bytes for each engine start), extended handshake name `OxidBit/0.1.0` and HTTP User-Agent `OxidBit/0.1.0`. Tracker or peer UIs with a fixed client-code list may show `OX`, `OX0100` or an unknown client. DHT is separate: its node ID still comes from `librqbit-dht` (the `-rQ...` default for a fresh DHT store, or the saved `dht.json` ID), and DHT messages do not carry the extended handshake name. The peer ID version digits and the name string follow the workspace version (`0.1.0`).
- **Peer countries** come from the bundled DB-IP IP to Country Lite database (December 2026), licensed under CC BY 4.0. The lookup runs locally; peer IPs are not sent to DB-IP or any other service. Lite data is smaller and less accurate than DB-IP's paid database, and VPNs, relays or mobile networks can make an IP show a country that differs from the user's location. Private, reserved and unlisted addresses show `—`. The dataset lives in `crates/oxidbit-torrent/assets/`; see its `README.md` for the source URL, SHA-256 and license. Replace that file and the `include_bytes!` path in `geoip.rs` to update it each month.

## 📄 License

OxidBit is released under the [MIT License](LICENSE). Copyright (c) 2026 Co2Noss.

Third-party components keep their own licenses:

- **librqbit 9.1.0** (vendored in `vendor/librqbit`, with MSE/PE changes): Apache-2.0. See `vendor/librqbit/LICENSE` and `vendor/librqbit/OXIDBIT.md` for the OxidBit changes and upstream PR credit.
- **DB-IP IP to Country Lite** (December 2026): CC BY 4.0. Attribution: [IP Geolocation by DB-IP](https://db-ip.com). See `crates/oxidbit-torrent/assets/README.md` for the source URL, SHA-256 and license.
- **Wintun 0.14.1** (`wintun.dll`, embedded from `crates/oxidbit-wireguard/assets/`): WireGuard LLC, Prebuilt Binaries License. The DLL matches the upstream 0.14.1 AMD64 file byte for byte. See `crates/oxidbit-wireguard/assets/wintun-LICENSE.txt` and `crates/oxidbit-wireguard/assets/README.md` for the license text, source URL and SHA-256 values, and [wintun.net](https://www.wintun.net/) for the project page.
- **Rust dependencies**: listed in `Cargo.lock`; each crate keeps its own license. Run `cargo metadata` or `cargo deny` if you need a full dependency license report.

