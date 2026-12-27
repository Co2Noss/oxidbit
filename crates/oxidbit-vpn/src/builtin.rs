//! Control of OxidBit's built-in WireGuard tunnel (for official NordVPN `.conf` files).

use std::path::Path;

use oxidbit_wireguard::{TunnelHandle, TunnelState, WgConfig, WgSummary};

use crate::types::{BuiltInStatus, VpnError};

/// Owns at most one built-in WireGuard tunnel.
pub struct BuiltInController {
    handle: Option<TunnelHandle>,
    summary: Option<WgSummary>,
}

impl Default for BuiltInController {
    fn default() -> Self {
        Self::new()
    }
}

impl BuiltInController {
    pub fn new() -> Self {
        Self {
            handle: None,
            summary: None,
        }
    }

    /// True when the tunnel handle exists, is running, and is not in a stopped/error state.
    pub fn is_active(&self) -> bool {
        let Some(handle) = self.handle.as_ref() else {
            return false;
        };
        if !handle.is_running() {
            return false;
        }
        !matches!(
            handle.status().state,
            TunnelState::Disconnected | TunnelState::Error(_)
        )
    }

    /// Current tunnel status plus the summary of the imported config.
    pub fn status(&self) -> BuiltInStatus {
        let status = self.handle.as_ref().map(|h| h.status());
        let active = self.is_active();
        BuiltInStatus {
            active,
            status,
            summary: self.summary.clone(),
        }
    }

    /// Parse and validate a WireGuard config file, then bring the tunnel up.
    pub async fn connect(&mut self, config_path: &Path) -> Result<WgSummary, VpnError> {
        if !oxidbit_wireguard::is_elevated() {
            return Err(VpnError::NotElevated(
                "restart OxidBit as Administrator to use the built-in WireGuard tunnel".to_string(),
            ));
        }
        let text = std::fs::read_to_string(config_path).map_err(|e| {
            VpnError::Config(format!("cannot read '{}': {e}", config_path.display()))
        })?;
        let config = WgConfig::parse(&text).map_err(|e| VpnError::Config(e.to_string()))?;
        self.connect_config(&config).await
    }

    /// Validate an already parsed config, then bring the tunnel up.
    pub async fn connect_config(&mut self, config: &WgConfig) -> Result<WgSummary, VpnError> {
        if !oxidbit_wireguard::is_elevated() {
            return Err(VpnError::NotElevated(
                "restart OxidBit as Administrator to use the built-in WireGuard tunnel".to_string(),
            ));
        }
        config
            .validate()
            .map_err(|e| VpnError::Config(e.to_string()))?;
        let summary = config.summary();
        self.disconnect().await;
        let handle = oxidbit_wireguard::connect(config, None)
            .await
            .map_err(|e| VpnError::Tunnel(e.to_string()))?;
        self.handle = Some(handle);
        self.summary = Some(summary.clone());
        Ok(summary)
    }

    /// Stop the tunnel (if any) and clear the active summary.
    pub async fn disconnect(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.stop().await;
        }
        self.summary = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_controller_is_inactive() {
        let c = BuiltInController::new();
        assert!(!c.is_active());
        let st = c.status();
        assert!(!st.active);
        assert!(st.status.is_none());
        assert!(st.summary.is_none());
    }

    #[tokio::test]
    async fn disconnect_without_tunnel_is_safe() {
        let mut c = BuiltInController::new();
        c.disconnect().await;
        assert!(!c.is_active());
    }

    #[tokio::test]
    async fn connect_missing_file_fails_cleanly() {
        let mut c = BuiltInController::new();
        let missing = std::env::temp_dir().join("oxidbit-vpn-definitely-missing-file.conf");
        let err = c.connect(&missing).await.unwrap_err();
        let text = err.to_string();
        // On a non-elevated shell this may stop at the elevation check first; both are valid.
        assert!(
            text.contains("Administrator") || text.contains("cannot read"),
            "unexpected error: {text}"
        );
        assert!(!c.is_active());
    }
}
