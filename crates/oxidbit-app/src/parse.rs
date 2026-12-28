//! Parsing for user-supplied magnets, .torrent URLs and local .torrent files.

use std::fs;
use std::path::{Path, PathBuf};

use oxidbit_torrent::{
    AddSource, MagnetInfo, is_bare_info_hash, parse_magnet_info, prepare_magnet_link,
};

const MAX_INPUT_LEN: usize = 16 * 1024;
const MAX_LOCAL_TORRENT_BYTES: u64 = 64 * 1024 * 1024;

/// Where a new torrent came from, kept with the pending add so the safety
/// check can compare the source name and host with the resolved payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddOrigin {
    Magnet(MagnetInfo),
    TorrentUrl { url: String },
    LocalFile { path: PathBuf },
}

#[derive(Clone, Debug)]
pub struct AddJobInfo {
    pub label: String,
    pub origin: AddOrigin,
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn magnet_label(hash: &str) -> String {
    let short: String = hash.chars().take(8).collect();
    format!("Magnet {short}")
}

fn url_label(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let no_fragment = after_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let last = no_fragment
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    if last.is_empty() || !last.contains('.') {
        let host = no_fragment.split('/').next().unwrap_or("torrent");
        truncate_chars(host, 60)
    } else {
        truncate_chars(last, 60)
    }
}

/// Parse one line of user input into an engine source plus labels for the UI.
pub fn parse_add_input(raw: &str) -> Result<(AddSource, AddJobInfo), String> {
    let input = raw.trim();
    if input.is_empty() {
        return Err("Enter a magnet link, .torrent URL, or .torrent file path.".to_string());
    }
    if input.len() > MAX_INPUT_LEN {
        return Err("That input is too long.".to_string());
    }
    if input.chars().any(|c| c.is_control()) {
        return Err("Input contains control characters.".to_string());
    }

    let lower = input.to_ascii_lowercase();
    if lower.starts_with("magnet:") {
        // The same normalized magnet goes to the engine, so the pending label
        // and the requested info hash can never disagree.
        let prepared = prepare_magnet_link(input)?;
        let origin = AddOrigin::Magnet(parse_magnet_info(&prepared.magnet));
        return Ok((
            AddSource::Magnet(prepared.magnet),
            AddJobInfo {
                label: magnet_label(&prepared.info_hash),
                origin,
            },
        ));
    }

    if lower.starts_with("http://") || lower.starts_with("https://") {
        if input.chars().any(char::is_whitespace) {
            return Err("A .torrent URL must not contain spaces.".to_string());
        }
        return Ok((
            AddSource::TorrentUrl(input.to_string()),
            AddJobInfo {
                label: url_label(input),
                origin: AddOrigin::TorrentUrl {
                    url: input.to_string(),
                },
            },
        ));
    }

    if is_bare_info_hash(input) {
        let prepared = prepare_magnet_link(input)?;
        let origin = AddOrigin::Magnet(parse_magnet_info(&prepared.magnet));
        return Ok((
            AddSource::Magnet(prepared.magnet),
            AddJobInfo {
                label: magnet_label(&prepared.info_hash),
                origin,
            },
        ));
    }

    // Local file path (quotes are tolerated because file managers' "Copy as path" adds them).
    let path_text = input
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| input.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(input)
        .trim();
    let path = Path::new(path_text);
    if path_text.to_ascii_lowercase().starts_with("file://") {
        return Err("Use a local file path (for example /home/you/Downloads/file.torrent or C:\\Downloads\\file.torrent), not a file:// URL.".to_string());
    }
    if path.is_file() {
        let meta =
            fs::metadata(path).map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
        if meta.len() == 0 {
            return Err("That .torrent file is empty.".to_string());
        }
        if meta.len() > MAX_LOCAL_TORRENT_BYTES {
            return Err("That .torrent file is larger than 64 MiB.".to_string());
        }
        let bytes = fs::read(path).map_err(|e| format!("Cannot read '{}': {e}", path.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Torrent file".to_string());
        return Ok((
            AddSource::TorrentBytes(bytes),
            AddJobInfo {
                label: truncate_chars(&name, 70),
                origin: AddOrigin::LocalFile {
                    path: path.to_path_buf(),
                },
            },
        ));
    }
    if path_text.to_ascii_lowercase().ends_with(".torrent") {
        return Err(format!("File not found: {path_text}"));
    }

    Err("Enter a magnet link (magnet:?xt=urn:btih:…), an http(s) .torrent URL, or a path to a .torrent file.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_magnets_hex_and_base32() {
        let hex = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Test";
        let (src, info) = parse_add_input(hex).unwrap();
        assert!(matches!(src, AddSource::Magnet(m) if m == hex));
        assert_eq!(info.label, "Magnet 01234567");
        assert!(matches!(
            &info.origin,
            AddOrigin::Magnet(magnet) if magnet.display_name.as_deref() == Some("Test")
        ));
        let b32 = "MAGNET:?XT=urn:btih:ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let (src, info) = parse_add_input(b32).unwrap();
        assert!(matches!(
            src,
            AddSource::Magnet(m)
                if m == "magnet:?xt=urn:btih:00443214c74254b635cf84653a56d7c675be77df"
        ));
        assert_eq!(info.label, "Magnet 00443214");
    }

    #[test]
    fn rejects_conflicting_magnet_hashes_and_fake_xt_matches() {
        let first = "0123456789abcdef0123456789abcdef01234567";
        let second = "89abcdef0123456789abcdef0123456789abcdef";
        let conflict = format!("magnet:?xt=urn:btih:{first}&xt=urn:btih:{second}");
        let err = parse_add_input(&conflict).unwrap_err();
        assert!(err.contains("conflicting"), "{err}");

        // `next=` ends in `xt=`; it must not be read as an xt parameter.
        let fake = format!("magnet:?dn=next=urn:btih:{first}");
        let err = parse_add_input(&fake).unwrap_err();
        assert!(err.contains("xt=urn:btih"), "{err}");

        // Repeating the same hash is not a conflict and produces one xt value.
        let repeated = format!(
            "magnet:?xt=urn:btih:{first}&xt=urn:btih:{}&dn=Same",
            first.to_uppercase()
        );
        let (src, info) = parse_add_input(&repeated).unwrap();
        assert!(matches!(
            src,
            AddSource::Magnet(m)
                if m == format!("magnet:?xt=urn:btih:{first}&dn=Same")
        ));
        assert_eq!(info.label, "Magnet 01234567");
    }

    #[test]
    fn rejects_v2_only_and_bad_magnets() {
        let err = parse_add_input("magnet:?xt=urn:btmh:1220deadbeef").unwrap_err();
        assert!(err.contains("v2"));
        let err = parse_add_input("magnet:?xt=urn:btih:nothex").unwrap_err();
        assert!(err.contains("info hash"));
        let err = parse_add_input("magnet:?dn=Nohash").unwrap_err();
        assert!(err.contains("xt=urn:btih"));
    }

    #[test]
    fn parses_bare_hash_and_urls() {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let (src, info) = parse_add_input(hash).unwrap();
        assert!(matches!(src, AddSource::Magnet(m) if m == format!("magnet:?xt=urn:btih:{hash}")));
        assert_eq!(info.label, "Magnet 01234567");

        let (src, info) =
            parse_add_input("https://example.org/files/ubuntu.iso.torrent?x=1").unwrap();
        assert!(matches!(src, AddSource::TorrentUrl(u) if u.contains("ubuntu.iso.torrent")));
        assert_eq!(info.label, "ubuntu.iso.torrent");
        assert!(matches!(
            &info.origin,
            AddOrigin::TorrentUrl { url } if url.contains("ubuntu.iso.torrent")
        ));
    }

    #[test]
    fn parses_local_torrent_file_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("oxidbit-parse-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample file.torrent");
        fs::write(&file, b"d4:infod4:name4:testee").unwrap();
        let quoted = format!("\"{}\"", file.display());
        let (src, info) = parse_add_input(&quoted).unwrap();
        assert!(matches!(src, AddSource::TorrentBytes(bytes) if bytes.starts_with(b"d4:info")));
        assert_eq!(info.label, "sample file.torrent");
        let _ = fs::remove_dir_all(&dir);

        let missing = "C:\\definitely-missing\\file.torrent";
        let err = parse_add_input(missing).unwrap_err();
        assert!(err.contains("File not found"));
        assert!(parse_add_input("hello world").is_err());
    }
}
