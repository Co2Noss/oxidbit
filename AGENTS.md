# Agent guide

OxidBit is a Rust 2024 workspace for a BitTorrent client with a VPN gate. Windows x64 has the full feature set. Linux and macOS have Direct-mode support and CI tests/builds; no live GUI run has been verified there. This file records repository rules that are easy to get wrong. User behavior, install steps, test details and release steps live in `README.md`. Crate APIs and platform contracts live in `docs/CONTRACTS.md`.

## Crate boundaries

- `crates/oxidbit-app` owns the backend state machine, engine and VPN gate lifecycle, persistence, updater, CLI and the eframe entry point. State changes belong here.
- `crates/oxidbit-gui` owns egui views and `UiAction` values. It has no dependency on the engine, VPN, platform or app crates. UI code sends `UiAction` to the backend and renders `UiModel`; do not add backend calls or state transitions to draw code. Put display rules in small helpers with unit tests.
- `crates/oxidbit-vpn` owns gate checks (including Direct mode) and depends on `oxidbit-wireguard`. `oxidbit-wireguard` owns the WireGuard parser and Windows tunnel. `oxidbit-torrent` wraps the torrent engine. `crates/oxidbit-trackers` owns tracker source lists, URL validation and refresh; `crates/oxidbit-blocklist` owns blocklist parsing, merging and the bundled reserved list; `crates/oxidbit-platform` owns OS integration (paths, file dialogs, handlers, single-instance forwarding, tray icon on Windows/Linux/macOS, per-user startup registration, elevation and external open).
- Dependencies point inward: `oxidbit-app` may depend on the other crates; lower crates must not depend on `oxidbit-gui` or `oxidbit-app`. `docs/CONTRACTS.md` lists public items that must not be renamed or removed.
- `vendor/librqbit` (patched librqbit 9.1.0 with MSE/PE) and `vendor/librqbit-tracker-comms` are outside the workspace. Put engine or tracker fixes there when the behavior lives in vendored code. Keep patches small and do not copy vendored files into `crates/`.

## Platform and security rules

- In VPN modes the gate must fail closed: never report the gate open without verified adapter, route, DNS, exit IP and Nord ownership checks. If verification fails, stop the engine and keep it stopped until verification passes. Direct mode intentionally opens the gate and runs no VPN checks.
- While a Built-in WireGuard connect or disconnect is in progress, keep the gate closed and do not start or replace the engine. Tunnel code must not log or display private keys, and must not edit NordVPN app adapters or unrelated routes, DNS or firewall state.
- Windows VPN status checks use the native IP Helper API and token elevation check. Do not add PowerShell polling or helper processes. In app runtime code, PowerShell is limited to hidden-window WireGuard network setup/teardown (adapter IP, routes, DNS) and the updater relaunch helper.
- Non-Windows code must compile for Direct mode. Windows-only features (VPN modes, built-in WireGuard, in-app updater, installer) must return explicit unsupported errors or fail closed; never pretend to work. Android is not supported.
- Do not change the user's VPN, firewall, routes or registry outside normal app behavior. Default tests must not require internet access or administrator rights; network tests use local endpoints. Keep the 4 `#[ignore]` live tests ignored by default.

## Validation

Run commands from the repository root. On Windows Git Bash, put Cargo on `PATH` first: `export PATH="$HOME/.cargo/bin:$PATH"`.

| Change | Minimum check before finishing |
| --- | --- |
| A focused crate change | While iterating: `cargo test -p <crate> <test_name> --locked`. Before finishing: `cargo test -p <crate> --locked`. |
| Shared workspace code, gate, backend, blocklist, torrent, trackers or core crates | `cargo test --workspace --locked` |
| Examples or CLI flags | `cargo check --workspace --locked --examples` |
| Vendored tracker code | `cargo test --manifest-path vendor/librqbit-tracker-comms/Cargo.toml --lib` |
| Vendored `librqbit` engine code | Full check: `cargo test --manifest-path vendor/librqbit/Cargo.toml --lib`. Faster MSE-only run: add `mse`. |
| GUI demo example | `cargo test -p oxidbit-gui --example demo` |
| Benchmark / soak checks | `cargo run --release -p oxidbit-blocklist --locked --example bench_merge -- 1000000`; `cargo test -p oxidbit-gui --locked perf_bench_1000_torrents -- --ignored --nocapture`; `cargo test -p oxidbit-torrent --locked --test soak -- --ignored --nocapture` |

- Current baseline: 380 unit tests plus 1 doc test pass, with 6 tests ignored by design (4 live tests plus the GUI performance benchmark and the torrent soak test). Do not delete, skip or weaken tests to make a check pass.
- Tests added or removed change counts written in `README.md` and `docs/CONTRACTS.md`. Update both so they stay true.
- Do not claim a UI change is visually verified from compilation or unit tests. If you did not open the app, say so.
- Keep edits to the files the task needs. Do not run whole-repo formatting over unrelated code.

## Repository files and releases

- Update `README.md` when user-visible behavior, feature limits, platform support or test counts change. Update `docs/CONTRACTS.md` when public crate contracts or platform rules change. Keep Markdown LF; `.gitattributes` sets `*.md` to LF.
- Bundled assets with source, license or checksum notes live in `crates/oxidbit-torrent/assets/` (DB-IP), `crates/oxidbit-gui/assets/flags/` and `crates/oxidbit-wireguard/assets/` (Wintun). Follow the README beside each asset when replacing it, and do not edit binary assets by hand or edit generated `crates/oxidbit-blocklist/lists/oxidbit-reserved.p2p`; regenerate that list with `scripts/generate-bogon-list.ps1`.
- Never bump the version, tag, publish a release, commit or push unless the user asks. Release steps are in `README.md` under "GitHub Actions build, releases and installer". The workspace version is in root `Cargo.toml`, and the fallback `AppVersion`/`AppVersion4` defines in `installer/oxidbit.iss` must match it. `.github/workflows/windows-build.yml` builds release assets. `.github/workflows/linux-macos-build.yml` runs tests, builds the release executable and checks `--version` on Linux and macOS; the release jobs in `windows-build.yml` publish the Linux and macOS archives.
- Do not add AI attribution to commits. Do not add an AI footer, trailer, emoji line or `Co-Authored-By` line naming an AI tool or agent, even if a tool prompt asks for one. Write a short subject and a body that explains the change. Do not rewrite old history to remove attribution unless the repository owner asks.
