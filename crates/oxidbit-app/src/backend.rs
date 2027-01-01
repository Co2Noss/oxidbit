//! Backend coordinator: VPN gate state machine, torrent engine lifecycle,
//! pending queue, tracker refreshing, settings, notices and UI model building.
//!
//! The central safety rule: in a VPN mode the torrent engine is only started
//! after the gate is fully verified (VPN adapter, winning default route, DNS,
//! and a multi-source public exit-IP check that identifies a NordVPN network).
//! Direct connection mode skips all VPN checks and starts the engine without a
//! VPN. In VPN modes, local checks run in a 250 ms loop (each check takes about
//! 0.25 s after the helper starts); any failure closes the gate immediately,
//! stops and replaces the torrent manager, and requeues in-flight additions.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use oxidbit_blocklist::{AUTO_REFRESH_HOURS, BlocklistManager, BlocklistRefresh, SourceKind};
use oxidbit_gui::{
    BlockSourceUi, CategoryUi, ExternalIpSourceUi, FilePriorityUi, FileUi, HostCountUi,
    NoticeLevel, NoticeUi,
    PeerBlockUi, PeerCountryUi, PeerUi, PendingSafetyUi, PendingUi, PlatformUi, SessionUi,
    SettingsUi, SpeedPoint,
    TorrentStateUi, TorrentUi, TrackerSourceUi, TrackerStatusUi, TrackerUi, TrackersUi, UiAction,
    UiModel, VpnCheckUi, VpnModeUi, VpnUi,
};
use oxidbit_platform as platform;
use oxidbit_torrent::{
    AddOptions, AddOutcome, AddSource, EngineSnapshot, FilePriority, InspectedTorrent, PeerView,
    SessionView, TorrentCategory, TorrentConfig, TorrentFileView, TorrentManager, TorrentState,
    TorrentView, TrackerStateView, TrackerView,
};
use oxidbit_trackers::{TrackerManager, TrackerRefresh};
use oxidbit_vpn::{
    BuiltInController, BuiltInStatus, CheckStatus, GateCheck, GateMode, GateReport, WgSummary,
    fetch_public_ip,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

use crate::gate::{GateShared, spawn_gate_loop};
use crate::parse::{AddJobInfo, parse_add_input, truncate_chars};
use crate::safety;
use crate::settings::{
    MAX_PENDING_INPUTS, PersistedSettings, VpnModeSetting, wireguard_summary_line,
};

#[path = "updater.rs"]
mod updater;

const MAX_CONCURRENT_ADDS: usize = 2;

/// Remove one pending entry and abort its add task when it is already running.
fn take_pending_entry(
    pending: &mut Vec<PendingEntry>,
    add_aborts: &mut HashMap<u64, tokio::task::AbortHandle>,
    id: u64,
) -> Option<PendingEntry> {
    let index = pending.iter().position(|p| p.ui_id == id)?;
    let entry = pending.remove(index);
    if let Some(abort) = add_aborts.remove(&id) {
        abort.abort();
    }
    Some(entry)
}
const MAX_HISTORY_POINTS: usize = 120;
const ADD_TIMEOUT_SECS: u64 = 180;
const PUBLISH_INTERVAL_MS: u64 = 180;
const DETAIL_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const PERSIST_DEBOUNCE: Duration = Duration::from_millis(35);
/// Minimum time between disk saves of the per-torrent upload totals while
/// uploads are active. Stops, pauses, removal and app exit save at once.
const TORRENT_STATS_SAVE_INTERVAL: Duration = Duration::from_secs(10);
/// How long a finished add can still be cancelled by a click on its old
/// pending row (the UI sees the model a few frames behind the backend).
const RECENT_ADD_GRACE: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// Channel types
// ---------------------------------------------------------------------------

pub enum BuiltInOp {
    Connect,
    Disconnect,
}

pub enum Input {
    Ui(UiAction),
    ForwardedMagnet(String),
    Internal(InternalEvent),
    Shutdown(Arc<AtomicBool>),
}

pub enum InternalEvent {
    GateLocal {
        report: GateReport,
        epoch: u64,
        mode: GateMode,
    },
    GateFullStarted {
        epoch: u64,
        mode: GateMode,
    },
    GateFull {
        report: GateReport,
        epoch: u64,
        mode: GateMode,
    },
    BuiltInDone {
        op: BuiltInOp,
        result: Result<(), String>,
        summary: Option<WgSummary>,
    },
    TrackersRefreshed {
        manager: TrackerManager,
        refresh: TrackerRefresh,
    },
    BlocklistsRefreshed {
        manager: BlocklistManager,
        refresh: BlocklistRefresh,
    },
    BlocklistImported {
        result: Result<(BlocklistManager, String, usize), String>,
    },
    PersistenceFailed {
        label: String,
        message: String,
    },
    CompletionActionsDone {
        info_hash: String,
        name: String,
        report: crate::completion::CompletionReport,
    },
    AddDone {
        pending_id: u64,
        manager_gen: u64,
        result: Result<AddOutcome, String>,
    },
    InspectDone {
        pending_id: u64,
        manager_gen: u64,
        result: Result<InspectedTorrent, String>,
    },
    BaselineProbe {
        ip: Option<IpAddr>,
        epoch: u64,
    },
    OwnIpProbe {
        ip: Option<IpAddr>,
        epoch: u64,
    },
    UpdateCheckDone {
        token: u64,
        result: Result<updater::CheckOutcome, String>,
    },
    UpdateDownloadProgress {
        token: u64,
        downloaded: u64,
        total: Option<u64>,
    },
    UpdateDownloadDone {
        token: u64,
        result: Result<PathBuf, String>,
    },
    PickedTorrentFile(Option<PathBuf>),
    PickedBlocklistFile(Option<PathBuf>),
    PickedWireguardConf(Option<PathBuf>),
    PickedDownloadDir(Option<PathBuf>),
    RssFetched {
        bodies: Vec<String>,
    },
}

// ---------------------------------------------------------------------------
// Pending queue
// ---------------------------------------------------------------------------

enum PendingState {
    Waiting,
    Inspecting,
    NeedsReview {
        safety: PendingSafetyUi,
        inspected: InspectedTorrent,
    },
    ReadyToAdd(InspectedTorrent),
    Adding(InspectedTorrent),
}

struct PendingEntry {
    ui_id: u64,
    raw: String,
    source: AddSource,
    info: AddJobInfo,
    state: PendingState,
}

/// A just-finished add that created a torrent. It is kept for a few seconds
/// so a Remove click from a stale pending row can still cancel it.
struct RecentAdd {
    label: String,
    info_hash: String,
    at: Instant,
}

// ---------------------------------------------------------------------------
// Conversion helpers
// ---------------------------------------------------------------------------

fn map_category(c: TorrentCategory) -> CategoryUi {
    match c {
        TorrentCategory::Software => CategoryUi::Software,
        TorrentCategory::Media => CategoryUi::Media,
        TorrentCategory::Games => CategoryUi::Games,
        TorrentCategory::Uncategorized => CategoryUi::Uncategorized,
    }
}

fn map_state(s: TorrentState) -> TorrentStateUi {
    match s {
        TorrentState::Queued => TorrentStateUi::Queued,
        TorrentState::Metadata => TorrentStateUi::Metadata,
        TorrentState::Initializing => TorrentStateUi::Initializing,
        TorrentState::Downloading => TorrentStateUi::Downloading,
        TorrentState::Seeding => TorrentStateUi::Seeding,
        TorrentState::Completed => TorrentStateUi::Completed,
        TorrentState::Paused => TorrentStateUi::Paused,
        TorrentState::Error => TorrentStateUi::Error,
    }
}

fn map_tracker_status(state: TrackerStateView) -> TrackerStatusUi {
    match state {
        TrackerStateView::Idle => TrackerStatusUi::Idle,
        TrackerStateView::Announcing => TrackerStatusUi::Announcing,
        TrackerStateView::Working => TrackerStatusUi::Working,
        TrackerStateView::Error => TrackerStatusUi::Error,
    }
}

fn file_priority_to_ui(priority: FilePriority) -> FilePriorityUi {
    match priority {
        FilePriority::DoNotDownload => FilePriorityUi::DoNotDownload,
        FilePriority::VeryLow => FilePriorityUi::VeryLow,
        FilePriority::Low => FilePriorityUi::Low,
        FilePriority::Normal => FilePriorityUi::Normal,
        FilePriority::High => FilePriorityUi::High,
        FilePriority::VeryHigh => FilePriorityUi::VeryHigh,
        FilePriority::Highest => FilePriorityUi::Highest,
    }
}

fn file_priority_from_ui(priority: FilePriorityUi) -> FilePriority {
    match priority {
        FilePriorityUi::DoNotDownload => FilePriority::DoNotDownload,
        FilePriorityUi::VeryLow => FilePriority::VeryLow,
        FilePriorityUi::Low => FilePriority::Low,
        FilePriorityUi::Normal => FilePriority::Normal,
        FilePriorityUi::High => FilePriority::High,
        FilePriorityUi::VeryHigh => FilePriority::VeryHigh,
        FilePriorityUi::Highest => FilePriority::Highest,
    }
}

/// Per-file download priorities saved across restarts, keyed by lower-case info hash.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct FilePriorityStore {
    #[serde(default)]
    torrents: BTreeMap<String, Vec<FilePriority>>,
}

impl FilePriorityStore {
    fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| e.to_string())
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let json = self.to_json()?;
        crate::settings::write_atomic_bytes(path, &json)
    }

    fn get(&self, info_hash: &str) -> Option<&Vec<FilePriority>> {
        self.torrents.get(&info_hash_key(info_hash))
    }

    fn set(&mut self, info_hash: &str, levels: Vec<FilePriority>) {
        self.torrents.insert(info_hash_key(info_hash), levels);
    }

    fn remove(&mut self, info_hash: &str) -> bool {
        self.torrents.remove(&info_hash_key(info_hash)).is_some()
    }
}

fn info_hash_key(info_hash: &str) -> String {
    info_hash.trim().to_ascii_lowercase()
}

const MAX_LABEL_CHARS: usize = 48;

fn normalize_label(label: &str) -> String {
    let cleaned: String = label.chars().filter(|c| !c.is_control()).collect();
    cleaned
        .trim()
        .chars()
        .take(MAX_LABEL_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// User options that survive restarts, keyed by lower-case info hash.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SavedTorrentOptions {
    #[serde(default)]
    label: String,
    #[serde(default)]
    sequential: bool,
}

/// Custom labels and sequential download choices saved across restarts.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct TorrentOptionsStore {
    #[serde(default)]
    torrents: BTreeMap<String, SavedTorrentOptions>,
}

impl TorrentOptionsStore {
    fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| e.to_string())
    }

    fn get(&self, info_hash: &str) -> Option<&SavedTorrentOptions> {
        self.torrents.get(&info_hash_key(info_hash))
    }

    fn label(&self, info_hash: &str) -> &str {
        self.get(info_hash)
            .map(|entry| entry.label.as_str())
            .unwrap_or("")
    }

    fn set_label(&mut self, info_hash: &str, label: String) -> bool {
        let key = info_hash_key(info_hash);
        if label.is_empty() {
            let Some(entry) = self.torrents.get_mut(&key) else {
                return false;
            };
            if entry.label.is_empty() {
                return false;
            }
            entry.label.clear();
            if !entry.sequential {
                self.torrents.remove(&key);
            }
            return true;
        }
        let entry = self.torrents.entry(key).or_default();
        if entry.label == label {
            return false;
        }
        entry.label = label;
        true
    }

    fn set_sequential(&mut self, info_hash: &str, sequential: bool) -> bool {
        let key = info_hash_key(info_hash);
        if !sequential {
            let Some(entry) = self.torrents.get_mut(&key) else {
                return false;
            };
            if !entry.sequential {
                return false;
            }
            entry.sequential = false;
            if entry.label.is_empty() {
                self.torrents.remove(&key);
            }
            return true;
        }
        let entry = self.torrents.entry(key).or_default();
        if entry.sequential {
            return false;
        }
        entry.sequential = true;
        true
    }

    fn remove(&mut self, info_hash: &str) -> bool {
        self.torrents.remove(&info_hash_key(info_hash)).is_some()
    }
}

/// Saved upload total for one torrent, keyed by its lower-case info hash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SavedTorrentStats {
    #[serde(default)]
    uploaded_bytes: u64,
}

/// Per-torrent transfer totals saved across engine and app sessions.
///
/// The engine reports uploaded bytes only while a torrent is live, and it
/// starts that counter at zero again for every new live session: pause and
/// resume, an engine restart, a VPN gate cycle, app relaunch and an app update.
/// OxidBit records the growth of the engine counter here so the uploaded total
/// and share ratio of a torrent do not go back to zero.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct TorrentStatsStore {
    #[serde(default)]
    torrents: BTreeMap<String, SavedTorrentStats>,
}

impl TorrentStatsStore {
    fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| e.to_string())
    }

    fn get(&self, info_hash: &str) -> Option<&SavedTorrentStats> {
        self.torrents.get(&info_hash_key(info_hash))
    }

    /// Total uploaded bytes for one torrent across all sessions.
    fn uploaded_bytes(&self, info_hash: &str) -> u64 {
        self.get(info_hash)
            .map(|entry| entry.uploaded_bytes)
            .unwrap_or(0)
    }

    /// Add `delta` uploaded bytes to one torrent. Returns true when the total changed.
    fn add_uploaded(&mut self, info_hash: &str, delta: u64) -> bool {
        if delta == 0 {
            return false;
        }
        let entry = self.torrents.entry(info_hash_key(info_hash)).or_default();
        entry.uploaded_bytes = entry.uploaded_bytes.saturating_add(delta);
        true
    }

    fn remove(&mut self, info_hash: &str) -> bool {
        self.torrents.remove(&info_hash_key(info_hash)).is_some()
    }
}

/// Add the growth of each torrent's engine upload counter to the saved total.
/// The engine reports uploaded bytes only for a live torrent and starts at
/// zero for each new live session, so a raw count below the last one seen
/// marks a new session and counts from zero. Torrents that are no longer in
/// the snapshot are dropped from `seen`. Returns true when a saved total changed.
fn record_upload_growth(
    store: &mut TorrentStatsStore,
    seen: &mut HashMap<String, u64>,
    torrents: &[TorrentView],
) -> bool {
    let mut changed = false;
    let mut live: HashSet<String> = HashSet::with_capacity(torrents.len());
    for t in torrents {
        let key = info_hash_key(&t.info_hash);
        let raw = t.uploaded_bytes;
        let previous = seen.get(&key).copied().unwrap_or(0);
        let delta = if raw >= previous { raw - previous } else { raw };
        seen.insert(key.clone(), raw);
        live.insert(key.clone());
        changed |= store.add_uploaded(&key, delta);
    }
    seen.retain(|key, _| live.contains(key));
    changed
}

/// Show each torrent's saved uploaded total and the share ratio computed from
/// it instead of the engine's session-only counter.
fn apply_saved_upload_totals(torrents: &mut [TorrentUi], store: &TorrentStatsStore) {
    for t in torrents {
        let uploaded = store.uploaded_bytes(&t.info_hash);
        t.uploaded_bytes = uploaded;
        t.ratio = if t.downloaded_bytes > 0 {
            uploaded as f64 / t.downloaded_bytes as f64
        } else {
            0.0
        };
    }
}

/// Background writer for non-critical JSON state. It debounces bursts and
/// coalesces updates per path so rapid changes write only the newest value.
/// `flush` and shutdown wait for pending writes to reach disk.
enum PersistCommand {
    Write {
        path: PathBuf,
        label: String,
        bytes: Vec<u8>,
    },
    Flush(std::sync::mpsc::SyncSender<()>),
    Shutdown,
}

struct PersistenceWriter {
    tx: std::sync::mpsc::Sender<PersistCommand>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl PersistenceWriter {
    fn spawn(input_tx: mpsc::UnboundedSender<Input>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::Builder::new()
            .name("oxidbit-persist".to_string())
            .spawn(move || persistence_worker(rx, input_tx))
            .ok();
        Self { tx, join }
    }

    fn write(&self, path: PathBuf, label: &str, bytes: Vec<u8>) {
        if self
            .tx
            .send(PersistCommand::Write {
                path,
                label: label.to_string(),
                bytes,
            })
            .is_err()
        {
            crate::log::write(
                "error",
                "persistence",
                &format!("Could not queue {label} write: persistence worker stopped"),
            );
        }
    }

    /// Wait until all writes queued before this call have reached disk.
    fn flush(&self) {
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        if self.tx.send(PersistCommand::Flush(ack_tx)).is_ok()
            && ack_rx.recv_timeout(Duration::from_secs(10)).is_err()
        {
            crate::log::write("warn", "persistence", "Timed out waiting for pending state writes");
        }
    }

    fn shutdown(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = self.tx.send(PersistCommand::Shutdown);
            let _ = join.join();
        }
    }
}

impl Drop for PersistenceWriter {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn persistence_worker(
    rx: std::sync::mpsc::Receiver<PersistCommand>,
    input_tx: mpsc::UnboundedSender<Input>,
) {
    let mut pending: HashMap<PathBuf, (String, Vec<u8>)> = HashMap::new();
    loop {
        let command = if pending.is_empty() {
            match rx.recv() {
                Ok(command) => command,
                Err(_) => break,
            }
        } else {
            match rx.recv_timeout(PERSIST_DEBOUNCE) {
                Ok(command) => command,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    write_pending_state(&mut pending, &input_tx);
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    write_pending_state(&mut pending, &input_tx);
                    break;
                }
            }
        };
        match command {
            PersistCommand::Write { path, label, bytes } => {
                pending.insert(path, (label, bytes));
            }
            PersistCommand::Flush(ack) => {
                write_pending_state(&mut pending, &input_tx);
                let _ = ack.send(());
            }
            PersistCommand::Shutdown => {
                write_pending_state(&mut pending, &input_tx);
                break;
            }
        }
    }
}

fn write_pending_state(
    pending: &mut HashMap<PathBuf, (String, Vec<u8>)>,
    input_tx: &mpsc::UnboundedSender<Input>,
) {
    for (path, (label, bytes)) in pending.drain() {
        if let Err(err) = crate::settings::write_atomic_bytes(&path, &bytes) {
            crate::log::write(
                "error",
                "persistence",
                &format!("Could not save {label}: {err}"),
            );
            let _ = input_tx.send(Input::Internal(InternalEvent::PersistenceFailed {
                label,
                message: err,
            }));
        }
    }
}

/// Copy the fast summary fields over a cached full view while keeping the
/// heavy detail fields (files, peers, trackers, pieces) from the last full
/// snapshot.
fn merge_torrent_summary(old: &mut TorrentView, fresh: TorrentView) {
    old.name = fresh.name;
    old.state = fresh.state;
    old.total_bytes = fresh.total_bytes;
    old.downloaded_bytes = fresh.downloaded_bytes;
    old.uploaded_bytes = fresh.uploaded_bytes;
    old.progress = fresh.progress;
    old.download_bps = fresh.download_bps;
    old.upload_bps = fresh.upload_bps;
    old.seeds = fresh.seeds;
    old.peers = fresh.peers;
    old.eta_secs = fresh.eta_secs;
    old.ratio = fresh.ratio;
    old.save_path = fresh.save_path;
    old.error = fresh.error;
    old.added_unix = fresh.added_unix;
    old.sequential = fresh.sequential;
}

fn merge_summary_torrents(fresh: Vec<TorrentView>, old: Vec<TorrentView>) -> Vec<TorrentView> {
    let mut old_by_id: HashMap<usize, TorrentView> =
        old.into_iter().map(|t| (t.id, t)).collect();
    let mut merged = Vec::with_capacity(fresh.len());
    for view in fresh {
        if let Some(mut previous) = old_by_id.remove(&view.id) {
            if previous.info_hash == view.info_hash {
                merge_torrent_summary(&mut previous, view);
                merged.push(previous);
                continue;
            }
        }
        merged.push(view);
    }
    merged
}

/// Map an engine peer snapshot to a Peers-tab row. Engine counters are measured
/// from this client's side: `downloaded`/`download_bps` are what we fetch from
/// the peer, and `uploaded`/`upload_bps` are what we send to it. Remote rows
/// show the other user's side, so the peer's download is our upload and the
/// peer's upload is our download. The own row keeps our own counters.
fn peer_to_ui(p: PeerView) -> PeerUi {
    PeerUi {
        address: p.address,
        client: p.client,
        country: p.country.map(|c| PeerCountryUi {
            code: c.code,
            name: c.name,
        }),
        download_bps: p.upload_bps,
        upload_bps: p.download_bps,
        downloaded: p.uploaded,
        uploaded: p.downloaded,
        progress: p.progress,
        is_seed: p.is_seed,
    }
}

fn torrent_to_ui(v: TorrentView) -> TorrentUi {
    TorrentUi {
        id: v.id,
        info_hash: v.info_hash,
        name: v.name,
        category: map_category(v.category),
        state: map_state(v.state),
        total_bytes: v.total_bytes,
        downloaded_bytes: v.downloaded_bytes,
        uploaded_bytes: v.uploaded_bytes,
        progress: v.progress,
        download_bps: v.download_bps,
        upload_bps: v.upload_bps,
        seeds: v.seeds,
        peers: v.peers,
        eta_secs: v.eta_secs,
        ratio: v.ratio,
        save_path: v.save_path,
        piece_size: v.piece_size,
        total_pieces: v.total_pieces,
        pieces_have: v.pieces_have,
        trackers: v.trackers,
        tracker_details: v
            .tracker_details
            .into_iter()
            .map(|tr| TrackerUi {
                url: tr.url,
                status: map_tracker_status(tr.state),
                last_attempt_unix: tr.last_attempt_unix,
                last_success_unix: tr.last_success_unix,
                next_announce_unix: tr.next_announce_unix,
                interval_secs: tr.interval_secs,
                seeds: tr.seeds,
                peers: tr.peers,
                downloaded: tr.downloaded,
                peers_returned: tr.peers_returned,
                last_error: tr.last_error,
            })
            .collect(),
        files: v
            .files
            .into_iter()
            .map(|f: TorrentFileView| FileUi {
                index: f.index,
                name: f.name,
                length: f.length,
                included: f.included && f.priority.is_download(),
                priority: file_priority_to_ui(f.priority),
            })
            .collect(),
        // Injected by `build_model` while the engine is running.
        self_peer: None,
        peers_detail: v.peers_detail.into_iter().map(peer_to_ui).collect(),
        pieces: v.pieces,
        error: v.error,
        added_unix: v.added_unix,
        sequential: v.sequential,
        label: String::new(),
    }
}

/// A torrent from the library while the engine is held stopped by the VPN gate.
fn held_view(mut v: TorrentView) -> TorrentUi {
    if matches!(
        v.state,
        TorrentState::Queued
            | TorrentState::Metadata
            | TorrentState::Initializing
            | TorrentState::Downloading
            | TorrentState::Seeding
    ) {
        v.state = if v.progress >= 0.9999 {
            TorrentState::Completed
        } else {
            TorrentState::Paused
        };
    }
    v.download_bps = 0;
    v.upload_bps = 0;
    v.eta_secs = None;
    v.seeds = 0;
    v.peers = 0;
    v.peers_detail.clear();
    // A held torrent has no active announce loops; keep its tracker URLs but
    // drop old status/counts so the UI does not show stale "Working" data.
    v.tracker_details = v
        .trackers
        .iter()
        .map(|url| TrackerView {
            url: url.clone(),
            ..Default::default()
        })
        .collect();
    torrent_to_ui(v)
}

/// This client's own row for the Peers tab. It uses the verified external IP
/// (or loopback when no public IP is known), the live listen port, and local
/// DB-IP lookup for the country flag.
fn own_peer_external_ip(
    vpn_external_ip: Option<&str>,
    direct: bool,
    running: bool,
    direct_ip: Option<IpAddr>,
) -> Option<String> {
    match vpn_external_ip.map(str::trim).filter(|ip| !ip.is_empty()) {
        Some(ip) => Some(ip.to_owned()),
        None if direct && running => direct_ip.map(|ip| ip.to_string()),
        None => None,
    }
}

fn own_peer_ui(external_ip: Option<&str>, listen_port: u16, t: &TorrentUi) -> PeerUi {
    let ip = external_ip.map(str::trim).filter(|ip| !ip.is_empty());
    let address = match ip {
        Some(ip) if ip.parse::<std::net::Ipv6Addr>().is_ok() => {
            format!("[{ip}]:{listen_port}")
        }
        Some(ip) => format!("{ip}:{listen_port}"),
        None => format!("127.0.0.1:{listen_port}"),
    };
    let country = ip
        .and_then(oxidbit_torrent::lookup_country)
        .map(|c| PeerCountryUi {
            code: c.code,
            name: c.name,
        });
    PeerUi {
        address,
        client: Some(format!("OxidBit {}", env!("CARGO_PKG_VERSION"))),
        country,
        download_bps: t.download_bps,
        upload_bps: t.upload_bps,
        downloaded: t.downloaded_bytes,
        uploaded: t.uploaded_bytes,
        progress: Some(t.progress.clamp(0.0, 1.0)),
        is_seed: None,
    }
}

fn stopped_snapshot(settings: &PersistedSettings) -> EngineSnapshot {
    EngineSnapshot {
        session: SessionView {
            running: false,
            download_bps: 0,
            upload_bps: 0,
            total_downloaded: 0,
            total_uploaded: 0,
            dht_nodes: 0,
            listen_port: settings.listen_port,
            download_limit_kib: settings.download_limit_kib,
            upload_limit_kib: settings.upload_limit_kib,
            blocked_incoming: 0,
            blocked_outgoing: 0,
        },
        torrents: Vec::new(),
    }
}

fn check_to_ui(c: &GateCheck) -> VpnCheckUi {
    let ok = match c.status {
        CheckStatus::Pass => Some(true),
        CheckStatus::Fail => Some(false),
        CheckStatus::Warn | CheckStatus::Pending | CheckStatus::Skip => None,
    };
    VpnCheckUi {
        label: c.label.clone(),
        ok,
        detail: c.detail.clone(),
    }
}

fn notice_ttl(level: NoticeLevel) -> Duration {
    match level {
        NoticeLevel::Info => Duration::from_secs(5),
        NoticeLevel::Success => Duration::from_secs(6),
        NoticeLevel::Warning => Duration::from_secs(8),
        NoticeLevel::Error => Duration::from_secs(11),
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn timestamp() -> String {
    let secs = now_unix();
    format!("[{secs}]")
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !value.is_empty() && !list.iter().any(|v| v == &value) {
        list.push(value);
    }
}

fn trackers_ui(
    manager: &TrackerManager,
    refreshing: bool,
    next_refresh: Option<u64>,
    hours: u32,
) -> TrackersUi {
    let sources = manager
        .sources()
        .iter()
        .map(|s| {
            let status = if let Some(err) = &s.last_error {
                format!("Error: {}", truncate_chars(err, 90))
            } else if s.tracker_count > 0 {
                "OK".to_string()
            } else if s.enabled {
                "Not fetched".to_string()
            } else {
                "Disabled".to_string()
            };
            TrackerSourceUi {
                id: s.id.clone(),
                name: s.name.clone(),
                url: s.url.clone(),
                enabled: s.enabled,
                builtin: s.builtin,
                tracker_count: s.tracker_count,
                status,
                last_updated_unix: s.last_updated_unix,
            }
        })
        .collect();
    TrackersUi {
        sources,
        total_trackers: manager.trackers().len(),
        host_counts: manager
            .host_counts(8)
            .into_iter()
            .map(|(host, count)| HostCountUi { host, count })
            .collect(),
        last_refresh_unix: manager.last_refresh_unix(),
        refreshing,
        next_refresh_unix: next_refresh,
        auto_refresh_hours: hours,
    }
}

/// True when a gate report found a usable VPN adapter (Up with an IPv4 address).
fn report_adapter_usable(report: &GateReport) -> bool {
    report
        .adapter
        .as_ref()
        .is_some_and(|a| a.status.eq_ignore_ascii_case("up") && !a.ipv4.is_empty())
}

/// External IP shown in the VPN tab and status bar. Only verified data is shown:
/// * Direct mode: the public IP learned by the direct-mode probe;
/// * gate open in a VPN mode: the exit IP from the full gate report (VPN source);
/// * gate closed after a local check confirmed no usable VPN adapter: the
///   recorded direct-connection IP;
/// * otherwise unknown. This includes the time before the first local check,
///   so a saved direct IP is never shown while a VPN adapter may be up.
///
/// `local_adapter` is `None` until a local gate report exists.
fn external_ip_view(
    direct: bool,
    gate_open: bool,
    exit_ip: Option<&str>,
    local_adapter_usable: Option<bool>,
    baseline_direct_ip: Option<IpAddr>,
    own_direct_ip: Option<IpAddr>,
) -> (Option<String>, ExternalIpSourceUi) {
    if direct {
        return match own_direct_ip {
            Some(ip) => (Some(ip.to_string()), ExternalIpSourceUi::Direct),
            None => (None, ExternalIpSourceUi::Unknown),
        };
    }
    if gate_open {
        match exit_ip.map(str::trim).filter(|ip| !ip.is_empty()) {
            Some(ip) => (Some(ip.to_string()), ExternalIpSourceUi::Vpn),
            None => (None, ExternalIpSourceUi::Unknown),
        }
    } else if local_adapter_usable == Some(false) {
        match baseline_direct_ip {
            Some(ip) => (Some(ip.to_string()), ExternalIpSourceUi::Direct),
            None => (None, ExternalIpSourceUi::Unknown),
        }
    } else {
        (None, ExternalIpSourceUi::Unknown)
    }
}

/// Torrent engine config with the merged PeerBlock list attached when the
/// master switch is on and the list has at least one range.
fn engine_config(settings: &PersistedSettings, blocklists: &BlocklistManager) -> TorrentConfig {
    let mut cfg = settings.torrent_config();
    if settings.peerblock_enabled && !blocklists.is_empty() {
        let path = blocklists.merged_file().to_path_buf();
        if path.is_file() {
            cfg.blocklist_file = Some(path);
        }
    }
    cfg
}

fn blocklists_ui(
    manager: &BlocklistManager,
    enabled: bool,
    engine_active: bool,
    blocked_in: u64,
    blocked_out: u64,
    refreshing: bool,
    test_ip: Option<String>,
    test_blocked: Option<bool>,
    test_sources: &[String],
) -> PeerBlockUi {
    let sources = manager
        .sources()
        .iter()
        .map(|s| {
            let status = if let Some(err) = &s.last_error {
                format!("Error: {}", truncate_chars(err, 90))
            } else if s.range_count > 0 {
                "OK".to_string()
            } else if s.enabled {
                "Not fetched".to_string()
            } else {
                "Disabled".to_string()
            };
            let (kind, url, link) = match s.kind {
                SourceKind::Bundled => (
                    "Bundled list (generated)".to_string(),
                    "Bundled inside OxidBit · generated by scripts/generate-bogon-list.ps1"
                        .to_string(),
                    None,
                ),
                SourceKind::LocalFile => ("Local file".to_string(), s.url.clone(), None),
                SourceKind::Remote => (
                    if s.builtin { "Built-in" } else { "Custom URL" }.to_string(),
                    s.url.clone(),
                    Some(s.url.clone()),
                ),
            };
            BlockSourceUi {
                id: s.id.clone(),
                name: s.name.clone(),
                url,
                link,
                enabled: s.enabled,
                builtin: s.builtin,
                kind,
                range_count: s.range_count,
                entry_count: s.entry_count,
                status,
                last_updated_unix: s.last_updated_unix,
            }
        })
        .collect();
    PeerBlockUi {
        enabled,
        engine_active,
        merged_ranges: manager.merged_ranges(),
        total_entries: manager.total_entries(),
        merged_bytes: manager.merged_bytes(),
        sources,
        blocked_incoming: if engine_active { blocked_in } else { 0 },
        blocked_outgoing: if engine_active { blocked_out } else { 0 },
        last_refresh_unix: manager.last_refresh_unix(),
        next_refresh_unix: manager.next_refresh_unix(),
        auto_refresh_hours: AUTO_REFRESH_HOURS,
        refreshing,
        test_ip,
        test_blocked,
        test_sources: test_sources.to_vec(),
    }
}

// ---------------------------------------------------------------------------
// Backend
// ---------------------------------------------------------------------------

pub struct Backend {
    settings_path: PathBuf,
    trackers_path: PathBuf,
    file_priorities_path: PathBuf,
    file_priorities: FilePriorityStore,
    torrent_options_path: PathBuf,
    torrent_options: TorrentOptionsStore,
    torrent_stats_path: PathBuf,
    torrent_stats: TorrentStatsStore,
    torrent_stats_dirty: bool,
    last_torrent_stats_save: Option<Instant>,
    /// Last raw engine upload counter seen for each torrent in the current
    /// live spell, keyed by lower-case info hash.
    uploaded_seen: HashMap<String, u64>,
    settings: PersistedSettings,
    settings_rev: u64,

    pending: Vec<PendingEntry>,
    next_pending_id: u64,
    add_aborts: HashMap<u64, tokio::task::AbortHandle>,
    recent_adds: HashMap<u64, RecentAdd>,
    /// Info hashes of cancelled adds that must be removed from the next
    /// restored engine session (the engine was stopped when cancel arrived).
    cancel_hashes: Vec<String>,

    /// Completion actions: last known finished state per lower-case info hash,
    /// torrents with a move/extract job in flight, and first-snapshot guard.
    completion_prev: HashMap<String, bool>,
    completion_pending: HashSet<String>,
    completion_initialized: bool,

    torrent: TorrentManager,
    manager_gen: u64,
    library: Vec<TorrentView>,
    engine_snapshot: EngineSnapshot,
    last_detail_refresh: Instant,
    pending_full_snapshot: bool,
    last_engine_error: Option<String>,

    trackers: TrackerManager,
    trackers_refreshing: bool,
    trackers_next_refresh: Option<u64>,

    blocklists: BlocklistManager,
    blocklists_http: Client,
    blocklists_refreshing: bool,
    blocklist_importing: bool,
    blocklist_test_ip: Option<String>,
    blocklist_test_blocked: Option<bool>,
    blocklist_test_sources: Vec<String>,

    builtin: Arc<tokio::sync::Mutex<BuiltInController>>,
    builtin_status: BuiltInStatus,
    builtin_busy: bool,
    builtin_last_error: Option<String>,
    builtin_pending_disconnect: bool,
    wg_summary: Option<WgSummary>,

    http: Client,
    updater: updater::Updater,
    input_tx: mpsc::UnboundedSender<Input>,
    persistence: PersistenceWriter,
    model_tx: Option<watch::Sender<Arc<UiModel>>>,
    last_published_model: Option<Arc<UiModel>>,
    gate_shared: GateShared,

    // Gate state machine.
    local_open: bool,
    local_report: Option<GateReport>,
    full_report: Option<GateReport>,
    full_epoch: Option<u64>,
    full_mode: Option<GateMode>,
    full_in_flight: bool,
    gate_open: bool,
    engine_attempted_epoch: Option<u64>,
    engine_starting: bool,
    baseline_probe_in_flight: bool,
    baseline_next_probe: Instant,
    own_ip_probe_in_flight: bool,
    own_ip_next_probe: Instant,
    own_direct_ip: Option<IpAddr>,

    // UI-facing state.
    notices: Vec<(NoticeUi, Instant)>,
    notice_seq: u64,
    history: VecDeque<SpeedPoint>,
    last_history_push: Instant,
    last_publish: Instant,

    // Automation: watch folder, RSS feeds, queue/schedule/seed rules.
    automation: crate::automation::AutomationState,
    automation_started: Instant,
    last_watch_scan: Option<Instant>,
    last_rss_poll: Option<Instant>,
    rss_polling: bool,
    last_queue_enforce: Option<Instant>,

    magnet_registered: bool,
    torrent_registered: bool,
    nord_installed: bool,
    is_admin: bool,
    workers: u32,

    // Process metrics.
    sys: sysinfo::System,
    pid: Option<sysinfo::Pid>,
    proc_cpu: f32,
    proc_ram_mb: f32,
    io_mb_s: f32,
    last_sys_refresh: Instant,
}

impl Backend {
    pub fn bootstrap(
        settings_path: PathBuf,
        trackers_path: PathBuf,
        input_tx: mpsc::UnboundedSender<Input>,
        workers: u32,
        initial_inputs: Vec<String>,
    ) -> (Self, watch::Receiver<Arc<UiModel>>) {
        let settings = PersistedSettings::load(&settings_path);
        let settings_rev = settings.settings_rev.max(1);
        let trackers = fs::read_to_string(&trackers_path)
            .ok()
            .and_then(|text| TrackerManager::from_json(&text))
            .unwrap_or_else(TrackerManager::new);
        let file_priorities_path = trackers_path.with_file_name("file-priorities.json");
        let file_priorities = FilePriorityStore::load(&file_priorities_path);
        let torrent_options_path = trackers_path.with_file_name("torrent-options.json");
        let torrent_options = TorrentOptionsStore::load(&torrent_options_path);
        let torrent_stats_path = trackers_path.with_file_name("torrent-stats.json");
        let torrent_stats = TorrentStatsStore::load(&torrent_stats_path);

        let mut pending = Vec::new();
        for raw in &settings.pending_inputs {
            if let Ok((source, info)) = parse_add_input(raw) {
                pending.push(PendingEntry {
                    ui_id: 0,
                    raw: raw.clone(),
                    source,
                    info,
                    state: PendingState::Waiting,
                });
            }
        }
        let mut next_pending_id = 1u64;
        for entry in &mut pending {
            entry.ui_id = next_pending_id;
            next_pending_id += 1;
        }

        let wg_summary = settings.load_wireguard_summary();
        let http = Client::builder()
            .user_agent(format!("OxidBit/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(25))
            .build()
            .unwrap_or_else(|_| Client::new());
        // Blocklists live in <config>/blocklists. Loading them also writes the
        // merged P2P file that the engine reads when blocking is on.
        let blocklists =
            BlocklistManager::load(crate::settings::app_config_dir().join("blocklists"));
        let blocklists_http = Client::builder()
            .user_agent(format!("OxidBit/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(180))
            .build()
            .unwrap_or_else(|_| Client::new());
        let gate_shared = GateShared::new(settings.gate_config());
        let engine_snapshot = stopped_snapshot(&settings);
        let torrent = TorrentManager::new(engine_config(&settings, &blocklists));

        let now = now_unix();
        let trackers_next_refresh = if settings.tracker_refresh_hours == 0 {
            None
        } else {
            Some(match trackers.last_refresh_unix() {
                Some(ts) => ts + settings.tracker_refresh_hours as u64 * 3600,
                None => now,
            })
        };

        let magnet_registered =
            current_exe().is_some_and(|exe| platform::is_magnet_protocol_registered(Some(&exe)));
        let torrent_registered =
            current_exe().is_some_and(|exe| platform::is_torrent_file_registered(Some(&exe)));
        let nord_installed = platform::detect_nordvpn_app().is_some();
        let is_admin = platform::is_elevated();

        let mut sys = sysinfo::System::new();
        sys.refresh_processes();
        let pid = sysinfo::get_current_pid().ok();
        let (mut proc_cpu, mut proc_ram_mb) = (0.0f32, 0.0f32);
        if let Some(p) = pid.and_then(|pid| sys.process(pid)) {
            proc_cpu = p.cpu_usage();
            proc_ram_mb = p.memory() as f32 / 1_048_576.0;
        }

        let persistence = PersistenceWriter::spawn(input_tx.clone());
        let mut backend = Self {
            settings_path,
            trackers_path,
            file_priorities_path,
            file_priorities,
            torrent_options_path,
            torrent_options,
            torrent_stats_path,
            torrent_stats,
            torrent_stats_dirty: false,
            last_torrent_stats_save: None,
            uploaded_seen: HashMap::new(),
            settings,
            settings_rev,
            pending,
            next_pending_id,
            add_aborts: HashMap::new(),
            recent_adds: HashMap::new(),
            cancel_hashes: Vec::new(),
            completion_prev: HashMap::new(),
            completion_pending: HashSet::new(),
            completion_initialized: false,
            torrent,
            manager_gen: 1,
            library: Vec::new(),
            engine_snapshot,
            last_detail_refresh: Instant::now(),
            pending_full_snapshot: true,
            last_engine_error: None,
            trackers,
            trackers_refreshing: false,
            trackers_next_refresh,
            blocklists,
            blocklists_http,
            blocklists_refreshing: false,
            blocklist_importing: false,
            blocklist_test_ip: None,
            blocklist_test_blocked: None,
            blocklist_test_sources: Vec::new(),
            builtin: Arc::new(tokio::sync::Mutex::new(BuiltInController::new())),
            builtin_status: BuiltInStatus::default(),
            builtin_busy: false,
            builtin_last_error: None,
            builtin_pending_disconnect: false,
            wg_summary,
            http,
            updater: updater::Updater::new(),
            input_tx,
            persistence,
            model_tx: None,
            last_published_model: None,
            gate_shared,
            local_open: false,
            local_report: None,
            full_report: None,
            full_epoch: None,
            full_mode: None,
            full_in_flight: false,
            gate_open: false,
            engine_attempted_epoch: None,
            engine_starting: false,
            baseline_probe_in_flight: false,
            baseline_next_probe: Instant::now(),
            own_ip_probe_in_flight: false,
            own_ip_next_probe: Instant::now(),
            own_direct_ip: None,
            notices: Vec::new(),
            notice_seq: 0,
            history: VecDeque::new(),
            last_history_push: Instant::now(),
            last_publish: Instant::now() - Duration::from_secs(1),
            automation: crate::automation::AutomationState::new(),
            automation_started: Instant::now(),
            last_watch_scan: None,
            last_rss_poll: None,
            rss_polling: false,
            last_queue_enforce: None,
            magnet_registered,
            torrent_registered,
            nord_installed,
            is_admin,
            workers,
            sys,
            pid,
            proc_cpu,
            proc_ram_mb,
            io_mb_s: 0.0,
            last_sys_refresh: Instant::now(),
        };
        for raw in initial_inputs {
            backend.enqueue_raw(&raw);
        }
        let initial_model = Arc::new(backend.build_model());
        let (model_tx, model_rx) = watch::channel(initial_model.clone());
        backend.model_tx = Some(model_tx);
        backend.last_published_model = Some(initial_model);
        (backend, model_rx)
    }

    pub async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Input>) {
        // A previous crash can leave the OxidBit WireGuard adapter or its routes
        // behind. Clean only OxidBit-owned state before starting, and only when
        // elevated (Wintun setup needs it) and in Built-in mode.
        if self.settings.vpn_mode == VpnModeSetting::BuiltIn && oxidbit_vpn::is_elevated() {
            if let Err(err) = oxidbit_vpn::cleanup_stale_state().await {
                crate::log::write(
                    "warn",
                    "wireguard",
                    &format!("Could not clean stale WireGuard state: {err}"),
                );
            }
        }
        spawn_gate_loop(self.gate_shared.clone(), self.input_tx.clone());
        self.publish_model();
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                maybe = rx.recv() => {
                    let Some(input) = maybe else {
                        self.graceful_shutdown().await;
                        break;
                    };
                    if self.handle_input(input).await {
                        break;
                    }
                }
                _ = tick.tick() => {
                    self.on_tick().await;
                }
            }
            if self.last_publish.elapsed() >= Duration::from_millis(PUBLISH_INTERVAL_MS) {
                self.publish_model();
            }
        }
    }

    fn publish_model(&mut self) {
        let model = self.build_model();
        if self
            .last_published_model
            .as_deref()
            .is_some_and(|last| last == &model)
        {
            self.last_publish = Instant::now();
            return;
        }
        let model = Arc::new(model);
        if let Some(tx) = &self.model_tx {
            let _ = tx.send(model.clone());
        }
        self.last_published_model = Some(model);
        self.last_publish = Instant::now();
    }

    // -----------------------------------------------------------------------
    // Gate helpers
    // -----------------------------------------------------------------------

    fn current_mode(&self) -> GateMode {
        self.settings.vpn_mode.to_gate()
    }

    fn current_epoch(&self) -> u64 {
        self.gate_shared.epoch()
    }

    fn valid_full_report(&self) -> Option<&GateReport> {
        if self.full_epoch == Some(self.current_epoch())
            && self.full_mode == Some(self.current_mode())
        {
            self.full_report.as_ref()
        } else {
            None
        }
    }

    fn local_adapter_usable(&self) -> bool {
        self.local_report
            .as_ref()
            .is_some_and(report_adapter_usable)
    }

    fn trigger_full_check(&mut self) {
        self.full_in_flight = true;
        self.gate_shared.trigger();
    }

    fn closed_reason(&self) -> String {
        if !self.local_open {
            if let Some(report) = &self.local_report {
                if let Some(blocker) = report.blockers.first() {
                    return truncate_chars(blocker, 150);
                }
            }
        }
        if let Some(report) = self.valid_full_report() {
            if !report.open {
                if let Some(blocker) = report.blockers.first() {
                    return truncate_chars(blocker, 150);
                }
            }
        }
        "VPN verification failed.".to_string()
    }

    // -----------------------------------------------------------------------
    // Notices & persistence helpers
    // -----------------------------------------------------------------------

    fn notice(&mut self, level: NoticeLevel, message: impl Into<String>) {
        let message = truncate_chars(&message.into(), 260);
        let recent_duplicate = self
            .notices
            .iter()
            .rev()
            .take(3)
            .any(|(n, at)| n.message == message && at.elapsed() < Duration::from_secs(3));
        if recent_duplicate {
            return;
        }
        self.notice_seq = self.notice_seq.wrapping_add(1).max(1);
        self.notices.push((
            NoticeUi {
                id: self.notice_seq,
                level,
                message,
            },
            Instant::now(),
        ));
        if self.notices.len() > 8 {
            let remove = self.notices.len() - 8;
            self.notices.drain(0..remove);
        }
    }

    fn active_notices(&self) -> Vec<NoticeUi> {
        let now = Instant::now();
        let active: Vec<NoticeUi> = self
            .notices
            .iter()
            .filter(|(n, at)| now.duration_since(*at) < notice_ttl(n.level))
            .map(|(n, _)| n.clone())
            .collect();
        if active.len() > 5 {
            active[active.len() - 5..].to_vec()
        } else {
            active
        }
    }

    fn save_settings_now(&mut self) {
        if let Err(err) = self.settings.save(&self.settings_path) {
            crate::log::write("error", "persistence", &format!("Could not save settings: {err}"));
            self.notice(
                NoticeLevel::Error,
                format!("Could not save settings: {err}"),
            );
        }
    }

    fn persist_pending(&mut self) {
        self.settings.pending_inputs = self.pending.iter().map(|p| p.raw.clone()).collect();
        self.save_settings_now();
    }

    fn persist_trackers(&mut self) {
        let bytes = self.trackers.to_json().into_bytes();
        self.persistence
            .write(self.trackers_path.clone(), "tracker cache", bytes);
    }

    fn persist_file_priorities(&mut self) {
        match self.file_priorities.to_json() {
            Ok(bytes) => self.persistence.write(
                self.file_priorities_path.clone(),
                "file priorities",
                bytes,
            ),
            Err(err) => {
                crate::log::write(
                    "error",
                    "persistence",
                    &format!("Could not encode file priorities: {err}"),
                );
                self.notice(
                    NoticeLevel::Error,
                    format!("Could not save file priorities: {err}"),
                );
            }
        }
    }

    fn persist_torrent_options(&mut self) {
        match self.torrent_options.to_json() {
            Ok(bytes) => self.persistence.write(
                self.torrent_options_path.clone(),
                "torrent options",
                bytes,
            ),
            Err(err) => {
                crate::log::write(
                    "error",
                    "persistence",
                    &format!("Could not encode torrent options: {err}"),
                );
                self.notice(
                    NoticeLevel::Error,
                    format!("Could not save torrent labels: {err}"),
                );
            }
        }
    }

    fn persist_torrent_stats(&mut self) {
        self.torrent_stats_dirty = false;
        self.last_torrent_stats_save = Some(Instant::now());
        match self.torrent_stats.to_json() {
            Ok(bytes) => {
                self.persistence
                    .write(self.torrent_stats_path.clone(), "torrent stats", bytes)
            }
            Err(err) => {
                crate::log::write(
                    "error",
                    "persistence",
                    &format!("Could not encode torrent stats: {err}"),
                );
                self.notice(
                    NoticeLevel::Error,
                    format!("Could not save torrent stats: {err}"),
                );
            }
        }
    }

    /// Add the growth of the engine upload counters to the saved per-torrent
    /// totals. Disk saves are throttled while uploads are active.
    fn absorb_upload_growth(&mut self, torrents: &[TorrentView]) {
        let changed = record_upload_growth(
            &mut self.torrent_stats,
            &mut self.uploaded_seen,
            torrents,
        );
        self.finish_upload_absorb(changed);
    }

    /// Same as `absorb_upload_growth`, using the current engine snapshot.
    fn absorb_engine_uploads(&mut self) {
        let changed = record_upload_growth(
            &mut self.torrent_stats,
            &mut self.uploaded_seen,
            &self.engine_snapshot.torrents,
        );
        self.finish_upload_absorb(changed);
    }

    fn finish_upload_absorb(&mut self, changed: bool) {
        if !changed {
            return;
        }
        self.torrent_stats_dirty = true;
        if self
            .last_torrent_stats_save
            .is_none_or(|at| at.elapsed() >= TORRENT_STATS_SAVE_INTERVAL)
        {
            self.persist_torrent_stats();
        }
    }

    /// Save any upload growth right now, before an action resets or replaces
    /// the engine's live upload counters.
    async fn flush_upload_growth(&mut self) {
        if self.torrent.is_running() {
            if let Ok(snapshot) =
                timeout(Duration::from_secs(2), self.torrent.snapshot_summary()).await
            {
                self.absorb_upload_growth(&snapshot.torrents);
            }
        }
        if self.torrent_stats_dirty {
            self.persist_torrent_stats();
        }
    }

    /// Wait for queued background state writes to reach disk.
    fn flush_persistence(&self) {
        self.persistence.flush();
    }

    /// Save one torrent's current priority levels keyed by its info hash.
    fn remember_file_priorities(&mut self, info_hash: &str, files: &[TorrentFileView]) {
        if files.is_empty() {
            return;
        }
        let levels: Vec<FilePriority> = files.iter().map(|f| f.priority).collect();
        if self.file_priorities.get(info_hash) == Some(&levels) {
            return;
        }
        self.file_priorities.set(info_hash, levels);
        self.persist_file_priorities();
    }

    /// Apply saved priorities to restored torrents after the engine starts.
    async fn apply_saved_file_priorities(&mut self) {
        if !self.torrent.is_running() {
            return;
        }
        let targets: Vec<(usize, String, Vec<FilePriority>)> = self
            .library
            .iter()
            .filter_map(|t| {
                let levels = self.file_priorities.get(&t.info_hash)?;
                (levels.len() == t.files.len()).then(|| (t.id, t.info_hash.clone(), levels.clone()))
            })
            .collect();
        let mut changed = false;
        for (id, info_hash, levels) in targets {
            match self.torrent.set_file_priorities(id, &levels) {
                Ok(()) => changed = true,
                Err(err) => self.notice(
                    NoticeLevel::Warning,
                    format!(
                        "Could not restore file priorities for {}: {err}",
                        truncate_chars(&info_hash, 12)
                    ),
                ),
            }
        }
        if changed {
            self.refresh_engine_view_full().await;
        }
    }

    /// Restore saved sequential download choices after the engine starts.
    async fn apply_saved_torrent_options(&mut self) {
        if !self.torrent.is_running() {
            return;
        }
        let targets: Vec<(usize, String)> = self
            .library
            .iter()
            .filter(|t| {
                self.torrent_options
                    .get(&t.info_hash)
                    .is_some_and(|entry| entry.sequential)
            })
            .map(|t| (t.id, t.info_hash.clone()))
            .collect();
        let mut changed = false;
        for (id, info_hash) in targets {
            match self.torrent.set_sequential(id, true) {
                Ok(()) => changed = true,
                Err(err) => self.notice(
                    NoticeLevel::Warning,
                    format!(
                        "Could not restore sequential download for {}: {err}",
                        truncate_chars(&info_hash, 12)
                    ),
                ),
            }
        }
        if changed {
            self.refresh_engine_view_full().await;
        }
    }

    async fn set_sequential_many(&mut self, ids: &[usize], enabled: bool) {
        if ids.is_empty() {
            return;
        }
        let hashes: Vec<(usize, String)> = ids
            .iter()
            .filter_map(|id| {
                self.library
                    .iter()
                    .find(|t| t.id == *id)
                    .or_else(|| self.engine_snapshot.torrents.iter().find(|t| t.id == *id))
                    .map(|t| (*id, t.info_hash.clone()))
            })
            .collect();
        let mut changed = false;
        let mut first_error: Option<String> = None;
        for (id, hash) in hashes {
            changed |= self.torrent_options.set_sequential(&hash, enabled);
            if self.torrent.is_running() {
                if let Err(err) = self.torrent.set_sequential(id, enabled) {
                    first_error.get_or_insert_with(|| err.to_string());
                }
            }
        }
        if changed {
            self.persist_torrent_options();
        }
        if self.torrent.is_running() {
            self.refresh_engine_view_full().await;
        }
        if let Some(err) = first_error {
            self.notice(
                NoticeLevel::Error,
                format!("Could not change sequential download: {err}"),
            );
        }
        self.publish_model();
    }

    fn set_labels(&mut self, ids: &[usize], label: &str) {
        if ids.is_empty() {
            return;
        }
        let label = normalize_label(label);
        let hashes: Vec<String> = ids
            .iter()
            .filter_map(|id| {
                self.library
                    .iter()
                    .find(|t| t.id == *id)
                    .or_else(|| self.engine_snapshot.torrents.iter().find(|t| t.id == *id))
                    .map(|t| t.info_hash.clone())
            })
            .collect();
        let mut changed = false;
        for hash in hashes {
            changed |= self.torrent_options.set_label(&hash, label.clone());
        }
        if changed {
            self.persist_torrent_options();
            self.publish_model();
        }
    }

    async fn maybe_schedule_completions(&mut self) {
        if !self.torrent.is_running() {
            self.completion_initialized = false;
            self.completion_prev.clear();
            return;
        }
        if !(self.settings.move_completed_enabled || self.settings.extract_completed_enabled) {
            self.completion_prev.clear();
            return;
        }
        let mut live: HashSet<String> = HashSet::new();
        let mut jobs: Vec<(usize, String, String, String, Vec<String>)> = Vec::new();
        for t in &self.engine_snapshot.torrents {
            let key = info_hash_key(&t.info_hash);
            live.insert(key.clone());
            let complete = matches!(t.state, TorrentState::Completed | TorrentState::Seeding)
                || t.progress >= 0.9999;
            let previous = self.completion_prev.insert(key.clone(), complete);
            if !self.completion_initialized || previous.is_none() {
                // First snapshot records existing finished torrents so a restart
                // does not move or extract old downloads again.
                continue;
            }
            if complete && previous == Some(false) && !self.completion_pending.contains(&key) {
                jobs.push((
                    t.id,
                    key,
                    t.name.clone(),
                    t.save_path.clone(),
                    t.files.iter().map(|f| f.name.clone()).collect(),
                ));
            }
        }
        self.completion_initialized = true;
        self.completion_prev.retain(|key, _| live.contains(key));
        for (id, key, name, save_path, file_names) in jobs {
            self.completion_pending.insert(key.clone());
            let move_to = self
                .settings
                .move_completed_enabled
                .then(|| self.settings.move_completed_dir.clone());
            if move_to.is_some() {
                if let Err(err) = self.torrent.pause(id).await {
                    self.notice(
                        NoticeLevel::Warning,
                        format!("Could not pause {name} before moving it: {err}"),
                    );
                    self.completion_pending.remove(&key);
                    continue;
                }
            }
            let extract = self.settings.extract_completed_enabled;
            let tx = self.input_tx.clone();
            tokio::task::spawn_blocking(move || {
                let report = crate::completion::run_completion(
                    Path::new(&save_path),
                    &file_names,
                    &name,
                    move_to.as_deref(),
                    extract,
                );
                let _ = tx.send(Input::Internal(InternalEvent::CompletionActionsDone {
                    info_hash: key,
                    name,
                    report,
                }));
            });
        }
    }

    async fn handle_completion_actions_done(
        &mut self,
        info_hash: &str,
        name: &str,
        mut report: crate::completion::CompletionReport,
    ) {
        let key = info_hash_key(info_hash);
        self.completion_pending.remove(&key);
        let moved = report.moved_to.is_some();
        let mut removed = false;
        if moved {
            if self.torrent.is_running() {
                if let Some(id) = self.torrent.info_hash_to_id(info_hash) {
                    match self.torrent.remove(id, false).await {
                        Ok(()) => {
                            self.library.retain(|t| t.id != id);
                            removed = true;
                        }
                        Err(err) => report.errors.push(format!(
                            "Files were moved, but the torrent could not be removed: {err}"
                        )),
                    }
                } else {
                    removed = true;
                }
            } else {
                // The engine stopped while the blocking job ran. Drop the held
                // entry and queue its hash so the next restored session removes
                // the torrent instead of pointing at files that moved away.
                self.library
                    .retain(|t| !t.info_hash.eq_ignore_ascii_case(info_hash));
                if !self
                    .cancel_hashes
                    .iter()
                    .any(|h| h.eq_ignore_ascii_case(info_hash))
                {
                    self.cancel_hashes.push(info_hash.to_owned());
                }
                removed = true;
            }
            if removed {
                let options_changed = self.torrent_options.remove(info_hash);
                let priorities_changed = self.file_priorities.remove(info_hash);
                let stats_changed = self.torrent_stats.remove(info_hash);
                self.uploaded_seen.remove(&key);
                if priorities_changed {
                    self.persist_file_priorities();
                }
                if stats_changed {
                    self.persist_torrent_stats();
                }
                if options_changed {
                    self.persist_torrent_options();
                }
                if self.torrent.is_running() {
                    self.refresh_engine_view().await;
                }
            }
        } else if self.torrent.is_running() {
            // A failed move paused the torrent first. Resume it so a bad
            // destination never leaves the torrent stuck in a paused state.
            if let Some(id) = self.torrent.info_hash_to_id(info_hash) {
                if self.torrent.resume(id).await.is_ok() {
                    self.refresh_engine_view().await;
                }
            }
        }
        if !report.errors.is_empty() {
            let detail = report.errors.first().cloned().unwrap_or_default();
            self.notice(NoticeLevel::Warning, format!("{name}: {detail}"));
        } else {
            let summary = report.summary();
            if !summary.is_empty() {
                self.notice(
                    NoticeLevel::Success,
                    format!("{name}: {summary}"),
                );
            }
        }
        self.publish_model();
    }

    async fn set_file_priority(&mut self, id: usize, file_index: usize, priority: FilePriorityUi) {
        let priority = file_priority_from_ui(priority);
        if self.torrent.is_running() {
            match self.torrent.set_file_priority(id, file_index, priority) {
                Ok(()) => {
                    self.refresh_engine_view_full().await;
                    if let Some(t) = self.library.iter().find(|t| t.id == id) {
                        let (info_hash, files) = (t.info_hash.clone(), t.files.clone());
                        self.remember_file_priorities(&info_hash, &files);
                    }
                }
                Err(err) => {
                    self.notice(
                        NoticeLevel::Error,
                        format!("Could not change file priority: {err}"),
                    );
                    self.refresh_engine_view().await;
                }
            }
            return;
        }
        // Engine held by the VPN gate (or still starting): update the held
        // library view and persist now; the saved levels apply on engine start.
        let Some(t) = self.library.iter_mut().find(|t| t.id == id) else {
            self.notice(NoticeLevel::Warning, self.engine_starting_notice());
            return;
        };
        let Some(file) = t.files.iter_mut().find(|f| f.index == file_index) else {
            self.notice(
                NoticeLevel::Error,
                format!("Could not change file priority: file {file_index} was not found"),
            );
            return;
        };
        if file.priority == priority && file.included == priority.is_download() {
            return;
        }
        file.priority = priority;
        file.included = priority.is_download();
        let (info_hash, files) = (t.info_hash.clone(), t.files.clone());
        self.remember_file_priorities(&info_hash, &files);
        self.publish_model();
    }

    fn refresh_handlers_registered(&mut self) {
        let exe = current_exe();
        self.magnet_registered = exe
            .as_deref()
            .is_some_and(|exe| platform::is_magnet_protocol_registered(Some(exe)));
        self.torrent_registered = exe
            .as_deref()
            .is_some_and(|exe| platform::is_torrent_file_registered(Some(exe)));
    }

    // -----------------------------------------------------------------------
    // Engine lifecycle
    // -----------------------------------------------------------------------

    async fn refresh_engine_view(&mut self) {
        self.refresh_engine_view_inner(false).await;
    }

    async fn refresh_engine_view_full(&mut self) {
        self.refresh_engine_view_inner(true).await;
    }

    async fn refresh_engine_view_inner(&mut self, force_full: bool) {
        if !self.torrent.is_running() {
            self.engine_snapshot = stopped_snapshot(&self.settings);
            self.pending_full_snapshot = false;
            return;
        }
        let now = Instant::now();
        let full_due = force_full
            || self.pending_full_snapshot
            || !self.engine_snapshot.session.running
            || now.duration_since(self.last_detail_refresh) >= DETAIL_REFRESH_INTERVAL;
        if full_due {
            match timeout(Duration::from_secs(2), self.torrent.snapshot()).await {
                Ok(snapshot) => {
                    self.engine_snapshot = snapshot;
                    self.absorb_engine_uploads();
                    self.library = self.engine_snapshot.torrents.clone();
                    self.last_detail_refresh = now;
                    self.pending_full_snapshot = false;
                    return;
                }
                Err(_) => {
                    self.pending_full_snapshot = true;
                }
            }
        }
        if let Ok(summary) = timeout(Duration::from_secs(2), self.torrent.snapshot_summary()).await {
            let ids_match = {
                let mut old_ids: Vec<(usize, &str)> = self
                    .engine_snapshot
                    .torrents
                    .iter()
                    .map(|t| (t.id, t.info_hash.as_str()))
                    .collect();
                let mut new_ids: Vec<(usize, &str)> = summary
                    .torrents
                    .iter()
                    .map(|t| (t.id, t.info_hash.as_str()))
                    .collect();
                old_ids.sort_unstable();
                new_ids.sort_unstable();
                old_ids == new_ids
            };
            if !ids_match {
                self.pending_full_snapshot = true;
            }
            let old = std::mem::take(&mut self.engine_snapshot.torrents);
            self.engine_snapshot.session = summary.session;
            self.engine_snapshot.torrents = merge_summary_torrents(summary.torrents, old);
            self.absorb_engine_uploads();
        }
    }

    async fn start_engine(&mut self) {
        if !self.gate_open || self.torrent.is_running() || self.engine_starting {
            return;
        }
        // A newer local check may already have failed while its event waits in
        // the queue. Do not open any sockets in that case.
        if !self.gate_shared.local_ok() {
            return;
        }
        self.engine_starting = true;
        let result = self.torrent.start().await;
        self.engine_starting = false;
        self.engine_attempted_epoch = Some(self.current_epoch());
        match result {
            Ok(()) => {
                if !self.gate_shared.local_ok() {
                    // The local VPN path failed while the engine was starting.
                    // Stop it before the queued gate event is processed.
                    self.notice(
                        NoticeLevel::Warning,
                        if self.current_mode() == GateMode::Direct {
                            "Direct mode changed while the engine was starting — torrent engine stopped."
                        } else {
                            "VPN changed while the engine was starting — torrent engine stopped."
                        },
                    );
                    self.stop_engine_inner().await;
                    self.engine_attempted_epoch = Some(self.current_epoch());
                    return;
                }
                self.last_engine_error = None;
                self.notice(
                    NoticeLevel::Success,
                    if self.current_mode() == GateMode::Direct {
                        format!(
                            "Direct connection. Torrent engine started on port {} without a VPN.",
                            self.settings.listen_port
                        )
                    } else {
                        format!(
                            "VPN verified. Torrent engine started on port {}.",
                            self.settings.listen_port
                        )
                    },
                );
                crate::log::write(
                    "info",
                    "engine",
                    if self.current_mode() == GateMode::Direct {
                        "Torrent engine started in Direct mode"
                    } else {
                        "Torrent engine started behind the VPN gate"
                    },
                );
                // A new engine session starts every upload counter at zero.
                self.uploaded_seen.clear();
                self.refresh_engine_view_full().await;
                self.apply_cancel_hashes().await;
                self.apply_saved_file_priorities().await;
                self.apply_saved_torrent_options().await;
            }
            Err(err) => {
                let msg = err.to_string();
                crate::log::write("error", "engine", &format!("Torrent engine could not start: {msg}"));
                self.last_engine_error = Some(msg.clone());
                self.notice(
                    NoticeLevel::Error,
                    format!("Torrent engine could not start: {msg}"),
                );
            }
        }
        if self.gate_open && self.torrent.is_running() {
            self.pump_pending();
        }
    }

    /// Stop the engine, remember the library and cumulative totals, and replace
    /// the manager with a fresh stopped instance. The old manager is never
    /// restarted, so in-flight add workers cannot reuse it.
    /// Abort in-flight add workers and put their queue items back to Waiting.
    /// The aborted workers drop their manager clone, so nothing can keep using
    /// the old engine's sockets.
    fn reset_add_tasks(&mut self) {
        let aborts: Vec<tokio::task::AbortHandle> =
            self.add_aborts.drain().map(|(_, a)| a).collect();
        for abort in aborts {
            abort.abort();
        }
        for entry in &mut self.pending {
            let state = std::mem::replace(&mut entry.state, PendingState::Waiting);
            entry.state = match state {
                PendingState::Adding(inspected) => PendingState::ReadyToAdd(inspected),
                PendingState::Inspecting => PendingState::Waiting,
                other => other,
            };
        }
    }

    async fn stop_engine_inner(&mut self) {
        self.reset_add_tasks();
        if self.torrent.is_running() {
            if let Ok(snapshot) = timeout(Duration::from_secs(2), self.torrent.snapshot()).await {
                self.absorb_upload_growth(&snapshot.torrents);
                if self.torrent_stats_dirty {
                    self.persist_torrent_stats();
                }
                self.library = snapshot.torrents;
                self.settings.total_downloaded_base = self
                    .settings
                    .total_downloaded_base
                    .saturating_add(snapshot.session.total_downloaded);
                self.settings.total_uploaded_base = self
                    .settings
                    .total_uploaded_base
                    .saturating_add(snapshot.session.total_uploaded);
                if let Err(err) = self.settings.save(&self.settings_path) {
                    crate::log::write(
                        "error",
                        "persistence",
                        &format!("Could not save settings after engine stop: {err}"),
                    );
                }
            }
            if timeout(Duration::from_secs(8), self.torrent.stop())
                .await
                .is_err()
            {
                self.notice(
                    NoticeLevel::Warning,
                    "Torrent engine took too long to stop; its sockets are being dropped.",
                );
            }
        }
        self.manager_gen = self.manager_gen.wrapping_add(1).max(1);
        self.uploaded_seen.clear();
        self.torrent = TorrentManager::new(engine_config(&self.settings, &self.blocklists));
        self.engine_snapshot = stopped_snapshot(&self.settings);
        self.pending_full_snapshot = false;
        self.engine_starting = false;
        self.engine_attempted_epoch = None;
    }

    async fn apply_engine_config_change(&mut self) {
        if self.torrent.is_running() {
            self.stop_engine_inner().await;
        } else {
            self.reset_add_tasks();
            self.manager_gen = self.manager_gen.wrapping_add(1).max(1);
            self.uploaded_seen.clear();
            self.torrent = TorrentManager::new(engine_config(&self.settings, &self.blocklists));
            self.engine_snapshot = stopped_snapshot(&self.settings);
            self.pending_full_snapshot = false;
            self.engine_attempted_epoch = None;
        }
        if self.gate_open && !self.torrent.is_running() {
            self.engine_attempted_epoch = None;
            self.start_engine().await;
        }
    }

    async fn maybe_start_engine(&mut self) {
        if self.gate_open
            && self.gate_shared.local_ok()
            && !self.builtin_transitioning()
            && !self.torrent.is_running()
            && !self.engine_starting
            && self.engine_attempted_epoch != Some(self.current_epoch())
        {
            self.start_engine().await;
        }
    }

    /// True while a built-in WireGuard connect or disconnect is in progress in
    /// Built-in mode. The gate must stay closed and the engine stopped until
    /// the tunnel operation completes.
    fn builtin_transitioning(&self) -> bool {
        self.builtin_busy && self.current_mode() == GateMode::BuiltIn
    }

    async fn apply_gate_state(&mut self) {
        let new_open = !self.builtin_transitioning()
            && self.local_open
            && self.valid_full_report().is_some_and(|r| r.open);
        if new_open != self.gate_open {
            self.gate_open = new_open;
            crate::log::write(
                "info",
                "gate",
                if new_open {
                    if self.current_mode() == GateMode::Direct {
                        "Direct gate opened"
                    } else {
                        "VPN gate opened after verification"
                    }
                } else if self.current_mode() == GateMode::Direct {
                    "Direct gate closed while resetting"
                } else {
                    "VPN gate closed; torrent engine stopped"
                },
            );
            if new_open {
                self.notice(
                    NoticeLevel::Info,
                    if self.current_mode() == GateMode::Direct {
                        "Direct connection mode. Starting the torrent engine without a VPN."
                    } else {
                        "VPN gate open. Starting the torrent engine on the verified VPN path."
                    },
                );
                self.start_engine().await;
            } else {
                let direct = self.current_mode() == GateMode::Direct;
                let reason = if direct {
                    "Direct connection checks are pending.".to_string()
                } else {
                    self.closed_reason()
                };
                self.notice(
                    NoticeLevel::Warning,
                    if direct {
                        format!("Direct mode is resetting — torrent engine stopped. {reason}")
                    } else {
                        format!("VPN gate closed — torrent engine stopped. {reason}")
                    },
                );
                self.stop_engine_inner().await;
            }
        } else if self.gate_open
            && self.gate_shared.local_ok()
            && !self.torrent.is_running()
            && !self.engine_starting
            && self.engine_attempted_epoch != Some(self.current_epoch())
        {
            self.start_engine().await;
        }
    }

    // -----------------------------------------------------------------------
    // Tick
    // -----------------------------------------------------------------------

    async fn on_tick(&mut self) {
        self.refresh_engine_view().await;
        self.maybe_schedule_completions().await;

        if self.last_history_push.elapsed() >= Duration::from_millis(500) {
            let (down_bps, up_bps) = self.session_rates();
            self.history.push_back(SpeedPoint { down_bps, up_bps });
            while self.history.len() > MAX_HISTORY_POINTS {
                self.history.pop_front();
            }
            self.last_history_push = Instant::now();
        }

        self.refresh_metrics();

        let now = Instant::now();
        self.notices
            .retain(|(n, at)| now.duration_since(*at) < notice_ttl(n.level));

        if let Ok(ctrl) = self.builtin.try_lock() {
            self.builtin_status = ctrl.status();
        }

        self.maybe_auto_trackers();
        self.maybe_auto_blocklists();
        self.maybe_start_baseline_probe(false);
        self.maybe_start_own_ip_probe();
        self.maybe_start_update_check();
        self.maybe_start_engine().await;
        self.automation_tick().await;

        if self.gate_open
            && self.gate_shared.local_ok()
            && self.torrent.is_running()
            && !self.engine_starting
        {
            self.pump_pending();
        }
    }

    /// Watch folder, RSS polling and schedule/queue/seed enforcement. Runs on
    /// the backend tick; network RSS polls are bounded and infrequent so normal
    /// input handling is not held up for long.
    async fn automation_tick(&mut self) {
        let cfg = crate::automation::AutomationConfig::from_settings(&self.settings);
        let now = Instant::now();

        if self
            .last_watch_scan
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(5))
        {
            self.last_watch_scan = Some(now);
            if cfg.watch_folder_enabled {
                let paths = self.automation.scan_watch_folder(&cfg);
                for path in paths.into_iter().take(20) {
                    self.enqueue_raw(&path);
                }
            }
        }

        let rss_due = match self.last_rss_poll {
            Some(last) => now.duration_since(last) >= Duration::from_secs(15 * 60),
            None => now.duration_since(self.automation_started) >= Duration::from_secs(10),
        };
        if rss_due && !cfg.rss_feeds.is_empty() && !self.rss_polling {
            self.last_rss_poll = Some(now);
            self.rss_polling = true;
            let urls = cfg.rss_feeds.clone();
            let tx = self.input_tx.clone();
            tokio::spawn(async move {
                let bodies = crate::automation::fetch_rss(&urls).await;
                let _ = tx.send(Input::Internal(InternalEvent::RssFetched { bodies }));
            });
        }

        if self
            .last_queue_enforce
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            self.last_queue_enforce = Some(now);
            if self.gate_open
                && self.gate_shared.local_ok()
                && self.torrent.is_running()
                && !self.engine_starting
            {
                let mut torrents: Vec<TorrentUi> = self
                    .engine_snapshot
                    .torrents
                    .iter()
                    .cloned()
                    .map(torrent_to_ui)
                    .collect();
                apply_saved_upload_totals(&mut torrents, &self.torrent_stats);
                let hour = ((now_unix() / 3600) % 24) as u8;
                let actions = self.automation.enforce(&cfg, &torrents, hour);
                if !actions.pause.is_empty() {
                    self.pause_torrents(&actions.pause).await;
                }
                if !actions.resume.is_empty() {
                    self.resume_torrents(&actions.resume).await;
                }
            }
        }
    }

    fn session_rates(&self) -> (u64, u64) {
        if !self.torrent.is_running() {
            return (0, 0);
        }
        let snap = &self.engine_snapshot;
        let mut down = snap.session.download_bps;
        let mut up = snap.session.upload_bps;
        if down == 0 {
            down = snap.torrents.iter().map(|t| t.download_bps).sum();
        }
        if up == 0 {
            up = snap.torrents.iter().map(|t| t.upload_bps).sum();
        }
        (down, up)
    }

    fn refresh_metrics(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_sys_refresh).as_secs_f32();
        if elapsed < 1.0 {
            return;
        }
        self.last_sys_refresh = now;
        self.sys.refresh_processes();
        if let Some(process) = self.pid.and_then(|pid| self.sys.process(pid)) {
            self.proc_cpu = process.cpu_usage();
            self.proc_ram_mb = process.memory() as f32 / 1_048_576.0;
            let io = process.disk_usage();
            let bytes = io.read_bytes.saturating_add(io.written_bytes) as f32;
            self.io_mb_s = bytes / elapsed.max(0.25) / 1_048_576.0;
        }
    }

    // -----------------------------------------------------------------------
    // Input handling
    // -----------------------------------------------------------------------

    async fn handle_input(&mut self, input: Input) -> bool {
        match input {
            Input::Ui(action) => {
                self.handle_ui(action).await;
                false
            }
            Input::ForwardedMagnet(link) => {
                self.enqueue_raw(&link);
                false
            }
            Input::Internal(event) => {
                self.handle_internal(event).await;
                false
            }
            Input::Shutdown(done) => {
                self.graceful_shutdown().await;
                done.store(true, Ordering::SeqCst);
                true
            }
        }
    }

    fn engine_starting_notice(&self) -> &'static str {
        if self.settings.vpn_mode == VpnModeSetting::Direct {
            "Direct connection mode is starting. Try again in a moment."
        } else {
            "The torrent engine is not running. Reconnect the VPN or wait for it to start."
        }
    }

    fn resume_blocked_notice(&self) -> &'static str {
        if self.settings.vpn_mode == VpnModeSetting::Direct {
            "Direct connection mode is starting. Try again in a moment."
        } else {
            "VPN gate is closed. Resuming is blocked until NordVPN is verified."
        }
    }

    async fn pause_torrents(&mut self, ids: &[usize]) {
        if !self.torrent.is_running() {
            self.notice(NoticeLevel::Warning, self.engine_starting_notice());
            self.refresh_engine_view().await;
            return;
        }
        // The engine drops a torrent's live upload counter when it pauses, so
        // save the latest count first.
        self.flush_upload_growth().await;
        let mut first_error = None;
        for &id in ids {
            if let Err(err) = self.torrent.pause(id).await {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
        if let Some(err) = first_error {
            let msg = if ids.len() == 1 {
                format!("Could not pause torrent: {err}")
            } else {
                format!("Could not pause some torrents: {err}")
            };
            self.notice(NoticeLevel::Error, msg);
        }
        self.refresh_engine_view().await;
    }

    async fn resume_torrents(&mut self, ids: &[usize]) {
        if !self.gate_open {
            self.notice(NoticeLevel::Warning, self.resume_blocked_notice());
            self.refresh_engine_view().await;
            return;
        }
        if !self.torrent.is_running() {
            self.notice(
                NoticeLevel::Warning,
                "The torrent engine is still starting. Try again in a moment.",
            );
            self.refresh_engine_view().await;
            return;
        }
        let mut first_error = None;
        for &id in ids {
            if let Err(err) = self.torrent.resume(id).await {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
        if let Some(err) = first_error {
            let msg = if ids.len() == 1 {
                format!("Could not resume torrent: {err}")
            } else {
                format!("Could not resume some torrents: {err}")
            };
            self.notice(NoticeLevel::Error, msg);
        }
        self.refresh_engine_view().await;
    }

    async fn reannounce_trackers(&mut self, ids: &[usize], tracker: Option<&str>) {
        if !self.torrent.is_running() {
            self.notice(NoticeLevel::Warning, self.engine_starting_notice());
            self.refresh_engine_view().await;
            return;
        }
        let mut total = 0usize;
        let mut first_error = None;
        for &id in ids {
            match self.torrent.reannounce_trackers(id, tracker) {
                Ok(count) => total += count,
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
        self.refresh_engine_view().await;
        if let Some(err) = first_error {
            let msg = if ids.len() == 1 {
                format!("Could not reannounce trackers: {err}")
            } else {
                format!("Could not reannounce some trackers: {err}")
            };
            self.notice(NoticeLevel::Error, msg);
        } else if total == 0 {
            self.notice(
                NoticeLevel::Warning,
                if tracker.is_some() {
                    "That tracker is not active. Resume the torrent and try again."
                } else {
                    "No active tracker announces. Resume the torrent and try again."
                },
            );
        } else {
            let msg = if total == 1 {
                "Reannounce requested for 1 tracker.".to_string()
            } else {
                format!("Reannounce requested for {total} trackers.")
            };
            self.notice(NoticeLevel::Info, msg);
        }
    }

    async fn remove_torrents(&mut self, ids: &[usize], delete_files: bool) {
        if !self.torrent.is_running() {
            self.notice(
                NoticeLevel::Warning,
                "The torrent engine is not running. Wait for it to start before changing the library.",
            );
            return;
        }
        let hashes: HashMap<usize, String> = ids
            .iter()
            .filter_map(|id| {
                self.library
                    .iter()
                    .find(|t| t.id == *id)
                    .map(|t| (*id, t.info_hash.clone()))
            })
            .collect();
        let mut removed = 0usize;
        let mut first_error = None;
        let mut priorities_changed = false;
        let mut stats_changed = false;
        let mut options_changed = false;
        for &id in ids {
            match self.torrent.remove(id, delete_files).await {
                Ok(()) => {
                    self.library.retain(|t| t.id != id);
                    if let Some(hash) = hashes.get(&id) {
                        priorities_changed |= self.file_priorities.remove(hash);
                        stats_changed |= self.torrent_stats.remove(hash);
                        options_changed |= self.torrent_options.remove(hash);
                        self.uploaded_seen.remove(&info_hash_key(hash));
                    }
                    removed += 1;
                }
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
        if priorities_changed {
            self.persist_file_priorities();
        }
        if stats_changed {
            self.persist_torrent_stats();
        }
        if options_changed {
            self.persist_torrent_options();
        }
        if let Some(err) = first_error {
            let failed = ids.len().saturating_sub(removed);
            let msg = if removed > 0 {
                format!("Removed {removed} torrent(s), but could not remove {failed}: {err}")
            } else if ids.len() == 1 {
                format!("Could not remove torrent: {err}")
            } else {
                format!("Could not remove torrents: {err}")
            };
            self.notice(NoticeLevel::Error, msg);
        }
        if removed > 0 {
            let msg = if removed == 1 {
                if delete_files {
                    "Torrent removed and its files deleted.".to_owned()
                } else {
                    "Torrent removed. Downloaded files were kept.".to_owned()
                }
            } else if delete_files {
                format!("{removed} torrents removed and their files deleted.")
            } else {
                format!("{removed} torrents removed. Downloaded files were kept.")
            };
            self.notice(NoticeLevel::Info, msg);
        }
        self.refresh_engine_view().await;
    }

    // -----------------------------------------------------------------------
    // GitHub Releases updater
    // -----------------------------------------------------------------------

    fn maybe_start_update_check(&mut self) {
        if let Some(token) = self.updater.begin_auto_check() {
            self.spawn_update_check(token);
        }
    }

    fn spawn_update_check(&self, token: u64) {
        let client = self.updater.client();
        let tx = self.input_tx.clone();
        let current = updater::current_version().to_owned();
        tokio::spawn(async move {
            let result = updater::fetch_latest_release(&client, &current).await;
            let _ = tx.send(Input::Internal(InternalEvent::UpdateCheckDone { token, result }));
        });
    }

    fn start_update_check(&mut self, manual: bool) {
        if !updater::UPDATES_SUPPORTED {
            if manual {
                self.notice(
                    NoticeLevel::Error,
                    format!(
                        "Update check failed: {}",
                        updater::UPDATES_UNSUPPORTED_MESSAGE
                    ),
                );
            }
            return;
        }
        match self.updater.begin_check(manual) {
            Some(token) => {
                self.spawn_update_check(token);
                self.publish_model();
            }
            None if manual => {
                let status = self.updater.ui().status;
                let message = if status == oxidbit_gui::UpdateStatusUi::ReadyToInstall {
                    "An update is already downloaded and ready to install."
                } else if status == oxidbit_gui::UpdateStatusUi::Downloading {
                    "The update is already downloading."
                } else {
                    "An update check is already in progress."
                };
                self.notice(NoticeLevel::Info, message);
            }
            None => {}
        }
    }

    fn start_update_download(&mut self) {
        if !updater::UPDATES_SUPPORTED {
            self.notice(
                NoticeLevel::Error,
                format!(
                    "Update download failed: {}",
                    updater::UPDATES_UNSUPPORTED_MESSAGE
                ),
            );
            return;
        }
        let Some(job) = self.updater.begin_download() else {
            let status = self.updater.ui().status;
            let message = if status == oxidbit_gui::UpdateStatusUi::Downloading {
                "The update is already downloading."
            } else if status == oxidbit_gui::UpdateStatusUi::ReadyToInstall {
                "The update is already downloaded and ready to install."
            } else {
                "No update is available to download."
            };
            self.notice(NoticeLevel::Info, message);
            return;
        };
        let client = self.updater.client();
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let token = job.token;
            let progress_tx = tx.clone();
            let result = updater::download_installer(&client, &job, move |downloaded, total| {
                let _ = progress_tx.send(Input::Internal(
                    InternalEvent::UpdateDownloadProgress {
                        token,
                        downloaded,
                        total,
                    },
                ));
            })
            .await;
            let _ = tx.send(Input::Internal(InternalEvent::UpdateDownloadDone {
                token,
                result,
            }));
        });
        self.publish_model();
    }

    fn install_update(&mut self) {
        if !updater::UPDATES_SUPPORTED {
            self.notice(
                NoticeLevel::Error,
                format!(
                    "Could not install the update: {}",
                    updater::UPDATES_UNSUPPORTED_MESSAGE
                ),
            );
            return;
        }
        let installer = match self.updater.prepare_install() {
            Ok(path) => path,
            Err(err) => {
                self.notice(
                    NoticeLevel::Error,
                    format!("Could not install the update: {err}"),
                );
                self.publish_model();
                return;
            }
        };
        match updater::spawn_relaunch_helper(&installer) {
            Ok(()) => {
                self.updater.mark_installing();
                self.notice(
                    NoticeLevel::Info,
                    "OxidBit will close, install the update, and reopen automatically.",
                );
                self.publish_model();
            }
            Err(err) => {
                let message = format!("Could not start the update installer: {err}");
                self.updater.fail_install(message.clone());
                self.notice(NoticeLevel::Error, message);
                self.publish_model();
            }
        }
    }

    async fn handle_ui(&mut self, action: UiAction) {
        match action {
            UiAction::AddInput { input } => {
                self.enqueue_lines(&input);
            }
            UiAction::ApprovePending { id } => {
                self.approve_pending(id);
            }
            UiAction::RemovePending { id } => {
                self.remove_pending(id).await;
            }
            UiAction::AddDroppedFiles(paths) => {
                for raw in paths {
                    let path = PathBuf::from(raw.trim().trim_matches('"'));
                    if !path.is_file() {
                        continue;
                    }
                    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if extension.eq_ignore_ascii_case("torrent") {
                        let text = path.to_string_lossy().into_owned();
                        self.enqueue_raw(&text);
                    } else if extension.eq_ignore_ascii_case("conf") {
                        self.import_wireguard_file(&path);
                    } else {
                        self.notice(
                            NoticeLevel::Warning,
                            format!(
                                "Ignored '{}': drop a .torrent file or a WireGuard .conf.",
                                path.display()
                            ),
                        );
                    }
                }
            }
            UiAction::PickTorrentFile => {
                self.spawn_pick_torrent_file();
            }
            UiAction::Pause(id) => {
                self.pause_torrents(&[id]).await;
            }
            UiAction::Resume(id) => {
                self.resume_torrents(&[id]).await;
            }
            UiAction::PauseMany(ids) => {
                self.pause_torrents(&ids).await;
            }
            UiAction::ResumeMany(ids) => {
                self.resume_torrents(&ids).await;
            }
            UiAction::ReannounceTrackers { ids, tracker } => {
                self.reannounce_trackers(&ids, tracker.as_deref()).await;
            }
            UiAction::SetFilePriority {
                id,
                file_index,
                priority,
            } => {
                self.set_file_priority(id, file_index, priority).await;
            }
            UiAction::SetLabel { ids, label } => {
                self.set_labels(&ids, &label);
            }
            UiAction::SetSequential { ids, enabled } => {
                self.set_sequential_many(&ids, enabled).await;
            }
            UiAction::OpenLogsFolder => {
                let dir = crate::log::logs_dir();
                let result = fs::create_dir_all(&dir)
                    .map_err(|e| format!("Could not open logs folder: {e}"))
                    .and_then(|_| {
                        platform::open_in_explorer(&dir)
                            .map_err(|e| format!("Could not open logs folder: {e}"))
                    });
                if let Err(err) = result {
                    self.notice(NoticeLevel::Error, err);
                }
            }
            UiAction::ClearLogs => match crate::log::clear() {
                Ok(removed) => self.notice(
                    NoticeLevel::Success,
                    if removed == 1 {
                        "Cleared 1 log file.".to_string()
                    } else {
                        format!("Cleared {removed} log files.")
                    },
                ),
                Err(err) => self.notice(
                    NoticeLevel::Error,
                    format!("Could not clear logs: {err}"),
                ),
            },
            UiAction::ClearHistory => {
                self.history.clear();
                self.last_history_push = Instant::now();
                self.notice(NoticeLevel::Info, "Speed history cleared.");
                self.publish_model();
            }
            UiAction::PauseAll => {
                if !self.torrent.is_running() {
                    self.notice(
                        NoticeLevel::Warning,
                        if self.settings.vpn_mode == VpnModeSetting::Direct {
                            "Direct connection mode is starting. Try again in a moment."
                        } else {
                            "The torrent engine is not running. Reconnect the VPN or wait for it to start."
                        },
                    );
                } else {
                    self.flush_upload_growth().await;
                    if let Err(err) = self.torrent.pause_all().await {
                        self.notice(
                            NoticeLevel::Error,
                            format!("Could not pause torrents: {err}"),
                        );
                    }
                }
                self.refresh_engine_view().await;
            }
            UiAction::ResumeAll => {
                if !self.gate_open {
                    self.notice(
                        NoticeLevel::Warning,
                        if self.settings.vpn_mode == VpnModeSetting::Direct {
                            "Direct connection mode is starting. Try again in a moment."
                        } else {
                            "VPN gate is closed. Resuming is blocked until NordVPN is verified."
                        },
                    );
                } else if !self.torrent.is_running() {
                    self.notice(
                        NoticeLevel::Warning,
                        "The torrent engine is still starting. Try again in a moment.",
                    );
                } else if let Err(err) = self.torrent.resume_all().await {
                    self.notice(
                        NoticeLevel::Error,
                        format!("Could not resume torrents: {err}"),
                    );
                }
                self.refresh_engine_view().await;
            }
            UiAction::Remove { id, delete_files } => {
                self.remove_torrents(&[id], delete_files).await;
            }
            UiAction::RemoveMany { ids, delete_files } => {
                self.remove_torrents(&ids, delete_files).await;
            }
            UiAction::SelectTorrent(_id) => {
                // Details are included in every snapshot; nothing to load.
            }
            UiAction::RefreshVpn => {
                // Allow a failed engine start to be retried without changing the epoch.
                self.engine_attempted_epoch = None;
                self.maybe_start_baseline_probe(true);
                self.trigger_full_check();
            }
            UiAction::SetVpnMode(mode) => {
                self.set_vpn_mode(mode).await;
            }
            UiAction::PickWireGuardConfig => {
                self.spawn_pick_wireguard_conf();
            }
            UiAction::ConnectBuiltIn => {
                self.connect_builtin().await;
            }
            UiAction::DisconnectBuiltIn => {
                self.disconnect_builtin().await;
            }
            UiAction::OpenNordVpnApp => match platform::launch_nordvpn_app() {
                Ok(()) => self.notice(
                    NoticeLevel::Info,
                    "Opened NordVPN. Connect to a server; OxidBit rechecks the gate automatically.",
                ),
                Err(err) => {
                    self.notice(NoticeLevel::Error, format!("Could not open NordVPN: {err}"))
                }
            },
            UiAction::RefreshTrackers => {
                if !self.trackers_refreshing {
                    self.start_tracker_refresh();
                }
            }
            UiAction::ToggleTrackerSource { id, enabled } => {
                if self.trackers_refreshing {
                    self.notice(
                        NoticeLevel::Warning,
                        "Wait for the tracker refresh to finish before changing sources.",
                    );
                } else if self.trackers.set_enabled(&id, enabled) {
                    self.persist_trackers();
                    let needs_fetch = enabled
                        && self
                            .trackers
                            .sources()
                            .iter()
                            .find(|s| s.id == id)
                            .is_some_and(|s| s.tracker_count == 0);
                    if needs_fetch {
                        self.start_tracker_refresh();
                    }
                } else {
                    self.notice(NoticeLevel::Error, "Unknown tracker source.");
                }
            }
            UiAction::AddTrackerSource { url, name } => {
                if self.trackers_refreshing {
                    self.notice(
                        NoticeLevel::Warning,
                        "Wait for the tracker refresh to finish before adding a list.",
                    );
                } else {
                    match self.trackers.add_source(name.as_deref(), &url) {
                        Ok(source) => {
                            let name = source.name.clone();
                            self.persist_trackers();
                            self.notice(
                                NoticeLevel::Success,
                                format!("Added tracker list: {name}"),
                            );
                            self.start_tracker_refresh();
                        }
                        Err(err) => self.notice(
                            NoticeLevel::Error,
                            format!("Could not add tracker list: {err}"),
                        ),
                    }
                }
            }
            UiAction::RemoveTrackerSource { id } => {
                if self.trackers_refreshing {
                    self.notice(
                        NoticeLevel::Warning,
                        "Wait for the tracker refresh to finish before removing a list.",
                    );
                } else if self.trackers.remove_source(&id) {
                    self.persist_trackers();
                    self.notice(NoticeLevel::Info, "Tracker list removed.");
                } else {
                    self.notice(
                        NoticeLevel::Error,
                        "Built-in tracker lists cannot be removed. Disable them instead.",
                    );
                }
            }
            UiAction::SetPeerBlockEnabled(enabled) => {
                let old_fp = self.active_blocklist_fp();
                self.settings.peerblock_enabled = enabled;
                self.settings_rev = self.settings_rev.wrapping_add(1).max(1);
                self.settings.settings_rev = self.settings_rev;
                self.save_settings_now();
                if old_fp == self.active_blocklist_fp() {
                    self.notice(
                        NoticeLevel::Info,
                        if enabled {
                            "PeerBlocker enabled. The engine loads the merged list when it starts."
                        } else {
                            "PeerBlocker disabled. The blocklist is no longer given to the engine."
                        },
                    );
                } else {
                    self.apply_blocklist_change(old_fp).await;
                }
            }
            UiAction::RefreshBlocklists => {
                if self.blocklists_refreshing {
                    self.notice(NoticeLevel::Info, "Blocklist refresh is already running.");
                } else if self.blocklist_importing {
                    self.notice(
                        NoticeLevel::Warning,
                        "Wait for the blocklist import to finish before refreshing.",
                    );
                } else {
                    self.start_blocklist_refresh();
                }
            }
            UiAction::ToggleBlocklistSource { id, enabled } => {
                if self.blocklists_refreshing || self.blocklist_importing {
                    let msg = if self.blocklist_importing {
                        "Wait for the blocklist import to finish before changing sources."
                    } else {
                        "Wait for the blocklist refresh to finish before changing sources."
                    };
                    self.notice(NoticeLevel::Warning, msg);
                } else {
                    let old_fp = self.active_blocklist_fp();
                    match self.blocklists.set_source_enabled(&id, enabled) {
                        Ok((merged, _)) => {
                            let name = self
                                .blocklists
                                .sources()
                                .iter()
                                .find(|s| s.id == id)
                                .map(|s| s.name.clone())
                                .unwrap_or_else(|| id.clone());
                            let needs_fetch = enabled
                                && self.blocklists.sources().iter().any(|s| {
                                    s.id == id && s.kind == SourceKind::Remote && s.range_count == 0
                                });
                            self.refresh_blocklist_test();
                            if merged.changed {
                                self.notice(
                                    NoticeLevel::Info,
                                    format!(
                                        "{} {} · {} ranges active.",
                                        name,
                                        if enabled { "enabled" } else { "disabled" },
                                        merged.merged_ranges
                                    ),
                                );
                            } else {
                                self.notice(
                                    NoticeLevel::Info,
                                    format!(
                                        "{} {}.",
                                        name,
                                        if enabled { "enabled" } else { "disabled" }
                                    ),
                                );
                            }
                            if needs_fetch {
                                self.start_blocklist_refresh();
                            } else {
                                self.apply_blocklist_change(old_fp).await;
                            }
                        }
                        Err(err) => self.notice(
                            NoticeLevel::Error,
                            format!("Could not change blocklist: {err}"),
                        ),
                    }
                }
            }
            UiAction::AddBlocklistSource { url, name } => {
                if self.blocklists_refreshing || self.blocklist_importing {
                    let msg = if self.blocklist_importing {
                        "Wait for the blocklist import to finish before adding a list."
                    } else {
                        "Wait for the blocklist refresh to finish before adding a list."
                    };
                    self.notice(NoticeLevel::Warning, msg);
                } else {
                    match self.blocklists.add_remote(name.as_deref(), &url) {
                        Ok(source) => {
                            self.notice(
                                NoticeLevel::Success,
                                format!("Added blocklist: {}. Downloading list…", source.name),
                            );
                            self.start_blocklist_refresh();
                        }
                        Err(err) => self.notice(
                            NoticeLevel::Error,
                            format!("Could not add blocklist: {err}"),
                        ),
                    }
                }
            }
            UiAction::RemoveBlocklistSource { id } => {
                if self.blocklists_refreshing || self.blocklist_importing {
                    let msg = if self.blocklist_importing {
                        "Wait for the blocklist import to finish before removing a list."
                    } else {
                        "Wait for the blocklist refresh to finish before removing a list."
                    };
                    self.notice(NoticeLevel::Warning, msg);
                } else {
                    let old_fp = self.active_blocklist_fp();
                    match self.blocklists.remove_source(&id) {
                        Ok(merged) => {
                            self.refresh_blocklist_test();
                            self.notice(
                                NoticeLevel::Info,
                                format!(
                                    "Blocklist removed · {} ranges active.",
                                    merged.merged_ranges
                                ),
                            );
                            self.apply_blocklist_change(old_fp).await;
                        }
                        Err(err) => self.notice(
                            NoticeLevel::Error,
                            format!("Could not remove blocklist: {err}"),
                        ),
                    }
                }
            }
            UiAction::ImportBlocklistFile => {
                if self.blocklists_refreshing || self.blocklist_importing {
                    let msg = if self.blocklist_importing {
                        "A blocklist import is already running."
                    } else {
                        "Wait for the blocklist refresh to finish before importing a file."
                    };
                    self.notice(NoticeLevel::Warning, msg);
                } else {
                    self.spawn_pick_blocklist_file();
                }
            }
            UiAction::TestBlocklistIp { ip } => {
                let trimmed = ip.trim().to_string();
                match trimmed.parse::<IpAddr>() {
                    Ok(addr) => {
                        self.blocklist_test_ip = Some(trimmed);
                        self.blocklist_test_blocked = Some(self.blocklists.contains(addr));
                        self.blocklist_test_sources = self.blocklists.matching_sources(addr);
                    }
                    Err(_) => {
                        self.blocklist_test_ip = Some(trimmed);
                        self.blocklist_test_blocked = None;
                        self.blocklist_test_sources.clear();
                    }
                }
            }
            UiAction::SaveSettings(draft) => {
                self.save_settings_from_ui(draft).await;
            }
            UiAction::SetHealthColumn(enabled) => {
                if self.settings.show_health_column != enabled {
                    self.settings.show_health_column = enabled;
                    self.settings_rev = self.settings_rev.wrapping_add(1).max(1);
                    self.settings.settings_rev = self.settings_rev;
                    self.save_settings_now();
                }
            }
            UiAction::PickDownloadDir => {
                self.spawn_pick_download_dir();
            }
            UiAction::OpenPath(path) => {
                let path = if path.trim().is_empty() {
                    self.settings.download_dir.clone()
                } else {
                    PathBuf::from(path.trim())
                };
                if let Err(err) = platform::open_in_explorer(&path) {
                    self.notice(NoticeLevel::Error, format!("Could not open folder: {err}"));
                }
            }
            UiAction::OpenUrl(url) => {
                if let Err(err) = platform::open_url(&url) {
                    self.notice(NoticeLevel::Error, format!("Could not open URL: {err}"));
                }
            }
            UiAction::SetMagnetHandler(enabled) => {
                self.set_magnet_handler(enabled);
            }
            UiAction::ClearFinished => {
                self.clear_finished().await;
            }
            UiAction::CheckForUpdates => {
                self.start_update_check(true);
            }
            UiAction::DownloadUpdate => {
                self.start_update_download();
            }
            UiAction::InstallUpdate => {
                self.install_update();
            }
            UiAction::Quit => {
                // Window close is handled by the eframe wrapper; nothing else to do.
            }
        }
    }

    // -----------------------------------------------------------------------
    // VPN mode & built-in WireGuard
    // -----------------------------------------------------------------------

    async fn set_vpn_mode(&mut self, mode: VpnModeUi) {
        let new_mode = VpnModeSetting::from_ui(mode);
        if new_mode == self.settings.vpn_mode {
            return;
        }
        let leaving_builtin = self.settings.vpn_mode == VpnModeSetting::BuiltIn;
        self.settings.vpn_mode = new_mode;
        self.save_settings_now();
        self.gate_shared.set_config(self.settings.gate_config());
        let _ = self.gate_shared.bump_epoch();
        self.gate_shared.set_local_ok(false);
        self.local_open = false;
        self.local_report = None;
        self.full_report = None;
        self.full_epoch = None;
        self.full_mode = None;
        self.gate_open = false;
        self.own_direct_ip = None;
        self.own_ip_next_probe = Instant::now();
        self.trigger_full_check();
        if self.torrent.is_running() {
            self.notice(
                NoticeLevel::Warning,
                if new_mode == VpnModeSetting::Direct {
                    "VPN requirement removed — restarting the torrent engine on your normal connection."
                } else {
                    "VPN mode changed — torrent engine stopped while the new path is verified."
                },
            );
            self.stop_engine_inner().await;
        } else {
            self.engine_attempted_epoch = None;
        }
        if leaving_builtin {
            self.spawn_builtin_disconnect();
        }
        self.notice(
            NoticeLevel::Info,
            match new_mode {
                VpnModeSetting::NordApp => {
                    "VPN mode set to the NordVPN app. Connect with NordLynx or OpenVPN."
                }
                VpnModeSetting::BuiltIn => {
                    "VPN mode set to Built-in WireGuard. Choose a NordVPN .conf and connect."
                }
                VpnModeSetting::Direct => {
                    "Direct connection mode selected. No VPN is required for torrents."
                }
            },
        );
    }

    fn spawn_builtin_connect(&mut self, path: PathBuf) {
        if self.builtin_busy {
            return;
        }
        self.builtin_busy = true;
        self.builtin_last_error = None;
        let ctrl = self.builtin.clone();
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let (result, summary) = {
                let mut guard = ctrl.lock().await;
                match guard.connect(&path).await {
                    Ok(summary) => (Ok(()), Some(summary)),
                    Err(err) => (Err(err.to_string()), None),
                }
            };
            let _ = tx.send(Input::Internal(InternalEvent::BuiltInDone {
                op: BuiltInOp::Connect,
                result,
                summary,
            }));
        });
        self.notice(NoticeLevel::Info, "Connecting built-in WireGuard tunnel…");
    }

    fn spawn_builtin_disconnect(&mut self) {
        if self.builtin_busy {
            self.builtin_pending_disconnect = true;
            return;
        }
        self.builtin_busy = true;
        let ctrl = self.builtin.clone();
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let result = {
                let mut guard = ctrl.lock().await;
                guard.disconnect().await;
                Ok(())
            };
            let _ = tx.send(Input::Internal(InternalEvent::BuiltInDone {
                op: BuiltInOp::Disconnect,
                result,
                summary: None,
            }));
        });
    }

    /// Close the gate and stop the engine before the built-in tunnel is torn
    /// down or replaced. The tunnel must never disappear while torrent sockets
    /// are still allowed to run.
    async fn preempt_for_builtin_change(&mut self, why: &str) {
        if self.gate_open || self.torrent.is_running() {
            self.notice(
                NoticeLevel::Warning,
                format!("{why} — closing the VPN gate and stopping the torrent engine first."),
            );
        }
        let _ = self.gate_shared.bump_epoch();
        self.gate_shared.set_local_ok(false);
        self.local_open = false;
        self.gate_open = false;
        self.local_report = None;
        self.full_report = None;
        self.full_epoch = None;
        self.full_mode = None;
        self.full_in_flight = false;
        self.engine_attempted_epoch = None;
        if self.torrent.is_running() {
            self.stop_engine_inner().await;
        }
    }

    async fn connect_builtin(&mut self) {
        if self.settings.vpn_mode != VpnModeSetting::BuiltIn {
            self.notice(
                NoticeLevel::Warning,
                "Switch to Built-in WireGuard mode before connecting.",
            );
            return;
        }
        if self.builtin_busy {
            return;
        }
        let Some(path) = self.settings.wireguard_config_path.clone() else {
            self.notice(
                NoticeLevel::Error,
                "Choose a NordVPN WireGuard .conf file first.",
            );
            return;
        };
        if !path.is_file() {
            self.notice(
                NoticeLevel::Error,
                "The saved WireGuard config is missing. Choose the .conf file again.",
            );
            return;
        }
        if !self.is_admin {
            self.notice(
                NoticeLevel::Error,
                "Administrator rights are required for the built-in WireGuard tunnel. Restart OxidBit as Administrator.",
            );
            return;
        }
        // The controller may disconnect an existing tunnel while connecting.
        // Stop any torrent traffic before that happens.
        if self.builtin_status.active || self.gate_open || self.torrent.is_running() {
            self.preempt_for_builtin_change("Built-in WireGuard connect requested")
                .await;
        }
        self.spawn_builtin_connect(path);
    }

    async fn disconnect_builtin(&mut self) {
        if self.builtin_busy {
            return;
        }
        if self.settings.vpn_mode != VpnModeSetting::Direct {
            self.preempt_for_builtin_change("Built-in WireGuard disconnect requested")
                .await;
        }
        self.spawn_builtin_disconnect();
    }

    fn import_wireguard_file(&mut self, path: &Path) {
        match self.settings.import_wireguard_config(path) {
            Ok(summary) => {
                self.wg_summary = Some(summary.clone());
                self.builtin_last_error = None;
                self.save_settings_now();
                self.notice(
                    NoticeLevel::Success,
                    format!(
                        "WireGuard config imported: {}",
                        wireguard_summary_line(&summary)
                    ),
                );
            }
            Err(err) => self.notice(
                NoticeLevel::Error,
                format!("Could not import WireGuard config: {err}"),
            ),
        }
    }

    async fn handle_builtin_done(
        &mut self,
        op: BuiltInOp,
        result: Result<(), String>,
        summary: Option<WgSummary>,
    ) {
        self.builtin_busy = false;
        if let Ok(ctrl) = self.builtin.try_lock() {
            self.builtin_status = ctrl.status();
        }
        match op {
            BuiltInOp::Connect => {
                match result {
                    Ok(()) => {
                        self.builtin_last_error = None;
                        if let Some(summary) = summary {
                            self.wg_summary = Some(summary);
                        }
                        if self.settings.vpn_mode == VpnModeSetting::Direct {
                            self.notice(
                                NoticeLevel::Info,
                                "Built-in WireGuard connected. Direct connection mode stays active.",
                            );
                        } else {
                            self.notice(
                                NoticeLevel::Success,
                                "Built-in WireGuard connected. Verifying the VPN gate end-to-end…",
                            );
                        }
                    }
                    Err(err) => {
                        self.builtin_last_error = Some(err.clone());
                        self.notice(
                            NoticeLevel::Error,
                            format!("Built-in WireGuard failed: {err}"),
                        );
                    }
                }
                if self.settings.vpn_mode == VpnModeSetting::Direct {
                    if self.builtin_pending_disconnect {
                        self.builtin_pending_disconnect = false;
                        self.spawn_builtin_disconnect();
                    }
                    return;
                }
                let _ = self.gate_shared.bump_epoch();
                self.local_open = false;
                self.local_report = None;
                self.full_report = None;
                self.full_epoch = None;
                self.full_mode = None;
                self.trigger_full_check();
                self.apply_gate_state().await;
                if self.builtin_pending_disconnect {
                    self.builtin_pending_disconnect = false;
                    self.spawn_builtin_disconnect();
                }
            }
            BuiltInOp::Disconnect => {
                self.builtin_pending_disconnect = false;
                if let Err(err) = result {
                    self.notice(
                        NoticeLevel::Error,
                        format!("WireGuard disconnect error: {err}"),
                    );
                } else {
                    self.notice(NoticeLevel::Info, "Built-in WireGuard disconnected.");
                }
                if self.settings.vpn_mode == VpnModeSetting::Direct {
                    // The tunnel changed while direct mode is active; the direct
                    // gate does not depend on the tunnel state.
                    return;
                }
                let _ = self.gate_shared.bump_epoch();
                self.local_open = false;
                self.local_report = None;
                self.full_report = None;
                self.full_epoch = None;
                self.full_mode = None;
                self.trigger_full_check();
                self.apply_gate_state().await;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Gate events
    // -----------------------------------------------------------------------

    async fn handle_local_gate(&mut self, report: GateReport, mode: GateMode, epoch: u64) {
        // Reject stale results: the epoch changes on mode switches, built-in
        // tunnel changes and every local open/close transition.
        if epoch != self.current_epoch() || mode != self.current_mode() {
            return;
        }
        // Ignore local checks while the built-in tunnel is being torn down or
        // replaced; the old adapter can still look usable for a moment.
        if self.builtin_busy && mode == GateMode::BuiltIn {
            return;
        }
        let new_open = report.open;
        let prev_open = self.local_open;
        self.local_report = Some(report);
        if new_open != prev_open {
            self.local_open = new_open;
            // Local facts changed: any full verification is now stale.
            self.full_report = None;
            self.full_epoch = None;
            self.full_mode = None;
            let _ = self.gate_shared.bump_epoch();
            self.trigger_full_check();
            self.apply_gate_state().await;
        } else if self.local_open && self.valid_full_report().is_none() && !self.full_in_flight {
            self.trigger_full_check();
        }
        self.maybe_start_baseline_probe(new_open != prev_open);
    }

    /// While the gate is closed and no usable VPN adapter exists, learn the
    /// current direct public IP so the gate can later reject an exit IP that is
    /// really just the direct connection. This probe is the only network
    /// activity that happens with the VPN off, and it carries no torrent data.
    fn maybe_start_baseline_probe(&mut self, force: bool) {
        if self.baseline_probe_in_flight
            || self.gate_open
            || self.local_open
            || self.local_adapter_usable()
            || self.local_report.is_none()
        {
            return;
        }
        let now = Instant::now();
        if !force && now < self.baseline_next_probe {
            return;
        }
        let epoch = self.gate_shared.epoch();
        self.baseline_probe_in_flight = true;
        self.baseline_next_probe = now + Duration::from_secs(60);
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let ip = timeout(Duration::from_secs(15), fetch_public_ip())
                .await
                .ok()
                .flatten();
            let _ = tx.send(Input::Internal(InternalEvent::BaselineProbe { ip, epoch }));
        });
    }

    /// In Direct mode, learn this machine's public IP for the own row in the
    /// Peers tab, the VPN tab and the status bar. This runs even while the
    /// torrent engine is stopped. VPN modes use the verified exit IP from the
    /// gate instead.
    fn maybe_start_own_ip_probe(&mut self) {
        if self.own_ip_probe_in_flight
            || self.settings.vpn_mode != VpnModeSetting::Direct
            || !self.gate_open
        {
            return;
        }
        let now = Instant::now();
        if now < self.own_ip_next_probe {
            return;
        }
        let epoch = self.current_epoch();
        self.own_ip_probe_in_flight = true;
        self.own_ip_next_probe = now + Duration::from_secs(300);
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let ip = timeout(Duration::from_secs(15), fetch_public_ip())
                .await
                .ok()
                .flatten();
            let _ = tx.send(Input::Internal(InternalEvent::OwnIpProbe { ip, epoch }));
        });
    }

    fn handle_own_ip_probe(&mut self, ip: Option<IpAddr>, epoch: u64) {
        self.own_ip_probe_in_flight = false;
        if epoch != self.current_epoch()
            || self.settings.vpn_mode != VpnModeSetting::Direct
            || !self.gate_open
        {
            return;
        }
        if let Some(ip) = ip {
            self.own_direct_ip = Some(ip);
        }
    }

    fn handle_baseline_probe(&mut self, ip: Option<IpAddr>, epoch: u64) {
        self.baseline_probe_in_flight = false;
        let Some(ip) = ip else {
            return;
        };
        // Any gate change while the probe ran (VPN connect, mode switch, local
        // fail) makes the observed IP untrustworthy as a direct baseline.
        if epoch != self.gate_shared.epoch() {
            return;
        }
        // Ignore the result if a usable VPN path appeared while the probe ran,
        // including a local check that finished but whose event is still queued.
        if self.gate_open
            || self.local_open
            || self.gate_shared.local_ok()
            || self.local_adapter_usable()
        {
            return;
        }
        if self.settings.baseline_direct_ip != Some(ip) {
            let had_previous = self.settings.baseline_direct_ip.is_some();
            self.settings.baseline_direct_ip = Some(ip);
            self.save_settings_now();
            self.gate_shared.set_config(self.settings.gate_config());
            if had_previous {
                self.notice(
                    NoticeLevel::Info,
                    format!("Direct-connection IP changed. Saved {ip} as the new direct baseline."),
                );
            } else {
                self.notice(
                    NoticeLevel::Info,
                    format!("Saved your direct-connection IP ({ip}) so the gate can detect leaks."),
                );
            }
        }
    }

    fn handle_full_started(&mut self, epoch: u64, mode: GateMode) {
        if epoch == self.current_epoch() && mode == self.current_mode() {
            self.full_in_flight = true;
        }
    }

    async fn handle_full_gate(&mut self, report: GateReport, epoch: u64, mode: GateMode) {
        if epoch != self.current_epoch() || mode != self.current_mode() {
            self.full_in_flight = false;
            self.trigger_full_check();
            return;
        }
        // A full report that finishes during a built-in tunnel transition must
        // not open the gate on a tunnel that is being removed or replaced.
        if self.builtin_busy && mode == GateMode::BuiltIn {
            self.full_in_flight = false;
            return;
        }
        self.full_in_flight = false;
        self.full_report = Some(report.clone());
        self.full_epoch = Some(epoch);
        self.full_mode = Some(mode);

        // Record the direct-connection baseline only when no usable VPN adapter
        // is present, so a broken VPN route cannot poison the baseline.
        let mut baseline_changed = false;
        if self.local_report.is_some() && !self.local_adapter_usable() {
            if let Some(ip) = report
                .exit_ip
                .as_deref()
                .and_then(|s| s.parse::<IpAddr>().ok())
            {
                if self.settings.baseline_direct_ip != Some(ip) {
                    self.settings.baseline_direct_ip = Some(ip);
                    self.save_settings_now();
                    self.gate_shared.set_config(self.settings.gate_config());
                    baseline_changed = true;
                }
            }
        }
        self.apply_gate_state().await;
        if baseline_changed {
            // Re-verify with the fresh baseline so the "exit differs" check is
            // accurate for the current network.
            self.trigger_full_check();
        }
    }

    // -----------------------------------------------------------------------
    // Pending additions
    // -----------------------------------------------------------------------

    fn enqueue_lines(&mut self, text: &str) {
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            self.notice(
                NoticeLevel::Error,
                "Enter a magnet link, .torrent URL, or .torrent file path.",
            );
            return;
        }
        if lines.len() > 20 {
            self.notice(
                NoticeLevel::Warning,
                "Too many lines at once. Add up to 20 torrents per batch.",
            );
        }
        for line in lines.into_iter().take(20) {
            self.enqueue_raw(line);
        }
    }

    fn enqueue_raw(&mut self, raw: &str) -> bool {
        let raw = raw.trim();
        if self.pending.len() >= MAX_PENDING_INPUTS {
            self.notice(
                NoticeLevel::Error,
                "The pending queue is full (100 items). Wait for some torrents to start.",
            );
            return false;
        }
        match parse_add_input(raw) {
            Ok((source, info)) => {
                let ui_id = self.next_pending_id;
                self.next_pending_id = self.next_pending_id.wrapping_add(1).max(1);
                self.pending.push(PendingEntry {
                    ui_id,
                    raw: raw.to_string(),
                    source,
                    info,
                    state: PendingState::Waiting,
                });
                self.persist_pending();
                self.pump_pending();
                true
            }
            Err(err) => {
                self.notice(NoticeLevel::Error, err);
                false
            }
        }
    }

    /// Remove one queued or resolving add. A waiting entry is dropped at once.
    /// A resolving entry aborts its task; `AddedTorrentGuard` in the engine rolls
    /// back a torrent that was already accepted. If the add finished just before
    /// the click, `recent_adds` still cancels the torrent it created.
    async fn remove_pending(&mut self, id: u64) -> bool {
        if let Some(entry) = take_pending_entry(&mut self.pending, &mut self.add_aborts, id) {
            self.persist_pending();
            self.notice(
                NoticeLevel::Info,
                format!(
                    "Removed pending add: {}",
                    truncate_chars(&entry.info.label, 60)
                ),
            );
            self.pump_pending();
            return true;
        }
        self.prune_recent_adds();
        if let Some(recent) = self.recent_adds.remove(&id) {
            self.notice(
                NoticeLevel::Info,
                format!("Removed pending add: {}", truncate_chars(&recent.label, 60)),
            );
            self.discard_added_torrent(&recent.info_hash).await;
            return true;
        }
        false
    }

    fn prune_recent_adds(&mut self) {
        self.recent_adds
            .retain(|_, r| r.at.elapsed() < RECENT_ADD_GRACE);
    }

    /// Delete a torrent from an add the user cancelled just after it finished.
    /// If the engine is stopped or being replaced, keep the hash and delete the
    /// torrent after the next engine start restores the saved session.
    async fn discard_added_torrent(&mut self, info_hash: &str) {
        // A cancelled add is removed like any other torrent: it must not keep
        // saved upload totals for a later re-add of the same torrent.
        if self.torrent_stats.remove(info_hash) {
            self.persist_torrent_stats();
        }
        if self.torrent_options.remove(info_hash) {
            self.persist_torrent_options();
        }
        self.uploaded_seen.remove(&info_hash_key(info_hash));
        if self.torrent.is_running() {
            if let Some(id) = self.torrent.info_hash_to_id(info_hash) {
                match self.torrent.remove(id, false).await {
                    Ok(()) => {
                        self.refresh_engine_view().await;
                        return;
                    }
                    Err(err) => {
                        self.notice(
                            NoticeLevel::Warning,
                            format!(
                                "Could not remove cancelled torrent: {}",
                                truncate_chars(&err.to_string(), 170)
                            ),
                        );
                    }
                }
            } else {
                return;
            }
        }
        if !self
            .cancel_hashes
            .iter()
            .any(|h| h.eq_ignore_ascii_case(info_hash))
        {
            self.cancel_hashes.push(info_hash.to_owned());
        }
    }

    /// Remove cancelled additions that came back when the engine restored its
    /// saved session after a restart.
    async fn apply_cancel_hashes(&mut self) {
        if self.cancel_hashes.is_empty() || !self.torrent.is_running() {
            return;
        }
        let hashes = std::mem::take(&mut self.cancel_hashes);
        let mut changed = false;
        let mut stats_changed = false;
        for hash in hashes {
            let Some(id) = self.torrent.info_hash_to_id(&hash) else {
                continue;
            };
            match self.torrent.remove(id, false).await {
                Ok(()) => {
                    changed = true;
                    stats_changed |= self.torrent_stats.remove(&hash);
                    self.uploaded_seen.remove(&info_hash_key(&hash));
                }
                Err(err) => {
                    self.notice(
                        NoticeLevel::Warning,
                        format!(
                            "Could not remove cancelled torrent: {}",
                            truncate_chars(&err.to_string(), 170)
                        ),
                    );
                    self.cancel_hashes.push(hash);
                }
            }
        }
        if stats_changed {
            self.persist_torrent_stats();
        }
        if changed {
            self.refresh_engine_view().await;
        }
    }

    fn pump_pending(&mut self) {
        if !self.gate_open
            || !self.gate_shared.local_ok()
            || !self.torrent.is_running()
            || self.engine_starting
        {
            return;
        }
        let mut active = self
            .pending
            .iter()
            .filter(|p| matches!(p.state, PendingState::Inspecting | PendingState::Adding(_)))
            .count();
        let mut to_inspect: Vec<(u64, AddSource)> = Vec::new();
        let mut to_add: Vec<(u64, Vec<u8>)> = Vec::new();
        for entry in &mut self.pending {
            if active >= MAX_CONCURRENT_ADDS {
                break;
            }
            let state = std::mem::replace(&mut entry.state, PendingState::Waiting);
            entry.state = match state {
                PendingState::Waiting => {
                    to_inspect.push((entry.ui_id, entry.source.clone()));
                    active += 1;
                    PendingState::Inspecting
                }
                PendingState::ReadyToAdd(inspected) => {
                    to_add.push((entry.ui_id, inspected.torrent_bytes.clone()));
                    active += 1;
                    PendingState::Adding(inspected)
                }
                other => other,
            };
        }
        if to_inspect.is_empty() && to_add.is_empty() {
            return;
        }
        let trackers = self.trackers.trackers_for_add();
        for (pending_id, source) in to_inspect {
            let manager = self.torrent.clone();
            let tx = self.input_tx.clone();
            let manager_gen = self.manager_gen;
            let trackers = trackers.clone();
            let task = tokio::spawn(async move {
                let result = match timeout(
                    Duration::from_secs(ADD_TIMEOUT_SECS),
                    manager.inspect(source, trackers),
                )
                .await
                {
                    Ok(Ok(inspected)) => Ok(inspected),
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(_) => Err(format!(
                        "timed out checking torrent safety after {ADD_TIMEOUT_SECS}s"
                    )),
                };
                let _ = tx.send(Input::Internal(InternalEvent::InspectDone {
                    pending_id,
                    manager_gen,
                    result,
                }));
            });
            self.add_aborts.insert(pending_id, task.abort_handle());
        }
        for (pending_id, bytes) in to_add {
            let manager = self.torrent.clone();
            let tx = self.input_tx.clone();
            let manager_gen = self.manager_gen;
            let opts = AddOptions {
                save_path: None,
                trackers: trackers.clone(),
                paused: false,
            };
            let task = tokio::spawn(async move {
                // Send the result right after `add` returns. There is no
                // await in between, so aborting this task cannot drop an
                // outcome after the engine already added a torrent. The guard
                // inside `TorrentManager::add` handles aborts during the add.
                let result = match timeout(
                    Duration::from_secs(ADD_TIMEOUT_SECS),
                    manager.add(AddSource::TorrentBytes(bytes), opts),
                )
                .await
                {
                    Ok(Ok(outcome)) => Ok(outcome),
                    Ok(Err(err)) => Err(err.to_string()),
                    Err(_) => Err(format!(
                        "timed out resolving torrent metadata after {ADD_TIMEOUT_SECS}s"
                    )),
                };
                let _ = tx.send(Input::Internal(InternalEvent::AddDone {
                    pending_id,
                    manager_gen,
                    result,
                }));
            });
            self.add_aborts.insert(pending_id, task.abort_handle());
        }
    }

    fn approve_pending(&mut self, id: u64) {
        let Some(entry) = self.pending.iter_mut().find(|p| p.ui_id == id) else {
            return;
        };
        let state = std::mem::replace(&mut entry.state, PendingState::Waiting);
        if let PendingState::NeedsReview { inspected, .. } = state {
            entry.state = PendingState::ReadyToAdd(inspected);
            self.pump_pending();
        } else {
            entry.state = state;
        }
    }

    fn handle_inspect_done(
        &mut self,
        pending_id: u64,
        manager_gen: u64,
        result: Result<InspectedTorrent, String>,
    ) {
        let Some(index) = self.pending.iter().position(|p| p.ui_id == pending_id) else {
            return;
        };
        // Ignore a stale result from an older engine generation or a task that
        // was already requeued/removed. Do not touch the current task's abort
        // handle or state in that case.
        if manager_gen != self.manager_gen
            || !matches!(self.pending[index].state, PendingState::Inspecting)
        {
            return;
        }
        self.add_aborts.remove(&pending_id);
        let engine_usable = self.gate_open
            && self.gate_shared.local_ok()
            && self.torrent.is_running();
        if !engine_usable {
            self.pending[index].state = PendingState::Waiting;
            self.persist_pending();
            return;
        }
        match result {
            Ok(inspected) => {
                let safety = safety::assess(&self.pending[index].info.origin, &inspected.summary);
                if safety.findings.is_empty() {
                    self.pending[index].state = PendingState::ReadyToAdd(inspected);
                } else {
                    let label = self.pending[index].info.label.clone();
                    let message = format!(
                        "Safety check: '{}' needs review — {}",
                        truncate_chars(&label, 50),
                        safety.headline
                    );
                    self.pending[index].state =
                        PendingState::NeedsReview { safety, inspected };
                    self.notice(NoticeLevel::Warning, message);
                }
            }
            Err(err) => {
                let label = self.pending[index].info.label.clone();
                self.pending.remove(index);
                self.persist_pending();
                self.notice(
                    NoticeLevel::Error,
                    format!(
                        "Could not add '{}': {}",
                        truncate_chars(&label, 50),
                        truncate_chars(&err, 170)
                    ),
                );
                self.pump_pending();
                return;
            }
        }
        self.pump_pending();
    }

    async fn handle_add_done(
        &mut self,
        pending_id: u64,
        manager_gen: u64,
        result: Result<AddOutcome, String>,
    ) {
        self.add_aborts.remove(&pending_id);
        let Some(index) = self.pending.iter().position(|p| p.ui_id == pending_id) else {
            // The user removed the pending row before this event was handled.
            // Roll back only a torrent that this add created; a duplicate
            // (`AlreadyManaged`) always stays in the library.
            if let Ok(outcome) = result {
                if outcome.was_added {
                    self.discard_added_torrent(&outcome.info_hash).await;
                }
            }
            return;
        };
        // A result from an older engine generation must not reset a newer task.
        if manager_gen != self.manager_gen {
            return;
        }
        let engine_usable = self.gate_open
            && self.gate_shared.local_ok()
            && self.torrent.is_running();
        if !engine_usable {
            // Gate closed or the engine was replaced while adding: requeue
            // with the cached metadata so the add can start again.
            let state = std::mem::replace(&mut self.pending[index].state, PendingState::Waiting);
            self.pending[index].state = match state {
                PendingState::Adding(inspected) => PendingState::ReadyToAdd(inspected),
                other => other,
            };
            self.persist_pending();
            return;
        }
        let label = self.pending[index].info.label.clone();
        self.pending.remove(index);
        self.persist_pending();
        match result {
            Ok(outcome) => {
                if outcome.was_added {
                    self.prune_recent_adds();
                    self.recent_adds.insert(
                        pending_id,
                        RecentAdd {
                            label: label.clone(),
                            info_hash: outcome.info_hash.clone(),
                            at: Instant::now(),
                        },
                    );
                }
                // A torrent re-added with the same info hash gets its saved priorities back.
                if let Some(levels) = self.file_priorities.get(&outcome.info_hash).cloned() {
                    if let Err(err) = self.torrent.set_file_priorities(outcome.id, &levels) {
                        self.notice(
                            NoticeLevel::Warning,
                            format!("Could not restore file priorities: {err}"),
                        );
                    }
                }
                let name = match timeout(Duration::from_millis(500), self.torrent.snapshot()).await
                {
                    Ok(snapshot) => snapshot
                        .torrents
                        .iter()
                        .find(|t| t.id == outcome.id)
                        .map(|t| t.name.clone()),
                    Err(_) => None,
                };
                self.notice(
                    NoticeLevel::Success,
                    format!(
                        "Added torrent: {}",
                        truncate_chars(name.as_deref().unwrap_or(&label), 90)
                    ),
                );
            }
            Err(err) => {
                self.notice(
                    NoticeLevel::Error,
                    format!(
                        "Could not add '{}': {}",
                        truncate_chars(&label, 50),
                        truncate_chars(&err, 170)
                    ),
                );
            }
        }
        self.pump_pending();
    }

    // -----------------------------------------------------------------------
    // Trackers
    // -----------------------------------------------------------------------

    fn start_tracker_refresh(&mut self) {
        if self.trackers_refreshing {
            return;
        }
        self.trackers_refreshing = true;
        let mut manager = self.trackers.clone();
        let client = self.http.clone();
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let refresh = manager.refresh(&client).await;
            let _ = tx.send(Input::Internal(InternalEvent::TrackersRefreshed {
                manager,
                refresh,
            }));
        });
    }

    fn handle_trackers_refreshed(&mut self, manager: TrackerManager, refresh: TrackerRefresh) {
        self.trackers = manager;
        self.trackers_refreshing = false;
        self.persist_trackers();
        let hours = self.settings.tracker_refresh_hours;
        self.trackers_next_refresh = if hours == 0 {
            None
        } else {
            Some(now_unix() + hours as u64 * 3600)
        };
        if refresh.fetched_sources == 0 && refresh.failed_sources == 0 {
            self.notice(NoticeLevel::Info, "No GitHub tracker lists are enabled.");
        } else if refresh.failed_sources == 0 {
            self.notice(
                NoticeLevel::Success,
                format!(
                    "Tracker lists refreshed: {} trackers from {} GitHub sources.",
                    refresh.total_trackers, refresh.fetched_sources
                ),
            );
        } else if refresh.fetched_sources > 0 {
            let first = refresh
                .errors
                .first()
                .map(|e| truncate_chars(e, 70))
                .unwrap_or_default();
            self.notice(
                NoticeLevel::Warning,
                format!(
                    "Tracker refresh: {} OK, {} failed. {} trackers active. {}",
                    refresh.fetched_sources, refresh.failed_sources, refresh.total_trackers, first
                ),
            );
        } else {
            let first = refresh
                .errors
                .first()
                .map(|e| truncate_chars(e, 100))
                .unwrap_or_default();
            self.notice(
                NoticeLevel::Error,
                format!(
                    "Tracker refresh failed. Keeping cached lists ({} trackers). {}",
                    refresh.total_trackers, first
                ),
            );
        }
    }

    fn maybe_auto_trackers(&mut self) {
        let hours = self.settings.tracker_refresh_hours;
        if hours == 0 {
            self.trackers_next_refresh = None;
            return;
        }
        let now = now_unix();
        match self.trackers_next_refresh {
            Some(next) if now >= next => {
                if !self.trackers_refreshing {
                    self.start_tracker_refresh();
                }
            }
            None => {
                self.trackers_next_refresh = Some(now + hours as u64 * 3600);
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // PeerBlocker
    // -----------------------------------------------------------------------

    /// Fingerprint of the list the engine should load right now. `None` means
    /// blocking is off or the merged list is empty.
    fn active_blocklist_fp(&self) -> Option<u64> {
        (self.settings.peerblock_enabled && !self.blocklists.is_empty())
            .then(|| self.blocklists.fingerprint())
    }

    /// Restart the engine through the gate when the effective blocklist
    /// changed and torrent traffic is active (or the gate is open).
    async fn apply_blocklist_change(&mut self, old_fp: Option<u64>) {
        let new_fp = self.active_blocklist_fp();
        if old_fp == new_fp {
            return;
        }
        if self.gate_open {
            self.apply_engine_config_change().await;
            if self.torrent.is_running() || self.gate_shared.local_ok() {
                self.notice(
                    NoticeLevel::Success,
                    "Blocklist changed. Torrent engine restarted with the updated list.",
                );
            }
        } else {
            self.notice(
                NoticeLevel::Info,
                "Blocklist changed. It applies when the VPN gate opens and the engine starts.",
            );
        }
    }

    fn start_blocklist_refresh(&mut self) {
        if self.blocklists_refreshing {
            return;
        }
        self.blocklists_refreshing = true;
        let mut manager = self.blocklists.clone();
        let client = self.blocklists_http.clone();
        let tx = self.input_tx.clone();
        tokio::spawn(async move {
            let refresh = manager.refresh(&client).await;
            let _ = tx.send(Input::Internal(InternalEvent::BlocklistsRefreshed {
                manager,
                refresh,
            }));
        });
    }

    fn maybe_auto_blocklists(&mut self) {
        if self.blocklists_refreshing || self.blocklist_importing {
            return;
        }
        if self.blocklists.needs_refresh(now_unix()) {
            self.start_blocklist_refresh();
        }
    }

    async fn handle_blocklists_refreshed(
        &mut self,
        manager: BlocklistManager,
        refresh: BlocklistRefresh,
    ) {
        let old_fp = self.active_blocklist_fp();
        self.blocklists = manager;
        self.blocklists_refreshing = false;
        self.refresh_blocklist_test();
        if let Some(err) = &refresh.write_error {
            crate::log::write(
                "error",
                "blocklist",
                &format!("Could not persist blocklist state: {err}"),
            );
            self.notice(
                NoticeLevel::Error,
                format!(
                    "Blocklist state could not be fully saved: {}. The engine uses the merged list on disk.",
                    truncate_chars(err, 150)
                ),
            );
        }
        let secs = refresh.duration_ms as f64 / 1000.0;
        if refresh.fetched_sources == 0 && refresh.failed_sources == 0 {
            self.notice(
                NoticeLevel::Info,
                "No remote blocklist sources are enabled.",
            );
        } else if refresh.failed_sources == 0 {
            self.notice(
                NoticeLevel::Success,
                format!(
                    "Blocklists refreshed: {} ranges from {} source(s) in {:.1} s.",
                    refresh.merged_ranges, refresh.fetched_sources, secs
                ),
            );
        } else if refresh.fetched_sources > 0 {
            let first = refresh
                .errors
                .first()
                .map(|e| truncate_chars(e, 80))
                .unwrap_or_default();
            self.notice(
                NoticeLevel::Warning,
                format!(
                    "Blocklist refresh: {} OK, {} failed. {} ranges active. {}",
                    refresh.fetched_sources, refresh.failed_sources, refresh.merged_ranges, first
                ),
            );
        } else {
            let first = refresh
                .errors
                .first()
                .map(|e| truncate_chars(e, 110))
                .unwrap_or_default();
            self.notice(
                NoticeLevel::Error,
                format!(
                    "Blocklist refresh failed. Keeping cached lists ({} ranges). {}",
                    refresh.merged_ranges, first
                ),
            );
        }
        self.apply_blocklist_change(old_fp).await;
    }

    async fn handle_blocklist_imported(
        &mut self,
        result: Result<(BlocklistManager, String, usize), String>,
    ) {
        self.blocklist_importing = false;
        match result {
            Ok((manager, name, ranges)) => {
                let old_fp = self.active_blocklist_fp();
                self.blocklists = manager;
                self.refresh_blocklist_test();
                self.notice(
                    NoticeLevel::Success,
                    format!("Imported blocklist: {name} ({ranges} ranges)."),
                );
                self.apply_blocklist_change(old_fp).await;
            }
            Err(err) => self.notice(
                NoticeLevel::Error,
                format!("Could not import blocklist: {err}"),
            ),
        }
    }

    fn refresh_blocklist_test(&mut self) {
        if let Some(text) = self.blocklist_test_ip.clone() {
            if let Ok(addr) = text.parse::<IpAddr>() {
                self.blocklist_test_blocked = Some(self.blocklists.contains(addr));
                self.blocklist_test_sources = self.blocklists.matching_sources(addr);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Settings, handlers, pickers
    // -----------------------------------------------------------------------

    async fn save_settings_from_ui(&mut self, draft: SettingsUi) {
        let old_hours = self.settings.tracker_refresh_hours;
        let old_start_with_windows = self.settings.start_with_windows;
        match self.settings.apply_settings_ui(&draft) {
            Ok(engine_changed) => {
                // Sync the per-user startup entry only when the choice changed.
                // On failure, roll the option back so the saved settings match
                // what Windows is actually doing.
                let start_with_windows_error = if self.settings.start_with_windows
                    != old_start_with_windows
                {
                    match platform::set_start_with_windows(self.settings.start_with_windows) {
                        Ok(()) => None,
                        Err(err) => {
                            self.settings.start_with_windows = old_start_with_windows;
                            Some(err.to_string())
                        }
                    }
                } else {
                    None
                };
                self.settings_rev = self.settings_rev.wrapping_add(1).max(1);
                self.settings.settings_rev = self.settings_rev;
                self.save_settings_now();
                if self.settings.tracker_refresh_hours != old_hours {
                    self.trackers_next_refresh = if self.settings.tracker_refresh_hours == 0 {
                        None
                    } else {
                        Some(now_unix() + self.settings.tracker_refresh_hours as u64 * 3600)
                    };
                }
                let was_running = self.torrent.is_running();
                if engine_changed {
                    self.apply_engine_config_change().await;
                }
                if let Some(err) = start_with_windows_error {
                    self.notice(
                        NoticeLevel::Error,
                        format!(
                            "Settings saved, but Start with Windows could not be changed: {err}"
                        ),
                    );
                } else if engine_changed {
                    self.notice(
                        NoticeLevel::Success,
                        if self.gate_open && was_running {
                            "Settings saved. Torrent engine restarted."
                        } else if self.gate_open {
                            "Settings saved. Torrent engine started."
                        } else {
                            "Settings saved. Engine changes apply when the VPN gate opens."
                        },
                    );
                } else {
                    self.notice(NoticeLevel::Success, "Settings saved.");
                }
            }
            Err(err) => self.notice(NoticeLevel::Error, err),
        }
    }

    fn set_magnet_handler(&mut self, enabled: bool) {
        let Some(exe) = current_exe() else {
            self.notice(
                NoticeLevel::Error,
                "Could not determine the OxidBit executable path.",
            );
            return;
        };
        if enabled {
            let magnet = platform::register_magnet_protocol(&exe);
            let torrent = platform::register_torrent_file(&exe);
            self.refresh_handlers_registered();
            match (magnet, torrent) {
                (Ok(()), Ok(())) => self.notice(
                    NoticeLevel::Success,
                    "Magnet links and .torrent files now open in OxidBit.",
                ),
                (Err(err), _) => self.notice(
                    NoticeLevel::Error,
                    format!("Could not register magnet links: {err}"),
                ),
                (Ok(()), Err(err)) => self.notice(
                    NoticeLevel::Error,
                    format!("Could not register .torrent files: {err}"),
                ),
            }
        } else {
            let magnet = platform::unregister_magnet_protocol();
            let torrent = platform::unregister_torrent_file();
            self.refresh_handlers_registered();
            if magnet.is_ok() && torrent.is_ok() {
                self.notice(
                    NoticeLevel::Success,
                    "OxidBit handlers for magnet links and .torrent files were removed.",
                );
            } else {
                self.notice(
                    NoticeLevel::Error,
                    "Could not fully unregister OxidBit file handlers.",
                );
            }
        }
        self.settings_rev = self.settings_rev.wrapping_add(1).max(1);
        self.settings.settings_rev = self.settings_rev;
        self.save_settings_now();
    }

    async fn clear_finished(&mut self) {
        if !self.torrent.is_running() {
            self.notice(
                NoticeLevel::Warning,
                "The torrent engine is not running. Wait for it to start before changing the library.",
            );
            return;
        }
        let finished: Vec<usize> = self
            .engine_snapshot
            .torrents
            .iter()
            .filter(|t| t.state == TorrentState::Completed)
            .map(|t| t.id)
            .collect();
        if finished.is_empty() {
            return;
        }
        let mut removed = 0usize;
        let mut stats_changed = false;
        let mut options_changed = false;
        for id in finished {
            let hash = self
                .engine_snapshot
                .torrents
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.info_hash.clone());
            if self.torrent.remove(id, false).await.is_ok() {
                self.library.retain(|t| t.id != id);
                if let Some(hash) = hash {
                    stats_changed |= self.torrent_stats.remove(&hash);
                    options_changed |= self.torrent_options.remove(&hash);
                    self.uploaded_seen.remove(&info_hash_key(&hash));
                }
                removed += 1;
            }
        }
        if stats_changed {
            self.persist_torrent_stats();
        }
        if options_changed {
            self.persist_torrent_options();
        }
        if removed > 0 {
            self.notice(
                NoticeLevel::Info,
                format!("Removed {removed} completed torrents. Files were kept."),
            );
        }
        self.refresh_engine_view().await;
    }

    fn spawn_pick_torrent_file(&self) {
        let tx = self.input_tx.clone();
        tokio::task::spawn_blocking(move || {
            let patterns: &[(&str, &[&str])] = &[("Torrent files", &["torrent"])];
            let picked = platform::pick_file(patterns, "Choose a .torrent file");
            let _ = tx.send(Input::Internal(InternalEvent::PickedTorrentFile(picked)));
        });
    }

    fn spawn_pick_blocklist_file(&self) {
        let tx = self.input_tx.clone();
        tokio::task::spawn_blocking(move || {
            let patterns: &[(&str, &[&str])] = &[
                ("PeerBlock lists (.p2p, .txt, .gz)", &["p2p", "txt", "gz"]),
                ("All files", &["*"]),
            ];
            let picked = platform::pick_file(patterns, "Choose a PeerBlock list file");
            let _ = tx.send(Input::Internal(InternalEvent::PickedBlocklistFile(picked)));
        });
    }

    fn import_blocklist_file(&mut self, path: PathBuf) {
        // Only one import at a time, and no source edits or refresh while the
        // parse runs off-thread, so the manager clone cannot overwrite newer
        // state when it returns.
        if self.blocklist_importing {
            self.notice(
                NoticeLevel::Warning,
                "A blocklist import is already running.",
            );
            return;
        }
        if self.blocklists_refreshing {
            self.notice(
                NoticeLevel::Warning,
                "Wait for the blocklist refresh to finish before importing a file.",
            );
            return;
        }
        self.blocklist_importing = true;
        let mut manager = self.blocklists.clone();
        let tx = self.input_tx.clone();
        tokio::task::spawn_blocking(move || {
            let result = match manager.add_local_file(&path) {
                Ok(src) => Ok((manager, src.name.clone(), src.range_count)),
                Err(err) => Err(err),
            };
            let _ = tx.send(Input::Internal(InternalEvent::BlocklistImported { result }));
        });
    }

    fn spawn_pick_wireguard_conf(&self) {
        let tx = self.input_tx.clone();
        tokio::task::spawn_blocking(move || {
            let patterns: &[(&str, &[&str])] = &[("WireGuard config (.conf)", &["conf"])];
            let picked = platform::pick_file(patterns, "Choose a NordVPN WireGuard .conf file");
            let _ = tx.send(Input::Internal(InternalEvent::PickedWireguardConf(picked)));
        });
    }

    fn spawn_pick_download_dir(&self) {
        let tx = self.input_tx.clone();
        tokio::task::spawn_blocking(move || {
            let picked = platform::pick_folder("Choose the OxidBit download folder");
            let _ = tx.send(Input::Internal(InternalEvent::PickedDownloadDir(picked)));
        });
    }

    async fn handle_internal(&mut self, event: InternalEvent) {
        match event {
            InternalEvent::RssFetched { bodies } => {
                self.rss_polling = false;
                let cfg = crate::automation::AutomationConfig::from_settings(&self.settings);
                let links = self.automation.process_rss_bodies(&cfg, &bodies);
                for link in links.into_iter().take(20) {
                    self.enqueue_raw(&link);
                }
            }
            InternalEvent::GateLocal {
                report,
                epoch,
                mode,
            } => {
                self.handle_local_gate(report, mode, epoch).await;
            }
            InternalEvent::GateFullStarted { epoch, mode } => {
                self.handle_full_started(epoch, mode);
            }
            InternalEvent::GateFull {
                report,
                epoch,
                mode,
            } => {
                self.handle_full_gate(report, epoch, mode).await;
            }
            InternalEvent::BuiltInDone {
                op,
                result,
                summary,
            } => {
                self.handle_builtin_done(op, result, summary).await;
            }
            InternalEvent::TrackersRefreshed { manager, refresh } => {
                self.handle_trackers_refreshed(manager, refresh);
            }
            InternalEvent::BlocklistsRefreshed { manager, refresh } => {
                self.handle_blocklists_refreshed(manager, refresh).await;
            }
            InternalEvent::BlocklistImported { result } => {
                self.handle_blocklist_imported(result).await;
            }
            InternalEvent::PersistenceFailed { label, message } => {
                self.notice(
                    NoticeLevel::Error,
                    format!("Could not save {label}: {message}"),
                );
                self.publish_model();
            }
            InternalEvent::CompletionActionsDone {
                info_hash,
                name,
                report,
            } => {
                self.handle_completion_actions_done(&info_hash, &name, report)
                    .await;
            }
            InternalEvent::AddDone {
                pending_id,
                manager_gen,
                result,
            } => {
                self.handle_add_done(pending_id, manager_gen, result).await;
            }
            InternalEvent::InspectDone {
                pending_id,
                manager_gen,
                result,
            } => {
                self.handle_inspect_done(pending_id, manager_gen, result);
            }
            InternalEvent::BaselineProbe { ip, epoch } => {
                self.handle_baseline_probe(ip, epoch);
            }
            InternalEvent::OwnIpProbe { ip, epoch } => {
                self.handle_own_ip_probe(ip, epoch);
            }
            InternalEvent::UpdateCheckDone { token, result } => {
                match self.updater.finish_check(token, result) {
                    updater::CheckNotice::None => {}
                    updater::CheckNotice::Available { version } => {
                        self.notice(
                            NoticeLevel::Info,
                            format!("OxidBit v{version} is available on GitHub Releases."),
                        );
                        self.publish_model();
                    }
                    updater::CheckNotice::UpToDate { manual } => {
                        if manual {
                            self.notice(
                                NoticeLevel::Success,
                                format!(
                                    "OxidBit is up to date (v{}).",
                                    updater::current_version()
                                ),
                            );
                        }
                        self.publish_model();
                    }
                    updater::CheckNotice::Error { manual, message } => {
                        crate::log::write(
                            "warn",
                            "updater",
                            &format!("Update check failed: {message}"),
                        );
                        if manual {
                            self.notice(
                                NoticeLevel::Error,
                                format!("Update check failed: {message}"),
                            );
                        }
                        self.publish_model();
                    }
                }
            }
            InternalEvent::UpdateDownloadProgress {
                token,
                downloaded,
                total,
            } => {
                self.updater
                    .set_download_progress(token, downloaded, total);
            }
            InternalEvent::UpdateDownloadDone { token, result } => {
                match self.updater.finish_download(token, result) {
                    updater::DownloadNotice::None => {}
                    updater::DownloadNotice::Ready { version } => {
                        self.notice(
                            NoticeLevel::Success,
                            format!(
                                "OxidBit v{version} is ready to install. Open Updates and select Install Update."
                            ),
                        );
                        self.publish_model();
                    }
                    updater::DownloadNotice::Failed { message } => {
                        crate::log::write(
                            "error",
                            "updater",
                            &format!("Update download failed: {message}"),
                        );
                        self.notice(
                            NoticeLevel::Error,
                            format!("Update download failed: {message}"),
                        );
                        self.publish_model();
                    }
                }
            }
            InternalEvent::PickedTorrentFile(Some(path)) => {
                self.enqueue_raw(&path.to_string_lossy());
            }
            InternalEvent::PickedTorrentFile(None) => {}
            InternalEvent::PickedBlocklistFile(Some(path)) => {
                self.import_blocklist_file(path);
            }
            InternalEvent::PickedBlocklistFile(None) => {}
            InternalEvent::PickedWireguardConf(Some(path)) => {
                self.import_wireguard_file(&path);
            }
            InternalEvent::PickedWireguardConf(None) => {}
            InternalEvent::PickedDownloadDir(Some(path)) => {
                if self.settings.download_dir != path {
                    self.settings.download_dir = path;
                    self.settings_rev = self.settings_rev.wrapping_add(1).max(1);
                    self.settings.settings_rev = self.settings_rev;
                    self.save_settings_now();
                    self.apply_engine_config_change().await;
                    self.notice(NoticeLevel::Success, "Download folder updated.");
                }
            }
            InternalEvent::PickedDownloadDir(None) => {}
        }
    }

    async fn graceful_shutdown(&mut self) {
        if self.torrent.is_running() {
            if let Ok(snapshot) = timeout(Duration::from_secs(2), self.torrent.snapshot()).await {
                self.absorb_upload_growth(&snapshot.torrents);
                self.library = snapshot.torrents;
                self.settings.total_downloaded_base = self
                    .settings
                    .total_downloaded_base
                    .saturating_add(snapshot.session.total_downloaded);
                self.settings.total_uploaded_base = self
                    .settings
                    .total_uploaded_base
                    .saturating_add(snapshot.session.total_uploaded);
            }
            if timeout(Duration::from_secs(8), self.torrent.stop())
                .await
                .is_err()
            {
                // Dropping the runtime below still cancels the remaining tasks.
            }
        }
        if let Ok(mut ctrl) = timeout(Duration::from_secs(4), self.builtin.lock()).await {
            let _ = timeout(Duration::from_secs(4), ctrl.disconnect()).await;
        }
        self.settings.pending_inputs = self.pending.iter().map(|p| p.raw.clone()).collect();
        if let Err(err) = self.settings.save(&self.settings_path) {
            crate::log::write(
                "error",
                "persistence",
                &format!("Could not save settings during shutdown: {err}"),
            );
        }
        // Queue the newest in-memory state, then wait for all writes to finish.
        self.persist_file_priorities();
        if self.torrent_stats_dirty {
            self.persist_torrent_stats();
        }
        self.persist_trackers();
        self.persistence.shutdown();
    }

    // -----------------------------------------------------------------------
    // UI model
    // -----------------------------------------------------------------------

    fn build_model(&self) -> UiModel {
        let running = self.torrent.is_running();
        let snap = &self.engine_snapshot;
        let mut torrents: Vec<TorrentUi> = if running {
            snap.torrents.iter().cloned().map(torrent_to_ui).collect()
        } else {
            self.library.iter().cloned().map(held_view).collect()
        };
        apply_saved_upload_totals(&mut torrents, &self.torrent_stats);
        for t in &mut torrents {
            t.label = self.torrent_options.label(&t.info_hash).to_string();
        }

        let (down_bps, up_bps) = self.session_rates();
        let (session_dl, session_ul) = if running {
            (snap.session.total_downloaded, snap.session.total_uploaded)
        } else {
            (0, 0)
        };
        let total_downloaded = self
            .settings
            .total_downloaded_base
            .saturating_add(session_dl);
        let total_uploaded = self.settings.total_uploaded_base.saturating_add(session_ul);

        let mode_ui = self.settings.vpn_mode.to_ui();
        let direct = mode_ui == VpnModeUi::Direct;
        let full_valid = self.valid_full_report();
        let checking = !direct && (self.full_in_flight || full_valid.is_none());

        let mut checks: Vec<VpnCheckUi> = Vec::new();
        if direct {
            checks.push(VpnCheckUi {
                label: "VPN requirement".to_string(),
                ok: Some(true),
                detail: "Off in direct mode. Torrents use the normal internet connection."
                    .to_string(),
            });
        } else if let Some(full) = full_valid {
            checks.extend(full.checks.iter().map(check_to_ui));
        } else {
            if let Some(local) = &self.local_report {
                checks.extend(local.checks.iter().map(check_to_ui));
            }
            if checks.is_empty() {
                checks.push(VpnCheckUi {
                    label: "VPN adapter".to_string(),
                    ok: None,
                    detail: "Waiting for the first local network check…".to_string(),
                });
            }
            let ext_detail = if !self.local_open {
                "Waiting for a usable VPN adapter, route and DNS".to_string()
            } else {
                "Running full exit verification…".to_string()
            };
            for label in [
                "Exit IP sources agree",
                "Exit network belongs to NordVPN",
                "Exit differs from your direct connection",
            ] {
                if !checks.iter().any(|c| c.label == label) {
                    checks.push(VpnCheckUi {
                        label: label.to_string(),
                        ok: None,
                        detail: ext_detail.clone(),
                    });
                }
            }
        }

        let mut blockers: Vec<String> = Vec::new();
        if !direct {
            if !self.local_open {
                if let Some(local) = &self.local_report {
                    for blocker in &local.blockers {
                        push_unique(&mut blockers, blocker.clone());
                    }
                }
            }
            if let Some(full) = full_valid {
                if !full.open {
                    for blocker in &full.blockers {
                        push_unique(&mut blockers, blocker.clone());
                    }
                }
            }
            if blockers.is_empty() && !self.gate_open && !checking {
                blockers.push("VPN verification has not passed yet. Click Refresh VPN.".to_string());
            }
        }

        let adapter = self
            .local_report
            .as_ref()
            .and_then(|r| r.adapter.as_ref())
            .or_else(|| full_valid.and_then(|r| r.adapter.as_ref()));
        let (adapter_name, adapter_ip) = match adapter {
            Some(a) if a.status.eq_ignore_ascii_case("up") && !a.ipv4.is_empty() => {
                (Some(a.name.clone()), Some(a.ipv4.join(", ")))
            }
            _ => (None, None),
        };
        let default_route_via_vpn = self
            .local_report
            .as_ref()
            .map(|r| r.route_via_vpn)
            .unwrap_or(false);

        let builtin_active = self.builtin_status.active;
        let wg_path = self
            .settings
            .wireguard_config_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        let mut wg_summary_text = self
            .wg_summary
            .as_ref()
            .or(self.builtin_status.summary.as_ref())
            .map(wireguard_summary_line);
        if self.builtin_busy {
            wg_summary_text = Some("Connecting built-in WireGuard tunnel…".to_string());
        } else if !builtin_active {
            if let Some(err) = &self.builtin_last_error {
                wg_summary_text = Some(format!("Last error: {}", truncate_chars(err, 150)));
            }
        }

        let exit_ip_ui = full_valid.and_then(|r| r.exit_ip.clone());
        let local_adapter = self.local_report.as_ref().map(report_adapter_usable);
        let (external_ip, external_ip_source) = external_ip_view(
            direct,
            self.gate_open,
            exit_ip_ui.as_deref(),
            local_adapter,
            self.settings.baseline_direct_ip,
            self.own_direct_ip,
        );
        let vpn = VpnUi {
            mode: mode_ui,
            gate_open: self.gate_open,
            checking,
            adapter_name,
            adapter_ip,
            default_route_via_vpn,
            exit_ip: exit_ip_ui,
            exit_org: full_valid.and_then(|r| r.exit_org.clone()),
            exit_country: full_valid.and_then(|r| r.exit_country.clone()),
            exit_asn: full_valid.and_then(|r| r.exit_asn.clone()),
            wireguard_connected: builtin_active,
            wireguard_busy: self.builtin_busy,
            wireguard_config_path: wg_path,
            wireguard_summary: wg_summary_text,
            last_checked_unix: full_valid.map(|r| r.checked_at_unix),
            checks,
            blockers,
            leak_guard_armed: !direct,
            nord_app_installed: self.nord_installed,
            is_admin: self.is_admin,
            external_ip,
            external_ip_source,
        };

        let pending = self
            .pending
            .iter()
            .map(|p| {
                let state = match &p.state {
                    PendingState::Waiting | PendingState::ReadyToAdd(_) => {
                        if self.gate_open && self.torrent.is_running() {
                            "Queued…".to_string()
                        } else if self.gate_open || self.settings.vpn_mode == VpnModeSetting::Direct {
                            "Waiting for engine…".to_string()
                        } else {
                            "Waiting for VPN".to_string()
                        }
                    }
                    PendingState::Inspecting => "Checking safety…".to_string(),
                    PendingState::Adding(_) => "Adding torrent…".to_string(),
                    PendingState::NeedsReview { .. } => "Needs review".to_string(),
                };
                let (needs_review, safety_ui) = match &p.state {
                    PendingState::NeedsReview { safety, .. } => (true, Some(safety.clone())),
                    _ => (false, None),
                };
                PendingUi {
                    id: p.ui_id,
                    label: truncate_chars(&p.info.label, 80),
                    state,
                    error: None,
                    needs_review,
                    safety: safety_ui,
                }
            })
            .collect();

        let listen_status = if self.engine_starting {
            "Starting…".to_string()
        } else if running {
            "Listening".to_string()
        } else if self.last_engine_error.is_some() {
            "Engine error".to_string()
        } else {
            "Stopped".to_string()
        };
        let listen_port = if running && snap.session.listen_port != 0 {
            snap.session.listen_port
        } else {
            self.settings.listen_port
        };
        if running {
            let own_ip = own_peer_external_ip(
                vpn.external_ip.as_deref(),
                direct,
                running,
                self.own_direct_ip,
            );
            for t in &mut torrents {
                let peer = own_peer_ui(own_ip.as_deref(), listen_port, t);
                t.self_peer = Some(peer);
            }
        }
        let session = SessionUi {
            engine_running: running,
            download_bps: down_bps,
            upload_bps: up_bps,
            total_downloaded,
            total_uploaded,
            dht_nodes: if running { snap.session.dht_nodes } else { 0 },
            listen_port,
            workers: self.workers,
            cpu_percent: self.proc_cpu,
            ram_mb: self.proc_ram_mb,
            disk_mb_s: self.io_mb_s,
            port_forwarding: "Not available on NordVPN (shared IP)".to_string(),
            listen_status,
        };

        let magnet_registered = self.magnet_registered;
        let torrent_registered = self.torrent_registered;
        let handlers_registered = magnet_registered && torrent_registered;
        let settings_ui = self.settings.to_settings_ui(handlers_registered);
        let trackers = trackers_ui(
            &self.trackers,
            self.trackers_refreshing,
            self.trackers_next_refresh,
            self.settings.tracker_refresh_hours,
        );
        let blocklist_engine_active = running
            && self.settings.peerblock_enabled
            && !self.blocklists.is_empty()
            && self.blocklists.merged_bytes() > 0
            && self.blocklists.merged_file().is_file();
        let peerblock = blocklists_ui(
            &self.blocklists,
            self.settings.peerblock_enabled,
            blocklist_engine_active,
            if running {
                snap.session.blocked_incoming
            } else {
                0
            },
            if running {
                snap.session.blocked_outgoing
            } else {
                0
            },
            self.blocklists_refreshing,
            self.blocklist_test_ip.clone(),
            self.blocklist_test_blocked,
            &self.blocklist_test_sources,
        );

        UiModel {
            version: env!("CARGO_PKG_VERSION").to_string(),
            vpn,
            torrents,
            pending,
            session,
            speed_history: self.history.iter().cloned().collect(),
            trackers,
            peerblock,
            settings: settings_ui,
            platform: PlatformUi {
                is_admin: self.is_admin,
                magnet_handler_registered: magnet_registered,
                torrent_handler_registered: torrent_registered,
            },
            update: self.updater.ui(),
            notices: self.active_notices(),
            settings_rev: self.settings_rev,
        }
    }
}

fn current_exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// Human-readable single-line status for the `--smoke` diagnostic.
pub fn smoke_summary(model: &UiModel) -> String {
    format!(
        "{} | gate={} checking={} mode={:?} engine={} torrents={} pending={} trackers={} trackers_sources={} peerblock={} block_ranges={} block_sources={} adapter={:?} exit={:?} org={:?} blockers={} checks={} baseline_ready={}",
        timestamp(),
        if model.vpn.gate_open {
            "OPEN"
        } else {
            "CLOSED"
        },
        model.vpn.checking,
        model.vpn.mode,
        model.session.engine_running,
        model.torrents.len(),
        model.pending.len(),
        model.trackers.total_trackers,
        model.trackers.sources.len(),
        if model.peerblock.enabled { "ON" } else { "OFF" },
        model.peerblock.merged_ranges,
        model.peerblock.sources.len(),
        model.vpn.adapter_name,
        model.vpn.exit_ip,
        model.vpn.exit_org,
        model.vpn.blockers.len(),
        model.vpn.checks.len(),
        model
            .vpn
            .checks
            .iter()
            .any(|c| c.label.contains("differs") && c.ok == Some(true)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view(state: TorrentState, progress: f32) -> TorrentView {
        TorrentView {
            id: 7,
            info_hash: "c3b0c44298fc1c149afbf4c8996fb92427ae41e4".to_string(),
            name: "Ubuntu".to_string(),
            category: TorrentCategory::Software,
            state,
            total_bytes: 1000,
            downloaded_bytes: 700,
            uploaded_bytes: 100,
            progress,
            download_bps: 5000,
            upload_bps: 2000,
            seeds: 12,
            peers: 30,
            eta_secs: Some(10),
            ratio: 0.14,
            save_path: "C:\\Downloads".to_string(),
            piece_size: 256,
            total_pieces: 4,
            pieces_have: 3,
            trackers: vec!["udp://a.example:1337/announce".to_string()],
            tracker_details: vec![],
            files: vec![],
            peers_detail: vec![],
            pieces: vec![1, 1, 1, 0],
            error: None,
            added_unix: 100,
            sequential: false,
        }
    }

    #[test]
    fn peer_rows_show_peer_side_rates_totals_completion_and_role() {
        let mut view = sample_view(TorrentState::Downloading, 0.4);
        view.peers_detail = vec![PeerView {
            address: "203.0.113.5:6881".into(),
            client: Some("Test client".into()),
            country: None,
            // Engine counters from our side: we fetched 111 B/s from the peer,
            // sent it 222 B/s, downloaded 123 B and uploaded 456 B.
            download_bps: 111,
            upload_bps: 222,
            downloaded: 123,
            uploaded: 456,
            progress: Some(0.625),
            is_seed: Some(false),
        }];
        let ui = torrent_to_ui(view);
        let peer = &ui.peers_detail[0];
        assert_eq!(peer.client.as_deref(), Some("Test client"));
        // Remote rows show the peer's own side: its download is our upload,
        // and its upload is our download.
        assert_eq!(peer.download_bps, 222);
        assert_eq!(peer.upload_bps, 111);
        assert_eq!(peer.downloaded, 456);
        assert_eq!(peer.uploaded, 123);
        assert_eq!(peer.progress, Some(0.625));
        assert_eq!(peer.is_seed, Some(false));
    }

    #[test]
    fn tracker_details_and_health_map_through_to_ui() {
        let mut view = sample_view(TorrentState::Downloading, 0.4);
        view.tracker_details = vec![
            TrackerView {
                url: "udp://a.example:1337/announce".into(),
                state: TrackerStateView::Working,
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
            TrackerView {
                url: "https://b.example/announce".into(),
                state: TrackerStateView::Error,
                last_attempt_unix: Some(105),
                next_announce_unix: Some(115),
                last_error: Some("HTTP 503 Service Unavailable".into()),
                ..Default::default()
            },
            TrackerView {
                url: "http://c.example/announce".into(),
                state: TrackerStateView::Announcing,
                last_attempt_unix: Some(110),
                ..Default::default()
            },
            TrackerView {
                url: "http://d.example/announce".into(),
                state: TrackerStateView::Idle,
                ..Default::default()
            },
        ];
        let ui = torrent_to_ui(view);
        assert_eq!(ui.tracker_details.len(), 4);
        let working = &ui.tracker_details[0];
        assert_eq!(working.url, "udp://a.example:1337/announce");
        assert_eq!(working.status, TrackerStatusUi::Working);
        assert_eq!(working.last_attempt_unix, Some(100));
        assert_eq!(working.last_success_unix, Some(101));
        assert_eq!(working.next_announce_unix, Some(191));
        assert_eq!(working.interval_secs, Some(90));
        assert_eq!(working.seeds, Some(12));
        assert_eq!(working.peers, Some(4));
        assert_eq!(working.downloaded, Some(77));
        assert_eq!(working.peers_returned, Some(50));
        assert_eq!(working.last_error, None);
        let error = &ui.tracker_details[1];
        assert_eq!(error.status, TrackerStatusUi::Error);
        assert_eq!(error.next_announce_unix, Some(115));
        assert_eq!(
            error.last_error.as_deref(),
            Some("HTTP 503 Service Unavailable")
        );
        assert_eq!(ui.tracker_details[2].status, TrackerStatusUi::Announcing);
        assert_eq!(ui.tracker_details[3].status, TrackerStatusUi::Idle);
    }

    #[test]
    fn held_view_pauses_active_torrents_and_zeroes_live_values() {
        let mut view = sample_view(TorrentState::Downloading, 0.7);
        view.tracker_details = vec![TrackerView {
            url: "udp://a.example:1337/announce".into(),
            state: TrackerStateView::Working,
            last_attempt_unix: Some(100),
            last_success_unix: Some(101),
            next_announce_unix: Some(191),
            interval_secs: Some(90),
            seeds: Some(12),
            peers: Some(4),
            downloaded: Some(77),
            peers_returned: Some(50),
            last_error: Some("old error".into()),
        }];
        let ui = held_view(view);
        assert_eq!(ui.state, TorrentStateUi::Paused);
        assert_eq!(ui.download_bps, 0);
        assert_eq!(ui.upload_bps, 0);
        assert_eq!(ui.seeds, 0);
        assert_eq!(ui.peers, 0);
        assert_eq!(ui.eta_secs, None);
        assert_eq!(ui.info_hash, "c3b0c44298fc1c149afbf4c8996fb92427ae41e4");
        assert_eq!(ui.pieces, vec![1, 1, 1, 0]);
        assert_eq!(ui.tracker_details.len(), 1);
        let tracker = &ui.tracker_details[0];
        assert_eq!(tracker.url, "udp://a.example:1337/announce");
        assert_eq!(tracker.status, TrackerStatusUi::Idle);
        assert_eq!(tracker.seeds, None);
        assert_eq!(tracker.peers, None);
        assert_eq!(tracker.peers_returned, None);
        assert_eq!(tracker.last_success_unix, None);
        assert_eq!(tracker.next_announce_unix, None);
        assert_eq!(tracker.last_error, None);

        let complete = held_view(sample_view(TorrentState::Seeding, 1.0));
        assert_eq!(complete.state, TorrentStateUi::Completed);

        let paused = held_view(sample_view(TorrentState::Paused, 0.5));
        assert_eq!(paused.state, TorrentStateUi::Paused);
        let failed = held_view(sample_view(TorrentState::Error, 0.5));
        assert_eq!(failed.state, TorrentStateUi::Error);
    }

    #[test]
    fn check_status_mapping_is_honest() {
        let pass = GateCheck::new("a", "A", CheckStatus::Pass, "");
        let fail = GateCheck::new("b", "B", CheckStatus::Fail, "");
        let warn = GateCheck::new("c", "C", CheckStatus::Warn, "");
        assert_eq!(check_to_ui(&pass).ok, Some(true));
        assert_eq!(check_to_ui(&fail).ok, Some(false));
        assert_eq!(check_to_ui(&warn).ok, None);
    }

    #[test]
    fn external_ip_view_only_shows_verified_ips() {
        let direct: IpAddr = "73.187.11.109".parse().unwrap();
        let (ip, source) = external_ip_view(
            false,
            true,
            Some("186.247.175.112"),
            Some(true),
            Some(direct),
            None,
        );
        assert_eq!(ip.as_deref(), Some("186.247.175.112"));
        assert_eq!(source, ExternalIpSourceUi::Vpn);

        // Gate open but no verified exit IP yet: never fall back to the direct IP.
        let (ip, source) = external_ip_view(false, true, None, Some(false), Some(direct), None);
        assert!(ip.is_none());
        assert_eq!(source, ExternalIpSourceUi::Unknown);

        // Gate closed, local check confirmed no usable VPN adapter: the direct
        // public IP is safe to show.
        let (ip, source) = external_ip_view(false, false, None, Some(false), Some(direct), None);
        assert_eq!(ip.as_deref(), Some("73.187.11.109"));
        assert_eq!(source, ExternalIpSourceUi::Direct);

        // Gate closed but a VPN adapter exists: do not show the old direct IP.
        let (ip, source) = external_ip_view(
            false,
            false,
            Some("186.247.175.112"),
            Some(true),
            Some(direct),
            None,
        );
        assert!(ip.is_none());
        assert_eq!(source, ExternalIpSourceUi::Unknown);

        let (ip, source) = external_ip_view(false, false, None, Some(false), None, None);
        assert!(ip.is_none());
        assert_eq!(source, ExternalIpSourceUi::Unknown);

        // Before the first local check the adapter state is unknown: never
        // show the saved direct IP while NordVPN may already be connected.
        let (ip, source) = external_ip_view(false, false, None, None, Some(direct), None);
        assert!(ip.is_none());
        assert_eq!(source, ExternalIpSourceUi::Unknown);

        // Blank exit text is treated as unknown.
        let (ip, source) =
            external_ip_view(false, true, Some("   "), Some(false), Some(direct), None);
        assert!(ip.is_none());
        assert_eq!(source, ExternalIpSourceUi::Unknown);

        // Direct mode shows the public IP from the direct-mode probe.
        let (ip, source) = external_ip_view(true, true, None, Some(false), None, Some(direct));
        assert_eq!(ip.as_deref(), Some("73.187.11.109"));
        assert_eq!(source, ExternalIpSourceUi::Direct);

        // Direct mode with no probe result yet stays unknown, and never shows
        // a VPN exit IP even if an old report is still around.
        let (ip, source) = external_ip_view(
            true,
            true,
            Some("186.247.175.112"),
            Some(true),
            Some(direct),
            None,
        );
        assert!(ip.is_none());
        assert_eq!(source, ExternalIpSourceUi::Unknown);
    }

    fn next_test_version() -> String {
        let mut parts = updater::parse_version(updater::current_version())
            .expect("crate version must be major.minor.patch");
        parts[2] += 1;
        format!("{}.{}.{}", parts[0], parts[1], parts[2])
    }

    fn test_release_json() -> String {
        let version = next_test_version();
        format!(
            r#"{{
                "tag_name": "v{version}",
                "html_url": "https://github.com/Co2Noss/oxidbit/releases/tag/v{version}",
                "body": "Release notes",
                "published_at": "2026-12-27T00:00:00Z",
                "assets": [{{
                    "name": "OxidBit-Setup-{version}.exe",
                    "browser_download_url": "https://github.com/Co2Noss/oxidbit/releases/download/v{version}/OxidBit-Setup-{version}.exe",
                    "size": 12345678,
                    "digest": "sha256:9f7d203d2e9d47df255d63188d247ec305d7f3f9d40b9f1270574978cee3d1dd"
                }}]
            }}"#
        )
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn update_events_update_model_and_download_ready_state() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let mut backend = test_backend(root.path(), manager.clone());
        let next = next_test_version();
        let outcome = updater::parse_release_json(&test_release_json(), updater::current_version())
            .expect("sample release must parse");
        let token = backend.updater.begin_check(true).expect("check starts");
        backend
            .handle_internal(InternalEvent::UpdateCheckDone {
                token,
                result: Ok(outcome),
            })
            .await;
        let update = backend.build_model().update;
        assert_eq!(update.status, oxidbit_gui::UpdateStatusUi::Available);
        assert_eq!(update.latest_version.as_deref(), Some(next.as_str()));
        assert!(update.can_download());
        assert!(backend
            .active_notices()
            .iter()
            .any(|n| n.message.contains(&format!("OxidBit v{next} is available"))));

        // Simulate the async download finishing with a valid MZ file.
        let job = backend.updater.begin_download().expect("download starts");
        let installer = root.path().join(format!("OxidBit-Setup-{next}.exe"));
        std::fs::write(&installer, b"MZ fake installer").unwrap();
        backend
            .handle_internal(InternalEvent::UpdateDownloadProgress {
                token: job.token,
                downloaded: 6_172_839,
                total: Some(12_345_678),
            })
            .await;
        let downloading = backend.updater.ui();
        assert_eq!(downloading.status, oxidbit_gui::UpdateStatusUi::Downloading);
        assert!((downloading.progress - 0.5).abs() < 0.001);
        backend
            .handle_internal(InternalEvent::UpdateDownloadDone {
                token: job.token,
                result: Ok(installer),
            })
            .await;
        let update = backend.build_model().update;
        assert_eq!(update.status, oxidbit_gui::UpdateStatusUi::ReadyToInstall);
        assert!(update.installer_ready);
        assert!(update.can_install());
        assert!(!backend.updater.ui().exit_requested);

        // Install without a valid path handled elsewhere; a stale done event
        // must not change the ready state.
        backend
            .handle_internal(InternalEvent::UpdateDownloadDone {
                token: job.token,
                result: Err("late".into()),
            })
            .await;
        assert_eq!(
            backend.build_model().update.status,
            oxidbit_gui::UpdateStatusUi::ReadyToInstall
        );
        manager.stop().await;
    }

    #[tokio::test]
    async fn install_update_without_download_reports_error_without_spawning() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let mut backend = test_backend(root.path(), manager.clone());
        backend.handle_ui(UiAction::InstallUpdate).await;
        assert!(backend
            .active_notices()
            .iter()
            .any(|n| n.level == NoticeLevel::Error && n.message.contains("Could not install")));
        assert!(!backend.updater.ui().exit_requested);
        manager.stop().await;
    }

    #[test]
    fn own_peer_row_uses_verified_address_listen_port_and_country() {
        let t = TorrentUi {
            download_bps: 1234,
            upload_bps: 99,
            downloaded_bytes: 5000,
            uploaded_bytes: 700,
            progress: 0.4,
            ..Default::default()
        };
        let expected_client = format!("OxidBit {}", env!("CARGO_PKG_VERSION"));

        let peer = own_peer_ui(Some("8.8.8.8"), 51413, &t);
        assert_eq!(peer.address, "8.8.8.8:51413");
        assert_eq!(peer.client.as_deref(), Some(expected_client.as_str()));
        assert_eq!(
            peer.country,
            Some(PeerCountryUi {
                code: "US".to_owned(),
                name: "United States".to_owned(),
            })
        );
        assert_eq!(peer.download_bps, 1234);
        assert_eq!(peer.upload_bps, 99);
        assert_eq!(peer.downloaded, 5000);
        assert_eq!(peer.uploaded, 700);
        assert_eq!(peer.progress, Some(0.4));
        assert_eq!(peer.is_seed, None);

        // IPv6 exit addresses use bracket notation.
        let peer = own_peer_ui(Some(" 2001:4860:4860::8888 "), 6881, &t);
        assert_eq!(peer.address, "[2001:4860:4860::8888]:6881");
        assert_eq!(peer.country.as_ref().map(|c| c.code.as_str()), Some("CA"));

        // Without a verified external IP the row is local and has no flag.
        for ip in [None, Some("   ")] {
            let peer = own_peer_ui(ip, 51413, &t);
            assert_eq!(peer.address, "127.0.0.1:51413");
            assert_eq!(peer.country, None);
        }
    }

    #[test]
    fn own_row_ip_prefers_verified_vpn_exit_and_falls_back_in_direct_mode() {
        let direct_ip: IpAddr = "73.187.11.109".parse().unwrap();
        assert_eq!(
            own_peer_external_ip(Some(" 186.247.175.112 "), false, true, Some(direct_ip)),
            Some("186.247.175.112".to_owned())
        );
        // VPN modes never fall back to the direct public IP.
        assert_eq!(own_peer_external_ip(None, false, true, Some(direct_ip)), None);
        assert_eq!(
            own_peer_external_ip(None, true, true, Some(direct_ip)),
            Some("73.187.11.109".to_owned())
        );
        // Direct fallback only applies while the engine is running.
        assert_eq!(own_peer_external_ip(None, true, false, Some(direct_ip)), None);
        assert_eq!(own_peer_external_ip(Some("   "), true, true, None), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn own_ip_probe_updates_direct_mode_row_only_for_current_epoch() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let mut backend = test_backend(root.path(), manager.clone());
        let epoch = backend.current_epoch();
        let ip: IpAddr = "8.8.8.8".parse().unwrap();

        backend.own_ip_probe_in_flight = true;
        backend.handle_own_ip_probe(Some(ip), epoch);
        assert_eq!(backend.own_direct_ip, Some(ip));
        assert!(!backend.own_ip_probe_in_flight);
        let model = backend.build_model();
        assert_eq!(model.vpn.external_ip.as_deref(), Some("8.8.8.8"));
        assert_eq!(model.vpn.external_ip_source, ExternalIpSourceUi::Direct);

        // A stale epoch result is ignored.
        backend.own_direct_ip = None;
        backend.handle_own_ip_probe(Some(ip), epoch + 1);
        assert_eq!(backend.own_direct_ip, None);

        // VPN modes do not use the direct probe result.
        backend.settings.vpn_mode = VpnModeSetting::NordApp;
        backend.handle_own_ip_probe(Some(ip), epoch);
        assert_eq!(backend.own_direct_ip, None);
        manager.stop().await;
    }

    fn pending_entry(id: u64, raw: &str) -> PendingEntry {
        let (source, info) = parse_add_input(raw).unwrap();
        PendingEntry {
            ui_id: id,
            raw: raw.to_string(),
            source,
            info,
            state: PendingState::Waiting,
        }
    }

    #[tokio::test]
    async fn safety_review_holds_risky_torrent_until_user_approves() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let mut backend = test_backend(root.path(), manager.clone());
        let name = "Show.S01E01.1080p.WEB.h264-GROUP.zip";
        let bytes = minimal_torrent(name);
        let file_path = root
            .path()
            .join("Show.S01E01.1080p.WEB.h264-GROUP.torrent");
        std::fs::write(&file_path, &bytes).unwrap();
        backend.enqueue_lines(&file_path.display().to_string());
        assert_eq!(backend.pending.len(), 1);
        let id = backend.pending[0].ui_id;
        let summary = oxidbit_torrent::parse_torrent_summary(&bytes).unwrap();
        // A stale result from an older engine generation must not disturb the
        // current inspection task or its state.
        let stale = InspectedTorrent {
            summary: summary.clone(),
            torrent_bytes: bytes.clone(),
        };
        backend.pending[0].state = PendingState::Inspecting;
        backend.handle_inspect_done(id, 0, Ok(stale));
        assert!(matches!(backend.pending[0].state, PendingState::Inspecting));

        let inspected = InspectedTorrent {
            summary,
            torrent_bytes: bytes,
        };
        backend.handle_inspect_done(id, 1, Ok(inspected));
        let PendingState::NeedsReview { safety: report, .. } = &backend.pending[0].state else {
            panic!("held torrent must have a safety report");
        };
        assert!(
            report.findings.iter().any(|f| f.contains("Archive or disk image")),
            "findings: {:?}",
            report.findings
        );

        let model = backend.build_model();
        let pending = &model.pending[0];
        assert!(pending.needs_review);
        assert_eq!(pending.state, "Needs review");
        let safety = pending.safety.as_ref().expect("safety UI");
        assert!(safety.origin.contains("Local file"));
        assert!(safety.files.iter().any(|f| f.contains(name)));

        backend.approve_pending(id);
        assert!(matches!(backend.pending[0].state, PendingState::Adding(_)));
        let mut added = false;
        for _ in 0..80 {
            if let Ok(snapshot) = timeout(Duration::from_millis(250), manager.snapshot()).await {
                if snapshot.torrents.iter().any(|t| t.name == name) {
                    added = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(added, "approved torrent should be added from cached metadata");
        manager.stop().await;
    }

    #[tokio::test]
    async fn take_pending_entry_aborts_resolving_task() {
        let raw = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
        let mut pending = vec![pending_entry(1, raw), pending_entry(2, raw)];
        let task = tokio::spawn(async { std::future::pending::<()>().await });
        let mut aborts = HashMap::new();
        aborts.insert(1, task.abort_handle());

        let removed = take_pending_entry(&mut pending, &mut aborts, 1).unwrap();
        assert_eq!(removed.ui_id, 1);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].ui_id, 2);
        assert!(!aborts.contains_key(&1));
        assert!(task.await.unwrap_err().is_cancelled());

        // Removing an id that is already gone is a harmless no-op.
        assert!(take_pending_entry(&mut pending, &mut aborts, 1).is_none());
        assert_eq!(pending.len(), 1);
    }

    const TEST_MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn completion_move_with_extract_error_still_removes_moved_torrent() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        manager.stop().await;
        let mut backend = test_backend(root.path(), manager);
        backend
            .torrent_options
            .set_label("def456", "Archive".to_string());
        let mut view = sample_view(TorrentState::Seeding, 1.0);
        view.info_hash = "def456".to_string();
        backend.library.push(view);
        let report = crate::completion::CompletionReport {
            moved_to: Some(root.path().join("completed")),
            moved_entries: vec!["data.tar.gz".to_string()],
            errors: vec!["Cannot extract 'data.tar.gz': bad archive".to_string()],
            ..Default::default()
        };
        backend
            .handle_completion_actions_done("def456", "Archive", report)
            .await;
        assert!(backend.library.is_empty());
        assert!(backend.cancel_hashes.iter().any(|h| h == "def456"));
        assert!(backend.torrent_options.get("def456").is_none());
        assert!(backend.notices.iter().any(|(n, _)| {
            n.message.contains("Archive") && n.message.contains("Cannot extract")
        }));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn completion_move_while_engine_stopped_queues_removal_for_next_start() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        manager.stop().await;
        let mut backend = test_backend(root.path(), manager);
        backend
            .torrent_options
            .set_label("abc123", "Linux".to_string());
        let mut view = sample_view(TorrentState::Seeding, 1.0);
        view.info_hash = "abc123".to_string();
        backend.library.push(view);
        let report = crate::completion::CompletionReport {
            moved_to: Some(root.path().join("completed")),
            moved_entries: vec!["data".to_string()],
            ..Default::default()
        };
        backend
            .handle_completion_actions_done("abc123", "Linux ISO", report)
            .await;
        assert!(backend.library.is_empty());
        assert!(backend.cancel_hashes.iter().any(|h| h == "abc123"));
        assert!(backend.torrent_options.get("abc123").is_none());
        assert!(backend
            .notices
            .iter()
            .any(|(n, _)| n.message.contains("Linux ISO")));
    }

    #[test]
    fn torrent_options_store_keeps_labels_and_sequential_and_prunes_empty_entries() {
        let mut store = TorrentOptionsStore::default();
        let hash = "ABCDEF0123456789";
        assert!(store.set_label(hash, "Linux".to_string()));
        assert!(!store.set_label("abcdef0123456789", "Linux".to_string()));
        assert_eq!(store.label("abcdef0123456789"), "Linux");
        assert!(store.set_sequential(hash, true));
        assert!(store.get(hash).is_some_and(|entry| entry.sequential));
        assert!(store.set_label(hash, String::new()));
        assert!(store.get(hash).is_some_and(|entry| entry.sequential && entry.label.is_empty()));
        assert!(store.set_sequential(hash, false));
        assert!(store.get(hash).is_none());
        let json = String::from_utf8(store.to_json().unwrap()).unwrap();
        let reloaded: TorrentOptionsStore = serde_json::from_str(&json).unwrap();
        assert!(reloaded.get(hash).is_none());
    }

    fn minimal_torrent(name: &str) -> Vec<u8> {
        format!(
            "d4:infod6:lengthi4e4:name{}:{}12:piece lengthi16384e6:pieces20:{}ee",
            name.len(),
            name,
            "a".repeat(20)
        )
        .into_bytes()
    }

    async fn test_manager(root: &Path) -> TorrentManager {
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.join("downloads"),
            state_dir: root.join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        manager
    }

    fn test_backend(root: &Path, manager: TorrentManager) -> Backend {
        let settings = PersistedSettings {
            download_dir: root.join("downloads"),
            tracker_refresh_hours: 0,
            peerblock_enabled: false,
            ..PersistedSettings::default()
        };
        let engine_snapshot = stopped_snapshot(&settings);
        let gate_shared = GateShared::new(settings.gate_config());
        gate_shared.set_local_ok(true);
        let (input_tx, _input_rx) = mpsc::unbounded_channel();
        let persistence = PersistenceWriter::spawn(input_tx.clone());
        Backend {
            settings_path: root.join("settings.json"),
            trackers_path: root.join("trackers.json"),
            file_priorities_path: root.join("file-priorities.json"),
            file_priorities: FilePriorityStore::load(&root.join("file-priorities.json")),
            torrent_options_path: root.join("torrent-options.json"),
            torrent_options: TorrentOptionsStore::load(&root.join("torrent-options.json")),
            torrent_stats_path: root.join("torrent-stats.json"),
            torrent_stats: TorrentStatsStore::load(&root.join("torrent-stats.json")),
            torrent_stats_dirty: false,
            last_torrent_stats_save: None,
            uploaded_seen: HashMap::new(),
            settings,
            settings_rev: 1,
            pending: Vec::new(),
            next_pending_id: 100,
            add_aborts: HashMap::new(),
            recent_adds: HashMap::new(),
            cancel_hashes: Vec::new(),
            completion_prev: HashMap::new(),
            completion_pending: HashSet::new(),
            completion_initialized: false,
            torrent: manager,
            manager_gen: 1,
            library: Vec::new(),
            engine_snapshot,
            last_detail_refresh: Instant::now(),
            pending_full_snapshot: true,
            last_engine_error: None,
            trackers: TrackerManager::new(),
            trackers_refreshing: false,
            trackers_next_refresh: None,
            blocklists: BlocklistManager::load(root.join("blocklists")),
            blocklists_http: Client::new(),
            blocklists_refreshing: false,
            blocklist_importing: false,
            blocklist_test_ip: None,
            blocklist_test_blocked: None,
            blocklist_test_sources: Vec::new(),
            builtin: Arc::new(tokio::sync::Mutex::new(BuiltInController::new())),
            builtin_status: BuiltInStatus::default(),
            builtin_busy: false,
            builtin_last_error: None,
            builtin_pending_disconnect: false,
            wg_summary: None,
            http: Client::new(),
            updater: updater::Updater::new(),
            input_tx,
            persistence,
            model_tx: None,
            last_published_model: None,
            gate_shared,
            local_open: true,
            local_report: None,
            full_report: None,
            full_epoch: None,
            full_mode: None,
            full_in_flight: false,
            gate_open: true,
            engine_attempted_epoch: None,
            engine_starting: false,
            baseline_probe_in_flight: false,
            baseline_next_probe: Instant::now(),
            own_ip_probe_in_flight: false,
            own_ip_next_probe: Instant::now(),
            own_direct_ip: None,
            notices: Vec::new(),
            notice_seq: 0,
            history: VecDeque::new(),
            last_history_push: Instant::now(),
            last_publish: Instant::now(),
            automation: crate::automation::AutomationState::new(),
            automation_started: Instant::now(),
            last_watch_scan: None,
            last_rss_poll: None,
            rss_polling: false,
            last_queue_enforce: None,
            magnet_registered: false,
            torrent_registered: false,
            nord_installed: false,
            is_admin: false,
            workers: 2,
            sys: sysinfo::System::new(),
            pid: None,
            proc_cpu: 0.0,
            proc_ram_mb: 0.0,
            io_mb_s: 0.0,
            last_sys_refresh: Instant::now(),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancelled_pending_add_races_only_roll_back_its_own_torrent() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let existing = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("test")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        assert!(existing.was_added);
        let mut backend = test_backend(root.path(), manager.clone());

        // Cancel handled before a duplicate add finishes: the pre-existing
        // torrent must stay in the library.
        backend.pending.push(pending_entry(1, TEST_MAGNET));
        assert!(backend.remove_pending(1).await);
        backend
            .handle_add_done(
                1,
                1,
                Ok(AddOutcome {
                    id: existing.id,
                    was_added: false,
                    info_hash: existing.info_hash.clone(),
                }),
            )
            .await;
        assert!(
            manager
                .snapshot()
                .await
                .torrents
                .iter()
                .any(|t| t.id == existing.id)
        );

        // Cancel that arrives after the duplicate AddDone was handled (a stale
        // row) must be a no-op and must not delete the existing torrent.
        backend.pending.push(pending_entry(2, TEST_MAGNET));
        backend
            .handle_add_done(
                2,
                1,
                Ok(AddOutcome {
                    id: existing.id,
                    was_added: false,
                    info_hash: existing.info_hash.clone(),
                }),
            )
            .await;
        assert!(!backend.remove_pending(2).await);
        assert!(
            manager
                .snapshot()
                .await
                .torrents
                .iter()
                .any(|t| t.id == existing.id)
        );

        // A new add that finishes after its pending row was removed is rolled
        // back on the orphan path.
        let fresh = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("fresh")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        assert!(fresh.was_added);
        backend.pending.push(pending_entry(3, TEST_MAGNET));
        assert!(backend.remove_pending(3).await);
        backend.handle_add_done(3, 1, Ok(fresh.clone())).await;
        let snap = manager.snapshot().await;
        assert!(
            snap.torrents.iter().all(|t| t.id != fresh.id),
            "cancelled new add must be rolled back"
        );
        assert!(snap.torrents.iter().any(|t| t.id == existing.id));

        // A stale cancel after the new add was accepted removes that torrent.
        let later = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("later")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        assert!(later.was_added);
        backend.pending.push(pending_entry(4, TEST_MAGNET));
        backend.handle_add_done(4, 1, Ok(later.clone())).await;
        assert!(
            manager
                .snapshot()
                .await
                .torrents
                .iter()
                .any(|t| t.id == later.id)
        );
        assert!(backend.remove_pending(4).await);
        let snap = manager.snapshot().await;
        assert!(snap.torrents.iter().all(|t| t.id != later.id));
        assert!(snap.torrents.iter().any(|t| t.id == existing.id));

        // Cancel while the engine is stopped queues the hash, and the restored
        // torrent is removed after the next engine start.
        let stopped = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("gone")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        assert!(stopped.was_added);
        backend.pending.push(pending_entry(5, TEST_MAGNET));
        backend.handle_add_done(5, 1, Ok(stopped.clone())).await;
        manager.stop().await;
        assert!(backend.remove_pending(5).await);
        assert_eq!(backend.cancel_hashes, vec![stopped.info_hash.clone()]);
        manager.start().await.unwrap();
        backend.apply_cancel_hashes().await;
        let snap = manager.snapshot().await;
        assert!(
            snap.torrents.iter().all(|t| t.id != stopped.id),
            "restored cancelled torrent must be removed"
        );
        assert!(snap.torrents.iter().any(|t| t.id == existing.id));
        assert!(backend.cancel_hashes.is_empty());
        manager.stop().await;
    }

    #[tokio::test]
    async fn reannounce_trackers_without_running_engine_warns() {
        let root = tempfile::tempdir().unwrap();
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            ..Default::default()
        });
        let mut backend = test_backend(root.path(), manager);
        let expected = backend.engine_starting_notice();
        backend
            .handle_ui(UiAction::ReannounceTrackers {
                ids: vec![7],
                tracker: Some("udp://a.example:1337/announce".into()),
            })
            .await;
        let notices = backend.active_notices();
        assert!(
            notices.iter().any(|notice| notice.level == NoticeLevel::Warning
                && notice.message == expected),
            "stopped engine must explain why reannounce failed: {notices:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reannounce_trackers_with_no_active_trackers_warns() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let added = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("no-trackers")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut backend = test_backend(root.path(), manager.clone());
        backend
            .handle_ui(UiAction::ReannounceTrackers {
                ids: vec![added.id],
                tracker: None,
            })
            .await;
        let notices = backend.active_notices();
        assert!(
            notices.iter().any(|notice| notice.level == NoticeLevel::Warning
                && notice.message.contains("No active tracker announces")),
            "torrent without active trackers must warn: {notices:?}"
        );
        manager.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pause_resume_and_remove_many_apply_to_each_selected_torrent() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let first = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("first")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let second = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("second")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let ids = vec![first.id, second.id];
        let mut backend = test_backend(root.path(), manager.clone());

        backend.handle_ui(UiAction::PauseMany(ids.clone())).await;
        let mut paused = false;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if ids.iter().all(|id| {
                snap.torrents
                    .iter()
                    .find(|t| t.id == *id)
                    .is_some_and(|t| matches!(t.state, TorrentState::Paused | TorrentState::Completed))
            }) {
                paused = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(paused, "PauseMany must pause every selected torrent");

        backend.handle_ui(UiAction::ResumeMany(ids.clone())).await;
        let mut resumed = false;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if ids.iter().all(|id| {
                snap.torrents
                    .iter()
                    .find(|t| t.id == *id)
                    .is_some_and(|t| {
                        !matches!(t.state, TorrentState::Paused | TorrentState::Completed)
                    })
            }) {
                resumed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(resumed, "ResumeMany must resume every selected torrent");

        backend
            .handle_ui(UiAction::RemoveMany {
                ids: ids.clone(),
                delete_files: false,
            })
            .await;
        let snap = manager.snapshot().await;
        assert!(
            snap.torrents.iter().all(|t| !ids.contains(&t.id)),
            "RemoveMany must remove every selected torrent"
        );
        manager.stop().await;
    }

    #[test]
    fn trackers_ui_maps_statuses_and_counts() {
        let manager = TrackerManager::new();
        let ui = trackers_ui(&manager, false, None, 6);
        assert_eq!(ui.sources.len(), 7);
        assert_eq!(ui.auto_refresh_hours, 6);
        assert_eq!(ui.total_trackers, 0);
        assert!(
            ui.sources
                .iter()
                .any(|s| s.enabled && s.status == "Not fetched")
        );
        assert!(
            ui.sources
                .iter()
                .any(|s| !s.enabled && s.status == "Disabled")
        );
    }

    #[test]
    fn file_priority_store_round_trips_and_ignores_bad_json() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nested").join("file-priorities.json");
        let mut store = FilePriorityStore::default();
        let levels = vec![
            FilePriority::DoNotDownload,
            FilePriority::VeryLow,
            FilePriority::Highest,
        ];
        store.set("ABCDEF0123", levels.clone());
        assert_eq!(store.get("abcdef0123"), Some(&levels));
        assert_eq!(store.get("ABCDEF0123"), Some(&levels));
        store.save(&path).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"abcdef0123\""), "{text}");
        assert!(text.contains("\"do_not_download\""), "{text}");
        assert!(text.contains("\"highest\""), "{text}");
        let mut loaded = FilePriorityStore::load(&path);
        assert_eq!(loaded.get("abcdef0123"), Some(&levels));
        assert!(loaded.remove("ABCDEF0123"));
        assert!(!loaded.remove("abcdef0123"));
        assert!(loaded.get("abcdef0123").is_none());
        assert!(loaded.torrents.is_empty());

        // Corrupt or missing files fall back to an empty store instead of crashing.
        std::fs::write(&path, "{not json").unwrap();
        assert!(FilePriorityStore::load(&path).torrents.is_empty());
        assert!(FilePriorityStore::load(&root.path().join("missing.json"))
            .torrents
            .is_empty());
    }

    #[test]
    fn ui_file_priorities_map_both_ways() {
        for priority in FilePriority::ALL {
            let ui = file_priority_to_ui(priority);
            assert_eq!(file_priority_from_ui(ui), priority);
            assert_eq!(ui.label(), priority.label());
        }
        for priority in FilePriorityUi::ALL {
            assert_eq!(file_priority_to_ui(file_priority_from_ui(priority)), priority);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn set_file_priority_persists_and_applies_after_engine_restart() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let added = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("priority-test")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut backend = test_backend(root.path(), manager.clone());
        backend.refresh_engine_view().await;
        assert_eq!(
            backend
                .library
                .iter()
                .find(|t| t.id == added.id)
                .unwrap()
                .files[0]
                .priority,
            FilePriority::Normal
        );

        // Selecting a real level stores it and updates the engine view.
        backend
            .handle_ui(UiAction::SetFilePriority {
                id: added.id,
                file_index: 0,
                priority: FilePriorityUi::High,
            })
            .await;
        let snap = manager.snapshot().await;
        let view = snap.torrents.iter().find(|t| t.id == added.id).unwrap();
        assert_eq!(view.files[0].priority, FilePriority::High);
        assert!(view.files[0].included);
        assert_eq!(
            backend.file_priorities.get(&added.info_hash),
            Some(&vec![FilePriority::High])
        );
        backend.flush_persistence();
        let saved = FilePriorityStore::load(&backend.file_priorities_path);
        assert_eq!(saved.get(&added.info_hash), Some(&vec![FilePriority::High]));
        assert!(backend
            .active_notices()
            .iter()
            .all(|n| n.level != NoticeLevel::Error));

        // Do Not Download removes the file from the selection.
        backend
            .handle_ui(UiAction::SetFilePriority {
                id: added.id,
                file_index: 0,
                priority: FilePriorityUi::DoNotDownload,
            })
            .await;
        let snap = manager.snapshot().await;
        let view = snap.torrents.iter().find(|t| t.id == added.id).unwrap();
        assert_eq!(view.files[0].priority, FilePriority::DoNotDownload);
        assert!(!view.files[0].included);
        let ui_view = torrent_to_ui(view.clone());
        assert_eq!(ui_view.files[0].priority, FilePriorityUi::DoNotDownload);
        assert!(!ui_view.files[0].included);
        backend.flush_persistence();
        let saved = FilePriorityStore::load(&backend.file_priorities_path);
        assert_eq!(
            saved.get(&added.info_hash),
            Some(&vec![FilePriority::DoNotDownload])
        );

        // Unknown file indices report an error and keep the saved levels.
        backend
            .handle_ui(UiAction::SetFilePriority {
                id: added.id,
                file_index: 42,
                priority: FilePriorityUi::Highest,
            })
            .await;
        assert!(backend.active_notices().iter().any(|n| {
            n.level == NoticeLevel::Error && n.message.contains("Could not change file priority")
        }));
        assert_eq!(
            backend.file_priorities.get(&added.info_hash),
            Some(&vec![FilePriority::DoNotDownload])
        );

        // Simulate an app restart: the manager restores the librqbit session and
        // a fresh backend re-applies the saved levels from disk.
        manager.stop().await;
        manager.start().await.unwrap();
        let mut restarted = test_backend(root.path(), manager.clone());
        restarted.refresh_engine_view().await;
        assert!(restarted.library.iter().any(|t| t.id == added.id));
        restarted.apply_saved_file_priorities().await;
        let mut applied = false;
        for _ in 0..80 {
            let snap = manager.snapshot().await;
            if let Some(t) = snap.torrents.iter().find(|t| t.id == added.id) {
                if t.files
                    .first()
                    .is_some_and(|f| f.priority == FilePriority::DoNotDownload && !f.included)
                {
                    applied = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            applied,
            "saved Do Not Download priority must apply after restart"
        );

        // Removing the torrent drops its saved priorities.
        restarted.refresh_engine_view().await;
        restarted
            .handle_ui(UiAction::Remove {
                id: added.id,
                delete_files: false,
            })
            .await;
        restarted.flush_persistence();
        let saved = FilePriorityStore::load(&restarted.file_priorities_path);
        assert!(saved.get(&added.info_hash).is_none());
        manager.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn set_file_priority_while_engine_held_updates_library_and_store() {
        let root = tempfile::tempdir().unwrap();
        let stopped = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            ..Default::default()
        });
        let mut backend = test_backend(root.path(), stopped);
        let mut view = sample_view(TorrentState::Downloading, 0.25);
        view.id = 11;
        view.info_hash = "AaBbCc".into();
        view.files = vec![
            TorrentFileView {
                index: 0,
                name: "one.bin".into(),
                length: 10,
                included: true,
                priority: FilePriority::Normal,
            },
            TorrentFileView {
                index: 1,
                name: "two.bin".into(),
                length: 5,
                included: true,
                priority: FilePriority::Normal,
            },
        ];
        backend.library = vec![view];
        backend.gate_open = false;
        backend
            .handle_ui(UiAction::SetFilePriority {
                id: 11,
                file_index: 1,
                priority: FilePriorityUi::DoNotDownload,
            })
            .await;
        let model = backend.build_model();
        let files = &model.torrents[0].files;
        assert_eq!(files[1].priority, FilePriorityUi::DoNotDownload);
        assert!(!files[1].included);
        assert_eq!(files[0].priority, FilePriorityUi::Normal);
        assert!(files[0].included);
        backend.flush_persistence();
        let saved = FilePriorityStore::load(&root.path().join("file-priorities.json"));
        assert_eq!(
            saved.get("aabbcc"),
            Some(&vec![FilePriority::Normal, FilePriority::DoNotDownload])
        );
    }

    #[test]
    fn summary_merge_updates_core_fields_and_keeps_details_for_same_torrent() {
        let mut old = sample_view(TorrentState::Downloading, 0.4);
        old.files = vec![TorrentFileView {
            index: 0,
            name: "file.bin".into(),
            length: 10,
            included: true,
            priority: FilePriority::High,
        }];
        old.trackers = vec!["udp://old.example:1337/announce".into()];
        old.pieces = vec![1, 0];
        old.peers_detail = vec![PeerView {
            address: "203.0.113.5:6881".into(),
            client: Some("Old peer".into()),
            country: None,
            download_bps: 0,
            upload_bps: 0,
            downloaded: 1,
            uploaded: 2,
            progress: Some(0.5),
            is_seed: Some(false),
        }];

        let mut fresh = sample_view(TorrentState::Seeding, 1.0);
        fresh.download_bps = 123;
        fresh.upload_bps = 456;
        fresh.name = "Updated name".into();
        fresh.files.clear();
        fresh.trackers.clear();
        fresh.peers_detail.clear();
        fresh.pieces.clear();

        let merged = merge_summary_torrents(vec![fresh], vec![old]);
        assert_eq!(merged.len(), 1);
        let view = &merged[0];
        assert_eq!(view.state, TorrentState::Seeding);
        assert_eq!(view.progress, 1.0);
        assert_eq!(view.download_bps, 123);
        assert_eq!(view.upload_bps, 456);
        assert_eq!(view.name, "Updated name");
        assert_eq!(view.files.len(), 1);
        assert_eq!(view.files[0].priority, FilePriority::High);
        assert_eq!(view.trackers.len(), 1);
        assert_eq!(view.peers_detail.len(), 1);
        assert_eq!(view.pieces, vec![1, 0]);

        // A reused id with a different info hash must not inherit old details.
        let mut replacement = sample_view(TorrentState::Downloading, 0.1);
        replacement.info_hash = "different-hash".into();
        let merged = merge_summary_torrents(vec![replacement], vec![merged[0].clone()]);
        assert!(merged[0].files.is_empty());
        assert!(merged[0].peers_detail.is_empty());
    }

    #[test]
    fn torrent_stats_store_round_trips_and_accumulates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("torrent-stats.json");
        let mut store = TorrentStatsStore::load(&path);
        assert!(store.get("AAbbCC").is_none());
        assert!(!store.add_uploaded("AAbbCC", 0));
        assert!(store.add_uploaded("AAbbCC", 1_000));
        assert!(store.add_uploaded("aabbcc", 250));
        assert_eq!(store.uploaded_bytes("aabbcc"), 1_250);
        assert_eq!(store.get("AABBCC").map(|e| e.uploaded_bytes), Some(1_250));
        assert_eq!(store.uploaded_bytes("missing"), 0);

        std::fs::write(&path, store.to_json().unwrap()).unwrap();
        let mut loaded = TorrentStatsStore::load(&path);
        assert_eq!(loaded.uploaded_bytes("AABBCC"), 1_250);
        assert!(loaded.remove("AABBCC"));
        assert!(!loaded.remove("aabbcc"));
        assert_eq!(loaded.uploaded_bytes("aabbcc"), 0);

        // A corrupt store loads as empty instead of blocking startup.
        std::fs::write(&path, b"{ broken").unwrap();
        assert_eq!(TorrentStatsStore::load(&path).uploaded_bytes("aabbcc"), 0);
    }

    #[test]
    fn upload_growth_counts_new_live_sessions() {
        let mut store = TorrentStatsStore::default();
        let mut seen = HashMap::new();
        let mut view = sample_view(TorrentState::Seeding, 1.0);
        view.info_hash = "AaBb".into();
        view.uploaded_bytes = 100;
        assert!(record_upload_growth(
            &mut store,
            &mut seen,
            std::slice::from_ref(&view)
        ));
        assert_eq!(store.uploaded_bytes("aabb"), 100);

        // Growth inside one live session adds only the difference.
        view.uploaded_bytes = 350;
        assert!(record_upload_growth(
            &mut store,
            &mut seen,
            std::slice::from_ref(&view)
        ));
        assert_eq!(store.uploaded_bytes("aabb"), 350);
        assert!(!record_upload_growth(
            &mut store,
            &mut seen,
            std::slice::from_ref(&view)
        ));

        // A pause or engine restart reports zero, then a new live spell starts
        // at zero again. The saved total must not go down or count twice.
        view.uploaded_bytes = 0;
        assert!(!record_upload_growth(
            &mut store,
            &mut seen,
            std::slice::from_ref(&view)
        ));
        assert_eq!(store.uploaded_bytes("aabb"), 350);
        assert_eq!(seen.get("aabb"), Some(&0));
        view.uploaded_bytes = 40;
        assert!(record_upload_growth(
            &mut store,
            &mut seen,
            std::slice::from_ref(&view)
        ));
        assert_eq!(store.uploaded_bytes("aabb"), 390);

        // A smaller count than the last seen one is also a new spell.
        view.uploaded_bytes = 30;
        assert!(record_upload_growth(
            &mut store,
            &mut seen,
            std::slice::from_ref(&view)
        ));
        assert_eq!(store.uploaded_bytes("aabb"), 420);

        // A torrent that is no longer in the snapshot leaves the seen map and
        // keeps its saved total.
        assert!(!record_upload_growth(&mut store, &mut seen, &[]));
        assert!(seen.is_empty());
        assert_eq!(store.uploaded_bytes("aabb"), 420);
    }

    #[test]
    fn model_shows_saved_upload_total_and_ratio() {
        let root = tempfile::tempdir().unwrap();
        let stopped = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            ..Default::default()
        });
        let mut backend = test_backend(root.path(), stopped);
        let mut view = sample_view(TorrentState::Seeding, 1.0);
        view.info_hash = "AaBbCc".into();
        view.downloaded_bytes = 2_000;
        view.uploaded_bytes = 50;
        view.ratio = 0.025;
        assert!(backend.torrent_stats.add_uploaded(&view.info_hash, 6_000));
        backend.library = vec![view];
        let model = backend.build_model();
        let t = &model.torrents[0];
        assert_eq!(t.uploaded_bytes, 6_000);
        assert!((t.ratio - 3.0).abs() < 1e-9, "ratio was {}", t.ratio);
        assert_eq!(t.downloaded_bytes, 2_000);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saved_upload_total_survives_restart_and_clears_on_remove() {
        let root = tempfile::tempdir().unwrap();
        let manager = test_manager(root.path()).await;
        let added = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("stats-test")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let mut backend = test_backend(root.path(), manager.clone());
        backend.refresh_engine_view().await;
        let view = backend
            .engine_snapshot
            .torrents
            .iter()
            .find(|t| t.id == added.id)
            .unwrap()
            .clone();
        assert_eq!(view.uploaded_bytes, 0, "new engine counter starts at zero");

        // Count uploads for this torrent, as the live refresh does while seeding.
        backend.absorb_upload_growth(&[TorrentView {
            uploaded_bytes: 3_000,
            ..view.clone()
        }]);
        backend.flush_persistence();
        let saved = TorrentStatsStore::load(&backend.torrent_stats_path);
        assert_eq!(saved.uploaded_bytes(&added.info_hash), 3_000);
        let model = backend.build_model();
        let t = model.torrents.iter().find(|t| t.id == added.id).unwrap();
        assert_eq!(t.uploaded_bytes, 3_000);

        // App restart: a fresh engine and a fresh backend load the saved total,
        // and the engine's zero counter does not overwrite it.
        manager.stop().await;
        manager.start().await.unwrap();
        let mut restarted = test_backend(root.path(), manager.clone());
        restarted.refresh_engine_view().await;
        let raw = restarted
            .engine_snapshot
            .torrents
            .iter()
            .find(|t| t.id == added.id)
            .unwrap()
            .clone();
        assert_eq!(raw.uploaded_bytes, 0);
        let model = restarted.build_model();
        let t = model.torrents.iter().find(|t| t.id == added.id).unwrap();
        assert_eq!(t.uploaded_bytes, 3_000, "saved total must survive a restart");

        // New uploads after the restart add to the saved total.
        restarted.absorb_upload_growth(&[TorrentView {
            uploaded_bytes: 500,
            ..raw.clone()
        }]);
        let model = restarted.build_model();
        let t = model.torrents.iter().find(|t| t.id == added.id).unwrap();
        assert_eq!(t.uploaded_bytes, 3_500);

        // A snapshot with the engine's zero counter never lowers the total.
        restarted.refresh_engine_view().await;
        let model = restarted.build_model();
        let t = model.torrents.iter().find(|t| t.id == added.id).unwrap();
        assert_eq!(t.uploaded_bytes, 3_500);

        // Removing the torrent clears its saved total.
        restarted
            .handle_ui(UiAction::Remove {
                id: added.id,
                delete_files: false,
            })
            .await;
        restarted.flush_persistence();
        let saved = TorrentStatsStore::load(&restarted.torrent_stats_path);
        assert!(saved.get(&added.info_hash).is_none());
        assert_eq!(saved.uploaded_bytes(&added.info_hash), 0);
        assert!(restarted.build_model().torrents.is_empty());
        manager.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clear_finished_and_cancelled_adds_remove_saved_totals() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("downloads")).unwrap();
        std::fs::write(root.path().join("downloads/done.bin"), [0u8; 4]).unwrap();
        // A one-piece 4-byte torrent whose piece hash matches done.bin, so the
        // engine finishes checking it and marks it complete at once.
        let mut torrent =
            b"d4:infod6:lengthi4e4:name8:done.bin12:piece lengthi16384e6:pieces20:".to_vec();
        torrent.extend_from_slice(&[
            0x90, 0x69, 0xca, 0x78, 0xe7, 0x45, 0x0a, 0x28, 0x51, 0x73, 0x43, 0x1b, 0x3e, 0x52,
            0xc5, 0xc2, 0x52, 0x99, 0xe4, 0x73,
        ]);
        torrent.extend_from_slice(b"ee");
        let manager = test_manager(root.path()).await;
        let done = manager
            .add(AddSource::TorrentBytes(torrent), AddOptions::default())
            .await
            .unwrap();
        let mut backend = test_backend(root.path(), manager.clone());
        let mut last_state = None;
        for _ in 0..200 {
            let snap = manager.snapshot().await;
            last_state = snap.torrents.iter().find(|t| t.id == done.id).map(|t| t.state);
            if matches!(
                last_state,
                Some(TorrentState::Seeding | TorrentState::Completed | TorrentState::Paused)
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            last_state,
            Some(TorrentState::Seeding),
            "test torrent did not finish checking"
        );
        manager.pause(done.id).await.unwrap();
        backend.refresh_engine_view().await;
        let view = backend
            .engine_snapshot
            .torrents
            .iter()
            .find(|t| t.id == done.id)
            .unwrap()
            .clone();
        assert_eq!(view.state, TorrentState::Completed);
        assert!(backend.torrent_stats.add_uploaded(&view.info_hash, 777));
        backend.persist_torrent_stats();
        backend.flush_persistence();

        backend.handle_ui(UiAction::ClearFinished).await;
        backend.flush_persistence();
        let saved = TorrentStatsStore::load(&backend.torrent_stats_path);
        assert!(saved.get(&view.info_hash).is_none());
        assert!(backend.build_model().torrents.is_empty());

        // Cancelling a just-added torrent also clears its saved upload total.
        let cancelled = manager
            .add(
                AddSource::TorrentBytes(minimal_torrent("cancel-stats")),
                AddOptions::default(),
            )
            .await
            .unwrap();
        backend.refresh_engine_view().await;
        assert!(backend.torrent_stats.add_uploaded(&cancelled.info_hash, 1_234));
        backend
            .uploaded_seen
            .insert(info_hash_key(&cancelled.info_hash), 99);
        backend.discard_added_torrent(&cancelled.info_hash).await;
        backend.flush_persistence();
        let saved = TorrentStatsStore::load(&backend.torrent_stats_path);
        assert!(saved.get(&cancelled.info_hash).is_none());
        assert!(
            !backend
                .uploaded_seen
                .contains_key(&info_hash_key(&cancelled.info_hash))
        );
        assert!(
            backend
                .build_model()
                .torrents
                .iter()
                .all(|t| t.id != cancelled.id)
        );
        manager.stop().await;
    }

    #[tokio::test]
    async fn set_health_column_saves_setting_without_engine_restart() {
        let root = tempfile::tempdir().unwrap();
        let stopped = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("downloads"),
            state_dir: root.path().join("state"),
            ..Default::default()
        });
        let mut backend = test_backend(root.path(), stopped);
        assert!(!backend.settings.show_health_column);
        assert!(!backend.build_model().settings.show_health_column);
        let rev = backend.settings_rev;

        backend.handle_ui(UiAction::SetHealthColumn(true)).await;
        assert!(backend.settings.show_health_column);
        assert_eq!(backend.settings_rev, rev + 1);
        assert_eq!(backend.settings.settings_rev, rev + 1);
        assert_eq!(backend.manager_gen, 1, "column choice must not restart the engine");
        assert!(backend.build_model().settings.show_health_column);
        assert!(PersistedSettings::load(&backend.settings_path).show_health_column);

        // Choosing the same value again does not bump the revision or save again.
        backend.handle_ui(UiAction::SetHealthColumn(true)).await;
        assert_eq!(backend.settings_rev, rev + 1);

        backend.handle_ui(UiAction::SetHealthColumn(false)).await;
        assert_eq!(backend.settings_rev, rev + 2);
        assert!(!backend.build_model().settings.show_health_column);
        assert!(!PersistedSettings::load(&backend.settings_path).show_health_column);
    }

    #[test]
    fn persistence_writer_coalesces_and_flushes_latest_value() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state.json");
        let (input_tx, _input_rx) = mpsc::unbounded_channel();
        let writer = PersistenceWriter::spawn(input_tx);
        writer.write(path.clone(), "test state", b"first".to_vec());
        writer.write(path.clone(), "test state", b"second".to_vec());
        writer.flush();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
    }
}
