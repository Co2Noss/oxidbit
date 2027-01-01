//! Transfers view: toolbar, torrent table, pending rows and the bottom detail pane.

use crate::theme::*;
use crate::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Layout, Pos2, Rect,
    Response, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

const TABLE_ROW_HEIGHT: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatusFilter {
    All,
    Downloading,
    Seeding,
    Completed,
    Paused,
    Active,
    Error,
}

impl StatusFilter {
    pub const ALL: [StatusFilter; 7] = [
        StatusFilter::All,
        StatusFilter::Active,
        StatusFilter::Downloading,
        StatusFilter::Seeding,
        StatusFilter::Error,
        StatusFilter::Completed,
        StatusFilter::Paused,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All Torrents",
            Self::Downloading => "Downloading",
            Self::Seeding => "Seeding",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Active => "Active",
            Self::Error => "Stalled / Error",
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
        // Finished paused torrents belong to Completed only, so the two
        // smart-view counts never overlap.
        StatusFilter::Paused => t.state == TorrentStateUi::Paused && t.progress < 0.999,
        StatusFilter::Active => matches!(
            t.state,
            TorrentStateUi::Queued
                | TorrentStateUi::Metadata
                | TorrentStateUi::Initializing
                | TorrentStateUi::Downloading
                | TorrentStateUi::Seeding
        ),
        StatusFilter::Error => t.state == TorrentStateUi::Error,
    }
}

pub fn status_count(torrents: &[TorrentUi], filter: StatusFilter) -> usize {
    torrents
        .iter()
        .filter(|t| matches_status(t, filter))
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SortKey {
    Name,
    Size,
    Progress,
    Status,
    Health,
    Seeds,
    Peers,
    Down,
    Up,
    Eta,
    Ratio,
}

struct FlagTexture {
    id: egui::TextureId,
    aspect: f32,
    _handle: egui::TextureHandle,
}

/// Lazily decoded flag textures embedded in the executable.
#[derive(Default)]
pub(crate) struct FlagCache {
    textures: HashMap<String, Option<FlagTexture>>,
}

impl std::fmt::Debug for FlagCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlagCache")
            .field("loaded", &self.textures.len())
            .finish()
    }
}

impl Clone for FlagCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl FlagCache {
    /// Texture id and width/height ratio for a two-letter country code.
    fn texture(&mut self, ctx: &egui::Context, code: &str) -> Option<(egui::TextureId, f32)> {
        let key = code.trim().to_ascii_lowercase();
        if let Some(entry) = self.textures.get(&key) {
            return entry.as_ref().map(|t| (t.id, t.aspect));
        }
        let entry = crate::flags::png(&key).and_then(|bytes| {
            let img = image::load_from_memory(bytes).ok()?.to_rgba8();
            let (w, h) = (img.width(), img.height());
            if w == 0 || h == 0 {
                return None;
            }
            let color = egui::ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                img.as_raw(),
            );
            let handle = ctx.load_texture(
                format!("oxidbit_flag_{key}"),
                color,
                egui::TextureOptions::LINEAR,
            );
            let id = handle.id();
            Some(FlagTexture {
                id,
                aspect: w as f32 / h as f32,
                _handle: handle,
            })
        });
        let result = entry.as_ref().map(|t| (t.id, t.aspect));
        self.textures.insert(key, entry);
        result
    }
}

#[derive(Clone, Debug)]
pub struct TransfersState {
    /// Focused torrent: the one shown in the detail pane.
    pub(crate) selected_id: Option<usize>,
    /// All selected torrent rows (Ctrl/Shift multi-selection).
    pub(crate) selected_ids: BTreeSet<usize>,
    /// Anchor row for Shift-click range selection.
    pub(crate) selection_anchor_id: Option<usize>,
    pub(crate) selected_pending_id: Option<u64>,
    pub(crate) last_requested_id: Option<usize>,
    pub(crate) status_filter: StatusFilter,
    pub(crate) category_filter: CategoryFilter,
    pub(crate) search: String,
    /// Ctrl/Cmd+F requests focus for the transfer search field on the next frame.
    pub(crate) focus_search: bool,
    /// Sidebar command-rail search: filters sidebar rows only.
    pub(crate) sidebar_search: String,
    sort_key: SortKey,
    sort_asc: bool,
    /// Optional Torrent Health column in the transfers table. Off by default;
    /// toggled from the toolbar Columns menu or a right-click on the header.
    /// The choice is saved in `SettingsUi::show_health_column` and synced back
    /// from the model when the backend settings revision changes.
    pub(crate) show_health_column: bool,
    pub(crate) detail_tab: DetailTab,
    /// Peers-tab sort key. `None` keeps the engine's order.
    pub(crate) peer_sort: Option<PeerSortKey>,
    /// True when the active Peers-tab sort is ascending.
    pub(crate) peer_sort_asc: bool,
    /// Set when a held pending row is clicked; the app opens the safety dialog.
    pub(crate) review_request: Option<u64>,
    pub(crate) open_add_modal: bool,
    /// Pending Remove dialog: torrent ids and a short label.
    pub(crate) remove_request: Option<(Vec<usize>, String)>,
    /// Pending Set Label dialog: torrent ids and the current label (single row).
    pub(crate) label_request: Option<(Vec<usize>, String)>,
    pub(crate) goto_settings: bool,
    pub(crate) flags: FlagCache,
    /// Cheap fingerprint of the model fields that affect table filter/sort.
    pub(crate) order_cache_signature: Option<u64>,
    /// Indices into `model.torrents` in the current filtered and sorted order.
    pub(crate) order_cache_indices: Vec<usize>,
}

impl Default for TransfersState {
    fn default() -> Self {
        Self {
            selected_id: None,
            selected_ids: BTreeSet::new(),
            selection_anchor_id: None,
            selected_pending_id: None,
            last_requested_id: None,
            status_filter: StatusFilter::All,
            category_filter: CategoryFilter::All,
            search: String::new(),
            focus_search: false,
            sidebar_search: String::new(),
            sort_key: SortKey::Name,
            sort_asc: true,
            show_health_column: false,
            detail_tab: DetailTab::General,
            peer_sort: None,
            peer_sort_asc: true,
            review_request: None,
            open_add_modal: false,
            remove_request: None,
            label_request: None,
            goto_settings: false,
            flags: FlagCache::default(),
            order_cache_signature: None,
            order_cache_indices: Vec::new(),
        }
    }
}

pub(crate) fn is_torrent_selected(state: &TransfersState, id: usize) -> bool {
    state.selected_ids.contains(&id) || state.selected_id == Some(id)
}

/// Selected torrent ids in table model order.
pub(crate) fn selected_torrent_ids(model: &UiModel, state: &TransfersState) -> Vec<usize> {
    model
        .torrents
        .iter()
        .filter(|t| is_torrent_selected(state, t.id))
        .map(|t| t.id)
        .collect()
}

fn selected_torrents<'a>(model: &'a UiModel, state: &TransfersState) -> Vec<&'a TorrentUi> {
    model
        .torrents
        .iter()
        .filter(|t| is_torrent_selected(state, t.id))
        .collect()
}

pub(crate) fn clear_torrent_selection(state: &mut TransfersState) {
    state.selected_id = None;
    state.selected_ids.clear();
    state.selection_anchor_id = None;
}

pub(crate) fn select_single_torrent(state: &mut TransfersState, id: usize) {
    state.selected_pending_id = None;
    state.selected_id = Some(id);
    state.selected_ids.clear();
    state.selected_ids.insert(id);
    state.selection_anchor_id = Some(id);
}

fn toggle_torrent_selection(state: &mut TransfersState, id: usize) {
    state.selected_pending_id = None;
    if state.selected_id == Some(id) {
        state.selected_ids.insert(id);
    }
    if state.selected_ids.contains(&id) {
        if state.selected_ids.len() == 1 {
            state.selected_id = Some(id);
            state.selection_anchor_id.get_or_insert(id);
            return;
        }
        state.selected_ids.remove(&id);
        if state.selected_id == Some(id) {
            state.selected_id = state.selected_ids.iter().next().copied();
        }
        if state.selection_anchor_id == Some(id) {
            state.selection_anchor_id = state.selected_id;
        }
    } else {
        state.selected_ids.insert(id);
        state.selected_id = Some(id);
        state.selection_anchor_id = Some(id);
    }
}

fn extend_selection_to(state: &mut TransfersState, row_ids: &[usize], id: usize) {
    state.selected_pending_id = None;
    let Some(click_idx) = row_ids.iter().position(|row| *row == id) else {
        select_single_torrent(state, id);
        return;
    };
    let anchor = state
        .selection_anchor_id
        .filter(|anchor| row_ids.contains(anchor))
        .or_else(|| state.selected_id.filter(|focus| row_ids.contains(focus)))
        .unwrap_or(id);
    let Some(anchor_idx) = row_ids.iter().position(|row| *row == anchor) else {
        select_single_torrent(state, id);
        return;
    };
    let (start, end) = if anchor_idx <= click_idx {
        (anchor_idx, click_idx)
    } else {
        (click_idx, anchor_idx)
    };
    state.selected_ids = row_ids[start..=end].iter().copied().collect();
    state.selected_id = Some(id);
    state.selection_anchor_id = Some(anchor);
}

/// Apply a primary click on a torrent row using the visible row order.
pub(crate) fn apply_row_click(
    state: &mut TransfersState,
    row_ids: &[usize],
    id: usize,
    modifiers: egui::Modifiers,
) {
    if modifiers.shift {
        extend_selection_to(state, row_ids, id);
    } else if modifiers.ctrl || modifiers.command {
        toggle_torrent_selection(state, id);
    } else {
        select_single_torrent(state, id);
    }
}

/// A right-click keeps a multi-selection when it hits a selected row; on an
/// unselected row it selects just that row.
pub(crate) fn apply_row_context_click(state: &mut TransfersState, id: usize) {
    state.selected_pending_id = None;
    if !is_torrent_selected(state, id) {
        select_single_torrent(state, id);
    }
}

fn remove_request_for(model: &UiModel, ids: &[usize]) -> (Vec<usize>, String) {
    let names: Vec<&str> = ids
        .iter()
        .filter_map(|id| {
            model
                .torrents
                .iter()
                .find(|t| t.id == *id)
                .map(|t| t.name.as_str())
        })
        .collect();
    let label = match names.as_slice() {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    };
    (ids.to_vec(), label)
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
    let detail_h = (area.height() * 0.33)
        .clamp(250.0, 265.0)
        .min((area.height() - 150.0).max(170.0));
    let detail_rect = Rect::from_min_max(
        Pos2::new(area.left(), area.bottom() - detail_h),
        Pos2::new(area.right(), area.bottom()),
    );
    let table_rect = Rect::from_min_max(area.min, Pos2::new(area.right(), detail_rect.top()));

    table_panel(ui, table_rect, model, state, actions);
    detail_panel(ui, detail_rect, model, state, actions);
}

// ---------------------------------------------------------------------------
// Toolbar
// ---------------------------------------------------------------------------

pub(crate) fn toolbar(
    ui: &mut Ui,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    let lang = model.settings.language;
    let rect = ui.max_rect();
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::ZERO, TOP);
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom() - 0.5),
            Pos2::new(rect.right(), rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, BORDER),
    );
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + 10.0, rect.top()),
        Pos2::new(rect.right() - 10.0, rect.bottom() - 1.0),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
            if toolbar_button(
                ui,
                tr(lang, "Add Magnet / Torrent"),
                Icon::Plus,
                WHITE,
                ToolbarTone::Primary,
                true,
            )
            .on_hover_text("Add torrent (Ctrl+O)")
            .clicked()
            {
                state.open_add_modal = true;
            }
            toolbar_separator(ui);

            let selected = selected_torrents(model, state);
            let has_selection = !selected.is_empty();
            let resumable_ids: Vec<usize> = selected
                .iter()
                .filter(|t| t.state.can_resume())
                .map(|t| t.id)
                .collect();
            let active_ids: Vec<usize> = selected
                .iter()
                .filter(|t| t.state.is_active())
                .map(|t| t.id)
                .collect();
            let has_resumable = if has_selection {
                !resumable_ids.is_empty()
            } else {
                model.torrents.iter().any(|t| t.state.can_resume())
            };
            let has_active = if has_selection {
                !active_ids.is_empty()
            } else {
                model.torrents.iter().any(|t| t.state.is_active())
            };
            if toolbar_button(
                ui,
                tr(lang, "Resume"),
                Icon::Play,
                GREEN,
                ToolbarTone::Normal,
                has_resumable && model.vpn.gate_open,
            )
            .clicked()
            {
                if has_selection {
                    actions.push(UiAction::ResumeMany(resumable_ids.clone()));
                } else {
                    actions.push(UiAction::ResumeAll);
                }
            }
            if toolbar_button(
                ui,
                tr(lang, "Pause"),
                Icon::Pause,
                YELLOW,
                ToolbarTone::Normal,
                has_active,
            )
            .clicked()
            {
                if has_selection {
                    actions.push(UiAction::PauseMany(active_ids.clone()));
                } else {
                    actions.push(UiAction::PauseAll);
                }
            }
            let selected_pending = state
                .selected_pending_id
                .and_then(|id| model.pending.iter().find(|p| p.id == id));
            if toolbar_button(
                ui,
                tr(lang, "Remove"),
                Icon::Trash,
                RED,
                ToolbarTone::Danger,
                has_selection || selected_pending.is_some(),
            )
            .clicked()
            {
                remove_selected(model, state, actions);
            }
            toolbar_separator(ui);
            if toolbar_button(
                ui,
                tr(lang, "Settings"),
                Icon::Gear,
                MUTED,
                ToolbarTone::Normal,
                true,
            )
            .on_hover_text("Open settings (Ctrl+,)")
            .clicked()
            {
                state.goto_settings = true;
            }
            let columns_resp = toolbar_button(
                ui,
                tr(lang, "Columns"),
                Icon::File,
                MUTED,
                ToolbarTone::Normal,
                true,
            )
            .on_hover_text("Show or hide table columns");
            #[cfg(test)]
            ui.ctx().memory_mut(|m| {
                m.data.insert_temp(
                    Id::unique("ox_test_columns_button_rect"),
                    columns_resp.rect,
                );
            });
            egui::Popup::menu(&columns_resp).show(|ui| column_menu(ui, state, actions));

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                search_box(ui, &mut state.search, &mut state.focus_search);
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

fn toolbar_separator(ui: &mut Ui) {
    ui.add_space(3.0);
    let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 20.0), Sense::hover());
    ui.painter().line_segment(
        [sep.center_top(), sep.center_bottom()],
        Stroke::new(1.0, BORDER),
    );
    ui.add_space(3.0);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolbarTone {
    Primary,
    Normal,
    Danger,
}

fn toolbar_button(
    ui: &mut Ui,
    text: &str,
    icon: Icon,
    icon_color: Color32,
    tone: ToolbarTone,
    enabled: bool,
) -> Response {
    let font = f_semi(11.5);
    let icon_size = 13.0_f32;
    let pad = 10.0_f32;
    let gap = 6.0_f32;
    let width = (measure(ui.painter(), text, &font) + icon_size + gap + pad * 2.0).max(28.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (bg, mut fg, mut border, mut ic) = match tone {
        ToolbarTone::Primary => (
            if pressed {
                ACCENT_PRESSED
            } else if hovered {
                ACCENT_HOVER
            } else {
                ACCENT
            },
            WHITE,
            None,
            WHITE,
        ),
        ToolbarTone::Normal => (
            if pressed {
                BG_MAIN
            } else if hovered {
                PANEL2
            } else {
                Color32::TRANSPARENT
            },
            if hovered { TEXT } else { TEXT_SOFT },
            if hovered { Some(BORDER) } else { None },
            icon_color,
        ),
        ToolbarTone::Danger => (
            if pressed {
                BG_MAIN
            } else if hovered {
                RED_SOFT
            } else {
                Color32::TRANSPARENT
            },
            if hovered {
                Color32::from_rgb(253, 164, 175)
            } else {
                TEXT_SOFT
            },
            if hovered { Some(RED_BORDER) } else { None },
            if hovered { RED } else { icon_color },
        ),
    };
    if !enabled {
        fg = fade(fg, 90);
        ic = fade(ic, 80);
        border = border.map(|b| fade(b, 70));
    }
    let p = ui.painter();
    if bg != Color32::TRANSPARENT {
        p.rect_filled(rect, CornerRadius::same(6), bg);
    }
    if let Some(b) = border {
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, b),
            StrokeKind::Inside,
        );
    }
    let content_w = measure(p, text, &font) + icon_size + gap;
    let mut x = rect.center().x - content_w * 0.5;
    let ir = Rect::from_center_size(
        Pos2::new(x + icon_size * 0.5, rect.center().y),
        Vec2::splat(icon_size),
    );
    paint_icon(p, ir, icon, ic);
    x += icon_size + gap;
    p.text(
        Pos2::new(x, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        fg,
    );
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Toolbar Remove: torrents open the confirm dialog; pending adds are
/// cancelled at once because they have no downloaded files.
pub(crate) fn remove_selected(
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    if let Some(p) = state
        .selected_pending_id
        .and_then(|id| model.pending.iter().find(|p| p.id == id))
    {
        state.selected_pending_id = None;
        actions.push(UiAction::RemovePending { id: p.id });
        return;
    }
    let ids = selected_torrent_ids(model, state);
    if !ids.is_empty() {
        state.remove_request = Some(remove_request_for(model, &ids));
    }
}

fn search_box(ui: &mut Ui, value: &mut String, focus_request: &mut bool) {
    let id = ui.make_persistent_id("ox_search_edit");
    let focused = ui.memory(|m| m.has_focus(id));
    let frame = Frame::NONE
        .fill(INPUT)
        .stroke(Stroke::new(1.0, if focused { TEAL } else { BORDER }))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(8, 8, 4, 4));
    frame.show(ui, |ui| {
        ui.set_width(216.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (ir, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
            paint_icon(ui.painter(), ir, Icon::Search, FAINT);
            let resp = ui.add(
                egui::TextEdit::singleline(value)
                    .id(id)
                    .frame(Frame::NONE)
                    .desired_width(ui.available_width())
                    .text_color(TEXT)
                    .font(f_reg(11.5))
                    .hint_text(RichText::new("Filter torrents...").color(FAINT)),
            );
            let _ = resp.on_hover_text("Search transfers (Ctrl+F)");
        });
    });
    if std::mem::take(focus_request) {
        ui.ctx().memory_mut(|m| m.request_focus(id));
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let end = value.chars().count();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(end),
        )));
        egui::TextEdit::store_state(ui.ctx(), id, state);
    }
}

// ---------------------------------------------------------------------------
// Table
// ---------------------------------------------------------------------------

/// Swarm health of one torrent, in the spirit of the SonicBit health-check
/// guide: how likely the torrent is to complete. It is derived only from data
/// already in [`TorrentUi`]: tracker-reported seeder counts (working trackers
/// only), connected peer seed flags and piece completion, and your own
/// progress. A complete torrent counts you as one seeder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum TorrentHealth {
    /// Not active, or no seeder, peer or tracker data yet.
    #[default]
    Unknown,
    /// No seeders and the known pieces cannot supply the whole torrent.
    Dead,
    /// No seeders, but the known pieces add up to a full copy (availability
    /// 1.0 or more).
    Low,
    /// 1 to 4 seeders.
    Good,
    /// 5 or more seeders.
    Healthy,
}

impl TorrentHealth {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Dead => "Dead",
            Self::Low => "Low",
            Self::Good => "Good",
            Self::Healthy => "Healthy",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Self::Unknown => FAINT,
            Self::Dead => RED,
            Self::Low => YELLOW,
            Self::Good => TEAL,
            Self::Healthy => GREEN,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HealthAssessment {
    level: TorrentHealth,
    seeds: u32,
    tracker_seeds: Option<u32>,
    self_seed: bool,
    availability: f64,
}

fn assess_health(t: &TorrentUi) -> HealthAssessment {
    let unknown = HealthAssessment {
        level: TorrentHealth::Unknown,
        seeds: 0,
        tracker_seeds: None,
        self_seed: false,
        availability: 0.0,
    };
    // Paused, completed and errored torrents are not talking to the swarm, so
    // any counts left over from an earlier run would be stale.
    if !t.state.is_active() {
        return unknown;
    }
    let mut tracker_seeds: Option<u32> = None;
    let mut tracker_reports = false;
    for tr in &t.tracker_details {
        if tr.status == TrackerStatusUi::Error {
            continue;
        }
        if let Some(seeds) = tr.seeds {
            tracker_seeds = Some(tracker_seeds.map_or(seeds, |cur| cur.max(seeds)));
            tracker_reports = true;
        }
        // A leecher count alone says nothing about seeders: a tracker that
        // reports peers but no seeder count leaves the health unknown.
    }
    let peer_seeds = t
        .peers_detail
        .iter()
        .filter(|p| p.is_seed == Some(true))
        .count() as u32;
    let connected_seeds = t.seeds.max(peer_seeds);
    let self_seed = t.progress >= 0.999;
    // Tracker counts usually include us while we seed; take the larger of the
    // tracker's swarm count and the seeders we can see plus ourselves.
    let seeds = tracker_seeds
        .unwrap_or(0)
        .max(connected_seeds.saturating_add(u32::from(self_seed)));
    let mut availability = if self_seed {
        1.0
    } else {
        t.progress.clamp(0.0, 1.0) as f64
    };
    for peer in &t.peers_detail {
        if peer.is_seed == Some(true) {
            availability += 1.0;
        } else if let Some(progress) = peer.progress.filter(|value| value.is_finite()) {
            availability += progress.clamp(0.0, 1.0) as f64;
        }
    }
    let known = tracker_reports
        || connected_seeds > 0
        || t.peers > 0
        || !t.peers_detail.is_empty()
        || self_seed;
    let level = if !known {
        TorrentHealth::Unknown
    } else if seeds >= 5 {
        TorrentHealth::Healthy
    } else if seeds >= 1 {
        TorrentHealth::Good
    } else if availability >= 1.0 {
        TorrentHealth::Low
    } else {
        TorrentHealth::Dead
    };
    HealthAssessment {
        level,
        seeds,
        tracker_seeds,
        self_seed,
        availability,
    }
}

fn torrent_health(t: &TorrentUi) -> TorrentHealth {
    assess_health(t).level
}

fn health_tooltip(t: &TorrentUi) -> String {
    let a = assess_health(t);
    let mut lines = vec![format!("Torrent Health: {}", a.level.label())];
    lines.push(
        match a.level {
            TorrentHealth::Unknown => {
                "No seeder, peer or tracker data yet, or the torrent is not active."
            }
            TorrentHealth::Dead => "No seeders and the swarm cannot supply every piece right now.",
            TorrentHealth::Low => {
                "No seeders, but the swarm already holds every piece. Completion is possible."
            }
            TorrentHealth::Good => "Seeders are present. Completion is likely.",
            TorrentHealth::Healthy => "5 or more seeders. Completion is very likely.",
        }
        .to_owned(),
    );
    if a.level != TorrentHealth::Unknown {
        let mut seeders = format!("Seeders: {}", a.seeds);
        if let Some(reported) = a.tracker_seeds {
            seeders.push_str(&format!(" (tracker reports {reported})"));
        }
        if a.self_seed {
            seeders.push_str(" (includes you)");
        }
        lines.push(seeders);
        lines.push(format!(
            "Availability: {:.2} (1.00 or more can complete)",
            a.availability
        ));
        lines.push(
            "From tracker seeder counts, connected peers and piece availability.".to_owned(),
        );
    }
    lines.join("\n")
}

fn column_menu(ui: &mut Ui, state: &mut TransfersState, actions: &mut Vec<UiAction>) {
    ui.set_min_width(196.0);
    let icon = if state.show_health_column {
        Icon::Check
    } else {
        Icon::Minus
    };
    let item = button_sized(
        ui,
        "Torrent Health column",
        Some(icon),
        ButtonKind::Ghost,
        true,
        26.0,
        12.0,
        178.0,
    );
    #[cfg(test)]
    ui.ctx().memory_mut(|m| {
        m.data
            .insert_temp(Id::unique("ox_test_column_menu_item_rect"), item.rect);
    });
    if item.clicked() {
        let show = !state.show_health_column;
        state.show_health_column = show;
        actions.push(UiAction::SetHealthColumn(show));
        ui.close();
    }
}

#[derive(Clone, Copy)]
struct Columns {
    name: Rect,
    size: Rect,
    progress: Rect,
    status: Rect,
    health: Option<Rect>,
    seeds: Rect,
    peers: Rect,
    down: Rect,
    up: Rect,
    eta: Rect,
    ratio: Rect,
}

impl Columns {
    fn new(rect: Rect, show_health: bool) -> Self {
        let l = rect.left() + 12.0;
        let r = rect.right() - 12.0;
        let usable = (r - l).max(300.0);
        let gap = 10.0_f32;
        let health_w = if show_health { 58.0_f32 } else { 0.0 };
        let w = [
            76.0_f32,   // size
            116.0,      // progress
            86.0,       // status
            health_w,   // health (optional)
            40.0,       // seeds
            40.0,       // peers
            82.0,       // down
            82.0,       // up
            50.0,       // eta
            46.0,       // ratio
        ];
        let shown = w.iter().filter(|width| **width > 0.0).count();
        let fixed: f32 = w.iter().sum::<f32>() + gap * (shown as f32 + 1.0);
        let name_w = (usable - fixed).max(120.0);
        let name = Rect::from_min_max(
            Pos2::new(l, rect.top()),
            Pos2::new(l + name_w, rect.bottom()),
        );
        let mut x = l + name_w + gap;
        let mut cell = |width: f32| -> Option<Rect> {
            if width <= 0.0 {
                return None;
            }
            let cell =
                Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + width, rect.bottom()));
            x += width + gap;
            Some(cell)
        };
        let size = cell(w[0]);
        let progress = cell(w[1]);
        let status = cell(w[2]);
        let health = cell(w[3]);
        let seeds = cell(w[4]);
        let peers = cell(w[5]);
        let down = cell(w[6]);
        let up = cell(w[7]);
        let eta = cell(w[8]);
        let ratio = cell(w[9]);
        Self {
            name,
            size: size.expect("size column"),
            progress: progress.expect("progress column"),
            status: status.expect("status column"),
            health,
            seeds: seeds.expect("seeds column"),
            peers: peers.expect("peers column"),
            down: down.expect("down column"),
            up: up.expect("up column"),
            eta: eta.expect("eta column"),
            ratio: ratio.expect("ratio column"),
        }
    }
}

fn state_color(state: TorrentStateUi) -> Color32 {
    match state {
        TorrentStateUi::Queued => MUTED,
        TorrentStateUi::Metadata | TorrentStateUi::Initializing => ACCENT,
        TorrentStateUi::Downloading => TEAL,
        TorrentStateUi::Seeding => GREEN,
        TorrentStateUi::Completed => TEXT_SOFT,
        TorrentStateUi::Paused => YELLOW,
        TorrentStateUi::Error => RED,
    }
}

fn progress_color(state: TorrentStateUi) -> Color32 {
    match state {
        TorrentStateUi::Downloading => TEAL,
        TorrentStateUi::Seeding | TorrentStateUi::Completed => GREEN,
        TorrentStateUi::Paused => YELLOW,
        TorrentStateUi::Metadata | TorrentStateUi::Initializing => ACCENT,
        TorrentStateUi::Error => RED,
        TorrentStateUi::Queued => FAINT,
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

fn hash_lower(h: &mut DefaultHasher, text: &str) {
    for ch in text.chars().flat_map(char::to_lowercase) {
        ch.hash(h);
    }
}

/// Fingerprint of every model and state field that can change the filtered
/// and sorted table order. Fields that do not affect the active filter/search
/// or sort are left out, so live speeds do not invalidate a name-sorted cache.
fn table_order_signature(model: &UiModel, state: &TransfersState) -> u64 {
    let mut h = DefaultHasher::new();
    state.status_filter.hash(&mut h);
    state.category_filter.hash(&mut h);
    state.sort_key.hash(&mut h);
    state.sort_asc.hash(&mut h);
    let query = state.search.trim().to_lowercase();
    let searching = !query.is_empty();
    query.hash(&mut h);
    model.torrents.len().hash(&mut h);

    for t in &model.torrents {
        t.id.hash(&mut h);
        // Tie-breaker and search field used by every sort mode.
        t.name.hash(&mut h);
        // Filter and fallback-order fields.
        state_rank(t.state).hash(&mut h);
        t.category.hash(&mut h);
        t.progress.to_bits().hash(&mut h);

        match state.sort_key {
            SortKey::Name => t.name.hash(&mut h),
            SortKey::Size => t.total_bytes.hash(&mut h),
            SortKey::Progress => t.progress.to_bits().hash(&mut h),
            SortKey::Status => state_rank(t.state).hash(&mut h),
            SortKey::Health => {
                t.state.hash(&mut h);
                t.seeds.hash(&mut h);
                t.peers.hash(&mut h);
                for tr in &t.tracker_details {
                    std::mem::discriminant(&tr.status).hash(&mut h);
                    tr.seeds.hash(&mut h);
                }
                for p in &t.peers_detail {
                    p.is_seed.hash(&mut h);
                    p.progress.map(f32::to_bits).hash(&mut h);
                }
            }
            SortKey::Seeds => t.seeds.hash(&mut h),
            SortKey::Peers => t.peers.hash(&mut h),
            SortKey::Down => t.download_bps.hash(&mut h),
            SortKey::Up => t.upload_bps.hash(&mut h),
            SortKey::Eta => t.eta_secs.hash(&mut h),
            SortKey::Ratio => t.ratio.to_bits().hash(&mut h),
        }

        if searching {
            hash_lower(&mut h, &t.name);
            hash_lower(&mut h, &t.info_hash);
            hash_lower(&mut h, &t.label);
            hash_lower(&mut h, t.state.label());
            hash_lower(&mut h, t.category.label());
            for tr in &t.trackers {
                hash_lower(&mut h, tr);
            }
            for f in &t.files {
                hash_lower(&mut h, &f.name);
            }
        }
    }
    h.finish()
}

fn filtered_sorted_indices(model: &UiModel, state: &TransfersState) -> Vec<usize> {
    let query = state.search.trim().to_lowercase();
    let mut list: Vec<usize> = model
        .torrents
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            matches_status(t, state.status_filter) && matches_category(t, state.category_filter)
        })
        .filter(|(_, t)| {
            if query.is_empty() {
                return true;
            }
            t.name.to_lowercase().contains(&query)
                || t.label.to_lowercase().contains(&query)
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
        .map(|(index, _)| index)
        .collect();
    let asc = state.sort_asc;
    let key = state.sort_key;
    list.sort_by(|&ia, &ib| {
        let a = &model.torrents[ia];
        let b = &model.torrents[ib];
        let ord = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.total_bytes.cmp(&b.total_bytes),
            SortKey::Progress => a.progress.total_cmp(&b.progress),
            SortKey::Status => state_rank(a.state).cmp(&state_rank(b.state)),
            SortKey::Health => torrent_health(a).cmp(&torrent_health(b)),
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

#[cfg(test)]
fn filtered_sorted<'a>(model: &'a UiModel, state: &TransfersState) -> Vec<&'a TorrentUi> {
    filtered_sorted_indices(model, state)
        .into_iter()
        .map(|index| &model.torrents[index])
        .collect()
}

/// Return the cached filtered/sorted torrent indices for this frame, rebuilding
/// them only when the table signature changes.
fn filtered_order_indices(model: &UiModel, state: &mut TransfersState) -> Vec<usize> {
    let signature = table_order_signature(model, state);
    let cache_valid = state.order_cache_signature == Some(signature)
        && state
            .order_cache_indices
            .iter()
            .all(|&index| index < model.torrents.len());
    if !cache_valid {
        state.order_cache_indices = filtered_sorted_indices(model, state);
        state.order_cache_signature = Some(signature);
    }
    state.order_cache_indices.clone()
}

fn table_panel(
    ui: &mut Ui,
    rect: Rect,
    model: &UiModel,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
) {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, BG_MAIN);
    let header_h = 30.0;
    let header_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + header_h));
    let rows_rect = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + header_h), rect.max);

    // Header row.
    ui.painter().rect_filled(header_rect, CornerRadius::ZERO, PANEL);
    let cols = Columns::new(header_rect, state.show_health_column);
    paint_table_header(
        ui,
        header_rect,
        &cols,
        state,
        actions,
        model.settings.language,
    );
    let line_y = header_rect.bottom() - 0.5;
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), line_y),
            Pos2::new(rect.right(), line_y),
        ],
        Stroke::new(1.0, BORDER),
    );

    let order_indices = filtered_order_indices(model, state);
    let row_ids: Vec<usize> = order_indices
        .iter()
        .map(|&index| model.torrents[index].id)
        .collect();
    let pending_count = model.pending.len();
    let total_visual_rows = pending_count + order_indices.len();
    let no_rows = total_visual_rows == 0;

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
                .show_rows(ui, TABLE_ROW_HEIGHT, total_visual_rows, |ui, row_range| {
                    ui.set_width(rows_rect.width());
                    for visual_index in row_range {
                        let is_last = visual_index + 1 == total_visual_rows;
                        if visual_index < pending_count {
                            pending_row(
                                ui,
                                rows_rect.width(),
                                &model.pending[visual_index],
                                state,
                                actions,
                                is_last,
                            );
                        } else {
                            let t = &model.torrents
                                [order_indices[visual_index - pending_count]];
                            torrent_row(
                                ui,
                                rows_rect.width(),
                                t,
                                model,
                                state,
                                actions,
                                is_last,
                                &row_ids,
                            );
                        }
                    }
                });
        },
    );
}

fn paint_table_header(
    ui: &mut Ui,
    rect: Rect,
    cols: &Columns,
    state: &mut TransfersState,
    actions: &mut Vec<UiAction>,
    lang: LanguageUi,
) {
    let mut entries: Vec<(&str, Rect, Align2, SortKey)> = vec![
        (tr(lang, "Name"), cols.name, Align2::LEFT_CENTER, SortKey::Name),
        (tr(lang, "Size"), cols.size, Align2::RIGHT_CENTER, SortKey::Size),
        (
            tr(lang, "Progress"),
            cols.progress,
            Align2::LEFT_CENTER,
            SortKey::Progress,
        ),
        (
            tr(lang, "Status"),
            cols.status,
            Align2::LEFT_CENTER,
            SortKey::Status,
        ),
    ];
    if let Some(health) = cols.health {
        entries.push((tr(lang, "Health"), health, Align2::LEFT_CENTER, SortKey::Health));
    }
    entries.extend([
        (tr(lang, "Seeds"), cols.seeds, Align2::RIGHT_CENTER, SortKey::Seeds),
        (tr(lang, "Peers"), cols.peers, Align2::RIGHT_CENTER, SortKey::Peers),
        (
            tr(lang, "Down Speed"),
            cols.down,
            Align2::RIGHT_CENTER,
            SortKey::Down,
        ),
        (
            tr(lang, "Up Speed"),
            cols.up,
            Align2::RIGHT_CENTER,
            SortKey::Up,
        ),
        (tr(lang, "ETA"), cols.eta, Align2::RIGHT_CENTER, SortKey::Eta),
        (tr(lang, "Ratio"), cols.ratio, Align2::RIGHT_CENTER, SortKey::Ratio),
    ]);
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
        #[cfg(test)]
        ui.ctx().memory_mut(|m| {
            m.data
                .insert_temp(Id::unique(("ox_test_col_header_rect", *label)), hit);
        });
        let active = state.sort_key == *key;
        let hovered = resp.hovered();
        let color = if active || hovered { TEXT } else { MUTED };
        let font = f_semi(10.5);
        let label_w = measure(&painter, label, &font);
        let y = rect.center().y;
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
        // Right-click on any header cell opens the column chooser too.
        resp.context_menu(|ui| column_menu(ui, state, actions));
    }
    for r in [
        cols.name,
        cols.size,
        cols.progress,
        cols.status,
        cols.seeds,
        cols.peers,
        cols.down,
        cols.up,
        cols.eta,
    ]
    .into_iter()
    .chain(cols.health)
    {
        let x = r.right() + 5.0;
        painter.line_segment(
            [
                Pos2::new(x, rect.top() + 6.0),
                Pos2::new(x, rect.bottom() - 6.0),
            ],
            Stroke::new(1.0, fade(BORDER, 150)),
        );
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
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(width, TABLE_ROW_HEIGHT), Sense::hover());
    let row_resp = ui.interact(
        rect,
        Id::unique(("ox_pending_row", pending.id)),
        Sense::click(),
    );
    let row_resp = if pending.needs_review {
        row_resp.on_hover_text("Click to review the safety warnings")
    } else {
        row_resp
    };
    let selected = state.selected_pending_id == Some(pending.id);
    let hovered = row_resp.hovered();
    let p = ui.painter().clone();
    if selected {
        p.rect_filled(rect, CornerRadius::ZERO, ROW_SELECTED);
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top()),
                Pos2::new(rect.left() + 2.0, rect.bottom()),
            ),
            CornerRadius::ZERO,
            ROW_SELECTED_EDGE,
        );
    } else if hovered {
        p.rect_filled(rect, CornerRadius::ZERO, ROW_HOVER);
    }
    let needs_review = pending.needs_review;
    let col = if pending.error.is_some() || needs_review {
        RED
    } else {
        ACCENT
    };
    let cy = rect.center().y;
    if pending.error.is_some() || needs_review {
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
                Pos2::new(rect.left(), rect.bottom() - 0.5),
                Pos2::new(rect.right(), rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, fade(BORDER, 100)),
        );
    }

    let mut menu_remove = false;
    let mut menu_review = false;
    row_resp.context_menu(|ui| {
        if needs_review
            && button_sized(
                ui,
                "Review safety",
                Some(Icon::ShieldAlert),
                ButtonKind::Secondary,
                true,
                26.0,
                12.0,
                176.0,
            )
            .clicked()
        {
            menu_review = true;
            ui.close();
        }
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
    } else if menu_review {
        state.review_request = Some(pending.id);
    } else if (row_resp.clicked() || row_resp.secondary_clicked()) && !remove_resp.hovered() {
        clear_torrent_selection(state);
        state.selected_pending_id = Some(pending.id);
        state.last_requested_id = None;
        // A right-click opens the context menu. Only a primary click opens the
        // safety dialog directly; the menu item does that from the menu.
        if needs_review && row_resp.clicked() {
            state.review_request = Some(pending.id);
        }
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
    row_ids: &[usize],
) {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(width, TABLE_ROW_HEIGHT), Sense::hover());
    let resp = ui.interact(rect, Id::unique(("ox_torrent_row", t.id)), Sense::click());
    let selected = is_torrent_selected(state, t.id);
    let hovered = resp.hovered();
    let p = ui.painter().clone();

    if selected {
        p.rect_filled(
            rect,
            CornerRadius::ZERO,
            if hovered { ROW_SELECTED_HOVER } else { ROW_SELECTED },
        );
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left(), rect.top()),
                Pos2::new(rect.left() + 2.0, rect.bottom()),
            ),
            CornerRadius::ZERO,
            ROW_SELECTED_EDGE,
        );
    } else if hovered {
        p.rect_filled(rect, CornerRadius::ZERO, ROW_HOVER);
    }

    let cols = Columns::new(rect, state.show_health_column);
    let cy = rect.center().y;
    let sc = state_color(t.state);

    // Name, with an optional custom label chip on the right of the cell.
    let name_rect = cols.name;
    let name_font = if selected { f_semi(12.0) } else { f_reg(12.0) };
    let mut name_right = name_rect.right() - 4.0;
    if !t.label.trim().is_empty() {
        let chip_font = f_semi(9.5);
        let chip_text = fit_text(&p, t.label.trim(), &chip_font, 96.0);
        let chip_w = (measure(&p, &chip_text, &chip_font) + 12.0).min((name_rect.width() * 0.45).max(24.0));
        let chip_rect = Rect::from_min_size(
            Pos2::new(name_rect.right() - chip_w, cy - 8.0),
            Vec2::new(chip_w, 16.0),
        );
        p.rect_filled(chip_rect, CornerRadius::same(4), PANEL2);
        p.rect_stroke(
            chip_rect,
            CornerRadius::same(4),
            Stroke::new(1.0, BORDER),
            StrokeKind::Inside,
        );
        draw_fit(
            &p,
            chip_rect.shrink2(Vec2::new(5.0, 0.0)),
            Align2::CENTER_CENTER,
            &chip_text,
            chip_font,
            ACCENT,
        );
        name_right = chip_rect.left() - 6.0;
    }
    let fitted_name = fit_text(
        &p,
        &t.name,
        &name_font,
        (name_right - name_rect.left()).max(18.0),
    );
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
        cols.size,
        Align2::RIGHT_CENTER,
        &format_bytes(t.total_bytes),
        f_mono(11.0),
        TEXT_SOFT,
    );

    // Progress
    let prog_rect = cols.progress;
    let pct_text = format!("{:.1}%", (t.progress.clamp(0.0, 1.0) * 100.0));
    let pct_font = f_mono(10.0);
    let pct_w = measure(&p, &pct_text, &pct_font);
    let bar_w = (prog_rect.width() - pct_w - 8.0).max(10.0);
    let bar = Rect::from_min_size(Pos2::new(prog_rect.left(), cy - 3.0), Vec2::new(bar_w, 6.0));
    let bar_color = progress_color(t.state);
    let shown_progress = if matches!(
        t.state,
        TorrentStateUi::Metadata | TorrentStateUi::Initializing
    ) && t.progress <= 0.0
    {
        0.03
    } else {
        t.progress
    };
    table_progress_bar(&p, bar, shown_progress, bar_color);
    p.text(
        Pos2::new(prog_rect.right(), cy),
        Align2::RIGHT_CENTER,
        pct_text,
        pct_font,
        TEXT_SOFT,
    );

    // Status
    let lang = model.settings.language;
    let st_rect = cols.status;
    let st_label = fit_text(
        &p,
        tr(lang, t.state.label()),
        &f_semi(11.5),
        st_rect.width() - 2.0,
    );
    p.text(
        Pos2::new(st_rect.left(), cy),
        Align2::LEFT_CENTER,
        st_label,
        f_semi(11.5),
        sc,
    );

    // Health (optional column)
    if let Some(health_rect) = cols.health {
        let health = assess_health(t);
        draw_fit(
            &p,
            health_rect,
            Align2::LEFT_CENTER,
            health.level.label(),
            f_semi(11.0),
            health.level.color(),
        );
        ui.interact(
            health_rect,
            Id::unique(("ox_torrent_health", t.id)),
            Sense::hover(),
        )
        .on_hover_ui(|ui| {
            ui.label(health_tooltip(t));
        });
    }

    // Seeds / Peers
    let seeds_color = if t.seeds > 0 { TEXT_SOFT } else { FAINT };
    draw_fit(
        &p,
        cols.seeds,
        Align2::RIGHT_CENTER,
        &t.seeds.to_string(),
        f_mono(11.0),
        seeds_color,
    );
    let peers_color = if t.peers > 0 { TEXT_SOFT } else { FAINT };
    draw_fit(
        &p,
        cols.peers,
        Align2::RIGHT_CENTER,
        &t.peers.to_string(),
        f_mono(11.0),
        peers_color,
    );

    // Speeds
    let down_color = if t.download_bps > 0 { TEAL } else { FAINT };
    draw_fit(
        &p,
        cols.down,
        Align2::RIGHT_CENTER,
        &format_speed(t.download_bps),
        f_mono(11.0),
        down_color,
    );
    let up_color = if t.upload_bps > 0 { GREEN } else { FAINT };
    draw_fit(
        &p,
        cols.up,
        Align2::RIGHT_CENTER,
        &format_speed(t.upload_bps),
        f_mono(11.0),
        up_color,
    );

    // ETA
    let eta_text = match t.state {
        TorrentStateUi::Seeding | TorrentStateUi::Completed => "∞".to_owned(),
        TorrentStateUi::Paused | TorrentStateUi::Queued | TorrentStateUi::Error => "—".to_owned(),
        _ => format_eta(t.eta_secs),
    };
    let eta_color = if eta_text == "—" { MUTED } else { TEXT_SOFT };
    draw_fit(
        &p,
        cols.eta,
        Align2::RIGHT_CENTER,
        &eta_text,
        f_mono(11.0),
        eta_color,
    );

    // Ratio
    draw_fit(
        &p,
        cols.ratio,
        Align2::RIGHT_CENTER,
        &format_ratio(t.ratio),
        f_mono(11.0),
        TEXT_SOFT,
    );

    if !is_last {
        p.line_segment(
            [
                Pos2::new(rect.left(), rect.bottom() - 0.5),
                Pos2::new(rect.right(), rect.bottom() - 0.5),
            ],
            Stroke::new(1.0, fade(BORDER, 100)),
        );
    }

    // Context menu. A right-click on a selected row keeps the group.
    if resp.secondary_clicked() {
        apply_row_context_click(state, t.id);
    }
    let targets = selected_torrent_ids(model, state);
    let targets = if targets.contains(&t.id) {
        targets
    } else {
        vec![t.id]
    };
    let resume_targets: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|id| {
            model
                .torrents
                .iter()
                .find(|x| x.id == *id)
                .is_some_and(|x| x.state.can_resume())
        })
        .collect();
    let pause_targets: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|id| {
            model
                .torrents
                .iter()
                .find(|x| x.id == *id)
                .is_some_and(|x| x.state.is_active())
        })
        .collect();
    let mut menu_pause = false;
    let mut menu_resume = false;
    let mut menu_reannounce = false;
    let mut menu_remove = false;
    let mut menu_copy: Option<String> = None;
    let mut menu_folder: Option<String> = None;
    let mut menu_label = false;
    let mut menu_sequential = false;
    let gate_open = model.vpn.gate_open;
    resp.context_menu(|ui| {
        ui.set_min_width(176.0);
        if button_sized(
            ui,
            tr(lang, "Reannounce Trackers"),
            Some(Icon::Refresh),
            ButtonKind::Ghost,
            true,
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_reannounce = true;
            ui.close();
        }
        if !resume_targets.is_empty()
            && button_sized(
                ui,
                tr(lang, "Resume"),
                Some(Icon::Play),
                ButtonKind::Ghost,
                gate_open,
                26.0,
                12.0,
                166.0,
            )
            .clicked()
        {
            menu_resume = true;
            ui.close();
        }
        if !pause_targets.is_empty()
            && button_sized(
                ui,
                tr(lang, "Pause"),
                Some(Icon::Pause),
                ButtonKind::Ghost,
                true,
                26.0,
                12.0,
                166.0,
            )
            .clicked()
        {
            menu_pause = true;
            ui.close();
        }
        if button_sized(
            ui,
            tr(lang, "Remove"),
            Some(Icon::Trash),
            ButtonKind::DangerGhost,
            true,
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_remove = true;
            ui.close();
        }
        if button_sized(
            ui,
            tr(lang, "Copy Info Hash"),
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
            tr(lang, "Open Folder"),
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
        if button_sized(
            ui,
            tr(lang, "Set Label…"),
            Some(Icon::File),
            ButtonKind::Ghost,
            true,
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_label = true;
            ui.close();
        }
        let sequential_label = if t.sequential {
            tr(lang, "Sequential: On")
        } else {
            tr(lang, "Sequential: Off")
        };
        if button_sized(
            ui,
            sequential_label,
            Some(Icon::Check),
            ButtonKind::Ghost,
            true,
            26.0,
            12.0,
            166.0,
        )
        .clicked()
        {
            menu_sequential = true;
            ui.close();
        }
    });

    if menu_pause {
        if pause_targets.len() == 1 {
            actions.push(UiAction::Pause(pause_targets[0]));
        } else if !pause_targets.is_empty() {
            actions.push(UiAction::PauseMany(pause_targets.clone()));
        }
    }
    if menu_resume {
        if resume_targets.len() == 1 {
            actions.push(UiAction::Resume(resume_targets[0]));
        } else if !resume_targets.is_empty() {
            actions.push(UiAction::ResumeMany(resume_targets.clone()));
        }
    }
    if menu_reannounce {
        actions.push(UiAction::ReannounceTrackers {
            ids: targets.clone(),
            tracker: None,
        });
    }
    if menu_remove {
        state.remove_request = Some(remove_request_for(model, &targets));
    }
    if let Some(hash) = menu_copy {
        ui.ctx().copy_text(hash);
    }
    if let Some(path) = menu_folder {
        actions.push(UiAction::OpenPath(path));
    }
    if menu_label {
        let initial = if targets.len() == 1 {
            t.label.clone()
        } else {
            String::new()
        };
        state.label_request = Some((targets.clone(), initial));
    }
    if menu_sequential {
        let all_sequential = targets.iter().all(|id| {
            model
                .torrents
                .iter()
                .find(|x| x.id == *id)
                .is_some_and(|x| x.sequential)
        });
        actions.push(UiAction::SetSequential {
            ids: targets.clone(),
            enabled: !all_sequential,
        });
    }

    let truncated = fitted_name.ends_with('…');
    if resp.clicked() {
        let modifiers = ui.input(|i| i.modifiers);
        apply_row_click(state, row_ids, t.id, modifiers);
    }
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if truncated && resp.hovered() {
        if t.label.trim().is_empty() {
            resp.on_hover_text(format!("{}\n{}", t.name, t.info_hash));
        } else {
            resp.on_hover_text(format!("{}\n[{}]\n{}", t.name, t.label.trim(), t.info_hash));
        }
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
    ui.painter().rect_filled(rect, CornerRadius::ZERO, PANEL);
    let tabs_h = 32.0;

    let selected = state
        .selected_id
        .and_then(|id| model.torrents.iter().find(|t| t.id == id));

    // Tabs header: slate strip with a rust underline on the active tab.
    let header_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + tabs_h));
    ui.painter().rect_filled(header_rect, CornerRadius::ZERO, BG_MAIN);
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.top() + 0.5),
            Pos2::new(rect.right(), rect.top() + 0.5),
        ],
        Stroke::new(1.0, BORDER),
    );
    let mut x = header_rect.left() + 8.0;
    let cy = header_rect.center().y;
    let tab_font = f_semi(11.5);
    for (i, tab) in DetailTab::ALL.iter().enumerate() {
        let mut label = tr(model.settings.language, tab.label()).to_owned();
        if let Some(t) = selected {
            match tab {
                DetailTab::Peers if peer_row_count(t) > 0 => {
                    label = format!("{label} ({})", peer_row_count(t))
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
        let w = measure(ui.painter(), &label, &tab_font) + 24.0;
        let tr = Rect::from_min_size(Pos2::new(x, header_rect.top()), Vec2::new(w, tabs_h));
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
                Pos2::new(tr.left(), header_rect.bottom() - 2.0),
                Vec2::new(tr.width(), 2.0),
            );
            ui.painter()
                .rect_filled(line, CornerRadius::same(0), ACCENT);
        }
        if resp.clicked() {
            state.detail_tab = *tab;
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        x += w + 2.0;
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
            Pos2::new(rect.left(), header_rect.bottom() - 0.5),
            Pos2::new(rect.right(), header_rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, BORDER),
    );

    let content = Rect::from_min_max(
        Pos2::new(rect.left() + 12.0, header_rect.bottom() + 12.0),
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
        DetailTab::General => {
            detail_general(ui, content, t, actions, model.settings.language)
        }
        DetailTab::SpeedGraph => detail_speed_graph(ui, content, model, t),
        DetailTab::Pieces => detail_pieces(ui, content, t),
        DetailTab::Peers => detail_peers(ui, content, t, state),
        DetailTab::Trackers => detail_trackers(ui, content, t, actions),
        DetailTab::Files => detail_files(ui, content, t, actions),
    }
}

fn detail_general(
    ui: &mut Ui,
    rect: Rect,
    t: &TorrentUi,
    actions: &mut Vec<UiAction>,
    lang: LanguageUi,
) {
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
    panel_bg(&p, left, PANEL3, BORDER, 6);
    p.text(
        Pos2::new(left.left() + 14.0, left.top() + 15.0),
        Align2::LEFT_CENTER,
        "TRANSFER",
        f_semi(9.5),
        MUTED,
    );
    let now = now_unix();
    let active_secs = now.saturating_sub(t.added_unix);
    let rows: [(&str, String, Color32); 4] = [
        ("Time Active", format_duration(active_secs), TEXT_SOFT),
        (tr(lang, "Downloaded"), format_bytes(t.downloaded_bytes), TEAL),
        (tr(lang, "Uploaded"), format_bytes(t.uploaded_bytes), GREEN),
        (tr(lang, "Share Ratio"), format_ratio(t.ratio), TEXT),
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
            f_mono(11.5),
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
    panel_bg(&p, right, PANEL3, BORDER, 6);
    p.text(
        Pos2::new(right.left() + 14.0, right.top() + 15.0),
        Align2::LEFT_CENTER,
        "INFORMATION",
        f_semi(9.5),
        MUTED,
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
        tr(lang, "Save Path"),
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
            tr(lang, "Piece Size"),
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
            f_mono(10.5),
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
        let copy_r = Rect::from_min_size(
            Pos2::new(right.right() - 14.0 - 42.0, y - 9.0),
            Vec2::new(42.0, 18.0),
        );
        let copy_resp = ui.interact(
            copy_r,
            ui.scope_id().with("ox_copy_hash_btn"),
            Sense::click(),
        );
        let copy_hovered = copy_resp.hovered();
        p.rect_filled(
            copy_r,
            CornerRadius::same(4),
            if copy_hovered { PANEL2 } else { PANEL },
        );
        p.rect_stroke(
            copy_r,
            CornerRadius::same(4),
            Stroke::new(1.0, if copy_hovered { BORDER_STRONG } else { BORDER }),
            StrokeKind::Inside,
        );
        p.text(
            copy_r.center(),
            Align2::CENTER_CENTER,
            tr(lang, "Copy"),
            f_semi(9.5),
            if copy_hovered { TEXT } else { TEXT_SOFT },
        );
        if copy_resp.clicked() && !t.info_hash.is_empty() {
            ui.ctx().copy_text(t.info_hash.clone());
        }
        if copy_hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let _ = copy_resp.on_hover_text("Copy info hash");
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
            f_mono(10.5),
            ACCENT,
        );
    }
    // Row 3: Sequential download toggle
    let y = y_for(3);
    if y < right.bottom() - 6.0 {
        p.text(
            Pos2::new(right.left() + 14.0, y),
            Align2::LEFT_CENTER,
            tr(lang, "Sequential Download"),
            f_reg(11.5),
            MUTED,
        );
        let toggle_r = Rect::from_min_max(
            Pos2::new(right.left() + 132.0, y - 9.0),
            Pos2::new(right.right() - 14.0, y + 9.0),
        );
        let toggle = ui.interact(
            toggle_r,
            ui.scope_id().with("ox_seq_toggle"),
            Sense::click(),
        );
        if toggle.hovered() {
            p.rect_filled(toggle_r, CornerRadius::same(4), HOVER);
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let value = if t.sequential {
            tr(lang, "Enabled")
        } else {
            tr(lang, "Disabled")
        };
        draw_fit(
            &p,
            toggle_r.shrink2(Vec2::new(4.0, 0.0)),
            Align2::RIGHT_CENTER,
            value,
            f_mono(10.5),
            if t.sequential { TEAL } else { MUTED },
        );
        if toggle.clicked() {
            actions.push(UiAction::SetSequential {
                ids: vec![t.id],
                enabled: !t.sequential,
            });
        }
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
    panel_bg(&p, rect, PANEL3, BORDER, 6);
    p.text(
        Pos2::new(rect.left() + 14.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        "SPEED HISTORY",
        f_semi(9.5),
        MUTED,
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
    p.circle_filled(Pos2::new(up_x - 9.0, ly), 3.0, GREEN);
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
            Stroke::new(1.0, fade(BORDER, 110)),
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
            Stroke::new(1.0, fade(BORDER, 60)),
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
    draw_series(&|s| s.up_bps, GREEN, 24);
    draw_series(&|s| s.down_bps, TEAL, 34);
}

fn detail_pieces(ui: &mut Ui, rect: Rect, t: &TorrentUi) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER, 6);
    let pct = t.progress.clamp(0.0, 1.0) * 100.0;
    p.text(
        Pos2::new(rect.left() + 14.0, rect.top() + 15.0),
        Align2::LEFT_CENTER,
        "PIECE MAP",
        f_semi(9.5),
        MUTED,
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
        let complete = t.progress >= 0.999
        || matches!(t.state, TorrentStateUi::Seeding | TorrentStateUi::Completed);
    let have_color = if complete { GREEN } else { TEAL };

    // Legend at right: Done, Seeding, Active, Missing.
    if !t.pieces.is_empty() {
        let legend_items: [(&str, Color32); 4] = [
            ("Done", TEAL),
            ("Seeding", GREEN),
            ("Active", ACCENT),
            ("Missing", MISSING),
        ];
        let legend_font = f_reg(10.0);
        let sw = 8.0_f32;
        let gap_in = 4.0_f32;
        let gap_out = 12.0_f32;
        let mut total_w = gap_out * (legend_items.len() - 1) as f32;
        for (label, _) in legend_items {
            total_w += sw + gap_in + measure(&p, label, &legend_font);
        }
        let mut lx = rect.right() - 14.0 - total_w;
        let ly = rect.top() + 15.0;
        for (label, color) in legend_items {
            let sq = Rect::from_center_size(Pos2::new(lx + sw * 0.5, ly), Vec2::splat(sw));
            p.rect_filled(sq, CornerRadius::same(2), color);
            lx += sw + gap_in;
            p.text(
                Pos2::new(lx, ly),
                Align2::LEFT_CENTER,
                label,
                legend_font.clone(),
                MUTED,
            );
            lx += measure(&p, label, &legend_font) + gap_out;
        }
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
        let color = match *have {
            0 => MISSING,
            2 => GREEN,
            3 => ACCENT,
            _ => have_color,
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
    done: Rect,
    down: Rect,
    up: Rect,
    downloaded: Rect,
    uploaded: Rect,
    seed: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeerSortKey {
    Address,
    Country,
    Client,
    Done,
    Down,
    Up,
    Downloaded,
    Uploaded,
    Role,
}

/// Default direction when a Peers column becomes the active sort key.
/// Text columns start A to Z; numeric columns start with the largest value.
fn default_peer_sort_asc(key: PeerSortKey) -> bool {
    matches!(
        key,
        PeerSortKey::Address
            | PeerSortKey::Country
            | PeerSortKey::Client
            | PeerSortKey::Role
    )
}

fn compare_ordered<T: Ord>(a: T, b: T, asc: bool) -> std::cmp::Ordering {
    let ord = a.cmp(&b);
    if asc { ord } else { ord.reverse() }
}

fn compare_optional<T, F>(a: Option<T>, b: Option<T>, asc: bool, cmp: F) -> std::cmp::Ordering
where
    F: Fn(&T, &T) -> std::cmp::Ordering,
{
    match (a, b) {
        (Some(a), Some(b)) => {
            let ord = cmp(&a, &b);
            if asc { ord } else { ord.reverse() }
        }
        // Missing values stay last in both directions.
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

enum PeerAddressKey {
    Parsed(std::net::SocketAddr),
    Text(String),
    Missing,
}

fn peer_address_key(address: &str) -> PeerAddressKey {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return PeerAddressKey::Missing;
    }
    match trimmed.parse::<std::net::SocketAddr>() {
        Ok(addr) => PeerAddressKey::Parsed(addr),
        Err(_) => PeerAddressKey::Text(trimmed.to_lowercase()),
    }
}

fn compare_peer_address_keys(
    a: &PeerAddressKey,
    b: &PeerAddressKey,
    asc: bool,
) -> std::cmp::Ordering {
    use PeerAddressKey::*;
    match (a, b) {
        (Parsed(a), Parsed(b)) => compare_ordered(*a, *b, asc),
        // Parsed addresses come first, then text addresses, then missing ones,
        // in both directions.
        (Parsed(_), _) => std::cmp::Ordering::Less,
        (_, Parsed(_)) => std::cmp::Ordering::Greater,
        (Text(a), Text(b)) => compare_ordered(a, b, asc),
        (Text(_), Missing) => std::cmp::Ordering::Less,
        (Missing, Text(_)) => std::cmp::Ordering::Greater,
        (Missing, Missing) => std::cmp::Ordering::Equal,
    }
}

struct PeerSortKeys {
    address: PeerAddressKey,
    country: Option<String>,
    client: Option<String>,
    done: Option<f32>,
    download_bps: u64,
    upload_bps: u64,
    downloaded: u64,
    uploaded: u64,
    role: Option<u8>,
}

impl PeerSortKeys {
    fn new(peer: &PeerUi) -> Self {
        let country = peer.country.as_ref().and_then(|c| {
            let name = c.name.trim();
            let code = c.code.trim();
            let key = if !name.is_empty() {
                name.to_lowercase()
            } else {
                code.to_lowercase()
            };
            (!key.is_empty()).then_some(key)
        });
        let client = peer
            .client
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let done = if peer.is_seed == Some(true) {
            Some(1.0)
        } else {
            peer.progress
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.0, 1.0))
        };
        let role = match peer.is_seed {
            Some(false) => Some(0),
            Some(true) => Some(1),
            None => None,
        };
        Self {
            address: peer_address_key(&peer.address),
            country,
            client,
            done,
            download_bps: peer.download_bps,
            upload_bps: peer.upload_bps,
            downloaded: peer.downloaded,
            uploaded: peer.uploaded,
            role,
        }
    }
}

fn compare_peer_keys(
    a: &PeerSortKeys,
    b: &PeerSortKeys,
    key: PeerSortKey,
    asc: bool,
) -> std::cmp::Ordering {
    match key {
        PeerSortKey::Address => compare_peer_address_keys(&a.address, &b.address, asc),
        PeerSortKey::Country => {
            compare_optional(a.country.as_deref(), b.country.as_deref(), asc, |a, b| {
                a.cmp(b)
            })
        }
        PeerSortKey::Client => {
            compare_optional(a.client.as_deref(), b.client.as_deref(), asc, |a, b| a.cmp(b))
        }
        PeerSortKey::Done => compare_optional(a.done, b.done, asc, |a, b| a.total_cmp(b)),
        PeerSortKey::Down => compare_ordered(a.download_bps, b.download_bps, asc),
        PeerSortKey::Up => compare_ordered(a.upload_bps, b.upload_bps, asc),
        PeerSortKey::Downloaded => compare_ordered(a.downloaded, b.downloaded, asc),
        PeerSortKey::Uploaded => compare_ordered(a.uploaded, b.uploaded, asc),
        PeerSortKey::Role => compare_optional(a.role, b.role, asc, |a, b| a.cmp(b)),
    }
}

/// Build the Peers-tab row order. The own row is always first; remote rows
/// follow in the engine order when no sort is active, or by the selected
/// column with the peer address as a stable tie-breaker.
fn ordered_peer_rows<'a>(
    t: &'a TorrentUi,
    sort: Option<PeerSortKey>,
    asc: bool,
) -> Vec<(&'a PeerUi, bool)> {
    let mut rows = Vec::with_capacity(peer_row_count(t));
    if let Some(peer) = &t.self_peer {
        rows.push((peer, true));
    }
    if let Some(key) = sort {
        let mut order: Vec<(usize, PeerSortKeys)> = t
            .peers_detail
            .iter()
            .enumerate()
            .map(|(i, peer)| (i, PeerSortKeys::new(peer)))
            .collect();
        order.sort_by(|(ia, a), (ib, b)| {
            compare_peer_keys(a, b, key, asc)
                .then_with(|| compare_peer_address_keys(&a.address, &b.address, true))
                .then_with(|| ia.cmp(ib))
        });
        rows.extend(order.into_iter().map(|(i, _)| (&t.peers_detail[i], false)));
    } else {
        rows.extend(t.peers_detail.iter().map(|peer| (peer, false)));
    }
    rows
}

fn peer_row_count(t: &TorrentUi) -> usize {
    t.peers_detail.len() + usize::from(t.self_peer.is_some())
}

/// Format a peer's completion for the `% DONE` column. Seeds show `100%`.
/// Unknown or non-finite values show an em dash. Partial peers show one
/// decimal place and never round up to `100%`; only an exact 100% or a seed
/// shows `100%`.
fn format_peer_done(progress: Option<f32>, is_seed: Option<bool>) -> String {
    if is_seed == Some(true) {
        return "100%".to_owned();
    }
    let Some(progress) = progress.filter(|value| value.is_finite()) else {
        return "—".to_owned();
    };
    let progress = progress.clamp(0.0, 1.0);
    if progress >= 1.0 {
        "100%".to_owned()
    } else {
        format!("{:.1}%", (progress * 100.0).min(99.9))
    }
}

impl PeerCols {
    fn new(rect: Rect) -> Self {
        let l = rect.left();
        let w = rect.width().max(320.0);
        let widths = [0.195, 0.155, 0.14, 0.075, 0.08, 0.08, 0.085, 0.085, 0.105];
        let mut x = l;
        let mut rects = [Rect::NOTHING; 9];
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
            done: rects[3],
            down: rects[4],
            up: rects[5],
            downloaded: rects[6],
            uploaded: rects[7],
            seed: rects[8],
        }
    }
}

fn detail_peers(ui: &mut Ui, rect: Rect, t: &TorrentUi, state: &mut TransfersState) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER, 6);
    let inner = rect.shrink2(Vec2::new(14.0, 8.0));
    let header_h = 18.0;
    let header_rect = Rect::from_min_max(
        inner.min,
        Pos2::new(inner.right(), inner.top() + header_h),
    );
    let cols = PeerCols::new(header_rect);
    let hf = f_mono(9.0);
    let entries: [(&str, Rect, Align2, PeerSortKey, f32); 9] = [
        ("ADDRESS", cols.address, Align2::LEFT_CENTER, PeerSortKey::Address, 0.0),
        ("COUNTRY", cols.country, Align2::LEFT_CENTER, PeerSortKey::Country, 0.0),
        ("CLIENT", cols.client, Align2::LEFT_CENTER, PeerSortKey::Client, 0.0),
        ("% DONE", cols.done, Align2::RIGHT_CENTER, PeerSortKey::Done, 8.0),
        ("DOWN", cols.down, Align2::RIGHT_CENTER, PeerSortKey::Down, 8.0),
        ("UP", cols.up, Align2::RIGHT_CENTER, PeerSortKey::Up, 8.0),
        ("DOWNLOADED", cols.downloaded, Align2::RIGHT_CENTER, PeerSortKey::Downloaded, 8.0),
        ("UPLOADED", cols.uploaded, Align2::RIGHT_CENTER, PeerSortKey::Uploaded, 8.0),
        ("ROLE", cols.seed, Align2::RIGHT_CENTER, PeerSortKey::Role, 0.0),
    ];
    for (i, (label, cell, align, key, right_inset)) in entries.iter().enumerate() {
        let hit = Rect::from_min_max(
            Pos2::new(cell.left(), inner.top()),
            Pos2::new(cell.right(), inner.top() + header_h),
        );
        let resp = ui.interact(
            hit,
            ui.scope_id().with(("ox_peer_col_header", i)),
            Sense::click(),
        );
        #[cfg(test)]
        ui.ctx().memory_mut(|m| {
            m.data
                .insert_temp(Id::unique(("ox_test_peer_header_rect", *label)), hit);
        });
        let active = state.peer_sort == Some(*key);
        let hovered = resp.hovered();
        let color = if active || hovered { TEXT } else { MUTED };
        let label_w = measure(&p, label, &hf);
        let left_aligned = *align == Align2::LEFT_CENTER;
        let text_pos = if left_aligned {
            Pos2::new(cell.left(), cell.center().y)
        } else {
            Pos2::new(cell.right() - *right_inset, cell.center().y)
        };
        p.text(text_pos, *align, *label, hf.clone(), color);
        let arrow_cx = if left_aligned {
            cell.left() + label_w + 7.0
        } else {
            cell.right() - *right_inset - label_w - 7.0
        };
        if active {
            let c = Pos2::new(arrow_cx, cell.center().y);
            let pts = if state.peer_sort_asc {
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
            p.add(Shape::convex_polygon(pts, ACCENT, Stroke::NONE));
        }
        if resp.clicked() {
            if state.peer_sort == Some(*key) {
                state.peer_sort_asc = !state.peer_sort_asc;
            } else {
                state.peer_sort = Some(*key);
                state.peer_sort_asc = default_peer_sort_asc(*key);
            }
            ui.ctx().request_repaint();
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
    p.line_segment(
        [
            Pos2::new(inner.left(), inner.top() + header_h + 0.5),
            Pos2::new(inner.right(), inner.top() + header_h + 0.5),
        ],
        Stroke::new(1.0, fade(BORDER, 150)),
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
    if peer_row_count(t) == 0 {
        p.text(
            list_rect.center(),
            Align2::CENTER_CENTER,
            "No connected peers yet — they appear once trackers or DHT find them.",
            f_reg(11.5),
            FAINT,
        );
        return;
    }
    let ctx = ui.ctx().clone();
    let ordered = ordered_peer_rows(t, state.peer_sort, state.peer_sort_asc);
    let flags = &mut state.flags;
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
                    for (peer, is_self) in ordered {
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(list_rect.width(), row_h),
                            Sense::hover(),
                        );
                        let pr = ui.painter();
                        if is_self {
                            pr.rect_filled(
                                row.shrink2(Vec2::new(0.0, 1.0)),
                                CornerRadius::same(4),
                                fade(TEAL_SOFT, 170),
                            );
                        }
                        let cols = PeerCols::new(row);
                        paint_peer_row(pr, &cols, row, peer, is_self, &ctx, flags);
                    }
                    ui.add_space(2.0);
                });
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_peer_row(
    pr: &egui::Painter,
    cols: &PeerCols,
    row: Rect,
    peer: &PeerUi,
    is_self: bool,
    ctx: &egui::Context,
    flags: &mut FlagCache,
) {
    let cy = row.center().y;
    draw_fit(
        pr,
        cols.address,
        Align2::LEFT_CENTER,
        &peer.address,
        f_mono(10.5),
        if is_self { ACCENT } else { TEXT_SOFT },
    );
    paint_peer_country(pr, cols.country, peer, ctx, flags);
    draw_fit(
        pr,
        cols.client,
        Align2::LEFT_CENTER,
        peer.client.as_deref().unwrap_or("—"),
        f_reg(11.0),
        if is_self { TEXT_SOFT } else { MUTED },
    );
    let done = format_peer_done(peer.progress, peer.is_seed);
    let complete = peer.is_seed == Some(true)
        || peer
            .progress
            .is_some_and(|value| value.is_finite() && value.clamp(0.0, 1.0) >= 1.0);
    let done_color = match peer.progress.filter(|value| value.is_finite()) {
        Some(_) if complete => GREEN,
        Some(_) if is_self => ACCENT,
        Some(_) => TEXT_SOFT,
        None if complete => GREEN,
        None => FAINT,
    };
    draw_fit(
        pr,
        Rect::from_min_max(
            Pos2::new(cols.done.left(), row.top()),
            Pos2::new(cols.done.right() - 8.0, row.bottom()),
        ),
        Align2::RIGHT_CENTER,
        &done,
        f_semi(10.5),
        done_color,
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
    let (role, role_color) = if is_self {
        ("You", ACCENT)
    } else {
        match peer.is_seed {
            Some(true) => ("Seed", GREEN),
            Some(false) => ("Peer", TEXT_SOFT),
            None => ("—", FAINT),
        }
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
        Stroke::new(1.0, fade(BORDER, 90)),
    );
}

#[cfg(test)]
mod peer_tests {
    use super::*;

    fn peer(
        address: &str,
        country: Option<(&str, &str)>,
        client: Option<&str>,
        progress: Option<f32>,
        is_seed: Option<bool>,
        download_bps: u64,
        upload_bps: u64,
        downloaded: u64,
        uploaded: u64,
    ) -> PeerUi {
        PeerUi {
            address: address.to_owned(),
            client: client.map(str::to_owned),
            country: country.map(|(code, name)| PeerCountryUi {
                code: code.to_owned(),
                name: name.to_owned(),
            }),
            download_bps,
            upload_bps,
            downloaded,
            uploaded,
            progress,
            is_seed,
        }
    }

    fn sort_torrent() -> TorrentUi {
        TorrentUi {
            id: 7,
            self_peer: Some(peer(
                "73.187.11.109:51416",
                Some(("US", "United States")),
                Some("OxidBit 0.3.0"),
                Some(0.4),
                None,
                128_000,
                0,
                500_000,
                0,
            )),
            peers_detail: vec![
                // A
                peer(
                    "198.51.100.10:6881",
                    Some(("US", "United States")),
                    Some("qBittorrent"),
                    Some(0.5),
                    Some(false),
                    100,
                    50,
                    400,
                    300,
                ),
                // B
                peer(
                    "203.0.113.2:51413",
                    Some(("CA", "Canada")),
                    Some("Transmission"),
                    Some(1.0),
                    Some(true),
                    300,
                    100,
                    200,
                    500,
                ),
                // C: unknown country, client, completion and role.
                peer(
                    "192.0.2.9:6881",
                    None,
                    None,
                    None,
                    None,
                    0,
                    0,
                    0,
                    0,
                ),
                // D
                peer(
                    "10.0.0.5:1234",
                    Some(("BR", "Brazil")),
                    Some("OxidBit"),
                    Some(0.25),
                    Some(false),
                    200,
                    400,
                    900,
                    100,
                ),
            ],
            ..Default::default()
        }
    }

    fn sorted_addresses(t: &TorrentUi, key: PeerSortKey, asc: bool) -> Vec<String> {
        let rows = ordered_peer_rows(t, Some(key), asc);
        assert!(rows[0].1, "the own row must be first");
        assert_eq!(rows[0].0.address, "73.187.11.109:51416");
        assert!(rows[1..].iter().all(|(_, is_self)| !*is_self));
        rows[1..]
            .iter()
            .map(|(peer, _)| peer.address.clone())
            .collect()
    }

    #[test]
    fn peer_sort_orders_every_column_and_keeps_own_row_first() {
        use PeerSortKey::*;
        let t = sort_torrent();
        let a = "198.51.100.10:6881";
        let b = "203.0.113.2:51413";
        let c = "192.0.2.9:6881";
        let d = "10.0.0.5:1234";

        // No active sort keeps the engine's order, with the own row first.
        let rows = ordered_peer_rows(&t, None, true);
        assert!(rows[0].1);
        assert_eq!(rows[0].0.address, "73.187.11.109:51416");
        assert_eq!(
            rows[1..]
                .iter()
                .map(|(p, _)| p.address.as_str())
                .collect::<Vec<_>>(),
            vec![a, b, c, d]
        );

        assert_eq!(sorted_addresses(&t, Address, true), vec![d, c, a, b]);
        assert_eq!(sorted_addresses(&t, Address, false), vec![b, a, c, d]);
        // Unknown country, client, completion and role stay last in both directions.
        assert_eq!(sorted_addresses(&t, Country, true), vec![d, b, a, c]);
        assert_eq!(sorted_addresses(&t, Country, false), vec![a, b, d, c]);
        assert_eq!(sorted_addresses(&t, Client, true), vec![d, a, b, c]);
        assert_eq!(sorted_addresses(&t, Client, false), vec![b, a, d, c]);
        assert_eq!(sorted_addresses(&t, Done, true), vec![d, a, b, c]);
        assert_eq!(sorted_addresses(&t, Done, false), vec![b, a, d, c]);
        assert_eq!(sorted_addresses(&t, Down, true), vec![c, a, d, b]);
        assert_eq!(sorted_addresses(&t, Down, false), vec![b, d, a, c]);
        assert_eq!(sorted_addresses(&t, Up, true), vec![c, a, b, d]);
        assert_eq!(sorted_addresses(&t, Up, false), vec![d, b, a, c]);
        assert_eq!(sorted_addresses(&t, Downloaded, true), vec![c, b, a, d]);
        assert_eq!(sorted_addresses(&t, Downloaded, false), vec![d, a, b, c]);
        assert_eq!(sorted_addresses(&t, Uploaded, true), vec![c, d, a, b]);
        assert_eq!(sorted_addresses(&t, Uploaded, false), vec![b, a, d, c]);
        assert_eq!(sorted_addresses(&t, Role, true), vec![d, a, b, c]);
        assert_eq!(sorted_addresses(&t, Role, false), vec![b, d, a, c]);

        assert!(default_peer_sort_asc(Address));
        assert!(default_peer_sort_asc(Country));
        assert!(default_peer_sort_asc(Client));
        assert!(default_peer_sort_asc(Role));
        assert!(!default_peer_sort_asc(Done));
        assert!(!default_peer_sort_asc(Down));
        assert!(!default_peer_sort_asc(Up));
        assert!(!default_peer_sort_asc(Downloaded));
        assert!(!default_peer_sort_asc(Uploaded));
    }

    #[test]
    fn peer_sort_address_fallbacks_and_numeric_ties() {
        let mut t = TorrentUi {
            id: 8,
            self_peer: Some(peer(
                "73.187.11.109:51416",
                None,
                None,
                None,
                None,
                0,
                0,
                0,
                0,
            )),
            ..Default::default()
        };
        let empty = peer("", None, None, None, None, 0, 0, 0, 0);
        let text = peer("not-an-address", None, None, None, None, 0, 0, 0, 0);
        let v4_low = peer("192.0.2.5:6881", None, None, None, None, 100, 0, 0, 0);
        let v4_high = peer("198.51.100.1:6881", None, None, None, None, 200, 0, 0, 0);
        let v6 = peer("[2001:db8::1]:6881", None, None, None, None, 200, 0, 0, 0);
        t.peers_detail = vec![empty, text, v4_low, v4_high, v6];

        // Parsed addresses sort numerically (IPv4 before IPv6), then text
        // addresses, then empty ones, in both directions.
        let rows = ordered_peer_rows(&t, Some(PeerSortKey::Address), true);
        assert!(rows[0].1);
        assert_eq!(
            rows[1..]
                .iter()
                .map(|(p, _)| p.address.as_str())
                .collect::<Vec<_>>(),
            vec![
                "192.0.2.5:6881",
                "198.51.100.1:6881",
                "[2001:db8::1]:6881",
                "not-an-address",
                ""
            ]
        );
        let rows = ordered_peer_rows(&t, Some(PeerSortKey::Address), false);
        assert!(rows[0].1);
        assert_eq!(
            rows[1..]
                .iter()
                .map(|(p, _)| p.address.as_str())
                .collect::<Vec<_>>(),
            vec![
                "[2001:db8::1]:6881",
                "198.51.100.1:6881",
                "192.0.2.5:6881",
                "not-an-address",
                ""
            ]
        );

        // Equal DOWN values fall back to ascending address in both directions.
        let rows = ordered_peer_rows(&t, Some(PeerSortKey::Down), true);
        assert!(rows[0].1);
        assert_eq!(
            rows[1..]
                .iter()
                .map(|(p, _)| p.address.as_str())
                .collect::<Vec<_>>(),
            vec![
                "not-an-address",
                "",
                "192.0.2.5:6881",
                "198.51.100.1:6881",
                "[2001:db8::1]:6881"
            ]
        );
        let rows = ordered_peer_rows(&t, Some(PeerSortKey::Down), false);
        assert!(rows[0].1);
        assert_eq!(
            rows[1..]
                .iter()
                .map(|(p, _)| p.address.as_str())
                .collect::<Vec<_>>(),
            vec![
                "198.51.100.1:6881",
                "[2001:db8::1]:6881",
                "192.0.2.5:6881",
                "not-an-address",
                ""
            ]
        );
    }

    fn run_peer_frame(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        events: Vec<egui::Event>,
    ) {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 520.0));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let output = ctx.run_pass(raw, |ctx| {
            let mut ui = Ui::new(
                ctx.clone(),
                Id::unique("ox_peer_sort_test"),
                UiBuilder::new()
                    .max_rect(screen)
                    .layout(Layout::top_down(Align::Min)),
            );
            detail_panel(&mut ui, screen, model, state, &mut actions);
        });
        output.drop_without_applying_deltas();
    }

    fn click_peer_header(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        label: &str,
    ) {
        let rect = ctx
            .memory(|m| {
                m.data
                    .get_temp::<Rect>(Id::unique(("ox_test_peer_header_rect", label)))
            })
            .unwrap_or_else(|| panic!("missing peer header {label}"));
        let pos = rect.center();
        let modifiers = egui::Modifiers::default();
        run_peer_frame(
            ctx,
            model,
            state,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers,
                },
            ],
        );
        run_peer_frame(
            ctx,
            model,
            state,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers,
            }],
        );
    }

    #[test]
    fn clicking_peer_headers_sorts_and_toggles_direction() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = UiModel {
            torrents: vec![sort_torrent()],
            ..Default::default()
        };
        let mut state = TransfersState {
            selected_id: Some(7),
            detail_tab: DetailTab::Peers,
            ..Default::default()
        };
        run_peer_frame(&ctx, &model, &mut state, Vec::new());
        let headers = [
            ("ADDRESS", PeerSortKey::Address, true),
            ("COUNTRY", PeerSortKey::Country, true),
            ("CLIENT", PeerSortKey::Client, true),
            ("% DONE", PeerSortKey::Done, false),
            ("DOWN", PeerSortKey::Down, false),
            ("UP", PeerSortKey::Up, false),
            ("DOWNLOADED", PeerSortKey::Downloaded, false),
            ("UPLOADED", PeerSortKey::Uploaded, false),
            ("ROLE", PeerSortKey::Role, true),
        ];
        for (label, key, default_asc) in headers {
            click_peer_header(&ctx, &model, &mut state, label);
            assert_eq!(state.peer_sort, Some(key), "clicking {label}");
            assert_eq!(state.peer_sort_asc, default_asc, "first click on {label}");
            click_peer_header(&ctx, &model, &mut state, label);
            assert_eq!(state.peer_sort, Some(key), "second click on {label}");
            assert_eq!(
                state.peer_sort_asc, !default_asc,
                "second click toggles {label}"
            );
        }
    }


    #[test]
    fn formats_peer_done_percentages() {
        assert_eq!(format_peer_done(Some(1.0), Some(true)), "100%");
        assert_eq!(format_peer_done(Some(0.5), Some(true)), "100%");
        assert_eq!(format_peer_done(Some(1.0), Some(false)), "100%");
        assert_eq!(format_peer_done(Some(1.5), None), "100%");
        // A partial peer never rounds up to 100%, even close to the end.
        assert_eq!(format_peer_done(Some(0.9995), Some(false)), "99.9%");
        assert_eq!(format_peer_done(Some(0.9995), None), "99.9%");
        assert_eq!(format_peer_done(Some(0.9994), Some(false)), "99.9%");
        assert_eq!(format_peer_done(Some(0.42), Some(false)), "42.0%");
        assert_eq!(format_peer_done(Some(0.0), Some(false)), "0.0%");
        assert_eq!(format_peer_done(Some(-0.5), None), "0.0%");
        assert_eq!(format_peer_done(None, None), "—");
        assert_eq!(format_peer_done(None, Some(false)), "—");
        assert_eq!(format_peer_done(Some(f32::NAN), None), "—");
        assert_eq!(format_peer_done(Some(f32::INFINITY), None), "—");
    }

    #[test]
    fn peer_columns_fill_the_row_width() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 24.0));
        let cols = super::PeerCols::new(rect);
        assert!((cols.address.left() - 0.0).abs() < 0.01);
        assert!((cols.seed.right() - 900.0).abs() < 0.01);
        assert!(cols.address.left() < cols.country.left());
        assert!(cols.country.left() < cols.client.left());
        assert!(cols.client.left() < cols.done.left());
        assert!(cols.done.left() < cols.down.left());
        assert!(cols.down.left() < cols.up.left());
        assert!(cols.up.left() < cols.downloaded.left());
        assert!(cols.downloaded.left() < cols.uploaded.left());
        assert!(cols.uploaded.left() < cols.seed.left());
        assert!(cols.done.width() >= 60.0);
    }
}

fn paint_peer_country(
    pr: &egui::Painter,
    rect: Rect,
    peer: &PeerUi,
    ctx: &egui::Context,
    flags: &mut FlagCache,
) {
    let Some(country) = peer.country.as_ref() else {
        draw_fit(pr, rect, Align2::LEFT_CENTER, "—", f_reg(11.0), FAINT);
        return;
    };
    let code = country.code.trim().to_ascii_lowercase();
    let name = country.name.trim();
    let code_ok = code.len() == 2 && code.chars().all(|ch| ch.is_ascii_alphabetic());
    let flag = if code_ok {
        flags.texture(ctx, &code)
    } else {
        None
    };
    let display_name = if !name.is_empty() {
        name
    } else if code_ok {
        code.as_str()
    } else {
        ""
    };
    if display_name.is_empty() && flag.is_none() {
        draw_fit(pr, rect, Align2::LEFT_CENTER, "—", f_reg(11.0), FAINT);
        return;
    }
    let name_left = if let Some((tex_id, aspect)) = flag {
        let max_w = 20.0_f32;
        let max_h = 13.0_f32;
        let (fw, fh) = if aspect >= max_w / max_h {
            (max_w, (max_w / aspect).max(8.0))
        } else {
            ((max_h * aspect).max(10.0), max_h)
        };
        let flag_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.center().y - fh * 0.5),
            Vec2::new(fw, fh),
        );
        pr.image(
            tex_id,
            flag_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        pr.rect_stroke(
            flag_rect,
            CornerRadius::same(2),
            Stroke::new(1.0, fade(BORDER_STRONG, 180)),
            StrokeKind::Inside,
        );
        flag_rect.right() + 6.0
    } else {
        rect.left()
    };
    if !display_name.is_empty() {
        let name_rect = Rect::from_min_max(
            Pos2::new(name_left, rect.top()),
            Pos2::new(rect.right() - 4.0, rect.bottom()),
        );
        draw_fit(
            pr,
            name_rect,
            Align2::LEFT_CENTER,
            display_name,
            f_reg(11.0),
            if flag.is_some() { TEXT_SOFT } else { MUTED },
        );
    }
}

const TRACKER_STATUS_W: f32 = 84.0;
const TRACKER_SEEDS_W: f32 = 46.0;
const TRACKER_PEERS_W: f32 = 46.0;
const TRACKER_SUPPLIED_W: f32 = 66.0;
const TRACKER_NEXT_W: f32 = 76.0;
const TRACKER_COPY_W: f32 = 24.0;
const TRACKER_COL_GAP: f32 = 8.0;

#[derive(Clone, Copy)]
struct TrackerCols {
    url: Rect,
    status: Rect,
    seeds: Rect,
    peers: Rect,
    supplied: Rect,
    next: Rect,
    copy: Rect,
}

impl TrackerCols {
    fn new(rect: Rect) -> Self {
        let top = rect.top();
        let bottom = rect.bottom();
        let mut x = rect.right();
        let mut take = |width: f32| {
            x -= width;
            let r = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + width, bottom));
            x -= TRACKER_COL_GAP;
            r
        };
        let copy = take(TRACKER_COPY_W);
        let next = take(TRACKER_NEXT_W);
        let supplied = take(TRACKER_SUPPLIED_W);
        let peers = take(TRACKER_PEERS_W);
        let seeds = take(TRACKER_SEEDS_W);
        let status = take(TRACKER_STATUS_W);
        let url_left = rect.left() + 16.0;
        let url_right = (status.left() - 4.0).max(url_left + 24.0);
        let url = Rect::from_min_max(Pos2::new(url_left, top), Pos2::new(url_right, bottom));
        Self {
            url,
            status,
            seeds,
            peers,
            supplied,
            next,
            copy,
        }
    }
}

pub(crate) fn tracker_status_label(status: TrackerStatusUi) -> &'static str {
    match status {
        TrackerStatusUi::Idle => "Waiting",
        TrackerStatusUi::Announcing => "Checking…",
        TrackerStatusUi::Working => "Working",
        TrackerStatusUi::Error => "Error",
    }
}

pub(crate) fn tracker_status_color(status: TrackerStatusUi) -> Color32 {
    match status {
        TrackerStatusUi::Idle => FAINT,
        TrackerStatusUi::Announcing => YELLOW,
        TrackerStatusUi::Working => GREEN,
        TrackerStatusUi::Error => RED,
    }
}

pub(crate) fn format_tracker_count(value: Option<u32>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "—".to_owned(),
    }
}

pub(crate) fn tracker_count_color(value: Option<u32>, accent: Color32) -> Color32 {
    match value {
        Some(value) if value > 0 => accent,
        Some(_) => MUTED,
        None => FAINT,
    }
}

/// Countdown text for the next automatic tracker announce or retry.
pub(crate) fn format_tracker_next(now_unix: u64, next_unix: Option<u64>) -> String {
    let Some(next) = next_unix else {
        return "—".to_owned();
    };
    if next <= now_unix {
        return "now".to_owned();
    }
    let secs = next - now_unix;
    if secs < 60 {
        format!("in {secs}s")
    } else if secs < 3_600 {
        format!("in {}m", secs / 60)
    } else if secs < 86_400 {
        let hours = secs / 3_600;
        let mins = (secs % 3_600) / 60;
        if mins > 0 {
            format!("in {hours}h {mins}m")
        } else {
            format!("in {hours}h")
        }
    } else {
        format!("in {}d", secs / 86_400)
    }
}

pub(crate) fn tracker_next_color(now_unix: u64, next_unix: Option<u64>) -> Color32 {
    match next_unix {
        Some(next) if next <= now_unix => YELLOW,
        Some(_) => TEXT_SOFT,
        None => FAINT,
    }
}

fn draw_tracker_header(pr: &egui::Painter, rect: Rect) {
    let cols = TrackerCols::new(rect);
    let hf = f_mono(9.0);
    draw_fit(pr, cols.url, Align2::LEFT_CENTER, "TRACKER", hf.clone(), MUTED);
    draw_fit(
        pr,
        Rect::from_min_max(Pos2::new(cols.status.left() + 11.0, rect.top()), cols.status.max),
        Align2::LEFT_CENTER,
        "STATUS",
        hf.clone(),
        MUTED,
    );
    draw_fit(pr, cols.seeds, Align2::RIGHT_CENTER, "SEEDS", hf.clone(), MUTED);
    draw_fit(pr, cols.peers, Align2::RIGHT_CENTER, "PEERS", hf.clone(), MUTED);
    draw_fit(pr, cols.supplied, Align2::RIGHT_CENTER, "SUPPLIED", hf.clone(), MUTED);
    draw_fit(pr, cols.next, Align2::RIGHT_CENTER, "NEXT", hf, MUTED);
}

fn detail_trackers(ui: &mut Ui, rect: Rect, t: &TorrentUi, actions: &mut Vec<UiAction>) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER, 6);
    let inner = rect.shrink2(Vec2::new(14.0, 8.0));
    let title_y = inner.top() + 8.0;
    p.text(
        Pos2::new(inner.left(), title_y),
        Align2::LEFT_CENTER,
        "TRACKER LIST",
        f_semi(9.5),
        MUTED,
    );

    // Header action: ask every tracker for an immediate announce.
    let btn_font = f_semi(9.5);
    let btn_text = "Reannounce All";
    let btn_w = 10.0 + 11.0 + 4.0 + measure(&p, btn_text, &btn_font) + 10.0;
    let btn_rect = Rect::from_min_size(
        Pos2::new(inner.right() - btn_w, title_y - 10.0),
        Vec2::new(btn_w, 20.0),
    );
    let btn_resp = ui.interact(
        btn_rect,
        Id::unique(("ox_tr_reannounce_all", t.id)),
        Sense::click(),
    );
    let btn_hovered = btn_resp.hovered();
    let pr = ui.painter().clone();
    pr.rect_filled(
        btn_rect,
        CornerRadius::same(5),
        if btn_hovered { ACCENT_SOFT } else { PANEL },
    );
    pr.rect_stroke(
        btn_rect,
        CornerRadius::same(5),
        Stroke::new(1.0, if btn_hovered { ACCENT_BORDER } else { BORDER }),
        StrokeKind::Inside,
    );
    paint_icon(
        &pr,
        Rect::from_center_size(
            Pos2::new(btn_rect.left() + 15.5, btn_rect.center().y),
            Vec2::splat(11.0),
        ),
        Icon::Refresh,
        if btn_hovered { ACCENT } else { MUTED },
    );
    pr.text(
        Pos2::new(btn_rect.left() + 25.0, btn_rect.center().y),
        Align2::LEFT_CENTER,
        btn_text,
        btn_font,
        if btn_hovered { TEXT } else { TEXT_SOFT },
    );
    if btn_resp.clicked() {
        actions.push(UiAction::ReannounceTrackers {
            ids: vec![t.id],
            tracker: None,
        });
    }
    if btn_hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let _ = btn_resp.on_hover_text("Reannounce all trackers for this torrent now");

    let hint_left = inner.left() + measure(&p, "TRACKER LIST", &f_semi(9.5)) + 14.0;
    let hint_right = btn_rect.left() - 10.0;
    if hint_right - hint_left > 80.0 {
        let hint_rect = Rect::from_min_max(
            Pos2::new(hint_left, title_y - 8.0),
            Pos2::new(hint_right, title_y + 8.0),
        );
        draw_fit(
            &p,
            hint_rect,
            Align2::LEFT_CENTER,
            "Auto timer · right-click a tracker to reannounce",
            f_reg(10.0),
            FAINT,
        );
    }

    let fallback: Vec<TrackerUi> = if t.tracker_details.is_empty() {
        t.trackers
            .iter()
            .map(|url| TrackerUi {
                url: url.clone(),
                ..Default::default()
            })
            .collect()
    } else {
        Vec::new()
    };
    let rows: &[TrackerUi] = if t.tracker_details.is_empty() {
        &fallback
    } else {
        &t.tracker_details
    };

    let table_top = inner.top() + 24.0;
    if rows.is_empty() {
        p.text(
            Rect::from_min_max(Pos2::new(inner.left(), table_top), inner.max).center(),
            Align2::CENTER_CENTER,
            "No trackers on this torrent yet. Enable GitHub lists in Trackers.",
            f_reg(11.5),
            FAINT,
        );
        return;
    }

    let header_rect = Rect::from_min_max(
        Pos2::new(inner.left(), table_top),
        Pos2::new(inner.right(), table_top + 18.0),
    );
    draw_tracker_header(&p, header_rect);
    p.line_segment(
        [
            Pos2::new(inner.left(), header_rect.bottom() + 0.5),
            Pos2::new(inner.right(), header_rect.bottom() + 0.5),
        ],
        Stroke::new(1.0, fade(BORDER, 150)),
    );
    let list = Rect::from_min_max(
        Pos2::new(inner.left(), header_rect.bottom() + 2.0),
        inner.max,
    );
    let now = now_unix();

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
                    for row in rows {
                        let error = row
                            .last_error
                            .as_deref()
                            .map(str::trim)
                            .filter(|e| !e.is_empty());
                        let has_error = row.status == TrackerStatusUi::Error && error.is_some();
                        let row_h = if has_error { 36.0 } else { 26.0 };
                        let (row_rect, _) = ui.allocate_exact_size(
                            Vec2::new(list.width(), row_h),
                            Sense::hover(),
                        );
                        let resp = ui.interact(
                            row_rect,
                            Id::unique(("ox_tracker_row", t.id, row.url.as_str())),
                            Sense::click(),
                        );
                        let hovered = resp.hovered();
                        let pr = ui.painter().clone();
                        if hovered {
                            pr.rect_filled(row_rect, CornerRadius::same(4), ROW_HOVER);
                        }
                        let cols = TrackerCols::new(row_rect);
                        let cy = row_rect.center().y;
                        let status_color = tracker_status_color(row.status);
                        pr.circle_filled(Pos2::new(cols.status.left() + 4.0, cy), 2.6, status_color);
                        draw_fit(
                            &pr,
                            Rect::from_min_max(
                                Pos2::new(cols.status.left() + 11.0, row_rect.top()),
                                cols.status.max,
                            ),
                            Align2::LEFT_CENTER,
                            tracker_status_label(row.status),
                            f_semi(10.0),
                            status_color,
                        );

                        let url_rect = if has_error {
                            Rect::from_min_max(
                                Pos2::new(cols.url.left(), row_rect.top() + 2.0),
                                Pos2::new(cols.url.right(), row_rect.top() + 18.0),
                            )
                        } else {
                            cols.url
                        };
                        draw_fit(
                            &pr,
                            url_rect,
                            Align2::LEFT_CENTER,
                            &row.url,
                            f_mono(10.5),
                            TEXT_SOFT,
                        );
                        if has_error && let Some(err) = error {
                            let err_rect = Rect::from_min_max(
                                Pos2::new(cols.url.left(), row_rect.top() + 18.0),
                                Pos2::new(cols.url.right(), row_rect.bottom() - 2.0),
                            );
                            draw_fit(&pr, err_rect, Align2::LEFT_CENTER, err, f_reg(9.8), RED);
                        }

                        draw_fit(
                            &pr,
                            cols.seeds,
                            Align2::RIGHT_CENTER,
                            &format_tracker_count(row.seeds),
                            f_semi(10.5),
                            tracker_count_color(row.seeds, GREEN),
                        );
                        draw_fit(
                            &pr,
                            cols.peers,
                            Align2::RIGHT_CENTER,
                            &format_tracker_count(row.peers),
                            f_semi(10.5),
                            tracker_count_color(row.peers, TEAL),
                        );
                        draw_fit(
                            &pr,
                            cols.supplied,
                            Align2::RIGHT_CENTER,
                            &format_tracker_count(row.peers_returned),
                            f_reg(10.5),
                            tracker_count_color(row.peers_returned, TEXT_SOFT),
                        );
                        draw_fit(
                            &pr,
                            cols.next,
                            Align2::RIGHT_CENTER,
                            &format_tracker_next(now, row.next_announce_unix),
                            f_reg(10.0),
                            tracker_next_color(now, row.next_announce_unix),
                        );

                        let copy_r = Rect::from_center_size(cols.copy.center(), Vec2::splat(20.0));
                        let cr = ui.interact(
                            copy_r,
                            Id::unique(("ox_tr_copy", t.id, row.url.as_str())),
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
                            ui.ctx().copy_text(row.url.clone());
                        }
                        if cr.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        let mut reannounce_one = false;
                        let mut reannounce_all = false;
                        let mut copy_url = false;
                        resp.context_menu(|ui| {
                            ui.set_min_width(206.0);
                            if button_sized(
                                ui,
                                "Reannounce This Tracker",
                                Some(Icon::Refresh),
                                ButtonKind::Ghost,
                                true,
                                26.0,
                                12.0,
                                196.0,
                            )
                            .clicked()
                            {
                                reannounce_one = true;
                                ui.close();
                            }
                            if button_sized(
                                ui,
                                "Reannounce All Trackers",
                                Some(Icon::Refresh),
                                ButtonKind::Ghost,
                                true,
                                26.0,
                                12.0,
                                196.0,
                            )
                            .clicked()
                            {
                                reannounce_all = true;
                                ui.close();
                            }
                            if button_sized(
                                ui,
                                "Copy Tracker URL",
                                Some(Icon::Copy),
                                ButtonKind::Ghost,
                                true,
                                26.0,
                                12.0,
                                196.0,
                            )
                            .clicked()
                            {
                                copy_url = true;
                                ui.close();
                            }
                        });
                        if reannounce_one {
                            actions.push(UiAction::ReannounceTrackers {
                                ids: vec![t.id],
                                tracker: Some(row.url.clone()),
                            });
                        } else if reannounce_all {
                            actions.push(UiAction::ReannounceTrackers {
                                ids: vec![t.id],
                                tracker: None,
                            });
                        }
                        if copy_url {
                            ui.ctx().copy_text(row.url.clone());
                        }
                        if cr.hovered() {
                            let _ = cr.on_hover_text("Copy tracker URL");
                        } else {
                            let mut tip = format!(
                                "{}\nStatus: {}\nSeeds: {}\nPeers: {}\nSupplied: {}\nNext announce: {}",
                                row.url,
                                tracker_status_label(row.status),
                                format_tracker_count(row.seeds),
                                format_tracker_count(row.peers),
                                format_tracker_count(row.peers_returned),
                                format_tracker_next(now, row.next_announce_unix),
                            );
                            if let Some(done) = row.downloaded {
                                tip.push_str(&format!("\nCompleted: {done}"));
                            }
                            if let Some(interval) = row.interval_secs {
                                tip.push_str(&format!("\nTimer: every {interval}s"));
                            }
                            if let Some(success) = row.last_success_unix {
                                tip.push_str(&format!(
                                    "\nLast success: {}",
                                    format_ago(Some(success))
                                ));
                            }
                            if let Some(err) = error {
                                tip.push_str(&format!("\nLast error: {err}"));
                            }
                            tip.push_str("\nRight-click to reannounce");
                            let _ = resp.on_hover_text(tip);
                        }
                        pr.line_segment(
                            [
                                Pos2::new(row_rect.left(), row_rect.bottom() - 0.5),
                                Pos2::new(row_rect.right(), row_rect.bottom() - 0.5),
                            ],
                            Stroke::new(1.0, fade(BORDER, 90)),
                        );
                    }
                    ui.add_space(2.0);
                });
        },
    );
}

/// Status pill for a file row: text, foreground, background and optional border.
/// Files that are not included always read as skipped.
fn file_priority_pill(
    priority: FilePriorityUi,
    included: bool,
) -> (&'static str, Color32, Color32, Option<Color32>) {
    let priority = if included {
        priority
    } else {
        FilePriorityUi::DoNotDownload
    };
    match priority {
        FilePriorityUi::DoNotDownload => ("Skipped", FAINT, PANEL2, Some(BORDER)),
        FilePriorityUi::VeryLow => ("Very Low", FAINT, PANEL2, Some(BORDER)),
        FilePriorityUi::Low => ("Low", MUTED, PANEL2, Some(BORDER)),
        FilePriorityUi::Normal => ("Normal", TEAL, TEAL_SOFT, Some(TEAL_DIM)),
        FilePriorityUi::High => ("High", BLUE, BLUE_SOFT, Some(TEAL_DIM)),
        FilePriorityUi::VeryHigh => ("Very High", YELLOW, YELLOW_SOFT, Some(YELLOW_BORDER)),
        FilePriorityUi::Highest => ("Highest", GREEN, GREEN_SOFT, Some(GREEN_BORDER)),
    }
}

fn detail_files(ui: &mut Ui, rect: Rect, t: &TorrentUi, actions: &mut Vec<UiAction>) {
    let p = ui.painter().clone();
    panel_bg(&p, rect, PANEL3, BORDER, 6);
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
    let hf = f_mono(9.0);
    p.text(
        Pos2::new(inner.left(), inner.top() + header_h * 0.5),
        Align2::LEFT_CENTER,
        "#",
        hf.clone(),
        MUTED,
    );
    p.text(
        Pos2::new(name_r.left(), name_r.center().y),
        Align2::LEFT_CENTER,
        "NAME",
        hf.clone(),
        MUTED,
    );
    p.text(
        Pos2::new(size_r.right() - 8.0, size_r.center().y),
        Align2::RIGHT_CENTER,
        "SIZE",
        hf.clone(),
        MUTED,
    );
    p.text(
        Pos2::new(inc_r.right(), inc_r.center().y),
        Align2::RIGHT_CENTER,
        "STATUS",
        hf,
        MUTED,
    );
    p.line_segment(
        [
            Pos2::new(inner.left(), inner.top() + header_h + 0.5),
            Pos2::new(inner.right(), inner.top() + header_h + 0.5),
        ],
        Stroke::new(1.0, fade(BORDER, 150)),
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
                        let (row, row_resp) =
                            ui.allocate_exact_size(Vec2::new(list.width(), 25.0), Sense::click());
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
                        let priority = if f.included {
                            f.priority
                        } else {
                            FilePriorityUi::DoNotDownload
                        };
                        let (txt, fg, bg, st) = file_priority_pill(priority, f.included);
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
                            Stroke::new(1.0, fade(BORDER, 90)),
                        );

                        let mut chosen_priority: Option<FilePriorityUi> = None;
                        row_resp.context_menu(|ui| {
                            ui.set_min_width(188.0);
                            for option in FilePriorityUi::ALL {
                                let selected = option == priority;
                                let item = button_sized(
                                    ui,
                                    option.label(),
                                    selected.then_some(Icon::Check),
                                    ButtonKind::Ghost,
                                    true,
                                    26.0,
                                    12.0,
                                    180.0,
                                );
                                #[cfg(test)]
                                ui.ctx().memory_mut(|m| {
                                    m.data.insert_temp(
                                        Id::unique((
                                            "ox_test_file_priority_item_rect",
                                            option.label(),
                                        )),
                                        item.rect,
                                    );
                                });
                                if item.clicked() {
                                    chosen_priority = Some(option);
                                    ui.close();
                                }
                            }
                        });
                        #[cfg(test)]
                        ui.ctx().memory_mut(|m| {
                            m.data.insert_temp(
                                Id::unique(("ox_test_file_row_rect", t.id, f.index)),
                                row,
                            );
                        });
                        row_resp.on_hover_text(format!(
                            "Download priority: {}. Right-click to change.",
                            priority.label()
                        ));
                        if let Some(priority) = chosen_priority {
                            actions.push(UiAction::SetFilePriority {
                                id: t.id,
                                file_index: f.index,
                                priority,
                            });
                        }
                    }
                    ui.add_space(2.0);
                });
        },
    );
}

#[cfg(test)]
mod tracker_ui_tests {
    use super::{
        format_tracker_count, format_tracker_next, tracker_count_color, tracker_next_color,
        tracker_status_color, tracker_status_label, TrackerCols,
    };
    use crate::TrackerStatusUi;
    use crate::theme::{FAINT, GREEN, MUTED, RED, TEXT_SOFT, YELLOW};
    use eframe::egui::{Pos2, Rect, Vec2};

    #[test]
    fn tracker_status_labels_and_colors() {
        assert_eq!(tracker_status_label(TrackerStatusUi::Idle), "Waiting");
        assert_eq!(tracker_status_label(TrackerStatusUi::Announcing), "Checking…");
        assert_eq!(tracker_status_label(TrackerStatusUi::Working), "Working");
        assert_eq!(tracker_status_label(TrackerStatusUi::Error), "Error");
        assert_eq!(tracker_status_color(TrackerStatusUi::Idle), FAINT);
        assert_eq!(tracker_status_color(TrackerStatusUi::Announcing), YELLOW);
        assert_eq!(tracker_status_color(TrackerStatusUi::Working), GREEN);
        assert_eq!(tracker_status_color(TrackerStatusUi::Error), RED);
    }

    #[test]
    fn tracker_counts_show_unknown_as_dash() {
        assert_eq!(format_tracker_count(Some(0)), "0");
        assert_eq!(format_tracker_count(Some(42)), "42");
        assert_eq!(format_tracker_count(None), "—");
        assert_eq!(tracker_count_color(Some(7), GREEN), GREEN);
        assert_eq!(tracker_count_color(Some(0), GREEN), MUTED);
        assert_eq!(tracker_count_color(None, GREEN), FAINT);
    }

    #[test]
    fn tracker_next_formats_auto_reannounce_countdown() {
        let now = 1_000_000u64;
        assert_eq!(format_tracker_next(now, None), "—");
        assert_eq!(format_tracker_next(now, Some(now)), "now");
        assert_eq!(format_tracker_next(now, Some(now - 5)), "now");
        assert_eq!(format_tracker_next(now, Some(now + 12)), "in 12s");
        assert_eq!(format_tracker_next(now, Some(now + 59)), "in 59s");
        assert_eq!(format_tracker_next(now, Some(now + 60)), "in 1m");
        assert_eq!(format_tracker_next(now, Some(now + 4 * 60 + 40)), "in 4m");
        assert_eq!(format_tracker_next(now, Some(now + 3_600)), "in 1h");
        assert_eq!(format_tracker_next(now, Some(now + 3_900)), "in 1h 5m");
        assert_eq!(format_tracker_next(now, Some(now + 2 * 86_400)), "in 2d");
        assert_eq!(tracker_next_color(now, Some(now)), YELLOW);
        assert_eq!(tracker_next_color(now, Some(now + 10)), TEXT_SOFT);
        assert_eq!(tracker_next_color(now, None), FAINT);
    }

    #[test]
    fn tracker_columns_fit_narrow_detail_width() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(880.0, 26.0));
        let cols = TrackerCols::new(rect);
        assert!((cols.url.left() - 16.0).abs() < 0.01);
        assert!(cols.url.right() <= cols.status.left());
        assert!(cols.status.right() <= cols.seeds.left());
        assert!(cols.seeds.right() <= cols.peers.left());
        assert!(cols.peers.right() <= cols.supplied.left());
        assert!(cols.supplied.right() <= cols.next.left());
        assert!(cols.next.right() <= cols.copy.left());
        assert!((cols.copy.right() - 880.0).abs() < 0.01);
        assert!(cols.url.width() >= 400.0);
        assert!(cols.seeds.width() >= 40.0);
        assert!(cols.peers.width() >= 40.0);
        assert!(cols.next.width() >= 70.0);
        assert!(cols.copy.width() >= 20.0);
    }
}

#[cfg(test)]
mod health_tests {
    use super::*;

    fn tracker(seeds: Option<u32>, peers: Option<u32>, status: TrackerStatusUi) -> TrackerUi {
        TrackerUi {
            status,
            seeds,
            peers,
            ..Default::default()
        }
    }

    fn downloading(progress: f32) -> TorrentUi {
        TorrentUi {
            state: TorrentStateUi::Downloading,
            progress,
            ..Default::default()
        }
    }

    fn peer(progress: Option<f32>, is_seed: Option<bool>) -> PeerUi {
        PeerUi {
            progress,
            is_seed,
            ..Default::default()
        }
    }

    #[test]
    fn health_uses_tracker_seed_count() {
        let mut t = downloading(0.2);
        t.tracker_details = vec![tracker(Some(5), Some(20), TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Healthy);

        t.tracker_details = vec![tracker(Some(4), Some(20), TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Good);

        t.tracker_details = vec![tracker(Some(1), Some(0), TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Good);

        // The best tracker wins when several report different counts.
        t.tracker_details = vec![
            tracker(Some(0), Some(0), TrackerStatusUi::Working),
            tracker(Some(7), Some(3), TrackerStatusUi::Working),
        ];
        assert_eq!(torrent_health(&t), TorrentHealth::Healthy);
    }

    #[test]
    fn health_without_seeders_depends_on_availability() {
        // Tracker reports 0 seeders; the connected peers hold enough pieces
        // together with our own progress (0.4 + 0.4 + 0.3 = 1.1).
        let mut t = downloading(0.4);
        t.tracker_details = vec![tracker(Some(0), Some(2), TrackerStatusUi::Working)];
        t.peers_detail = vec![peer(Some(0.4), Some(false)), peer(Some(0.3), Some(false))];
        assert_eq!(torrent_health(&t), TorrentHealth::Low);

        // Not enough pieces across the swarm: dead (0.4 + 0.2 = 0.6).
        t.peers_detail = vec![peer(Some(0.2), Some(false))];
        assert_eq!(torrent_health(&t), TorrentHealth::Dead);

        // Unknown peer completion contributes nothing.
        t.peers_detail = vec![peer(None, None), peer(Some(f32::NAN), Some(false))];
        assert_eq!(torrent_health(&t), TorrentHealth::Dead);
    }

    #[test]
    fn health_ignores_error_trackers_and_unknown_data() {
        let mut t = downloading(0.5);
        t.tracker_details = vec![tracker(Some(50), Some(80), TrackerStatusUi::Error)];
        assert_eq!(
            torrent_health(&t),
            TorrentHealth::Unknown,
            "an errored tracker's stale counts must not count"
        );

        // A working tracker that returned no counts yet leaves the health
        // unknown until a peer connects or a seeder is seen.
        t.tracker_details = vec![tracker(None, None, TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Unknown);

        // A tracker that reports leechers but no seeder count does not prove
        // there are no seeders: still unknown, not dead.
        t.tracker_details = vec![tracker(None, Some(20), TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Unknown);

        t.peers = 1;
        t.peers_detail = vec![peer(Some(1.0), Some(true))];
        assert_eq!(torrent_health(&t), TorrentHealth::Good);
    }

    #[test]
    fn health_is_unknown_when_not_active() {
        let mut t = downloading(0.5);
        t.tracker_details = vec![tracker(Some(50), Some(80), TrackerStatusUi::Working)];
        t.peers_detail = vec![peer(Some(1.0), Some(true))];
        for state in [
            TorrentStateUi::Paused,
            TorrentStateUi::Completed,
            TorrentStateUi::Error,
        ] {
            t.state = state;
            assert_eq!(torrent_health(&t), TorrentHealth::Unknown, "{state:?}");
        }
    }

    #[test]
    fn health_counts_yourself_when_seeding() {
        let mut t = TorrentUi {
            state: TorrentStateUi::Seeding,
            progress: 1.0,
            ..Default::default()
        };
        assert_eq!(
            torrent_health(&t),
            TorrentHealth::Good,
            "a seeder with no peers can still share the torrent"
        );
        t.tracker_details = vec![tracker(Some(4), Some(3), TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Good);
        t.tracker_details = vec![tracker(Some(8), Some(3), TrackerStatusUi::Working)];
        assert_eq!(torrent_health(&t), TorrentHealth::Healthy);
    }

    #[test]
    fn health_tooltip_explains_the_level() {
        let mut t = downloading(0.25);
        t.tracker_details = vec![tracker(Some(6), Some(10), TrackerStatusUi::Working)];
        let tip = health_tooltip(&t);
        assert!(tip.contains("Torrent Health: Healthy"), "{tip}");
        assert!(tip.contains("Seeders: 6"), "{tip}");
        assert!(tip.contains("Availability: 0.25"), "{tip}");
        let paused = TorrentUi {
            state: TorrentStateUi::Paused,
            ..t.clone()
        };
        let tip = health_tooltip(&paused);
        assert!(tip.contains("Torrent Health: Unknown"), "{tip}");
    }

    #[test]
    fn health_sort_puts_best_swarms_first() {
        let mut healthy = downloading(0.1);
        healthy.id = 1;
        healthy.name = "healthy".into();
        healthy.tracker_details = vec![tracker(Some(9), Some(2), TrackerStatusUi::Working)];
        let mut dead = downloading(0.1);
        dead.id = 2;
        dead.name = "dead".into();
        dead.tracker_details = vec![tracker(Some(0), Some(0), TrackerStatusUi::Working)];
        let model = UiModel {
            torrents: vec![dead, healthy],
            ..Default::default()
        };
        let state = TransfersState {
            sort_key: SortKey::Health,
            sort_asc: false,
            ..Default::default()
        };
        let rows = filtered_sorted(&model, &state);
        let ids: Vec<usize> = rows.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![1, 2], "best health first when sorting descending");
    }

    #[test]
    fn health_column_is_optional_and_fits_at_minimum_window_width() {
        assert!(!TransfersState::default().show_health_column);
        // 1180 px window minus the 248 px sidebar.
        let table = Rect::from_min_size(Pos2::ZERO, Vec2::new(932.0, 30.0));
        let hidden = Columns::new(table, false);
        assert!(hidden.health.is_none());
        let shown = Columns::new(table, true);
        let health = shown.health.expect("health column");
        assert!(
            shown.name.width() >= 120.0,
            "name width {}",
            shown.name.width()
        );
        assert!(health.width() >= 56.0);
        assert!(shown.status.right() <= health.left());
        assert!(health.right() <= shown.seeds.left());
        assert!(shown.seeds.right() <= shown.peers.left());
        assert!(shown.eta.right() <= shown.ratio.left());
        // The last column ends inside the right padding (one gap is reserved).
        assert!(shown.ratio.right() <= table.right() - 12.0);
        assert!(shown.ratio.right() >= table.right() - 23.0);
    }
}

#[cfg(test)]
mod file_priority_tests {
    use super::*;

    fn priority_model() -> UiModel {
        let mut model = UiModel::default();
        model.vpn.gate_open = true;
        model.torrents = vec![TorrentUi {
            id: 7,
            name: "Priority Files".to_owned(),
            state: TorrentStateUi::Downloading,
            files: vec![
                FileUi {
                    index: 0,
                    name: "first.bin".to_owned(),
                    length: 10_000,
                    included: true,
                    priority: FilePriorityUi::Normal,
                },
                FileUi {
                    index: 1,
                    name: "second.bin".to_owned(),
                    length: 5_000,
                    included: false,
                    priority: FilePriorityUi::DoNotDownload,
                },
            ],
            ..Default::default()
        }];
        model
    }

    fn run_files_frame(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        events: Vec<egui::Event>,
    ) {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 520.0));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let output = ctx.run_pass(raw, |ctx| {
            let mut ui = Ui::new(
                ctx.clone(),
                Id::unique("ox_file_priority_test"),
                UiBuilder::new()
                    .max_rect(screen)
                    .layout(Layout::top_down(Align::Min)),
            );
            detail_panel(&mut ui, screen, model, state, actions);
        });
        output.drop_without_applying_deltas();
    }

    fn click_files(
        ctx: &egui::Context,
        model: &UiModel,
        state: &mut TransfersState,
        actions: &mut Vec<UiAction>,
        pos: Pos2,
        button: egui::PointerButton,
    ) {
        let modifiers = egui::Modifiers::default();
        run_files_frame(
            ctx,
            model,
            state,
            actions,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                },
            ],
        );
        run_files_frame(
            ctx,
            model,
            state,
            actions,
            vec![egui::Event::PointerButton {
                pos,
                button,
                pressed: false,
                modifiers,
            }],
        );
    }

    fn file_row_rect(ctx: &egui::Context, torrent: usize, file: usize) -> Rect {
        ctx.memory(|m| {
            m.data
                .get_temp::<Rect>(Id::unique(("ox_test_file_row_rect", torrent, file)))
        })
        .expect("file row must be laid out")
    }

    fn priority_item_rect(ctx: &egui::Context, label: &str) -> Rect {
        ctx.memory(|m| {
            m.data
                .get_temp::<Rect>(Id::unique(("ox_test_file_priority_item_rect", label)))
        })
        .unwrap_or_else(|| panic!("missing file priority menu item {label}"))
    }

    #[test]
    fn file_priority_menu_labels_and_pills() {
        assert_eq!(FilePriorityUi::default(), FilePriorityUi::Normal);
        assert_eq!(
            FilePriorityUi::ALL.map(FilePriorityUi::label),
            [
                "Do Not Download",
                "Very Low",
                "Low",
                "Normal",
                "High",
                "Very High",
                "Highest"
            ]
        );
        assert_eq!(
            file_priority_pill(FilePriorityUi::DoNotDownload, false).0,
            "Skipped"
        );
        assert_eq!(file_priority_pill(FilePriorityUi::VeryLow, true).0, "Very Low");
        assert_eq!(file_priority_pill(FilePriorityUi::Normal, true).0, "Normal");
        assert_eq!(file_priority_pill(FilePriorityUi::Highest, true).0, "Highest");
        // An excluded file always reads as skipped, whatever priority it carries.
        assert_eq!(file_priority_pill(FilePriorityUi::High, false).0, "Skipped");
    }

    #[test]
    fn files_tab_right_click_menu_sets_a_file_priority() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let model = priority_model();
        let mut state = TransfersState::default();
        state.selected_id = Some(7);
        state.detail_tab = DetailTab::Files;
        let mut actions = Vec::new();

        run_files_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        let row0 = file_row_rect(&ctx, 7, 0);
        click_files(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            row0.center(),
            egui::PointerButton::Secondary,
        );
        // The open context menu lays out its items on the next passes.
        run_files_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        run_files_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        let labels = FilePriorityUi::ALL.map(FilePriorityUi::label);
        let rects: Vec<Rect> = labels
            .iter()
            .map(|label| priority_item_rect(&ctx, label))
            .collect();
        for pair in rects.windows(2) {
            assert!(
                pair[1].top() > pair[0].top(),
                "priority menu items must be listed top to bottom in ALL order"
            );
        }
        let highest = priority_item_rect(&ctx, "Highest");
        click_files(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            highest.center(),
            egui::PointerButton::Primary,
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UiAction::SetFilePriority {
                    id: 7,
                    file_index: 0,
                    priority: FilePriorityUi::Highest
                }
            )),
            "choosing Highest must emit SetFilePriority for file 0: {actions:?}"
        );

        // The second row's menu targets its own file index.
        actions.clear();
        run_files_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        let row1 = file_row_rect(&ctx, 7, 1);
        click_files(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            row1.center(),
            egui::PointerButton::Secondary,
        );
        run_files_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        run_files_frame(&ctx, &model, &mut state, &mut actions, Vec::new());
        let do_not_download = priority_item_rect(&ctx, "Do Not Download");
        click_files(
            &ctx,
            &model,
            &mut state,
            &mut actions,
            do_not_download.center(),
            egui::PointerButton::Primary,
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                UiAction::SetFilePriority {
                    id: 7,
                    file_index: 1,
                    priority: FilePriorityUi::DoNotDownload
                }
            )),
            "choosing Do Not Download must emit SetFilePriority for file 1: {actions:?}"
        );
    }
}

#[cfg(test)]
mod order_cache_tests {
    use super::*;

    fn torrent(id: usize, name: &str) -> TorrentUi {
        TorrentUi {
            id,
            name: name.to_owned(),
            state: TorrentStateUi::Downloading,
            ..Default::default()
        }
    }

    fn ordered_ids(model: &UiModel, state: &mut TransfersState) -> Vec<usize> {
        filtered_order_indices(model, state)
            .into_iter()
            .map(|index| model.torrents[index].id)
            .collect()
    }

    #[test]
    fn cached_order_reuses_signature_until_relevant_data_changes() {
        let mut model = UiModel {
            torrents: vec![torrent(1, "Zulu"), torrent(2, "Alpha")],
            ..Default::default()
        };
        let mut state = TransfersState::default();
        assert_eq!(ordered_ids(&model, &mut state), vec![2, 1]);
        let first_signature = state.order_cache_signature;
        assert_eq!(ordered_ids(&model, &mut state), vec![2, 1]);
        assert_eq!(state.order_cache_signature, first_signature);

        // A live speed change does not affect a name-sorted table.
        model.torrents[0].download_bps = 42;
        assert_eq!(ordered_ids(&model, &mut state), vec![2, 1]);
        assert_eq!(state.order_cache_signature, first_signature);

        // A name change does affect it.
        model.torrents[0].name = "Aardvark".to_owned();
        assert_eq!(ordered_ids(&model, &mut state), vec![1, 2]);
        assert_ne!(state.order_cache_signature, first_signature);
    }

    #[test]
    fn cached_order_tracks_filters_search_and_health() {
        let mut model = UiModel {
            torrents: vec![torrent(1, "Zulu"), torrent(2, "Alpha")],
            ..Default::default()
        };
        model.torrents[1].files = vec![FileUi {
            name: "needle.bin".to_owned(),
            ..Default::default()
        }];
        let mut state = TransfersState::default();
        state.search = "needle".to_owned();
        assert_eq!(ordered_ids(&model, &mut state), vec![2]);
        let search_signature = state.order_cache_signature;
        model.torrents[1].files[0].name = "other.bin".to_owned();
        assert_eq!(ordered_ids(&model, &mut state), Vec::<usize>::new());
        assert_ne!(state.order_cache_signature, search_signature);

        let mut state = TransfersState {
            sort_key: SortKey::Health,
            sort_asc: false,
            ..Default::default()
        };
        model.torrents[0].tracker_details = vec![TrackerUi {
            status: TrackerStatusUi::Working,
            seeds: Some(8),
            ..Default::default()
        }];
        assert_eq!(ordered_ids(&model, &mut state), vec![1, 2]);
        let health_signature = state.order_cache_signature;
        model.torrents[1].tracker_details = vec![TrackerUi {
            status: TrackerStatusUi::Working,
            seeds: Some(12),
            ..Default::default()
        }];
        assert_eq!(ordered_ids(&model, &mut state), vec![2, 1]);
        assert_ne!(state.order_cache_signature, health_signature);

        // A status filter invalidates immediately too.
        model.torrents[1].state = TorrentStateUi::Paused;
        state.status_filter = StatusFilter::Paused;
        assert_eq!(ordered_ids(&model, &mut state), vec![2]);
    }
}
