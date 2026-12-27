# OxidBit crate contracts (v0.1)

Project: **OxidBit** — a native Rust BitTorrent client for Windows with a hard NordVPN gate, built-in WireGuard support for official NordVPN `.conf` files, and GitHub tracker lists. Workspace root: `C:\Users\Co2No\veep`.

Do not rename or drop the public items below. You may add more public items. Keep each agent inside the files it owns. Do not edit another crate. Do not edit the workspace root `Cargo.toml`; put extra dependencies in your own crate's `Cargo.toml` with explicit versions.

Windows only. PowerShell is available as `powershell.exe`. Terminal is Git Bash. Use forward slashes in paths. For PowerShell commands from Rust use `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "..."` and hide the console window on Windows (`CREATE_NO_WINDOW = 0x08000000`). Always quote/escape paths safely. Never use `sudo`. Do not change the user's VPN, firewall, registry, or routes outside normal app behavior; tests must not touch real network config.

## Crate: oxidbit-wireguard (agent: wireguard)

Asset licensing: `crates/oxidbit-wireguard/assets/wintun.dll` is the unmodified AMD64 binary from Wintun 0.14.1 under the Wintun Prebuilt Binaries License. Keep `wintun-LICENSE.txt` with it; `assets/README.md` records the source URL, ZIP SHA-256 and DLL SHA-256.

Rust userspace WireGuard client: official WireGuard `.conf` parsing, BoringTun state machine, Wintun adapter, IPv4/IPv6 packet forwarding, endpoints, DNS and routes via PowerShell/Windows networking. `wintun.dll` (amd64) is at `crates/oxidbit-wireguard/assets/wintun.dll`; embed it with `include_bytes!` and extract at runtime to `%LOCALAPPDATA%\OxidBit\runtime\wintun.dll`. Use `boringtun` crate and `wintun` crate. Native Windows only (`#[cfg(windows)]`).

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

Client identity contract: every engine start must set `SessionOptions.peer_id` to OxidBit's Azureus-style peer ID `-OX<version>-` plus 12 random bytes (currently `-OX0100-` for version `0.1.0`; `OX` is the OxidBit client code and the four version digits come from the crate version via `generate_azereus_style`), and set `SessionOptions.client_name_and_version` to `OxidBit/<version>` (`OxidBit/0.1.0`). This makes tracker announces, peer handshakes and the BEP 10 extended handshake `v` field identify OxidBit, not upstream rqbit. The engine HTTP client uses the same name as its User-Agent. DHT is not changed: `librqbit-dht` still builds the node ID (its `-rQ...` default for a fresh DHT store, or the ID saved in `dht.json`), and DHT messages carry no `OxidBit/...` name. Guard tests derive the expected prefix and name from `CARGO_PKG_VERSION`, check a random tail, and use a raw loopback TCP handshake to assert the OxidBit peer ID prefix plus the OxidBit name in the extended handshake.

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
}
impl Default for TorrentConfig { ... } // sane defaults, port 51413, dht true, lsd true, ipv4_only true
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TorrentState { Queued, Metadata, Initializing, Downloading, Seeding, Completed, Paused, Error }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TorrentCategory { Software, Media, Games, Uncategorized }
#[derive(Clone, Debug, Serialize)]
pub struct TorrentFileView { pub index: usize, pub name: String, pub length: u64, pub included: bool }
#[derive(Clone, Debug, Serialize)]
pub struct PeerCountry { pub code: String, pub name: String } // ISO 3166-1 alpha-2 code + English name
pub struct PeerView { pub address: String, pub client: Option<String>, pub country: Option<PeerCountry>, pub download_bps: u64, pub upload_bps: u64, pub downloaded: u64, pub uploaded: u64, pub is_seed: Option<bool> }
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
    pub files: Vec<TorrentFileView>,
    pub peers_detail: Vec<PeerView>,
    pub pieces: Vec<u8>,             // piece map if cheaply available: 1 = have, 0 = missing; empty if not loaded. Cap/sample if huge? Keep up to 4096 entries sampled uniformly; app renders.
    pub error: Option<String>,
    pub added_unix: u64,
    pub sequential: bool,            // false (engine does not expose sequential yet)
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
#[derive(Debug, thiserror::Error)] pub enum TorrentError { ... }

pub struct TorrentManager { /* Send + Sync */ }
impl TorrentManager {
    pub fn new(config: TorrentConfig) -> Self;
    pub fn config(&self) -> TorrentConfig;
    pub fn is_running(&self) -> bool;
    pub async fn start(&self) -> Result<(), TorrentError>; // idempotent; builds session with persistence + fastresume + trackers? (extra trackers per add)
    pub async fn stop(&self); // close session & network completely; safe if not running; keep state for restart
    pub async fn add(&self, source: AddSource, opts: AddOptions) -> Result<usize, TorrentError>; // error if engine stopped; magnet resolution may await (caller handles pending row); overwrite=true
    pub async fn snapshot(&self) -> EngineSnapshot; // non-blocking estimate; all torrents, stats, live speeds, ETA, peers counts, files names, trackers, piece map (sampled <= 4096)
    pub async fn pause(&self, id: usize) -> Result<(), TorrentError>;
    pub async fn resume(&self, id: usize) -> Result<(), TorrentError>;
    pub async fn pause_all(&self) -> Result<(), TorrentError>;
    pub async fn resume_all(&self) -> Result<(), TorrentError>;
    pub async fn remove(&self, id: usize, delete_files: bool) -> Result<(), TorrentError>;
    pub fn set_limits(&self, download_limit_kib: u32, upload_limit_kib: u32) -> Result<(), TorrentError>; // hot-update if librqbit supports; otherwise return Unsupported and app applies on engine restart
    pub fn info_hash_to_id(&self, hash: &str) -> Option<usize>;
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
- Stats: total_bytes = stats.total_bytes, progress_bytes = stats.progress_bytes, downloaded/uploaded from stats. Speeds from `LiveStats` (download_speed/upload_speed fields) or compute from deltas in wrapper; ratio = uploaded/downloaded (0 if downloaded 0); ETA = (total - downloaded)/down_bps when downloading and down_bps > 0; seeds/peers from peer stats or live stats; choose robustly. Do not panic on missing metadata/live.
- Peers: cap to 100 rows sorted; use real peer stats fields. Pieces: `api_dump_haves` returns a bitvec and total; if > 4096, sample indices uniformly to 4096 and mark have accordingly. Files: from details; date/time fields ignore. `save_path` from handle shared options or details output_folder; join torrent name if appropriate? Show the actual output folder path rqbit uses.
- Category heuristic as specified; test it.
- `set_limits`: librqbit `Limits` might allow runtime updates (`session.ratelimits` public). Inspect and implement if possible; otherwise return `TorrentError::Unsupported`; don't lie. For hot update, use the same `LimitsConfig` structure and methods.
- Tests: unit tests for category, ETA/ratio/format helpers. Add an env-gated or normal integration test that starts manager on a random free port with temp dirs, adds a generated tiny `.torrent` (create via librqbit `create_and_serve_torrent` or construct with a known `librqbit_core` helper) or at minimum start/stop/snapshot works, then stop. Do not require external internet for tests. Do not download copyrighted content. `cargo check -p oxidbit-torrent` and `cargo test -p oxidbit-torrent` must pass. If dependency compilation has issues, resolve within your crate.
- Performance: rqbit is the engine; do not throttle polling loops inside it. Snapshot should be cheap enough for 2 Hz. For GUI detail we embed files/peers/pieces in TorrentView; cap sizes.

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

pub struct SingleInstance { /* listener + token */ }
pub enum InstanceRole {
    Primary(SingleInstance),
    Forwarded, // args sent to existing instance
}
impl SingleInstance {
    pub fn acquire_or_forward() -> std::io::Result<InstanceRole>; // binds 127.0.0.1:47823; if in use connects and forwards std::env::args() lines, returns Forwarded; otherwise Primary
    pub fn poll_forwarded(&self) -> Vec<String>; // non-blocking, returns magnet links received since last poll; keep listener thread alive
}
```

- Use `winreg` (HKCU only) for registry; never HKLM (no admin needed). Registering a protocol handler must not modify anything outside HKCU classes. Do not auto-register; app calls on user action. Tests must not modify the real registry or files outside temp dirs; test only pure helpers (magnet extraction, formatting, URL validation) and temp file behaviors.
- `pick_file`/`pick_folder` use `rfd` synchronously (blocking is okay; app calls from blocking task). Patterns for .torrent `("Torrent files", &["torrent"])`, WireGuard `("WireGuard config", &["conf"])`.
- Single instance: TCP listener on 127.0.0.1:47823, line protocol; accept forwarded `magnet:` links and existing `.torrent` file paths (cap 64 KB total/line; ignore anything else). Non-blocking polling. If another instance owns the port, forward each arg line that is a `magnet:` link or an existing `.torrent` path, then return `Forwarded` only after a successful send. If send fails, try acquire again or return an error. If the port is held by an unrelated service that does not answer the protocol, do not crash. Unit tests cover forwarding magnets and `.torrent` paths.
- Also create scripts owned by you: `scripts/register-magnet.ps1` (HKCU registration for current exe path arg), `scripts/unregister-magnet.ps1`, `scripts/build-release.ps1` (cargo build --release, copy exe+dll? wintun embedded so just exe, print path), `scripts/run-dev.ps1`. Keep them simple, safe, idempotent. Do not run registry scripts against the real system. 
- `cargo check -p oxidbit-platform` and `cargo test -p oxidbit-platform` must pass.

## Crate: oxidbit-gui (agent: gui)

Native egui/eframe desktop UI. ONLY this crate. No dependency on other oxidbit crates. Use `eframe = "0.38.1"`, `egui = "0.38.1"`, optional `egui_extras = "0.38"`, `image` (png) for demo screenshot, `serde` not required. Build a polished dark UI that closely matches the mockup (dark slate/navy, orange primary accent, teal secondary, green/orange/red statuses; dense professional layout, not default egui look).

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
    pub notices: Vec<NoticeUi>,
    pub settings_rev: u64,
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
    pub external_ip: Option<String>,             // status bar IP (verified exit IP or direct baseline only)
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
    pub magnet_handler_registered: bool, // both handlers registered
    pub show_external_ip: bool,          // show the status bar external IP chip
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
    pub files: Vec<FileUi>,
    pub peers_detail: Vec<PeerUi>,
    pub pieces: Vec<u8>,
    pub error: Option<String>,
    pub added_unix: u64,
    pub sequential: bool,
}
#[derive(Clone, Debug, Default)]
pub struct FileUi { pub index: usize, pub name: String, pub length: u64, pub included: bool }
#[derive(Clone, Debug, Default)]
pub struct PeerCountryUi { pub code: String, pub name: String }
pub struct PeerUi { pub address: String, pub client: Option<String>, pub country: Option<PeerCountryUi>, pub download_bps: u64, pub upload_bps: u64, pub downloaded: u64, pub uploaded: u64, pub is_seed: Option<bool> }
#[derive(Clone, Debug, Default)]
pub struct PendingUi { pub id: u64, pub label: String, pub state: String, pub error: Option<String> }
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
    AddDroppedFiles(Vec<String>),
    PickTorrentFile,
    Pause(usize),
    Resume(usize),
    PauseAll,
    ResumeAll,
    Remove { id: usize, delete_files: bool },
    SelectTorrent(usize),
    RefreshVpn,
    SetVpnMode(VpnModeUi),
    PickWireGuardConfig,
    ConnectBuiltIn,
    DisconnectBuiltIn,
    OpenNordVpnApp,
    RefreshTrackers,
    ToggleTrackerSource { id: String, enabled: bool },
    AddTrackerSource { url: String, name: Option<String> },
    RemoveTrackerSource { id: String },
    SaveSettings(SettingsUi),
    PickDownloadDir,
    OpenPath(String),
    OpenUrl(String),
    SetMagnetHandler(bool),
    ClearFinished, // optional button; backend can no-op safely
    Quit,          // backend exits
}

pub struct OxidBitApp { /* egui-local state, model, actions */ }
impl OxidBitApp {
    pub fn new(cc: &eframe::CreationContext<'_>, model: UiModel) -> Self; // installs theme/fonts/style
    pub fn set_model(&mut self, model: UiModel); // backend calls at most every ~200ms
    pub fn take_actions(&mut self) -> Vec<UiAction>; // drain queued actions
    pub fn is_close_requested(&self) -> bool; // optional
}
impl eframe::App for OxidBitApp { fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame); }
```

UI requirements (match mockup `image.png` seen in conversation):
- Window title `OxidBit`. Default inner size ~1600x900 (min ~1180x720); dark background near `#0a0f14`, sidebar `#0d141b`, panel `#0f161e`, borders `#1b2733`, text primary `#e6edf3`, muted `#8b99a8`, accent orange `#ff7a1a`, teal `#2ad4c4`, green `#35d07f`, yellow `#f5b942`, red `#ff5c5c`. Subtle rounded panels (4-8px radius), no heavy shadows. Use Segoe UI from `C:\Windows\Fonts\segoeui.ttf` + `seguisb.ttf`/`segoeuib.ttf` if present, fallback default; Consolas for hashes/mono.
- Top bar (~44px): custom orange logo mark + `OxidBit` bold + version pill (`v0.1.0`) + muted tagline `Rust engine · IOCP · Zero-copy`; right side compact metric chips: CPU %, RAM MB, Disk MB/s, Tokio workers. Real values from model.session.
- Left sidebar (~228px wide): STATUS section with colored dots + counts for All, Downloading, Seeding, Completed, Paused, Active. Clicking filters. CATEGORIES: All, Software / ISOs, Media, Games, Uncategorized with counts. TRACKERS: top 4-5 hostnames from trackers.host_counts with right-aligned counts (click jumps to Trackers view). Bottom `ENGINE METRICS` panel (title small caps): `DHT Nodes`, `Active Torrents`, `Listen Port`, `Leak Guard` (ARMED/IDLE), `Tokio Workers` with thin progress bars/decorations; then a VPN status strip at very bottom with shield icon/state (green `VPN VERIFIED` / orange `VPN CHECKING` / red `VPN OFFLINE`), clickable to open VPN view.
- Primary navigation: toolbar icons/buttons for Transfers (default), VPN Gate, Trackers, Settings. Use clear labels: tabs or left nav items `Transfers`, `VPN Gate`, `Trackers`, `Settings` under the logo/top or in toolbar. Mockup top toolbar has `+ Add Magnet / Torrent` (orange filled), `Resume`, `Pause`, `Remove`, `Settings`, plus search field on the right. Keep that for Transfers; use compact nav pills/buttons in top bar or toolbar to switch views: Transfers / VPN Gate / Trackers / Settings. Active view accent underline/pill.
- Transfers view (mockup):
  - Toolbar: orange `+ Add Magnet / Torrent`, `Resume` (green play), `Pause`, `Remove`, `Settings` (nav to settings); search box `Filter torrents...` right; view title/count.
  - Table in a dark panel: columns Name (flex), Size, Progress (bar + percent), Status (colored dot + label), Seeds, Peers, Down Speed, Up Speed, ETA, Ratio; sortable headers (name/size/progress/status/speeds optional), row height ~38px, selected row teal-tinted (#12303a) with left teal accent; hover highlight; clicking selects + emits `SelectTorrent(id)`. Progress bar thin (~4-6px): teal for downloading, green for seeding/completed, yellow for paused, orange for metadata. State labels: Downloading teal/blue, Seeding green, Completed light blue/gray, Paused yellow/orange, Metadata orange, Error red. Speeds right-aligned; down speed teal/green, up speed muted. Empty state when no torrents: clear card with icon, "No torrents yet", gate status hint, button "Add Magnet / Torrent".
  - Pending rows (from model.pending) at top of table or below active: dimmed with spinner + state text ("Waiting for VPN", "Resolving metadata…"). Error pending shown red.
  - Bottom detail pane (~235-270px, resizable optional) for selected torrent: tab bar `General`, `Speed Graph`, `Pieces`, `Peers`, `Trackers`, `Files` (first tab active orange underline; counts on Peers/Trackers/Files). 
    - General: two cards side by side or as mockup: TRANSFER (Time Active formatted from added_unix, Downloaded, Uploaded, Share Ratio; small sparkline optional) and INFORMATION (Save Path with folder button -> OpenPath, Piece Size, Info Hash v1 mono orange with Copy button using ctx.copy_text, Sequential Download showing Disabled). Also a third compact card if space: Gate/VPN state (if closed, warning banner across detail header with "Torrents are stopped until VPN is verified"). When no torrent selected, show helpful hint. 
    - Speed Graph: filled line chart of model.speed_history (download teal, upload orange), gridlines, current/max labels, labels "Down"/"Up".
    - Pieces: visual grid of `torrent.pieces` (wrap rows; teal/green for 1, dark for 0), summary `pieces_have / total_pieces`, legend. If empty, "Piece map appears when metadata is ready."
    - Peers: table with Address, Country (two-letter ISO code badge + English name from the bundled DB-IP Lite database; "—" for private/unknown IPs), Client, Down, Up, Downloaded, Uploaded, Role; small "IP Geolocation by DB-IP (db-ip.com) · CC BY 4.0" attribution at the bottom (hover shows source and license links); cap displayed rows; empty state "No connected peers".
    - Trackers: list of tracker URLs in monospace with copy/open; show "From torrent + GitHub lists" hint.
    - Files: table Name, Size, Included checkbox/pill, index; truncated names with hover full path.
  - Right-bottom corner small floating hint chip or status bar: do NOT include "Ask Gemini"; replace with a subtle `Leak Guard: Armed` or engine status chip. 
- Status bar (~26px): left: `Port 51413` (green dot) · listen status · `Leak guard` state · `DHT: N nodes`; right: `↓ X MiB/s · Y GiB total   ↑ X MiB/s · Y GiB total` colored, plus `VPN: Verified/Closed`.
- VPN Gate view: large gate hero card: shield/status ring; `VPN gate OPEN` green or `VPN gate CLOSED` red/orange; subtext "Torrents start only after the VPN is verified end-to-end." Show last checked time + Refresh button + `Open NordVPN` button (if app installed). Mode selector tabs/cards: `NordVPN app (NordLynx / OpenVPN)` and `Built-in WireGuard (Nord .conf)`. 
  - NordApp mode: steps/checks list from model.vpn.checks (icon pass/fail/pending + label + detail). Show adapter name/IP, default route, exit IP, org/ASN/country. Blocker banner when closed. Hint about qBittorrent-style leaks: traffic must leave through the Nord adapter.
  - Direct mode: explain that no VPN is used and peer traffic is not protected; hide VPN checks and blockers; show leak guard as Off; the add modal warns that downloads use the normal connection.
  - BuiltIn mode: explanation that official NordVPN WireGuard `.conf` is needed (Nord Account → Advanced settings → Set up NordVPN manually → WireGuard → Download config), file pick button (`Choose WireGuard .conf`) showing saved path, summary line, Connect/Disconnect button with busy state, note "Requires Administrator. Disconnect the NordVPN app first to avoid route conflicts." If `!is_admin`, warning that Windows will ask for admin or built-in cannot connect. Same checks list below.
  - Leak guard card: "Engine is held stopped whenever the gate closes. On VPN loss, all torrent traffic stops within ~2 seconds." Show `leak_guard_armed`.
- Trackers view: header "GitHub Tracker Lists", total trackers, last refresh, auto-refresh interval, Refresh Now button (busy spinner), auto-refresh countdown. Source cards/table: toggle checkbox, name, URL (monospace, truncated, click copy/open), tracker count, status/error, last updated, remove button for non-builtin. Add source form: URL input (GitHub blob or raw URL) + optional name + `Add GitHub List` button with validation hint. Show merged host counts on right or below. Note "Lists refresh automatically and are merged into every new torrent." Sources GitHub URLs from backend. 
- Settings view: sections with labels: Downloads (download dir + Browse -> PickDownloadDir, Open folder), Connection (listen port, max peers, DHT, LSD, IPv4-only, peer encryption Off / On / Forced, download/upload limits in KiB/s with 0 = unlimited; explain port forwarding is not available on NordVPN shared IPs), Trackers (auto-refresh hours), Windows integration (Register magnet links toggle -> SetMagnetHandler, status; start minimized), Save Changes button (emits SaveSettings with draft, disabled unless changed), Reset button. Use local draft synced when `model.settings_rev` changes. Validate port 1024..65535, limits reasonable. Show note that changing port/DHT restarts engine and torrents resume after VPN check.
- Add modal: large overlay panel (center/right) with title "Add Magnet / Torrent"; multiline text box for magnet link or `.torrent` URL/path; buttons `Add` (orange, parses/validates magnet:? or http(s) or existing-looking path; emits AddInput), `Choose .torrent` (emits PickTorrentFile), `Cancel`. If `!vpn.gate_open`, show an info banner: "VPN gate is closed. Additions wait in a secure queue and start only after VPN verification." Also support drag-and-drop files/text anywhere: dropped files -> AddDroppedFiles(paths); dropped text containing magnet -> AddInput. Handle window close: let eframe close normally; `Quit` action maybe not needed but implement in menu/close button.
- Remove flow: toolbar Remove or row context menu opens a small confirm modal: "Remove Torrent" with checkbox "Also delete downloaded files" (default off) and buttons Cancel / Remove (red). Emits `Remove { id, delete_files }`. Also row right-click menu with Pause/Resume, Remove, Copy Info Hash, Open Folder.
- Notices: draw toasts in bottom-right above status bar from model.notices (color by level, auto backend-expiring). If more than 3, show latest 3.
- State/selection: local selected_id persists unless torrent disappears; emit `SelectTorrent(id)` on change. When model torrents changes, default select first active/downloading torrent if none selected. Filters/search/sort local. Top-bar metrics update from model. All buttons call corresponding actions.
- Fonts/spacing: compact, high information density like mockup, readable 12-14px body. Avoid oversized padding or default egui widgets. Custom paint buttons/toggles where needed for polished look. No emoji font crashes: load `seguiemj.ttf` if present or use simple painted shapes/ASCII symbols; Windows Segoe UI covers symbols like ▲▼▶⏸ (verify glyphs; fall back to text labels). 
- Demo/screenshot support: make an `examples/demo.rs` that launches `OxidBitApp` with a rich demo `UiModel` matching the mockup (8 sample torrents with names like Arch Linux ISO, Big Buck Bunny, Blender source, etc., realistic speeds, history, tracker sources, VPN checks) and supports `--screenshot <path>`: render frames, use egui's screenshot viewport command + `Event::Screenshot` or another reliable method to save a PNG of the window at 1600x900, then exit. If screenshot API is unreliable, still provide demo app and report how to launch it. Also support demo view switching via env `OXIDBIT_DEMO_VIEW=transfers|vpn|trackers|settings|add` (default transfers) so screenshots of each view can be taken.
- `cargo check -p oxidbit-gui` must pass; run the demo screenshot if feasible and inspect the PNG yourself to fix obvious layout issues. Do not edit other crates.

## Crate: oxidbit-app (integrator: Buffy — do not edit by other agents)

Final binary wiring backend state, background runtime, gate loop, settings persistence, pending queue, source refresh, single instance, magnet protocol, GUI. Not in agent scope.
