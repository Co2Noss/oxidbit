use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use parking_lot::RwLock;
use tokio::sync::broadcast;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackerAnnounceState {
    #[default]
    Idle,
    Announcing,
    Ok,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackerStatusSnapshot {
    pub url: String,
    pub state: TrackerAnnounceState,
    pub last_attempt_unix: Option<u64>,
    pub last_success_unix: Option<u64>,
    pub next_announce_unix: Option<u64>,
    pub interval_secs: Option<u64>,
    pub seeds: Option<u32>,
    pub peers: Option<u32>,
    pub downloaded: Option<u64>,
    pub peers_returned: Option<u32>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct ReannounceCommand {
    pub(crate) target: Option<String>,
}

impl ReannounceCommand {
    pub(crate) fn matches(&self, url: &str) -> bool {
        self.target
            .as_deref()
            .is_none_or(|target| target == url)
    }
}

struct Inner {
    statuses: RwLock<BTreeMap<String, TrackerStatusSnapshot>>,
    active: RwLock<BTreeSet<String>>,
    generation: AtomicU64,
    reannounce_tx: broadcast::Sender<ReannounceCommand>,
}

/// Removes a tracker URL from the active set when its announce loop ends.
pub(crate) struct ActiveTrackerGuard {
    inner: Arc<Inner>,
    url: String,
    generation: u64,
}

impl Drop for ActiveTrackerGuard {
    fn drop(&mut self) {
        let mut active = self.inner.active.write();
        if self.inner.generation.load(Ordering::SeqCst) == self.generation {
            active.remove(&self.url);
        }
    }
}

/// Shared tracker announce status and manual reannounce trigger for one
/// torrent. Cloned into the torrent state, so it survives pause/resume.
#[derive(Clone)]
pub struct TrackerCommsMonitor {
    inner: Arc<Inner>,
}

impl Default for TrackerCommsMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for TrackerCommsMonitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackerCommsMonitor")
            .field("trackers", &self.inner.statuses.read().len())
            .field("active", &self.inner.active.read().len())
            .field("receivers", &self.inner.reannounce_tx.receiver_count())
            .finish()
    }
}

impl TrackerCommsMonitor {
    pub fn new() -> Self {
        let (reannounce_tx, _) = broadcast::channel(32);
        Self {
            inner: Arc::new(Inner {
                statuses: RwLock::new(BTreeMap::new()),
                active: RwLock::new(BTreeSet::new()),
                generation: AtomicU64::new(0),
                reannounce_tx,
            }),
        }
    }

    /// Current status of every supported tracker, sorted by URL.
    pub fn snapshot(&self) -> Vec<TrackerStatusSnapshot> {
        self.inner.statuses.read().values().cloned().collect()
    }

    /// Clear active tracker loops and statuses when a torrent pauses or stops.
    /// Existing loops keep an older generation, so their drop does not remove
    /// a URL activated by a later run.
    pub fn stop(&self) {
        // Hold both locks so activate() cannot add a URL between clearing the
        // active set and clearing the statuses (same lock order as activate).
        let mut active = self.inner.active.write();
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        active.clear();
        self.inner.statuses.write().clear();
        drop(active);
    }

    /// Reset the known trackers to Idle entries when a torrent starts or resumes.
    pub(crate) fn begin(&self, urls: impl IntoIterator<Item = String>) {
        self.stop();
        let mut statuses = self.inner.statuses.write();
        for url in urls {
            statuses.insert(
                url.clone(),
                TrackerStatusSnapshot {
                    url,
                    ..Default::default()
                },
            );
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<ReannounceCommand> {
        self.inner.reannounce_tx.subscribe()
    }

    /// Mark a tracker announce loop as running. The returned guard removes the
    /// URL from the active set when the loop stops (pause, stop or task end).
    pub(crate) fn activate(&self, url: &str) -> ActiveTrackerGuard {
        let mut active = self.inner.active.write();
        let generation = self.inner.generation.load(Ordering::SeqCst);
        if self.inner.statuses.read().contains_key(url) {
            active.insert(url.to_owned());
        }
        ActiveTrackerGuard {
            inner: self.inner.clone(),
            url: url.to_owned(),
            generation,
        }
    }

    /// Request an immediate announce for one tracker URL, or for all active
    /// trackers when `target` is `None`. Returns how many running tracker
    /// loops matched (not merely how many URLs are configured). Returns 0 when
    /// no tracker loop is running (for example a paused torrent) or when the
    /// target is not active.
    pub fn reannounce(&self, target: Option<&str>) -> usize {
        if self.inner.reannounce_tx.receiver_count() == 0 {
            return 0;
        }
        let matched = {
            let active = self.inner.active.read();
            match target {
                Some(target) => usize::from(active.contains(target)),
                None => active.len(),
            }
        };
        if matched == 0 {
            return 0;
        }
        let command = ReannounceCommand {
            target: target.map(str::to_owned),
        };
        if self.inner.reannounce_tx.send(command).is_err() {
            return 0;
        }
        matched
    }

    /// Wake every running tracker loop so a pending `completed` event can be
    /// sent right away instead of waiting for the next tracker interval. This
    /// is not a manual reannounce: it does not change the active set, and it
    /// does nothing when no tracker loop is listening.
    pub fn notify_completed(&self) {
        if self.inner.reannounce_tx.receiver_count() == 0 {
            return;
        }
        let _ = self.inner.reannounce_tx.send(ReannounceCommand { target: None });
    }

    pub(crate) fn mark_announcing(&self, url: &str, now_unix: u64) {
        let mut statuses = self.inner.statuses.write();
        if let Some(status) = statuses.get_mut(url) {
            status.state = TrackerAnnounceState::Announcing;
            status.last_attempt_unix = Some(now_unix);
            status.next_announce_unix = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_success(
        &self,
        url: &str,
        now_unix: u64,
        interval_secs: u64,
        seeds: Option<u32>,
        peers: Option<u32>,
        downloaded: Option<u64>,
        peers_returned: u32,
    ) {
        let mut statuses = self.inner.statuses.write();
        if let Some(status) = statuses.get_mut(url) {
            status.state = TrackerAnnounceState::Ok;
            status.last_attempt_unix = Some(now_unix);
            status.last_success_unix = Some(now_unix);
            status.next_announce_unix = Some(now_unix.saturating_add(interval_secs));
            status.interval_secs = Some(interval_secs);
            status.seeds = seeds;
            status.peers = peers;
            status.downloaded = downloaded;
            status.peers_returned = Some(peers_returned);
            status.last_error = None;
        }
    }

    pub(crate) fn record_error(&self, url: &str, now_unix: u64, error: String, retry_secs: u64) {
        let mut statuses = self.inner.statuses.write();
        if let Some(status) = statuses.get_mut(url) {
            status.state = TrackerAnnounceState::Error;
            status.last_attempt_unix = Some(now_unix);
            status.next_announce_unix = Some(now_unix.saturating_add(retry_secs));
            status.interval_secs = None;
            status.last_error = Some(error);
        }
    }
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reannounce_without_receivers_returns_zero() {
        let monitor = TrackerCommsMonitor::new();
        monitor.begin(["http://a.example/announce".to_owned()]);
        assert_eq!(monitor.reannounce(None), 0);
        assert_eq!(monitor.reannounce(Some("http://a.example/announce")), 0);
    }

    #[test]
    fn snapshot_is_sorted_and_reannounce_matches_targets() {
        let monitor = TrackerCommsMonitor::new();
        monitor.begin([
            "http://b.example/announce".to_owned(),
            "http://a.example/announce".to_owned(),
        ]);
        let _active_a = monitor.activate("http://a.example/announce");
        let _active_b = monitor.activate("http://b.example/announce");
        let mut rx = monitor.subscribe();
        let urls: Vec<String> = monitor
            .snapshot()
            .into_iter()
            .map(|status| status.url)
            .collect();
        assert_eq!(
            urls,
            [
                "http://a.example/announce".to_owned(),
                "http://b.example/announce".to_owned()
            ]
        );

        assert_eq!(monitor.reannounce(Some("http://b.example/announce")), 1);
        let cmd = rx.try_recv().unwrap();
        assert!(cmd.matches("http://b.example/announce"));
        assert!(!cmd.matches("http://a.example/announce"));

        assert_eq!(monitor.reannounce(Some("http://missing.example/announce")), 0);
        assert_eq!(monitor.reannounce(None), 2);
        let cmd = rx.try_recv().unwrap();
        assert!(cmd.matches("http://a.example/announce"));
        assert!(cmd.matches("http://b.example/announce"));
    }

    #[test]
    fn reannounce_counts_only_active_loops_and_ignores_dead_guards() {
        let monitor = TrackerCommsMonitor::new();
        let a = "http://a.example/announce";
        let b = "http://b.example/announce";
        monitor.begin([a.to_owned(), b.to_owned()]);
        let mut rx = monitor.subscribe();
        let active_a = monitor.activate(a);

        // Configured tracker B has no running loop and must not be counted.
        assert_eq!(monitor.reannounce(Some(b)), 0);
        assert_eq!(monitor.reannounce(None), 1);
        let cmd = rx.try_recv().unwrap();
        assert!(cmd.matches(a));

        // A restart clears the active set. A stale guard from the old run must
        // not remove the URL after the new run activates it again.
        monitor.begin([a.to_owned(), b.to_owned()]);
        let _new_active_a = monitor.activate(a);
        drop(active_a);
        assert_eq!(monitor.reannounce(Some(a)), 1);
        let cmd = rx.try_recv().unwrap();
        assert!(cmd.matches(a));

        drop(_new_active_a);
        assert_eq!(monitor.reannounce(None), 0);

        // Completion wakes every running loop without counting as a manual
        // reannounce.
        let _active = monitor.activate(a);
        monitor.notify_completed();
        let cmd = rx.try_recv().unwrap();
        assert!(cmd.matches(a));
        assert!(cmd.matches(b));

        // Pausing or stopping clears both active loops and stale statuses.
        monitor.stop();
        assert!(monitor.snapshot().is_empty());
        assert_eq!(monitor.reannounce(None), 0);
    }

    #[test]
    fn status_transitions_record_counts_and_errors() {
        let monitor = TrackerCommsMonitor::new();
        monitor.begin(["udp://tracker.example:6969/announce".to_owned()]);
        let url = "udp://tracker.example:6969/announce";

        monitor.mark_announcing(url, 100);
        let status = &monitor.snapshot()[0];
        assert_eq!(status.state, TrackerAnnounceState::Announcing);
        assert_eq!(status.last_attempt_unix, Some(100));
        assert_eq!(status.next_announce_unix, None);

        monitor.record_success(url, 101, 1800, Some(12), Some(4), None, 7);
        let status = &monitor.snapshot()[0];
        assert_eq!(status.state, TrackerAnnounceState::Ok);
        assert_eq!(status.last_success_unix, Some(101));
        assert_eq!(status.next_announce_unix, Some(1901));
        assert_eq!(status.interval_secs, Some(1800));
        assert_eq!(status.seeds, Some(12));
        assert_eq!(status.peers, Some(4));
        assert_eq!(status.downloaded, None);
        assert_eq!(status.peers_returned, Some(7));
        assert_eq!(status.last_error, None);

        monitor.record_error(url, 200, "HTTP 503".to_owned(), 30);
        let status = &monitor.snapshot()[0];
        assert_eq!(status.state, TrackerAnnounceState::Error);
        assert_eq!(status.last_attempt_unix, Some(200));
        assert_eq!(status.next_announce_unix, Some(230));
        assert_eq!(status.interval_secs, None);
        assert_eq!(status.seeds, Some(12));
        assert_eq!(status.last_error.as_deref(), Some("HTTP 503"));
    }
}
