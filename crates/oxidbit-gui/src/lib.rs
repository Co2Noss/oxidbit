//! OxidBit desktop UI — native egui/eframe front end.
//!
//! The UI is deliberately backend-agnostic: the application feeds a [`UiModel`] snapshot
//! via [`OxidBitApp::set_model`] and drains [`UiAction`] values with [`OxidBitApp::take_actions`].
//! Local state (selected torrent, filters, search, open modal, unsaved settings draft) lives
//! inside the UI.

mod app;
mod peerblock;
mod settings;
mod theme;
mod trackers;
mod transfers;
mod vpn;

pub use app::OxidBitApp;
pub use theme::install_theme;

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
    pub peerblock: PeerBlockUi,
    pub settings: SettingsUi,
    pub platform: PlatformUi,
    pub notices: Vec<NoticeUi>,
    pub settings_rev: u64,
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
    /// True when the torrent engine is being held stopped by a closed gate.
    pub leak_guard_armed: bool,
    pub nord_app_installed: bool,
    pub is_admin: bool,
    /// External IP shown in the status bar when the option is on.
    pub external_ip: Option<String>,
    pub external_ip_source: ExternalIpSourceUi,
}

#[derive(Clone, Debug, Default)]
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
    pub magnet_handler_registered: bool,
    /// Show the external IP in the bottom-right status bar.
    pub show_external_ip: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PlatformUi {
    pub is_admin: bool,
    pub magnet_handler_registered: bool,
    pub torrent_handler_registered: bool,
}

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
pub struct SpeedPoint {
    pub down_bps: u64,
    pub up_bps: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
pub struct FileUi {
    pub index: usize,
    pub name: String,
    pub length: u64,
    pub included: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerCountryUi {
    /// ISO 3166-1 alpha-2 country code.
    pub code: String,
    /// English country name.
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct PeerUi {
    pub address: String,
    pub client: Option<String>,
    /// Country when the peer IP is in the DB-IP Lite database.
    pub country: Option<PeerCountryUi>,
    pub download_bps: u64,
    pub upload_bps: u64,
    pub downloaded: u64,
    pub uploaded: u64,
    pub is_seed: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct PendingUi {
    pub id: u64,
    pub label: String,
    pub state: String,
    pub error: Option<String>,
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

#[derive(Clone, Debug, Default)]
pub struct HostCountUi {
    pub host: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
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

#[derive(Clone, Debug, Default)]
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

#[derive(Clone, Debug, Default)]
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

#[derive(Clone, Debug)]
pub enum UiAction {
    AddInput { input: String },
    RemovePending { id: u64 },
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
    SetPeerBlockEnabled(bool),
    RefreshBlocklists,
    ToggleBlocklistSource { id: String, enabled: bool },
    AddBlocklistSource { url: String, name: Option<String> },
    RemoveBlocklistSource { id: String },
    ImportBlocklistFile,
    TestBlocklistIp { ip: String },
    SaveSettings(SettingsUi),
    PickDownloadDir,
    OpenPath(String),
    OpenUrl(String),
    SetMagnetHandler(bool),
    ClearFinished,
    Quit,
}
