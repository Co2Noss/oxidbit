//! GitHub tracker-list management for OxidBit.
//!
//! `TrackerManager` fetches community tracker lists from GitHub (or any raw
//! HTTP(S) text URL), merges and de-duplicates them, and remembers per-source
//! results and errors. It is deliberately independent from the torrent engine:
//! callers pass in a ready `reqwest::Client` and use [`TrackerManager::trackers_for_add`]
//! when adding a torrent.

mod urls;

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::{StreamExt, stream};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

pub use urls::{normalize_github_url, normalize_tracker_url, parse_tracker_list, tracker_host};

use urls::{default_source_name, normalize_and_dedupe, truncate_chars};

/// Built-in tracker lists: `(id, display name, raw URL)`.
///
/// All seven URLs were checked and return HTTP 200. Enabled by default:
/// `ngosang-best`, `ngosang-all`, and `xiu2-best`. The other lists ship
/// disabled so users can add UDP-only, HTTP-only, or all-tracker variants
/// without editing code.
pub const DEFAULT_SOURCES: &[(&str, &str, &str)] = &[
    (
        "ngosang-best",
        "ngosang/trackerslist — best",
        "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt",
    ),
    (
        "ngosang-all",
        "ngosang/trackerslist — all",
        "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all.txt",
    ),
    (
        "ngosang-udp",
        "ngosang/trackerslist — UDP",
        "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_udp.txt",
    ),
    (
        "ngosang-http",
        "ngosang/trackerslist — HTTP",
        "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_http.txt",
    ),
    (
        "xiu2-best",
        "XIU2/TrackersListCollection — best",
        "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/best.txt",
    ),
    (
        "xiu2-all",
        "XIU2/TrackersListCollection — all",
        "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/all.txt",
    ),
    (
        "xiu2-http",
        "XIU2/TrackersListCollection — http",
        "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/http.txt",
    ),
];

/// Built-in sources enabled on a fresh install.
pub const DEFAULT_ENABLED_IDS: &[&str] = &["ngosang-best", "ngosang-all", "xiu2-best"];

/// Maximum number of configured sources (built-in and custom).
pub const MAX_SOURCES: usize = 20;
/// Maximum number of merged trackers kept in memory and sent to the engine.
pub const MAX_TRACKERS: usize = 5000;
/// Maximum response body accepted for one tracker list.
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;
/// Per-source network timeout, including body download.
pub const SOURCE_TIMEOUT_SECS: u64 = 15;
/// Maximum concurrent source downloads.
pub const MAX_CONCURRENT_FETCHES: usize = 4;

const STATE_VERSION: u32 = 1;
const USER_AGENT: &str = concat!(
    "OxidBit/",
    env!("CARGO_PKG_VERSION"),
    " (tracker-list-refresh)"
);

/// One configured tracker-list source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerSource {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub builtin: bool,
    #[serde(default)]
    pub tracker_count: usize,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_updated_unix: Option<u64>,
}

/// Summary of one refresh operation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerRefresh {
    /// Enabled sources fetched successfully.
    pub fetched_sources: usize,
    /// Enabled sources that failed (HTTP error, timeout, bad body, ...).
    pub failed_sources: usize,
    /// Size of the merged tracker cache after the refresh.
    pub total_trackers: usize,
    /// Trackers in the new merged cache that were not in the old one.
    pub new_trackers_added: usize,
    /// Human-readable errors, one per failed source.
    pub errors: Vec<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Error)]
pub enum TrackerError {
    #[error("invalid tracker source URL: {0}")]
    InvalidUrl(String),
    #[error("unsupported URL scheme: {0}")]
    UnsupportedScheme(String),
    #[error("GitHub URL must point to a file: {0}")]
    NotAFile(String),
    #[error("tracker source already exists: {0}")]
    DuplicateSource(String),
    #[error("tracker source limit reached ({0})")]
    TooManySources(usize),
}

#[derive(Serialize)]
struct PersistedStateRef<'a> {
    version: u32,
    sources: &'a [TrackerSource],
    per_source: &'a BTreeMap<String, Vec<String>>,
    merged: &'a [String],
    last_refresh_unix: Option<u64>,
}

#[derive(Deserialize)]
struct PersistedState {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    sources: Vec<TrackerSource>,
    #[serde(default)]
    per_source: BTreeMap<String, Vec<String>>,
    #[serde(default, rename = "merged")]
    _merged: Vec<String>,
    #[serde(default)]
    last_refresh_unix: Option<u64>,
}

/// Manages tracker-list sources and the merged tracker cache.
#[derive(Clone, Debug)]
pub struct TrackerManager {
    sources: Vec<TrackerSource>,
    /// Merged, normalized, deduplicated trackers from enabled sources.
    trackers: Vec<String>,
    /// Last successfully fetched tracker list per source id.
    per_source: BTreeMap<String, Vec<String>>,
    last_refresh_unix: Option<u64>,
}

impl Default for TrackerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TrackerManager {
    /// Create a manager with the built-in sources.
    pub fn new() -> Self {
        Self::with_sources(default_sources())
    }

    /// Create a manager with explicit sources and an empty cache.
    pub fn with_sources(mut sources: Vec<TrackerSource>) -> Self {
        sources.truncate(MAX_SOURCES);
        for source in &mut sources {
            source.tracker_count = 0;
            source.last_error = None;
            source.last_updated_unix = None;
        }
        Self {
            sources,
            trackers: Vec::new(),
            per_source: BTreeMap::new(),
            last_refresh_unix: None,
        }
    }

    pub fn sources(&self) -> &[TrackerSource] {
        &self.sources
    }

    pub fn trackers(&self) -> &[String] {
        &self.trackers
    }

    /// Trackers to merge into every new torrent.
    pub fn trackers_for_add(&self) -> Vec<String> {
        self.trackers.clone()
    }

    /// Tracker hosts ordered by number of trackers, descending then name.
    pub fn host_counts(&self, top: usize) -> Vec<(String, usize)> {
        if top == 0 {
            return Vec::new();
        }
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for tracker in &self.trackers {
            if let Some(host) = tracker_host(tracker) {
                *counts.entry(host).or_insert(0) += 1;
            }
        }
        let mut rows: Vec<(String, usize)> = counts.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rows.truncate(top);
        rows
    }

    pub fn last_refresh_unix(&self) -> Option<u64> {
        self.last_refresh_unix
    }

    /// Enable or disable a source and rebuild the merged cache from cached
    /// per-source results. Returns `true` when the source id exists.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        let Some(source) = self.sources.iter_mut().find(|source| source.id == id) else {
            return false;
        };
        source.enabled = enabled;
        self.rebuild_merged();
        true
    }

    /// Add a custom source. GitHub blob/gist URLs are converted to raw URLs.
    /// New sources are enabled and have no cached trackers until the next
    /// refresh.
    pub fn add_source(
        &mut self,
        name: Option<&str>,
        url: &str,
    ) -> Result<TrackerSource, TrackerError> {
        if self.sources.len() >= MAX_SOURCES {
            return Err(TrackerError::TooManySources(MAX_SOURCES));
        }
        let normalized = normalize_github_url(url)?;
        let parsed =
            Url::parse(&normalized).map_err(|err| TrackerError::InvalidUrl(err.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(TrackerError::InvalidUrl(
                "source must be an http(s) URL with a host".to_string(),
            ));
        }
        if normalized.len() > 2048 {
            return Err(TrackerError::InvalidUrl("URL is too long".to_string()));
        }
        if normalized.chars().any(char::is_whitespace) {
            return Err(TrackerError::InvalidUrl(
                "URL must not contain whitespace".to_string(),
            ));
        }
        if self
            .sources
            .iter()
            .any(|source| source.url.eq_ignore_ascii_case(&normalized))
        {
            return Err(TrackerError::DuplicateSource(normalized));
        }

        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| truncate_chars(name, 100))
            .unwrap_or_else(|| default_source_name(&normalized));

        let base_id = format!("custom-{:08x}", fnv1a(normalized.as_bytes()) as u32);
        let mut id = base_id.clone();
        let mut suffix = 2u32;
        while self.sources.iter().any(|source| source.id == id) {
            id = format!("{base_id}-{suffix}");
            suffix += 1;
        }

        let source = TrackerSource {
            id,
            name,
            url: normalized,
            enabled: true,
            builtin: false,
            tracker_count: 0,
            last_error: None,
            last_updated_unix: None,
        };
        self.sources.push(source.clone());
        Ok(source)
    }

    /// Remove a custom source and its cached trackers. Built-in sources cannot
    /// be removed; returns `true` only when a custom source was removed.
    pub fn remove_source(&mut self, id: &str) -> bool {
        let Some(index) = self
            .sources
            .iter()
            .position(|source| source.id == id && !source.builtin)
        else {
            return false;
        };
        self.sources.remove(index);
        self.per_source.remove(id);
        self.rebuild_merged();
        true
    }

    /// Replace the source configuration while keeping cached tracker lists for
    /// source ids that still exist.
    pub fn set_sources(&mut self, mut sources: Vec<TrackerSource>) {
        sources.truncate(MAX_SOURCES);
        let valid_ids: HashSet<String> = sources.iter().map(|source| source.id.clone()).collect();
        self.per_source.retain(|id, _| valid_ids.contains(id));
        self.sources = sources;
        self.rebuild_merged();
    }

    /// Fetch every enabled source concurrently (at most four at a time), merge
    /// and deduplicate the results.
    ///
    /// Failure behavior:
    /// - If at least one enabled source succeeds, the merged cache is rebuilt
    ///   from the successful sources; failed enabled sources lose their old
    ///   cached trackers and expose `last_error`.
    /// - If every enabled source fails, the previous merged cache and all
    ///   cached per-source results are kept so torrent adding is not broken by
    ///   a temporary network outage. Errors are still reported per source.
    pub async fn refresh(&mut self, client: &Client) -> TrackerRefresh {
        let started = Instant::now();
        let enabled: Vec<TrackerSource> = self
            .sources
            .iter()
            .filter(|source| source.enabled)
            .cloned()
            .collect();

        if enabled.is_empty() {
            return TrackerRefresh {
                fetched_sources: 0,
                failed_sources: 0,
                total_trackers: self.trackers.len(),
                new_trackers_added: 0,
                errors: Vec::new(),
                duration_ms: elapsed_ms(started),
            };
        }

        let old_trackers: HashSet<String> = self
            .trackers
            .iter()
            .map(|tracker| tracker.to_ascii_lowercase())
            .collect();

        let results: Vec<(String, Result<Vec<String>, String>)> = stream::iter(enabled.into_iter())
            .map(|source| {
                let client = client.clone();
                async move {
                    let outcome = tokio::time::timeout(
                        Duration::from_secs(SOURCE_TIMEOUT_SECS),
                        fetch_source(&client, &source.url),
                    )
                    .await;
                    let result = match outcome {
                        Ok(result) => result,
                        Err(_) => Err(format!("timed out after {SOURCE_TIMEOUT_SECS}s")),
                    };
                    (source.id, result)
                }
            })
            .buffer_unordered(MAX_CONCURRENT_FETCHES)
            .collect()
            .await;

        let fetched_sources = results.iter().filter(|(_, result)| result.is_ok()).count();
        let failed_sources = results.len() - fetched_sources;
        let mut errors = Vec::new();
        let now = now_unix();

        if fetched_sources > 0 {
            for (id, result) in &results {
                let Some(source) = self.sources.iter_mut().find(|source| &source.id == id) else {
                    continue;
                };
                match result {
                    Ok(trackers) => {
                        let cached = normalize_and_dedupe(trackers.iter().cloned());
                        source.tracker_count = cached.len();
                        source.last_error = None;
                        source.last_updated_unix = Some(now);
                        self.per_source.insert(id.clone(), cached);
                    }
                    Err(error) => {
                        errors.push(format!("{}: {error}", source.name));
                        source.tracker_count = 0;
                        source.last_error = Some(error.clone());
                        self.per_source.remove(id);
                    }
                }
            }
            self.last_refresh_unix = Some(now);
            self.rebuild_merged();
        } else {
            // Total failure: keep the previous merged cache and per-source
            // caches, but record the current errors.
            for (id, result) in &results {
                if let (Some(source), Err(error)) = (
                    self.sources.iter_mut().find(|source| &source.id == id),
                    result,
                ) {
                    errors.push(format!("{}: {error}", source.name));
                    source.last_error = Some(error.clone());
                }
            }
        }

        let new_trackers_added = self
            .trackers
            .iter()
            .filter(|tracker| !old_trackers.contains(&tracker.to_ascii_lowercase()))
            .count();

        TrackerRefresh {
            fetched_sources,
            failed_sources,
            total_trackers: self.trackers.len(),
            new_trackers_added,
            errors,
            duration_ms: elapsed_ms(started),
        }
    }

    /// Serialize sources, caches and metadata as JSON for app persistence.
    pub fn to_json(&self) -> String {
        let state = PersistedStateRef {
            version: STATE_VERSION,
            sources: &self.sources,
            per_source: &self.per_source,
            merged: &self.trackers,
            last_refresh_unix: self.last_refresh_unix,
        };
        serde_json::to_string(&state).unwrap_or_else(|_| "{}".to_string())
    }

    /// Restore a manager from [`TrackerManager::to_json`] output.
    ///
    /// Returns `None` for malformed JSON, an unknown schema version, or an
    /// empty source configuration. Invalid persisted sources are dropped and
    /// cached tracker lists are re-normalized and de-duplicated.
    pub fn from_json(json: &str) -> Option<Self> {
        let state: PersistedState = serde_json::from_str(json).ok()?;
        if state.version != STATE_VERSION {
            return None;
        }

        let mut sources: Vec<TrackerSource> = Vec::new();
        let mut per_source: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for mut source in state.sources {
            if sources.len() >= MAX_SOURCES {
                break;
            }
            let id = source.id.trim().to_string();
            if id.is_empty() || sources.iter().any(|existing| existing.id == id) {
                continue;
            }
            let Ok(normalized) = normalize_github_url(&source.url) else {
                continue;
            };
            let Ok(parsed) = Url::parse(&normalized) else {
                continue;
            };
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                continue;
            }
            source.id = id.clone();
            source.url = normalized;
            let cached = state
                .per_source
                .get(&id)
                .map(|list| normalize_and_dedupe(list.iter().cloned()))
                .unwrap_or_default();
            source.tracker_count = cached.len();
            sources.push(source);
            per_source.insert(id, cached);
        }

        if sources.is_empty() {
            return None;
        }

        let mut manager = Self {
            sources,
            trackers: Vec::new(),
            per_source,
            last_refresh_unix: state.last_refresh_unix,
        };
        manager.rebuild_merged();
        Some(manager)
    }

    /// Rebuild `trackers` from cached lists of enabled sources, in source
    /// order, and refresh per-source tracker counts.
    fn rebuild_merged(&mut self) {
        let mut merged = Vec::new();
        let mut seen = HashSet::new();
        for source in &mut self.sources {
            let cached_len = self.per_source.get(&source.id).map_or(0, Vec::len);
            source.tracker_count = cached_len;
            if !source.enabled {
                continue;
            }
            if merged.len() >= MAX_TRACKERS {
                continue;
            }
            if let Some(cached) = self.per_source.get(&source.id) {
                for tracker in cached {
                    let key = tracker.to_ascii_lowercase();
                    if seen.insert(key) {
                        merged.push(tracker.clone());
                        if merged.len() >= MAX_TRACKERS {
                            break;
                        }
                    }
                }
            }
        }
        self.trackers = merged;
    }
}

fn default_sources() -> Vec<TrackerSource> {
    DEFAULT_SOURCES
        .iter()
        .map(|(id, name, url)| TrackerSource {
            id: (*id).to_string(),
            name: (*name).to_string(),
            url: (*url).to_string(),
            enabled: DEFAULT_ENABLED_IDS.contains(id),
            builtin: true,
            tracker_count: 0,
            last_error: None,
            last_updated_unix: None,
        })
        .collect()
}

/// Fetch one source, enforcing the body size limit while streaming.
async fn fetch_source(client: &Client, url: &str) -> Result<Vec<String>, String> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(
            reqwest::header::ACCEPT,
            "text/plain, text/*;q=0.9, */*;q=0.5",
        )
        .send()
        .await
        .map_err(|err| truncate_chars(&format!("request failed: {err}"), 280))?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    if let Some(length) = response.content_length() {
        if length > MAX_SOURCE_BYTES as u64 {
            return Err(format!(
                "source is too large ({length} bytes; limit {MAX_SOURCE_BYTES})"
            ));
        }
    }

    let mut body: Vec<u8> = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| truncate_chars(&format!("read failed: {err}"), 280))?;
        if body.len().saturating_add(chunk.len()) > MAX_SOURCE_BYTES {
            return Err(format!(
                "source exceeds the {} MiB limit",
                MAX_SOURCE_BYTES / (1024 * 1024)
            ));
        }
        body.extend_from_slice(&chunk);
    }

    let text = String::from_utf8_lossy(&body);
    let trackers = parse_tracker_list(&text);
    if trackers.is_empty() {
        return Err("no valid trackers found in response".to_string());
    }
    Ok(trackers)
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct TestServer {
        addr: SocketAddr,
        fail_good: Arc<AtomicBool>,
        task: tokio::task::JoinHandle<()>,
    }

    impl TestServer {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let fail_good = Arc::new(AtomicBool::new(false));
            let fail_flag = fail_good.clone();
            let task = tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let fail_flag = fail_flag.clone();
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 8192];
                        let Ok(n) = stream.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        let request = String::from_utf8_lossy(&buf[..n]);
                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");

                        if path == "/huge.txt" {
                            // Claim a body over the limit; the client must reject
                            // it as soon as the headers arrive.
                            let response = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5000000\r\nConnection: close\r\n\r\nudp://huge.example:1337/announce\n";
                            let _ = stream.write_all(response.as_bytes()).await;
                            return;
                        }

                        let (status, reason, body): (&str, &str, String) = match path {
                            "/good.txt" if !fail_flag.load(Ordering::SeqCst) => (
                                "200",
                                "OK",
                                "udp://a.example:1337/announce\nudp://b.example:1337/announce\n"
                                    .to_string(),
                            ),
                            "/good.txt" => (
                                "503",
                                "Service Unavailable",
                                "temporarily down".to_string(),
                            ),
                            "/good2.txt" => (
                                "200",
                                "OK",
                                "udp://b.example:1337/announce\nudp://c.example:1337/announce?pass=abc=\n"
                                    .to_string(),
                            ),
                            "/empty.txt" => ("200", "OK", "# no trackers here\n".to_string()),
                            _ => ("404", "Not Found", "not found".to_string()),
                        };
                        let response = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes()).await;
                    });
                }
            });
            Self {
                addr,
                fail_good,
                task,
            }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{}", self.addr, path)
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    fn test_client() -> Client {
        Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
    }

    fn source_by_name<'a>(manager: &'a TrackerManager, name: &str) -> &'a TrackerSource {
        manager
            .sources()
            .iter()
            .find(|source| source.name == name)
            .unwrap()
    }

    #[test]
    fn default_sources_match_contract() {
        let manager = TrackerManager::new();
        let ids: Vec<&str> = manager
            .sources()
            .iter()
            .map(|source| source.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                "ngosang-best",
                "ngosang-all",
                "ngosang-udp",
                "ngosang-http",
                "xiu2-best",
                "xiu2-all",
                "xiu2-http",
            ]
        );
        let enabled: Vec<&str> = manager
            .sources()
            .iter()
            .filter(|source| source.enabled)
            .map(|source| source.id.as_str())
            .collect();
        assert_eq!(enabled, vec!["ngosang-best", "ngosang-all", "xiu2-best"]);
        assert!(manager.sources().iter().all(|source| source.builtin));
        assert!(
            manager
                .sources()
                .iter()
                .all(|source| { source.url.starts_with("https://raw.githubusercontent.com/") })
        );
        assert!(manager.trackers().is_empty());
        assert!(manager.trackers_for_add().is_empty());
        assert!(manager.host_counts(0).is_empty());
        assert!(manager.last_refresh_unix().is_none());
    }

    #[test]
    fn add_source_normalizes_and_validates() {
        let mut manager = TrackerManager::with_sources(Vec::new());
        let source = manager
            .add_source(
                None,
                "https://github.com/ngosang/trackerslist/blob/master/trackers_best.txt",
            )
            .unwrap();
        assert_eq!(
            source.url,
            "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt"
        );
        assert_eq!(source.name, "ngosang/trackerslist — trackers_best.txt");
        assert!(!source.builtin);
        assert!(source.enabled);
        assert!(source.id.starts_with("custom-"));

        // Duplicate normalized URL is rejected even when the input uses the
        // GitHub blob form.
        assert!(matches!(
            manager.add_source(
                Some("dupe"),
                "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt"
            ),
            Err(TrackerError::DuplicateSource(_))
        ));
        assert!(matches!(
            manager.add_source(None, "ftp://example.com/list.txt"),
            Err(TrackerError::UnsupportedScheme(_))
        ));
        assert!(matches!(
            manager.add_source(None, "https://github.com/owner/repo/tree/main/lists"),
            Err(TrackerError::NotAFile(_))
        ));
        assert!(matches!(
            manager.add_source(None, "not a url"),
            Err(TrackerError::InvalidUrl(_))
        ));

        let named = manager
            .add_source(Some("  My List  "), "https://example.com/list.txt")
            .unwrap();
        assert_eq!(named.name, "My List");
        assert_eq!(named.url, "https://example.com/list.txt");
        assert!(named.id.starts_with("custom-"));
        assert_ne!(named.id, source.id);
        assert!(manager.remove_source(&named.id));
        assert!(!manager.remove_source(&named.id));
        assert!(manager.remove_source(&source.id));
        assert!(manager.sources().is_empty());
    }

    #[test]
    fn add_source_enforces_limit_and_builtins_are_permanent() {
        let mut manager = TrackerManager::with_sources(Vec::new());
        for index in 0..MAX_SOURCES {
            manager
                .add_source(None, &format!("https://example.com/lists/{index}.txt"))
                .unwrap();
        }
        assert_eq!(manager.sources().len(), MAX_SOURCES);
        assert!(matches!(
            manager.add_source(None, "https://example.com/lists/one-more.txt"),
            Err(TrackerError::TooManySources(MAX_SOURCES))
        ));

        let mut defaults = TrackerManager::new();
        assert!(!defaults.remove_source("ngosang-best"));
        assert!(!defaults.remove_source("does-not-exist"));
        assert!(defaults.set_enabled("ngosang-best", false));
        assert!(defaults.set_enabled("ngosang-best", false));
        assert!(!defaults.sources()[0].enabled);
        assert!(!defaults.set_enabled("nope", true));
        assert!(defaults.set_enabled("ngosang-best", true));
        assert!(defaults.sources()[0].enabled);
    }

    #[test]
    fn merges_caches_in_source_order_and_recomputes_on_toggle() {
        let mut manager = TrackerManager::new();
        let a = "udp://a.example:1337/announce".to_string();
        let b = "https://b.example/announce".to_string();
        let c = "udp://c.example:1337/announce".to_string();
        manager
            .per_source
            .insert("ngosang-best".to_string(), vec![a.clone(), b.clone()]);
        manager.per_source.insert(
            "ngosang-all".to_string(),
            vec![b.clone(), c.clone(), b.to_ascii_uppercase()],
        );
        manager
            .per_source
            .insert("xiu2-best".to_string(), vec![c.clone()]);
        manager.last_refresh_unix = Some(123);
        manager.rebuild_merged();

        assert_eq!(manager.trackers(), &[a.clone(), b.clone(), c.clone()]);
        assert_eq!(
            manager.trackers_for_add(),
            vec![a.clone(), b.clone(), c.clone()]
        );
        assert_eq!(manager.last_refresh_unix(), Some(123));
        let best = manager
            .sources()
            .iter()
            .find(|source| source.id == "ngosang-best")
            .unwrap();
        assert_eq!(best.tracker_count, 2);
        assert_eq!(
            manager.host_counts(10),
            vec![
                ("a.example".to_string(), 1),
                ("b.example".to_string(), 1),
                ("c.example".to_string(), 1),
            ]
        );
        assert_eq!(
            manager.host_counts(2),
            vec![("a.example".to_string(), 1), ("b.example".to_string(), 1),]
        );

        assert!(manager.set_enabled("ngosang-best", false));
        assert_eq!(manager.trackers(), &[b.clone(), c.clone()]);
        // Disabled source keeps its cached list and count.
        let best = manager
            .sources()
            .iter()
            .find(|source| source.id == "ngosang-best")
            .unwrap();
        assert_eq!(best.tracker_count, 2);
        assert!(manager.set_enabled("ngosang-best", true));
        assert_eq!(manager.trackers(), &[a, b, c]);
    }

    #[test]
    fn host_counts_sort_by_count_then_host() {
        let mut manager = TrackerManager::with_sources(Vec::new());
        manager.per_source.insert(
            "s1".to_string(),
            vec![
                "udp://z.example:1337/announce".to_string(),
                "udp://a.example:1337/announce".to_string(),
                "udp://z.example:1337/announce2".to_string(),
            ],
        );
        let source = TrackerSource {
            id: "s1".to_string(),
            name: "S1".to_string(),
            url: "https://example.com/s1.txt".to_string(),
            enabled: true,
            builtin: false,
            tracker_count: 0,
            last_error: None,
            last_updated_unix: None,
        };
        manager.set_sources(vec![source]);
        manager.per_source.insert(
            "s1".to_string(),
            vec![
                "udp://z.example:1337/announce".to_string(),
                "udp://a.example:1337/announce".to_string(),
                "udp://z.example:1337/announce2".to_string(),
            ],
        );
        manager.rebuild_merged();
        assert_eq!(manager.host_counts(0), Vec::<(String, usize)>::new());
        assert_eq!(
            manager.host_counts(10),
            vec![("z.example".to_string(), 2), ("a.example".to_string(), 1),]
        );
    }

    #[test]
    fn set_sources_drops_removed_caches_and_keeps_remaining() {
        let mut manager = TrackerManager::new();
        manager.per_source.insert(
            "ngosang-best".to_string(),
            vec!["udp://a.example:1337/announce".to_string()],
        );
        manager.per_source.insert(
            "xiu2-best".to_string(),
            vec!["udp://b.example:1337/announce".to_string()],
        );
        manager.rebuild_merged();
        assert_eq!(manager.trackers().len(), 2);

        let mut sources = manager.sources().to_vec();
        sources.retain(|source| source.id != "ngosang-best");
        manager.set_sources(sources);
        assert!(!manager.per_source.contains_key("ngosang-best"));
        assert!(manager.per_source.contains_key("xiu2-best"));
        assert_eq!(
            manager.trackers(),
            &["udp://b.example:1337/announce".to_string()]
        );

        // Passing more than the maximum truncates.
        let many: Vec<TrackerSource> = (0..30)
            .map(|index| TrackerSource {
                id: format!("s{index}"),
                name: format!("S{index}"),
                url: format!("https://example.com/{index}.txt"),
                enabled: true,
                builtin: false,
                tracker_count: 0,
                last_error: None,
                last_updated_unix: None,
            })
            .collect();
        manager.set_sources(many);
        assert_eq!(manager.sources().len(), MAX_SOURCES);
        assert!(manager.trackers().is_empty());
    }

    #[test]
    fn persistence_roundtrip_preserves_state() {
        let mut manager = TrackerManager::new();
        manager.per_source.insert(
            "ngosang-best".to_string(),
            vec!["udp://a.example:1337/announce".to_string()],
        );
        manager.per_source.insert(
            "ngosang-all".to_string(),
            vec![
                "udp://a.example:1337/announce".to_string(),
                "https://b.example/announce".to_string(),
            ],
        );
        manager.last_refresh_unix = Some(1_700_000_000);
        manager.rebuild_merged();
        {
            let best = manager
                .sources
                .iter_mut()
                .find(|source| source.id == "ngosang-best")
                .unwrap();
            best.last_error = Some("old temporary error".to_string());
            best.last_updated_unix = Some(42);
        }

        let json = manager.to_json();
        let restored = TrackerManager::from_json(&json).unwrap();
        assert_eq!(restored.sources(), manager.sources());
        assert_eq!(restored.trackers(), manager.trackers());
        assert_eq!(restored.trackers_for_add(), manager.trackers_for_add());
        assert_eq!(restored.last_refresh_unix(), Some(1_700_000_000));
        assert_eq!(restored.host_counts(10), manager.host_counts(10));
        assert_eq!(
            TrackerManager::from_json(&restored.to_json())
                .unwrap()
                .sources(),
            manager.sources()
        );
    }

    #[test]
    fn from_json_rejects_bad_input_and_sanitizes() {
        assert!(TrackerManager::from_json("not json").is_none());
        assert!(TrackerManager::from_json("{}").is_none());
        assert!(TrackerManager::from_json("[]").is_none());
        assert!(TrackerManager::from_json(r#"{"version":99,"sources":[]}"#).is_none());
        assert!(TrackerManager::from_json(r#"{"version":1,"sources":[]}"#).is_none());

        let json = r#"{
            "version": 1,
            "sources": [
                {"id":"good","name":"Good","url":"https://github.com/owner/repo/blob/main/list.txt","enabled":true,"builtin":false},
                {"id":"bad-scheme","name":"Bad","url":"ftp://evil.example/list.txt","enabled":true,"builtin":false},
                {"id":"bad-tree","name":"Tree","url":"https://github.com/owner/repo/tree/main/lists","enabled":true,"builtin":false},
                {"id":"good","name":"Duplicate id","url":"https://example.com/other.txt","enabled":true,"builtin":false},
                {"id":"","name":"Empty id","url":"https://example.com/empty-id.txt","enabled":true,"builtin":false},
                {"id":"raw","name":"Raw","url":"https://raw.githubusercontent.com/owner/repo/main/raw.txt","enabled":true,"builtin":false}
            ],
            "per_source": {
                "good": ["udp://a.example:1337/announce", "UDP://A.EXAMPLE:1337/announce", "ws://bad.example/announce", "not a tracker"],
                "raw": ["https://b.example/announce"],
                "orphan": ["udp://orphan.example:1337/announce"]
            },
            "last_refresh_unix": 77
        }"#;
        let manager = TrackerManager::from_json(json).unwrap();
        let ids: Vec<&str> = manager.sources().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["good", "raw"]);
        assert_eq!(
            manager.sources()[0].url,
            "https://raw.githubusercontent.com/owner/repo/main/list.txt"
        );
        assert_eq!(manager.sources()[0].tracker_count, 1);
        assert_eq!(
            manager.trackers(),
            &[
                "udp://a.example:1337/announce".to_string(),
                "https://b.example/announce".to_string(),
            ]
        );
        assert_eq!(manager.last_refresh_unix(), Some(77));
    }

    #[tokio::test]
    async fn refresh_merges_dedupes_and_reports_failures() {
        let server = TestServer::start().await;
        let mut manager = TrackerManager::with_sources(Vec::new());
        let good = manager
            .add_source(Some("good"), &server.url("/good.txt"))
            .unwrap();
        let good2 = manager
            .add_source(Some("good2"), &server.url("/good2.txt"))
            .unwrap();
        manager
            .add_source(Some("empty"), &server.url("/empty.txt"))
            .unwrap();
        manager
            .add_source(Some("broken"), &server.url("/fail.txt"))
            .unwrap();

        let refresh = manager.refresh(&test_client()).await;
        assert_eq!(refresh.fetched_sources, 2);
        assert_eq!(refresh.failed_sources, 2);
        assert_eq!(refresh.total_trackers, 3);
        assert_eq!(refresh.new_trackers_added, 3);
        assert_eq!(refresh.errors.len(), 2);
        assert!(
            refresh
                .errors
                .iter()
                .any(|error| error.starts_with("empty:") && error.contains("no valid trackers"))
        );
        assert!(
            refresh
                .errors
                .iter()
                .any(|error| error.starts_with("broken:") && error.contains("404"))
        );

        assert_eq!(
            manager.trackers(),
            &[
                "udp://a.example:1337/announce".to_string(),
                "udp://b.example:1337/announce".to_string(),
                "udp://c.example:1337/announce?pass=abc=".to_string(),
            ]
        );
        assert_eq!(manager.trackers_for_add(), manager.trackers().to_vec());
        assert!(manager.last_refresh_unix().is_some());

        let good_source = source_by_name(&manager, "good");
        assert_eq!(good_source.tracker_count, 2);
        assert!(good_source.last_error.is_none());
        assert!(good_source.last_updated_unix.is_some());

        let empty_source = source_by_name(&manager, "empty");
        assert_eq!(empty_source.tracker_count, 0);
        assert!(
            empty_source
                .last_error
                .as_deref()
                .unwrap()
                .contains("no valid trackers")
        );
        assert!(empty_source.last_updated_unix.is_none());

        // Disabling a source removes its trackers from the merged list but keeps
        // its cached count; re-enabling restores them without a fetch.
        assert!(manager.set_enabled(&good2.id, false));
        assert_eq!(
            manager.trackers(),
            &[
                "udp://a.example:1337/announce".to_string(),
                "udp://b.example:1337/announce".to_string(),
            ]
        );
        let disabled = manager
            .sources()
            .iter()
            .find(|source| source.id == good2.id)
            .unwrap();
        assert_eq!(disabled.tracker_count, 2);
        assert!(manager.set_enabled(&good.id, false));
        // all enabled sources are now the two that failed; merged cache is
        // rebuilt from successful enabled sources only -> empty
        assert!(manager.trackers().is_empty());
        assert!(manager.set_enabled(&good.id, true));
        assert!(manager.set_enabled(&good2.id, true));
        assert_eq!(manager.trackers().len(), 3);
    }

    #[tokio::test]
    async fn all_failed_refresh_keeps_last_good_cache() {
        let server = TestServer::start().await;
        let mut manager = TrackerManager::with_sources(Vec::new());
        let good = manager
            .add_source(Some("good"), &server.url("/good.txt"))
            .unwrap();
        manager
            .add_source(Some("broken"), &server.url("/fail.txt"))
            .unwrap();
        let client = test_client();

        let first = manager.refresh(&client).await;
        assert_eq!(first.fetched_sources, 1);
        assert_eq!(first.failed_sources, 1);
        assert_eq!(first.total_trackers, 2);
        let last_good_time = manager.last_refresh_unix();
        assert!(last_good_time.is_some());
        let good_updated = source_by_name(&manager, "good").last_updated_unix;
        assert!(good_updated.is_some());

        server.fail_good.store(true, Ordering::SeqCst);
        let second = manager.refresh(&client).await;
        assert_eq!(second.fetched_sources, 0);
        assert_eq!(second.failed_sources, 2);
        assert_eq!(second.total_trackers, 2);
        assert_eq!(second.new_trackers_added, 0);
        assert_eq!(second.errors.len(), 2);
        assert!(
            second
                .errors
                .iter()
                .any(|error| error.starts_with("good:") && error.contains("503"))
        );
        assert_eq!(
            manager.trackers(),
            &[
                "udp://a.example:1337/announce".to_string(),
                "udp://b.example:1337/announce".to_string(),
            ]
        );
        assert_eq!(manager.last_refresh_unix(), last_good_time);
        let good_source = source_by_name(&manager, "good");
        assert_eq!(good_source.tracker_count, 2);
        assert_eq!(good_source.last_updated_unix, good_updated);
        assert!(good_source.last_error.is_some());

        // Recovering clears the error and picks up the same cache.
        server.fail_good.store(false, Ordering::SeqCst);
        let third = manager.refresh(&client).await;
        assert_eq!(third.fetched_sources, 1);
        assert_eq!(third.failed_sources, 1);
        assert_eq!(third.total_trackers, 2);
        assert_eq!(third.new_trackers_added, 0);
        let good_source = source_by_name(&manager, "good");
        assert!(good_source.last_error.is_none());
        assert!(manager.last_refresh_unix().unwrap() >= last_good_time.unwrap());
        assert!(manager.set_enabled(&good.id, true));
    }

    #[tokio::test]
    async fn oversized_source_is_rejected() {
        let server = TestServer::start().await;
        let mut manager = TrackerManager::with_sources(Vec::new());
        manager
            .add_source(Some("huge"), &server.url("/huge.txt"))
            .unwrap();

        let refresh = manager.refresh(&test_client()).await;
        assert_eq!(refresh.fetched_sources, 0);
        assert_eq!(refresh.failed_sources, 1);
        assert_eq!(refresh.total_trackers, 0);
        assert_eq!(refresh.new_trackers_added, 0);
        assert_eq!(refresh.errors.len(), 1);
        assert!(
            refresh.errors[0].contains("too large"),
            "unexpected error: {}",
            refresh.errors[0]
        );
        assert_eq!(manager.sources()[0].tracker_count, 0);
        assert!(manager.sources()[0].last_error.is_some());
        assert!(manager.last_refresh_unix().is_none());
        assert!(manager.trackers().is_empty());
    }

    #[tokio::test]
    async fn refresh_with_no_enabled_sources_is_noop() {
        let mut manager = TrackerManager::with_sources(Vec::new());
        let refresh = manager.refresh(&test_client()).await;
        assert_eq!(refresh.fetched_sources, 0);
        assert_eq!(refresh.failed_sources, 0);
        assert_eq!(refresh.total_trackers, 0);
        assert!(refresh.errors.is_empty());

        let mut defaults = TrackerManager::new();
        for source in defaults.sources().to_vec() {
            assert!(defaults.set_enabled(&source.id, false));
        }
        let refresh = defaults.refresh(&test_client()).await;
        assert_eq!(refresh.fetched_sources, 0);
        assert_eq!(refresh.failed_sources, 0);
        assert_eq!(refresh.total_trackers, 0);
        assert!(defaults.trackers().is_empty());
    }

    #[tokio::test]
    #[ignore = "requires internet access to GitHub raw content"]
    async fn refresh_default_sources_live() {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let mut manager = TrackerManager::new();
        let refresh = manager.refresh(&client).await;
        assert!(
            refresh.fetched_sources >= 3,
            "fetched={} errors={:?}",
            refresh.fetched_sources,
            refresh.errors
        );
        assert_eq!(refresh.failed_sources, 0, "errors={:?}", refresh.errors);
        assert!(
            refresh.total_trackers > 20,
            "total={}",
            refresh.total_trackers
        );
        assert!(manager.host_counts(5).len() == 5);
        assert!(manager.last_refresh_unix().is_some());

        // Exercise the persistence path with live data.
        let restored = TrackerManager::from_json(&manager.to_json()).unwrap();
        assert_eq!(restored.trackers(), manager.trackers());
        assert_eq!(restored.sources(), manager.sources());
    }
}
