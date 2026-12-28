//! Magnet link normalization and resolved-metadata hash checks.

use std::sync::Arc;

use librqbit::{ManagedTorrent, Session};

use crate::TorrentError;

const MAGNET_HASH_ERROR: &str =
    "Magnet info hash must be 40 hex characters or 32 Base32 characters.";

/// A magnet link normalized to the one v1 info hash that OxidBit will request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedMagnet {
    /// Canonical `magnet:?xt=urn:btih:<hex>` URL passed to librqbit.
    pub magnet: String,
    /// Lowercase 40-character hex v1 info hash named by the magnet.
    pub info_hash: String,
}

/// Non-hash fields from a magnet link, used to show where an add came from
/// and to compare the magnet's names and hosts with the resolved content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MagnetInfo {
    pub display_name: Option<String>,
    pub trackers: Vec<String>,
    pub web_seeds: Vec<String>,
    pub exact_sources: Vec<String>,
    pub acceptable_sources: Vec<String>,
}

/// Read the display name, trackers and sources from a magnet link.
/// Invalid links or missing fields produce an empty value, never an error.
pub fn parse_magnet_info(raw: &str) -> MagnetInfo {
    let mut info = MagnetInfo::default();
    let Ok(url) = url::Url::parse(raw.trim()) else {
        return info;
    };
    if url.scheme() != "magnet" {
        return info;
    }
    for (key, value) in url.query_pairs() {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let key = key.to_ascii_lowercase();
        let slot = match key.as_str() {
            "dn" => {
                if info.display_name.is_none() {
                    info.display_name = Some(value.to_owned());
                }
                continue;
            }
            "tr" => &mut info.trackers,
            "ws" => &mut info.web_seeds,
            "xs" => &mut info.exact_sources,
            "as" => &mut info.acceptable_sources,
            _ => continue,
        };
        if !slot.iter().any(|item| item == value) {
            slot.push(value.to_owned());
        }
    }
    info
}

/// Parse and normalize a magnet link (or bare info hash) before use.
///
/// The UI label, the pending row and the engine must all name the same info
/// hash. librqbit uses the last `xt` value in a magnet, so a magnet with two
/// different `xt=urn:btih:` values can show one hash and request another. This
/// function rejects conflicting v1 hashes, accepts case-insensitive `xt` keys
/// and `urn:btih:` prefixes, and emits one canonical lowercase `xt` value.
/// Trackers and other query pairs are kept.
pub fn prepare_magnet_link(raw: &str) -> Result<PreparedMagnet, String> {
    let raw = raw.trim();
    if is_bare_info_hash(raw) {
        let info_hash = canonical_v1_hash(raw)?;
        return Ok(PreparedMagnet {
            magnet: format!("magnet:?xt=urn:btih:{info_hash}"),
            info_hash,
        });
    }
    if !raw.to_ascii_lowercase().starts_with("magnet:?") {
        return Err("expected a magnet:? link or a 40-character info hash".into());
    }
    let url = url::Url::parse(raw).map_err(|_| "Magnet link is not a valid URL.".to_string())?;
    if url.scheme() != "magnet" {
        return Err("Magnet link is not a valid URL.".into());
    }

    let mut v1_hash: Option<String> = None;
    let mut saw_v2 = false;
    let mut other_pairs: Vec<(String, String)> = Vec::new();
    for (key, value) in url.query_pairs() {
        if key.eq_ignore_ascii_case("xt") {
            if let Some(hash) = strip_prefix_ignore_ascii_case(&value, "urn:btih:") {
                if !is_bare_info_hash(hash) {
                    return Err(MAGNET_HASH_ERROR.into());
                }
                let canonical = canonical_v1_hash(hash)?;
                match &v1_hash {
                    Some(previous) if previous != &canonical => {
                        return Err("Magnet link has conflicting info hashes. Use a magnet with one xt=urn:btih value.".into());
                    }
                    _ => v1_hash = Some(canonical),
                }
            } else if strip_prefix_ignore_ascii_case(&value, "urn:btmh:").is_some() {
                saw_v2 = true;
            } else {
                return Err("Magnet link has an unsupported xt value.".into());
            }
        } else {
            other_pairs.push((key.into_owned(), value.into_owned()));
        }
    }

    let Some(info_hash) = v1_hash else {
        if saw_v2 {
            return Err(
                "BitTorrent v2-only magnets are not supported yet. Use a v1 magnet (xt=urn:btih)."
                    .into(),
            );
        }
        return Err("Magnet link is missing xt=urn:btih:<info hash>.".into());
    };

    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in other_pairs {
        serializer.append_pair(&key, &value);
    }
    let rest = serializer.finish();
    let magnet = if rest.is_empty() {
        format!("magnet:?xt=urn:btih:{info_hash}")
    } else {
        format!("magnet:?xt=urn:btih:{info_hash}&{rest}")
    };
    Ok(PreparedMagnet { magnet, info_hash })
}

fn strip_prefix_ignore_ascii_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let bytes = value.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    if bytes.len() >= prefix_bytes.len()
        && bytes[..prefix_bytes.len()].eq_ignore_ascii_case(prefix_bytes)
    {
        value.get(prefix_bytes.len()..)
    } else {
        None
    }
}

fn canonical_v1_hash(hash: &str) -> Result<String, String> {
    let parsed = librqbit::Magnet::parse(&format!("magnet:?xt=urn:btih:{hash}"))
        .map_err(|_| MAGNET_HASH_ERROR.to_string())?;
    parsed
        .as_id20()
        .map(|id| id.as_string())
        .ok_or_else(|| MAGNET_HASH_ERROR.to_string())
}

/// Check that a freshly added magnet handle and its resolved metadata match the
/// info hash requested by the magnet.
fn verify_resolved_magnet_hash(
    handle: &Arc<ManagedTorrent>,
    requested_hash: &str,
) -> Result<(), String> {
    let handle_hash = handle.info_hash().as_string();
    if handle_hash != requested_hash {
        return Err(format!(
            "engine info hash {handle_hash} does not match requested info hash {requested_hash}"
        ));
    }
    let metadata = handle
        .metadata
        .load_full()
        .ok_or_else(|| "resolved magnet metadata is missing".to_string())?;
    verify_torrent_hash(requested_hash, &metadata.torrent_bytes)
}

/// Recompute the v1 info hash from `.torrent` bytes (the raw `info` dictionary)
/// and compare it with the requested hash.
pub(crate) fn verify_torrent_hash(requested_hash: &str, torrent_bytes: &[u8]) -> Result<(), String> {
    let parsed = librqbit::torrent_from_bytes(torrent_bytes)
        .map_err(|e| format!("could not parse resolved torrent metadata: {e}"))?;
    let actual_hash = parsed.info_hash.as_string();
    if actual_hash != requested_hash {
        return Err(format!(
            "resolved metadata info hash {actual_hash} does not match requested info hash {requested_hash}"
        ));
    }
    Ok(())
}

/// Verify a magnet add result and roll back only a torrent that this add
/// created. `AlreadyManaged` can name a different torrent after an ID
/// collision; that torrent must stay in the session.
pub(crate) async fn verify_magnet_response(
    session: &Arc<Session>,
    handle: &Arc<ManagedTorrent>,
    was_added: bool,
    requested_hash: &str,
) -> Result<(), TorrentError> {
    if let Err(reason) = verify_resolved_magnet_hash(handle, requested_hash) {
        if was_added {
            let _ = session.delete(handle.id().into(), false).await;
        }
        return Err(TorrentError::Engine(format!(
            "torrent metadata was rejected: {reason}"
        )));
    }
    Ok(())
}

/// Return true for a 40-character hex or 32-character uppercase Base32 info hash.
pub fn is_bare_info_hash(s: &str) -> bool {
    let len = s.len();
    (len == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        || (len == 32
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AddOptions, AddSource, TorrentConfig, TorrentManager};

    #[test]
    fn magnet_info_reads_name_trackers_and_sources() {
        let raw = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567\
                   &dn=Show.S01E01.1080p.WEB&tr=udp%3A%2F%2Ftracker.example%3A1337%2Fannounce\
                   &tr=udp%3A%2F%2Ftracker.example%3A1337%2Fannounce\
                   &ws=https%3A%2F%2Fseed.example%2Ffile&xs=https%3A%2F%2Fexact.example%2Fmeta\
                   &as=https%3A%2F%2Faccept.example%2Fmeta";
        let info = parse_magnet_info(raw);
        assert_eq!(info.display_name.as_deref(), Some("Show.S01E01.1080p.WEB"));
        assert_eq!(info.trackers, vec!["udp://tracker.example:1337/announce"]);
        assert_eq!(info.web_seeds, vec!["https://seed.example/file"]);
        assert_eq!(info.exact_sources, vec!["https://exact.example/meta"]);
        assert_eq!(info.acceptable_sources, vec!["https://accept.example/meta"]);
        assert!(parse_magnet_info("not a magnet").display_name.is_none());
    }

    #[test]
    fn magnet_preparation_and_hash_verification() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let other = "89abcdef0123456789abcdef0123456789abcdef";
        let prepared = prepare_magnet_link(&format!(
            "magnet:?xt=urn:btih:{hash}&dn=Test&tr=udp%3A%2F%2Ftracker.example%3A6969%2Fannounce"
        ))
        .unwrap();
        assert_eq!(prepared.info_hash, hash);
        assert!(
            prepared
                .magnet
                .starts_with(&format!("magnet:?xt=urn:btih:{hash}&"))
        );
        assert!(prepared.magnet.contains("dn=Test"));
        assert!(
            prepared
                .magnet
                .contains("tr=udp%3A%2F%2Ftracker.example%3A6969%2Fannounce")
        );

        // librqbit uses the last xt; OxidBit must reject two different hashes.
        let conflict = format!("magnet:?xt=urn:btih:{hash}&xt=urn:btih:{other}");
        let err = prepare_magnet_link(&conflict).unwrap_err();
        assert!(err.contains("conflicting"), "{err}");

        // Same hash twice (different case) is one hash; uppercase XT is normalized.
        let repeated = format!(
            "MAGNET:?XT=URN:BTIH:{}&xt=urn:btih:{hash}",
            hash.to_uppercase()
        );
        let prepared = prepare_magnet_link(&repeated).unwrap();
        assert_eq!(prepared.info_hash, hash);
        assert_eq!(prepared.magnet, format!("magnet:?xt=urn:btih:{hash}"));

        // A value that merely ends in "xt=" is not an xt parameter.
        let fake = format!("magnet:?dn=next=urn:btih:{hash}");
        assert!(
            prepare_magnet_link(&fake)
                .unwrap_err()
                .contains("xt=urn:btih")
        );
        assert!(
            prepare_magnet_link("magnet:?xt=urn:btmh:1220deadbeef")
                .unwrap_err()
                .contains("v2")
        );

        // Non-ASCII xt values must return an error, never panic on a UTF-8 boundary.
        for bad in [
            "magnet:?xt=ééééé",
            "magnet:?xt=%FF%FF%FF%FF",
            "magnet:?xt=URN%3ABTIH%3Aééé",
        ] {
            assert!(prepare_magnet_link(bad).is_err(), "{bad}");
        }

        // Minimal one-file torrent; info hash from the raw bencoded info dict.
        let torrent = b"d4:infod6:lengthi4e4:name4:test12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let expected = "a3d11b2ff4709ca5555daedd39ec21b9aa89d4be";
        assert!(verify_torrent_hash(expected, torrent).is_ok());
        let err = verify_torrent_hash(hash, torrent).unwrap_err();
        assert!(err.contains("does not match"), "{err}");
        assert!(err.contains(expected), "{err}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn magnet_verification_uses_real_handle_and_guards_rollback() {
        let root = tempfile::tempdir().unwrap();
        let probe = std::net::TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: root.path().join("dl"),
            state_dir: root.path().join("state"),
            listen_port: port,
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            ..Default::default()
        });
        manager.start().await.unwrap();
        let session = manager.session().unwrap();
        let torrent = b"d4:infod6:lengthi4e4:name4:test12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let actual = "a3d11b2ff4709ca5555daedd39ec21b9aa89d4be";
        let wrong = "0123456789abcdef0123456789abcdef01234567";

        // A real added handle passes the correct hash and fails a different one.
        manager
            .add(
                AddSource::TorrentBytes(torrent.to_vec()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let handle = session
            .with_torrents(|torrents| {
                let mut found = None;
                for (_, h) in torrents {
                    if h.info_hash().as_string() == actual {
                        found = Some(h.clone());
                        break;
                    }
                }
                found
            })
            .unwrap();
        assert!(verify_resolved_magnet_hash(&handle, actual).is_ok());
        let err = verify_resolved_magnet_hash(&handle, wrong).unwrap_err();
        assert!(err.contains("does not match"), "{err}");

        // Verification failure removes a handle that this add created.
        let err = verify_magnet_response(&session, &handle, true, wrong)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("rejected"), "{err}");
        assert_eq!(session.with_torrents(|torrents| torrents.count()), 0);

        // Verification failure must not remove an AlreadyManaged torrent.
        manager
            .add(
                AddSource::TorrentBytes(torrent.to_vec()),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let handle = session
            .with_torrents(|torrents| torrents.next().map(|(_, h)| h.clone()))
            .unwrap();
        let err = verify_magnet_response(&session, &handle, false, wrong)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("rejected"), "{err}");
        assert_eq!(session.with_torrents(|torrents| torrents.count()), 1);
        manager.stop().await;
    }
}
