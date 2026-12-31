//! Automation helpers for watch folders, RSS feeds, schedules, queue limits,
//! seed limits and completion events.
//!
//! The module is intentionally independent of the engine: the backend polls it
//! with the current torrent snapshot and applies the returned actions.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use oxidbit_gui::{TorrentStateUi, TorrentUi};

use crate::settings::PersistedSettings;

/// Automation settings derived from the persisted app settings.
#[derive(Clone, Debug, Default)]
pub struct AutomationConfig {
    pub watch_folder_enabled: bool,
    pub watch_folder: PathBuf,
    pub rss_feeds: Vec<String>,
    pub rss_filter: String,
    pub max_active_downloads: u32,
    pub max_active_seeds: u32,
    pub seed_ratio_limit: f64,
    pub seed_time_limit_minutes: u32,
    pub schedule_enabled: bool,
    pub schedule_start_hour: u8,
    pub schedule_stop_hour: u8,
}

impl AutomationConfig {
    pub fn from_settings(settings: &PersistedSettings) -> Self {
        Self {
            watch_folder_enabled: settings.watch_folder_enabled,
            watch_folder: settings.watch_folder.clone(),
            rss_feeds: settings.rss_feeds.clone(),
            rss_filter: settings.rss_filter.clone(),
            max_active_downloads: settings.max_active_downloads,
            max_active_seeds: settings.max_active_seeds,
            seed_ratio_limit: settings.seed_ratio_limit,
            seed_time_limit_minutes: settings.seed_time_limit_minutes,
            schedule_enabled: settings.schedule_enabled,
            schedule_start_hour: settings.schedule_start_hour,
            schedule_stop_hour: settings.schedule_stop_hour,
        }
    }

    /// True when downloads are allowed at `hour` (0..23 UTC).
    ///
    /// A disabled schedule allows all hours. When the start and stop hours are
    /// equal, the schedule is active all day. Windows that wrap past midnight
    /// (`start > stop`) are supported.
    pub fn schedule_allows(&self, hour: u8) -> bool {
        if !self.schedule_enabled {
            return true;
        }
        let start = self.schedule_start_hour.min(23);
        let stop = self.schedule_stop_hour.min(23);
        if start == stop {
            return true;
        }
        let hour = hour % 24;
        if start < stop {
            hour >= start && hour < stop
        } else {
            hour >= start || hour < stop
        }
    }
}

/// Pause/resume actions returned by [`AutomationState::enforce`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueActions {
    pub pause: Vec<usize>,
    pub resume: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PauseReason {
    Schedule,
    DownloadQueue,
    SeedQueue,
}

pub struct AutomationState {
    seen_watch: HashSet<PathBuf>,
    seen_rss: HashSet<String>,
    seeding_since: HashMap<usize, Instant>,
    limit_done: HashSet<usize>,
    paused_by: HashMap<usize, PauseReason>,
    paused_was_seeding: HashMap<usize, bool>,
}

impl Default for AutomationState {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationState {
    pub fn new() -> Self {
        Self {
            seen_watch: HashSet::new(),
            seen_rss: HashSet::new(),
            seeding_since: HashMap::new(),
            limit_done: HashSet::new(),
            paused_by: HashMap::new(),
            paused_was_seeding: HashMap::new(),
        }
    }

    /// Scan the watch folder for new `.torrent` files.
    ///
    /// Returns up to 20 paths in sorted filename order. Files already seen are
    /// skipped forever. Missing or unreadable folders are ignored.
    pub fn scan_watch_folder(&mut self, cfg: &AutomationConfig) -> Vec<String> {
        if !cfg.watch_folder_enabled || cfg.watch_folder.as_os_str().is_empty() {
            return Vec::new();
        }
        let read_dir = match std::fs::read_dir(&cfg.watch_folder) {
            Ok(read_dir) => read_dir,
            Err(_) => return Vec::new(),
        };
        let mut files: Vec<PathBuf> = Vec::new();
        for entry in read_dir.flatten() {
            let path = entry.path();
            let is_torrent = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"));
            if !is_torrent {
                continue;
            }
            let is_file = entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false);
            if is_file {
                files.push(path);
            }
        }
        files.sort_by(|a, b| {
            let a_name = a
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let b_name = b
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            a_name.cmp(&b_name).then_with(|| a.cmp(b))
        });
        let mut new_files = Vec::new();
        for path in files {
            if self.seen_watch.contains(&path) {
                continue;
            }
            self.seen_watch.insert(path.clone());
            new_files.push(path.to_string_lossy().into_owned());
            if new_files.len() >= 20 {
                break;
            }
        }
        new_files
    }

    /// Poll all configured RSS/Atom feeds and return new torrent links.
    ///
    /// Network failures are ignored. Returned links are already filtered and
    /// deduplicated. At most 20 new links are returned per call; remaining
    /// links stay unseen for the next poll.
    pub async fn poll_rss(&mut self, cfg: &AutomationConfig) -> Vec<String> {
        if cfg.rss_feeds.is_empty() {
            return Vec::new();
        }
        let bodies = fetch_rss(&cfg.rss_feeds).await;
        self.process_rss_bodies(cfg, &bodies)
    }

    /// Parse fetched RSS/Atom bodies, apply the keyword filter and return new
    /// links. The seen set changes only after fetching has finished, so a
    /// cancelled or failed fetch never drops links.
    pub fn process_rss_bodies(
        &mut self,
        cfg: &AutomationConfig,
        bodies: &[String],
    ) -> Vec<String> {
        if cfg.rss_feeds.is_empty() {
            return Vec::new();
        }
        if self.seen_rss.len() > 5000 {
            self.seen_rss.clear();
        }
        let tokens: Vec<String> = cfg
            .rss_filter
            .split_whitespace()
            .map(|token| token.to_ascii_lowercase())
            .collect();
        let mut found: Vec<String> = Vec::new();
        'bodies: for body in bodies {
            let lower = body.to_ascii_lowercase();
            let blocks = if lower.contains("<item") {
                extract_blocks(body, &lower, "<item", "</item>")
            } else {
                extract_blocks(body, &lower, "<entry", "</entry>")
            };
            for block in blocks {
                let block_lower = block.to_ascii_lowercase();
                let title = extract_element_text(block, &block_lower, "title")
                    .map(|text| {
                        let plain = text.replace("<![CDATA[", "").replace("]]>", "");
                        decode_xml(&strip_tags(&plain))
                    })
                    .unwrap_or_default();
                let mut candidates = Vec::new();
                collect_magnet_links(block, &mut candidates);
                collect_tag_attr_values(block, &block_lower, "<enclosure", "url", &mut candidates);
                collect_link_tags(block, &block_lower, &mut candidates);
                for raw in candidates {
                    let Some(link) = normalize_candidate(&raw) else {
                        continue;
                    };
                    if self.seen_rss.contains(&link) {
                        continue;
                    }
                    if !tokens.is_empty() {
                        let haystack = format!("{} {}", title, link).to_ascii_lowercase();
                        if !tokens.iter().any(|token| haystack.contains(token)) {
                            continue;
                        }
                    }
                    self.seen_rss.insert(link.clone());
                    found.push(link);
                    if found.len() >= 20 {
                        break 'bodies;
                    }
                }
            }
        }
        found
    }

    /// Compute pause/resume actions for the schedule, queue limits and seed
    /// limits.
    pub fn enforce(
        &mut self,
        cfg: &AutomationConfig,
        torrents: &[TorrentUi],
        hour: u8,
    ) -> QueueActions {
        let present: HashSet<usize> = torrents.iter().map(|t| t.id).collect();
        let by_id: HashMap<usize, &TorrentUi> = torrents.iter().map(|t| (t.id, t)).collect();

        // Drop tracking state for torrents that no longer exist.
        self.seeding_since.retain(|id, _| present.contains(id));
        self.limit_done.retain(|id| present.contains(id));
        self.paused_by.retain(|id, _| present.contains(id));
        self.paused_was_seeding.retain(|id, _| present.contains(id));
        if cfg.seed_ratio_limit <= 0.0 && cfg.seed_time_limit_minutes == 0 {
            self.limit_done.clear();
        }
        // A paused finished torrent is reported as `Completed` by the engine
        // layer, so both states mean "stopped by us" for bookkeeping.
        self.paused_by.retain(|id, _| {
            by_id.get(id).is_some_and(|t| {
                matches!(t.state, TorrentStateUi::Paused | TorrentStateUi::Completed)
            })
        });
        self.paused_was_seeding
            .retain(|id, _| self.paused_by.contains_key(id));

        // Track when each torrent started seeding.
        for torrent in torrents {
            if torrent.state == TorrentStateUi::Seeding {
                self.seeding_since
                    .entry(torrent.id)
                    .or_insert_with(Instant::now);
            }
        }

        let schedule_blocked = cfg.schedule_enabled && !cfg.schedule_allows(hour);
        if schedule_blocked {
            let mut pause = BTreeSet::new();
            for torrent in torrents {
                if !is_active_running(torrent.state) {
                    continue;
                }
                pause.insert(torrent.id);
                self.paused_by.insert(torrent.id, PauseReason::Schedule);
                self.paused_was_seeding
                    .insert(torrent.id, torrent.state == TorrentStateUi::Seeding);
            }
            return QueueActions {
                pause: pause.into_iter().collect(),
                resume: Vec::new(),
            };
        }

        let mut pause = BTreeSet::new();
        let mut resume = BTreeSet::new();

        // Seed ratio/time limits: pause once per torrent. A later manual
        // resume is respected and does not trigger another automatic pause.
        let mut limit_hit = Vec::new();
        for torrent in torrents {
            if torrent.state != TorrentStateUi::Seeding || self.limit_done.contains(&torrent.id) {
                continue;
            }
            let ratio_hit = cfg.seed_ratio_limit > 0.0
                && torrent.ratio.is_finite()
                && torrent.ratio >= cfg.seed_ratio_limit;
            let time_hit = cfg.seed_time_limit_minutes > 0
                && self.seeding_since.get(&torrent.id).is_some_and(|started| {
                    started.elapsed()
                        >= Duration::from_secs(u64::from(cfg.seed_time_limit_minutes) * 60)
                });
            if ratio_hit || time_hit {
                limit_hit.push(torrent.id);
            }
        }
        for id in limit_hit {
            self.limit_done.insert(id);
            self.paused_by.remove(&id);
            self.paused_was_seeding.remove(&id);
            pause.insert(id);
        }

        let max_downloads = cfg.max_active_downloads as usize;
        let max_seeds = cfg.max_active_seeds as usize;

        let mut active_downloads: Vec<usize> = torrents
            .iter()
            .filter(|t| is_active_download(t.state) && !pause.contains(&t.id))
            .map(|t| t.id)
            .collect();
        let mut active_seeds: Vec<usize> = torrents
            .iter()
            .filter(|t| t.state == TorrentStateUi::Seeding && !pause.contains(&t.id))
            .map(|t| t.id)
            .collect();

        // Pause active downloads over the limit. Keep the first entries in
        // the engine/UI order and pause later ones.
        if max_downloads > 0 && active_downloads.len() > max_downloads {
            for id in active_downloads.split_off(max_downloads) {
                pause.insert(id);
                self.paused_by.insert(id, PauseReason::DownloadQueue);
                self.paused_was_seeding.insert(id, false);
            }
        }
        if max_seeds > 0 && active_seeds.len() > max_seeds {
            for id in active_seeds.split_off(max_seeds) {
                pause.insert(id);
                self.paused_by.insert(id, PauseReason::SeedQueue);
                self.paused_was_seeding.insert(id, true);
            }
        }

        // Resume candidates. Schedule-paused torrents can resume only now
        // that the window is open; queue-paused ones resume when capacity is
        // available.
        let mut download_candidates = Vec::new();
        let mut seed_candidates = Vec::new();
        for (id, reason) in &self.paused_by {
            let Some(torrent) = by_id.get(id) else {
                continue;
            };
            if !matches!(torrent.state, TorrentStateUi::Paused | TorrentStateUi::Completed) {
                continue;
            }
            if self.limit_done.contains(id) && *reason != PauseReason::Schedule {
                continue;
            }
            let seeding = match reason {
                PauseReason::Schedule => self.paused_was_seeding.get(id).copied().unwrap_or(false),
                PauseReason::DownloadQueue => false,
                PauseReason::SeedQueue => true,
            };
            if seeding {
                seed_candidates.push(*id);
            } else {
                download_candidates.push(*id);
            }
        }
        download_candidates.sort_unstable();
        seed_candidates.sort_unstable();

        let mut download_count = active_downloads.len();
        for id in download_candidates {
            if pause.contains(&id) {
                continue;
            }
            if max_downloads == 0 || download_count < max_downloads {
                resume.insert(id);
                download_count += 1;
                self.paused_by.remove(&id);
                self.paused_was_seeding.remove(&id);
            } else if self.paused_by.get(&id) == Some(&PauseReason::Schedule) {
                self.paused_by.insert(id, PauseReason::DownloadQueue);
                self.paused_was_seeding.insert(id, false);
            }
        }

        let mut seed_count = active_seeds.len();
        for id in seed_candidates {
            if pause.contains(&id) {
                continue;
            }
            if max_seeds == 0 || seed_count < max_seeds {
                resume.insert(id);
                seed_count += 1;
                self.paused_by.remove(&id);
                self.paused_was_seeding.remove(&id);
            } else if self.paused_by.get(&id) == Some(&PauseReason::Schedule) {
                self.paused_by.insert(id, PauseReason::SeedQueue);
                self.paused_was_seeding.insert(id, true);
            }
        }

        for id in &pause {
            resume.remove(id);
        }
        QueueActions {
            pause: pause.into_iter().collect(),
            resume: resume.into_iter().collect(),
        }
    }

}

/// Fetch RSS/Atom feed bodies. Network errors and non-success responses are
/// ignored; the caller parses the returned bodies.
pub async fn fetch_rss(urls: &[String]) -> Vec<String> {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .user_agent(concat!("OxidBit/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(_) => return Vec::new(),
    };
    let mut bodies = Vec::new();
    for url in urls {
        let url = url.trim();
        if url.is_empty() {
            continue;
        }
        let body = match client.get(url).send().await {
            Ok(response) if response.status().is_success() => match response.text().await {
                Ok(text) => text,
                Err(_) => continue,
            },
            _ => continue,
        };
        bodies.push(body);
    }
    bodies
}

fn is_active_download(state: TorrentStateUi) -> bool {
    matches!(
        state,
        TorrentStateUi::Downloading | TorrentStateUi::Metadata | TorrentStateUi::Initializing
    )
}

fn is_active_running(state: TorrentStateUi) -> bool {
    is_active_download(state) || state == TorrentStateUi::Seeding
}

fn extract_blocks<'a>(
    original: &'a str,
    lower: &str,
    start_tag: &str,
    end_tag: &str,
) -> Vec<&'a str> {
    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel_start) = lower[cursor..].find(start_tag) {
        let start = cursor + rel_start;
        let Some(open_end_rel) = lower[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel + 1;
        let Some(close_rel) = lower[open_end..].find(end_tag) else {
            break;
        };
        let close = open_end + close_rel;
        if let Some(block) = original.get(open_end..close) {
            blocks.push(block);
        }
        cursor = close + end_tag.len();
    }
    blocks
}

fn extract_element_text(block: &str, block_lower: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = block_lower.find(&open)?;
    let open_end_rel = block_lower[start..].find('>')?;
    let open_end = start + open_end_rel + 1;
    let close_rel = block_lower[open_end..].find(&close)?;
    let close_start = open_end + close_rel;
    block.get(open_end..close_start).map(str::to_string)
}

fn collect_magnet_links(block: &str, out: &mut Vec<String>) {
    let lower = block.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("magnet:?") {
        let start = cursor + rel;
        let rest = &block[start..];
        let end = rest
            .char_indices()
            .find(|(_, ch)| {
                ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ';')
            })
            .map(|(idx, _)| idx)
            .unwrap_or(rest.len());
        out.push(rest[..end].to_string());
        cursor = start + end.max(1);
        if cursor >= block.len() {
            break;
        }
    }
}

fn collect_tag_attr_values(
    block: &str,
    block_lower: &str,
    tag: &str,
    attr: &str,
    out: &mut Vec<String>,
) {
    let mut cursor = 0usize;
    while let Some(rel) = block_lower[cursor..].find(tag) {
        let start = cursor + rel;
        let Some(open_end_rel) = block_lower[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel + 1;
        if let Some(tag_text) = block.get(start..open_end) {
            if let Some(value) = extract_attr(tag_text, attr) {
                out.push(value);
            }
        }
        cursor = open_end;
    }
}

fn extract_attr(tag_text: &str, attr: &str) -> Option<String> {
    let lower = tag_text.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&needle) {
        let pos = cursor + rel;
        let prev_ok = pos == 0
            || lower[..pos]
                .chars()
                .next_back()
                .is_none_or(|ch| ch.is_whitespace());
        let mut idx = pos + needle.len();
        if !prev_ok {
            cursor = idx;
            continue;
        }
        while idx < tag_text.len() {
            let Some(ch) = tag_text[idx..].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                idx += ch.len_utf8();
            } else {
                break;
            }
        }
        let quote = tag_text.get(idx..)?.chars().next()?;
        if quote == '"' || quote == '\'' {
            idx += quote.len_utf8();
            let rest = tag_text.get(idx..)?;
            let end = rest.find(quote)?;
            return Some(rest[..end].to_string());
        }
        cursor = idx;
    }
    None
}

fn collect_link_tags(block: &str, block_lower: &str, out: &mut Vec<String>) {
    let mut cursor = 0usize;
    while let Some(rel) = block_lower[cursor..].find("<link") {
        let start = cursor + rel;
        let Some(open_end_rel) = block_lower[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel + 1;
        if let Some(tag_text) = block.get(start..open_end) {
            if let Some(href) = extract_attr(tag_text, "href") {
                out.push(href);
                cursor = open_end;
                continue;
            }
        }
        if let Some(close_rel) = block_lower[open_end..].find("</link>") {
            let close_start = open_end + close_rel;
            if let Some(text) = block.get(open_end..close_start) {
                out.push(text.to_string());
            }
            cursor = close_start + "</link>".len();
        } else {
            cursor = open_end;
        }
    }
}

fn normalize_candidate(raw: &str) -> Option<String> {
    let decoded = decode_xml(raw.trim());
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("magnet:?") {
        return Some(trimmed.to_string());
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let path = trimmed
            .split(|ch| ch == '?' || ch == '#')
            .next()
            .unwrap_or(trimmed);
        if path.to_ascii_lowercase().ends_with(".torrent") {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_xml(text: &str) -> String {
    let without_cdata = text
        .replace("<![CDATA[", "")
        .replace("]]>", "")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    without_cdata
}
