//! # oxidbit-vpn
//!
//! Optional VPN gate for OxidBit. Three modes are supported:
//!
//! * [`GateMode::Direct`] — no VPN is required; the gate reports open at once
//!   and torrents use the normal internet connection.
//! * [`GateMode::NordApp`] — verifies the official NordVPN Windows app
//!   (NordLynx, OpenVPN Data Channel Offload, or TAP). It inspects live Windows
//!   adapters, the winning IPv4 default route, and DNS, then confirms the exit IP
//!   with multiple independent public-IP sources and recognized NordVPN networks.
//! * [`GateMode::BuiltIn`] — verifies the built-in WireGuard adapter
//!   (`OxidBit VPN`) created by importing an official NordVPN WireGuard `.conf`.
//!
//! The gate fails closed: missing adapters, a route that prefers Ethernet, missing
//! DNS, conflicting or too few IP sources, unknown exit networks, or an exit IP equal
//! to the direct-connection baseline all keep the gate closed.
//!
//! [`BuiltInController`] wraps [`oxidbit_wireguard`] to bring the tunnel up/down.
//! It requires Administrator rights. The app must still call [`check_gate`] after
//! connecting, because a tunnel handshake is not proof that traffic exits NordVPN.

mod builtin;
mod gate;
mod inspect;
mod types;

pub use builtin::BuiltInController;
pub use gate::{check_gate, check_local_gate, fetch_public_ip};
pub use inspect::{
    default_routes, is_builtin_adapter, is_nord_adapter, is_nord_network, list_adapters,
};
pub use types::{
    AdapterInfo, BuiltInStatus, CheckStatus, DefaultRoute, GateCheck, GateConfig, GateMode,
    GateReport, IpObservation, ObservationKind, VpnError,
};

// Re-export the built-in WireGuard types/helpers so the app only needs this crate.
pub use oxidbit_wireguard::{
    ADAPTER_NAME as BUILTIN_ADAPTER_NAME, TunnelHandle, TunnelState, TunnelStatus, WgConfig,
    WgSummary, cleanup_stale_state, is_elevated,
};
