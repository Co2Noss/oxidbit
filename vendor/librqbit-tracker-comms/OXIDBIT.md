# OxidBit notes for vendored librqbit-tracker-comms

This folder is `librqbit-tracker-comms` 9.1.0 from crates.io, licensed under
Apache-2.0 (see `LICENSE`). OxidBit uses it as a path dependency of vendored
`librqbit` so each torrent can report tracker health and accept a manual
reannounce request.

## OxidBit changes on top of 9.1.0

- Added `src/tracker_status.rs` with `TrackerCommsMonitor`,
  `TrackerAnnounceState` (`Idle`, `Announcing`, `Ok`, `Error`) and
  `TrackerStatusSnapshot`: announce state, last attempt/success time, next
  announce time, interval, seeders, leechers, completed count (HTTP when
  reported), returned peer addresses and last error.
- HTTP and UDP tracker loops record status for each announce. HTTP responses
  parse `complete`, `incomplete` and optional `downloaded`; omitted counts stay
  `None` and are not reported as zero.
- Announces run on the tracker timer. HTTP uses `force_tracker_interval` or the
  reply's `min interval`/`interval` (1800 seconds when zero) and retries errors
  from 10 seconds doubling to 600 seconds. UDP uses the returned interval with a
  5-second minimum and retries announce errors from 30 seconds doubling to 600
  seconds (DNS failures 5 to 60 seconds).
- HTTP and UDP share an announce-event state machine (`AnnounceEventState`
  in `tracker_comms.rs`).
  `started` is sent on the first successful announce only. If the torrent was
  incomplete when the loop started, one `completed` is sent after it finishes
  and retried until accepted; later periodic and manual announces send no
  event. A torrent already complete when the loop starts (a resumed seed) sends
  `started` with `left=0` and never `completed`. This replaces the old HTTP
  loop that never sent `completed` and the old UDP loop that sent
  `started`/`completed` on every periodic announce.
- `TrackerCommsMonitor::notify_completed()` wakes every running tracker loop
  when a download finishes, so `completed` is sent promptly instead of after
  the tracker interval. It does not count as a manual reannounce.
- Manual reannounce uses a broadcast channel to wake one matching tracker loop
  (or all loops) at once, resetting that loop's retry backoff and then resuming
  the normal timer. The monitor counts only loops that are actually running via
  RAII activation guards; restarting clears the active set under a new
  generation so stale guards cannot remove newly active trackers. Pausing a
  torrent calls `stop()` while holding the torrent lock, so a paused torrent
  reports no active or stale tracker statuses even before its old loop task
  finishes cancelling.
- UDP tracker URLs without an explicit host and port are skipped before status
  registration.
- HTTP tracker responses treat a missing `peers` list (and a missing
  `interval`) as empty/default instead of failing the announce. Trackers such
  as `open.tracker.cl` leave out `peers` when they have no IPv4 peers, which
  previously reported `missing field 'peers'` as a tracker error.
- UDP tracker requests resend the same packet and transaction id every 4
  seconds for up to 15 seconds (4 tries), so one lost UDP datagram no longer
  fails an announce. The error now names the tracker address, the request kind
  (`connect` or `announce`) and the try count.
- When a UDP tracker resolves to both IPv4 and IPv6, the two announces race:
  the first success is used at once and only a failure waits for the other
  address family, so a dead family does not delay a working announce.
- Added unit tests for the monitor, the announce-event state machine,
  optional response counts/lists, UDP retry, UDP timeout messages and the
  dual-stack address-family race (16 pass, 1 ignored). Run them with
  `cargo test --manifest-path vendor/librqbit-tracker-comms/Cargo.toml --lib`.
  Delete `Cargo.lock` and `target/` afterwards if needed.
