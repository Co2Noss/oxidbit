//! Public data types for the OxidBit VPN gate.

use std::net::IpAddr;

use serde::Serialize;

/// Which connection path OxidBit is allowed to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum GateMode {
    /// Attach to the official NordVPN Windows app (NordLynx / OpenVPN DCO / TAP).
    NordApp,
    /// Use OxidBit's built-in WireGuard tunnel with an imported NordVPN `.conf`.
    BuiltIn,
    /// Do not require a VPN. Torrents use the normal internet connection.
    #[default]
    Direct,
}

/// Inputs for a gate check.
#[derive(Clone, Debug, Default)]
pub struct GateConfig {
    pub mode: GateMode,
    /// Public IP observed while the VPN was off. If known, the exit IP must differ.
    pub baseline_direct_ip: Option<IpAddr>,
}

/// A Windows network adapter as reported by `Get-NetAdapter` plus IP/DNS data.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct AdapterInfo {
    pub name: String,
    pub description: String,
    pub if_index: u32,
    pub status: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub dns: Vec<String>,
    pub interface_metric: Option<u32>,
    pub is_nord_adapter: bool,
    pub is_builtin_adapter: bool,
}

impl AdapterInfo {
    /// True when the adapter is operationally `Up`.
    pub fn is_up(&self) -> bool {
        self.status.eq_ignore_ascii_case("up")
    }

    /// True when it is up and has at least one IPv4 address.
    pub fn is_usable(&self) -> bool {
        self.is_up() && !self.ipv4.is_empty()
    }
}

/// An IPv4 default route (`0.0.0.0/0`).
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct DefaultRoute {
    pub interface_index: u32,
    pub interface_alias: String,
    pub next_hop: String,
    pub route_metric: u32,
    pub interface_metric: u32,
    pub effective_metric: u32,
}

/// Result of one gate check step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum CheckStatus {
    #[default]
    Pending,
    Pass,
    Fail,
    Warn,
    Skip,
}

/// One line item in the gate checklist.
#[derive(Clone, Debug, Serialize)]
pub struct GateCheck {
    pub id: String,
    pub label: String,
    pub status: CheckStatus,
    pub detail: String,
}

impl GateCheck {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        status: CheckStatus,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            status,
            detail: detail.into(),
        }
    }
}

/// Full gate report. `open` is true only when every required check passed.
#[derive(Clone, Debug, Default, Serialize)]
pub struct GateReport {
    pub open: bool,
    pub mode: GateMode,
    pub checked_at_unix: u64,
    pub adapter: Option<AdapterInfo>,
    pub default_route: Option<DefaultRoute>,
    pub route_via_vpn: bool,
    pub exit_ip: Option<String>,
    pub exit_org: Option<String>,
    pub exit_asn: Option<String>,
    pub exit_country: Option<String>,
    pub exit_country_code: Option<String>,
    pub vpn_provider_recognized: bool,
    pub exit_ip_consistent: bool,
    pub latency_ms: Option<u64>,
    pub checks: Vec<GateCheck>,
    pub blockers: Vec<String>,
}

/// Status of the built-in WireGuard tunnel.
#[derive(Clone, Debug, Default, Serialize)]
pub struct BuiltInStatus {
    pub active: bool,
    pub status: Option<oxidbit_wireguard::TunnelStatus>,
    pub summary: Option<oxidbit_wireguard::WgSummary>,
}

/// Errors returned by inspection or built-in tunnel control.
#[derive(Debug, thiserror::Error)]
pub enum VpnError {
    #[error("Windows network inspection failed: {0}")]
    Inspect(String),
    #[error("Administrator rights are required for the built-in WireGuard tunnel: {0}")]
    NotElevated(String),
    #[error("Invalid WireGuard configuration: {0}")]
    Config(String),
    #[error("WireGuard tunnel error: {0}")]
    Tunnel(String),
}

/// Where an IP observation came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationKind {
    /// Only reports the caller's IP address (ipify, icanhazip, Cloudflare trace).
    Plain,
    /// Reports IP plus ownership data (ipinfo, ip-api, ipwho.is).
    Rich,
}

/// One external public-IP observation. Failed requests keep `ip == None` and set `error`.
#[derive(Clone, Debug)]
pub struct IpObservation {
    pub source: String,
    pub kind: ObservationKind,
    pub ip: Option<IpAddr>,
    pub org: Option<String>,
    pub asn: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub is_proxy: Option<bool>,
    pub is_hosting: Option<bool>,
    pub error: Option<String>,
}

impl IpObservation {
    /// Construct a successful plain-IP observation.
    pub fn plain(source: impl Into<String>, ip: IpAddr) -> Self {
        Self {
            source: source.into(),
            kind: ObservationKind::Plain,
            ip: Some(ip),
            org: None,
            asn: None,
            country: None,
            country_code: None,
            is_proxy: None,
            is_hosting: None,
            error: None,
        }
    }

    /// Construct a successful rich observation.
    pub fn rich(
        source: impl Into<String>,
        ip: IpAddr,
        org: Option<&str>,
        asn: Option<&str>,
        country: Option<&str>,
        country_code: Option<&str>,
    ) -> Self {
        Self {
            source: source.into(),
            kind: ObservationKind::Rich,
            ip: Some(ip),
            org: org.map(str::to_owned),
            asn: asn.map(str::to_owned),
            country: country.map(str::to_owned),
            country_code: country_code.map(str::to_owned),
            is_proxy: None,
            is_hosting: None,
            error: None,
        }
    }

    /// Construct a failed observation.
    pub fn failed(
        source: impl Into<String>,
        kind: ObservationKind,
        error: impl Into<String>,
    ) -> Self {
        Self {
            source: source.into(),
            kind,
            ip: None,
            org: None,
            asn: None,
            country: None,
            country_code: None,
            is_proxy: None,
            is_hosting: None,
            error: Some(error.into()),
        }
    }

    pub fn is_success(&self) -> bool {
        self.ip.is_some()
    }
}
