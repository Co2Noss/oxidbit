//! Ignored loopback soak test for repeated engine lifecycles and snapshot
//! consistency. Run on demand:
//!
//! `cargo test -p oxidbit-torrent --locked --test soak -- --ignored --nocapture`
//!
//! The test uses only temporary local files, loopback cap listeners and no
//! trackers, DHT or local discovery. It never changes VPN, firewall or routes.

use std::path::Path;
use std::time::{Duration, Instant};

use librqbit::spawn_utils::BlockingSpawner;
use librqbit::{CreateTorrentOptions, create_torrent};
use oxidbit_torrent::{
    AddOptions, AddSource, TorrentConfig, TorrentManager, TorrentState, TorrentView,
};

const CYCLES: usize = 3;
const TORRENTS_PER_CYCLE: usize = 6;
const SNAPSHOT_ROUNDS: usize = 20;

fn free_loopback_port() -> u16 {
    let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    port
}

fn make_source_files(root: &Path, cycle: usize, index: usize) -> std::path::PathBuf {
    let name = format!("Soak-{cycle:02}-{index:02}");
    let dir = root.join(&name);
    std::fs::create_dir_all(&dir).unwrap();
    let seed = (cycle * 31 + index) as u8;
    let alpha: Vec<u8> = (0..65_536u32)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect();
    let beta: Vec<u8> = (0..32_768u32)
        .map(|i| seed.wrapping_add((i % 239) as u8))
        .collect();
    std::fs::write(dir.join("alpha.bin"), alpha).unwrap();
    std::fs::write(dir.join("beta.bin"), beta).unwrap();
    dir
}

fn compare_core(full: &TorrentView, summary: &TorrentView) {
    assert_eq!(summary.id, full.id);
    assert_eq!(summary.info_hash, full.info_hash);
    assert_eq!(summary.name, full.name);
    assert_eq!(summary.total_bytes, full.total_bytes);
    assert_eq!(summary.downloaded_bytes, full.downloaded_bytes);
    assert_eq!(summary.uploaded_bytes, full.uploaded_bytes);
    assert_eq!(summary.progress, full.progress);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "loopback soak test; run with --ignored --nocapture"]
async fn repeated_engine_cycles_keep_snapshots_consistent() {
    let started = Instant::now();
    let root = tempfile::tempdir().unwrap();
    let seed_root = root.path().join("seed");
    std::fs::create_dir_all(&seed_root).unwrap();
    let spawner = BlockingSpawner::new(1);

    // Build distinct torrents once so every cycle exercises metadata, files,
    // pieces, pause/resume, removal and a fresh manager over the same files.
    let mut torrents = Vec::new();
    for index in 0..TORRENTS_PER_CYCLE {
        let dir = make_source_files(&seed_root, 0, index);
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let created = create_torrent(
            &dir,
            CreateTorrentOptions {
                name: Some(&name),
                trackers: Vec::new(),
                piece_length: Some(16 * 1024),
            },
            &spawner,
        )
        .await
        .unwrap();
        torrents.push((
            name,
            created.as_bytes().unwrap().to_vec(),
            std::fs::metadata(dir.join("alpha.bin")).unwrap().len()
                + std::fs::metadata(dir.join("beta.bin")).unwrap().len(),
        ));
    }

    for cycle in 0..CYCLES {
        let manager = TorrentManager::new(TorrentConfig {
            download_dir: seed_root.clone(),
            state_dir: root.path().join(format!("state-{cycle}")),
            listen_port: free_loopback_port(),
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_peers: Some(20),
            enable_dht: false,
            enable_lsd: false,
            ipv4_only: true,
            blocklist_file: None,
            ..Default::default()
        });
        manager.start().await.unwrap();

        let mut expected_ids = Vec::new();
        for (index, (_name, bytes, _size)) in torrents.iter().enumerate() {
            let added = manager
                .add(
                    AddSource::TorrentBytes(bytes.clone()),
                    AddOptions::default(),
                )
                .await
                .unwrap_or_else(|err| panic!("cycle {cycle} torrent {index}: {err}"));
            assert!(added.was_added, "cycle {cycle}: torrent must be new");
            expected_ids.push(added.id);
        }
        expected_ids.sort_unstable();

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snapshot = manager.snapshot().await;
            let ready = expected_ids.iter().all(|id| {
                snapshot.torrents.iter().any(|torrent| {
                    torrent.id == *id
                        && (torrent.progress >= 1.0 || torrent.state == TorrentState::Seeding)
                })
            });
            if ready {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "cycle {cycle}: torrents did not reach seeding; last snapshot: {:?}",
                snapshot
                    .torrents
                    .iter()
                    .map(|t| (t.id, t.state, t.progress))
                    .collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        let mut full = manager.snapshot().await;
        assert_eq!(full.torrents.len(), TORRENTS_PER_CYCLE);
        for _ in 0..SNAPSHOT_ROUNDS {
            let summary = manager.snapshot_summary().await;
            assert_eq!(summary.torrents.len(), TORRENTS_PER_CYCLE);
            let mut full_ids: Vec<usize> = full.torrents.iter().map(|t| t.id).collect();
            let mut summary_ids: Vec<usize> = summary.torrents.iter().map(|t| t.id).collect();
            full_ids.sort_unstable();
            summary_ids.sort_unstable();
            assert_eq!(summary_ids, expected_ids);
            assert_eq!(full_ids, expected_ids);

            for summary_torrent in &summary.torrents {
                let full_torrent = full
                    .torrents
                    .iter()
                    .find(|t| t.id == summary_torrent.id)
                    .expect("full snapshot must contain every summary torrent");
                compare_core(full_torrent, summary_torrent);
                assert!(
                    summary_torrent.files.is_empty()
                        && summary_torrent.peers_detail.is_empty()
                        && summary_torrent.trackers.is_empty()
                        && summary_torrent.tracker_details.is_empty()
                        && summary_torrent.pieces.is_empty(),
                    "summary must not include heavy detail lists"
                );
                assert_eq!(summary_torrent.piece_size, 0);
                assert_eq!(summary_torrent.total_pieces, 0);
                assert_eq!(summary_torrent.pieces_have, 0);
            }
            for full_torrent in &full.torrents {
                let expected_bytes = torrents
                    .iter()
                    .find(|(name, _, _)| name == &full_torrent.name)
                    .map(|(_, _, size)| *size)
                    .expect("torrent name must match a prepared source");
                assert_eq!(full_torrent.total_bytes, expected_bytes);
                assert_eq!(full_torrent.files.len(), 2);
                assert!(full_torrent.piece_size > 0);
                assert!(full_torrent.total_pieces > 0);
            }
            // The full snapshot may advance while the loop runs; refresh it
            // so the next summary comparison uses a current baseline.
            full = manager.snapshot().await;
        }

        // Pause every torrent, verify stable state, then resume them.
        for id in &expected_ids {
            manager.pause(*id).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        let paused_full = manager.snapshot().await;
        let paused_summary = manager.snapshot_summary().await;
        assert_eq!(paused_full.torrents.len(), TORRENTS_PER_CYCLE);
        assert_eq!(paused_summary.torrents.len(), TORRENTS_PER_CYCLE);
        for id in &expected_ids {
            let full_torrent = paused_full
                .torrents
                .iter()
                .find(|t| t.id == *id)
                .expect("paused torrent must remain in full snapshot");
            let summary_torrent = paused_summary
                .torrents
                .iter()
                .find(|t| t.id == *id)
                .expect("paused torrent must remain in summary snapshot");
            compare_core(full_torrent, summary_torrent);
            assert!(
                matches!(
                    full_torrent.state,
                    TorrentState::Paused | TorrentState::Completed
                ),
                "cycle {cycle}: expected paused/completed, got {:?}",
                full_torrent.state
            );
        }
        for id in &expected_ids {
            manager.resume(*id).await.unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = manager.snapshot_summary().await;
            let all_live = expected_ids.iter().all(|id| {
                snapshot.torrents.iter().any(|torrent| {
                    torrent.id == *id
                        && matches!(
                            torrent.state,
                            TorrentState::Seeding | TorrentState::Downloading | TorrentState::Initializing
                        )
                })
            });
            if all_live {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "cycle {cycle}: torrents did not resume; states: {:?}",
                snapshot
                    .torrents
                    .iter()
                    .map(|t| (t.id, t.state))
                    .collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        // Remove every torrent and confirm no torrent state leaks in the view.
        for id in &expected_ids {
            manager.remove(*id, false).await.unwrap();
        }
        let removed_full = manager.snapshot().await;
        let removed_summary = manager.snapshot_summary().await;
        assert!(removed_full.torrents.is_empty());
        assert!(removed_summary.torrents.is_empty());

        manager.stop().await;
        let stopped_full = manager.snapshot().await;
        let stopped_summary = manager.snapshot_summary().await;
        assert!(!stopped_full.session.running);
        assert!(!stopped_summary.session.running);
        assert!(stopped_full.torrents.is_empty());
        assert!(stopped_summary.torrents.is_empty());

        eprintln!(
            "soak cycle {cycle} complete ({} torrents, {} snapshot rounds, elapsed {:.1}s)",
            TORRENTS_PER_CYCLE,
            SNAPSHOT_ROUNDS,
            started.elapsed().as_secs_f64()
        );
    }

    eprintln!(
        "soak finished: {CYCLES} cycles x {TORRENTS_PER_CYCLE} torrents in {:.1}s",
        started.elapsed().as_secs_f64()
    );
}
