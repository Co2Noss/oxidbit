//! PeerBlocker view: master switch, PeerBlock P2P list sources, merge info, IP tester.

use crate::app::page_header;
use crate::theme::*;
use crate::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Key, Layout, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

#[derive(Clone, Debug, Default)]
pub struct PeerBlockState {
    new_url: String,
    new_name: String,
    test_ip: String,
    error: Option<String>,
    test_error: Option<String>,
}

pub(crate) fn peerblock_view(
    ui: &mut Ui,
    model: &UiModel,
    state: &mut PeerBlockState,
    actions: &mut Vec<UiAction>,
) {
    let b = &model.peerblock;
    ScrollArea::vertical()
        .id_salt("ox_peerblock_view_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let full_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    page_header(
                        ui,
                        "PeerBlocker",
                        "PeerBlock P2P lists block listed peers in both directions.",
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        if b.refreshing {
                            "Refreshing…"
                        } else {
                            "Refresh Now"
                        },
                        Some(Icon::Refresh),
                        ButtonKind::Primary,
                        !b.refreshing,
                    )
                    .clicked()
                    {
                        actions.push(UiAction::RefreshBlocklists);
                    }
                    if b.refreshing {
                        spinner(ui, 16.0, ACCENT);
                    }
                    let auto = if b.auto_refresh_hours == 0 {
                        "Auto refresh off".to_owned()
                    } else {
                        format!("Auto every {}h", b.auto_refresh_hours)
                    };
                    pill(ui, &auto, MUTED, PANEL2, Some(BORDER));
                });
            });
            ui.add_space(10.0);

            // ---- Stats strip ----
            let enabled_count = b.sources.iter().filter(|s| s.enabled).count();
            let next_text = if b.auto_refresh_hours == 0 {
                "disabled".to_owned()
            } else {
                format_ago(b.next_refresh_unix)
            };
            let blocked_total = b.blocked_incoming.saturating_add(b.blocked_outgoing);
            let blocked_sub = if b.engine_active {
                format!("{} in · {} out", b.blocked_incoming, b.blocked_outgoing)
            } else {
                "engine not running".to_owned()
            };
            let stats: [(&str, String, String, Color32); 4] = [
                (
                    "ACTIVE RANGES",
                    b.merged_ranges.to_string(),
                    format!("{} list entries merged", b.total_entries),
                    if b.enabled { TEAL } else { FAINT },
                ),
                (
                    "BLOCKED PEERS",
                    blocked_total.to_string(),
                    blocked_sub,
                    if blocked_total > 0 { TEAL } else { MUTED },
                ),
                (
                    "ACTIVE SOURCES",
                    format!("{enabled_count} / {}", b.sources.len()),
                    "P2P lists enabled".to_owned(),
                    TEXT,
                ),
                (
                    "LAST REFRESH",
                    format_ago(b.last_refresh_unix),
                    if b.refreshing {
                        "refreshing now…".to_owned()
                    } else {
                        format!("next {next_text}")
                    },
                    if b.last_refresh_unix.is_some() {
                        TEXT
                    } else {
                        FAINT
                    },
                ),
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
                        mode_card(ui, b, actions);
                        ui.add_space(10.0);
                        sources_card(ui, b, actions);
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
                        test_card(ui, b, state, actions);
                        ui.add_space(10.0);
                        info_card(ui, b);
                        ui.add_space(10.0);
                        formats_card(ui);
                    },
                );
            });
            ui.add_space(8.0);
        });
}

fn mode_card(ui: &mut Ui, b: &PeerBlockUi, actions: &mut Vec<UiAction>) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("BLOCKING MODE").font(f_semi(10.0)).color(FAINT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if b.engine_active {
                        dot_pill(ui, "Active in engine", GREEN, GREEN_SOFT, Some(GREEN_BORDER), GREEN);
                    } else if b.enabled {
                        dot_pill(ui, "Enabled · starts with engine", YELLOW, YELLOW_SOFT, Some(YELLOW_BORDER), YELLOW);
                    } else {
                        dot_pill(ui, "Off", FAINT, PANEL2, Some(BORDER), FAINT);
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(44.0, 26.0), Sense::hover());
                let sw = Rect::from_center_size(rect.center(), Vec2::new(38.0, 21.0));
                let hit = ui.interact(rect, ui.scope_id().with("ox_peerblock_master"), Sense::click());
                draw_switch(ui, sw, b.enabled, hit.hovered());
                if hit.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if hit.clicked() {
                    actions.push(UiAction::SetPeerBlockEnabled(!b.enabled));
                }
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Block listed peers").font(f_semi(13.0)).color(TEXT));
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "The engine refuses incoming and outgoing peer connections to every listed IP range. When the merged list changes, the engine restarts through the VPN gate.",
                            )
                            .font(f_reg(11.0))
                            .color(MUTED),
                        )
                        .wrap(),
                    );
                });
            });
            if !b.enabled {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Blocking is off. No blocklist is loaded into the engine.")
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            }
            if let Some(err) = b.sources.iter().find_map(|s| {
                if s.enabled && s.status.to_ascii_lowercase().starts_with("error") {
                    Some(format!("{}: {}", s.name, s.status))
                } else {
                    None
                }
            }) {
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(RichText::new(err).font(f_reg(11.0)).color(RED))
                        .wrap(),
                );
            }
        });
}

fn draw_switch(ui: &Ui, rect: Rect, on: bool, hovered: bool) {
    let p = ui.painter();
    let track = if on {
        if hovered {
            Color32::from_rgb(33, 134, 128)
        } else {
            TEAL_DIM
        }
    } else if hovered {
        Color32::from_rgb(32, 47, 62)
    } else {
        Color32::from_rgb(25, 38, 51)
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
        if on {
            Color32::from_rgb(235, 255, 252)
        } else {
            TEXT_SOFT
        },
    );
}

fn sources_card(ui: &mut Ui, b: &PeerBlockUi, actions: &mut Vec<UiAction>) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("BLOCKLIST SOURCES")
                        .font(f_semi(10.0))
                        .color(FAINT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let enabled = b.sources.iter().filter(|s| s.enabled).count();
                    ui.label(
                        RichText::new(format!("{enabled} of {} enabled", b.sources.len()))
                            .font(f_reg(10.5))
                            .color(FAINT),
                    );
                });
            });
            ui.add_space(8.0);
            if b.sources.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("No blocklist sources configured.")
                        .font(f_reg(12.0))
                        .color(MUTED),
                );
                ui.add_space(8.0);
                return;
            }
            let w = ui.available_width();
            for (i, source) in b.sources.iter().enumerate() {
                source_row(ui, w, source, actions);
                if i + 1 < b.sources.len() {
                    ui.add_space(6.0);
                }
            }
        });
}

fn source_row(ui: &mut Ui, width: f32, s: &BlockSourceUi, actions: &mut Vec<UiAction>) {
    let height = 70.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter().clone();
    let (bg, border) = if resp.hovered() {
        (Color32::from_rgb(15, 24, 33), BORDER)
    } else {
        (PANEL3, BORDER_SOFT)
    };
    p.rect_filled(rect, CornerRadius::same(7), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    // Toggle.
    let sw_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 16.0, rect.top() + 16.0),
        Vec2::new(36.0, 20.0),
    );
    let hit = Rect::from_center_size(sw_rect.center(), Vec2::new(46.0, 30.0));
    let tr = ui.interact(
        hit,
        ui.scope_id().with(("ox_block_switch", s.id.as_str())),
        Sense::click(),
    );
    draw_switch(ui, sw_rect, s.enabled, tr.hovered());
    if tr.clicked() {
        actions.push(UiAction::ToggleBlocklistSource {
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

    // Name.
    draw_fit(
        &p,
        Rect::from_min_max(
            Pos2::new(tx, rect.top() + 7.0),
            Pos2::new(tx + tw, rect.top() + 25.0),
        ),
        Align2::LEFT_CENTER,
        &s.name,
        f_semi(12.5),
        fade(if s.enabled { TEXT } else { TEXT_SOFT }, alpha),
    );

    // URL, bundled note, or local path.
    let url_rect = Rect::from_min_max(
        Pos2::new(tx, rect.top() + 26.0),
        Pos2::new(tx + tw, rect.top() + 42.0),
    );
    let fitted_url = fit_text(&p, &s.url, &f_mono(10.5), tw);
    if let Some(link) = &s.link {
        let url_hit = ui.interact(
            url_rect,
            ui.scope_id().with(("ox_block_url", s.id.as_str())),
            Sense::click(),
        );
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
            actions.push(UiAction::OpenUrl(link.clone()));
        }
    } else {
        p.text(
            Pos2::new(tx, url_rect.center().y),
            Align2::LEFT_CENTER,
            &fitted_url,
            f_mono(10.5),
            fade(MUTED, alpha),
        );
    }

    // Status line.
    let status_y = rect.top() + 54.0;
    let status_lower = s.status.to_ascii_lowercase();
    let is_error = status_lower.starts_with("error");
    let (status_text, status_color): (String, Color32) = if is_error {
        (s.status.clone(), RED)
    } else if !s.enabled {
        (format!("{}  ·  disabled", s.kind), FAINT)
    } else {
        let updated = match s.last_updated_unix {
            Some(ts) => format!("  ·  updated {}", format_ago(Some(ts))),
            None => String::new(),
        };
        let prefix = if !s.status.is_empty() && !s.status.eq_ignore_ascii_case("ok") {
            format!("{}  ·  ", s.status)
        } else {
            String::new()
        };
        let unit = if s.entry_count != s.range_count && s.entry_count > 0 {
            format!("{} entries · {} ranges", s.entry_count, s.range_count)
        } else {
            format!("{} ranges", s.range_count)
        };
        (format!("{prefix}{}  ·  {unit}{updated}", s.kind), MUTED)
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

    // Range count badge (top right).
    let count_text = s.range_count.to_string();
    let count_fg = if s.range_count > 0 { TEAL } else { FAINT };
    let _ = paint_pill_at(
        &p,
        Pos2::new(rect.right() - 12.0, rect.top() + 18.0),
        Align2::RIGHT_CENTER,
        &count_text,
        f_semi(10.5),
        count_fg,
        if s.range_count > 0 { TEAL_SOFT } else { PANEL2 },
        Some(if s.range_count > 0 { TEAL_DIM } else { BORDER }),
    );

    // Open link + remove buttons (bottom right).
    if let Some(link) = &s.link {
        let link_r = Rect::from_center_size(
            Pos2::new(rect.right() - 58.0, rect.top() + 52.0),
            Vec2::splat(24.0),
        );
        let lr = ui.interact(
            link_r,
            ui.scope_id().with(("ox_block_open", s.id.as_str())),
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
            actions.push(UiAction::OpenUrl(link.clone()));
        }
        if lr.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    if !s.builtin {
        let rm_r = Rect::from_center_size(
            Pos2::new(rect.right() - 28.0, rect.top() + 52.0),
            Vec2::splat(24.0),
        );
        let rr = ui.interact(
            rm_r,
            ui.scope_id().with(("ox_block_remove", s.id.as_str())),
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
            actions.push(UiAction::RemoveBlocklistSource { id: s.id.clone() });
        }
        if rr.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
}

fn add_source_card(ui: &mut Ui, state: &mut PeerBlockState, actions: &mut Vec<UiAction>) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("ADD A P2P LIST").font(f_semi(10.0)).color(FAINT));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Paste a direct URL to a PeerBlock P2P list (plain text or .gz), or import a .p2p file from disk.",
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
                "ox_block_new_url",
                &mut state.new_url,
                "https://example.org/blocklist.p2p",
                (w - 22.0).max(160.0),
            );
            let mut enter = url_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = inner_gap;
                let name_w = (w - btn_w - inner_gap - 3.0).max(120.0);
                text_input(ui, "ox_block_new_name", &mut state.new_name, "Short name (optional)", name_w - 20.0);
                if button_sized(ui, "Add P2P List", Some(Icon::Plus), ButtonKind::Primary, true, 31.0, 12.0, btn_w).clicked() {
                    enter = true;
                }
            });

            if enter {
                let url = state.new_url.trim().to_owned();
                let name = state.new_name.trim().to_owned();
                let lower = url.to_ascii_lowercase();
                if url.is_empty() {
                    state.error = Some("Paste a blocklist URL first.".to_owned());
                } else if !(lower.starts_with("http://") || lower.starts_with("https://")) || !url.contains('.') {
                    state.error = Some("Enter a full http(s) URL to a P2P list.".to_owned());
                } else {
                    actions.push(UiAction::AddBlocklistSource {
                        url,
                        name: if name.is_empty() { None } else { Some(name) },
                    });
                    state.new_url.clear();
                    state.new_name.clear();
                    state.error = None;
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if button(ui, "Import .p2p / .txt / .gz File", Some(Icon::File), ButtonKind::Secondary, true).clicked() {
                    actions.push(UiAction::ImportBlocklistFile);
                }
                ui.label(
                    RichText::new("Stored locally, no upload.")
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            });
            if let Some(err) = &state.error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).font(f_reg(11.0)).color(RED));
            }
            ui.add_space(5.0);
            ui.label(
                RichText::new("Sources: Naunter/BT_BlockLists, robertoschiavone/blocklist (I-Blocklist P2P merge), f1lby/p2pblocklists.")
                    .font(f_reg(10.5))
                    .color(FAINT),
            );
        });
}

fn test_card(
    ui: &mut Ui,
    b: &PeerBlockUi,
    state: &mut PeerBlockState,
    actions: &mut Vec<UiAction>,
) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("TEST AN IP ADDRESS").font(f_semi(10.0)).color(FAINT));
            ui.add_space(5.0);
            ui.add(
                egui::Label::new(
                    RichText::new("Check an IPv4 or IPv6 address against the enabled lists.")
                        .font(f_reg(11.0))
                        .color(MUTED),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            let w = ui.available_width();
            let btn_w = 78.0_f32;
            let input_w = (w - btn_w - 14.0).max(120.0);
            let resp = text_input(ui, "ox_block_test_ip", &mut state.test_ip, "203.0.113.5 or 2001:db8::1", input_w);
            let mut go = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let ip = state.test_ip.trim().to_owned();
                if button_sized(ui, "Check IP", Some(Icon::Search), ButtonKind::Secondary, !ip.is_empty(), 31.0, 11.5, 104.0).clicked() {
                    go = true;
                }
            });
            if go {
                let ip = state.test_ip.trim().to_owned();
                if ip.is_empty() {
                    state.test_error = Some("Enter an IP address to test.".to_owned());
                } else {
                    actions.push(UiAction::TestBlocklistIp { ip });
                    state.test_error = None;
                }
            }
            if let Some(err) = &state.test_error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).font(f_reg(11.0)).color(RED));
            }
            if let Some(ip) = &b.test_ip {
                ui.add_space(6.0);
                match b.test_blocked {
                    Some(true) => {
                        if b.enabled {
                            dot_pill(ui, "BLOCKED", RED, RED_SOFT, Some(RED_BORDER), RED);
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{ip} is listed. The engine refuses peer connections to it."))
                                        .font(f_reg(11.5))
                                        .color(TEXT_SOFT),
                                )
                                .wrap(),
                            );
                        } else {
                            dot_pill(ui, "LISTED · BLOCKING OFF", YELLOW, YELLOW_SOFT, Some(YELLOW_BORDER), YELLOW);
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{ip} is listed in enabled lists, but the master switch is Off. The engine does not enforce the list."))
                                        .font(f_reg(11.5))
                                        .color(TEXT_SOFT),
                                )
                                .wrap(),
                            );
                        }
                        if !b.test_sources.is_empty() {
                            let names = b.test_sources.join(", ");
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Matched in: {names}"))
                                        .font(f_reg(10.5))
                                        .color(MUTED),
                                )
                                .wrap(),
                            );
                        }
                    }
                    Some(false) => {
                        dot_pill(ui, "NOT LISTED", GREEN, GREEN_SOFT, Some(GREEN_BORDER), GREEN);
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{ip} is not in any enabled list."))
                                    .font(f_reg(11.5))
                                    .color(TEXT_SOFT),
                            )
                            .wrap(),
                        );
                    }
                    None => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{} is not a valid IP address.", b.test_ip.clone().unwrap_or_default()))
                                    .font(f_reg(11.5))
                                    .color(RED),
                            )
                            .wrap(),
                        );
                    }
                }
            }
        });
}

fn info_card(ui: &mut Ui, b: &PeerBlockUi) {
    Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("HOW BLOCKING WORKS").font(f_semi(10.0)).color(FAINT));
            ui.add_space(7.0);
            let steps: [(&str, String); 4] = [
                ("Sources", format!("Enabled lists download from GitHub or load from disk. OxidBit refreshes them automatically every {} hours.", b.auto_refresh_hours.max(1))),
                ("Merging", format!("Every range is parsed, sorted, and merged into one canonical P2P file ({} ranges, {}).", b.merged_ranges, format_bytes(b.merged_bytes))),
                ("Enforcement", "The engine checks the list for incoming and outgoing peer connections. Listed peers are dropped before data moves.".to_owned()),
                ("Live updates", "When the merged list changes, OxidBit restarts the engine through the VPN gate so the new list takes effect.".to_owned()),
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

fn formats_card(ui: &mut Ui) {
    Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(14, 14, 12, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("SUPPORTED LIST FORMATS")
                    .font(f_semi(10.0))
                    .color(FAINT),
            );
            ui.add_space(6.0);
            for line in [
                "PeerBlock P2P: name:startIP-endIP (plain or gzip)",
                "Single ranges and CIDR lines: 1.2.3.0/24, 2001:db8::/32",
                "One IP per line, IPv4 and IPv6 both accepted",
                "Lines starting with # are comments",
            ] {
                ui.horizontal(|ui| {
                    paint_icon(
                        ui.painter(),
                        Rect::from_center_size(
                            ui.cursor().left_center() + Vec2::new(6.0, 0.0),
                            Vec2::splat(11.0),
                        ),
                        Icon::Check,
                        TEAL,
                    );
                    ui.add_space(16.0);
                    ui.add(
                        egui::Label::new(RichText::new(line).font(f_reg(11.0)).color(MUTED)).wrap(),
                    );
                });
                ui.add_space(3.0);
            }
        });
}

fn format_bytes(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}
