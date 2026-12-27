//! WireGuard `.conf` parsing, validation and safe summaries.
//!
//! The parser accepts the standard `wg-quick` style configuration files that
//! NordVPN distributes from the account panel:
//!
//! ```ini
//! [Interface]
//! PrivateKey = <base64 private key>
//! Address = 10.14.0.2/32
//! DNS = 103.86.96.100
//!
//! [Peer]
//! PublicKey = <base64 server public key>
//! AllowedIPs = 0.0.0.0/0, ::/0
//! Endpoint = us1234.nordvpn.com:51820
//! ```
//!
//! Private and pre-shared keys are never included in [`WgSummary`] or in the
//! output of [`WgConfig::to_text`].

use std::net::{IpAddr, Ipv6Addr};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ipnet::IpNet;
use serde::Serialize;

use crate::WgError;

/// Parsed WireGuard configuration (one interface, exactly one peer).
#[derive(Clone, Debug)]
pub struct WgConfig {
    pub interface: WgInterfaceConfig,
    pub peer: WgPeerConfig,
}

/// `[Interface]` section.
#[derive(Clone)]
pub struct WgInterfaceConfig {
    /// Base64-encoded 32-byte Curve25519 private key.
    pub private_key: String,
    /// Interface addresses in CIDR notation, for example `10.14.0.2/32`.
    pub addresses: Vec<String>,
    /// DNS servers (IP addresses or host names; host names are resolved before
    /// the tunnel starts).
    pub dns: Vec<String>,
    /// Optional MTU. NordVPN configs normally omit this; 1420 is used then.
    pub mtu: Option<u16>,
    /// Optional local UDP listen port. An ephemeral port is used when absent.
    pub listen_port: Option<u16>,
}

impl std::fmt::Debug for WgInterfaceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WgInterfaceConfig")
            .field("private_key", &"<redacted>")
            .field("addresses", &self.addresses)
            .field("dns", &self.dns)
            .field("mtu", &self.mtu)
            .field("listen_port", &self.listen_port)
            .finish()
    }
}

/// `[Peer]` section.
#[derive(Clone)]
pub struct WgPeerConfig {
    /// Base64-encoded 32-byte Curve25519 public key of the server.
    pub public_key: String,
    /// Optional base64-encoded 32-byte pre-shared key.
    pub preshared_key: Option<String>,
    /// `host:port` or `[ipv6]:port`.
    pub endpoint: String,
    /// Networks routed through the tunnel, for example `0.0.0.0/0, ::/0`.
    pub allowed_ips: Vec<String>,
    /// Optional persistent keepalive interval in seconds.
    pub persistent_keepalive: Option<u16>,
}

impl std::fmt::Debug for WgPeerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WgPeerConfig")
            .field("public_key", &self.public_key)
            .field(
                "preshared_key",
                &self.preshared_key.as_ref().map(|_| "<redacted>"),
            )
            .field("endpoint", &self.endpoint)
            .field("allowed_ips", &self.allowed_ips)
            .field("persistent_keepalive", &self.persistent_keepalive)
            .finish()
    }
}

/// Public, non-secret description of a configuration for the UI.
#[derive(Clone, Debug, Serialize)]
pub struct WgSummary {
    pub endpoint: String,
    pub addresses: Vec<String>,
    pub dns: Vec<String>,
    pub mtu: Option<u16>,
    pub allowed_ips: Vec<String>,
    pub peer_public_key: String,
    pub preshared_key_set: bool,
    pub persistent_keepalive: Option<u16>,
    /// True for endpoints on `*.nordvpn.com` or UDP port 51820. Informational
    /// only: non-Nord endpoints are accepted.
    pub is_nordvpn_like_endpoint: bool,
}

impl WgConfig {
    /// Parse a WireGuard configuration from text.
    pub fn parse(text: &str) -> Result<Self, WgError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);

        let mut section: Option<Section> = None;
        let mut seen_interface = false;
        let mut seen_peer = false;

        let mut private_key: Option<String> = None;
        let mut addresses: Vec<String> = Vec::new();
        let mut dns: Vec<String> = Vec::new();
        let mut mtu: Option<u16> = None;
        let mut listen_port: Option<u16> = None;

        let mut public_key: Option<String> = None;
        let mut preshared_key: Option<String> = None;
        let mut endpoint: Option<String> = None;
        let mut allowed_ips: Vec<String> = Vec::new();
        let mut persistent_keepalive: Option<u16> = None;

        for (line_no, raw_line) in text.lines().enumerate() {
            let line_no = line_no + 1;
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }

            if line.starts_with('[') {
                if !line.ends_with(']') {
                    return Err(config_err(line_no, "malformed section header"));
                }
                let name = line[1..line.len() - 1].trim().to_ascii_lowercase();
                match name.as_str() {
                    "interface" => {
                        if seen_interface {
                            return Err(config_err(line_no, "duplicate [Interface] section"));
                        }
                        seen_interface = true;
                        section = Some(Section::Interface);
                    }
                    "peer" => {
                        if seen_peer {
                            return Err(config_err(
                                line_no,
                                "multiple [Peer] sections are not supported",
                            ));
                        }
                        if !seen_interface {
                            return Err(config_err(line_no, "[Peer] appears before [Interface]"));
                        }
                        seen_peer = true;
                        section = Some(Section::Peer);
                    }
                    other => {
                        return Err(config_err(
                            line_no,
                            &format!("unsupported section [{other}]"),
                        ));
                    }
                }
                continue;
            }

            let Some((raw_key, raw_value)) = line.split_once('=') else {
                return Err(config_err(line_no, "expected 'key = value'"));
            };
            let key = raw_key.trim().to_ascii_lowercase();
            let value = raw_value.trim();
            if value.is_empty() {
                return Err(config_err(line_no, &format!("empty value for '{raw_key}'")));
            }

            match section {
                Some(Section::Interface) => match key.as_str() {
                    "privatekey" => {
                        decode_key("PrivateKey", value).map_err(|m| line_config_err(line_no, m))?;
                        private_key = Some(value.to_string());
                    }
                    "address" => {
                        for token in split_list(value) {
                            addresses.push(token.to_string());
                        }
                    }
                    "dns" => {
                        for token in split_list(value) {
                            dns.push(token.to_string());
                        }
                    }
                    "mtu" => {
                        let parsed: u16 = value
                            .parse()
                            .map_err(|_| config_err(line_no, "MTU must be an integer"))?;
                        if !(576..=65535).contains(&parsed) {
                            return Err(config_err(line_no, "MTU must be between 576 and 65535"));
                        }
                        mtu = Some(parsed);
                    }
                    "listenport" => {
                        let parsed: u16 = value
                            .parse()
                            .map_err(|_| config_err(line_no, "ListenPort must be an integer"))?;
                        if parsed == 0 {
                            return Err(config_err(line_no, "ListenPort must be 1-65535"));
                        }
                        listen_port = Some(parsed);
                    }
                    // Unsupported wg-quick-only keys are ignored so official
                    // configs with extra metadata still import.
                    _ => {}
                },
                Some(Section::Peer) => match key.as_str() {
                    "publickey" => {
                        decode_key("PublicKey", value).map_err(|m| line_config_err(line_no, m))?;
                        public_key = Some(value.to_string());
                    }
                    "presharedkey" => {
                        decode_key("PresharedKey", value)
                            .map_err(|m| line_config_err(line_no, m))?;
                        preshared_key = Some(value.to_string());
                    }
                    "endpoint" => {
                        parse_endpoint(value).map_err(|m| line_config_err(line_no, m))?;
                        endpoint = Some(value.to_string());
                    }
                    "allowedips" => {
                        for token in split_list(value) {
                            let net: IpNet = token.parse().map_err(|_| {
                                config_err(line_no, &format!("invalid CIDR '{token}'"))
                            })?;
                            let canonical = net.to_string();
                            if !allowed_ips.contains(&canonical) {
                                allowed_ips.push(canonical);
                            }
                        }
                    }
                    "persistentkeepalive" => {
                        let parsed: u16 = value.parse().map_err(|_| {
                            config_err(line_no, "PersistentKeepalive must be an integer (seconds)")
                        })?;
                        persistent_keepalive = (parsed > 0).then_some(parsed);
                    }
                    _ => {}
                },
                None => {
                    return Err(config_err(
                        line_no,
                        "key/value pair appears before any section",
                    ));
                }
            }
        }

        let private_key = private_key
            .ok_or_else(|| WgError::Config("missing PrivateKey in [Interface]".into()))?;
        let public_key =
            public_key.ok_or_else(|| WgError::Config("missing PublicKey in [Peer]".into()))?;
        let endpoint =
            endpoint.ok_or_else(|| WgError::Config("missing Endpoint in [Peer]".into()))?;
        if addresses.is_empty() {
            return Err(WgError::Config("missing Address in [Interface]".into()));
        }
        if allowed_ips.is_empty() {
            return Err(WgError::Config("missing AllowedIPs in [Peer]".into()));
        }

        let config = Self {
            interface: WgInterfaceConfig {
                private_key,
                addresses,
                dns,
                mtu,
                listen_port,
            },
            peer: WgPeerConfig {
                public_key,
                preshared_key,
                endpoint,
                allowed_ips,
                persistent_keepalive,
            },
        };
        config.validate()?;
        Ok(config)
    }

    /// Validate every field. Useful for configurations built in code instead
    /// of parsed from text.
    pub fn validate(&self) -> Result<(), WgError> {
        decode_key("PrivateKey", &self.interface.private_key)?;
        decode_key("PublicKey", &self.peer.public_key)?;
        if let Some(psk) = &self.peer.preshared_key {
            decode_key("PresharedKey", psk)?;
        }

        if self.interface.addresses.is_empty() {
            return Err(WgError::Config(
                "at least one interface Address is required".into(),
            ));
        }
        let mut has_ipv4 = false;
        let mut has_ipv6 = false;
        for addr in &self.interface.addresses {
            let net: IpNet = addr
                .parse()
                .map_err(|_| WgError::Config(format!("invalid interface address CIDR '{addr}'")))?;
            match net.addr() {
                IpAddr::V4(ip) => {
                    if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
                        return Err(WgError::Config(format!(
                            "invalid interface IPv4 address '{addr}'"
                        )));
                    }
                    has_ipv4 = true;
                }
                IpAddr::V6(ip) => {
                    if ip.is_unspecified() || ip.is_multicast() {
                        return Err(WgError::Config(format!(
                            "invalid interface IPv6 address '{addr}'"
                        )));
                    }
                    has_ipv6 = true;
                }
            }
        }
        if !has_ipv4 && !has_ipv6 {
            return Err(WgError::Config(
                "at least one interface Address is required".into(),
            ));
        }

        for dns in &self.interface.dns {
            if dns.parse::<IpAddr>().is_err() && !is_valid_hostname(dns) {
                return Err(WgError::Config(format!(
                    "invalid DNS server '{dns}' (expected an IP address or host name)"
                )));
            }
        }

        if let Some(mtu) = self.interface.mtu
            && !(576..=65535).contains(&mtu)
        {
            return Err(WgError::Config("MTU must be between 576 and 65535".into()));
        }
        if self.interface.listen_port == Some(0) {
            return Err(WgError::Config(
                "ListenPort must be between 1 and 65535".into(),
            ));
        }

        parse_endpoint(&self.peer.endpoint)?;

        if self.peer.allowed_ips.is_empty() {
            return Err(WgError::Config(
                "at least one AllowedIPs entry is required".into(),
            ));
        }
        for allowed in &self.peer.allowed_ips {
            allowed
                .parse::<IpNet>()
                .map_err(|_| WgError::Config(format!("invalid AllowedIPs CIDR '{allowed}'")))?;
        }

        Ok(())
    }

    /// Non-secret summary for display in the UI.
    pub fn summary(&self) -> WgSummary {
        let (host, port) = parse_endpoint(&self.peer.endpoint).unwrap_or_default();
        let host_lower = host.to_ascii_lowercase();
        let is_nordvpn_like_endpoint =
            host_lower == "nordvpn.com" || host_lower.ends_with(".nordvpn.com") || port == 51820;
        WgSummary {
            endpoint: self.peer.endpoint.clone(),
            addresses: self.interface.addresses.clone(),
            dns: self.interface.dns.clone(),
            mtu: self.interface.mtu,
            allowed_ips: self.peer.allowed_ips.clone(),
            peer_public_key: self.peer.public_key.clone(),
            preshared_key_set: self.peer.preshared_key.is_some(),
            persistent_keepalive: self.peer.persistent_keepalive,
            is_nordvpn_like_endpoint,
        }
    }

    /// Render a redacted configuration suitable for display only. Secrets are
    /// replaced by `<redacted>` and this text MUST NOT be used to connect.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str("[Interface]\n");
        out.push_str("# PrivateKey = <redacted>\n");
        out.push_str(&format!(
            "Address = {}\n",
            self.interface.addresses.join(", ")
        ));
        if !self.interface.dns.is_empty() {
            out.push_str(&format!("DNS = {}\n", self.interface.dns.join(", ")));
        }
        if let Some(mtu) = self.interface.mtu {
            out.push_str(&format!("MTU = {mtu}\n"));
        }
        if let Some(port) = self.interface.listen_port {
            out.push_str(&format!("ListenPort = {port}\n"));
        }
        out.push_str("\n[Peer]\n");
        out.push_str(&format!("PublicKey = {}\n", self.peer.public_key));
        if self.peer.preshared_key.is_some() {
            out.push_str("# PresharedKey = <redacted>\n");
        }
        out.push_str(&format!(
            "AllowedIPs = {}\n",
            self.peer.allowed_ips.join(", ")
        ));
        out.push_str(&format!("Endpoint = {}\n", self.peer.endpoint));
        if let Some(keepalive) = self.peer.persistent_keepalive {
            out.push_str(&format!("PersistentKeepalive = {keepalive}\n"));
        }
        out
    }

    /// Decode the interface private key to raw bytes.
    pub(crate) fn private_key_bytes(&self) -> Result<[u8; 32], WgError> {
        decode_key("PrivateKey", &self.interface.private_key)
    }

    /// Decode the peer public key to raw bytes.
    pub(crate) fn peer_public_key_bytes(&self) -> Result<[u8; 32], WgError> {
        decode_key("PublicKey", &self.peer.public_key)
    }

    /// Decode the optional pre-shared key.
    pub(crate) fn preshared_key_bytes(&self) -> Result<Option<[u8; 32]>, WgError> {
        match &self.peer.preshared_key {
            Some(psk) => decode_key("PresharedKey", psk).map(Some),
            None => Ok(None),
        }
    }

    /// Endpoint host and port.
    pub fn endpoint_host_port(&self) -> Result<(String, u16), WgError> {
        parse_endpoint(&self.peer.endpoint)
    }
}

#[derive(Clone, Copy)]
enum Section {
    Interface,
    Peer,
}

fn config_err(line: usize, message: &str) -> WgError {
    WgError::Config(format!("line {line}: {message}"))
}

fn line_config_err(line: usize, err: WgError) -> WgError {
    match err {
        WgError::Config(message) => WgError::Config(format!("line {line}: {message}")),
        other => other,
    }
}

fn strip_comment(line: &str) -> &str {
    let mut end = line.len();
    for (idx, ch) in line.char_indices() {
        if ch == '#' || ch == ';' {
            end = idx;
            break;
        }
    }
    &line[..end]
}

fn split_list(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

/// Decode and validate a base64-encoded Curve25519 key (32 bytes).
pub(crate) fn decode_key(label: &str, value: &str) -> Result<[u8; 32], WgError> {
    let value = value.trim();
    let bytes = BASE64
        .decode(value)
        .map_err(|_| WgError::Config(format!("{label} is not valid base64")))?;
    let arr: [u8; 32] = bytes.try_into().map_err(|v: Vec<u8>| {
        WgError::Config(format!(
            "{label} must decode to exactly 32 bytes (got {})",
            v.len()
        ))
    })?;
    Ok(arr)
}

/// Validate `host:port` (with `[ipv6]:port` support). Returns the host without
/// brackets and the port.
pub fn parse_endpoint(endpoint: &str) -> Result<(String, u16), WgError> {
    let endpoint = endpoint.trim();
    if endpoint.is_empty() {
        return Err(WgError::Config("Endpoint is empty".into()));
    }
    if endpoint.chars().any(char::is_whitespace) {
        return Err(WgError::Config(
            "Endpoint must not contain whitespace".into(),
        ));
    }

    let (host_raw, port_raw) = if let Some(rest) = endpoint.strip_prefix('[') {
        let close = rest
            .find(']')
            .ok_or_else(|| WgError::Config("Endpoint has an unclosed '['".into()))?;
        let inside = &rest[..close];
        let after = &rest[close + 1..];
        let port = after.strip_prefix(':').ok_or_else(|| {
            WgError::Config("Endpoint IPv6 address must be followed by ':port'".into())
        })?;
        if inside.parse::<Ipv6Addr>().is_err() {
            return Err(WgError::Config(format!(
                "Endpoint host '[{inside}]' is not a valid IPv6 address"
            )));
        }
        (inside, port)
    } else {
        let (host, port) = endpoint
            .rsplit_once(':')
            .ok_or_else(|| WgError::Config("Endpoint must be in 'host:port' format".into()))?;
        if host.contains(':') {
            return Err(WgError::Config(
                "Endpoint IPv6 addresses must be wrapped in brackets: [addr]:port".into(),
            ));
        }
        (host, port)
    };

    if host_raw.is_empty() {
        return Err(WgError::Config("Endpoint host is empty".into()));
    }
    let port: u16 = port_raw
        .parse()
        .map_err(|_| WgError::Config(format!("Endpoint port '{port_raw}' is not valid")))?;
    if port == 0 {
        return Err(WgError::Config(
            "Endpoint port must be between 1 and 65535".into(),
        ));
    }

    if host_raw.parse::<IpAddr>().is_err() && !is_valid_hostname(host_raw) {
        return Err(WgError::Config(format!(
            "Endpoint host '{host_raw}' is not a valid host name or IP address"
        )));
    }

    Ok((host_raw.to_string(), port))
}

/// Validate a DNS host name (ASCII labels, no leading/trailing hyphen).
pub(crate) fn is_valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// Generate a fresh WireGuard key pair. Returns `(private_base64, public_base64)`.
pub fn generate_keypair() -> (String, String) {
    // Use X25519 directly so key generation works on every platform without
    // the Windows-only tunnel dependencies.
    use x25519_dalek::{PublicKey, StaticSecret};

    let secret_bytes: [u8; 32] = rand::random();
    let secret = StaticSecret::from(secret_bytes);
    let public = PublicKey::from(&secret);
    let private_b64 = BASE64.encode(secret.to_bytes());
    let public_b64 = BASE64.encode(public.as_bytes());
    (private_b64, public_b64)
}

/// Construct a minimal but valid WireGuard config (for tests and examples).
pub fn sample_config_text() -> String {
    format!(
        "[Interface]\nPrivateKey = {}\nAddress = 10.7.0.2/32\nDNS = 103.86.96.100\n\n[Peer]\nPublicKey = {}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = us9999.nordvpn.com:51820\nPersistentKeepalive = 25\n",
        "ERERERERERERERERERERERERERERERERERERERERERE=",
        "IiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiI="
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIV_OK: &str = "ERERERERERERERERERERERERERERERERERERERERERE=";
    const PUB_OK: &str = "IiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiI=";
    const PSK_OK: &str = "MzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzMzM=";

    fn valid_text() -> String {
        format!(
            "# NordVPN WireGuard config\n[Interface]\nPrivateKey = {PRIV_OK}\nAddress = 10.14.0.2/32, fd00::2/128\nDNS = 103.86.96.100, 103.86.96.101\nMTU = 1420\nListenPort = 51820\n\n[Peer]\nPublicKey = {PUB_OK}\nPresharedKey = {PSK_OK}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = us1234.nordvpn.com:51820\nPersistentKeepalive = 25\n"
        )
    }

    #[test]
    fn parses_full_nordvpn_style_config() {
        let cfg = WgConfig::parse(&valid_text()).expect("valid config");
        assert_eq!(cfg.interface.private_key, PRIV_OK);
        assert_eq!(cfg.interface.addresses, vec!["10.14.0.2/32", "fd00::2/128"]);
        assert_eq!(cfg.interface.dns, vec!["103.86.96.100", "103.86.96.101"]);
        assert_eq!(cfg.interface.mtu, Some(1420));
        assert_eq!(cfg.interface.listen_port, Some(51820));
        assert_eq!(cfg.peer.public_key, PUB_OK);
        assert_eq!(cfg.peer.preshared_key.as_deref(), Some(PSK_OK));
        assert_eq!(cfg.peer.allowed_ips, vec!["0.0.0.0/0", "::/0"]);
        assert_eq!(cfg.peer.endpoint, "us1234.nordvpn.com:51820");
        assert_eq!(cfg.peer.persistent_keepalive, Some(25));

        let summary = cfg.summary();
        assert!(summary.is_nordvpn_like_endpoint);
        assert!(summary.preshared_key_set);
        assert_eq!(summary.mtu, Some(1420));
    }

    #[test]
    fn parser_is_case_insensitive_and_handles_comments() {
        let text = format!(
            "\u{feff}; comment\n[interface]\n  privatekey = {PRIV_OK} # inline\naddress = 10.0.0.2/32\nDNS=1.1.1.1\n[PEER]\npublickey={PUB_OK}\nendpoint=1.2.3.4:51820\nallowedips=0.0.0.0/0\n"
        );
        let cfg = WgConfig::parse(&text).unwrap();
        assert_eq!(cfg.interface.addresses, vec!["10.0.0.2/32"]);
        assert_eq!(cfg.peer.endpoint, "1.2.3.4:51820");
        assert_eq!(cfg.interface.dns, vec!["1.1.1.1"]);
        assert!(cfg.summary().is_nordvpn_like_endpoint);
    }

    #[test]
    fn accepts_nord_dns_without_mtu_and_optional_dns() {
        let text = format!(
            "[Interface]\nPrivateKey = {PRIV_OK}\nAddress = 10.5.5.2/32\n\n[Peer]\nPublicKey = {PUB_OK}\nAllowedIPs = 0.0.0.0/0\nEndpoint = 185.1.2.3:51820\n"
        );
        let cfg = WgConfig::parse(&text).unwrap();
        assert!(cfg.interface.dns.is_empty());
        assert_eq!(cfg.interface.mtu, None);
        assert_eq!(cfg.peer.persistent_keepalive, None);
    }

    #[test]
    fn rejects_bad_inputs() {
        let base = valid_text();

        let missing_private = base.replace(&format!("PrivateKey = {PRIV_OK}\n"), "");
        assert!(WgConfig::parse(&missing_private).is_err());

        let missing_public = base.replace(&format!("PublicKey = {PUB_OK}\n"), "");
        assert!(WgConfig::parse(&missing_public).is_err());

        let missing_endpoint = base.replace("Endpoint = us1234.nordvpn.com:51820\n", "");
        assert!(WgConfig::parse(&missing_endpoint).is_err());

        let missing_address = base.replace("Address = 10.14.0.2/32, fd00::2/128\n", "");
        assert!(WgConfig::parse(&missing_address).is_err());

        let missing_allowed = base.replace("AllowedIPs = 0.0.0.0/0, ::/0\n", "");
        assert!(WgConfig::parse(&missing_allowed).is_err());

        let short_key = base.replace(PRIV_OK, "AAAA");
        assert!(WgConfig::parse(&short_key).is_err());

        let bad_b64 = base.replace(PUB_OK, "!!!!not-base64!!!!");
        assert!(WgConfig::parse(&bad_b64).is_err());

        let bad_cidr = base.replace("10.14.0.2/32, fd00::2/128", "10.14.0.2/33");
        assert!(WgConfig::parse(&bad_cidr).is_err());

        let bad_dns = base.replace("103.86.96.100, 103.86.96.101", "not a dns");
        assert!(WgConfig::parse(&bad_dns).is_err());

        let bad_endpoint = base.replace("us1234.nordvpn.com:51820", "us1234.nordvpn.com");
        assert!(WgConfig::parse(&bad_endpoint).is_err());

        let bad_port = base.replace("us1234.nordvpn.com:51820", "us1234.nordvpn.com:70000");
        assert!(WgConfig::parse(&bad_port).is_err());

        let zero_port = base.replace("ListenPort = 51820", "ListenPort = 0");
        assert!(WgConfig::parse(&zero_port).is_err());

        let bad_mtu = base.replace("MTU = 1420", "MTU = 100");
        assert!(WgConfig::parse(&bad_mtu).is_err());

        let two_peers = format!(
            "{base}\n[Peer]\nPublicKey = {PUB_OK}\nAllowedIPs = 10.0.0.0/8\nEndpoint = 1.2.3.4:51820\n"
        );
        assert!(WgConfig::parse(&two_peers).is_err());

        let unknown_section = format!("{base}\n[WireGuard]\nFoo = bar\n");
        assert!(WgConfig::parse(&unknown_section).is_err());

        let key_before_section = format!("PrivateKey = {PRIV_OK}\n{base}");
        assert!(WgConfig::parse(&key_before_section).is_err());

        let empty = "";
        assert!(WgConfig::parse(empty).is_err());
    }

    #[test]
    fn ipv6_endpoint_and_allowed_ips_parse() {
        let text = format!(
            "[Interface]\nPrivateKey = {PRIV_OK}\nAddress = fd00::2/128\n[Peer]\nPublicKey = {PUB_OK}\nAllowedIPs = ::/0, 10.0.0.0/8\nEndpoint = [2001:db8::1]:51820\n"
        );
        let cfg = WgConfig::parse(&text).unwrap();
        assert_eq!(cfg.peer.endpoint, "[2001:db8::1]:51820");
        assert_eq!(cfg.interface.addresses, vec!["fd00::2/128"]);
        assert!(cfg.summary().is_nordvpn_like_endpoint);

        let bad_unbracketed = text.replace("[2001:db8::1]:51820", "2001:db8::1:51820");
        assert!(WgConfig::parse(&bad_unbracketed).is_err());
    }

    #[test]
    fn summary_and_redacted_text_never_leak_secrets() {
        let cfg = WgConfig::parse(&valid_text()).unwrap();
        let summary = cfg.summary();
        let summary_json = serde_json::to_string(&summary).unwrap();
        let text = cfg.to_text();
        assert!(!summary_json.contains(PRIV_OK));
        assert!(!summary_json.contains(PSK_OK));
        assert!(!text.contains(PRIV_OK));
        assert!(!text.contains(PSK_OK));
        assert!(text.contains("<redacted>"));
        assert!(text.contains("us1234.nordvpn.com:51820"));
        // Public key is not secret and remains visible.
        assert!(text.contains(PUB_OK));

        // Debug formatting must not leak secrets either.
        let debug = format!("{cfg:?}");
        assert!(!debug.contains(PRIV_OK));
        assert!(!debug.contains(PSK_OK));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn non_nord_endpoint_is_accepted_and_flagged_correctly() {
        let text = format!(
            "[Interface]\nPrivateKey = {PRIV_OK}\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = {PUB_OK}\nAllowedIPs = 0.0.0.0/0\nEndpoint = vpn.example.net:12345\n"
        );
        let cfg = WgConfig::parse(&text).unwrap();
        assert!(!cfg.summary().is_nordvpn_like_endpoint);

        let nord_no_port_51820 = text.replace("vpn.example.net:12345", "se.nordvpn.com:12345");
        let cfg = WgConfig::parse(&nord_no_port_51820).unwrap();
        assert!(cfg.summary().is_nordvpn_like_endpoint);

        let port_51820 = text.replace("vpn.example.net:12345", "vpn.example.net:51820");
        let cfg = WgConfig::parse(&port_51820).unwrap();
        assert!(cfg.summary().is_nordvpn_like_endpoint);

        let not_nord = text.replace("vpn.example.net:12345", "evilnordvpn.com:443");
        let cfg = WgConfig::parse(&not_nord).unwrap();
        assert!(!cfg.summary().is_nordvpn_like_endpoint);
    }

    #[test]
    fn endpoint_validation_cases() {
        assert_eq!(
            parse_endpoint("us1234.nordvpn.com:51820").unwrap(),
            ("us1234.nordvpn.com".into(), 51820)
        );
        assert_eq!(
            parse_endpoint("1.2.3.4:51820").unwrap(),
            ("1.2.3.4".into(), 51820)
        );
        assert_eq!(
            parse_endpoint("[2001:db8::1]:51820").unwrap(),
            ("2001:db8::1".into(), 51820)
        );
        for bad in [
            "",
            "nordvpn.com",
            ":51820",
            "nordvpn.com:",
            "nordvpn.com:0",
            "-bad.example:443",
            "bad_host:443",
            "host name:443",
            "[not-v6]:443",
            "2001:db8::1:51820",
        ] {
            assert!(parse_endpoint(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn keypair_generation_produces_valid_keys() {
        let (private_b64, public_b64) = generate_keypair();
        let private = decode_key("PrivateKey", &private_b64).unwrap();
        let public = decode_key("PublicKey", &public_b64).unwrap();
        assert_eq!(private.len(), 32);
        assert_eq!(public.len(), 32);
        // Different calls produce different keys.
        let (private2, _) = generate_keypair();
        assert_ne!(private_b64, private2);

        let cfg = WgConfig::parse(&format!(
            "[Interface]\nPrivateKey = {private_b64}\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = {public_b64}\nAllowedIPs = 0.0.0.0/0\nEndpoint = 1.2.3.4:51820\n"
        ))
        .unwrap();
        cfg.validate().unwrap();
    }

    #[test]
    fn validate_constructed_configs() {
        let mut cfg = WgConfig::parse(&valid_text()).unwrap();
        cfg.interface.addresses.clear();
        assert!(cfg.validate().is_err());

        let mut cfg = WgConfig::parse(&valid_text()).unwrap();
        cfg.peer.allowed_ips.push("not-a-cidr".into());
        assert!(cfg.validate().is_err());

        let mut cfg = WgConfig::parse(&valid_text()).unwrap();
        cfg.interface.mtu = Some(100);
        assert!(cfg.validate().is_err());

        let mut cfg = WgConfig::parse(&valid_text()).unwrap();
        cfg.interface.addresses = vec!["0.0.0.0/0".into()];
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn hostname_validation() {
        assert!(is_valid_hostname("us1234.nordvpn.com"));
        assert!(is_valid_hostname("localhost"));
        assert!(is_valid_hostname("a-b.c9.example."));
        assert!(!is_valid_hostname(""));
        assert!(!is_valid_hostname("-a.example"));
        assert!(!is_valid_hostname("a-.example"));
        assert!(!is_valid_hostname("a..example"));
        assert!(!is_valid_hostname("bad_host.example"));
        assert!(!is_valid_hostname("a b.example"));
    }

    #[test]
    fn key_bytes_helpers() {
        let cfg = WgConfig::parse(&valid_text()).unwrap();
        assert_eq!(cfg.private_key_bytes().unwrap().len(), 32);
        assert_eq!(cfg.peer_public_key_bytes().unwrap().len(), 32);
        assert_eq!(cfg.preshared_key_bytes().unwrap().unwrap().len(), 32);
    }
}
