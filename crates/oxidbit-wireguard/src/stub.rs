//! Non-Windows stubs for the built-in WireGuard tunnel.
//!
//! BoringTun + Wintun tunnel setup, route changes and DNS changes are
//! implemented for Windows only. On other platforms configuration parsing and
//! key generation still work (see `config.rs`), and the tunnel API keeps the
//! same surface so callers compile and get a clear `Unsupported` error when
//! they try to connect.

use std::path::PathBuf;

use crate::WgError;
use crate::config::WgConfig;

/// Default WireGuard MTU used when the config does not set one.
pub const DEFAULT_MTU: u16 = 1420;

const UNSUPPORTED: &str =
    "the built-in WireGuard tunnel is available on Windows only in this version";

/// Lifecycle state of a tunnel.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub enum TunnelState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

/// Snapshot of a tunnel's runtime state, safe to poll from a GUI thread.
#[derive(Clone, Debug, Default, serde::Serialize)]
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

/// Handle to a running WireGuard tunnel. Non-Windows builds never create one
/// because [`connect`] always returns [`WgError::Unsupported`].
#[derive(Debug, Default)]
pub struct TunnelHandle {
    status: TunnelStatus,
}

impl TunnelHandle {
    /// Cheap snapshot for UI polling.
    pub fn status(&self) -> TunnelStatus {
        self.status.clone()
    }

    /// True while the tunnel task is alive and has not reported an error.
    pub fn is_running(&self) -> bool {
        false
    }

    /// Stop the tunnel. Nothing to clean up on non-Windows platforms.
    pub async fn stop(self) {}
}

/// Returns true when the current process runs as root (uid 0).
pub fn is_elevated() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and is always available on Unix.
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        unsafe { geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// The embedded Wintun driver is only extracted on Windows.
pub fn wintun_dll_path() -> Result<PathBuf, WgError> {
    Err(unsupported_error())
}

/// Nothing to clean up on non-Windows platforms.
pub async fn cleanup_stale_state() -> Result<(), WgError> {
    Ok(())
}

fn unsupported_error() -> WgError {
    WgError::Unsupported(UNSUPPORTED.to_string())
}

/// The built-in WireGuard tunnel is not implemented on non-Windows platforms.
pub async fn connect(
    config: &WgConfig,
    wintun_dll_override: Option<PathBuf>,
) -> Result<TunnelHandle, WgError> {
    let _ = (config, wintun_dll_override);
    Err(unsupported_error())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_api_is_consistent() {
        let message = unsupported_error().to_string();
        assert!(
            message.contains("not supported on this platform"),
            "{message}"
        );
        assert!(message.contains("WireGuard"), "{message}");
        let handle = TunnelHandle::default();
        assert!(!handle.is_running());
        assert_eq!(handle.status().state, TunnelState::Disconnected);
        assert_eq!(DEFAULT_MTU, 1420);
        assert!(wintun_dll_path().is_err());
    }

    #[tokio::test]
    async fn stale_cleanup_is_a_noop() {
        assert!(cleanup_stale_state().await.is_ok());
    }
}
