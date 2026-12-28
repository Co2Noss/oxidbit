//! Local preflight safety check for new magnets and `.torrent` files.
//!
//! The assessment runs locally and contacts no scanning service. Getting the
//! metadata can still use the network (fetching a `.torrent` URL or resolving a
//! magnet through trackers, DHT and peers), but no payload bytes are downloaded
//! and nothing is uploaded for scanning. It compares the files, archives, disk
//! images, programs, documents, trackers and web seeds with the name and source
//! the user supplied. It is a warning system, not a virus scanner: an archive or
//! an unknown file can still be dangerous, and a clean result is not a
//! guarantee.

use std::collections::BTreeSet;

use oxidbit_gui::PendingSafetyUi;
use oxidbit_torrent::TorrentMetaSummary;

use crate::parse::{AddOrigin, truncate_chars};

const MAX_FINDINGS: usize = 8;
const MAX_LISTED_FILES: usize = 6;
const MAX_NAMED_FILES: usize = 3;

const PROGRAM_EXTS: &[&str] = &[
    "exe", "scr", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh",
    "hta", "msi", "msp", "dll", "sys", "cpl", "lnk", "reg", "pif", "jar", "app", "command",
    "scpt", "workflow", "sh", "bash", "zsh", "desktop", "msc", "inf", "scf", "url", "webloc",
    "isp", "application",
];
const MACRO_DOC_EXTS: &[&str] = &[
    "docm", "xlsm", "pptm", "dotm", "xlam", "ppam", "xlsb", "chm", "doc", "xls", "ppt",
];
const ARCHIVE_EXTS: &[&str] = &[
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "cab", "arj", "lzh", "zipx",
    "zst", "iso", "img", "vhd", "vhdx", "vmdk",
];
const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "avi", "mov", "wmv", "m4v", "webm", "flv", "mpg", "mpeg", "m2ts", "ts", "vob",
    "3gp", "ogv", "divx", "rmvb",
];

const MEDIA_TOKENS: &[&str] = &[
    "720p", "1080p", "2160p", "480p", "4k", "web-dl", "webrip", "bluray", "brrip", "hdtv", "x264",
    "x265", "hevc", "h264", "hdrip", "dvdrip", "remux", "hdr",
];
const GENERIC_TOKENS: &[&str] = &[
    "torrent", "download", "file", "files", "the", "and", "of", "a", "an", "movie", "tv", "show",
    "series", "episode", "season", "complete", "web", "dl", "webrip", "bluray", "hdtv", "x264",
    "x265", "hevc", "h264", "720p", "1080p", "2160p", "480p", "4k", "hdr", "aac", "dts", "remux",
    "proper", "repack", "unknown", "magnet", "link", "www", "com", "org", "net", "zip", "rar",
    "7z", "exe", "mkv", "mp4", "avi", "mov", "iso", "msi", "pdf",
];

fn push_unique(target: &mut Vec<String>, value: String) {
    if !value.is_empty() && !target.iter().any(|item| item == &value) {
        target.push(value);
    }
}

fn split_url(url: &str) -> Option<(String, String, Option<String>)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let no_fragment = rest.split('#').next().unwrap_or(rest);
    let without_query = no_fragment.split('?').next().unwrap_or(no_fragment);
    let (authority, path) = match without_query.split_once('/') {
        Some((authority, path)) => (authority, Some(path)),
        None => (without_query, None),
    };
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let file_name = path
        .and_then(|p| p.rsplit('/').next())
        .filter(|name| !name.is_empty())
        .map(percent_decode);
    Some((scheme, host.to_ascii_lowercase(), file_name))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high << 4) | low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn url_scheme(url: &str) -> Option<String> {
    split_url(url).map(|(scheme, _, _)| scheme)
}

fn url_host(url: &str) -> Option<String> {
    split_url(url)
        .map(|(_, host, _)| host)
        .filter(|host| !host.is_empty())
}

fn hosts_from_urls<'a>(urls: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut hosts = Vec::new();
    for url in urls {
        if let Some(host) = url_host(url) {
            push_unique(&mut hosts, host);
        }
    }
    hosts
}

fn display_file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn normalized_file_name(path: &str) -> &str {
    // Windows ignores trailing dots and spaces in file names, so `payload.exe.`
    // runs as `payload.exe`.
    display_file_name(path).trim_end_matches(|c: char| c == '.' || c.is_whitespace())
}

fn extension_of(path: &str) -> Option<String> {
    let name = normalized_file_name(path);
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

fn inner_extension_of(name: &str) -> Option<String> {
    let (stem, _) = normalized_file_name(name).rsplit_once('.')?;
    extension_of(stem)
}

fn is_disguised_inner(inner: &str) -> bool {
    VIDEO_EXTS.contains(&inner)
        || ARCHIVE_EXTS.contains(&inner)
        || MACRO_DOC_EXTS.contains(&inner)
        || matches!(
            inner,
            "pdf" | "jpg" | "jpeg" | "png" | "gif" | "txt" | "mp3" | "flac" | "epub"
                | "docx" | "xlsx" | "pptx" | "rtf" | "csv"
        )
}

fn has_video_cues(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if extension_of(&lower).is_some_and(|ext| VIDEO_EXTS.contains(&ext.as_str())) {
        return true;
    }
    if lower.contains("web-dl") || lower.contains("webrip") {
        return true;
    }
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if token.is_empty() {
            continue;
        }
        if MEDIA_TOKENS.contains(&token) {
            return true;
        }
        if is_season_episode(token) {
            return true;
        }
    }
    false
}

fn is_season_episode(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() < 4 || bytes[0] != b's' {
        return false;
    }
    let mut i = 1;
    let season_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == season_start || i >= bytes.len() || bytes[i] != b'e' {
        return false;
    }
    i += 1;
    let episode_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    i > episode_start && i == bytes.len()
}

fn is_double_extension(name: &str) -> bool {
    let Some(ext) = extension_of(name) else {
        return false;
    };
    if !PROGRAM_EXTS.contains(&ext.as_str()) {
        return false;
    }
    inner_extension_of(name).is_some_and(|inner| is_disguised_inner(&inner))
}

fn is_disguised_archive(name: &str) -> bool {
    let Some(ext) = extension_of(name) else {
        return false;
    };
    if !ARCHIVE_EXTS.contains(&ext.as_str()) {
        return false;
    }
    inner_extension_of(name).is_some_and(|inner| is_disguised_inner(&inner))
}

fn descriptive_tokens(text: &str) -> BTreeSet<String> {
    let lower = text.to_ascii_lowercase();
    let mut tokens = BTreeSet::new();
    for token in lower.split(|c: char| !c.is_alphanumeric()) {
        let length = token.chars().count();
        if length < 2 || token.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if length >= 16 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        if GENERIC_TOKENS.contains(&token) {
            continue;
        }
        tokens.insert(token.to_string());
    }
    tokens
}

fn source_title(source_name: &str) -> String {
    let trimmed = source_name.trim();
    if trimmed.to_ascii_lowercase().ends_with(".torrent") {
        trimmed[..trimmed.len() - ".torrent".len()].to_string()
    } else {
        trimmed.to_string()
    }
}

fn human_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn classify_extensions(files: &[(String, u64)]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut programs = Vec::new();
    let mut macros = Vec::new();
    let mut archives = Vec::new();
    for (path, _) in files {
        let Some(ext) = extension_of(path) else {
            continue;
        };
        if PROGRAM_EXTS.contains(&ext.as_str()) {
            programs.push(path.clone());
        } else if MACRO_DOC_EXTS.contains(&ext.as_str()) {
            macros.push(path.clone());
        } else if ARCHIVE_EXTS.contains(&ext.as_str()) {
            archives.push(path.clone());
        }
    }
    (programs, macros, archives)
}

fn origin_details(
    origin: &AddOrigin,
    meta: &TorrentMetaSummary,
) -> (String, Option<String>, Option<String>, Vec<String>, Vec<String>) {
    // Returns (origin text, source name, source host, trackers, web seeds).
    let mut trackers = meta.trackers.clone();
    let mut web_seeds = meta.web_seeds.clone();
    let (origin_text, source_name, source_host) = match origin {
        AddOrigin::Magnet(info) => {
            for tracker in &info.trackers {
                push_unique(&mut trackers, tracker.clone());
            }
            for seed in &info.web_seeds {
                push_unique(&mut web_seeds, seed.clone());
            }
            let mut text = "Magnet link".to_string();
            if let Some(name) = &info.display_name {
                text.push_str(" · display name: ");
                text.push_str(name);
            }
            if !info.exact_sources.is_empty() {
                let hosts = hosts_from_urls(info.exact_sources.iter().map(String::as_str));
                if !hosts.is_empty() {
                    text.push_str(" · exact source: ");
                    text.push_str(&hosts.join(", "));
                }
            }
            if !info.acceptable_sources.is_empty() {
                let hosts = hosts_from_urls(info.acceptable_sources.iter().map(String::as_str));
                if !hosts.is_empty() {
                    text.push_str(" · acceptable source: ");
                    text.push_str(&hosts.join(", "));
                }
            }
            let source_host = info
                .exact_sources
                .iter()
                .chain(info.acceptable_sources.iter())
                .find_map(|url| url_host(url));
            (text, info.display_name.clone(), source_host)
        }
        AddOrigin::TorrentUrl { url } => {
            let (_, host, file_name) = split_url(url).unwrap_or_default();
            let source_host = (!host.is_empty()).then_some(host.clone());
            let text = match &source_host {
                Some(host) => match &file_name {
                    Some(name) => format!("Torrent URL · {host} · {name}"),
                    None => format!("Torrent URL · {host}"),
                },
                None => format!("Torrent URL · {}", truncate_chars(url, 80)),
            };
            let source_name = file_name
                .filter(|name| name.to_ascii_lowercase().ends_with(".torrent"));
            (text, source_name, source_host)
        }
        AddOrigin::LocalFile { path } => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            let text = match &name {
                Some(name) => format!("Local file · {name}"),
                None => format!("Local file · {}", truncate_chars(&path.display().to_string(), 80)),
            };
            (text, name, None)
        }
    };
    (origin_text, source_name, source_host, trackers, web_seeds)
}

fn cap_findings(mut findings: Vec<String>) -> Vec<String> {
    if findings.len() > MAX_FINDINGS {
        let extra = findings.len() - (MAX_FINDINGS - 1);
        findings.truncate(MAX_FINDINGS - 1);
        findings.push(format!("…and {extra} more warnings."));
    }
    findings
}

/// Compare one resolved torrent's metadata with the input that requested it.
pub fn assess(origin: &AddOrigin, meta: &TorrentMetaSummary) -> PendingSafetyUi {
    let (origin_text, source_name, source_host, trackers, web_seeds) =
        origin_details(origin, meta);
    let tracker_hosts = hosts_from_urls(trackers.iter().map(String::as_str));
    let web_seed_hosts = hosts_from_urls(web_seeds.iter().map(String::as_str));

    let torrent_name = if meta.name.trim().is_empty() {
        "Unnamed torrent".to_string()
    } else {
        meta.name.trim().to_string()
    };
    let mut files: Vec<(String, u64)> = meta
        .files
        .iter()
        .map(|file| (file.path.clone(), file.length))
        .collect();
    if files.is_empty() {
        files.push((torrent_name.clone(), 0));
    }
    let total_bytes = meta.total_bytes();
    let extensions: Vec<String> = files
        .iter()
        .filter_map(|(path, _)| extension_of(path))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let file_summary = format!(
        "{} · {} · {}",
        if files.len() == 1 {
            "1 file".to_string()
        } else {
            format!("{} files", files.len())
        },
        human_size(total_bytes),
        if extensions.is_empty() {
            "no extension".to_string()
        } else {
            extensions
                .iter()
                .map(|ext| format!(".{ext}"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    let listed_files: Vec<String> = files
        .iter()
        .take(MAX_LISTED_FILES)
        .map(|(path, length)| {
            format!(
                "{} ({})",
                truncate_chars(path, 70),
                human_size(*length)
            )
        })
        .collect();

    let (program_files, macro_files, archive_files) = classify_extensions(&files);
    let has_video = files.iter().any(|(path, _)| {
        extension_of(path).is_some_and(|ext| VIDEO_EXTS.contains(&ext.as_str()))
    });
    let source_title = source_name.as_deref().map(source_title).unwrap_or_default();
    let media_expected = has_video_cues(&source_title)
        || has_video_cues(&torrent_name)
        || archive_files
            .iter()
            .chain(program_files.iter())
            .any(|path| has_video_cues(display_file_name(path)));

    let mut findings = Vec::new();
    let mut source_mismatch = false;
    let mut http_source = false;

    if !program_files.is_empty() {
        for path in program_files.iter().take(MAX_NAMED_FILES) {
            let name = display_file_name(path);
            if is_double_extension(name) {
                findings.push(format!(
                    "Hidden program: {name} has a double extension and ends as a program or script."
                ));
            } else {
                findings.push(format!(
                    "Contains a program or script: {name}. Do not run it."
                ));
            }
        }
        if program_files.len() > MAX_NAMED_FILES {
            findings.push(format!(
                "…and {} more program or script files.",
                program_files.len() - MAX_NAMED_FILES
            ));
        }
    }
    if !macro_files.is_empty() {
        for path in macro_files.iter().take(MAX_NAMED_FILES) {
            findings.push(format!(
                "Contains a macro-capable document: {}. Macros can run programs.",
                display_file_name(path)
            ));
        }
        if macro_files.len() > MAX_NAMED_FILES {
            findings.push(format!(
                "…and {} more macro-capable documents.",
                macro_files.len() - MAX_NAMED_FILES
            ));
        }
    }
    if !archive_files.is_empty() {
        for path in archive_files.iter().take(MAX_NAMED_FILES) {
            let name = display_file_name(path);
            if media_expected && !has_video {
                findings.push(format!(
                    "Archive or disk image instead of a video: {name}. The name looks like a TV show or movie, but this file is a container, not a video."
                ));
            } else if is_disguised_archive(name) {
                findings.push(format!(
                    "Archive disguised as another file: {name}. Rename or open it only if you trust it."
                ));
            } else {
                findings.push(format!(
                    "Contains an archive or disk image: {name}. OxidBit cannot check what is inside it before download."
                ));
            }
        }
        if archive_files.len() > MAX_NAMED_FILES {
            findings.push(format!(
                "…and {} more archive files.",
                archive_files.len() - MAX_NAMED_FILES
            ));
        }
    }

    if media_expected && !has_video {
        findings.push(
            "No video file: the name looks like a TV show or movie, but the torrent lists no video file."
                .to_string(),
        );
    }

    if let Some(source_name) = source_name.as_deref() {
        let source_tokens = descriptive_tokens(&source_title);
        if !source_tokens.is_empty() {
            let mut payload_text = torrent_name.clone();
            for (path, _) in &files {
                payload_text.push(' ');
                payload_text.push_str(path);
            }
            let payload_tokens = descriptive_tokens(&payload_text);
            if !payload_tokens.is_empty()
                && source_tokens.is_disjoint(&payload_tokens)
            {
                source_mismatch = true;
                findings.push(format!(
                    "Source mismatch: '{source_name}' does not match the torrent name '{torrent_name}'."
                ));
            }
        }
    }

    if let AddOrigin::TorrentUrl { url } = origin {
        if url_scheme(url).as_deref() == Some("http") {
            http_source = true;
            findings.push(
                "Unencrypted link: the .torrent URL uses HTTP, not HTTPS, so the file could be changed in transit."
                    .to_string(),
            );
        }
    }

    let headline = if !program_files.is_empty() {
        "Contains a program or script."
    } else if !macro_files.is_empty() {
        "Contains a macro-capable document."
    } else if !archive_files.is_empty() && media_expected && !has_video {
        "Archive instead of the video you expected."
    } else if !archive_files.is_empty() {
        "Contains an archive or disk image that cannot be checked."
    } else if media_expected && !has_video {
        "No video file in this torrent."
    } else if source_mismatch {
        "The source name does not match this torrent."
    } else if http_source {
        "The .torrent link is not encrypted."
    } else {
        "Safety check passed."
    };
    let findings = cap_findings(findings);

    PendingSafetyUi {
        headline: headline.to_string(),
        origin: truncate_chars(&origin_text, 120),
        torrent_name: truncate_chars(&torrent_name, 100),
        file_summary,
        files: listed_files,
        findings,
        source_host,
        tracker_hosts,
        web_seed_hosts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxidbit_torrent::{MagnetInfo, TorrentMetaFile};

    fn meta(name: &str, files: &[(&str, u64)], trackers: &[&str], web_seeds: &[&str]) -> TorrentMetaSummary {
        TorrentMetaSummary {
            name: name.to_string(),
            files: files
                .iter()
                .map(|(path, length)| TorrentMetaFile {
                    path: (*path).to_string(),
                    length: *length,
                })
                .collect(),
            trackers: trackers.iter().map(|s| (*s).to_string()).collect(),
            web_seeds: web_seeds.iter().map(|s| (*s).to_string()).collect(),
            ..Default::default()
        }
    }

    fn url_origin(url: &str) -> AddOrigin {
        AddOrigin::TorrentUrl { url: url.to_string() }
    }

    fn magnet_origin(dn: &str) -> AddOrigin {
        AddOrigin::Magnet(MagnetInfo {
            display_name: Some(dn.to_string()),
            ..Default::default()
        })
    }

    #[test]
    fn flags_archive_in_place_of_a_video_like_the_eztv_attack() {
        let origin = url_origin(
            "https://eztvx.to/ep/Show.S01E01.1080p.WEB.h264-GROUP.torrent",
        );
        let torrent = meta(
            "Show.S01E01.1080p.WEB.h264-GROUP.zip",
            &[("Show.S01E01.1080p.WEB.h264-GROUP.zip", 1_500_000)],
            &["udp://tracker.opentrackr.org:1337/announce"],
            &["https://cdn.example/file.zip"],
        );
        let report = assess(&origin, &torrent);
        assert!(!report.findings.is_empty());
        assert!(report.findings.iter().any(|f| f.contains("instead of a video")));
        assert!(report.findings.iter().any(|f| f.contains("No video file")));
        assert_eq!(report.source_host.as_deref(), Some("eztvx.to"));
        assert_eq!(report.tracker_hosts, vec!["tracker.opentrackr.org"]);
        assert_eq!(report.web_seed_hosts, vec!["cdn.example"]);
        assert!(report.origin.contains("eztvx.to"));
        assert_eq!(report.headline, "Archive instead of the video you expected.");
        assert!(report.file_summary.contains(".zip"));
        assert!(report.files[0].contains(".zip"));
    }

    #[test]
    fn flags_executables_double_extensions_and_macro_documents() {
        let origin = magnet_origin("Show.S02E03.1080p.mkv");
        let torrent = meta(
            "Show.S02E03.1080p.mkv",
            &[
                ("Show.S02E03.1080p.mkv.exe", 2_000_000),
                ("Read Me.pdf", 500),
            ],
            &[],
            &[],
        );
        let report = assess(&origin, &torrent);
        assert!(!report.findings.is_empty());
        assert!(report.findings.iter().any(|f| f.contains("Hidden program")));
        assert!(report.findings.iter().any(|f| f.contains("No video file")));
        assert_eq!(report.headline, "Contains a program or script.");
        assert!(report.origin.contains("Magnet link"));
        assert!(report.origin.contains("Show.S02E03.1080p.mkv"));

        let macro_report = assess(
            &origin,
            &meta(
                "Show.S02E03.1080p.mkv",
                &[("Episode.docm", 10_000)],
                &[],
                &[],
            ),
        );
        assert!(!macro_report.findings.is_empty());
        assert!(macro_report.findings.iter().any(|f| f.contains("macro-capable document")));
        assert!(macro_report.findings.iter().any(|f| f.contains("No video file")));
    }

    #[test]
    fn passes_a_normal_video_and_shows_origin_comparison_data() {
        let origin = url_origin(
            "https://example.org/files/Show.S01E01.1080p.WEB.h264-GROUP.torrent",
        );
        let torrent = meta(
            "Show.S01E01.1080p.WEB.h264-GROUP",
            &[
                ("Show.S01E01.1080p.WEB.h264-GROUP/Show.S01E01.1080p.WEB.h264-GROUP.mkv", 900_000_000),
                ("Show.S01E01.1080p.WEB.h264-GROUP/Show.S01E01.1080p.WEB.h264-GROUP.srt", 50_000),
            ],
            &["https://tracker.example/announce"],
            &[],
        );
        let report = assess(&origin, &torrent);
        assert!(report.findings.is_empty());
        assert_eq!(report.headline, "Safety check passed.");
        assert_eq!(report.source_host.as_deref(), Some("example.org"));
        assert_eq!(report.tracker_hosts, vec!["tracker.example"]);
        assert!(report.file_summary.contains("2 files"));
        assert!(report.file_summary.contains(".mkv"));
        assert!(report.origin.contains("example.org"));
    }

    #[test]
    fn flags_source_name_mismatch_and_plain_http() {
        let origin = url_origin("https://example.org/files/My.Show.S01E01.torrent");
        let torrent = meta(
            "Other.Movie.2024.1080p",
            &[("Other.Movie.2024.1080p.mkv", 500_000_000)],
            &[],
            &[],
        );
        let report = assess(&origin, &torrent);
        assert!(!report.findings.is_empty());
        assert!(report.findings.iter().any(|f| f.contains("Source mismatch")));
        assert_eq!(report.headline, "The source name does not match this torrent.");

        let insecure = assess(
            &url_origin("http://example.org/files/Show.S01E01.1080p.mkv.torrent"),
            &meta(
                "Show.S01E01.1080p.mkv",
                &[("Show.S01E01.1080p.mkv", 500_000_000)],
                &[],
                &[],
            ),
        );
        assert!(!insecure.findings.is_empty());
        assert!(insecure.findings.iter().any(|f| f.contains("Unencrypted link")));
    }

    #[test]
    fn flags_archive_only_payload_and_caps_long_finding_lists() {
        let origin = AddOrigin::LocalFile {
            path: std::path::PathBuf::from("C:\\Downloads\\archive.torrent"),
        };
        let torrent = meta(
            "Archive",
            &[
                ("Archive/a.zip", 10),
                ("Archive/b.zip", 10),
                ("Archive/c.zip", 10),
                ("Archive/d.zip", 10),
                ("Archive/e.exe", 10),
                ("Archive/f.exe", 10),
                ("Archive/g.exe", 10),
                ("Archive/h.exe", 10),
                ("Archive/i.exe", 10),
                ("Archive/a.docm", 10),
                ("Archive/b.docm", 10),
                ("Archive/c.docm", 10),
                ("Archive/d.docm", 10),
            ],
            &[],
            &[],
        );
        let report = assess(&origin, &torrent);
        assert!(!report.findings.is_empty());
        assert_eq!(report.findings.len(), MAX_FINDINGS);
        assert!(report.findings.last().unwrap().contains("more warnings"));
        assert!(report.origin.contains("Local file"));
        assert!(report.files.len() <= MAX_LISTED_FILES);
        assert_eq!(report.headline, "Contains a program or script.");
    }

    #[test]
    fn flags_disk_images_legacy_documents_shortcuts_and_trailing_dots() {
        let origin = AddOrigin::LocalFile {
            path: std::path::PathBuf::from("Holiday.2024.torrent"),
        };
        let torrent = meta(
            "Holiday.2024",
            &[
                ("Holiday.2024.iso", 10),
                ("Letter.doc", 10),
                ("payload.exe.", 10),
                ("link.url", 10),
                ("console.msc", 10),
            ],
            &[],
            &[],
        );
        let report = assess(&origin, &torrent);
        assert!(!report.findings.is_empty());
        assert!(report.findings.iter().any(|f| f.contains("disk image") && f.contains("Holiday.2024.iso")));
        assert!(report.findings.iter().any(|f| f.contains("macro-capable document") && f.contains("Letter.doc")));
        assert!(report.findings.iter().any(|f| f.contains("program or script") && f.contains("payload.exe.")));
        assert!(report.findings.iter().any(|f| f.contains("link.url")));
        assert!(report.findings.iter().any(|f| f.contains("console.msc")));

        let inf_report = assess(
            &origin,
            &meta("Driver", &[("driver.inf", 10)], &[], &[]),
        );
        assert!(inf_report.findings.iter().any(|f| f.contains("driver.inf")));
    }

    #[test]
    fn flags_archive_disguised_as_a_video_file() {
        let origin = AddOrigin::Magnet(MagnetInfo {
            display_name: Some("Clip".to_string()),
            acceptable_sources: vec!["https://mirror.example/files/clip".to_string()],
            ..Default::default()
        });
        let report = assess(&origin, &meta("Clip", &[("Clip.mp4.zip", 10)], &[], &[]));
        assert!(!report.findings.is_empty());
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.contains("Archive disguised as another file")),
            "findings: {:?}",
            report.findings
        );
        assert!(report.origin.contains("acceptable source: mirror.example"));
        assert_eq!(report.source_host.as_deref(), Some("mirror.example"));
    }
}
