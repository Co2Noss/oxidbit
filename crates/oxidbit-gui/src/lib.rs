//! OxidBit desktop UI — native egui/eframe front end.
//!
//! The UI is deliberately backend-agnostic: the application feeds a [`UiModel`] snapshot
//! via [`OxidBitApp::set_model`] and drains [`UiAction`] values with [`OxidBitApp::take_actions`].
//! Local state (selected torrent, filters, search, open modal, unsaved settings draft) lives
//! inside the UI.

mod app;
mod flags;
mod i18n;
mod peerblock;
mod settings;
mod statistics;
mod theme;
mod trackers;
mod transfers;
mod updates;
mod vpn;

pub use app::OxidBitApp;
pub use i18n::{LanguageUi, tr};
pub use theme::install_theme;

/// RGBA icon for the native window and taskbar.
pub fn window_icon() -> egui::IconData {
    let bytes = include_bytes!("../../../assets/oxidbit-icon.png");
    let image = image::load_from_memory(bytes)
        .expect("bundled OxidBit icon must decode")
        .to_rgba8();
    egui::IconData {
        rgba: image.as_raw().clone(),
        width: image.width(),
        height: image.height(),
    }
}

pub const APP_NAME: &str = "OxidBit";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiModel {
    pub version: String,
    pub vpn: VpnUi,
    pub torrents: Vec<TorrentUi>,
    pub pending: Vec<PendingUi>,
    pub session: SessionUi,
    pub speed_history: Vec<SpeedPoint>, // newest last, up to 120
    pub trackers: TrackersUi,
    pub peerblock: PeerBlockUi,
    pub settings: SettingsUi,
    pub platform: PlatformUi,
    pub update: UpdateUi,
    pub notices: Vec<NoticeUi>,
    pub settings_rev: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatusUi {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    ReadyToInstall,
    Installing,
    Error,
}

impl UpdateStatusUi {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Not checked yet",
            Self::Checking => "Checking for updates…",
            Self::UpToDate => "Up to date",
            Self::Available => "Update available",
            Self::Downloading => "Downloading update…",
            Self::ReadyToInstall => "Ready to install",
            Self::Installing => "Installing update…",
            Self::Error => "Update error",
        }
    }
}

/// State of the GitHub Releases updater.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpdateUi {
    pub current_version: String,
    pub status: UpdateStatusUi,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    /// Release notes from the GitHub release body (trimmed).
    pub notes: String,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub downloaded_bytes: u64,
    /// 0.0..=1.0; stays 0 when the download size is unknown.
    pub progress: f32,
    pub error: Option<String>,
    pub last_checked_unix: Option<u64>,
    /// True after the installer is downloaded and verified on disk.
    pub installer_ready: bool,
    /// True after the installer starts. The window should close so the
    /// installer can replace files and relaunch OxidBit.
    pub exit_requested: bool,
}

impl UpdateUi {
    pub fn can_check(&self) -> bool {
        !matches!(
            self.status,
            UpdateStatusUi::Checking
                | UpdateStatusUi::Downloading
                | UpdateStatusUi::ReadyToInstall
                | UpdateStatusUi::Installing
        )
    }

    /// True when the available release can be downloaded or retried.
    pub fn can_download(&self) -> bool {
        self.asset_name.is_some()
            && !self.installer_ready
            && matches!(self.status, UpdateStatusUi::Available | UpdateStatusUi::Error)
    }

    /// True when a verified installer is ready, including retry after a
    /// failed installer launch.
    pub fn can_install(&self) -> bool {
        self.installer_ready
            && matches!(self.status, UpdateStatusUi::ReadyToInstall | UpdateStatusUi::Error)
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            UpdateStatusUi::Checking | UpdateStatusUi::Downloading | UpdateStatusUi::Installing
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VpnModeUi {
    NordApp,
    BuiltIn,
    #[default]
    Direct,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExternalIpSourceUi {
    #[default]
    Unknown,
    /// External IP from the verified full VPN gate report (the VPN exit IP).
    Vpn,
    /// Direct-connection public IP recorded while no VPN adapter is usable.
    Direct,
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    /// True when the torrent engine is being held stopped by a closed gate.
    pub leak_guard_armed: bool,
    pub nord_app_installed: bool,
    pub is_admin: bool,
    /// External IP shown in the status bar when the option is on.
    pub external_ip: Option<String>,
    pub external_ip_source: ExternalIpSourceUi,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VpnCheckUi {
    pub label: String,
    pub ok: Option<bool>, // None = pending / unknown
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PeerEncryptionUi {
    Off,
    #[default]
    On,
    Forced,
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    pub peer_encryption: PeerEncryptionUi,
    pub start_minimized: bool,
    /// Minimize hides the window in the tray instead of the taskbar.
    pub minimize_to_tray: bool,
    /// Close hides the window in the tray instead of exiting.
    pub close_to_tray: bool,
    /// Show the notification-area tray icon.
    pub show_tray_icon: bool,
    /// Windows: launch OxidBit when the user signs in.
    pub start_with_windows: bool,
    pub magnet_handler_registered: bool,
    /// Show the external IP in the bottom-right status bar.
    pub show_external_ip: bool,
    /// Show the Torrent Health column in the transfers table.
    pub show_health_column: bool,
    /// Automation: watch a folder for new .torrent files.
    pub watch_folder_enabled: bool,
    pub watch_folder: String,
    /// RSS feed URLs, one per line.
    pub rss_feeds: String,
    /// Space-separated keywords; empty accepts every RSS item.
    pub rss_filter: String,
    /// Queue limits (0 = unlimited).
    pub max_active_downloads: u32,
    pub max_active_seeds: u32,
    /// Seed limits (0 = off).
    pub seed_ratio_limit: f64,
    pub seed_time_limit_minutes: u32,
    /// Daily schedule using UTC hours (start == stop means all day).
    pub schedule_enabled: bool,
    pub schedule_start_hour: u8,
    pub schedule_stop_hour: u8,
    /// Completion actions.
    pub notify_on_completion: bool,
    pub open_folder_on_completion: bool,
    /// Privacy: bind torrent sockets to an interface and optional SOCKS5 proxy.
    pub bind_interface: String,
    pub proxy_url: String,
    /// Peer exchange (BEP 11). Takes effect after an engine restart.
    pub pex_enabled: bool,
    /// Completion: move finished torrent data to another folder.
    pub move_completed_enabled: bool,
    pub move_completed_dir: String,
    /// Completion: extract .zip, .tar, .tar.gz and .gz archives.
    pub extract_completed_enabled: bool,
    /// Interface language for the main window.
    pub language: LanguageUi,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlatformUi {
    pub is_admin: bool,
    pub magnet_handler_registered: bool,
    pub torrent_handler_registered: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeedPoint {
    pub down_bps: u64,
    pub up_bps: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TorrentStateUi {
    #[default]
    Queued,
    Metadata,
    Initializing,
    Downloading,
    Seeding,
    Completed,
    Paused,
    Error,
}

impl TorrentStateUi {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Metadata => "Metadata",
            Self::Initializing => "Initializing",
            Self::Downloading => "Downloading",
            Self::Seeding => "Seeding",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Error => "Error",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Metadata | Self::Initializing | Self::Downloading | Self::Seeding
        )
    }

    pub fn is_complete(self) -> bool {
        matches!(self, Self::Seeding | Self::Completed)
    }

    /// True when Resume can make this torrent live again. Completed torrents
    /// are paused finished torrents, so they can resume to seeding.
    pub fn can_resume(self) -> bool {
        matches!(self, Self::Paused | Self::Completed | Self::Error)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CategoryUi {
    #[default]
    Uncategorized,
    Software,
    Media,
    Games,
}

impl CategoryUi {
    pub fn label(self) -> &'static str {
        match self {
            Self::Uncategorized => "Uncategorized",
            Self::Software => "Software / ISOs",
            Self::Media => "Media",
            Self::Games => "Games",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    /// Per-tracker announce health and stats for the selected torrent.
    pub tracker_details: Vec<TrackerUi>,
    pub files: Vec<FileUi>,
    /// This client's own row in the Peers tab (external address and listen
    /// port when the engine is running). Shown before the connected peers.
    pub self_peer: Option<PeerUi>,
    pub peers_detail: Vec<PeerUi>,
    pub pieces: Vec<u8>,
    pub error: Option<String>,
    pub added_unix: u64,
    pub sequential: bool,
    /// User-defined label shown as a chip in the transfers list.
    pub label: String,
}

/// Per-file download priority shown in the Files tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FilePriorityUi {
    DoNotDownload,
    VeryLow,
    Low,
    #[default]
    Normal,
    High,
    VeryHigh,
    Highest,
}

impl FilePriorityUi {
    /// Right-click menu order: Do Not Download first, then lowest to highest.
    pub const ALL: [FilePriorityUi; 7] = [
        FilePriorityUi::DoNotDownload,
        FilePriorityUi::VeryLow,
        FilePriorityUi::Low,
        FilePriorityUi::Normal,
        FilePriorityUi::High,
        FilePriorityUi::VeryHigh,
        FilePriorityUi::Highest,
    ];

    /// Human-readable name used in the menu and tooltip.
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileUi {
    pub index: usize,
    pub name: String,
    pub length: u64,
    pub included: bool,
    /// Download priority selected by the user in the Files tab.
    pub priority: FilePriorityUi,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerCountryUi {
    /// ISO 3166-1 alpha-2 country code.
    pub code: String,
    /// English country name.
    pub name: String,
}

/// One row in the Peers tab. The own row (`TorrentUi::self_peer`) shows our
/// own DOWN/UP rates and DOWNLOADED/UPLOADED totals. Remote rows
/// (`TorrentUi::peers_detail`) show the other user's own side: its download is
/// what we upload to it, and its upload is what we download from it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeerUi {
    pub address: String,
    pub client: Option<String>,
    /// Country when the peer IP is in the DB-IP Lite database.
    pub country: Option<PeerCountryUi>,
    /// Download rate. Remote rows: the peer's download; own row: ours.
    pub download_bps: u64,
    /// Upload rate. Remote rows: the peer's upload; own row: ours.
    pub upload_bps: u64,
    /// Downloaded bytes. Remote rows: the peer's download; own row: ours.
    pub downloaded: u64,
    /// Uploaded bytes. Remote rows: the peer's upload; own row: ours.
    pub uploaded: u64,
    /// Completion of the torrent on this peer (0.0..=1.0), when known.
    pub progress: Option<f32>,
    pub is_seed: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingSafetyUi {
    /// One-line reason the torrent was held for review.
    pub headline: String,
    /// Where the torrent came from: local file, URL or magnet display name.
    pub origin: String,
    pub torrent_name: String,
    pub file_summary: String,
    pub files: Vec<String>,
    pub findings: Vec<String>,
    pub source_host: Option<String>,
    pub tracker_hosts: Vec<String>,
    pub web_seed_hosts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingUi {
    pub id: u64,
    pub label: String,
    pub state: String,
    pub error: Option<String>,
    /// True while the pre-add safety check waits for the user's decision.
    pub needs_review: bool,
    /// Safety findings shown in the review dialog.
    pub safety: Option<PendingSafetyUi>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackerStatusUi {
    #[default]
    Idle,
    Announcing,
    Working,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq)]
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackersUi {
    pub sources: Vec<TrackerSourceUi>,
    pub total_trackers: usize,
    pub host_counts: Vec<HostCountUi>,
    pub last_refresh_unix: Option<u64>,
    pub refreshing: bool,
    pub next_refresh_unix: Option<u64>,
    pub auto_refresh_hours: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackerSourceUi {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub builtin: bool,
    pub tracker_count: usize,
    pub status: String,
    pub last_updated_unix: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostCountUi {
    pub host: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeerBlockUi {
    /// Master switch saved in settings. Off = no blocklist is given to the engine.
    pub enabled: bool,
    /// True when the running engine was started with the merged list.
    pub engine_active: bool,
    pub merged_ranges: usize,
    pub total_entries: usize,
    pub merged_bytes: u64,
    pub sources: Vec<BlockSourceUi>,
    pub blocked_incoming: u64,
    pub blocked_outgoing: u64,
    pub last_refresh_unix: Option<u64>,
    pub next_refresh_unix: Option<u64>,
    pub auto_refresh_hours: u32,
    pub refreshing: bool,
    pub test_ip: Option<String>,
    pub test_blocked: Option<bool>,
    pub test_sources: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockSourceUi {
    pub id: String,
    pub name: String,
    /// Shown under the name: URL, bundled note, or local file path.
    pub url: String,
    /// Clickable link for remote sources; `None` for bundled and local files.
    pub link: Option<String>,
    pub enabled: bool,
    pub builtin: bool,
    pub kind: String,
    pub range_count: usize,
    pub entry_count: usize,
    pub status: String,
    pub last_updated_unix: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoticeUi {
    pub id: u64,
    pub level: NoticeLevel,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiAction {
    AddInput { input: String },
    ApprovePending { id: u64 },
    RemovePending { id: u64 },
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
    ReannounceTrackers { ids: Vec<usize>, tracker: Option<String> },
    /// Set one file's download priority from the Files tab context menu.
    SetFilePriority {
        id: usize,
        file_index: usize,
        priority: FilePriorityUi,
    },
    /// Set the custom label of one or more torrents (empty clears it).
    SetLabel { ids: Vec<usize>, label: String },
    /// Turn sequential download on or off for one or more torrents.
    SetSequential { ids: Vec<usize>, enabled: bool },
    OpenLogsFolder,
    ClearLogs,
    ClearHistory,
    RefreshTrackers,
    ToggleTrackerSource { id: String, enabled: bool },
    AddTrackerSource { url: String, name: Option<String> },
    RemoveTrackerSource { id: String },
    SetPeerBlockEnabled(bool),
    RefreshBlocklists,
    ToggleBlocklistSource { id: String, enabled: bool },
    AddBlocklistSource { url: String, name: Option<String> },
    RemoveBlocklistSource { id: String },
    ImportBlocklistFile,
    TestBlocklistIp { ip: String },
    SaveSettings(SettingsUi),
    /// Save the Torrent Health column choice from the Columns menu.
    SetHealthColumn(bool),
    PickDownloadDir,
    OpenPath(String),
    OpenUrl(String),
    SetMagnetHandler(bool),
    ClearFinished,
    CheckForUpdates,
    DownloadUpdate,
    InstallUpdate,
    Quit,
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_icon_png_decodes_to_square_rgba() {
        let icon = super::window_icon();
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        assert!(icon.rgba.chunks_exact(4).any(|px| px[3] == 0));
        assert!(icon.rgba.chunks_exact(4).any(|px| px[3] == 255));
    }
}
