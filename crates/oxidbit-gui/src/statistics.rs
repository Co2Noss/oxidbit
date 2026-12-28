//! Statistics view: all-time totals, torrent mix, top torrents and engine health.

use crate::app::page_header;
use crate::settings::settings_card;
use crate::theme::*;
use crate::transfers::{StatusFilter, matches_status};
use crate::*;
use eframe::egui::{
    Align, Align2, Color32, CornerRadius, Frame, Layout, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, Vec2,
};

const TOP_TORRENTS_LIMIT: usize = 5;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TorrentStat {
    pub name: String,
    pub state: TorrentStateUi,
    pub progress: f32,
    pub downloaded: u64,
    pub uploaded: u64,
    pub ratio: f64,
    pub seeds: u32,
    pub peers: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StatsSummary {
    pub torrent_count: usize,
    pub downloading: usize,
    pub seeding: usize,
    pub completed: usize,
    pub paused: usize,
    pub error: usize,
    pub library_bytes: u64,
    pub library_downloaded: u64,
    pub library_uploaded: u64,
    pub library_ratio: Option<f64>,
    pub library_progress: f32,
    pub connected_seeds: u64,
    pub connected_peers: u64,
    pub peak_down_bps: u64,
    pub peak_up_bps: u64,
    pub top_torrents: Vec<TorrentStat>,
}

impl StatsSummary {
    pub(crate) fn from_model(model: &UiModel) -> Self {
        let mut summary = Self {
            torrent_count: model.torrents.len(),
            ..Default::default()
        };
        for t in &model.torrents {
            // Use the sidebar status definitions: Downloading includes
            // queued/metadata/prep, and Completed includes finished paused
            // torrents. A finished paused torrent is counted once (Completed).
            if matches_status(t, StatusFilter::Downloading) {
                summary.downloading += 1;
            } else if matches_status(t, StatusFilter::Seeding) {
                summary.seeding += 1;
            } else if matches_status(t, StatusFilter::Completed) {
                summary.completed += 1;
            } else if matches_status(t, StatusFilter::Paused) {
                summary.paused += 1;
            } else if t.state == TorrentStateUi::Error {
                summary.error += 1;
            }
            summary.library_bytes = summary.library_bytes.saturating_add(t.total_bytes);
            summary.library_downloaded = summary
                .library_downloaded
                .saturating_add(t.downloaded_bytes);
            summary.library_uploaded = summary.library_uploaded.saturating_add(t.uploaded_bytes);
            summary.connected_seeds = summary.connected_seeds.saturating_add(t.seeds as u64);
            summary.connected_peers = summary.connected_peers.saturating_add(t.peers as u64);
        }
        summary.library_ratio = share_ratio(summary.library_uploaded, summary.library_downloaded);
        summary.library_progress = if summary.library_bytes > 0 {
            (summary.library_downloaded as f64 / summary.library_bytes as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        for point in &model.speed_history {
            summary.peak_down_bps = summary.peak_down_bps.max(point.down_bps);
            summary.peak_up_bps = summary.peak_up_bps.max(point.up_bps);
        }

        let mut rows: Vec<&TorrentUi> = model.torrents.iter().collect();
        rows.sort_by(|a, b| {
            b.downloaded_bytes
                .cmp(&a.downloaded_bytes)
                .then_with(|| b.uploaded_bytes.cmp(&a.uploaded_bytes))
                .then_with(|| a.name.cmp(&b.name))
        });
        summary.top_torrents = rows
            .into_iter()
            .take(TOP_TORRENTS_LIMIT)
            .map(|t| TorrentStat {
                name: t.name.clone(),
                state: t.state,
                progress: normalize_progress(t.progress),
                downloaded: t.downloaded_bytes,
                uploaded: t.uploaded_bytes,
                ratio: t.ratio,
                seeds: t.seeds,
                peers: t.peers,
            })
            .collect();
        summary
    }

    /// State tiles in display order: label, count, color.
    pub(crate) fn state_tiles(&self) -> [(&'static str, usize, Color32); 5] {
        [
            ("Downloading", self.downloading, TEAL),
            ("Seeding", self.seeding, GREEN),
            ("Completed", self.completed, BLUE),
            ("Paused", self.paused, YELLOW),
            ("Error", self.error, RED),
        ]
    }
}

/// Share ratio from raw byte counters. `None` when nothing was downloaded.
pub(crate) fn share_ratio(uploaded: u64, downloaded: u64) -> Option<f64> {
    (downloaded > 0).then(|| uploaded as f64 / downloaded as f64)
}

pub(crate) fn ratio_text(ratio: Option<f64>) -> String {
    match ratio {
        Some(value) if value.is_finite() && value >= 0.0 => format_ratio(value),
        _ => "—".to_owned(),
    }
}

pub(crate) fn normalize_progress(progress: f32) -> f32 {
    if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Completion percent for a torrent: `100%` when complete, one decimal otherwise.
pub(crate) fn format_done_percent(progress: f32) -> String {
    let p = normalize_progress(progress);
    if p >= 0.9995 {
        "100%".to_owned()
    } else {
        format!("{:.1}%", p * 100.0)
    }
}

pub(crate) fn state_color(state: TorrentStateUi) -> Color32 {
    match state {
        TorrentStateUi::Downloading => TEAL,
        TorrentStateUi::Seeding => GREEN,
        TorrentStateUi::Completed => BLUE,
        TorrentStateUi::Paused => YELLOW,
        TorrentStateUi::Error => RED,
        TorrentStateUi::Queued | TorrentStateUi::Metadata | TorrentStateUi::Initializing => MUTED,
    }
}

pub(crate) fn limit_text(kib: u32) -> String {
    if kib == 0 {
        "Unlimited".to_owned()
    } else {
        format!("{kib} KiB/s")
    }
}

fn torrent_ratio(t: &TorrentStat) -> Option<f64> {
    if t.downloaded == 0 {
        None
    } else {
        Some(t.ratio)
    }
}

fn engine_pill(model: &UiModel) -> (&'static str, Color32, Color32, Color32, Color32) {
    if model.session.engine_running {
        ("Engine running", GREEN, GREEN_SOFT, GREEN_BORDER, GREEN)
    } else if model.vpn.checking || (model.vpn.mode == VpnModeUi::Direct && !model.vpn.gate_open)
    {
        (
            "Engine starting",
            YELLOW,
            YELLOW_SOFT,
            YELLOW_BORDER,
            YELLOW,
        )
    } else {
        ("Engine stopped", MUTED, PANEL2, BORDER, FAINT)
    }
}

fn vpn_status(model: &UiModel) -> (String, Color32) {
    let vpn = &model.vpn;
    let mode = match vpn.mode {
        VpnModeUi::Direct => "Direct",
        VpnModeUi::NordApp => vpn
            .adapter_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("NordVPN"),
        VpnModeUi::BuiltIn => "Built-in WireGuard",
    };
    let (state, color) = match vpn.mode {
        VpnModeUi::Direct => {
            if vpn.gate_open {
                ("active", YELLOW)
            } else {
                ("starting", YELLOW)
            }
        }
        VpnModeUi::NordApp | VpnModeUi::BuiltIn => {
            if vpn.gate_open {
                ("verified", GREEN)
            } else if vpn.checking {
                ("checking", YELLOW)
            } else {
                ("closed", RED)
            }
        }
    };
    (format!("{mode} · {state}"), color)
}

fn external_ip_text(model: &UiModel) -> String {
    match (&model.vpn.external_ip, model.vpn.external_ip_source) {
        (Some(ip), ExternalIpSourceUi::Direct) => format!("{ip} · direct"),
        (Some(ip), _) => ip.clone(),
        (None, _) => "—".to_owned(),
    }
}

fn trackers_text(trackers: &TrackersUi) -> String {
    if trackers.sources.is_empty() {
        format!("{} trackers", trackers.total_trackers)
    } else {
        let enabled = trackers.sources.iter().filter(|s| s.enabled).count();
        format!(
            "{} · {}/{} lists",
            trackers.total_trackers,
            enabled,
            trackers.sources.len()
        )
    }
}

pub(crate) fn statistics_view(ui: &mut Ui, model: &UiModel) {
    let summary = StatsSummary::from_model(model);
    ScrollArea::vertical()
        .id_salt("ox_statistics_view_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    page_header(
                        ui,
                        "Statistics",
                        "Session totals, transfer mix, connected peers and engine health.",
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (text, fg, bg, border, dot) = engine_pill(model);
                    dot_pill(ui, text, fg, bg, Some(border), dot);
                });
            });
            ui.add_space(10.0);

            let all_time_ratio =
                share_ratio(model.session.total_uploaded, model.session.total_downloaded);
            let speed_sub = format!("↑ {} upload", format_speed(model.session.upload_bps));
            ui.columns(4, |cols| {
                kpi_card(
                    &mut cols[0],
                    Icon::Download,
                    TEAL,
                    "ALL-TIME DOWNLOADED",
                    &format_bytes(model.session.total_downloaded),
                    "all sessions",
                );
                kpi_card(
                    &mut cols[1],
                    Icon::Upload,
                    GREEN,
                    "ALL-TIME UPLOADED",
                    &format_bytes(model.session.total_uploaded),
                    "all sessions",
                );
                kpi_card(
                    &mut cols[2],
                    Icon::Refresh,
                    BLUE,
                    "SHARE RATIO",
                    &ratio_text(all_time_ratio),
                    "uploaded ÷ downloaded",
                );
                kpi_card(
                    &mut cols[3],
                    Icon::Play,
                    TEAL,
                    "CURRENT SPEED",
                    &format!("↓ {}", format_speed(model.session.download_bps)),
                    &speed_sub,
                );
            });
            ui.add_space(12.0);

            let gap = 12.0;
            let left_w = ((full_w - gap) * 0.52).max(360.0);
            let right_w = (full_w - gap - left_w).max(340.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        transfers_card(ui, &summary);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(right_w);
                        network_card(ui, model, &summary);
                    },
                );
            });
            ui.add_space(12.0);
            top_torrents_card(ui, &summary);
            ui.add_space(8.0);
        });
}

fn kpi_card(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    label: &str,
    value: &str,
    sub: &str,
) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(12, 12, 10, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                ui.painter().rect_filled(ir, CornerRadius::same(6), PANEL2);
                paint_icon(ui.painter(), ir.shrink(5.0), icon, color);
                ui.add_space(2.0);
                let w = ui.available_width().max(20.0);
                let fitted = fit_text(ui.painter(), label, &f_semi(9.5), w);
                ui.label(RichText::new(fitted).font(f_semi(9.5)).color(FAINT));
            });
            ui.add_space(4.0);
            let w = ui.available_width();
            let fitted = fit_text(ui.painter(), value, &f_bold(20.0), w);
            ui.label(RichText::new(fitted).font(f_bold(20.0)).color(color));
            let fitted_sub = fit_text(ui.painter(), sub, &f_reg(10.5), w);
            ui.label(
                RichText::new(fitted_sub)
                    .font(f_reg(10.5))
                    .color(MUTED),
            );
        });
}

fn transfers_card(ui: &mut Ui, summary: &StatsSummary) {
    settings_card(ui, Icon::Play, TEAL, "Transfers", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let states = summary.state_tiles();
        for (row_idx, row) in states.chunks(3).enumerate() {
            if row_idx > 0 {
                ui.add_space(6.0);
            }
            ui.columns(3, |cols| {
                for (i, (label, count, color)) in row.iter().enumerate() {
                    Frame::NONE
                        .fill(PANEL3)
                        .stroke(Stroke::new(1.0, BORDER_SOFT))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(margin(9, 9, 6, 6))
                        .show(&mut cols[i], |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let w = ui.available_width();
                            let fitted = fit_text(ui.painter(), label, &f_semi(9.0), w);
                            ui.label(RichText::new(fitted).font(f_semi(9.0)).color(FAINT));
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(count.to_string())
                                    .font(f_bold(18.0))
                                    .color(*color),
                            );
                        });
                }
            });
        }
        ui.add_space(8.0);
        distribution_bar(ui, summary);
        ui.add_space(8.0);
        progress_row(
            ui,
            "Library progress",
            summary.library_progress,
            &format!("{} done", format_done_percent(summary.library_progress)),
            TEAL,
        );
        ui.add_space(3.0);
        kv_row(
            ui,
            "Library size",
            &format_bytes(summary.library_bytes),
            TEXT_SOFT,
        );
        kv_row(
            ui,
            "Downloaded in library",
            &format_bytes(summary.library_downloaded),
            TEAL,
        );
        kv_row(
            ui,
            "Uploaded in library",
            &format_bytes(summary.library_uploaded),
            GREEN,
        );
        kv_row(
            ui,
            "Library ratio",
            &ratio_text(summary.library_ratio),
            TEXT_SOFT,
        );
        kv_row(
            ui,
            "Connected seeds / peers",
            &format!("{} / {}", summary.connected_seeds, summary.connected_peers),
            TEXT_SOFT,
        );
        kv_row(
            ui,
            "Torrents",
            &summary.torrent_count.to_string(),
            TEXT_SOFT,
        );
    });
}

fn distribution_bar(ui: &mut Ui, summary: &StatsSummary) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), MISSING);
    if summary.torrent_count == 0 {
        return;
    }
    let active: Vec<(usize, Color32)> = summary
        .state_tiles()
        .into_iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(_, count, color)| (count, color))
        .collect();
    if active.is_empty() {
        return;
    }
    let total = summary.torrent_count as f32;
    let gap = 2.0;
    let usable = (rect.width() - gap * active.len().saturating_sub(1) as f32).max(1.0);
    let mut x = rect.left();
    let mut remaining = usable;
    for (idx, (count, color)) in active.iter().enumerate() {
        let seg_w = if idx + 1 == active.len() {
            remaining
        } else {
            (usable * (*count as f32 / total)).max(1.0).min(remaining)
        };
        if seg_w <= 0.0 {
            break;
        }
        let seg = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(seg_w, rect.height()));
        p.rect_filled(seg, CornerRadius::same(2), *color);
        x += seg_w + gap;
        remaining -= seg_w;
    }
}

fn progress_row(ui: &mut Ui, label: &str, frac: f32, text: &str, color: Color32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::hover());
    let p = ui.painter();
    draw_fit(
        p,
        Rect::from_min_max(
            rect.left_top(),
            Pos2::new(rect.left() + w * 0.55, rect.bottom()),
        ),
        Align2::LEFT_CENTER,
        label,
        f_reg(11.0),
        MUTED,
    );
    draw_fit(
        p,
        Rect::from_min_max(
            Pos2::new(rect.left() + w * 0.4, rect.top()),
            rect.right_bottom(),
        ),
        Align2::RIGHT_CENTER,
        text,
        f_semi(10.5),
        color,
    );
    let bar = Rect::from_min_size(
        Pos2::new(rect.left(), rect.bottom() - 5.0),
        Vec2::new(w, 4.0),
    );
    progress_bar(p, bar, normalize_progress(frac), color);
}

fn kv_row(ui: &mut Ui, label: &str, value: &str, color: Color32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
    let p = ui.painter();
    draw_fit(
        p,
        Rect::from_min_max(
            rect.left_top(),
            Pos2::new(rect.left() + w * 0.44, rect.bottom()),
        ),
        Align2::LEFT_CENTER,
        label,
        f_reg(11.0),
        MUTED,
    );
    draw_fit(
        p,
        Rect::from_min_max(
            Pos2::new(rect.left() + w * 0.44, rect.top()),
            rect.right_bottom(),
        ),
        Align2::RIGHT_CENTER,
        value,
        f_semi(11.0),
        color,
    );
}

fn network_card(ui: &mut Ui, model: &UiModel, summary: &StatsSummary) {
    settings_card(ui, Icon::Globe, BLUE, "Network & engine", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let s = &model.session;
        let (engine, engine_color) = if s.engine_running {
            ("Running", GREEN)
        } else {
            ("Stopped", FAINT)
        };
        kv_row(ui, "Engine", engine, engine_color);

        let (vpn_text, vpn_color) = vpn_status(model);
        kv_row(ui, "Connection", &vpn_text, vpn_color);

        let ip = external_ip_text(model);
        let ip_color = if ip == "—" { FAINT } else { TEXT_SOFT };
        kv_row(ui, "External IP", &ip, ip_color);

        let listen = if s.listen_status.trim().is_empty() {
            if s.engine_running {
                "Listening"
            } else {
                "Stopped"
            }
        } else {
            s.listen_status.trim()
        };
        kv_row(
            ui,
            "Listen port",
            &format!("{} · {}", s.listen_port, listen),
            TEXT_SOFT,
        );

        kv_row(
            ui,
            "DHT",
            &format!("{} nodes", s.dht_nodes),
            if s.dht_nodes > 0 { TEAL } else { FAINT },
        );
        kv_row(ui, "Trackers", &trackers_text(&model.trackers), TEXT_SOFT);

        let b = &model.peerblock;
        let (block_text, block_color) = if b.enabled {
            if b.engine_active {
                (format!("active · {} ranges", b.merged_ranges), GREEN)
            } else {
                (format!("loaded · {} ranges", b.merged_ranges), YELLOW)
            }
        } else {
            ("Off".to_owned(), FAINT)
        };
        kv_row(ui, "Blocklist", &block_text, block_color);
        let blocked = if b.enabled {
            format!("{} in · {} out", b.blocked_incoming, b.blocked_outgoing)
        } else {
            "—".to_owned()
        };
        kv_row(
            ui,
            "Blocked peers",
            &blocked,
            if b.enabled && b.blocked_incoming.saturating_add(b.blocked_outgoing) > 0 {
                YELLOW
            } else {
                TEXT_SOFT
            },
        );

        let limits = format!(
            "↓ {} · ↑ {}",
            limit_text(model.settings.download_limit_kib),
            limit_text(model.settings.upload_limit_kib)
        );
        kv_row(ui, "Speed limits", &limits, TEXT_SOFT);

        let peak = if model.speed_history.is_empty() {
            "—".to_owned()
        } else {
            format!(
                "↓ {} · ↑ {}",
                format_speed(summary.peak_down_bps),
                format_speed(summary.peak_up_bps)
            )
        };
        kv_row(ui, "Recent peak", &peak, TEXT_SOFT);

        let system = format!(
            "CPU {:.1}% · RAM {:.1} MB · {} workers",
            s.cpu_percent.max(0.0),
            s.ram_mb.max(0.0),
            s.workers
        );
        kv_row(ui, "System", &system, TEXT_SOFT);
        kv_row(
            ui,
            "Disk I/O",
            &format!("{:.1} MB/s", s.disk_mb_s.max(0.0)),
            TEXT_SOFT,
        );

        let version = if model.version.trim().is_empty() {
            env!("CARGO_PKG_VERSION")
        } else {
            model.version.trim().trim_start_matches('v')
        };
        kv_row(ui, "Version", &format!("v{version}"), MUTED);
    });
}

#[derive(Clone, Copy)]
struct TorrentStatCols {
    name: Rect,
    state: Rect,
    progress: Rect,
    downloaded: Rect,
    uploaded: Rect,
    ratio: Rect,
}

impl TorrentStatCols {
    fn new(rect: Rect) -> Self {
        let widths = [0.34, 0.12, 0.27, 0.095, 0.095, 0.08];
        let mut x = rect.left();
        let mut rects = [Rect::NOTHING; 6];
        for (i, frac) in widths.iter().enumerate() {
            let w = rect.width() * frac;
            rects[i] =
                Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + w, rect.bottom()));
            x += w;
        }
        Self {
            name: rects[0],
            state: rects[1],
            progress: rects[2],
            downloaded: rects[3],
            uploaded: rects[4],
            ratio: rects[5],
        }
    }
}

fn top_torrents_card(ui: &mut Ui, summary: &StatsSummary) {
    settings_card(ui, Icon::File, BLUE, "Top torrents", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Sorted by downloaded bytes.")
                    .font(f_reg(10.5))
                    .color(FAINT),
            );
            if summary.torrent_count > summary.top_torrents.len()
                && !summary.top_torrents.is_empty()
            {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Top {} of {}",
                            summary.top_torrents.len(),
                            summary.torrent_count
                        ))
                        .font(f_reg(10.5))
                        .color(FAINT),
                    );
                });
            }
        });
        ui.add_space(6.0);
        if summary.top_torrents.is_empty() {
            let (rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 64.0),
                Sense::hover(),
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No torrents yet. Add a magnet link or .torrent file to see statistics.",
                f_reg(11.5),
                FAINT,
            );
            return;
        }
        let w = ui.available_width();
        let (header, _) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
        let cols = TorrentStatCols::new(header);
        let p = ui.painter();
        for (rect, label, right) in [
            (cols.name, "TORRENT", false),
            (cols.state, "STATE", false),
            (cols.progress, "PROGRESS", false),
            (cols.downloaded, "DOWNLOADED", true),
            (cols.uploaded, "UPLOADED", true),
            (cols.ratio, "RATIO", true),
        ] {
            let r = Rect::from_min_max(
                rect.left_top(),
                Pos2::new(rect.right() - if right { 8.0 } else { 0.0 }, rect.bottom()),
            );
            draw_fit(
                p,
                r,
                if right {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::LEFT_CENTER
                },
                label,
                f_semi(9.0),
                FAINT,
            );
        }
        p.line_segment(
            [
                Pos2::new(header.left(), header.bottom() - 0.5),
                Pos2::new(header.right(), header.bottom() - 0.5),
            ],
            Stroke::new(1.0, BORDER_SOFT),
        );
        for t in &summary.top_torrents {
            let (row, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            let row_cols = TorrentStatCols::new(row);
            paint_torrent_stat_row(ui.painter(), &row_cols, row, t);
        }
    });
}

fn paint_torrent_stat_row(p: &egui::Painter, cols: &TorrentStatCols, row: Rect, t: &TorrentStat) {
    let cy = row.center().y;
    draw_fit(
        p,
        Rect::from_min_max(
            Pos2::new(cols.name.left(), row.top()),
            Pos2::new(cols.name.right() - 10.0, row.bottom()),
        ),
        Align2::LEFT_CENTER,
        &t.name,
        f_semi(11.0),
        TEXT,
    );
    let sc = state_color(t.state);
    p.circle_filled(Pos2::new(cols.state.left() + 4.0, cy), 3.2, sc);
    draw_fit(
        p,
        Rect::from_min_max(
            Pos2::new(cols.state.left() + 12.0, row.top()),
            Pos2::new(cols.state.right() - 6.0, row.bottom()),
        ),
        Align2::LEFT_CENTER,
        t.state.label(),
        f_reg(10.8),
        TEXT_SOFT,
    );

    let pct_text = format!("{} done", format_done_percent(t.progress));
    let pct_font = f_semi(10.0);
    let pct_w = measure(p, &pct_text, &pct_font);
    let pct_left = (cols.progress.right() - pct_w - 8.0).max(cols.progress.left());
    let pct_rect = Rect::from_min_max(
        Pos2::new(pct_left, row.top()),
        Pos2::new(cols.progress.right() - 8.0, row.bottom()),
    );
    draw_fit(p, pct_rect, Align2::RIGHT_CENTER, &pct_text, pct_font, TEXT_SOFT);
    let bar_right = pct_rect.left() - 8.0;
    let bar_rect = Rect::from_min_size(
        Pos2::new(cols.progress.left(), cy - 2.5),
        Vec2::new((bar_right - cols.progress.left()).max(18.0), 5.0),
    );
    progress_bar(p, bar_rect, normalize_progress(t.progress), sc);

    let num_rect = |c: Rect| {
        Rect::from_min_max(
            Pos2::new(c.left(), row.top()),
            Pos2::new(c.right() - 8.0, row.bottom()),
        )
    };
    draw_fit(
        p,
        num_rect(cols.downloaded),
        Align2::RIGHT_CENTER,
        &format_bytes(t.downloaded),
        f_reg(10.8),
        TEXT_SOFT,
    );
    draw_fit(
        p,
        num_rect(cols.uploaded),
        Align2::RIGHT_CENTER,
        &format_bytes(t.uploaded),
        f_reg(10.8),
        TEXT_SOFT,
    );
    draw_fit(
        p,
        num_rect(cols.ratio),
        Align2::RIGHT_CENTER,
        &ratio_text(torrent_ratio(t)),
        f_reg(10.8),
        TEXT_SOFT,
    );
    p.line_segment(
        [
            Pos2::new(row.left(), row.bottom() - 0.5),
            Pos2::new(row.right(), row.bottom() - 0.5),
        ],
        Stroke::new(1.0, BORDER_SOFT),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn torrent(
        name: &str,
        state: TorrentStateUi,
        total: u64,
        downloaded: u64,
        uploaded: u64,
        seeds: u32,
        peers: u32,
    ) -> TorrentUi {
        TorrentUi {
            name: name.to_owned(),
            state,
            total_bytes: total,
            downloaded_bytes: downloaded,
            uploaded_bytes: uploaded,
            ratio: if downloaded > 0 {
                uploaded as f64 / downloaded as f64
            } else {
                0.0
            },
            progress: if total > 0 {
                downloaded as f32 / total as f32
            } else {
                0.0
            },
            seeds,
            peers,
            ..Default::default()
        }
    }

    #[test]
    fn empty_model_has_zero_summary() {
        let summary = StatsSummary::from_model(&UiModel::default());
        assert_eq!(summary.torrent_count, 0);
        assert_eq!(summary.library_bytes, 0);
        assert_eq!(summary.library_ratio, None);
        assert_eq!(summary.library_progress, 0.0);
        assert_eq!(summary.peak_down_bps, 0);
        assert!(summary.top_torrents.is_empty());
        assert_eq!(ratio_text(summary.library_ratio), "—");
        for (_, count, _) in summary.state_tiles() {
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn summary_aggregates_states_totals_and_top_torrents() {
        let mut model = UiModel::default();
        model.torrents = vec![
            torrent("Alpha", TorrentStateUi::Downloading, 1_000, 250, 100, 3, 5),
            torrent("Beta", TorrentStateUi::Seeding, 2_000, 2_000, 500, 1, 2),
            torrent("Gamma", TorrentStateUi::Completed, 3_000, 3_000, 900, 0, 0),
            torrent("Delta", TorrentStateUi::Paused, 500, 100, 20, 0, 0),
            torrent("Epsilon", TorrentStateUi::Metadata, 100, 0, 0, 0, 0),
            torrent("Zeta", TorrentStateUi::Error, 200, 50, 0, 0, 0),
        ];
        model.speed_history = vec![
            SpeedPoint {
                down_bps: 120,
                up_bps: 40,
            },
            SpeedPoint {
                down_bps: 400,
                up_bps: 80,
            },
        ];
        let summary = StatsSummary::from_model(&model);
        assert_eq!(summary.torrent_count, 6);
        // Metadata counts as Downloading, matching the sidebar filter.
        assert_eq!(summary.downloading, 2);
        assert_eq!(summary.seeding, 1);
        assert_eq!(summary.completed, 1);
        assert_eq!(summary.paused, 1);
        assert_eq!(summary.error, 1);
        assert_eq!(summary.library_bytes, 6_800);
        assert_eq!(summary.library_downloaded, 5_400);
        assert_eq!(summary.library_uploaded, 1_520);
        assert_eq!(summary.connected_seeds, 4);
        assert_eq!(summary.connected_peers, 7);
        assert_eq!(summary.library_ratio, Some(1_520.0 / 5_400.0));
        assert!((summary.library_progress - 5_400.0 / 6_800.0).abs() < 0.0001);
        assert_eq!(summary.peak_down_bps, 400);
        assert_eq!(summary.peak_up_bps, 80);
        let names: Vec<&str> = summary.top_torrents.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Gamma", "Beta", "Alpha", "Delta", "Zeta"]);
    }

    #[test]
    fn top_torrents_limits_to_five_and_breaks_ties_by_name() {
        let mut model = UiModel::default();
        for (name, downloaded) in [
            ("Foxtrot", 500),
            ("Bravo", 900),
            ("Echo", 100),
            ("Alpha", 900),
            ("Delta", 300),
            ("Charlie", 700),
        ] {
            model.torrents.push(torrent(
                name,
                TorrentStateUi::Downloading,
                1_000,
                downloaded,
                0,
                0,
                0,
            ));
        }
        let summary = StatsSummary::from_model(&model);
        assert_eq!(summary.top_torrents.len(), TOP_TORRENTS_LIMIT);
        let names: Vec<&str> = summary.top_torrents.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Bravo", "Charlie", "Foxtrot", "Delta"]);
    }

    #[test]
    fn ratios_and_percent_formatting_are_human_readable() {
        assert_eq!(share_ratio(0, 0), None);
        assert_eq!(share_ratio(100, 0), None);
        assert_eq!(ratio_text(None), "—");
        assert_eq!(ratio_text(Some(1.5)), "1.50");
        assert_eq!(ratio_text(Some(f64::NAN)), "—");

        assert_eq!(format_done_percent(0.0), "0.0%");
        assert_eq!(format_done_percent(0.424), "42.4%");
        assert_eq!(format_done_percent(0.9996), "100%");
        assert_eq!(format_done_percent(1.0), "100%");
        assert_eq!(format_done_percent(1.7), "100%");
        assert_eq!(format_done_percent(-0.2), "0.0%");
        assert_eq!(format_done_percent(f32::NAN), "0.0%");

        assert_eq!(limit_text(0), "Unlimited");
        assert_eq!(limit_text(512), "512 KiB/s");
    }

    #[test]
    fn finished_paused_torrent_counts_as_completed_like_sidebar() {
        let mut model = UiModel::default();
        let mut done_paused = torrent(
            "Finished paused",
            TorrentStateUi::Paused,
            1_000,
            1_000,
            500,
            0,
            0,
        );
        done_paused.progress = 1.0;
        model.torrents = vec![
            done_paused,
            torrent("Queued", TorrentStateUi::Queued, 100, 0, 0, 0, 0),
            torrent("Preparing", TorrentStateUi::Initializing, 100, 0, 0, 0, 0),
        ];
        let summary = StatsSummary::from_model(&model);
        assert_eq!(summary.torrent_count, 3);
        assert_eq!(summary.completed, 1);
        assert_eq!(summary.paused, 0);
        assert_eq!(summary.downloading, 2);
        assert_eq!(summary.seeding, 0);
        let tiles = summary.state_tiles();
        assert_eq!(tiles.iter().map(|(_, count, _)| *count).sum::<usize>(), 3);
    }

    #[test]
    fn totals_with_zero_downloaded_show_no_ratio() {
        let mut model = UiModel::default();
        model.torrents = vec![torrent(
            "Stopped",
            TorrentStateUi::Paused,
            100,
            0,
            0,
            0,
            0,
        )];
        let summary = StatsSummary::from_model(&model);
        assert_eq!(summary.torrent_count, 1);
        assert_eq!(summary.paused, 1);
        assert_eq!(summary.library_downloaded, 0);
        assert_eq!(summary.library_ratio, None);
        assert_eq!(ratio_text(summary.library_ratio), "—");
        assert_eq!(summary.library_progress, 0.0);
    }
}
