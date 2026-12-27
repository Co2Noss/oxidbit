# OxidBit notes for vendored librqbit

This folder is `librqbit` 9.1.0 from crates.io, licensed under Apache-2.0.
OxidBit uses it as a path dependency so the torrent engine can use MSE/PE
peer encryption (Message Stream Encryption, also called protocol encryption).

## Source of the MSE/PE code

The MSE/PE code comes from upstream rqbit pull request #633,
"feat(mse): Message Stream Encryption (MSE) support", by lingdiansr:

- Repository: https://github.com/ikatson/rqbit
- PR: https://github.com/ikatson/rqbit/pull/633
- Commit: `9b7877cbd884f77c8923e81287b6ed4bf2b2c67f`

The port keeps the PR's `src/mse/` module and its peer/session wiring, adapted
to the 9.1.0 source tree (`PeerConnectionOptions` and `ManagedTorrentOptions`
carry `mse_mode`, and `SessionOptions::mse_mode` selects the policy).

## OxidBit changes on top of 9.1.0

- Added `src/mse/` (`dh768.rs`, `mod.rs`, `stream.rs`, `tests.rs`).
- Added `crypto-bigint = "0.7"` and `rc4 = "0.2"` dependencies.
- Added `MseMode` (`Disabled`, `Enabled`, `Forced`) to `SessionOptions`,
  `PeerConnectionOptions`, and `ManagedTorrentOptions`.
- The MSE handshake runs on outgoing peer connections when the mode is not
  `Disabled`, and incoming connections accept or reject MSE per the mode.
- Added `vendor/librqbit` to the root workspace `exclude` list, so the crate
  keeps its own Cargo.lock and tests: `cargo test --manifest-path vendor/librqbit/Cargo.toml --lib mse`.
- Vendored `librqbit-tracker-comms` 9.1.0 as `vendor/librqbit-tracker-comms`
  (Apache-2.0) and pointed the `tracker_comms` dependency at that path. The
  vendored copy adds `TrackerCommsMonitor`, `TrackerAnnounceState` and
  `TrackerStatusSnapshot`: each tracker loop records announce state, last
  attempt/success time, next announce time, interval, seeders, leechers,
  completed count (HTTP when reported), returned peer count and last error.
  Manual reannounce requests wake the tracker loop at once; manual and timer
  announces share the link.
- `ManagedTorrentShared` keeps the torrent's tracker monitor across
  pause/resume. `ManagedTorrent::tracker_statuses()` returns the current
  per-tracker snapshots and `ManagedTorrent::reannounce_trackers(Option<&str>)`
  requests an immediate announce for one tracker or all active trackers.
  `librqbit` re-exports `TrackerAnnounceState` and `TrackerStatusSnapshot`.
- `TorrentStateLive::on_piece_completed` calls
  `tracker_monitor.notify_completed()` when the last selected piece finishes,
  so the tracker loop sends its one-time `completed` announce at once.
- Seeding after completion: a live finished torrent keeps its tracker loops,
  peer adder and upload tasks. In `PeerHandler::on_peer_died`, a failed
  outgoing peer keeps the normal bounded backoff retry when the torrent is
  finished; deliberate disconnects (`Error::Disconnect`,
  `Error::DisconnectWithSource`, for example another full seed) and incoming
  peers are not requeued. New tracker-supplied peers are still queued.

OxidBit exposes the three modes in the UI as **Off**, **On** (prefer
encryption), and **Forced** (require encryption).
