//! Application shell: panels, navigation, top bar, sidebar, status bar, modals and toasts.

use crate::peerblock::{PeerBlockState, peerblock_view};
use crate::settings::{SettingsState, settings_view};
use crate::theme::*;
use crate::trackers::{TrackersState, trackers_view};
use crate::transfers::{
    CategoryFilter, DetailTab, StatusFilter, TransfersState, clear_torrent_selection,
    select_single_torrent, selected_torrent_ids, status_count, toolbar, tracker_status_color,
    transfers_view,
};
use crate::updates::{badge_colors, top_bar_badge_text, top_bar_badge_tooltip};
use crate::vpn::vpn_view;
use crate::*;
use eframe::egui::{
    self, Align, Align2, CentralPanel, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Panel,
    Pos2, Rect, Response, RichText, Sense, Shadow, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    Transfers,
    Vpn,
    PeerBlock,
    Trackers,
    Statistics,
    Settings,
}

impl View {
    fn label(self) -> &'static str {
        match self {
            Self::Transfers => "Transfers",
            Self::Vpn => "VPN Gate",
            Self::PeerBlock => "PeerBlocker",
            Self::Trackers => "Trackers",
            Self::Statistics => "Statistics",
            Self::Settings => "Settings",
        }
    }
}

const TOP_NAV_ITEMS: [View; 6] = [
    View::Transfers,
    View::Vpn,
    View::PeerBlock,
    View::Trackers,
    View::Statistics,
    View::Settings,
];

#[derive(Clone, Debug)]
struct RemoveTarget {
    ids: Vec<usize>,
    label: String,
    delete_files: bool,
}

const WINDOW_CONTROL_WIDTH: f32 = 46.0;
const WINDOW_RESIZE_EDGE: f32 = 5.0;
const WINDOW_RESIZE_CORNER: f32 = 10.0;
const WINDOW_CLOSE_HOVER: Color32 = Color32::from_rgb(196, 43, 28);
const WINDOW_CLOSE_PRESSED: Color32 = Color32::from_rgb(150, 30, 20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowControl {
    Minimize,
    Maximize,
    Close,
}

impl WindowControl {
    fn tooltip(self, maximized: bool) -> &'static str {
        match self {
            Self::Minimize => "Minimize",
            Self::Maximize if maximized => "Restore",
            Self::Maximize => "Maximize",
            Self::Close => "Close",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowControlLayout {
    minimize: Rect,
    maximize: Rect,
    close: Rect,
}

impl WindowControlLayout {
    fn new(bar: Rect) -> Self {
        let right = bar.right();
        let rect = |index: f32| {
            Rect::from_min_max(
                Pos2::new(right - WINDOW_CONTROL_WIDTH * index, bar.top()),
                Pos2::new(
                    right - WINDOW_CONTROL_WIDTH * (index - 1.0),
                    bar.bottom(),
                ),
            )
        };
        Self {
            minimize: rect(3.0),
            maximize: rect(2.0),
            close: rect(1.0),
        }
    }

    fn left(&self) -> f32 {
        self.minimize.left()
    }

    fn items(&self) -> [(WindowControl, Rect); 3] {
        [
            (WindowControl::Minimize, self.minimize),
            (WindowControl::Maximize, self.maximize),
            (WindowControl::Close, self.close),
        ]
    }
}

/// Viewport command sent directly by the title bar. Minimize and Close are
/// requests to the app shell instead, so it can hide the window to the tray.
fn window_control_command(
    control: WindowControl,
    maximized: bool,
) -> Option<egui::ViewportCommand> {
    match control {
        WindowControl::Minimize | WindowControl::Close => None,
        WindowControl::Maximize => Some(egui::ViewportCommand::Maximized(!maximized)),
    }
}

/// Edge and corner strips that resize the borderless window with the OS.
/// Caption buttons own the top-right corner, so the north edge stops at their
/// left edge, the east edge starts below the top bar, and there is no
/// north-east corner handle.
fn window_resize_regions(
    screen: Rect,
    controls: WindowControlLayout,
) -> Vec<(Rect, egui::viewport::ResizeDirection, CursorIcon)> {
    use egui::viewport::ResizeDirection as Dir;
    let edge = WINDOW_RESIZE_EDGE
        .min(screen.width() * 0.25)
        .min(screen.height() * 0.25);
    let corner = WINDOW_RESIZE_CORNER
        .min(screen.width() * 0.25)
        .min(screen.height() * 0.25);
    let (l, r, t, b) = (screen.left(), screen.right(), screen.top(), screen.bottom());
    let north_end = controls.left().clamp(l + corner, r - corner);
    let east_start = controls.close.bottom().clamp(t + corner, b - corner);
    let mut regions: Vec<(Rect, egui::viewport::ResizeDirection, CursorIcon)> =
        Vec::with_capacity(7);
    let mut push = |rect: Rect, direction: egui::viewport::ResizeDirection, cursor: CursorIcon| {
        if rect.width() > 0.0 && rect.height() > 0.0 {
            regions.push((rect, direction, cursor));
        }
    };
    push(
        Rect::from_min_max(Pos2::new(l, t), Pos2::new(l + corner, t + corner)),
        Dir::NorthWest,
        CursorIcon::ResizeNwSe,
    );
    push(
        Rect::from_min_max(Pos2::new(l, b - corner), Pos2::new(l + corner, b)),
        Dir::SouthWest,
        CursorIcon::ResizeNeSw,
    );
    push(
        Rect::from_min_max(Pos2::new(r - corner, b - corner), Pos2::new(r, b)),
        Dir::SouthEast,
        CursorIcon::ResizeNwSe,
    );
    push(
        Rect::from_min_max(
            Pos2::new(l + corner, t),
            Pos2::new(north_end, t + edge),
        ),
        Dir::North,
        CursorIcon::ResizeVertical,
    );
    push(
        Rect::from_min_max(
            Pos2::new(l + corner, b - edge),
            Pos2::new(r - corner, b),
        ),
        Dir::South,
        CursorIcon::ResizeVertical,
    );
    push(
        Rect::from_min_max(
            Pos2::new(l, t + corner),
            Pos2::new(l + edge, b - corner),
        ),
        Dir::West,
        CursorIcon::ResizeHorizontal,
    );
    push(
        Rect::from_min_max(
            Pos2::new(r - edge, east_start),
            Pos2::new(r, b - corner),
        ),
        Dir::East,
        CursorIcon::ResizeHorizontal,
    );
    regions
}

fn window_resize_handles(ui: &Ui, screen: Rect, controls: WindowControlLayout) {
    if screen.width() < 120.0 || screen.height() < 120.0 {
        return;
    }
    for (i, (rect, direction, cursor)) in
        window_resize_regions(screen, controls).into_iter().enumerate()
    {
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("ox_window_resize", i)),
            Sense::click_and_drag(),
        );
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        if resp.drag_started() {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
    }
}

fn top_bar_drag(ui: &Ui, rect: Rect, id: Id, maximized: bool) {
    if rect.width() < 4.0 || rect.height() < 4.0 {
        return;
    }
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if resp.double_clicked() {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
}

/// Title-bar regions that move the window. The brand area is split around the
/// optional update pill so clicks on the pill never start a window drag.
fn top_bar_drag_rects(
    bar: Rect,
    nav_start: f32,
    nav_end: f32,
    controls_left: f32,
    badge_hit: Option<Rect>,
) -> Vec<Rect> {
    let mut rects = Vec::new();
    let mut push = |min_x: f32, max_x: f32| {
        let min_x = min_x.clamp(bar.left(), bar.right());
        let max_x = max_x.clamp(bar.left(), bar.right());
        if max_x - min_x >= 4.0 {
            rects.push(Rect::from_min_max(
                Pos2::new(min_x, bar.top()),
                Pos2::new(max_x, bar.bottom()),
            ));
        }
    };
    let left_limit = (nav_start - 4.0).clamp(bar.left(), bar.right());
    if let Some(badge) = badge_hit {
        let gap = 4.0;
        push(bar.left(), (badge.left() - gap).min(left_limit));
        push((badge.right() + gap).max(bar.left()), left_limit);
    } else {
        push(bar.left(), left_limit);
    }
    push(nav_end + 4.0, (controls_left - 2.0).min(bar.right()));
    rects
}

fn paint_window_control_icon(
    painter: &egui::Painter,
    rect: Rect,
    control: WindowControl,
    maximized: bool,
    color: Color32,
    background: Color32,
) {
    let c = rect.center();
    let stroke = Stroke::new(1.25, color);
    match control {
        WindowControl::Minimize => {
            painter.line_segment(
                [Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)],
                stroke,
            );
        }
        WindowControl::Close => {
            let r = 4.5;
            painter.line_segment(
                [Pos2::new(c.x - r, c.y - r), Pos2::new(c.x + r, c.y + r)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x + r, c.y - r), Pos2::new(c.x - r, c.y + r)],
                stroke,
            );
        }
        WindowControl::Maximize if maximized => {
            let back = Rect::from_min_max(
                Pos2::new(c.x - 2.0, c.y - 5.0),
                Pos2::new(c.x + 5.0, c.y + 2.0),
            );
            let front = Rect::from_min_max(
                Pos2::new(c.x - 5.0, c.y - 2.0),
                Pos2::new(c.x + 2.0, c.y + 5.0),
            );
            let thin = Stroke::new(1.1, color);
            painter.rect_stroke(back, CornerRadius::ZERO, thin, StrokeKind::Inside);
            painter.rect_filled(front, CornerRadius::ZERO, background);
            painter.rect_stroke(front, CornerRadius::ZERO, thin, StrokeKind::Inside);
        }
        WindowControl::Maximize => {
            let box_rect = Rect::from_center_size(c, Vec2::new(9.0, 9.0));
            painter.rect_stroke(
                box_rect,
                CornerRadius::ZERO,
                Stroke::new(1.2, color),
                StrokeKind::Inside,
            );
        }
    }
}

fn paint_window_controls(
    ui: &Ui,
    layout: &WindowControlLayout,
    maximized: bool,
) -> Option<WindowControl> {
    let painter = ui.painter();
    let mut clicked = None;
    for (i, (control, rect)) in layout.items().into_iter().enumerate() {
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("ox_window_control", i)),
            Sense::click(),
        );
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let is_close = control == WindowControl::Close;
        let background = if is_close {
            if pressed {
                WINDOW_CLOSE_PRESSED
            } else if hovered {
                WINDOW_CLOSE_HOVER
            } else {
                TOP
            }
        } else if pressed {
            ROW_SELECTED
        } else if hovered {
            HOVER
        } else {
            TOP
        };
        if background != TOP {
            painter.rect_filled(rect, CornerRadius::ZERO, background);
        }
        let color = if is_close && (hovered || pressed) {
            WHITE
        } else if hovered || pressed {
            TEXT
        } else {
            TEXT_SOFT
        };
        paint_window_control_icon(
            painter,
            rect,
            control,
            maximized,
            color,
            background,
        );
        if resp.clicked() {
            clicked = Some(control);
            if let Some(command) = window_control_command(control, maximized) {
                ui.ctx().send_viewport_cmd(command);
            }
        }
        let _ = resp.on_hover_text(control.tooltip(maximized));
    }
    clicked
}

pub struct OxidBitApp {
    model: Arc<UiModel>,
    actions: Vec<UiAction>,
    view: View,
    transfers: TransfersState,
    /// Settings revision last applied to `transfers.show_health_column`.
    health_column_rev: Option<u64>,
    peerblock: PeerBlockState,
    trackers: TrackersState,
    settings: SettingsState,
    add_modal_open: bool,
    add_input: String,
    add_error: Option<String>,
    remove_target: Option<RemoveTarget>,
    /// Pending Set Label dialog: torrent ids and the label draft.
    label_target: Option<Vec<usize>>,
    label_input: String,
    review_modal_id: Option<u64>,
    review_dismissed: BTreeSet<u64>,
    /// Title-bar Minimize was clicked. The app shell hides to the tray or minimizes.
    minimize_requested: bool,
    /// Title-bar Close was clicked. The app shell hides to the tray or exits.
    close_requested: bool,
    ctx: egui::Context,
}

impl OxidBitApp {
    pub fn new(cc: &eframe::CreationContext<'_>, model: impl Into<Arc<UiModel>>) -> Self {
        install_theme(&cc.egui_ctx);
        let model: Arc<UiModel> = model.into();
        let settings = SettingsState::new(&model);
        let mut app = Self {
            model,
            actions: Vec::new(),
            view: View::Transfers,
            transfers: TransfersState::default(),
            health_column_rev: None,
            peerblock: PeerBlockState::default(),
            trackers: TrackersState::default(),
            settings,
            add_modal_open: false,
            add_input: String::new(),
            add_error: None,
            remove_target: None,
            label_target: None,
            label_input: String::new(),
            review_modal_id: None,
            review_dismissed: BTreeSet::new(),
            minimize_requested: false,
            close_requested: false,
            ctx: cc.egui_ctx.clone(),
        };
        app.sync_health_column_from_model();
        if let Ok(demo_view) = std::env::var("OXIDBIT_DEMO_VIEW") {
            app.set_view_by_name(&demo_view);
        }
        app
    }

    /// Replace the UI snapshot pushed by the backend.
    pub fn set_model(&mut self, model: Arc<UiModel>) {
        self.model = model;
        self.sync_health_column_from_model();
        self.ctx.request_repaint();
    }

    /// Apply the saved Torrent Health column choice when the backend settings
    /// changed. Between a click and the echoing model, the local toggle stays.
    fn sync_health_column_from_model(&mut self) {
        if self.health_column_rev == Some(self.model.settings_rev) {
            return;
        }
        self.health_column_rev = Some(self.model.settings_rev);
        self.transfers.show_health_column = self.model.settings.show_health_column;
    }

    /// Drain actions produced by user interaction.
    pub fn take_actions(&mut self) -> Vec<UiAction> {
        std::mem::take(&mut self.actions)
    }

    /// True when the title-bar Close button was clicked or the updater asked
    /// the app to exit. The app shell decides whether that hides to the tray.
    pub fn is_close_requested(&self) -> bool {
        self.close_requested || self.model.update.exit_requested
    }

    /// True only when the update installer asked the app to exit.
    pub fn is_exit_requested(&self) -> bool {
        self.model.update.exit_requested
    }

    /// Clear the close-button latch after the shell hid the window to the tray.
    pub fn clear_close_request(&mut self) {
        self.close_requested = false;
    }

    /// Take the title-bar Minimize request. The shell hides the window to the
    /// tray when it is available, otherwise it minimizes the window.
    pub fn take_minimize_request(&mut self) -> bool {
        std::mem::take(&mut self.minimize_requested)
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
            "statistics" | "stats" | "stats_overview" => self.view = View::Statistics,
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
        select_single_torrent(&mut self.transfers, id);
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
                ids: vec![t.id],
                label: t.name.clone(),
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
            clear_torrent_selection(&mut self.transfers);
            self.transfers.last_requested_id = None;
            return;
        }
        let model_ids: BTreeSet<usize> = self.model.torrents.iter().map(|t| t.id).collect();
        self.transfers.selected_ids.retain(|id| model_ids.contains(id));
        if let Some(focus) = self.transfers.selected_id {
            if model_ids.contains(&focus) {
                self.transfers.selected_ids.insert(focus);
            } else {
                self.transfers.selected_id = None;
            }
        }
        if self.transfers.selected_id.is_none() {
            let surviving = self
                .model
                .torrents
                .iter()
                .find(|t| self.transfers.selected_ids.contains(&t.id))
                .map(|t| t.id);
            let selected = surviving.or_else(|| {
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
            if let Some(id) = selected {
                self.transfers.selected_ids.insert(id);
            }
            self.transfers.selected_id = selected;
        }
        let selected = self.transfers.selected_id;
        if self.transfers.selected_ids.is_empty() {
            if let Some(id) = selected {
                self.transfers.selected_ids.insert(id);
            }
        }
        self.transfers.selection_anchor_id = self
            .transfers
            .selection_anchor_id
            .filter(|id| self.transfers.selected_ids.contains(id))
            .or(selected);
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
        let lang = self.model.settings.language;
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let cy = rect.center().y;
        let maximized = ui.ctx().input(|i| i.viewport().maximized).unwrap_or(false);
        let controls = WindowControlLayout::new(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, TOP);
        painter.line_segment(
            [
                Pos2::new(rect.left(), rect.bottom() - 0.5),
                Pos2::new(rect.right(), rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, BORDER),
        );

        // Brand block.
        let logo = Rect::from_min_size(Pos2::new(rect.left() + 10.0, cy - 10.0), Vec2::splat(20.0));
        paint_logo(&painter, logo);
        let mut x = logo.right() + 7.0;
        let name_font = f_bold(14.5);
        let name = "OxidBit";
        painter.text(
            Pos2::new(x, cy),
            Align2::LEFT_CENTER,
            name,
            name_font.clone(),
            TEXT,
        );
        x += measure(&painter, name, &name_font) + 6.0;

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
            f_mono(9.5),
            ACCENT,
            ACCENT_SOFT,
            Some(ACCENT_BORDER),
        );
        x = ver_rect.right() + 8.0;

        // Update hint pill: shown only when there is a download/install action.
        let update = &self.model.update;
        let badge_text = top_bar_badge_text(update);
        let badge_tooltip = top_bar_badge_tooltip(update);
        let (badge_fg, badge_bg, badge_border) = badge_colors(update.status);
        let mut badge_rect: Option<Rect> = None;
        if let Some(text) = badge_text.as_deref() {
            let rect = paint_pill_at(
                &painter,
                Pos2::new(x, cy),
                Align2::LEFT_CENTER,
                text,
                f_semi(10.0),
                badge_fg,
                badge_bg,
                Some(badge_border),
            );
            x = rect.right() + 8.0;
            badge_rect = Some(rect);
        }
        let left_end = x;

        // Navigation sizes first, so the telemetry pill can reserve room for the
        // navigation even at the minimum window width.
        let items = TOP_NAV_ITEMS;
        let nav_font = f_semi(11.5);
        let nav_widths: Vec<f32> = items
            .iter()
            .map(|v| measure(&painter, tr(lang, v.label()), &nav_font) + 18.0)
            .collect();
        let nav_gap = 2.0;
        let nav_total: f32 = nav_widths.iter().sum::<f32>() + nav_gap * (items.len() - 1) as f32;

        // Center navigation when it fits next to the brand; otherwise place it after the brand.
        let controls_left = controls.left();
        let centered = rect.center().x - nav_total * 0.5;
        let mut nx = if centered >= left_end + 14.0
            && centered + nav_total <= controls_left - 12.0 - 120.0
        {
            centered
        } else {
            left_end + 12.0
        };
        let nav_start = nx;
        let nav_end = nav_start + nav_total;
        if nav_start - left_end > 185.0 {
            let tag_font = f_mono(9.5);
            let tag = "Rust engine · Tokio · VPN gate";
            let tag_rect = Rect::from_min_max(
                Pos2::new(left_end + 2.0, rect.top()),
                Pos2::new(nav_start - 8.0, rect.bottom()),
            );
            draw_fit(&painter, tag_rect, Align2::LEFT_CENTER, tag, tag_font, FAINT);
        }

        // Live engine telemetry pill, right aligned and kept clear of the window controls.
        let session = &self.model.session;
        let tele_font = f_mono(9.5);
        let tele_bold = f_semi(9.5);
        let tele_dot = 6.0_f32;
        let cpu_value = format!("{:.1}%", session.cpu_percent.max(0.0));
        let ram_value = format!("{:.1} MB", session.ram_mb.max(0.0));
        let disk_value = format!("{:.0} MB/s", session.disk_mb_s.max(0.0));
        let workers_value = session.workers.to_string();
        let seg_cpu_w = tele_dot
            + 4.0
            + measure(&painter, "CPU:", &tele_font)
            + 4.0
            + measure(&painter, &cpu_value, &tele_bold);
        let seg_ram_w = measure(&painter, "RAM:", &tele_font)
            + 4.0
            + measure(&painter, &ram_value, &tele_font);
        let seg_disk_w = measure(&painter, "Disk:", &tele_font)
            + 4.0
            + measure(&painter, &disk_value, &tele_font);
        let seg_workers_w = measure(&painter, &workers_value, &tele_bold)
            + 4.0
            + measure(&painter, "Tokio workers", &tele_font);
        let seg_widths = [seg_cpu_w, seg_ram_w, seg_disk_w, seg_workers_w];
        let sep_w = 10.0_f32;
        let pill_pad = 8.0_f32;
        let avail = (controls_left - 8.0 - (nav_end + 10.0)).max(0.0);
        let mut shown = 0usize;
        let mut used = pill_pad * 2.0;
        for w in &seg_widths {
            if shown == 0 {
                if pill_pad * 2.0 + *w > avail {
                    break;
                }
                used += *w;
                shown = 1;
            } else if used + sep_w + *w <= avail {
                used += sep_w + *w;
                shown += 1;
            } else {
                break;
            }
        }
        let pill_rect = if shown > 0 {
            Some(Rect::from_min_size(
                Pos2::new(controls_left - 8.0 - used, cy - 11.0),
                Vec2::new(used, 22.0),
            ))
        } else {
            None
        };

        for (i, view) in items.iter().enumerate() {
            let w = nav_widths[i];
            let nr = Rect::from_min_size(Pos2::new(nx, cy - 11.0), Vec2::new(w, 22.0));
            let id = ui.scope_id().with(("top_nav", i));
            let resp = ui.interact(nr, id, Sense::click());
            let active = self.view == *view;
            let hovered = resp.hovered();
            if active {
                painter.rect_filled(nr, CornerRadius::same(5), ACCENT_SOFT);
                painter.rect_stroke(
                    nr,
                    CornerRadius::same(5),
                    Stroke::new(1.0, ACCENT_BORDER),
                    StrokeKind::Inside,
                );
            } else if hovered {
                painter.rect_filled(nr, CornerRadius::same(5), PANEL2);
            }
            let color = if active {
                TEXT
            } else if hovered {
                TEXT
            } else {
                MUTED
            };
            painter.text(
                nr.center(),
                Align2::CENTER_CENTER,
                tr(lang, view.label()),
                nav_font.clone(),
                color,
            );
            if active {
                let indicator = Rect::from_center_size(
                    Pos2::new(nr.center().x, nr.bottom() - 1.0),
                    Vec2::new(16.0, 2.0),
                );
                painter.rect_filled(indicator, CornerRadius::same(1), ACCENT);
            }
            if resp.clicked() {
                self.view = *view;
            }
            if hovered {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if *view == View::Settings {
                let _ = resp.on_hover_text("Settings (Ctrl+,)");
            }
            nx += w + nav_gap;
        }

        if let Some(pill) = pill_rect {
            painter.rect_filled(pill, CornerRadius::same(11), BG_MAIN);
            painter.rect_stroke(
                pill,
                CornerRadius::same(11),
                Stroke::new(1.0, BORDER),
                StrokeKind::Inside,
            );
            let mut tx = pill.left() + pill_pad;
            let draw_sep = |painter: &egui::Painter, x: f32| {
                painter.line_segment(
                    [Pos2::new(x, cy - 5.0), Pos2::new(x, cy + 5.0)],
                    Stroke::new(1.0, BORDER),
                );
            };
            if shown >= 1 {
                painter.circle_filled(Pos2::new(tx + 3.0, cy), 3.0, GREEN);
                tx += tele_dot + 4.0;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, "CPU:", tele_font.clone(), MUTED);
                tx += measure(&painter, "CPU:", &tele_font) + 4.0;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, &cpu_value, tele_bold.clone(), WHITE);
                tx += measure(&painter, &cpu_value, &tele_bold);
            }
            if shown >= 2 {
                draw_sep(&painter, tx + sep_w * 0.5);
                tx += sep_w;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, "RAM:", tele_font.clone(), MUTED);
                tx += measure(&painter, "RAM:", &tele_font) + 4.0;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, &ram_value, tele_font.clone(), TEXT_SOFT);
                tx += measure(&painter, &ram_value, &tele_font);
            }
            if shown >= 3 {
                draw_sep(&painter, tx + sep_w * 0.5);
                tx += sep_w;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, "Disk:", tele_font.clone(), MUTED);
                tx += measure(&painter, "Disk:", &tele_font) + 4.0;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, &disk_value, tele_font.clone(), ACCENT);
                tx += measure(&painter, &disk_value, &tele_font);
            }
            if shown >= 4 {
                draw_sep(&painter, tx + sep_w * 0.5);
                tx += sep_w;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, &workers_value, tele_bold.clone(), TEXT_SOFT);
                tx += measure(&painter, &workers_value, &tele_bold) + 4.0;
                painter.text(Pos2::new(tx, cy), Align2::LEFT_CENTER, "Tokio workers", tele_font.clone(), MUTED);
            }
        }

        // Update pill interaction sits outside the drag regions below.
        let mut badge_hit: Option<Rect> = None;
        if let Some(rect) = badge_rect {
            let hit = rect.expand2(Vec2::new(2.0, 3.0));
            let resp = ui.interact(
                hit,
                ui.scope_id().with("ox_top_update_badge"),
                Sense::click(),
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.view = View::Settings;
            }
            let _ = resp.on_hover_text(badge_tooltip.as_str());
            badge_hit = Some(hit);
        }

        // Drag only from the title bar areas that do not contain controls.
        for (i, drag_rect) in
            top_bar_drag_rects(rect, nav_start, nav_end, controls.left(), badge_hit)
                .into_iter()
                .enumerate()
        {
            top_bar_drag(
                ui,
                drag_rect,
                ui.scope_id().with(("ox_top_drag", i)),
                maximized,
            );
        }
        if let Some(clicked) = paint_window_controls(ui, &controls, maximized) {
            match clicked {
                WindowControl::Minimize => self.minimize_requested = true,
                WindowControl::Close => self.close_requested = true,
                WindowControl::Maximize => {}
            }
        }
    }

    // -----------------------------------------------------------------------
    // Sidebar
    // -----------------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui) {
        let lang = self.model.settings.language;
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::ZERO, SIDE);
        painter.line_segment(
            [
                Pos2::new(rect.right() - 0.5, rect.top()),
                Pos2::new(rect.right() - 0.5, rect.bottom()),
            ],
            Stroke::new(1.0, BORDER),
        );

        let pad_x = 8.0;
        // Space between the drop button and the divider under the header.
        let header_gap = 8.0_f32;
        let bottom_h = 155.0_f32;
        let inner_w = (rect.width() - pad_x * 2.0).max(80.0);

        // Quick actions: sidebar search and the dashed Add / drop target.
        // The header is laid out first without a fixed height; the divider and
        // the scrolling rail start below the real bottom of the drop button,
        // so different font metrics or DPI scaling cannot cut or cover it.
        let mut open_add = false;
        let mut header_bottom = rect.top();
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    Pos2::new(rect.left() + pad_x, rect.top()),
                    Pos2::new(rect.right() - pad_x, rect.bottom()),
                ))
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.set_width(inner_w);
                ui.add_space(6.0);
                sidebar_search_field(ui, &mut self.transfers.sidebar_search, inner_w, lang);
                ui.add_space(5.0);
                let drop = sidebar_drop_button(ui, inner_w, lang);
                header_bottom = drop.rect.bottom();
                if drop.clicked() {
                    open_add = true;
                }
            },
        );
        let header_h = (header_bottom - rect.top() + header_gap)
            .clamp(56.0, (rect.height() - bottom_h - 80.0).max(56.0))
            .round();
        if open_add {
            self.transfers.open_add_modal = true;
        }
        painter.line_segment(
            [
                Pos2::new(rect.left(), rect.top() + header_h - 0.5),
                Pos2::new(rect.right(), rect.top() + header_h - 0.5),
            ],
            Stroke::new(1.0, BORDER),
        );

        // Scrollable command rail: throughput, smart views, workspaces, tracker health.
        let scroll_rect = Rect::from_min_max(
            Pos2::new(rect.left() + pad_x, rect.top() + header_h),
            Pos2::new(rect.right() - pad_x, rect.bottom() - bottom_h),
        );
        let view = &mut self.view;
        let transfers = &mut self.transfers;
        let model = &self.model;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(scroll_rect)
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("ox_sidebar_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let row_w = (scroll_rect.width() - 6.0).max(80.0);
                        ui.set_width(row_w);
                        // Rows carry their own padding; keep the rail compact.
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let query = transfers.sidebar_search.trim().to_lowercase();
                        ui.add_space(4.0);
                        sidebar_throughput(ui, row_w, model);
                        ui.add_space(6.0);

                        sidebar_section_header(
                            ui,
                            row_w,
                            tr(lang, "SMART VIEWS"),
                            Some(tr(lang, "LIVE")),
                        );
                        ui.add_space(2.0);
                        let mut smart_rows = 0usize;
                        for filter in StatusFilter::ALL {
                            let label = tr(lang, filter.label());
                            if !query.is_empty()
                                && !label.to_lowercase().contains(&query)
                                && !filter.label().to_lowercase().contains(&query)
                            {
                                continue;
                            }
                            let count = status_count(&model.torrents, filter);
                            let selected =
                                *view == View::Transfers && transfers.status_filter == filter;
                            let (dot, badge, badge_color, mini, warn) =
                                smart_view_badge(model, filter, count);
                            smart_rows += 1;
                            let resp = smart_view_row(
                                ui,
                                row_w,
                                label,
                                dot,
                                count,
                                badge.as_deref(),
                                badge_color,
                                mini,
                                selected,
                                warn,
                            );
                            if resp.clicked() {
                                *view = View::Transfers;
                                transfers.status_filter = filter;
                            }
                        }
                        if smart_rows == 0 {
                            sidebar_empty_row(ui, row_w, "No matching views");
                        }

                        ui.add_space(6.0);
                        sidebar_section_header(ui, row_w, tr(lang, "WORKSPACES & DISK"), None);
                        ui.add_space(2.0);
                        let mut category_rows = 0usize;
                        let all_selected = *view == View::Transfers
                            && transfers.category_filter == CategoryFilter::All;
                        if query.is_empty() || "all".contains(&query) {
                            let bytes: u64 = model.torrents.iter().map(|t| t.total_bytes).sum();
                            category_rows += 1;
                            if category_row(
                                ui,
                                row_w,
                                tr(lang, "All"),
                                &format_bytes(bytes),
                                model.torrents.len(),
                                all_selected,
                            )
                            .clicked()
                            {
                                *view = View::Transfers;
                                transfers.category_filter = CategoryFilter::All;
                            }
                        }
                        for cat in [
                            CategoryUi::Software,
                            CategoryUi::Media,
                            CategoryUi::Games,
                            CategoryUi::Uncategorized,
                        ] {
                            let label = cat.label();
                            if !query.is_empty() && !label.to_lowercase().contains(&query) {
                                continue;
                            }
                            let matched: Vec<&TorrentUi> = model
                                .torrents
                                .iter()
                                .filter(|t| t.category == cat)
                                .collect();
                            let bytes: u64 = matched.iter().map(|t| t.total_bytes).sum();
                            let selected = *view == View::Transfers
                                && transfers.category_filter == CategoryFilter::Category(cat);
                            category_rows += 1;
                            let resp = category_row(
                                ui,
                                row_w,
                                label,
                                &format_bytes(bytes),
                                matched.len(),
                                selected,
                            );
                            if resp.clicked() {
                                *view = View::Transfers;
                                transfers.category_filter = CategoryFilter::Category(cat);
                            }
                        }
                        if category_rows == 0 {
                            sidebar_empty_row(ui, row_w, "No matching categories");
                        }

                        ui.add_space(6.0);
                        sidebar_section_header(ui, row_w, tr(lang, "TRACKER HEALTH"), None);
                        ui.add_space(2.0);
                        let selected_details: Vec<&TrackerUi> = transfers
                            .selected_id
                            .and_then(|id| model.torrents.iter().find(|t| t.id == id))
                            .map(|t| t.tracker_details.iter().collect())
                            .unwrap_or_default();
                        if !selected_details.is_empty() {
                            let mut tracker_rows = 0usize;
                            for tr in selected_details.into_iter().take(6) {
                                let host = host_of(&tr.url).unwrap_or_else(|| tr.url.clone());
                                if !query.is_empty() && !host.to_lowercase().contains(&query) {
                                    continue;
                                }
                                let dot = tracker_status_color(tr.status);
                                let right = tr
                                    .peers
                                    .map(|p| format!("{p}p"))
                                    .unwrap_or_else(|| "—".to_owned());
                                tracker_rows += 1;
                                let resp = tracker_health_row(ui, row_w, &host, dot, &right);
                                if resp.clicked() {
                                    *view = View::Transfers;
                                    transfers.detail_tab = DetailTab::Trackers;
                                }
                            }
                            if tracker_rows == 0 {
                                sidebar_empty_row(ui, row_w, "No matching trackers");
                            }
                        } else {
                            let hosts: Vec<&HostCountUi> = model
                                .trackers
                                .host_counts
                                .iter()
                                .filter(|h| {
                                    query.is_empty() || h.host.to_lowercase().contains(&query)
                                })
                                .take(6)
                                .collect();
                            if hosts.is_empty() {
                                let (r, _) = ui.allocate_exact_size(
                                    Vec2::new(row_w, 24.0),
                                    Sense::hover(),
                                );
                                ui.painter().text(
                                    Pos2::new(r.left() + 6.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    if model.trackers.host_counts.is_empty() {
                                        "No trackers yet"
                                    } else {
                                        "No matches"
                                    },
                                    f_reg(10.5),
                                    FAINT,
                                );
                            } else {
                                for host in hosts {
                                    let right = format!("{} trk", host.count);
                                    let resp =
                                        tracker_health_row(ui, row_w, &host.host, FAINT, &right);
                                    if resp.clicked() {
                                        *view = View::Trackers;
                                    }
                                }
                            }
                        }
                        ui.add_space(4.0);
                    });
            },
        );

        // Bottom pinned card: real engine and disk metrics, then the VPN strip.
        let bot_top = rect.bottom() - bottom_h;
        let bot_rect = Rect::from_min_max(Pos2::new(rect.left(), bot_top), rect.max);
        painter.rect_filled(bot_rect, CornerRadius::ZERO, BG_MAIN);
        painter.line_segment(
            [
                Pos2::new(rect.left(), bot_top + 0.5),
                Pos2::new(rect.right(), bot_top + 0.5),
            ],
            Stroke::new(1.0, BORDER),
        );
        let content = Rect::from_min_max(
            Pos2::new(rect.left() + pad_x, bot_top + 4.0),
            Pos2::new(rect.right() - pad_x, rect.bottom() - 4.0),
        );
        let view = &mut self.view;
        let model = &self.model;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(content)
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.set_width(content.width());
                ui.spacing_mut().item_spacing.y = 0.0;
                engine_disk_card(ui, model, view, content.width());
                ui.add_space(4.0);
                vpn_strip(ui, model, content.width(), view);
            },
        );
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
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    paint_icon(ui.painter(), Rect::from_center_size(ui.cursor().left_center() + Vec2::new(7.0, 0.0), Vec2::splat(13.0)), Icon::ShieldAlert, FAINT);
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new("Each torrent is checked against its source before download. Risky items wait for your review.")
                            .font(f_reg(11.0))
                            .color(FAINT),
                    );
                });

                ui.add_space(12.0);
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
                let many = target.ids.len() > 1;
                let title = if many {
                    format!("Remove {} torrents?", target.ids.len())
                } else {
                    "Remove torrent?".to_owned()
                };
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
                        ui.label(RichText::new(&title).font(f_bold(17.0)).color(TEXT));
                        let shown = fit_text(ui.painter(), &target.label, &f_reg(12.0), 360.0);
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
                        if many {
                            "The downloaded data for these torrents will be removed from disk. This cannot be undone."
                        } else {
                            "The downloaded data for this torrent will be removed from disk. This cannot be undone."
                        },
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
            if target.ids.len() == 1 {
                self.actions.push(UiAction::Remove {
                    id: target.ids[0],
                    delete_files,
                });
            } else {
                self.actions.push(UiAction::RemoveMany {
                    ids: target.ids.clone(),
                    delete_files,
                });
            }
            self.remove_target = None;
        } else if close || modal.should_close() {
            self.remove_target = None;
        } else if let Some(t) = self.remove_target.as_mut() {
            t.delete_files = delete_files;
        }
    }

    fn draw_label_modal(&mut self, ctx: &egui::Context) {
        let Some(ids) = self.label_target.clone() else {
            return;
        };
        let lang = self.model.settings.language;
        let mut close = false;
        let mut saved = false;
        let modal = egui::Modal::new(Id::unique("ox_label_modal"))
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
                ui.set_width(400.0);
                ui.label(RichText::new(tr(lang, "Set label")).font(f_bold(16.0)).color(TEXT));
                ui.add_space(4.0);
                let hint = if ids.len() > 1 {
                    format!("{} ({} torrents)", tr(lang, "Label"), ids.len())
                } else {
                    tr(lang, "Label").to_string()
                };
                ui.label(RichText::new(hint).font(f_semi(11.0)).color(TEXT_SOFT));
                ui.add_space(4.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.label_input)
                        .id(Id::unique("ox_label_input"))
                        .hint_text(tr(lang, "No label"))
                        .desired_width(400.0)
                        .char_limit(48)
                        .font(f_reg(12.5))
                        .text_color(TEXT),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    saved = true;
                }
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if button(ui, tr(lang, "Save"), Some(Icon::Check), ButtonKind::Primary, true)
                            .clicked()
                        {
                            saved = true;
                        }
                        if button(ui, tr(lang, "Cancel"), None, ButtonKind::Secondary, true)
                            .clicked()
                        {
                            close = true;
                        }
                    },
                );
            });
        if saved {
            self.actions.push(UiAction::SetLabel {
                ids,
                label: self.label_input.clone(),
            });
            self.label_target = None;
        } else if close || modal.should_close() {
            self.label_target = None;
        }
    }

    /// Keep the safety dialog in sync with held pending rows. A newly held
    /// torrent opens the dialog once; closing it lets the user reopen it by
    /// clicking the row.
    fn sync_review_state(&mut self) {
        let reviewable: BTreeSet<u64> = self
            .model
            .pending
            .iter()
            .filter(|p| p.needs_review)
            .map(|p| p.id)
            .collect();
        self.review_dismissed.retain(|id| reviewable.contains(id));
        if self.review_modal_id.is_some_and(|id| !reviewable.contains(&id)) {
            self.review_modal_id = None;
        }
        if let Some(id) = self.transfers.review_request.take() {
            if reviewable.contains(&id) {
                self.review_dismissed.remove(&id);
                self.review_modal_id = Some(id);
            }
        }
        if self.review_modal_id.is_none()
            && self.remove_target.is_none()
            && self.label_target.is_none()
            && !self.add_modal_open
        {
            self.review_modal_id = reviewable
                .iter()
                .copied()
                .find(|id| !self.review_dismissed.contains(id));
        }
    }

    fn draw_safety_modal(&mut self, ctx: &egui::Context) {
        let Some(id) = self.review_modal_id else {
            return;
        };
        let Some(safety) = self
            .model
            .pending
            .iter()
            .find(|p| p.id == id && p.needs_review)
            .and_then(|p| p.safety.clone())
        else {
            self.review_modal_id = None;
            return;
        };
        let mut approve = false;
        let mut remove = false;
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("ox_safety_modal"))
            .backdrop_color(Color32::from_rgba_unmultiplied(2, 5, 9, 195))
            .frame(
                Frame::NONE
                    .fill(PANEL2)
                    .stroke(Stroke::new(1.0, RED_BORDER))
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
                ui.set_width(580.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                        ui.painter().rect_filled(ir, CornerRadius::same(8), RED_SOFT);
                        ui.painter().rect_stroke(
                            ir,
                            CornerRadius::same(8),
                            Stroke::new(1.0, RED_BORDER),
                            StrokeKind::Inside,
                        );
                        paint_icon(ui.painter(), ir.shrink(8.0), Icon::ShieldAlert, RED);
                        ui.add_space(2.0);
                        ui.vertical(|ui| {
                            ui.add_space(-3.0);
                            ui.label(
                                RichText::new("Safety check")
                                    .font(f_bold(18.0))
                                    .color(TEXT),
                            );
                            ui.label(
                                RichText::new("Review the warnings before this torrent is added.")
                                    .font(f_reg(12.0))
                                    .color(MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(
                                ui,
                                Icon::Close,
                                Some("Close"),
                                ButtonKind::Ghost,
                                true,
                                28.0,
                            )
                            .clicked()
                            {
                                close = true;
                            }
                        });
                    },
                );
                ui.add_space(10.0);
                banner(
                    ui,
                    Icon::ShieldAlert,
                    RED,
                    RED_SOFT,
                    RED_BORDER,
                    &safety.headline,
                    "OxidBit held this torrent before download. It has not downloaded any payload data.",
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("ox_safety_scroll")
                    .max_height(330.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Why it was stopped")
                                .font(f_semi(11.5))
                                .color(TEXT),
                        );
                        ui.add_space(3.0);
                        for finding in &safety.findings {
                            safety_finding_row(ui, finding);
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Compare the source with the torrent")
                                .font(f_semi(11.5))
                                .color(TEXT),
                        );
                        ui.add_space(3.0);
                        safety_detail_line(ui, "Came from", &safety.origin);
                        if let Some(host) = &safety.source_host {
                            safety_detail_line(ui, "Source host", host);
                        }
                        safety_detail_line(ui, "Torrent name", &safety.torrent_name);
                        safety_detail_line(ui, "Files", &safety.file_summary);
                        let hosts = |list: &[String]| {
                            if list.is_empty() {
                                "None listed in the metadata".to_string()
                            } else {
                                list.join(", ")
                            }
                        };
                        safety_detail_line(ui, "Trackers", &hosts(&safety.tracker_hosts));
                        safety_detail_line(ui, "Web seeds", &hosts(&safety.web_seed_hosts));
                        ui.add_space(3.0);
                        ui.label(
                            RichText::new("Files in this torrent")
                                .font(f_mono(9.5))
                                .color(FAINT),
                        );
                        for file in &safety.files {
                            ui.label(
                                RichText::new(format!("• {file}"))
                                    .font(f_mono(10.5))
                                    .color(MUTED),
                            );
                        }
                    });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Only add this torrent if you trust where it came from.")
                        .font(f_reg(11.0))
                        .color(MUTED),
                );
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        let add = button_sized(
                            ui,
                            "Add anyway",
                            Some(Icon::Download),
                            ButtonKind::Danger,
                            true,
                            32.0,
                            12.5,
                            112.0,
                        );
                        #[cfg(test)]
                        ui.ctx().memory_mut(|m| {
                            m.data
                                .insert_temp(Id::unique("ox_test_safety_add"), add.rect);
                        });
                        if add.clicked() {
                            approve = true;
                        }
                        let rem = button_sized(
                            ui,
                            "Remove",
                            Some(Icon::Trash),
                            ButtonKind::Secondary,
                            true,
                            32.0,
                            12.5,
                            96.0,
                        );
                        #[cfg(test)]
                        ui.ctx().memory_mut(|m| {
                            m.data
                                .insert_temp(Id::unique("ox_test_safety_remove"), rem.rect);
                        });
                        if rem.clicked() {
                            remove = true;
                        }
                        if button(ui, "Close", None, ButtonKind::Ghost, true).clicked() {
                            close = true;
                        }
                    },
                );
            });
        if approve || remove || close || modal.should_close() {
            self.review_dismissed.insert(id);
            self.review_modal_id = None;
            if approve {
                self.actions.push(UiAction::ApprovePending { id });
            } else if remove {
                self.actions.push(UiAction::RemovePending { id });
            }
        }
    }
}

impl OxidBitApp {
    fn has_open_modal(&self) -> bool {
        self.add_modal_open
            || self.remove_target.is_some()
            || self.label_target.is_some()
            || self.review_modal_id.is_some()
            || self.transfers.review_request.is_some()
            || self.transfers.open_add_modal
            || self.transfers.remove_request.is_some()
    }

    /// Global keyboard shortcuts. Ctrl/Cmd+F and Ctrl/Cmd+, also work from a
    /// focused text field; single-key shortcuts wait until typing stops and no
    /// modal dialog is open.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.has_open_modal() {
            return;
        }
        let mut cmd_f = false;
        let mut cmd_comma = false;
        let mut cmd_o = false;
        let mut space = false;
        ctx.input(|i| {
            for event in &i.events {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                let cmd = modifiers.command && !modifiers.alt && !modifiers.shift;
                if cmd {
                    match key {
                        egui::Key::F => cmd_f = true,
                        egui::Key::Comma => cmd_comma = true,
                        egui::Key::O => cmd_o = true,
                        _ => {}
                    }
                } else if *key == egui::Key::Space
                    && !modifiers.command
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && !modifiers.shift
                {
                    space = true;
                }
            }
        });
        if cmd_f {
            self.view = View::Transfers;
            self.transfers.focus_search = true;
        }
        if cmd_comma {
            self.view = View::Settings;
            self.transfers.goto_settings = false;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if cmd_o {
            self.open_add_modal();
        }
        if space && self.view == View::Transfers {
            self.toggle_selected_by_space();
        }
    }

    /// Space toggles pause/resume for the current torrent selection.
    fn toggle_selected_by_space(&mut self) {
        let selected: Vec<(usize, TorrentStateUi)> =
            selected_torrent_ids(&self.model, &self.transfers)
                .into_iter()
                .filter_map(|id| {
                    self.model
                        .torrents
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| (id, t.state))
                })
                .collect();
        if selected.is_empty() {
            return;
        }
        if selected
            .iter()
            .all(|(_, state)| *state == TorrentStateUi::Paused)
        {
            let ids: Vec<usize> = selected.iter().map(|(id, _)| *id).collect();
            if ids.len() == 1 {
                self.actions.push(UiAction::Resume(ids[0]));
            } else {
                self.actions.push(UiAction::ResumeMany(ids));
            }
            return;
        }
        let active: Vec<usize> = selected
            .iter()
            .filter(|(_, state)| state.is_active())
            .map(|(id, _)| *id)
            .collect();
        if active.is_empty() {
            return;
        }
        if active.len() == 1 {
            self.actions.push(UiAction::Pause(active[0]));
        } else {
            self.actions.push(UiAction::PauseMany(active));
        }
    }
}

impl eframe::App for OxidBitApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_dropped(&ctx);
        self.sync_selection();
        self.handle_shortcuts(&ctx);

        Panel::top("ox_top")
            .exact_size(TOP_H)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(TOP))
            .show(ui, |ui| self.top_bar(ui));

        if self.view == View::Transfers {
            let model = &self.model;
            let transfers = &mut self.transfers;
            let actions = &mut self.actions;
            Panel::top("ox_toolbar")
                .exact_size(TOOLBAR_H)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::NONE.fill(TOP))
                .show(ui, |ui| toolbar(ui, model, transfers, actions));
        }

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

        let central_frame = if self.view == View::Transfers {
            Frame::NONE
                .fill(BG_MAIN)
                .inner_margin(margin(0, 0, 0, 0))
        } else {
            Frame::NONE
                .fill(BG_MAIN)
                .inner_margin(margin(12, 12, 10, 10))
        };
        CentralPanel::default()
            .frame(central_frame)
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
                View::Statistics => crate::statistics::statistics_view(ui, &self.model),
                View::Settings => {
                    settings_view(ui, &self.model, &mut self.settings, &mut self.actions)
                }
            });

        let (maximized, fullscreen, viewport_rect) = ctx.input(|i| {
            (
                i.viewport().maximized.unwrap_or(false),
                i.viewport().fullscreen.unwrap_or(false),
                i.viewport_rect(),
            )
        });
        if !maximized && !fullscreen {
            let controls_bar =
                Rect::from_min_size(viewport_rect.min, Vec2::new(viewport_rect.width(), TOP_H));
            window_resize_handles(ui, viewport_rect, WindowControlLayout::new(controls_bar));
        }

        if std::mem::take(&mut self.transfers.open_add_modal) {
            self.add_modal_open = true;
            self.add_error = None;
        }
        if let Some((ids, label)) = self.transfers.remove_request.take() {
            self.remove_target = Some(RemoveTarget {
                ids,
                label,
                delete_files: false,
            });
        }
        if let Some((ids, label)) = self.transfers.label_request.take() {
            self.label_input = label;
            self.label_target = Some(ids);
        }
        if std::mem::take(&mut self.transfers.goto_settings) {
            self.view = View::Settings;
        }

        self.sync_review_state();
        self.draw_add_modal(&ctx);
        self.draw_remove_modal(&ctx);
        self.draw_label_modal(&ctx);
        self.draw_safety_modal(&ctx);
        draw_toasts(&ctx, &self.model);

        // Repaint quickly only while something is animating. A running engine
        // still gets a one-second fallback so countdowns stay fresh even when
        // no backend value changes. Model updates request a repaint themselves.
        // While minimized there is nothing visible to animate, so do not keep
        // a fast timer running.
        let minimized = ctx
            .input(|i| i.viewport().minimized.unwrap_or(false));
        if !minimized {
            if needs_animation_repaint(&self.model) {
                ctx.request_repaint_after(Duration::from_millis(100));
            } else if self.model.session.engine_running {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }
}

fn needs_animation_repaint(model: &UiModel) -> bool {
    model.vpn.checking
        || model.vpn.wireguard_busy
        || !model.pending.is_empty()
        || model.trackers.refreshing
        || model.peerblock.refreshing
        || model.update.is_busy()
}

// ---------------------------------------------------------------------------
// Sidebar pieces
// ---------------------------------------------------------------------------

fn sidebar_section_header(ui: &mut Ui, width: f32, title: &str, right: Option<&str>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 16.0), Sense::hover());
    let p = ui.painter();
    p.text(
        Pos2::new(rect.left() + 6.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        f_semi(9.5),
        FAINT,
    );
    if let Some(right) = right {
        p.text(
            Pos2::new(rect.right() - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            right,
            f_mono(9.0),
            fade(FAINT, 190),
        );
    }
}

fn sidebar_empty_row(ui: &mut Ui, width: f32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.left() + 9.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        f_reg(10.5),
        FAINT,
    );
}

fn sidebar_search_field(
    ui: &mut Ui,
    value: &mut String,
    width: f32,
    lang: LanguageUi,
) -> Response {
    let id = ui.make_persistent_id("ox_sidebar_search_edit");
    let focused = ui.memory(|m| m.has_focus(id));
    let frame = Frame::NONE
        .fill(BG_MAIN)
        .stroke(Stroke::new(1.0, if focused { TEAL } else { BORDER }))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(margin(8, 7, 4, 4));
    frame
        .show(ui, |ui| {
            ui.set_width((width - 15.0).max(40.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                paint_icon(ui.painter(), ir, Icon::Search, FAINT);
                ui.add(
                    egui::TextEdit::singleline(value)
                        .id(id)
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width())
                        .text_color(TEXT)
                        .font(f_reg(11.0))
                        .hint_text(
                            RichText::new(tr(lang, "Jump to view, category...")).color(FAINT),
                        ),
                );
            });
        })
        .response
}

fn sidebar_drop_button(ui: &mut Ui, width: f32, lang: LanguageUi) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    #[cfg(test)]
    ui.ctx().memory_mut(|m| {
        m.data
            .insert_temp(Id::unique("ox_test_sidebar_drop_rect"), rect);
    });
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(5),
        if hovered {
            fade(TEAL, 30)
        } else {
            fade(TEAL, 13)
        },
    );
    dashed_rect(p, rect.shrink(0.5), if hovered { TEAL } else { fade(TEAL, 125) });
    let font = f_semi(10.5);
    let text = tr(lang, "Drop Magnet / .torrent");
    let total = 12.0 + 5.0 + measure(p, text, &font);
    let tx = rect.center().x - total * 0.5;
    let ir = Rect::from_center_size(Pos2::new(tx + 6.0, rect.center().y), Vec2::splat(12.0));
    paint_icon(p, ir, Icon::Plus, TEAL);
    p.text(
        Pos2::new(tx + 17.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        TEAL,
    );
    let resp = if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    resp.on_hover_text("Add torrent (Ctrl+O)")
}

fn smart_view_badge(
    model: &UiModel,
    filter: StatusFilter,
    count: usize,
) -> (Color32, Option<String>, Color32, Option<f32>, bool) {
    let slate = Color32::from_rgb(148, 163, 184);
    match filter {
        StatusFilter::All => (slate, None, MUTED, None, false),
        StatusFilter::Active => {
            let sum: u64 = model
                .torrents
                .iter()
                .filter(|t| crate::transfers::matches_status(t, filter))
                .map(|t| t.download_bps.saturating_add(t.upload_bps))
                .sum();
            let badge = compact_rate(sum);
            (TEAL, badge, TEAL, None, false)
        }
        StatusFilter::Downloading => {
            let matched: Vec<&TorrentUi> = model
                .torrents
                .iter()
                .filter(|t| crate::transfers::matches_status(t, filter))
                .collect();
            let avg = if matched.is_empty() {
                0.0
            } else {
                matched
                    .iter()
                    .map(|t| t.progress.clamp(0.0, 1.0))
                    .sum::<f32>()
                    / matched.len() as f32
            };
            let badge = if count > 0 {
                Some(format!("{:.0}%", avg * 100.0))
            } else {
                None
            };
            (TEAL, badge, TEAL, Some(avg), false)
        }
        StatusFilter::Seeding => {
            let sum: u64 = model
                .torrents
                .iter()
                .filter(|t| crate::transfers::matches_status(t, filter))
                .map(|t| t.upload_bps)
                .sum();
            let badge = if sum > 0 {
                let mib = sum as f64 / 1_048_576.0;
                Some(if mib >= 1.0 {
                    format!("↑{mib:.0}M")
                } else {
                    format!("↑{:.0}K", sum as f64 / 1024.0)
                })
            } else {
                None
            };
            (GREEN, badge, GREEN, None, false)
        }
        StatusFilter::Error => {
            let warn = count > 0;
            (if warn { YELLOW } else { FAINT }, None, YELLOW, None, warn)
        }
        StatusFilter::Completed => (Color32::from_rgb(100, 116, 139), None, MUTED, None, false),
        StatusFilter::Paused => (YELLOW, None, YELLOW, None, false),
    }
}

fn compact_rate(bps: u64) -> Option<String> {
    if bps == 0 {
        None
    } else if bps >= 1_048_576 {
        Some(format!("{:.0} MB/s", bps as f64 / 1_048_576.0))
    } else if bps >= 1024 {
        Some(format!("{:.0} KB/s", bps as f64 / 1024.0))
    } else {
        Some(format!("{bps} B/s"))
    }
}

#[allow(clippy::too_many_arguments)]
fn smart_view_row(
    ui: &mut Ui,
    width: f32,
    label: &str,
    dot: Color32,
    count: usize,
    badge: Option<&str>,
    badge_color: Color32,
    mini: Option<f32>,
    selected: bool,
    warn: bool,
) -> Response {
    let show_mini = mini.is_some() && count > 0;
    let h = if show_mini { 28.0 } else { 23.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, h), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    let radius = CornerRadius::same(5);
    if selected {
        p.rect_filled(rect, radius, ROW_SELECTED);
        p.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, fade(ROW_SELECTED_EDGE, 110)),
            StrokeKind::Inside,
        );
    } else if warn {
        p.rect_filled(rect, radius, YELLOW_SOFT);
        p.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, fade(YELLOW, 90)),
            StrokeKind::Inside,
        );
    } else if hovered {
        p.rect_filled(rect, radius, PANEL2);
    }
    let row_h = if show_mini { 21.0 } else { h };
    let cy = rect.top() + row_h * 0.5;
    p.circle_filled(Pos2::new(rect.left() + 9.0, cy), 3.0, dot);
    let count_text = count.to_string();
    let cf = f_mono(9.5);
    let cw = measure(p, &count_text, &cf) + 8.0;
    let count_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 7.0 - cw, cy - 8.0),
        Vec2::new(cw, 16.0),
    );
    p.rect_filled(count_rect, CornerRadius::same(3), BG_MAIN);
    p.text(
        count_rect.center(),
        Align2::CENTER_CENTER,
        &count_text,
        cf,
        if selected { TEXT_SOFT } else { MUTED },
    );
    let mut label_right = count_rect.left() - 4.0;
    if let Some(b) = badge {
        let bf = f_mono(9.5);
        let bw = measure(p, b, &bf);
        p.text(
            Pos2::new(label_right, cy),
            Align2::RIGHT_CENTER,
            b,
            bf,
            badge_color,
        );
        label_right -= bw + 6.0;
    }
    let label_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 17.0, rect.top()),
        Pos2::new(label_right, rect.top() + row_h),
    );
    let fg = if selected {
        TEXT
    } else if warn {
        YELLOW
    } else {
        TEXT_SOFT
    };
    draw_fit(
        p,
        label_rect,
        Align2::LEFT_CENTER,
        label,
        if selected { f_semi(11.0) } else { f_reg(11.0) },
        fg,
    );
    if show_mini {
        let bar = Rect::from_min_size(
            Pos2::new(rect.left() + 8.0, rect.bottom() - 7.0),
            Vec2::new(rect.width() - 16.0, 3.0),
        );
        p.rect_filled(bar, CornerRadius::same(2), BG_MAIN);
        let frac = mini.unwrap_or(0.0).clamp(0.0, 1.0);
        if frac > 0.0 {
            p.rect_filled(
                Rect::from_min_size(
                    bar.min,
                    Vec2::new((bar.width() * frac).max(2.0), bar.height()),
                ),
                CornerRadius::same(2),
                TEAL,
            );
        }
    }
    if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn category_row(
    ui: &mut Ui,
    width: f32,
    label: &str,
    size: &str,
    count: usize,
    selected: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(5), PANEL2);
        p.rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.0, BORDER),
            StrokeKind::Inside,
        );
    } else if hovered {
        p.rect_filled(rect, CornerRadius::same(5), fade(PANEL2, 180));
    }
    let cy = rect.center().y;
    let right_text = format!("{size}  •  {count}");
    let rf = f_mono(9.5);
    let rw = measure(p, &right_text, &rf);
    let rx = rect.right() - 7.0;
    p.text(
        Pos2::new(rx, cy),
        Align2::RIGHT_CENTER,
        &right_text,
        rf,
        if selected { TEXT_SOFT } else { FAINT },
    );
    let lr = Rect::from_min_max(
        Pos2::new(rect.left() + 8.0, rect.top()),
        Pos2::new(rx - rw - 6.0, rect.bottom()),
    );
    draw_fit(
        p,
        lr,
        Align2::LEFT_CENTER,
        label,
        if selected { f_semi(11.0) } else { f_reg(11.0) },
        if selected {
            TEXT
        } else if hovered {
            TEXT_SOFT
        } else {
            MUTED
        },
    );
    if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn tracker_health_row(ui: &mut Ui, width: f32, host: &str, dot: Color32, right: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 21.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    if hovered {
        p.rect_filled(rect, CornerRadius::same(5), PANEL2);
    }
    let cy = rect.center().y;
    p.circle_filled(Pos2::new(rect.left() + 9.0, cy), 2.8, dot);
    let rf = f_mono(9.5);
    let rw = measure(p, right, &rf);
    let rx = rect.right() - 7.0;
    p.text(Pos2::new(rx, cy), Align2::RIGHT_CENTER, right, rf, FAINT);
    let lr = Rect::from_min_max(
        Pos2::new(rect.left() + 17.0, rect.top()),
        Pos2::new(rx - rw - 6.0, rect.bottom()),
    );
    draw_fit(
        p,
        lr,
        Align2::LEFT_CENTER,
        host,
        f_reg(10.5),
        if hovered { TEXT_SOFT } else { MUTED },
    );
    if hovered {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn sidebar_throughput(ui: &mut Ui, width: f32, model: &UiModel) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 68.0), Sense::hover());
    #[cfg(test)]
    ui.ctx().memory_mut(|m| {
        m.data
            .insert_temp(Id::unique("ox_test_sidebar_throughput_rect"), rect);
    });
    let p = ui.painter();
    panel_bg(p, rect, BG_MAIN, BORDER, 6);
    let inner = rect.shrink2(Vec2::new(8.0, 5.0));
    let top_y = inner.top() + 6.0;
    let down = format_speed(model.session.download_bps);
    let up = format_speed(model.session.upload_bps);
    let f = f_mono(10.0);
    p.circle_filled(Pos2::new(inner.left() + 3.0, top_y), 3.0, TEAL);
    p.text(
        Pos2::new(inner.left() + 10.0, top_y),
        Align2::LEFT_CENTER,
        format!("↓ {down}"),
        f.clone(),
        TEAL,
    );
    let up_text = format!("↑ {up}");
    p.circle_filled(Pos2::new(inner.right() - 3.0, top_y), 3.0, GREEN);
    p.text(
        Pos2::new(inner.right() - 10.0, top_y),
        Align2::RIGHT_CENTER,
        &up_text,
        f,
        GREEN,
    );

    let spark = Rect::from_min_max(
        Pos2::new(inner.left(), inner.top() + 16.0),
        Pos2::new(inner.right(), inner.top() + 44.0),
    );
    p.rect_filled(spark, CornerRadius::same(4), PANEL3);
    p.rect_stroke(
        spark,
        CornerRadius::same(4),
        Stroke::new(1.0, BORDER_SOFT),
        StrokeKind::Inside,
    );
    let points: Vec<SpeedPoint> = {
        let start = model.speed_history.len().saturating_sub(28);
        model.speed_history[start..].to_vec()
    };
    if points.len() >= 2 {
        let chart = spark.shrink2(Vec2::new(3.0, 3.0));
        let max_val = points
            .iter()
            .map(|s| s.down_bps.max(s.up_bps))
            .max()
            .unwrap_or(0)
            .max(1) as f32
            * 1.12;
        let n = points.len();
        let x_at = |i: usize| chart.left() + chart.width() * i as f32 / (n - 1) as f32;
        let y_at = |v: u64| chart.bottom() - (v as f32 / max_val).clamp(0.0, 1.0) * chart.height();
        let draw = |get: &dyn Fn(&SpeedPoint) -> u64, color: Color32, fill_alpha: u8| {
            let pts: Vec<Pos2> = points
                .iter()
                .enumerate()
                .map(|(i, s)| Pos2::new(x_at(i), y_at(get(s))))
                .collect();
            for i in 0..pts.len() - 1 {
                let a = pts[i];
                let b = pts[i + 1];
                if a.y >= chart.bottom() - 0.5 && b.y >= chart.bottom() - 0.5 {
                    continue;
                }
                let quad = vec![
                    Pos2::new(a.x, chart.bottom()),
                    a,
                    b,
                    Pos2::new(b.x, chart.bottom()),
                ];
                p.add(Shape::convex_polygon(
                    quad,
                    fade(color, fill_alpha),
                    Stroke::NONE,
                ));
            }
            p.add(Shape::line(pts, Stroke::new(1.3, color)));
        };
        draw(&|s| s.down_bps, TEAL, 42);
        draw(&|s| s.up_bps, GREEN, 28);
    } else {
        p.text(
            spark.center(),
            Align2::CENTER_CENTER,
            "Collecting speed…",
            f_mono(9.0),
            FAINT,
        );
    }

    let dl = model.settings.download_limit_kib;
    let ul = model.settings.upload_limit_kib;
    let limits = if dl == 0 && ul == 0 {
        "Speed limits: unlimited".to_owned()
    } else {
        let fmt = |kib: u32| {
            if kib == 0 {
                "∞".to_owned()
            } else {
                format!("{kib} KiB/s")
            }
        };
        format!("Limits  ↓ {}  ↑ {}", fmt(dl), fmt(ul))
    };
    let lim_rect = Rect::from_min_max(
        Pos2::new(inner.left(), spark.bottom() + 2.0),
        Pos2::new(inner.right(), inner.bottom()),
    );
    draw_fit(p, lim_rect, Align2::LEFT_CENTER, &limits, f_mono(9.0), FAINT);
}

fn engine_disk_card(ui: &mut Ui, model: &UiModel, view: &mut View, width: f32) {
    let frame = Frame::NONE
        .fill(BG_MAIN)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(8, 8, 5, 5));
    frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let inner = (width - 16.0).max(80.0);
        ui.set_width(inner);
        ui.set_min_width(inner);
        ui.set_max_width(inner);

        let (hrect, _) = ui.allocate_exact_size(Vec2::new(inner, 16.0), Sense::hover());
        let p = ui.painter().clone();
        p.circle_filled(
            Pos2::new(hrect.left() + 3.5, hrect.center().y),
            3.0,
            if model.session.engine_running { GREEN } else { YELLOW },
        );
        p.text(
            Pos2::new(hrect.left() + 11.0, hrect.center().y),
            Align2::LEFT_CENTER,
            "ENGINE & DISK",
            f_semi(9.0),
            TEAL,
        );
        let gear = Rect::from_center_size(
            Pos2::new(hrect.right() - 8.0, hrect.center().y),
            Vec2::splat(16.0),
        );
        let resp = ui.interact(
            gear,
            ui.scope_id().with("ox_sidebar_settings_btn"),
            Sense::click(),
        );
        let hovered = resp.hovered();
        let p = ui.painter().clone();
        if hovered {
            p.rect_filled(gear, CornerRadius::same(4), PANEL2);
        }
        paint_icon(&p, gear.shrink(2.5), Icon::Gear, if hovered { TEXT } else { MUTED });
        if resp.clicked() {
            *view = View::Settings;
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let _ = resp.on_hover_text("Open Settings");

        ui.add_space(3.0);
        let active = model.torrents.iter().filter(|t| t.state.is_active()).count();
        let total = model.torrents.len();
        let disk = format!("{:.1} MB/s", model.session.disk_mb_s.max(0.0));
        let dht = format!("{} nodes", model.session.dht_nodes);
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
            TEAL,
        );
        metric_row(
            ui,
            inner,
            "Disk I/O",
            &disk,
            (model.session.disk_mb_s.max(0.0) / 200.0).clamp(0.0, 1.0),
            ACCENT,
        );
        metric_row(
            ui,
            inner,
            "DHT Nodes",
            &dht,
            (model.session.dht_nodes as f32 / 600.0).clamp(0.0, 1.0),
            GREEN,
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
    p.rect_filled(bar_rect, CornerRadius::same(1), PANEL2);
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

fn external_ip_chip(vpn: &VpnUi) -> (String, Color32) {
    match (&vpn.external_ip, vpn.external_ip_source) {
        (Some(ip), ExternalIpSourceUi::Vpn) => (format!("External IP {ip}"), TEAL),
        (Some(ip), ExternalIpSourceUi::Direct) => (format!("External IP {ip} · direct"), YELLOW),
        _ => ("External IP —".to_owned(), FAINT),
    }
}

fn status_bar(ui: &mut Ui, model: &UiModel) {
    let rect = ui.max_rect();
    let p = ui.painter().clone();
    let cy = rect.center().y;
    p.rect_filled(rect, CornerRadius::ZERO, TOP);
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.top() + 0.5),
            Pos2::new(rect.right(), rect.top() + 0.5),
        ],
        Stroke::new(1.0, BORDER),
    );

    // Right side: VPN pill, optional external IP, then live speeds with totals.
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
    let vfont = f_semi(10.0);
    let vw = measure(&p, vlabel, &vfont) + 26.0;
    let vpn_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 10.0 - vw, cy - 9.5),
        Vec2::new(vw, 19.0),
    );
    p.rect_filled(vpn_rect, CornerRadius::same(10), vbg);
    p.rect_stroke(
        vpn_rect,
        CornerRadius::same(10),
        Stroke::new(1.0, vborder),
        StrokeKind::Inside,
    );
    p.circle_filled(Pos2::new(vpn_rect.left() + 9.5, cy), 3.0, vcolor);
    p.text(
        Pos2::new(vpn_rect.left() + 17.0, cy),
        Align2::LEFT_CENTER,
        vlabel,
        vfont,
        vcolor,
    );

    let speed_font = f_mono(10.5);
    let total_font = f_mono(10.0);
    let mut rx = vpn_rect.left() - 12.0;

    // Optional external IP, between the VPN pill and the speed readouts so it
    // sits in the bottom-right corner and stays visible at minimum width.
    if model.settings.show_external_ip {
        let (ip_text, ip_color) = external_ip_chip(vpn);
        let ip_font = f_mono(10.0);
        let ip_w = measure(&p, &ip_text, &ip_font);
        p.text(
            Pos2::new(rx, cy),
            Align2::RIGHT_CENTER,
            &ip_text,
            ip_font,
            ip_color,
        );
        rx -= ip_w + 12.0;
    }

    let draw_rate = |rx: &mut f32, arrow: &str, speed: u64, total: u64, color: Color32| {
        let s = format!("{arrow} {}", format_speed(speed));
        let t = format!("({})", format_bytes(total));
        let sw = measure(&p, &s, &speed_font);
        let tw = measure(&p, &t, &total_font);
        let gap = 5.0;
        if *rx - sw - gap - tw < rect.left() + 60.0 {
            return;
        }
        p.text(
            Pos2::new(*rx, cy),
            Align2::RIGHT_CENTER,
            &t,
            total_font.clone(),
            FAINT,
        );
        p.text(
            Pos2::new(*rx - tw - gap, cy),
            Align2::RIGHT_CENTER,
            &s,
            speed_font.clone(),
            color,
        );
        *rx -= sw + gap + tw + 14.0;
    };
    draw_rate(
        &mut rx,
        "↑",
        model.session.upload_bps,
        model.session.total_uploaded,
        GREEN,
    );
    draw_rate(
        &mut rx,
        "↓",
        model.session.download_bps,
        model.session.total_downloaded,
        TEAL,
    );

    // Left side: bound port, DHT, leak guard and forwarding, clipped before the right section.
    let max_left = rx - 10.0;
    let mut x = rect.left() + 10.0;
    let mono = f_mono(10.0);
    let mono_semi = f_semi(10.5);
    let engine_on = model.session.engine_running;
    let listen_default = if engine_on { "Listening" } else { "Stopped" };
    let listen = if model.session.listen_status.trim().is_empty() {
        listen_default
    } else {
        model.session.listen_status.trim()
    };
    let bound = match vpn.mode {
        VpnModeUi::Direct => "Direct".to_owned(),
        VpnModeUi::BuiltIn => "WireGuard".to_owned(),
        VpnModeUi::NordApp => vpn
            .adapter_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "NordVPN".to_owned()),
    };
    let port_line = format!(
        "Port {} • {} • Bound: {}",
        model.session.listen_port, listen, bound
    );
    let icon_w = 17.0;
    let globe = Rect::from_center_size(Pos2::new(x + 7.0, cy), Vec2::splat(13.0));
    let line_w = measure(&p, &port_line, &mono_semi);
    if x + icon_w + line_w <= max_left {
        paint_icon(
            &p,
            globe,
            Icon::Globe,
            if engine_on { GREEN } else { YELLOW },
        );
        p.text(
            Pos2::new(x + icon_w, cy),
            Align2::LEFT_CENTER,
            &port_line,
            mono_semi.clone(),
            TEXT_SOFT,
        );
        x += icon_w + line_w;
    } else if x + icon_w <= max_left {
        paint_icon(
            &p,
            globe,
            Icon::Globe,
            if engine_on { GREEN } else { YELLOW },
        );
        x += icon_w;
    }
    let sep_gap = 13.0_f32;
    let mut need_sep = x > rect.left() + 10.0;
    let mut push_seg = |text: &str, color: Color32, font: &egui::FontId| {
        let w = measure(&p, text, font);
        let extra = if need_sep { sep_gap } else { 0.0 };
        if x + extra + w > max_left {
            return;
        }
        if need_sep {
            let sx = x + sep_gap * 0.5;
            p.line_segment(
                [Pos2::new(sx, cy - 5.0), Pos2::new(sx, cy + 5.0)],
                Stroke::new(1.0, BORDER),
            );
        }
        x += extra;
        p.text(Pos2::new(x, cy), Align2::LEFT_CENTER, text, font.clone(), color);
        x += w;
        need_sep = true;
    };
    let dht_text = format!("DHT: {} nodes", model.session.dht_nodes);
    push_seg(&dht_text, MUTED, &mono);
    let (guard_label, guard_color, _) = leak_guard_display(vpn);
    let guard_text = match guard_label {
        "ARMED" => "Leak guard: armed",
        "ACTIVE" => "Leak guard: active",
        "HOLDING" => "Leak guard: holding",
        "OFF" => "Leak guard: off",
        _ => "Leak guard: idle",
    };
    push_seg(
        guard_text,
        if guard_color == FAINT { FAINT } else { guard_color },
        &mono,
    );
    let forwarding = model.session.port_forwarding.trim();
    if !forwarding.is_empty() {
        let fwd_text = format!("Forwarding: {forwarding}");
        push_seg(&fwd_text, MUTED, &mono);
    }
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

fn safety_detail_line(ui: &mut Ui, label: &str, value: &str) {
    ui.label(
        RichText::new(label)
            .font(f_mono(9.5))
            .color(FAINT),
    );
    ui.add(
        egui::Label::new(RichText::new(value).font(f_reg(11.5)).color(TEXT_SOFT)).wrap(),
    );
    ui.add_space(4.0);
}

fn safety_finding_row(ui: &mut Ui, finding: &str) {
    ui.horizontal(|ui| {
        let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        paint_icon(ui.painter(), ir, Icon::Alert, RED);
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(RichText::new(finding).font(f_reg(11.5)).color(TEXT_SOFT)).wrap(),
        );
    });
    ui.add_space(2.0);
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

    #[test]
    fn external_ip_chip_formats_vpn_direct_and_unknown_ips() {
        let mut vpn = VpnUi {
            external_ip: Some("186.247.175.112".into()),
            external_ip_source: ExternalIpSourceUi::Vpn,
            ..Default::default()
        };
        assert_eq!(
            external_ip_chip(&vpn),
            ("External IP 186.247.175.112".to_owned(), TEAL)
        );
        vpn.external_ip = Some("73.187.11.109".into());
        vpn.external_ip_source = ExternalIpSourceUi::Direct;
        assert_eq!(
            external_ip_chip(&vpn),
            ("External IP 73.187.11.109 · direct".to_owned(), YELLOW)
        );
        vpn.external_ip = None;
        vpn.external_ip_source = ExternalIpSourceUi::Unknown;
        assert_eq!(
            external_ip_chip(&vpn),
            ("External IP —".to_owned(), FAINT)
        );
    }

    #[test]
    fn animation_repaint_only_for_live_states() {
        let mut model = UiModel::default();
        assert!(!needs_animation_repaint(&model));
        model.session.engine_running = true;
        assert!(!needs_animation_repaint(&model));
        model.pending.push(PendingUi {
            id: 1,
            label: "magnet".to_owned(),
            state: "Resolving".to_owned(),
            error: None,
            ..Default::default()
        });
        assert!(needs_animation_repaint(&model));
        model.pending.clear();
        model.vpn.checking = true;
        assert!(needs_animation_repaint(&model));
        model.vpn.checking = false;
        model.update.status = UpdateStatusUi::Downloading;
        assert!(needs_animation_repaint(&model));
        model.update.status = UpdateStatusUi::Idle;
        model.trackers.refreshing = true;
        assert!(needs_animation_repaint(&model));
        model.trackers.refreshing = false;
        model.peerblock.refreshing = true;
        assert!(needs_animation_repaint(&model));
    }

    fn test_app(model: UiModel) -> OxidBitApp {
        let model = Arc::new(model);
        OxidBitApp {
            settings: SettingsState::new(&model),
            model,
            actions: Vec::new(),
            view: View::Transfers,
            transfers: TransfersState::default(),
            health_column_rev: None,
            peerblock: PeerBlockState::default(),
            trackers: TrackersState::default(),
            add_modal_open: false,
            add_input: String::new(),
            add_error: None,
            remove_target: None,
            label_target: None,
            label_input: String::new(),
            review_modal_id: None,
            review_dismissed: BTreeSet::new(),
            minimize_requested: false,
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
            app.draw_safety_modal(ctx);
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
            ids: vec![7],
            label: "Ubuntu 26.04.1 LTS Desktop (amd64).iso".to_owned(),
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

    fn run_ui_frame(
        ctx: &egui::Context,
        ui_id: &str,
        screen: Rect,
        events: Vec<egui::Event>,
        draw: impl FnOnce(&egui::Context, &mut Ui),
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut draw = Some(draw);
        let output = ctx.run_pass(raw, |ctx| {
            let mut ui = Ui::new(
                ctx.clone(),
                Id::unique(ui_id),
                UiBuilder::new()
                    .max_rect(screen)
                    .layout(Layout::top_down(Align::Min)),
            );
            if let Some(draw) = draw.take() {
                draw(ctx, &mut ui);
            }
        });
        output.drop_without_applying_deltas();
    }

    fn run_transfers_frame(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        screen: Rect,
        events: Vec<egui::Event>,
    ) {
        run_ui_frame(ctx, "ox_transfers_test_ui", screen, events, |_, ui| {
            transfers_view(ui, model, state, actions);
        });
    }

    fn pending_model(id: u64) -> UiModel {
        let mut model = UiModel::default();
        model.pending.push(PendingUi {
            id,
            label: "Magnet 75CEC5EF".to_owned(),
            state: "Resolving magnet metadata…".to_owned(),
            error: None,
            ..Default::default()
        });
        model
    }

    #[test]
    fn transfers_table_only_renders_visible_rows() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = UiModel {
            torrents: (0..80)
                .map(|id| TorrentUi {
                    id,
                    name: format!("Torrent {id:03}"),
                    state: TorrentStateUi::Downloading,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut state = TransfersState::default();
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());

        assert!(ctx
            .read_response(Id::unique(("ox_torrent_row", 0usize)))
            .is_some());
        assert!(ctx
            .read_response(Id::unique(("ox_torrent_row", 79usize)))
            .is_none());
        assert!(state.order_cache_signature.is_some());
        assert_eq!(state.order_cache_indices.len(), 80);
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

    fn tracker_menu_model() -> UiModel {
        let url = "udp://tracker.example:1337/announce";
        let mut model = UiModel::default();
        model.torrents.push(TorrentUi {
            id: 7,
            name: "Ubuntu".to_owned(),
            state: TorrentStateUi::Downloading,
            trackers: vec![url.to_owned()],
            tracker_details: vec![TrackerUi {
                url: url.to_owned(),
                status: TrackerStatusUi::Working,
                seeds: Some(12),
                peers: Some(4),
                peers_returned: Some(9),
                interval_secs: Some(1800),
                ..Default::default()
            }],
            ..Default::default()
        });
        model.torrents.push(TorrentUi {
            id: 8,
            name: "Debian".to_owned(),
            state: TorrentStateUi::Downloading,
            ..Default::default()
        });
        model
    }

    fn click_pointer(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        screen: Rect,
        pos: Pos2,
        button: egui::PointerButton,
    ) {
        let modifiers = egui::Modifiers::default();
        let press = egui::Event::PointerButton {
            pos,
            button,
            pressed: true,
            modifiers,
        };
        let release = egui::Event::PointerButton {
            pos,
            button,
            pressed: false,
            modifiers,
        };
        run_transfers_frame(
            ctx,
            model,
            state,
            actions,
            screen,
            vec![egui::Event::PointerMoved(pos), press],
        );
        run_transfers_frame(ctx, model, state, actions, screen, vec![release]);
    }

    /// Open a row context menu and return the popup rect. The popup area ID is
    /// the row response ID with egui's "popup" suffix.
    fn open_row_context_menu(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        screen: Rect,
        row_id: Id,
    ) -> Rect {
        let row = ctx
            .read_response(row_id)
            .unwrap_or_else(|| panic!("missing row response for {row_id:?}"));
        assert!(row.rect.width() > 20.0 && row.rect.height() > 20.0);
        click_pointer(
            ctx,
            model,
            state,
            actions,
            screen,
            row.rect.center(),
            egui::PointerButton::Secondary,
        );
        // Let the popup finish its sizing pass before reading its rect.
        for _ in 0..2 {
            run_transfers_frame(ctx, model, state, actions, screen, Vec::new());
        }
        ctx.memory(|m| m.area_rect(row_id.with("popup")))
            .unwrap_or_else(|| panic!("context menu popup did not open for {row_id:?}"))
    }

    /// First item in a context menu: 6 px menu margin + half of a 26 px button.
    fn first_menu_item_pos(popup: Rect) -> Pos2 {
        Pos2::new(popup.center().x, popup.top() + 6.0 + 13.0)
    }

    /// Second item in a context menu: first item + 26 px height + 6 px spacing.
    fn second_menu_item_pos(popup: Rect) -> Pos2 {
        Pos2::new(popup.center().x, popup.top() + 6.0 + 26.0 + 6.0 + 13.0)
    }

    #[test]
    fn tracker_tab_reannounce_all_button_emits_action() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = tracker_menu_model();
        let mut state = TransfersState::default();
        state.selected_id = Some(7);
        state.selected_ids.insert(7);
        state.detail_tab = crate::transfers::DetailTab::Trackers;
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));

        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let btn = ctx
            .read_response(Id::unique(("ox_tr_reannounce_all", 7usize)))
            .expect("Reannounce All button must exist");
        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            btn.rect.center(),
            egui::PointerButton::Primary,
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UiAction::ReannounceTrackers { ids, tracker: None } if ids == &vec![7]
            )),
            "Reannounce All click must emit ReannounceTrackers, got {actions:?}"
        );
    }

    #[test]
    fn torrent_row_context_menu_reannounce_uses_selected_group() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = tracker_menu_model();
        let mut state = TransfersState::default();
        state.selected_ids = [7, 8].into_iter().collect();
        state.selected_id = Some(7);
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());

        let row_id = Id::unique(("ox_torrent_row", 7usize));
        let popup = open_row_context_menu(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            row_id,
        );
        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            first_menu_item_pos(popup),
            egui::PointerButton::Primary,
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UiAction::ReannounceTrackers { ids, tracker: None } if ids == &vec![7, 8]
            )),
            "Reannounce Trackers on a selected row must cover the whole group, got {actions:?}"
        );
    }

    #[test]
    fn tracker_row_context_menu_emits_targeted_and_all_reannounce() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = tracker_menu_model();
        let url = "udp://tracker.example:1337/announce";
        let mut state = TransfersState::default();
        state.selected_id = Some(7);
        state.selected_ids.insert(7);
        state.detail_tab = crate::transfers::DetailTab::Trackers;
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0));
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());

        let row_id = Id::unique(("ox_tracker_row", 7usize, url));
        let popup = open_row_context_menu(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            row_id,
        );
        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            first_menu_item_pos(popup),
            egui::PointerButton::Primary,
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UiAction::ReannounceTrackers { ids, tracker: Some(t) }
                    if ids == &vec![7] && t == url
            )),
            "Reannounce This Tracker must target one tracker URL, got {actions:?}"
        );

        actions.clear();
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let popup = open_row_context_menu(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            row_id,
        );
        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            second_menu_item_pos(popup),
            egui::PointerButton::Primary,
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UiAction::ReannounceTrackers { ids, tracker: None } if ids == &vec![7]
            )),
            "Reannounce All Trackers must emit an all-tracker action, got {actions:?}"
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
            ..Default::default()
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
        assert_eq!(
            state.remove_request,
            Some((vec![7], "Ubuntu".to_owned()))
        );
        assert_eq!(actions.len(), 1);
    }

    #[test]
    fn multi_selection_click_and_context_helpers() {
        use crate::transfers::{
            apply_row_click, apply_row_context_click, is_torrent_selected,
        };
        let rows = [11usize, 12, 13, 14];
        let plain = egui::Modifiers::default();
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        let mut state = TransfersState::default();

        apply_row_click(&mut state, &rows, 12, plain);
        assert_eq!(state.selected_ids.iter().copied().collect::<Vec<_>>(), [12]);
        assert_eq!(state.selected_id, Some(12));
        assert_eq!(state.selection_anchor_id, Some(12));

        // Ctrl-click adds a row and moves the focus to it.
        apply_row_click(&mut state, &rows, 14, ctrl);
        assert_eq!(
            state.selected_ids.iter().copied().collect::<Vec<_>>(),
            [12, 14]
        );
        assert_eq!(state.selected_id, Some(14));
        apply_row_click(&mut state, &rows, 14, ctrl);
        assert_eq!(state.selected_ids.iter().copied().collect::<Vec<_>>(), [12]);
        assert_eq!(state.selected_id, Some(12));
        // Ctrl-click on the only selected row keeps it selected.
        apply_row_click(&mut state, &rows, 12, ctrl);
        assert_eq!(state.selected_ids.iter().copied().collect::<Vec<_>>(), [12]);

        // Shift-click selects the inclusive range from the anchor.
        apply_row_click(&mut state, &rows, 11, plain);
        apply_row_click(&mut state, &rows, 13, shift);
        assert_eq!(
            state.selected_ids.iter().copied().collect::<Vec<_>>(),
            [11, 12, 13]
        );
        assert_eq!(state.selected_id, Some(13));
        assert_eq!(state.selection_anchor_id, Some(11));
        apply_row_click(&mut state, &rows, 14, shift);
        assert_eq!(
            state.selected_ids.iter().copied().collect::<Vec<_>>(),
            [11, 12, 13, 14]
        );
        assert_eq!(state.selected_id, Some(14));
        assert_eq!(state.selection_anchor_id, Some(11));

        // Right-click on a selected row keeps the group; an unselected row
        // collapses the selection to itself.
        state.selected_ids = [11, 13].into_iter().collect();
        state.selected_id = Some(11);
        apply_row_context_click(&mut state, 13);
        assert!(is_torrent_selected(&state, 11));
        assert!(is_torrent_selected(&state, 13));
        apply_row_context_click(&mut state, 12);
        assert!(!is_torrent_selected(&state, 11));
        assert!(is_torrent_selected(&state, 12));
        assert_eq!(state.selected_id, Some(12));
        assert_eq!(state.selected_ids.iter().copied().collect::<Vec<_>>(), [12]);
    }

    #[test]
    fn multi_selection_remove_request_lists_selected_torrents() {
        let mut model = UiModel::default();
        for (id, name) in [(1usize, "Alpha"), (2, "Beta"), (3, "Gamma")] {
            model.torrents.push(TorrentUi {
                id,
                name: name.to_owned(),
                ..Default::default()
            });
        }
        let mut state = TransfersState::default();
        state.selected_ids = [1, 3].into_iter().collect();
        state.selected_id = Some(1);
        let mut actions = Vec::new();
        crate::transfers::remove_selected(&model, &mut state, &mut actions);
        assert!(actions.is_empty());
        assert_eq!(
            state.remove_request,
            Some((vec![1, 3], "Alpha and 1 more".to_owned()))
        );
    }

    #[test]
    fn completed_torrents_offer_resume() {
        assert!(TorrentStateUi::Completed.can_resume());
        assert!(TorrentStateUi::Paused.can_resume());
        assert!(TorrentStateUi::Error.can_resume());
        assert!(!TorrentStateUi::Seeding.can_resume());
        assert!(!TorrentStateUi::Downloading.can_resume());
        assert!(!TorrentStateUi::Queued.can_resume());
        assert!(!TorrentStateUi::Metadata.can_resume());
        assert!(!TorrentStateUi::Initializing.can_resume());
    }

    #[test]
    fn window_controls_sit_at_right_without_overlapping_nav_space() {
        for width in [1180.0_f32, 1600.0] {
            let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, TOP_H));
            let layout = WindowControlLayout::new(bar);
            assert_eq!(layout.close.right(), width);
            assert_eq!(layout.close.left(), layout.maximize.right());
            assert_eq!(layout.maximize.left(), layout.minimize.right());
            assert_eq!(layout.close.width(), WINDOW_CONTROL_WIDTH);
            assert_eq!(layout.minimize.width(), WINDOW_CONTROL_WIDTH);
            assert_eq!(layout.left(), width - WINDOW_CONTROL_WIDTH * 3.0);
            assert!(layout.left() > width * 0.8);
            for (_, rect) in layout.items() {
                assert_eq!(rect.top(), bar.top());
                assert_eq!(rect.bottom(), bar.bottom());
                assert!(bar.contains_rect(rect));
            }
        }
    }

    #[test]
    fn window_controls_emit_expected_viewport_commands() {
        // Minimize and Close are requests to the app shell (tray or exit).
        assert_eq!(window_control_command(WindowControl::Minimize, false), None);
        assert_eq!(window_control_command(WindowControl::Close, false), None);
        assert_eq!(
            window_control_command(WindowControl::Maximize, false),
            Some(egui::ViewportCommand::Maximized(true))
        );
        assert_eq!(
            window_control_command(WindowControl::Maximize, true),
            Some(egui::ViewportCommand::Maximized(false))
        );
        assert_eq!(WindowControl::Maximize.tooltip(false), "Maximize");
        assert_eq!(WindowControl::Maximize.tooltip(true), "Restore");
    }

    #[test]
    fn window_control_clicks_emit_viewport_commands() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));
        let mut app = test_app(UiModel::default());
        let run = |ctx: &egui::Context,
                   app: &mut OxidBitApp,
                   events: Vec<egui::Event>|
         -> Vec<egui::ViewportCommand> {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let output = ctx.run_pass(raw, |ctx| {
                let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(screen.width(), TOP_H));
                let mut ui = Ui::new(
                    ctx.clone(),
                    Id::unique("ox_top_bar_controls_test"),
                    UiBuilder::new()
                        .max_rect(bar)
                        .layout(Layout::top_down(Align::Min)),
                );
                app.top_bar(&mut ui);
            });
            let commands = output
                .viewport_output
                .values()
                .flat_map(|v| v.commands.iter().cloned())
                .collect();
            output.drop_without_applying_deltas();
            commands
        };
        let click = |ctx: &egui::Context,
                     app: &mut OxidBitApp,
                     pos: Pos2|
         -> Vec<egui::ViewportCommand> {
            let _ = run(ctx, app, Vec::new());
            let press = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            };
            let _ = run(ctx, app, vec![egui::Event::PointerMoved(pos), press]);
            let release = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            };
            run(ctx, app, vec![release])
        };

        let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(screen.width(), TOP_H));
        let layout = WindowControlLayout::new(bar);
        let commands = click(&ctx, &mut app, layout.minimize.center());
        assert!(
            !commands.contains(&egui::ViewportCommand::Minimized(true)),
            "minimize click must go through the shell: {commands:?}"
        );
        assert!(app.take_minimize_request(), "minimize click must raise a request");
        assert!(!app.take_minimize_request(), "the request is consumed once");
        let commands = click(&ctx, &mut app, layout.maximize.center());
        assert!(
            commands.contains(&egui::ViewportCommand::Maximized(true)),
            "maximize click commands: {commands:?}"
        );
        let commands = click(&ctx, &mut app, layout.close.center());
        assert!(
            !commands.contains(&egui::ViewportCommand::Close),
            "close click must go through the shell: {commands:?}"
        );
        assert!(app.is_close_requested(), "close click must raise a request");
    }

    #[test]
    fn top_bar_background_drag_starts_window_drag() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));
        let mut app = test_app(UiModel::default());
        let run = |ctx: &egui::Context,
                   app: &mut OxidBitApp,
                   events: Vec<egui::Event>|
         -> Vec<egui::ViewportCommand> {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let output = ctx.run_pass(raw, |ctx| {
                let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(screen.width(), TOP_H));
                let mut ui = Ui::new(
                    ctx.clone(),
                    Id::unique("ox_top_bar_drag_test"),
                    UiBuilder::new()
                        .max_rect(bar)
                        .layout(Layout::top_down(Align::Min)),
                );
                app.top_bar(&mut ui);
            });
            let commands = output
                .viewport_output
                .values()
                .flat_map(|v| v.commands.iter().cloned())
                .collect();
            output.drop_without_applying_deltas();
            commands
        };
        let start = Pos2::new(80.0, TOP_H * 0.5);
        let _ = run(&ctx, &mut app, Vec::new());
        let press = egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        };
        let _ = run(&ctx, &mut app, vec![egui::Event::PointerMoved(start), press]);
        let moved = start + Vec2::new(24.0, 0.0);
        let commands = run(&ctx, &mut app, vec![egui::Event::PointerMoved(moved)]);
        assert!(
            commands.contains(&egui::ViewportCommand::StartDrag),
            "drag commands: {commands:?}"
        );
        let release = egui::Event::PointerButton {
            pos: moved,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        };
        let _ = run(&ctx, &mut app, vec![release]);
    }

    #[test]
    fn update_exit_request_closes_window() {
        let mut model = UiModel::default();
        let app = test_app(model.clone());
        assert!(!app.is_close_requested());
        assert!(!app.is_exit_requested());
        model.update.exit_requested = true;
        let app = test_app(model);
        assert!(app.is_close_requested());
        assert!(app.is_exit_requested());
    }

    #[test]
    fn shell_requests_clear_after_handling() {
        let mut app = test_app(UiModel::default());
        app.minimize_requested = true;
        assert!(app.take_minimize_request());
        assert!(!app.take_minimize_request());
        app.close_requested = true;
        assert!(app.is_close_requested());
        app.clear_close_request();
        assert!(!app.is_close_requested());
    }

    #[test]
    fn top_bar_drag_regions_skip_update_badge() {
        let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, TOP_H));
        let badge = Rect::from_min_max(Pos2::new(205.0, 10.0), Pos2::new(292.0, 34.0));
        let regions = top_bar_drag_rects(bar, 318.0, 736.0, 1042.0, Some(badge));
        assert!(!regions.is_empty());
        for region in &regions {
            assert!(bar.contains_rect(*region));
            assert!(
                !region.intersects(badge),
                "drag region overlaps update badge: {region:?}"
            );
        }
        assert!(
            regions
                .iter()
                .any(|r| r.contains(Pos2::new(80.0, TOP_H * 0.5)))
        );
        assert!(
            regions
                .iter()
                .any(|r| r.contains(Pos2::new(900.0, TOP_H * 0.5)))
        );

        let plain = top_bar_drag_rects(bar, 318.0, 736.0, 1042.0, None);
        assert!(
            plain[0].contains(Pos2::new(80.0, TOP_H * 0.5)),
            "brand area should still drag without a badge"
        );
        assert!(plain[0].right() >= 314.0);
    }

    #[test]
    fn top_bar_update_badge_click_opens_settings() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));
        let mut model = UiModel::default();
        model.version = "0.1.0".to_owned();
        model.update.status = UpdateStatusUi::Available;
        model.update.latest_version = Some("0.2.0".to_owned());
        let badge_text = top_bar_badge_text(&model.update).expect("badge text");
        let mut app = test_app(model);

        let painter = egui::Painter::new(
            ctx.clone(),
            egui::LayerId::background(),
            screen,
        );
        let mut x = 10.0 + 20.0 + 7.0;
        x += measure(&painter, "OxidBit", &f_bold(14.5)) + 6.0;
        x += measure(&painter, "v0.1.0", &f_mono(9.5)) + 16.0 + 8.0;
        let badge_width = measure(&painter, &badge_text, &f_semi(10.0)) + 16.0;
        let badge_center = Pos2::new(x + badge_width * 0.5, TOP_H * 0.5);

        let run = |ctx: &egui::Context,
                   app: &mut OxidBitApp,
                   events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let output = ctx.run_pass(raw, |ctx| {
                let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(screen.width(), TOP_H));
                let mut ui = Ui::new(
                    ctx.clone(),
                    Id::unique("ox_top_bar_badge_test"),
                    UiBuilder::new()
                        .max_rect(bar)
                        .layout(Layout::top_down(Align::Min)),
                );
                app.top_bar(&mut ui);
            });
            output.drop_without_applying_deltas();
        };
        let _ = run(&ctx, &mut app, Vec::new());
        let press = egui::Event::PointerButton {
            pos: badge_center,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        };
        let _ = run(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(badge_center), press],
        );
        let release = egui::Event::PointerButton {
            pos: badge_center,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        };
        let _ = run(&ctx, &mut app, vec![release]);
        assert_eq!(app.view, View::Settings);
    }

    #[test]
    fn window_resize_regions_cover_edges_and_corners_without_overlap() {
        use egui::viewport::ResizeDirection as Dir;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));
        let bar = Rect::from_min_size(screen.min, Vec2::new(screen.width(), TOP_H));
        let controls = WindowControlLayout::new(bar);
        let regions = window_resize_regions(screen, controls);
        assert_eq!(regions.len(), 7);
        for dir in [
            Dir::North,
            Dir::South,
            Dir::East,
            Dir::West,
            Dir::NorthWest,
            Dir::SouthEast,
            Dir::SouthWest,
        ] {
            assert!(
                regions.iter().any(|(_, d, _)| *d == dir),
                "missing resize direction {dir:?}"
            );
        }
        assert!(
            !regions.iter().any(|(_, d, _)| *d == Dir::NorthEast),
            "caption buttons own the north-east corner"
        );
        for (i, (a, _, _)) in regions.iter().enumerate() {
            assert!(screen.contains_rect(*a));
            assert!(a.width() > 0.0 && a.height() > 0.0);
            for (b, _, _) in regions.iter().skip(i + 1) {
                let overlap = a.intersect(*b);
                assert!(
                    overlap.width() <= 0.0 || overlap.height() <= 0.0,
                    "resize regions overlap: {a:?} and {b:?}"
                );
            }
        }
        assert_eq!(
            regions[0].0,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(10.0, 10.0))
        );
        // No resize region may overlap a caption button, including the top
        // strip and the top-right close corner.
        for control_rect in [controls.minimize, controls.maximize, controls.close] {
            let interior = control_rect.shrink(0.5);
            let points = [
                interior.left_top(),
                interior.right_top(),
                Pos2::new(interior.center().x, interior.top()),
                interior.left_bottom(),
                interior.right_bottom(),
                interior.center(),
            ];
            for (rect, _, _) in &regions {
                let overlap = rect.intersect(control_rect);
                assert!(
                    overlap.width() <= 0.0 || overlap.height() <= 0.0,
                    "resize region {rect:?} overlaps caption button {control_rect:?}"
                );
                for point in points {
                    assert!(
                        !rect.contains(point),
                        "resize region {rect:?} captures caption button point {point:?}"
                    );
                }
            }
        }
        // Resizing still works on the left part of the top edge and below the
        // caption buttons on the right edge.
        assert!(regions.iter().any(|(rect, dir, _)| {
            *dir == Dir::North && rect.contains(Pos2::new(120.0, 2.0))
        }));
        assert!(regions.iter().any(|(rect, dir, _)| {
            *dir == Dir::East && rect.contains(Pos2::new(1178.0, 400.0))
        }));
    }

    #[test]
    fn sync_selection_prunes_removed_rows_and_keeps_group() {
        let mut model = UiModel::default();
        for id in [1usize, 2, 3] {
            model.torrents.push(TorrentUi {
                id,
                name: format!("Torrent {id}"),
                ..Default::default()
            });
        }
        let mut app = test_app(model);
        app.transfers.selected_ids = [1, 2].into_iter().collect();
        app.transfers.selected_id = Some(2);
        app.transfers.selection_anchor_id = Some(1);
        app.sync_selection();
        assert_eq!(app.transfers.selected_ids.iter().copied().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(app.transfers.selected_id, Some(2));
        assert_eq!(app.transfers.selection_anchor_id, Some(1));

        Arc::make_mut(&mut app.model).torrents.retain(|t| t.id != 2);
        app.sync_selection();
        assert_eq!(app.transfers.selected_ids.iter().copied().collect::<Vec<_>>(), [1]);
        assert_eq!(app.transfers.selected_id, Some(1));
        assert_eq!(app.transfers.selection_anchor_id, Some(1));
        assert!(app
            .actions
            .iter()
            .any(|a| matches!(a, UiAction::SelectTorrent(1))));

        Arc::make_mut(&mut app.model).torrents.retain(|t| t.id != 1);
        app.sync_selection();
        assert_eq!(app.transfers.selected_id, Some(3));
        assert_eq!(app.transfers.selected_ids.iter().copied().collect::<Vec<_>>(), [3]);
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
        assert!(app.transfers.selected_ids.is_empty());

        Arc::make_mut(&mut app.model).pending.clear();
        app.sync_selection();
        assert_eq!(app.transfers.selected_pending_id, None);
        assert_eq!(app.transfers.selected_id, Some(7));
        assert_eq!(app.transfers.selected_ids.iter().copied().collect::<Vec<_>>(), [7]);
    }

    #[test]
    fn statistics_view_aliases_and_nav_entry_exist() {
        let mut app = test_app(UiModel::default());
        for name in ["statistics", "stats", "stats_overview", "STATISTICS"] {
            app.set_view_by_name(name);
            assert_eq!(app.view, View::Statistics);
        }
        assert_eq!(View::Statistics.label(), "Statistics");
        assert!(TOP_NAV_ITEMS.contains(&View::Statistics));
    }

    fn toolbar_test_model() -> UiModel {
        let mut model = UiModel::default();
        model.vpn.gate_open = true;
        model.torrents = vec![
            TorrentUi {
                id: 1,
                name: "Active".to_owned(),
                state: TorrentStateUi::Downloading,
                ..Default::default()
            },
            TorrentUi {
                id: 2,
                name: "Paused".to_owned(),
                state: TorrentStateUi::Paused,
                progress: 0.4,
                ..Default::default()
            },
            TorrentUi {
                id: 3,
                name: "Seed".to_owned(),
                state: TorrentStateUi::Seeding,
                progress: 1.0,
                ..Default::default()
            },
        ];
        model
    }

    fn run_toolbar_frame(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        events: Vec<egui::Event>,
    ) {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, TOOLBAR_H));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let output = ctx.run_pass(raw, |ctx| {
            let mut ui = Ui::new(
                ctx.clone(),
                Id::unique("ox_toolbar_click_test"),
                UiBuilder::new()
                    .max_rect(screen)
                    .layout(Layout::top_down(Align::Min)),
            );
            crate::transfers::toolbar(&mut ui, model, state, actions);
        });
        output.drop_without_applying_deltas();
    }

    fn click_toolbar_at(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        pos: Pos2,
    ) {
        let _ = run_toolbar_frame(ctx, model, state, actions, Vec::new());
        let modifiers = egui::Modifiers::default();
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers,
        };
        let _ = run_toolbar_frame(
            ctx,
            model,
            state,
            actions,
            vec![egui::Event::PointerMoved(pos), press],
        );
        let release = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers,
        };
        let _ = run_toolbar_frame(ctx, model, state, actions, vec![release]);
    }

    #[test]
    fn transfers_toolbar_pointer_clicks_trigger_actions() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = toolbar_test_model();

        let mut state = TransfersState::default();
        let mut actions = Vec::new();
        click_toolbar_at(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            Pos2::new(24.0, TOOLBAR_H * 0.5),
        );
        assert!(state.open_add_modal, "Add button must open the Add modal");

        let mut resume_hit = false;
        for x in (160..=270).step_by(3) {
            let mut state = TransfersState::default();
            state.selected_id = Some(2);
            state.selected_ids.insert(2);
            let mut actions = Vec::new();
            click_toolbar_at(
                &ctx,
                &model,
                &mut state,
                &mut actions,
                Pos2::new(x as f32, TOOLBAR_H * 0.5),
            );
            if actions
                .iter()
                .any(|a| matches!(a, UiAction::ResumeMany(ids) if ids == &vec![2]))
            {
                resume_hit = true;
                break;
            }
        }
        assert!(resume_hit, "Resume button must emit ResumeMany for the selection");

        let mut pause_hit = false;
        for x in (250..=350).step_by(3) {
            let mut state = TransfersState::default();
            state.selected_id = Some(1);
            state.selected_ids.insert(1);
            let mut actions = Vec::new();
            click_toolbar_at(
                &ctx,
                &model,
                &mut state,
                &mut actions,
                Pos2::new(x as f32, TOOLBAR_H * 0.5),
            );
            if actions
                .iter()
                .any(|a| matches!(a, UiAction::PauseMany(ids) if ids == &vec![1]))
            {
                pause_hit = true;
                break;
            }
        }
        assert!(pause_hit, "Pause button must emit PauseMany for the selection");

        let mut remove_hit = false;
        for x in (330..=435).step_by(3) {
            let mut state = TransfersState::default();
            state.selected_id = Some(1);
            state.selected_ids.insert(1);
            let mut actions = Vec::new();
            click_toolbar_at(
                &ctx,
                &model,
                &mut state,
                &mut actions,
                Pos2::new(x as f32, TOOLBAR_H * 0.5),
            );
            if state.remove_request.is_some() {
                remove_hit = true;
                break;
            }
        }
        assert!(remove_hit, "Remove button must open the remove confirmation");

        let mut settings_hit = false;
        for x in (400..=540).step_by(3) {
            let mut state = TransfersState::default();
            let mut actions = Vec::new();
            click_toolbar_at(
                &ctx,
                &model,
                &mut state,
                &mut actions,
                Pos2::new(x as f32, TOOLBAR_H * 0.5),
            );
            if state.goto_settings {
                settings_hit = true;
                break;
            }
        }
        assert!(settings_hit, "Settings button must request the Settings view");
    }

    #[test]
    fn columns_toolbar_menu_toggles_the_health_column() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = toolbar_test_model();
        let mut state = TransfersState::default();
        let mut actions = Vec::new();
        assert!(!state.show_health_column, "health column starts off");

        // First frame lays out the toolbar and records the Columns button.
        let _ = run_toolbar_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        let button: Rect = ctx
            .memory(|m| {
                m.data
                    .get_temp(Id::unique("ox_test_columns_button_rect"))
            })
            .expect("Columns toolbar button must be laid out");
        assert!(button.width() >= 40.0, "Columns button rect: {button:?}");
        click_toolbar_at(&ctx, &model, &mut state, &mut actions, button.center());

        // With the menu open, the next pass lays out its item.
        let _ = run_toolbar_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        let item: Rect = ctx
            .memory(|m| {
                m.data
                    .get_temp(Id::unique("ox_test_column_menu_item_rect"))
            })
            .expect("Columns menu must list the Torrent Health column");
        assert!(item.width() >= 100.0, "menu item rect: {item:?}");
        click_toolbar_at(&ctx, &model, &mut state, &mut actions, item.center());
        assert!(
            state.show_health_column,
            "clicking the menu item must turn on the Torrent Health column"
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, UiAction::SetHealthColumn(true))),
            "turning on the column must save the choice in the settings"
        );
    }

    #[test]
    fn health_header_right_click_menu_turns_the_column_off() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = toolbar_test_model();
        let mut state = TransfersState::default();
        state.show_health_column = true;
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(932.0, 600.0));

        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let header: Rect = ctx
            .memory(|m| {
                m.data
                    .get_temp(Id::unique(("ox_test_col_header_rect", "Health")))
            })
            .expect("Health header must exist while the column is shown");
        assert!(header.width() >= 50.0, "Health header rect: {header:?}");

        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            header.center(),
            egui::PointerButton::Secondary,
        );
        // The open context menu lays out its item on the next pass.
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let item: Rect = ctx
            .memory(|m| {
                m.data
                    .get_temp(Id::unique("ox_test_column_menu_item_rect"))
            })
            .expect("header context menu must list the Torrent Health column");

        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            item.center(),
            egui::PointerButton::Primary,
        );
        assert!(
            !state.show_health_column,
            "the header context menu must turn off the Torrent Health column"
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, UiAction::SetHealthColumn(false))),
            "turning off the column must save the choice in the settings"
        );
    }

    #[test]
    fn health_column_setting_syncs_from_model_and_keeps_local_toggle() {
        let mut model = toolbar_test_model();
        model.settings_rev = 3;
        model.settings.show_health_column = true;
        let mut app = test_app(model);

        // The first model applies the saved column choice.
        app.set_model(app.model.clone());
        assert!(app.transfers.show_health_column);

        // A local toggle stays until a model with a new settings revision arrives.
        app.transfers.show_health_column = false;
        app.set_model(app.model.clone());
        assert!(!app.transfers.show_health_column);

        // The backend echo keeps the chosen value and a later change is applied.
        let mut echoed = (*app.model).clone();
        echoed.settings_rev = 4;
        echoed.settings.show_health_column = false;
        app.set_model(Arc::new(echoed));
        assert!(!app.transfers.show_health_column);

        let mut turned_on = (*app.model).clone();
        turned_on.settings_rev = 5;
        turned_on.settings.show_health_column = true;
        app.set_model(Arc::new(turned_on));
        assert!(app.transfers.show_health_column);
    }

    fn sidebar_test_rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(SIDEBAR_W, 720.0))
    }

    fn run_sidebar_frame(ctx: &egui::Context, app: &mut OxidBitApp, events: Vec<egui::Event>) {
        let screen = sidebar_test_rect();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0))),
            events,
            ..Default::default()
        };
        let output = ctx.run_pass(raw, |ctx| {
            let mut ui = Ui::new(
                ctx.clone(),
                Id::unique("ox_sidebar_click_test"),
                UiBuilder::new()
                    .max_rect(screen)
                    .layout(Layout::top_down(Align::Min)),
            );
            app.sidebar(&mut ui);
        });
        output.drop_without_applying_deltas();
    }

    fn click_sidebar_at(ctx: &egui::Context, app: &mut OxidBitApp, pos: Pos2) {
        let _ = run_sidebar_frame(ctx, app, Vec::new());
        let modifiers = egui::Modifiers::default();
        let press = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers,
        };
        let _ = run_sidebar_frame(
            ctx,
            app,
            vec![egui::Event::PointerMoved(pos), press],
        );
        let release = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers,
        };
        let _ = run_sidebar_frame(ctx, app, vec![release]);
    }

    fn sidebar_test_rects(ctx: &egui::Context) -> (Rect, Rect) {
        ctx.memory(|m| {
            (
                m.data
                    .get_temp::<Rect>(Id::unique("ox_test_sidebar_drop_rect"))
                    .expect("sidebar drop button rect"),
                m.data
                    .get_temp::<Rect>(Id::unique("ox_test_sidebar_throughput_rect"))
                    .expect("sidebar throughput rect"),
            )
        })
    }

    #[test]
    fn sidebar_quick_actions_clear_the_scroll_rail_divider() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let mut app = test_app(tracker_menu_model());
        let _ = run_sidebar_frame(&ctx, &mut app, Vec::new());
        let (drop, throughput) = sidebar_test_rects(&ctx);
        assert!(
            drop.height() >= 28.0,
            "drop button must not be clipped: {drop:?}"
        );
        // The divider sits between the two, 8 px below the drop button.
        assert!(
            throughput.top() >= drop.bottom() + 10.0,
            "throughput card must start below the drop button with the header divider between them: drop={drop:?} throughput={throughput:?}"
        );
    }

    #[test]
    fn sidebar_pointer_clicks_trigger_navigation_and_filters() {
        let ctx = egui::Context::default();
        install_theme(&ctx);

        // Rows inside the scroll rail shift with the measured header height;
        // the bottom pinned gear and VPN strip do not.
        let mut probe = test_app(tracker_menu_model());
        let _ = run_sidebar_frame(&ctx, &mut probe, Vec::new());
        let (drop, throughput) = sidebar_test_rects(&ctx);
        let header_h = throughput.top() - 4.0;
        let old_header_h = 72.0;
        let rail_shift = header_h - old_header_h;

        let mut app = test_app(tracker_menu_model());
        click_sidebar_at(&ctx, &mut app, drop.center());
        assert!(
            app.transfers.open_add_modal,
            "sidebar drop/Add button must open the Add modal"
        );

        let mut app = test_app(tracker_menu_model());
        app.transfers.status_filter = StatusFilter::Paused;
        click_sidebar_at(&ctx, &mut app, Pos2::new(100.0, 179.5 + rail_shift));
        assert_eq!(
            app.transfers.status_filter,
            StatusFilter::All,
            "smart view row must change the status filter"
        );

        let mut app = test_app(tracker_menu_model());
        click_sidebar_at(&ctx, &mut app, Pos2::new(100.0, 391.0 + rail_shift));
        assert_eq!(
            app.transfers.category_filter,
            CategoryFilter::Category(CategoryUi::Software),
            "category row must change the category filter"
        );

        let mut app = test_app(tracker_menu_model());
        app.select_torrent(7);
        click_sidebar_at(&ctx, &mut app, Pos2::new(100.0, 502.5 + rail_shift));
        assert_eq!(app.view, View::Transfers);
        assert_eq!(
            app.transfers.detail_tab,
            DetailTab::Trackers,
            "tracker health row must open the Trackers detail tab"
        );

        let mut app = test_app(tracker_menu_model());
        click_sidebar_at(&ctx, &mut app, Pos2::new(216.0, 582.0));
        assert_eq!(
            app.view,
            View::Settings,
            "sidebar gear button must open Settings"
        );

        let mut app = test_app(tracker_menu_model());
        click_sidebar_at(&ctx, &mut app, Pos2::new(100.0, 689.0));
        assert_eq!(
            app.view,
            View::Vpn,
            "sidebar VPN strip must open the VPN Gate view"
        );
    }

    #[test]
    fn smart_view_completed_and_paused_counts_do_not_overlap() {
        let mut model = UiModel::default();
        model.torrents.push(TorrentUi {
            state: TorrentStateUi::Paused,
            progress: 1.0,
            ..Default::default()
        });
        model.torrents.push(TorrentUi {
            state: TorrentStateUi::Paused,
            progress: 0.5,
            ..Default::default()
        });
        assert_eq!(status_count(&model.torrents, StatusFilter::Completed), 1);
        assert_eq!(status_count(&model.torrents, StatusFilter::Paused), 1);
    }

    #[test]
    fn top_bar_nav_fits_with_statistics_at_minimum_width() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, TOP_H));
        let painter = egui::Painter::new(ctx.clone(), egui::LayerId::background(), bar);
        let nav_font = f_semi(11.5);
        let nav_total: f32 = TOP_NAV_ITEMS
            .iter()
            .map(|v| measure(&painter, v.label(), &nav_font) + 18.0)
            .sum::<f32>()
            + 2.0 * (TOP_NAV_ITEMS.len() - 1) as f32;
        let brand_end = 10.0
            + 20.0
            + 7.0
            + measure(&painter, "OxidBit", &f_bold(14.5))
            + 6.0
            + measure(&painter, "v0.1.0", &f_mono(9.5))
            + 16.0
            + 8.0;
        let badge_reserve = measure(&painter, "Update v0.2.0", &f_semi(10.0)) + 16.0 + 8.0;
        let left_end = brand_end + badge_reserve;
        let controls = WindowControlLayout::new(bar);
        let nav_left = bar.center().x - nav_total * 0.5;
        assert!(
            nav_left >= left_end + 14.0,
            "centered navigation must clear the brand at 1180 px: nav_left={nav_left}, left_end={left_end}"
        );
        assert!(
            nav_left + nav_total <= controls.left() - 12.0 - 120.0,
            "six navigation tabs plus telemetry must fit at 1180 px: left={nav_left}, nav={nav_total}, controls_left={}",
            controls.left()
        );
    }

    fn perf_test_model(count: usize) -> UiModel {
        let mut model = UiModel::default();
        model.vpn.gate_open = true;
        model.session.engine_running = true;
        model.torrents = (0..count)
            .map(|index| {
                let state = match index % 4 {
                    0 => TorrentStateUi::Downloading,
                    1 => TorrentStateUi::Seeding,
                    2 => TorrentStateUi::Paused,
                    _ => TorrentStateUi::Completed,
                };
                let progress = match state {
                    TorrentStateUi::Seeding | TorrentStateUi::Completed => 1.0,
                    TorrentStateUi::Paused => 0.45,
                    _ => (index % 90) as f32 / 100.0,
                };
                let total_bytes = 1_073_741_824u64 + (index as u64 * 7_654_321);
                TorrentUi {
                    id: index + 1,
                    info_hash: format!("{index:040x}"),
                    name: format!("Synthetic Torrent {:04}", count - index),
                    state,
                    progress,
                    total_bytes,
                    downloaded_bytes: (total_bytes as f64 * progress as f64) as u64,
                    uploaded_bytes: (index as u64) * 1_048_576,
                    download_bps: if matches!(state, TorrentStateUi::Downloading) {
                        (index as u64 % 17) * 65_536
                    } else {
                        0
                    },
                    upload_bps: if matches!(state, TorrentStateUi::Seeding) {
                        (index as u64 % 9) * 32_768
                    } else {
                        0
                    },
                    seeds: (index % 50) as u32,
                    peers: (index % 30) as u32,
                    eta_secs: (state == TorrentStateUi::Downloading).then_some((index % 3600) as u64),
                    ratio: (index % 10) as f64 / 5.0,
                    tracker_details: vec![TrackerUi {
                        status: TrackerStatusUi::Working,
                        seeds: Some((index % 25) as u32),
                        ..Default::default()
                    }],
                    ..Default::default()
                }
            })
            .collect();
        model
    }

    #[test]
    #[ignore = "frame-time benchmark; run with --ignored --nocapture"]
    fn perf_bench_1000_torrents() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = perf_test_model(1_000);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let mut state = TransfersState::default();
        let mut actions: Vec<UiAction> = Vec::new();

        // Warm the layout, texture/font caches and the cached row order.
        for _ in 0..3 {
            run_transfers_frame(
                &ctx,
                &model,
                &mut state,
                &mut actions,
                screen,
                Vec::new(),
            );
        }
        actions.clear();

        let frames = 20usize;
        let started = std::time::Instant::now();
        for _ in 0..frames {
            run_transfers_frame(
                &ctx,
                &model,
                &mut state,
                &mut actions,
                screen,
                Vec::new(),
            );
        }
        let elapsed = started.elapsed();
        let avg_ms = elapsed.as_secs_f64() * 1000.0 / frames as f64;
        eprintln!(
            "perf_bench_1000_torrents: {frames} frames at 1600x900, avg {avg_ms:.2} ms/frame (total {:.2} ms)",
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(
            state.order_cache_signature.is_some(),
            "row-order cache must be populated"
        );
        assert!(
            actions.is_empty(),
            "benchmark frames must not emit UI actions: {actions:?}"
        );
        assert!(
            avg_ms.is_finite() && avg_ms < 500.0,
            "average frame time is too high: {avg_ms:.2} ms"
        );
    }

    fn safety_model() -> UiModel {
        let mut model = UiModel::default();
        model.pending.push(PendingUi {
            id: 7,
            label: "Show.S01E01.1080p.WEB.h264-GROUP.zip".to_owned(),
            state: "Needs review".to_owned(),
            error: None,
            needs_review: true,
            safety: Some(PendingSafetyUi {
                headline: "This torrent holds an archive instead of a video file.".to_owned(),
                origin: "Local file · Show.S01E01.1080p.WEB.h264-GROUP.torrent".to_owned(),
                torrent_name: "Show.S01E01.1080p.WEB.h264-GROUP.zip".to_owned(),
                file_summary: "1 file · 1.0 KB".to_owned(),
                files: vec!["Show.S01E01.1080p.WEB.h264-GROUP.zip".to_owned()],
                findings: vec![
                    "The torrent contains an archive (.zip) instead of the expected video."
                        .to_owned(),
                ],
                source_host: None,
                tracker_hosts: vec!["tracker.example".to_owned()],
                web_seed_hosts: Vec::new(),
            }),
        });
        model
    }

    #[test]
    fn safety_modal_opens_for_held_pending_and_add_anyway_emits_approve() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let mut app = test_app(safety_model());
        app.sync_review_state();
        assert_eq!(app.review_modal_id, Some(7));
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 720.0));
        for _ in 0..3 {
            run_modal_frame(&ctx, &mut app, screen, Vec::new());
        }
        let area = modal_rect(&ctx, "ox_safety_modal");
        assert!(
            screen.contains_rect(area),
            "safety modal {area:?} must stay inside the {screen:?} window"
        );
        let add_rect = ctx
            .memory(|m| m.data.get_temp::<Rect>(Id::unique("ox_test_safety_add")))
            .expect("Add anyway button must exist");
        let pos = add_rect.center();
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
            matches!(app.actions.as_slice(), [UiAction::ApprovePending { id: 7 }]),
            "Add anyway must emit ApprovePending, got {:?}",
            app.actions
        );
        assert_eq!(app.review_modal_id, None);
        assert!(app.review_dismissed.contains(&7));
        // The row can reopen the dismissed dialog.
        app.transfers.review_request = Some(7);
        app.sync_review_state();
        assert_eq!(app.review_modal_id, Some(7));
        run_modal_frame(
            &ctx,
            &mut app,
            screen,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
        );
        assert_eq!(app.review_modal_id, None, "Escape must close the dialog");
        assert!(app.review_dismissed.contains(&7));
    }

    fn run_app_frame(
        ctx: &egui::Context,
        app: &mut OxidBitApp,
        screen: Rect,
        events: Vec<egui::Event>,
    ) {
        let model = Arc::clone(&app.model);
        run_ui_frame(ctx, "ox_app_test_ui", screen, events, |ctx, ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                transfers_view(ui, &model, &mut app.transfers, &mut app.actions);
            });
            app.sync_review_state();
            app.draw_safety_modal(ctx);
        });
    }

    fn pointer_button_event(pos: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    fn click_in_app_frame(
        ctx: &egui::Context,
        app: &mut OxidBitApp,
        screen: Rect,
        pos: Pos2,
        button: egui::PointerButton,
    ) {
        run_app_frame(
            ctx,
            app,
            screen,
            vec![
                egui::Event::PointerMoved(pos),
                pointer_button_event(pos, button, true),
            ],
        );
        run_app_frame(
            ctx,
            app,
            screen,
            vec![pointer_button_event(pos, button, false)],
        );
    }

    fn right_click_held_row(
        ctx: &egui::Context,
        app: &mut OxidBitApp,
        screen: Rect,
        row_id: Id,
    ) -> Rect {
        let row = ctx
            .read_response(row_id)
            .expect("held pending row must exist");
        let pos = Pos2::new(row.rect.left() + 140.0, row.rect.center().y);
        click_in_app_frame(ctx, app, screen, pos, egui::PointerButton::Secondary);
        // Let the popup finish its sizing pass before reading its rect.
        for _ in 0..2 {
            run_app_frame(ctx, app, screen, Vec::new());
        }
        ctx.memory(|m| m.area_rect(row_id.with("popup")))
            .expect("right-click on a held row must open its context menu")
    }

    #[test]
    fn secondary_click_held_pending_row_opens_review_context_menu() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let mut app = test_app(safety_model());
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
        // The new held row opens its dialog once; Escape dismisses it.
        run_app_frame(&ctx, &mut app, screen, Vec::new());
        assert_eq!(app.review_modal_id, Some(7));
        run_app_frame(
            &ctx,
            &mut app,
            screen,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
        );
        run_app_frame(&ctx, &mut app, screen, Vec::new());
        assert_eq!(app.review_modal_id, None, "Escape must dismiss the dialog");

        let row_id = Id::unique(("ox_pending_row", 7u64));
        let popup = right_click_held_row(&ctx, &mut app, screen, row_id);
        assert_eq!(
            app.review_modal_id, None,
            "right-click must show the menu, not open the dialog"
        );
        assert_eq!(app.transfers.selected_pending_id, Some(7));
        assert!(app.transfers.review_request.is_none());
        assert!(
            popup.height() >= 60.0,
            "menu must list Review safety and Remove from queue, got {popup:?}"
        );

        // The first menu item opens the safety dialog.
        click_in_app_frame(
            &ctx,
            &mut app,
            screen,
            first_menu_item_pos(popup),
            egui::PointerButton::Primary,
        );
        assert_eq!(
            app.review_modal_id,
            Some(7),
            "Review safety must open the dialog"
        );
        assert!(app.transfers.review_request.is_none());

        // Escape closes the dialog; the second menu item removes the row.
        run_app_frame(
            &ctx,
            &mut app,
            screen,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            }],
        );
        run_app_frame(&ctx, &mut app, screen, Vec::new());
        assert_eq!(app.review_modal_id, None);
        let popup = right_click_held_row(&ctx, &mut app, screen, row_id);
        click_in_app_frame(
            &ctx,
            &mut app,
            screen,
            second_menu_item_pos(popup),
            egui::PointerButton::Primary,
        );
        assert!(
            app.actions
                .iter()
                .any(|a| matches!(a, UiAction::RemovePending { id: 7 })),
            "Remove from queue must emit RemovePending, got {:?}",
            app.actions
        );
    }

    #[test]
    fn pending_row_without_review_has_only_remove_in_context_menu() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = pending_model(42);
        let mut state = TransfersState::default();
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let row_id = Id::unique(("ox_pending_row", 42u64));
        let popup = open_row_context_menu(&ctx, &model, &mut state, &mut actions, screen, row_id);
        assert!(
            popup.height() < 60.0,
            "a row without review must not show Review safety, got {popup:?}"
        );
        assert!(state.review_request.is_none());
        // The only menu item is Remove from queue.
        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            first_menu_item_pos(popup),
            egui::PointerButton::Primary,
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, UiAction::RemovePending { id: 42 })),
            "Remove from queue must emit RemovePending, got {actions:?}"
        );
    }

    #[test]
    fn clicking_held_pending_row_requests_safety_review() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = safety_model();
        let mut state = TransfersState::default();
        let mut actions = Vec::new();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
        run_transfers_frame(&ctx, &model, &mut state, &mut actions, screen, Vec::new());
        let row = ctx
            .read_response(Id::unique(("ox_pending_row", 7u64)))
            .expect("held pending row must exist");
        let pos = Pos2::new(row.rect.left() + 140.0, row.rect.center().y);
        click_pointer(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            screen,
            pos,
            egui::PointerButton::Primary,
        );
        assert_eq!(state.selected_pending_id, Some(7));
        assert_eq!(state.review_request, Some(7));
        assert!(actions.is_empty());
    }
}
