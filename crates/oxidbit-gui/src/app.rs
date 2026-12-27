//! Application shell: panels, navigation, top bar, sidebar, status bar, modals and toasts.

use crate::peerblock::{PeerBlockState, peerblock_view};
use crate::settings::{SettingsState, settings_view};
use crate::theme::*;
use crate::trackers::{TrackersState, trackers_view};
use crate::transfers::{
    CategoryFilter, StatusFilter, TransfersState, category_count, matches_category, matches_status,
    status_count, transfers_view,
};
use crate::vpn::vpn_view;
use crate::*;
use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Panel,
    Pos2, Rect, RichText, Sense, Shadow, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    Transfers,
    Vpn,
    PeerBlock,
    Trackers,
    Settings,
}

impl View {
    fn label(self) -> &'static str {
        match self {
            Self::Transfers => "Transfers",
            Self::Vpn => "VPN Gate",
            Self::PeerBlock => "PeerBlocker",
            Self::Trackers => "Trackers",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Clone, Debug)]
struct RemoveTarget {
    id: usize,
    name: String,
    delete_files: bool,
}

pub struct OxidBitApp {
    model: UiModel,
    actions: Vec<UiAction>,
    view: View,
    transfers: TransfersState,
    peerblock: PeerBlockState,
    trackers: TrackersState,
    settings: SettingsState,
    add_modal_open: bool,
    add_input: String,
    add_error: Option<String>,
    remove_target: Option<RemoveTarget>,
    close_requested: bool,
    ctx: egui::Context,
}

impl OxidBitApp {
    pub fn new(cc: &eframe::CreationContext<'_>, model: UiModel) -> Self {
        install_theme(&cc.egui_ctx);
        let settings = SettingsState::new(&model);
        let mut app = Self {
            model,
            actions: Vec::new(),
            view: View::Transfers,
            transfers: TransfersState::default(),
            peerblock: PeerBlockState::default(),
            trackers: TrackersState::default(),
            settings,
            add_modal_open: false,
            add_input: String::new(),
            add_error: None,
            remove_target: None,
            close_requested: false,
            ctx: cc.egui_ctx.clone(),
        };
        if let Ok(demo_view) = std::env::var("OXIDBIT_DEMO_VIEW") {
            app.set_view_by_name(&demo_view);
        }
        app
    }

    /// Replace the UI snapshot pushed by the backend.
    pub fn set_model(&mut self, model: UiModel) {
        self.model = model;
        self.ctx.request_repaint();
    }

    /// Drain actions produced by user interaction.
    pub fn take_actions(&mut self) -> Vec<UiAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn is_close_requested(&self) -> bool {
        self.close_requested
    }

    /// Select a top-level view by name (used by the demo screenshot harness).
    pub fn set_view_by_name(&mut self, name: &str) {
        self.add_modal_open = false;
        self.add_error = None;
        match name.to_ascii_lowercase().as_str() {
            "vpn" | "gate" | "vpn_gate" => self.view = View::Vpn,
            "peerblock" | "peer_block" | "peerblocker" | "blocker" | "blocklist" => {
                self.view = View::PeerBlock
            }
            "trackers" | "tracker" => self.view = View::Trackers,
            "settings" | "setting" => self.view = View::Settings,
            "add" => {
                self.view = View::Transfers;
                self.add_modal_open = true;
            }
            _ => self.view = View::Transfers,
        }
    }

    /// Select a torrent row (used by the demo harness; the real app selects rows interactively).
    pub fn select_torrent(&mut self, id: usize) {
        self.transfers.selected_id = Some(id);
        self.transfers.last_requested_id = Some(id);
    }

    /// Switch the bottom detail tab by name (demo/screenshot helper).
    pub fn set_detail_tab_by_name(&mut self, name: &str) {
        self.transfers.detail_tab = match name.to_ascii_lowercase().as_str() {
            "speed" | "speedgraph" | "speed_graph" | "graph" => {
                crate::transfers::DetailTab::SpeedGraph
            }
            "pieces" => crate::transfers::DetailTab::Pieces,
            "peers" => crate::transfers::DetailTab::Peers,
            "trackers" => crate::transfers::DetailTab::Trackers,
            "files" => crate::transfers::DetailTab::Files,
            _ => crate::transfers::DetailTab::General,
        };
    }

    /// Open the remove-confirmation modal for a torrent (demo/screenshot helper).
    pub fn open_remove_modal_for(&mut self, id: usize) {
        if let Some(t) = self.model.torrents.iter().find(|t| t.id == id) {
            self.remove_target = Some(RemoveTarget {
                id: t.id,
                name: t.name.clone(),
                delete_files: false,
            });
        }
    }

    /// Open the Add Magnet / Torrent modal programmatically.
    pub fn open_add_modal(&mut self) {
        self.add_modal_open = true;
        self.add_error = None;
    }

    fn sync_selection(&mut self) {
        let pending_still_there = self
            .transfers
            .selected_pending_id
            .filter(|id| self.model.pending.iter().any(|p| p.id == *id));
        self.transfers.selected_pending_id = pending_still_there;
        if self.transfers.selected_pending_id.is_some() {
            // A pending add is selected: the Remove button acts on it, not on a torrent.
            self.transfers.selected_id = None;
            self.transfers.last_requested_id = None;
            return;
        }
        let still_there = self
            .transfers
            .selected_id
            .filter(|id| self.model.torrents.iter().any(|t| t.id == *id));
        let selected = still_there.or_else(|| {
            self.model
                .torrents
                .iter()
                .find(|t| {
                    matches!(
                        t.state,
                        TorrentStateUi::Downloading
                            | TorrentStateUi::Metadata
                            | TorrentStateUi::Initializing
                    )
                })
                .or_else(|| self.model.torrents.first())
                .map(|t| t.id)
        });
        self.transfers.selected_id = selected;
        if selected != self.transfers.last_requested_id {
            self.transfers.last_requested_id = selected;
            if let Some(id) = selected {
                self.actions.push(UiAction::SelectTorrent(id));
            }
        }
    }

    fn handle_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<String> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_string_lossy().into_owned())
                .collect()
        });
        if !dropped.is_empty() {
            self.actions.push(UiAction::AddDroppedFiles(dropped));
        }
    }

    // -----------------------------------------------------------------------
    // Top bar
    // -----------------------------------------------------------------------

    fn top_bar(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let cy = rect.center().y;
        painter.line_segment(
            [
                Pos2::new(rect.left(), rect.bottom() - 0.5),
                Pos2::new(rect.right(), rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, BORDER_SOFT),
        );

        // Brand block.
        let logo = Rect::from_min_size(Pos2::new(rect.left() + 14.0, cy - 12.0), Vec2::splat(24.0));
        paint_logo(&painter, logo);
        let mut x = logo.right() + 9.0;
        let name_font = f_bold(16.0);
        let name = "OxidBit";
        painter.text(
            Pos2::new(x, cy),
            Align2::LEFT_CENTER,
            name,
            name_font.clone(),
            TEXT,
        );
        x += measure(&painter, name, &name_font) + 8.0;

        let version = if self.model.version.trim().is_empty() {
            env!("CARGO_PKG_VERSION")
        } else {
            self.model.version.trim()
        };
        let ver_txt = format!("v{}", version.trim_start_matches('v'));
        let ver_rect = paint_pill_at(
            &painter,
            Pos2::new(x, cy),
            Align2::LEFT_CENTER,
            &ver_txt,
            f_semi(10.0),
            Color32::from_rgb(255, 190, 140),
            ACCENT_SOFT,
            Some(ACCENT_BORDER),
        );
        x = ver_rect.right() + 10.0;
        let left_end = x;

        // Metric chips, right aligned.
        let session = &self.model.session;
        let chips: [(&str, String); 4] = [
            ("CPU", format!("{:.1}%", session.cpu_percent.max(0.0))),
            ("RAM", format!("{:.1} MB", session.ram_mb.max(0.0))),
            ("I/O", format!("{:.1} MB/s", session.disk_mb_s.max(0.0))),
            ("Tokio", format!("{} workers", session.workers)),
        ];
        let chip_font_l = f_reg(10.0);
        let chip_font_v = f_semi(11.0);
        let mut chip_rects: Vec<(Rect, &str, String)> = Vec::with_capacity(4);
        let mut cx = rect.right() - 12.0;
        for (label, value) in chips.iter().rev() {
            let w = measure(&painter, label, &chip_font_l)
                + measure(&painter, value, &chip_font_v)
                + 26.0;
            let chip = Rect::from_min_size(Pos2::new(cx - w, cy - 12.0), Vec2::new(w, 24.0));
            chip_rects.push((chip, label, value.clone()));
            cx = chip.left() - 6.0;
        }
        let right_start = cx + 6.0;
        for (chip, label, value) in chip_rects {
            painter.rect_filled(chip, CornerRadius::same(6), PANEL3);
            painter.rect_stroke(
                chip,
                CornerRadius::same(6),
                Stroke::new(1.0, BORDER_SOFT),
                StrokeKind::Inside,
            );
            let lw = measure(&painter, label, &chip_font_l);
            let tw = lw + measure(&painter, &value, &chip_font_v) + 6.0;
            let tx = chip.center().x - tw * 0.5;
            painter.text(
                Pos2::new(tx, cy),
                Align2::LEFT_CENTER,
                label,
                chip_font_l.clone(),
                FAINT,
            );
            painter.text(
                Pos2::new(tx + lw + 6.0, cy),
                Align2::LEFT_CENTER,
                &value,
                chip_font_v.clone(),
                TEXT_SOFT,
            );
        }

        // Center navigation.
        let items = [
            View::Transfers,
            View::Vpn,
            View::PeerBlock,
            View::Trackers,
            View::Settings,
        ];
        let nav_font = f_semi(12.0);
        let nav_widths: Vec<f32> = items
            .iter()
            .map(|v| measure(&painter, v.label(), &nav_font) + 24.0)
            .collect();
        let nav_gap = 4.0;
        let nav_total: f32 = nav_widths.iter().sum::<f32>() + nav_gap * (items.len() - 1) as f32;
        let centered = rect.center().x - nav_total * 0.5;
        let mut nx = if centered >= left_end + 28.0 && centered + nav_total <= right_start - 16.0 {
            centered
        } else {
            left_end + 18.0
        };
        let show_tagline = nx - left_end > 190.0;
        if show_tagline {
            let tag_font = f_reg(11.0);
            let tag = "Rust engine · IOCP · Zero-copy";
            painter.text(
                Pos2::new(left_end + 2.0, cy - 1.0),
                Align2::LEFT_CENTER,
                tag,
                tag_font.clone(),
                FAINT,
            );
        }

        for (i, view) in items.iter().enumerate() {
            let w = nav_widths[i];
            let nr = Rect::from_min_size(Pos2::new(nx, cy - 13.0), Vec2::new(w, 26.0));
            let id = ui.scope_id().with(("top_nav", i));
            let resp = ui.interact(nr, id, Sense::click());
            let active = self.view == *view;
            let hovered = resp.hovered();
            if active {
                painter.rect_filled(nr, CornerRadius::same(6), ACCENT_SOFT);
                painter.rect_stroke(
                    nr,
                    CornerRadius::same(6),
                    Stroke::new(1.0, ACCENT_BORDER),
                    StrokeKind::Inside,
                );
            } else if hovered {
                painter.rect_filled(nr, CornerRadius::same(6), ROW_HOVER);
            }
            let color = if active {
                Color32::from_rgb(255, 196, 146)
            } else if hovered {
                TEXT
            } else {
                MUTED
            };
            painter.text(
                nr.center(),
                Align2::CENTER_CENTER,
                view.label(),
                nav_font.clone(),
                color,
            );
            if active {
                let indicator = Rect::from_center_size(
                    Pos2::new(nr.center().x, nr.bottom() - 1.0),
                    Vec2::new(18.0, 2.0),
                );
                painter.rect_filled(indicator, CornerRadius::same(1), ACCENT);
            }
            if resp.clicked() {
                self.view = *view;
            }
            if hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            nx += w + nav_gap;
        }
    }

    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.line_segment(
            [
                Pos2::new(rect.right() - 0.5, rect.top()),
                Pos2::new(rect.right() - 0.5, rect.bottom()),
            ],
            Stroke::new(1.0, BORDER_SOFT),
        );

        let pad_x = 10.0;
        let bottom_h = 210.0;
        let top_rect =
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - bottom_h));
        let section_rect = top_rect.shrink2(Vec2::new(pad_x, 8.0));
        let inner_w = (section_rect.width() - 6.0).max(60.0);

        let view = &mut self.view;
        let transfers = &mut self.transfers;
        let model = &self.model;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(section_rect)
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("ox_sidebar_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        section_label(ui, "STATUS");
                        for filter in StatusFilter::ALL {
                            let count = status_count(&model.torrents, filter);
                            let selected =
                                *view == View::Transfers && transfers.status_filter == filter;
                            let resp = sidebar_row(
                                ui,
                                inner_w,
                                filter.label(),
                                Some(count),
                                selected,
                                Some(filter.color()),
                                0.0,
                            );
                            if resp.clicked() {
                                *view = View::Transfers;
                                transfers.status_filter = filter;
                            }
                        }
                        ui.add_space(8.0);
                        section_label(ui, "CATEGORIES");
                        let all_selected = *view == View::Transfers
                            && transfers.category_filter == CategoryFilter::All;
                        let total = model.torrents.len();
                        if sidebar_row(ui, inner_w, "All", Some(total), all_selected, None, 0.0)
                            .clicked()
                        {
                            *view = View::Transfers;
                            transfers.category_filter = CategoryFilter::All;
                        }
                        for cat in [
                            CategoryUi::Software,
                            CategoryUi::Media,
                            CategoryUi::Games,
                            CategoryUi::Uncategorized,
                        ] {
                            let count = category_count(&model.torrents, cat);
                            let selected = *view == View::Transfers
                                && transfers.category_filter == CategoryFilter::Category(cat);
                            let resp = sidebar_row(
                                ui,
                                inner_w,
                                cat.label(),
                                Some(count),
                                selected,
                                None,
                                0.0,
                            );
                            if resp.clicked() {
                                *view = View::Transfers;
                                transfers.category_filter = CategoryFilter::Category(cat);
                            }
                        }
                        ui.add_space(8.0);
                        section_label(ui, "TRACKERS");
                        if model.trackers.host_counts.is_empty() {
                            let (r, _) =
                                ui.allocate_exact_size(Vec2::new(inner_w, 26.0), Sense::hover());
                            ui.painter().text(
                                Pos2::new(r.left() + 10.0, r.center().y),
                                Align2::LEFT_CENTER,
                                "No tracker lists yet",
                                f_reg(11.0),
                                FAINT,
                            );
                        } else {
                            let hosts: Vec<HostCountUi> =
                                model.trackers.host_counts.iter().take(6).cloned().collect();
                            for host in hosts {
                                let resp = sidebar_row(
                                    ui,
                                    inner_w,
                                    &host.host,
                                    Some(host.count),
                                    false,
                                    None,
                                    2.0,
                                );
                                if resp.clicked() {
                                    *view = View::Trackers;
                                }
                            }
                        }
                        ui.add_space(4.0);
                    });
            },
        );

        // Bottom: engine metrics + VPN strip, pinned above the status bar.
        let bot_rect = Rect::from_min_max(
            Pos2::new(rect.left() + pad_x, rect.bottom() - bottom_h + 2.0),
            Pos2::new(rect.right() - pad_x, rect.bottom() - 8.0),
        );
        let view = &mut self.view;
        let model = &self.model;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(bot_rect)
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.set_width(bot_rect.width());
                ui.spacing_mut().item_spacing.y = 0.0;
                engine_metrics(ui, model, bot_rect.width());
                ui.add_space(8.0);
                vpn_strip(ui, model, bot_rect.width(), view);
            },
        );

        // Activity filter counts are shown directly on rows.
        let _ = (matches_status, matches_category);
    }

    // -----------------------------------------------------------------------
    // Modals
    // -----------------------------------------------------------------------

    fn draw_add_modal(&mut self, ctx: &egui::Context) {
        if !self.add_modal_open {
            return;
        }
        let vpn_open = self.model.vpn.gate_open;
        let vpn_direct = self.model.vpn.mode == VpnModeUi::Direct;
        let modal = egui::Modal::new(Id::unique("ox_add_modal"))
            .backdrop_color(Color32::from_rgba_unmultiplied(2, 5, 9, 195))
            .frame(
                Frame::NONE
                    .fill(PANEL2)
                    .stroke(Stroke::new(1.0, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(margin(22, 22, 18, 18))
                    .shadow(Shadow {
                        offset: [0, 12],
                        blur: 32,
                        spread: 0,
                        color: Color32::from_black_alpha(150),
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(552.0);
                let mut close = false;

                // Fixed-height rows: an unbounded `with_layout` row makes the
                // self-sizing modal grow every frame until it leaves the screen.
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                        ui.painter().rect_filled(ir, CornerRadius::same(8), ACCENT_SOFT);
                        ui.painter().rect_stroke(
                            ir,
                            CornerRadius::same(8),
                            Stroke::new(1.0, ACCENT_BORDER),
                            StrokeKind::Inside,
                        );
                        paint_icon(ui.painter(), ir.shrink(8.0), Icon::Plus, ACCENT);
                        ui.add_space(2.0);
                        ui.vertical(|ui| {
                            ui.add_space(-3.0);
                            ui.label(RichText::new("Add Magnet / Torrent").font(f_bold(18.0)).color(TEXT));
                            ui.label(
                                RichText::new("Paste a magnet link, a .torrent URL, or a local .torrent path.")
                                    .font(f_reg(12.0))
                                    .color(MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(ui, Icon::Close, Some("Close"), ButtonKind::Ghost, true, 28.0).clicked() {
                                close = true;
                            }
                        });
                    },
                );

                ui.add_space(12.0);

                if vpn_direct && vpn_open {
                    banner(
                        ui,
                        Icon::Globe,
                        YELLOW,
                        YELLOW_SOFT,
                        YELLOW_BORDER,
                        "Direct connection (no VPN).",
                        "The download starts on your normal internet connection.",
                    );
                } else if vpn_direct {
                    banner(
                        ui,
                        Icon::Globe,
                        YELLOW,
                        YELLOW_SOFT,
                        YELLOW_BORDER,
                        "Starting direct connection.",
                        "The download starts as soon as the engine is ready.",
                    );
                } else if vpn_open {
                    banner(
                        ui,
                        Icon::ShieldCheck,
                        GREEN,
                        GREEN_SOFT,
                        GREEN_BORDER,
                        "VPN verified.",
                        "The download starts as soon as the torrent is added.",
                    );
                } else {
                    banner(
                        ui,
                        Icon::Lock,
                        YELLOW,
                        YELLOW_SOFT,
                        YELLOW_BORDER,
                        "VPN gate is closed.",
                        "Additions wait in a secure queue and start only after VPN verification.",
                    );
                }

                ui.add_space(10.0);
                // Long magnets have no spaces. Keep the input at a fixed height
                // and scroll instead of letting the dialog grow with the text.
                let resp = egui::ScrollArea::vertical()
                    .id_salt("ox_add_input_scroll")
                    .max_height(132.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let width = ui.available_width();
                        text_area(
                            ui,
                            "ox_add_input",
                            &mut self.add_input,
                            "magnet:?xt=urn:btih:...\nhttps://example.org/file.torrent\nD:\\Torrents\\file.torrent",
                            width,
                            4,
                        )
                    })
                    .inner;
                if resp.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                    let _ = self.try_submit_add(&mut close);
                }

                if let Some(err) = &self.add_error {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(err).font(f_reg(11.5)).color(RED));
                    });
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    paint_icon(ui.painter(), Rect::from_center_size(ui.cursor().left_center() + Vec2::new(7.0, 0.0), Vec2::splat(13.0)), Icon::File, FAINT);
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new("Tip: drag a .torrent file onto the window at any time.")
                            .font(f_reg(11.0))
                            .color(FAINT),
                    );
                });

                ui.add_space(14.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if button_sized(ui, "Add", Some(Icon::Plus), ButtonKind::Primary, true, 32.0, 12.5, 92.0).clicked() {
                            let _ = self.try_submit_add(&mut close);
                        }
                        if button(ui, "Choose .torrent", Some(Icon::File), ButtonKind::Secondary, true).clicked() {
                            self.actions.push(UiAction::PickTorrentFile);
                            close = true;
                        }
                        if button(ui, "Cancel", None, ButtonKind::Ghost, true).clicked() {
                            close = true;
                        }
                    },
                );

                close
            });

        if modal.inner || modal.should_close() {
            self.add_modal_open = false;
            self.add_error = None;
        }
    }

    fn try_submit_add(&mut self, close: &mut bool) -> bool {
        let input = self.add_input.trim().to_owned();
        if input.is_empty() {
            self.add_error =
                Some("Paste a magnet link, a .torrent URL, or a .torrent file path.".to_owned());
            return false;
        }
        let lower = input.to_ascii_lowercase();
        let valid = lower.starts_with("magnet:?")
            || lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.ends_with(".torrent")
            || std::path::Path::new(&input).exists();
        if !valid {
            self.add_error = Some(
                "That does not look like a magnet link, an http(s) URL, or a .torrent file path."
                    .to_owned(),
            );
            return false;
        }
        self.actions.push(UiAction::AddInput { input });
        self.add_input.clear();
        self.add_error = None;
        *close = true;
        true
    }

    fn draw_remove_modal(&mut self, ctx: &egui::Context) {
        let Some(target) = self.remove_target.clone() else {
            return;
        };
        let mut delete_files = target.delete_files;
        let mut close = false;
        let mut removed = false;

        let modal = egui::Modal::new(Id::unique("ox_remove_modal"))
            .backdrop_color(Color32::from_rgba_unmultiplied(2, 5, 9, 190))
            .frame(
                Frame::NONE
                    .fill(PANEL2)
                    .stroke(Stroke::new(1.0, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(margin(22, 22, 18, 18))
                    .shadow(Shadow {
                        offset: [0, 12],
                        blur: 28,
                        spread: 0,
                        color: Color32::from_black_alpha(150),
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                    ui.painter().rect_filled(ir, CornerRadius::same(8), RED_SOFT);
                    ui.painter().rect_stroke(
                        ir,
                        CornerRadius::same(8),
                        Stroke::new(1.0, RED_BORDER),
                        StrokeKind::Inside,
                    );
                    paint_icon(ui.painter(), ir.shrink(8.0), Icon::Trash, RED);
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.add_space(-3.0);
                        ui.label(RichText::new("Remove torrent?").font(f_bold(17.0)).color(TEXT));
                        let shown = fit_text(ui.painter(), &target.name, &f_reg(12.0), 360.0);
                        ui.label(RichText::new(shown).font(f_reg(12.0)).color(MUTED));
                    });
                });

                ui.add_space(14.0);
                let (row, resp) = ui.allocate_exact_size(Vec2::new(430.0, 28.0), Sense::click());
                let hovered = resp.hovered();
                if hovered {
                    ui.painter().rect_filled(row, CornerRadius::same(6), ROW_HOVER);
                }
                let box_rect = Rect::from_min_size(Pos2::new(row.left() + 6.0, row.center().y - 8.0), Vec2::splat(16.0));
                ui.painter().rect_filled(box_rect, CornerRadius::same(4), if delete_files { RED } else { INPUT });
                ui.painter().rect_stroke(
                    box_rect,
                    CornerRadius::same(4),
                    Stroke::new(1.0, if delete_files { RED } else { BORDER_STRONG }),
                    StrokeKind::Inside,
                );
                if delete_files {
                    paint_icon(ui.painter(), box_rect.shrink(3.0), Icon::Check, WHITE);
                }
                ui.painter().text(
                    Pos2::new(box_rect.right() + 10.0, row.center().y),
                    Align2::LEFT_CENTER,
                    "Also delete downloaded files",
                    f_reg(12.5),
                    TEXT_SOFT,
                );
                if resp.clicked() {
                    delete_files = !delete_files;
                }
                if hovered {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }

                ui.add_space(8.0);
                if delete_files {
                    banner(
                        ui,
                        Icon::Alert,
                        RED,
                        RED_SOFT,
                        RED_BORDER,
                        "Files will be deleted permanently.",
                        "The downloaded data for this torrent will be removed from disk. This cannot be undone.",
                    );
                } else {
                    ui.label(
                        RichText::new("Downloaded files will stay on disk.")
                            .font(f_reg(11.5))
                            .color(FAINT),
                    );
                }

                ui.add_space(16.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if button(ui, "Remove", Some(Icon::Trash), ButtonKind::Danger, true).clicked() {
                            removed = true;
                            close = true;
                        }
                        if button(ui, "Cancel", None, ButtonKind::Secondary, true).clicked() {
                            close = true;
                        }
                    },
                );
            });

        if removed {
            self.actions.push(UiAction::Remove {
                id: target.id,
                delete_files,
            });
            self.remove_target = None;
        } else if close || modal.should_close() {
            self.remove_target = None;
        } else if let Some(t) = self.remove_target.as_mut() {
            t.delete_files = delete_files;
        }
    }
}

impl eframe::App for OxidBitApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) {
            self.close_requested = true;
        }
        self.handle_dropped(&ctx);
        self.sync_selection();

        Panel::top("ox_top")
            .exact_size(TOP_H)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(TOP))
            .show(ui, |ui| self.top_bar(ui));

        Panel::bottom("ox_status")
            .exact_size(STATUS_H)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(TOP))
            .show(ui, |ui| status_bar(ui, &self.model));

        Panel::left("ox_sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(SIDE))
            .show(ui, |ui| self.sidebar(ui));

        CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(BG_MAIN)
                    .inner_margin(margin(12, 12, 10, 10)),
            )
            .show(ui, |ui| match self.view {
                View::Transfers => {
                    transfers_view(ui, &self.model, &mut self.transfers, &mut self.actions)
                }
                View::Vpn => vpn_view(ui, &self.model, &mut self.actions),
                View::PeerBlock => {
                    peerblock_view(ui, &self.model, &mut self.peerblock, &mut self.actions)
                }
                View::Trackers => {
                    trackers_view(ui, &self.model, &mut self.trackers, &mut self.actions)
                }
                View::Settings => {
                    settings_view(ui, &self.model, &mut self.settings, &mut self.actions)
                }
            });

        if std::mem::take(&mut self.transfers.open_add_modal) {
            self.add_modal_open = true;
            self.add_error = None;
        }
        if let Some((id, name)) = self.transfers.remove_request.take() {
            self.remove_target = Some(RemoveTarget {
                id,
                name,
                delete_files: false,
            });
        }
        if std::mem::take(&mut self.transfers.goto_settings) {
            self.view = View::Settings;
        }

        self.draw_add_modal(&ctx);
        self.draw_remove_modal(&ctx);
        draw_toasts(&ctx, &self.model);

        ctx.request_repaint_after(Duration::from_millis(200));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }
}

// ---------------------------------------------------------------------------
// Sidebar pieces
// ---------------------------------------------------------------------------

fn sidebar_row(
    ui: &mut Ui,
    width: f32,
    label: &str,
    count: Option<usize>,
    selected: bool,
    dot: Option<Color32>,
    indent: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 27.0), Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(5), ROW_SELECTED);
        let edge = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 6.0),
            Vec2::new(2.0, rect.height() - 12.0),
        );
        painter.rect_filled(edge, CornerRadius::same(1), TEAL);
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(5), ROW_HOVER);
    }
    let mut tx = rect.left() + 10.0 + indent;
    if let Some(color) = dot {
        painter.circle_filled(Pos2::new(tx + 3.0, rect.center().y), 3.2, color);
        tx += 13.0;
    }
    let count_w = if let Some(c) = count {
        let s = c.to_string();
        let w = measure(painter, &s, &f_reg(11.0));
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.center().y),
            Align2::RIGHT_CENTER,
            s,
            f_reg(11.0),
            if selected { TEXT_SOFT } else { FAINT },
        );
        w + 8.0
    } else {
        0.0
    };
    let label_rect = Rect::from_min_max(
        Pos2::new(tx, rect.top()),
        Pos2::new(rect.right() - 10.0 - count_w, rect.bottom()),
    );
    let font = if selected { f_semi(12.0) } else { f_reg(12.0) };
    draw_fit(
        painter,
        label_rect,
        Align2::LEFT_CENTER,
        label,
        font,
        if selected { TEXT } else { TEXT_SOFT },
    );
    if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn engine_metrics(ui: &mut Ui, model: &UiModel, width: f32) {
    let frame = Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(margin(10, 10, 8, 8));
    frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let inner = (width - 20.0).max(80.0);
        ui.set_width(inner);
        ui.set_min_width(inner);
        ui.set_max_width(inner);

        // Header
        let (hrect, _) = ui.allocate_exact_size(Vec2::new(inner, 17.0), Sense::hover());
        let p = ui.painter();
        paint_dot(
            p,
            Pos2::new(hrect.left() + 4.0, hrect.center().y),
            3.0,
            ACCENT,
        );
        p.text(
            Pos2::new(hrect.left() + 13.0, hrect.center().y),
            Align2::LEFT_CENTER,
            "OXIDBIT ENGINE",
            f_semi(9.5),
            Color32::from_rgb(232, 158, 104),
        );
        paint_pill_at(
            p,
            Pos2::new(hrect.right(), hrect.center().y),
            Align2::RIGHT_CENTER,
            "RUST",
            f_semi(9.0),
            TEAL,
            TEAL_SOFT,
            Some(TEAL_DIM),
        );

        let active = model
            .torrents
            .iter()
            .filter(|t| {
                matches!(
                    t.state,
                    TorrentStateUi::Downloading
                        | TorrentStateUi::Seeding
                        | TorrentStateUi::Metadata
                        | TorrentStateUi::Initializing
                )
            })
            .count();
        let total = model.torrents.len();
        let (guard_label, guard_color, guard_frac) = leak_guard_display(&model.vpn);
        let dht = model.session.dht_nodes;
        let workers = model.session.workers;
        metric_row(
            ui,
            inner,
            "DHT Nodes",
            &dht.to_string(),
            (dht as f32 / 600.0).clamp(0.03, 1.0),
            TEAL,
        );
        metric_row(
            ui,
            inner,
            "Active Torrents",
            &format!("{active} / {total}"),
            if total > 0 {
                active as f32 / total as f32
            } else {
                0.0
            },
            ACCENT,
        );
        metric_row(
            ui,
            inner,
            "Listen Port",
            &model.session.listen_port.to_string(),
            if model.session.engine_running {
                1.0
            } else {
                0.0
            },
            GREEN,
        );
        metric_row(
            ui,
            inner,
            "Leak Guard",
            guard_label,
            guard_frac,
            guard_color,
        );
        metric_row(
            ui,
            inner,
            "Tokio Workers",
            &workers.to_string(),
            (workers as f32 / 32.0).clamp(0.0, 1.0),
            Color32::from_rgb(120, 140, 220),
        );
    });
}

fn leak_guard_display(vpn: &VpnUi) -> (&'static str, Color32, f32) {
    if vpn.mode == VpnModeUi::Direct {
        ("OFF", FAINT, 0.0)
    } else if vpn.gate_open && vpn.leak_guard_armed {
        ("ARMED", GREEN, 1.0)
    } else if vpn.leak_guard_armed {
        ("HOLDING", YELLOW, 0.55)
    } else if vpn.gate_open {
        ("ACTIVE", GREEN, 1.0)
    } else {
        ("IDLE", FAINT, 0.04)
    }
}

fn metric_row(ui: &mut Ui, width: f32, label: &str, value: &str, frac: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
    let p = ui.painter();
    let value_font = f_semi(10.5);
    let value_w = measure(p, value, &value_font).min(width * 0.52);
    p.text(
        Pos2::new(rect.left() + 1.0, rect.center().y - 1.5),
        Align2::LEFT_CENTER,
        label,
        f_reg(10.8),
        MUTED,
    );
    let vr = Rect::from_min_max(
        Pos2::new(rect.left() + width * 0.42, rect.top()),
        Pos2::new(rect.right(), rect.bottom()),
    );
    draw_fit(
        p,
        vr,
        Align2::RIGHT_CENTER,
        value,
        value_font,
        if color == FAINT { MUTED } else { TEXT_SOFT },
    );
    let _ = value_w;
    let bar_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 1.0, rect.bottom() - 4.0),
        Vec2::new(width - 2.0, 2.0),
    );
    p.rect_filled(
        bar_rect,
        CornerRadius::same(1),
        Color32::from_rgb(22, 33, 44),
    );
    let fw = (bar_rect.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 4.0 } else { 0.0 });
    if fw > 0.0 {
        p.rect_filled(
            Rect::from_min_size(bar_rect.min, Vec2::new(fw.min(bar_rect.width()), 2.0)),
            CornerRadius::same(1),
            color,
        );
    }
}

fn vpn_strip(ui: &mut Ui, model: &UiModel, width: f32, view: &mut View) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 42.0), Sense::click());
    let vpn = &model.vpn;
    let (label, sub, fg, bg, border, icon) = if vpn.mode == VpnModeUi::Direct {
        if vpn.gate_open {
            (
                "DIRECT CONNECTION",
                "No VPN · normal internet connection".to_owned(),
                YELLOW,
                YELLOW_SOFT,
                YELLOW_BORDER,
                Icon::Globe,
            )
        } else {
            (
                "DIRECT STARTING",
                "Preparing engine for your normal connection…".to_owned(),
                YELLOW,
                YELLOW_SOFT,
                YELLOW_BORDER,
                Icon::Globe,
            )
        }
    } else if vpn.checking && !vpn.gate_open {
        (
            "VPN CHECKING",
            "Verifying VPN adapter, route and exit IP…".to_owned(),
            YELLOW,
            YELLOW_SOFT,
            YELLOW_BORDER,
            Icon::Shield,
        )
    } else if vpn.gate_open {
        let mode = match vpn.mode {
            VpnModeUi::NordApp => vpn.adapter_name.as_deref().unwrap_or("NordVPN"),
            VpnModeUi::BuiltIn => "WireGuard",
            VpnModeUi::Direct => "Direct",
        };
        let exit = vpn.exit_ip.as_deref().unwrap_or("exit verified");
        (
            "VPN VERIFIED",
            format!("{mode} · {exit}"),
            GREEN,
            GREEN_SOFT,
            GREEN_BORDER,
            Icon::ShieldCheck,
        )
    } else {
        (
            "VPN CLOSED",
            "Torrents held · click to fix".to_owned(),
            RED,
            RED_SOFT,
            RED_BORDER,
            Icon::ShieldAlert,
        )
    };
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, if hovered { fg } else { border }),
        StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 20.0, rect.center().y),
        Vec2::splat(18.0),
    );
    paint_icon(p, icon_rect, icon, fg);
    let text_left = rect.left() + 38.0;
    let chevron_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 15.0, rect.center().y),
        Vec2::splat(12.0),
    );
    paint_icon(p, chevron_rect, Icon::ChevronRight, fade(fg, 190));
    let max_text_w = (chevron_rect.left() - 6.0 - text_left).max(20.0);
    p.text(
        Pos2::new(text_left, rect.top() + 12.0),
        Align2::LEFT_CENTER,
        label,
        f_semi(10.5),
        fg,
    );
    let sub_rect = Rect::from_min_max(
        Pos2::new(text_left, rect.top() + 19.0),
        Pos2::new(text_left + max_text_w, rect.bottom() - 3.0),
    );
    draw_fit(
        p,
        sub_rect,
        Align2::LEFT_CENTER,
        &sub,
        f_reg(10.0),
        fade(TEXT_SOFT, 210),
    );
    if resp.clicked() {
        *view = View::Vpn;
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

// ---------------------------------------------------------------------------
// Status bar
// ---------------------------------------------------------------------------

fn status_bar(ui: &mut Ui, model: &UiModel) {
    let rect = ui.max_rect();
    let p = ui.painter().clone();
    let cy = rect.center().y;
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.top() + 0.5),
            Pos2::new(rect.right(), rect.top() + 0.5),
        ],
        Stroke::new(1.0, BORDER_SOFT),
    );

    // Right side: VPN pill + speeds.
    let vpn = &model.vpn;
    let (vlabel, vcolor, vbg, vborder) = if vpn.mode == VpnModeUi::Direct {
        ("No VPN", YELLOW, YELLOW_SOFT, YELLOW_BORDER)
    } else if vpn.checking && !vpn.gate_open {
        ("VPN Checking", YELLOW, YELLOW_SOFT, YELLOW_BORDER)
    } else if vpn.gate_open {
        ("VPN Verified", GREEN, GREEN_SOFT, GREEN_BORDER)
    } else {
        ("VPN Closed", RED, RED_SOFT, RED_BORDER)
    };
    let vfont = f_semi(10.5);
    let vw = measure(&p, vlabel, &vfont) + 28.0;
    let vpn_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 12.0 - vw, cy - 10.0),
        Vec2::new(vw, 20.0),
    );
    p.rect_filled(vpn_rect, CornerRadius::same(10), vbg);
    p.rect_stroke(
        vpn_rect,
        CornerRadius::same(10),
        Stroke::new(1.0, vborder),
        StrokeKind::Inside,
    );
    p.circle_filled(Pos2::new(vpn_rect.left() + 10.0, cy), 3.0, vcolor);
    p.text(
        Pos2::new(vpn_rect.left() + 18.0, cy),
        Align2::LEFT_CENTER,
        vlabel,
        vfont,
        vcolor,
    );

    let font = f_reg(11.0);
    let font_semi = f_semi(11.0);
    let total_dl = format_bytes(model.session.total_downloaded);
    let total_ul = format_bytes(model.session.total_uploaded);
    let dl_speed = format_speed(model.session.download_bps);
    let ul_speed = format_speed(model.session.upload_bps);
    let up_str = format!("↑ {ul_speed} · {total_ul}");
    let down_str = format!("↓ {dl_speed} · {total_dl}");
    let up_w = measure(&p, &up_str, &font_semi);
    let down_w = measure(&p, &down_str, &font_semi);
    let mut rx = vpn_rect.left() - 16.0;

    // Optional external IP, between the VPN pill and the speed readouts so it
    // sits in the bottom-right corner and stays visible at minimum width.
    if model.settings.show_external_ip {
        let (ip_text, ip_color) = match (&vpn.external_ip, vpn.external_ip_source) {
            (Some(ip), ExternalIpSourceUi::Vpn) => (format!("External IP {ip}"), TEAL),
            (Some(ip), ExternalIpSourceUi::Direct) => {
                (format!("External IP {ip} · direct"), YELLOW)
            }
            _ => ("External IP —".to_owned(), FAINT),
        };
        let ip_font = f_semi(10.5);
        let ip_w = measure(&p, &ip_text, &ip_font);
        p.text(
            Pos2::new(rx, cy),
            Align2::RIGHT_CENTER,
            &ip_text,
            ip_font,
            ip_color,
        );
        rx -= ip_w + 14.0;
    }

    p.text(
        Pos2::new(rx, cy),
        Align2::RIGHT_CENTER,
        &up_str,
        font_semi.clone(),
        GREEN,
    );
    rx -= up_w + 14.0;
    p.text(
        Pos2::new(rx, cy),
        Align2::RIGHT_CENTER,
        &down_str,
        font_semi.clone(),
        TEAL,
    );
    rx -= down_w + 14.0;

    // Left side: engine + guard + DHT, clipped before the right section.
    let max_left = rx - 10.0;
    let start_x = rect.left() + 12.0;
    let mut x = start_x;
    let engine_on = model.session.engine_running;
    p.circle_filled(
        Pos2::new(x + 4.0, cy),
        3.2,
        if engine_on { GREEN } else { FAINT },
    );
    x += 12.0;
    let port_text = format!("Port {}", model.session.listen_port);
    p.text(
        Pos2::new(x, cy),
        Align2::LEFT_CENTER,
        &port_text,
        font_semi.clone(),
        TEXT_SOFT,
    );
    x += measure(&p, &port_text, &font_semi) + 12.0;

    let listen_default = if engine_on { "Listening" } else { "Stopped" };
    let listen = if model.session.listen_status.trim().is_empty() {
        listen_default
    } else {
        model.session.listen_status.trim()
    };
    let mut push_segment = |dot_color: Color32, text: &str, color: Color32, semi: bool| {
        let f = if semi {
            font_semi.clone()
        } else {
            font.clone()
        };
        let w = measure(&p, text, &f);
        if x + w + 22.0 <= max_left {
            paint_dot(&p, Pos2::new(x + 3.0, cy), 2.2, dot_color);
            p.text(Pos2::new(x + 11.0, cy), Align2::LEFT_CENTER, text, f, color);
            x += 11.0 + w + 12.0;
        }
    };
    push_segment(GREEN, listen, MUTED, false);
    let (guard_text, guard_color) = if vpn.mode == VpnModeUi::Direct {
        ("Leak guard: off", FAINT)
    } else if vpn.leak_guard_armed && !vpn.gate_open {
        ("Leak guard: holding engine", YELLOW)
    } else if vpn.gate_open && vpn.leak_guard_armed {
        ("Leak guard: armed", GREEN)
    } else if vpn.gate_open {
        ("Leak guard: active", GREEN)
    } else {
        ("Leak guard: idle", FAINT)
    };
    push_segment(guard_color, guard_text, MUTED, false);
    let dht_text = format!("DHT: {} nodes", model.session.dht_nodes);
    push_segment(
        if model.session.dht_nodes > 0 {
            TEAL
        } else {
            FAINT
        },
        &dht_text,
        MUTED,
        false,
    );
}

// ---------------------------------------------------------------------------
// Toasts and banners
// ---------------------------------------------------------------------------

fn draw_toasts(ctx: &egui::Context, model: &UiModel) {
    if model.notices.is_empty() {
        return;
    }
    let notices: Vec<&NoticeUi> = model.notices.iter().rev().take(3).collect();
    egui::Area::new(Id::unique("ox_toasts"))
        .order(egui::Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-14.0, -(STATUS_H + 12.0)))
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_max_width(410.0);
            ui.vertical(|ui| {
                for n in notices.into_iter().rev() {
                    let (fg, bg, border, icon) = match n.level {
                        NoticeLevel::Info => (TEAL, TEAL_SOFT, TEAL_DIM, Icon::Shield),
                        NoticeLevel::Success => (GREEN, GREEN_SOFT, GREEN_BORDER, Icon::Check),
                        NoticeLevel::Warning => (YELLOW, YELLOW_SOFT, YELLOW_BORDER, Icon::Clock),
                        NoticeLevel::Error => (RED, RED_SOFT, RED_BORDER, Icon::Alert),
                    };
                    Frame::NONE
                        .fill(PANEL2)
                        .stroke(Stroke::new(1.0, border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(margin(12, 14, 10, 10))
                        .shadow(Shadow {
                            offset: [0, 6],
                            blur: 18,
                            spread: 0,
                            color: Color32::from_black_alpha(120),
                        })
                        .show(ui, |ui| {
                            ui.set_max_width(372.0);
                            ui.horizontal(|ui| {
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                                ui.painter().circle_filled(ir.center(), 11.0, bg);
                                paint_icon(ui.painter(), ir.shrink(5.5), icon, fg);
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&n.message).font(f_reg(12.0)).color(TEXT),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                    ui.add_space(6.0);
                }
            });
        });
}

/// Inline callout used in modals and views.
pub(crate) fn banner(
    ui: &mut Ui,
    icon: Icon,
    fg: Color32,
    bg: Color32,
    border: Color32,
    title: &str,
    body: &str,
) {
    Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(margin(12, 12, 9, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                paint_icon(ui.painter(), ir, icon, fg);
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.add_space(-3.0);
                    ui.label(RichText::new(title).font(f_semi(12.0)).color(fg));
                    if !body.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(body).font(f_reg(11.5)).color(TEXT_SOFT),
                            )
                            .wrap(),
                        );
                    }
                });
            });
        });
}

/// Helper used by views to paint a page title with subtitle.
pub(crate) fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(f_bold(21.0)).color(TEXT));
    ui.add_space(-2.0);
    ui.label(RichText::new(subtitle).font(f_reg(12.0)).color(MUTED));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(model: UiModel) -> OxidBitApp {
        OxidBitApp {
            settings: SettingsState::new(&model),
            model,
            actions: Vec::new(),
            view: View::Transfers,
            transfers: TransfersState::default(),
            peerblock: PeerBlockState::default(),
            trackers: TrackersState::default(),
            add_modal_open: false,
            add_input: String::new(),
            add_error: None,
            remove_target: None,
            close_requested: false,
            ctx: egui::Context::default(),
        }
    }

    fn run_modal_frame(
        ctx: &egui::Context,
        app: &mut OxidBitApp,
        screen: Rect,
        events: Vec<egui::Event>,
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let output = ctx.run_pass(raw, |ctx| {
            app.draw_add_modal(ctx);
            app.draw_remove_modal(ctx);
        });
        output.drop_without_applying_deltas();
    }

    fn modal_rect(ctx: &egui::Context, id: &str) -> Rect {
        ctx.memory(|m| m.area_rect(Id::unique(id)))
            .unwrap_or_else(|| panic!("missing modal area {id}"))
    }

    /// The Add dialog must keep its size while it is open, including after a
    /// click in the input and with a long magnet link in it. It used to grow
    /// every frame until it left the window.
    #[test]
    fn add_modal_stays_inside_small_window_with_long_magnet() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let mut long_magnet = String::from(
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=OxidBit+Layout+Test",
        );
        for i in 0..40 {
            long_magnet.push_str(&format!(
                "&tr=udp%3A%2F%2Ftracker.example.org%3A1337%2Fannounce{i}"
            ));
        }
        let mut app = test_app(UiModel::default());
        app.add_modal_open = true;
        app.add_input = long_magnet;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));

        for _ in 0..5 {
            run_modal_frame(&ctx, &mut app, screen, Vec::new());
        }
        let settled = modal_rect(&ctx, "ox_add_modal");

        // Click in the middle of the magnet input.
        let pos = Pos2::new(settled.center().x, settled.top() + 175.0);
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        };
        let release = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        };
        run_modal_frame(
            &ctx,
            &mut app,
            screen,
            vec![egui::Event::PointerMoved(pos), press],
        );
        run_modal_frame(&ctx, &mut app, screen, vec![release]);
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "clicking the magnet input must focus it"
        );

        for _ in 0..120 {
            run_modal_frame(&ctx, &mut app, screen, Vec::new());
        }
        let after = modal_rect(&ctx, "ox_add_modal");
        assert!(
            screen.contains_rect(after),
            "Add modal {after:?} must stay inside the {screen:?} window"
        );
        assert!(
            (after.height() - settled.height()).abs() < 0.5,
            "Add modal height changed from {} to {} while open",
            settled.height(),
            after.height()
        );
        assert!(
            after.height() <= 480.0,
            "Add modal height {} must not grow with the magnet text",
            after.height()
        );
    }

    /// The Remove dialog uses the same fixed-height button row.
    #[test]
    fn remove_modal_stays_inside_small_window() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let mut app = test_app(UiModel::default());
        app.remove_target = Some(RemoveTarget {
            id: 7,
            name: "Ubuntu 26.04.1 LTS Desktop (amd64).iso".to_owned(),
            delete_files: false,
        });
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));
        for _ in 0..5 {
            run_modal_frame(&ctx, &mut app, screen, Vec::new());
        }
        let settled = modal_rect(&ctx, "ox_remove_modal");
        for _ in 0..120 {
            run_modal_frame(&ctx, &mut app, screen, Vec::new());
        }
        let after = modal_rect(&ctx, "ox_remove_modal");
        assert!(
            screen.contains_rect(after),
            "Remove modal {after:?} must stay inside the {screen:?} window"
        );
        assert!(
            (after.height() - settled.height()).abs() < 0.5,
            "Remove modal height changed from {} to {} while open",
            settled.height(),
            after.height()
        );
    }

    fn run_transfers_frame(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        screen: Rect,
        events: Vec<egui::Event>,
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let output = ctx.run_pass(raw, |ctx| {
            let mut ui = Ui::new(
                ctx.clone(),
                Id::unique("ox_transfers_test_ui"),
                UiBuilder::new()
                    .max_rect(screen)
                    .layout(Layout::top_down(Align::Min)),
            );
            transfers_view(&mut ui, model, state, actions);
        });
        output.drop_without_applying_deltas();
    }

    fn pending_model(id: u64) -> UiModel {
        let mut model = UiModel::default();
        model.pending.push(PendingUi {
            id,
            label: "Magnet 75CEC5EF".to_owned(),
            state: "Resolving magnet metadata…".to_owned(),
            error: None,
        });
        model
    }

    /// A pending magnet row has a visible remove button that cancels the add.
    #[test]
    fn pending_row_remove_button_emits_remove_pending() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = pending_model(42);
        let mut state = TransfersState::default();
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let remove = ctx
            .read_response(Id::unique(("ox_pending_remove", 42u64)))
            .expect("pending row remove button must exist");
        assert!(remove.rect.width() >= 20.0 && remove.rect.height() >= 20.0);
        let pos = remove.rect.center();
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        };
        let release = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        };
        run_transfers_frame(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            vec![egui::Event::PointerMoved(pos), press],
        );
        run_transfers_frame(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            vec![release],
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, UiAction::RemovePending { id: 42 })),
            "remove button must emit RemovePending, got {actions:?}"
        );
    }

    #[test]
    fn remove_selected_handles_pending_and_torrent_rows() {
        let mut model = UiModel::default();
        model.pending.push(PendingUi {
            id: 9,
            label: "Magnet 75CEC5EF".to_owned(),
            state: "Waiting for VPN".to_owned(),
            error: None,
        });
        model.torrents.push(TorrentUi {
            id: 7,
            name: "Ubuntu".to_owned(),
            ..Default::default()
        });
        let mut state = TransfersState::default();
        let mut actions = Vec::new();

        state.selected_pending_id = Some(9);
        crate::transfers::remove_selected(&model, &mut state, &mut actions);
        assert!(matches!(
            actions.as_slice(),
            [UiAction::RemovePending { id: 9 }]
        ));
        assert_eq!(state.selected_pending_id, None);
        assert!(state.remove_request.is_none());

        state.selected_id = Some(7);
        crate::transfers::remove_selected(&model, &mut state, &mut actions);
        assert_eq!(state.remove_request.as_ref().map(|(id, _)| *id), Some(7));
        assert_eq!(actions.len(), 1);
    }

    #[test]
    fn sync_selection_keeps_pending_target_until_it_is_removed() {
        let mut model = pending_model(9);
        model.torrents.push(TorrentUi {
            id: 7,
            name: "Ubuntu".to_owned(),
            ..Default::default()
        });
        let mut app = test_app(model);
        app.transfers.selected_pending_id = Some(9);
        app.transfers.selected_id = Some(7);
        app.sync_selection();
        assert_eq!(app.transfers.selected_pending_id, Some(9));
        assert_eq!(app.transfers.selected_id, None);

        app.model.pending.clear();
        app.sync_selection();
        assert_eq!(app.transfers.selected_pending_id, None);
        assert_eq!(app.transfers.selected_id, Some(7));
    }
}
