//! Live Windows adapter, route, and DNS inspection plus pure classification helpers.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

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

fn json_u32(v: &Value, key: &str) -> Option<u32> {
    let value = v.get(key)?;
    if let Some(n) = value.as_u64() {
        return u32::try_from(n).ok();
    }
    if let Some(n) = value.as_i64() {
        return u32::try_from(n.max(0)).ok();
    }
    value.as_str().and_then(|s| s.trim().parse::<u32>().ok())
}

fn json_string(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_string_list(v: &Value, key: &str) -> Vec<String> {
    let Some(value) = v.get(key) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut push = |s: String| {
        let s = s.trim().to_owned();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    match value {
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => push(s.clone()),
                    Value::Number(n) => push(n.to_string()),
                    _ => {}
                }
            }
        }
        Value::String(s) => push(s.clone()),
        _ => {}
    }
    out
}

/// `ConvertTo-Json` can collapse a one-element array into an object/string.
fn lenient_array<'a>(v: Option<&'a Value>) -> Vec<&'a Value> {
    match v {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(_)) => vec![v.unwrap()],
        _ => Vec::new(),
    }
}

/// Parse the JSON printed by the snapshot PowerShell script.
pub(crate) fn parse_snapshot_json(
    text: &str,
) -> Result<(Vec<AdapterInfo>, Vec<DefaultRoute>), VpnError> {
    let cleaned = text.trim().trim_start_matches('\u{feff}');
    let start = cleaned.find('{').ok_or_else(|| {
        VpnError::Inspect(format!(
            "unexpected network snapshot output: {}",
            snippet(cleaned)
        ))
    })?;
    let end = cleaned.rfind('}').ok_or_else(|| {
        VpnError::Inspect(format!(
            "incomplete network snapshot output: {}",
            snippet(cleaned)
        ))
    })?;
    if end < start {
        return Err(VpnError::Inspect(
            "malformed network snapshot output".to_string(),
        ));
    }
    let root: Value = serde_json::from_str(&cleaned[start..=end])
        .map_err(|e| VpnError::Inspect(format!("cannot parse network snapshot JSON: {e}")))?;

    let mut adapters = Vec::new();
    for item in lenient_array(root.get("adapters")) {
        if !item.is_object() {
            continue;
        }
        let name = json_string(item, "name");
        let description = json_string(item, "description");
        let if_index = json_u32(item, "if_index").unwrap_or(0);
        if if_index == 0 && name.is_empty() {
            continue;
        }
        let status = json_string(item, "status");
        let ipv4 = json_string_list(item, "ipv4");
        let ipv6 = json_string_list(item, "ipv6");
        let dns = json_string_list(item, "dns");
        let metric = json_u32(item, "interface_metric");
        adapters.push(make_adapter(
            name,
            description,
            if_index,
            status,
            ipv4,
            ipv6,
            dns,
            metric,
        ));
    }

    let mut routes = Vec::new();
    for item in lenient_array(root.get("default_routes")) {
        if !item.is_object() {
            continue;
        }
        let interface_metric = json_u32(item, "interface_metric").unwrap_or(0);
        let route_metric = json_u32(item, "route_metric").unwrap_or(0);
        let effective_metric = json_u32(item, "effective_metric")
            .unwrap_or_else(|| route_metric.saturating_add(interface_metric));
        routes.push(DefaultRoute {
            interface_index: json_u32(item, "interface_index").unwrap_or(0),
            interface_alias: json_string(item, "interface_alias"),
            next_hop: json_string(item, "next_hop"),
            route_metric,
            interface_metric,
            effective_metric,
        });
    }
    // Stable best-first ordering: lowest effective metric wins.
    routes.sort_by_key(|r| r.effective_metric);
    Ok((adapters, routes))
}

fn snippet(s: &str) -> String {
    let mut out: String = s.chars().take(200).collect();
    if s.chars().count() > 200 {
        out.push('…');
    }
    out.replace(['\r', '\n'], " ")
}

#[cfg(windows)]
const SNAPSHOT_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$metrics = @{}
Get-NetIPInterface -AddressFamily IPv4 -ErrorAction SilentlyContinue | ForEach-Object { $metrics[[int]$_.InterfaceIndex] = [int]$_.InterfaceMetric }
$dnsMap = @{}
# Get-DnsClientServerAddress has InterfaceIndex, not the ifIndex alias.
Get-DnsClientServerAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | ForEach-Object { $dnsMap[[int]$_.InterfaceIndex] = @($_.ServerAddresses | Where-Object { $_ }) }
$adapters = @(Get-NetAdapter -ErrorAction SilentlyContinue | ForEach-Object {
  $idx = [int]$_.InterfaceIndex
  $v4 = @(Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.AddressState -ne 'Tentative' } | ForEach-Object { [string]$_.IPAddress })
  $v6 = @(Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv6 -ErrorAction SilentlyContinue | Where-Object { $_.AddressState -ne 'Tentative' -and $_.IPAddress -notlike 'fe80*' } | ForEach-Object { [string]$_.IPAddress })
  $dns = @()
  if ($dnsMap.ContainsKey($idx)) { $dns = @($dnsMap[$idx]) }
  $metric = $null
  if ($metrics.ContainsKey($idx)) { $metric = [int]$metrics[$idx] }
  [pscustomobject]@{ name = [string]$_.Name; description = [string]$_.InterfaceDescription; if_index = $idx; status = [string]$_.Status; ipv4 = $v4; ipv6 = $v6; dns = $dns; interface_metric = $metric }
})
$routes = @(Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | ForEach-Object {
  $idx = [int]$_.InterfaceIndex
  $im = 0
  if ($metrics.ContainsKey($idx)) { $im = [int]$metrics[$idx] }
  $rm = [int]$_.RouteMetric
  [pscustomobject]@{ interface_index = $idx; interface_alias = [string]$_.InterfaceAlias; next_hop = [string]$_.NextHop; route_metric = $rm; interface_metric = $im; effective_metric = ($rm + $im) }
})
[pscustomobject]@{ adapters = $adapters; default_routes = $routes } | ConvertTo-Json -Depth 5 -Compress
"#;

/// Snapshot of live adapter and default-route state.
#[derive(Clone, Debug, Default)]
pub(crate) struct NetworkSnapshot {
    pub adapters: Vec<AdapterInfo>,
    pub default_routes: Vec<DefaultRoute>,
}

/// Persistent, hidden PowerShell helper for fast repeated network snapshots.
///
/// Starting PowerShell and autoloading the NetAdapter/NetTCPIP modules costs
/// about 3.5 seconds per call. The helper is started once, keeps those modules
/// loaded, and answers each `SNAP` request with the same JSON snapshot in a
/// fraction of a second. If the helper dies or wedges, it is killed and the
/// error is returned; the gate fails closed and the next poll starts a new one.
#[cfg(windows)]
mod ps_helper {
    use super::{SNAPSHOT_SCRIPT, snippet};
    use std::process::Stdio;
    use std::sync::OnceLock;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
    use tokio::process::{Child, ChildStdin, ChildStdout, Command};
    use tokio::sync::Mutex;

    use crate::types::VpnError;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const READY_MARK: &str = "OXIDBIT_HELPER_READY";
    const BEGIN_MARK: &str = "OXIDBIT_SNAPSHOT_BEGIN";
    const END_MARK: &str = "OXIDBIT_SNAPSHOT_END";
    const QUERY: &str = "SNAP";
    const READY_TIMEOUT: Duration = Duration::from_secs(10);
    const QUERY_TIMEOUT: Duration = Duration::from_secs(5);
    const LOCK_TIMEOUT: Duration = Duration::from_secs(12);

    struct Helper {
        child: Child,
        stdin: ChildStdin,
        lines: Lines<BufReader<ChildStdout>>,
    }

    static HELPER: OnceLock<Mutex<Option<Helper>>> = OnceLock::new();

    fn helper_script() -> String {
        format!(
            "$ErrorActionPreference = 'SilentlyContinue'\n\
$ProgressPreference = 'SilentlyContinue'\n\
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
$snap = {{\n{SNAPSHOT_SCRIPT}\n}}\n\
[Console]::Out.WriteLine('{READY_MARK}')\n\
[Console]::Out.Flush()\n\
while ($true) {{\n\
  $line = [Console]::In.ReadLine()\n\
  if ($null -eq $line) {{ break }}\n\
  if ($line.Trim() -ne '{QUERY}') {{ continue }}\n\
  try {{\n\
    $json = & $snap\n\
    if ($null -eq $json) {{ $json = '{{}}' }}\n\
    [Console]::Out.WriteLine('{BEGIN_MARK}')\n\
    [Console]::Out.WriteLine([string]$json)\n\
    [Console]::Out.WriteLine('{END_MARK}')\n\
  }} catch {{\n\
    [Console]::Out.WriteLine('{BEGIN_MARK}')\n\
    [Console]::Out.WriteLine('OXIDBIT_HELPER_ERROR ' + $_.Exception.Message)\n\
    [Console]::Out.WriteLine('{END_MARK}')\n\
  }}\n\
  [Console]::Out.Flush()\n\
}}\n"
        )
    }

    /// Base64 of the UTF-16LE encoding of `text`, which `-EncodedCommand` expects.
    fn base64_utf16le(text: &str) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    impl Helper {
        async fn spawn() -> Result<Self, String> {
            let encoded = base64_utf16le(&helper_script());
            let mut cmd = Command::new("powershell.exe");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &encoded,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true);
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("cannot start PowerShell: {e}"))?;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| "PowerShell stdin unavailable".to_string())?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "PowerShell stdout unavailable".to_string())?;
            let mut lines = BufReader::new(stdout).lines();
            let ready = tokio::time::timeout(READY_TIMEOUT, async {
                loop {
                    match lines.next_line().await {
                        Ok(Some(line)) => {
                            if line.trim() == READY_MARK {
                                return Ok(());
                            }
                        }
                        Ok(None) => {
                            return Err(
                                "PowerShell network helper exited before it was ready".to_string()
                            );
                        }
                        Err(e) => {
                            return Err(format!(
                                "cannot read PowerShell network helper output: {e}"
                            ));
                        }
                    }
                }
            })
            .await;
            match ready {
                Ok(Ok(())) => Ok(Self {
                    child,
                    stdin,
                    lines,
                }),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("PowerShell network helper did not become ready in time".to_string()),
            }
        }

        async fn query(&mut self) -> Result<String, String> {
            self.stdin
                .write_all(format!("{QUERY}\n").as_bytes())
                .await
                .map_err(|e| {
                    format!("cannot send a request to the PowerShell network helper: {e}")
                })?;
            self.stdin
                .flush()
                .await
                .map_err(|e| format!("cannot flush the PowerShell network helper request: {e}"))?;
            let read =
                tokio::time::timeout(QUERY_TIMEOUT, async {
                    loop {
                        match self.lines.next_line().await {
                            Ok(Some(line)) => {
                                if line.trim() == BEGIN_MARK {
                                    break;
                                }
                            }
                            Ok(None) => {
                                return Err("PowerShell network helper exited during a snapshot"
                                    .to_string());
                            }
                            Err(e) => {
                                return Err(format!(
                                    "cannot read PowerShell network helper output: {e}"
                                ));
                            }
                        }
                    }
                    let mut body = Vec::new();
                    loop {
                        match self.lines.next_line().await {
                            Ok(Some(line)) => {
                                if line.trim() == END_MARK {
                                    break;
                                }
                                body.push(line);
                            }
                            Ok(None) => {
                                return Err("PowerShell network helper exited during a snapshot"
                                    .to_string());
                            }
                            Err(e) => {
                                return Err(format!(
                                    "cannot read PowerShell network helper output: {e}"
                                ));
                            }
                        }
                    }
                    Ok(body.join("\n"))
                })
                .await;
            match read {
                Ok(Ok(body)) => {
                    if let Some(rest) = body.trim().strip_prefix("OXIDBIT_HELPER_ERROR ") {
                        Err(format!(
                            "PowerShell network helper error: {}",
                            snippet(rest.trim())
                        ))
                    } else {
                        Ok(body)
                    }
                }
                Ok(Err(e)) => Err(e),
                Err(_) => Err(
                    "PowerShell network helper timed out while inspecting the network".to_string(),
                ),
            }
        }
    }

    pub(super) async fn snapshot_json() -> Result<String, VpnError> {
        let cell = HELPER.get_or_init(|| Mutex::new(None));
        let mut guard = match tokio::time::timeout(LOCK_TIMEOUT, cell.lock()).await {
            Ok(guard) => guard,
            Err(_) => return Err(VpnError::Inspect("network inspector is busy".to_string())),
        };
        let mut helper = match guard.take() {
            Some(helper) => helper,
            None => Helper::spawn().await.map_err(VpnError::Inspect)?,
        };
        match helper.query().await {
            Ok(json) => {
                *guard = Some(helper);
                Ok(json)
            }
            Err(err) => {
                // Kill the dead or wedged helper. The next poll starts a new one.
                let _ = helper.child.kill().await;
                Err(VpnError::Inspect(err))
            }
        }
    }
}

#[cfg(windows)]
pub(crate) async fn network_snapshot() -> Result<NetworkSnapshot, VpnError> {
    let stdout = ps_helper::snapshot_json().await?;
    let (adapters, default_routes) = parse_snapshot_json(&stdout)?;
    if adapters.is_empty() {
        return Err(VpnError::Inspect(format!(
            "no network adapters returned; {}",
            snippet(stdout.trim())
        )));
    }
    Ok(NetworkSnapshot {
        adapters,
        default_routes,
    })
}

#[cfg(not(windows))]
pub(crate) async fn network_snapshot() -> Result<NetworkSnapshot, VpnError> {
    Err(VpnError::Inspect(
        "Windows network inspection is only available on Windows".to_string(),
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

/// Choose the default route Windows will prefer: lowest `route_metric + interface_metric`.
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
    fn snapshot_script_reads_dns_by_interface_index() {
        // Get-DnsClientServerAddress objects have InterfaceIndex but no ifIndex
        // property. Using ifIndex collapses every adapter into key 0 and loses
        // all DNS servers, which closes the gate with a false "no DNS" error.
        let dns_line = SNAPSHOT_SCRIPT
            .lines()
            .find(|line| line.contains("Get-DnsClientServerAddress -AddressFamily"))
            .expect("snapshot script queries DNS");
        assert!(dns_line.contains("$_.InterfaceIndex"));
        assert!(!dns_line.contains("$_.ifIndex"));
        assert!(!SNAPSHOT_SCRIPT.contains("$_.ifIndex"));
    }

    #[test]
    fn parse_snapshot_handles_single_arrays_and_nulls() {
        let json = r#"{
            "adapters": {
                "name": "NordLynx",
                "description": "NordLynx Tunnel",
                "if_index": 36,
                "status": "Up",
                "ipv4": "100.127.215.139",
                "ipv6": null,
                "dns": "100.127.215.139",
                "interface_metric": 5
            },
            "default_routes": [
                {"interface_index": 36, "interface_alias": "NordLynx", "next_hop": "100.64.0.1", "route_metric": 1, "interface_metric": 5, "effective_metric": 6},
                {"interface_index": 5, "interface_alias": "Ethernet", "next_hop": "10.0.0.1", "route_metric": 0, "interface_metric": 20, "effective_metric": 20}
            ]
        }"#;
        let (adapters, routes) = parse_snapshot_json(json).unwrap();
        assert_eq!(adapters.len(), 1);
        assert_eq!(adapters[0].ipv4, vec!["100.127.215.139"]);
        assert_eq!(adapters[0].dns, vec!["100.127.215.139"]);
        assert!(adapters[0].is_nord_adapter);
        assert!(!adapters[0].is_builtin_adapter);
        assert_eq!(routes.len(), 2);
        assert_eq!(best_route(&routes).unwrap().interface_alias, "NordLynx");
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
}
