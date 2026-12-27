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

OxidBit exposes the three modes in the UI as **Off**, **On** (prefer
encryption), and **Forced** (require encryption).
