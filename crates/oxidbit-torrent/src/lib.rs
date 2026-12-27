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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use librqbit::dht::DhtPersistenceConfig;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, DhtSessionConfig, ListenerMode,
    ListenerOptions, ManagedTorrent, Session, SessionOptions, SessionPersistenceConfig,
    TorrentStats, TorrentStatsState,
};
pub use librqbit::MseMode;
use serde::Serialize;

mod geoip;
mod magnet;
pub use geoip::PeerCountry;
pub use magnet::{PreparedMagnet, is_bare_info_hash, prepare_magnet_link};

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

#[derive(Clone, Debug, Serialize)]
pub struct TorrentFileView {
    pub index: usize,
    pub name: String,
    pub length: u64,
    pub included: bool,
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
    pub is_seed: Option<bool>,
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

#[derive(Clone, Debug)]
pub enum AddSource {
    Magnet(String),
    TorrentBytes(Vec<u8>),
    TorrentUrl(String),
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

struct Inner {
    config: RwLock<TorrentConfig>,
    session: RwLock<Option<Arc<Session>>>,
    /// Serializes start/stop so a VPN loss and reconnect cannot race.
    lifecycle: tokio::sync::Mutex<()>,
    added: Mutex<HashMap<String, u64>>,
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
        opts.bind_device_name = None; // not supported on Windows; VPN gate controls start/stop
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

    /// Take a cheap point-in-time snapshot for the UI. Never blocks on network
    /// I/O; at most locks torrent state briefly.
    pub async fn snapshot(&self) -> EngineSnapshot {
        let config = self.config();
        let Some(session) = self.session() else {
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
        let api = Api::new(session.clone(), None);
        let mut torrents: Vec<TorrentView> = handles
            .iter()
            .map(|handle| self.build_torrent_view(&api, handle))
            .collect();
        torrents.sort_by_key(|t| t.id);

        EngineSnapshot {
            session: SessionView {
                running: true,
                download_bps: session_stats.download_speed.as_bytes(),
                upload_bps: session_stats.upload_speed.as_bytes(),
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

    fn build_torrent_view(&self, api: &Api, handle: &Arc<ManagedTorrent>) -> TorrentView {
        let stats: TorrentStats = handle.stats();
        let id = handle.id();
        let info_hash = handle.info_hash().as_string();
        let name = handle
            .name()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Torrent {}", &info_hash[..info_hash.len().min(12)]));

        let metadata = handle.metadata.load_full();
        let only_files = handle.only_files();
        let mut files: Vec<TorrentFileView> = Vec::new();
        let mut piece_size: u64 = 0;
        let mut total_pieces_from_meta: u32 = 0;
        if let Some(meta) = &metadata {
            let info = meta.info.info();
            piece_size = info.piece_length as u64;
            total_pieces_from_meta = meta.info.lengths().total_pieces();
            for (index, fd) in meta.info.iter_file_details().enumerate() {
                let included = only_files
                    .as_ref()
                    .map(|selected| selected.contains(&index))
                    .unwrap_or(true);
                files.push(TorrentFileView {
                    index,
                    name: fd.filename.to_string(),
                    length: fd.len,
                    included,
                });
            }
        }

        let category = categorize(&name, &files);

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

        let live = stats.live.as_ref();
        let download_bps = live.map(|l| l.download_speed.as_bytes()).unwrap_or(0);
        let upload_bps = live.map(|l| l.upload_speed.as_bytes()).unwrap_or(0);
        let mut peers = live.map(|l| l.snapshot.peer_stats.live).unwrap_or(0);
        let seeds = live
            .map(|l| l.snapshot.peer_stats.live_seeders)
            .unwrap_or(0);

        let mut peers_detail = collect_peer_details(handle);
        if peers == 0 && !peers_detail.is_empty() {
            peers = peers_detail.len().min(u32::MAX as usize) as u32;
        }
        peers_detail.truncate(100);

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

        let (pieces, pieces_have, total_pieces) = collect_pieces(api, id, total_pieces_from_meta);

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

        TorrentView {
            id,
            info_hash,
            name,
            category,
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
            piece_size,
            total_pieces,
            pieces_have,
            trackers,
            files,
            peers_detail,
            pieces,
            error,
            added_unix,
            sequential: false,
        }
    }

    fn handle(
        &self,
        session: &Arc<Session>,
        id: usize,
    ) -> Result<Arc<ManagedTorrent>, TorrentError> {
        session.get(id.into()).ok_or(TorrentError::NotFound(id))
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
    downloaded: u64,
    uploaded: u64,
) -> PeerView {
    let country = geoip::country_for_address(&address);
    PeerView {
        address,
        client,
        country,
        // librqbit 9.1 exposes per-peer cumulative counters, not per-peer
        // instantaneous rates.
        download_bps: 0,
        upload_bps: 0,
        downloaded,
        uploaded,
        // Peer seed state is not part of the public snapshot in 9.1.
        is_seed: None,
    }
}

fn collect_peer_details(handle: &Arc<ManagedTorrent>) -> Vec<PeerView> {
    let Some(live) = handle.live() else {
        return Vec::new();
    };
    let snapshot = live.per_peer_stats_snapshot(Default::default());
    let mut peers: Vec<PeerView> = snapshot
        .peers
        .into_iter()
        .map(|(address, stats)| {
            build_peer_view(
                address,
                stats.client_name,
                stats.counters.fetched_bytes,
                stats.counters.uploaded_bytes,
            )
        })
        .collect();
    peers.sort_by(|a, b| {
        b.downloaded
            .cmp(&a.downloaded)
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
        let us = build_peer_view("8.8.8.8:51413".into(), None, 10, 20);
        let country = us.country.expect("public IPv4 peer must resolve");
        assert_eq!(country.code, "US");
        assert_eq!(country.name, "United States");

        let ca = build_peer_view("[2001:4860:4860::8888]:6881".into(), None, 0, 0);
        let country = ca.country.expect("public IPv6 peer must resolve");
        assert_eq!(country.code, "CA");
        assert_eq!(country.name, "Canada");

        assert!(build_peer_view("127.0.0.1:51413".into(), None, 0, 0).country.is_none());
        assert!(build_peer_view("192.0.2.88:52114".into(), None, 0, 0).country.is_none());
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
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            mse_mode: seeder_mode,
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
        let (transfer, observed_peer) = tokio::time::timeout(Duration::from_secs(35), async {
            let wait = handle.wait_until_completed();
            tokio::pin!(wait);
            let mut seen: Option<PeerView> = None;
            loop {
                let done = match tokio::time::timeout(Duration::from_millis(5), &mut wait).await {
                    Ok(done) => Some(done),
                    Err(_) => None,
                };
                if seen.is_none() {
                    for manager in [&seeder, &leecher] {
                        let snap = manager.snapshot().await;
                        if let Some(peer) = snap
                            .torrents
                            .into_iter()
                            .flat_map(|t| t.peers_detail)
                            .next()
                        {
                            seen = Some(peer);
                            break;
                        }
                    }
                }
                if let Some(done) = done {
                    return (done, seen);
                }
            }
        })
        .await
        .expect("peer-encryption test transfer timed out");
        transfer.expect("peer-encryption test transfer failed");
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
        manager.stop().await;
    }
}
