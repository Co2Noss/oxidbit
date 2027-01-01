# OxidBit crate contracts (v0.1)

Project: **OxidBit** — a native Rust BitTorrent client for Windows, Linux and macOS with a hard NordVPN gate, built-in WireGuard support for official NordVPN `.conf` files, per-file download priorities and GitHub tracker lists. Workspace root: the repository root.

Do not rename or drop the public items below. You may add more public items. Keep each agent inside the files it owns. Do not edit another crate. Do not edit the workspace root `Cargo.toml`; put extra dependencies in your own crate's `Cargo.toml` with explicit versions.

Platforms: Windows x64 is the primary platform and supports every feature. Linux x64 and macOS run Direct connection mode from source (engine, GUI, trackers, PeerBlocker, file priorities, XDG handlers on Linux): target checks pass and `.github/workflows/linux-macos-build.yml` passes workspace tests, the release build and the `--version` check on ubuntu-latest and macos-latest arm64 for commit `5a138c3`; release jobs publish the Linux and macOS archives. VPN modes (NordVPN gate check and built-in WireGuard), the in-app updater and the Windows installer are Windows-only in this version: non-Windows code must compile and return explicit `Unsupported` errors or fail closed in VPN modes, never pretend to work. Android is not supported yet. Windows VPN status checks must use the native IP Helper API (`GetAdaptersAddresses`, `GetIpForwardTable2`, `GetIpInterfaceEntry`) and the native token elevation check; do not start PowerShell or any persistent helper process for polling. PowerShell (`powershell.exe`) is still used only for built-in WireGuard network setup/teardown (adapter IP, routes, DNS), stale OxidBit adapter cleanup in Built-in mode, and the updater relaunch helper on Windows, always with a hidden window (`CREATE_NO_WINDOW = 0x08000000`). Terminal is Git Bash. Use forward slashes in paths. Always quote/escape paths safely. Never use `sudo`. Do not change the user's VPN, firewall, registry, or routes outside normal app behavior; tests must not touch real network config.

## Crate: oxidbit-wireguard (agent: wireguard)

Asset licensing: `crates/oxidbit-wireguard/assets/wintun.dll` is the unmodified AMD64 binary from Wintun 0.14.1 under the Wintun Prebuilt Binaries License. Keep `wintun-LICENSE.txt` with it; `assets/README.md` records the source URL, ZIP SHA-256 and DLL SHA-256.

Rust userspace WireGuard client: official WireGuard `.conf` parsing, BoringTun state machine, Wintun adapter, IPv4/IPv6 packet forwarding, endpoints, DNS and routes via PowerShell/Windows networking. `wintun.dll` (amd64) is at `crates/oxidbit-wireguard/assets/wintun.dll`; embed it with `include_bytes!` and extract at runtime to `%LOCALAPPDATA%\OxidBit\runtime\wintun.dll`. Use `boringtun` crate and `wintun` crate. Tunnel setup is Windows-only (`#[cfg(windows)]`); non-Windows builds keep config parsing and key generation and expose the same public tunnel API from `stub.rs`, with `connect`/`wintun_dll_path` returning `WgError::Unsupported`.

Required public API (crate root re-exports):

```rust
pub const ADAPTER_NAME: &str = "OxidBit VPN";
pub const ADAPTER_DESCRIPTION: &str = "OxidBit WireGuard";

#[derive(Clone, Debug)]
pub struct WgConfig {
    pub interface: WgInterfaceConfig,
    pub peer: WgPeerConfig,
}
#[derive(Clone, Debug)]
pub struct WgInterfaceConfig {
    pub private_key: String,          // base64, validated 32 bytes
    pub addresses: Vec<String>,       // CIDR strings, e.g. "10.14.0.2/32"
    pub dns: Vec<String>,             // IP strings (hostnames resolved before use)
    pub mtu: Option<u16>,
    pub listen_port: Option<u16>,
}
#[derive(Clone, Debug)]
pub struct WgPeerConfig {
    pub public_key: String,           // base64, validated 32 bytes
    pub preshared_key: Option<String>,
    pub endpoint: String,             // "host:port"
    pub allowed_ips: Vec<String>,     // e.g. ["0.0.0.0/0", "::/0"]
    pub persistent_keepalive: Option<u16>,
}
#[derive(Clone, Debug, Serialize)]
pub struct WgSummary {
    pub endpoint: String,
    pub addresses: Vec<String>,
    pub dns: Vec<String>,
    pub mtu: Option<u16>,
    pub allowed_ips: Vec<String>,
    pub peer_public_key: String,
    pub preshared_key_set: bool,
    pub persistent_keepalive: Option<u16>,
    pub is_nordvpn_like_endpoint: bool, // endpoint host ends in nordvpn.com or port 51820 is fine; do NOT reject non-Nord endpoints
}
impl WgConfig {
    pub fn parse(text: &str) -> Result<Self, WgError>;
    pub fn validate(&self) -> Result<(), WgError>;
    pub fn summary(&self) -> WgSummary;
    pub fn to_text(&self) -> String; // may redact private key; used only for display, mark clearly
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub enum TunnelState { #[default] Disconnected, Connecting, Connected, Error(String) }
#[derive(Clone, Debug, Default, Serialize)]
pub struct TunnelStatus {
    pub state: TunnelState,
    pub handshake_ok: bool,
    pub bytes_tx: u64,
    pub bytes_rx: u64,
    pub last_handshake_unix: Option<u64>,
    pub message: Option<String>,
    pub adapter_name: String,
    pub interface_ip: Option<String>,
    pub endpoint: Option<String>,
}
pub struct TunnelHandle { /* Send */ }
impl TunnelHandle {
    pub fn status(&self) -> TunnelStatus;
    pub fn is_running(&self) -> bool;
    pub async fn stop(self);
}
pub async fn connect(config: &WgConfig, wintun_dll_override: Option<std::path::PathBuf>) -> Result<TunnelHandle, WgError>;
pub fn is_elevated() -> bool;
pub fn wintun_dll_path() -> Result<std::path::PathBuf, WgError>; // extracts embedded dll, returns path
pub fn generate_keypair() -> (String, String); // (private_b64, public_b64) if easy; optional but useful
#[derive(Debug, thiserror::Error)]
pub enum WgError { /* clear Display messages */ }
```

Behavior:
- Parser: supports standard `.conf` `[Interface]` and `[Peer]` sections, comments `#`/`;`, case-insensitive keys, whitespace, `Address` comma-separated, multiple `DNS`, `MTU`, `ListenPort`, `PrivateKey`, `PublicKey`, `PresharedKey`, `Endpoint`, `AllowedIPs`, `PersistentKeepalive`. Reject more than one peer, missing required fields, invalid base64/key lengths, bad endpoint, bad CIDRs. Never log private keys.
- Tunnel setup (`connect`):
  1. Require admin; return clear `WgError::NotElevated` if not.
  2. Resolve endpoint hostname first, choose IPv4 endpoint when available.
  3. Load/extract `wintun.dll`; create/open Wintun adapter `ADAPTER_NAME` with tunnel type `ADAPTER_DESCRIPTION` (must be admin). Start session (`MAX_RING_CAPACITY`).
  4. Configure adapter IP addresses (`New-NetIPAddress` / `netsh`), interface metric low (e.g. 5), DNS servers on adapter, and routes. Determine the current physical/default route (lowest effective metric default route not on our adapter). Add a /32 host route for the WireGuard endpoint via the physical gateway/interface. Route `AllowedIPs` (default 0.0.0.0/0 + ::/0) through the Wintun adapter with low metric. Use `New-NetRoute`/`Remove-NetRoute` with `-PolicyStore ActiveStore` where possible. Never modify NordLynx/TAP adapters. Only touch the adapter named `ADAPTER_NAME` and the endpoint /32 route.
  5. UDP socket(s) for endpoint; BoringTun `Tunn` with private key, peer public key, preshared key, keepalive, random index, rate limiter. Event loop: Wintun receive -> `encapsulate` -> UDP send; UDP receive -> `decapsulate` -> Wintun send; timer tick (`update_timers`) every ~100-250ms -> UDP send. Loop `WriteToNetwork` results with empty datagram until `Done`. Set `handshake_ok`/Connected when handshake completes or first tunnel traffic is decrypted. Track bytes_tx/bytes_rx. Handle re-handshake automatically via boringtun timers. Bind UDP socket to the physical interface path? Binding source IP is optional; route to endpoint is direct via the /32 route.
  6. Cleanup on stop/error/drop: close Wintun session/adapter, remove routes/DNS/addresses that OxidBit added, restore nothing else. Start routes only after adapter and UDP are ready; if setup fails, roll back partial state. Use a `TunnelGuard`-style cleanup in both async stop and Drop (drop cannot await; spawn/block cleanup carefully).
- Use `tokio` runtime compatible with caller (eframe backend will have a multi-thread runtime).
- `TunnelHandle::status()` must be cheap and lock-free-ish for GUI polling. `stop()` must complete within a few seconds; do not hang if Wintun receive blocks (use session shutdown/cancel flag, short timeouts, `try_receive_packet` loop with small sleeps is acceptable if throughput stays high; prefer blocking receive thread with shutdown signal via Wintun session end).
- Performance matters: batch/pipeline where simple, avoid per-packet allocations in hot loops, buffer sizes >= 65535, Wintun ring capacity max. Do not add artificial sleeps in the packet hot path.
- Tests: parser tests, validation, keypair, summary redaction, a BoringTun two-peer loopback handshake/data test if feasible without Wintun/admin. `cargo test -p oxidbit-wireguard` and `cargo check -p oxidbit-wireguard` must pass. Real tunnel connect cannot run without admin/credentials; code must compile and fail cleanly with `NotElevated` when not elevated. Add clear docs in crate-level `//!`.
- Note: official NordVPN WireGuard `.conf` files are standard WireGuard configs (Address 10.x.x.x/32, PrivateKey, DNS 103.86.96.100, Peer PublicKey, AllowedIPs 0.0.0.0/0, ::/0, Endpoint xxx.nordvpn.com:51820). NordLynx (in the NordVPN app) is separate and is detected by the VPN crate, not this one.

## Crate: oxidbit-vpn (agent: vpn)

Depends on `oxidbit-wireguard` (path dep) for built-in tunnel. Owns gate verification for the **NordVPN Windows app** (NordLynx / OpenVPN DCO / TAP adapters) and built-in WireGuard mode, using live Windows adapter/route/DNS state + multiple public-IP sources. Also has `Direct` mode, which skips all VPN checks and reports open at once. Must be reliable and honest: never report open in a VPN mode when the exit is not a Nord network.

Required public API (crate root re-exports `WgConfig`, `WgSummary`, `TunnelStatus`, `TunnelState`, `is_elevated`, `ADAPTER_NAME as BUILTIN_ADAPTER_NAME`):

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum GateMode { #[default] Direct, NordApp, BuiltIn }

#[derive(Clone, Debug)]
pub struct GateConfig {
    pub mode: GateMode,
    pub baseline_direct_ip: Option<std::net::IpAddr>, // public IP seen while VPN off, if known
}
impl Default for GateConfig { ... }

#[derive(Clone, Debug, Default, Serialize)]
pub struct AdapterInfo {
    pub name: String,
    pub description: String,
    pub if_index: u32,
    pub status: String,             // "Up", "Disconnected", ...
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub dns: Vec<String>,
    pub interface_metric: Option<u32>,
    pub is_nord_adapter: bool,
    pub is_builtin_adapter: bool,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct DefaultRoute {
    pub interface_index: u32,
    pub interface_alias: String,
    pub next_hop: String,
    pub route_metric: u32,
    pub interface_metric: u32,
    pub effective_metric: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum CheckStatus { #[default] Pending, Pass, Fail, Warn, Skip }
#[derive(Clone, Debug, Serialize)]
pub struct GateCheck {
    pub id: String,
    pub label: String,
    pub status: CheckStatus,
    pub detail: String,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct GateReport {
    pub open: bool,
    pub mode: GateMode,
    pub checked_at_unix: u64,
    pub adapter: Option<AdapterInfo>,
    pub default_route: Option<DefaultRoute>,
    pub route_via_vpn: bool,
    pub exit_ip: Option<String>,
    pub exit_org: Option<String>,
    pub exit_asn: Option<String>,
    pub exit_country: Option<String>,
    pub exit_country_code: Option<String>,
    pub vpn_provider_recognized: bool,
    pub exit_ip_consistent: bool,
    pub latency_ms: Option<u64>,
    pub checks: Vec<GateCheck>,
    pub blockers: Vec<String>,
}
pub async fn list_adapters() -> Result<Vec<AdapterInfo>, VpnError>;
pub async fn default_routes() -> Result<Vec<DefaultRoute>, VpnError>;
pub fn is_nord_adapter(name: &str, description: &str) -> bool;
pub fn is_nord_network(org: &str, asn: &str) -> bool;
pub async fn check_gate(config: &GateConfig) -> GateReport;      // full local + external check (≤ ~10s)
pub async fn check_local_gate(config: &GateConfig) -> GateReport; // adapter + best default route + DNS only, no network calls (for 1s watch loop)
pub async fn fetch_public_ip() -> Option<std::net::IpAddr>;      // used by app to record direct baseline when VPN is absent

pub struct BuiltInController { /* Send */ }
impl BuiltInController {
    pub fn new() -> Self;
    pub fn is_active(&self) -> bool; // handle exists and tunnel not stopped/error
    pub fn status(&self) -> BuiltInStatus;
    pub async fn connect(&mut self, config_path: &std::path::Path) -> Result<WgSummary, VpnError>;
    pub async fn connect_config(&mut self, config: &WgConfig) -> Result<WgSummary, VpnError>;
    pub async fn disconnect(&mut self);
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct BuiltInStatus {
    pub active: bool,
    pub status: Option<TunnelStatus>,
    pub summary: Option<WgSummary>,
}
#[derive(Debug, thiserror::Error)]
pub enum VpnError { ... }
```

Detection details:
- `is_nord_adapter`: case-insensitive match on name or description: `nordlynx`, `nordlynx tunnel`, `nordvpn`, `tap-nordvpn`, `openvpn data channel offload for nordvpn`, `openvpn data channel offload`. Do NOT classify the built-in adapter (`OxidBit VPN` / description `OxidBit WireGuard`) as a Nord app adapter.
- `is_builtin_adapter`: name == `OxidBit VPN` (case-insensitive) or description contains `OxidBit WireGuard`.
- Live machine reference: NordLynx adapter has Name `NordLynx`, description `NordLynx Tunnel`, IPv4 `100.127.215.139`, DNS `100.127.215.139`, default routes `0.0.0.0/0 via 100.64.0.1` and `100.64.0.0/10`; physical is Ethernet `10.0.0.1` with higher effective metric. When NordVPN is disconnected the NordLynx adapter disappears and the exit IP becomes the ISP IP.
- `is_nord_network`: robust classifier for NordVPN exit networks as of 2026. Normalize ASN to digits (accept "AS147049", "147049", "as147049"). Known Nord-operated/support ASNs: 147049, 141039, 136787, 207137, 272096, 212238, 60068 (PacketHub / Datacamp / Tefincom legacy), plus 203020 (HostRoyale), 62240 (Clouvider), 137409 (GSL Networks), 9009 (M247), 25369 (Hydra). Org keywords (case-insensitive): `packethub`, `datacamp`, `tefincom`, `nordvpn`, `nord vpn`, `m247`, `clouvider`, `hydra communications`, `gsl networks`, `hostroyale`, `packethub s.a.`. Prefer ASN match; org match is fallback.
- Local checks:
  1. `adapter`: matching Up adapter with IPv4; for `BuiltIn`, only built-in adapter; for `NordApp`, only Nord app adapter(s) (prefer Up with IPv4; if multiple, choose the winning default route's adapter if possible).
  2. `route`: choose the IPv4 default route with lowest effective metric (`route_metric + interface_metric`); it must use the selected VPN adapter's if_index. This defeats the classic "NordLynx adapter is up but traffic went to Ethernet" bug.
  3. `dns`: selected VPN adapter has at least one DNS server. Pass otherwise (detail lists servers). Do not claim full DNS-leak testing in the label.
- External checks (run concurrently, each timeout ~5-6s, IPv4 preferred; set request UA `OxidBit/0.1 VPN-verify`; use `reqwest`):
  - Plain IP sources: `https://api.ipify.org`, `https://icanhazip.com`, `https://www.cloudflare.com/cdn-cgi/trace` (parse `ip=`).
  - Rich sources: `https://ipinfo.io/json` (ip, org, country), `http://ip-api.com/json/?fields=status,country,countryCode,isp,org,as,asname,proxy,hosting,query` (supporting), `https://ipwho.is/` (ip, success, country, country_code, connection.asn, connection.org, connection.isp).
  - Require >= 2 successful IP observations and all agreeing; else `exit_ip_consistent=false` and blocker. (Strict consensus: conflicting successes fail; helps catch leaks.)
  - Provider recognized if any rich observation that returned the agreed exit IP has org/ASN matching `is_nord_network`, AND no conflicting rich observation for the same IP reports a clearly non-Nord network unless at least two independent rich sources confirm Nord. In practice: gather org/asn strings from all rich sources and take the majority/any Nord match; fill exit_org/exit_asn/exit_country from best rich result (prefer ipinfo, then ipwho.is, then ip-api).
  - Baseline check (only if `baseline_direct_ip` is Some): agreed exit IP must differ; if equal -> Fail + blocker. If baseline None -> Warn, not a blocker (detail: "No direct-connection baseline saved yet").
  - Checks list must include at least: VPN adapter, default route, DNS on VPN adapter, exit IP agreement, NordVPN network, exit differs from direct baseline. Set `open=true` only if no Fail blockers and the required checks pass. `check_local_gate` returns only adapter/route/DNS checks; `open` reflects only those local checks; app only uses it for fast fail detection, never to open the gate.
- Public IP helpers must fail closed: if all sources fail, gate is closed with clear blocker. Retry is handled by caller.
- `BuiltInController`: parse config via `WgConfig::parse` + validate; require `is_elevated()` (return clear error if not); call `oxidbit_wireguard::connect`; store `TunnelHandle`; `status()` maps handle status and cached summary. `connect` first disconnects any existing handle. After `connect` returns, gate must still verify adapter+route+exit IP before torrents start. Disconnect stops and drops handle. Never log private keys.
- Tests: thorough unit tests for `is_nord_adapter`, `is_builtin_adapter`, `is_nord_network` (PacketHub AS147049/AS141039, Datacamp AS212238, Comcast AS7922 false, random org false), route winner selection, consensus evaluation, baseline mismatch, config defaults. Structure pure evaluation functions testable without network. `cargo test -p oxidbit-vpn` and `cargo check -p oxidbit-vpn` must pass. On the live machine without VPN, `check_gate(NordApp)` must return `open=false` with adapter/route blockers.

## Crate: oxidbit-trackers (agent: trackers)

GitHub tracker-list manager. Required public API:

```rust
pub const DEFAULT_SOURCES: &[(&str, &str, &str)]; // (id, display name, url)
// ids/urls:
// "ngosang-best"  "ngosang/trackerslist — best"   https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt
// "ngosang-all"   "ngosang/trackerslist — all"    https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all.txt
// "ngosang-udp"   "ngosang/trackerslist — UDP"    https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_udp.txt
// "ngosang-http"  "ngosang/trackerslist — HTTP"   https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_http.txt
// "xiu2-best"     "XIU2/TrackersListCollection — best" https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/best.txt
// "xiu2-all"      "XIU2/TrackersListCollection — all"  https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/all.txt
// "xiu2-http"     "XIU2/TrackersListCollection — http" https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/http.txt
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackerSource {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub builtin: bool,
    #[serde(default)] pub tracker_count: usize,
    #[serde(default)] pub last_error: Option<String>,
    #[serde(default)] pub last_updated_unix: Option<u64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TrackerRefresh {
    pub fetched_sources: usize,
    pub failed_sources: usize,
    pub total_trackers: usize,
    pub new_trackers_added: usize,
    pub errors: Vec<String>,
    pub duration_ms: u64,
}
#[derive(Clone, Debug)]
pub struct TrackerManager { /* sources, trackers, last_refresh_unix, http client */ }
impl TrackerManager {
    pub fn new() -> Self; // default sources enabled: best+all+udp+http from ngosang; xiu2 best+all+http? Sensible: enable ngosang-best, ngosang-all, xiu2-best; keep others disabled but present.
    pub fn with_sources(sources: Vec<TrackerSource>) -> Self;
    pub fn sources(&self) -> &[TrackerSource];
    pub fn trackers(&self) -> &[String];
    pub fn trackers_for_add(&self) -> Vec<String>; // all merged normalized trackers, deduped, order preserved
    pub fn host_counts(&self, top: usize) -> Vec<(String, usize)>; // tracker URL host counts, desc sort
    pub fn last_refresh_unix(&self) -> Option<u64>;
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool;
    pub fn add_source(&mut self, name: Option<&str>, url: &str) -> Result<TrackerSource, TrackerError>; // normalizes GitHub URLs, rejects non-github hosts unless http/https .txt/.list? Allow any http(s) raw text URL; name defaults to host/path
    pub fn remove_source(&mut self, id: &str) -> bool; // only non-builtin removable
    pub fn set_sources(&mut self, sources: Vec<TrackerSource>); // replace config, recompute from cache
    pub async fn refresh(&mut self, client: &reqwest::Client) -> TrackerRefresh; // fetch all enabled concurrently, update per-source counts/errors/timestamps, merge & dedup; keep old cache for failed source? set error, clear its trackers? Prefer clear failed source and report; overall trackers = union of successful sources from this refresh if any succeeded, otherwise keep previous cache.
    pub fn to_json(&self) -> String; // for app persistence (app persists sources + merged trackers cache)
    pub fn from_json(s: &str) -> Option<Self>;
    pub fn summary_for_ui(...) // optional
}
pub fn normalize_github_url(url: &str) -> Result<String, TrackerError>; // github.com/u/r/blob/branch/path -> raw.githubusercontent.com/u/r/branch/path; gist.github.com -> gist.githubusercontent.com raw; strips query/fragment; trims whitespace
pub fn parse_tracker_list(text: &str) -> Vec<String>; // parse plain text / markdown lists: accept one tracker per line or whitespace separated; strip markdown bullets/backticks/brackets/HTML tags; accept udp://, http://, https:// (also strip leading/trailing punctuation); drop comments (#, // lines that are not URLs), duplicates; validate URL has host; drop wss://, ws://, commented //tracker lines (careful: // is not a scheme here); support inline URLs inside markdown links [x](udp://...)
pub fn normalize_tracker_url(raw: &str) -> Option<String>;
pub fn tracker_host(url: &str) -> Option<String>;
#[derive(Debug, thiserror::Error)] pub enum TrackerError { ... }
```

Details:
- Verify default source URLs actually exist (HTTP 200) before finalizing; xiu2 `best.txt`, `all.txt`, `http.txt` at `XIU2/TrackersListCollection/master/`. ngosang has `trackers_best.txt` (yes). Test with curl early. If a URL 404s, adjust to a real one in the same repo and report.
- Normalize URLs for dedupe: lowercase scheme+host, trim trailing slash? Be careful not to break passkeys; only lowercase scheme/host and remove default ports, drop fragment. Dedupe case-insensitively on normalized URL.
- `refresh` should cap source body size (e.g. 4 MB per source) and support raw text; timeout ~15s per source. Use concurrent joins (`futures`/tokio join_all).
- Add source accepts GitHub blob URLs, raw URLs, gist raw. Reject non-http(s) schemes. Cap sources e.g. 20 and trackers per refresh e.g. 5000.
- Unit tests for GitHub URL normalization (blob→raw, raw unchanged, gist), markdown parsing, dedupe, host counts, add/remove source, persistence roundtrip. Network test optional (`#[ignore]` or env-gated) so `cargo test` works offline. `cargo check -p oxidbit-trackers` and tests must pass.

## Crate: oxidbit-torrent (agent: torrent)

Embedding of `librqbit = "=9.1.0"` (features default + persistence if needed) behind a UI-friendly service. Must use real rqbit engine; no fake torrent data.

Client identity contract: every engine start must set `SessionOptions.peer_id` to OxidBit's Azureus-style peer ID `-OX<version>-` plus 12 random bytes (currently `-OX0501-` for version `0.5.1`; `OX` is the OxidBit client code and the four version digits come from the crate version via `generate_azereus_style`), and set `SessionOptions.client_name_and_version` to `OxidBit/<version>` (`OxidBit/0.5.1`). This makes tracker announces, peer handshakes and the BEP 10 extended handshake `v` field identify OxidBit, not upstream rqbit. The engine HTTP client uses the same name as its User-Agent. DHT is not changed: `librqbit-dht` still builds the node ID (its `-rQ...` default for a fresh DHT store, or the ID saved in `dht.json`), and DHT messages carry no `OxidBit/...` name. Guard tests derive the expected prefix and name from `CARGO_PKG_VERSION`, check a random tail, and use a raw loopback TCP handshake to assert the OxidBit peer ID prefix plus the OxidBit name in the extended handshake.

Version contract: crate versions inherit the root `[workspace.package] version` with `version.workspace = true`. Bump only the root `Cargo.toml` version when releasing; the release workflow reads that same value for the tag.

Required public API:

```rust
#[derive(Clone, Debug)]
pub struct TorrentConfig {
    pub download_dir: PathBuf,
    pub state_dir: PathBuf,          // %APPDATA%\OxidBit\session (rqbit Json persistence lives here)
    pub listen_port: u16,            // default 51413
    pub download_limit_kib: u32,     // 0 = unlimited
    pub upload_limit_kib: u32,       // 0 = unlimited
    pub max_peers: Option<usize>,
    pub enable_dht: bool,
    pub enable_lsd: bool,
    pub ipv4_only: bool,             // default true
    pub pex_enabled: bool,           // default true; false sends no PEX and ignores incoming PEX (BEP 11)
}
impl Default for TorrentConfig { ... } // sane defaults, port 51413, dht true, lsd true, ipv4_only true, pex_enabled true
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TorrentState { Queued, Metadata, Initializing, Downloading, Seeding, Completed, Paused, Error }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TorrentCategory { Software, Media, Games, Uncategorized }
#[derive(Clone, Debug, Serialize)]
pub struct TorrentFileView { pub index: usize, pub name: String, pub length: u64, pub included: bool }
#[derive(Clone, Debug, Serialize)]
pub struct PeerCountry { pub code: String, pub name: String } // ISO 3166-1 alpha-2 code + English name
pub struct PeerView { pub address: String, pub client: Option<String>, pub country: Option<PeerCountry>, pub download_bps: u64, pub upload_bps: u64, pub downloaded: u64, pub uploaded: u64, pub progress: Option<f32>, pub is_seed: Option<bool> }
// Engine counters are from this client's side: download_bps/downloaded = rate/bytes fetched from the peer; upload_bps/uploaded = rate/bytes sent to the peer.
// progress: peer completion 0.0..=1.0 from the vendored librqbit peer snapshot, when known.
pub fn lookup_country(address: &str) -> Option<PeerCountry> // local DB-IP lookup for an IP or IP:port
// Peer completion and role: vendored librqbit `torrent_state/live/peer/stats/snapshot.rs` `PeerStats` exposes `progress: Option<f32>` and `is_seed: Option<bool>`. `PeerStats::from_peer(peer, total_pieces)` counts set bits in a live peer's bitfield over `0..total_pieces` (so byte-padding bits do not count), returns `Some(1.0)` / `Some(true)` for a full seed, returns `None` for an empty bitfield or non-live peer, and clamps progress to `0.0..=1.0`. `per_peer_stats_snapshot` passes the torrent's real piece count from `self.lengths.total_pieces()`. `build_peer_view` / `collect_peer_details` fill `progress` and `is_seed`; remote seeds show Role `Seed`, other peers show `Peer`, and the own row is built by `own_peer_ui` with `Some(t.progress.clamp(0.0, 1.0))`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum TrackerStateView { #[default] Idle, Announcing, Working, Error }
#[derive(Clone, Debug, Default, Serialize)]
pub struct TrackerView {
    pub url: String,
    pub state: TrackerStateView,
    pub last_attempt_unix: Option<u64>,
    pub last_success_unix: Option<u64>,
    pub next_announce_unix: Option<u64>,
    pub interval_secs: Option<u64>,
    pub seeds: Option<u32>,          // tracker-reported seeders / complete
    pub peers: Option<u32>,          // tracker-reported leechers / incomplete
    pub downloaded: Option<u64>,     // tracker-reported completed count (HTTP only, when present)
    pub peers_returned: Option<u32>, // peer addresses supplied in the last successful response
    pub last_error: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct TorrentView {
    pub id: usize,
    pub info_hash: String,
    pub name: String,
    pub category: TorrentCategory,   // derive from name/files: ISO/IMG/EXE/MSI/ZIP/RAR/7Z/software keywords -> Software; video/audio/comic/epub -> Media; game keywords (game, repack, fitgirl, dodi, steam, nsp, xci, switch, ps4...) -> Games; else Uncategorized
    pub state: TorrentState,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,       // bytes downloaded (progress bytes)
    pub uploaded_bytes: u64,
    pub progress: f32,               // 0.0..=1.0
    pub download_bps: u64,
    pub upload_bps: u64,
    pub seeds: u32,                  // connected seeds if available
    pub peers: u32,                  // connected peers if available
    pub eta_secs: Option<u64>,
    pub ratio: f64,
    pub save_path: String,
    pub piece_size: u64,
    pub total_pieces: u32,
    pub pieces_have: u32,
    pub trackers: Vec<String>,
    pub tracker_details: Vec<TrackerView>, // same URL order as trackers; live status/counts or Idle
    pub files: Vec<TorrentFileView>,
    pub peers_detail: Vec<PeerView>,
    pub pieces: Vec<u8>,             // piece map if cheaply available: 1 = have, 0 = missing; empty if not loaded. Cap/sample if huge? Keep up to 4096 entries sampled uniformly; app renders.
    pub error: Option<String>,
    pub added_unix: u64,
    pub sequential: bool,            // mirrored from the managed torrent; true requests pieces from the start of each file
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct SessionView {
    pub running: bool,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub total_downloaded: u64,
    pub total_uploaded: u64,
    pub dht_nodes: u32,
    pub listen_port: u16,
    pub download_limit_kib: u32,
    pub upload_limit_kib: u32,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct EngineSnapshot { pub session: SessionView, pub torrents: Vec<TorrentView> }
#[derive(Clone, Debug)]
pub enum AddSource { Magnet(String), TorrentBytes(Vec<u8>), TorrentUrl(String) }
#[derive(Clone, Debug, Default)]
pub struct AddOptions {
    pub save_path: Option<PathBuf>,
    pub trackers: Vec<String>,       // extra trackers merged into this torrent (from GitHub lists)
    pub paused: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MagnetInfo {
    pub display_name: Option<String>,
    pub trackers: Vec<String>,
    pub web_seeds: Vec<String>,
    pub exact_sources: Vec<String>,
    pub acceptable_sources: Vec<String>,
}
pub fn parse_magnet_info(raw: &str) -> MagnetInfo; // never fails; missing or bad fields give empty values
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentMetaFile { pub path: String, pub length: u64 }
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TorrentMetaSummary {
    pub name: String,
    pub files: Vec<TorrentMetaFile>,
    pub trackers: Vec<String>,
    pub web_seeds: Vec<String>,
}
impl TorrentMetaSummary { pub fn total_bytes(&self) -> u64; }
pub fn parse_torrent_summary(bytes: &[u8]) -> Result<TorrentMetaSummary, String>;
#[derive(Clone, Debug)]
pub struct InspectedTorrent {
    pub summary: TorrentMetaSummary,   // files, trackers, web seeds, name
    pub torrent_bytes: Vec<u8>,        // raw .torrent bytes, reused by add
}
#[derive(Debug, thiserror::Error)] pub enum TorrentError { ... }

pub struct TorrentManager { /* Send + Sync */ }
impl TorrentManager {
    pub fn new(config: TorrentConfig) -> Self;
    pub fn config(&self) -> TorrentConfig;
    pub fn is_running(&self) -> bool;
    pub async fn start(&self) -> Result<(), TorrentError>; // idempotent; builds session with persistence + fastresume + trackers? (extra trackers per add)
    pub async fn stop(&self); // close session & network completely; safe if not running; keep state for restart
    pub async fn add(&self, source: AddSource, opts: AddOptions) -> Result<usize, TorrentError>; // error if engine stopped; magnet resolution may await (caller handles pending row); overwrite=true
    pub async fn inspect(&self, source: AddSource, extra_trackers: Vec<String>) -> Result<InspectedTorrent, TorrentError>; // resolves metadata only (URL fetch, local bytes parse, or magnet list-only resolution); adds no torrent and downloads no payload bytes; extra trackers apply to magnet resolution only
    pub async fn snapshot(&self) -> EngineSnapshot; // non-blocking estimate; all torrents, stats, live speeds, ETA, peers counts, files names, trackers, piece map (sampled <= 4096)
    pub async fn pause(&self, id: usize) -> Result<(), TorrentError>;
    pub async fn resume(&self, id: usize) -> Result<(), TorrentError>;
    pub async fn pause_all(&self) -> Result<(), TorrentError>;
    pub async fn resume_all(&self) -> Result<(), TorrentError>;
    pub async fn remove(&self, id: usize, delete_files: bool) -> Result<(), TorrentError>;
    pub fn set_limits(&self, download_limit_kib: u32, upload_limit_kib: u32) -> Result<(), TorrentError>; // hot-update if librqbit supports; otherwise return Unsupported and app applies on engine restart
    pub fn info_hash_to_id(&self, hash: &str) -> Option<usize>;
    pub fn set_sequential(&self, id: usize, sequential: bool) -> Result<(), TorrentError>; // per-torrent sequential piece order; survives pause/resume and is restored by the app
    pub fn reannounce_trackers(&self, id: usize, tracker: Option<&str>) -> Result<usize, TorrentError>; // immediate announce for one tracker URL or all active trackers; 0 when none active (e.g. paused) or unknown URL
}
```

Important implementation notes:
- Inspect `%USERPROFILE%\.cargo\registry\src\*\librqbit-9.1.0` after first `cargo fetch`/`cargo check` (source is there) and use the real API. `SessionOptions` in 9.1.0: dht, listen, connect/peer opts, persistence (`SessionPersistenceConfig::Json { folder }`), fastresume, trackers, peer_limit, ipv4_only, disable_local_service_discovery, ratelimits (`LimitsConfig`), bind_device_name (unsupported on Windows, leave None). `Session::new_with_opts`, `session.add_torrent(AddTorrent::Url(...) | TorrentFileBytes(...), Some(AddTorrentOptions { paused, overwrite: true, output_folder, trackers, ... }))`. Use `librqbit::Api` helpers (`api_torrent_list_ext`, `api_stats_v1`, `api_torrent_details`, `api_dump_haves`, `api_peer_stats`, `api_torrent_action_pause/start/forget/delete`, `api_dht_stats`, `api_session_stats`) where useful. Check exact `TorrentStats`, `LiveStats`, `PeerStatsSnapshot` fields in the installed source.
- `start()`: create `state_dir`, build SessionOptions with Json persistence in `state_dir`, fastresume true, listen TCP on `0.0.0.0:<port>` (and/or dualstack as API allows), DHT if enabled, LSD if enabled, limits, ipv4_only. Persisted torrents restore automatically: verify this in source; if restored torrents need save path, rqbit persists output_folder. Ensure restored active torrents resume; if paused stays paused.
- `stop()`: pause all, then `session.stop().await` (check exact name: `stop`/`shutdown`/cancel token) and drop Arc. Must close TCP/UDP listener and DHT so nothing leaks when the VPN gate closes. Restart via `start()` must work. No stale session deadlock. Use `tokio::sync::Mutex`/`RwLock` carefully; snapshot must not block event loop for long.
- Port conflicts: if 51413 is busy, surface a clear error including the port; app can let user change port.
- Extra trackers: pass `AddOptions.trackers` into rqbit `AddTorrentOptions.trackers` for new torrents. Persist our own tracker metadata keyed by info_hash in memory so `TorrentView.trackers` shows them after resolution; on restart, show persisted tracker list if handle's trackers are not public.
- Save path: multi-file torrents: rqbit may create subfolder by default when output_folder None; if we pass explicit output_folder, it saves directly under it by name? Check behavior: passing `output_folder` directly sets output folder; for multi-file, files contain the torrent name as root? rqbit container's file names include root folder (probably). To keep it clean, use `output_folder: Some(save_path or download_dir)`. Test locally with a generated small torrent to confirm files land under `<download_dir>/<torrent name>/...`. Do not use `sub_folder` together with `output_folder`.
- State mapping: Initializing -> Initializing; Live with progress < 1.0 and downloading -> Downloading; Live progress >= 1.0 and uploading -> Seeding; paused -> Paused (if progress complete -> Completed? UI filters: Completed = progress>=1.0 and paused or complete; Seeding = live complete. Use Paused when paused; Completed only if paused + complete? For simplicity: paused => Paused; live complete => Seeding; Finished state => Completed.) Avoid showing "Error" for non-error. If metadata not loaded name = "Resolving magnet…" with info_hash.
- Stats: total_bytes = stats.total_bytes, progress_bytes = stats.progress_bytes, downloaded/uploaded from stats. Session, torrent and per-peer speeds are computed in `oxidbit-torrent` from the engine's cumulative byte counters with `RateWindow` (sliding 3 s average, 250 ms minimum elapsed, 100 ms minimum sample gap, at most 64 samples; restart on a counter decrease, and reset when a torrent is not live or the engine stops). librqbit's short-window speed estimators are not used, so speeds decay smoothly instead of blinking to zero. ratio = uploaded/downloaded (0 if downloaded 0); ETA = (total - downloaded)/down_bps when downloading and down_bps > 0; seeds/peers from peer stats or live stats; choose robustly. Do not panic on missing metadata/live.
- Peers: cap to 100 rows sorted by downloaded + uploaded bytes (busiest first) then address, so a peer that is being uploaded to is at the top; per-peer `download_bps`/`upload_bps` come from `RateWindow`s keyed by peer address and rates for peers that leave the live snapshot are dropped. Use real peer stats fields. `PeerView` keeps counters from this client's side; `peer_to_ui` swaps rates and totals for remote `PeerUi` rows so the Peers tab shows each other user's own download (our upload to it) and upload (our download from it), while `own_peer_ui` keeps our own counters. Pieces: `api_dump_haves` returns a bitvec and total; if > 4096, sample indices uniformly to 4096 and mark have accordingly. Files: from details; date/time fields ignore. `save_path` from handle shared options or details output_folder; join torrent name if appropriate? Show the actual output folder path rqbit uses.
- Category heuristic as specified; test it.
- `set_limits`: librqbit `Limits` might allow runtime updates (`session.ratelimits` public). Inspect and implement if possible; otherwise return `TorrentError::Unsupported`; don't lie. For hot update, use the same `LimitsConfig` structure and methods.
- Tests: unit tests for category, ETA/ratio/format helpers. Add an env-gated or normal integration test that starts manager on a random free port with temp dirs, adds a generated tiny `.torrent` (create via librqbit `create_and_serve_torrent` or construct with a known `librqbit_core` helper) or at minimum start/stop/snapshot works, then stop. Do not require external internet for tests. Do not download copyrighted content. `cargo check -p oxidbit-torrent` and `cargo test -p oxidbit-torrent` must pass. If dependency compilation has issues, resolve within your crate.
- Performance: rqbit is the engine; do not throttle polling loops inside it. Snapshot should be cheap enough for 2 Hz. For GUI detail we embed files/peers/pieces in TorrentView; cap sizes.

### Tracker announce status and reannounce

Vendored tracker client: `vendor/librqbit-tracker-comms` is `librqbit-tracker-comms` 9.1.0 (Apache-2.0), linked from `vendor/librqbit/Cargo.toml` as `[dependencies.tracker_comms] path = "../librqbit-tracker-comms"` with `package = "librqbit-tracker-comms"`. Do not edit registry sources.
- `TrackerAnnounceState { Idle, Announcing, Ok, Error }`.
- `TrackerStatusSnapshot { url, state, last_attempt_unix, last_success_unix, next_announce_unix, interval_secs, seeds, peers, downloaded, peers_returned, last_error }`. `snapshot()` is sorted by URL. `seeds` = tracker-reported seeders/complete; `peers` = leechers/incomplete; `downloaded` = optional HTTP completed/downloaded count; `peers_returned` = number of peer addresses in the last successful response. HTTP `complete` and `incomplete` fields are optional: an omitted field stays `None` (shown as `—`) and is never coerced to `0`. A success sets state Ok, last_success, next_announce = now + interval, interval_secs, counts and returned count, and clears last_error. An error sets state Error, last_error and next_announce = retry time, clears interval_secs, and keeps the last known counts. A request in flight sets state Announcing, last_attempt = now and next_announce = None.
- `TrackerCommsMonitor` is shared per torrent and survives pause/resume. `snapshot()` returns the sorted statuses. Each announce loop calls `activate(url)` after subscribing; an RAII `ActiveTrackerGuard` marks that loop as running and removes the URL when the loop ends. `reannounce(Option<&str>)` broadcasts an immediate announce to one exact URL or all active trackers and returns the number of running matching loops (not every configured status entry); it returns 0 when no tracker loop is running (for example a paused torrent) or the target is inactive. `TrackerComms::start` skips unsupported schemes and UDP URLs without an explicit host and port, resets the status map to Idle entries for the remaining http/https/udp URLs, clears the active set under a new generation, and passes one monitor through `Session` into `ManagedTorrentShared`; stale guards from an earlier generation cannot remove a URL newly activated on unpause, and `make_peer_rx_managed_torrent` reuses the monitor. `TrackerCommsMonitor::stop()` clears the active set and statuses under a new generation; librqbit calls it from the torrent pause path (live and initializing) so a paused torrent has no stale statuses or active loops, and `ManagedTorrent::reannounce_trackers` returns 0 while paused.
- Automatic timers: HTTP uses `force_tracker_interval` or the tracker's `min_interval`/`interval`; a zero result falls back to 1800s. Failed HTTP announces retry 10s doubling to 600s. UDP uses `force_tracker_interval` or the returned interval with a 5s minimum; failed UDP announces retry 30s doubling to 600s; UDP DNS failures retry 5s doubling to 60s. A manual reannounce wakes the wait/backoff immediately, announces now, resets that backoff and then resumes the normal timer. HTTP parses `complete`, `incomplete`, optional `downloaded` and counts returned peer addresses; UDP records seeders, leechers and returned addresses. Dual-stack UDP races the IPv4 and IPv6 announce: the first success is used at once and only a failure waits for the other family, so a dead family does not delay a working announce.
- Announce events (HTTP and UDP share `AnnounceEventState` in `tracker_comms.rs`): `started` is sent on the first successful announce only. If the torrent was incomplete when its tracker loop started, one `completed` is sent after it finishes and is retried until accepted; later periodic and manual announces send no event. A torrent already complete when the loop starts (a resumed seed) sends `started` with `left=0` and never `completed`. `TrackerCommsMonitor::notify_completed()` broadcasts a wake-up to every running loop without counting as a manual reannounce; librqbit calls it from `TorrentStateLive::on_piece_completed` so `completed` is sent promptly, not after the tracker interval.
- Tracker reply robustness (OxidBit patch): HTTP `TrackerResponse` treats `peers` and `interval` as optional (`#[serde(default)]`), so a successful reply that omits `peers` (no IPv4 peers) or carries only `peers6` parses as an empty IPv4 peer list instead of failing with `missing field 'peers'`. UDP requests resend the same packet and transaction id every 4s for up to 15s (4 tries) before failing; the timeout error names the tracker address, the request kind (`connect` or `announce`) and the try count.
- Seeding after completion: a live finished torrent keeps its tracker loops, peer adder and upload tasks. In `TorrentStateLive::on_peer_died`, failed outgoing peers keep the bounded backoff retry after the torrent finishes; deliberate `Error::Disconnect` (for example another full seed) and incoming peers are not requeued. New tracker-supplied peers are still queued.
- librqbit exposes `ManagedTorrent::tracker_statuses() -> Vec<TrackerStatusSnapshot>` and `ManagedTorrent::reannounce_trackers(Option<&str>) -> usize`, and re-exports `TrackerAnnounceState`, `TrackerCommsMonitor` and `TrackerStatusSnapshot`.
- oxidbit-torrent: `build_tracker_details(trackers, statuses, live)` keeps the exact `trackers` URL order. Only a live torrent (`stats.live.is_some()`) uses engine snapshots; non-live torrents and URLs without a snapshot entry are `Idle` with all other fields unset, so stale counts never appear after pause. `TorrentManager::reannounce_trackers` returns `NotRunning`/`NotFound` or the matched active count.
- Backend: `torrent_to_ui` maps `TrackerStateView` to `TrackerStatusUi` and copies every field into `TrackerUi`. `held_view` resets `tracker_details` to Idle rows for the same URLs and clears counts. `UiAction::ReannounceTrackers { ids, tracker }` calls the manager for each id and refreshes the engine view. Notices: stopped engine warning (the engine-starting notice), error notice if any id fails, `That tracker is not active. Resume the torrent and try again.` when a specific tracker has no active loop, `No active tracker announces. Resume the torrent and try again.` when nothing matched, and Info `Reannounce requested for 1 tracker.` or `Reannounce requested for N trackers.`.
- Tests: vendor tracker-comms unit tests (16 passed, 1 ignored; includes the 4 tracker-status monitor tests for missing receivers, target matching, active-loop counting/stale guards, status transitions and completion wake-up, 2 announce-event tests for `started`/`completed` once and resumed seeds, a missing-count parse assertion, optional `peers`/`peers6`-only/missing-`interval` response parsing, a UDP retransmit-until-reply test, a timeout-message test, and 3 dual-stack race tests for first-success-wins, fallback to the other family and both-errors reporting), live loopback HTTP tracker engine tests (Working counts, targeted/all reannounce, auto timer, 503 error with manual recovery, two-tracker targeted reannounce, omitted counts staying `None`, paused Idle reset), three live loopback seeding tests (`completed_torrent_reannounces_and_seeds_new_leecher`: one `started`, one `completed` with `left=0`, continued timer announces, new leecher finds and downloads from the completed target; `completed_seeder_retries_failed_outgoing_peer`: finished seed retries a failed outgoing tracker peer and never sends `completed` when already complete at start; `udp_tracker_sends_completed_once_and_keeps_announcing`: the same one-time events, prompt completion and timer announces through a loopback UDP tracker whose peer list is used to find the source), backend mapping/held-view/action tests, and GUI helper/layout plus pointer-click tests.

## Crate: oxidbit-platform (agent: platform)

Windows platform integration. Required public API:

```rust
pub fn config_dir() -> PathBuf;        // %APPDATA%\OxidBit (create on demand by caller or functions)
pub fn data_dir() -> PathBuf;          // %LOCALAPPDATA%\OxidBit
pub fn default_download_dir() -> PathBuf; // %USERPROFILE%\Downloads\OxidBit
pub fn is_elevated() -> bool;
pub fn ensure_dir(path: &Path) -> std::io::Result<()>;

pub fn register_magnet_protocol(exe_path: &Path) -> Result<(), PlatformError>;   // HKCU\Software\Classes\magnet -> URL Protocol, shell\open\command "\"exe\" \"%1\"" + DefaultIcon
pub fn unregister_magnet_protocol() -> Result<(), PlatformError>;
pub fn is_magnet_protocol_registered(exe_path: Option<&Path>) -> bool;
pub fn register_torrent_file(exe_path: &Path) -> Result<(), PlatformError>;      // HKCU\Software\Classes\.torrent -> OxidBit.torrent + OpenWithProgids value + ProgID
pub fn unregister_torrent_file() -> Result<(), PlatformError>;
pub fn is_torrent_file_registered(exe_path: Option<&Path>) -> bool;
pub fn pick_file(patterns: &[(&str, &[&str])], title: &str) -> Option<PathBuf>;   // native Windows file dialog (rfd); called from backend thread
pub fn pick_folder(title: &str) -> Option<PathBuf>;
pub fn open_in_explorer(path: &Path) -> Result<(), PlatformError>; // explorer.exe "<path>" (select file if file)
pub fn open_url(url: &str) -> Result<(), PlatformError>;          // ShellExecute/rundll32/cmd start-safe; only http/https
pub fn detect_nordvpn_app() -> Option<PathBuf>;                   // e.g. C:\Program Files\NordVPN\NordVPN.exe if exists
pub fn launch_nordvpn_app() -> Result<(), PlatformError>;
pub fn extract_magnet_links(args: &[String]) -> Vec<String>;      // args or quoted strings; accepts magnet:?..., bare 40-hex/32-base32 info hashes? only magnet: URIs; trim quotes; ignore flags
pub fn format_bytes(bytes: u64) -> String; // "1.33 GiB"
pub fn format_speed(bps: u64) -> String;   // "10.0 MiB/s"
pub fn format_eta(secs: Option<u64>) -> String; // "1m 6s", "∞"
pub fn format_ratio(r: f64) -> String;     // "0.42"

pub struct SingleInstance { /* listener + token + mutex */ }
pub enum InstanceRole {
    Primary(SingleInstance),
    Forwarded, // args sent to existing instance
}
impl SingleInstance {
    pub fn acquire_or_forward() -> std::io::Result<InstanceRole>; // takes the GUI named mutex and binds 127.0.0.1:47823; second launch forwards and returns Forwarded; otherwise Primary
    pub fn take_activation_request(&self) -> bool; // true once per accepted second-launch forward; clears the request
    pub fn poll_forwarded(&self) -> Vec<String>; // non-blocking, returns magnet links and torrent paths received since last poll; keep listener thread alive
}

pub fn set_start_with_windows(enabled: bool) -> Result<(), PlatformError>; // Windows: HKCU\Software\Microsoft\Windows\CurrentVersion\Run value OxidBit = quoted current exe; other platforms Unsupported

/// Notification-area icon (Windows Shell_NotifyIconW, Linux StatusNotifierItem + dbusmenu via zbus, macOS NSStatusItem). Other targets return PlatformError::Unsupported.
pub struct TrayOptions {
    pub tooltip: String,              // hover text; cut to 127 UTF-16 units on Windows
    pub status: String,               // one-line disabled status item above the menu actions
    pub show_label: String,           // Show OxidBit
    pub pause_label: String,          // Pause all
    pub resume_label: String,         // Resume all
    pub open_downloads_label: String, // Open download folder
    pub exit_label: String,           // Exit OxidBit
    pub on_show: Box<dyn Fn() + Send + Sync>,
    pub on_pause_all: Box<dyn Fn() + Send + Sync>,
    pub on_resume_all: Box<dyn Fn() + Send + Sync>,
    pub on_open_downloads: Box<dyn Fn() + Send + Sync>,
    pub on_exit: Box<dyn Fn() + Send + Sync>,
}
pub struct TrayIcon { /* per-platform tray backend; dropping removes the icon */ }
impl TrayIcon {
    pub fn spawn(options: TrayOptions) -> Result<Self, PlatformError>;
    pub fn set_tooltip(&self, tooltip: &str);   // live tooltip update
    pub fn set_status(&self, status: &str);     // live menu status update
    pub fn notify(&self, title: &str, body: &str) -> bool; // balloon/toast or best-effort desktop notification; true when delivered or queued (Windows accepted by Shell_NotifyIconW, Linux queued to the live tray thread, macOS queued to the main queue); false on unsupported platforms, a failed Windows call or a stopped Linux tray thread
    pub fn set_visible(&self, visible: bool);   // add/remove icon; TaskbarCreated only re-adds when visible
}
```

- Use `winreg` (HKCU only) for registry; never HKLM (no admin needed). Registering a protocol handler must not modify anything outside HKCU classes. Do not auto-register; app calls on user action. Tests must not modify the real registry or files outside temp dirs; test only pure helpers (magnet extraction, formatting, URL validation) and temp file behaviors.
- `pick_file`/`pick_folder` use `rfd` synchronously (blocking is okay; app calls from blocking task). Patterns for .torrent `("Torrent files", &["torrent"])`, WireGuard `("WireGuard config", &["conf"])`.
- Single instance: only one GUI copy may run. On Windows, take a machine-wide named mutex `Global\OxidBit.SingleInstance` with Win32 `CreateMutexW` (race-safe: the creator owns it). Call `SetLastError(0)` immediately before `CreateMutexW` and then check `ERROR_ALREADY_EXISTS`, so a stale last-error value cannot misread a new mutex as existing. If Windows denies access (access denied or privilege not held), try to forward to a running instance, then fall back to the session-local mutex `Local\OxidBit.SingleInstance`. If exclusivity cannot be confirmed, `acquire_or_forward` returns `Err` and `main.rs` exits with code 1 instead of starting a second GUI. `--help`, `--version`, `--check-vpn` and `--smoke` are handled before the GUI guard and do not take the mutex.
- Forwarding: TCP listener on 127.0.0.1:47823, line protocol with an `OXIDBIT-FORWARD/1` hello and `OXIDBIT-READY/1` welcome; accept forwarded `magnet:` links and existing `.torrent` file paths (cap 64 KB total/line; ignore anything else). Non-blocking polling. A second launch sends the hello and inputs and requests the primary window to restore and come to the front (best-effort `SetForegroundWindow` on the unowned OxidBit window), then returns `Forwarded` and exits with code 0. The primary records an activation request for every accepted forward; `take_activation_request()` returns it once and clears it, and the app uses it to restore a hidden tray window. If the listener does not answer the handshake during a bind failure, check for another `oxidbit.exe` top-level window (older build): if found, treat it as the running primary and return `Forwarded`; if none is found, the port is held by an unrelated process, so continue as `Primary` with the mutex held and no forwarding listener. A second launch whose mutex is already held and whose forward fails returns an error and never starts a second GUI. Tests cover forwarding magnets and `.torrent` paths, the hello/welcome handshake, unrelated-listener startup, legacy-predicate forwarding, named mutex exclusivity and release on drop, stale last-error handling before `CreateMutexW`, second-launch forwarding with the primary holding the mutex, and session-local fallback when the global mutex is denied; `single_instance_reports_activation_requests_once` covers the activation request.
- Tray icon (`tray.rs`): Windows uses `windows-sys` `Shell_NotifyIconW` with a hidden top-level window and its own message-loop thread, the executable icon (`ExtractIconExW`, fallback `LoadIconW(IDI_APPLICATION)`) and a right-click popup menu with a disabled one-line status item, separator, Show, Pause all, Resume all, Open download folder, separator and Exit. Left-click, double-click and the Show item call `on_show`; the other items call their matching callbacks. `set_tooltip` updates `szTip` with NIM_MODIFY/NIF_TIP; `set_status` stores a wide status string that the next menu open reads; `notify` sends NIM_MODIFY with NIF_INFO (title 63/body 255 UTF-16 units, skipped while hidden); `set_visible` adds or removes the icon and `WM_TASKBARCREATED` re-adds the icon only while visible; dropping `TrayIcon` posts `WM_CANCELMODE` (to close an open popup menu) and `WM_CLOSE`, then joins the thread so the icon is removed. Linux (`tray_linux.rs`, Linux-only `zbus` 5 dependency) registers a StatusNotifierItem on the session bus with a `com.canonical.dbusmenu` menu, a revision bumped on every status change with `LayoutUpdated`, ToolTip PropertiesChanged plus `NewToolTip`, Status PropertiesChanged plus `NewStatus`, embedded OxidBit icon pixmaps (16x16, 24x24 and 32x32 ARGB32 bytes resized from `assets/oxidbit-icon.png`; `IconName` is empty so hosts use `IconPixmap`), best-effort `org.freedesktop.Notifications` notify and Status toggling for visibility; `spawn` returns an error when the session bus, bus name or `RegisterStatusNotifierItem` call fails (for example stock GNOME without a StatusNotifierWatcher), so the app falls back to taskbar minimize and close-to-exit instead of hiding with no icon. macOS (`tray_macos.rs`) uses `NSStatusItem`/`NSMenu` through Objective-C runtime FFI with main-queue dispatch for updates, tooltips, visibility and best-effort `NSUserNotification`; the status item is retained after `statusItemWithLength:` and released on teardown. Both non-Windows backends are type-checked by cross-target `cargo check` only and have no live run; other OSes return `PlatformError::Unsupported` so the caller keeps taskbar minimize and close-to-exit. Unit tests cover the tooltip UTF-16 fill/truncation, notification title/body truncation, distinct menu command ids and the single-instance activation request; the popup menu and notifications themselves are not unit-tested.
- Start with Windows (`startup.rs`): `set_start_with_windows(enabled)` writes or removes only the `OxidBit` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, set to the quoted path of the running executable (`startup_command`). Disabling ignores a missing key/value and never touches other startup entries; other platforms return `PlatformError::Unsupported`. Tests cover command quoting and the value name, and must never touch the real registry.
- Also create scripts owned by you: `scripts/register-magnet.ps1` (HKCU registration for current exe path arg), `scripts/unregister-magnet.ps1`, `scripts/build-release.ps1` (cargo build --release, copy exe+dll? wintun embedded so just exe, print path), `scripts/run-dev.ps1`. Keep them simple, safe, idempotent. Do not run registry scripts against the real system. 
- `cargo check -p oxidbit-platform` and `cargo test -p oxidbit-platform` must pass.

## Crate: oxidbit-gui (agent: gui)

Native egui/eframe desktop UI. ONLY this crate. No dependency on other oxidbit crates. Use `eframe = "0.38.1"`, `egui = "0.38.1"`, optional `egui_extras = "0.38"`, `image` (png) for demo screenshot, `serde` not required. Build a polished dark UI that closely matches the mockup (slate `#0f1117`/`#161b22` with rust `#f74c00` primary accent, dodger blue `#1e90ff` secondary, emerald/amber/red statuses; dense professional layout, not default egui look).

**Exact public API** (crate root `oxidbit_gui`):

```rust
pub const APP_NAME: &str = "OxidBit";
#[derive(Clone, Debug, Default)]
pub struct UiModel {
    pub version: String,
    pub vpn: VpnUi,
    pub torrents: Vec<TorrentUi>,
    pub pending: Vec<PendingUi>,
    pub session: SessionUi,
    pub speed_history: Vec<SpeedPoint>, // newest last, up to 120
    pub trackers: TrackersUi,
    pub settings: SettingsUi,
    pub platform: PlatformUi,
    pub update: UpdateUi,
    pub notices: Vec<NoticeUi>,
    pub settings_rev: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatusUi { #[default] Idle, Checking, UpToDate, Available, Downloading, ReadyToInstall, Installing, Error }
impl UpdateStatusUi { pub fn label(self) -> &'static str; }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateUi {
    pub current_version: String,
    pub status: UpdateStatusUi,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub notes: String,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub downloaded_bytes: u64,
    pub progress: f32,
    pub error: Option<String>,
    pub last_checked_unix: Option<u64>,
    pub installer_ready: bool,
    pub exit_requested: bool, // true after installer launch; UI must close so backend can shut down
}
impl UpdateUi {
    pub fn can_check(&self) -> bool;
    pub fn can_download(&self) -> bool;
    pub fn can_install(&self) -> bool;
    pub fn is_busy(&self) -> bool;
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VpnModeUi { #[default] Direct, NordApp, BuiltIn }
#[derive(Clone, Debug, Default)]
pub struct VpnUi {
    pub mode: VpnModeUi,
    pub gate_open: bool,
    pub checking: bool,
    pub adapter_name: Option<String>,
    pub adapter_ip: Option<String>,
    pub default_route_via_vpn: bool,
    pub exit_ip: Option<String>,
    pub exit_org: Option<String>,
    pub exit_country: Option<String>,
    pub exit_asn: Option<String>,
    pub wireguard_connected: bool,
    pub wireguard_busy: bool,
    pub wireguard_config_path: Option<String>,
    pub wireguard_summary: Option<String>,
    pub last_checked_unix: Option<u64>,
    pub checks: Vec<VpnCheckUi>,
    pub blockers: Vec<String>,
    pub leak_guard_armed: bool,       // true when engine is held stopped by closed gate
    pub nord_app_installed: bool,
    pub is_admin: bool,
    pub external_ip: Option<String>,             // status bar and VPN tab IP (verified exit IP, direct baseline, or direct-mode public IP)
    pub external_ip_source: ExternalIpSourceUi,  // Unknown | Vpn | Direct
}
#[derive(Clone, Debug, Default)]
pub struct VpnCheckUi { pub label: String, pub ok: Option<bool>, pub detail: String } // None = pending/unknown
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PeerEncryptionUi { Off, #[default] On, Forced }
#[derive(Clone, Debug, Default)]
pub struct SettingsUi {
    pub download_dir: String,
    pub listen_port: u16,
    pub download_limit_kib: u32,
    pub upload_limit_kib: u32,
    pub max_peers_per_torrent: u32,
    pub dht_enabled: bool,
    pub lsd_enabled: bool,
    pub ipv4_only: bool,
    pub tracker_refresh_hours: u32,
    pub peer_encryption: PeerEncryptionUi, // Off | On (prefer) | Forced (require)
    pub start_minimized: bool,
    pub minimize_to_tray: bool,          // Windows: Minimize hides in the tray instead of the taskbar
    pub close_to_tray: bool,             // Windows: Close hides in the tray instead of exiting
    pub magnet_handler_registered: bool, // both handlers registered
    pub show_external_ip: bool,          // show the status bar external IP chip
    pub show_health_column: bool,        // Torrent Health column in the transfers table (saved in settings.json)
    pub pex_enabled: bool,               // peer exchange (BEP 11); engine restart applies changes
    pub move_completed_enabled: bool,    // move finished torrent data to move_completed_dir
    pub move_completed_dir: String,
    pub extract_completed_enabled: bool, // extract .zip/.tar/.tar.gz/.gz archives after completion
    pub language: LanguageUi,            // default English; main-window interface language
}
#[derive(Clone, Debug, Default)]
pub struct PlatformUi { pub is_admin: bool, pub magnet_handler_registered: bool, pub torrent_handler_registered: bool }
#[derive(Clone, Debug, Default)]
pub struct SessionUi {
    pub engine_running: bool,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub total_downloaded: u64,
    pub total_uploaded: u64,
    pub dht_nodes: u32,
    pub listen_port: u16,
    pub workers: u32,
    pub cpu_percent: f32,
    pub ram_mb: f32,
    pub disk_mb_s: f32,
    pub port_forwarding: String,
    pub listen_status: String,
}
#[derive(Clone, Debug, Default)]
pub struct SpeedPoint { pub down_bps: u64, pub up_bps: u64 }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TorrentStateUi { #[default] Queued, Metadata, Initializing, Downloading, Seeding, Completed, Paused, Error }
impl TorrentStateUi { pub fn can_resume(self) -> bool } // Paused, Completed, Error (Completed resumes to seeding)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CategoryUi { #[default] Uncategorized, Software, Media, Games }
#[derive(Clone, Debug, Default)]
pub struct TorrentUi {
    pub id: usize,
    pub info_hash: String,
    pub name: String,
    pub category: CategoryUi,
    pub state: TorrentStateUi,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub uploaded_bytes: u64,
    pub progress: f32,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub seeds: u32,
    pub peers: u32,
    pub eta_secs: Option<u64>,
    pub ratio: f64,
    pub save_path: String,
    pub piece_size: u64,
    pub total_pieces: u32,
    pub pieces_have: u32,
    pub trackers: Vec<String>,
    pub tracker_details: Vec<TrackerUi>,
    pub files: Vec<FileUi>,
    pub self_peer: Option<PeerUi>,   // own row while the engine runs; shown first and marked You
    pub peers_detail: Vec<PeerUi>,
    pub pieces: Vec<u8>,
    pub error: Option<String>,
    pub added_unix: u64,
    pub sequential: bool,
    pub label: String,               // custom label; empty when none
}
#[derive(Clone, Debug, Default)]
pub struct FileUi { pub index: usize, pub name: String, pub length: u64, pub included: bool }
#[derive(Clone, Debug, Default)]
pub struct PeerCountryUi { pub code: String, pub name: String }
pub struct PeerUi { pub address: String, pub client: Option<String>, pub country: Option<PeerCountryUi>, pub download_bps: u64, pub upload_bps: u64, pub downloaded: u64, pub uploaded: u64, pub progress: Option<f32>, pub is_seed: Option<bool> }
// Remote rows show the other user's own download/upload rates and totals; the own row shows our own values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackerStatusUi { #[default] Idle, Announcing, Working, Error }
#[derive(Clone, Debug, Default)]
pub struct TrackerUi {
    pub url: String,
    pub status: TrackerStatusUi,
    pub last_attempt_unix: Option<u64>,
    pub last_success_unix: Option<u64>,
    pub next_announce_unix: Option<u64>,
    pub interval_secs: Option<u64>,
    pub seeds: Option<u32>,
    pub peers: Option<u32>,
    pub downloaded: Option<u64>,
    pub peers_returned: Option<u32>,
    pub last_error: Option<String>,
}
// Peer `% DONE` formatting (`crates/oxidbit-gui/src/transfers.rs::format_peer_done(progress, is_seed)`): a seed (`is_seed == Some(true)`) shows `100%`; None or non-finite progress shows `—`; otherwise clamp to 0.0..=1.0, show `100%` only at exactly 1.0, and show one decimal for partial peers capped at `99.9%` so a non-seed never rounds up to `100%` (for example 0.9995 with `is_seed == Some(false)` shows `99.9%`). The column sits between CLIENT and DOWN with right-aligned header and values. The nine column widths sum to 1.0 (0.195, 0.155, 0.14, 0.075, 0.08, 0.08, 0.085, 0.085, 0.105) and fit the 1180 px minimum window. The own row shows the current torrent's progress (`is_seed` is None; an exact 1.0 shows `100%`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingSafetyUi {
    pub headline: String,             // one-line reason the torrent was held
    pub origin: String,               // local file, URL or magnet display summary
    pub torrent_name: String,
    pub file_summary: String,         // file count, total size and extensions
    pub files: Vec<String>,           // up to 6 listed files with sizes
    pub findings: Vec<String>,        // up to 8 warnings
    pub source_host: Option<String>,
    pub tracker_hosts: Vec<String>,
    pub web_seed_hosts: Vec<String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingUi {
    pub id: u64,
    pub label: String,
    pub state: String,                // includes "Checking safety…", "Needs review", "Adding torrent…"
    pub error: Option<String>,
    pub needs_review: bool,           // true while held for the safety dialog
    pub safety: Option<PendingSafetyUi>, // Some only while needs_review is true
}
#[derive(Clone, Debug, Default)]
pub struct TrackersUi {
    pub sources: Vec<TrackerSourceUi>,
    pub total_trackers: usize,
    pub host_counts: Vec<HostCountUi>,
    pub last_refresh_unix: Option<u64>,
    pub refreshing: bool,
    pub next_refresh_unix: Option<u64>,
    pub auto_refresh_hours: u32,
}
#[derive(Clone, Debug, Default)]
pub struct TrackerSourceUi { pub id: String, pub name: String, pub url: String, pub enabled: bool, pub builtin: bool, pub tracker_count: usize, pub status: String, pub last_updated_unix: Option<u64> }
#[derive(Clone, Debug, Default)]
pub struct HostCountUi { pub host: String, pub count: usize }
#[derive(Clone, Debug, Default)]
pub struct NoticeUi { pub id: u64, pub level: NoticeLevel, pub message: String }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeLevel { #[default] Info, Success, Warning, Error }

#[derive(Clone, Debug)]
pub enum UiAction {
    AddInput { input: String },
    ApprovePending { id: u64 }, // add a held Needs review item anyway, reusing inspected metadata
    AddDroppedFiles(Vec<String>),
    PickTorrentFile,
    Pause(usize),
    Resume(usize),
    PauseMany(Vec<usize>),
    ResumeMany(Vec<usize>),
    PauseAll,
    ResumeAll,
    Remove { id: usize, delete_files: bool },
    RemoveMany { ids: Vec<usize>, delete_files: bool },
    SelectTorrent(usize),
    RefreshVpn,
    SetVpnMode(VpnModeUi),
    PickWireGuardConfig,
    ConnectBuiltIn,
    DisconnectBuiltIn,
    OpenNordVpnApp,
    ReannounceTrackers { ids: Vec<usize>, tracker: Option<String> }, // one URL or all active trackers for each torrent id
    RefreshTrackers,
    ToggleTrackerSource { id: String, enabled: bool },
    AddTrackerSource { url: String, name: Option<String> },
    RemoveTrackerSource { id: String },
    SaveSettings(SettingsUi),
    SetHealthColumn(bool), // Torrent Health column in the transfers table; saves settings.json at once without an engine restart
    PickDownloadDir,
    OpenPath(String),
    OpenUrl(String),
    SetMagnetHandler(bool),
    ClearFinished, // optional button; backend can no-op safely
    SetLabel { ids: Vec<usize>, label: String }, // empty clears the label; saved in torrent-options.json
    SetSequential { ids: Vec<usize>, enabled: bool }, // saved in torrent-options.json and applied live
    OpenLogsFolder, // creates and opens the local logs folder
    ClearLogs,      // removes oxidbit.log and rotated copies
    ClearHistory,   // clears the speed history graph
    CheckForUpdates,
    DownloadUpdate,
    InstallUpdate,
    Quit,          // backend exits
}

pub struct OxidBitApp { /* egui-local state, model, actions */ }
impl OxidBitApp {
    pub fn new(cc: &eframe::CreationContext<'_>, model: UiModel) -> Self; // installs theme/fonts/style
    pub fn set_model(&mut self, model: UiModel); // backend calls at most every ~200ms
    pub fn take_actions(&mut self) -> Vec<UiAction>; // drain queued actions
    pub fn is_close_requested(&self) -> bool; // title-bar Close latch or UpdateUi.exit_requested
    pub fn is_exit_requested(&self) -> bool; // only UpdateUi.exit_requested (installer relaunch)
    pub fn clear_close_request(&mut self); // clear the Close latch after the shell hid the window
    pub fn take_minimize_request(&mut self) -> bool; // title-bar Minimize request; shell hides to tray or minimizes
}
impl eframe::App for OxidBitApp { fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame); }
```

UI requirements (match the attached OxidBit logo and UI redesign mockup):
- Window title `OxidBit`. Default inner size ~1600x900 (min ~1180x720). Slate palette from the redesign mockup: background `#0f1117`, panels/top/sidebar `#161b22`, hover `#1c222b`, cards `#12161d`, borders `#262c36` (soft `#1d232c`, strong `#36404e`), missing-track background `#21262d`, text `#e6edf3` / `#c9d1d9`, muted `#8b949e`, faint `#64748b`, rust accent `#f74c00` (hover `#e04400`, soft `#362118`), dodger blue `#1e90ff` (download/selection; old teal slot), emerald `#22c55e`, amber `#f59e0b`, red `#f87171`. Selected table rows use `#112033` with a 2px `#1e90ff` left edge and `#11253c` on hover. Subtle rounded controls (4-8px), no heavy shadows. Segoe UI + Consolas fallback as before.
- Top bar: 32px `TOP_H` title row (TOP fill, bottom BORDER line) with the transparent `assets/oxidbit-icon.png` mark at 20px, `OxidBit` bold 14.5, version pill, update pill when actionable (click opens Settings), centered six-tab navigation (11.5px, 18px horizontal padding, 2px gap, active rust-soft pill with border and 2px rust underline), right-side live telemetry pill (CPU dot/CPU %, RAM MB, Disk MB/s, Tokio workers from model.session; segments drop from the right when width is tight) and the custom minimize/maximize/close controls. A muted `Rust engine · Tokio · VPN gate` tagline shows between brand and nav only when there is room (>185px). A 44px `TOOLBAR_H` action toolbar row spans the window below the title row only on Transfers (`Panel::top("ox_toolbar")` above the 3-pane workspace). Drag empty/brand areas to move the window; double-click toggles maximize. Thin edge and corner handles resize the borderless window and are off when maximized.
- Left command-rail sidebar (248px wide, `SIDEBAR_W`, below top bar/toolbar to the status bar, SIDE fill with BORDER right line): header laid out dynamically from the measured bottom of the dashed blue drop/Add button (search field `ox_sidebar_search_edit` filters rail rows above it; divider 8 px below the drop button, clamped 56 px to height minus bottom block minus 80 px) with the BORDER divider and scroll rail below it, so the drop button is never cut or covered; scrollable rail with (1) live throughput card (down/up speeds, 28-sample dual sparkline with blue download and green upload, real speed-limit readout), (2) SMART VIEWS with LIVE hint and `StatusFilter::ALL` rows — All Torrents, Active, Downloading (with mini progress bar), Seeding, Stalled / Error, Completed, Paused — colored dots, count badges and compact rate/percent badges, (3) WORKSPACES & DISK with All, Software / ISOs, Media, Games, Uncategorized showing total size and count, (4) TRACKER HEALTH from the selected torrent's tracker_details (up to 6 hosts, status dots, peer counts; click opens the Trackers detail tab) or fallback model.trackers.host_counts (click opens Trackers view). The 155px pinned bottom block (BG_MAIN + top BORDER) holds the ENGINE & DISK card with real model.session data (Active Torrents, Disk I/O, DHT Nodes plus gear button `ox_sidebar_settings_btn` opening Settings) and the clickable VPN strip (verified/checking/closed/direct; opens VPN Gate). No mockup-only speed presets, tags, sequential/alt-speed toggles or RAM-pool/IOCP metrics.
- Primary navigation: top-bar tabs `Transfers` (default), `VPN Gate`, `PeerBlocker`, `Trackers`, `Statistics`, `Settings` (Statistics between Trackers and Settings); active tab has a rust underline. The Transfers toolbar has `+ Add Magnet / Torrent` (rust filled, white text), Resume (green play icon), Pause (amber pause icon), Remove (red trash, danger hover), a separator, Settings (gear), and right-aligned search `Filter torrents...` with clear button. Resume is disabled while the VPN gate is closed; Resume/Pause/Remove act on the selection or on all rows.
- Transfers view (mockup):
  - Toolbar: 44px TOP strip drawn by `transfers::toolbar` with 10px side padding, BORDER bottom line, rust 28px `Add Magnet / Torrent` primary button, vertical separators, Resume/Pause/Remove/Settings buttons with disabled states as above, and a 232px search box (BG_MAIN fill, BORDER, TEAL focus border, stable id `ox_search_edit`) plus clear icon. After Settings there is a `Columns` toolbar button (File icon, hover `Show or hide table columns`) whose popup menu has one checkable item, `Torrent Health column`.
  - Table: full-bleed BG_MAIN, 30px PANEL header with vertical separators; columns Name (flex), Size, Progress, Status, optional Health, Seeds, Peers, Down Speed, Up Speed, ETA, Ratio; sortable headers with active TEXT and rust arrow, and a right-click on any header cell opens the same column menu as the toolbar `Columns` button; the optional 58px Health column is off by default, saved in `settings.json` as `SettingsUi::show_health_column` via `UiAction::SetHealthColumn` (the backend saves at once and bumps `settings_rev`; `OxidBitApp::health_column_rev` syncs `TransfersState::show_health_column` only when the revision changes, so a local toggle is not flicked back, and `SettingsState::apply_model` copies a changed value into its draft), and leaves Name 122px at the 1180px minimum window (932px table); `TorrentHealth` is Unknown (not active, or no working-tracker counts/peer data), Dead (no seeders, availability < 1.0), Low (no seeders, availability >= 1.0), Good (1-4 seeders) or Healthy (5+ seeders); seeders = max(tracker-reported seeds from non-Error trackers, connected seeds from live stats/peer rows plus one when own progress >= 0.999); availability = own completion (1.0 at >= 0.999) plus the sum of connected peers' completion (1.0 for seeds); hovering the value shows the level, meaning, seeders and availability; `SortKey::Health` sorts by level, best first; 32px rows, full-width rectangular selection/hover (ROW_SELECTED / ROW_SELECTED_HOVER with 2px ROW_SELECTED_EDGE left edge, ROW_HOVER otherwise), faint full-width row dividers, mono numeric columns; 6px square progress bar (`theme::table_progress_bar`) colored blue for Downloading, green for Seeding/Completed, amber for Paused, rust for Metadata/Initializing, red for Error and faint for Queued, with mono percent text; Status is colored text without a dot (Downloading blue, Seeding green, Completed light gray, Paused amber, Metadata rust, Error red). Clicking selects + emits `SelectTorrent(id)`; Ctrl/Shift multi-select as below. Empty state when no torrents: clear card with icon, "No torrents yet", gate status hint, button "Add Magnet / Torrent".
  - Pending rows (from model.pending) at top of table or below active: dimmed with spinner + state text ("Waiting for VPN", "Checking safety…", "Adding torrent…"). Error pending shown red. A `needs_review` pending row uses the red alert icon/state text "Needs review"; a primary click on it, or choosing `Review safety` from its right-click menu, sets `TransfersState::review_request`, which opens the Safety check dialog. A right-click only opens the row menu (`Review safety` plus `Remove from queue`); it does not set `review_request` by itself. Closing the dialog dismisses that id until the row is clicked again. A new held id opens the dialog once automatically when no Add or Remove dialog is open.
  - Bottom inspector (250-265px, `(area.height * 0.33).clamp(250, 265)`, full-bleed PANEL with top BORDER, above the status bar): 32px tab bar on BG_MAIN with tabs `General`, `Speed Graph`, `Pieces`, `Peers`, `Trackers`, `Files` (counts on Peers/Trackers/Files), 11.5px labels, active TEXT with a 2px full-tab-width rust underline, inactive MUTED; a VPN-verified pill sits at the right; content inset 12px; cards use PANEL3 fill, BORDER stroke, 6px radius.
    - General: two cards side by side (stacks when narrow): TRANSFER (Time Active formatted from added_unix, Downloaded in blue, Uploaded in green, Share Ratio; small sparkline when speed history exists) and INFORMATION (Save Path with folder button `ox_open_folder_btn` -> OpenPath, Piece Size, Info Hash v1 shown in rust mono with a bordered **Copy** chip `ox_copy_hash_btn` that calls ctx.copy_text, Sequential Download shown as Enabled/Disabled text). When the VPN gate is closed, a warning banner spans the detail header. When no torrent is selected, show a helpful hint.
    - Speed Graph: filled line chart of model.speed_history (download blue `TEAL`/`#1e90ff`, upload green `GREEN`), legend "Down" blue and "Up" green, panel on PANEL3 with BORDER gridlines.
    - Pieces: piece grid inside the PANEL3 card (wrap rows; Done blue `#1e90ff`, Seeding/completed green, Active rust, Missing `#21262d`; values 0/1/2/3 map to Missing/Done/Seeding/Active), summary `pieces_have / total_pieces` and percent, four-item square-swatch legend Done / Seeding / Active / Missing. If empty, "Piece map appears when metadata is ready."
    - Peers: table with Address, Country (small embedded flag + English name from the bundled DB-IP Lite database; "—" for private/unknown IPs), Client, `% DONE`, Down, Up, Downloaded, Uploaded, Role; own row first while the engine runs (`model.torrents[i].self_peer`) with Role `You`, highlighted, using the verified external IP (or the Direct-mode public-IP probe) and live listen port (`127.0.0.1:<port>` without a flag when no public IP is known); small "IP Geolocation by DB-IP (db-ip.com) · CC BY 4.0" attribution at the bottom (hover shows source and license links); cap displayed rows; empty state "No connected peers". Tab count includes the own row. `% DONE` shows `100%` for seeds, one decimal for partial peers (for example `74.0%`), `—` when the peer has not sent a bitfield/have yet, and the current torrent's progress on the own row. Role shows `Seed` or `Peer` from the real peer snapshot (own row `You`). For remote rows, Down, Up, Downloaded and Uploaded are the peer's own values (its download is our upload to it; its upload is our download from it); the own row shows our own values. Click any column header to sort the remote rows by Address, Country, Client, `% DONE`, Down, Up, Downloaded, Uploaded or Role; clicking the active header toggles ascending/descending. The own row always stays first (`ordered_peer_rows`).
    - Trackers: header `TRACKER LIST`, auto-timer/right-click hint and clickable **Reannounce All** button. Table columns `TRACKER | STATUS | SEEDS | PEERS | SUPPLIED | NEXT` plus copy icon. Statuses: `Waiting` (Idle, faint), `Checking…` (Announcing, yellow), `Working` (green), `Error` (red). Failed tracker rows expand to show the red `last_error` line under the URL. Seeds = tracker seeders, peers = tracker leechers, supplied = peer addresses returned in the last successful reply, next = countdown (`now`, `in 12s`, `in 4m`, `in 1h 5m`, `in 2d`, `—`). Hover shows full URL, status, seeds, peers, supplied, next, completed/downloaded count when present, timer interval, last success and last error, plus `Right-click to reannounce`. Row right-click menu: **Reannounce This Tracker** (`tracker: Some(url)`), **Reannounce All Trackers** (`tracker: None`), **Copy Tracker URL**. Copy icon copies the URL. If `tracker_details` is empty, rows fall back to idle entries built from `t.trackers`. Missing seed/peer counts show `—`, not `0`. Stable widget IDs: `("ox_torrent_row", id)`, `("ox_tr_reannounce_all", id)`, `("ox_tracker_row", id, url)` and `("ox_tr_copy", id, url)`. Helpers in transfers.rs: `tracker_status_label`, `tracker_status_color`, `format_tracker_count`, `tracker_count_color`, `format_tracker_next`, `tracker_next_color`, `TrackerCols`. Egui pointer-click tests drive the Reannounce All button, the tracker row menu (`Reannounce This Tracker` and `Reannounce All Trackers`) and the torrent-row `Reannounce Trackers` item with a multi-selection into `UiAction::ReannounceTrackers`. The Trackers page `HOW LISTS WORK` card has a fifth step `Per-torrent trackers`.
    - Files: table Name, Size, Included checkbox/pill, index; truncated names with hover full path.
  - Right-bottom corner small floating hint chip or status bar: do NOT include "Ask Gemini"; replace with a subtle `Leak Guard: Armed` or engine status chip. 
- Status bar (28px, TOP fill, top BORDER): left globe + `Port 51413 • Listening • Bound: <adapter>`, `DHT: N nodes`, `Leak guard: ARMED/HOLDING/...`, optional external IP, forwarding summary; right live down/up speeds with total bytes in parentheses and a VPN Verified/Closed/Checking/No VPN pill. Segments drop when narrow without overlap.
- VPN Gate view: large gate hero card: shield/status ring; `VPN gate OPEN` green or `VPN gate CLOSED` red/orange; subtext "Torrents start only after the VPN is verified end-to-end." Show last checked time + Refresh button + `Open NordVPN` button (if app installed). Mode selector tabs/cards: `NordVPN app (NordLynx / OpenVPN)` and `Built-in WireGuard (Nord .conf)`. 
  - NordApp mode: steps/checks list from model.vpn.checks (icon pass/fail/pending + label + detail). Show adapter name/IP, default route, exit IP, org/ASN/country. Blocker banner when closed. Hint about qBittorrent-style leaks: traffic must leave through the Nord adapter.
  - Direct mode: explain that no VPN is used and peer traffic is not protected; hide VPN checks, blockers and verification steps; show the public IP from the direct-mode probe in the PUBLIC IP fact and the DIRECT CONNECTION card (`YOUR PUBLIC IP`); show leak guard as Off; the add modal warns that downloads use the normal connection. In a VPN mode with no usable VPN adapter, skip the verification steps and show the direct public IP in the VPN NOT CONNECTED card instead.
  - BuiltIn mode: explanation that official NordVPN WireGuard `.conf` is needed (Nord Account → Advanced settings → Set up NordVPN manually → WireGuard → Download config), file pick button (`Choose WireGuard .conf`) showing saved path, summary line, Connect/Disconnect button with busy state, note "Requires Administrator. Disconnect the NordVPN app first to avoid route conflicts." If `!is_admin`, warning that Windows will ask for admin or built-in cannot connect. Same checks list below.
  - Leak guard card: "Engine is held stopped whenever the gate closes. On VPN loss, all torrent traffic stops within ~2 seconds." Show `leak_guard_armed`.
- Trackers view: header "GitHub Tracker Lists", total trackers, last refresh, auto-refresh interval, Refresh Now button (busy spinner), auto-refresh countdown. Source cards/table: toggle checkbox, name, URL (monospace, truncated, click copy/open), tracker count, status/error, last updated, remove button for non-builtin. Add source form: URL input (GitHub blob or raw URL) + optional name + `Add GitHub List` button with validation hint. Show merged host counts on right or below. Note "Lists refresh automatically and are merged into every new torrent." Sources GitHub URLs from backend. 
- Statistics view (`crates/oxidbit-gui/src/statistics.rs`, `View::Statistics`): top-bar tab `Statistics` (fifth of six tabs, between Trackers and Settings; `TOP_NAV_ITEMS` in app.rs); `set_view_by_name` accepts `statistics`, `stats` and `stats_overview`; the CentralPanel dispatches to `statistics_view(ui, &model)`. It uses existing `UiModel` data only (no new backend statistics): header with engine status pill; four KPI cards (all-time downloaded `session.total_downloaded`, all-time uploaded `session.total_uploaded`, share ratio `uploaded / downloaded`, current download/upload speed); **Transfers** card with five state tiles (Downloading, Seeding, Completed, Paused, Error), segmented state bar, library progress percent done, library size/downloaded/uploaded/ratio, connected seeds/peers and torrent count. State counts use the sidebar status helpers (`transfers::matches_status` / `StatusFilter`): queued, metadata, initializing and downloading count as Downloading; finished paused torrents count as Completed; remaining paused torrents count as Paused; Error counts separately. The tiles sum to the torrent count and match the sidebar counts for Downloading, Seeding and Completed; **Network & engine** card (engine, connection/VPN mode, external IP, listen port, DHT nodes, trackers, blocklist and blocked peers, speed limits, recent peak speeds, CPU/RAM/workers, disk I/O, version); **Top torrents** table (top 5 by downloaded bytes with state, progress bar and `x% done`, downloaded, uploaded, ratio; empty state when no torrents). `StatsSummary::from_model(&UiModel)` is pure and unit-tested for empty models, mixed states/bytes, sidebar-aligned state counts (queued/prep as Downloading, finished paused as Completed), zero-download ratio, top-five ordering and percent formatting. Layout fits 1180×720 and 1440×900. Demo screenshot `docs/screenshots/statistics.png` was viewed at 1440×900 and rendered at 1180×720 (Top torrents scrolls below the fold); the real Statistics page was not viewed in a live session.
- Settings view: sections with labels: Downloads (download dir + Browse -> PickDownloadDir, Open folder), Connection (listen port, max peers, DHT, LSD, IPv4-only, peer encryption Off / On / Forced, download/upload limits in KiB/s with 0 = unlimited; explain port forwarding is not available on NordVPN shared IPs), Trackers (auto-refresh hours), Updates (installed version, status pill, latest version, release notes, download progress, error; release notes show five complete lines and use a thin always-visible scrollbar when notes overflow; Check for updates -> CheckForUpdates, Download update/Retry -> DownloadUpdate, Install and restart -> InstallUpdate, View release -> OpenUrl), Window and tray (Minimize to tray, Close to tray, Start minimized hint following Minimize to tray, Show tray icon, Start with Windows on Windows only, Show external IP in status bar; switches expose their title and description to assistive tech through `WidgetInfo::selected(Role::Switch, ...)` plus an AccessKit description instead of unlabeled custom elements), File handlers (Register magnet links toggle -> SetMagnetHandler, status pills and note; titled Desktop integration on Linux and System integration elsewhere), Save Changes button (emits SaveSettings with draft, disabled unless changed), Reset button. Use local draft synced when `model.settings_rev` changes. Validate port 1024..65535, limits reasonable. Show note that changing port/DHT restarts engine and torrents resume after VPN check.
- Add modal: large overlay panel (center/right) with title "Add Magnet / Torrent"; multiline text box for magnet link or `.torrent` URL/path; hint that each torrent is checked against its source before download and risky items wait for review; buttons `Add` (orange, parses/validates magnet:? or http(s) or existing-looking path; emits AddInput), `Choose .torrent` (emits PickTorrentFile), `Cancel`. If `!vpn.gate_open`, show an info banner: "VPN gate is closed. Additions wait in a secure queue and start only after VPN verification."
- Safety check dialog (`egui::Modal` id `ox_safety_modal`): red shield banner with the headline and a note that no payload data was downloaded; scrollable details for why it was stopped (warnings first), came from, source host, torrent name, files, tracker hosts, web seed hosts and files; "Why it was stopped" warning list; footer note "Only add this torrent if you trust where it came from." with `Add anyway` (Danger, emits `UiAction::ApprovePending { id }`), `Remove` (emits `RemovePending { id }`) and `Close`. Closing or choosing an action dismisses that id; the dialog closes if the pending row disappears. Also support drag-and-drop files/text anywhere: dropped files -> AddDroppedFiles(paths); dropped text containing magnet -> AddInput. Handle window close: the title-bar Close button sets the close request; the app shell hides the window to the tray when available and exits when no tray is available.
- Remove flow: toolbar Remove or row context menu opens a small confirm modal: "Remove torrent?" / "Remove N torrents?" with checkbox "Also delete downloaded files" (default off) and buttons Cancel / Remove (red). Emits `Remove { id, delete_files }` for one torrent or `RemoveMany { ids, delete_files }` for a multi-selection. Row right-click menu has Reannounce Trackers (all selected target torrents), Pause/Resume (enabled for the applicable selected rows; Completed rows offer Resume), Remove, Copy Info Hash, Open Folder. A right-click on a selected row keeps the group; a right-click on an unselected row selects only that row.
- Notices: draw toasts in bottom-right above status bar from model.notices (color by level, auto backend-expiring). If more than 3, show latest 3.
- State/selection: local `selected_id` is the focused row for the detail pane; `selected_ids` holds the full multi-selection and `selection_anchor_id` is the Shift-click anchor. Plain click selects one row; Ctrl+click toggles a row (a single selected row stays selected); Shift+click selects the inclusive range in the current filtered/sorted row order. Toolbar Resume/Pause act on the applicable selected rows (`ResumeMany` / `PauseMany`), and with no row selection they keep `ResumeAll` / `PauseAll`. Completed rows count as resumable. Remove opens the confirm modal for all selected rows. Selection is pruned when torrents disappear; focus falls back to a surviving selected row, then to the first active/downloading torrent, then the first torrent. Emit `SelectTorrent(focused_id)` when the focused row changes. Pending-row selection clears the torrent selection. Filters/search/sort local. Top-bar metrics update from model. All buttons call corresponding actions.
- Brand assets: `assets/oxidbit-logo.png` is the 640×602 transparent lockup for README/docs; `assets/oxidbit-icon.png` is the 256×256 transparent square mark used by `window_icon()` and drawn in the top bar and Settings About card via `theme::logo_texture` / `paint_logo`; `assets/oxidbit.ico` holds 9 PNG sizes (16-256) for `crates/oxidbit-app/build.rs` and the installer. The old `assets/oxidbit-logo.svg` was removed.
- Window chrome: `main.rs` sets `ViewportBuilder::with_decorations(false).with_resizable(true)` (title `OxidBit`, app id `OxidBit`, icon `window_icon()`, inner 1600×900, min 1180×720, `with_visible(!start_in_tray)`). The custom top bar records the Minimize button in `minimize_requested` and the Close button in `close_requested`; the app shell (`BackendApp`) drains them with `take_minimize_request()` and `is_close_requested()` and hides the window to the tray or exits, following the Minimize to tray and Close to tray settings and tray availability. Maximize still sends `ViewportCommand::Maximized(!maximized)`, drag regions send `StartDrag` and edge/corner handles send `BeginResize(direction)`. Resize handles never cover the caption buttons: the north edge stops at the caption controls, the east edge starts below the top bar, and there is no north-east corner handle. `is_close_requested()` returns true for the Close latch or `model.update.exit_requested`; `is_exit_requested()` is true only for the installer exit, and `clear_close_request()` resets the latch after hiding. Tests cover control layout, click commands, maximize/restore state, drag, resize regions, caption buttons not covered by resize handles, update pill click, close-on-exit and shell requests clearing after handling.
- Fonts/spacing: compact, high information density like mockup, readable 12-14px body. Avoid oversized padding or default egui widgets. Custom paint buttons/toggles where needed for polished look. No emoji font crashes: load `seguiemj.ttf` if present or use simple painted shapes/ASCII symbols; Windows Segoe UI covers symbols like ▲▼▶⏸ (verify glyphs; fall back to text labels). 
- Demo/screenshot support: make an `examples/demo.rs` that launches `OxidBitApp` with a rich demo `UiModel` matching the mockup (8 sample torrents with names like Arch Linux ISO, Big Buck Bunny, Blender source, etc., realistic speeds, history, tracker sources, VPN checks) and supports `--screenshot <path>`: render frames, use egui's screenshot viewport command + `Event::Screenshot` or another reliable method to save a PNG of the window at 1600x900, then exit. If screenshot API is unreliable, still provide demo app and report how to launch it. Also support demo view switching via env `OXIDBIT_DEMO_VIEW=transfers|vpn|peerblock|trackers|statistics|settings|add` (default transfers; `set_view_by_name` also accepts `stats` / `stats_overview`), and `--screenshot-all` emits `statistics.png` in addition to the other demo screens. The demo window is borderless like the app, includes the update pill/window controls and accepts `OXIDBIT_DEMO_UPDATE=available|ready|downloading|uptodate|error|idle|installing` to show updater states; the sample update version is derived from the crate version as the next minor version. Demo peers have varied completion values (seeds `100%`, leechers `74%`, `52%`, `88%`, `31%`, `6%` and one unknown) and the own row uses the torrent's progress. `docs/screenshots/peers.png` shows the `% DONE` column (own row 76.8%, UK 74.0%, Australia 52.0%, Canada 100% Seed, Cyprus 88.0%, rqbit 9.1.0 31.0%); `docs/screenshots/statistics.png` shows the Statistics page; `docs/screenshots/settings.png` shows the Updates card. The demo Ubuntu torrent (id 7) has five curated tracker rows: 3 Working (UDP opentrackr seeds 128 peers 42 supplied 50; UDP stealth seeds 64 peers 18 supplied 40; HTTPS torrent.eu.org seeds 37 peers 11 supplied 30; with next times and completed counts), 1 Error (HTTP openbittorrent, `HTTP 503 Service Unavailable`, retry in about 45s) and 1 Announcing (UDP exodus desync, `Checking…`). Other active torrents get deterministic Working rows with an Error row on even IDs; Paused/Completed torrents get Idle rows. `OXIDBIT_DEMO_TAB=trackers` selects the Trackers detail tab. `docs/screenshots/torrent-trackers.png` is new for this update and shows that tab; it was viewed at 1440×900 and rendered at 1180×720 (four rows visible; the fifth/error row scrolls below the fold; no horizontal clipping). All are demo data, not live transfers; `peers.png` and `statistics.png` were viewed at 1440×900, and Statistics was also rendered at 1180×720 without clipping.
- Localization (`crates/oxidbit-gui/src/i18n.rs`): the crate root exports `LanguageUi { English, German, Spanish, French }` (`Default = English`, `ALL`, `native_name()`, `tag()`) and `tr(lang: LanguageUi, key: &'static str) -> &'static str`. `tr(LanguageUi::English, key)` returns the key unchanged; German, Spanish and French fall back to the key for untranslated strings. `SettingsUi.language` carries the saved choice. `UiAction::SetLabel`, `UiAction::SetSequential`, `UiAction::OpenLogsFolder`, `UiAction::ClearLogs` and `UiAction::ClearHistory` drive the 0.5.1 features.
- `cargo check -p oxidbit-gui` must pass; run the demo screenshot if feasible and inspect the PNG yourself to fix obvious layout issues. Do not edit other crates.

## Crate: oxidbit-app (integrator: Buffy — do not edit by other agents)

Final binary wiring: backend state, background runtime, gate loop, settings persistence, pending queue, source refresh, single instance, magnet protocol, GitHub Releases updater and GUI.

### Saved upload totals and Health column setting

- librqbit reports `uploaded_bytes` only for the live session: it is 0 while a torrent is paused or stopped and starts at 0 again on pause/resume and on every engine start. `crates/oxidbit-app/src/backend.rs` keeps cumulative per-torrent upload totals in `torrent-stats.json` in the config folder (next to `settings.json`, written through `PersistenceWriter` with atomic replace): `TorrentStatsStore { torrents: BTreeMap<info_hash_lowercase, SavedTorrentStats { uploaded_bytes }> }` with `#[serde(default)]`. A missing or unreadable file loads as empty; a corrupt file is replaced on the next save.
- `record_upload_growth(store, seen, torrents)` adds only the delta since the last seen live counter for each torrent. A raw counter below the last seen value means a new live spell (pause/resume, engine restart, relaunch), so the full raw value is added. `seen` is pruned to the hashes in the current snapshot; `uploaded_seen` is cleared when the engine session ends or starts. `apply_saved_upload_totals` sets `TorrentUi.uploaded_bytes` from the store and recomputes `ratio = uploaded / downloaded_bytes` (0 when downloaded is 0) in `build_model`, including held rows while the engine is stopped.
- Absorbing runs on every full and summary refresh, engine stop, graceful shutdown and before pause; disk writes are throttled to one every 10 seconds (`TORRENT_STATS_SAVE_INTERVAL`) while uploads are active and saved at once on pause, engine stop, shutdown and removal. `remove_torrents`, `clear_finished`, `discard_added_torrent` and `apply_cancel_hashes` delete the torrent's saved entry and its `uploaded_seen` key.
- Health column setting: `SettingsUi.show_health_column` / `PersistedSettings.show_health_column` (`#[serde(default)]`, default false). `UiAction::SetHealthColumn(bool)` updates the setting, bumps `settings_rev` and saves `settings.json` at once without an engine restart.
- Tray and startup settings: `SettingsUi` and `PersistedSettings` have `minimize_to_tray` and `close_to_tray` (`#[serde(default = "default_true")]`, default true), `show_tray_icon` (`#[serde(default = "default_true")]`, default true) and `start_with_windows` (`#[serde(default)]`, default false). All four are UI-only options saved by `SaveSettings` without an engine restart. The **Window and tray** card shows Minimize to tray, Close to tray, Start minimized, Show tray icon and Show external IP on every platform, and Start with Windows on Windows only; the start-minimized hint says the app starts in the tray when Minimize to tray is on and on the taskbar when it is off. In `save_settings_from_ui`, a changed `start_with_windows` calls `platform::set_start_with_windows(new)`; on failure the field is reverted to its previous value, settings are still saved/bumped (so the draft syncs back), and an Error notice says the setting could not be changed. Tests cover old-file defaults, round trip, no engine restart and startup command/value pure helpers; tests never touch the registry.
- Tests: app +7 (`health_column_setting_defaults_off_and_round_trips`, `torrent_stats_store_round_trips_and_accumulates`, `upload_growth_counts_new_live_sessions`, `model_shows_saved_upload_total_and_ratio`, `saved_upload_total_survives_restart_and_clears_on_remove` and `clear_finished_and_cancelled_adds_remove_saved_totals` on a real loopback engine, `set_health_column_saves_setting_without_engine_restart`); gui +2 (`health_column_setting_syncs_from_model_and_keeps_local_toggle`, `health_column_change_syncs_into_the_settings_draft`).

### Startup, single instance and window chrome

- `main` handles `--help`, `--version`, `--check-vpn` and `--smoke` before the GUI single-instance guard. These CLI paths do not take the GUI mutex.
- `run_gui` calls `SingleInstance::acquire_or_forward()`: `Primary` holds the guard with an `Arc<SingleInstance>` for the GUI lifetime; `Forwarded` exits with code 0; `Err` prints the error and exits with code 1, so a second GUI copy never starts.
- A forward thread polls `SingleInstance::poll_forwarded()` and sends each item as `Input::ForwardedMagnet`. When `SingleInstance::take_activation_request()` is true it sets `TraySignals.show` and wakes egui, so a hidden tray window, a taskbar-minimized window or the window behind a failed tray spawn comes back.
- `run_gui` spawns `TrayIcon::spawn(TrayOptions { tooltip, status, show_label: "Show OxidBit", pause_label: "Pause all", resume_label: "Resume all", open_downloads_label: "Open download folder", exit_label: "Exit OxidBit", on_show, on_pause_all, on_resume_all, on_open_downloads, on_exit })` before `run_native`, with initial tooltip/status from `shell::tray_texts(&initial_model)`. Each callback sets its `TraySignals` atomic flag (`show`, `exit`, `pause_all`, `resume_all`, `open_downloads`) and wakes egui through the stored `egui::Context`. `start_in_tray = start_minimized && tray.is_some() && show_tray_icon && minimize_to_tray`; the tray is spawned and then `set_visible(show_tray_icon)` is applied. If spawning fails, the app logs `tray icon not available: ...` and keeps the no-tray behavior. Second-launch activation is handled outside the `tray.is_some()` guard, so it still restores a taskbar-minimized window when no tray handle exists.
- eframe `NativeOptions` sets `ViewportBuilder::with_title("OxidBit")`, `with_app_id("OxidBit")`, `with_icon(oxidbit_gui::window_icon())`, `with_decorations(false)`, `with_resizable(true)`, `with_visible(!start_in_tray)`, inner size 1600×900 and minimum size 1180×720. If `window.json` loads, `run_gui` also applies `with_position`, `with_inner_size` and `with_maximized` from the saved placement.
- `TrayWindowState`, `TrayPresenter`, `TrayUpdate`, `ShellCommand`, `apply_shell_commands`, `ShellExit`, `CloseRequest`, `tray_signal`, `tray_texts` and `gate_closed_warning` live in `crates/oxidbit-app/src/shell.rs` (21 tests). `TrayPresenter` owns the last tooltip, status line and visibility sent to the tray and sends only changed values (its pure `update` method is tested); `WindowPlacementTracker` in `window_state.rs` (6 tests) owns loading `window.json`, live placement observation, the 800 ms save throttle and `flush`, so `run_gui` constructs it once for both the viewport restore and `BackendApp` (`observe`/`flush`). `ShellExit` owns the shutdown done flag, sends `Input::Shutdown` once, cancels a pending system close while the backend stops, and sends `ViewportCommand::Close` after `shutdown_done` or six seconds; `request_close` returns `CloseRequest::Hide(commands)` or `CloseRequest::Exit`, and `handle_close` in `main.rs` sends Hide commands through `apply_shell` (placement flush plus one-time hint) or starts `ShellExit::drive`. The effective tray is `tray_present && show_tray_icon`. With an active tray and **Minimize to tray** on (default): title-bar Minimize and native minimize (taskbar/Win+Down, from the viewport `minimized` flag, guarded by `awaiting_restore` after Show) hide the window (`ViewportCommand::Visible(false)`); with Minimize to tray off they send `ViewportCommand::Minimized(true)` and keep the taskbar minimize. Close requests (title bar, Alt+F4/system close) cancel the close with `ViewportCommand::CancelClose` and hide the window when **Close to tray** is on (default); with Close to tray off the close latches `quit_requested` and the app runs `ShellExit::drive` until the window closes (`BackendApp::logic` keeps calling it while `is_shutting_down` is true, even after the system close was cancelled). A tray Show click, Show menu item or second-launch activation sends Unminimize + Visible(true) + Focus; `show_requested` works even without an active tray icon so a taskbar-minimized window still comes back. Tray Exit or `UpdateUi.exit_requested` always sets quit and runs `ShellExit::drive`; without an effective tray Close exits and Minimize uses the taskbar. `set_preferences(minimize_to_tray, close_to_tray, show_tray_icon)` runs every `logic` pass; turning the tray icon off while the window is hidden returns Unminimize + Show + Focus so it cannot be stranded, and saved changes apply without a restart. `BackendApp::logic` also follows `show_tray_icon` with `tray.set_visible` and handles the `show`, `exit`, `pause_all`, `resume_all` and `open_downloads` flags (the last three send `UiAction::PauseAll`, `UiAction::ResumeAll` and `UiAction::OpenPath("")`).
- `tray_texts(&UiModel)` builds the tooltip (`OxidBit — ...`) and menu status line from active torrent state count, session download/upload speeds and gate state (Direct, VPN gate open or VPN gate closed); `TrayPresenter` remembers the last tooltip, status line and visibility sent to the tray and updates only changed values. `gate_closed_warning` is true only when the window is hidden, the previous and current modes are non-Direct and the gate goes from open to closed; `logic` then calls `tray.notify("OxidBit", "VPN gate closed. The torrent engine stopped.")`. On the first real `ShellCommand::Hide` while the tray is active, `logic`/`apply_shell` calls `tray.notify("OxidBit is still running", ...)`; only when that returns `true` does it write `tray-hint-shown` in the config folder (`BackendApp` loads the marker at startup). A failed notification leaves the hint pending so a later hide retries it.
- Window placement is stored in `window.json` in the config folder (`window_state.rs`, 6 tests): `WindowPlacement { x, y, width, height, maximized }`, sanitized to finite values, min 1180×720, max 10000×10000 and |position| ≤ 32000, saved atomically (temp file + rename). `WindowPlacementTracker` tracks the viewport inner/outer rect and maximized flag while visible and not minimized, keeps the last normal placement when maximized, debounces writes by 800 ms, and flushes before hiding and before exit; a corrupt or missing file loads as `None`.
- `BackendApp::new` takes the creation context, model receiver, input sender, `start_minimized`, `start_in_tray`, optional `TrayIcon` and `TraySignals`, and reads initial shell preferences from the initial model. `BackendApp` implements eframe 0.38 `logic` (runs every visible frame before `ui` and alone while hidden) for model sync, preferences/tray updates through `TrayPresenter`, tray flags, placement tracking through `WindowPlacementTracker`, minimize detection and unified close/exit handling; `ui` handles model actions and minimize/close requests from the title bar through `handle_close`. `ShellExit::drive` sends `Input::Shutdown`, waits for `shutdown_done` or 6 seconds, then sends `ViewportCommand::Close`; after `run_native` returns it sends a final shutdown and waits for the backend task.
- `--minimized` with an active tray and Minimize to tray on starts hidden (`TrayWindowState` starts hidden; the first `logic` pass sends `ViewportCommand::Visible(false)` after eframe's first-frame show so the window stays hidden, and `.with_visible(false)` is set on the viewport builder); with Minimize to tray off, Show tray icon off or without a tray it sends `ViewportCommand::Minimized(true)` on the first pass. The Settings start-minimized hint follows Minimize to tray (in the tray or minimized to the taskbar).
- `crates/oxidbit-app/build.rs` uses `winresource` 0.1 to embed `assets/oxidbit.ico` and version metadata on Windows: ProductName `OxidBit`, OriginalFilename `oxidbit.exe`, FileDescription `OxidBit - Rust BitTorrent client for Windows`, LegalCopyright `Copyright (c) 2026 Co2Noss`.

### GitHub Releases updater

- Module: `crates/oxidbit-app/src/updater.rs` (included from `backend.rs` with `#[path = "updater.rs"] mod updater;`).
- Endpoint: `https://api.github.com/repos/Co2Noss/oxidbit/releases/latest`, with headers `User-Agent: OxidBit/<version>` and `Accept: application/vnd.github+json`. Only non-draft, non-prerelease releases are accepted.
- Versions: numeric `major.minor.patch` parsing with optional leading `v` and any `-prerelease` / `+build` suffix ignored; a release is offered only if strictly newer than `CARGO_PKG_VERSION`.
- Asset: requires the exact `OxidBit-Setup-<normalized-version>.exe` asset (case-insensitive) and a valid GitHub asset `digest` of the form `sha256:<64 hex>` (missing or malformed digests refuse the update); there is no fallback to an older installer asset. The asset URL must be HTTPS under `https://github.com/Co2Noss/oxidbit/releases/download/`. Caps: 160 MiB installer, 2 MiB release JSON.
- Download: writes `%APPDATA%\OxidBit\updates\OxidBit-Setup-<version>.exe` via a `.part` file, reports progress, hashes while streaming and verifies the SHA-256 digest again before rename and before install, checks the `MZ` header and size, cleans old installers and removes partial or mismatched files on error. A verified installer stays ready for retry. The updater never installs without a UI action.
- State: `UiModel.update` (`UpdateUi`, `UpdateStatusUi`). Auto check starts about 8 seconds after GUI startup, then every 6 hours; `OXIDBIT_DISABLE_UPDATE_CHECK` disables auto checks; `--smoke` skips them. Manual `UiAction::CheckForUpdates` and `UiAction::DownloadUpdate` use background tasks and `InternalEvent` updates.
- Install: `UiAction::InstallUpdate` verifies the installer path and launches `updater::spawn_relaunch_helper`. The helper is a hidden `powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden` process (Windows `CREATE_NO_WINDOW`). Inputs arrive through environment variables `OXIDBIT_UPDATE_INSTALLER`, `OXIDBIT_UPDATE_PID`, `OXIDBIT_UPDATE_EXE` (previous executable) and `OXIDBIT_UPDATE_LOG` (`%APPDATA%\OxidBit\updates\update.log`). The script sets `$ErrorActionPreference = 'Stop'`, writes short timestamped log lines, waits up to 45 seconds for the old PID to exit, then starts the installer with `INSTALLER_ARGS` = `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS` using `-PassThru` without `-Wait`, and calls `WaitForExit(300000)` so it waits up to 5 minutes for the installer process only (not the relaunched app). On exit code 0 it logs success and removes the installer; on a non-zero exit code, timeout or exception it kills a still-running installer best-effort, logs the failure and relaunches `OXIDBIT_UPDATE_EXE` best-effort. The backend sets `UpdateUi.status = Installing` and `exit_requested = true`; the UI closes the window so the single-instance mutex and executable lock are released; the installer `[Run]` entry relaunches OxidBit. If launching the helper fails, `fail_install` sets status Error, clears `exit_requested` and keeps the installer for retry.
- Tests: version parsing/comparison, release JSON and exact asset selection (including rejection of an older-version installer), trusted URL, size limit, HTTP/rate-limit errors, state machine, version-bump-safe next-patch helpers, `MZ` validation, installer cleanup, helper command/env contract, helper process-only wait/timeout/kill behavior, helper failure relaunch, and Windows PowerShell 5.1 script syntax parsing.

### Pre-add safety check

- Modules: `crates/oxidbit-app/src/safety.rs` (local assessment; contacts no scanning service, uploads nothing, sends no telemetry; metadata resolution for magnets/URLs still uses the normal network path) and `crates/oxidbit-app/src/parse.rs` (`AddOrigin`: `Magnet(MagnetInfo)`, `TorrentUrl { url }`, `LocalFile { path }`). `crates/oxidbit-torrent/src/meta.rs` parses `.torrent` metadata summaries without decoding piece data; `magnet.rs` reads `dn`, trackers, web seeds and sources; `TorrentManager::inspect` resolves metadata only (URL fetch, local bytes parse or magnet metadata resolution via librqbit list-only), adds no torrent and downloads no payload bytes.
- Add flow: each pending entry has one state: `Waiting`, `Inspecting`, `NeedsReview { safety, inspected }`, `ReadyToAdd(InspectedTorrent)` or `Adding(InspectedTorrent)`; `pump_pending` starts at most 2 `Inspecting`/`Adding` tasks. `handle_inspect_done` runs `safety::assess(&entry.info.origin, &inspected.summary)`. A clean result enters `ReadyToAdd`, and the next pump adds the cached bytes as `AddSource::TorrentBytes` (so the URL/magnet is not fetched or resolved twice). A risky result enters `NeedsReview` with a warning notice; `UiAction::ApprovePending { id }` moves it to `ReadyToAdd` and calls `pump_pending`. If the gate closes or the engine is replaced, `reset_add_tasks` moves `Adding` back to `ReadyToAdd` and `Inspecting` back to `Waiting`; held and ready entries keep the cached inspection for a retry. Stale `InspectDone` results from an older engine generation or a task that is no longer `Inspecting` are ignored without touching the current task's abort handle or state; stale `AddDone` results from an older generation are ignored for rows that still exist. Errors remove the pending row with an error notice as before.
- Rules (local assessment, no scanning service, uploads or telemetry): program/script extensions (including `.msc`, `.inf`, `.url`, `.webloc`, `.scf`) and double extensions, macro-enabled and legacy Office documents (`.doc`, `.xls`, `.ppt`, ...), archives and disk images (`.iso`, `.img`, `.vhd`, `.vhdx`, ...; disguised archive names; stronger warning when the name has video cues but no video file exists), video cues with no video file, descriptive source-name vs torrent-name mismatch, and plain HTTP `.torrent` URLs. Trailing dots and spaces are trimmed before extension checks (Windows ignores them). The report lists the origin, source host, acceptable/exact magnet sources, torrent name, file summary, up to 6 files, tracker hosts, web-seed hosts and up to 8 findings. It is a warning system, not a virus scanner; archives are not opened and a clean result is not a guarantee.
- UI: a `needs_review` pending row shows a red alert icon and `Needs review`; a primary click on it, or `Review safety` in its right-click menu, sets `TransfersState::review_request`. A right-click alone opens the row context menu (`Review safety` and `Remove from queue`) and does not open the dialog. `OxidBitApp` tracks `review_modal_id` and `review_dismissed`, auto-opens the first new held id once when no Add/Remove dialog is open, and draws the `ox_safety_modal` dialog with `Add anyway`, `Remove` and `Close`.
- Tests: app +8 (seven safety scanner tests covering the EZTV-style archive-instead-of-video case, executables/double extensions/macro-capable documents, normal video + origin comparison data, source mismatch/HTTP, archive payload/caps, disk images/legacy documents/shortcuts/trailing dots, and disguised archives with acceptable magnet sources; one backend test `safety_review_holds_risky_torrent_until_user_approves` for stale-generation ignore, hold → report/UI mapping → approve → cached metadata added), gui +4 (safety dialog opens, fits and `Add anyway` emits `ApprovePending`; held pending-row primary click requests review; `secondary_click_held_pending_row_opens_review_context_menu` checks that a right-click opens the menu with `Review safety` and `Remove from queue` without opening the dialog, that `Review safety` opens it, and that `Remove from queue` emits `RemovePending`; `pending_row_without_review_has_only_remove_in_context_menu` checks that a non-held row menu has only `Remove from queue` and emits `RemovePending`), torrent +6 (3 metadata summary parser tests, magnet info parsing, inspect bytes without adding/downloading, and loopback `.torrent` URL fetch without adding/downloading; invalid magnet and URL inspection errors are also asserted).

### Installer and release workflow

- `installer/oxidbit.iss` is compiled with Inno Setup 6.7.4 on GitHub Actions to `OxidBit-Setup-<version>.exe`. Stable AppId `{8D2F6B7A-4C1E-4E8B-9F42-6A7D0C3B5E91}`, `PrivilegesRequired=lowest`, default dir `%LOCALAPPDATA%\Programs\OxidBit`, Start Menu shortcut, optional Desktop shortcut, Add/Remove Programs entry, app icon from `assets/oxidbit.ico`. `CloseApplications=force` lets Restart Manager close a running OxidBit; `RestartApplications=no`; do not add `AppMutex` (Setup checks it before Restart Manager and `/SUPPRESSMSGBOXES` would cancel silent updates). Silent `[Run]` relaunches OxidBit unless `/launch=0`.
- `.github/workflows/windows-build.yml`: every `push` and manual `workflow_dispatch` runs the build job: tests, release build, smoke, pinned Inno Setup install (URL/SHA-256 checked), installer build, installer smoke test (silent per-user install to a temp dir with `/launch=0`, `--version`, no relaunch process, silent uninstall), stage `oxidbit.exe` and `OxidBit-Setup-<version>.exe`, record the installer SHA-256 as a build output, upload artifact `oxidbit-windows-x64`. The release job checks the downloaded installer SHA-256 against that output before publishing.
- Release job runs only when a tag `v<Cargo.toml version>` is pushed or `workflow_dispatch` runs on `main` with `release=true` (optional `tag`, `prerelease`). It validates the tag and all four assets, then creates a NEW release with generated notes and no asset-overwrite path. It rejects an existing release for that tag (bump `[workspace.package] version` before another release) and rejects a tag that already points at a different commit. `prerelease=true` marks a newly created release as a pre-release. Ordinary pushes never publish a release. Release only when the user asks: bump workspace version to a higher version, commit/push to `main`, then push tag `v<version>` or run `gh workflow run windows-build.yml -f release=true`. `v0.1.0` has only `oxidbit.exe` and predates the installer/updater. `v0.2.0` adds `OxidBit-Setup-0.2.0.exe`; its GitHub Actions run compiles the installer, runs the silent install, installed-version check and uninstall smoke test, and publishes both assets. `v0.3.1` passed the tests, release smoke, installer compile and the silent install / installed-version / uninstall smoke test, and published `oxidbit.exe` and `OxidBit-Setup-0.3.1.exe` with `sha256:` asset digests, so the updater in 0.3.0 offers `v0.3.1`. `v0.3.2` passed the tests, release smoke, installer compile and the silent install / installed-version / uninstall smoke test, and published `oxidbit.exe` and `OxidBit-Setup-0.3.2.exe` with `sha256:` asset digests, so the updater in 0.3.1 offers `v0.3.2`. `v0.5.0` is the previous published release and `v0.5.1` is the current release. The workspace version is now `0.5.1`. Release jobs build Linux x86_64 and macOS arm64 archives and publish `oxidbit-linux-x86_64.tar.gz` and `oxidbit-macos-arm64.tar.gz` alongside the Windows assets. Windows code signing is optional via repository secrets `WINDOWS_CERT_PFX_BASE64` and `WINDOWS_CERT_PASSWORD`; without them the Windows files stay unsigned. The live in-app update check, download, silent update, relaunch, real borderless window drag and resize, and high-DPI layout are not covered by CI.
- Test baseline: `cargo test --workspace --locked` = 380 unit tests + 1 doc test pass (6 ignored: 4 live plus the GUI performance benchmark and torrent integration soak test): app 116, blocklist 17, gui 75 (1 ignored benchmark), platform 33, torrent 43 plus 1 ignored integration test, trackers 23 (1 ignored), vpn 41 (1 ignored), wireguard 32 (2 ignored). The 0.5 additions (sequential download, completion move/extract, custom labels, localization, PEX toggle, clear logs/history) add 13 workspace tests: app +12 (zip/tar.gz/gz extraction and zip safety, completion move/extract and overwrite protection, log clearing, the torrent options store, completion removal when the engine stopped during a move, and removal of moved torrents when extraction fails) and gui +1 (translation table fallback); vendored `librqbit` `chunk_tracker` tests cover sequential piece ordering. Tray icon and hide-to-tray add 8 tests: app +5 (`TrayWindowState` state-machine tests), gui +1 (`shell_requests_clear_after_handling`), platform +2 (`single_instance_reports_activation_requests_once`, `tray_tooltip_fills_and_truncates_the_buffer`). Tray settings add 4 tests: app +3 (`tray_options_default_on_for_old_settings_and_round_trip`, `tray_settings_choose_taskbar_minimize_and_close_to_exit`, `close_to_tray_off_latches_exit_for_system_and_titlebar_close`), gui +1 (`tray_switches_sync_into_the_settings_draft`). The tray and settings follow-ups add 25 tests: app +20 (shell state-machine tests in `shell.rs` for mixed switches, `--minimized`, tray Exit with switches off, Show tray icon off/on, second launch restoring a taskbar-minimized window, tray tooltip/status text, gate-closed warning, `ShellExit` close routing, shutdown-once behavior, CancelClose while stopping and timeout close, and `TrayPresenter` change-only updates; `window_state.rs` placement save/load/sanitize tests plus `WindowPlacementTracker` observe/maximize/flush), gui +1 (`switch_accessibility_names_the_switch_and_describes_it`), platform +4 (`startup_command_quotes_the_executable_path`, `startup_value_name_is_stable`, `notification_buffers_truncate_and_terminate`, `menu_command_ids_are_distinct`). Pre-download safety adds 18 workspace tests: app +8, gui +4, torrent +6. The held-row right-click fix adds 2 GUI pointer tests: a secondary click opens the context menu without the Safety check dialog, and a row without review has only `Remove from queue`. Reliability/speed pass added updater SHA-256 checks, local redacted rotating log, durable atomic state writes/backups, WireGuard transactional/stale cleanup and IPv6 guard, blocklist k-way merge/parallel refresh/write-failure handling, lightweight summary snapshots with detail caching, Arc/dedup UI model, virtualized transfers table/cached ordering, plus benchmark/soak commands documented in README. Audit pass added 2 gate tests (cleartext owner source cannot pass alone, public IP tie returns none), the VPN-tab phase test, and the status-bar external-IP chip test. Latest growth: app +5 (file-priority store, backend action/persistence/held-engine tests, non-Windows update-capability test), torrent +2 (`FilePriority` labels/serde plus a real local 3-file priority/pause/resume/restore test), gui +2 (file-priority menu labels/pills plus a real egui pointer test for the Files tab right-click menu), platform +1 (`Unsupported` error display); vpn stayed at 39 after replacing the two PowerShell snapshot tests with `sockaddr_conversion_handles_ipv4_and_ipv6` and `native_snapshot_is_internally_consistent`; vendored `librqbit` adds 4 standalone tests for priority ordering, queued-piece order and `DoNotDownload` exclusion. The redesign added three GUI tests: synthetic pointer clicks for the Transfers toolbar and sidebar controls, and a Completed/Paused smart-view count-disjointness check. `cargo test -p oxidbit-gui --example demo` adds 1 test. The standalone `vendor/librqbit-tracker-comms` crate passes 16 unit tests with 1 ignored (`cargo test --manifest-path vendor/librqbit-tracker-comms/Cargo.toml --lib`), including the 4 tracker-status tests and 2 announce-event state tests. Latest growth: torrent +4 (3 `RateWindow` unit tests and the loopback test `seeder_and_leecher_snapshots_list_live_peer_speeds`, which asserts both snapshots list live peer speeds in both directions), gui +11 (8 Torrent Health logic/sort/column-width tests, the sidebar quick-action layout regression test, and 2 pointer tests for the Columns toolbar menu and header right-click menu), plus 6 vendor tracker-comms tests (optional `peers` response, UDP retransmit, UDP timeout message, 3 dual-stack race tests) outside the workspace. Earlier growth: GUI tracker helper/layout tests (+4) and egui pointer-click tests (+3), backend tracker mapping/held-view/action tests (+3), live loopback tracker tests (+3), three live loopback seeding-after-completion tests (+3), plus the 4 tracker-status and 2 announce-event vendor tests outside the workspace. Earlier growth: peer formatting/column layout (+2), statistics aggregation/format (+6) and statistics nav aliases/nav entry (+2); app +1 peer completion/role mapping test; torrent +1 live partial-peer bitfield test (the three existing MSE loopback tests also assert a live remote seeder reports `progress == Some(1.0)` and `is_seed == Some(true)`). `cargo check --workspace` and `cargo check -p oxidbit-gui --examples` pass with only existing workspace manifest warnings. A local release build (`target\release\oxidbit.exe`, GUI subsystem) was made for the console/CLI check; no commit, push, tag, release or version bump was made. Saved upload totals and the persisted Health column setting add 9 tests: app +7 (`health_column_setting_defaults_off_and_round_trips`, `torrent_stats_store_round_trips_and_accumulates`, `upload_growth_counts_new_live_sessions`, `model_shows_saved_upload_total_and_ratio`, `saved_upload_total_survives_restart_and_clears_on_remove` and `clear_finished_and_cancelled_adds_remove_saved_totals` on a loopback engine, `set_health_column_saves_setting_without_engine_restart`) and gui +2 (`health_column_setting_syncs_from_model_and_keeps_local_toggle`, `health_column_change_syncs_into_the_settings_draft`). The app was not launched for this fix; the Health column and upload totals are verified by unit tests only.
