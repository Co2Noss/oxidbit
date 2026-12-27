//! Live adapter, route, and DNS inspection plus pure classification helpers.
//!
//! On Windows the snapshot comes directly from the IP Helper API
//! (`GetAdaptersAddresses`, `GetIpForwardTable2`, `GetIpInterfaceEntry`).
//! No PowerShell process or other helper is started for VPN checks.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::types::{AdapterInfo, DefaultRoute, VpnError};

/// Unix timestamp in seconds.
pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Built-in adapter name (must match `oxidbit_wireguard::ADAPTER_NAME`).
pub fn is_builtin_adapter(name: &str, description: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let desc = description.trim().to_ascii_lowercase();
    name == "oxidbit vpn" || desc.contains("oxidbit wireguard")
}

/// True when the adapter belongs to the official NordVPN Windows app.
///
/// The built-in OxidBit adapter is explicitly excluded even if its description
/// ever mentions NordVPN.
pub fn is_nord_adapter(name: &str, description: &str) -> bool {
    if is_builtin_adapter(name, description) {
        return false;
    }
    let hay = format!(
        "{} {}",
        name.trim().to_ascii_lowercase(),
        description.trim().to_ascii_lowercase()
    );
    const NEEDLES: &[&str] = &[
        "nordlynx",
        "nordvpn",
        "tap-nordvpn",
        "openvpn data channel offload",
    ];
    NEEDLES.iter().any(|needle| hay.contains(needle))
}

/// Known autonomous systems used by NordVPN exit servers (2026).
const NORD_ASNS: &[u32] = &[
    147049, // PacketHub S.A.
    141039, // PacketHub S.A.
    136787, // PacketHub S.A. (legacy Tefincom range)
    207137, // PacketHub S.A.
    272096, // PacketHub S.A.
    212238, // Datacamp Limited
    60068,  // Datacamp Limited
    203020, // HostRoyale Technologies
    62240,  // Clouvider Limited
    137409, // GSL Networks
    9009,   // M247 Europe
    25369,  // Hydra Communications
];

/// Organization / network keywords that identify NordVPN exit networks.
const NORD_ORG_KEYWORDS: &[&str] = &[
    "packethub",
    "datacamp",
    "tefincom",
    "nordvpn",
    "nord vpn",
    "m247",
    "clouvider",
    "hydra communications",
    "gsl networks",
    "hostroyale",
];

/// Extract the first ASN written as `AS<digits>` in a token, e.g.
/// `"AS147049 PacketHub S.A."` -> `Some(147049)`.
pub(crate) fn parse_asn_token(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        return trimmed.parse::<u32>().ok();
    }
    for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.len() > 2 {
            let (prefix, digits) = token.split_at(2);
            if prefix.eq_ignore_ascii_case("as") && digits.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = digits.parse::<u32>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// Normalize an ASN string to `AS<digits>` when possible.
pub(crate) fn normalize_asn_string(text: &str) -> Option<String> {
    parse_asn_token(text).map(|n| format!("AS{n}"))
}

/// Extract all ASNs mentioned in a string (used to test `org` and `asn` fields).
fn collect_asns(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        if let Ok(n) = trimmed.parse::<u32>() {
            out.push(n);
        }
    }
    for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.len() > 2 {
            let (prefix, digits) = token.split_at(2);
            if prefix.eq_ignore_ascii_case("as") && digits.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = digits.parse::<u32>() {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// Recognize a NordVPN exit network by ASN or organization keyword.
///
/// Examples that return `true`: `("PacketHub S.A.", "AS147049")`,
/// `("Datacamp Limited", "AS212238")`.
/// Examples that return `false`: `("Comcast Cable Communications, LLC", "AS7922")`,
/// `("Example Hosting", "AS64500")`.
pub fn is_nord_network(org: &str, asn: &str) -> bool {
    let mut asns = collect_asns(asn);
    asns.extend(collect_asns(org));
    if asns.iter().any(|n| NORD_ASNS.contains(n)) {
        return true;
    }
    let hay = format!(" {} ", format!("{org} {asn}").to_ascii_lowercase());
    NORD_ORG_KEYWORDS.iter().any(|kw| hay.contains(kw))
}

/// Build an `AdapterInfo` from raw fields, applying classification.
pub(crate) fn make_adapter(
    name: String,
    description: String,
    if_index: u32,
    status: String,
    ipv4: Vec<String>,
    ipv6: Vec<String>,
    dns: Vec<String>,
    interface_metric: Option<u32>,
) -> AdapterInfo {
    let nord = is_nord_adapter(&name, &description);
    let builtin = is_builtin_adapter(&name, &description);
    AdapterInfo {
        name,
        description,
        if_index,
        status,
        ipv4,
        ipv6,
        dns,
        interface_metric,
        is_nord_adapter: nord,
        is_builtin_adapter: builtin,
    }
}

/// Snapshot of live adapter and default-route state.
#[derive(Clone, Debug, Default)]
pub(crate) struct NetworkSnapshot {
    pub adapters: Vec<AdapterInfo>,
    pub default_routes: Vec<DefaultRoute>,
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR, WIN32_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        GetIpForwardTable2, GetIpInterfaceEntry, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
        MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, IpDadStateTentative, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_INET,
    };

    use super::{NetworkSnapshot, make_adapter};
    use crate::types::{AdapterInfo, DefaultRoute, VpnError};

    fn win_error(code: u32) -> String {
        let io_err = std::io::Error::from_raw_os_error(code as i32);
        format!("Windows error {code}: {io_err}")
    }

    /// Copy a NUL-terminated UTF-16 string from a Win32 pointer.
    fn wide_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        // SAFETY: the pointer comes from a Windows API buffer that ends with a
        // NUL code unit. Cap the scan so a missing terminator cannot run away.
        unsafe {
            while len < 32_768 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            String::from_utf16_lossy(slice).trim().to_owned()
        }
    }

    fn push_unique(list: &mut Vec<String>, value: String) {
        if !value.is_empty() && !list.contains(&value) {
            list.push(value);
        }
    }

    fn is_ipv6_link_local(addr: &Ipv6Addr) -> bool {
        (addr.segments()[0] & 0xffc0) == 0xfe80
    }

    /// Convert a `SOCKADDR` of either IP family to an `IpAddr`.
    pub(super) fn sockaddr_to_ip(sock: *const SOCKADDR, len: i32) -> Option<IpAddr> {
        if sock.is_null() || len < 2 {
            return None;
        }
        let family = unsafe { (*sock).sa_family };
        match family {
            AF_INET if (len as usize) >= std::mem::size_of::<SOCKADDR_IN>() => {
                let sin = unsafe { &*(sock as *const SOCKADDR_IN) };
                // s_addr is stored in network byte order (memory bytes in order).
                let bits = unsafe { sin.sin_addr.S_un.S_addr }.to_be();
                Some(IpAddr::V4(Ipv4Addr::from(bits)))
            }
            AF_INET6 if (len as usize) >= std::mem::size_of::<SOCKADDR_IN6>() => {
                let sin6 = unsafe { &*(sock as *const SOCKADDR_IN6) };
                let bytes = unsafe { sin6.sin6_addr.u.Byte };
                Some(IpAddr::V6(Ipv6Addr::from(bytes)))
            }
            _ => None,
        }
    }

    /// Convert a `SOCKADDR_INET` union used by route-table rows to an `IpAddr`.
    pub(super) fn sockaddr_inet_to_ip(addr: &SOCKADDR_INET) -> Option<IpAddr> {
        let family = unsafe { addr.si_family };
        match family {
            AF_INET => {
                let v4 = unsafe { addr.Ipv4 };
                let bits = unsafe { v4.sin_addr.S_un.S_addr }.to_be();
                Some(IpAddr::V4(Ipv4Addr::from(bits)))
            }
            AF_INET6 => {
                let v6 = unsafe { addr.Ipv6 };
                let bytes = unsafe { v6.sin6_addr.u.Byte };
                Some(IpAddr::V6(Ipv6Addr::from(bytes)))
            }
            _ => None,
        }
    }

    /// IPv4 interface metric for an interface, or `None` when Windows has no
    /// IPv4 entry for it (for example a disconnected adapter).
    fn ipv4_interface_metric(if_index: u32, luid: NET_LUID_LH) -> Option<u32> {
        let mut row: MIB_IPINTERFACE_ROW = unsafe { std::mem::zeroed() };
        row.Family = AF_INET;
        row.InterfaceLuid = luid;
        row.InterfaceIndex = if_index;
        let status = unsafe { GetIpInterfaceEntry(&mut row) };
        if status == NO_ERROR {
            Some(row.Metric)
        } else {
            None
        }
    }

    fn fetch_adapters() -> Result<Vec<AdapterInfo>, VpnError> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
        let mut size: u32 = 16 * 1024;
        for _ in 0..4 {
            // u64 elements give the 8-byte alignment the adapter structs need.
            let mut buffer: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
            let ptr = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let status = unsafe {
                GetAdaptersAddresses(
                    AF_UNSPEC as u32,
                    flags,
                    std::ptr::null(),
                    ptr,
                    &mut size,
                )
            };
            if status == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if status != NO_ERROR {
                return Err(VpnError::Inspect(format!(
                    "GetAdaptersAddresses failed ({}).",
                    win_error(status)
                )));
            }

            let mut adapters = Vec::new();
            let mut current = ptr as *const IP_ADAPTER_ADDRESSES_LH;
            while !current.is_null() {
                // SAFETY: `current` points into the buffer filled by Windows.
                let adapter = unsafe { &*current };
                current = adapter.Next;
                if adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                    continue;
                }
                let if_index = unsafe { adapter.Anonymous1.Anonymous.IfIndex };
                let name = wide_to_string(adapter.FriendlyName);
                let description = wide_to_string(adapter.Description);
                if if_index == 0 && name.is_empty() {
                    continue;
                }

                let status_label = if adapter.OperStatus == IfOperStatusUp {
                    "Up"
                } else {
                    "Disconnected"
                };

                let mut ipv4 = Vec::new();
                let mut ipv6 = Vec::new();
                let mut unicast = adapter.FirstUnicastAddress;
                while !unicast.is_null() {
                    let entry = unsafe { &*unicast };
                    unicast = entry.Next;
                    if entry.DadState == IpDadStateTentative {
                        continue;
                    }
                    let sock = entry.Address.lpSockaddr;
                    let sock_len = entry.Address.iSockaddrLength;
                    match sockaddr_to_ip(sock, sock_len) {
                        Some(IpAddr::V4(v4)) => push_unique(&mut ipv4, v4.to_string()),
                        Some(IpAddr::V6(v6)) => {
                            if !is_ipv6_link_local(&v6) {
                                push_unique(&mut ipv6, v6.to_string());
                            }
                        }
                        None => {}
                    }
                }

                let mut dns = Vec::new();
                let mut server = adapter.FirstDnsServerAddress;
                while !server.is_null() {
                    let entry = unsafe { &*server };
                    server = entry.Next;
                    let sock = entry.Address.lpSockaddr;
                    let sock_len = entry.Address.iSockaddrLength;
                    if let Some(IpAddr::V4(v4)) = sockaddr_to_ip(sock, sock_len) {
                        push_unique(&mut dns, v4.to_string());
                    }
                }

                let advertised_metric = adapter.Ipv4Metric;
                let interface_metric = ipv4_interface_metric(if_index, adapter.Luid)
                    .or((advertised_metric != 0).then_some(advertised_metric));

                adapters.push(make_adapter(
                    name,
                    description,
                    if_index,
                    status_label.to_string(),
                    ipv4,
                    ipv6,
                    dns,
                    interface_metric,
                ));
            }
            return Ok(adapters);
        }
        Err(VpnError::Inspect(
            "GetAdaptersAddresses kept reporting a buffer overflow.".to_string(),
        ))
    }

    fn fetch_default_routes(adapters: &[AdapterInfo]) -> Result<Vec<DefaultRoute>, VpnError> {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        let status: WIN32_ERROR = unsafe { GetIpForwardTable2(AF_INET, &mut table) };
        if status != NO_ERROR || table.is_null() {
            return Err(VpnError::Inspect(format!(
                "GetIpForwardTable2 failed ({}).",
                win_error(status)
            )));
        }

        let mut routes = Vec::new();
        // SAFETY: `table` is a valid table from GetIpForwardTable2 until freed.
        unsafe {
            let count = (*table).NumEntries as usize;
            let rows = (*table).Table.as_ptr();
            for i in 0..count {
                let row = &*rows.add(i);
                let dest = &row.DestinationPrefix;
                // Only the IPv4 default route 0.0.0.0/0.
                if dest.PrefixLength != 0 || dest.Prefix.si_family != AF_INET {
                    continue;
                }
                let Some(next_hop) = sockaddr_inet_to_ip(&row.NextHop) else {
                    continue;
                };
                let if_index = row.InterfaceIndex;
                let adapter = adapters.iter().find(|a| a.if_index == if_index);
                let interface_alias = adapter.map(|a| a.name.clone()).unwrap_or_default();
                let interface_metric = adapter
                    .and_then(|a| a.interface_metric)
                    .unwrap_or(0);
                let route_metric = row.Metric;
                routes.push(DefaultRoute {
                    interface_index: if_index,
                    interface_alias,
                    next_hop: next_hop.to_string(),
                    route_metric,
                    interface_metric,
                    effective_metric: route_metric.saturating_add(interface_metric),
                });
            }
            FreeMibTable(table as *const c_void);
        }
        // Stable best-first ordering: lowest effective metric wins.
        routes.sort_by_key(|r| r.effective_metric);
        Ok(routes)
    }

    /// One synchronous native snapshot of adapters, addresses, DNS, and routes.
    pub(super) fn snapshot() -> Result<NetworkSnapshot, VpnError> {
        let adapters = fetch_adapters()?;
        let default_routes = fetch_default_routes(&adapters)?;
        Ok(NetworkSnapshot {
            adapters,
            default_routes,
        })
    }
}

#[cfg(windows)]
pub(crate) async fn network_snapshot() -> Result<NetworkSnapshot, VpnError> {
    // The IP Helper calls are quick, but keep them off the async worker threads.
    match tokio::task::spawn_blocking(win::snapshot).await {
        Ok(result) => result,
        Err(err) => Err(VpnError::Inspect(format!(
            "network inspection task failed: {err}"
        ))),
    }
}

#[cfg(not(windows))]
pub(crate) async fn network_snapshot() -> Result<NetworkSnapshot, VpnError> {
    Err(VpnError::Inspect(
        "the VPN gate can inspect adapters, routes, and DNS only on Windows in this version; \
         select Direct connection mode on this platform"
            .to_string(),
    ))
}

/// List all network adapters with IPv4/IPv6 addresses, DNS servers, and metrics.
pub async fn list_adapters() -> Result<Vec<AdapterInfo>, VpnError> {
    Ok(network_snapshot().await?.adapters)
}

/// List IPv4 default routes (`0.0.0.0/0`), sorted best (lowest effective metric) first.
pub async fn default_routes() -> Result<Vec<DefaultRoute>, VpnError> {
    Ok(network_snapshot().await?.default_routes)
}

/// Choose the default route the OS will prefer: lowest `route_metric + interface_metric`.
pub(crate) fn best_route(routes: &[DefaultRoute]) -> Option<&DefaultRoute> {
    routes
        .iter()
        .min_by_key(|r| (r.effective_metric, r.route_metric, r.interface_index))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nord_adapter_matching() {
        assert!(is_nord_adapter("NordLynx", "NordLynx Tunnel"));
        assert!(is_nord_adapter(
            "OpenVPN Data Channel Offload for NordVPN",
            "OpenVPN Data Channel Offload"
        ));
        assert!(is_nord_adapter(
            "Local Area Connection 3",
            "TAP-NordVPN Windows Adapter V9"
        ));
        assert!(is_nord_adapter("NordVPN", "NordVPN Adapter"));
        assert!(!is_nord_adapter("Ethernet", "Intel(R) Ethernet Controller"));
        assert!(!is_nord_adapter("Wi-Fi", "Intel Wi-Fi 6E"));
        assert!(!is_nord_adapter("OxidBit VPN", "OxidBit WireGuard"));
        assert!(!is_nord_adapter("NordLynx", "OxidBit WireGuard"));
    }

    #[test]
    fn builtin_adapter_matching() {
        assert!(is_builtin_adapter("OxidBit VPN", "OxidBit WireGuard"));
        assert!(is_builtin_adapter("oxidbit vpn", "Wintun Userspace Tunnel"));
        assert!(is_builtin_adapter("Some Alias", "OxidBit WireGuard"));
        assert!(!is_builtin_adapter("NordLynx", "NordLynx Tunnel"));
        assert!(!is_builtin_adapter("Ethernet", "Intel Ethernet"));
    }

    #[test]
    fn nord_network_by_asn() {
        assert!(is_nord_network("PacketHub S.A.", "AS147049"));
        assert!(is_nord_network("PacketHub S.A.", "AS141039"));
        assert!(is_nord_network("AS136787 Tefincom S.A.", ""));
        assert!(is_nord_network("Datacamp Limited", "AS212238"));
        assert!(is_nord_network("", "147049"));
        assert!(is_nord_network("Some Hosting", "as9009"));
        assert!(is_nord_network("Clouvider Limited", "AS62240"));
        assert!(!is_nord_network(
            "Comcast Cable Communications, LLC",
            "AS7922"
        ));
        assert!(!is_nord_network(
            "AS7922 Comcast Cable Communications, LLC",
            ""
        ));
        assert!(!is_nord_network("Example Hosting Ltd", "AS64500"));
        assert!(!is_nord_network("", ""));
        // AS1470490 must not match AS147049.
        assert!(!is_nord_network("Some Network", "AS1470490"));
    }

    #[test]
    fn nord_network_by_org() {
        assert!(is_nord_network("PacketHub S.A.", ""));
        assert!(is_nord_network("NordVPN", ""));
        assert!(is_nord_network("M247 Europe SRL", ""));
        assert!(is_nord_network("Hydra Communications Ltd", ""));
        assert!(!is_nord_network("Comcast Cable", ""));
    }

    #[test]
    fn asn_parsing() {
        assert_eq!(parse_asn_token("AS147049 PacketHub S.A."), Some(147049));
        assert_eq!(parse_asn_token("147049"), Some(147049));
        assert_eq!(parse_asn_token("as212238 datacamp"), Some(212238));
        assert_eq!(parse_asn_token("PacketHub S.A."), None);
        assert_eq!(
            normalize_asn_string("as147049"),
            Some("AS147049".to_string())
        );
    }

    #[test]
    fn best_route_uses_effective_metric() {
        let routes = vec![
            DefaultRoute {
                interface_index: 5,
                interface_alias: "Ethernet".into(),
                next_hop: "10.0.0.1".into(),
                route_metric: 0,
                interface_metric: 20,
                effective_metric: 20,
            },
            DefaultRoute {
                interface_index: 36,
                interface_alias: "NordLynx".into(),
                next_hop: "100.64.0.1".into(),
                route_metric: 1,
                interface_metric: 5,
                effective_metric: 6,
            },
        ];
        assert_eq!(best_route(&routes).unwrap().interface_index, 36);
        assert!(best_route(&[]).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn sockaddr_conversion_handles_ipv4_and_ipv6() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
        use windows_sys::Win32::Networking::WinSock::{
            AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR, SOCKADDR_IN,
            SOCKADDR_IN6, SOCKADDR_INET,
        };

        let v4 = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    // Memory bytes 100.64.0.1 (network byte order).
                    S_addr: u32::from_ne_bytes([100, 64, 0, 1]),
                },
            },
            sin_zero: [0; 8],
        };
        let ip = win::sockaddr_to_ip(
            &v4 as *const SOCKADDR_IN as *const SOCKADDR,
            std::mem::size_of::<SOCKADDR_IN>() as i32,
        );
        assert_eq!(ip, Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));

        let mut v6: SOCKADDR_IN6 = unsafe { std::mem::zeroed() };
        v6.sin6_family = AF_INET6;
        v6.sin6_addr = IN6_ADDR {
            u: IN6_ADDR_0 {
                Byte: [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            },
        };
        let ip6 = win::sockaddr_to_ip(
            &v6 as *const SOCKADDR_IN6 as *const SOCKADDR,
            std::mem::size_of::<SOCKADDR_IN6>() as i32,
        );
        assert_eq!(
            ip6,
            Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)))
        );

        // The route-table union follows the same byte order.
        let mut route_addr: SOCKADDR_INET = unsafe { std::mem::zeroed() };
        route_addr.Ipv4 = v4;
        assert_eq!(
            win::sockaddr_inet_to_ip(&route_addr),
            Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)))
        );
        let mut route_addr6: SOCKADDR_INET = unsafe { std::mem::zeroed() };
        route_addr6.Ipv6 = v6;
        assert_eq!(
            win::sockaddr_inet_to_ip(&route_addr6),
            Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)))
        );

        // Too short or null input is rejected rather than read out of bounds.
        assert_eq!(win::sockaddr_to_ip(std::ptr::null(), 16), None);
        assert_eq!(
            win::sockaddr_to_ip(&v4 as *const SOCKADDR_IN as *const SOCKADDR, 1),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_snapshot_is_internally_consistent() {
        let snap = win::snapshot().expect("native Windows network snapshot");
        assert!(
            !snap.adapters.is_empty(),
            "Windows must report at least one non-loopback adapter"
        );
        assert!(
            snap.default_routes
                .windows(2)
                .all(|w| w[0].effective_metric <= w[1].effective_metric),
            "default routes must be sorted best-first"
        );
        for route in &snap.default_routes {
            assert!(
                route.next_hop.parse::<std::net::Ipv4Addr>().is_ok(),
                "next hop must be an IPv4 address: {}",
                route.next_hop
            );
            assert_eq!(
                route.effective_metric,
                route.route_metric.saturating_add(route.interface_metric)
            );
            if let Some(adapter) = snap
                .adapters
                .iter()
                .find(|a| a.if_index == route.interface_index)
            {
                assert_eq!(route.interface_alias, adapter.name);
                assert_eq!(route.interface_metric, adapter.interface_metric.unwrap_or(0));
            }
        }
        for adapter in &snap.adapters {
            assert!(
                adapter.is_up() || !adapter.is_usable(),
                "an adapter that is not Up must never be usable"
            );
            for addr in &adapter.ipv4 {
                assert!(addr.parse::<std::net::Ipv4Addr>().is_ok());
            }
            for addr in &adapter.ipv6 {
                assert!(addr.parse::<std::net::Ipv6Addr>().is_ok());
                assert!(!addr.to_ascii_lowercase().starts_with("fe80"));
            }
        }
    }
}
