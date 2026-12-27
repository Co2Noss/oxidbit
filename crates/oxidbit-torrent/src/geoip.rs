//! Offline country lookup for connected peer addresses.
//!
//! Uses the bundled DB-IP IP to Country Lite database (December 2026),
//! licensed under CC BY 4.0. See `assets/README.md`. The compressed database
//! is embedded in the executable and unpacked once on first use. No IP
//! address leaves the machine for this lookup.

use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::sync::OnceLock;

use flate2::read::GzDecoder;
use maxminddb::Reader;
use serde::Serialize;

const DBIP_GZ: &[u8] = include_bytes!("../assets/dbip-country-lite-2026-12.mmdb.gz");

/// Country name and ISO 3166-1 alpha-2 code for a peer IP.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PeerCountry {
    pub code: String,
    pub name: String,
}

struct GeoIp {
    reader: Reader<Vec<u8>>,
}

static GEOIP: OnceLock<Option<GeoIp>> = OnceLock::new();

/// Start loading the bundled database on a blocking thread. Safe to call
/// more than once; later calls return at once.
pub(crate) fn warm() {
    let _ = geoip();
}

/// Resolve an IP address to a country. Returns `None` for private, reserved
/// or unlisted addresses.
pub(crate) fn country_for_ip(ip: IpAddr) -> Option<PeerCountry> {
    let geo = geoip()?;
    let result = geo.reader.lookup(ip).ok()?;
    if !result.has_data() {
        return None;
    }
    let raw_code: Option<&str> = result
        .decode_path(&maxminddb::path!["country", "iso_code"])
        .ok()
        .flatten();
    let code = raw_code
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase)?;
    let raw_name: Option<&str> = result
        .decode_path(&maxminddb::path!["country", "names", "en"])
        .ok()
        .flatten();
    let name = raw_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| code.clone());
    Some(PeerCountry { code, name })
}

/// Resolve a peer address in `IP:port` (IPv4) or `[IPv6]:port` form.
/// Bare IP addresses are accepted too.
pub(crate) fn country_for_address(address: &str) -> Option<PeerCountry> {
    country_for_ip(parse_peer_ip(address)?)
}

/// Resolve an IP address, an `IP:port` socket address, or a bare IPv6
/// address to a country. Returns `None` for private, reserved or unlisted
/// addresses.
pub fn lookup_country(address: &str) -> Option<PeerCountry> {
    country_for_address(address)
}

fn parse_peer_ip(address: &str) -> Option<IpAddr> {
    let address = address.trim();
    if address.is_empty() {
        return None;
    }
    if let Ok(sock) = address.parse::<SocketAddr>() {
        return Some(sock.ip());
    }
    address.parse::<IpAddr>().ok()
}

fn geoip() -> Option<&'static GeoIp> {
    GEOIP
        .get_or_init(|| match load() {
            Ok(geo) => Some(geo),
            Err(err) => {
                eprintln!("peer country lookup is off: {err}");
                None
            }
        })
        .as_ref()
}

fn load() -> Result<GeoIp, String> {
    let mut decoder = GzDecoder::new(DBIP_GZ);
    let mut mmdb = Vec::with_capacity(8_500_000);
    decoder
        .read_to_end(&mut mmdb)
        .map_err(|e| format!("cannot unpack bundled DB-IP data: {e}"))?;
    let reader = Reader::from_source(mmdb)
        .map_err(|e| format!("cannot open bundled DB-IP data: {e}"))?;
    Ok(GeoIp { reader })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_country_from_ipv4_and_ipv6() {
        let us = country_for_ip("8.8.8.8".parse().unwrap()).expect("8.8.8.8 must resolve");
        assert_eq!(us.code, "US");
        assert_eq!(us.name, "United States");

        let au = country_for_ip("1.1.1.1".parse().unwrap()).expect("1.1.1.1 must resolve");
        assert_eq!(au.code, "AU");
        assert_eq!(au.name, "Australia");

        let ca = country_for_ip("2001:4860:4860::8888".parse().unwrap())
            .expect("IPv6 peer address must resolve");
        assert_eq!(ca.code, "CA");
        assert_eq!(ca.name, "Canada");
    }

    #[test]
    fn resolves_peer_address_forms() {
        assert_eq!(country_for_address("8.8.8.8:51413").unwrap().code, "US");
        assert_eq!(
            country_for_address("[2001:4860:4860::8888]:51413")
                .unwrap()
                .code,
            "CA"
        );
        assert_eq!(
            country_for_address("2001:4860:4860::8888")
                .unwrap()
                .code,
            "CA"
        );
        assert!(country_for_address("2001:4860:4860::8888:51413").is_none());
        assert_eq!(
            parse_peer_ip("8.8.8.8"),
            Some("8.8.8.8".parse::<IpAddr>().unwrap())
        );
        assert_eq!(
            parse_peer_ip("[2001:4860:4860::8888]:6881"),
            Some("2001:4860:4860::8888".parse::<IpAddr>().unwrap())
        );
        assert!(country_for_address("not-an-ip:1234").is_none());
        assert!(country_for_address("8.8.8.8:not-a-port").is_none());
        assert!(country_for_address("").is_none());
    }

    #[test]
    fn local_and_reserved_addresses_have_no_country() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "203.0.113.42"] {
            assert!(
                country_for_ip(ip.parse().unwrap()).is_none(),
                "{ip} must not resolve to a country"
            );
        }
    }

    #[test]
    fn embedded_database_is_dbip_country_lite() {
        let geo = geoip().expect("bundled DB-IP database must load");
        assert_eq!(geo.reader.metadata().database_type, "DBIP-Country-Lite");
    }
}
