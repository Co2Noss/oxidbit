//! GitHub tracker lists view: sources, refresh status, add form and host summary.

use crate::app::page_header;
use crate::theme::*;
use crate::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Key, Layout, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

#[derive(Clone, Debug, Default)]
pub struct TrackersState {
    new_url: String,
    new_name: String,
    error: Option<String>,
}

pub(crate) fn trackers_view(
    ui: &mut Ui,
    model: &UiModel,
    state: &mut TrackersState,
    actions: &mut Vec<UiAction>,
) {
    let t = &model.trackers;
    ScrollArea::vertical()
        .id_salt("ox_trackers_view_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    page_header(
                        ui,
                        "GitHub Tracker Lists",
                        "Lists refresh from GitHub and merge into every new torrent.",
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        if t.refreshing {
                            "Refreshing…"
                        } else {
                            "Refresh Now"
                        },
                        Some(Icon::Refresh),
                        ButtonKind::Primary,
                        !t.refreshing,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshTrackers);
                    }
                    if t.refreshing {
                        spinner(ui, 16.0, ACCENT);
                    }
                    let auto = if t.auto_refresh_hours == 0 {
                        "Auto refresh off".to_owned()
                    } else {
                        format!("Auto every {}h", t.auto_refresh_hours)
                    };
                    pill(ui, &auto, MUTED, PANEL2, Some(BORDER));
                });
            });
            ui.add_space(10.0);

            // ---- Stats strip ----
            let enabled_count = t.sources.iter().filter(|s| s.enabled).count();
            let next_text = if t.auto_refresh_hours == 0 {
                "disabled".to_owned()
            } else {
                format_ago(t.next_refresh_unix)
            };
            let stats: [(&str, String, String, Color32); 4] = [
                (
                    "TOTAL TRACKERS",
                    t.total_trackers.to_string(),
                    "merged, unique".to_owned(),
                    TEAL,
                ),
                (
                    "ACTIVE SOURCES",
                    format!("{enabled_count} / {}", t.sources.len()),
                    "GitHub lists enabled".to_owned(),
                    TEXT,
                ),
                (
                    "LAST REFRESH",
                    format_ago(t.last_refresh_unix),
                    if t.refreshing {
                        "refreshing now…".to_owned()
                    } else {
                        "all enabled lists".to_owned()
                    },
                    if t.last_refresh_unix.is_some() {
                        TEXT
                    } else {
                        FAINT
                    },
                ),
                ("NEXT REFRESH", next_text, "automatic".to_owned(), MUTED),
            ];
            ui.columns(4, |cols| {
                for (i, (label, value, sub, color)) in stats.iter().enumerate() {
                    Frame::NONE
                        .fill(PANEL)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(margin(12, 12, 9, 9))
                        .show(&mut cols[i], |ui| {
                            let w = ui.available_width();
                            ui.set_width(w);
                            ui.label(RichText::new(*label).font(f_semi(9.0)).color(FAINT));
                            ui.add_space(1.0);
                            let fitted = fit_text(ui.painter(), value, &f_bold(19.0), w);
                            ui.label(RichText::new(fitted).font(f_bold(19.0)).color(*color));
                            let fs = fit_text(ui.painter(), sub, &f_reg(10.5), w);
                            ui.label(RichText::new(fs).font(f_reg(10.5)).color(MUTED));
                        });
                }
            });
            ui.add_space(12.0);

            let gap = 12.0;
            let left_w = ((full_w - gap) * 0.62).clamp(480.0, 980.0);
            let right_w = (full_w - gap - left_w).max(300.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        sources_card(ui, t, actions);
                        ui.add_space(10.0);
                        add_source_card(ui, state, actions);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(right_w);
                        hosts_card(ui, t);
                        ui.add_space(10.0);
                        info_card(ui, t);
                    },
                );
            });
            ui.add_space(8.0);
        });
}

fn sources_card(ui: &mut Ui, t: &TrackersUi, actions: &mut Vec<UiAction>) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("SOURCE LISTS")
                        .font(f_semi(10.0))
                        .color(FAINT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let enabled = t.sources.iter().filter(|s| s.enabled).count();
                    ui.label(
                        RichText::new(format!("{enabled} of {} enabled", t.sources.len()))
                            .font(f_reg(10.5))
                            .color(FAINT),
                    );
                });
            });
            ui.add_space(8.0);
            if t.sources.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("No tracker sources configured. Add a GitHub list below.")
                        .font(f_reg(12.0))
                        .color(MUTED),
                );
                ui.add_space(12.0);
                return;
            }
            let w = ui.available_width();
            for (i, source) in t.sources.iter().enumerate() {
                source_row(ui, w, source, actions);
                if i + 1 < t.sources.len() {
                    ui.add_space(6.0);
                }
            }
        });
}

fn draw_switch(ui: &Ui, rect: Rect, on: bool, hovered: bool) {
    let p = ui.painter();
    let track = if on {
        if hovered {
            Color32::from_rgb(255, 106, 38)
        } else {
            ACCENT
        }
    } else if hovered {
        PANEL2
    } else {
        PANEL
    };
    p.rect_filled(rect, CornerRadius::same(10), track);
    if !on {
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, if hovered { BORDER_STRONG } else { BORDER }),
            StrokeKind::Inside,
        );
    }
    let kx = if on {
        rect.right() - 10.0
    } else {
        rect.left() + 10.0
    };
    p.circle_filled(
        Pos2::new(kx, rect.center().y),
        7.0,
        if on { WHITE } else { TEXT_SOFT },
    );
}

fn source_row(ui: &mut Ui, width: f32, s: &TrackerSourceUi, actions: &mut Vec<UiAction>) {
    let height = 70.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter().clone();
    let (bg, border) = if resp.hovered() {
        (HOVER, BORDER)
    } else {
        (PANEL3, BORDER)
    };
    p.rect_filled(rect, CornerRadius::same(7), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    // Toggle
    let sw_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 16.0, rect.top() + 16.0),
        Vec2::new(36.0, 20.0),
    );
    let hit = Rect::from_center_size(sw_rect.center(), Vec2::new(46.0, 30.0));
    let tr = ui.interact(
        hit,
        ui.scope_id().with(("ox_src_switch", s.id.as_str())),
        Sense::click(),
    );
    draw_switch(ui, sw_rect, s.enabled, tr.hovered());
    if tr.clicked() {
        actions.push(UiAction::ToggleTrackerSource {
            id: s.id.clone(),
            enabled: !s.enabled,
        });
    }
    if tr.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let tx = rect.left() + 64.0;
    let tw = (rect.width() - 64.0 - 84.0).max(120.0);
    let alpha = if s.enabled { 255 } else { 130 };

    // Name
    draw_fit(
        &p,
        Rect::from_min_max(
            Pos2::new(tx, rect.top() + 8.0),
            Pos2::new(tx + tw, rect.top() + 26.0),
        ),
        Align2::LEFT_CENTER,
        &s.name,
        f_semi(12.5),
        fade(if s.enabled { TEXT } else { TEXT_SOFT }, alpha),
    );

    // URL (click to open)
    let url_rect = Rect::from_min_max(
        Pos2::new(tx, rect.top() + 27.0),
        Pos2::new(tx + tw, rect.top() + 43.0),
    );
    let url_hit = ui.interact(
        url_rect,
        ui.scope_id().with(("ox_src_url", s.id.as_str())),
        Sense::click(),
    );
    let fitted_url = fit_text(&p, &s.url, &f_mono(10.5), tw);
    p.text(
        Pos2::new(tx, url_rect.center().y),
        Align2::LEFT_CENTER,
        &fitted_url,
        f_mono(10.5),
        fade(if url_hit.hovered() { TEAL } else { MUTED }, alpha),
    );
    if url_hit.hovered() {
        p.line_segment(
            [
                Pos2::new(tx, url_rect.bottom() - 2.0),
                Pos2::new(
                    tx + measure(&p, &fitted_url, &f_mono(10.5)),
                    url_rect.bottom() - 2.0,
                ),
            ],
            Stroke::new(1.0, fade(TEAL, 150)),
        );
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if url_hit.clicked() {
        actions.push(UiAction::OpenUrl(s.url.clone()));
    }

    // Status line
    let status_y = rect.top() + 54.0;
    let status_lower = s.status.to_ascii_lowercase();
    let is_error = status_lower.starts_with("error");
    let (status_text, status_color): (String, Color32) = if is_error {
        (s.status.clone(), RED)
    } else {
        let kind = if s.builtin { "Built-in" } else { "Custom" };
        let updated = format_ago(s.last_updated_unix);
        let prefix = if !s.status.is_empty() && !s.status.eq_ignore_ascii_case("ok") {
            format!("{}  ·  ", s.status)
        } else {
            String::new()
        };
        (
            format!(
                "{prefix}{kind}  ·  {} trackers  ·  updated {updated}",
                s.tracker_count
            ),
            MUTED,
        )
    };
    draw_fit(
        &p,
        Rect::from_min_max(
            Pos2::new(tx, status_y - 8.0),
            Pos2::new(tx + tw, status_y + 8.0),
        ),
        Align2::LEFT_CENTER,
        &status_text,
        f_reg(10.5),
        fade(status_color, alpha),
    );

    // Count badge (top right)
    let count_text = s.tracker_count.to_string();
    let count_fg = if s.tracker_count > 0 { TEAL } else { FAINT };
    let pill_rect = paint_pill_at(
        &p,
        Pos2::new(rect.right() - 12.0, rect.top() + 18.0),
        Align2::RIGHT_CENTER,
        &count_text,
        f_semi(10.5),
        count_fg,
        if s.tracker_count > 0 {
            TEAL_SOFT
        } else {
            PANEL2
        },
        Some(if s.tracker_count > 0 {
            TEAL_DIM
        } else {
            BORDER
        }),
    );
    let _ = pill_rect;

    // Link + remove buttons (bottom right)
    let link_r = Rect::from_center_size(
        Pos2::new(rect.right() - 58.0, rect.top() + 52.0),
        Vec2::splat(24.0),
    );
    let lr = ui.interact(
        link_r,
        ui.scope_id().with(("ox_src_open", s.id.as_str())),
        Sense::click(),
    );
    if lr.hovered() {
        p.rect_filled(link_r, CornerRadius::same(5), HOVER);
    }
    paint_icon(
        &p,
        link_r.shrink(6.0),
        Icon::External,
        if lr.hovered() { TEXT } else { MUTED },
    );
    if lr.clicked() {
        actions.push(UiAction::OpenUrl(s.url.clone()));
    }
    if lr.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if !s.builtin {
        let rm_r = Rect::from_center_size(
            Pos2::new(rect.right() - 28.0, rect.top() + 52.0),
            Vec2::splat(24.0),
        );
        let rr = ui.interact(
            rm_r,
            ui.scope_id().with(("ox_src_remove", s.id.as_str())),
            Sense::click(),
        );
        if rr.hovered() {
            p.rect_filled(rm_r, CornerRadius::same(5), RED_SOFT);
        }
        paint_icon(
            &p,
            rm_r.shrink(7.0),
            Icon::Close,
            if rr.hovered() { RED } else { FAINT },
        );
        if rr.clicked() {
            actions.push(UiAction::RemoveTrackerSource { id: s.id.clone() });
        }
        if rr.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
}

fn add_source_card(ui: &mut Ui, state: &mut TrackersState, actions: &mut Vec<UiAction>) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("ADD A GITHUB LIST").font(f_semi(10.0)).color(FAINT));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Paste a GitHub blob link or a raw text URL. Any plain-text tracker list works; GitHub blob links become raw links automatically.",
                    )
                    .font(f_reg(11.5))
                    .color(MUTED),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            let w = ui.available_width();
            let inner_gap = 8.0;
            let btn_w = 160.0_f32;
            let url_resp = text_input(
                ui,
                "ox_tracker_new_url",
                &mut state.new_url,
                "https://github.com/owner/repo/blob/main/trackers.txt",
                (w - 22.0).max(160.0),
            );
            let mut enter = url_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = inner_gap;
                let name_w = (w - btn_w - inner_gap - 3.0).max(120.0);
                text_input(ui, "ox_tracker_new_name", &mut state.new_name, "Short name (optional)", name_w - 20.0);
                if button_sized(ui, "Add GitHub List", Some(Icon::Plus), ButtonKind::Primary, true, 31.0, 12.0, btn_w).clicked() {
                    enter = true;
                }
            });

            if enter {
                let url = state.new_url.trim().to_owned();
                let name = state.new_name.trim().to_owned();
                let lower = url.to_ascii_lowercase();
                if url.is_empty() {
                    state.error = Some("Paste a GitHub tracker-list URL first.".to_owned());
                } else if !(lower.starts_with("http://") || lower.starts_with("https://")) || !url.contains('.') {
                    state.error = Some("Enter a full http(s) URL, such as a github.com or raw.githubusercontent.com link.".to_owned());
                } else {
                    actions.push(UiAction::AddTrackerSource {
                        url,
                        name: if name.is_empty() { None } else { Some(name) },
                    });
                    state.new_url.clear();
                    state.new_name.clear();
                    state.error = None;
                }
            }
            if let Some(err) = &state.error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).font(f_reg(11.0)).color(RED));
            }
            ui.add_space(5.0);
            ui.label(
                RichText::new("Tip: ngosang/trackerslist and XIU2/TrackersListCollection are good sources.")
                    .font(f_reg(10.5))
                    .color(FAINT),
            );
        });
}

fn hosts_card(ui: &mut Ui, t: &TrackersUi) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("TOP TRACKER HOSTS")
                        .font(f_semi(10.0))
                        .color(FAINT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} hosts", t.host_counts.len()))
                            .font(f_reg(10.5))
                            .color(FAINT),
                    );
                });
            });
            ui.add_space(7.0);
            if t.host_counts.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("No tracker hosts yet. Enable a source and refresh.")
                        .font(f_reg(11.5))
                        .color(MUTED),
                );
                ui.add_space(8.0);
                return;
            }
            let max = t
                .host_counts
                .iter()
                .map(|h| h.count)
                .max()
                .unwrap_or(1)
                .max(1);
            let w = ui.available_width();
            let hosts: Vec<HostCountUi> = t.host_counts.iter().take(12).cloned().collect();
            for (i, h) in hosts.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                let p = ui.painter();
                if resp.hovered() {
                    p.rect_filled(rect, CornerRadius::same(4), ROW_HOVER);
                }
                let count_text = h.count.to_string();
                let cw = measure(p, &count_text, &f_semi(10.5));
                p.text(
                    Pos2::new(rect.right() - 4.0, rect.top() + 10.0),
                    Align2::RIGHT_CENTER,
                    &count_text,
                    f_semi(10.5),
                    TEAL,
                );
                let host_rect = Rect::from_min_max(
                    Pos2::new(rect.left() + 4.0, rect.top()),
                    Pos2::new(rect.right() - cw - 14.0, rect.top() + 20.0),
                );
                draw_fit(
                    p,
                    host_rect,
                    Align2::LEFT_CENTER,
                    &h.host,
                    f_reg(11.5),
                    TEXT_SOFT,
                );
                let bar = Rect::from_min_size(
                    Pos2::new(rect.left() + 4.0, rect.bottom() - 6.0),
                    Vec2::new(w - 8.0, 2.5),
                );
                p.rect_filled(bar, CornerRadius::same(1), MISSING);
                let fw = (bar.width() * (h.count as f32 / max as f32)).max(5.0);
                p.rect_filled(
                    Rect::from_min_size(bar.min, Vec2::new(fw.min(bar.width()), 2.5)),
                    CornerRadius::same(1),
                    if i == 0 { ACCENT } else { TEAL },
                );
            }
            if t.host_counts.len() > 12 {
                ui.label(
                    RichText::new(format!("+ {} more hosts", t.host_counts.len() - 12))
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            }
        });
}

fn info_card(ui: &mut Ui, t: &TrackersUi) {
    Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("HOW LISTS WORK").font(f_semi(10.0)).color(FAINT));
            ui.add_space(7.0);
            let steps: [(&str, String); 5] = [
                ("Sources", format!("Enabled lists are fetched from GitHub. Refresh happens automatically every {} hours.", t.auto_refresh_hours.max(1))),
                ("Merging", "Every source is parsed, normalized, and de-duplicated. HTTP, HTTPS, and UDP trackers are kept.".to_owned()),
                ("New torrents", "The merged list is attached to each new magnet or .torrent when it is added. Running torrents keep their original tracker set.".to_owned()),
                ("Per-torrent trackers", "Open a torrent and select the Trackers tab to see each tracker's Working or Error status, seeds, peers, supplied peer addresses and next announce timer. Trackers reannounce automatically on their timer; right-click one tracker to reannounce it, right-click a torrent row for all trackers of selected torrents, or use Reannounce All in the Trackers tab.".to_owned()),
                ("VPN gate", "Tracker requests go through the torrent engine, so they also wait for a verified VPN route.".to_owned()),
            ];
            for (i, (title, body)) in steps.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(ir.center(), 9.0, PANEL2);
                    ui.painter().text(ir.center(), Align2::CENTER_CENTER, format!("{}", i + 1), f_semi(9.5), TEAL);
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(*title).font(f_semi(11.5)).color(TEXT_SOFT));
                        ui.add(egui::Label::new(RichText::new(body).font(f_reg(11.0)).color(MUTED)).wrap());
                    });
                });
                ui.add_space(7.0);
            }
        });
}
