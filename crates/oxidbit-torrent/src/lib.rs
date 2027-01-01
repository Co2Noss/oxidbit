//! OxidBit torrent engine wrapper.
//!
//! This crate wraps the real [`librqbit`] BitTorrent engine behind a small,
//! UI-friendly service API. It owns no sockets until [`TorrentManager::start`]
//! is called and closes all of them in [`TorrentManager::stop`]. The OxidBit
//! backend keeps the engine stopped whenever the VPN gate is not verified.
//!
//! Design notes:
//! - Session persistence (JSON + fast-resume bitfields) is stored under
//!   [`TorrentConfig::state_dir`], so stopping and restarting the engine for a
//!   VPN drop restores the same torrent list.
//! - Download and upload limits are applied to the session and can be updated
//!   at runtime; new and restored torrents both obey them.
//! - `AddOptions::save_path = None` uses the session download directory. For
//!   multi-file torrents rqbit creates a subfolder named after the torrent.
//!   Passing `Some(path)` pins the exact output directory.
//! - Peer connections use MSE/PE (Message Stream Encryption, also called
//!   protocol encryption) like qBittorrent: off, on (prefer encrypted, fall
//!   back to plain), or forced (encrypted peers only).
//! - Tracker announces and peer handshakes identify the client as OxidBit:
//!   Azureus-style peer ID `-OX<version>-` (for example `-OX0100-` for
//!   version 0.1.0), extended handshake `v` and HTTP User-Agent
//!   `OxidBit/<version>`.
//! - Trackers passed in [`AddOptions::trackers`] are merged with the
//!   torrent's own announce list by librqbit. rqbit persists them for
//!   magnet-restored torrents; for torrent-file restorations librqbit keeps
//!   the torrent's own announce list. [`TorrentView::trackers`] always shows
//!   the trackers the live engine actually holds for that torrent.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use librqbit::dht::DhtPersistenceConfig;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, DhtSessionConfig,
    FilePriority as EngineFilePriority, ListenerMode, ListenerOptions, ManagedTorrent, Session,
    SessionOptions, SessionPersistenceConfig, TorrentStats, TorrentStatsState,
};
pub use librqbit::MseMode;
use serde::{Deserialize, Serialize};

mod geoip;
mod magnet;
mod meta;
pub use geoip::{PeerCountry, lookup_country};
pub use magnet::{MagnetInfo, PreparedMagnet, is_bare_info_hash, parse_magnet_info, prepare_magnet_link};
pub use meta::{TorrentMetaFile, TorrentMetaSummary, parse_torrent_summary};

/// Configuration for the torrent engine. All fields are plain data so the
/// backend can persist and edit them.
#[derive(Clone, Debug)]
pub struct TorrentConfig {
    /// Default directory for new torrents.
    pub download_dir: PathBuf,
    /// Directory used for librqbit session persistence and fast-resume data.
    pub state_dir: PathBuf,
    /// TCP listen port for incoming peer connections.
    pub listen_port: u16,
    /// Download limit in KiB/s. `0` means unlimited.
    pub download_limit_kib: u32,
    /// Upload limit in KiB/s. `0` means unlimited.
    pub upload_limit_kib: u32,
    /// Maximum connected peers per torrent (`None` = engine default).
    pub max_peers: Option<usize>,
    /// Enable the DHT.
    pub enable_dht: bool,
    /// Enable local service discovery (LSD).
    pub enable_lsd: bool,
    /// Restrict peer/tracker/DHT sockets to IPv4. Recommended behind NordVPN.
    pub ipv4_only: bool,
    /// Optional PeerBlock P2P blocklist file. When set and not empty, the
    /// engine refuses incoming and outgoing peer connections to listed ranges.
    pub blocklist_file: Option<PathBuf>,
    /// MSE/PE (protocol encryption) mode for peer connections.
    pub mse_mode: MseMode,
    /// Optional network interface to bind engine sockets to (Linux/macOS).
    /// `None` uses the default route. Ignored on Windows; the VPN gate
    /// controls engine start/stop there.
    pub bind_interface: Option<String>,
    /// Optional SOCKS5 proxy URL (`socks5://[user:pass@]host:port`) for peer
    /// connections. `None` connects directly.
    pub proxy_url: Option<String>,
    /// Enable peer exchange (PEX, BEP 11). When false the engine sends no PEX
    /// messages and ignores incoming PEX messages.
    pub pex_enabled: bool,
}

impl Default for TorrentConfig {
    fn default() -> Self {
        let home = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let download_dir = home.join("Downloads").join("OxidBit");
        let state_dir = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("OxidBit").join("session"))
            .unwrap_or_else(|| std::env::temp_dir().join("OxidBit").join("session"));
        Self {
            download_dir,
            state_dir,
            listen_port: 51413,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(200),
            enable_dht: true,
            enable_lsd: true,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Enabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        }
    }
}

impl TorrentConfig {
    fn limits(&self) -> LimitsConfig {
        LimitsConfig {
            upload_bps: kib_to_bps(self.upload_limit_kib),
            download_bps: kib_to_bps(self.download_limit_kib),
        }
    }
}

/// UI-facing torrent state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TorrentState {
    Queued,
    Metadata,
    Initializing,
    Downloading,
    Seeding,
    /// Complete and stopped by the user (or held paused after a VPN stop).
    Completed,
    Paused,
    Error,
}

/// Coarse category derived from the torrent name and file list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TorrentCategory {
    Software,
    Media,
    Games,
    Uncategorized,
}

/// Per-file download priority shown in the Files tab.
///
/// `DoNotDownload` excludes the file from the download (`only_files`). Every
/// other level selects the file; higher levels are fetched first and ties keep
/// file index order. `Normal` is the default for every file.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FilePriority {
    DoNotDownload,
    VeryLow,
    Low,
    #[default]
    Normal,
    High,
    VeryHigh,
    Highest,
}

impl FilePriority {
    /// Menu order used by the UI: Do Not Download first, then lowest to highest.
    pub const ALL: [FilePriority; 7] = [
        FilePriority::DoNotDownload,
        FilePriority::VeryLow,
        FilePriority::Low,
        FilePriority::Normal,
        FilePriority::High,
        FilePriority::VeryHigh,
        FilePriority::Highest,
    ];

    /// Human-readable name.
    pub fn label(self) -> &'static str {
        match self {
            Self::DoNotDownload => "Do Not Download",
            Self::VeryLow => "Very Low",
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
            Self::VeryHigh => "Very High",
            Self::Highest => "Highest",
        }
    }

    /// True when the file is selected for download.
    pub fn is_download(self) -> bool {
        self != Self::DoNotDownload
    }

    fn to_engine(self) -> EngineFilePriority {
        match self {
            Self::DoNotDownload => EngineFilePriority::DoNotDownload,
            Self::VeryLow => EngineFilePriority::VeryLow,
            Self::Low => EngineFilePriority::Low,
            Self::Normal => EngineFilePriority::Normal,
            Self::High => EngineFilePriority::High,
            Self::VeryHigh => EngineFilePriority::VeryHigh,
            Self::Highest => EngineFilePriority::Highest,
        }
    }

    fn from_engine(priority: EngineFilePriority) -> Self {
        match priority {
            EngineFilePriority::DoNotDownload => Self::DoNotDownload,
            EngineFilePriority::VeryLow => Self::VeryLow,
            EngineFilePriority::Low => Self::Low,
            EngineFilePriority::Normal => Self::Normal,
            EngineFilePriority::High => Self::High,
            EngineFilePriority::VeryHigh => Self::VeryHigh,
            EngineFilePriority::Highest => Self::Highest,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TorrentFileView {
    pub index: usize,
    pub name: String,
    pub length: u64,
    /// True when the file is selected for download (`priority != DoNotDownload`).
    pub included: bool,
    /// Download priority selected by the user.
    pub priority: FilePriority,
}

/// Current priority levels for a torrent handle. An engine that never received
/// explicit levels derives them from `only_files`.
fn handle_file_priorities(handle: &ManagedTorrent, file_count: usize) -> Vec<FilePriority> {
    if let Some(levels) = handle.file_priorities() {
        if levels.len() == file_count {
            return levels.into_iter().map(FilePriority::from_engine).collect();
        }
    }
    let only_files = handle.only_files();
    (0..file_count)
        .map(|index| {
            let included = only_files
                .as_ref()
                .is_none_or(|selected| selected.contains(&index));
            if included {
                FilePriority::Normal
            } else {
                FilePriority::DoNotDownload
            }
        })
        .collect()
}

fn apply_file_priorities(
    handle: &ManagedTorrent,
    priorities: &[FilePriority],
) -> Result<(), TorrentError> {
    let levels: Vec<EngineFilePriority> = priorities
        .iter()
        .copied()
        .map(FilePriority::to_engine)
        .collect();
    handle
        .update_file_priorities(&levels)
        .map_err(|e| TorrentError::Engine(format!("{e:#}")))
}

#[derive(Clone, Debug, Serialize)]
pub struct PeerView {
    pub address: String,
    pub client: Option<String>,
    /// Country from the bundled DB-IP Lite database; `None` for private,
    /// reserved or unlisted addresses.
    pub country: Option<PeerCountry>,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub downloaded: u64,
    pub uploaded: u64,
    /// Completion of the torrent on this peer (0.0..=1.0), when known.
    pub progress: Option<f32>,
    pub is_seed: Option<bool>,
}

/// Health of one tracker announce loop, for the UI.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub enum TrackerStateView {
    #[default]
    Idle,
    Announcing,
    Working,
    Error,
}

/// Per-tracker announce status, health, counts and next announce time.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TrackerView {
    pub url: String,
    pub state: TrackerStateView,
    pub last_attempt_unix: Option<u64>,
    pub last_success_unix: Option<u64>,
    pub next_announce_unix: Option<u64>,
    pub interval_secs: Option<u64>,
    /// Seeders reported by the tracker.
    pub seeds: Option<u32>,
    /// Leechers reported by the tracker.
    pub peers: Option<u32>,
    /// Completed downloads reported by the tracker, when it sends that count.
    pub downloaded: Option<u64>,
    /// Peer addresses supplied by the tracker in the last successful announce.
    pub peers_returned: Option<u32>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TorrentView {
    pub id: usize,
    pub info_hash: String,
    pub name: String,
    pub category: TorrentCategory,
    pub state: TorrentState,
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
    pub tracker_details: Vec<TrackerView>,
    pub files: Vec<TorrentFileView>,
    pub peers_detail: Vec<PeerView>,
    /// Sampled piece map (1 = have, 0 = missing). At most 4096 entries.
    pub pieces: Vec<u8>,
    pub error: Option<String>,
    pub added_unix: u64,
    pub sequential: bool,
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
    /// Peer connections refused by the engine blocklist since the last start.
    pub blocked_incoming: u64,
    pub blocked_outgoing: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct EngineSnapshot {
    pub session: SessionView,
    pub torrents: Vec<TorrentView>,
}

/// Cheap per-torrent fields shared by the full and summary views.
struct TorrentBase {
    id: usize,
    info_hash: String,
    name: String,
    state: TorrentState,
    total_bytes: u64,
    downloaded_bytes: u64,
    uploaded_bytes: u64,
    progress: f32,
    download_bps: u64,
    upload_bps: u64,
    seeds: u32,
    peers: u32,
    eta_secs: Option<u64>,
    ratio: f64,
    save_path: String,
    error: Option<String>,
    added_unix: u64,
    sequential: bool,
}

impl TorrentBase {
    #[allow(clippy::too_many_arguments)]
    fn into_view(
        self,
        category: TorrentCategory,
        piece_size: u64,
        total_pieces: u32,
        pieces_have: u32,
        trackers: Vec<String>,
        tracker_details: Vec<TrackerView>,
        files: Vec<TorrentFileView>,
        peers_detail: Vec<PeerView>,
        pieces: Vec<u8>,
    ) -> TorrentView {
        TorrentView {
            id: self.id,
            info_hash: self.info_hash,
            name: self.name,
            category,
            state: self.state,
            total_bytes: self.total_bytes,
            downloaded_bytes: self.downloaded_bytes,
            uploaded_bytes: self.uploaded_bytes,
            progress: self.progress,
            download_bps: self.download_bps,
            upload_bps: self.upload_bps,
            seeds: self.seeds,
            peers: self.peers,
            eta_secs: self.eta_secs,
            ratio: self.ratio,
            save_path: self.save_path,
            piece_size,
            total_pieces,
            pieces_have,
            trackers,
            tracker_details,
            files,
            peers_detail,
            pieces,
            error: self.error,
            added_unix: self.added_unix,
            sequential: self.sequential,
        }
    }
}

#[derive(Clone, Debug)]
pub enum AddSource {
    Magnet(String),
    TorrentBytes(Vec<u8>),
    TorrentUrl(String),
}

#[derive(Clone, Debug)]
pub struct InspectedTorrent {
    /// Read-only summary of the torrent's files, trackers and web seeds.
    pub summary: TorrentMetaSummary,
    /// The raw `.torrent` bytes, ready to add without fetching or resolving again.
    pub torrent_bytes: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct AddOptions {
    /// `None` = session download directory (rqbit adds a folder for multi-file
    /// torrents). `Some(path)` = exact output directory.
    pub save_path: Option<PathBuf>,
    /// Extra trackers (for example from GitHub lists) merged into this torrent.
    pub trackers: Vec<String>,
    pub paused: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TorrentError {
    #[error("torrent engine is not running")]
    NotRunning,
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("failed to start torrent engine on port {port}: {message}")]
    StartFailed { port: u16, message: String },
    #[error("torrent {0} was not found")]
    NotFound(usize),
    #[error("torrent engine error: {0}")]
    Engine(String),
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Sliding-window data rate built from a monotonically increasing byte
/// counter. Rates are averaged over up to [`RateWindow::WINDOW`] so one engine
/// sample without new bytes decays the rate instead of making the UI speed
/// blink off and on.
#[derive(Debug, Default)]
struct RateWindow {
    samples: VecDeque<(Instant, u64)>,
    rate_bps: u64,
}

impl RateWindow {
    /// Samples older than this are dropped when newer ones exist.
    const WINDOW: Duration = Duration::from_secs(3);
    /// Do not compute a rate before this much time has passed.
    const MIN_ELAPSED: Duration = Duration::from_millis(250);
    /// New samples closer than this only refresh the newest counter value.
    /// This keeps the sample count bounded even if callers poll rapidly.
    const MIN_SAMPLE_GAP: Duration = Duration::from_millis(100);
    /// Hard cap on retained samples.
    const MAX_SAMPLES: usize = 64;

    /// Record `counter` at `now` and return the rate in bytes per second.
    /// A counter that goes backwards (engine restart, or a new peer that reuses
    /// an old address) restarts the window instead of reporting a huge spike.
    fn sample(&mut self, now: Instant, counter: u64) -> u64 {
        if let Some((_, last)) = self.samples.back() {
            if counter < *last {
                self.reset();
            }
        }
        match self.samples.back_mut() {
            Some((last_t, last_c)) => {
                if now.saturating_duration_since(*last_t) < Self::MIN_SAMPLE_GAP {
                    // Keep the newest counter value but keep the sample's
                    // original timestamp, so the window still spans time.
                    *last_c = counter;
                } else {
                    self.samples.push_back((now, counter));
                }
            }
            None => self.samples.push_back((now, counter)),
        }
        while self.samples.len() > 2 {
            let Some((oldest_t, _)) = self.samples.front() else {
                break;
            };
            if now.saturating_duration_since(*oldest_t) > Self::WINDOW {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        while self.samples.len() > Self::MAX_SAMPLES {
            self.samples.pop_front();
        }
        let Some((oldest_t, oldest_c)) = self.samples.front().copied() else {
            self.rate_bps = 0;
            return 0;
        };
        let elapsed = now.saturating_duration_since(oldest_t);
        if self.samples.len() < 2 || elapsed < Self::MIN_ELAPSED {
            return self.rate_bps;
        }
        let delta = counter.saturating_sub(oldest_c) as u128;
        let micros = elapsed.as_micros().max(1);
        self.rate_bps = ((delta * 1_000_000) / micros).min(u64::MAX as u128) as u64;
        self.rate_bps
    }

    fn reset(&mut self) {
        self.samples.clear();
        self.rate_bps = 0;
    }
}

/// Rate windows for the session, each torrent, and each peer. librqbit exposes
/// cumulative byte counters only, and its built-in estimators use very short
/// windows (about 0.4 s per torrent), which makes speeds flicker.
#[derive(Debug, Default)]
struct SpeedTracker {
    session_down: RateWindow,
    session_up: RateWindow,
    torrents: HashMap<usize, TorrentRates>,
}

#[derive(Debug, Default)]
struct TorrentRates {
    down: RateWindow,
    up: RateWindow,
    peers: HashMap<String, PeerRates>,
}

#[derive(Debug, Default)]
struct PeerRates {
    down: RateWindow,
    up: RateWindow,
}

impl SpeedTracker {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

struct Inner {
    config: RwLock<TorrentConfig>,
    session: RwLock<Option<Arc<Session>>>,
    /// Serializes start/stop so a VPN loss and reconnect cannot race.
    lifecycle: tokio::sync::Mutex<()>,
    added: Mutex<HashMap<String, u64>>,
    /// Smoothed rates derived from the engine's cumulative counters.
    speeds: Mutex<SpeedTracker>,
}

/// Result of one add request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddOutcome {
    /// Torrent handle id inside the engine.
    pub id: usize,
    /// True when this add created the torrent; false for a duplicate
    /// (`AlreadyManaged`) that already existed in the session.
    pub was_added: bool,
    /// Lowercase info hash of the torrent.
    pub info_hash: String,
}

/// Removes a newly added torrent if the add future is dropped or aborted
/// before it returns (for example when the user cancels a pending add).
struct AddedTorrentGuard {
    session: Arc<Session>,
    id: usize,
    armed: bool,
}

impl AddedTorrentGuard {
    fn new(session: &Arc<Session>, id: usize, armed: bool) -> Self {
        Self {
            session: Arc::clone(session),
            id,
            armed,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for AddedTorrentGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let session = Arc::clone(&self.session);
        let id = self.id;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = session.delete(id.into(), false).await;
            });
        }
    }
}

/// Cheaply cloneable handle to the torrent engine.
#[derive(Clone)]
pub struct TorrentManager {
    inner: Arc<Inner>,
}

impl TorrentManager {
    pub fn new(config: TorrentConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                config: RwLock::new(config),
                session: RwLock::new(None),
                lifecycle: tokio::sync::Mutex::new(()),
                added: Mutex::new(HashMap::new()),
                speeds: Mutex::new(SpeedTracker::default()),
            }),
        }
    }

    pub fn config(&self) -> TorrentConfig {
        self.inner.config.read().expect("config lock").clone()
    }

    pub fn is_running(&self) -> bool {
        self.inner.session.read().expect("session lock").is_some()
    }

    fn session(&self) -> Option<Arc<Session>> {
        self.inner.session.read().expect("session lock").clone()
    }

    /// Start the engine and restore any persisted torrents. Idempotent.
    ///
    /// Call this only after the VPN gate is verified open. Active torrents from
    /// the previous session start immediately; torrents the user paused stay
    /// paused.
    pub async fn start(&self) -> Result<(), TorrentError> {
        let _lifecycle = self.inner.lifecycle.lock().await;
        if self.is_running() {
            return Ok(());
        }
        let config = self.config();
        std::fs::create_dir_all(&config.download_dir)?;
        std::fs::create_dir_all(&config.state_dir)?;

        // Unpack the bundled country database on a blocking thread so the first
        // connected peer does not pay the one-time cost during a snapshot.
        let _ = tokio::task::spawn_blocking(geoip::warm);

        let listen_ip: IpAddr = if config.ipv4_only {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        };
        let listen_addr = SocketAddr::new(listen_ip, config.listen_port);

        let dht = if config.enable_dht {
            Some(DhtSessionConfig {
                bootstrap_addrs: None,
                port: None,
                persistence: Some(DhtPersistenceConfig {
                    dump_interval: Some(Duration::from_secs(60)),
                    config_filename: Some(config.state_dir.join("dht.json")),
                }),
            })
        } else {
            None
        };

        let workers = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 16))
            .unwrap_or(8);

        let mut opts = SessionOptions::default();
        opts.dht = dht;
        // SO_BINDTODEVICE / IP_BOUND_IF are not available on Windows. There
        // the VPN gate (and the WireGuard adapter route) controls the path,
        // so the interface binding option is ignored.
        #[cfg(not(windows))]
        {
            opts.bind_device_name = config
                .bind_interface
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string);
        }
        #[cfg(windows)]
        {
            opts.bind_device_name = None;
        }
        if let Some(proxy_url) = config
            .proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
        {
            // Keep any existing connect options and route peer TCP
            // connections through the SOCKS5 proxy. Invalid URLs fail in
            // Session::new_with_opts and surface as StartFailed below.
            let mut connect = opts.connect.take().unwrap_or_default();
            connect.proxy_url = Some(proxy_url.to_string());
            opts.connect = Some(connect);
        }
        opts.disable_trackers = false;
        opts.fastresume = true;
        opts.persistence = Some(SessionPersistenceConfig::Json {
            folder: Some(config.state_dir.clone()),
        });
        opts.listen = Some(ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr,
            enable_upnp_port_forwarding: false,
            ipv4_only: config.ipv4_only,
            ..Default::default()
        });
        opts.blocklist_url = config
            .blocklist_file
            .as_deref()
            .and_then(blocklist_file_url);
        opts.ratelimits = config.limits();
        opts.peer_limit = config.max_peers;
        opts.disable_local_service_discovery = !config.enable_lsd;
        opts.ipv4_only = config.ipv4_only;
        opts.runtime_worker_threads = Some(workers);
        opts.concurrent_init_limit = Some(8);
        opts.client_name_and_version = Some(format!("OxidBit/{}", env!("CARGO_PKG_VERSION")));
        opts.peer_id = Some(oxidbit_peer_id());
        opts.mse_mode = config.mse_mode;
        opts.disable_pex = !config.pex_enabled;

        let session = Session::new_with_opts(config.download_dir.clone(), opts)
            .await
            .map_err(|e| TorrentError::StartFailed {
                port: config.listen_port,
                message: format!("{e:#}"),
            })?;

        // Seed timestamps for torrents restored from persistence.
        let now = now_unix();
        let restored_hashes: Vec<String> = session.with_torrents(|torrents| {
            torrents
                .map(|(_, handle)| handle.info_hash().as_string())
                .collect()
        });
        {
            let mut added = self.inner.added.lock().expect("added lock");
            for hash in restored_hashes {
                added.entry(hash).or_insert(now);
            }
        }

        *self.inner.session.write().expect("session lock") = Some(session);
        Ok(())
    }

    /// Stop the engine and close its listeners, DHT sockets and peer
    /// connections. Persisted torrent state is kept for the next [`start`].
    pub async fn stop(&self) {
        let _lifecycle = self.inner.lifecycle.lock().await;
        let session = self.inner.session.write().expect("session lock").take();
        if let Some(session) = session {
            // Session::stop pauses all torrents (without changing their
            // persisted pause intent), cancels every child task and waits for
            // teardown. Dropping the last Arc closes remaining resources.
            session.stop().await;
            drop(session);
        }
    }

    /// Resolve a magnet or read/fetch a `.torrent` source and return its
    /// metadata without adding a torrent or downloading any payload data.
    /// Extra trackers are merged into magnet resolution only; they are not
    /// needed for a local `.torrent` file or URL.
    pub async fn inspect(
        &self,
        source: AddSource,
        extra_trackers: Vec<String>,
    ) -> Result<InspectedTorrent, TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let trackers = clean_trackers(&extra_trackers);
        let (add, requested_hash) = match source {
            AddSource::Magnet(magnet) => {
                let prepared = prepare_magnet_link(&magnet).map_err(TorrentError::InvalidInput)?;
                (
                    AddTorrent::from_url(prepared.magnet),
                    Some(prepared.info_hash),
                )
            }
            AddSource::TorrentUrl(url) => {
                let url = url.trim().to_string();
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(TorrentError::InvalidInput(
                        "expected an http:// or https:// URL pointing to a .torrent file".into(),
                    ));
                }
                (AddTorrent::from_url(url), None)
            }
            AddSource::TorrentBytes(bytes) => {
                if bytes.is_empty() {
                    return Err(TorrentError::InvalidInput(
                        "the selected .torrent file is empty".into(),
                    ));
                }
                (AddTorrent::from_bytes(bytes), None)
            }
        };
        let opts = AddTorrentOptions {
            paused: false,
            overwrite: false,
            list_only: true,
            trackers: (!trackers.is_empty()).then_some(trackers),
            ..Default::default()
        };
        let response = session
            .add_torrent(add, Some(opts))
            .await
            .map_err(|e| TorrentError::Engine(format!("{e:#}")))?;
        let AddTorrentResponse::ListOnly(list) = response else {
            return Err(TorrentError::Engine(
                "the engine returned full metadata when only a safety check was requested"
                    .into(),
            ));
        };
        let info_hash = list.info_hash.as_string();
        if let Some(requested_hash) = &requested_hash {
            if &info_hash != requested_hash {
                return Err(TorrentError::Engine(format!(
                    "resolved metadata info hash {info_hash} does not match requested info hash {requested_hash}"
                )));
            }
            magnet::verify_torrent_hash(requested_hash, list.torrent_bytes.as_ref())
                .map_err(TorrentError::Engine)?;
        }
        let summary = parse_torrent_summary(list.torrent_bytes.as_ref())
            .map_err(TorrentError::InvalidInput)?;
        Ok(InspectedTorrent {
            summary,
            torrent_bytes: list.torrent_bytes.to_vec(),
        })
    }

    /// Add a magnet link, `.torrent` bytes or an HTTP(S) `.torrent` URL.
    ///
    /// Adding a magnet awaits metadata resolution, so callers should normally
    /// run this in a background task and show a pending row meanwhile.
    pub async fn add(
        &self,
        source: AddSource,
        opts: AddOptions,
    ) -> Result<AddOutcome, TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let config = self.config();

        let trackers = clean_trackers(&opts.trackers);

        let (add, is_magnet, requested_hash) = match source {
            AddSource::Magnet(magnet) => {
                let prepared = prepare_magnet_link(&magnet).map_err(TorrentError::InvalidInput)?;
                (
                    AddTorrent::from_url(prepared.magnet),
                    true,
                    Some(prepared.info_hash),
                )
            }
            AddSource::TorrentUrl(url) => {
                let url = url.trim().to_string();
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(TorrentError::InvalidInput(
                        "expected an http:// or https:// URL pointing to a .torrent file".into(),
                    ));
                }
                (AddTorrent::from_url(url), false, None)
            }
            AddSource::TorrentBytes(bytes) => {
                if bytes.is_empty() {
                    return Err(TorrentError::InvalidInput(
                        "the selected .torrent file is empty".into(),
                    ));
                }
                (AddTorrent::from_bytes(bytes), false, None)
            }
        };

        // A paused magnet must still resolve its metadata. librqbit resolves
        // magnets with tracker announces disabled when `paused` is set, which
        // can stall forever; add it active, pause immediately afterwards, and
        // roll back if the pause fails so a paused request never keeps running.
        let pause_after = is_magnet && opts.paused;

        // Default (None) lets rqbit add a torrent-named folder for multi-file
        // torrents. Passing the session download dir explicitly is treated the
        // same way so UI callers cannot accidentally flatten multi-file torrents.
        let output_folder = match opts.save_path {
            Some(path) if path != config.download_dir => {
                std::fs::create_dir_all(&path)?;
                Some(path.into_os_string().into_string().map_err(|_| {
                    TorrentError::InvalidInput("save path is not valid UTF-8".into())
                })?)
            }
            _ => None,
        };

        let add_opts = AddTorrentOptions {
            paused: opts.paused && !pause_after,
            overwrite: true,
            output_folder,
            peer_limit: config.max_peers,
            trackers: (!trackers.is_empty()).then_some(trackers),
            ..Default::default()
        };

        let response = session
            .add_torrent(add, Some(add_opts))
            .await
            .map_err(|e| TorrentError::Engine(format!("{e:#}")))?;
        let (was_added, handle) = match response {
            AddTorrentResponse::Added(_, handle) => (true, handle),
            AddTorrentResponse::AlreadyManaged(_, handle) => (false, handle),
            AddTorrentResponse::ListOnly(_) => {
                return Err(TorrentError::Engine(
                    "the engine returned a list-only response".into(),
                ));
            }
        };
        let id = handle.id();
        let hash = handle.info_hash().as_string();
        // If this future is aborted after the engine accepted a new torrent,
        // the guard deletes that torrent. Duplicates (`was_added == false`)
        // are never touched.
        let mut rollback = AddedTorrentGuard::new(&session, id, was_added);

        // Verify the resolved torrent against the hash named by the magnet.
        // librqbit checks the metadata SHA-1 while receiving it, but OxidBit
        // must not accept a handle that names a different torrent (for example
        // after a parser disagreement or a session id collision). Remove the
        // torrent if anything does not match the requested info hash.
        if let Some(requested_hash) = &requested_hash {
            let verified =
                magnet::verify_magnet_response(&session, &handle, was_added, requested_hash).await;
            if let Err(err) = verified {
                // verify_magnet_response already deleted a newly added torrent.
                rollback.disarm();
                return Err(err);
            }
        }

        if pause_after {
            if let Err(e) = session.pause(&handle).await {
                if was_added {
                    let _ = session.delete(id.into(), false).await;
                }
                rollback.disarm();
                return Err(TorrentError::Engine(format!(
                    "torrent was added but could not be paused: {e:#}"
                )));
            }
        }

        // librqbit 9.1 restores torrents from the persisted .torrent bytes but
        // does not re-apply the separately persisted tracker set. Write the
        // merged tracker list (torrent + GitHub lists) into the persisted
        // .torrent so restored torrents keep announcing to every tracker. The
        // raw `info` dictionary is copied byte-for-byte, so the info hash is
        // unchanged.
        let merged_trackers: Vec<String> = handle
            .shared()
            .trackers
            .iter()
            .map(|u| u.to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if !merged_trackers.is_empty() {
            let torrent_path = config.state_dir.join(format!("{hash}.torrent"));
            let _ = patch_persisted_torrent(&torrent_path, &merged_trackers);
        }

        self.inner
            .added
            .lock()
            .expect("added lock")
            .entry(hash.clone())
            .or_insert_with(now_unix);
        rollback.disarm();
        Ok(AddOutcome {
            id,
            was_added,
            info_hash: hash,
        })
    }

    /// Take a full point-in-time snapshot for the UI, including file lists,
    /// tracker health, peer rows and the sampled piece map. Never blocks on
    /// network I/O; at most locks torrent state briefly. Call this at a lower
    /// cadence and prefer [`Self::snapshot_summary`] for frequent refreshes.
    pub async fn snapshot(&self) -> EngineSnapshot {
        self.snapshot_internal(true).await
    }

    /// Take a cheap point-in-time snapshot for frequent UI refreshes: session
    /// data and per-torrent core fields only. Detail lists (`files`,
    /// `trackers`, `tracker_details`, `peers_detail`, `pieces`) are empty and
    /// the piece fields are zero; merge them from the last full [`Self::snapshot`]
    /// by torrent id. `category` is inferred from the torrent name only.
    pub async fn snapshot_summary(&self) -> EngineSnapshot {
        self.snapshot_internal(false).await
    }

    async fn snapshot_internal(&self, full: bool) -> EngineSnapshot {
        let config = self.config();
        let Some(session) = self.session() else {
            // Engine stopped: drop all windows so a restart starts from zero.
            self.inner.speeds.lock().expect("speeds lock").clear();
            return EngineSnapshot {
                session: SessionView {
                    running: false,
                    listen_port: config.listen_port,
                    download_limit_kib: config.download_limit_kib,
                    upload_limit_kib: config.upload_limit_kib,
                    ..Default::default()
                },
                torrents: Vec::new(),
            };
        };

        let session_stats = session.stats_snapshot();
        let listen_port = session
            .listen_addr()
            .map(|a| a.port())
            .filter(|p| *p != 0)
            .unwrap_or(config.listen_port);
        let dht_nodes = session
            .get_dht()
            .map(|d| {
                let s = d.stats();
                s.routing_table_size
                    .saturating_add(s.routing_table_size_v6)
                    .min(u32::MAX as usize) as u32
            })
            .unwrap_or(0);

        let handles: Vec<Arc<ManagedTorrent>> =
            session.with_torrents(|torrents| torrents.map(|(_, h)| h.clone()).collect());
        let api = full.then(|| Api::new(session.clone(), None));
        let now = Instant::now();
        let mut speeds = self.inner.speeds.lock().expect("speeds lock");
        let session_download_bps = speeds
            .session_down
            .sample(now, session_stats.counters.fetched_bytes);
        let session_upload_bps = speeds
            .session_up
            .sample(now, session_stats.counters.uploaded_bytes);
        let mut torrents: Vec<TorrentView> = handles
            .iter()
            .map(|handle| {
                let rates = speeds.torrents.entry(handle.id()).or_default();
                match api.as_ref() {
                    Some(api) => self.build_torrent_view(api, handle, rates),
                    None => self.build_torrent_summary(handle, rates),
                }
            })
            .collect();
        let live_ids: HashSet<usize> = handles.iter().map(|h| h.id()).collect();
        speeds.torrents.retain(|id, _| live_ids.contains(id));
        drop(speeds);
        torrents.sort_by_key(|t| t.id);

        EngineSnapshot {
            session: SessionView {
                running: true,
                download_bps: session_download_bps,
                upload_bps: session_upload_bps,
                total_downloaded: session_stats.counters.fetched_bytes,
                total_uploaded: session_stats.counters.uploaded_bytes,
                dht_nodes,
                listen_port,
                download_limit_kib: config.download_limit_kib,
                upload_limit_kib: config.upload_limit_kib,
                blocked_incoming: session_stats.counters.blocked_incoming,
                blocked_outgoing: session_stats.counters.blocked_outgoing,
            },
            torrents,
        }
    }

    fn build_torrent_summary(
        &self,
        handle: &Arc<ManagedTorrent>,
        rates: &mut TorrentRates,
    ) -> TorrentView {
        let base = self.torrent_base(handle, rates);
        let category = categorize(&base.name, &[]);
        base.into_view(
            category,
            0,
            0,
            0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    fn build_torrent_view(
        &self,
        api: &Api,
        handle: &Arc<ManagedTorrent>,
        rates: &mut TorrentRates,
    ) -> TorrentView {
        let metadata = handle.metadata.load_full();
        let mut files: Vec<TorrentFileView> = Vec::new();
        let mut piece_size: u64 = 0;
        let mut total_pieces_from_meta: u32 = 0;
        if let Some(meta) = &metadata {
            let info = meta.info.info();
            piece_size = info.piece_length as u64;
            total_pieces_from_meta = meta.info.lengths().total_pieces();
            let priorities = handle_file_priorities(handle, meta.file_infos.len());
            for (index, fd) in meta.info.iter_file_details().enumerate() {
                let priority = priorities.get(index).copied().unwrap_or_default();
                files.push(TorrentFileView {
                    index,
                    name: fd.filename.to_string(),
                    length: fd.len,
                    included: priority.is_download(),
                    priority,
                });
            }
        }

        // Custom trackers passed at add time are merged into shared.trackers
        // by librqbit 9.1, so this is the live engine's authoritative set.
        let trackers: Vec<String> = handle
            .shared()
            .trackers
            .iter()
            .map(|u| u.to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let live_active = handle.live().is_some();
        let tracker_statuses = if live_active {
            handle.tracker_statuses()
        } else {
            Vec::new()
        };
        let tracker_details = build_tracker_details(&trackers, &tracker_statuses, live_active);

        let mut base = self.torrent_base(handle, rates);
        let category = categorize(&base.name, &files);
        let mut peers_detail = collect_peer_details(handle, &mut rates.peers);
        if base.peers == 0 && !peers_detail.is_empty() {
            base.peers = peers_detail.len().min(u32::MAX as usize) as u32;
        }
        peers_detail.truncate(100);

        let (pieces, pieces_have, total_pieces) =
            collect_pieces(api, base.id, total_pieces_from_meta);
        base.into_view(
            category,
            piece_size,
            total_pieces,
            pieces_have,
            trackers,
            tracker_details,
            files,
            peers_detail,
            pieces,
        )
    }

    /// Fields shared by the full and summary views. Everything here is cheap:
    /// torrent stats, live counters and rate windows, no metadata/file/peer walk.
    fn torrent_base(
        &self,
        handle: &Arc<ManagedTorrent>,
        rates: &mut TorrentRates,
    ) -> TorrentBase {
        let stats: TorrentStats = handle.stats();
        let id = handle.id();
        let info_hash = handle.info_hash().as_string();
        let name = handle
            .name()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Torrent {}", &info_hash[..info_hash.len().min(12)]));

        let live = stats.live.as_ref();
        let (download_bps, upload_bps) = match live {
            Some(l) => {
                let now = Instant::now();
                (
                    rates.down.sample(now, l.snapshot.fetched_bytes),
                    rates.up.sample(now, l.snapshot.uploaded_bytes),
                )
            }
            None => {
                // Paused or not live yet: no speed, and start fresh on resume.
                rates.down.reset();
                rates.up.reset();
                (0, 0)
            }
        };
        let peers = live.map(|l| l.snapshot.peer_stats.live).unwrap_or(0);
        let seeds = live
            .map(|l| l.snapshot.peer_stats.live_seeders)
            .unwrap_or(0);

        let total_bytes = stats.total_bytes;
        let downloaded_bytes = stats.progress_bytes;
        let uploaded_bytes = stats.uploaded_bytes;
        let progress = if total_bytes > 0 {
            (downloaded_bytes as f64 / total_bytes as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let state = map_state(&stats, progress);
        let eta_secs = if state == TorrentState::Downloading && download_bps > 0 {
            estimate_eta(total_bytes, downloaded_bytes, download_bps)
        } else {
            None
        };
        let ratio = if downloaded_bytes > 0 {
            uploaded_bytes as f64 / downloaded_bytes as f64
        } else {
            0.0
        };
        let save_path = handle.output_folder().to_string_lossy().into_owned();
        let added_unix = self
            .inner
            .added
            .lock()
            .expect("added lock")
            .get(&info_hash)
            .copied()
            .unwrap_or(0);
        let error = stats.error;

        TorrentBase {
            id,
            info_hash,
            name,
            state,
            total_bytes,
            downloaded_bytes,
            uploaded_bytes,
            progress,
            download_bps,
            upload_bps,
            seeds,
            peers,
            eta_secs,
            ratio,
            save_path,
            error,
            added_unix,
            sequential: handle.sequential(),
        }
    }

    fn handle(
        &self,
        session: &Arc<Session>,
        id: usize,
    ) -> Result<Arc<ManagedTorrent>, TorrentError> {
        session.get(id.into()).ok_or(TorrentError::NotFound(id))
    }

    /// Ask the engine to reannounce one tracker, or all active trackers for
    /// the torrent. Returns the number of active trackers that matched.
    pub fn reannounce_trackers(
        &self,
        id: usize,
        tracker: Option<&str>,
    ) -> Result<usize, TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        Ok(handle.reannounce_trackers(tracker))
    }

    /// Turn sequential download on or off for one torrent. Pieces of each
    /// selected file are then requested from the start of the file to the end,
    /// in file-priority order. Takes effect on the next piece request and
    /// survives pause/resume.
    pub fn set_sequential(&self, id: usize, sequential: bool) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        handle.set_sequential(sequential);
        Ok(())
    }

    /// Set the download priority of one file of a torrent.
    ///
    /// `DoNotDownload` removes the file from `only_files`; every other level
    /// selects it and orders downloads from highest to lowest priority. Works
    /// for live, paused and initializing torrents.
    pub fn set_file_priority(
        &self,
        id: usize,
        file_index: usize,
        priority: FilePriority,
    ) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        let metadata = handle
            .metadata
            .load_full()
            .ok_or_else(|| TorrentError::Engine("torrent metadata is not available yet".into()))?;
        let file_count = metadata.file_infos.len();
        if file_index >= file_count {
            return Err(TorrentError::InvalidInput(format!(
                "file index {file_index} is out of range for torrent {id} ({file_count} files)"
            )));
        }
        let mut levels = handle_file_priorities(&handle, file_count);
        if levels[file_index] == priority {
            return Ok(());
        }
        levels[file_index] = priority;
        apply_file_priorities(&handle, &levels)
    }

    /// Replace every file priority of a torrent. `priorities.len()` must match
    /// the torrent's file count. Used to restore priorities saved by the backend.
    pub fn set_file_priorities(
        &self,
        id: usize,
        priorities: &[FilePriority],
    ) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        let metadata = handle
            .metadata
            .load_full()
            .ok_or_else(|| TorrentError::Engine("torrent metadata is not available yet".into()))?;
        let file_count = metadata.file_infos.len();
        if priorities.len() != file_count {
            return Err(TorrentError::InvalidInput(format!(
                "expected {file_count} file priorities for torrent {id}, got {}",
                priorities.len()
            )));
        }
        apply_file_priorities(&handle, priorities)
    }

    pub async fn pause(&self, id: usize) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        if handle.is_paused() {
            return Ok(());
        }
        session
            .pause(&handle)
            .await
            .map_err(|e| TorrentError::Engine(format!("{e:#}")))
    }

    pub async fn resume(&self, id: usize) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        if !handle.is_paused() {
            return Ok(());
        }
        session
            .unpause(&handle)
            .await
            .map_err(|e| TorrentError::Engine(format!("{e:#}")))
    }

    pub async fn pause_all(&self) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handles: Vec<_> = session.with_torrents(|t| {
            t.filter(|(_, h)| !h.is_paused())
                .map(|(_, h)| h.clone())
                .collect()
        });
        let mut first_error = None;
        for handle in handles {
            if let Err(e) = session.pause(&handle).await {
                let msg = format!("{e:#}");
                // Already paused/racing pause is harmless.
                if !handle.is_paused() && first_error.is_none() {
                    first_error = Some(msg);
                }
            }
        }
        match first_error {
            Some(msg) => Err(TorrentError::Engine(msg)),
            None => Ok(()),
        }
    }

    pub async fn resume_all(&self) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handles: Vec<_> = session.with_torrents(|t| {
            t.filter(|(_, h)| h.is_paused())
                .map(|(_, h)| h.clone())
                .collect()
        });
        let mut first_error = None;
        for handle in handles {
            if let Err(e) = session.unpause(&handle).await {
                if first_error.is_none() {
                    first_error = Some(format!("{e:#}"));
                }
            }
        }
        match first_error {
            Some(msg) => Err(TorrentError::Engine(msg)),
            None => Ok(()),
        }
    }

    pub async fn remove(&self, id: usize, delete_files: bool) -> Result<(), TorrentError> {
        let session = self.session().ok_or(TorrentError::NotRunning)?;
        let handle = self.handle(&session, id)?;
        let hash = handle.info_hash().as_string();
        session
            .delete(id.into(), delete_files)
            .await
            .map_err(|e| TorrentError::Engine(format!("{e:#}")))?;
        self.inner.added.lock().expect("added lock").remove(&hash);
        Ok(())
    }

    /// Update session rate limits without restarting the engine. Values are in
    /// KiB/s; `0` removes the limit. Takes effect immediately for all torrents.
    pub fn set_limits(
        &self,
        download_limit_kib: u32,
        upload_limit_kib: u32,
    ) -> Result<(), TorrentError> {
        {
            let mut config = self.inner.config.write().expect("config lock");
            config.download_limit_kib = download_limit_kib;
            config.upload_limit_kib = upload_limit_kib;
        }
        if let Some(session) = self.session() {
            session
                .ratelimits
                .set_download_bps(kib_to_bps(download_limit_kib));
            session
                .ratelimits
                .set_upload_bps(kib_to_bps(upload_limit_kib));
        }
        Ok(())
    }

    pub fn info_hash_to_id(&self, hash: &str) -> Option<usize> {
        let session = self.session()?;
        let wanted = hash.trim();
        session.with_torrents(|torrents| {
            let mut found = None;
            for (id, handle) in torrents {
                if handle.info_hash().as_string().eq_ignore_ascii_case(wanted) {
                    found = Some(id);
                    break;
                }
            }
            found
        })
    }
}

/// Convert a non-empty blocklist file into a `file://` URL for librqbit's
/// blocklist loader. Missing or empty files disable the blocklist instead of
/// failing engine startup.
fn blocklist_file_url(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    url::Url::from_file_path(path)
        .ok()
        .map(|url| url.to_string())
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn version_part(part: &str) -> u8 {
    let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u8>().unwrap_or(0)
}

/// OxidBit's own version as four numbers for its Azureus-style peer ID.
fn oxidbit_version() -> (u8, u8, u8, u8) {
    let mut parts = env!("CARGO_PKG_VERSION").split('.');
    (
        version_part(parts.next().unwrap_or("0")),
        version_part(parts.next().unwrap_or("0")),
        version_part(parts.next().unwrap_or("0")),
        0,
    )
}

/// Peer ID sent in tracker announces and peer handshakes: `-OX0100-` plus 12
/// random bytes for version 0.1.0. `OX` is OxidBit's two-letter client code.
fn oxidbit_peer_id() -> librqbit::Id20 {
    librqbit::generate_azereus_style(*b"OX", oxidbit_version())
}

/// Convert KiB/s to bytes/s. `0` -> unlimited (`None`). Saturates safely.
fn kib_to_bps(kib: u32) -> Option<NonZeroU32> {
    if kib == 0 {
        None
    } else {
        NonZeroU32::new(kib.saturating_mul(1024))
    }
}

fn clean_trackers(input: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in input {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        let scheme_ok = lower.starts_with("udp://")
            || lower.starts_with("http://")
            || lower.starts_with("https://");
        if !scheme_ok {
            continue;
        }
        // Reject URLs with whitespace.
        if t.chars().any(char::is_whitespace) {
            continue;
        }
        if seen.insert(lower) {
            out.push(t.to_string());
        }
    }
    out
}

fn map_state(stats: &TorrentStats, progress: f32) -> TorrentState {
    match &stats.state {
        TorrentStatsState::Error => TorrentState::Error,
        TorrentStatsState::Initializing { .. } => TorrentState::Initializing,
        TorrentStatsState::Paused => {
            if stats.finished || progress >= 0.999_9 {
                TorrentState::Completed
            } else {
                TorrentState::Paused
            }
        }
        TorrentStatsState::Live => {
            if stats.finished || progress >= 0.999_9 {
                TorrentState::Seeding
            } else {
                TorrentState::Downloading
            }
        }
    }
}

fn estimate_eta(total_bytes: u64, downloaded_bytes: u64, down_bps: u64) -> Option<u64> {
    if down_bps == 0 || downloaded_bytes >= total_bytes {
        return None;
    }
    let remaining = total_bytes - downloaded_bytes;
    Some(remaining / down_bps)
}

fn build_peer_view(
    address: String,
    client: Option<String>,
    download_bps: u64,
    upload_bps: u64,
    downloaded: u64,
    uploaded: u64,
    progress: Option<f32>,
    is_seed: Option<bool>,
) -> PeerView {
    let country = geoip::country_for_address(&address);
    PeerView {
        address,
        client,
        country,
        download_bps,
        upload_bps,
        downloaded,
        uploaded,
        progress: progress.map(|p| p.clamp(0.0, 1.0)),
        is_seed,
    }
}

fn map_tracker_state(state: librqbit::TrackerAnnounceState) -> TrackerStateView {
    match state {
        librqbit::TrackerAnnounceState::Idle => TrackerStateView::Idle,
        librqbit::TrackerAnnounceState::Announcing => TrackerStateView::Announcing,
        librqbit::TrackerAnnounceState::Ok => TrackerStateView::Working,
        librqbit::TrackerAnnounceState::Error => TrackerStateView::Error,
    }
}

/// Join the torrent's tracker URL list with the engine's live announce
/// snapshots. Non-live torrents and missing trackers stay Idle with no stale
/// counts from an earlier run.
fn build_tracker_details(
    trackers: &[String],
    statuses: &[librqbit::TrackerStatusSnapshot],
    live: bool,
) -> Vec<TrackerView> {
    trackers
        .iter()
        .map(|url| {
            if !live {
                return TrackerView {
                    url: url.clone(),
                    ..Default::default()
                };
            }
            let Some(status) = statuses.iter().find(|status| status.url == *url) else {
                return TrackerView {
                    url: url.clone(),
                    ..Default::default()
                };
            };
            TrackerView {
                url: url.clone(),
                state: map_tracker_state(status.state),
                last_attempt_unix: status.last_attempt_unix,
                last_success_unix: status.last_success_unix,
                next_announce_unix: status.next_announce_unix,
                interval_secs: status.interval_secs,
                seeds: status.seeds,
                peers: status.peers,
                downloaded: status.downloaded,
                peers_returned: status.peers_returned,
                last_error: status.last_error.clone(),
            }
        })
        .collect()
}

fn collect_peer_details(
    handle: &Arc<ManagedTorrent>,
    rates: &mut HashMap<String, PeerRates>,
) -> Vec<PeerView> {
    let Some(live) = handle.live() else {
        rates.clear();
        return Vec::new();
    };
    let snapshot = live.per_peer_stats_snapshot(Default::default());
    let now = Instant::now();
    let mut listed = HashSet::with_capacity(snapshot.peers.len());
    let mut peers: Vec<PeerView> = snapshot
        .peers
        .into_iter()
        .map(|(address, stats)| {
            let peer_rates = rates.entry(address.clone()).or_default();
            let download_bps = peer_rates.down.sample(now, stats.counters.fetched_bytes);
            let upload_bps = peer_rates.up.sample(now, stats.counters.uploaded_bytes);
            listed.insert(address.clone());
            build_peer_view(
                address,
                stats.client_name,
                download_bps,
                upload_bps,
                stats.counters.fetched_bytes,
                stats.counters.uploaded_bytes,
                stats.progress,
                stats.is_seed,
            )
        })
        .collect();
    // Forget peers that disconnected so a later peer with the same address
    // starts from a clean window.
    rates.retain(|address, _| listed.contains(address));
    // Peers that moved bytes in either direction sort first, so the peer we
    // are uploading to is at the top (and inside the 100-row UI cap).
    peers.sort_by(|a, b| {
        let a_total = a.downloaded.saturating_add(a.uploaded);
        let b_total = b.downloaded.saturating_add(b.uploaded);
        b_total
            .cmp(&a_total)
            .then_with(|| a.address.cmp(&b.address))
    });
    peers
}

/// Read the real piece bitmap from librqbit and sample it to at most 4096
/// entries for UI transport. Returns (sampled map, pieces have, total pieces).
fn collect_pieces(api: &Api, id: usize, fallback_total: u32) -> (Vec<u8>, u32, u32) {
    const MAX_PIECES: usize = 4096;
    let Ok((bf, total)) = api.api_dump_haves(id.into()) else {
        return (Vec::new(), 0, fallback_total);
    };
    let raw = bf.as_raw_slice();
    let total_usize = total as usize;
    let bit_at = |idx: usize| -> u8 {
        raw.get(idx / 8)
            .map(|b| (b >> (7 - (idx % 8))) & 1)
            .unwrap_or(0)
    };
    let mut pieces_have: u32 = 0;
    for idx in 0..total_usize {
        if bit_at(idx) == 1 {
            pieces_have = pieces_have.saturating_add(1);
        }
    }
    let sampled = if total_usize <= MAX_PIECES {
        (0..total_usize).map(bit_at).collect()
    } else {
        (0..MAX_PIECES)
            .map(|j| {
                let idx = j.saturating_mul(total_usize.saturating_sub(1)) / (MAX_PIECES - 1);
                bit_at(idx.min(total_usize.saturating_sub(1)))
            })
            .collect()
    };
    (sampled, pieces_have, total)
}

// ---------------------------------------------------------------------------
// Persisted .torrent tracker patcher
// ---------------------------------------------------------------------------

/// Add/replace `announce` and `announce-list` in a bencoded torrent while
/// copying every other top-level value (especially `info`) byte-for-byte.
/// Returns `None` if the input is not a well-formed top-level bencode dict.
fn add_trackers_to_torrent_bytes(data: &[u8], trackers: &[String]) -> Option<Vec<u8>> {
    if trackers.is_empty() {
        return None;
    }
    let entries = parse_bencode_top_dict(data)?;
    let mut map: BTreeMap<Vec<u8>, &[u8]> = BTreeMap::new();
    for (key, start, end) in entries {
        if key == b"announce" || key == b"announce-list" {
            continue;
        }
        map.insert(key, &data[start..end]);
    }

    let mut announce = Vec::new();
    encode_bencode_bytes(&mut announce, trackers[0].as_bytes());
    map.insert(b"announce".to_vec(), &announce);

    let mut announce_list = Vec::new();
    announce_list.push(b'l');
    for tracker in trackers {
        announce_list.push(b'l');
        encode_bencode_bytes(&mut announce_list, tracker.as_bytes());
        announce_list.push(b'e');
    }
    announce_list.push(b'e');
    map.insert(b"announce-list".to_vec(), &announce_list);

    let mut out = Vec::with_capacity(data.len() + 64 + announce_list.len());
    out.push(b'd');
    // BTreeMap yields bytewise-sorted keys, which is canonical bencode order.
    for (key, value) in map {
        encode_bencode_bytes(&mut out, &key);
        out.extend_from_slice(value);
    }
    out.push(b'e');
    Some(out)
}

fn encode_bencode_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(bytes);
}

/// Parse the top-level dictionary, returning (key, value_start, value_end).
fn parse_bencode_top_dict(data: &[u8]) -> Option<Vec<(Vec<u8>, usize, usize)>> {
    if data.first() != Some(&b'd') {
        return None;
    }
    let mut entries = Vec::new();
    let mut pos = 1usize;
    loop {
        match *data.get(pos)? {
            b'e' => {
                pos += 1;
                // Reject trailing garbage; the caller only rewrites files it
                // fully understands.
                if pos != data.len() {
                    return None;
                }
                break;
            }
            b'0'..=b'9' => {
                let (key, after_key) = parse_bencode_bytes(data, pos)?;
                let start = after_key;
                let end = skip_bencode_value(data, start)?;
                entries.push((key, start, end));
                pos = end;
            }
            _ => return None,
        }
    }
    Some(entries)
}

fn parse_bencode_bytes(data: &[u8], pos: usize) -> Option<(Vec<u8>, usize)> {
    let mut p = pos;
    let mut len: usize = 0;
    let mut digits = 0usize;
    while let Some(&b) = data.get(p) {
        if b.is_ascii_digit() {
            len = len.checked_mul(10)?.checked_add((b - b'0') as usize)?;
            digits += 1;
            if digits > 10 {
                return None;
            }
            p += 1;
        } else if b == b':' {
            break;
        } else {
            return None;
        }
    }
    if digits == 0 || data.get(p) != Some(&b':') {
        return None;
    }
    p += 1;
    let end = p.checked_add(len)?;
    if end > data.len() {
        return None;
    }
    Some((data[p..end].to_vec(), end))
}

fn skip_bencode_value(data: &[u8], pos: usize) -> Option<usize> {
    match *data.get(pos)? {
        b'i' => {
            let mut p = pos + 1;
            let start = p;
            if matches!(data.get(p), Some(b'-' | b'+')) {
                p += 1;
            }
            let digits_start = p;
            while matches!(data.get(p), Some(b'0'..=b'9')) {
                p += 1;
            }
            if p == digits_start || data.get(p) != Some(&b'e') {
                return None;
            }
            // Leading zeros like i01e are invalid bencode (i0e is fine).
            let digits = &data[digits_start..p];
            if digits.len() > 1 && digits[0] == b'0' {
                return None;
            }
            if p == start && data.get(pos + 1) != Some(&b'0') {
                return None;
            }
            Some(p + 1)
        }
        b'l' => {
            let mut p = pos + 1;
            loop {
                match *data.get(p)? {
                    b'e' => return Some(p + 1),
                    _ => p = skip_bencode_value(data, p)?,
                }
            }
        }
        b'd' => {
            let mut p = pos + 1;
            loop {
                match *data.get(p)? {
                    b'e' => return Some(p + 1),
                    b'0'..=b'9' => {
                        let (_, after_key) = parse_bencode_bytes(data, p)?;
                        let after_value = skip_bencode_value(data, after_key)?;
                        p = after_value;
                    }
                    _ => return None,
                }
            }
        }
        b'0'..=b'9' => parse_bencode_bytes(data, pos).map(|(_, end)| end),
        _ => None,
    }
}

/// Best-effort patch of librqbit's persisted `.torrent` file. Returns Ok(true)
/// when the file was rewritten, Ok(false) when it was missing or unparseable.
fn patch_persisted_torrent(path: &std::path::Path, trackers: &[String]) -> std::io::Result<bool> {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let Some(patched) = add_trackers_to_torrent_bytes(&data, trackers) else {
        return Ok(false);
    };
    if patched == data {
        return Ok(false);
    }
    let tmp = path.with_extension("torrent.tmp");
    std::fs::write(&tmp, &patched)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => {}
        Err(_) => {
            // Windows rename can fail if another handle is open; fall back to
            // an in-place write and clean the temp file.
            std::fs::write(path, &patched)?;
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(true)
}

/// Category heuristic used for sidebar filtering.
pub fn categorize(name: &str, files: &[TorrentFileView]) -> TorrentCategory {
    let lower_name = name.to_ascii_lowercase();

    // Build extension list: file entries when known, otherwise the torrent name.
    let mut exts: Vec<String> = files.iter().filter_map(|f| extension_of(&f.name)).collect();
    if exts.is_empty() {
        if let Some(ext) = extension_of(name) {
            exts.push(ext);
        }
    }

    const GAME_EXTS: &[&str] = &[
        "nsp", "xci", "3ds", "cia", "wad", "wbfs", "rvz", "nds", "xex", "nca",
    ];
    const GAME_KEYWORDS: &[&str] = &[
        "game",
        "repack",
        "fitgirl",
        "dodi",
        "steam",
        "gog",
        "playstation",
        "ps4",
        "ps5",
        "xbox",
        "nintendo",
        "switch",
        "emulator",
        "romset",
        "no-intro",
        "redump",
    ];
    const MEDIA_EXTS: &[&str] = &[
        "mp4", "mkv", "avi", "mov", "wmv", "webm", "flv", "m4v", "mpg", "mpeg", "m2ts", "ts",
        "mp3", "flac", "wav", "aac", "ogg", "opus", "m4a", "wma", "aiff", "srt", "sub", "ass",
        "vtt", "epub", "pdf", "cbz", "cbr", "cbt", "mobi", "azw3", "jpg", "jpeg", "png", "webp",
        "gif", "bmp",
    ];
    const SOFTWARE_EXTS: &[&str] = &[
        "iso", "img", "exe", "msi", "msix", "appx", "dmg", "pkg", "deb", "rpm", "apk", "zip",
        "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "tgz", "appimage", "bat", "cmd", "ps1", "sh",
        "run", "bin",
    ];
    const SOFTWARE_KEYWORDS: &[&str] = &[
        "iso",
        "linux",
        "ubuntu",
        "arch",
        "fedora",
        "debian",
        "mint",
        "manjaro",
        "opensuse",
        "windows",
        "win10",
        "win11",
        "toolchain",
        "sdk",
        "source",
        "installer",
        "setup",
        "portable",
        "office",
        "libreoffice",
        "driver",
        "firmware",
        "distro",
        "netinst",
    ];

    let game_hits = exts
        .iter()
        .filter(|e| GAME_EXTS.contains(&e.as_str()))
        .count();
    let media_hits = exts
        .iter()
        .filter(|e| MEDIA_EXTS.contains(&e.as_str()))
        .count();
    let software_hits = exts
        .iter()
        .filter(|e| SOFTWARE_EXTS.contains(&e.as_str()))
        .count();
    let has_game_kw = GAME_KEYWORDS
        .iter()
        .any(|k| contains_keyword(&lower_name, k));
    let has_soft_kw = SOFTWARE_KEYWORDS
        .iter()
        .any(|k| contains_keyword(&lower_name, k));

    if game_hits > 0 || has_game_kw {
        return TorrentCategory::Games;
    }

    let media_is_primary = if exts.is_empty() {
        false
    } else if files.is_empty() {
        media_hits > 0
    } else {
        media_hits * 2 >= exts.len()
    };
    // A mixed software release such as "Source & Demo Assets" can include a
    // promo video; a software keyword plus a software archive still wins.
    let looks_like_software_bundle = has_soft_kw && software_hits > 0;
    if media_is_primary && !looks_like_software_bundle {
        return TorrentCategory::Media;
    }

    if software_hits > 0 || has_soft_kw || looks_like_software_bundle {
        return TorrentCategory::Software;
    }

    TorrentCategory::Uncategorized
}

fn extension_of(path: &str) -> Option<String> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (_, ext) = file.rsplit_once('.')?;
    let ext = ext.trim().trim_end_matches(['.', ' ']).to_ascii_lowercase();
    if ext.is_empty() || ext.len() > 10 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(ext)
}

fn contains_keyword(haystack: &str, keyword: &str) -> bool {
    // Short keywords need token boundaries so e.g. "iso" does not match
    // "isolation" and "arch" does not match "search".
    if keyword.len() <= 4 {
        haystack
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token == keyword)
    } else {
        haystack.contains(keyword)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librqbit::spawn_utils::BlockingSpawner;
    use librqbit::{CreateTorrentOptions, create_torrent};

    fn expected_oxidbit_peer_prefix() -> [u8; 8] {
        let id = librqbit::generate_azereus_style(*b"OX", oxidbit_version());
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&id.0[..8]);
        prefix
    }

    fn expected_oxidbit_client_name() -> String {
        format!("OxidBit/{}", env!("CARGO_PKG_VERSION"))
    }

    fn file(name: &str, length: u64) -> TorrentFileView {
        TorrentFileView {
            index: 0,
            name: name.to_string(),
            length,
            included: true,
            priority: FilePriority::Normal,
        }
    }

    #[test]
    fn categories_follow_mockup_examples() {
        assert_eq!(
            categorize("Arch Linux 2026.12.01 ISO", &[]),
            TorrentCategory::Software
        );
        assert_eq!(
            categorize(
                "Big Buck Bunny 4K 60fps (Open Movie)",
                &[file("Big Buck Bunny.mp4", 900)]
            ),
            TorrentCategory::Media
        );
        assert_eq!(
            categorize(
                "Blender 4.3 Source & Demo Assets",
                &[file("blender-4.3-src.tar.xz", 900), file("demo.mp4", 100)]
            ),
            TorrentCategory::Software
        );
        assert_eq!(
            categorize(
                "Fedora Workstation 43 Live x86_64",
                &[file("Fedora-WS.iso", 900)]
            ),
            TorrentCategory::Software
        );
        assert_eq!(
            categorize("Wikidata ZIM Dump", &[file("wikidata.zim", 900)]),
            TorrentCategory::Uncategorized
        );
        assert_eq!(
            categorize("Some Game Repack", &[file("setup.exe", 900)]),
            TorrentCategory::Games
        );
        assert_eq!(
            categorize("album", &[file("track.flac", 10), file("track2.mp3", 10)]),
            TorrentCategory::Media
        );
        assert_eq!(
            categorize("random", &[file("a.bin", 1), file("b.bin", 1)]),
            TorrentCategory::Software
        );
        assert_eq!(
            categorize("isolation notes", &[file("notes.txt", 10)]),
            TorrentCategory::Uncategorized
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn engine_handshake_advertises_oxidbit_peer_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let root = tempfile::tempdir().unwrap();
        let source_name = "OxidBit Identity Test";
        let source = root.path().join("seed").join(source_name);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("id.bin"), b"oxidbit identity").unwrap();
        std::fs::write(source.join("readme.txt"), b"oxidbit identity test\n").unwrap();
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(source_name),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let info_hash = created.info_hash();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("seed"),
            state_dir: root.path().join("state"),
            listen_port: port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Enabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        manager.start().await.unwrap();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut ready = false;
        let mut last = String::from("no snapshot");
        for _ in 0..120 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == added.id) {
                last = format!(
                    "state={:?} progress={} pieces={}/{} files={:?}",
                    t.state, t.progress, t.pieces_have, t.total_pieces, t.files
                );
                if t.progress >= 1.0 || t.state == TorrentState::Seeding {
                    ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            ready,
            "identity test torrent did not reach seeding: {last}"
        );

        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut ours = [0u8; 68];
        ours[..20].copy_from_slice(b"\x13BitTorrent protocol");
        // Advertise BEP 10 extended messages so the engine sends its extended handshake.
        ours[25] |= 0x10;
        ours[28..48].copy_from_slice(&info_hash.0);
        ours[48..].copy_from_slice(b"-OX9999-123456789012");
        stream.write_all(&ours).await.unwrap();
        let mut theirs = [0u8; 68];
        tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut theirs))
            .await
            .expect("engine did not send a peer handshake")
            .expect("engine handshake read failed");
        assert_eq!(&theirs[..20], b"\x13BitTorrent protocol");
        assert_eq!(&theirs[28..48], &info_hash.0, "engine handshake info hash");
        assert_eq!(
            &theirs[48..56],
            &expected_oxidbit_peer_prefix()[..],
            "engine handshake must advertise OxidBit's peer ID prefix"
        );
        let client_name = expected_oxidbit_client_name();
        let needle = client_name.as_bytes();
        let mut extra = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !extra.windows(needle.len()).any(|w| w == needle) {
            let mut buf = [0u8; 512];
            match tokio::time::timeout_at(deadline, stream.read(&mut buf)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(n)) => extra.extend_from_slice(&buf[..n]),
                Ok(Err(_)) => break,
            }
        }
        assert!(
            extra.windows(needle.len()).any(|w| w == needle),
            "extended handshake must advertise {}; got {} bytes: {:?}",
            client_name,
            extra.len(),
            String::from_utf8_lossy(&extra)
        );
        drop(stream);
        manager.stop().await;
    }

    #[test]
    fn oxidbit_peer_id_uses_oxidbit_client_code_and_version() {
        let expected = expected_oxidbit_peer_prefix();
        assert!(expected.starts_with(b"-OX"), "client code must be OX");
        assert_eq!(expected[7], b'-', "prefix must end with a dash");
        let first = oxidbit_peer_id();
        assert_eq!(&first.0[..8], &expected);
        let second = oxidbit_peer_id();
        assert_eq!(&second.0[..8], &expected);
        assert_ne!(first.0[8..], second.0[8..], "peer ID tail must be random");
        assert_eq!(
            expected_oxidbit_client_name(),
            format!("OxidBit/{}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn peer_view_resolves_country_from_address() {
        let us = build_peer_view("8.8.8.8:51413".into(), None, 0, 0, 10, 20, Some(0.42), Some(false));
        let country = us.country.expect("public IPv4 peer must resolve");
        assert_eq!(country.code, "US");
        assert_eq!(country.name, "United States");

        let ca = build_peer_view("[2001:4860:4860::8888]:6881".into(), None, 0, 0, 0, 0, Some(1.0), Some(true));
        let country = ca.country.expect("public IPv6 peer must resolve");
        assert_eq!(country.code, "CA");
        assert_eq!(country.name, "Canada");

        assert!(build_peer_view("127.0.0.1:51413".into(), None, 0, 0, 0, 0, None, None).country.is_none());
        assert!(build_peer_view("192.0.2.88:52114".into(), None, 0, 0, 0, 0, Some(0.5), Some(false)).country.is_none());
    }

    #[test]
    fn rate_window_smooths_single_empty_samples() {
        let t0 = Instant::now();
        let mut rate = RateWindow::default();
        assert_eq!(rate.sample(t0, 0), 0);
        assert_eq!(
            rate.sample(t0 + Duration::from_millis(250), 250_000),
            1_000_000
        );
        // One sample without new bytes: the rate decays, it does not drop to 0.
        let held = rate.sample(t0 + Duration::from_millis(500), 250_000);
        assert!(held > 0 && held < 1_000_000, "held rate: {held}");
        // A full window without new bytes decays to zero.
        assert_eq!(rate.sample(t0 + Duration::from_millis(3_500), 250_000), 0);
    }

    #[test]
    fn rate_window_restarts_when_counter_decreases() {
        let t0 = Instant::now();
        let mut rate = RateWindow::default();
        assert_eq!(rate.sample(t0, 1_000_000), 0);
        assert_eq!(
            rate.sample(t0 + Duration::from_secs(1), 3_000_000),
            2_000_000
        );
        // Counter reset: the window starts again, no negative or huge spike.
        assert_eq!(rate.sample(t0 + Duration::from_millis(1_250), 10), 0);
        assert_eq!(
            rate.sample(t0 + Duration::from_millis(1_500), 250_010),
            1_000_000
        );
    }

    #[test]
    fn rate_window_caps_rapid_samples_and_keeps_the_window() {
        let t0 = Instant::now();
        let mut rate = RateWindow::default();
        let mut bps = 0;
        // Poll every 1 ms for 1 s at 1 MB/s: the window must still measure
        // about 1 MB/s and must not grow without bound.
        for ms in 0..=1_000u64 {
            bps = rate.sample(t0 + Duration::from_millis(ms), ms * 1_000);
        }
        assert!(bps > 900_000 && bps < 1_100_000, "rate: {bps}");
        assert!(rate.samples.len() <= RateWindow::MAX_SAMPLES);
        assert!(rate.samples.len() > 2);
        // A long run at 2 MB/s stays near 2 MB/s with a full window.
        for ms in 1_001..=10_000u64 {
            let counter = 1_000_000 + (ms - 1_000) * 2_000;
            bps = rate.sample(t0 + Duration::from_millis(ms), counter);
        }
        assert!(bps > 1_800_000 && bps < 2_200_000, "rate: {bps}");
        assert!(rate.samples.len() <= RateWindow::MAX_SAMPLES);
    }

    #[test]
    fn eta_and_limit_helpers() {
        assert_eq!(estimate_eta(1000, 400, 100), Some(6));
        assert_eq!(estimate_eta(1000, 1000, 100), None);
        assert_eq!(estimate_eta(1000, 0, 0), None);
        assert_eq!(kib_to_bps(0), None);
        assert_eq!(kib_to_bps(1).unwrap().get(), 1024);
        assert_eq!(kib_to_bps(512).unwrap().get(), 512 * 1024);
        assert!(kib_to_bps(u32::MAX).is_some());
    }

    #[test]
    fn blocklist_file_url_requires_a_non_empty_file() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing.p2p");
        assert!(blocklist_file_url(&missing).is_none());
        let empty = root.path().join("empty.p2p");
        std::fs::write(&empty, b"").unwrap();
        assert!(blocklist_file_url(&empty).is_none());
        let list = root.path().join("merged list.p2p");
        std::fs::write(&list, b"oxidbit:1.2.3.0-1.2.3.255\n").unwrap();
        let url = blocklist_file_url(&list).expect("non-empty list must map to a file URL");
        assert!(url.starts_with("file:///"), "unexpected URL: {url}");
        assert!(
            url.ends_with("merged%20list.p2p"),
            "spaces must be percent-encoded: {url}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn engine_starts_with_canonical_blocklist_file() {
        let root = tempfile::tempdir().unwrap();
        let list = root.path().join("merged.p2p");
        std::fs::write(
            &list,
            b"oxidbit:127.0.0.0-127.255.255.255\noxidbit6:2001:db8::-2001:db8::ffff\n",
        )
        .unwrap();
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let config = TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            listen_port: port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: Some(list),
            mse_mode: MseMode::Enabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        };
        let manager = TorrentManager::new(config);
        manager
            .start()
            .await
            .expect("engine must load the canonical P2P blocklist file");
        assert!(manager.is_running());
        let snap = manager.snapshot().await;
        assert!(snap.session.running);
        // The list blocks 127.0.0.0/8. An inbound loopback connection must be
        // refused by the engine blocklist and counted.
        let _probe = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("engine listener should accept the loopback probe");
        let mut blocked_in = 0;
        for _ in 0..40 {
            let snap = manager.snapshot().await;
            blocked_in = snap.session.blocked_incoming;
            if blocked_in >= 1 {
                assert_eq!(snap.session.blocked_outgoing, 0);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            blocked_in >= 1,
            "listed loopback peer was not blocked (blocked_incoming={blocked_in})"
        );
        drop(_probe);
        manager.stop().await;
    }

    #[test]
    fn input_helpers() {
        assert!(is_bare_info_hash(&"a".repeat(40)));
        assert!(is_bare_info_hash(&"A".repeat(32)));
        assert!(!is_bare_info_hash("z".repeat(40).as_str()));
        assert!(!is_bare_info_hash("short"));

        let cleaned = clean_trackers(&[
            "udp://tracker.example:6969/announce".into(),
            " UDP://tracker.example:6969/announce ".into(),
            "wss://ignored.example/ws".into(),
            "http://bad tracker/announce".into(),
            "https://b.example/announce".into(),
        ]);
        assert_eq!(
            cleaned,
            vec![
                "udp://tracker.example:6969/announce",
                "https://b.example/announce"
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_engine_add_pause_limits_persist_remove() {
        // 1. Build a tiny local torrent (two text files, no external network).
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::create_dir_all(&source).unwrap();
        let alpha: Vec<u8> = (0..32_768u32).map(|i| (i % 251) as u8).collect();
        let beta: Vec<u8> = (0..49_152u32).map(|i| (i % 241) as u8).collect();
        std::fs::write(source.join("alpha.txt"), &alpha).unwrap();
        std::fs::write(source.join("beta.txt"), &beta).unwrap();

        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some("OxidBit Local Test"),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();
        let expected_total = (alpha.len() + beta.len()) as u64;

        // 2. Reserve a free port, then configure an isolated engine.
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let download_dir = root.path().join("downloads");
        let state_dir = root.path().join("state");
        let config = TorrentConfig {
            download_dir: download_dir.clone(),
            state_dir: state_dir.clone(),
            listen_port: port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(50),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Enabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        };
        let manager = TorrentManager::new(config);
        assert!(!manager.is_running());
        manager.start().await.unwrap();
        assert!(manager.is_running());

        let initial = manager.snapshot().await;
        assert!(initial.session.running);
        assert_eq!(initial.session.listen_port, port);
        assert!(initial.torrents.is_empty());

        // 3. Add the torrent paused, with a GitHub-style extra tracker.
        let tracker = "udp://tracker.example.invalid:6969/announce".to_string();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions {
                    save_path: None,
                    trackers: vec![tracker.clone(), tracker.clone()],
                    paused: true,
                },
            )
            .await
            .unwrap();
        assert!(added.was_added);
        assert_eq!(
            added.info_hash,
            created.info_hash().as_string().to_lowercase()
        );
        let id = added.id;

        // Adding the same torrent again is a duplicate, not a new torrent.
        let duplicate = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions {
                    save_path: None,
                    trackers: Vec::new(),
                    paused: true,
                },
            )
            .await
            .unwrap();
        assert!(!duplicate.was_added);
        assert_eq!(duplicate.id, id);
        assert_eq!(duplicate.info_hash, added.info_hash);
        assert_eq!(manager.snapshot().await.torrents.len(), 1);

        // Wait for async initialization to settle into the paused state.
        let mut view = None;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.into_iter().find(|t| t.id == id) {
                if matches!(t.state, TorrentState::Paused | TorrentState::Completed) {
                    view = Some(t);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let view = view.expect("torrent did not reach paused state");
        assert_eq!(view.name, "OxidBit Local Test");
        assert_eq!(view.total_bytes, expected_total);
        assert_eq!(view.progress, 0.0);
        assert_eq!(view.state, TorrentState::Paused);
        assert_eq!(view.files.len(), 2);
        assert!(view.files.iter().all(|f| f.included));
        assert_eq!(view.piece_size, 16 * 1024);
        assert_eq!(view.total_pieces, 5);
        assert_eq!(view.pieces_have, 0);
        assert!(!view.pieces.is_empty());
        assert!(view.trackers.contains(&tracker));
        assert_eq!(view.info_hash, created.info_hash().as_string());
        // Multi-file default save path is download_dir/<torrent name>.
        assert_eq!(
            PathBuf::from(&view.save_path),
            download_dir.join("OxidBit Local Test")
        );
        assert_eq!(
            manager.info_hash_to_id(&view.info_hash.to_uppercase()),
            Some(id)
        );

        // 4. Runtime limits apply to config and running session.
        manager.set_limits(512, 256).unwrap();
        assert_eq!(manager.config().download_limit_kib, 512);
        let snap = manager.snapshot().await;
        assert_eq!(snap.session.download_limit_kib, 512);
        assert_eq!(snap.session.upload_limit_kib, 256);
        assert_eq!(manager.info_hash_to_id("deadbeef"), None);

        // 5. Resume -> live (no peers available; stays downloading), then pause.
        manager.resume(id).await.unwrap();
        let mut went_live = false;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == id) {
                if t.state == TorrentState::Downloading {
                    went_live = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(went_live, "torrent did not become live after resume");
        manager.pause(id).await.unwrap();
        // Idempotent second pause.
        manager.pause(id).await.unwrap();
        let mut paused_again = false;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == id) {
                if t.state == TorrentState::Paused {
                    paused_again = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(paused_again, "torrent did not return to paused");

        // pause_all / resume_all should be idempotent as well.
        manager.pause_all().await.unwrap();
        manager.resume_all().await.unwrap();
        manager.pause(id).await.unwrap();

        // 6. Stop fully, verify sockets are gone, then restart and restore.
        manager.stop().await;
        assert!(!manager.is_running());
        let stopped = manager.snapshot().await;
        assert!(!stopped.session.running);
        assert!(stopped.torrents.is_empty());
        assert!(matches!(
            manager.pause(id).await,
            Err(TorrentError::NotRunning)
        ));
        // Port must be bindable again after stop (listener closed).
        let rebind = std::net::TcpListener::bind(("0.0.0.0", port));
        assert!(rebind.is_ok(), "listen port still held after stop");
        drop(rebind);

        manager.start().await.unwrap();
        let mut restored = None;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.into_iter().find(|t| t.id == id) {
                if matches!(t.state, TorrentState::Paused | TorrentState::Completed) {
                    restored = Some(t);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let restored = restored.expect("persisted torrent was not restored");
        assert_eq!(restored.name, "OxidBit Local Test");
        assert_eq!(restored.total_bytes, expected_total);
        assert_eq!(restored.files.len(), 2);
        // GitHub-style custom tracker was written into the persisted torrent
        // and must still be active after the VPN-loss style engine restart.
        assert!(
            restored.trackers.contains(&tracker),
            "custom tracker was lost after restart: {:?}",
            restored.trackers
        );

        // 7. Remove while keeping files; list becomes empty.
        manager.remove(id, false).await.unwrap();
        let after_remove = manager.snapshot().await;
        assert!(after_remove.torrents.iter().all(|t| t.id != id));
        assert!(matches!(
            manager.resume(999_999).await,
            Err(TorrentError::NotFound(999_999))
        ));

        // A dropped add guard removes a newly added torrent (cancel rollback).
        let minimal = b"d4:infod6:lengthi4e4:name4:test12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let guarded = manager
            .add(
                AddSource::TorrentBytes(minimal.to_vec()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        assert!(guarded.was_added);
        let session = manager.session().unwrap();
        drop(AddedTorrentGuard::new(&session, guarded.id, true));
        let mut rolled_back = false;
        for _ in 0..80 {
            if manager
                .snapshot()
                .await
                .torrents
                .iter()
                .all(|t| t.id != guarded.id)
            {
                rolled_back = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(rolled_back, "dropped add guard must delete the new torrent");
        manager.stop().await;

        // 8. Input validation errors do not need a running engine for parsing,
        // but add checks NotRunning first when stopped.
        assert!(matches!(
            manager
                .add(
                    AddSource::Magnet("magnet:?xt=urn:btih:bad".into()),
                    AddOptions::default()
                )
                .await,
            Err(TorrentError::NotRunning)
        ));
    }

    fn assert_summary_core_matches(full: &TorrentView, summary: &TorrentView) {
        assert_eq!(summary.id, full.id);
        assert_eq!(summary.info_hash, full.info_hash);
        assert_eq!(summary.name, full.name);
        assert_eq!(summary.category, full.category);
        assert_eq!(summary.state, full.state);
        assert_eq!(summary.total_bytes, full.total_bytes);
        assert_eq!(summary.downloaded_bytes, full.downloaded_bytes);
        assert_eq!(summary.uploaded_bytes, full.uploaded_bytes);
        assert_eq!(summary.progress, full.progress);
        assert_eq!(summary.download_bps, full.download_bps);
        assert_eq!(summary.upload_bps, full.upload_bps);
        assert_eq!(summary.seeds, full.seeds);
        assert_eq!(summary.peers, full.peers);
        assert_eq!(summary.eta_secs, full.eta_secs);
        assert_eq!(summary.ratio, full.ratio);
        assert_eq!(summary.save_path, full.save_path);
        assert_eq!(summary.error, full.error);
        assert_eq!(summary.added_unix, full.added_unix);
        assert_eq!(summary.sequential, full.sequential);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn snapshot_summary_skips_details_and_matches_full_core_fields() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::create_dir_all(&source).unwrap();
        let alpha: Vec<u8> = (0..32_768u32).map(|i| (i % 251) as u8).collect();
        let beta: Vec<u8> = (0..16_384u32).map(|i| (i % 241) as u8).collect();
        std::fs::write(source.join("alpha.txt"), &alpha).unwrap();
        std::fs::write(source.join("beta.txt"), &beta).unwrap();
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some("Summary Test"),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        let tracker = "udp://tracker.example.invalid:6969/announce".to_string();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions {
                    paused: true,
                    trackers: vec![tracker.clone()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let id = added.id;

        let mut full_snapshot = None;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == id) {
                if t.files.len() == 2 && matches!(t.state, TorrentState::Paused | TorrentState::Completed) {
                    full_snapshot = Some(snap);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let full_snapshot = full_snapshot.expect("torrent did not settle paused with 2 files");
        let summary_snapshot = manager.snapshot_summary().await;
        assert!(full_snapshot.session.running);
        assert_eq!(summary_snapshot.session.running, full_snapshot.session.running);
        assert_eq!(summary_snapshot.session.listen_port, full_snapshot.session.listen_port);
        assert_eq!(summary_snapshot.session.download_limit_kib, full_snapshot.session.download_limit_kib);
        assert_eq!(summary_snapshot.session.upload_limit_kib, full_snapshot.session.upload_limit_kib);
        assert_eq!(summary_snapshot.session.dht_nodes, full_snapshot.session.dht_nodes);
        assert_eq!(summary_snapshot.session.blocked_incoming, full_snapshot.session.blocked_incoming);
        assert_eq!(summary_snapshot.session.blocked_outgoing, full_snapshot.session.blocked_outgoing);

        let full = full_snapshot.torrents.iter().find(|t| t.id == id).unwrap();
        let summary = summary_snapshot.torrents.iter().find(|t| t.id == id).unwrap();
        assert_summary_core_matches(full, summary);
        assert_eq!(full.files.len(), 2);
        assert!(full.trackers.contains(&tracker));
        assert!(!full.tracker_details.is_empty());
        assert!(full.piece_size > 0);
        assert!(summary.files.is_empty());
        assert!(summary.trackers.is_empty());
        assert!(summary.tracker_details.is_empty());
        assert!(summary.peers_detail.is_empty());
        assert!(summary.pieces.is_empty());
        assert_eq!(summary.piece_size, 0);
        assert_eq!(summary.total_pieces, 0);
        assert_eq!(summary.pieces_have, 0);

        // Live torrent: the summary still matches the full core fields.
        manager.resume(id).await.unwrap();
        let mut live_full = None;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.into_iter().find(|t| t.id == id) {
                if t.state == TorrentState::Downloading {
                    live_full = Some(t);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let live_full = live_full.expect("torrent did not reach Downloading after resume");
        let live_summary = manager.snapshot_summary().await;
        let live_summary = live_summary.torrents.iter().find(|t| t.id == id).unwrap();
        assert_summary_core_matches(&live_full, live_summary);
        assert!(live_summary.files.is_empty());
        assert!(live_summary.trackers.is_empty());

        manager.pause(id).await.unwrap();
        manager.stop().await;
        let stopped_full = manager.snapshot().await;
        let stopped_summary = manager.snapshot_summary().await;
        assert!(!stopped_full.session.running);
        assert!(!stopped_summary.session.running);
        assert!(stopped_full.torrents.is_empty());
        assert!(stopped_summary.torrents.is_empty());
    }

    #[test]
    fn file_priority_labels_and_serde() {
        assert_eq!(
            FilePriority::ALL.map(FilePriority::label),
            [
                "Do Not Download",
                "Very Low",
                "Low",
                "Normal",
                "High",
                "Very High",
                "Highest"
            ]
        );
        assert_eq!(FilePriority::default(), FilePriority::Normal);
        assert!(!FilePriority::DoNotDownload.is_download());
        assert!(FilePriority::VeryLow.is_download());
        // Stable JSON names for the persisted priority store.
        let json = serde_json::to_string(&FilePriority::DoNotDownload).unwrap();
        assert_eq!(json, "\"do_not_download\"");
        assert_eq!(
            serde_json::from_str::<FilePriority>("\"very_high\"").unwrap(),
            FilePriority::VeryHigh
        );
        assert_eq!(
            serde_json::from_str::<FilePriority>("\"normal\"").unwrap(),
            FilePriority::Normal
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_priorities_change_selection_order_and_survive_pause_resume() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::create_dir_all(&source).unwrap();
        let a: Vec<u8> = (0..32_768u32).map(|i| (i % 251) as u8).collect();
        let b: Vec<u8> = (0..49_152u32).map(|i| (i % 241) as u8).collect();
        let c: Vec<u8> = (0..16_384u32).map(|i| (i % 239) as u8).collect();
        std::fs::write(source.join("a.bin"), &a).unwrap();
        std::fs::write(source.join("b.bin"), &b).unwrap();
        std::fs::write(source.join("c.bin"), &c).unwrap();
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some("Priority Test"),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions {
                    paused: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let id = added.id;

        // Wait for the paused torrent to expose all three files.
        let mut view = None;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.into_iter().find(|t| t.id == id) {
                if t.files.len() == 3
                    && matches!(t.state, TorrentState::Paused | TorrentState::Completed)
                {
                    view = Some(t);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let view = view.expect("torrent did not settle paused with 3 files");
        let file_index = |name: &str| {
            view.files
                .iter()
                .position(|f| f.name.ends_with(name))
                .unwrap_or_else(|| panic!("missing file {name}: {:?}", view.files))
        };
        let (ia, ib, ic) = (file_index("a.bin"), file_index("b.bin"), file_index("c.bin"));
        assert!(view.files.iter().all(|f| f.included));
        assert!(view.files.iter().all(|f| f.priority == FilePriority::Normal));

        // Unknown file indices and wrong level counts are errors and change nothing.
        assert!(matches!(
            manager.set_file_priority(id, 9, FilePriority::High),
            Err(TorrentError::InvalidInput(_))
        ));
        assert!(matches!(
            manager.set_file_priorities(id, &[FilePriority::Normal]),
            Err(TorrentError::InvalidInput(_))
        ));
        let snap = manager.snapshot().await;
        let t = snap.torrents.iter().find(|t| t.id == id).unwrap();
        assert!(t.files.iter().all(|f| f.priority == FilePriority::Normal));
        let all_bytes = (a.len() + b.len() + c.len()) as u64;
        assert_eq!(t.total_bytes, all_bytes);

        // Set priorities while paused: a.bin is excluded, b.bin highest, c.bin low.
        manager
            .set_file_priority(id, ia, FilePriority::DoNotDownload)
            .unwrap();
        manager
            .set_file_priority(id, ib, FilePriority::Highest)
            .unwrap();
        manager
            .set_file_priority(id, ic, FilePriority::Low)
            .unwrap();
        let snap = manager.snapshot().await;
        let t = snap.torrents.iter().find(|t| t.id == id).unwrap();
        assert_eq!(t.files[ia].priority, FilePriority::DoNotDownload);
        assert!(!t.files[ia].included);
        assert_eq!(t.files[ib].priority, FilePriority::Highest);
        assert_eq!(t.files[ic].priority, FilePriority::Low);
        assert!(t.files[ib].included && t.files[ic].included);
        // Selected bytes only count the files that are downloaded.
        assert_eq!(t.total_bytes, (b.len() + c.len()) as u64);

        // Resume: the paused-to-live transition keeps the chosen levels and selection.
        manager.resume(id).await.unwrap();
        let mut live = None;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.into_iter().find(|t| t.id == id) {
                if matches!(t.state, TorrentState::Downloading | TorrentState::Seeding) {
                    live = Some(t);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let live = live.expect("torrent did not go live after resume");
        assert_eq!(live.files[ia].priority, FilePriority::DoNotDownload);
        assert!(!live.files[ia].included);
        assert_eq!(live.files[ib].priority, FilePriority::Highest);
        assert_eq!(live.files[ic].priority, FilePriority::Low);
        assert_eq!(live.total_bytes, (b.len() + c.len()) as u64);

        // Changing a file while the torrent is live selects it again.
        manager
            .set_file_priority(id, ia, FilePriority::High)
            .unwrap();
        let snap = manager.snapshot().await;
        let t = snap.torrents.iter().find(|t| t.id == id).unwrap();
        assert_eq!(t.files[ia].priority, FilePriority::High);
        assert!(t.files[ia].included);
        assert_eq!(t.total_bytes, all_bytes);

        // Pause, then restore a full level set the way the backend does on restart.
        // Levels are indexed by the torrent's file order, which can differ from
        // alphabetical order between platforms (directory read order).
        manager.pause(id).await.unwrap();
        let mut restored = vec![FilePriority::Normal; view.files.len()];
        restored[ia] = FilePriority::VeryLow;
        restored[ib] = FilePriority::Normal;
        restored[ic] = FilePriority::VeryHigh;
        manager.set_file_priorities(id, &restored).unwrap();
        let snap = manager.snapshot().await;
        let t = snap.torrents.iter().find(|t| t.id == id).unwrap();
        assert_eq!(t.files[ia].priority, FilePriority::VeryLow);
        assert_eq!(t.files[ib].priority, FilePriority::Normal);
        assert_eq!(t.files[ic].priority, FilePriority::VeryHigh);
        assert!(t.files.iter().all(|f| f.included));
        assert_eq!(t.total_bytes, all_bytes);
        manager.stop().await;
    }

    #[test]
    fn torrent_tracker_patcher_preserves_info_and_adds_trackers() {
        fn bstr(out: &mut Vec<u8>, s: &[u8]) {
            out.extend_from_slice(s.len().to_string().as_bytes());
            out.push(b':');
            out.extend_from_slice(s);
        }
        // Minimal torrent: announce (old), info (must stay byte-identical).
        let mut original = Vec::new();
        original.push(b'd');
        bstr(&mut original, b"announce");
        bstr(&mut original, b"http://old.example/announce");
        bstr(&mut original, b"info");
        let info = b"d6:lengthi4e4:name1:a12:piece lengthi16384e6:pieces20:01234567890123456789e";
        original.extend_from_slice(info);
        original.push(b'e');

        let trackers = vec![
            "udp://a.example:6969/announce".to_string(),
            "https://b.example/announce".to_string(),
        ];
        let patched = add_trackers_to_torrent_bytes(&original, &trackers).unwrap();
        assert!(patched.starts_with(b"d"));
        assert!(patched.ends_with(b"e"));
        // Info dict copied verbatim.
        let pos = patched
            .windows(4)
            .position(|w| w == b"info")
            .expect("info key missing");
        assert!(patched[pos + 4..].starts_with(info));
        // Old announce replaced, both new trackers present.
        let old_needle = b"http://old.example/announce";
        assert!(!patched.windows(old_needle.len()).any(|w| w == old_needle));
        for needle in [
            &b"udp://a.example:6969/announce"[..],
            &b"https://b.example/announce"[..],
        ] {
            assert!(patched.windows(needle.len()).any(|w| w == needle));
        }
        // Re-parsing the patched torrent succeeds and is idempotent.
        let again = add_trackers_to_torrent_bytes(&patched, &trackers).unwrap();
        assert_eq!(again, patched);
        // Invalid bencode is rejected, never corrupted.
        assert!(add_trackers_to_torrent_bytes(b"not bencode", &trackers).is_none());
        assert!(add_trackers_to_torrent_bytes(b"d4:infoi1e", &trackers).is_none());
        assert!(add_trackers_to_torrent_bytes(b"d4:infoi1ee trailing", &trackers).is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn completed_torrent_can_resume_to_seeding() {
        // A finished torrent that is paused maps to `Completed`. Resume must
        // make it live again (seeding), both for one torrent and for Resume All.
        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Resume Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        let payload: Vec<u8> = (0..64_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(source.join("payload.bin"), &payload).unwrap();
        // A second file keeps this a multi-file torrent stored in a folder
        // named after the torrent.
        std::fs::write(source.join("readme.txt"), b"oxidbit resume test\n").unwrap();

        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let id = added.id;

        let wait_for = |manager: TorrentManager, wanted: TorrentState| async move {
            let mut last = String::from("no snapshot");
            for _ in 0..200 {
                let snap = manager.snapshot().await;
                if let Some(t) = snap.torrents.iter().find(|t| t.id == id) {
                    last = format!("state={:?} progress={}", t.state, t.progress);
                    if t.state == wanted {
                        return t.clone();
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("torrent did not reach {wanted:?}: {last}");
        };

        let seeding = wait_for(manager.clone(), TorrentState::Seeding).await;
        assert!((seeding.progress - 1.0).abs() < 0.001);

        manager.pause(id).await.unwrap();
        wait_for(manager.clone(), TorrentState::Completed).await;

        // Resume All (the toolbar action with no row selection) un-pauses it.
        manager.resume_all().await.unwrap();
        wait_for(manager.clone(), TorrentState::Seeding).await;

        manager.pause(id).await.unwrap();
        wait_for(manager.clone(), TorrentState::Completed).await;

        // Per-torrent Resume (toolbar selection or context menu) also works.
        manager.resume(id).await.unwrap();
        wait_for(manager.clone(), TorrentState::Seeding).await;

        manager.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mse_forced_peers_transfer_between_two_engines() {
        // Both engines require MSE/PE. A successful transfer proves that the
        // outgoing and incoming handshakes negotiated encryption and carried
        // the payload through the RC4 stream wrappers.
        run_peer_transfer(MseMode::Forced, MseMode::Forced).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mse_on_leecher_falls_back_to_plain_off_seeder() {
        // The On side prefers MSE, detects the plaintext peer, redials plain,
        // and the transfer completes.
        run_peer_transfer(MseMode::Disabled, MseMode::Enabled).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mse_on_seeder_accepts_plain_off_leecher() {
        // The On side accepts an incoming plaintext peer.
        run_peer_transfer(MseMode::Enabled, MseMode::Disabled).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn partial_peer_progress_is_reported_from_live_bitfield() {
        // A leecher does not send Have messages for pieces a seeder already
        // has. To see partial completion in a real engine snapshot, a third
        // peer connects to the leecher while it holds only some pieces: the
        // leecher sends its partial bitfield and the observer reports progress.
        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Partial Peer Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        let payload: Vec<u8> = (0..96_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(source.join("payload.bin"), &payload).unwrap();
        std::fs::write(source.join("readme.txt"), b"oxidbit partial peer test\n").unwrap();

        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let free_port = || {
            let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let seed_port = free_port();
        let mut leech_port = free_port();
        while leech_port == seed_port {
            leech_port = free_port();
        }
        let mut observer_port = free_port();
        while observer_port == seed_port || observer_port == leech_port {
            observer_port = free_port();
        }

        let seeder = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join("seed-state"),
            listen_port: seed_port,
            download_limit_kib: 0,
            // Slow upload keeps the leecher partial while the observer connects.
            upload_limit_kib: 32,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        seeder.start().await.unwrap();
        let seeded = seeder
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut seeder_ready = false;
        for _ in 0..120 {
            let snap = seeder.snapshot().await;
            if snap
                .torrents
                .iter()
                .any(|t| t.id == seeded.id && (t.progress >= 1.0 || t.state == TorrentState::Seeding))
            {
                seeder_ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(seeder_ready, "seeder did not finish checking seed files");

        let leecher = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("leech"),
            state_dir: root.path().join("leech-state"),
            listen_port: leech_port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        leecher.start().await.unwrap();
        let leecher_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), leech_port);
        let seeder_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), seed_port);
        let leech_session = leecher.session().unwrap();
        let leech_response = leech_session
            .add_torrent(
                AddTorrent::from_bytes(torrent_bytes.clone()),
                Some(AddTorrentOptions {
                    overwrite: true,
                    initial_peers: Some(vec![seeder_addr]),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        let _leech_handle = leech_response.into_handle().unwrap();

        let mut leecher_partial = false;
        for _ in 0..600 {
            let snap = leecher.snapshot().await;
            if snap
                .torrents
                .iter()
                .any(|t| t.pieces_have > 0 && t.pieces_have < t.total_pieces)
            {
                leecher_partial = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            leecher_partial,
            "leecher never held partial pieces before the observer connected"
        );

        let observer = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("observer"),
            state_dir: root.path().join("observer-state"),
            listen_port: observer_port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        observer.start().await.unwrap();
        let observer_session = observer.session().unwrap();
        let observer_response = observer_session
            .add_torrent(
                AddTorrent::from_bytes(torrent_bytes),
                Some(AddTorrentOptions {
                    overwrite: true,
                    initial_peers: Some(vec![leecher_addr]),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        let _observer_handle = observer_response.into_handle().unwrap();

        let mut found = None;
        let mut last_seen = String::from("no peers in observer snapshots");
        for _ in 0..600 {
            let snap = observer.snapshot().await;
            for peer in snap.torrents.into_iter().flat_map(|t| t.peers_detail) {
                last_seen = format!(
                    "address={} progress={:?} is_seed={:?}",
                    peer.address, peer.progress, peer.is_seed
                );
                if peer.is_seed == Some(false)
                    && peer.progress.is_some_and(|progress| progress > 0.0 && progress < 1.0)
                {
                    found = Some((peer.progress, peer.is_seed));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        observer.stop().await;
        leecher.stop().await;
        seeder.stop().await;
        assert!(
            found.is_some(),
            "expected a live partial peer in observer snapshots; last: {last_seen}"
        );
    }

    async fn run_peer_transfer(seeder_mode: MseMode, leecher_mode: MseMode) {
        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit MSE Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        let payload: Vec<u8> = (0..96_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(source.join("payload.bin"), &payload).unwrap();
        // A second file keeps this a multi-file torrent, stored under the
        // torrent-name folder in both engines.
        std::fs::write(source.join("readme.txt"), b"oxidbit mse test\n").unwrap();

        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let free_port = || {
            let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let seed_port = free_port();
        let mut leech_port = free_port();
        while leech_port == seed_port {
            leech_port = free_port();
        }

        let seeder = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join("seed-state"),
            listen_port: seed_port,
            download_limit_kib: 0,
            // Keep the tiny loopback transfer alive long enough for the
            // snapshots below to sample the connected peer reliably.
            upload_limit_kib: 64,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: seeder_mode,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        seeder.start().await.unwrap();
        let seeded = seeder
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut seeder_ready = false;
        let mut seeder_last = String::from("no snapshot");
        for _ in 0..120 {
            let snap = seeder.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == seeded.id) {
                seeder_last = format!(
                    "state={:?} progress={} pieces={}/{} save_path={} files={:?}",
                    t.state, t.progress, t.pieces_have, t.total_pieces, t.save_path, t.files
                );
                if t.progress >= 1.0 || t.state == TorrentState::Seeding {
                    seeder_ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            seeder_ready,
            "seeder did not finish checking seed files: {seeder_last}"
        );

        let leech_dir = root.path().join("leech");
        let leecher = TorrentManager::new(TorrentConfig {
            download_dir: leech_dir.clone(),
            state_dir: root.path().join("leech-state"),
            listen_port: leech_port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: leecher_mode,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        leecher.start().await.unwrap();
        let session = leecher.session().unwrap();
        let seeder_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), seed_port);
        let response = session
            .add_torrent(
                AddTorrent::from_bytes(torrent_bytes),
                Some(AddTorrentOptions {
                    overwrite: true,
                    initial_peers: Some(vec![seeder_addr]),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        let handle = response.into_handle().unwrap();
        let (transfer, observed_peer, saw_seed_100) =
            tokio::time::timeout(Duration::from_secs(40), async {
                let wait = handle.wait_until_completed();
                tokio::pin!(wait);
                let mut seen: Option<PeerView> = None;
                let mut saw_seed_100 = false;
                let mut completed = None;
                let mut peer_deadline = None;
                loop {
                    if completed.is_none() {
                        match tokio::time::timeout(Duration::from_millis(5), &mut wait).await {
                            Ok(done) => {
                                completed = Some(done);
                                peer_deadline =
                                    Some(std::time::Instant::now() + Duration::from_secs(5));
                            }
                            Err(_) => {}
                        }
                    }
                    if seen.is_none() || !saw_seed_100 {
                        for manager in [&seeder, &leecher] {
                            let snap = manager.snapshot().await;
                            for peer in snap.torrents.into_iter().flat_map(|t| t.peers_detail) {
                                if peer.is_seed == Some(true) && peer.progress == Some(1.0) {
                                    saw_seed_100 = true;
                                }
                                if seen.is_none() {
                                    seen = Some(peer);
                                }
                            }
                        }
                    }
                    if completed.is_some() {
                        // Small loopback transfers can finish before a snapshot
                        // samples the live peers. Keep polling briefly after
                        // completion so the assertions are not timing-flaky.
                        let deadline_passed = peer_deadline
                            .is_some_and(|deadline| std::time::Instant::now() >= deadline);
                        if (seen.is_some() && saw_seed_100) || deadline_passed {
                            return (completed.take().unwrap(), seen, saw_seed_100);
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
            })
            .await
            .expect("peer-encryption test transfer timed out");
        transfer.expect("peer-encryption test transfer failed");
        assert!(
            saw_seed_100,
            "expected a remote seeder at 100% done in engine snapshots"
        );
        let peer = observed_peer
            .expect("no connected peer appeared in engine snapshots during transfer");
        assert!(
            peer.address.parse::<SocketAddr>().is_ok(),
            "peer address must be an IP:port socket address, got {}",
            peer.address
        );
        assert!(
            peer.country.is_none(),
            "loopback peer must not resolve to a country, got {:?}",
            peer.country
        );

        let downloaded = leech_dir.join(name).join("payload.bin");
        let mut got = Vec::new();
        for _ in 0..50 {
            if let Ok(bytes) = std::fs::read(&downloaded) {
                got = bytes;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(got.len(), payload.len(), "downloaded file has wrong size");
        assert_eq!(got, payload, "downloaded file differs from seed data");

        leecher.stop().await;
        seeder.stop().await;
    }

    #[test]
    fn tracker_details_keep_order_and_clear_stale_stats() {
        let trackers = vec![
            "udp://a.example:1337/announce".to_string(),
            "https://b.example/announce".to_string(),
            "http://c.example/announce".to_string(),
        ];
        let statuses = vec![
            librqbit::TrackerStatusSnapshot {
                url: trackers[1].clone(),
                state: librqbit::TrackerAnnounceState::Ok,
                last_attempt_unix: Some(100),
                last_success_unix: Some(101),
                next_announce_unix: Some(191),
                interval_secs: Some(90),
                seeds: Some(12),
                peers: Some(4),
                downloaded: Some(77),
                peers_returned: Some(50),
                last_error: None,
            },
            librqbit::TrackerStatusSnapshot {
                url: trackers[2].clone(),
                state: librqbit::TrackerAnnounceState::Error,
                last_attempt_unix: Some(105),
                last_success_unix: None,
                next_announce_unix: Some(115),
                interval_secs: None,
                seeds: None,
                peers: None,
                downloaded: None,
                peers_returned: None,
                last_error: Some("HTTP 503 Service Unavailable".into()),
            },
        ];

        let details = build_tracker_details(&trackers, &statuses, true);
        assert_eq!(details.len(), 3);
        for (detail, url) in details.iter().zip(&trackers) {
            assert_eq!(&detail.url, url, "tracker order must match the engine list");
        }
        // No status entry: Idle, no invented counts.
        assert_eq!(details[0].state, TrackerStateView::Idle);
        assert_eq!(details[0].seeds, None);
        assert_eq!(details[0].last_success_unix, None);

        assert_eq!(details[1].state, TrackerStateView::Working);
        assert_eq!(details[1].last_attempt_unix, Some(100));
        assert_eq!(details[1].last_success_unix, Some(101));
        assert_eq!(details[1].next_announce_unix, Some(191));
        assert_eq!(details[1].interval_secs, Some(90));
        assert_eq!(details[1].seeds, Some(12));
        assert_eq!(details[1].peers, Some(4));
        assert_eq!(details[1].downloaded, Some(77));
        assert_eq!(details[1].peers_returned, Some(50));
        assert_eq!(details[1].last_error, None);

        assert_eq!(details[2].state, TrackerStateView::Error);
        assert_eq!(details[2].next_announce_unix, Some(115));
        assert_eq!(
            details[2].last_error.as_deref(),
            Some("HTTP 503 Service Unavailable")
        );

        // Non-live torrents never carry stale announce stats.
        let idle = build_tracker_details(&trackers, &statuses, false);
        assert_eq!(idle.len(), 3);
        assert!(
            idle.iter().all(|detail| detail.state == TrackerStateView::Idle
                && detail.seeds.is_none()
                && detail.peers.is_none()
                && detail.downloaded.is_none()
                && detail.peers_returned.is_none()
                && detail.last_attempt_unix.is_none()
                && detail.last_success_unix.is_none()
                && detail.next_announce_unix.is_none()
                && detail.last_error.is_none()),
            "paused/idle trackers must not show old stats: {idle:?}"
        );

        let stopped = TorrentManager::new(TorrentConfig::default());
        assert!(matches!(
            stopped.reannounce_trackers(1, None),
            Err(TorrentError::NotRunning)
        ));
    }

    async fn spawn_http_tracker(
        interval_secs: u64,
        complete: u32,
        incomplete: u32,
        downloaded: u64,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        spawn_http_tracker_after_failures(
            0,
            interval_secs,
            Some(complete),
            Some(incomplete),
            Some(downloaded),
        )
        .await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tracker_announces_report_health_counts_and_reannounce_on_timer() {
        use std::sync::atomic::Ordering;

        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Tracker Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("payload.bin"), b"oxidbit tracker test").unwrap();

        let interval_secs = 3;
        let (tracker_url, requests, tracker_task) =
            spawn_http_tracker(interval_secs, 17, 5, 99).await;
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: vec![tracker_url.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join("state"),
            listen_port: port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        manager.start().await.unwrap();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();

        let mut working = None;
        for _ in 0..120 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == added.id) {
                if let Some(tr) = t.tracker_details.iter().find(|tr| tr.url == tracker_url) {
                    if tr.state == TrackerStateView::Working && tr.last_success_unix.is_some() {
                        working = Some(tr.clone());
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let tr = working.expect("tracker did not reach Working");
        assert_eq!(tr.seeds, Some(17));
        assert_eq!(tr.peers, Some(5));
        assert_eq!(tr.downloaded, Some(99));
        assert_eq!(tr.peers_returned, Some(1));
        assert_eq!(tr.interval_secs, Some(interval_secs));
        assert!(tr.last_attempt_unix.is_some());
        assert!(tr.next_announce_unix.is_some());
        assert!(tr.next_announce_unix >= tr.last_success_unix);
        assert!(tr.last_error.is_none());
        assert!(requests.load(Ordering::SeqCst) >= 1);

        // An unknown tracker URL matches nothing.
        assert_eq!(
            manager
                .reannounce_trackers(added.id, Some("http://127.0.0.1:1/announce"))
                .unwrap(),
            0
        );

        // Helper: wait for this torrent's tracker snapshot to reach the seed
        // count that the server reports on announce attempt N (17 + N - 1).
        async fn wait_for_tracker_seeds(
            manager: &TorrentManager,
            id: usize,
            url: &str,
            seeds: u32,
            attempts: usize,
        ) -> TrackerView {
            for _ in 0..attempts {
                let snap = manager.snapshot().await;
                if let Some(tr) = snap
                    .torrents
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.tracker_details.iter().find(|tr| tr.url == url))
                {
                    if tr.state == TrackerStateView::Working && tr.seeds == Some(seeds) {
                        return tr.clone();
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("tracker snapshot did not refresh to seeds={seeds}");
        }

        // Manual reannounce interrupts the timer wait, reaches the tracker and
        // refreshes the reported counts.
        let before_manual = requests.load(Ordering::SeqCst);
        assert_eq!(
            manager
                .reannounce_trackers(added.id, Some(&tracker_url))
                .unwrap(),
            1
        );
        let refreshed = wait_for_tracker_seeds(&manager, added.id, &tracker_url, 18, 20).await;
        assert_eq!(refreshed.peers, Some(5));
        assert_eq!(refreshed.downloaded, Some(100));
        let after_manual = requests.load(Ordering::SeqCst);
        assert!(
            after_manual > before_manual,
            "manual reannounce did not reach the tracker"
        );

        // The automatic timer sends another announce without a manual call.
        let refreshed = wait_for_tracker_seeds(&manager, added.id, &tracker_url, 19, 120).await;
        assert_eq!(refreshed.downloaded, Some(101));
        let after_auto = requests.load(Ordering::SeqCst);
        assert!(
            after_auto > after_manual,
            "tracker did not reannounce on its timer"
        );

        // Reannounce all (no target) also reaches the active tracker.
        assert_eq!(manager.reannounce_trackers(added.id, None).unwrap(), 1);
        let refreshed = wait_for_tracker_seeds(&manager, added.id, &tracker_url, 20, 20).await;
        assert_eq!(refreshed.downloaded, Some(102));
        let after_all = requests.load(Ordering::SeqCst);
        assert!(
            after_all > after_auto,
            "reannounce-all did not reach the tracker"
        );

        // Paused torrents expose Idle trackers with no stale counts.
        manager.pause(added.id).await.unwrap();
        assert_eq!(manager.reannounce_trackers(added.id, None).unwrap(), 0);
        let paused = manager.snapshot().await;
        let paused_t = paused
            .torrents
            .iter()
            .find(|t| t.id == added.id)
            .expect("paused torrent stays listed");
        let paused_tr = paused_t
            .tracker_details
            .iter()
            .find(|tr| tr.url == tracker_url)
            .expect("paused tracker stays listed");
        assert_eq!(paused_tr.state, TrackerStateView::Idle);
        assert_eq!(paused_tr.seeds, None);
        assert_eq!(paused_tr.last_success_unix, None);
        assert_eq!(paused_tr.next_announce_unix, None);

        manager.stop().await;
        tracker_task.abort();
    }

    async fn start_tracker_test_manager(
        root: &Path,
        seed_root: &Path,
        state_name: &str,
    ) -> TorrentManager {
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.to_path_buf(),
            state_dir: root.join(state_name),
            listen_port: port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        manager.start().await.unwrap();
        manager
    }

    async fn wait_for_tracker_row(
        manager: &TorrentManager,
        torrent_id: usize,
        url: &str,
        attempts: usize,
        mut ready: impl FnMut(&TrackerView) -> bool,
    ) -> TrackerView {
        let mut last = None;
        for _ in 0..attempts {
            let snap = manager.snapshot().await;
            if let Some(row) = snap
                .torrents
                .iter()
                .find(|t| t.id == torrent_id)
                .and_then(|t| t.tracker_details.iter().find(|tr| tr.url == url))
            {
                last = Some(row.clone());
                if ready(row) {
                    return row.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("tracker row for {url} did not reach expected state; last={last:?}");
    }

    /// Minimal loopback HTTP tracker that fails the first `fail_first`
    /// requests with HTTP 503, then answers with bencoded announce results.
    async fn spawn_http_tracker_after_failures(
        fail_first: usize,
        interval_secs: u64,
        complete: Option<u32>,
        incomplete: Option<u32>,
        downloaded: Option<u64>,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let attempt = counter.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let _ = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await;
                if attempt < fail_first {
                    let response = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    continue;
                }
                // Change the reported counts on every announce so tests can
                // prove that snapshots refresh after manual and timer calls.
                // Keys stay in bencode order; omitted counts stay absent.
                let mut body = b"d".to_vec();
                if let Some(complete) = complete {
                    body.extend_from_slice(
                        format!("8:completei{}e", complete.saturating_add(attempt as u32))
                            .as_bytes(),
                    );
                }
                if let Some(downloaded) = downloaded {
                    body.extend_from_slice(
                        format!(
                            "10:downloadedi{}e",
                            downloaded.saturating_add(attempt as u64)
                        )
                        .as_bytes(),
                    );
                }
                if let Some(incomplete) = incomplete {
                    body.extend_from_slice(format!("10:incompletei{incomplete}e").as_bytes());
                }
                body.extend_from_slice(format!("8:intervali{interval_secs}e5:peers6:").as_bytes());
                // One compact IPv4 peer: 127.0.0.1:6881.
                body.extend_from_slice(&[127, 0, 0, 1, 0x1a, 0xe1]);
                body.push(b'e');
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            }
        });
        (format!("http://{addr}/announce"), requests, task)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tracker_error_reports_status_and_manual_reannounce_recovers() {
        use std::sync::atomic::Ordering;

        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Tracker Error Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("payload.bin"), b"oxidbit tracker error test").unwrap();

        // First announce fails with HTTP 503; the next announce succeeds.
        let interval_secs = 60;
        let (tracker_url, requests, tracker_task) =
            spawn_http_tracker_after_failures(1, interval_secs, Some(30), Some(6), Some(120)).await;
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: vec![tracker_url.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let manager = start_tracker_test_manager(root.path(), &seed_root, "state").await;
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();

        let failed = wait_for_tracker_row(&manager, added.id, &tracker_url, 400, |tr| {
            tr.state == TrackerStateView::Error
        })
        .await;
        assert!(
            failed
                .last_error
                .as_deref()
                .is_some_and(|err| err.contains("503")),
            "tracker error should contain HTTP 503, got {:?}",
            failed.last_error
        );
        assert!(failed.last_attempt_unix.is_some());
        assert!(failed.last_success_unix.is_none());
        let retry_at = failed
            .next_announce_unix
            .expect("tracker error must schedule a retry");
        assert!(retry_at >= failed.last_attempt_unix.unwrap());
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        // Manual reannounce must not wait for the 10s error backoff.
        let started = std::time::Instant::now();
        assert_eq!(
            manager
                .reannounce_trackers(added.id, Some(&tracker_url))
                .unwrap(),
            1
        );
        let recovered = wait_for_tracker_row(&manager, added.id, &tracker_url, 200, |tr| {
            tr.state == TrackerStateView::Working && tr.last_error.is_none()
        })
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "manual reannounce waited for the error backoff: {:?}",
            started.elapsed()
        );
        assert_eq!(recovered.seeds, Some(31));
        assert_eq!(recovered.peers, Some(6));
        assert_eq!(recovered.downloaded, Some(121));
        assert_eq!(recovered.peers_returned, Some(1));
        assert_eq!(recovered.interval_secs, Some(interval_secs));
        assert!(recovered.last_success_unix.is_some());
        assert_eq!(recovered.last_error, None);
        assert_eq!(requests.load(Ordering::SeqCst), 2);

        manager.stop().await;
        tracker_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tracker_missing_http_counts_stay_unknown() {
        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Tracker Missing Counts Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("payload.bin"), b"oxidbit missing counts test").unwrap();

        let interval_secs = 60;
        let (tracker_url, requests, tracker_task) =
            spawn_http_tracker_after_failures(0, interval_secs, None, None, None).await;
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: vec![tracker_url.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let manager = start_tracker_test_manager(root.path(), &seed_root, "state").await;
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();

        let row = wait_for_tracker_row(&manager, added.id, &tracker_url, 400, |tr| {
            tr.state == TrackerStateView::Working
        })
        .await;
        assert_eq!(
            row.seeds, None,
            "a tracker that omits complete must not report 0 seeds"
        );
        assert_eq!(
            row.peers, None,
            "a tracker that omits incomplete must not report 0 peers"
        );
        assert_eq!(row.downloaded, None);
        assert_eq!(row.peers_returned, Some(1));
        assert_eq!(row.interval_secs, Some(interval_secs));
        assert_eq!(row.last_error, None);
        assert!(requests.load(std::sync::atomic::Ordering::SeqCst) >= 1);

        manager.stop().await;
        tracker_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reannounce_targets_only_selected_tracker() {
        use std::sync::atomic::Ordering;

        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Two Tracker Test";
        let seed_root = root.path().join("seed");
        let source = seed_root.join(name);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("payload.bin"), b"oxidbit two tracker test").unwrap();

        // Long intervals keep the automatic timer out of this test.
        let interval_secs = 60;
        let (url_a, requests_a, task_a) = spawn_http_tracker(interval_secs, 10, 2, 40).await;
        let (url_b, requests_b, task_b) = spawn_http_tracker(interval_secs, 20, 3, 70).await;
        let created = create_torrent(
            &source,
            CreateTorrentOptions {
                name: Some(name),
                trackers: vec![url_a.clone(), url_b.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let manager = start_tracker_test_manager(root.path(), &seed_root, "state").await;
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();

        let row_a = wait_for_tracker_row(&manager, added.id, &url_a, 400, |tr| {
            tr.state == TrackerStateView::Working
        })
        .await;
        let row_b = wait_for_tracker_row(&manager, added.id, &url_b, 400, |tr| {
            tr.state == TrackerStateView::Working
        })
        .await;
        assert_eq!(row_a.seeds, Some(10));
        assert_eq!(row_a.peers, Some(2));
        assert_eq!(row_a.downloaded, Some(40));
        assert_eq!(row_a.peers_returned, Some(1));
        assert_eq!(row_a.interval_secs, Some(interval_secs));
        assert_eq!(row_b.seeds, Some(20));
        assert_eq!(row_b.peers, Some(3));
        assert_eq!(row_b.downloaded, Some(70));
        assert_eq!(row_b.peers_returned, Some(1));
        assert_eq!(row_b.interval_secs, Some(interval_secs));
        assert_eq!(requests_a.load(Ordering::SeqCst), 1);
        assert_eq!(requests_b.load(Ordering::SeqCst), 1);

        // Reannounce only tracker A. Tracker B must receive no request.
        assert_eq!(
            manager
                .reannounce_trackers(added.id, Some(&url_a))
                .unwrap(),
            1
        );
        let row_a2 = wait_for_tracker_row(&manager, added.id, &url_a, 200, |tr| {
            tr.state == TrackerStateView::Working && tr.seeds == Some(11)
        })
        .await;
        assert_eq!(row_a2.peers, Some(2));
        assert_eq!(row_a2.downloaded, Some(41));
        assert_eq!(requests_a.load(Ordering::SeqCst), 2);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            requests_b.load(Ordering::SeqCst),
            1,
            "reannouncing one tracker must not announce the other tracker"
        );
        let row_b_after = wait_for_tracker_row(&manager, added.id, &url_b, 4, |tr| {
            tr.state == TrackerStateView::Working
        })
        .await;
        assert_eq!(row_b_after.seeds, Some(20));

        // Reannounce all reaches both trackers.
        assert_eq!(manager.reannounce_trackers(added.id, None).unwrap(), 2);
        let row_a3 = wait_for_tracker_row(&manager, added.id, &url_a, 200, |tr| {
            tr.state == TrackerStateView::Working && tr.seeds == Some(12)
        })
        .await;
        let row_b3 = wait_for_tracker_row(&manager, added.id, &url_b, 200, |tr| {
            tr.state == TrackerStateView::Working && tr.seeds == Some(21)
        })
        .await;
        assert_eq!(row_a3.downloaded, Some(42));
        assert_eq!(row_b3.downloaded, Some(71));
        assert_eq!(requests_a.load(Ordering::SeqCst), 3);
        assert_eq!(requests_b.load(Ordering::SeqCst), 2);

        manager.stop().await;
        task_a.abort();
        task_b.abort();
    }

    #[derive(Clone, Default)]
    struct SwarmTracker {
        inner: Arc<std::sync::Mutex<SwarmTrackerState>>,
    }

    #[derive(Default)]
    struct SwarmTrackerState {
        peers: std::collections::BTreeMap<u16, ()>,
        events: std::collections::BTreeMap<u16, Vec<String>>,
        announces: std::collections::BTreeMap<u16, usize>,
        lefts: std::collections::BTreeMap<u16, Vec<Option<u64>>>,
        last_peers_returned: std::collections::BTreeMap<u16, Vec<u16>>,
    }

    impl SwarmTracker {
        fn has_peer(&self, port: u16) -> bool {
            self.inner.lock().unwrap().peers.contains_key(&port)
        }

        /// Record one announce and return the other known peer ports.
        fn record_announce(&self, port: u16, event: Option<&str>, left: Option<u64>) -> Vec<u16> {
            let mut state = self.inner.lock().unwrap();
            let name = event.unwrap_or("none").to_owned();
            *state.announces.entry(port).or_default() += 1;
            state.events.entry(port).or_default().push(name);
            state.lefts.entry(port).or_default().push(left);
            if event == Some("stopped") {
                state.peers.remove(&port);
            } else {
                state.peers.insert(port, ());
            }
            let others: Vec<u16> = state
                .peers
                .keys()
                .copied()
                .filter(|p| *p != port)
                .collect();
            state.last_peers_returned.insert(port, others.clone());
            others
        }

        fn lefts_for(&self, port: u16) -> Vec<Option<u64>> {
            self.inner
                .lock()
                .unwrap()
                .lefts
                .get(&port)
                .cloned()
                .unwrap_or_default()
        }

        fn remove_peer(&self, port: u16) {
            self.inner.lock().unwrap().peers.remove(&port);
        }

        fn add_peer(&self, port: u16) {
            self.inner.lock().unwrap().peers.insert(port, ());
        }

        fn events_for(&self, port: u16) -> Vec<String> {
            self.inner
                .lock()
                .unwrap()
                .events
                .get(&port)
                .cloned()
                .unwrap_or_default()
        }

        fn completed_count(&self, port: u16) -> usize {
            self.events_for(port)
                .iter()
                .filter(|event| event.as_str() == "completed")
                .count()
        }

        fn announces_for(&self, port: u16) -> usize {
            self.inner
                .lock()
                .unwrap()
                .announces
                .get(&port)
                .copied()
                .unwrap_or(0)
        }

        fn peers_returned_to(&self, port: u16) -> Vec<u16> {
            self.inner
                .lock()
                .unwrap()
                .last_peers_returned
                .get(&port)
                .cloned()
                .unwrap_or_default()
        }
    }

    /// Minimal multi-peer HTTP tracker. It records every announce per listen
    /// port and returns all other known peers as compact IPv4 addresses.
    async fn spawn_swarm_http_tracker(
        interval_secs: u64,
    ) -> (
        String,
        SwarmTracker,
        tokio::task::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let tracker = SwarmTracker::default();
        let shared = tracker.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let target = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                let query = target
                    .split_once('?')
                    .map(|(_, query)| query)
                    .unwrap_or("");

                let mut port: Option<u16> = None;
                let mut event: Option<String> = None;
                let mut left: Option<u64> = None;
                for pair in query.split('&') {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    match key {
                        "port" => port = value.parse().ok(),
                        "event" => event = Some(value.to_owned()),
                        "left" => left = value.parse().ok(),
                        _ => {}
                    }
                }

                let peer_ports = port
                    .map(|port| shared.record_announce(port, event.as_deref(), left))
                    .unwrap_or_default();
                let complete = peer_ports.len();

                let mut peers = Vec::with_capacity(peer_ports.len() * 6);
                for peer_port in peer_ports {
                    peers.extend_from_slice(&[
                        127,
                        0,
                        0,
                        1,
                        (peer_port >> 8) as u8,
                        (peer_port & 0xff) as u8,
                    ]);
                }
                let mut body = format!(
                    "d8:completei{complete}e10:downloadedi0e10:incompletei0e8:intervali{interval_secs}e5:peers{}:",
                    peers.len()
                )
                .into_bytes();
                body.extend_from_slice(&peers);
                body.push(b'e');
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            }
        });
        (format!("http://{addr}/announce"), tracker, task)
    }

    /// Minimal BEP 15 UDP tracker. It records announces per listen port and
    /// returns the other known peers as compact IPv4 addresses.
    async fn spawn_swarm_udp_tracker(
        interval_secs: u32,
    ) -> (String, SwarmTracker, tokio::task::JoinHandle<()>) {
        let socket = tokio::net::UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = socket.local_addr().unwrap();
        let tracker = SwarmTracker::default();
        let shared = tracker.clone();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            loop {
                let Ok((len, peer_addr)) = socket.recv_from(&mut buf).await else {
                    break;
                };
                if len < 16 {
                    continue;
                }
                let action = u32::from_be_bytes(buf[8..12].try_into().unwrap());
                let tid = &buf[12..16];
                match action {
                    0 => {
                        // Connect: action, same transaction id, connection id.
                        let mut resp = Vec::with_capacity(16);
                        resp.extend_from_slice(&0u32.to_be_bytes());
                        resp.extend_from_slice(tid);
                        resp.extend_from_slice(&0x41727101980u64.to_be_bytes());
                        let _ = socket.send_to(&resp, peer_addr).await;
                    }
                    1 if len >= 98 => {
                        // Announce: left at 64..72, event at 80..84, port at 96..98.
                        let left = u64::from_be_bytes(buf[64..72].try_into().unwrap());
                        let event = u32::from_be_bytes(buf[80..84].try_into().unwrap());
                        let port = u16::from_be_bytes(buf[96..98].try_into().unwrap());
                        let name = match event {
                            1 => "completed",
                            2 => "started",
                            3 => "stopped",
                            _ => "none",
                        };
                        let peer_ports = shared.record_announce(port, Some(name), Some(left));
                        let mut resp = Vec::with_capacity(20 + peer_ports.len() * 6);
                        resp.extend_from_slice(&1u32.to_be_bytes());
                        resp.extend_from_slice(tid);
                        resp.extend_from_slice(&interval_secs.to_be_bytes());
                        resp.extend_from_slice(&(peer_ports.len() as u32).to_be_bytes()); // leechers
                        resp.extend_from_slice(&0u32.to_be_bytes()); // seeders
                        for peer_port in peer_ports {
                            resp.extend_from_slice(&[
                                127,
                                0,
                                0,
                                1,
                                (peer_port >> 8) as u8,
                                (peer_port & 0xff) as u8,
                            ]);
                        }
                        let _ = socket.send_to(&resp, peer_addr).await;
                    }
                    _ => {}
                }
            }
        });
        (format!("udp://{addr}/announce"), tracker, task)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn completed_torrent_reannounces_and_seeds_new_leecher() {
        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Seeding Test";
        let seed_root = root.path().join("seed");
        std::fs::create_dir_all(&seed_root).unwrap();
        let payload: Vec<u8> = (0..65_536u32).map(|i| ((i * 7) % 251) as u8).collect();
        std::fs::write(seed_root.join("payload.bin"), &payload).unwrap();

        let tracker_interval = 3u64;
        let (tracker_url, tracker, tracker_task) =
            spawn_swarm_http_tracker(tracker_interval).await;
        let created = create_torrent(
            &seed_root,
            CreateTorrentOptions {
                name: Some(name),
                trackers: vec![tracker_url.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let free_port = || {
            let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let source_port = free_port();
        let mut target_port = free_port();
        while target_port == source_port {
            target_port = free_port();
        }
        let mut leecher_port = free_port();
        while leecher_port == source_port || leecher_port == target_port {
            leecher_port = free_port();
        }

        let make_manager = |download_dir: &Path, state_name: &str, listen_port: u16| {
            TorrentManager::new(TorrentConfig {
                download_dir: download_dir.to_path_buf(),
                state_dir: root.path().join(state_name),
                listen_port,
                download_limit_kib: 0,
                upload_limit_kib: 0,
                max_peers: Some(20),
                enable_dht: false,
                enable_lsd: false,
                ipv4_only: true,
                blocklist_file: None,
                mse_mode: MseMode::Disabled,
                bind_interface: None,
                proxy_url: None,
                pex_enabled: true,
            })
        };

        // Source seeder already holds the data and registers with the tracker.
        let source_mgr = make_manager(&seed_root, "source-state", source_port);
        source_mgr.start().await.unwrap();
        let source_added = source_mgr
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut source_ready = false;
        let mut source_diag = String::from("no snapshot");
        for _ in 0..400 {
            let snap = source_mgr.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == source_added.id) {
                source_diag = format!(
                    "state={:?} progress={} pieces={}/{} save_path={:?} files={:?} error={:?}",
                    t.state, t.progress, t.pieces_have, t.total_pieces, t.save_path, t.files, t.error
                );
                if t.state == TorrentState::Seeding && tracker.has_peer(source_port) {
                    source_ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            source_ready,
            "source seeder did not register with the tracker: {source_diag}; events={:?}",
            tracker.events_for(source_port)
        );

        // Target downloads from source, completes, and must become a live seed.
        let target_root = root.path().join("target");
        let target_mgr = make_manager(&target_root, "target-state", target_port);
        target_mgr.start().await.unwrap();
        let target_added = target_mgr
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let downloaded_path = target_root.join("payload.bin");
        let mut target_seeding = false;
        for _ in 0..600 {
            let snap = target_mgr.snapshot().await;
            let state = snap
                .torrents
                .iter()
                .find(|t| t.id == target_added.id)
                .map(|t| t.state);
            if state == Some(TorrentState::Seeding)
                && std::fs::read(&downloaded_path).ok().as_deref() == Some(payload.as_slice())
            {
                target_seeding = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            target_seeding,
            "target did not complete and enter Seeding; events={:?}",
            tracker.events_for(target_port)
        );

        let mut completed_seen = false;
        for _ in 0..400 {
            if tracker.completed_count(target_port) >= 1 {
                completed_seen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let events_after_completion = tracker.events_for(target_port);
        assert!(
            completed_seen,
            "tracker did not receive event=completed after target finished: {events_after_completion:?}"
        );
        assert_eq!(
            events_after_completion
                .iter()
                .filter(|event| event.as_str() == "started")
                .count(),
            1,
            "started event must be sent once: {events_after_completion:?}"
        );
        assert_eq!(
            events_after_completion
                .iter()
                .filter(|event| event.as_str() == "completed")
                .count(),
            1,
            "completed event must be sent once: {events_after_completion:?}"
        );
        assert_eq!(
            events_after_completion.first().map(String::as_str),
            Some("started"),
            "first announce must be started: {events_after_completion:?}"
        );

        let target_row = wait_for_tracker_row(
            &target_mgr,
            target_added.id,
            &tracker_url,
            200,
            |tr| tr.state == TrackerStateView::Working && tr.next_announce_unix.is_some(),
        )
        .await;
        assert!(target_row.last_success_unix.is_some());

        // Automatic reannounce must continue after completion.
        let announces_at_completion = tracker.announces_for(target_port);
        let mut reannounced = false;
        for _ in 0..400 {
            if tracker.announces_for(target_port) > announces_at_completion {
                reannounced = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let events_after_timer = tracker.events_for(target_port);
        assert!(
            reannounced,
            "completed torrent stopped announcing on its timer: {events_after_timer:?}"
        );
        assert_eq!(
            tracker.completed_count(target_port),
            1,
            "completed event must not repeat on later announces: {events_after_timer:?}"
        );
        let completed_index = events_after_timer
            .iter()
            .position(|event| event.as_str() == "completed")
            .expect("completed event");
        assert!(
            events_after_timer[completed_index + 1..]
                .iter()
                .all(|event| event.as_str() == "none"),
            "later announces must not resend started/completed: {events_after_timer:?}"
        );
        let target_lefts = tracker.lefts_for(target_port);
        assert_eq!(
            target_lefts.get(completed_index).copied().flatten(),
            Some(0),
            "completed announce must report left=0: {target_lefts:?}"
        );

        // Leave target as the only seed. A fresh leecher must learn it from the
        // tracker and download the full payload from the completed target.
        source_mgr.stop().await;
        tracker.remove_peer(source_port);
        let uploaded_before = target_mgr
            .snapshot()
            .await
            .torrents
            .into_iter()
            .find(|t| t.id == target_added.id)
            .map(|t| t.uploaded_bytes)
            .unwrap_or(0);

        let leecher_root = root.path().join("leecher");
        let leecher_mgr = make_manager(&leecher_root, "leecher-state", leecher_port);
        leecher_mgr.start().await.unwrap();
        let leecher_added = leecher_mgr
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let leecher_path = leecher_root.join("payload.bin");
        let mut leecher_seeding = false;
        for _ in 0..600 {
            let snap = leecher_mgr.snapshot().await;
            let state = snap
                .torrents
                .iter()
                .find(|t| t.id == leecher_added.id)
                .map(|t| t.state);
            if state == Some(TorrentState::Seeding)
                && std::fs::read(&leecher_path).ok().as_deref() == Some(payload.as_slice())
            {
                leecher_seeding = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let leecher_peers = tracker.peers_returned_to(leecher_port);
        assert!(
            leecher_peers.contains(&target_port),
            "tracker did not give the completed target peer to the new leecher: {leecher_peers:?}"
        );
        assert!(
            leecher_seeding,
            "new leecher did not download from the completed target; target events={:?} target peers={:?} leecher events={:?}",
            tracker.events_for(target_port),
            tracker.peers_returned_to(leecher_port),
            tracker.events_for(leecher_port)
        );

        let target_snap = target_mgr.snapshot().await;
        let target_after = target_snap
            .torrents
            .iter()
            .find(|t| t.id == target_added.id)
            .expect("target stays listed");
        assert_eq!(target_after.state, TorrentState::Seeding);
        assert!(
            target_after.uploaded_bytes > uploaded_before,
            "completed target did not upload to the new leecher: before={uploaded_before} after={} peers={:?}",
            target_after.uploaded_bytes,
            target_after.peers_detail
        );
        let final_row = target_after
            .tracker_details
            .iter()
            .find(|tr| tr.url == tracker_url)
            .expect("target tracker row stays listed");
        assert_eq!(final_row.state, TrackerStateView::Working);
        assert!(final_row.next_announce_unix.is_some());

        leecher_mgr.stop().await;
        target_mgr.stop().await;
        tracker_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn udp_tracker_sends_completed_once_and_keeps_announcing() {
        let root = tempfile::tempdir().unwrap();
        let seed_root = root.path().join("seed");
        std::fs::create_dir_all(&seed_root).unwrap();
        let payload: Vec<u8> = (0..65_536u32).map(|i| ((i * 11) % 251) as u8).collect();
        std::fs::write(seed_root.join("payload.bin"), &payload).unwrap();

        // The engine clamps the tracker interval to 5 seconds. An interval of 1
        // lets the test check that completed is sent promptly (not on the next
        // timer tick) and that later timer announces keep running.
        let (tracker_url, tracker, tracker_task) = spawn_swarm_udp_tracker(1).await;
        let created = create_torrent(
            &seed_root,
            CreateTorrentOptions {
                name: Some("OxidBit UDP Test"),
                trackers: vec![tracker_url.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let free_port = || {
            let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let source_port = free_port();
        let mut target_port = free_port();
        while target_port == source_port {
            target_port = free_port();
        }

        let make_manager = |download_dir: &Path, state_name: &str, listen_port: u16| {
            TorrentManager::new(TorrentConfig {
                download_dir: download_dir.to_path_buf(),
                state_dir: root.path().join(state_name),
                listen_port,
                download_limit_kib: 0,
                upload_limit_kib: 0,
                max_peers: Some(20),
                enable_dht: false,
                enable_lsd: false,
                ipv4_only: true,
                blocklist_file: None,
                mse_mode: MseMode::Disabled,
                bind_interface: None,
                proxy_url: None,
                pex_enabled: true,
            })
        };

        let source_mgr = make_manager(&seed_root, "source-state", source_port);
        source_mgr.start().await.unwrap();
        let source_added = source_mgr
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut source_ready = false;
        for _ in 0..400 {
            let snap = source_mgr.snapshot().await;
            if snap.torrents.iter().any(|t| {
                t.id == source_added.id && t.state == TorrentState::Seeding
            }) && tracker.has_peer(source_port)
            {
                source_ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            source_ready,
            "source seed did not start and announce to the UDP tracker: events={:?}",
            tracker.events_for(source_port)
        );

        // Target learns the source from the UDP tracker peer list. Its tracker
        // announce reports started, then completed, then no event.
        let target_root = root.path().join("target");
        let target_mgr = make_manager(&target_root, "target-state", target_port);
        target_mgr.start().await.unwrap();
        let target_added = target_mgr
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let downloaded_path = target_root.join("payload.bin");
        let mut target_seeding = false;
        for _ in 0..600 {
            let snap = target_mgr.snapshot().await;
            let state = snap
                .torrents
                .iter()
                .find(|t| t.id == target_added.id)
                .map(|t| t.state);
            if state == Some(TorrentState::Seeding)
                && std::fs::read(&downloaded_path).ok().as_deref() == Some(payload.as_slice())
            {
                target_seeding = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            target_seeding,
            "target did not complete via UDP-tracked torrent; events={:?}",
            tracker.events_for(target_port)
        );

        // The timer interval is 5 seconds, so completed within 3 seconds must
        // come from the completion wake-up, not a periodic timer announce.
        let mut completed_seen = false;
        for _ in 0..60 {
            if tracker.completed_count(target_port) >= 1 {
                completed_seen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let events_after_completion = tracker.events_for(target_port);
        assert!(
            completed_seen,
            "UDP tracker did not receive a prompt completed event: {events_after_completion:?}"
        );
        assert_eq!(
            events_after_completion
                .iter()
                .filter(|event| event.as_str() == "started")
                .count(),
            1,
            "UDP started event must be sent once: {events_after_completion:?}"
        );
        assert_eq!(
            tracker.completed_count(target_port),
            1,
            "UDP completed event must be sent once: {events_after_completion:?}"
        );
        assert_eq!(
            events_after_completion.first().map(String::as_str),
            Some("started"),
            "first UDP announce must be started: {events_after_completion:?}"
        );

        let announces_at_completion = tracker.announces_for(target_port);
        let mut reannounced = false;
        for _ in 0..240 {
            if tracker.announces_for(target_port) > announces_at_completion {
                reannounced = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let events_after_timer = tracker.events_for(target_port);
        assert!(
            reannounced,
            "completed torrent stopped UDP announces on its timer: {events_after_timer:?}"
        );
        assert_eq!(
            tracker.completed_count(target_port),
            1,
            "UDP completed event must not repeat on later announces: {events_after_timer:?}"
        );
        let completed_index = events_after_timer
            .iter()
            .position(|event| event.as_str() == "completed")
            .expect("completed event");
        assert!(
            events_after_timer[completed_index + 1..]
                .iter()
                .all(|event| event.as_str() == "none"),
            "later UDP announces must not resend started/completed: {events_after_timer:?}"
        );
        assert_eq!(
            tracker.lefts_for(target_port)
                .get(completed_index)
                .copied()
                .flatten(),
            Some(0),
            "UDP completed announce must report left=0"
        );

        let row = wait_for_tracker_row(
            &target_mgr,
            target_added.id,
            &tracker_url,
            200,
            |tr| tr.state == TrackerStateView::Working && tr.next_announce_unix.is_some(),
        )
        .await;
        assert!(row.last_success_unix.is_some());

        source_mgr.stop().await;
        target_mgr.stop().await;
        tracker_task.abort();
    }

    /// A finished seeder must keep the bounded retry for outgoing peers that
    /// fail to connect. Before this fix, the finished state parked every failed
    /// peer as NotNeeded forever, and later tracker replies ignored it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn completed_seeder_retries_failed_outgoing_peer() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let root = tempfile::tempdir().unwrap();
        let seed_root = root.path().join("seed");
        std::fs::create_dir_all(&seed_root).unwrap();
        let payload: Vec<u8> = (0..32_768u32).map(|i| (i % 239) as u8).collect();
        std::fs::write(seed_root.join("payload.bin"), &payload).unwrap();

        // A long tracker interval isolates retries from periodic announces.
        let (tracker_url, tracker, tracker_task) = spawn_swarm_http_tracker(300).await;

        // A fake peer port accepts TCP and closes before the handshake, so each
        // outgoing attempt fails quickly.
        let fake_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let fake_port = fake_listener.local_addr().unwrap().port();
        tracker.add_peer(fake_port);
        let attempts = std::sync::Arc::new(AtomicUsize::new(0));
        let attempts_task = attempts.clone();
        let fake_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = fake_listener.accept().await else {
                    break;
                };
                attempts_task.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });

        let free_port = || {
            let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let mut listen_port = free_port();
        while listen_port == fake_port {
            listen_port = free_port();
        }

        let created = create_torrent(
            &seed_root,
            CreateTorrentOptions {
                name: Some("OxidBit Retry Test"),
                trackers: vec![tracker_url.clone()],
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let manager = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join("state"),
            listen_port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        manager.start().await.unwrap();
        let added = manager
            .add(
                AddSource::TorrentBytes(torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();

        let mut working = false;
        for _ in 0..400 {
            let snap = manager.snapshot().await;
            if snap.torrents.iter().any(|t| {
                t.id == added.id
                    && t.state == TorrentState::Seeding
                    && t.tracker_details
                        .iter()
                        .any(|tr| tr.url == tracker_url && tr.state == TrackerStateView::Working)
            }) {
                working = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(working, "completed seed did not reach Working tracker state");

        let mut first_attempt = false;
        for _ in 0..200 {
            if attempts.load(Ordering::SeqCst) >= 1 {
                first_attempt = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            first_attempt,
            "completed seed did not try the tracker-supplied peer"
        );

        // First retry delay uses the initial 10-second backoff with jitter.
        // Allow up to 60 seconds so a slower machine does not make it flaky;
        // a regression waits the full window and then fails on the assertion.
        let mut retried = false;
        for _ in 0..1200 {
            if attempts.load(Ordering::SeqCst) >= 2 {
                retried = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            retried,
            "completed seeder did not retry a failed outgoing peer: attempts={} tracker_events={:?}",
            attempts.load(Ordering::SeqCst),
            tracker.events_for(listen_port)
        );
        let snap = manager.snapshot().await;
        let row = snap
            .torrents
            .iter()
            .find(|t| t.id == added.id)
            .expect("seed stays listed");
        assert_eq!(row.state, TorrentState::Seeding);
        assert_eq!(
            tracker.completed_count(listen_port),
            0,
            "a torrent already complete at start must not send completed after started"
        );
        assert_eq!(
            tracker.events_for(listen_port).first().map(String::as_str),
            Some("started")
        );

        manager.stop().await;
        fake_task.abort();
        tracker_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn seeder_and_leecher_snapshots_list_live_peer_speeds() {
        let root = tempfile::tempdir().unwrap();
        let name = "OxidBit Upload Visibility Test";
        let seed_root = root.path().join("seed");
        std::fs::create_dir_all(&seed_root).unwrap();
        // 256 KiB at a 64 KiB/s upload limit keeps the seeder uploading for
        // about four seconds, long enough to sample many snapshots.
        let payload: Vec<u8> = (0..262_144u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(seed_root.join("payload.bin"), &payload).unwrap();
        let created = create_torrent(
            &seed_root,
            CreateTorrentOptions {
                name: Some(name),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let torrent_bytes = created.as_bytes().unwrap().to_vec();

        let free_port = || {
            let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };
        let seed_port = free_port();
        let mut leech_port = free_port();
        while leech_port == seed_port {
            leech_port = free_port();
        }

        let seeder = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join("seed-state"),
            listen_port: seed_port,
            download_limit_kib: 0,
            upload_limit_kib: 64,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        seeder.start().await.unwrap();
        let seeded = seeder
            .add(
                AddSource::TorrentBytes(torrent_bytes.clone()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut seeder_ready = false;
        let mut seeder_last = String::from("no snapshot");
        for _ in 0..120 {
            let snap = seeder.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == seeded.id) {
                seeder_last = format!(
                    "state={:?} progress={} pieces={}/{}",
                    t.state, t.progress, t.pieces_have, t.total_pieces
                );
                if t.state == TorrentState::Seeding {
                    seeder_ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            seeder_ready,
            "seeder did not finish checking seed files: {seeder_last}"
        );

        let leecher = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("leech"),
            state_dir: root.path().join("leech-state"),
            listen_port: leech_port,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: MseMode::Disabled,
            bind_interface: None,
            proxy_url: None,
            pex_enabled: true,
        });
        leecher.start().await.unwrap();
        let session = leecher.session().unwrap();
        let seeder_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), seed_port);
        let response = session
            .add_torrent(
                AddTorrent::from_bytes(torrent_bytes),
                Some(AddTorrentOptions {
                    overwrite: true,
                    initial_peers: Some(vec![seeder_addr]),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
        let _leecher_handle = response.into_handle().unwrap();

        let mut uploading_peer: Option<(String, u64, u64)> = None;
        let mut downloading_peer: Option<(String, u64, u64)> = None;
        let mut saw_torrent_upload_bps = false;
        let mut saw_torrent_download_bps = false;
        let mut last_seen = String::from("no snapshot");
        let mut leecher_last = String::from("no snapshot");
        for _ in 0..600 {
            let snap = seeder.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == seeded.id) {
                last_seen = format!(
                    "state={:?} upload_bps={} uploaded={} peers={:?}",
                    t.state, t.upload_bps, t.uploaded_bytes, t.peers_detail
                );
                saw_torrent_upload_bps |= t.upload_bps > 0;
                if uploading_peer.is_none()
                    && let Some(peer) = t
                        .peers_detail
                        .iter()
                        .find(|p| p.uploaded > 0 && p.upload_bps > 0)
                {
                    uploading_peer = Some((peer.address.clone(), peer.uploaded, peer.upload_bps));
                }
            }
            let leech_snap = leecher.snapshot().await;
            if let Some(t) = leech_snap.torrents.first() {
                leecher_last = format!(
                    "state={:?} progress={} download_bps={} downloaded={} peers={:?}",
                    t.state, t.progress, t.download_bps, t.downloaded_bytes, t.peers_detail
                );
                saw_torrent_download_bps |= t.download_bps > 0;
                if downloading_peer.is_none()
                    && let Some(peer) = t
                        .peers_detail
                        .iter()
                        .find(|p| p.downloaded > 0 && p.download_bps > 0)
                {
                    downloading_peer =
                        Some((peer.address.clone(), peer.downloaded, peer.download_bps));
                }
            }
            if uploading_peer.is_some() && downloading_peer.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        leecher.stop().await;
        seeder.stop().await;
        assert!(
            uploading_peer.is_some(),
            "seeder snapshot never listed an uploading peer with a live upload speed; last: {last_seen}"
        );
        assert!(
            saw_torrent_upload_bps,
            "seeder torrent never reported a positive upload speed; last: {last_seen}"
        );
        assert!(
            downloading_peer.is_some(),
            "leecher snapshot never listed a downloading peer with a live download speed; last: {leecher_last}"
        );
        assert!(
            saw_torrent_download_bps,
            "leecher torrent never reported a positive download speed; last: {leecher_last}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn add_rejects_bad_inputs_while_running() {
        let root = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("dl"),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        assert!(matches!(
            manager
                .add(
                    AddSource::Magnet("not a magnet".into()),
                    AddOptions::default()
                )
                .await,
            Err(TorrentError::InvalidInput(_))
        ));
        let conflict = format!(
            "magnet:?xt=urn:btih:{}&xt=urn:btih:{}",
            "01".repeat(20),
            "89".repeat(20)
        );
        assert!(matches!(
            manager
                .add(AddSource::Magnet(conflict), AddOptions::default())
                .await,
            Err(TorrentError::InvalidInput(reason)) if reason.contains("conflicting")
        ));
        assert!(manager.snapshot().await.torrents.is_empty());
        assert!(matches!(
            manager
                .add(
                    AddSource::TorrentUrl("ftp://example.com/a.torrent".into()),
                    AddOptions::default()
                )
                .await,
            Err(TorrentError::InvalidInput(_))
        ));
        assert!(matches!(
            manager
                .add(AddSource::TorrentBytes(Vec::new()), AddOptions::default())
                .await,
            Err(TorrentError::InvalidInput(_))
        ));
        // Garbage bytes fail cleanly in the engine decoder.
        assert!(matches!(
            manager
                .add(
                    AddSource::TorrentBytes(b"not a torrent".to_vec()),
                    AddOptions::default()
                )
                .await,
            Err(TorrentError::Engine(_))
        ));
        assert!(matches!(
            manager
                .inspect(AddSource::TorrentBytes(b"not a torrent".to_vec()), Vec::new())
                .await,
            Err(TorrentError::Engine(_))
        ));
        assert!(matches!(
            manager
                .inspect(AddSource::Magnet("not a magnet".into()), Vec::new())
                .await,
            Err(TorrentError::InvalidInput(_))
        ));
        assert!(matches!(
            manager
                .inspect(
                    AddSource::TorrentUrl("ftp://example.com/a.torrent".into()),
                    Vec::new()
                )
                .await,
            Err(TorrentError::InvalidInput(_))
        ));
        manager.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inspect_reads_metadata_without_adding_or_downloading() {
        let root = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("dl"),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        let name = "Show.S01E01.1080p.WEB.zip";
        let tracker = "udp://tracker.example:1337/announce";
        let torrent = format!(
            "d8:announce{}:{}4:infod6:lengthi1024e4:name{}:{}12:piece lengthi16384e6:pieces20:{}ee",
            tracker.len(),
            tracker,
            name.len(),
            name,
            "a".repeat(20)
        )
        .into_bytes();

        let inspected = manager
            .inspect(AddSource::TorrentBytes(torrent.clone()), Vec::new())
            .await
            .unwrap();
        assert_eq!(inspected.summary.name, name);
        assert_eq!(inspected.summary.files.len(), 1);
        assert_eq!(inspected.summary.files[0].path, name);
        assert_eq!(inspected.summary.files[0].length, 1024);
        assert_eq!(inspected.summary.trackers, vec![tracker]);
        assert_eq!(inspected.torrent_bytes, torrent);
        assert!(
            manager.snapshot().await.torrents.is_empty(),
            "inspection must not add a torrent"
        );
        let listing = std::fs::read_dir(root.path().join("dl"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true);
        assert!(listing, "inspection must not create payload files");

        // The same bytes add cleanly after inspection without resolving again.
        let added = manager
            .add(
                AddSource::TorrentBytes(inspected.torrent_bytes),
                AddOptions::default(),
            )
            .await
            .unwrap();
        assert!(added.was_added);
        assert_eq!(manager.snapshot().await.torrents.len(), 1);
        manager.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inspect_fetches_torrent_url_without_adding_or_downloading() {
        let root = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("dl"),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        let name = "URL.Show.S01E01.1080p.mkv";
        let torrent = format!(
            "d8:announce35:udp://tracker.example:1337/announce4:infod6:lengthi1024e4:name{}:{}12:piece lengthi16384e6:pieces20:{}ee",
            name.len(),
            name,
            "b".repeat(20)
        )
        .into_bytes();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let served = torrent.clone();
        let server = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-bittorrent\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    served.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&served).await;
                let _ = stream.shutdown().await;
            }
        });

        let inspected = manager
            .inspect(
                AddSource::TorrentUrl(format!("http://{addr}/URL.Show.S01E01.1080p.mkv.torrent")),
                Vec::new(),
            )
            .await
            .unwrap();
        assert_eq!(inspected.summary.name, name);
        assert_eq!(inspected.summary.files.len(), 1);
        assert_eq!(inspected.summary.files[0].path, name);
        assert_eq!(inspected.torrent_bytes, torrent);
        assert!(
            manager.snapshot().await.torrents.is_empty(),
            "URL inspection must not add a torrent"
        );
        let listing = std::fs::read_dir(root.path().join("dl"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true);
        assert!(listing, "URL inspection must not create payload files");
        server.abort();
        manager.stop().await;
    }
}
