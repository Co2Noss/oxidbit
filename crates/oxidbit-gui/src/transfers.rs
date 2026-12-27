//! Transfers view: toolbar, torrent table, pending rows and the bottom detail pane.

use crate::theme::*;
use crate::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Pos2, Rect,
    RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusFilter {
    All,
    Downloading,
    Seeding,
    Completed,
    Paused,
    Active,
}

impl StatusFilter {
    pub const ALL: [StatusFilter; 6] = [
        StatusFilter::All,
        StatusFilter::Downloading,
        StatusFilter::Seeding,
        StatusFilter::Completed,
        StatusFilter::Paused,
        StatusFilter::Active,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Downloading => "Downloading",
            Self::Seeding => "Seeding",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Active => "Active",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Self::All => Color32::from_rgb(150, 170, 190),
            Self::Downloading => TEAL,
            Self::Seeding => GREEN,
            Self::Completed => BLUE,
            Self::Paused => YELLOW,
            Self::Active => ACCENT,
        }
    }
}

pub fn matches_status(t: &TorrentUi, filter: StatusFilter) -> bool {
    match filter {
        StatusFilter::All => true,
        StatusFilter::Downloading => matches!(
            t.state,
            TorrentStateUi::Queued
                | TorrentStateUi::Metadata
                | TorrentStateUi::Initializing
                | TorrentStateUi::Downloading
        ),
        StatusFilter::Seeding => t.state == TorrentStateUi::Seeding,
        StatusFilter::Completed => {
            t.state == TorrentStateUi::Completed
                || (t.state == TorrentStateUi::Paused && t.progress >= 0.999)
        }
        StatusFilter::Paused => t.state == TorrentStateUi::Paused,
        StatusFilter::Active => matches!(
            t.state,
            TorrentStateUi::Queued
                | TorrentStateUi::Metadata
                | TorrentStateUi::Initializing
                | TorrentStateUi::Downloading
                | TorrentStateUi::Seeding
        ),
    }
}

pub fn status_count(torrents: &[TorrentUi], filter: StatusFilter) -> usize {
    torrents
        .iter()
        .filter(|t| matches_status(t, filter))
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CategoryFilter {
    All,
    Category(CategoryUi),
}

pub fn matches_category(t: &TorrentUi, filter: CategoryFilter) -> bool {
    match filter {
        CategoryFilter::All => true,
        CategoryFilter::Category(c) => t.category == c,
    }
}

pub fn category_count(torrents: &[TorrentUi], category: CategoryUi) -> usize {
    torrents.iter().filter(|t| t.category == category).count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailTab {
    General,
    SpeedGraph,
    Pieces,
    Peers,
    Trackers,
    Files,
}

impl DetailTab {
    const ALL: [DetailTab; 6] = [
        DetailTab::General,
        DetailTab::SpeedGraph,
        DetailTab::Pieces,
        DetailTab::Peers,
        DetailTab::Trackers,
        DetailTab::Files,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::SpeedGraph => "Speed Graph",
            Self::Pieces => "Pieces",
            Self::Peers => "Peers",
            Self::Trackers => "Trackers",
            Self::Files => "Files",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortKey {
    Name,
    Size,
    Progress,
    Status,
    Seeds,
    Peers,
    Down,
    Up,
    Eta,
    Ratio,
}

#[derive(Clone, Debug)]
pub struct TransfersState {
    pub(crate) selected_id: Option<usize>,
    pub(crate) selected_pending_id: Option<u64>,
    pub(crate) last_requested_id: Option<usize>,
    pub(crate) status_filter: StatusFilter,
    pub(crate) category_filter: CategoryFilter,
    pub(crate) search: String,
    sort_key: SortKey,
    sort_asc: bool,
    pub(crate) detail_tab: DetailTab,
    pub(crate) open_add_modal: bool,
    pub(crate) remove_request: Option<(usize, String)>,
    pub(crate) goto_settings: bool,
}

impl Default for TransfersState {
    fn default() -> Self {
        Self {
            selected_id: None,
            selected_pending_id: None,
            last_requested_id: None,
            status_filter: StatusFilter::All,
            category_filter: CategoryFilter::All,
            search: String::new(),
            sort_key: SortKey::Name,
            sort_asc: true,
            detail_tab: DetailTab::General,
            open_add_modal: false,
            remove_request: None,
            goto_settings: false,
        }
    }
}

pub(crate) fn transfers_view(
    ui: &mut Ui,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    let area = ui.max_rect();
    if area.width() < 80.0 || area.height() < 120.0 {
        return;
    }
    let toolbar_h = 34.0;
    let gap = 8.0;
    let detail_h = (area.height() * 0.34)
        .clamp(224.0, 286.0)
        .min(area.height() - toolbar_h - gap * 2.0 - 150.0)
        .max(170.0);
    let toolbar_rect = Rect::from_min_size(area.min, Vec2::new(area.width(), toolbar_h));
    let detail_rect = Rect::from_min_max(
        Pos2::new(area.left(), area.bottom() - detail_h),
        Pos2::new(area.right(), area.bottom()),
    );
    let table_rect = Rect::from_min_max(
        Pos2::new(area.left(), toolbar_rect.bottom() + gap),
        Pos2::new(area.right(), detail_rect.top() - gap),
    );

    toolbar(ui, toolbar_rect, model, state, actions);
    table_panel(ui, table_rect, model, state, actions);
    detail_panel(ui, detail_rect, model, state, actions);
}

// ---------------------------------------------------------------------------
// Toolbar
// ---------------------------------------------------------------------------

fn toolbar(
    ui: &mut Ui,
    rect: Rect,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            if button(
                ui,
                "Add Magnet / Torrent",
                Some(Icon::Plus),
                ButtonKind::Primary,
                true,
            )
            .clicked()
            {
                state.open_add_modal = true;
            }
            ui.add_space(2.0);
            let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
            ui.painter().line_segment(
                [sep.center_top(), sep.center_bottom()],
                Stroke::new(1.0, BORDER),
            );
            ui.add_space(2.0);

            let has_resumable = model
                .torrents
                .iter()
                .any(|t| matches!(t.state, TorrentStateUi::Paused | TorrentStateUi::Error));
            let has_active = model.torrents.iter().any(|t| t.state.is_active());
            if button(
                ui,
                "Resume",
                Some(Icon::Play),
                ButtonKind::Secondary,
                has_resumable && model.vpn.gate_open,
            )
            .clicked()
            {
                actions.push(UiAction::ResumeAll);
            }
            if button(
                ui,
                "Pause",
                Some(Icon::Pause),
                ButtonKind::Secondary,
                has_active,
            )
            .clicked()
            {
                actions.push(UiAction::PauseAll);
            }
            let selected = state
                .selected_id
                .and_then(|id| model.torrents.iter().find(|t| t.id == id));
            let selected_pending = state
                .selected_pending_id
                .and_then(|id| model.pending.iter().find(|p| p.id == id));
            if button(
                ui,
                "Remove",
                Some(Icon::Trash),
                ButtonKind::Secondary,
                selected.is_some() || selected_pending.is_some(),
            )
            .clicked()
            {
                remove_selected(model, state, actions);
            }
            if button(
                ui,
                "Settings",
                Some(Icon::Gear),
                ButtonKind::Secondary,
                true,
            )
            .clicked()
            {
                state.goto_settings = true;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                search_box(ui, &mut state.search);
                if !state.search.is_empty()
                    && icon_button(
                        ui,
                        Icon::Close,
                        Some("Clear search"),
                        ButtonKind::Ghost,
                        true,
                        24.0,
                    )
                    .clicked()
                {
                    state.search.clear();
                }
            });
        },
    );
}

/// Toolbar Remove: torrents open the confirm dialog; pending adds are
/// cancelled at once because they have no downloaded files.
pub(crate) fn remove_selected(
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    if let Some(t) = state
        .selected_id
        .and_then(|id| model.torrents.iter().find(|t| t.id == id))
    {
        state.remove_request = Some((t.id, t.name.clone()));
    } else if let Some(p) = state
        .selected_pending_id
        .and_then(|id| model.pending.iter().find(|p| p.id == id))
    {
        state.selected_pending_id = None;
        actions.push(UiAction::RemovePending { id: p.id });
    }
}

fn search_box(ui: &mut Ui, value: &mut String) {
    let frame = Frame::NONE
        .fill(INPUT)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(8, 8, 4, 4));
    frame.show(ui, |ui| {
        ui.set_width(206.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            paint_icon(ui.painter(), ir, Icon::Search, FAINT);
            let id = ui.make_persistent_id("ox_search_edit");
            ui.add(
                egui::TextEdit::singleline(value)
                    .id(id)
                    .frame(Frame::NONE)
                    .desired_width(ui.available_width())
                    .text_color(TEXT)
                    .font(f_reg(12.0))
                    .hint_text(RichText::new("Filter torrents...").color(FAINT)),
            );
        });
    });
}

// ---------------------------------------------------------------------------
// Table
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Columns {
    name: Rect,
    size: Rect,
    progress: Rect,
    status: Rect,
    seeds: Rect,
    peers: Rect,
    down: Rect,
    up: Rect,
    eta: Rect,
    ratio: Rect,
}

impl Columns {
    fn new(rect: Rect) -> Self {
        let l = rect.left() + 12.0;
        let r = rect.right() - 12.0;
        let usable = (r - l).max(300.0);
        let gap = 10.0_f32;
        let w = [
            76.0_f32, // size
            116.0,    // progress
            86.0,     // status
            40.0,     // seeds
            40.0,     // peers
            82.0,     // down
            82.0,     // up
            50.0,     // eta
            46.0,     // ratio
        ];
        let fixed: f32 = w.iter().sum::<f32>() + gap * (w.len() as f32 + 1.0);
        let name_w = (usable - fixed).max(120.0);
        let name = Rect::from_min_max(
            Pos2::new(l, rect.top()),
            Pos2::new(l + name_w, rect.bottom()),
        );
        let mut x = l + name_w + gap;
        let mut cells = [Rect::NOTHING; 9];
        for (i, cw) in w.iter().enumerate() {
            cells[i] =
                Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + *cw, rect.bottom()));
            x += *cw + gap;
        }
        Self {
            name,
            size: cells[0],
            progress: cells[1],
            status: cells[2],
            seeds: cells[3],
            peers: cells[4],
            down: cells[5],
            up: cells[6],
            eta: cells[7],
            ratio: cells[8],
        }
    }
}

fn state_color(state: TorrentStateUi) -> Color32 {
    match state {
        TorrentStateUi::Queued => MUTED,
        TorrentStateUi::Metadata | TorrentStateUi::Initializing => ACCENT,
        TorrentStateUi::Downloading => TEAL,
        TorrentStateUi::Seeding => GREEN,
        TorrentStateUi::Completed => BLUE,
        TorrentStateUi::Paused => YELLOW,
        TorrentStateUi::Error => RED,
    }
}

fn state_rank(state: TorrentStateUi) -> u8 {
    match state {
        TorrentStateUi::Downloading => 0,
        TorrentStateUi::Metadata => 1,
        TorrentStateUi::Initializing => 2,
        TorrentStateUi::Queued => 3,
        TorrentStateUi::Seeding => 4,
        TorrentStateUi::Paused => 5,
        TorrentStateUi::Completed => 6,
        TorrentStateUi::Error => 7,
    }
}

fn filtered_sorted<'a>(model: &'a UiModel, state: &TransfersState) -> Vec<&'a TorrentUi> {
    let query = state.search.trim().to_lowercase();
    let mut list: Vec<&TorrentUi> = model
        .torrents
        .iter()
        .filter(|t| matches_status(t, state.status_filter))
        .filter(|t| matches_category(t, state.category_filter))
        .filter(|t| {
            if query.is_empty() {
                return true;
            }
            t.name.to_lowercase().contains(&query)
                || t.info_hash.to_lowercase().contains(&query)
                || t.state.label().to_lowercase().contains(&query)
                || t.category.label().to_lowercase().contains(&query)
                || t.trackers
                    .iter()
                    .any(|tr| tr.to_lowercase().contains(&query))
                || t.files
                    .iter()
                    .any(|f| f.name.to_lowercase().contains(&query))
        })
        .collect();
    let asc = state.sort_asc;
    let key = state.sort_key;
    list.sort_by(|a, b| {
        let ord = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.total_bytes.cmp(&b.total_bytes),
            SortKey::Progress => a.progress.total_cmp(&b.progress),
            SortKey::Status => state_rank(a.state).cmp(&state_rank(b.state)),
            SortKey::Seeds => a.seeds.cmp(&b.seeds),
            SortKey::Peers => a.peers.cmp(&b.peers),
            SortKey::Down => a.download_bps.cmp(&b.download_bps),
            SortKey::Up => a.upload_bps.cmp(&b.upload_bps),
            SortKey::Eta => a
                .eta_secs
                .unwrap_or(u64::MAX)
                .cmp(&b.eta_secs.unwrap_or(u64::MAX)),
            SortKey::Ratio => a.ratio.total_cmp(&b.ratio),
        };
        let ord = if asc { ord } else { ord.reverse() };
        ord.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

fn table_panel(
    ui: &mut Ui,
    rect: Rect,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    panel_bg(ui.painter(), rect, PANEL, BORDER, 8);
    let header_h = 30.0;
    let header_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + header_h));
    let rows_rect = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + header_h), rect.max);

    // Header row.
    let cols = Columns::new(header_rect);
    paint_table_header(ui, header_rect, &cols, state);
    let line_y = header_rect.bottom() - 0.5;
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 12.0, line_y),
            Pos2::new(rect.right() - 12.0, line_y),
        ],
        Stroke::new(1.0, BORDER_SOFT),
    );

    let rows = filtered_sorted(model, state);
    let no_rows = rows.is_empty() && model.pending.is_empty();

    if no_rows {
        empty_state(ui, rows_rect, model, state, actions);
        return;
    }

    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rows_rect)
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            ScrollArea::vertical()
                .id_salt("ox_transfer_rows")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(rows_rect.width());
                    let mut t_idx = 0usize;
                    let total_visual_rows = model.pending.len() + rows.len();
                    for pending in &model.pending {
                        pending_row(
                            ui,
                            rows_rect.width(),
                            pending,
                            state,
                            actions,
                            t_idx + 1 == total_visual_rows,
                        );
                        t_idx += 1;
                    }
                    for t in rows {
                        torrent_row(
                            ui,
                            rows_rect.width(),
                            t,
                            model,
                            state,
                            actions,
                            t_idx + 1 == total_visual_rows,
                        );
                        t_idx += 1;
                    }
                    ui.add_space(4.0);
                });
        },
    );
}

fn paint_table_header(ui: &mut Ui, rect: Rect, cols: &Columns, state: &mut TransfersState) {
    let entries: [(&str, Rect, Align2, SortKey); 10] = [
        ("Name", cols.name, Align2::LEFT_CENTER, SortKey::Name),
        ("Size", cols.size, Align2::RIGHT_CENTER, SortKey::Size),
        (
            "Progress",
            cols.progress,
            Align2::LEFT_CENTER,
            SortKey::Progress,
        ),
        ("Status", cols.status, Align2::LEFT_CENTER, SortKey::Status),
        ("Seeds", cols.seeds, Align2::RIGHT_CENTER, SortKey::Seeds),
        ("Peers", cols.peers, Align2::RIGHT_CENTER, SortKey::Peers),
        ("Down Speed", cols.down, Align2::RIGHT_CENTER, SortKey::Down),
        ("Up Speed", cols.up, Align2::RIGHT_CENTER, SortKey::Up),
        ("ETA", cols.eta, Align2::RIGHT_CENTER, SortKey::Eta),
        ("Ratio", cols.ratio, Align2::RIGHT_CENTER, SortKey::Ratio),
    ];
    let painter = ui.painter().clone();
    for (i, (label, r, align, key)) in entries.iter().enumerate() {
        let cell = r.shrink2(Vec2::new(0.0, 0.0));
        let hit = Rect::from_min_max(
            Pos2::new(cell.left(), rect.top()),
            Pos2::new(cell.right(), rect.bottom()),
        );
        let resp = ui.interact(
            hit,
            ui.scope_id().with(("ox_col_header", i)),
            Sense::click(),
        );
        let active = state.sort_key == *key;
        let hovered = resp.hovered();
        let color = if active {
            TEXT_SOFT
        } else if hovered {
            TEXT
        } else {
            FAINT
        };
        let font = f_semi(10.5);
        let label_w = measure(&painter, label, &font);
        let y = rect.top() + 8.0;
        let arrow_rect = if *align == Align2::LEFT_CENTER {
            painter.text(
                Pos2::new(cell.left(), y),
                Align2::LEFT_CENTER,
                *label,
                font.clone(),
                color,
            );
            Rect::from_center_size(Pos2::new(cell.left() + label_w + 8.0, y), Vec2::splat(6.0))
        } else {
            painter.text(
                Pos2::new(cell.right(), y),
                Align2::RIGHT_CENTER,
                *label,
                font.clone(),
                color,
            );
            Rect::from_center_size(Pos2::new(cell.right() - label_w - 8.0, y), Vec2::splat(6.0))
        };
        if active {
            let c = arrow_rect.center();
            let pts = if state.sort_asc {
                vec![
                    Pos2::new(c.x - 3.0, c.y + 2.0),
                    Pos2::new(c.x + 3.0, c.y + 2.0),
                    Pos2::new(c.x, c.y - 2.0),
                ]
            } else {
                vec![
                    Pos2::new(c.x - 3.0, c.y - 2.0),
                    Pos2::new(c.x + 3.0, c.y - 2.0),
                    Pos2::new(c.x, c.y + 2.0),
                ]
            };
            painter.add(Shape::convex_polygon(pts, ACCENT, Stroke::NONE));
        }
        if resp.clicked() {
            if state.sort_key == *key {
                state.sort_asc = !state.sort_asc;
            } else {
                state.sort_key = *key;
                state.sort_asc = matches!(key, SortKey::Name | SortKey::Status);
            }
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
}

fn pending_row(
    ui: &mut Ui,
    width: f32,
    pending: &PendingUi,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
    is_last: bool,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::hover());
    let row_resp = ui.interact(
        rect,
        Id::unique(("ox_pending_row", pending.id)),
        Sense::click(),
    );
    let selected = state.selected_pending_id == Some(pending.id);
    let hovered = row_resp.hovered();
    let p = ui.painter().clone();
    if selected {
        p.rect_filled(rect, CornerRadius::same(5), ROW_SELECTED);
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top() + 4.0),
                Pos2::new(rect.left() + 2.5, rect.bottom() - 4.0),
            ),
            CornerRadius::same(1),
            ROW_SELECTED_EDGE,
        );
    } else if hovered {
        p.rect_filled(rect, CornerRadius::same(5), ROW_HOVER);
    }
    let col = if pending.error.is_some() { RED } else { ACCENT };
    p.rect_filled(
        Rect::from_min_max(rect.min, Pos2::new(rect.left() + 2.0, rect.bottom())),
        CornerRadius::ZERO,
        col,
    );
    let cy = rect.center().y;
    if pending.error.is_some() {
        let ir = Rect::from_center_size(Pos2::new(rect.left() + 22.0, cy), Vec2::splat(14.0));
        paint_icon(&p, ir, Icon::Alert, RED);
    } else {
        paint_spinner_at(
            &p,
            Pos2::new(rect.left() + 22.0, cy),
            14.0,
            ACCENT,
            ui.input(|i| i.time) as f32,
        );
    }
    let state_color = col;
    let state_font = f_semi(11.0);
    let state_w = measure(&p, &pending.state, &state_font).min(220.0);
    let state_x = rect.right() - 42.0 - state_w;
    let remove_rect = Rect::from_center_size(Pos2::new(rect.right() - 18.0, cy), Vec2::splat(24.0));
    let remove_resp = ui.interact(
        remove_rect,
        Id::unique(("ox_pending_remove", pending.id)),
        Sense::click(),
    );
    let remove_hovered = remove_resp.hovered();
    if remove_hovered {
        p.rect_filled(remove_rect, CornerRadius::same(6), ROW_HOVER);
    }
    paint_icon(
        &p,
        remove_rect.shrink(7.0),
        Icon::Close,
        if remove_hovered { RED } else { MUTED },
    );
    let remove_resp = remove_resp.on_hover_text("Remove from queue");
    p.text(
        Pos2::new(state_x, cy),
        Align2::LEFT_CENTER,
        &pending.state,
        state_font,
        state_color,
    );
    let label_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 38.0, rect.top()),
        Pos2::new(state_x - 14.0, rect.bottom()),
    );
    draw_fit(
        &p,
        label_rect,
        Align2::LEFT_CENTER,
        &pending.label,
        f_semi(12.0),
        TEXT_SOFT,
    );
    if !is_last {
        p.line_segment(
            [
                Pos2::new(rect.left() + 12.0, rect.bottom() - 0.5),
                Pos2::new(rect.right() - 12.0, rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, fade(BORDER_SOFT, 180)),
        );
    }

    let mut menu_remove = false;
    row_resp.context_menu(|ui| {
        if button_sized(
            ui,
            "Remove from queue",
            Some(Icon::Close),
            ButtonKind::DangerGhost,
            true,
            26.0,
            12.0,
            176.0,
        )
        .clicked()
        {
            menu_remove = true;
            ui.close();
        }
    });
    if remove_resp.clicked() || menu_remove {
        if state.selected_pending_id == Some(pending.id) {
            state.selected_pending_id = None;
        }
        actions.push(UiAction::RemovePending { id: pending.id });
    } else if (row_resp.clicked() || row_resp.secondary_clicked()) && !remove_resp.hovered() {
        state.selected_pending_id = Some(pending.id);
        state.selected_id = None;
        state.last_requested_id = None;
    }
    if hovered || remove_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

#[allow(clippy::too_many_arguments)]
fn torrent_row(
    ui: &mut Ui,
    width: f32,
    t: &TorrentUi,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
    is_last: bool,
) {
    let row_h = 38.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, row_h), Sense::click());
    let selected = state.selected_id == Some(t.id);
    let hovered = resp.hovered();
    let p = ui.painter().clone();

    if selected {
        p.rect_filled(
            rect.shrink2(Vec2::new(0.0, 0.0)),
            CornerRadius::same(5),
            ROW_SELECTED,
        );
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top() + 4.0),
                Pos2::new(rect.left() + 2.5, rect.bottom() - 4.0),
            ),
            CornerRadius::same(1),
            ROW_SELECTED_EDGE,
        );
    } else if hovered {
        p.rect_filled(rect, CornerRadius::same(5), ROW_HOVER);
    }

    let cols = Columns::new(rect);
    let cy = rect.center().y;
    let sc = state_color(t.state);

    // Name
    let name_rect = cols.name.shrink2(Vec2::new(0.0, 0.0));
    let name_font = if selected { f_semi(12.5) } else { f_reg(12.5) };
    let fitted_name = fit_text(&p, &t.name, &name_font, name_rect.width() - 4.0);
    p.with_clip_rect(rect).text(
        Pos2::new(name_rect.left(), cy),
        Align2::LEFT_CENTER,
        &fitted_name,
        name_font,
        if selected { WHITE } else { TEXT },
    );

    // Size
    draw_fit(
        &p,
        cols.size.shrink2(Vec2::new(0.0, 0.0)),
        Align2::RIGHT_CENTER,
        &format_bytes(t.total_bytes),
        f_reg(12.0),
        TEXT_SOFT,
    );

    // Progress
    let prog_rect = cols.progress.shrink2(Vec2::new(0.0, 0.0));
    let pct_text = format!("{:.1}%", (t.progress.clamp(0.0, 1.0) * 100.0));
    let pct_w = measure(&p, &pct_text, &f_semi(11.5));
    let bar_w = (prog_rect.width() - pct_w - 8.0).max(10.0);
    let bar = Rect::from_min_size(Pos2::new(prog_rect.left(), cy - 2.5), Vec2::new(bar_w, 5.0));
    let bar_color = match t.state {
        TorrentStateUi::Downloading => TEAL,
        TorrentStateUi::Seeding | TorrentStateUi::Completed => GREEN,
        TorrentStateUi::Paused => YELLOW,
        TorrentStateUi::Metadata | TorrentStateUi::Initializing => ACCENT,
        TorrentStateUi::Error => RED,
        TorrentStateUi::Queued => FAINT,
    };
    let shown_progress = if matches!(
        t.state,
        TorrentStateUi::Metadata | TorrentStateUi::Initializing
    ) && t.progress <= 0.0
    {
        0.03
    } else {
        t.progress
    };
    progress_bar(&p, bar, shown_progress, bar_color);
    p.text(
        Pos2::new(prog_rect.right(), cy),
        Align2::RIGHT_CENTER,
        pct_text,
        f_semi(11.5),
        TEXT_SOFT,
    );

    // Status
    let st_rect = cols.status.shrink2(Vec2::new(0.0, 0.0));
    p.circle_filled(Pos2::new(st_rect.left() + 3.5, cy), 3.2, sc);
    let st_label = fit_text(&p, t.state.label(), &f_semi(11.5), st_rect.width() - 13.0);
    p.text(
        Pos2::new(st_rect.left() + 12.0, cy),
        Align2::LEFT_CENTER,
        st_label,
        f_semi(11.5),
        sc,
    );

    // Seeds / Peers
    let seeds_color = if t.seeds > 0 { TEXT_SOFT } else { FAINT };
    draw_fit(
        &p,
        cols.seeds,
        Align2::RIGHT_CENTER,
        &t.seeds.to_string(),
        f_reg(12.0),
        seeds_color,
    );
    let peers_color = if t.peers > 0 { TEXT_SOFT } else { FAINT };
    draw_fit(
        &p,
        cols.peers,
        Align2::RIGHT_CENTER,
        &t.peers.to_string(),
        f_reg(12.0),
        peers_color,
    );

    // Speeds
    let down_color = if t.download_bps > 0 { TEAL } else { FAINT };
    draw_fit(
        &p,
        cols.down,
        Align2::RIGHT_CENTER,
        &format_speed(t.download_bps),
        f_semi(11.5),
        down_color,
    );
    let up_color = if t.upload_bps > 0 { GREEN } else { FAINT };
    draw_fit(
        &p,
        cols.up,
        Align2::RIGHT_CENTER,
        &format_speed(t.upload_bps),
        f_semi(11.5),
        up_color,
    );

    // ETA
    let eta_text = match t.state {
        TorrentStateUi::Seeding | TorrentStateUi::Completed => "∞".to_owned(),
        TorrentStateUi::Paused | TorrentStateUi::Queued | TorrentStateUi::Error => "—".to_owned(),
        _ => format_eta(t.eta_secs),
    };
    let eta_color = if eta_text == "—" { FAINT } else { TEXT_SOFT };
    draw_fit(
        &p,
        cols.eta,
        Align2::RIGHT_CENTER,
        &eta_text,
        f_reg(12.0),
        eta_color,
    );

    // Ratio
    draw_fit(
        &p,
        cols.ratio,
        Align2::RIGHT_CENTER,
        &format_ratio(t.ratio),
        f_reg(12.0),
        TEXT_SOFT,
    );

    if !is_last {
        p.line_segment(
            [
                Pos2::new(rect.left() + 12.0, rect.bottom() - 0.5),
                Pos2::new(rect.right() - 12.0, rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, fade(BORDER_SOFT, 170)),
        );
    }

    // Context menu.
    let mut menu_pause: Option<usize> = None;
    let mut menu_resume: Option<usize> = None;
    let mut menu_remove: Option<(usize, String)> = None;
    let mut menu_copy: Option<String> = None;
    let mut menu_folder: Option<String> = None;
    let gate_open = model.vpn.gate_open;
    resp.context_menu(|ui| {
        ui.set_min_width(176.0);
        if t.state == TorrentStateUi::Paused || t.state == TorrentStateUi::Error {
            if button_sized(
                ui,
                "Resume",
                Some(Icon::Play),
                ButtonKind::Ghost,
                gate_open,
                26.0,
                12.0,
                166.0,
            )
            .clicked()
            {
                menu_resume = Some(t.id);
                ui.close();
            }
        } else if button_sized(
            ui,
            "Pause",
            Some(Icon::Pause),
            ButtonKind::Ghost,
            t.state.is_active(),
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_pause = Some(t.id);
            ui.close();
        }
        if button_sized(
            ui,
            "Remove",
            Some(Icon::Trash),
            ButtonKind::DangerGhost,
            true,
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_remove = Some((t.id, t.name.clone()));
            ui.close();
        }
        if button_sized(
            ui,
            "Copy Info Hash",
            Some(Icon::Copy),
            ButtonKind::Ghost,
            true,
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_copy = Some(t.info_hash.clone());
            ui.close();
        }
        if button_sized(
            ui,
            "Open Folder",
            Some(Icon::Folder),
            ButtonKind::Ghost,
            !t.save_path.is_empty(),
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_folder = Some(t.save_path.clone());
            ui.close();
        }
    });

    if let Some(id) = menu_pause {
        actions.push(UiAction::Pause(id));
    }
    if let Some(id) = menu_resume {
        actions.push(UiAction::Resume(id));
    }
    if let Some((id, name)) = menu_remove {
        state.remove_request = Some((id, name));
    }
    if let Some(hash) = menu_copy {
        ui.ctx().copy_text(hash);
    }
    if let Some(path) = menu_folder {
        actions.push(UiAction::OpenPath(path));
    }

    let truncated = fitted_name.ends_with('…');
    if resp.clicked() || resp.secondary_clicked() {
        if state.selected_id != Some(t.id) {
            state.selected_id = Some(t.id);
        }
        state.selected_pending_id = None;
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if truncated && resp.hovered() {
        resp.on_hover_text(format!("{}\n{}", t.name, t.info_hash));
    }
}

fn empty_state(
    ui: &mut Ui,
    area: Rect,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::top_down(Align::Center)),
        |ui| {
            let has_any = !model.torrents.is_empty();
            let content_h = 178.0_f32;
            ui.add_space(((area.height() - content_h) * 0.42).max(12.0));

            let (ir, _) = ui.allocate_exact_size(Vec2::splat(58.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(ir.center(), 29.0, PANEL2);
            p.circle_stroke(ir.center(), 28.5, Stroke::new(1.0, BORDER));
            let direct = model.vpn.mode == VpnModeUi::Direct;
            let ready = model.vpn.gate_open || direct;
            paint_icon(
                p,
                ir.shrink(16.0),
                if ready {
                    Icon::Download
                } else {
                    Icon::ShieldAlert
                },
                if ready { TEAL } else { YELLOW },
            );
            ui.add_space(8.0);

            if has_any {
                ui.label(
                    RichText::new("No torrents match this view")
                        .font(f_semi(15.0))
                        .color(TEXT),
                );
                ui.label(
                    RichText::new("Try another status, category, or search term.")
                        .font(f_reg(12.0))
                        .color(MUTED),
                );
                ui.add_space(10.0);
                if button(
                    ui,
                    "Clear filters",
                    Some(Icon::Close),
                    ButtonKind::Secondary,
                    true,
                )
                .clicked()
                {
                    state.status_filter = StatusFilter::All;
                    state.category_filter = CategoryFilter::All;
                    state.search.clear();
                }
            } else {
                ui.label(
                    RichText::new("No torrents yet")
                        .font(f_semi(16.0))
                        .color(TEXT),
                );
                let subtitle = if direct && model.vpn.gate_open {
                    "No VPN is required. Add a magnet link or drop a .torrent file to begin."
                } else if direct {
                    "Starting direct connection mode. Torrents start as soon as the engine is ready."
                } else if model.vpn.gate_open {
                    "VPN is verified. Add a magnet link or drop a .torrent file to begin."
                } else if model.vpn.checking {
                    "Checking the VPN gate. Torrents start only after it opens."
                } else {
                    "VPN gate is closed. Connect NordVPN first — additions wait in a safe queue."
                };
                ui.add(
                    egui::Label::new(RichText::new(subtitle).font(f_reg(12.0)).color(MUTED)).wrap(),
                );
                ui.add_space(12.0);
                if button(
                    ui,
                    "Add Magnet / Torrent",
                    Some(Icon::Plus),
                    ButtonKind::Primary,
                    true,
                )
                .clicked()
                {
                    state.open_add_modal = true;
                }
                ui.add_space(8.0);
                if !model.vpn.gate_open && !direct {
                    let (pr, _) = ui.allocate_exact_size(Vec2::new(330.0, 22.0), Sense::hover());
                    let _ = pr;
                    dot_pill(
                        ui,
                        "Gate closed · torrents are held",
                        YELLOW,
                        YELLOW_SOFT,
                        Some(YELLOW_BORDER),
                        YELLOW,
                    );
                }
            }
            let _ = actions;
        },
    );
}

// ---------------------------------------------------------------------------
// Detail pane
// ---------------------------------------------------------------------------

fn detail_panel(
    ui: &mut Ui,
    rect: Rect,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    panel_bg(ui.painter(), rect, PANEL, BORDER, 8);
    let tabs_h = 34.0;

    let selected = state
        .selected_id
        .and_then(|id| model.torrents.iter().find(|t| t.id == id));

    // Tabs header
    let header_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + tabs_h));
    let mut x = header_rect.left() + 10.0;
    let cy = header_rect.center().y;
    let tab_font = f_semi(11.5);
    for (i, tab) in DetailTab::ALL.iter().enumerate() {
        let mut label = tab.label().to_owned();
        if let Some(t) = selected {
            match tab {
                DetailTab::Peers if !t.peers_detail.is_empty() => {
                    label = format!("{label} ({})", t.peers_detail.len())
                }
                DetailTab::Trackers if !t.trackers.is_empty() => {
                    label = format!("{label} ({})", t.trackers.len())
                }
                DetailTab::Files if !t.files.is_empty() => {
                    label = format!("{label} ({})", t.files.len())
                }
                _ => {}
            }
        }
        let w = measure(ui.painter(), &label, &tab_font) + 20.0;
        let tr = Rect::from_min_size(
            Pos2::new(x, header_rect.top() + 2.0),
            Vec2::new(w, tabs_h - 2.0),
        );
        let resp = ui.interact(tr, ui.scope_id().with(("ox_detail_tab", i)), Sense::click());
        let active = state.detail_tab == *tab;
        let hovered = resp.hovered();
        let fg = if active {
            TEXT
        } else if hovered {
            TEXT_SOFT
        } else {
            MUTED
        };
        ui.painter().text(
            tr.center(),
            Align2::CENTER_CENTER,
            &label,
            tab_font.clone(),
            fg,
        );
        if active {
            let line = Rect::from_min_size(
                Pos2::new(tr.left() + 6.0, header_rect.bottom() - 2.0),
                Vec2::new(tr.width() - 12.0, 2.0),
            );
            ui.painter()
                .rect_filled(line, CornerRadius::same(1), ACCENT);
        }
        if resp.clicked() {
            state.detail_tab = *tab;
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        x += w + 4.0;
    }

    // Gate pill at right of tab bar.
    if model.vpn.mode == VpnModeUi::Direct {
        let (text, fg, bg, border, dot) = if model.vpn.gate_open {
            ("No VPN (direct)", YELLOW, YELLOW_SOFT, YELLOW_BORDER, YELLOW)
        } else {
            ("Direct starting", YELLOW, YELLOW_SOFT, YELLOW_BORDER, YELLOW)
        };
        let f = f_semi(10.0);
        let w = measure(ui.painter(), text, &f) + 28.0;
        let pr = Rect::from_min_size(
            Pos2::new(header_rect.right() - 12.0 - w, cy - 10.0),
            Vec2::new(w, 20.0),
        );
        let p = ui.painter();
        p.rect_filled(pr, CornerRadius::same(10), bg);
        p.rect_stroke(
            pr,
            CornerRadius::same(10),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        paint_dot(p, Pos2::new(pr.left() + 10.0, cy), 3.0, dot);
        p.text(
            Pos2::new(pr.left() + 18.0, cy),
            Align2::LEFT_CENTER,
            text,
            f,
            fg,
        );
    } else if model.vpn.gate_open {
        let text = "VPN verified";
        let f = f_semi(10.0);
        let w = measure(ui.painter(), text, &f) + 28.0;
        let pr = Rect::from_min_size(
            Pos2::new(header_rect.right() - 12.0 - w, cy - 10.0),
            Vec2::new(w, 20.0),
        );
        let p = ui.painter();
        p.rect_filled(pr, CornerRadius::same(10), GREEN_SOFT);
        p.rect_stroke(
            pr,
            CornerRadius::same(10),
            Stroke::new(1.0, GREEN_BORDER),
            StrokeKind::Inside,
        );
        paint_dot(p, Pos2::new(pr.left() + 10.0, cy), 3.0, GREEN);
        p.text(
            Pos2::new(pr.left() + 18.0, cy),
            Align2::LEFT_CENTER,
            text,
            f,
            GREEN,
        );
    } else {
        let text = if model.vpn.checking {
            "VPN checking"
        } else {
            "VPN gate closed — torrents held"
        };
        let (fg, bg, border, dot) = if model.vpn.checking {
            (YELLOW, YELLOW_SOFT, YELLOW_BORDER, YELLOW)
        } else {
            (RED, RED_SOFT, RED_BORDER, RED)
        };
        let f = f_semi(10.0);
        let w = measure(ui.painter(), text, &f) + 28.0;
        let pr = Rect::from_min_size(
            Pos2::new(header_rect.right() - 12.0 - w, cy - 10.0),
            Vec2::new(w, 20.0),
        );
        let p = ui.painter();
        p.rect_filled(pr, CornerRadius::same(10), bg);
        p.rect_stroke(
            pr,
            CornerRadius::same(10),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        paint_dot(p, Pos2::new(pr.left() + 10.0, cy), 3.0, dot);
        p.text(
            Pos2::new(pr.left() + 18.0, cy),
            Align2::LEFT_CENTER,
            text,
            f,
            fg,
        );
    }

    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 8.0, header_rect.bottom() + 0.5),
            Pos2::new(rect.right() - 8.0, header_rect.bottom() + 0.5),
        ],
        Stroke::new(1.0, BORDER_SOFT),
    );

    let content = Rect::from_min_max(
        Pos2::new(rect.left() + 12.0, header_rect.bottom() + 10.0),
        Pos2::new(rect.right() - 12.0, rect.bottom() - 12.0),
    );

    let Some(t) = selected else {
        let p = ui.painter();
        p.text(
            content.center(),
            Align2::CENTER_CENTER,
            "Select a torrent to inspect its transfer, pieces, peers and trackers.",
            f_reg(12.0),
            FAINT,
        );
        return;
    };

    match state.detail_tab {
        DetailTab::General => detail_general(ui, content, t, actions),
        DetailTab::SpeedGraph => detail_speed_graph(ui, content, model, t),
        DetailTab::Pieces => detail_pieces(ui, content, t),
        DetailTab::Peers => detail_peers(ui, content, t),
        DetailTab::Trackers => detail_trackers(ui, content, t),
        DetailTab::Files => detail_files(ui, content, t),
    }
}

fn detail_general(ui: &mut Ui, rect: Rect, t: &TorrentUi, actions: &mut Vec<UiAction>) {
    let mut body = rect;
    if let Some(err) = &t.error {
        let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 28.0));
        let p = ui.painter();
        p.rect_filled(bar, CornerRadius::same(5), RED_SOFT);
        p.rect_stroke(
            bar,
            CornerRadius::same(5),
            Stroke::new(1.0, RED_BORDER),
            StrokeKind::Inside,
        );
        paint_icon(
            p,
            Rect::from_center_size(
                Pos2::new(bar.left() + 16.0, bar.center().y),
                Vec2::splat(13.0),
            ),
            Icon::Alert,
            RED,
        );
        draw_fit(
            p,
            Rect::from_min_max(
                Pos2::new(bar.left() + 28.0, bar.top()),
                Pos2::new(bar.right() - 10.0, bar.bottom()),
            ),
            Align2::LEFT_CENTER,
            &format!("Engine error: {err}"),
            f_reg(11.5),
            RED,
        );
        body = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 34.0), rect.max);
    }
    if body.height() < 60.0 {
        return;
    }
    let gap = 10.0;
    let left_w = (body.width() * 0.34).clamp(250.0, 420.0);
    let left = Rect::from_min_size(body.min, Vec2::new(left_w, body.height()));
    let right = Rect::from_min_max(Pos2::new(left.right() + gap, body.top()), body.max);

    // ----- Transfer card -----
    let p = ui.painter().clone();
    panel_bg(&p, left, PANEL3, BORDER_SOFT, 6);
    p.text(
        Pos2::new(left.left() + 14.0, left.top() + 15.0),
        Align2::LEFT_CENTER,
        "TRANSFER",
        f_semi(9.5),
        FAINT,
    );
    let now = now_unix();
    let active_secs = now.saturating_sub(t.added_unix);
    let rows: [(&str, String, Color32); 4] = [
        ("Time Active", format_duration(active_secs), TEXT_SOFT),
        ("Downloaded", format_bytes(t.downloaded_bytes), TEAL),
        ("Uploaded", format_bytes(t.uploaded_bytes), GREEN),
        ("Share Ratio", format_ratio(t.ratio), TEXT),
    ];
    let rows_top = left.top() + 38.0;
    let rows_bottom = left.bottom() - 12.0;
    let step = ((rows_bottom - rows_top) / rows.len() as f32).clamp(19.0, 27.0);
    for (i, (key, val, color)) in rows.iter().enumerate() {
        let y = rows_top + step * i as f32 + step * 0.5 - 2.0;
        if y > left.bottom() - 8.0 {
            break;
        }
        p.text(
            Pos2::new(left.left() + 14.0, y),
            Align2::LEFT_CENTER,
            *key,
            f_reg(11.5),
            MUTED,
        );
        p.text(
            Pos2::new(left.right() - 14.0, y),
            Align2::RIGHT_CENTER,
            val,
            f_semi(12.0),
            *color,
        );
    }
    // state marker at the bottom-left if space allows
    if left.height() > 150.0 {
        let sy = left.bottom() - 14.0;
        p.circle_filled(Pos2::new(left.left() + 18.0, sy), 3.0, state_color(t.state));
        p.text(
            Pos2::new(left.left() + 27.0, sy),
            Align2::LEFT_CENTER,
            format!(
                "{}  ·  {:.1}% complete",
                t.state.label(),
                (t.progress.clamp(0.0, 1.0) * 100.0)
            ),
            f_reg(10.5),
            FAINT,
        );
    }

    // ----- Information card -----
    panel_bg(&p, right, PANEL3, BORDER_SOFT, 6);
    p.text(
        Pos2::new(right.left() + 14.0, right.top() + 15.0),
        Align2::LEFT_CENTER,
        "INFORMATION",
        f_semi(9.5),
        FAINT,
    );
    let info_rows = 4usize;
    let r_top = right.top() + 38.0;
    let r_bottom = right.bottom() - 12.0;
    let r_step = ((r_bottom - r_top) / info_rows as f32).clamp(19.0, 27.0);
    let y_for = |i: usize| r_top + r_step * i as f32 + r_step * 0.5 - 2.0;

    // Row 0: Save path + folder action
    let y = y_for(0);
    p.text(
        Pos2::new(right.left() + 14.0, y),
        Align2::LEFT_CENTER,
        "Save Path",
        f_reg(11.5),
        MUTED,
    );
    let folder_r = Rect::from_center_size(Pos2::new(right.right() - 26.0, y), Vec2::splat(24.0));
    let folder_resp = ui.interact(
        folder_r,
        ui.scope_id().with("ox_open_folder_btn"),
        Sense::click(),
    );
    if folder_resp.hovered() {
        p.rect_filled(folder_r, CornerRadius::same(5), HOVER);
    }
    paint_icon(
        &p,
        folder_r.shrink(5.5),
        Icon::Folder,
        if folder_resp.hovered() { TEXT } else { MUTED },
    );
    if folder_resp.clicked() && !t.save_path.is_empty() {
        actions.push(UiAction::OpenPath(t.save_path.clone()));
    }
    if folder_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let save_value = if t.save_path.is_empty() {
        "—".to_owned()
    } else {
        truncate_middle(&t.save_path, 58)
    };
    draw_fit(
        &p,
        Rect::from_min_max(
            Pos2::new(right.left() + 132.0, y - 9.0),
            Pos2::new(folder_r.left() - 8.0, y + 9.0),
        ),
        Align2::RIGHT_CENTER,
        &save_value,
        f_mono(11.0),
        TEXT_SOFT,
    );
    // Row 1: Piece size
    let y = y_for(1);
    if y < right.bottom() - 6.0 {
        p.text(
            Pos2::new(right.left() + 14.0, y),
            Align2::LEFT_CENTER,
            "Piece Size",
            f_reg(11.5),
            MUTED,
        );
        let piece = if t.piece_size > 0 {
            format_bytes(t.piece_size)
        } else {
            "—".to_owned()
        };
        p.text(
            Pos2::new(right.right() - 14.0, y),
            Align2::RIGHT_CENTER,
            piece,
            f_semi(11.5),
            TEXT_SOFT,
        );
    }
    // Row 2: Info hash + copy
    let y = y_for(2);
    if y < right.bottom() - 6.0 {
        p.text(
            Pos2::new(right.left() + 14.0, y),
            Align2::LEFT_CENTER,
            "Info Hash v1",
            f_reg(11.5),
            MUTED,
        );
        let copy_r = Rect::from_center_size(Pos2::new(right.right() - 26.0, y), Vec2::splat(24.0));
        let copy_resp = ui.interact(
            copy_r,
            ui.scope_id().with("ox_copy_hash_btn"),
            Sense::click(),
        );
        if copy_resp.hovered() {
            p.rect_filled(copy_r, CornerRadius::same(5), HOVER);
        }
        paint_icon(
            &p,
            copy_r.shrink(5.5),
            Icon::Copy,
            if copy_resp.hovered() { TEXT } else { MUTED },
        );
        if copy_resp.clicked() && !t.info_hash.is_empty() {
            ui.ctx().copy_text(t.info_hash.clone());
        }
        if copy_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let shown_hash = if t.info_hash.is_empty() {
            "—".to_owned()
        } else {
            truncate_middle(&t.info_hash, 44)
        };
        let hash_rect = Rect::from_min_max(
            Pos2::new(right.left() + 132.0, y - 9.0),
            Pos2::new(copy_r.left() - 8.0, y + 9.0),
        );
        draw_fit(
            &p,
            hash_rect,
            Align2::RIGHT_CENTER,
            &shown_hash,
            f_mono(11.0),
            Color32::from_rgb(255, 154, 84),
        );
    }
    // Row 3: Sequential download
    let y = y_for(3);
    if y < right.bottom() - 6.0 {
        p.text(
            Pos2::new(right.left() + 14.0, y),
            Align2::LEFT_CENTER,
            "Sequential Download",
            f_reg(11.5),
            MUTED,
        );
        let label = if t.sequential { "Enabled" } else { "Disabled" };
        paint_pill_at(
            &p,
            Pos2::new(right.right() - 14.0, y),
            Align2::RIGHT_CENTER,
            label,
            f_semi(10.0),
            if t.sequential { TEAL } else { MUTED },
            if t.sequential { TEAL_SOFT } else { PANEL2 },
            Some(if t.sequential { TEAL_DIM } else { BORDER }),
        );
    }
}

fn nice_ceiling(v: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    let exp = v.log10().floor();
    let base = 10f32.powf(exp);
    let m = v / base;
    let n = if m <= 1.0 {
        1.0
    } else if m <= 2.0 {
        2.0
    } else if m <= 5.0 {
        5.0
    } else {
        10.0
    };
    n * base
}

fn detail_speed_graph(ui: &mut Ui, rect: Rect, model: &UiModel, t: &TorrentUi) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER_SOFT, 6);
    p.text(
        Pos2::new(rect.left() + 14.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        "SPEED HISTORY",
        f_semi(9.5),
        FAINT,
    );
    let history = &model.speed_history;
    let down_now = history.last().map(|s| s.down_bps).unwrap_or(t.download_bps);
    let up_now = history.last().map(|s| s.up_bps).unwrap_or(t.upload_bps);

    // Legend at top-right.
    let leg_font = f_semi(10.5);
    let up_text = format!("Up {}", format_speed(up_now));
    let down_text = format!("Down {}", format_speed(down_now));
    let up_w = measure(&p, &up_text, &leg_font);
    let down_w = measure(&p, &down_text, &leg_font);
    let ly = rect.top() + 15.0;
    let up_x = rect.right() - 14.0 - up_w;
    p.circle_filled(Pos2::new(up_x - 9.0, ly), 3.0, ACCENT);
    p.text(
        Pos2::new(up_x, ly),
        Align2::LEFT_CENTER,
        &up_text,
        leg_font.clone(),
        TEXT_SOFT,
    );
    let down_x = up_x - 18.0 - down_w;
    p.circle_filled(Pos2::new(down_x - 9.0, ly), 3.0, TEAL);
    p.text(
        Pos2::new(down_x, ly),
        Align2::LEFT_CENTER,
        &down_text,
        leg_font,
        TEXT_SOFT,
    );

    let left_pad = 62.0;
    let right_pad = 14.0;
    let top_pad = 34.0;
    let bottom_pad = 16.0;
    let chart = Rect::from_min_max(
        Pos2::new(rect.left() + left_pad, rect.top() + top_pad),
        Pos2::new(rect.right() - right_pad, rect.bottom() - bottom_pad),
    );
    if chart.width() < 80.0 || chart.height() < 30.0 {
        return;
    }
    let max_val = history
        .iter()
        .map(|s| s.down_bps.max(s.up_bps))
        .max()
        .unwrap_or(0)
        .max(t.download_bps)
        .max(t.upload_bps);
    let scale = nice_ceiling(max_val as f32).max(1.0);

    // Horizontal grid + labels.
    for i in 0..=4 {
        let frac = i as f32 / 4.0;
        let y = chart.bottom() - frac * chart.height();
        p.line_segment(
            [Pos2::new(chart.left(), y), Pos2::new(chart.right(), y)],
            Stroke::new(1.0, fade(BORDER_SOFT, 150)),
        );
        let label = format_speed((scale * frac) as u64);
        p.text(
            Pos2::new(chart.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            label,
            f_reg(9.5),
            FAINT,
        );
    }
    for i in 0..=6 {
        let x = chart.left() + chart.width() * i as f32 / 6.0;
        p.line_segment(
            [Pos2::new(x, chart.top()), Pos2::new(x, chart.bottom())],
            Stroke::new(1.0, fade(BORDER_SOFT, 80)),
        );
    }

    if history.len() < 2 {
        p.text(
            chart.center(),
            Align2::CENTER_CENTER,
            "Collecting speed samples…",
            f_reg(11.5),
            FAINT,
        );
        return;
    }

    let n = history.len();
    let x_at = |i: usize| chart.left() + chart.width() * i as f32 / (n - 1) as f32;
    let y_at = |v: u64| chart.bottom() - (v as f32 / scale).clamp(0.0, 1.0) * chart.height();

    let draw_series = |get: &dyn Fn(&SpeedPoint) -> u64, color: Color32, fill_alpha: u8| {
        let pts: Vec<Pos2> = history
            .iter()
            .enumerate()
            .map(|(i, s)| Pos2::new(x_at(i), y_at(get(s))))
            .collect();
        // Filled quads under the curve (works for arbitrary shapes).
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
        p.add(Shape::line(pts.clone(), Stroke::new(1.8, color)));
        if let Some(last) = pts.last() {
            p.circle_filled(*last, 2.8, color);
        }
    };
    draw_series(&|s| s.up_bps, ACCENT, 26);
    draw_series(&|s| s.down_bps, TEAL, 34);
}

fn detail_pieces(ui: &mut Ui, rect: Rect, t: &TorrentUi) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER_SOFT, 6);
    let pct = t.progress.clamp(0.0, 1.0) * 100.0;
    p.text(
        Pos2::new(rect.left() + 14.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        "PIECE MAP",
        f_semi(9.5),
        FAINT,
    );
    let summary = if t.total_pieces > 0 {
        format!(
            "{} / {} pieces  ·  {:.1}%",
            t.pieces_have, t.total_pieces, pct
        )
    } else {
        "No piece metadata yet".to_owned()
    };
    p.text(
        Pos2::new(rect.left() + 86.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        &summary,
        f_reg(11.0),
        TEXT_SOFT,
    );
    let complete = t.progress >= 0.999;
    let have_color = if complete { GREEN } else { TEAL };

    // Legend at right.
    let legend_font = f_reg(10.0);
    let legend = if t.total_pieces as usize > t.pieces.len() && !t.pieces.is_empty() {
        "have   missing   (sampled)"
    } else {
        "have   missing"
    };
    let lw = measure(&p, legend, &legend_font);
    let lx = rect.right() - 14.0 - lw;
    let ly = rect.top() + 15.0;
    if t.pieces.is_empty() {
        p.circle_filled(Pos2::new(lx - 7.0, ly), 2.5, have_color);
        p.text(
            Pos2::new(lx - 1.0, ly),
            Align2::LEFT_CENTER,
            "have",
            legend_font,
            FAINT,
        );
    } else {
        p.text(
            Pos2::new(lx, ly),
            Align2::LEFT_CENTER,
            legend,
            legend_font.clone(),
            FAINT,
        );
        let missing_x = lx + measure(&p, "have   ", &legend_font);
        p.circle_filled(Pos2::new(lx - 1.0, ly), 2.5, have_color);
        p.circle_filled(
            Pos2::new(missing_x - 1.0, ly),
            2.5,
            Color32::from_rgb(31, 47, 62),
        );
    }

    let grid = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.top() + 32.0),
        Pos2::new(rect.right() - 14.0, rect.bottom() - 10.0),
    );
    if grid.width() < 20.0 || grid.height() < 12.0 {
        return;
    }
    if t.pieces.is_empty() {
        p.text(
            grid.center(),
            Align2::CENTER_CENTER,
            "Piece map appears when metadata is ready.",
            f_reg(11.5),
            FAINT,
        );
        return;
    }
    let n = t.pieces.len();
    let mut chosen: Option<(f32, f32, usize)> = None;
    for cell in (3..=11).rev() {
        let gap = if cell >= 6 { 2.0 } else { 1.0 };
        let c = cell as f32;
        let cols = ((grid.width() + gap) / (c + gap)).floor() as usize;
        if cols == 0 {
            continue;
        }
        let rows = (n + cols - 1) / cols;
        let needed_h = rows as f32 * (c + gap) - gap;
        let needed_w = cols.min(n) as f32 * (c + gap) - gap;
        if needed_h <= grid.height() && needed_w <= grid.width() {
            chosen = Some((c, gap, cols));
            break;
        }
    }
    let (cell, gap, cols) = chosen.unwrap_or_else(|| {
        let c = 3.0_f32;
        let gap = 1.0_f32;
        let cols = ((grid.width() + gap) / (c + gap)).floor().max(1.0) as usize;
        (c, gap, cols)
    });
    let radius = if cell >= 6.0 { 2 } else { 1 };
    let mut x = grid.left();
    let mut y = grid.top();
    for (i, have) in t.pieces.iter().enumerate() {
        if i > 0 && i % cols == 0 {
            x = grid.left();
            y += cell + gap;
        }
        if y + cell > grid.bottom() + 0.5 {
            break;
        }
        let cr = Rect::from_min_size(Pos2::new(x, y), Vec2::splat(cell));
        let color = if *have != 0 {
            have_color
        } else {
            Color32::from_rgb(27, 42, 56)
        };
        p.rect_filled(cr, CornerRadius::same(radius), color);
        x += cell + gap;
    }
}

#[derive(Clone, Copy)]
struct PeerCols {
    address: Rect,
    country: Rect,
    client: Rect,
    down: Rect,
    up: Rect,
    downloaded: Rect,
    uploaded: Rect,
    seed: Rect,
}

impl PeerCols {
    fn new(rect: Rect) -> Self {
        let l = rect.left();
        let w = rect.width().max(320.0);
        let widths = [0.225, 0.185, 0.15, 0.08, 0.08, 0.095, 0.095, 0.09];
        let mut x = l;
        let mut rects = [Rect::NOTHING; 8];
        for (i, frac) in widths.iter().enumerate() {
            let cw = w * frac;
            rects[i] =
                Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + cw, rect.bottom()));
            x += cw;
        }
        Self {
            address: rects[0],
            country: rects[1],
            client: rects[2],
            down: rects[3],
            up: rects[4],
            downloaded: rects[5],
            uploaded: rects[6],
            seed: rects[7],
        }
    }
}

fn detail_peers(ui: &mut Ui, rect: Rect, t: &TorrentUi) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER_SOFT, 6);
    let inner = rect.shrink2(Vec2::new(14.0, 8.0));
    let header_h = 18.0;
    let cols = PeerCols::new(Rect::from_min_size(
        inner.min,
        Vec2::new(inner.width(), header_h),
    ));
    let hf = f_semi(9.5);
    let hc = FAINT;
    p.text(
        Pos2::new(cols.address.left(), cols.address.center().y),
        Align2::LEFT_CENTER,
        "ADDRESS",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.country.left(), cols.country.center().y),
        Align2::LEFT_CENTER,
        "COUNTRY",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.client.left(), cols.client.center().y),
        Align2::LEFT_CENTER,
        "CLIENT",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.down.right() - 8.0, cols.down.center().y),
        Align2::RIGHT_CENTER,
        "DOWN",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.up.right() - 8.0, cols.up.center().y),
        Align2::RIGHT_CENTER,
        "UP",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.downloaded.right() - 8.0, cols.downloaded.center().y),
        Align2::RIGHT_CENTER,
        "DOWNLOADED",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.uploaded.right() - 8.0, cols.uploaded.center().y),
        Align2::RIGHT_CENTER,
        "UPLOADED",
        hf.clone(),
        hc,
    );
    p.text(
        Pos2::new(cols.seed.right(), cols.seed.center().y),
        Align2::RIGHT_CENTER,
        "ROLE",
        hf,
        hc,
    );
    p.line_segment(
        [
            Pos2::new(inner.left(), inner.top() + header_h + 0.5),
            Pos2::new(inner.right(), inner.top() + header_h + 0.5),
        ],
        Stroke::new(1.0, BORDER_SOFT),
    );
    // DB-IP Lite attribution, required by its CC BY 4.0 license.
    let credit_font = f_reg(9.5);
    let credit = "IP Geolocation by DB-IP (db-ip.com) · CC BY 4.0";
    let credit_w = measure(&p, credit, &credit_font).min(inner.width());
    let credit_rect = Rect::from_min_size(
        Pos2::new(inner.right() - credit_w, inner.bottom() - 13.0),
        Vec2::new(credit_w, 13.0),
    );
    let credit_resp = ui.interact(
        credit_rect,
        ui.scope_id().with("ox_peer_country_credit"),
        Sense::hover(),
    );
    let _ = credit_resp.on_hover_text(
        "IP Geolocation by DB-IP — https://db-ip.com\n\
         Database: DB-IP IP to Country Lite, December 2026\n\
         License: Creative Commons Attribution 4.0 — https://creativecommons.org/licenses/by/4.0/",
    );
    p.text(
        Pos2::new(inner.right(), inner.bottom() - 1.0),
        Align2::RIGHT_BOTTOM,
        credit,
        credit_font,
        FAINT,
    );

    let list_rect = Rect::from_min_max(
        Pos2::new(inner.left(), inner.top() + header_h + 2.0),
        Pos2::new(inner.right(), inner.bottom() - 14.0),
    );
    if t.peers_detail.is_empty() {
        p.text(
            list_rect.center(),
            Align2::CENTER_CENTER,
            "No connected peers yet — they appear once trackers or DHT find them.",
            f_reg(11.5),
            FAINT,
        );
        return;
    }
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(list_rect)
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            ScrollArea::vertical()
                .id_salt("ox_peers_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(list_rect.width());
                    let row_h = 24.0;
                    for peer in &t.peers_detail {
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(list_rect.width(), row_h),
                            Sense::hover(),
                        );
                        let cols = PeerCols::new(row);
                        let cy = row.center().y;
                        let pr = ui.painter();
                        draw_fit(
                            pr,
                            cols.address.shrink2(Vec2::new(0.0, 0.0)),
                            Align2::LEFT_CENTER,
                            &peer.address,
                            f_mono(10.5),
                            TEXT_SOFT,
                        );
                        paint_peer_country(pr, cols.country, peer);
                        draw_fit(
                            pr,
                            cols.client,
                            Align2::LEFT_CENTER,
                            peer.client.as_deref().unwrap_or("—"),
                            f_reg(11.0),
                            MUTED,
                        );
                        let down = format_speed(peer.download_bps);
                        let up = format_speed(peer.upload_bps);
                        draw_fit(
                            pr,
                            Rect::from_min_max(
                                Pos2::new(cols.down.left(), row.top()),
                                Pos2::new(cols.down.right() - 8.0, row.bottom()),
                            ),
                            Align2::RIGHT_CENTER,
                            &down,
                            f_semi(10.5),
                            if peer.download_bps > 0 { TEAL } else { FAINT },
                        );
                        draw_fit(
                            pr,
                            Rect::from_min_max(
                                Pos2::new(cols.up.left(), row.top()),
                                Pos2::new(cols.up.right() - 8.0, row.bottom()),
                            ),
                            Align2::RIGHT_CENTER,
                            &up,
                            f_semi(10.5),
                            if peer.upload_bps > 0 { GREEN } else { FAINT },
                        );
                        draw_fit(
                            pr,
                            Rect::from_min_max(
                                Pos2::new(cols.downloaded.left(), row.top()),
                                Pos2::new(cols.downloaded.right() - 8.0, row.bottom()),
                            ),
                            Align2::RIGHT_CENTER,
                            &format_bytes(peer.downloaded),
                            f_reg(11.0),
                            TEXT_SOFT,
                        );
                        draw_fit(
                            pr,
                            Rect::from_min_max(
                                Pos2::new(cols.uploaded.left(), row.top()),
                                Pos2::new(cols.uploaded.right() - 8.0, row.bottom()),
                            ),
                            Align2::RIGHT_CENTER,
                            &format_bytes(peer.uploaded),
                            f_reg(11.0),
                            TEXT_SOFT,
                        );
                        let (role, role_color) = match peer.is_seed {
                            Some(true) => ("Seed", GREEN),
                            Some(false) => ("Peer", TEXT_SOFT),
                            None => ("—", FAINT),
                        };
                        pr.text(
                            Pos2::new(cols.seed.right(), cy),
                            Align2::RIGHT_CENTER,
                            role,
                            f_semi(10.5),
                            role_color,
                        );
                        pr.line_segment(
                            [
                                Pos2::new(row.left(), row.bottom() - 0.5),
                                Pos2::new(row.right(), row.bottom() - 0.5),
                            ],
                            Stroke::new(1.0, fade(BORDER_SOFT, 130)),
                        );
                    }
                    ui.add_space(2.0);
                });
        },
    );
}

fn paint_peer_country(pr: &egui::Painter, rect: Rect, peer: &PeerUi) {
    let Some(country) = peer.country.as_ref() else {
        draw_fit(pr, rect, Align2::LEFT_CENTER, "—", f_reg(11.0), FAINT);
        return;
    };
    let code = country.code.trim();
    let name = country.name.trim();
    if code.len() != 2 || !code.chars().all(|ch| ch.is_ascii_alphabetic()) {
        let (text, color) = if name.is_empty() {
            ("—", FAINT)
        } else {
            (name, MUTED)
        };
        draw_fit(pr, rect, Align2::LEFT_CENTER, text, f_reg(11.0), color);
        return;
    }
    let upper = code.to_ascii_uppercase();
    let badge = Rect::from_min_size(
        Pos2::new(rect.left(), rect.center().y - 8.5),
        Vec2::new(26.0, 17.0),
    );
    pr.rect_filled(badge, CornerRadius::same(4), TEAL_SOFT);
    pr.text(
        badge.center(),
        Align2::CENTER_CENTER,
        &upper,
        f_semi(9.0),
        TEAL,
    );
    let name_rect = Rect::from_min_max(
        Pos2::new(badge.right() + 6.0, rect.top()),
        Pos2::new(rect.right() - 6.0, rect.bottom()),
    );
    draw_fit(
        pr,
        name_rect,
        Align2::LEFT_CENTER,
        if name.is_empty() { &upper } else { name },
        f_reg(11.0),
        TEXT_SOFT,
    );
}

fn detail_trackers(ui: &mut Ui, rect: Rect, t: &TorrentUi) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER_SOFT, 6);
    let inner = rect.shrink2(Vec2::new(14.0, 8.0));
    p.text(
        Pos2::new(inner.left(), inner.top() + 8.0),
        Align2::LEFT_CENTER,
        "TRACKER LIST",
        f_semi(9.5),
        FAINT,
    );
    p.text(
        Pos2::new(inner.right(), inner.top() + 8.0),
        Align2::RIGHT_CENTER,
        "From the torrent + enabled GitHub lists",
        f_reg(10.5),
        FAINT,
    );
    let list = Rect::from_min_max(Pos2::new(inner.left(), inner.top() + 22.0), inner.max);
    if t.trackers.is_empty() {
        p.text(
            list.center(),
            Align2::CENTER_CENTER,
            "No trackers on this torrent yet. Enable GitHub lists in Trackers.",
            f_reg(11.5),
            FAINT,
        );
        return;
    }
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(list)
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            ScrollArea::vertical()
                .id_salt("ox_trackers_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(list.width());
                    for tr in &t.trackers {
                        let (row, resp) =
                            ui.allocate_exact_size(Vec2::new(list.width(), 24.0), Sense::hover());
                        let hovered = resp.hovered();
                        let pr = ui.painter().clone();
                        if hovered {
                            pr.rect_filled(row, CornerRadius::same(4), ROW_HOVER);
                        }
                        pr.circle_filled(
                            Pos2::new(row.left() + 6.0, row.center().y),
                            2.6,
                            dot_color_for_tracker(tr),
                        );
                        let copy_r = Rect::from_center_size(
                            Pos2::new(row.right() - 14.0, row.center().y),
                            Vec2::splat(20.0),
                        );
                        let cr = ui.interact(
                            Rect::from_center_size(copy_r.center(), Vec2::splat(24.0)),
                            ui.scope_id().with(("ox_tr_copy", tr.as_str())),
                            Sense::click(),
                        );
                        if cr.hovered() {
                            pr.rect_filled(copy_r, CornerRadius::same(4), HOVER);
                        }
                        paint_icon(
                            &pr,
                            copy_r.shrink(4.0),
                            Icon::Copy,
                            if cr.hovered() { TEXT } else { MUTED },
                        );
                        if cr.clicked() {
                            ui.ctx().copy_text(tr.clone());
                        }
                        if cr.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let text_rect = Rect::from_min_max(
                            Pos2::new(row.left() + 16.0, row.top()),
                            Pos2::new(copy_r.left() - 10.0, row.bottom()),
                        );
                        draw_fit(
                            &pr,
                            text_rect,
                            Align2::LEFT_CENTER,
                            tr,
                            f_mono(10.5),
                            TEXT_SOFT,
                        );
                    }
                    ui.add_space(2.0);
                });
        },
    );
}

fn dot_color_for_tracker(url: &str) -> Color32 {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("udp://") {
        TEAL
    } else if lower.starts_with("https://") {
        GREEN
    } else if lower.starts_with("http://") {
        YELLOW
    } else {
        FAINT
    }
}

fn detail_files(ui: &mut Ui, rect: Rect, t: &TorrentUi) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER_SOFT, 6);
    let inner = rect.shrink2(Vec2::new(14.0, 8.0));
    let header_h = 20.0;
    let size_w = 92.0;
    let inc_w = 86.0;
    let name_r = Rect::from_min_max(
        Pos2::new(inner.left() + 30.0, inner.top()),
        Pos2::new(inner.right() - size_w - inc_w - 8.0, inner.top() + header_h),
    );
    let size_r = Rect::from_min_max(
        Pos2::new(inner.right() - size_w - inc_w, inner.top()),
        Pos2::new(inner.right() - inc_w, inner.top() + header_h),
    );
    let inc_r = Rect::from_min_max(
        Pos2::new(inner.right() - inc_w, inner.top()),
        Pos2::new(inner.right(), inner.top() + header_h),
    );
    let hf = f_semi(9.5);
    p.text(
        Pos2::new(inner.left(), inner.top() + header_h * 0.5),
        Align2::LEFT_CENTER,
        "#",
        hf.clone(),
        FAINT,
    );
    p.text(
        Pos2::new(name_r.left(), name_r.center().y),
        Align2::LEFT_CENTER,
        "NAME",
        hf.clone(),
        FAINT,
    );
    p.text(
        Pos2::new(size_r.right() - 8.0, size_r.center().y),
        Align2::RIGHT_CENTER,
        "SIZE",
        hf.clone(),
        FAINT,
    );
    p.text(
        Pos2::new(inc_r.right(), inc_r.center().y),
        Align2::RIGHT_CENTER,
        "STATUS",
        hf,
        FAINT,
    );
    p.line_segment(
        [
            Pos2::new(inner.left(), inner.top() + header_h + 0.5),
            Pos2::new(inner.right(), inner.top() + header_h + 0.5),
        ],
        Stroke::new(1.0, BORDER_SOFT),
    );
    let list = Rect::from_min_max(
        Pos2::new(inner.left(), inner.top() + header_h + 2.0),
        inner.max,
    );
    if t.files.is_empty() {
        p.text(
            list.center(),
            Align2::CENTER_CENTER,
            "File list appears when metadata is ready.",
            f_reg(11.5),
            FAINT,
        );
        return;
    }
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(list)
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            ScrollArea::vertical()
                .id_salt("ox_files_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(list.width());
                    for f in &t.files {
                        let (row, _) =
                            ui.allocate_exact_size(Vec2::new(list.width(), 25.0), Sense::hover());
                        let pr = ui.painter();
                        let cy = row.center().y;
                        pr.text(
                            Pos2::new(row.left(), cy),
                            Align2::LEFT_CENTER,
                            format!("{:02}", f.index + 1),
                            f_mono(10.0),
                            FAINT,
                        );
                        let nr = Rect::from_min_max(
                            Pos2::new(row.left() + 30.0, row.top()),
                            Pos2::new(row.right() - size_w - inc_w - 8.0, row.bottom()),
                        );
                        draw_fit(pr, nr, Align2::LEFT_CENTER, &f.name, f_reg(11.5), TEXT_SOFT);
                        let sr = Rect::from_min_max(
                            Pos2::new(row.right() - size_w - inc_w, row.top()),
                            Pos2::new(row.right() - inc_w - 8.0, row.bottom()),
                        );
                        draw_fit(
                            pr,
                            sr,
                            Align2::RIGHT_CENTER,
                            &format_bytes(f.length),
                            f_reg(11.0),
                            MUTED,
                        );
                        let (txt, fg, bg, st) = if f.included {
                            ("Included", TEAL, TEAL_SOFT, Some(TEAL_DIM))
                        } else {
                            ("Skipped", FAINT, PANEL2, Some(BORDER))
                        };
                        paint_pill_at(
                            pr,
                            Pos2::new(row.right(), cy),
                            Align2::RIGHT_CENTER,
                            txt,
                            f_semi(9.5),
                            fg,
                            bg,
                            st,
                        );
                        pr.line_segment(
                            [
                                Pos2::new(row.left(), row.bottom() - 0.5),
                                Pos2::new(row.right(), row.bottom() - 0.5),
                            ],
                            Stroke::new(1.0, fade(BORDER_SOFT, 120)),
                        );
                    }
                    ui.add_space(2.0);
                });
        },
    );
}
