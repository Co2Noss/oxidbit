//! Interactive demo and screenshot harness for the OxidBit UI.
//!
//! Run: `cargo run -p oxidbit-gui --example demo`
//! Shots:
//!   `cargo run -p oxidbit-gui --example demo -- --screenshot out.png`
//!   `OXIDBIT_DEMO_VIEW=vpn cargo run -p oxidbit-gui --example demo -- --screenshot vpn.png`
//!   `cargo run -p oxidbit-gui --example demo -- --screenshot-all .tmp/shots`
//! Views: `OXIDBIT_DEMO_VIEW=transfers|vpn|peerblock|trackers|settings|add`.

use eframe::egui;
use oxidbit_gui::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};

const MIB: f64 = 1_048_576.0;
const GIB: f64 = 1_073_741_824.0;

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn mibps(v: f64) -> u64 {
    (v * MIB) as u64
}

fn gib(v: f64) -> u64 {
    (v * GIB) as u64
}

fn fake_hash(seed: u64) -> String {
    let mut x = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(0x1234_5678_9ABC_DEF0);
    let mut out = String::with_capacity(40);
    for _ in 0..40 {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let nibble = ((x >> 33) & 0xF) as u32;
        out.push(char::from_digit(nibble, 16).unwrap_or('0'));
    }
    out
}

fn base_trackers() -> Vec<String> {
    vec![
        "udp://tracker.opentrackr.org:1337/announce".to_owned(),
        "udp://open.stealth.si:80/announce".to_owned(),
        "udp://tracker.torrent.eu.org:451/announce".to_owned(),
        "udp://exodus.desync.com:6969/announce".to_owned(),
        "udp://tracker.openbittorrent.com:6969/announce".to_owned(),
        "https://tracker.torrent.eu.org:443/announce".to_owned(),
        "https://tracker.opentrackr.org:443/announce".to_owned(),
        "http://tracker.openbittorrent.com:80/announce".to_owned(),
        "https://opentracker.i2p.rocks:443/announce".to_owned(),
        "udp://open.demonii.com:1337/announce".to_owned(),
        "udp://tracker.dler.org:6969/announce".to_owned(),
        "https://tracker2.ctix.cn:443/announce".to_owned(),
    ]
}

fn make_pieces(total: usize, progress: f32, seed: u64) -> Vec<u8> {
    let total = total.max(1);
    let mut pieces = vec![0u8; total];
    let have = (((total as f32) * progress.clamp(0.0, 1.0)).round() as usize).min(total);
    // Deterministic Fisher–Yates shuffle so any progress (including 100%) is O(n) and safe.
    let mut order: Vec<usize> = (0..total).collect();
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_5A5A_1234_5678;
    for i in (1..total).rev() {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let j = ((state >> 33) as usize) % (i + 1);
        order.swap(i, j);
    }
    for &pos in order.iter().take(have) {
        pieces[pos] = 1;
    }
    pieces
}

fn idle_tracker(url: &str) -> TrackerUi {
    TrackerUi {
        url: url.to_owned(),
        status: TrackerStatusUi::Idle,
        last_attempt_unix: None,
        last_success_unix: None,
        next_announce_unix: None,
        interval_secs: None,
        seeds: None,
        peers: None,
        downloaded: None,
        peers_returned: None,
        last_error: None,
    }
}

/// Curated tracker rows for the default selected torrent (Ubuntu, id 7).
/// Three working trackers, one HTTP error and one announce in progress.
fn sample_ubuntu_trackers(now: u64) -> (Vec<String>, Vec<TrackerUi>) {
    let rows = vec![
        TrackerUi {
            url: "udp://tracker.opentrackr.org:1337/announce".into(),
            status: TrackerStatusUi::Working,
            last_attempt_unix: Some(now.saturating_sub(180)),
            last_success_unix: Some(now.saturating_sub(180)),
            next_announce_unix: Some(now + 1_620),
            interval_secs: Some(1_800),
            seeds: Some(128),
            peers: Some(42),
            downloaded: Some(184_320),
            peers_returned: Some(50),
            last_error: None,
        },
        TrackerUi {
            url: "udp://open.stealth.si:80/announce".into(),
            status: TrackerStatusUi::Working,
            last_attempt_unix: Some(now.saturating_sub(90)),
            last_success_unix: Some(now.saturating_sub(90)),
            next_announce_unix: Some(now + 810),
            interval_secs: Some(900),
            seeds: Some(64),
            peers: Some(18),
            downloaded: Some(92_441),
            peers_returned: Some(40),
            last_error: None,
        },
        TrackerUi {
            url: "https://tracker.torrent.eu.org:443/announce".into(),
            status: TrackerStatusUi::Working,
            last_attempt_unix: Some(now.saturating_sub(420)),
            last_success_unix: Some(now.saturating_sub(420)),
            next_announce_unix: Some(now + 1_380),
            interval_secs: Some(1_800),
            seeds: Some(37),
            peers: Some(11),
            downloaded: Some(51_208),
            peers_returned: Some(30),
            last_error: None,
        },
        TrackerUi {
            url: "http://tracker.openbittorrent.com:80/announce".into(),
            status: TrackerStatusUi::Error,
            last_attempt_unix: Some(now.saturating_sub(5)),
            last_success_unix: None,
            next_announce_unix: Some(now + 45),
            interval_secs: None,
            seeds: None,
            peers: None,
            downloaded: None,
            peers_returned: None,
            last_error: Some("HTTP 503 Service Unavailable".into()),
        },
        TrackerUi {
            url: "udp://exodus.desync.com:6969/announce".into(),
            status: TrackerStatusUi::Announcing,
            last_attempt_unix: Some(now.saturating_sub(2)),
            last_success_unix: None,
            next_announce_unix: None,
            interval_secs: None,
            seeds: None,
            peers: None,
            downloaded: None,
            peers_returned: None,
            last_error: None,
        },
    ];
    (rows.iter().map(|row| row.url.clone()).collect(), rows)
}

/// Deterministic tracker status rows for the other demo torrents.
fn sample_tracker_details(
    id: usize,
    state: TorrentStateUi,
    trackers: &[String],
    now: u64,
) -> Vec<TrackerUi> {
    if matches!(state, TorrentStateUi::Paused | TorrentStateUi::Completed) {
        return trackers.iter().map(|url| idle_tracker(url)).collect();
    }
    let base_seeds = 24 + ((id as u32 * 37) % 110);
    let base_peers = 8 + ((id as u32 * 13) % 40);
    trackers
        .iter()
        .enumerate()
        .map(|(i, url)| {
            // One failed tracker on every second active torrent; all others work.
            if i == 2 && id % 2 == 0 {
                let last_success = now.saturating_sub(1_920);
                return TrackerUi {
                    url: url.clone(),
                    status: TrackerStatusUi::Error,
                    last_attempt_unix: Some(now.saturating_sub(8)),
                    last_success_unix: Some(last_success),
                    next_announce_unix: Some(now + 40),
                    interval_secs: Some(1_800),
                    seeds: Some(base_seeds / 2),
                    peers: Some(base_peers / 2),
                    downloaded: Some(18_400 + id as u64 * 211),
                    peers_returned: Some(12),
                    last_error: Some(if url.starts_with("http") {
                        "HTTP 503 Service Unavailable".into()
                    } else {
                        "UDP announce failed: request timed out".into()
                    }),
                };
            }
            let elapsed = 45 + (i as u64 * 23) % 120;
            let interval: u64 = if i % 2 == 0 { 1_800 } else { 900 };
            let seeds = base_seeds + i as u32 * 7;
            let peers = base_peers + i as u32 * 3;
            TrackerUi {
                url: url.clone(),
                status: TrackerStatusUi::Working,
                last_attempt_unix: Some(now.saturating_sub(elapsed)),
                last_success_unix: Some(now.saturating_sub(elapsed)),
                next_announce_unix: Some(now + interval.saturating_sub(elapsed)),
                interval_secs: Some(interval),
                seeds: Some(seeds),
                peers: Some(peers),
                downloaded: Some(24_000 + id as u64 * 733 + i as u64 * 97),
                peers_returned: Some(peers + 6 + i as u32),
                last_error: None,
            }
        })
        .collect()
}

fn sample_peers() -> Vec<PeerUi> {
    vec![
        PeerUi {
            address: "185.125.190.59:51413".into(),
            client: Some("qBittorrent 5.1.2".into()),
            country: Some(PeerCountryUi {
                code: "GB".into(),
                name: "United Kingdom".into(),
            }),
            download_bps: mibps(4.8),
            upload_bps: mibps(0.9),
            downloaded: 512 * 1024 * 1024,
            uploaded: 148 * 1024 * 1024,
            progress: Some(0.74),
            is_seed: Some(false),
        },
        PeerUi {
            address: "1.1.1.1:6881".into(),
            client: Some("Transmission 4.1.0".into()),
            country: Some(PeerCountryUi {
                code: "AU".into(),
                name: "Australia".into(),
            }),
            download_bps: mibps(8.2),
            upload_bps: mibps(1.1),
            downloaded: 890 * 1024 * 1024,
            uploaded: 210 * 1024 * 1024,
            progress: Some(0.52),
            is_seed: Some(false),
        },
        PeerUi {
            address: "151.101.1.69:51413".into(),
            client: Some("libtorrent 2.0.11".into()),
            country: Some(PeerCountryUi {
                code: "CA".into(),
                name: "Canada".into(),
            }),
            download_bps: mibps(6.5),
            upload_bps: mibps(0.4),
            downloaded: 1_240 * 1024 * 1024,
            uploaded: 96 * 1024 * 1024,
            progress: Some(1.0),
            is_seed: Some(true),
        },
        PeerUi {
            address: "94.140.14.14:49160".into(),
            client: Some("OxidBit 0.1.0".into()),
            country: Some(PeerCountryUi {
                code: "CY".into(),
                name: "Cyprus".into(),
            }),
            download_bps: mibps(3.2),
            upload_bps: mibps(0.2),
            downloaded: 305 * 1024 * 1024,
            uploaded: 41 * 1024 * 1024,
            progress: Some(0.88),
            is_seed: Some(false),
        },
        PeerUi {
            address: "192.0.2.88:52114".into(),
            client: Some("rqbit 9.1.0".into()),
            country: None,
            download_bps: mibps(5.4),
            upload_bps: mibps(0.0),
            downloaded: 465 * 1024 * 1024,
            uploaded: 12 * 1024 * 1024,
            progress: Some(0.31),
            is_seed: Some(false),
        },
        PeerUi {
            address: "45.83.220.17:56881".into(),
            client: Some("Deluge 2.2.0".into()),
            country: Some(PeerCountryUi {
                code: "SE".into(),
                name: "Sweden".into(),
            }),
            download_bps: mibps(0.0),
            upload_bps: mibps(0.0),
            downloaded: 208 * 1024 * 1024,
            uploaded: 33 * 1024 * 1024,
            progress: Some(1.0),
            is_seed: Some(true),
        },
        PeerUi {
            address: "37.120.198.4:51413".into(),
            client: Some("qBittorrent 4.6.7".into()),
            country: Some(PeerCountryUi {
                code: "GB".into(),
                name: "United Kingdom".into(),
            }),
            download_bps: mibps(0.4),
            upload_bps: mibps(0.0),
            downloaded: 64 * 1024 * 1024,
            uploaded: 4 * 1024 * 1024,
            progress: Some(0.06),
            is_seed: Some(false),
        },
        PeerUi {
            address: "104.28.219.61:6889".into(),
            client: None,
            country: Some(PeerCountryUi {
                code: "US".into(),
                name: "United States".into(),
            }),
            download_bps: mibps(0.0),
            upload_bps: mibps(0.0),
            downloaded: 18 * 1024 * 1024,
            uploaded: 0,
            progress: None,
            is_seed: None,
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn torrent(
    id: usize,
    name: &str,
    category: CategoryUi,
    state: TorrentStateUi,
    total_bytes: u64,
    progress: f32,
    seeds: u32,
    peers: u32,
    down_mib: f64,
    up_mib: f64,
    eta_secs: Option<u64>,
    ratio: f64,
    save_path: &str,
    piece_size: u64,
    added_secs_ago: u64,
    files: Vec<(&str, u64)>,
    info_hash_override: Option<&str>,
) -> TorrentUi {
    let now = now_unix();
    let total_pieces = ((total_bytes as f64 / piece_size as f64).ceil() as u32).max(1);
    let downloaded = if state == TorrentStateUi::Seeding || state == TorrentStateUi::Completed {
        total_bytes
    } else {
        (total_bytes as f64 * progress as f64) as u64
    };
    let uploaded = (downloaded as f64 * ratio).round() as u64;
    let sampled = total_pieces.min(1500) as usize;
    let pieces = make_pieces(sampled, progress, id as u64 + 9);
    let pieces_have = ((total_pieces as f32) * progress.clamp(0.0, 1.0)).round() as u32;
    let (trackers, tracker_details) = if id == 7 {
        sample_ubuntu_trackers(now)
    } else {
        let trackers: Vec<String> = base_trackers().into_iter().take(8 + (id % 3)).collect();
        let details = sample_tracker_details(id, state, &trackers, now);
        (trackers, details)
    };
    TorrentUi {
        id,
        info_hash: info_hash_override
            .map(str::to_owned)
            .unwrap_or_else(|| fake_hash(id as u64 + 11)),
        name: name.to_owned(),
        category,
        state,
        total_bytes,
        downloaded_bytes: downloaded,
        uploaded_bytes: uploaded,
        progress,
        download_bps: mibps(down_mib),
        upload_bps: mibps(up_mib),
        seeds,
        peers,
        eta_secs,
        ratio,
        save_path: save_path.to_owned(),
        piece_size,
        total_pieces,
        pieces_have,
        trackers,
        tracker_details,
        files: files
            .into_iter()
            .enumerate()
            .map(|(i, (n, l))| FileUi {
                index: i,
                name: n.to_owned(),
                length: l,
                included: true,
                priority: FilePriorityUi::Normal,
            })
            .collect(),
        self_peer: Some(PeerUi {
            address: "186.247.175.112:51413".into(),
            client: Some(format!("OxidBit {}", env!("CARGO_PKG_VERSION"))),
            country: Some(PeerCountryUi {
                code: "BR".into(),
                name: "Brazil".into(),
            }),
            download_bps: mibps(down_mib),
            upload_bps: mibps(up_mib),
            downloaded,
            uploaded,
            progress: Some(progress.clamp(0.0, 1.0)),
            is_seed: None,
        }),
        peers_detail: if id == 7 {
            sample_peers()
        } else {
            sample_peers().into_iter().take(3 + id % 4).collect()
        },
        pieces,
        error: None,
        added_unix: now.saturating_sub(added_secs_ago),
        sequential: id == 7,
        label: if id == 7 {
            "Work".into()
        } else if id % 4 == 0 {
            "Archive".into()
        } else {
            String::new()
        },
    }
}

fn sample_history() -> Vec<SpeedPoint> {
    let mut pts = Vec::with_capacity(96);
    for i in 0..96 {
        let t = i as f64;
        let down = 132.0
            + 7.5 * (t * 0.31).sin()
            + 4.8 * (t * 0.71 + 1.3).sin()
            + 2.6 * (t * 1.57 + 0.4).sin();
        let up = 36.8
            + 2.8 * (t * 0.27 + 0.9).sin()
            + 1.7 * (t * 0.65 + 2.1).sin()
            + 1.2 * (t * 1.31).sin();
        pts.push(SpeedPoint {
            down_bps: mibps(down.max(12.0)),
            up_bps: mibps(up.max(4.0)),
        });
    }
    // End on the live demo rates.
    pts.push(SpeedPoint {
        down_bps: mibps(136.3),
        up_bps: mibps(37.8),
    });
    pts
}

fn sample_trackers() -> TrackersUi {
    let now = now_unix();
    let src = |id: &str, name: &str, url: &str, enabled: bool, count: usize, status: &str| {
        TrackerSourceUi {
            id: id.to_owned(),
            name: name.to_owned(),
            url: url.to_owned(),
            enabled,
            builtin: true,
            tracker_count: count,
            status: status.to_owned(),
            last_updated_unix: if enabled {
                Some(now.saturating_sub(130))
            } else {
                None
            },
        }
    };
    TrackersUi {
        sources: vec![
            src(
                "ngosang-best",
                "ngosang/trackerslist — best",
                "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt",
                true,
                16,
                "OK",
            ),
            src(
                "ngosang-all",
                "ngosang/trackerslist — all",
                "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all.txt",
                true,
                62,
                "OK",
            ),
            src(
                "ngosang-udp",
                "ngosang/trackerslist — UDP",
                "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_udp.txt",
                true,
                35,
                "OK",
            ),
            src(
                "ngosang-http",
                "ngosang/trackerslist — HTTP",
                "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_http.txt",
                false,
                0,
                "Not fetched",
            ),
            src(
                "xiu2-best",
                "XIU2/TrackersListCollection — best",
                "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/best.txt",
                true,
                20,
                "OK",
            ),
            src(
                "xiu2-all",
                "XIU2/TrackersListCollection — all",
                "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/all.txt",
                true,
                84,
                "OK",
            ),
            src(
                "xiu2-http",
                "XIU2/TrackersListCollection — http",
                "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/http.txt",
                false,
                0,
                "Not fetched",
            ),
        ],
        total_trackers: 182,
        host_counts: vec![
            HostCountUi {
                host: "tracker.opentrackr.org".into(),
                count: 4,
            },
            HostCountUi {
                host: "tracker.torrent.eu.org".into(),
                count: 3,
            },
            HostCountUi {
                host: "open.stealth.si".into(),
                count: 2,
            },
            HostCountUi {
                host: "exodus.desync.com".into(),
                count: 2,
            },
            HostCountUi {
                host: "tracker.openbittorrent.com".into(),
                count: 1,
            },
            HostCountUi {
                host: "opentracker.i2p.rocks".into(),
                count: 1,
            },
            HostCountUi {
                host: "tracker.dler.org".into(),
                count: 1,
            },
            HostCountUi {
                host: "open.demonii.com".into(),
                count: 1,
            },
        ],
        last_refresh_unix: Some(now.saturating_sub(130)),
        refreshing: false,
        next_refresh_unix: Some(now + 4 * 3600 + 2 * 60),
        auto_refresh_hours: 6,
    }
}

fn sample_peerblock() -> PeerBlockUi {
    let now = now_unix();
    let src = |id: &str,
               name: &str,
               url: &str,
               link: Option<&str>,
               enabled: bool,
               kind: &str,
               ranges: usize,
               entries: usize,
               updated: bool| BlockSourceUi {
        id: id.to_owned(),
        name: name.to_owned(),
        url: url.to_owned(),
        link: link.map(str::to_owned),
        enabled,
        builtin: true,
        kind: kind.to_owned(),
        range_count: ranges,
        entry_count: entries,
        status: if enabled {
            "OK".to_owned()
        } else {
            "Not fetched".to_owned()
        },
        last_updated_unix: if updated {
            Some(now.saturating_sub(7200))
        } else {
            None
        },
    };
    PeerBlockUi {
        enabled: true,
        engine_active: true,
        merged_ranges: 874_213,
        total_entries: 1_208_474,
        merged_bytes: 21_384_112,
        sources: vec![
            src(
                "oxidbit-reserved",
                "OxidBit Reserved & Bogon (generated)",
                "Bundled with OxidBit · generated by scripts/generate-bogon-list.ps1",
                None,
                true,
                "Bundled",
                29,
                29,
                false,
            ),
            src(
                "naunter",
                "Naunter / BT_BlockLists — all P2P",
                "https://raw.githubusercontent.com/Naunter/BT_BlockLists/master/bt_blocklists.gz",
                Some("https://github.com/Naunter/BT_BlockLists"),
                true,
                "Built-in",
                431_204,
                690_515,
                true,
            ),
            src(
                "robertoschiavone",
                "robertoschiavone / blocklist — I-Blocklist P2P merge",
                "https://github.com/robertoschiavone/blocklist/releases/download/latest/blocklist.p2p",
                Some("https://github.com/robertoschiavone/blocklist"),
                true,
                "Built-in",
                483_562,
                516_730,
                true,
            ),
            src(
                "colindean",
                "colindean / transmission-blocklist — level 1, huge",
                "https://github.com/colindean/transmission-blocklist/releases/latest/download/blocklist.gz",
                Some("https://github.com/colindean/transmission-blocklist"),
                false,
                "Built-in",
                0,
                0,
                false,
            ),
            src(
                "f1lby-unassigned",
                "f1lby / p2pblocklists — UNASSIGNED ranges",
                "https://raw.githubusercontent.com/f1lby/p2pblocklists/main/UNASSIGNED.p2p",
                Some("https://github.com/f1lby/p2pblocklists"),
                false,
                "Built-in",
                0,
                0,
                false,
            ),
            BlockSourceUi {
                id: "local-1".to_owned(),
                name: "my-blocklist.p2p".to_owned(),
                url: "D:\\Blocklists\\my-blocklist.p2p".to_owned(),
                link: None,
                enabled: true,
                builtin: false,
                kind: "Local file".to_owned(),
                range_count: 1_190,
                entry_count: 1_200,
                status: "OK".to_owned(),
                last_updated_unix: Some(now.saturating_sub(86_400)),
            },
        ],
        blocked_incoming: 412,
        blocked_outgoing: 97,
        last_refresh_unix: Some(now.saturating_sub(7_200)),
        next_refresh_unix: Some(now + 22 * 3600),
        auto_refresh_hours: 24,
        refreshing: false,
        test_ip: Some("203.0.113.5".to_owned()),
        test_blocked: Some(true),
        test_sources: vec!["OxidBit Reserved & Bogon (generated)".to_owned()],
    }
}

/// Demo version newer than the running crate version, even after a release
/// bumps the minor version (for example 0.1.0 -> 0.2.0, 0.2.0 -> 0.3.0).
fn next_minor_version(current: &str) -> String {
    let raw = current.trim().trim_start_matches(['v', 'V']);
    let mut parts = raw.split('.');
    let major = parts.next().and_then(|part| part.parse::<u64>().ok());
    let minor = parts.next().and_then(|part| part.parse::<u64>().ok());
    match (major, minor) {
        (Some(major), Some(minor)) => format!("{}.{}.0", major, minor.saturating_add(1)),
        _ => env!("CARGO_PKG_VERSION").to_owned(),
    }
}

fn sample_update(now: u64) -> UpdateUi {
    let current = env!("CARGO_PKG_VERSION").to_owned();
    let latest = next_minor_version(&current);
    let mut update = UpdateUi {
        current_version: current.clone(),
        status: UpdateStatusUi::Available,
        latest_version: Some(latest.clone()),
        release_url: Some(format!(
            "https://github.com/Co2Noss/oxidbit/releases/tag/v{latest}"
        )),
        notes: "In this release:\n- Updates come from GitHub Releases.\n- New Windows installer with Start Menu and desktop shortcuts.\n- Custom title bar with minimize, maximize and close buttons.\n- Only one copy of OxidBit can run at a time.\n- Country flags and your own client row in Peers.".to_owned(),
        published_at: Some("2026-12-27T00:00:00Z".to_owned()),
        asset_name: Some(format!("OxidBit-Setup-{latest}.exe")),
        asset_size: Some(18_500_000),
        downloaded_bytes: 0,
        progress: 0.0,
        error: None,
        last_checked_unix: Some(now.saturating_sub(120)),
        installer_ready: false,
        exit_requested: false,
    };
    match std::env::var("OXIDBIT_DEMO_UPDATE")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "ready" => {
            update.status = UpdateStatusUi::ReadyToInstall;
            update.installer_ready = true;
            update.downloaded_bytes = 18_500_000;
            update.progress = 1.0;
        }
        "downloading" => {
            update.status = UpdateStatusUi::Downloading;
            update.downloaded_bytes = 7_400_000;
            update.progress = 7_400_000.0 / 18_500_000.0;
        }
        "uptodate" => {
            update.status = UpdateStatusUi::UpToDate;
            update.latest_version = Some(current);
            update.release_url =
                Some("https://github.com/Co2Noss/oxidbit/releases/latest".to_owned());
            update.notes.clear();
            update.asset_name = None;
            update.asset_size = None;
        }
        "error" => {
            update.status = UpdateStatusUi::Error;
            update.error = Some(
                "Could not download update from GitHub: connection timed out.".to_owned(),
            );
        }
        "idle" => {
            update.status = UpdateStatusUi::Idle;
            update.latest_version = None;
            update.release_url = None;
            update.notes.clear();
            update.asset_name = None;
            update.asset_size = None;
            update.last_checked_unix = None;
        }
        "installing" => {
            update.status = UpdateStatusUi::Installing;
            update.installer_ready = true;
            update.downloaded_bytes = 18_500_000;
            update.progress = 1.0;
        }
        _ => {}
    }
    update
}

fn demo_model() -> UiModel {
    let now = now_unix();
    let mut torrents = vec![
        torrent(
            1,
            "Arch Linux 2026.12.01 x86_64 ISO",
            CategoryUi::Software,
            TorrentStateUi::Seeding,
            gib(1.13),
            1.0,
            960,
            51,
            0.0,
            10.0,
            None,
            5.02,
            "D:\\ISOs\\Linux\\Arch",
            2 * 1024 * 1024,
            2 * 86_400 + 3_600,
            vec![
                ("archlinux-2026.12.01-x86_64.iso", gib(1.13)),
                ("sha256sums.txt", 1_904),
            ],
            None,
        ),
        torrent(
            2,
            "Big Buck Bunny 4K 60fps (Open Movie)",
            CategoryUi::Media,
            TorrentStateUi::Downloading,
            (848.77 * MIB as f64) as u64,
            0.927,
            540,
            77,
            22.8,
            2.4,
            Some(2),
            0.76,
            "D:\\Media\\Big Buck Bunny 4K",
            4 * 1024 * 1024,
            2_400,
            vec![
                ("Big.Buck.Bunny.4K.60fps.mkv", (848.4 * MIB as f64) as u64),
                ("Big.Buck.Bunny.4K.60fps.srt", 112_420),
            ],
            None,
        ),
        torrent(
            3,
            "Blender 4.3 Source & Demo Assets",
            CategoryUi::Software,
            TorrentStateUi::Downloading,
            gib(4.49),
            0.436,
            215,
            68,
            39.2,
            4.7,
            Some(66),
            0.19,
            "D:\\Software\\Blender 4.3",
            4 * 1024 * 1024,
            5_100,
            vec![
                ("blender-4.3-source.tar.xz", gib(2.86)),
                ("blender-4.3-demo-assets.zip", gib(1.63)),
            ],
            None,
        ),
        torrent(
            4,
            "Debian 13.0 Trixie Netinst (amd64)",
            CategoryUi::Software,
            TorrentStateUi::Seeding,
            (677.11 * MIB as f64) as u64,
            1.0,
            1420,
            39,
            0.0,
            6.4,
            None,
            3.84,
            "D:\\ISOs\\Linux\\Debian",
            512 * 1024,
            86_400 + 14_000,
            vec![
                (
                    "debian-13.0.0-amd64-netinst.iso",
                    (677.0 * MIB as f64) as u64,
                ),
                ("SHA256SUMS", 2_144),
            ],
            None,
        ),
        torrent(
            5,
            "Fedora Workstation 43 Live x86_64",
            CategoryUi::Software,
            TorrentStateUi::Completed,
            gib(2.44),
            1.0,
            618,
            12,
            0.0,
            0.0,
            None,
            1.48,
            "D:\\ISOs\\Linux\\Fedora",
            2 * 1024 * 1024,
            3 * 86_400 + 7_200,
            vec![
                ("Fedora-Workstation-Live-43-1.6.x86_64.iso", gib(2.44)),
                ("Fedora-Workstation-43-1.6-x86_64-CHECKSUM", 3_620),
            ],
            None,
        ),
        torrent(
            6,
            "Rust Toolchain 1.88 Offline Archive (Win64)",
            CategoryUi::Software,
            TorrentStateUi::Seeding,
            gib(1.81),
            1.0,
            312,
            22,
            0.0,
            3.1,
            None,
            2.15,
            "D:\\Software\\Rust 1.88",
            2 * 1024 * 1024,
            11 * 86_400 + 5_000,
            vec![
                (
                    "rust-1.88.0-x86_64-pc-windows-msvc-offline.tar.xz",
                    gib(1.81),
                ),
                ("SHA256SUMS", 1_120),
            ],
            None,
        ),
        torrent(
            7,
            "Ubuntu 26.04.1 LTS Desktop (amd64).iso",
            CategoryUi::Software,
            TorrentStateUi::Downloading,
            gib(5.76),
            0.768,
            842,
            194,
            74.3,
            11.1,
            Some(19),
            0.42,
            "D:\\ISOs\\Linux",
            4 * 1024 * 1024,
            14 * 60 + 22,
            vec![
                ("ubuntu-26.04.1-desktop-amd64.iso", 6_180_000_000),
                ("SHA256SUMS", 1_250),
                ("SHA256SUMS.gpg", 833),
                ("README.txt", 4_096),
            ],
            Some("c3b0c44298fc1c149afbf4c8996fb92427ae41e4"),
        ),
        torrent(
            8,
            "Wikimedia English Wikipedia (no-pic) ZIM Dump",
            CategoryUi::Media,
            TorrentStateUi::Paused,
            gib(52.53),
            0.285,
            88,
            14,
            0.0,
            0.0,
            None,
            0.11,
            "D:\\Media\\Wikipedia ZIM",
            8 * 1024 * 1024,
            6 * 3_600 + 2_100,
            vec![("wikipedia_en_all_nopic_2026-11.zim", gib(52.53))],
            None,
        ),
    ];

    // Match the mockup exactly for the selected Ubuntu torrent.
    if let Some(u) = torrents.iter_mut().find(|t| t.id == 7) {
        let piece_size = 4u64 * 1024 * 1024;
        u.total_bytes = gib(5.76);
        u.progress = 0.768;
        u.downloaded_bytes = gib(4.37);
        u.uploaded_bytes = gib(1.85);
        u.ratio = 0.42;
        u.total_pieces = 1474;
        u.pieces_have = 1132;
        u.pieces = make_pieces(1474, 1132.0 / 1474.0, 7);
        u.piece_size = piece_size;
        u.download_bps = mibps(74.3);
        u.upload_bps = mibps(11.1);
        u.eta_secs = Some(19);
        u.added_unix = now.saturating_sub(14 * 60 + 22);
    }

    let mut checks = vec![
        VpnCheckUi {
            label: "NordVPN adapter is up".into(),
            ok: Some(true),
            detail: "NordLynx Tunnel · 100.127.215.139 · interface metric 5".into(),
        },
        VpnCheckUi {
            label: "Default route uses the VPN".into(),
            ok: Some(true),
            detail: "0.0.0.0/0 → 100.64.0.1 via NordLynx (effective metric 6 vs Ethernet 20)"
                .into(),
        },
        VpnCheckUi {
            label: "DNS is set on the VPN adapter".into(),
            ok: Some(true),
            detail: "Resolver 100.127.215.139 is bound to NordLynx".into(),
        },
        VpnCheckUi {
            label: "Exit IP sources agree".into(),
            ok: Some(true),
            detail: "3 of 3 sources returned 186.247.175.112".into(),
        },
        VpnCheckUi {
            label: "Exit network belongs to NordVPN".into(),
            ok: Some(true),
            detail: "PacketHub S.A. (AS147049) is a NordVPN exit network".into(),
        },
        VpnCheckUi {
            label: "Exit differs from your direct connection".into(),
            ok: Some(true),
            detail: "Saved direct baseline 73.187.11.109 → exit 186.247.175.112".into(),
        },
    ];
    let mut vpn = VpnUi {
        mode: VpnModeUi::NordApp,
        gate_open: true,
        checking: false,
        adapter_name: Some("NordLynx".into()),
        adapter_ip: Some("100.127.215.139".into()),
        default_route_via_vpn: true,
        exit_ip: Some("186.247.175.112".into()),
        exit_org: Some("PacketHub S.A.".into()),
        exit_country: Some("United States".into()),
        exit_asn: Some("AS147049".into()),
        wireguard_connected: false,
        wireguard_busy: false,
        wireguard_config_path: None,
        wireguard_summary: None,
        last_checked_unix: Some(now.saturating_sub(3)),
        checks: checks.clone(),
        blockers: Vec::new(),
        leak_guard_armed: true,
        nord_app_installed: true,
        is_admin: true,
        external_ip: Some("186.247.175.112".into()),
        external_ip_source: ExternalIpSourceUi::Vpn,
    };
    let mut torrents_out = torrents;
    let mut running = true;
    let mut settings = SettingsUi {
        download_dir: "D:\\ISOs\\Linux".into(),
        listen_port: 51413,
        download_limit_kib: 0,
        upload_limit_kib: 0,
        max_peers_per_torrent: 0,
        dht_enabled: true,
        lsd_enabled: true,
        ipv4_only: true,
        tracker_refresh_hours: 6,
        peer_encryption: PeerEncryptionUi::On,
        start_minimized: false,
        minimize_to_tray: true,
        close_to_tray: true,
        show_tray_icon: true,
        start_with_windows: false,
        magnet_handler_registered: true,
        show_external_ip: true,
        show_health_column: false,
        notify_on_completion: true,
        pex_enabled: true,
        move_completed_enabled: false,
        move_completed_dir: "D:\\Completed".into(),
        extract_completed_enabled: true,
        language: LanguageUi::English,
        ..SettingsUi::default()
    };

    if std::env::var("OXIDBIT_DEMO_VPN")
        .map(|v| v.eq_ignore_ascii_case("closed"))
        .unwrap_or(false)
    {
        vpn.gate_open = false;
        vpn.checking = false;
        vpn.adapter_name = None;
        vpn.adapter_ip = None;
        vpn.default_route_via_vpn = false;
        vpn.exit_ip = None;
        vpn.external_ip = Some("73.187.11.109".into());
        vpn.external_ip_source = ExternalIpSourceUi::Direct;
        vpn.exit_org = None;
        vpn.exit_country = None;
        vpn.exit_asn = None;
        vpn.wireguard_connected = false;
        vpn.leak_guard_armed = true;
        vpn.last_checked_unix = Some(now.saturating_sub(6));
        vpn.checks = vec![
            VpnCheckUi {
                label: "NordVPN adapter is up".into(),
                ok: Some(false),
                detail: "No NordLynx, OpenVPN DCO, or TAP adapter is active".into(),
            },
            VpnCheckUi {
                label: "Default route uses the VPN".into(),
                ok: Some(false),
                detail: "0.0.0.0/0 currently leaves through Ethernet (10.0.0.1)".into(),
            },
            VpnCheckUi {
                label: "DNS is set on the VPN adapter".into(),
                ok: None,
                detail: "Waiting for a VPN adapter".into(),
            },
            VpnCheckUi {
                label: "Exit IP sources agree".into(),
                ok: Some(false),
                detail: "Public exit is 73.187.11.109 (AS7922 Comcast Cable)".into(),
            },
            VpnCheckUi {
                label: "Exit network belongs to NordVPN".into(),
                ok: Some(false),
                detail: "Comcast Cable is not a NordVPN network".into(),
            },
            VpnCheckUi {
                label: "Exit differs from your direct connection".into(),
                ok: Some(true),
                detail: "Matches the saved direct baseline 73.187.11.109".into(),
            },
        ];
        vpn.blockers = vec![
            "No active NordVPN adapter was found.".into(),
            "The default IPv4 route leaves through Ethernet, not a VPN adapter.".into(),
            "The public exit IP 73.187.11.109 belongs to Comcast Cable (AS7922), not NordVPN."
                .into(),
        ];
        torrents_out.clear();
        running = false;
        settings.listen_port = 51413;
    }
    if std::env::var("OXIDBIT_DEMO_EMPTY").is_ok() {
        torrents_out.clear();
        running = false;
        vpn.gate_open = false;
        vpn.checking = false;
        vpn.adapter_name = None;
        vpn.adapter_ip = None;
        vpn.exit_ip = None;
        vpn.exit_org = None;
        vpn.exit_country = None;
        vpn.exit_asn = None;
        vpn.wireguard_connected = false;
        vpn.leak_guard_armed = false;
        vpn.external_ip = None;
        vpn.external_ip_source = ExternalIpSourceUi::Unknown;
    }
    checks.clear();

    let mut notices = Vec::new();
    if std::env::var("OXIDBIT_DEMO_TOASTS").is_ok() {
        notices.push(NoticeUi {
            id: 1,
            level: NoticeLevel::Info,
            message: "VPN gate verified — engine running on NordLynx.".into(),
        });
        notices.push(NoticeUi {
            id: 2,
            level: NoticeLevel::Success,
            message: "Tracker lists refreshed: 182 trackers from 5 GitHub sources.".into(),
        });
    }

    let dht_nodes = if running { 489 } else { 0 };
    let mut peerblock = sample_peerblock();
    if !running {
        peerblock.engine_active = false;
        peerblock.blocked_incoming = 0;
        peerblock.blocked_outgoing = 0;
    }
    UiModel {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        vpn,
        torrents: torrents_out,
        pending: Vec::new(),
        session: SessionUi {
            engine_running: running,
            download_bps: if running { mibps(136.3) } else { 0 },
            upload_bps: if running { mibps(37.8) } else { 0 },
            total_downloaded: gib(68.2),
            total_uploaded: gib(112.6),
            dht_nodes,
            listen_port: 51413,
            workers: 16,
            cpu_percent: 1.4,
            ram_mb: 23.8,
            disk_mb_s: 148.0,
            port_forwarding: "Not available on NordVPN (shared IP)".into(),
            listen_status: if running {
                "Listening".into()
            } else {
                "Stopped".into()
            },
        },
        speed_history: sample_history(),
        trackers: sample_trackers(),
        peerblock,
        settings,
        platform: PlatformUi {
            is_admin: true,
            magnet_handler_registered: true,
            torrent_handler_registered: true,
        },
        update: sample_update(now),
        notices,
        settings_rev: 1,
    }
}

// ---------------------------------------------------------------------------
// Screenshot runner
// ---------------------------------------------------------------------------

struct Shot {
    view: String,
    path: PathBuf,
}

struct ShotResult {
    index: usize,
    path: PathBuf,
    result: Result<(), String>,
}

struct DemoRunner {
    inner: OxidBitApp,
    shots: Vec<Shot>,
    index: usize,
    frames: usize,
    applied_view: bool,
    requested: bool,
    all_done: bool,
    frames_after_done: usize,
    tx: Sender<ShotResult>,
    rx: Receiver<ShotResult>,
    failures: usize,
}

impl DemoRunner {
    fn new(inner: OxidBitApp, shots: Vec<Shot>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            inner,
            shots,
            index: 0,
            frames: 0,
            applied_view: false,
            requested: false,
            all_done: false,
            frames_after_done: 0,
            tx,
            rx,
            failures: 0,
        }
    }
}

fn save_png(image: &egui::ColorImage, path: &Path) -> Result<(), String> {
    let [w, h] = image.resolution();
    let mut rgba = Vec::with_capacity(w * h * 4);
    for px in image.pixels() {
        rgba.extend_from_slice(&[px.r(), px.g(), px.b(), 255]);
    }
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
        .ok_or_else(|| "screenshot buffer size mismatch".to_owned())?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    buf.save(path).map_err(|e| e.to_string())?;
    Ok(())
}

impl eframe::App for DemoRunner {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(msg) = self.rx.try_recv() {
            match &msg.result {
                Ok(()) => println!("saved screenshot: {}", msg.path.display()),
                Err(e) => {
                    eprintln!("screenshot failed: {}: {e}", msg.path.display());
                    self.failures += 1;
                }
            }
            if msg.index + 1 >= self.shots.len() {
                self.all_done = true;
            } else {
                self.index = msg.index + 1;
                self.frames = 0;
                self.applied_view = false;
                self.requested = false;
            }
        }

        if self.all_done {
            self.frames_after_done += 1;
            ctx.request_repaint();
            if self.frames_after_done > 3 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        if self.index >= self.shots.len() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if !self.applied_view {
            let view = self.shots[self.index].view.clone();
            self.inner.set_view_by_name(&view);
            if view == "add" {
                self.inner.open_add_modal();
            }
            self.applied_view = true;
        }

        <OxidBitApp as eframe::App>::ui(&mut self.inner, ui, frame);
        self.frames += 1;
        ctx.request_repaint();

        if self.frames >= 10 && !self.requested {
            self.requested = true;
            let tx = self.tx.clone();
            let path = self.shots[self.index].path.clone();
            let index = self.index;
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |image| {
                let result = save_png(&image, &path);
                let _ = tx.send(ShotResult {
                    index,
                    path,
                    result,
                });
                ctx2.request_repaint();
            });
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.inner.clear_color(visuals)
    }
}

fn usage() {
    eprintln!(
        "OxidBit UI demo\n\
         \n\
         Usage:\n\
         \x20 cargo run -p oxidbit-gui --example demo\n\
         \x20 cargo run -p oxidbit-gui --example demo -- --screenshot <file.png>\n\
         \x20 cargo run -p oxidbit-gui --example demo -- --screenshot-all <directory>\n\
         \x20 cargo run -p oxidbit-gui --example demo -- --size 1180x720 --screenshot <file.png>\n\
         \n\
         Environment:\n\
         \x20 OXIDBIT_DEMO_VIEW=transfers|vpn|peerblock|trackers|statistics|settings|add\n\
         \x20 OXIDBIT_DEMO_TAB=general|speedgraph|pieces|peers|trackers|files\n\
         \x20 OXIDBIT_DEMO_MODAL=remove       open the remove confirmation modal\n\
         \x20 OXIDBIT_DEMO_VPN=closed      show the closed-gate state\n\
         \x20 OXIDBIT_DEMO_UPDATE=available|ready|downloading|uptodate|error|idle|installing\n\
         \x20 OXIDBIT_DEMO_TOASTS=1        show sample toasts\n\
         \x20 OXIDBIT_DEMO_EMPTY=1         show the empty transfers state"
    );
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut screenshot: Option<PathBuf> = None;
    let mut screenshot_all: Option<PathBuf> = None;
    let mut window_size = [1600.0_f32, 900.0_f32];
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--size" => {
                i += 1;
                let parsed = args.get(i).and_then(|s| {
                    let (w, h) = s.split_once('x').or_else(|| s.split_once('X'))?;
                    Some([w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?])
                });
                match parsed {
                    Some(sz) if sz[0] >= 1180.0 && sz[1] >= 720.0 => window_size = sz,
                    _ => {
                        eprintln!("--size expects WIDTHxHEIGHT, e.g. 1180x720 (minimum 1180x720)");
                        std::process::exit(2);
                    }
                }
            }
            "--screenshot" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    screenshot = Some(PathBuf::from(p));
                } else {
                    usage();
                    std::process::exit(2);
                }
            }
            "--screenshot-all" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    screenshot_all = Some(PathBuf::from(p));
                } else {
                    usage();
                    std::process::exit(2);
                }
            }
            "--help" | "-h" => {
                usage();
                return Ok(());
            }
            other => {
                eprintln!("Unknown argument: {other}");
                usage();
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let env_view = std::env::var("OXIDBIT_DEMO_VIEW").unwrap_or_else(|_| "transfers".to_owned());
    let model = demo_model();

    let mut shots: Vec<Shot> = Vec::new();
    if let Some(dir) = &screenshot_all {
        for (view, name) in [
            ("transfers", "transfers.png"),
            ("vpn", "vpn-gate.png"),
            ("peerblock", "peerblocker.png"),
            ("trackers", "trackers.png"),
            ("statistics", "statistics.png"),
            ("settings", "settings.png"),
            ("add", "add-modal.png"),
        ] {
            shots.push(Shot {
                view: view.to_owned(),
                path: dir.join(name),
            });
        }
    } else if let Some(path) = &screenshot {
        shots.push(Shot {
            view: env_view.clone(),
            path: path.clone(),
        });
    }
    let headless_shots = !shots.is_empty();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OxidBit")
            .with_app_id("OxidBit")
            .with_icon(window_icon())
            .with_decorations(false)
            .with_resizable(true)
            .with_inner_size(window_size)
            .with_min_inner_size([1180.0, 720.0]),
        ..Default::default()
    };

    eframe::run_native(
        "OxidBit",
        options,
        Box::new(move |cc| {
            let mut app = OxidBitApp::new(cc, model);
            app.select_torrent(7);
            if !env_view.eq_ignore_ascii_case("transfers") {
                app.set_view_by_name(&env_view);
            }
            if let Ok(tab) = std::env::var("OXIDBIT_DEMO_TAB") {
                app.set_detail_tab_by_name(&tab);
            }
            if std::env::var("OXIDBIT_DEMO_MODAL")
                .map(|v| v.eq_ignore_ascii_case("remove"))
                .unwrap_or(false)
            {
                app.open_remove_modal_for(7);
            }
            if headless_shots {
                Ok(Box::new(DemoRunner::new(app, shots)) as Box<dyn eframe::App>)
            } else {
                Ok(Box::new(app) as Box<dyn eframe::App>)
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::next_minor_version;

    #[test]
    fn demo_update_version_stays_newer_after_a_version_bump() {
        assert_eq!(next_minor_version("0.1.0"), "0.2.0");
        assert_eq!(next_minor_version("0.2.0"), "0.3.0");
        assert_eq!(next_minor_version("v1.9.4"), "1.10.0");
        assert_ne!(
            next_minor_version(env!("CARGO_PKG_VERSION")),
            env!("CARGO_PKG_VERSION")
        );
    }
}
