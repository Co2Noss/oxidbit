use std::collections::HashSet;
use std::net::SocketAddr;
use std::net::SocketAddrV4;
use std::net::SocketAddrV6;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use futures::FutureExt;
use futures::StreamExt;
use futures::future::Either;
use futures::stream::BoxStream;
use futures::stream::FuturesUnordered;
use tokio::sync::broadcast;
use tracing::Instrument;
use tracing::debug;
use tracing::debug_span;
use tracing::trace;
use url::Url;

use crate::tracker_comms_http;
use crate::tracker_comms_udp;
use crate::tracker_comms_udp::UdpTrackerClient;
use crate::tracker_status::{ReannounceCommand, TrackerCommsMonitor, now_unix};
use librqbit_core::hash_id::Id20;

pub struct TrackerComms {
    info_hash: Id20,
    peer_id: Id20,
    stats: Box<dyn TorrentStatsProvider>,
    force_tracker_interval: Option<Duration>,
    tx: Sender,
    // This MUST be set as trackers don't work with 0 port.
    announce_port: u16,
    reqwest_client: reqwest::Client,
    key: u32,
    ipv4_only: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackerCommsStatsState {
    #[default]
    None,
    Initializing,
    Paused,
    Live,
}

#[derive(Default)]
pub struct TrackerCommsStats {
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub torrent_state: TrackerCommsStatsState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnnounceEvent {
    None,
    Started,
    Completed,
}

/// Per-tracker-loop BEP 3/15 announce event state shared by HTTP and UDP.
///
/// `started` is sent on the first successful announce only. If the torrent was
/// incomplete when its tracker loop started, one `completed` is sent after it
/// finishes (and retried until accepted). Periodic and manual announces after
/// that send no event. A torrent that is already complete when the loop starts
/// (a resumed seed) sends `started` and never `completed`.
#[derive(Default)]
struct AnnounceEventState {
    started_complete: bool,
    started_sent: bool,
    completed_sent: bool,
}

impl AnnounceEventState {
    fn new(stats: &TrackerCommsStats) -> Self {
        Self {
            started_complete: stats.torrent_state == TrackerCommsStatsState::Live
                && stats.is_completed(),
            ..Default::default()
        }
    }

    fn next_event(&self, stats: &TrackerCommsStats) -> AnnounceEvent {
        let live = stats.torrent_state == TrackerCommsStatsState::Live;
        if !live && stats.torrent_state != TrackerCommsStatsState::Initializing {
            return AnnounceEvent::None;
        }
        if !self.started_sent {
            AnnounceEvent::Started
        } else if live && !self.started_complete && !self.completed_sent && stats.is_completed() {
            AnnounceEvent::Completed
        } else {
            AnnounceEvent::None
        }
    }

    fn record_success(&mut self, event: AnnounceEvent) {
        match event {
            AnnounceEvent::Started => self.started_sent = true,
            AnnounceEvent::Completed => self.completed_sent = true,
            AnnounceEvent::None => {}
        }
    }

    /// True when completion happened during the first announce, so the
    /// one-time `completed` event still has to be sent right away.
    fn completion_pending(&self, stats: &TrackerCommsStats) -> bool {
        !self.started_complete
            && !self.completed_sent
            && stats.torrent_state == TrackerCommsStatsState::Live
            && stats.is_completed()
    }
}

impl TrackerCommsStats {
    pub fn get_left_to_download_bytes(&self) -> u64 {
        let total = self.total_bytes;
        let down = self.downloaded_bytes;
        if total >= down {
            return total - down;
        }
        0
    }

    pub fn is_completed(&self) -> bool {
        self.downloaded_bytes >= self.total_bytes
    }
}

pub trait TorrentStatsProvider: Send + Sync {
    fn get(&self) -> TrackerCommsStats;
}

impl TorrentStatsProvider for () {
    fn get(&self) -> TrackerCommsStats {
        Default::default()
    }
}

type Sender = tokio::sync::mpsc::Sender<SocketAddr>;

/// Result of one successful tracker announce. HTTP fills `downloaded` when
/// the tracker reports it; UDP has no completed-download field.
#[derive(Debug)]
struct TrackerAnnounceOutcome {
    interval: Duration,
    seeds: Option<u32>,
    peers: Option<u32>,
    downloaded: Option<u64>,
    peers_returned: u32,
}

enum SupportedTracker {
    Udp(Url),
    Http(Url),
}

impl std::fmt::Debug for SupportedTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SupportedTracker::Udp(u) => std::fmt::Display::fmt(u, f),
            SupportedTracker::Http(u) => std::fmt::Display::fmt(u, f),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum UdpTrackerResolveResult {
    One(SocketAddr),
    Two(SocketAddrV4, SocketAddrV6),
}

async fn udp_tracker_to_socket_addrs(
    host: url::Host<&str>,
    port: u16,
    ipv4_only: bool,
) -> anyhow::Result<UdpTrackerResolveResult> {
    let res = match host {
        url::Host::Domain(name) => {
            // Use the first IPv4 and (unless IPv4-only) the first IPv6 address.
            let mut v4: Option<SocketAddrV4> = None;
            let mut v6: Option<SocketAddrV6> = None;
            for addr in tokio::net::lookup_host((name, port))
                .await
                .with_context(|| format!("error looking up hostname {name}"))?
            {
                match (v4, v6, addr) {
                    (None, _, SocketAddr::V4(addr)) => v4 = Some(addr),
                    (_, None, SocketAddr::V6(addr)) if !ipv4_only => v6 = Some(addr),
                    _ => continue,
                }
            }
            let res = match (v4, v6) {
                (Some(v4), Some(v6)) => UdpTrackerResolveResult::Two(v4, v6),
                (Some(v4), None) => UdpTrackerResolveResult::One(v4.into()),
                (None, Some(v6)) => UdpTrackerResolveResult::One(v6.into()),
                _ if ipv4_only => {
                    anyhow::bail!("no IPv4 address returned looking up {name} (IPv4-only mode)")
                }
                _ => anyhow::bail!("zero addresses returned looking up {name}"),
            };
            trace!(?res, "resolved");
            res
        }
        url::Host::Ipv4(addr) => UdpTrackerResolveResult::One((addr, port).into()),
        url::Host::Ipv6(addr) if ipv4_only => {
            anyhow::bail!("IPv6 UDP tracker {addr} skipped in IPv4-only mode")
        }
        url::Host::Ipv6(addr) => UdpTrackerResolveResult::One((addr, port).into()),
    };
    Ok(res)
}

fn consume_pending_reannounce(
    rx: &mut broadcast::Receiver<ReannounceCommand>,
    url: &str,
) -> bool {
    loop {
        match rx.try_recv() {
            Ok(command) if command.matches(url) => return true,
            Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed) => {
                return false;
            }
        }
    }
}

/// Wait for `delay` or until a matching manual reannounce arrives.
/// Returns `true` when a matching manual reannounce woke the wait early.
async fn wait_for_reannounce_or_delay(
    delay: Duration,
    rx: &mut broadcast::Receiver<ReannounceCommand>,
    url: &str,
) -> bool {
    if consume_pending_reannounce(rx, url) {
        return true;
    }
    if delay.is_zero() {
        return false;
    }
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return false,
            msg = rx.recv() => match msg {
                Ok(command) if command.matches(url) => return true,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => {
                    (&mut sleep).await;
                    return false;
                }
            }
        }
    }
}

impl TrackerComms {
    // TODO: fix too many args
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        info_hash: Id20,
        peer_id: Id20,
        trackers: HashSet<Url>,
        stats: Box<dyn TorrentStatsProvider>,
        force_interval: Option<Duration>,
        announce_port: u16,
        reqwest_client: reqwest::Client,
        udp_client: UdpTrackerClient,
        monitor: TrackerCommsMonitor,
        ipv4_only: bool,
    ) -> Option<BoxStream<'static, SocketAddr>> {
        let trackers = trackers
            .into_iter()
            .filter_map(|t| match t.scheme() {
                "http" | "https" => Some(SupportedTracker::Http(t)),
                "udp" if t.host().is_some() && t.port().is_some() => Some(SupportedTracker::Udp(t)),
                "udp" => {
                    debug!("skipping UDP tracker without host and port: {}", t);
                    None
                }
                _ => {
                    debug!("unsupported tracker URL: {}", t);
                    None
                }
            })
            .collect::<Vec<_>>();
        monitor.begin(trackers.iter().map(|tracker| match tracker {
            SupportedTracker::Http(url) | SupportedTracker::Udp(url) => url.to_string(),
        }));
        if trackers.is_empty() {
            debug!(?info_hash, "trackers list is empty");
            return None;
        }

        tracing::trace!(?trackers);

        let (tx, mut rx) = tokio::sync::mpsc::channel::<SocketAddr>(16);

        let s = async_stream::stream! {
            use futures::StreamExt;
            let comms = Arc::new(Self {
                info_hash,
                peer_id,
                stats,
                force_tracker_interval: force_interval,
                tx,
                announce_port,
                reqwest_client,
                key: rand::random(),
                ipv4_only,
            });
            let mut futures = FuturesUnordered::new();
            for tracker in trackers {
                futures.push(comms.add_tracker(tracker, &udp_client, monitor.clone()))
            }
            while !(futures.is_empty()) {
                tokio::select! {
                    addr = rx.recv() => {
                        if let Some(addr) = addr {
                            yield addr;
                        }
                    }
                    e = futures.next(), if !futures.is_empty() => {
                        if let Some(Err(e)) = e {
                            debug!("error: {e}");
                        }
                    }
                }
            }
        };

        Some(s.boxed())
    }

    fn add_tracker(
        &self,
        url: SupportedTracker,
        client: &UdpTrackerClient,
        monitor: TrackerCommsMonitor,
    ) -> Either<
        impl std::future::Future<Output = anyhow::Result<()>> + '_ + Send,
        impl std::future::Future<Output = anyhow::Result<()>> + '_ + Send,
    > {
        let info_hash = self.info_hash;
        match url {
            SupportedTracker::Udp(url) => {
                let span = debug_span!(parent: None, "udp_tracker", tracker = %url, info_hash = ?info_hash);
                self.task_single_tracker_monitor_udp(url, client.clone(), monitor)
                    .instrument(span)
                    .right_future()
            }
            SupportedTracker::Http(url) => {
                let span = debug_span!(
                    parent: None,
                    "http_tracker",
                    tracker = %url,
                    info_hash = ?info_hash
                );
                self.task_single_tracker_monitor_http(url, monitor)
                    .instrument(span)
                    .left_future()
            }
        }
    }

    async fn task_single_tracker_monitor_http(
        &self,
        tracker_url: Url,
        monitor: TrackerCommsMonitor,
    ) -> anyhow::Result<()> {
        trace!(url=%tracker_url, "starting monitor");
        let key = tracker_url.to_string();
        let mut rx = monitor.subscribe();
        let _active_guard = monitor.activate(&key);
        let mut events = AnnounceEventState::new(&self.stats.get());
        let mut delay = Duration::ZERO;
        let mut backoff_secs = 10u64;

        loop {
            let manual = wait_for_reannounce_or_delay(delay, &mut rx, &key).await;
            if manual {
                backoff_secs = 10;
            }
            let event = events.next_event(&self.stats.get());
            let request_event = match event {
                AnnounceEvent::None => None,
                AnnounceEvent::Started => Some(tracker_comms_http::TrackerRequestEvent::Started),
                AnnounceEvent::Completed => {
                    Some(tracker_comms_http::TrackerRequestEvent::Completed)
                }
            };
            monitor.mark_announcing(&key, now_unix());
            match self.tracker_one_request_http(&tracker_url, request_event).await {
                Ok(outcome) => {
                    let configured = self.force_tracker_interval.unwrap_or(outcome.interval);
                    let next_delay = if configured.is_zero() {
                        Duration::from_secs(1800)
                    } else {
                        configured
                    };
                    let interval_secs = next_delay.as_secs();
                    let now = now_unix();
                    monitor.record_success(
                        &key,
                        now,
                        interval_secs,
                        outcome.seeds,
                        outcome.peers,
                        outcome.downloaded,
                        outcome.peers_returned,
                    );
                    events.record_success(event);
                    backoff_secs = 10;
                    // If completion happened during the first announce, send
                    // the pending completed event without waiting a full
                    // tracker interval.
                    delay = if events.completion_pending(&self.stats.get()) {
                        Duration::ZERO
                    } else {
                        next_delay
                    };
                }
                Err(err) => {
                    let retry_secs = backoff_secs;
                    monitor.record_error(&key, now_unix(), format!("{err:#}"), retry_secs);
                    backoff_secs = backoff_secs.saturating_mul(2).min(600);
                    delay = Duration::from_secs(retry_secs);
                }
            }
        }
    }

    async fn tracker_one_request_http(
        &self,
        tracker_url: &Url,
        event: Option<tracker_comms_http::TrackerRequestEvent>,
    ) -> anyhow::Result<TrackerAnnounceOutcome> {
        let stats = self.stats.get();
        let request = tracker_comms_http::TrackerRequest {
            info_hash: &self.info_hash,
            peer_id: &self.peer_id,
            port: self.announce_port,
            uploaded: stats.uploaded_bytes,
            downloaded: stats.downloaded_bytes,
            left: stats.get_left_to_download_bytes(),
            compact: true,
            no_peer_id: false,
            event,
            ip: None,
            numwant: None,
            key: Some(self.key),
            trackerid: None,
        };

        let mut url = tracker_url.clone();

        let mut queries = request.as_querystring();
        if let Some(url_query) = url.query() {
            queries.push_str(&format!("&{}", url_query));
        }
        url.set_query(Some(&queries));

        let response: reqwest::Response = self.reqwest_client.get(url).send().await?;
        if !response.status().is_success() {
            anyhow::bail!("tracker responded with {:?}", response.status());
        }
        let bytes = response.bytes().await?;
        if let Ok((error, _)) =
            bencode::from_bytes_with_rest::<tracker_comms_http::TrackerError>(&bytes)
        {
            anyhow::bail!(
                "tracker returned failure. Failure reason: {}",
                error.failure_reason
            )
        }
        let response = bencode::from_bytes_with_rest::<tracker_comms_http::TrackerResponse>(&bytes)
            .map_err(|e| {
                tracing::trace!("error deserializing TrackerResponse: {e:#}");
                e.into_kind()
            })?
            .0;

        let mut peers_returned = 0u32;
        for peer in response.iter_peers() {
            peers_returned = peers_returned.saturating_add(1);
            self.tx.send(peer).await?;
        }
        Ok(TrackerAnnounceOutcome {
            // `interval` is the announce period; `min interval` is only a floor.
            interval: Duration::from_secs(
                response.interval.max(response.min_interval.unwrap_or(0)),
            ),
            seeds: response.complete.map(|v| v.min(u32::MAX as u64) as u32),
            peers: response.incomplete.map(|v| v.min(u32::MAX as u64) as u32),
            downloaded: response.downloaded,
            peers_returned,
        })
    }

    async fn task_single_tracker_monitor_udp(
        &self,
        url: Url,
        client: UdpTrackerClient,
        monitor: TrackerCommsMonitor,
    ) -> anyhow::Result<()> {
        if url.scheme() != "udp" {
            bail!("expected UDP scheme in {}", url);
        }
        let (host, port) = (
            url.host().context("missing host")?,
            url.port().context("missing port")?,
        );
        let key = url.to_string();
        let mut rx = monitor.subscribe();
        let _active_guard = monitor.activate(&key);
        let mut events = AnnounceEventState::new(&self.stats.get());
        let mut prev_addrs: Option<UdpTrackerResolveResult> = None;
        let mut delay = Duration::ZERO;
        let mut dns_backoff_secs = 5u64;
        let mut announce_backoff_secs = 30u64;

        loop {
            let manual = wait_for_reannounce_or_delay(delay, &mut rx, &key).await;
            if manual {
                dns_backoff_secs = 5;
                announce_backoff_secs = 30;
            }
            let event = events.next_event(&self.stats.get());
            monitor.mark_announcing(&key, now_unix());

            let addrs = match udp_tracker_to_socket_addrs(host.clone(), port, self.ipv4_only).await {
                Ok(addrs) => addrs,
                Err(err) => match prev_addrs {
                    Some(addrs) => addrs,
                    None => {
                        let retry_secs = dns_backoff_secs;
                        monitor.record_error(
                            &key,
                            now_unix(),
                            format!("DNS lookup failed: {err:#}"),
                            retry_secs,
                        );
                        dns_backoff_secs = dns_backoff_secs.saturating_mul(2).min(60);
                        delay = Duration::from_secs(retry_secs);
                        continue;
                    }
                },
            };
            prev_addrs = Some(addrs);

            let result = match addrs {
                UdpTrackerResolveResult::One(addr) => {
                    self.tracker_one_request_udp(addr, &client, event).await
                }
                UdpTrackerResolveResult::Two(v4, v6) => {
                    race_udp_families(
                        self.tracker_one_request_udp(v4.into(), &client, event),
                        self.tracker_one_request_udp(v6.into(), &client, event),
                    )
                    .await
                }
            };

            match result {
                Ok(outcome) => {
                    let tracker_interval =
                        Duration::from_secs(outcome.interval.as_secs().max(5));
                    let next_delay = self.force_tracker_interval.unwrap_or(tracker_interval);
                    let interval_secs = next_delay.as_secs();
                    monitor.record_success(
                        &key,
                        now_unix(),
                        interval_secs,
                        outcome.seeds,
                        outcome.peers,
                        outcome.downloaded,
                        outcome.peers_returned,
                    );
                    events.record_success(event);
                    announce_backoff_secs = 30;
                    // Completion during the first announce sends completed next.
                    delay = if events.completion_pending(&self.stats.get()) {
                        Duration::ZERO
                    } else {
                        next_delay
                    };
                }
                Err(err) => {
                    let retry_secs = announce_backoff_secs;
                    monitor.record_error(&key, now_unix(), format!("{err:#}"), retry_secs);
                    announce_backoff_secs = announce_backoff_secs.saturating_mul(2).min(600);
                    delay = Duration::from_secs(retry_secs);
                }
            }
        }
    }

    async fn tracker_one_request_udp(
        &self,
        addr: SocketAddr,
        client: &UdpTrackerClient,
        event: AnnounceEvent,
    ) -> anyhow::Result<TrackerAnnounceOutcome> {
        use tracker_comms_udp::*;

        let stats = self.stats.get();
        let request = AnnounceFields {
            info_hash: self.info_hash,
            peer_id: self.peer_id,
            downloaded: stats.downloaded_bytes,
            left: stats.get_left_to_download_bytes(),
            uploaded: stats.uploaded_bytes,
            event: match event {
                AnnounceEvent::None => EVENT_NONE,
                AnnounceEvent::Started => EVENT_STARTED,
                AnnounceEvent::Completed => EVENT_COMPLETED,
            },
            key: self.key,
            port: self.announce_port,
        };

        match client.announce(addr, request).await {
            Ok(response) => {
                trace!(len = response.addrs.len(), "received announce response");
                let mut peers_returned = 0u32;
                for addr in response.addrs {
                    peers_returned = peers_returned.saturating_add(1);
                    self.tx.send(addr).await.context("rx closed")?;
                }
                let sleep = response.interval.max(5);
                Ok(TrackerAnnounceOutcome {
                    interval: Duration::from_secs(sleep as u64),
                    seeds: Some(response.seeders),
                    peers: Some(response.leechers),
                    downloaded: None,
                    peers_returned,
                })
            }
            Err(e) => {
                debug!(?addr, "error reading announce response: {e:#}");
                Err(e)
            }
        }
    }
}

/// Race the IPv4 and IPv6 announce of one dual-stack UDP tracker. The first
/// success wins at once, so a dead address family (common without IPv6 or
/// behind a VPN) does not delay a working announce. Only when the first
/// attempt fails do we wait for the other family.
async fn race_udp_families<F4, F6>(v4: F4, v6: F6) -> anyhow::Result<TrackerAnnounceOutcome>
where
    F4: std::future::Future<Output = anyhow::Result<TrackerAnnounceOutcome>>,
    F6: std::future::Future<Output = anyhow::Result<TrackerAnnounceOutcome>>,
{
    let mut f4 = Box::pin(v4);
    let mut f6 = Box::pin(v6);
    let (first, was_v4) = tokio::select! {
        r = &mut f4 => (r, true),
        r = &mut f6 => (r, false),
    };
    match (first, was_v4) {
        (Ok(outcome), _) => Ok(outcome),
        (Err(e4), true) => match f6.await {
            Ok(outcome) => Ok(outcome),
            Err(e6) => Err(anyhow::anyhow!("IPv4: {e4:#}; IPv6: {e6:#}")),
        },
        (Err(e6), false) => match f4.await {
            Ok(outcome) => Ok(outcome),
            Err(e4) => Err(anyhow::anyhow!("IPv4: {e4:#}; IPv6: {e6:#}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn udp_outcome(seeds: u32, peers: u32, returned: u32) -> TrackerAnnounceOutcome {
        TrackerAnnounceOutcome {
            interval: Duration::from_secs(30),
            seeds: Some(seeds),
            peers: Some(peers),
            downloaded: None,
            peers_returned: returned,
        }
    }

    #[tokio::test]
    async fn udp_family_race_uses_first_success_without_waiting_for_the_other() {
        let outcome = race_udp_families(
            async { Ok(udp_outcome(5, 2, 3)) },
            async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(udp_outcome(9, 9, 9))
            },
        );
        let result = tokio::time::timeout(Duration::from_millis(500), outcome)
            .await
            .expect("first success must win without waiting for the slow family")
            .expect("race should succeed");
        assert_eq!(result.seeds, Some(5));
        assert_eq!(result.peers, Some(2));
        assert_eq!(result.peers_returned, 3);
    }

    #[tokio::test]
    async fn udp_family_race_falls_back_to_the_other_family() {
        // IPv4 fails at once; IPv6 answers later and must win.
        let outcome = race_udp_families(
            async { anyhow::bail!("IPv4 tracker is down") },
            async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Ok(udp_outcome(7, 1, 2))
            },
        )
        .await
        .expect("second family should succeed");
        assert_eq!(outcome.seeds, Some(7));
        assert_eq!(outcome.peers, Some(1));
        assert_eq!(outcome.peers_returned, 2);

        // IPv6 fails at once; IPv4 answers later and must win.
        let outcome = race_udp_families(
            async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                Ok(udp_outcome(4, 0, 1))
            },
            async { anyhow::bail!("IPv6 unreachable") },
        )
        .await
        .expect("IPv4 family should succeed");
        assert_eq!(outcome.seeds, Some(4));
        assert_eq!(outcome.peers_returned, 1);
    }

    #[tokio::test]
    async fn udp_family_race_reports_both_errors() {
        let err = race_udp_families(
            async { anyhow::bail!("v4 timed out") },
            async {
                tokio::task::yield_now().await;
                anyhow::bail!("v6 timed out")
            },
        )
        .await
        .expect_err("both families failing must be an error");
        let msg = format!("{err:#}");
        assert!(msg.contains("IPv4: v4 timed out"), "{msg}");
        assert!(msg.contains("IPv6: v6 timed out"), "{msg}");
    }

    fn stats(state: TrackerCommsStatsState, downloaded: u64, total: u64) -> TrackerCommsStats {
        TrackerCommsStats {
            downloaded_bytes: downloaded,
            total_bytes: total,
            torrent_state: state,
            ..Default::default()
        }
    }

    fn step(state: &mut AnnounceEventState, stats: &TrackerCommsStats) -> AnnounceEvent {
        let event = state.next_event(stats);
        state.record_success(event);
        event
    }

    #[test]
    fn announce_events_are_sent_once_for_http_and_udp() {
        let incomplete = stats(TrackerCommsStatsState::Live, 0, 100);
        let complete = stats(TrackerCommsStatsState::Live, 100, 100);
        let mut state = AnnounceEventState::new(&incomplete);
        assert_eq!(step(&mut state, &incomplete), AnnounceEvent::Started);
        assert!(!state.completion_pending(&incomplete));
        assert_eq!(step(&mut state, &incomplete), AnnounceEvent::None);

        // A failed completed announce is retried until accepted, then stops.
        assert!(state.completion_pending(&complete));
        assert_eq!(state.next_event(&complete), AnnounceEvent::Completed);
        assert_eq!(state.next_event(&complete), AnnounceEvent::Completed);
        state.record_success(AnnounceEvent::Completed);
        assert_eq!(step(&mut state, &complete), AnnounceEvent::None);
        assert_eq!(step(&mut state, &complete), AnnounceEvent::None);

        // Completion during the first announce sends started once, then
        // completed once without waiting for the timer.
        let mut rapid = AnnounceEventState::new(&incomplete);
        assert_eq!(step(&mut rapid, &complete), AnnounceEvent::Started);
        assert!(rapid.completion_pending(&complete));
        assert_eq!(step(&mut rapid, &complete), AnnounceEvent::Completed);
        assert_eq!(step(&mut rapid, &complete), AnnounceEvent::None);

        // Unknown and paused states send no event.
        let none = stats(TrackerCommsStatsState::None, 0, 100);
        let mut none_state = AnnounceEventState::new(&none);
        assert_eq!(step(&mut none_state, &none), AnnounceEvent::None);
        let paused = stats(TrackerCommsStatsState::Paused, 100, 100);
        let mut paused_state = AnnounceEventState::new(&paused);
        assert_eq!(step(&mut paused_state, &paused), AnnounceEvent::None);

        // Metadata is still resolving (0/0 bytes) and must not count as done.
        let init = stats(TrackerCommsStatsState::Initializing, 0, 0);
        let mut init_state = AnnounceEventState::new(&init);
        assert!(!init_state.completion_pending(&init));
        assert_eq!(step(&mut init_state, &init), AnnounceEvent::Started);
        assert_eq!(step(&mut init_state, &init), AnnounceEvent::None);
        assert!(!init_state.completion_pending(&init));
    }

    #[test]
    fn already_complete_torrent_sends_started_but_never_completed() {
        let live = stats(TrackerCommsStatsState::Live, 100, 100);
        let mut state = AnnounceEventState::new(&live);
        assert_eq!(step(&mut state, &live), AnnounceEvent::Started);
        assert!(!state.completion_pending(&live));
        assert_eq!(step(&mut state, &live), AnnounceEvent::None);
        assert_eq!(step(&mut state, &live), AnnounceEvent::None);
    }
}
