//! # oxidbit-wireguard
//!
//! A small, native Windows userspace WireGuard client built for OxidBit from
//! two proven pieces (tunnel setup is Windows-only; on other platforms config
//! parsing and key generation work, and `connect` returns `WgError::Unsupported`):
//!
//! * **[BoringTun](https://github.com/cloudflare/boringtun)** — the WireGuard
//!   protocol state machine (Noise handshake, encryption, timers, rekeying).
//! * **[Wintun](https://www.wintun.net/)** — the layer-3 TUN driver used by the
//!   official WireGuard client for Windows. The signed amd64 `wintun.dll`
//!   (0.14.1) is embedded in this crate and extracted to
//!   `%LOCALAPPDATA%\OxidBit\runtime\wintun.dll` at runtime.
//!
//! Unlike NordLynx (NordVPN's proprietary double-NAT variant used by the
//! NordVPN app), this crate consumes **standard WireGuard configuration files**
//! exported from a Nord Account (NordVPN → Advanced settings → Set up NordVPN
//! manually → WireGuard → Download config). Those files are ordinary WireGuard
//! configs and work unchanged here. It also accepts configs from any other
//! standard WireGuard endpoint.
//!
//! ## What [`connect`] does
//!
//! 1. Requires Administrator rights (Wintun adapter creation needs it).
//! 2. Resolves the endpoint (IPv4 preferred) and any DNS host names **before**
//!    routes change.
//! 3. Creates/opens the Wintun adapter `OxidBit VPN`, assigns the configured
//!    addresses, MTU, DNS and a low interface metric.
//! 4. Adds a host route (`/32` or `/128`) for the WireGuard endpoint via the
//!    physical default gateway, then routes each `AllowedIPs` prefix through
//!    the Wintun adapter.
//! 5. Runs a BoringTun event loop over a UDP socket with a dedicated Wintun
//!    receive thread, automatic handshake retries, rekeying and keepalives.
//! 6. Removes every route/DNS change it made on stop, error, or unexpected drop.
//!
//! Setup never edits NordLynx, TAP, OpenVPN or physical adapters. If the only
//! available default route belongs to another VPN adapter, setup fails with
//! [`WgError::ConflictingVpn`] instead of nesting the tunnel unexpectedly.
//!
//! ## Scope & limitations
//!
//! * One `[Interface]` and one `[Peer]` per config (all NordVPN exports fit).
//! * `Address` entries must use CIDR notation; `AllowedIPs` routes are added
//!   exactly as configured. For OxidBit's full-tunnel VPN gate, the config must
//!   contain `AllowedIPs = 0.0.0.0/0` (NordVPN configs do).
//! * Only the tunnel itself is implemented here. Public-IP verification and the
//!   gate that holds torrents stopped live in `oxidbit-vpn` / the app.
//! * DNS leak prevention relies on the VPN adapter having a lower interface
//!   metric and its configured DNS servers; this crate does not install a
//!   system-wide firewall rule.
//! * No private key is logged, serialized, or included in [`WgSummary`].
//!
//! ## Example
//!
//! ```no_run
//! use oxidbit_wireguard::{WgConfig, connect, is_elevated};
//!
//! # async fn demo() -> Result<(), oxidbit_wireguard::WgError> {
//! let config = WgConfig::parse(&std::fs::read_to_string("nord.conf")?)?;
//! if !is_elevated() {
//!     return Err(oxidbit_wireguard::WgError::NotElevated);
//! }
//! let tunnel = connect(&config, None).await?;
//! println!("{:?}", tunnel.status().state); // poll status()
//! tunnel.stop().await;
//! # Ok(())
//! # }
//! ```

mod config;
#[cfg(windows)]
mod network;
#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod tunnel;

use thiserror::Error;

pub use config::{
    WgConfig, WgInterfaceConfig, WgPeerConfig, WgSummary, generate_keypair, parse_endpoint,
    sample_config_text,
};
#[cfg(windows)]
pub use network::{cleanup_stale_state, wintun_dll_path};
#[cfg(windows)]
pub use tunnel::{DEFAULT_MTU, TunnelHandle, TunnelState, TunnelStatus, connect};
#[cfg(not(windows))]
pub use stub::{
    DEFAULT_MTU, TunnelHandle, TunnelState, TunnelStatus, cleanup_stale_state, connect,
    wintun_dll_path,
};

/// Friendly name of the Wintun adapter created by this crate.
pub const ADAPTER_NAME: &str = "OxidBit VPN";

/// Tunnel type / description of the Wintun adapter.
pub const ADAPTER_DESCRIPTION: &str = "OxidBit WireGuard";

/// Returns true when OxidBit is running with Administrator rights (Windows) or
/// as root (Unix).
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        network::is_elevated()
    }
    #[cfg(not(windows))]
    {
        stub::is_elevated()
    }
}

/// Errors from configuration parsing, tunnel setup or cleanup.
#[derive(Debug, Error)]
pub enum WgError {
    /// Creating a Wintun adapter or changing routes needs Administrator rights.
    #[error(
        "Administrator rights are required to start the built-in WireGuard tunnel. Restart OxidBit as Administrator."
    )]
    NotElevated,

    /// Invalid or unsupported WireGuard configuration. Never includes key data.
    #[error("Invalid WireGuard config: {0}")]
    Config(String),

    /// DNS resolution of the peer endpoint failed.
    #[error("Could not resolve WireGuard endpoint '{0}': {1}")]
    EndpointResolve(String, String),

    /// There is no usable default route for the endpoint's address family.
    #[error("No physical default route is available to reach the WireGuard endpoint")]
    NoPhysicalRoute,

    /// Only another VPN adapter's default route is available as an underlay.
    #[error(
        "The default route belongs to another VPN adapter ('{0}'). Disconnect the NordVPN app (or other VPN) before connecting the built-in WireGuard tunnel."
    )]
    ConflictingVpn(String),

    /// Wintun DLL loading/extraction failed.
    #[error("Wintun driver error: {0}")]
    Wintun(String),

    /// Wintun adapter or session creation failed.
    #[error("Wintun adapter error: {0}")]
    Adapter(String),

    /// Windows networking configuration (IP, DNS, routes, metrics) failed.
    #[error("Windows network setup failed: {0}")]
    Network(String),

    /// The local UDP socket could not be bound.
    #[error("Could not bind WireGuard UDP port {0}: {1}")]
    UdpBind(u16, String),

    /// Runtime tunnel error (thread creation, event loop).
    #[error("WireGuard tunnel error: {0}")]
    Tunnel(String),

    /// Filesystem or OS error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Unexpected JSON from a Windows networking command.
    #[error("Network data parse error: {0}")]
    Json(#[from] serde_json::Error),

    /// The feature is not available on this operating system.
    #[error("not supported on this platform: {0}")]
    Unsupported(String),
}
