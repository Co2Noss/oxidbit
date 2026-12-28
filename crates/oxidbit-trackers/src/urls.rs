//! URL and tracker-list parsing helpers.
//!
//! Everything here is pure and synchronous so it can be tested offline.

use std::collections::HashSet;

use url::Url;

use crate::{MAX_TRACKERS, TrackerError};

const SCAN_SCHEMES: [&str; 3] = ["udp://", "https://", "http://"];

/// Characters that end a tracker URL found inside mixed text or Markdown.
///
/// `)` is deliberately not a terminator because query strings may contain it;
/// a trailing `)` from a Markdown link is stripped by `trim_tracker_wrapping`.
fn is_scan_terminator(byte: u8) -> bool {
    byte < 0x20
        || byte == 0x7f
        || byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'<' | b'>' | b'"' | b'\'' | b'`' | b']' | b'}' | b',' | b'|'
        )
}

fn trim_tracker_wrapping(mut s: &str) -> &str {
    loop {
        let before = s;
        s = s.trim();
        s = s.trim_matches(|c: char| {
            matches!(
                c,
                '`' | '"' | '\'' | '<' | '>' | '[' | ']' | '(' | ')' | '{' | '}' | '*' | '|'
            )
        });
        s = s.trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'));
        if s == before {
            break;
        }
    }
    s
}

fn extract_tracker_candidates(line: &str) -> Vec<String> {
    let lower = line.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let mut matched = None;
        for scheme in SCAN_SCHEMES {
            if lower_bytes[i..].starts_with(scheme.as_bytes()) {
                matched = Some(scheme.len());
                break;
            }
        }
        let Some(scheme_len) = matched else {
            i += 1;
            continue;
        };

        // Do not match the suffix of a longer scheme or word such as
        // `xudp://` or `nothttp://`.
        let boundary_ok = if i == 0 {
            true
        } else {
            let prev = bytes[i - 1];
            !(prev.is_ascii_alphanumeric() || matches!(prev, b'+' | b'-' | b'.'))
        };
        if !boundary_ok {
            i += 1;
            continue;
        }

        let start = i;
        let mut end = i + scheme_len;
        while end < bytes.len() && !is_scan_terminator(bytes[end]) {
            end += 1;
        }
        out.push(line[start..end].to_string());
        i = if end > i { end } else { i + 1 };
    }

    out
}

/// Normalize one tracker URL.
///
/// Accepts `udp://` (with an explicit port), `http://` and `https://`. Wrappers
/// from Markdown/HTML lists and trailing sentence punctuation are removed.
/// Scheme and host are lowercased, fragments and default ports are stripped, and
/// an empty path becomes `/`.
pub fn normalize_tracker_url(raw: &str) -> Option<String> {
    let s = trim_tracker_wrapping(raw);
    if s.is_empty() || s.chars().any(char::is_whitespace) || s.chars().any(char::is_control) {
        return None;
    }

    let lower = s.to_ascii_lowercase();
    let scheme = if lower.starts_with("udp://") {
        "udp"
    } else if lower.starts_with("https://") {
        "https"
    } else if lower.starts_with("http://") {
        "http"
    } else {
        return None;
    };

    let mut url = Url::parse(s).ok()?;
    if url.scheme() != scheme {
        return None;
    }
    // `url` lowercases hosts for special schemes (http/https) but not for
    // non-special schemes such as udp, so lowercase explicitly.
    let host = url.host_str()?.to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    if url.host_str() != Some(host.as_str()) && url.set_host(Some(&host)).is_err() {
        return None;
    }
    if scheme == "udp" && url.port().filter(|port| *port != 0).is_none() {
        return None;
    }

    url.set_fragment(None);
    if url.path().is_empty() {
        url.set_path("/");
    }
    Some(url.to_string())
}

/// Normalize many raw tracker strings, preserving order and dropping duplicates
/// (case-insensitively on the normalized URL) and invalid entries.
pub(crate) fn normalize_and_dedupe<I>(raws: I) -> Vec<String>
where
    I: IntoIterator<Item = String>,
{
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in raws {
        let Some(normalized) = normalize_tracker_url(&raw) else {
            continue;
        };
        let key = normalized.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(normalized);
            if out.len() >= MAX_TRACKERS {
                break;
            }
        }
    }
    out
}

/// Parse a tracker list from plain text or Markdown.
///
/// Handles one tracker per line, Markdown bullets, links, backticks, bold text,
/// HTML anchors, tables and comma/space separated trackers. Lines that start
/// with `#`, `;`, `//`, `<!--` or `/*` are comments and are skipped. Only
/// `udp://`, `http://` and `https://` entries are returned.
pub fn parse_tracker_list(text: &str) -> Vec<String> {
    let mut raws = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#')
            || line.starts_with(';')
            || line.starts_with("//")
            || line.starts_with("<!--")
            || line.starts_with("/*")
        {
            continue;
        }
        raws.extend(extract_tracker_candidates(line));
    }
    normalize_and_dedupe(raws)
}

/// Return the lowercased host of a tracker URL.
pub fn tracker_host(url: &str) -> Option<String> {
    let parsed = Url::parse(url.trim()).ok()?;
    parsed
        .host_str()
        .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
}

/// Convert a GitHub page URL into the raw text URL that should be fetched.
///
/// Conversions:
/// - `github.com/{owner}/{repo}/blob/{ref}/{path}` -> `raw.githubusercontent.com/{owner}/{repo}/{ref}/{path}`
/// - `github.com/{owner}/{repo}/raw/{ref}/{path}` -> the same raw form
/// - `raw.githubusercontent.com/...` -> `https://raw.githubusercontent.com/...`
/// - `gist.github.com/{user}/{id}[/raw[/{file}]]` -> `gist.githubusercontent.com/{user}/{id}/raw[/{file}]`
/// - `gist.githubusercontent.com/...` -> kept (upgraded to HTTPS)
///
/// Query strings and fragments are removed for GitHub hosts. Other HTTP(S)
/// URLs are returned unchanged except that fragments are removed so callers can
/// use the result directly with an HTTP client.
pub fn normalize_github_url(url: &str) -> Result<String, TrackerError> {
    let trimmed = url
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '<' | '>'));
    if trimmed.is_empty() {
        return Err(TrackerError::InvalidUrl("empty URL".to_string()));
    }

    let parsed = Url::parse(trimmed).map_err(|err| TrackerError::InvalidUrl(err.to_string()))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(TrackerError::UnsupportedScheme(scheme.to_string()));
    }
    let host_raw = parsed
        .host_str()
        .ok_or_else(|| TrackerError::InvalidUrl("URL has no host".to_string()))?;
    let host_lower = host_raw.trim_end_matches('.').to_ascii_lowercase();
    let host = host_lower.strip_prefix("www.").unwrap_or(&host_lower);

    let segments: Vec<String> = parsed
        .path_segments()
        .map(|parts| {
            parts
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let not_a_file = || TrackerError::NotAFile(trimmed.to_string());

    match host {
        "github.com" => {
            // owner / repo / (blob|raw) / ref / path...
            if segments.len() < 5 {
                return Err(not_a_file());
            }
            let marker = segments[2].to_ascii_lowercase();
            if marker != "blob" && marker != "raw" {
                return Err(not_a_file());
            }
            let owner = &segments[0];
            let repo = &segments[1];

            // Support explicit refs: /blob/refs/heads/<branch>/<path>.
            let (reference, rest_start) = if segments[3].eq_ignore_ascii_case("refs")
                && segments.len() >= 7
                && matches!(segments[4].to_ascii_lowercase().as_str(), "heads" | "tags")
            {
                (segments[5].clone(), 6usize)
            } else {
                (segments[3].clone(), 4usize)
            };
            if rest_start >= segments.len() {
                return Err(not_a_file());
            }
            let rest = segments[rest_start..].join("/");
            Ok(format!(
                "https://raw.githubusercontent.com/{owner}/{repo}/{reference}/{rest}"
            ))
        }
        "raw.githubusercontent.com" => {
            if segments.len() < 4 {
                return Err(not_a_file());
            }
            Ok(format!(
                "https://raw.githubusercontent.com/{}",
                segments.join("/")
            ))
        }
        "gist.github.com" => {
            if segments.is_empty() {
                return Err(not_a_file());
            }
            // Anonymous-style form: gist.github.com/<id>/raw[/<file>].
            if segments.len() >= 2 && segments[1].eq_ignore_ascii_case("raw") {
                let id = &segments[0];
                let rest = &segments[2..];
                let mut out = format!("https://gist.githubusercontent.com/{id}/raw");
                if !rest.is_empty() {
                    out.push('/');
                    out.push_str(&rest.join("/"));
                }
                return Ok(out);
            }
            if segments.len() == 1 {
                return Ok(format!(
                    "https://gist.githubusercontent.com/{}/raw",
                    segments[0]
                ));
            }
            let user = &segments[0];
            let id = &segments[1];
            let rest_start = if segments.len() > 2 && segments[2].eq_ignore_ascii_case("raw") {
                3usize
            } else {
                2usize
            };
            let mut out = format!("https://gist.githubusercontent.com/{user}/{id}/raw");
            if rest_start < segments.len() {
                out.push('/');
                out.push_str(&segments[rest_start..].join("/"));
            }
            Ok(out)
        }
        "gist.githubusercontent.com" => {
            if segments.len() < 2 {
                return Err(not_a_file());
            }
            Ok(format!(
                "https://gist.githubusercontent.com/{}",
                segments.join("/")
            ))
        }
        _ => {
            let mut generic = parsed;
            generic.set_fragment(None);
            Ok(generic.to_string())
        }
    }
}

/// Truncate a string to at most `max_chars` Unicode scalar values.
pub(crate) fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Build a readable default name for a custom tracker source.
pub(crate) fn default_source_name(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return truncate_chars(url, 90);
    };
    let host = parsed
        .host_str()
        .unwrap_or("trackers")
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|parts| parts.filter(|part| !part.is_empty()).collect())
        .unwrap_or_default();

    let name = match host.as_str() {
        "raw.githubusercontent.com" if segments.len() >= 4 => {
            format!(
                "{}/{} — {}",
                segments[0],
                segments[1],
                segments[segments.len() - 1]
            )
        }
        "gist.githubusercontent.com" if segments.len() >= 2 => {
            format!("gist — {}", segments[segments.len() - 1])
        }
        _ => {
            let path = parsed.path().trim_end_matches('/');
            if path.is_empty() {
                host
            } else {
                format!("{host}{path}")
            }
        }
    };
    truncate_chars(&name, 90)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_basic_tracker_urls() {
        assert_eq!(
            normalize_tracker_url("  udp://tracker.example.com:1337/announce  "),
            Some("udp://tracker.example.com:1337/announce".to_string())
        );
        assert_eq!(
            normalize_tracker_url("UDP://Tracker.Example.COM:1337/announce#frag"),
            Some("udp://tracker.example.com:1337/announce".to_string())
        );
        assert_eq!(
            normalize_tracker_url("https://tracker.example.com:443/announce#x"),
            Some("https://tracker.example.com/announce".to_string())
        );
        assert_eq!(
            normalize_tracker_url("http://tracker.example.com:80/announce"),
            Some("http://tracker.example.com/announce".to_string())
        );
        assert_eq!(
            normalize_tracker_url("udp://tracker.example.com:1337"),
            Some("udp://tracker.example.com:1337/".to_string())
        );
        assert_eq!(
            normalize_tracker_url("https://tracker.example.com/announce?pass=abc="),
            Some("https://tracker.example.com/announce?pass=abc=".to_string())
        );
    }

    #[test]
    fn strips_markdown_and_sentence_wrappers() {
        assert_eq!(
            normalize_tracker_url("(udp://tracker.example.com:1337/announce),"),
            Some("udp://tracker.example.com:1337/announce".to_string())
        );
        assert_eq!(
            normalize_tracker_url("**https://tracker.example.com/announce?pass=abc=**"),
            Some("https://tracker.example.com/announce?pass=abc=".to_string())
        );
        assert_eq!(
            normalize_tracker_url("<http://tracker.example.com:8080/announce>."),
            Some("http://tracker.example.com:8080/announce".to_string())
        );
        assert_eq!(
            normalize_tracker_url("`udp://tracker.example.com:1337/announce`"),
            Some("udp://tracker.example.com:1337/announce".to_string())
        );
    }

    #[test]
    fn rejects_bad_tracker_urls() {
        assert_eq!(normalize_tracker_url(""), None);
        assert_eq!(normalize_tracker_url("not a url"), None);
        assert_eq!(
            normalize_tracker_url("ftp://tracker.example.com/announce"),
            None
        );
        assert_eq!(
            normalize_tracker_url("ws://tracker.example.com/announce"),
            None
        );
        assert_eq!(
            normalize_tracker_url("wss://tracker.example.com/announce"),
            None
        );
        assert_eq!(normalize_tracker_url("http://"), None);
        assert_eq!(
            normalize_tracker_url("udp://tracker.example.com/announce"),
            None
        );
        assert_eq!(
            normalize_tracker_url("udp://tracker.example.com:1337/announce extra"),
            None
        );
        assert_eq!(
            normalize_tracker_url("xudp://tracker.example.com:1337/announce"),
            None
        );
    }

    #[test]
    fn parses_plain_and_markdown_lists() {
        let text = r#"
# heading should be ignored
udp://tracker.one:1337/announce

http://tracker.two:80/announce
- https://tracker.three/announce
* `udp://tracker.four:6969/announce`
[best](udp://tracker.five:80/announce)
<a href="https://tracker.six/announce">six</a>
**udp://tracker.seven:1337/announce**
| udp://tracker.eight:1337/announce | mirror |
// udp://commented-out.example:1337/announce
; udp://commented-out2.example:1337/announce
<!-- udp://commented-out3.example:1337/announce -->
ws://socket.example/announce wss://socket2.example/announce
udp://tracker.one:1337/announce
UDP://TRACKER.ONE:1337/announce
udp://tracker.nine:1337/announce,udp://tracker.ten:1337/announce
"#;
        let got = parse_tracker_list(text);
        let expected = vec![
            "udp://tracker.one:1337/announce",
            "http://tracker.two/announce",
            "https://tracker.three/announce",
            "udp://tracker.four:6969/announce",
            "udp://tracker.five:80/announce",
            "https://tracker.six/announce",
            "udp://tracker.seven:1337/announce",
            "udp://tracker.eight:1337/announce",
            "udp://tracker.nine:1337/announce",
            "udp://tracker.ten:1337/announce",
        ];
        assert_eq!(got, expected);
    }

    #[test]
    fn parses_plain_text_and_ignores_prose_url_words() {
        let text = "trackers: udp://a.example:1337/announce and https://b.example/announce.\nnothttp://c.example/announce\n";
        assert_eq!(
            parse_tracker_list(text),
            vec![
                "udp://a.example:1337/announce".to_string(),
                "https://b.example/announce".to_string(),
            ]
        );
        assert!(parse_tracker_list("").is_empty());
        assert!(parse_tracker_list("# only comments\n// nothing\n").is_empty());
    }

    #[test]
    fn tracker_host_is_lowercase_host_only() {
        assert_eq!(
            tracker_host("udp://Tracker.Example.COM:1337/announce"),
            Some("tracker.example.com".to_string())
        );
        assert_eq!(tracker_host("not a url"), None);
    }

    #[test]
    fn converts_github_blob_and_raw_urls() {
        assert_eq!(
            normalize_github_url(
                "https://github.com/ngosang/trackerslist/blob/master/trackers_best.txt"
            )
            .unwrap(),
            "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt"
        );
        assert_eq!(
            normalize_github_url(
                "https://www.github.com/owner/repo/raw/main/dir/list.txt?raw=1#frag"
            )
            .unwrap(),
            "https://raw.githubusercontent.com/owner/repo/main/dir/list.txt"
        );
        assert_eq!(
            normalize_github_url(
                "https://github.com/owner/repo/blob/refs/heads/main/lists/best.txt"
            )
            .unwrap(),
            "https://raw.githubusercontent.com/owner/repo/main/lists/best.txt"
        );
        assert_eq!(
            normalize_github_url(
                "https://raw.githubusercontent.com/owner/repo/main/list.txt?x=1#frag"
            )
            .unwrap(),
            "https://raw.githubusercontent.com/owner/repo/main/list.txt"
        );
        assert_eq!(
            normalize_github_url("http://raw.githubusercontent.com/owner/repo/main/list.txt")
                .unwrap(),
            "https://raw.githubusercontent.com/owner/repo/main/list.txt"
        );
        assert!(matches!(
            normalize_github_url("https://raw.githubusercontent.com/owner/repo/main"),
            Err(TrackerError::NotAFile(_))
        ));
    }

    #[test]
    fn converts_gist_urls() {
        assert_eq!(
            normalize_github_url(
                "https://gist.github.com/octocat/aa5a315d61ae9438b18d/raw/1c5f2b/tr.txt"
            )
            .unwrap(),
            "https://gist.githubusercontent.com/octocat/aa5a315d61ae9438b18d/raw/1c5f2b/tr.txt"
        );
        assert_eq!(
            normalize_github_url("https://gist.github.com/octocat/aa5a315d61ae9438b18d").unwrap(),
            "https://gist.githubusercontent.com/octocat/aa5a315d61ae9438b18d/raw"
        );
        assert_eq!(
            normalize_github_url("https://gist.github.com/octocat/aa5a315d61ae9438b18d/raw")
                .unwrap(),
            "https://gist.githubusercontent.com/octocat/aa5a315d61ae9438b18d/raw"
        );
        assert_eq!(
            normalize_github_url("https://gist.github.com/aa5a315d61ae9438b18d/raw/tr.txt")
                .unwrap(),
            "https://gist.githubusercontent.com/aa5a315d61ae9438b18d/raw/tr.txt"
        );
        assert_eq!(
            normalize_github_url("https://gist.github.com/aa5a315d61ae9438b18d").unwrap(),
            "https://gist.githubusercontent.com/aa5a315d61ae9438b18d/raw"
        );
        assert_eq!(
            normalize_github_url(
                "https://gist.githubusercontent.com/user/id/raw/file.txt?x=1#frag"
            )
            .unwrap(),
            "https://gist.githubusercontent.com/user/id/raw/file.txt"
        );
    }

    #[test]
    fn rejects_non_file_github_and_bad_urls() {
        assert!(matches!(
            normalize_github_url("https://github.com/owner/repo/tree/main/lists"),
            Err(TrackerError::NotAFile(_))
        ));
        assert!(matches!(
            normalize_github_url("https://github.com/owner/repo/blob/main"),
            Err(TrackerError::NotAFile(_))
        ));
        assert!(matches!(
            normalize_github_url("https://github.com/owner/repo"),
            Err(TrackerError::NotAFile(_))
        ));
        assert!(matches!(
            normalize_github_url("ftp://example.com/list.txt"),
            Err(TrackerError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            normalize_github_url("javascript:alert(1)"),
            Err(TrackerError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            normalize_github_url("not a url"),
            Err(TrackerError::InvalidUrl(_))
        ));
        assert!(matches!(
            normalize_github_url("   "),
            Err(TrackerError::InvalidUrl(_))
        ));
    }

    #[test]
    fn keeps_non_github_http_urls_with_query() {
        assert_eq!(
            normalize_github_url("https://example.com/list.txt?token=abc#frag").unwrap(),
            "https://example.com/list.txt?token=abc"
        );
        assert_eq!(
            normalize_github_url("http://example.com:8080/path/list.txt").unwrap(),
            "http://example.com:8080/path/list.txt"
        );
    }

    #[test]
    fn default_names_are_readable() {
        assert_eq!(
            default_source_name(
                "https://raw.githubusercontent.com/owner/repo/main/trackers_best.txt"
            ),
            "owner/repo — trackers_best.txt"
        );
        assert_eq!(
            default_source_name("https://example.com/lists/best.txt"),
            "example.com/lists/best.txt"
        );
        assert_eq!(default_source_name("https://example.com/"), "example.com");
    }
}
