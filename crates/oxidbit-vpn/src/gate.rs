//! Gate evaluation: local adapter/route/DNS checks and multi-source exit IP verification.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::inspect::{
    best_route, is_nord_network, network_snapshot, normalize_asn_string, now_unix,
};
use crate::types::{
    AdapterInfo, CheckStatus, DefaultRoute, GateCheck, GateConfig, GateMode, GateReport,
    IpObservation, ObservationKind,
};

const USER_AGENT: &str = "OxidBit/0.1 VPN-verify";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);

// ---------------------------------------------------------------------------
// Local evaluation
// ---------------------------------------------------------------------------

/// Result of the local checks (adapter, default route, DNS).
#[derive(Clone, Debug, Default)]
struct LocalOutcome {
    open: bool,
    adapter: Option<AdapterInfo>,
    default_route: Option<DefaultRoute>,
    route_via_vpn: bool,
    checks: Vec<GateCheck>,
    blockers: Vec<String>,
}

fn push_local_check(
    checks: &mut Vec<GateCheck>,
    blockers: &mut Vec<String>,
    id: &str,
    label: &str,
    status: CheckStatus,
    detail: String,
) -> bool {
    if status == CheckStatus::Fail {
        blockers.push(format!("{label}: {detail}"));
    }
    checks.push(GateCheck::new(id, label, status, detail));
    status != CheckStatus::Fail
}

fn select_adapter<'a>(
    mode: GateMode,
    adapters: &'a [AdapterInfo],
    routes: &[DefaultRoute],
) -> Option<&'a AdapterInfo> {
    let matching: Vec<&AdapterInfo> = adapters
        .iter()
        .filter(|a| match mode {
            GateMode::NordApp => a.is_nord_adapter,
            GateMode::BuiltIn => a.is_builtin_adapter,
            GateMode::Direct => false,
        })
        .collect();
    let winner = best_route(routes);
    // Prefer a usable adapter that is also winning the default route.
    matching
        .iter()
        .copied()
        .find(|a| a.is_usable() && winner.is_some_and(|r| r.interface_index == a.if_index))
        .or_else(|| matching.iter().copied().find(|a| a.is_usable()))
        .or_else(|| matching.first().copied())
}

fn evaluate_local(
    mode: GateMode,
    adapters: &[AdapterInfo],
    routes: &[DefaultRoute],
) -> LocalOutcome {
    let mut checks = Vec::new();
    let mut blockers = Vec::new();
    if mode == GateMode::Direct {
        push_local_check(
            &mut checks,
            &mut blockers,
            "vpn_requirement",
            "VPN requirement",
            CheckStatus::Pass,
            "Off in direct mode. Torrents use the normal internet connection.".to_string(),
        );
        return LocalOutcome {
            open: true,
            adapter: None,
            default_route: best_route(routes).cloned(),
            route_via_vpn: false,
            checks,
            blockers,
        };
    }

    let winner = best_route(routes).cloned();
    let adapter = select_adapter(mode, adapters, routes).cloned();

    let mut adapter_ok = false;
    match &adapter {
        None => {
            let detail = match mode {
                GateMode::NordApp => {
                    "No active NordVPN adapter was found. Open the NordVPN app and connect with NordLynx or OpenVPN.".to_string()
                }
                GateMode::BuiltIn => {
                    "The built-in WireGuard adapter 'OxidBit VPN' is not active. Connect the built-in tunnel first.".to_string()
                }
                GateMode::Direct => "Direct mode does not use a VPN adapter.".to_string(),
            };
            push_local_check(
                &mut checks,
                &mut blockers,
                "adapter",
                "VPN adapter",
                CheckStatus::Fail,
                detail,
            );
        }
        Some(a) => {
            if !a.is_up() {
                let status = if a.status.trim().is_empty() {
                    "unknown"
                } else {
                    a.status.trim()
                };
                let detail = format!("Adapter '{}' is {status}; it must be Up.", a.name);
                push_local_check(
                    &mut checks,
                    &mut blockers,
                    "adapter",
                    "VPN adapter",
                    CheckStatus::Fail,
                    detail,
                );
            } else if a.ipv4.is_empty() {
                let detail = format!("Adapter '{}' is Up but has no IPv4 address.", a.name);
                push_local_check(
                    &mut checks,
                    &mut blockers,
                    "adapter",
                    "VPN adapter",
                    CheckStatus::Fail,
                    detail,
                );
            } else {
                adapter_ok = true;
                let detail = format!(
                    "{} (ifIndex {}) · {}",
                    a.name,
                    a.if_index,
                    a.ipv4.join(", ")
                );
                push_local_check(
                    &mut checks,
                    &mut blockers,
                    "adapter",
                    "VPN adapter",
                    CheckStatus::Pass,
                    detail,
                );
            }
        }
    }

    let mut route_via_vpn = false;
    match &winner {
        None => {
            push_local_check(
                &mut checks,
                &mut blockers,
                "default_route",
                "Default route via VPN",
                CheckStatus::Fail,
                "No IPv4 default route (0.0.0.0/0) was found.".to_string(),
            );
        }
        Some(route) => {
            let via_selected = adapter
                .as_ref()
                .is_some_and(|a| a.if_index == route.interface_index);
            if adapter_ok && via_selected {
                route_via_vpn = true;
                let detail = format!(
                    "Traffic exits via {} → {} (effective metric {}).",
                    route.interface_alias, route.next_hop, route.effective_metric
                );
                push_local_check(
                    &mut checks,
                    &mut blockers,
                    "default_route",
                    "Default route via VPN",
                    CheckStatus::Pass,
                    detail,
                );
            } else {
                let detail = match (&adapter, adapter_ok) {
                    (Some(a), true) => format!(
                        "Default route uses {} → {} (effective metric {}), not VPN adapter '{}' (ifIndex {}). Reconnect the VPN or turn on its kill switch.",
                        route.interface_alias,
                        route.next_hop,
                        route.effective_metric,
                        a.name,
                        a.if_index
                    ),
                    (Some(a), false) => format!(
                        "Traffic currently follows {} → {} (effective metric {}); VPN adapter '{}' is not usable.",
                        route.interface_alias, route.next_hop, route.effective_metric, a.name
                    ),
                    (None, _) => format!(
                        "Traffic currently follows {} → {} (effective metric {}); no VPN adapter is carrying it.",
                        route.interface_alias, route.next_hop, route.effective_metric
                    ),
                };
                push_local_check(
                    &mut checks,
                    &mut blockers,
                    "default_route",
                    "Default route via VPN",
                    CheckStatus::Fail,
                    detail,
                );
            }
        }
    }

    let dns_ok = match (&adapter, adapter_ok) {
        (Some(a), true) if !a.dns.is_empty() => push_local_check(
            &mut checks,
            &mut blockers,
            "dns",
            "DNS on VPN adapter",
            CheckStatus::Pass,
            format!("DNS servers on adapter: {}.", a.dns.join(", ")),
        ),
        (Some(a), true) => push_local_check(
            &mut checks,
            &mut blockers,
            "dns",
            "DNS on VPN adapter",
            CheckStatus::Fail,
            format!(
                "No DNS server is set on VPN adapter '{}'. DNS could leak to the physical connection.",
                a.name
            ),
        ),
        (Some(a), false) => push_local_check(
            &mut checks,
            &mut blockers,
            "dns",
            "DNS on VPN adapter",
            CheckStatus::Fail,
            format!(
                "VPN adapter '{}' is not usable, so its DNS cannot be trusted.",
                a.name
            ),
        ),
        (None, _) => push_local_check(
            &mut checks,
            &mut blockers,
            "dns",
            "DNS on VPN adapter",
            CheckStatus::Fail,
            "No VPN adapter is available for DNS.".to_string(),
        ),
    };

    LocalOutcome {
        open: adapter_ok && route_via_vpn && dns_ok,
        adapter,
        default_route: winner,
        route_via_vpn,
        checks,
        blockers,
    }
}

// ---------------------------------------------------------------------------
// External observations
// ---------------------------------------------------------------------------

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(Duration::from_secs(4))
        .no_proxy()
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

async fn get_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let fut = async {
        let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        resp.text().await.map_err(|e| e.to_string())
    };
    match tokio::time::timeout(REQUEST_TIMEOUT, fut).await {
        Ok(result) => result,
        Err(_) => Err("timed out".to_string()),
    }
}

fn parse_ip_text(text: &str) -> Option<IpAddr> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .and_then(|line| line.parse::<IpAddr>().ok())
}

fn parse_trace_ip(text: &str) -> Option<IpAddr> {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("ip=") {
            return rest.trim().parse::<IpAddr>().ok();
        }
    }
    None
}

fn json_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn json_ip(v: &Value, key: &str) -> Result<IpAddr, String> {
    let raw = json_str(v, key).ok_or_else(|| format!("missing '{key}' in response"))?;
    raw.parse::<IpAddr>()
        .map_err(|_| format!("invalid IP address '{raw}' in response"))
}

fn parse_ipinfo_text(text: &str) -> Result<IpObservation, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let ip = json_ip(&v, "ip")?;
    let org = json_str(&v, "org").map(str::to_owned);
    let asn = org.as_deref().and_then(normalize_asn_string);
    // ipinfo's `country` field is the ISO code (e.g. "US"), not the full name.
    let country_code = json_str(&v, "country").map(str::to_owned);
    Ok(IpObservation::rich(
        "ipinfo.io",
        ip,
        org.as_deref(),
        asn.as_deref(),
        None,
        country_code.as_deref(),
    ))
}

fn parse_ipapi_text(text: &str) -> Result<IpObservation, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    if let Some(status) = json_str(&v, "status") {
        if !status.eq_ignore_ascii_case("success") {
            let message = json_str(&v, "message").unwrap_or("query failed");
            return Err(message.to_string());
        }
    }
    let ip = json_ip(&v, "query")?;
    let as_field = json_str(&v, "as");
    let org = json_str(&v, "org")
        .or_else(|| json_str(&v, "isp"))
        .map(str::to_owned)
        .or_else(|| as_field.map(str::to_owned));
    let asn = as_field.and_then(normalize_asn_string);
    let country = json_str(&v, "country").map(str::to_owned);
    let country_code = json_str(&v, "countryCode").map(str::to_owned);
    let mut obs = IpObservation::rich(
        "ip-api.com",
        ip,
        org.as_deref(),
        asn.as_deref(),
        country.as_deref(),
        country_code.as_deref(),
    );
    obs.is_proxy = v.get("proxy").and_then(Value::as_bool);
    obs.is_hosting = v.get("hosting").and_then(Value::as_bool);
    Ok(obs)
}

fn parse_ipwho_text(text: &str) -> Result<IpObservation, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    if v.get("success").and_then(Value::as_bool) == Some(false) {
        let message = json_str(&v, "message").unwrap_or("query failed");
        return Err(message.to_string());
    }
    let ip = json_ip(&v, "ip")?;
    let connection = v.get("connection");
    let conn_org = connection.and_then(|c| json_str(c, "org"));
    let conn_isp = connection.and_then(|c| json_str(c, "isp"));
    let org = conn_org.or(conn_isp).map(str::to_owned);
    let asn = connection
        .and_then(|c| c.get("asn"))
        .and_then(|asn| match asn {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) => Some(s.clone()),
            _ => None,
        })
        .and_then(|raw| normalize_asn_string(&raw));
    let country = json_str(&v, "country").map(str::to_owned);
    let country_code = json_str(&v, "country_code").map(str::to_owned);
    Ok(IpObservation::rich(
        "ipwho.is",
        ip,
        org.as_deref(),
        asn.as_deref(),
        country.as_deref(),
        country_code.as_deref(),
    ))
}

async fn fetch_plain(client: &reqwest::Client, source: &str, url: &str) -> IpObservation {
    match get_text(client, url).await {
        Ok(text) => match parse_ip_text(&text) {
            Some(ip) => IpObservation::plain(source, ip),
            None => {
                IpObservation::failed(source, ObservationKind::Plain, "no IP address in response")
            }
        },
        Err(e) => IpObservation::failed(source, ObservationKind::Plain, e),
    }
}

async fn fetch_cloudflare(client: &reqwest::Client) -> IpObservation {
    let source = "cloudflare.com";
    match get_text(client, "https://www.cloudflare.com/cdn-cgi/trace").await {
        Ok(text) => match parse_trace_ip(&text) {
            Some(ip) => IpObservation::plain(source, ip),
            None => IpObservation::failed(
                source,
                ObservationKind::Plain,
                "no ip= line in trace response",
            ),
        },
        Err(e) => IpObservation::failed(source, ObservationKind::Plain, e),
    }
}

async fn fetch_rich(
    client: &reqwest::Client,
    source: &str,
    url: &str,
    parser: fn(&str) -> Result<IpObservation, String>,
) -> IpObservation {
    match get_text(client, url).await {
        Ok(text) => match parser(&text) {
            Ok(obs) => obs,
            Err(e) => IpObservation::failed(source, ObservationKind::Rich, e),
        },
        Err(e) => IpObservation::failed(source, ObservationKind::Rich, e),
    }
}

fn all_sources_failed(reason: &str) -> Vec<IpObservation> {
    vec![
        IpObservation::failed("ipify.org", ObservationKind::Plain, reason),
        IpObservation::failed("icanhazip.com", ObservationKind::Plain, reason),
        IpObservation::failed("cloudflare.com", ObservationKind::Plain, reason),
        IpObservation::failed("ipinfo.io", ObservationKind::Rich, reason),
        IpObservation::failed("ip-api.com", ObservationKind::Rich, reason),
        IpObservation::failed("ipwho.is", ObservationKind::Rich, reason),
    ]
}

/// Query all independent public-IP sources concurrently. Never returns an empty list.
async fn fetch_observations() -> Vec<IpObservation> {
    let client = match build_http_client() {
        Ok(c) => c,
        Err(e) => return all_sources_failed(&e),
    };
    let (ipify, icanhazip, cloudflare, ipinfo, ipapi, ipwho) = tokio::join!(
        fetch_plain(&client, "ipify.org", "https://api.ipify.org"),
        fetch_plain(&client, "icanhazip.com", "https://icanhazip.com"),
        fetch_cloudflare(&client),
        fetch_rich(
            &client,
            "ipinfo.io",
            "https://ipinfo.io/json",
            parse_ipinfo_text
        ),
        fetch_rich(
            &client,
            "ip-api.com",
            "http://ip-api.com/json/?fields=status,country,countryCode,isp,org,as,asname,proxy,hosting,query",
            parse_ipapi_text
        ),
        fetch_rich(&client, "ipwho.is", "https://ipwho.is/", parse_ipwho_text),
    );
    vec![ipify, icanhazip, cloudflare, ipinfo, ipapi, ipwho]
}

/// Pick the public IP only when one address has a unique strict majority
/// (at least two sources). A tie returns `None` instead of an arbitrary IP.
fn most_common_ip(counts: BTreeMap<IpAddr, usize>) -> Option<IpAddr> {
    let mut best: Option<(IpAddr, usize)> = None;
    let mut tied = false;
    for (ip, count) in counts {
        match best {
            None => {
                best = Some((ip, count));
                tied = false;
            }
            Some((_, best_count)) if count > best_count => {
                best = Some((ip, count));
                tied = false;
            }
            Some((_, best_count)) if count == best_count => tied = true,
            _ => {}
        }
    }
    match best {
        Some((ip, count)) if count >= 2 && !tied => Some(ip),
        _ => None,
    }
}

/// Fetch the current public IP using the same independent sources. Used to record a
/// direct-connection baseline while the VPN is absent and to show the direct
/// public IP. Returns the IP only when a majority of sources agree on it.
pub async fn fetch_public_ip() -> Option<IpAddr> {
    let observations = fetch_observations().await;
    let mut counts: BTreeMap<IpAddr, usize> = BTreeMap::new();
    for obs in &observations {
        if let Some(ip) = obs.ip {
            *counts.entry(ip).or_insert(0) += 1;
        }
    }
    most_common_ip(counts)
}

// ---------------------------------------------------------------------------
// External evaluation (pure)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct ExternalOutcome {
    exit_ip: Option<IpAddr>,
    exit_org: Option<String>,
    exit_asn: Option<String>,
    exit_country: Option<String>,
    exit_country_code: Option<String>,
    exit_ip_consistent: bool,
    vpn_provider_recognized: bool,
    checks: Vec<GateCheck>,
    blockers: Vec<String>,
}

fn error_summary(observations: &[IpObservation]) -> String {
    let parts: Vec<String> = observations
        .iter()
        .filter(|o| !o.is_success())
        .map(|o| {
            let err = o.error.as_deref().unwrap_or("failed");
            format!("{}: {}", o.source, err.chars().take(80).collect::<String>())
        })
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" Failed sources: {}.", parts.join("; "))
    }
}

fn source_priority(source: &str) -> u8 {
    if source.starts_with("ipinfo.io") {
        0
    } else if source.starts_with("ipwho.is") {
        1
    } else if source.starts_with("ip-api.com") {
        2
    } else {
        3
    }
}

/// Only TLS-protected rich sources may vote on whether the exit belongs to
/// NordVPN. ip-api.com is plain HTTP and can be rewritten in transit, so it is
/// display-only data and never a qualifying ownership vote.
fn source_is_trusted_owner(source: &str) -> bool {
    source.starts_with("ipinfo.io") || source.starts_with("ipwho.is")
}

fn external_check(
    checks: &mut Vec<GateCheck>,
    blockers: &mut Vec<String>,
    id: &str,
    label: &str,
    status: CheckStatus,
    detail: String,
) {
    if status == CheckStatus::Fail {
        blockers.push(format!("{label}: {detail}"));
    }
    checks.push(GateCheck::new(id, label, status, detail));
}

fn owner_description(obs: &IpObservation) -> Option<String> {
    let org = obs.org.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let asn = obs.asn.as_deref().map(str::trim).filter(|s| !s.is_empty());
    match (org, asn) {
        (Some(org), Some(asn)) if org.to_ascii_lowercase().contains(&asn.to_ascii_lowercase()) => {
            Some(org.to_string())
        }
        (Some(org), Some(asn)) => Some(format!("{org} ({asn})")),
        (Some(org), None) => Some(org.to_string()),
        (None, Some(asn)) => Some(asn.to_string()),
        (None, None) => None,
    }
}

fn evaluate_external(observations: &[IpObservation], baseline: Option<IpAddr>) -> ExternalOutcome {
    let mut out = ExternalOutcome::default();
    let mut checks = Vec::new();
    let mut blockers = Vec::new();

    let successes: Vec<&IpObservation> = observations.iter().filter(|o| o.is_success()).collect();
    let mut groups: BTreeMap<IpAddr, Vec<String>> = BTreeMap::new();
    for obs in &successes {
        if let Some(ip) = obs.ip {
            groups.entry(ip).or_default().push(obs.source.clone());
        }
    }

    let agreed_ip = if successes.len() >= 2 && groups.len() == 1 {
        groups.keys().next().copied()
    } else {
        None
    };
    let consistent = agreed_ip.is_some();
    out.exit_ip_consistent = consistent;

    let exit_detail = if let Some(ip) = agreed_ip {
        let names = groups.get(&ip).map(|v| v.join(", ")).unwrap_or_default();
        format!("Agreed by {} independent sources: {ip}.", successes.len())
            + &format!(" Sources: {names}.")
    } else if successes.is_empty() {
        format!(
            "No exit IP source responded.{}",
            error_summary(observations)
        )
    } else if successes.len() == 1 {
        let obs = successes[0];
        format!(
            "Only {} responded ({}); at least 2 independent sources are required to open the gate.{}",
            obs.source,
            obs.ip.map(|i| i.to_string()).unwrap_or_default(),
            error_summary(observations)
        )
    } else {
        let detail_parts: Vec<String> = groups
            .iter()
            .map(|(ip, sources)| format!("{ip} [{}]", sources.join(", ")))
            .collect();
        format!(
            "Sources disagree: {}.{}",
            detail_parts.join("; "),
            error_summary(observations)
        )
    };
    external_check(
        &mut checks,
        &mut blockers,
        "exit_ip",
        "Exit IP agreement",
        if consistent {
            CheckStatus::Pass
        } else {
            CheckStatus::Fail
        },
        exit_detail,
    );

    // Rich observations for the agreed IP only.
    let mut matching_rich: Vec<&IpObservation> = observations
        .iter()
        .filter(|o| {
            o.kind == ObservationKind::Rich
                && o.is_success()
                && agreed_ip.is_some()
                && o.ip == agreed_ip
        })
        .collect();
    matching_rich.sort_by_key(|o| source_priority(&o.source));

    let mut nord_votes = 0usize;
    let mut non_nord_votes = 0usize;
    let mut untrusted_non_nord = 0usize;
    let mut owners: Vec<String> = Vec::new();
    for obs in &matching_rich {
        let org = obs.org.as_deref().unwrap_or("");
        let asn = obs.asn.as_deref().unwrap_or("");
        if org.trim().is_empty() && asn.trim().is_empty() {
            continue;
        }
        let trusted = source_is_trusted_owner(&obs.source);
        if is_nord_network(org, asn) {
            if trusted {
                nord_votes += 1;
            }
        } else if trusted {
            non_nord_votes += 1;
        } else {
            untrusted_non_nord += 1;
        }
        if trusted {
            if let Some(desc) = owner_description(obs) {
                if !owners.contains(&desc) {
                    owners.push(desc);
                }
            }
        }
    }

    // Require at least one Nord vote from a TLS-protected source. A conflict
    // from a trusted source (or from the cleartext source) needs two Nord votes
    // to be outvoted; the cleartext source alone can never open the gate.
    let recognized = agreed_ip.is_some()
        && nord_votes >= 1
        && non_nord_votes == 0
        && (untrusted_non_nord == 0 || nord_votes >= 2);
    out.vpn_provider_recognized = recognized;

    // Fill display fields: preferred source first, then fill gaps from other rich sources.
    out.exit_ip = agreed_ip;
    out.exit_org = matching_rich
        .iter()
        .find_map(|o| o.org.clone().filter(|s| !s.trim().is_empty()));
    out.exit_asn = matching_rich
        .iter()
        .find_map(|o| o.asn.clone().filter(|s| !s.trim().is_empty()));
    out.exit_country = matching_rich
        .iter()
        .find_map(|o| o.country.clone().filter(|s| !s.trim().is_empty()));
    out.exit_country_code = matching_rich
        .iter()
        .find_map(|o| o.country_code.clone().filter(|s| !s.trim().is_empty()));

    let nord_detail = if agreed_ip.is_none() {
        "Cannot confirm a NordVPN exit until the exit IP is agreed.".to_string()
    } else if owners.is_empty() {
        format!(
            "No network ownership data was returned for {}; cannot confirm NordVPN.",
            agreed_ip.map(|i| i.to_string()).unwrap_or_default()
        )
    } else if recognized {
        format!(
            "{} is a recognized NordVPN exit network (confirmed by {} of {} trusted ownership sources).",
            owners[0],
            nord_votes,
            nord_votes + non_nord_votes
        )
    } else if nord_votes >= 1 {
        format!(
            "Conflicting ownership data: {nord_votes} trusted source(s) say NordVPN but {} disagree ({}).",
            non_nord_votes + untrusted_non_nord,
            owners.join("; ")
        )
    } else {
        format!(
            "Exit network is not recognized as NordVPN: {}.",
            owners.join("; ")
        )
    };
    external_check(
        &mut checks,
        &mut blockers,
        "nord_network",
        "NordVPN exit network",
        if recognized {
            CheckStatus::Pass
        } else {
            CheckStatus::Fail
        },
        nord_detail,
    );

    let (baseline_status, baseline_detail) = match (baseline, agreed_ip) {
        (None, _) => (
            CheckStatus::Warn,
            "No direct-connection baseline saved yet; relying on NordVPN network ownership."
                .to_string(),
        ),
        (Some(_), None) => (
            CheckStatus::Skip,
            "Skipped because the exit IP was not agreed.".to_string(),
        ),
        (Some(base), Some(exit)) if base == exit => (
            CheckStatus::Fail,
            format!(
                "Exit IP {exit} is the same as the direct-connection baseline. Traffic is not going through the VPN."
            ),
        ),
        (Some(base), Some(exit)) => (
            CheckStatus::Pass,
            format!("Exit IP {exit} differs from the direct baseline {base}."),
        ),
    };
    external_check(
        &mut checks,
        &mut blockers,
        "baseline",
        "Exit differs from direct connection",
        baseline_status,
        baseline_detail,
    );

    out.checks = checks;
    out.blockers = blockers;
    out
}

// ---------------------------------------------------------------------------
// Reports
// ---------------------------------------------------------------------------

fn now_ms_u64(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn apply_local(report: &mut GateReport, local: LocalOutcome) {
    report.open = local.open;
    report.adapter = local.adapter;
    report.default_route = local.default_route;
    report.route_via_vpn = local.route_via_vpn;
    report.checks = local.checks;
    report.blockers = local.blockers;
}

fn external_skipped_checks(report: &mut GateReport, detail: &str) {
    for (id, label) in [
        ("exit_ip", "Exit IP agreement"),
        ("nord_network", "NordVPN exit network"),
        ("baseline", "Exit differs from direct connection"),
    ] {
        report.checks.push(GateCheck::new(
            id,
            label,
            CheckStatus::Skip,
            detail.to_string(),
        ));
    }
}

fn inspection_failure_report(
    mode: GateMode,
    error: &str,
    include_external_skips: bool,
) -> GateReport {
    let mut report = GateReport {
        open: false,
        mode,
        checked_at_unix: now_unix(),
        ..Default::default()
    };
    let detail = format!("Could not inspect network state: {error}");
    for (id, label, d) in [
        ("adapter", "VPN adapter", detail.clone()),
        (
            "default_route",
            "Default route via VPN",
            "Default route could not be inspected. The gate stays closed.".to_string(),
        ),
        (
            "dns",
            "DNS on VPN adapter",
            "DNS settings could not be inspected. The gate stays closed.".to_string(),
        ),
    ] {
        report.blockers.push(format!("{label}: {d}"));
        report
            .checks
            .push(GateCheck::new(id, label, CheckStatus::Fail, d));
    }
    if include_external_skips {
        external_skipped_checks(
            &mut report,
            "Skipped because network inspection failed.",
        );
    }
    report
}

/// Report for direct mode: no VPN adapter, route, DNS or exit-IP checks run.
fn direct_report() -> GateReport {
    GateReport {
        open: true,
        mode: GateMode::Direct,
        checked_at_unix: now_unix(),
        checks: vec![GateCheck::new(
            "vpn_requirement",
            "VPN requirement",
            CheckStatus::Pass,
            "Off in direct mode. Torrents use the normal internet connection.",
        )],
        ..Default::default()
    }
}

/// Full gate check: local Windows adapter/route/DNS inspection, then (only if the local
/// checks pass) multi-source exit IP consensus, NordVPN ownership check, and baseline check.
///
/// Fails closed on any inspection or network error. Direct mode skips all VPN checks.
pub async fn check_gate(config: &GateConfig) -> GateReport {
    if config.mode == GateMode::Direct {
        return direct_report();
    }
    let snapshot = match network_snapshot().await {
        Ok(s) => s,
        Err(e) => return inspection_failure_report(config.mode, &e.to_string(), true),
    };
    let local = evaluate_local(config.mode, &snapshot.adapters, &snapshot.default_routes);
    let mut report = GateReport {
        open: false,
        mode: config.mode,
        checked_at_unix: now_unix(),
        ..Default::default()
    };
    apply_local(&mut report, local);

    if !report.open {
        external_skipped_checks(
            &mut report,
            "Skipped because the VPN adapter, default route, or DNS check failed.",
        );
        return report;
    }

    let started = Instant::now();
    let observations = fetch_observations().await;
    let external = evaluate_external(&observations, config.baseline_direct_ip);
    report.latency_ms = Some(now_ms_u64(started));

    report.exit_ip = external.exit_ip.map(|ip| ip.to_string());
    report.exit_org = external.exit_org;
    report.exit_asn = external.exit_asn;
    report.exit_country = external.exit_country;
    report.exit_country_code = external.exit_country_code;
    report.exit_ip_consistent = external.exit_ip_consistent;
    report.vpn_provider_recognized = external.vpn_provider_recognized;
    report.checks.extend(external.checks);
    report.blockers.extend(external.blockers);

    report.open = report.checks.iter().all(|c| c.status != CheckStatus::Fail)
        && report.exit_ip.is_some()
        && report.exit_ip_consistent
        && report.vpn_provider_recognized;
    report
}

/// Fast local-only gate check. Makes no external network calls. `open` here only means
/// adapter + route + DNS look correct; the app uses this for fast fail detection, never
/// to open the gate after a full check has failed.
pub async fn check_local_gate(config: &GateConfig) -> GateReport {
    if config.mode == GateMode::Direct {
        return direct_report();
    }
    let snapshot = match network_snapshot().await {
        Ok(s) => s,
        Err(e) => return inspection_failure_report(config.mode, &e.to_string(), false),
    };
    let local = evaluate_local(config.mode, &snapshot.adapters, &snapshot.default_routes);
    let mut report = GateReport {
        open: false,
        mode: config.mode,
        checked_at_unix: now_unix(),
        ..Default::default()
    };
    apply_local(&mut report, local);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(
        name: &str,
        desc: &str,
        idx: u32,
        status: &str,
        ipv4: &[&str],
        dns: &[&str],
    ) -> AdapterInfo {
        let ipv4: Vec<String> = ipv4.iter().map(|s| s.to_string()).collect();
        let dns: Vec<String> = dns.iter().map(|s| s.to_string()).collect();
        let mut a = AdapterInfo {
            name: name.to_string(),
            description: desc.to_string(),
            if_index: idx,
            status: status.to_string(),
            ipv4,
            ipv6: Vec::new(),
            dns,
            interface_metric: Some(5),
            is_nord_adapter: false,
            is_builtin_adapter: false,
        };
        a.is_nord_adapter = crate::inspect::is_nord_adapter(&a.name, &a.description);
        a.is_builtin_adapter = crate::inspect::is_builtin_adapter(&a.name, &a.description);
        a
    }

    fn route(
        idx: u32,
        alias: &str,
        next_hop: &str,
        route_metric: u32,
        if_metric: u32,
    ) -> DefaultRoute {
        DefaultRoute {
            interface_index: idx,
            interface_alias: alias.to_string(),
            next_hop: next_hop.to_string(),
            route_metric,
            interface_metric: if_metric,
            effective_metric: route_metric + if_metric,
        }
    }

    fn ethernet() -> AdapterInfo {
        adapter(
            "Ethernet",
            "Intel Ethernet",
            5,
            "Up",
            &["10.0.0.2"],
            &["10.0.0.1"],
        )
    }

    fn nordlynx() -> AdapterInfo {
        adapter(
            "NordLynx",
            "NordLynx Tunnel",
            36,
            "Up",
            &["100.127.215.139"],
            &["100.127.215.139"],
        )
    }

    fn builtin() -> AdapterInfo {
        adapter(
            "OxidBit VPN",
            "OxidBit WireGuard",
            44,
            "Up",
            &["10.14.0.2"],
            &["103.86.96.100"],
        )
    }

    fn physical_route() -> DefaultRoute {
        route(5, "Ethernet", "10.0.0.1", 0, 20)
    }

    fn vpn_route(idx: u32, alias: &str) -> DefaultRoute {
        route(idx, alias, "100.64.0.1", 1, 5)
    }

    fn statuses(report: &GateReport) -> Vec<CheckStatus> {
        report.checks.iter().map(|c| c.status).collect()
    }

    fn obs(source: &str, ip: &str) -> IpObservation {
        IpObservation::plain(source, ip.parse().unwrap())
    }

    fn rich(
        source: &str,
        ip: &str,
        org: Option<&str>,
        asn: Option<&str>,
        country: Option<&str>,
        cc: Option<&str>,
    ) -> IpObservation {
        IpObservation::rich(source, ip.parse().unwrap(), org, asn, country, cc)
    }

    fn nord_observations(ip: &str) -> Vec<IpObservation> {
        vec![
            obs("ipify.org", ip),
            obs("icanhazip.com", ip),
            obs("cloudflare.com", ip),
            rich(
                "ipinfo.io",
                ip,
                Some("AS147049 PacketHub S.A."),
                Some("AS147049"),
                None,
                Some("US"),
            ),
            rich(
                "ip-api.com",
                ip,
                Some("PacketHub S.A."),
                Some("AS147049"),
                Some("United States"),
                Some("US"),
            ),
            rich(
                "ipwho.is",
                ip,
                Some("PacketHub S.A."),
                Some("AS147049"),
                Some("United States"),
                Some("US"),
            ),
        ]
    }

    // ----- local tests -----

    #[test]
    fn direct_mode_opens_without_a_vpn_adapter() {
        let local = evaluate_local(GateMode::Direct, &[ethernet()], &[physical_route()]);
        assert!(local.open);
        assert!(local.adapter.is_none());
        assert!(!local.route_via_vpn);
        assert!(local.blockers.is_empty());
        assert_eq!(local.checks.len(), 1);
        assert_eq!(local.checks[0].id, "vpn_requirement");
        assert_eq!(local.checks[0].status, CheckStatus::Pass);
    }

    #[tokio::test]
    async fn direct_mode_gate_checks_skip_all_vpn_checks() {
        let cfg = GateConfig {
            mode: GateMode::Direct,
            baseline_direct_ip: Some("73.187.11.109".parse().unwrap()),
        };
        let full = check_gate(&cfg).await;
        let local = check_local_gate(&cfg).await;
        for report in [&full, &local] {
            assert!(report.open);
            assert_eq!(report.mode, GateMode::Direct);
            assert!(report.adapter.is_none());
            assert!(report.default_route.is_none());
            assert!(report.exit_ip.is_none());
            assert!(report.blockers.is_empty());
            assert_eq!(report.checks.len(), 1);
            assert_eq!(report.checks[0].id, "vpn_requirement");
            assert_eq!(report.checks[0].status, CheckStatus::Pass);
        }
    }

    #[test]
    fn nord_app_local_checks_pass_when_nordvpn_wins_default_route() {
        let adapters = vec![ethernet(), nordlynx()];
        let routes = vec![physical_route(), vpn_route(36, "NordLynx")];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(local.open);
        assert!(local.route_via_vpn);
        assert_eq!(local.adapter.as_ref().unwrap().name, "NordLynx");
        assert_eq!(local.checks.len(), 3);
        assert!(local.checks.iter().all(|c| c.status == CheckStatus::Pass));
        assert!(local.blockers.is_empty());
        // best route is the lower effective metric, not the lowest route metric
        assert_eq!(local.default_route.unwrap().interface_index, 36);
    }

    #[test]
    fn route_leak_fails_even_if_nordlynx_adapter_is_up() {
        let adapters = vec![ethernet(), nordlynx()];
        let routes = vec![physical_route()];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(!local.route_via_vpn);
        assert_eq!(
            check_local_outcome(&local, "adapter").status,
            CheckStatus::Pass
        );
        assert_eq!(
            check_local_outcome(&local, "default_route").status,
            CheckStatus::Fail
        );
        assert!(local.blockers.iter().any(|b| b.contains("Default route")));
    }

    #[test]
    fn ethernet_with_better_metric_beats_nordlynx() {
        let adapters = vec![ethernet(), nordlynx()];
        let routes = vec![
            route(5, "Ethernet", "10.0.0.1", 0, 5), // effective 5
            vpn_route(36, "NordLynx"),              // effective 6
        ];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(!local.route_via_vpn);
        assert_eq!(local.default_route.unwrap().interface_index, 5);
    }

    #[test]
    fn disconnected_nordvpn_fails_closed() {
        // Live reference: NordLynx gone, Ethernet default route only.
        let adapters = vec![
            ethernet(),
            adapter(
                "OpenVPN Data Channel Offload for NordVPN",
                "OpenVPN Data Channel Offload",
                9,
                "Disconnected",
                &[],
                &[],
            ),
        ];
        let routes = vec![physical_route()];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(!local.route_via_vpn);
        assert!(local.checks.iter().all(|c| c.status == CheckStatus::Fail));
        let adapter_detail = &check_local_outcome(&local, "adapter").detail;
        assert!(adapter_detail.contains("OpenVPN"));
        assert!(adapter_detail.contains("Disconnected"));
        assert!(adapter_detail.contains("must be Up"));
        assert!(
            local
                .blockers
                .iter()
                .any(|b| b.contains("Traffic currently follows Ethernet"))
        );
    }

    #[test]
    fn no_nord_adapter_at_all_is_reported() {
        let adapters = vec![ethernet()];
        let routes = vec![physical_route()];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(local.adapter.is_none());
        let adapter_detail = &check_local_outcome(&local, "adapter").detail;
        assert!(adapter_detail.contains("No active NordVPN adapter"));
        assert!(
            local
                .blockers
                .iter()
                .any(|b| b.contains("No VPN adapter is available for DNS"))
        );
    }

    #[test]
    fn adapter_down_is_reported() {
        let adapters = vec![
            ethernet(),
            adapter(
                "NordLynx",
                "NordLynx Tunnel",
                36,
                "Disconnected",
                &["100.127.215.139"],
                &[],
            ),
        ];
        let routes = vec![physical_route()];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        let d = &check_local_outcome(&local, "adapter").detail;
        assert!(d.contains("Disconnected"));
        assert!(d.contains("must be Up"));
    }

    #[test]
    fn adapter_up_without_ipv4_fails() {
        let adapters = vec![
            ethernet(),
            adapter(
                "NordLynx",
                "NordLynx Tunnel",
                36,
                "Up",
                &[],
                &["100.127.215.139"],
            ),
        ];
        let routes = vec![physical_route()];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(
            check_local_outcome(&local, "adapter")
                .detail
                .contains("no IPv4")
        );
    }

    #[test]
    fn missing_dns_fails() {
        let adapters = vec![
            ethernet(),
            adapter(
                "NordLynx",
                "NordLynx Tunnel",
                36,
                "Up",
                &["100.127.215.139"],
                &[],
            ),
        ];
        let routes = vec![physical_route(), vpn_route(36, "NordLynx")];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(local.route_via_vpn);
        assert_eq!(check_local_outcome(&local, "dns").status, CheckStatus::Fail);
        assert!(local.blockers.iter().any(|b| b.contains("DNS")));
    }

    #[test]
    fn built_in_mode_requires_builtin_adapter() {
        let adapters = vec![ethernet(), nordlynx()];
        let routes = vec![physical_route(), vpn_route(36, "NordLynx")];
        let local = evaluate_local(GateMode::BuiltIn, &adapters, &routes);
        assert!(!local.open);
        assert!(
            check_local_outcome(&local, "adapter")
                .detail
                .contains("OxidBit VPN")
        );
    }

    #[test]
    fn built_in_mode_passes_with_own_adapter_and_route() {
        let adapters = vec![ethernet(), builtin()];
        let routes = vec![physical_route(), vpn_route(44, "OxidBit VPN")];
        let local = evaluate_local(GateMode::BuiltIn, &adapters, &routes);
        assert!(local.open);
        assert!(local.route_via_vpn);
        assert_eq!(local.adapter.unwrap().name, "OxidBit VPN");
    }

    #[test]
    fn nord_app_mode_does_not_accept_builtin_adapter() {
        let adapters = vec![ethernet(), builtin()];
        let routes = vec![physical_route(), vpn_route(44, "OxidBit VPN")];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        assert!(!local.open);
        assert!(local.adapter.is_none());
    }

    #[test]
    fn no_default_routes_fails() {
        let adapters = vec![nordlynx()];
        let local = evaluate_local(GateMode::NordApp, &adapters, &[]);
        assert!(!local.open);
        assert!(
            check_local_outcome(&local, "default_route")
                .detail
                .contains("No IPv4 default route")
        );
    }

    fn check_local_outcome<'a>(outcome: &'a LocalOutcome, id: &str) -> &'a GateCheck {
        outcome
            .checks
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing local check {id}"))
    }

    // ----- external tests -----

    #[test]
    fn nord_exit_consensus_passes() {
        let observations = nord_observations("186.247.175.112");
        let ext = evaluate_external(&observations, Some("73.187.11.109".parse().unwrap()));
        assert!(ext.exit_ip_consistent);
        assert!(ext.vpn_provider_recognized);
        assert_eq!(ext.exit_ip, Some("186.247.175.112".parse().unwrap()));
        assert_eq!(ext.exit_asn.as_deref(), Some("AS147049"));
        assert_eq!(ext.exit_org.as_deref(), Some("AS147049 PacketHub S.A."));
        assert_eq!(ext.exit_country.as_deref(), Some("United States"));
        assert_eq!(ext.exit_country_code.as_deref(), Some("US"));
        assert!(ext.checks.iter().all(|c| c.status == CheckStatus::Pass));
        assert!(ext.blockers.is_empty());
    }

    #[test]
    fn direct_comcast_exit_is_rejected() {
        let ip = "73.187.11.109";
        let observations = vec![
            obs("ipify.org", ip),
            obs("icanhazip.com", ip),
            rich(
                "ipinfo.io",
                ip,
                Some("AS7922 Comcast Cable Communications, LLC"),
                Some("AS7922"),
                None,
                Some("US"),
            ),
            rich(
                "ip-api.com",
                ip,
                Some("Comcast IP Services, L.L.C."),
                Some("AS7922"),
                Some("United States"),
                Some("US"),
            ),
        ];
        let ext = evaluate_external(&observations, None);
        assert!(ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
        let nord = ext.checks.iter().find(|c| c.id == "nord_network").unwrap();
        assert_eq!(nord.status, CheckStatus::Fail);
        assert!(nord.detail.contains("not recognized as NordVPN"));
        assert!(
            ext.blockers
                .iter()
                .any(|b| b.contains("NordVPN exit network"))
        );
        // Baseline Warn is not a blocker; only the Nord network fail is.
        assert_eq!(
            ext.checks
                .iter()
                .find(|c| c.id == "baseline")
                .unwrap()
                .status,
            CheckStatus::Warn
        );
    }

    #[test]
    fn disagreeing_exit_ips_fail_closed() {
        let observations = vec![
            obs("ipify.org", "186.247.175.112"),
            obs("icanhazip.com", "73.187.11.109"),
            rich(
                "ipinfo.io",
                "186.247.175.112",
                Some("AS147049 PacketHub S.A."),
                Some("AS147049"),
                None,
                Some("US"),
            ),
        ];
        let ext = evaluate_external(&observations, None);
        assert!(!ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
        assert_eq!(ext.exit_ip, None);
        let c = ext.checks.iter().find(|c| c.id == "exit_ip").unwrap();
        assert_eq!(c.status, CheckStatus::Fail);
        assert!(c.detail.contains("Sources disagree"));
        assert!(ext.blockers.iter().any(|b| b.contains("Exit IP agreement")));
        let nord = ext.checks.iter().find(|c| c.id == "nord_network").unwrap();
        assert_eq!(nord.status, CheckStatus::Fail);
    }

    #[test]
    fn single_source_is_not_enough() {
        let observations = vec![
            obs("ipify.org", "186.247.175.112"),
            IpObservation::failed("icanhazip.com", ObservationKind::Plain, "timed out"),
            IpObservation::failed("ipinfo.io", ObservationKind::Rich, "HTTP 429"),
        ];
        let ext = evaluate_external(&observations, None);
        assert!(!ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
        let c = ext.checks.iter().find(|c| c.id == "exit_ip").unwrap();
        assert_eq!(c.status, CheckStatus::Fail);
        assert!(c.detail.contains("at least 2"));
        assert!(c.detail.contains("timed out"));
    }

    #[test]
    fn all_sources_failed_fails_closed() {
        let observations = all_sources_failed("network down");
        let ext = evaluate_external(&observations, None);
        assert!(!ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
        assert_eq!(ext.exit_ip, None);
        assert!(
            ext.checks
                .iter()
                .any(|c| c.id == "exit_ip" && c.status == CheckStatus::Fail)
        );
        assert!(ext.blockers.len() >= 2);
    }

    #[test]
    fn matching_baseline_fails() {
        let observations = nord_observations("186.247.175.112");
        let ext = evaluate_external(&observations, Some("186.247.175.112".parse().unwrap()));
        let b = ext.checks.iter().find(|c| c.id == "baseline").unwrap();
        assert_eq!(b.status, CheckStatus::Fail);
        assert!(b.detail.contains("same as the direct-connection baseline"));
        assert!(
            ext.blockers
                .iter()
                .any(|x| x.contains("direct-connection baseline"))
        );
    }

    #[test]
    fn missing_baseline_is_a_warning_not_a_blocker() {
        let observations = nord_observations("186.247.175.112");
        let ext = evaluate_external(&observations, None);
        let b = ext.checks.iter().find(|c| c.id == "baseline").unwrap();
        assert_eq!(b.status, CheckStatus::Warn);
        assert!(ext.blockers.is_empty());
        assert!(ext.exit_ip_consistent);
        assert!(ext.vpn_provider_recognized);
    }

    #[test]
    fn conflicting_owner_requires_two_nord_votes() {
        let ip = "186.247.175.112";
        let base = vec![obs("ipify.org", ip), obs("icanhazip.com", ip)];
        // One Nord vote, one disagreeing owner -> not recognized.
        let mut observations = base.clone();
        observations.push(rich(
            "ipinfo.io",
            ip,
            Some("AS147049 PacketHub S.A."),
            Some("AS147049"),
            None,
            Some("US"),
        ));
        observations.push(rich(
            "ip-api.com",
            ip,
            Some("Comcast Cable"),
            Some("AS7922"),
            Some("United States"),
            Some("US"),
        ));
        let ext = evaluate_external(&observations, None);
        assert!(ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
        let nord = ext.checks.iter().find(|c| c.id == "nord_network").unwrap();
        assert_eq!(nord.status, CheckStatus::Fail);
        assert!(nord.detail.contains("Conflicting ownership data"));

        // Two independent Nord votes outvote the one conflict.
        observations.push(rich(
            "ipwho.is",
            ip,
            Some("PacketHub S.A."),
            Some("AS147049"),
            Some("United States"),
            Some("US"),
        ));
        let ext = evaluate_external(&observations, None);
        assert!(ext.vpn_provider_recognized);
        let nord = ext.checks.iter().find(|c| c.id == "nord_network").unwrap();
        assert_eq!(nord.status, CheckStatus::Pass);
    }

    #[test]
    fn datacamp_exit_is_recognized() {
        let ip = "185.255.1.2";
        let observations = vec![
            obs("ipify.org", ip),
            obs("icanhazip.com", ip),
            rich(
                "ipinfo.io",
                ip,
                Some("AS212238 Datacamp Limited"),
                Some("AS212238"),
                None,
                Some("GB"),
            ),
            rich(
                "ip-api.com",
                ip,
                Some("Datacamp Limited"),
                Some("AS212238"),
                Some("United Kingdom"),
                Some("GB"),
            ),
        ];
        let ext = evaluate_external(&observations, None);
        assert!(ext.vpn_provider_recognized);
        assert_eq!(ext.exit_asn.as_deref(), Some("AS212238"));
        assert!(ext.exit_ip_consistent);
        assert_eq!(ext.exit_ip, Some(ip.parse().unwrap()));
    }

    #[test]
    fn cleartext_owner_source_alone_cannot_pass_nord_check() {
        let ip = "73.187.11.109";
        let observations = vec![
            obs("ipify.org", ip),
            obs("icanhazip.com", ip),
            IpObservation::failed("ipinfo.io", ObservationKind::Rich, "timed out"),
            rich(
                "ip-api.com",
                ip,
                Some("PacketHub S.A."),
                Some("AS147049"),
                Some("United States"),
                Some("US"),
            ),
        ];
        let ext = evaluate_external(&observations, Some("73.187.11.109".parse().unwrap()));
        assert!(ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
        let nord = ext.checks.iter().find(|c| c.id == "nord_network").unwrap();
        assert_eq!(nord.status, CheckStatus::Fail);
    }

    #[test]
    fn public_ip_requires_unique_majority() {
        let a: IpAddr = "73.187.11.109".parse().unwrap();
        let b: IpAddr = "186.247.175.112".parse().unwrap();
        let mut counts = BTreeMap::new();
        counts.insert(a, 2);
        counts.insert(b, 2);
        assert_eq!(most_common_ip(counts), None);

        let mut counts = BTreeMap::new();
        counts.insert(a, 1);
        counts.insert(b, 1);
        assert_eq!(most_common_ip(counts), None);

        let mut counts = BTreeMap::new();
        counts.insert(a, 3);
        counts.insert(b, 2);
        assert_eq!(most_common_ip(counts), Some(a));

        let mut counts = BTreeMap::new();
        counts.insert(a, 1);
        assert_eq!(most_common_ip(counts), None);
    }

    #[test]
    fn rich_with_wrong_ip_breaks_consensus() {
        let ip = "186.247.175.112";
        let observations = vec![
            obs("ipify.org", ip),
            obs("icanhazip.com", ip),
            rich(
                "ipinfo.io",
                "203.0.113.9",
                Some("PacketHub S.A."),
                Some("AS147049"),
                None,
                Some("US"),
            ),
        ];
        let ext = evaluate_external(&observations, None);
        assert!(!ext.exit_ip_consistent);
        assert!(!ext.vpn_provider_recognized);
    }

    // ----- parsers -----

    #[test]
    fn parses_rich_provider_payloads() {
        let info = r#"{"ip":"186.247.175.112","city":"Ashburn","region":"Virginia","country":"US","org":"AS147049 PacketHub S.A."}"#;
        let o = parse_ipinfo_text(info).unwrap();
        assert_eq!(o.ip, Some("186.247.175.112".parse().unwrap()));
        assert_eq!(o.org.as_deref(), Some("AS147049 PacketHub S.A."));
        assert_eq!(o.asn.as_deref(), Some("AS147049"));
        assert_eq!(o.country_code.as_deref(), Some("US"));

        let api = r#"{"status":"success","country":"United States","countryCode":"US","isp":"PacketHub S.A.","org":"PacketHub S.A","as":"AS147049 PacketHub S.A.","asname":"PACKETHUBSA-AS-AP","proxy":true,"hosting":false,"query":"186.247.175.112"}"#;
        let o = parse_ipapi_text(api).unwrap();
        assert_eq!(o.ip, Some("186.247.175.112".parse().unwrap()));
        assert_eq!(o.asn.as_deref(), Some("AS147049"));
        assert_eq!(o.is_proxy, Some(true));
        assert_eq!(o.is_hosting, Some(false));
        assert_eq!(o.country.as_deref(), Some("United States"));

        let who = r#"{"ip":"186.247.175.112","success":true,"country":"United States","country_code":"US","connection":{"asn":147049,"org":"PacketHub S.A.","isp":"PacketHub S.A."}}"#;
        let o = parse_ipwho_text(who).unwrap();
        assert_eq!(o.asn.as_deref(), Some("AS147049"));
        assert_eq!(o.org.as_deref(), Some("PacketHub S.A."));
        assert_eq!(o.country.as_deref(), Some("United States"));
    }

    #[test]
    fn rich_parser_errors_are_clean() {
        assert!(parse_ipinfo_text("not json").is_err());
        assert!(parse_ipinfo_text(r#"{"org":"PacketHub"}"#).is_err());
        assert!(parse_ipapi_text(r#"{"status":"fail","message":"private range"}"#).is_err());
        assert!(parse_ipwho_text(r#"{"success":false,"message":"Reserved range"}"#).is_err());
    }

    #[test]
    fn plain_parsers() {
        assert_eq!(
            parse_ip_text(" 186.247.175.112\n"),
            Some("186.247.175.112".parse().unwrap())
        );
        assert_eq!(parse_ip_text("not an ip"), None);
        let trace = "fl=137f45\nh=www.cloudflare.com\nip=186.247.175.112\nts=1\n";
        assert_eq!(
            parse_trace_ip(trace),
            Some("186.247.175.112".parse().unwrap())
        );
        assert_eq!(parse_trace_ip("h=www.cloudflare.com"), None);
    }

    #[tokio::test]
    #[ignore = "requires internet access; run with --ignored to check live public-IP sources"]
    async fn live_observations_debug() {
        let observations = fetch_observations().await;
        for o in &observations {
            eprintln!(
                "{} [{:?}] ip={:?} org={:?} asn={:?} country={:?} cc={:?} err={:?}",
                o.source, o.kind, o.ip, o.org, o.asn, o.country, o.country_code, o.error
            );
        }
        let successes = observations.iter().filter(|o| o.is_success()).count();
        assert!(
            successes >= 2,
            "expected at least 2 live IP sources, got {successes}"
        );
        let public = fetch_public_ip().await;
        assert!(public.is_some(), "fetch_public_ip should return an address");
    }

    #[test]
    fn gateway_report_uses_effective_checks() {
        let adapters = vec![ethernet(), nordlynx()];
        let routes = vec![physical_route(), vpn_route(36, "NordLynx")];
        let local = evaluate_local(GateMode::NordApp, &adapters, &routes);
        let mut report = GateReport::default();
        apply_local(&mut report, local);
        let ext = evaluate_external(&nord_observations("186.247.175.112"), None);
        report.checks.extend(ext.checks);
        report.blockers.extend(ext.blockers);
        report.exit_ip_consistent = ext.exit_ip_consistent;
        report.vpn_provider_recognized = ext.vpn_provider_recognized;
        report.exit_ip = ext.exit_ip.map(|i| i.to_string());
        let open = report.checks.iter().all(|c| c.status != CheckStatus::Fail)
            && report.exit_ip.is_some()
            && report.exit_ip_consistent
            && report.vpn_provider_recognized;
        assert!(open);
        let ids: Vec<&str> = report.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "adapter",
                "default_route",
                "dns",
                "exit_ip",
                "nord_network",
                "baseline"
            ]
        );
        // No Fail; one Warn (baseline unknown) and five Pass.
        let st = statuses(&report);
        assert_eq!(st.iter().filter(|s| **s == CheckStatus::Fail).count(), 0);
        assert_eq!(st.iter().filter(|s| **s == CheckStatus::Warn).count(), 1);
    }
}
