//! Windows networking helpers for the WireGuard tunnel.
//!
//! The setup intentionally scopes every change to the OxidBit Wintun adapter
//! and to one host route for the WireGuard endpoint. It never edits adapters,
//! routes or DNS belonging to NordLynx, TAP or the physical NIC.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use ipnet::IpNet;
use serde::Deserialize;

use crate::{ADAPTER_DESCRIPTION, ADAPTER_NAME, WgError};

/// Embedded official Wintun driver (`wintun.dll` 0.14.1, amd64).
const EMBEDDED_WINTUN: &[u8] = include_bytes!("../assets/wintun.dll");
const POWERSHELL_TIMEOUT: Duration = Duration::from_secs(30);
const DETACHED_PROCESS_FLAG: u32 = 0x0800_0000; // CREATE_NO_WINDOW
const DNS_RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// Elevation & Wintun DLL
// ---------------------------------------------------------------------------

/// Returns true when the current process has an elevated (Administrator) token.
#[cfg(windows)]
pub(crate) fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: All pointers refer to valid stack locals; the token handle is
    // closed on every path after a successful OpenProcessToken call.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub(crate) fn is_elevated() -> bool {
    false
}

/// Extract the embedded `wintun.dll` into `%LOCALAPPDATA%\OxidBit\runtime` if it
/// is missing or different, then return its path.
pub fn wintun_dll_path() -> Result<PathBuf, WgError> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("OxidBit")
        .join("runtime");
    std::fs::create_dir_all(&base).map_err(|e| {
        WgError::Wintun(format!(
            "could not create runtime directory {}: {e}",
            base.display()
        ))
    })?;
    let path = base.join("wintun.dll");

    let existing = std::fs::read(&path).ok();
    if existing.as_deref() == Some(EMBEDDED_WINTUN) {
        return Ok(path);
    }

    let tmp = base.join(format!("wintun.dll.{}.tmp", std::process::id()));
    std::fs::write(&tmp, EMBEDDED_WINTUN).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        WgError::Wintun(format!(
            "could not write embedded wintun.dll into {}: {e}",
            base.display()
        ))
    })?;

    // On Windows `rename` fails when the destination exists, so remove a
    // stale/corrupt copy first. If it is locked by a running process we report
    // a clear error instead of loading the wrong driver.
    if existing.is_some()
        && let Err(remove_err) = std::fs::remove_file(&path)
    {
        let _ = std::fs::remove_file(&tmp);
        return Err(WgError::Wintun(format!(
            "could not replace stale wintun.dll at {} (is another OxidBit instance using it?): {remove_err}",
            path.display()
        )));
    }

    if let Err(rename_err) = std::fs::rename(&tmp, &path) {
        // Another process may have installed the same DLL concurrently.
        let now_ok = std::fs::read(&path)
            .map(|installed| installed == EMBEDDED_WINTUN)
            .unwrap_or(false);
        let _ = std::fs::remove_file(&tmp);
        if !now_ok {
            return Err(WgError::Wintun(format!(
                "could not install wintun.dll at {}: {rename_err}",
                path.display()
            )));
        }
    }
    Ok(path)
}

// ---------------------------------------------------------------------------
// PowerShell execution
// ---------------------------------------------------------------------------

fn summarize_output(stdout: &[u8], stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    let out = String::from_utf8_lossy(stdout).trim().to_string();
    let combined = match (err.is_empty(), out.is_empty()) {
        (true, true) => "no output".to_string(),
        (false, true) => err,
        (true, false) => out,
        (false, false) => format!("{err} | {out}"),
    };
    let cleaned: String = combined
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.chars().count() > 600 {
        let prefix: String = cleaned.chars().take(600).collect();
        format!("{prefix}...")
    } else {
        cleaned
    }
}

/// Run a PowerShell script hidden, with a timeout. Returns trimmed stdout.
pub(crate) async fn run_powershell(script: &str) -> Result<String, WgError> {
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(DETACHED_PROCESS_FLAG);

    let output = tokio::time::timeout(POWERSHELL_TIMEOUT, cmd.output())
        .await
        .map_err(|_| WgError::Network("Windows network command timed out".into()))?
        .map_err(|e| WgError::Network(format!("could not start PowerShell: {e}")))?;

    if !output.status.success() {
        return Err(WgError::Network(format!(
            "Windows network command failed: {}",
            summarize_output(&output.stdout, &output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Best-effort blocking PowerShell execution, for cleanup from Drop paths.
fn run_powershell_sync(script: &str) -> Result<(), std::io::Error> {
    use std::process::{Command, Stdio};

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(DETACHED_PROCESS_FLAG);
    }
    cmd.status().map(|_| ())
}

fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

// ---------------------------------------------------------------------------
// Endpoint & DNS resolution
// ---------------------------------------------------------------------------

/// Resolve a WireGuard endpoint, preferring IPv4 when both families exist.
pub(crate) async fn resolve_endpoint(endpoint: &str) -> Result<SocketAddr, WgError> {
    if let Ok(addr) = endpoint.trim().parse::<SocketAddr>() {
        return Ok(addr);
    }
    let lookup = tokio::time::timeout(
        DNS_RESOLVE_TIMEOUT,
        tokio::net::lookup_host(endpoint.trim()),
    )
    .await
    .map_err(|_| WgError::EndpointResolve(endpoint.to_string(), "DNS lookup timed out".into()))?
    .map_err(|e| WgError::EndpointResolve(endpoint.to_string(), e.to_string()))?;
    let addrs: Vec<SocketAddr> = lookup.collect();
    if addrs.is_empty() {
        return Err(WgError::EndpointResolve(
            endpoint.to_string(),
            "DNS lookup returned no addresses".into(),
        ));
    }
    if let Some(v4) = addrs.iter().find(|a| a.is_ipv4()) {
        return Ok(*v4);
    }
    addrs.first().copied().ok_or_else(|| {
        WgError::EndpointResolve(
            endpoint.to_string(),
            "DNS lookup returned no addresses".into(),
        )
    })
}

/// Resolve configured DNS servers to IP addresses. IP literals pass through.
pub(crate) async fn resolve_dns_servers(dns: &[String]) -> Result<Vec<IpAddr>, WgError> {
    let mut resolved: Vec<IpAddr> = Vec::new();
    for entry in dns {
        if let Ok(ip) = entry.trim().parse::<IpAddr>() {
            if !resolved.contains(&ip) {
                resolved.push(ip);
            }
            continue;
        }
        let host = entry.trim();
        let lookup = tokio::time::timeout(DNS_RESOLVE_TIMEOUT, tokio::net::lookup_host((host, 53)))
            .await
            .map_err(|_| WgError::Network(format!("DNS server lookup timed out for '{host}'")))?
            .map_err(|e| WgError::Network(format!("could not resolve DNS server '{host}': {e}")))?;
        let mut found_any = false;
        for addr in lookup {
            if !resolved.contains(&addr.ip()) {
                resolved.push(addr.ip());
                found_any = true;
            }
        }
        if !found_any {
            return Err(WgError::Network(format!(
                "DNS server '{host}' did not resolve to an IP address"
            )));
        }
    }
    if resolved.len() > 8 {
        resolved.truncate(8);
    }
    Ok(resolved)
}

// ---------------------------------------------------------------------------
// Default-route snapshot & physical path selection
// ---------------------------------------------------------------------------

/// One active default route (`0.0.0.0/0` or `::/0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RouteEntry {
    pub is_ipv6: bool,
    pub interface_index: u32,
    pub alias: String,
    pub description: String,
    pub next_hop: String,
    pub route_metric: u32,
    pub interface_metric: u32,
}

impl RouteEntry {
    pub(crate) fn effective_metric(&self) -> u32 {
        self.route_metric.saturating_add(self.interface_metric)
    }
}

#[derive(Debug, Deserialize)]
struct RawRoute {
    family: String,
    #[serde(rename = "ifIndex")]
    if_index: u32,
    #[serde(default)]
    alias: String,
    #[serde(default)]
    desc: String,
    #[serde(rename = "nextHop", default)]
    next_hop: String,
    #[serde(rename = "routeMetric", default)]
    route_metric: u32,
    #[serde(rename = "ifMetric", default)]
    interface_metric: u32,
}

const QUERY_ROUTES_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$out = New-Object System.Collections.ArrayList
$desc = @{}
Get-NetAdapter -ErrorAction SilentlyContinue | ForEach-Object { $desc[[int]$_.ifIndex] = [string]$_.InterfaceDescription }
foreach ($fam in @('IPv4','IPv6')) {
  $prefix = if ($fam -eq 'IPv4') { '0.0.0.0/0' } else { '::/0' }
  $metrics = @{}
  Get-NetIPInterface -AddressFamily $fam -PolicyStore ActiveStore -ErrorAction SilentlyContinue | ForEach-Object { $metrics[[int]$_.ifIndex] = [int]$_.InterfaceMetric }
  $rs = Get-NetRoute -AddressFamily $fam -DestinationPrefix $prefix -PolicyStore ActiveStore -ErrorAction SilentlyContinue
  foreach ($r in $rs) {
    $idx = [int]$r.InterfaceIndex
    $im = 0
    if ($metrics.ContainsKey($idx)) { $im = [int]$metrics[$idx] } elseif ($null -ne $r.InterfaceMetric) { $im = [int]$r.InterfaceMetric }
    $d = ''
    if ($desc.ContainsKey($idx)) { $d = [string]$desc[$idx] }
    [void]$out.Add([pscustomobject]@{ family=$fam; ifIndex=$idx; alias=[string]$r.InterfaceAlias; desc=$d; nextHop=[string]$r.NextHop; routeMetric=[int]$r.RouteMetric; ifMetric=$im })
  }
}
ConvertTo-Json -InputObject @($out) -Compress
"#;

/// Parse the JSON printed by `QUERY_ROUTES_SCRIPT`.
pub(crate) fn parse_routes_json(text: &str) -> Result<Vec<RouteEntry>, WgError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let value: serde_json::Value = serde_json::from_str(trimmed)?;
    let items = match value {
        serde_json::Value::Null => Vec::new(),
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(_) => vec![value],
        _ => {
            return Err(WgError::Network(
                "unexpected route query output from PowerShell".into(),
            ));
        }
    };
    let mut routes = Vec::with_capacity(items.len());
    for item in items {
        let raw: RawRoute = serde_json::from_value(item)?;
        let is_ipv6 = match raw.family.trim().to_ascii_lowercase().as_str() {
            "ipv6" | "internetwork6" => true,
            "ipv4" | "internetwork" | "" => false,
            other => {
                return Err(WgError::Network(format!(
                    "unexpected address family '{other}' in route data"
                )));
            }
        };
        routes.push(RouteEntry {
            is_ipv6,
            interface_index: raw.if_index,
            alias: raw.alias,
            description: raw.desc,
            next_hop: raw.next_hop,
            route_metric: raw.route_metric,
            interface_metric: raw.interface_metric,
        });
    }
    Ok(routes)
}

/// Read active IPv4 and IPv6 default routes (read-only).
pub(crate) async fn query_default_routes() -> Result<Vec<RouteEntry>, WgError> {
    let text = run_powershell(QUERY_ROUTES_SCRIPT).await?;
    parse_routes_json(&text)
}

pub(crate) fn is_our_adapter(route: &RouteEntry) -> bool {
    route.alias.eq_ignore_ascii_case(ADAPTER_NAME)
        || route
            .description
            .to_ascii_lowercase()
            .contains(&ADAPTER_DESCRIPTION.to_ascii_lowercase())
}

/// Heuristic used only to avoid using another VPN adapter as the physical
/// underlay for the built-in tunnel.
fn is_vpn_like_route(route: &RouteEntry) -> bool {
    let haystack = format!("{} {}", route.alias, route.description).to_ascii_lowercase();
    [
        "nordlynx",
        "nordvpn",
        "openvpn",
        "tap-",
        "wireguard",
        "wintun",
        "oxidbit",
    ]
    .iter()
    .any(|needle| haystack.contains(needle))
}

/// Choose the best non-VPN default route for the endpoint's address family.
/// This route is used only to add a host route (`endpoint/32` or `/128`) so the
/// encrypted WireGuard UDP packets can leave through the physical NIC.
pub(crate) fn choose_physical_route(
    routes: &[RouteEntry],
    want_ipv6: bool,
) -> Result<RouteEntry, WgError> {
    let family_routes: Vec<&RouteEntry> = routes
        .iter()
        .filter(|r| r.is_ipv6 == want_ipv6 && !r.next_hop.trim().is_empty() && !is_our_adapter(r))
        .collect();

    let mut physical: Vec<&RouteEntry> = family_routes
        .iter()
        .copied()
        .filter(|r| !is_vpn_like_route(r))
        .collect();
    physical.sort_by_key(|r| r.effective_metric());

    if let Some(best) = physical.first() {
        return Ok((*best).clone());
    }

    if let Some(vpn) = family_routes.iter().find(|r| is_vpn_like_route(r)) {
        let name = if vpn.alias.is_empty() {
            vpn.description.clone()
        } else {
            vpn.alias.clone()
        };
        return Err(WgError::ConflictingVpn(name));
    }

    Err(WgError::NoPhysicalRoute)
}

// ---------------------------------------------------------------------------
// Adapter configuration commands
// ---------------------------------------------------------------------------

/// Apply IP addresses (CIDR) to the Wintun adapter. Existing addresses on our
/// own adapter are treated as success so a stale adapter can be reused.
/// Every configured address is recorded in `plan` so cleanup removes it again
/// from our adapter only.
pub(crate) async fn add_ip_addresses(
    if_index: u32,
    addresses: &[String],
    plan: &mut CleanupPlan,
) -> Result<(), WgError> {
    for cidr in addresses {
        let net: IpNet = cidr
            .parse()
            .map_err(|_| WgError::Config(format!("invalid interface CIDR '{cidr}'")))?;
        let ip = net.addr().to_string();
        let prefix = net.prefix_len();
        let family = if net.addr().is_ipv4() { "IPv4" } else { "IPv6" };
        let script = format!(
            "$ErrorActionPreference='Stop'; New-NetIPAddress -InterfaceIndex {if_index} -AddressFamily {family} -IPAddress {ip_q} -PrefixLength {prefix} -PolicyStore ActiveStore -ErrorAction Stop | Out-Null",
            ip_q = ps_quote(&ip)
        );
        if let Err(err) = run_powershell(&script).await {
            // A stale adapter from a crashed session may already have the IP.
            let check = format!(
                "$ErrorActionPreference='SilentlyContinue'; $a = Get-NetIPAddress -InterfaceIndex {if_index} -IPAddress {ip_q} -ErrorAction SilentlyContinue; if ($a) {{ 'exists' }}",
                ip_q = ps_quote(&ip)
            );
            let exists = run_powershell(&check)
                .await
                .map(|out| out.contains("exists"))
                .unwrap_or(false);
            if !exists {
                return Err(WgError::Network(format!(
                    "could not assign {cidr} to adapter: {err}"
                )));
            }
        }
        plan.record_address(ip);
    }
    Ok(())
}

/// Configure MTU and the interface metric (low metric so the tunnel wins).
///
/// When `require_ipv6` is true (the config routes IPv6 through the tunnel),
/// failing to configure IPv6 is an error so IPv6 cannot silently fall back to
/// the physical adapter.
pub(crate) async fn configure_interface(
    if_index: u32,
    mtu: u16,
    interface_metric: u32,
    require_ipv6: bool,
    plan: &mut CleanupPlan,
) -> Result<(), WgError> {
    let script = format!(
        "$ErrorActionPreference='Stop'; Set-NetIPInterface -InterfaceIndex {if_index} -AddressFamily IPv4 -NlMtuBytes {mtu} -InterfaceMetric {interface_metric} -AutomaticMetric Disabled -PolicyStore ActiveStore -ErrorAction Stop | Out-Null"
    );
    run_powershell(&script)
        .await
        .map_err(|e| WgError::Network(format!("could not configure the tunnel interface: {e}")))?;
    // The IPv4 metric/MTU changed; record it so cleanup restores automatic
    // interface settings even if the IPv6 command below fails.
    plan.reset_interface = true;

    let script6 = format!(
        "$ErrorActionPreference='Stop'; Set-NetIPInterface -InterfaceIndex {if_index} -AddressFamily IPv6 -NlMtuBytes {mtu} -InterfaceMetric {interface_metric} -AutomaticMetric Disabled -PolicyStore ActiveStore -ErrorAction Stop | Out-Null"
    );
    if let Err(err) = run_powershell(&script6).await {
        if require_ipv6 {
            return Err(WgError::Network(format!(
                "could not configure IPv6 on the tunnel interface (required by AllowedIPs): {err}"
            )));
        }
        tracing::debug!(error = %err, "IPv6 interface configuration skipped");
    }
    Ok(())
}

fn next_hop_for_family(is_ipv6: bool) -> &'static str {
    if is_ipv6 { "::" } else { "0.0.0.0" }
}

/// Add a route and, on success, record it in `plan` for cleanup.
pub(crate) async fn add_route(
    plan: &mut CleanupPlan,
    prefix: &str,
    if_index: u32,
    next_hop: &str,
    route_metric: u32,
    pin_next_hop: bool,
    force_replace: bool,
) -> Result<(), WgError> {
    let mut script = String::from("$ErrorActionPreference='Stop'; ");
    if force_replace {
        // Only used for routes on our freshly created Wintun adapter; clears
        // stale routes left behind by an earlier crashed session.
        script.push_str(&format!(
            "Remove-NetRoute -DestinationPrefix {prefix_q} -InterfaceIndex {if_index} -PolicyStore ActiveStore -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; ",
            prefix_q = ps_quote(prefix)
        ));
    }
    script.push_str(&format!(
        "New-NetRoute -DestinationPrefix {prefix_q} -InterfaceIndex {if_index} -NextHop {nh_q} -RouteMetric {route_metric} -PolicyStore ActiveStore -ErrorAction Stop | Out-Null",
        prefix_q = ps_quote(prefix),
        nh_q = ps_quote(next_hop)
    ));

    match run_powershell(&script).await {
        Ok(_) => {
            plan.record_route(
                prefix.to_string(),
                if_index,
                pin_next_hop.then(|| next_hop.to_string()),
            );
            Ok(())
        }
        Err(err) => {
            // An identical pre-existing route (for example left by a previous
            // run) is acceptable; record it so cleanup removes it.
            let msg = err.to_string().to_ascii_lowercase();
            if msg.contains("already exists") {
                plan.record_route(
                    prefix.to_string(),
                    if_index,
                    pin_next_hop.then(|| next_hop.to_string()),
                );
                Ok(())
            } else {
                Err(WgError::Network(format!(
                    "could not add route {prefix} via interface {if_index}: {err}"
                )))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Cleanup plan
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RouteRemoval {
    pub prefix: String,
    pub if_index: u32,
    pub next_hop: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CleanupPlan {
    pub routes: Vec<RouteRemoval>,
    pub added_addresses: Vec<String>,
    pub wintun_if_index: Option<u32>,
    pub wintun_alias: String,
    pub reset_dns: bool,
    pub reset_interface: bool,
}

impl CleanupPlan {
    pub(crate) fn record_route(&mut self, prefix: String, if_index: u32, next_hop: Option<String>) {
        let removal = RouteRemoval {
            prefix,
            if_index,
            next_hop,
        };
        if !self.routes.contains(&removal) {
            self.routes.push(removal);
        }
    }

    pub(crate) fn record_address(&mut self, ip: String) {
        if !self.added_addresses.contains(&ip) {
            self.added_addresses.push(ip);
        }
    }

    pub(crate) fn needs_cleanup(&self) -> bool {
        !self.routes.is_empty()
            || (self.wintun_if_index.is_some()
                && (self.reset_dns || self.reset_interface || !self.added_addresses.is_empty()))
    }
}

fn cleanup_script(plan: &CleanupPlan) -> String {
    let mut script = String::from("$ErrorActionPreference='SilentlyContinue'; ");
    // Remove tunnel routes before the endpoint bypass route.
    for route in plan.routes.iter().rev() {
        let prefix_q = ps_quote(&route.prefix);
        let next_hop_clause = match &route.next_hop {
            Some(nh) => format!(" -NextHop {}", ps_quote(nh)),
            None => String::new(),
        };
        script.push_str(&format!(
            "Remove-NetRoute -DestinationPrefix {prefix_q} -InterfaceIndex {idx}{next_hop_clause} -PolicyStore ActiveStore -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; ",
            idx = route.if_index
        ));
    }
    if let Some(idx) = plan.wintun_if_index {
        for ip in &plan.added_addresses {
            script.push_str(&format!(
                "Remove-NetIPAddress -InterfaceIndex {idx} -IPAddress {ip_q} -PolicyStore ActiveStore -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; ",
                ip_q = ps_quote(ip)
            ));
        }
        if plan.reset_dns {
            script.push_str(&format!(
                "Set-DnsClientServerAddress -InterfaceIndex {idx} -ResetServerAddresses -ErrorAction SilentlyContinue | Out-Null; "
            ));
        }
        if plan.reset_interface {
            script.push_str(&format!(
                "Set-NetIPInterface -InterfaceIndex {idx} -AddressFamily IPv4 -AutomaticMetric Enabled -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Out-Null; Set-NetIPInterface -InterfaceIndex {idx} -AddressFamily IPv6 -AutomaticMetric Enabled -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Out-Null; "
            ));
        }
    }
    script
}

/// Script that removes stale state left only by the OxidBit Wintun adapter
/// after a crash. It filters by both the exact adapter name and description,
/// and never touches NordVPN, TAP, OpenVPN or physical adapters.
pub(crate) fn stale_cleanup_script() -> String {
    format!(
        "$ErrorActionPreference='SilentlyContinue'; $a = Get-NetAdapter -Name {name} -ErrorAction SilentlyContinue | Where-Object {{ $_.InterfaceDescription -eq {desc} }} | Select-Object -First 1; if ($a) {{ $idx = [int]$a.ifIndex; Get-NetRoute -InterfaceIndex $idx -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Remove-NetRoute -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; Get-NetIPAddress -InterfaceIndex $idx -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Remove-NetIPAddress -Confirm:$false -ErrorAction SilentlyContinue | Out-Null; Set-DnsClientServerAddress -InterfaceIndex $idx -ResetServerAddresses -ErrorAction SilentlyContinue | Out-Null; Set-NetIPInterface -InterfaceIndex $idx -AddressFamily IPv4 -AutomaticMetric Enabled -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Out-Null; Set-NetIPInterface -InterfaceIndex $idx -AddressFamily IPv6 -AutomaticMetric Enabled -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Out-Null; Remove-NetAdapter -Name $a.Name -Confirm:$false -ErrorAction SilentlyContinue | Out-Null }}",
        name = ps_quote(ADAPTER_NAME),
        desc = ps_quote(ADAPTER_DESCRIPTION)
    )
}

/// Remove stale routes, addresses, DNS and the Wintun adapter left by a
/// previous crashed OxidBit session. Only the exact OxidBit adapter is touched.
pub async fn cleanup_stale_state() -> Result<(), WgError> {
    if !is_elevated() {
        return Err(WgError::NotElevated);
    }
    let script = stale_cleanup_script();
    run_powershell(&script).await.map(|_| ())
}

/// Remove routes and DNS entries added by setup. Safe to call more than once.
pub(crate) async fn run_cleanup_async(plan: &CleanupPlan) {
    if !plan.needs_cleanup() {
        return;
    }
    let script = cleanup_script(plan);
    if let Err(err) = run_powershell(&script).await {
        tracing::debug!(error = %err, "best-effort tunnel route cleanup failed");
    }
}

/// Blocking cleanup used from Drop fallback paths.
pub(crate) fn run_cleanup_sync(plan: &CleanupPlan) {
    if !plan.needs_cleanup() {
        return;
    }
    let script = cleanup_script(plan);
    if let Err(err) = run_powershell_sync(&script) {
        tracing::debug!(error = %err, "best-effort synchronous tunnel cleanup failed");
    }
}

/// Convenience for callers that only need the next hop placeholder per family.
pub(crate) fn tunnel_next_hop(is_ipv6: bool) -> &'static str {
    next_hop_for_family(is_ipv6)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(
        is_ipv6: bool,
        idx: u32,
        alias: &str,
        desc: &str,
        nh: &str,
        rm: u32,
        im: u32,
    ) -> RouteEntry {
        RouteEntry {
            is_ipv6,
            interface_index: idx,
            alias: alias.into(),
            description: desc.into(),
            next_hop: nh.into(),
            route_metric: rm,
            interface_metric: im,
        }
    }

    #[test]
    fn embedded_wintun_is_a_real_dll() {
        assert!(EMBEDDED_WINTUN.len() > 100_000);
        assert_eq!(&EMBEDDED_WINTUN[..2], b"MZ");
    }

    #[test]
    fn route_json_parses_array_single_and_empty() {
        let array = r#"[{"family":"IPv4","ifIndex":5,"alias":"Ethernet","desc":"Intel(R) Ethernet","nextHop":"10.0.0.1","routeMetric":0,"ifMetric":20},{"family":"IPv6","ifIndex":5,"alias":"Ethernet","desc":"Intel(R) Ethernet","nextHop":"fe80::1","routeMetric":0,"ifMetric":20}]"#;
        let routes = parse_routes_json(array).unwrap();
        assert_eq!(routes.len(), 2);
        assert!(!routes[0].is_ipv6);
        assert!(routes[1].is_ipv6);
        assert_eq!(routes[0].effective_metric(), 20);

        let single = r#"{"family":"IPv4","ifIndex":36,"alias":"NordLynx","desc":"NordLynx Tunnel","nextHop":"100.64.0.1","routeMetric":1,"ifMetric":5}"#;
        let routes = parse_routes_json(single).unwrap();
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].alias, "NordLynx");
        assert_eq!(routes[0].effective_metric(), 6);

        assert!(parse_routes_json("").unwrap().is_empty());
        assert!(parse_routes_json("[]").unwrap().is_empty());
        assert!(parse_routes_json("null").unwrap().is_empty());
        assert!(parse_routes_json("not json").is_err());
    }

    #[test]
    fn physical_route_prefers_real_nic_even_when_vpn_metric_is_lower() {
        let routes = vec![
            route(false, 36, "NordLynx", "NordLynx Tunnel", "100.64.0.1", 1, 5),
            route(
                false,
                5,
                "Ethernet",
                "Intel(R) Ethernet Controller",
                "10.0.0.1",
                0,
                20,
            ),
        ];
        let chosen = choose_physical_route(&routes, false).unwrap();
        assert_eq!(chosen.alias, "Ethernet");
        assert_eq!(chosen.next_hop, "10.0.0.1");
    }

    #[test]
    fn physical_route_fails_when_only_another_vpn_is_available() {
        let routes = vec![route(
            false,
            9,
            "NordVPN",
            "OpenVPN Data Channel Offload for NordVPN",
            "10.8.0.1",
            0,
            5,
        )];
        match choose_physical_route(&routes, false) {
            Err(WgError::ConflictingVpn(name)) => assert!(name.contains("NordVPN")),
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn physical_route_ignores_our_own_adapter_and_wrong_family() {
        let routes = vec![
            route(
                false,
                40,
                "OxidBit VPN",
                "OxidBit WireGuard",
                "0.0.0.0",
                0,
                5,
            ),
            route(false, 5, "Ethernet", "Realtek", "10.0.0.1", 0, 25),
            route(true, 5, "Ethernet", "Realtek", "fe80::1", 0, 25),
        ];
        assert_eq!(
            choose_physical_route(&routes, false).unwrap().alias,
            "Ethernet"
        );
        let v6 = choose_physical_route(&routes, true).unwrap();
        assert!(v6.is_ipv6);
        assert_eq!(v6.next_hop, "fe80::1");
        assert!(matches!(
            choose_physical_route(&routes[..1], false),
            Err(WgError::NoPhysicalRoute)
        ));
    }

    #[test]
    fn physical_route_picks_lowest_metric_physical_default() {
        let routes = vec![
            route(false, 6, "Wi-Fi", "Intel Wi-Fi", "192.168.1.1", 0, 50),
            route(false, 5, "Ethernet", "Intel Ethernet", "10.0.0.1", 0, 20),
            route(false, 7, "Ethernet 2", "USB Ethernet", "10.1.0.1", 0, 20),
        ];
        let chosen = choose_physical_route(&routes, false).unwrap();
        assert_eq!(chosen.interface_index, 5);
    }

    #[test]
    fn cleanup_plan_dedupes_and_orders_routes() {
        let mut plan = CleanupPlan::default();
        assert!(!plan.needs_cleanup());
        plan.record_route("0.0.0.0/0".into(), 40, None);
        plan.record_route("1.2.3.4/32".into(), 5, Some("10.0.0.1".into()));
        plan.record_route("0.0.0.0/0".into(), 40, None);
        assert!(plan.needs_cleanup());
        assert_eq!(plan.routes.len(), 2);
        plan.wintun_if_index = Some(40);
        plan.reset_dns = true;
        plan.reset_interface = true;
        plan.record_address("10.7.0.2".into());
        plan.record_address("10.7.0.2".into());
        let script = cleanup_script(&plan);
        let endpoint_pos = script.find("1.2.3.4/32").unwrap();
        let tunnel_pos = script.find("0.0.0.0/0").unwrap();
        assert!(
            endpoint_pos < tunnel_pos,
            "endpoint rule should be removed last"
        );
        assert!(script.contains("ResetServerAddresses"));
        assert!(script.contains("-NextHop '10.0.0.1'"));
        assert!(script.contains(
            "Remove-NetIPAddress -InterfaceIndex 40 -IPAddress '10.7.0.2'"
        ));
        assert_eq!(script.matches("10.7.0.2").count(), 1);
        assert!(script.contains(
            "Set-NetIPInterface -InterfaceIndex 40 -AddressFamily IPv4 -AutomaticMetric Enabled"
        ));
        // Tunnel route has no pinned next hop.
        let tunnel_fragment =
            &script[tunnel_pos..tunnel_pos + script[tunnel_pos..].find("; ").unwrap()];
        assert!(!tunnel_fragment.contains("-NextHop"));
        // Cleanup only touches interface 40 (our adapter) and interface 5
        // (the endpoint bypass route). No other adapters or VPNs are touched.
        for foreign in ["NordLynx", "NordVPN", "TAP-", "OpenVPN", "Ethernet"] {
            assert!(!script.contains(foreign), "cleanup script touched {foreign}");
        }
        assert!(!script.contains("-InterfaceIndex 5 -AddressFamily"));
    }

    #[test]
    fn cleanup_plan_requires_interface_for_address_and_dns_cleanup() {
        let mut plan = CleanupPlan::default();
        plan.reset_dns = true;
        plan.reset_interface = true;
        plan.record_address("10.7.0.2".into());
        assert!(!plan.needs_cleanup());
        plan.wintun_if_index = Some(40);
        assert!(plan.needs_cleanup());
    }

    #[test]
    fn stale_cleanup_script_targets_only_the_oxidbit_adapter() {
        let script = stale_cleanup_script();
        assert!(script.contains("Get-NetAdapter -Name 'OxidBit VPN'"));
        assert!(script.contains("$_.InterfaceDescription -eq 'OxidBit WireGuard'"));
        assert!(script.contains("Select-Object -First 1"));
        assert!(script.contains("if ($a)"));
        assert!(script.contains("Remove-NetAdapter -Name $a.Name"));
        assert!(script.contains("Get-NetRoute -InterfaceIndex $idx"));
        assert!(script.contains("Get-NetIPAddress -InterfaceIndex $idx"));
        assert!(script.contains("Set-DnsClientServerAddress -InterfaceIndex $idx"));
        for foreign in ["NordLynx", "NordVPN", "TAP-", "OpenVPN", "Ethernet"] {
            assert!(!script.contains(foreign), "stale cleanup touched {foreign}");
        }
        assert!(!script.contains("Remove-NetRoute -DestinationPrefix"));
        assert!(!script.contains("Get-NetRoute -AddressFamily"));
    }

    #[test]
    fn powershell_quote_escapes_single_quotes() {
        assert_eq!(ps_quote("a'b"), "'a''b'");
        assert_eq!(ps_quote("plain"), "'plain'");
    }

    #[test]
    fn vpn_like_markers() {
        assert!(is_vpn_like_route(&route(
            false,
            9,
            "Local Area Connection 3",
            "TAP-NordVPN Windows Adapter V9",
            "10.8.0.1",
            0,
            5
        )));
        assert!(is_vpn_like_route(&route(
            false,
            36,
            "NordLynx",
            "NordLynx Tunnel",
            "100.64.0.1",
            1,
            5
        )));
        assert!(!is_vpn_like_route(&route(
            false,
            5,
            "Ethernet",
            "Intel(R) Ethernet Controller (3) I225-V",
            "10.0.0.1",
            0,
            20
        )));
    }

    #[test]
    fn cleanup_noop_when_empty() {
        let plan = CleanupPlan::default();
        assert!(!plan.needs_cleanup());
    }

    /// Extracts the embedded DLL into the app runtime directory. Run manually:
    /// `cargo test -p oxidbit-wireguard -- --ignored live_extract_wintun`.
    #[test]
    #[ignore]
    fn live_extract_wintun_dll() {
        let path = wintun_dll_path().expect("extract wintun.dll");
        let bytes = std::fs::read(&path).expect("read extracted dll");
        assert_eq!(bytes, EMBEDDED_WINTUN);
        // Loading resolves every Wintun export we use and does not need admin
        // rights (creating an adapter does).
        // SAFETY: the path is the embedded, signed Wintun DLL from wintun.net.
        let _wintun = unsafe { wintun::load_from_path(&path) }.expect("load wintun.dll exports");
        eprintln!(
            "wintun extracted and loaded from {} ({} bytes), elevated={}",
            path.display(),
            bytes.len(),
            is_elevated()
        );
    }

    /// Read-only smoke test against the live system. Not run by default:
    /// `cargo test -p oxidbit-wireguard -- --ignored live_query_routes_readonly`.
    #[tokio::test]
    #[ignore]
    async fn live_query_routes_readonly() {
        let routes = query_default_routes().await.expect("route query works");
        assert!(!routes.is_empty(), "expected at least one default route");
        for r in &routes {
            eprintln!(
                "{} if={} alias={} desc={} nh={} metric={}+{}={}",
                if r.is_ipv6 { "v6" } else { "v4" },
                r.interface_index,
                r.alias,
                r.description,
                r.next_hop,
                r.route_metric,
                r.interface_metric,
                r.effective_metric()
            );
        }
    }
}
