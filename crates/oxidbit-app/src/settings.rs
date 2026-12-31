//! Persistent application settings, queue storage and WireGuard config import.

use std::fs;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use oxidbit_gui::{PeerEncryptionUi, SettingsUi, VpnModeUi};
use oxidbit_torrent::{MseMode, TorrentConfig};
use oxidbit_vpn::{GateConfig, GateMode, WgConfig, WgSummary};
use serde::{Deserialize, Serialize};

pub const MAX_PENDING_INPUTS: usize = 100;
const MAX_PENDING_LEN: usize = 16 * 1024;
const MAX_WG_CONFIG_BYTES: u64 = 256 * 1024;

/// Overridable app config directory (`OXIDBIT_CONFIG_DIR`) for tests/smoke runs.
pub fn app_config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OXIDBIT_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    oxidbit_platform::config_dir()
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VpnModeSetting {
    NordApp,
    BuiltIn,
    /// Default for new installs: no VPN is required.
    #[default]
    Direct,
}

impl VpnModeSetting {
    pub fn to_gate(self) -> GateMode {
        match self {
            Self::NordApp => GateMode::NordApp,
            Self::BuiltIn => GateMode::BuiltIn,
            Self::Direct => GateMode::Direct,
        }
    }

    pub fn to_ui(self) -> VpnModeUi {
        match self {
            Self::NordApp => VpnModeUi::NordApp,
            Self::BuiltIn => VpnModeUi::BuiltIn,
            Self::Direct => VpnModeUi::Direct,
        }
    }

    pub fn from_ui(mode: VpnModeUi) -> Self {
        match mode {
            VpnModeUi::NordApp => Self::NordApp,
            VpnModeUi::BuiltIn => Self::BuiltIn,
            VpnModeUi::Direct => Self::Direct,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PeerEncryptionSetting {
    Off,
    #[default]
    On,
    Forced,
}

impl PeerEncryptionSetting {
    pub fn to_mse_mode(self) -> MseMode {
        match self {
            Self::Off => MseMode::Disabled,
            Self::On => MseMode::Enabled,
            Self::Forced => MseMode::Forced,
        }
    }

    pub fn to_ui(self) -> PeerEncryptionUi {
        match self {
            Self::Off => PeerEncryptionUi::Off,
            Self::On => PeerEncryptionUi::On,
            Self::Forced => PeerEncryptionUi::Forced,
        }
    }

    pub fn from_ui(mode: PeerEncryptionUi) -> Self {
        match mode {
            PeerEncryptionUi::Off => Self::Off,
            PeerEncryptionUi::On => Self::On,
            PeerEncryptionUi::Forced => Self::Forced,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    pub download_dir: PathBuf,
    pub listen_port: u16,
    pub download_limit_kib: u32,
    pub upload_limit_kib: u32,
    pub max_peers_per_torrent: u32,
    pub dht_enabled: bool,
    pub lsd_enabled: bool,
    pub ipv4_only: bool,
    pub tracker_refresh_hours: u32,
    /// MSE/PE peer encryption: Off, On (prefer), or Forced (require). On by default.
    #[serde(default)]
    pub peer_encryption: PeerEncryptionSetting,
    /// PeerBlocker master switch. Enabled by default; old settings files stay enabled.
    #[serde(default = "default_true")]
    pub peerblock_enabled: bool,
    /// Show the external IP in the bottom-right status bar. On by default.
    #[serde(default = "default_true")]
    pub show_external_ip: bool,
    /// Show the Torrent Health column in the transfers table. Off by default.
    #[serde(default)]
    pub show_health_column: bool,
    pub start_minimized: bool,
    /// Minimize hides the window in the tray instead of the taskbar.
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    /// Close hides the window in the tray instead of exiting.
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Show the notification-area tray icon. On by default.
    #[serde(default = "default_true")]
    pub show_tray_icon: bool,
    /// Windows: launch OxidBit when the user signs in. Off by default.
    #[serde(default)]
    pub start_with_windows: bool,
    pub vpn_mode: VpnModeSetting,
    pub baseline_direct_ip: Option<IpAddr>,
    pub wireguard_config_path: Option<PathBuf>,
    pub pending_inputs: Vec<String>,
    pub total_downloaded_base: u64,
    pub total_uploaded_base: u64,
    pub settings_rev: u64,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            download_dir: oxidbit_platform::default_download_dir(),
            listen_port: 51413,
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers_per_torrent: 0,
            dht_enabled: true,
            lsd_enabled: true,
            ipv4_only: true,
            tracker_refresh_hours: 6,
            peer_encryption: PeerEncryptionSetting::On,
            peerblock_enabled: true,
            show_external_ip: true,
            show_health_column: false,
            start_minimized: false,
            minimize_to_tray: true,
            close_to_tray: true,
            show_tray_icon: true,
            start_with_windows: false,
            vpn_mode: VpnModeSetting::Direct,
            baseline_direct_ip: None,
            wireguard_config_path: None,
            pending_inputs: Vec::new(),
            total_downloaded_base: 0,
            total_uploaded_base: 0,
            settings_rev: 1,
        }
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_path_for(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        seq
    ))
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

/// Durable atomic file write: write a temp file in the same folder, flush it,
/// sync it, rename it over the target, and clean up the temp file on error.
/// Never falls back to overwriting the target in place.
pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    let tmp = temp_path_for(path);
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        {
            if let Some(parent) = path.parent() {
                if let Ok(dir) = fs::File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {err}", path.display()));
    }
    Ok(())
}

impl PersistedSettings {
    pub fn load(path: &Path) -> Self {
        let parse = |candidate: &Path| {
            fs::read_to_string(candidate)
                .ok()
                .and_then(|text| serde_json::from_str::<Self>(&text).ok())
        };
        let mut settings = parse(path)
            .or_else(|| parse(&backup_path(path)))
            .unwrap_or_default();
        settings.sanitize();
        settings
    }

    pub fn sanitize(&mut self) {
        if self.download_dir.as_os_str().is_empty() {
            self.download_dir = oxidbit_platform::default_download_dir();
        }
        if !(1024..=65535).contains(&self.listen_port) {
            self.listen_port = 51413;
        }
        self.download_limit_kib = self.download_limit_kib.min(10_000_000);
        self.upload_limit_kib = self.upload_limit_kib.min(10_000_000);
        self.max_peers_per_torrent = self.max_peers_per_torrent.min(10_000);
        self.tracker_refresh_hours = self.tracker_refresh_hours.min(168);
        if self.settings_rev == 0 {
            self.settings_rev = 1;
        }
        self.pending_inputs
            .retain(|s| !s.trim().is_empty() && s.len() <= MAX_PENDING_LEN);
        if self.pending_inputs.len() > MAX_PENDING_INPUTS {
            self.pending_inputs.truncate(MAX_PENDING_INPUTS);
        }
        if let Some(path) = &self.wireguard_config_path {
            if !path.is_file() {
                self.wireguard_config_path = None;
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
        }
        // Keep the last valid file as a backup. Do not overwrite a good backup
        // with a corrupt main file.
        if let Ok(existing) = fs::read(path) {
            if serde_json::from_slice::<Self>(&existing).is_ok() {
                write_atomic_bytes(&backup_path(path), &existing)?;
            }
        }
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_atomic_bytes(path, &json)
    }

    pub fn torrent_config(&self) -> TorrentConfig {
        TorrentConfig {
            download_dir: self.download_dir.clone(),
            state_dir: app_config_dir().join("session"),
            listen_port: self.listen_port,
            download_limit_kib: self.download_limit_kib,
            upload_limit_kib: self.upload_limit_kib,
            max_peers: (self.max_peers_per_torrent > 0)
                .then_some(self.max_peers_per_torrent as usize),
            enable_dht: self.dht_enabled,
            enable_lsd: self.lsd_enabled,
            ipv4_only: self.ipv4_only,
            blocklist_file: None,
            mse_mode: self.peer_encryption.to_mse_mode(),
        }
    }

    pub fn gate_config(&self) -> GateConfig {
        GateConfig {
            mode: self.vpn_mode.to_gate(),
            baseline_direct_ip: self.baseline_direct_ip,
        }
    }

    pub fn to_settings_ui(&self, magnet_registered: bool) -> SettingsUi {
        SettingsUi {
            download_dir: self.download_dir.to_string_lossy().into_owned(),
            listen_port: self.listen_port,
            download_limit_kib: self.download_limit_kib,
            upload_limit_kib: self.upload_limit_kib,
            max_peers_per_torrent: self.max_peers_per_torrent,
            dht_enabled: self.dht_enabled,
            lsd_enabled: self.lsd_enabled,
            ipv4_only: self.ipv4_only,
            tracker_refresh_hours: self.tracker_refresh_hours,
            peer_encryption: self.peer_encryption.to_ui(),
            start_minimized: self.start_minimized,
            minimize_to_tray: self.minimize_to_tray,
            close_to_tray: self.close_to_tray,
            show_tray_icon: self.show_tray_icon,
            start_with_windows: self.start_with_windows,
            magnet_handler_registered: magnet_registered,
            show_external_ip: self.show_external_ip,
            show_health_column: self.show_health_column,
        }
    }

    /// Apply the draft from the Settings page. Returns `true` when the torrent
    /// engine must be recreated because engine-level options changed.
    pub fn apply_settings_ui(&mut self, ui: &SettingsUi) -> Result<bool, String> {
        let dir = ui.download_dir.trim();
        if dir.is_empty() {
            return Err("Download folder cannot be empty.".to_string());
        }
        if !(1024..=65535).contains(&ui.listen_port) {
            return Err("Listen port must be between 1024 and 65535.".to_string());
        }
        if ui.download_limit_kib > 10_000_000 || ui.upload_limit_kib > 10_000_000 {
            return Err("Rate limits must be at most 10,000,000 KiB/s (10 GB/s).".to_string());
        }
        if ui.max_peers_per_torrent > 10_000 {
            return Err("Max peers per torrent must be between 0 and 10,000.".to_string());
        }
        if ui.tracker_refresh_hours > 168 {
            return Err("Tracker refresh interval must be between 0 and 168 hours.".to_string());
        }
        let engine_changed = self.download_dir != Path::new(dir)
            || self.listen_port != ui.listen_port
            || self.download_limit_kib != ui.download_limit_kib
            || self.upload_limit_kib != ui.upload_limit_kib
            || self.max_peers_per_torrent != ui.max_peers_per_torrent
            || self.dht_enabled != ui.dht_enabled
            || self.lsd_enabled != ui.lsd_enabled
            || self.ipv4_only != ui.ipv4_only
            || self.peer_encryption != PeerEncryptionSetting::from_ui(ui.peer_encryption);
        self.download_dir = PathBuf::from(dir);
        self.listen_port = ui.listen_port;
        self.download_limit_kib = ui.download_limit_kib;
        self.upload_limit_kib = ui.upload_limit_kib;
        self.max_peers_per_torrent = ui.max_peers_per_torrent;
        self.dht_enabled = ui.dht_enabled;
        self.lsd_enabled = ui.lsd_enabled;
        self.ipv4_only = ui.ipv4_only;
        self.tracker_refresh_hours = ui.tracker_refresh_hours;
        self.peer_encryption = PeerEncryptionSetting::from_ui(ui.peer_encryption);
        self.start_minimized = ui.start_minimized;
        // UI-only options: no engine restart.
        self.minimize_to_tray = ui.minimize_to_tray;
        self.close_to_tray = ui.close_to_tray;
        self.show_tray_icon = ui.show_tray_icon;
        self.start_with_windows = ui.start_with_windows;
        self.show_external_ip = ui.show_external_ip;
        self.show_health_column = ui.show_health_column;
        Ok(engine_changed)
    }

    /// Copy a NordVPN WireGuard `.conf` into the app config folder after parsing
    /// and validating it. Returns its non-secret summary.
    pub fn import_wireguard_config(&mut self, source: &Path) -> Result<WgSummary, String> {
        let meta =
            fs::metadata(source).map_err(|e| format!("cannot read '{}': {e}", source.display()))?;
        if !meta.is_file() {
            return Err("Choose a WireGuard .conf file, not a folder.".to_string());
        }
        if meta.len() > MAX_WG_CONFIG_BYTES {
            return Err("That file is too large to be a WireGuard config.".to_string());
        }
        let text = fs::read_to_string(source)
            .map_err(|e| format!("cannot read '{}': {e}", source.display()))?;
        let config = WgConfig::parse(&text).map_err(|e| e.to_string())?;
        config.validate().map_err(|e| e.to_string())?;
        let dir = app_config_dir().join("wireguard");
        fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let dest = dir.join("nordvpn.conf");
        write_wireguard_config(&dir, &dest, text.as_bytes())?;
        self.wireguard_config_path = Some(dest);
        Ok(config.summary())
    }

    pub fn load_wireguard_summary(&self) -> Option<WgSummary> {
        let path = self.wireguard_config_path.as_ref()?;
        let text = fs::read_to_string(path).ok()?;
        let config = WgConfig::parse(&text).ok()?;
        config.validate().ok()?;
        Some(config.summary())
    }
}

#[cfg(unix)]
fn write_wireguard_config(dir: &Path, dest: &Path, text: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    // The config holds the WireGuard private key. Keep the folder and file
    // readable only by the current user. Write atomically with mode 0600.
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let tmp = temp_path_for(dest);
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(text)?;
        file.sync_all()?;
        drop(file);
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        fs::rename(&tmp, dest)?;
        if let Ok(dir_handle) = fs::File::open(dir) {
            let _ = dir_handle.sync_all();
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot store config: {err}"));
    }
    let _ = fs::set_permissions(dest, fs::Permissions::from_mode(0o600));
    Ok(())
}

#[cfg(not(unix))]
fn write_wireguard_config(_dir: &Path, dest: &Path, text: &[u8]) -> Result<(), String> {
    write_atomic_bytes(dest, text).map_err(|e| format!("cannot store config: {e}"))
}

pub fn wireguard_summary_line(summary: &WgSummary) -> String {
    let mut parts = Vec::new();
    parts.push(summary.endpoint.clone());
    if let Some(addr) = summary.addresses.first() {
        parts.push(addr.clone());
    }
    if let Some(dns) = summary.dns.first() {
        parts.push(format!("DNS {dns}"));
    }
    if let Some(mtu) = summary.mtu {
        parts.push(format!("MTU {mtu}"));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_sane() {
        let s = PersistedSettings::default();
        assert_eq!(s.listen_port, 51413);
        assert_eq!(s.vpn_mode, VpnModeSetting::Direct);
        assert_eq!(s.peer_encryption, PeerEncryptionSetting::On);
        assert!(s.dht_enabled);
        assert!(s.ipv4_only);
        assert!(
            s.download_dir.ends_with("Downloads\\OxidBit")
                || s.download_dir.ends_with("Downloads/OxidBit")
        );
    }

    #[test]
    fn apply_settings_detects_engine_changes() {
        let mut s = PersistedSettings::default();
        let mut ui = s.to_settings_ui(false);
        ui.upload_limit_kib = 512;
        assert!(s.apply_settings_ui(&ui).unwrap());
        assert_eq!(s.upload_limit_kib, 512);
        ui.tracker_refresh_hours = 12;
        assert!(!s.apply_settings_ui(&ui).unwrap());
        assert_eq!(s.tracker_refresh_hours, 12);
        // The status-bar IP option is UI-only and must not restart the engine.
        assert!(s.show_external_ip);
        ui.show_external_ip = false;
        assert!(!s.apply_settings_ui(&ui).unwrap());
        assert!(!s.show_external_ip);
        assert!(!s.to_settings_ui(false).show_external_ip);
        ui.listen_port = 80;
        assert!(s.apply_settings_ui(&ui).is_err());
    }

    #[test]
    fn external_ip_option_defaults_on_for_old_settings_and_round_trips() {
        let old: PersistedSettings = serde_json::from_str(r#"{"listen_port": 51515}"#).unwrap();
        assert!(old.show_external_ip);
        let off: PersistedSettings =
            serde_json::from_str(r#"{"show_external_ip": false}"#).unwrap();
        assert!(!off.show_external_ip);
        let json = serde_json::to_string(&off).unwrap();
        let back: PersistedSettings = serde_json::from_str(&json).unwrap();
        assert!(!back.show_external_ip);
        assert!(PersistedSettings::default().show_external_ip);
    }

    #[test]
    fn health_column_setting_defaults_off_and_round_trips() {
        let old: PersistedSettings = serde_json::from_str(r#"{"listen_port": 51515}"#).unwrap();
        assert!(!old.show_health_column);
        let on: PersistedSettings =
            serde_json::from_str(r#"{"show_health_column": true}"#).unwrap();
        assert!(on.show_health_column);
        assert!(on.to_settings_ui(false).show_health_column);

        // Saving settings copies the column choice and does not restart the engine.
        let mut s = PersistedSettings::default();
        let mut ui = s.to_settings_ui(false);
        assert!(!ui.show_health_column);
        ui.show_health_column = true;
        assert!(!s.apply_settings_ui(&ui).unwrap());
        assert!(s.show_health_column);
        assert!(s.to_settings_ui(false).show_health_column);
        let back: PersistedSettings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(back.show_health_column);
        assert!(!PersistedSettings::default().show_health_column);
    }

    #[test]
    fn tray_options_default_on_for_old_settings_and_round_trip() {
        let old: PersistedSettings = serde_json::from_str(r#"{"listen_port": 51515}"#).unwrap();
        assert!(old.minimize_to_tray);
        assert!(old.close_to_tray);
        assert!(old.show_tray_icon);
        assert!(!old.start_with_windows);
        let defaults = PersistedSettings::default();
        assert!(defaults.minimize_to_tray);
        assert!(defaults.close_to_tray);
        assert!(defaults.show_tray_icon);
        assert!(!defaults.start_with_windows);
        let off: PersistedSettings = serde_json::from_str(
            r#"{"minimize_to_tray": false, "close_to_tray": false, "show_tray_icon": false, "start_with_windows": true}"#,
        )
        .unwrap();
        assert!(!off.minimize_to_tray);
        assert!(!off.close_to_tray);
        assert!(!off.show_tray_icon);
        assert!(off.start_with_windows);

        // Saving the tray choices copies them and does not restart the engine.
        let mut s = PersistedSettings::default();
        let mut ui = s.to_settings_ui(false);
        assert!(ui.minimize_to_tray);
        assert!(ui.close_to_tray);
        assert!(ui.show_tray_icon);
        assert!(!ui.start_with_windows);
        ui.minimize_to_tray = false;
        ui.close_to_tray = false;
        ui.show_tray_icon = false;
        ui.start_with_windows = true;
        assert!(!s.apply_settings_ui(&ui).unwrap());
        assert!(!s.minimize_to_tray);
        assert!(!s.close_to_tray);
        assert!(!s.show_tray_icon);
        assert!(s.start_with_windows);
        let ui = s.to_settings_ui(false);
        assert!(!ui.minimize_to_tray);
        assert!(!ui.close_to_tray);
        assert!(!ui.show_tray_icon);
        assert!(ui.start_with_windows);
        let back: PersistedSettings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(!back.minimize_to_tray);
        assert!(!back.close_to_tray);
        assert!(!back.show_tray_icon);
        assert!(back.start_with_windows);
    }

    #[test]
    fn peer_encryption_modes_map_and_restart_engine() {
        let mut s = PersistedSettings::default();
        let mut ui = s.to_settings_ui(false);
        assert_eq!(s.peer_encryption, PeerEncryptionSetting::On);
        assert_eq!(s.torrent_config().mse_mode, MseMode::Enabled);
        ui.peer_encryption = PeerEncryptionUi::Forced;
        assert!(s.apply_settings_ui(&ui).unwrap());
        assert_eq!(s.torrent_config().mse_mode, MseMode::Forced);
        ui.peer_encryption = PeerEncryptionUi::Off;
        assert!(s.apply_settings_ui(&ui).unwrap());
        assert_eq!(s.torrent_config().mse_mode, MseMode::Disabled);
        ui.peer_encryption = PeerEncryptionUi::On;
        assert!(s.apply_settings_ui(&ui).unwrap());
        assert_eq!(s.peer_encryption, PeerEncryptionSetting::On);
        assert_eq!(s.torrent_config().mse_mode, MseMode::Enabled);
        // Re-applying the same value must not flag an engine change.
        ui.tracker_refresh_hours = 13;
        assert!(!s.apply_settings_ui(&ui).unwrap());
    }

    #[test]
    fn peer_encryption_defaults_on_for_old_settings_and_round_trips() {
        let old: PersistedSettings = serde_json::from_str(r#"{"listen_port": 51515}"#).unwrap();
        assert_eq!(old.peer_encryption, PeerEncryptionSetting::On);
        let forced: PersistedSettings =
            serde_json::from_str(r#"{"peer_encryption": "forced"}"#).unwrap();
        assert_eq!(forced.peer_encryption, PeerEncryptionSetting::Forced);
        let off: PersistedSettings =
            serde_json::from_str(r#"{"peer_encryption": "off"}"#).unwrap();
        assert_eq!(off.peer_encryption, PeerEncryptionSetting::Off);
        let json = serde_json::to_string(&forced).unwrap();
        let back: PersistedSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.peer_encryption, PeerEncryptionSetting::Forced);
        assert_eq!(PersistedSettings::default().peer_encryption, PeerEncryptionSetting::On);
    }

    #[test]
    fn old_settings_files_keep_peerblock_enabled() {
        let old: PersistedSettings = serde_json::from_str(r#"{"listen_port": 51515}"#).unwrap();
        assert_eq!(old.listen_port, 51515);
        assert!(old.peerblock_enabled);
        let off: PersistedSettings =
            serde_json::from_str(r#"{"listen_port": 51515, "peerblock_enabled": false}"#).unwrap();
        assert!(!off.peerblock_enabled);
        assert!(PersistedSettings::default().peerblock_enabled);
    }

    #[test]
    fn atomic_write_replaces_and_cleans_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        write_atomic_bytes(&path, b"first").unwrap();
        write_atomic_bytes(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
    }

    #[test]
    fn save_keeps_backup_and_load_recovers_from_corrupt_main() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut first = PersistedSettings::default();
        first.listen_port = 51515;
        first.save(&path).unwrap();
        let mut second = first.clone();
        second.listen_port = 51516;
        second.save(&path).unwrap();
        assert!(dir.path().join("settings.json.bak").is_file());
        assert_eq!(PersistedSettings::load(&path).listen_port, 51516);
        fs::write(&path, b"{ broken").unwrap();
        assert_eq!(PersistedSettings::load(&path).listen_port, 51515);
        // A corrupt main file must not overwrite a valid backup on the next save.
        let mut third = second.clone();
        third.listen_port = 51517;
        third.save(&path).unwrap();
        fs::write(&path, b"{ broken").unwrap();
        assert_eq!(PersistedSettings::load(&path).listen_port, 51515);
    }

    #[test]
    fn pending_inputs_are_capped_and_sanitized() {
        let mut s = PersistedSettings::default();
        s.pending_inputs = vec!["magnet:?xt=urn:btih:abc".to_string(); MAX_PENDING_INPUTS + 5];
        s.listen_port = 1;
        s.tracker_refresh_hours = 9999;
        s.sanitize();
        assert_eq!(s.pending_inputs.len(), MAX_PENDING_INPUTS);
        assert_eq!(s.listen_port, 51413);
        assert_eq!(s.tracker_refresh_hours, 168);
    }
}
