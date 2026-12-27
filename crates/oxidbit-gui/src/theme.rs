//! Visual language for OxidBit: palette, fonts, painted icons, custom widgets and formatting.
#![allow(dead_code)]

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId,
    Galley, Margin, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextStyle, Ui,
    Vec2, Visuals,
};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

// Slate workspace palette from the OxidBit UI mockup: #0f1117 base, #161b22
// panels, #1c222b hover, #262c36 borders, rust #f74c00, dodger #1e90ff,
// emerald #22c55e and amber #f59e0b.
pub const BG: Color32 = Color32::from_rgb(15, 17, 23);
pub const BG_MAIN: Color32 = Color32::from_rgb(15, 17, 23);
pub const TOP: Color32 = Color32::from_rgb(22, 27, 34);
pub const SIDE: Color32 = Color32::from_rgb(22, 27, 34);
pub const PANEL: Color32 = Color32::from_rgb(22, 27, 34);
pub const PANEL2: Color32 = Color32::from_rgb(28, 34, 43);
pub const PANEL3: Color32 = Color32::from_rgb(18, 22, 29);
pub const INPUT: Color32 = Color32::from_rgb(15, 17, 23);
pub const HOVER: Color32 = Color32::from_rgb(28, 34, 43);
pub const ROW_HOVER: Color32 = Color32::from_rgb(23, 28, 36);
pub const ROW_SELECTED: Color32 = Color32::from_rgb(17, 32, 51);
pub const ROW_SELECTED_HOVER: Color32 = Color32::from_rgb(17, 37, 60);
pub const ROW_SELECTED_EDGE: Color32 = Color32::from_rgb(30, 144, 255);
pub const BORDER: Color32 = Color32::from_rgb(38, 44, 54);
pub const BORDER_SOFT: Color32 = Color32::from_rgb(29, 35, 44);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(54, 64, 78);
pub const MISSING: Color32 = Color32::from_rgb(33, 38, 45);

pub const TEXT: Color32 = Color32::from_rgb(230, 237, 243);
pub const TEXT_SOFT: Color32 = Color32::from_rgb(201, 209, 217);
pub const MUTED: Color32 = Color32::from_rgb(139, 148, 158);
pub const FAINT: Color32 = Color32::from_rgb(100, 116, 139);

pub const ACCENT: Color32 = Color32::from_rgb(247, 76, 0);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(224, 68, 0);
pub const ACCENT_PRESSED: Color32 = Color32::from_rgb(196, 59, 0);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(54, 33, 24);
pub const ACCENT_BORDER: Color32 = Color32::from_rgb(90, 42, 24);
pub const ON_ACCENT: Color32 = Color32::WHITE;

pub const TEAL: Color32 = Color32::from_rgb(30, 144, 255);
pub const TEAL_DIM: Color32 = Color32::from_rgb(31, 95, 168);
pub const TEAL_SOFT: Color32 = Color32::from_rgb(18, 37, 59);

pub const GREEN: Color32 = Color32::from_rgb(34, 197, 94);
pub const GREEN_SOFT: Color32 = Color32::from_rgb(21, 46, 36);
pub const GREEN_BORDER: Color32 = Color32::from_rgb(27, 95, 58);

pub const YELLOW: Color32 = Color32::from_rgb(245, 158, 11);
pub const YELLOW_SOFT: Color32 = Color32::from_rgb(56, 43, 24);
pub const YELLOW_BORDER: Color32 = Color32::from_rgb(117, 80, 26);

pub const RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const RED_SOFT: Color32 = Color32::from_rgb(57, 27, 37);
pub const RED_BORDER: Color32 = Color32::from_rgb(120, 45, 63);

pub const BLUE: Color32 = Color32::from_rgb(96, 165, 250);
pub const BLUE_SOFT: Color32 = Color32::from_rgb(24, 42, 68);
pub const PURPLE: Color32 = Color32::from_rgb(180, 156, 255);
pub const WHITE: Color32 = Color32::WHITE;

pub const TOP_H: f32 = 32.0;
pub const TOOLBAR_H: f32 = 44.0;
pub const STATUS_H: f32 = 28.0;
pub const SIDEBAR_W: f32 = 248.0;

pub fn fade(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn margin(l: i8, r: i8, t: i8, b: i8) -> Margin {
    Margin {
        left: l,
        right: r,
        top: t,
        bottom: b,
    }
}

// ---------------------------------------------------------------------------
// Typography
// ---------------------------------------------------------------------------

pub fn f_reg(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn named(name: &str) -> FontFamily {
    FontFamily::Name(Arc::from(name))
}

pub fn f_semi(size: f32) -> FontId {
    FontId::new(size, named("semibold"))
}

pub fn f_bold(size: f32) -> FontId {
    FontId::new(size, named("bold"))
}

pub fn f_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Load a Windows system font. Other platforms use egui's bundled fonts.
#[cfg(windows)]
fn read_font(file: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("C:/Windows/Fonts/{file}")).ok()
}

/// System font loading is Windows-only; other platforms fall back to egui fonts.
#[cfg(not(windows))]
fn read_font(_file: &str) -> Option<Vec<u8>> {
    None
}

/// Install system fonts (Segoe UI / Consolas on Windows, when present) and the
/// OxidBit visual style.
pub fn install_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let regular = read_font("segoeui.ttf");
    let semibold = read_font("seguisb.ttf");
    let bold = read_font("segoeuib.ttf");
    let mono = read_font("consola.ttf");
    let mono_bold = read_font("consolab.ttf");
    let emoji = read_font("seguiemj.ttf");

    if let Some(bytes) = regular {
        fonts
            .font_data
            .insert("ox-segoe".to_owned(), Arc::new(FontData::from_owned(bytes)));
    }
    if let Some(bytes) = semibold {
        fonts.font_data.insert(
            "ox-segoe-semi".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
    }
    if let Some(bytes) = bold {
        fonts.font_data.insert(
            "ox-segoe-bold".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
    }
    if let Some(bytes) = mono {
        fonts.font_data.insert(
            "ox-consolas".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
    }
    if let Some(bytes) = mono_bold {
        fonts.font_data.insert(
            "ox-consolas-bold".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
    }
    if let Some(bytes) = emoji {
        fonts
            .font_data
            .insert("ox-emoji".to_owned(), Arc::new(FontData::from_owned(bytes)));
    }

    let prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_old = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let mut new_prop = Vec::new();
    if fonts.font_data.contains_key("ox-segoe") {
        new_prop.push("ox-segoe".to_owned());
    }
    new_prop.extend(prop.iter().cloned());
    if fonts.font_data.contains_key("ox-emoji") {
        new_prop.push("ox-emoji".to_owned());
    }

    let mut semi_family = Vec::new();
    if fonts.font_data.contains_key("ox-segoe-semi") {
        semi_family.push("ox-segoe-semi".to_owned());
    }
    semi_family.extend(new_prop.iter().cloned());

    let mut bold_family = Vec::new();
    if fonts.font_data.contains_key("ox-segoe-bold") {
        bold_family.push("ox-segoe-bold".to_owned());
    }
    bold_family.extend(new_prop.iter().cloned());

    let mut mono_family = Vec::new();
    if fonts.font_data.contains_key("ox-consolas") {
        mono_family.push("ox-consolas".to_owned());
    }
    mono_family.extend(mono_old.iter().cloned());
    if fonts.font_data.contains_key("ox-segoe") {
        mono_family.push("ox-segoe".to_owned());
    }
    if fonts.font_data.contains_key("ox-emoji") {
        mono_family.push("ox-emoji".to_owned());
    }

    fonts.families.insert(FontFamily::Proportional, new_prop);
    fonts.families.insert(FontFamily::Monospace, mono_family);
    fonts.families.insert(named("semibold"), semi_family);
    fonts.families.insert(named("bold"), bold_family);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.text_styles.insert(TextStyle::Small, f_reg(11.0));
    style.text_styles.insert(TextStyle::Body, f_reg(13.0));
    style.text_styles.insert(TextStyle::Button, f_semi(12.5));
    style.text_styles.insert(TextStyle::Heading, f_bold(18.0));
    style.text_styles.insert(TextStyle::Monospace, f_mono(12.0));
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(8.0, 4.0);
    style.spacing.interact_size = Vec2::new(32.0, 26.0);
    style.animation_time = 0.08;

    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = INPUT;
    visuals.faint_bg_color = PANEL2;
    visuals.override_text_color = Some(TEXT);
    visuals.weak_text_color = Some(FAINT);
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.selection.bg_fill = TEAL_DIM;
    visuals.selection.stroke = Stroke::new(1.0, TEAL);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.bg_fill = PANEL2;
    visuals.widgets.hovered.bg_fill = HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.active.bg_fill = BG_MAIN;
    visuals.hyperlink_color = TEAL;
    style.visuals = visuals;
    ctx.set_style_of(egui::Theme::Dark, style);
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

pub fn format_speed(bps: u64) -> String {
    if bps == 0 {
        return "0 B/s".to_owned();
    }
    format!("{}/s", format_bytes(bps))
}

pub fn format_eta(secs: Option<u64>) -> String {
    let Some(secs) = secs else {
        return "∞".to_owned();
    };
    if secs == 0 {
        return "0s".to_owned();
    }
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3_600;
    let m = (secs % 3_600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

pub fn format_ratio(r: f64) -> String {
    if !r.is_finite() || r < 0.0 {
        "0.00".to_owned()
    } else {
        format!("{r:.2}")
    }
}

pub fn format_duration(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3_600;
    let m = (secs % 3_600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}d {h:02}h")
    } else if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn format_ago(unix: Option<u64>) -> String {
    let Some(t) = unix else {
        return "never".to_owned();
    };
    let now = now_unix();
    if t == 0 {
        return "never".to_owned();
    }
    if t > now {
        let d = t - now;
        if d < 60 {
            format!("in {d}s")
        } else if d < 3_600 {
            format!("in {}m", d / 60)
        } else {
            format!("in {}h", d / 3_600)
        }
    } else {
        let d = now - t;
        if d < 5 {
            "just now".to_owned()
        } else if d < 60 {
            format!("{d}s ago")
        } else if d < 3_600 {
            format!("{}m ago", d / 60)
        } else if d < 86_400 {
            format!("{}h ago", d / 3_600)
        } else {
            format!("{}d ago", d / 86_400)
        }
    }
}

pub fn truncate_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 1 {
        return "…".to_owned();
    }
    let keep = max_chars - 1;
    let head = keep / 2;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[chars.len() - tail..].iter());
    out
}

pub fn host_of(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

// ---------------------------------------------------------------------------
// Text and simple shapes
// ---------------------------------------------------------------------------

pub fn measure(painter: &Painter, text: &str, font: &FontId) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    painter
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x
}

pub fn layout(painter: &Painter, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    painter.layout_no_wrap(text.to_owned(), font, color)
}

/// Truncate text with an ellipsis so it fits `max_width` pixels.
pub fn fit_text(painter: &Painter, text: &str, font: &FontId, max_width: f32) -> String {
    if text.is_empty() || max_width <= 0.0 {
        return String::new();
    }
    if measure(painter, text, font) <= max_width {
        return text.to_owned();
    }
    let ell = "…";
    let ell_w = measure(painter, ell, font);
    if ell_w > max_width {
        return String::new();
    }
    let chars: Vec<char> = text.chars().take(512).collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if measure(painter, &cand, font) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

pub fn paint_text(
    painter: &Painter,
    clip: Rect,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    painter
        .with_clip_rect(clip)
        .text(pos, align, text, font, color)
}

/// Draw text clipped with ellipsis inside `rect`.
pub fn draw_fit(
    painter: &Painter,
    rect: Rect,
    align_x: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let fitted = fit_text(painter, text, &font, rect.width());
    let pos = match align_x {
        Align2::LEFT_CENTER | Align2::LEFT_TOP | Align2::LEFT_BOTTOM => {
            Pos2::new(rect.left(), rect.center().y)
        }
        Align2::RIGHT_CENTER | Align2::RIGHT_TOP | Align2::RIGHT_BOTTOM => {
            Pos2::new(rect.right(), rect.center().y)
        }
        _ => rect.center(),
    };
    let align = match align_x {
        Align2::LEFT_TOP => Align2::LEFT_CENTER,
        Align2::RIGHT_TOP => Align2::RIGHT_CENTER,
        Align2::CENTER_TOP => Align2::CENTER_CENTER,
        Align2::LEFT_BOTTOM => Align2::LEFT_CENTER,
        Align2::RIGHT_BOTTOM => Align2::RIGHT_CENTER,
        Align2::CENTER_BOTTOM => Align2::CENTER_CENTER,
        other => other,
    };
    painter
        .with_clip_rect(rect.expand2(Vec2::new(0.0, 1.0)))
        .text(pos, align, fitted, font, color)
}

pub fn panel_bg(painter: &Painter, rect: Rect, fill: Color32, stroke: Color32, radius: u8) {
    painter.rect_filled(rect, CornerRadius::same(radius), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
}

/// A rounded panel frame suited to content cards.
pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(margin(14, 14, 12, 12))
}

pub fn inner_card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(14, 14, 12, 12))
}

pub fn progress_bar(painter: &Painter, rect: Rect, frac: f32, color: Color32) {
    let radius = CornerRadius::same((rect.height() * 0.5).round().clamp(0.0, 255.0) as u8);
    painter.rect_filled(rect, radius, MISSING);
    let frac = frac.clamp(0.0, 1.0);
    if frac > 0.001 {
        let w = (rect.width() * frac).max(3.0).min(rect.width());
        let fill = Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        painter.rect_filled(fill, radius, color);
    }
}

/// Square brick progress bar used by the transfers table rows.
pub fn table_progress_bar(painter: &Painter, rect: Rect, frac: f32, color: Color32) {
    let radius = CornerRadius::same(2);
    painter.rect_filled(rect, radius, PANEL);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, fade(BORDER, 190)),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(1.0);
    let frac = frac.clamp(0.0, 1.0);
    if frac > 0.001 && inner.width() > 0.0 {
        let w = (inner.width() * frac).max(2.0).min(inner.width());
        let fill = Rect::from_min_size(inner.min, Vec2::new(w, inner.height()));
        painter.rect_filled(fill, CornerRadius::same(1), color);
    }
}

/// Thin dashed border for the sidebar drop target.
pub fn dashed_rect(painter: &Painter, rect: Rect, color: Color32) {
    let stroke = Stroke::new(1.0, color);
    let (dash, gap) = (4.0_f32, 3.0_f32);
    let mut x = rect.left() + 2.0;
    while x < rect.right() - 2.0 {
        let x2 = (x + dash).min(rect.right() - 2.0);
        painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x2, rect.top())], stroke);
        painter.line_segment([Pos2::new(x, rect.bottom()), Pos2::new(x2, rect.bottom())], stroke);
        x += dash + gap;
    }
    let mut y = rect.top() + 2.0;
    while y < rect.bottom() - 2.0 {
        let y2 = (y + dash).min(rect.bottom() - 2.0);
        painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.left(), y2)], stroke);
        painter.line_segment([Pos2::new(rect.right(), y), Pos2::new(rect.right(), y2)], stroke);
        y += dash + gap;
    }
}

pub fn paint_dot(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    painter.circle_filled(center, radius, color);
}

pub fn paint_pill_at(
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    fg: Color32,
    bg: Color32,
    stroke: Option<Color32>,
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), font, fg);
    let size = Vec2::new(galley.size().x + 16.0, 18.0);
    let rect = align.anchor_size(pos, size);
    painter.rect_filled(rect, CornerRadius::same(9), bg);
    if let Some(sc) = stroke {
        painter.rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(1.0, sc),
            StrokeKind::Inside,
        );
    }
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    rect
}

pub fn pill(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    bg: Color32,
    stroke: Option<Color32>,
) -> Response {
    let font = f_semi(10.5);
    let w = measure(ui.painter(), text, &font) + 16.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), bg);
    if let Some(sc) = stroke {
        painter.rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(1.0, sc),
            StrokeKind::Inside,
        );
    }
    painter.text(rect.center(), Align2::CENTER_CENTER, text, font, fg);
    resp
}

pub fn dot_pill(
    ui: &mut Ui,
    text: &str,
    fg: Color32,
    bg: Color32,
    stroke: Option<Color32>,
    dot: Color32,
) -> Response {
    let font = f_semi(10.5);
    let tw = measure(ui.painter(), text, &font);
    let w = tw + 28.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), bg);
    if let Some(sc) = stroke {
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, sc),
            StrokeKind::Inside,
        );
    }
    painter.circle_filled(Pos2::new(rect.left() + 10.0, rect.center().y), 3.0, dot);
    painter.text(
        Pos2::new(rect.left() + 18.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        fg,
    );
    resp
}

pub fn hline(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, color),
    );
}

pub fn section_label(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        f_semi(10.0),
        FAINT,
    );
}

// ---------------------------------------------------------------------------
// Icons (painted, no external assets)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Plus,
    Play,
    Pause,
    Trash,
    Gear,
    Shield,
    ShieldCheck,
    ShieldAlert,
    Search,
    Folder,
    Copy,
    Refresh,
    Close,
    Check,
    Clock,
    Alert,
    ChevronRight,
    Globe,
    External,
    Lock,
    File,
    Download,
    Upload,
    Minus,
}

pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let sw = (s * 0.22).clamp(1.3, 2.2);
    let stroke = Stroke::new(sw, color);
    let pt = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
    let line = |pts: &[(f32, f32)]| {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        painter.add(Shape::line(v, stroke));
    };
    let closed = |pts: &[(f32, f32)]| {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        painter.add(Shape::closed_line(v, stroke));
    };
    let fill_poly = |pts: &[(f32, f32)]| {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| pt(x, y)).collect();
        painter.add(Shape::convex_polygon(v, color, Stroke::NONE));
    };

    match icon {
        Icon::Plus => {
            painter.line_segment([pt(-0.55, 0.0), pt(0.55, 0.0)], stroke);
            painter.line_segment([pt(0.0, -0.55), pt(0.0, 0.55)], stroke);
        }
        Icon::Minus => {
            painter.line_segment([pt(-0.55, 0.0), pt(0.55, 0.0)], stroke);
        }
        Icon::Play => {
            fill_poly(&[(-0.42, -0.56), (0.60, 0.0), (-0.42, 0.56)]);
        }
        Icon::Pause => {
            let r = CornerRadius::same((s * 0.16).max(1.0) as u8);
            painter.rect_filled(
                Rect::from_min_max(pt(-0.48, -0.52), pt(-0.14, 0.52)),
                r,
                color,
            );
            painter.rect_filled(
                Rect::from_min_max(pt(0.14, -0.52), pt(0.48, 0.52)),
                r,
                color,
            );
        }
        Icon::Trash => {
            painter.line_segment([pt(-0.58, -0.34), pt(0.58, -0.34)], stroke);
            line(&[(-0.2, -0.34), (-0.14, -0.56), (0.14, -0.56), (0.2, -0.34)]);
            closed(&[(-0.42, -0.34), (-0.32, 0.56), (0.32, 0.56), (0.42, -0.34)]);
            painter.line_segment(
                [pt(-0.12, -0.12), pt(-0.1, 0.36)],
                Stroke::new(sw * 0.8, color),
            );
            painter.line_segment(
                [pt(0.12, -0.12), pt(0.1, 0.36)],
                Stroke::new(sw * 0.8, color),
            );
        }
        Icon::Gear => {
            painter.circle_stroke(c, s * 0.34, stroke);
            painter.circle_filled(c, s * 0.12, color);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0 + 0.2;
                let inner = 0.50;
                let outer = 0.78;
                painter.line_segment(
                    [
                        pt(a.cos() * inner, a.sin() * inner),
                        pt(a.cos() * outer, a.sin() * outer),
                    ],
                    Stroke::new(sw * 1.15, color),
                );
            }
        }
        Icon::Shield | Icon::ShieldCheck | Icon::ShieldAlert => {
            let pts = [
                (-0.56, -0.48),
                (0.0, -0.66),
                (0.56, -0.48),
                (0.56, 0.06),
                (0.36, 0.42),
                (0.0, 0.66),
                (-0.36, 0.42),
                (-0.56, 0.06),
            ];
            closed(&pts);
            if matches!(icon, Icon::ShieldCheck) {
                line(&[(-0.26, 0.02), (-0.04, 0.24), (0.30, -0.18)]);
            } else if matches!(icon, Icon::ShieldAlert) {
                painter.line_segment([pt(0.0, -0.24), pt(0.0, 0.14)], stroke);
                painter.circle_filled(pt(0.0, 0.36), sw * 0.72, color);
            }
        }
        Icon::Search => {
            painter.circle_stroke(pt(-0.12, -0.12), s * 0.46, stroke);
            painter.line_segment(
                [pt(0.22, 0.22), pt(0.62, 0.62)],
                Stroke::new(sw * 1.15, color),
            );
        }
        Icon::Folder => {
            closed(&[
                (-0.62, -0.44),
                (-0.16, -0.44),
                (-0.02, -0.26),
                (0.62, -0.26),
                (0.62, 0.46),
                (-0.62, 0.46),
            ]);
            painter.line_segment(
                [pt(-0.62, -0.04), pt(0.62, -0.04)],
                Stroke::new(sw * 0.7, fade(color, 150)),
            );
        }
        Icon::Copy => {
            let r = CornerRadius::same((s * 0.18).max(1.0) as u8);
            painter.rect_stroke(
                Rect::from_min_max(pt(-0.56, -0.56), pt(0.24, 0.24)),
                r,
                Stroke::new(sw * 0.9, color),
                StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(pt(-0.24, -0.24), pt(0.56, 0.56)),
                r,
                Stroke::new(sw * 0.9, color),
                StrokeKind::Middle,
            );
        }
        Icon::Refresh => {
            let mut pts = Vec::new();
            let start = -2.4_f32;
            let sweep = 4.7_f32;
            for i in 0..=22 {
                let a = start + sweep * (i as f32 / 22.0);
                pts.push(pt(a.cos() * 0.55, a.sin() * 0.55));
            }
            painter.add(Shape::line(pts, stroke));
            let end_a = start + sweep;
            let ex = end_a.cos() * 0.55;
            let ey = end_a.sin() * 0.55;
            line(&[(ex - 0.28, ey - 0.06), (ex, ey), (ex - 0.08, ey - 0.30)]);
        }
        Icon::Close => {
            painter.line_segment([pt(-0.48, -0.48), pt(0.48, 0.48)], stroke);
            painter.line_segment([pt(0.48, -0.48), pt(-0.48, 0.48)], stroke);
        }
        Icon::Check => {
            line(&[(-0.56, 0.02), (-0.16, 0.42), (0.58, -0.42)]);
        }
        Icon::Clock => {
            painter.circle_stroke(c, s * 0.58, stroke);
            line(&[(0.0, -0.34), (0.0, 0.04), (0.26, 0.22)]);
        }
        Icon::Alert => {
            closed(&[(0.0, -0.58), (0.64, 0.52), (-0.64, 0.52)]);
            painter.line_segment([pt(0.0, -0.2), pt(0.0, 0.16)], stroke);
            painter.circle_filled(pt(0.0, 0.34), sw * 0.7, color);
        }
        Icon::ChevronRight => {
            line(&[(-0.22, -0.48), (0.26, 0.0), (-0.22, 0.48)]);
        }
        Icon::Globe => {
            painter.circle_stroke(c, s * 0.6, stroke);
            let rx = 0.28 * s;
            for i in 0..=18 {
                let a = i as f32 * std::f32::consts::TAU / 18.0;
                // ellipse drawn as segments below
                let _ = a;
            }
            let mut ellipse = Vec::new();
            for i in 0..=20 {
                let a = i as f32 * std::f32::consts::TAU / 20.0;
                ellipse.push(Pos2::new(c.x + a.cos() * rx, c.y + a.sin() * s * 0.6));
            }
            painter.add(Shape::line(ellipse, Stroke::new(sw * 0.8, color)));
            painter.line_segment([pt(-0.6, 0.0), pt(0.6, 0.0)], Stroke::new(sw * 0.8, color));
        }
        Icon::External => {
            closed(&[
                (-0.2, -0.5),
                (-0.58, -0.5),
                (-0.58, 0.58),
                (0.5, 0.58),
                (0.5, 0.2),
            ]);
            painter.line_segment([pt(0.0, 0.0), pt(0.58, -0.58)], stroke);
            line(&[(0.14, -0.58), (0.58, -0.58), (0.58, -0.14)]);
        }
        Icon::Lock => {
            let r = CornerRadius::same((s * 0.16).max(1.0) as u8);
            painter.rect_filled(Rect::from_min_max(pt(-0.5, -0.08), pt(0.5, 0.6)), r, color);
            let mut arc = Vec::new();
            for i in 0..=14 {
                let a = std::f32::consts::PI + std::f32::consts::PI * (i as f32 / 14.0);
                arc.push(pt(a.cos() * 0.34, -0.08 + a.sin() * 0.34));
            }
            painter.add(Shape::line(arc, Stroke::new(sw * 1.05, color)));
            painter.circle_filled(pt(0.0, 0.26), sw * 0.7, PANEL);
        }
        Icon::File => {
            closed(&[
                (-0.46, -0.64),
                (0.12, -0.64),
                (0.48, -0.26),
                (0.48, 0.64),
                (-0.46, 0.64),
            ]);
            line(&[(0.12, -0.64), (0.12, -0.26), (0.48, -0.26)]);
        }
        Icon::Download => {
            painter.line_segment([pt(0.0, -0.56), pt(0.0, 0.26)], stroke);
            line(&[(-0.32, -0.04), (0.0, 0.28), (0.32, -0.04)]);
            painter.line_segment([pt(-0.48, 0.56), pt(0.48, 0.56)], stroke);
        }
        Icon::Upload => {
            painter.line_segment([pt(0.0, 0.34), pt(0.0, -0.48)], stroke);
            line(&[(-0.32, -0.16), (0.0, -0.48), (0.32, -0.16)]);
            painter.line_segment([pt(-0.48, 0.56), pt(0.48, 0.56)], stroke);
        }
    }
}

/// Cached texture id for the bundled OxidBit mark (loaded once per egui context).
pub fn logo_texture(ctx: &egui::Context) -> egui::TextureId {
    let slot = egui::Id::unique("ox_logo_texture_handle");
    if let Some(handle) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(slot)) {
        return handle.id();
    }
    let bytes = include_bytes!("../../../assets/oxidbit-icon.png");
    let image = image::load_from_memory(bytes)
        .expect("bundled OxidBit logo must decode")
        .to_rgba8();
    let (w, h) = (image.width() as usize, image.height() as usize);
    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], image.as_raw());
    let handle = ctx.load_texture("oxidbit_logo", color, egui::TextureOptions::LINEAR);
    let id = handle.id();
    ctx.data_mut(|d| d.insert_temp(slot, handle));
    id
}

/// Paint the bundled OxidBit logo into `rect` (transparent background).
pub fn paint_logo(painter: &Painter, rect: Rect) {
    let id = logo_texture(painter.ctx());
    painter.image(
        id,
        rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

// ---------------------------------------------------------------------------
// Custom widgets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    DangerGhost,
}

fn button_palette(
    kind: ButtonKind,
    hovered: bool,
    pressed: bool,
    enabled: bool,
) -> (Color32, Color32, Option<Color32>) {
    let (bg, fg, border) = match kind {
        ButtonKind::Primary => {
            let bg = if pressed {
                ACCENT_PRESSED
            } else if hovered {
                ACCENT_HOVER
            } else {
                ACCENT
            };
            (bg, ON_ACCENT, None)
        }
        ButtonKind::Secondary => {
            let bg = if pressed {
                BG_MAIN
            } else if hovered {
                HOVER
            } else {
                PANEL2
            };
            let border = if hovered { BORDER_STRONG } else { BORDER };
            (bg, if hovered { TEXT } else { TEXT_SOFT }, Some(border))
        }
        ButtonKind::Ghost => {
            if hovered || pressed {
                (if pressed { BG_MAIN } else { PANEL2 }, TEXT, Some(BORDER))
            } else {
                (Color32::TRANSPARENT, MUTED, None)
            }
        }
        ButtonKind::Danger => {
            let bg = if pressed {
                Color32::from_rgb(178, 48, 70)
            } else if hovered {
                Color32::from_rgb(214, 62, 86)
            } else {
                Color32::from_rgb(196, 54, 78)
            };
            (bg, WHITE, None)
        }
        ButtonKind::DangerGhost => {
            if hovered || pressed {
                (RED_SOFT, RED, Some(RED_BORDER))
            } else {
                (Color32::TRANSPARENT, fade(RED, 220), None)
            }
        }
    };
    if enabled {
        (bg, fg, border)
    } else {
        let bg = if bg == Color32::TRANSPARENT {
            bg
        } else {
            fade(bg, 70)
        };
        (bg, fade(fg, 90), border.map(|b| fade(b, 70)))
    }
}

pub fn button_sized(
    ui: &mut Ui,
    text: &str,
    icon: Option<Icon>,
    kind: ButtonKind,
    enabled: bool,
    height: f32,
    font_size: f32,
    min_width: f32,
) -> Response {
    let font = f_semi(font_size);
    let icon_size = if height >= 28.0 { 14.0 } else { 12.0 };
    let pad = if height >= 28.0 { 12.0 } else { 9.0 };
    let text_w = measure(ui.painter(), text, &font);
    let has_icon = icon.is_some();
    let gap = if has_icon && !text.is_empty() {
        6.0
    } else {
        0.0
    };
    let content_w = text_w + if has_icon { icon_size } else { 0.0 } + gap;
    let width = (content_w + pad * 2.0).max(min_width).max(height);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (bg, fg, border) = button_palette(kind, hovered, pressed, enabled);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(6), bg);
    }
    if let Some(b) = border {
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, b),
            StrokeKind::Inside,
        );
    }
    let mut x = rect.center().x - content_w * 0.5;
    if let Some(ic) = icon {
        let ir = Rect::from_center_size(
            Pos2::new(x + icon_size * 0.5, rect.center().y),
            Vec2::splat(icon_size),
        );
        paint_icon(painter, ir, ic, fg);
        x += icon_size + gap;
    }
    if !text.is_empty() {
        painter.text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            font,
            fg,
        );
    }
    if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    }
}

pub fn button(
    ui: &mut Ui,
    text: &str,
    icon: Option<Icon>,
    kind: ButtonKind,
    enabled: bool,
) -> Response {
    button_sized(ui, text, icon, kind, enabled, 30.0, 12.5, 0.0)
}

pub fn small_button(
    ui: &mut Ui,
    text: &str,
    icon: Option<Icon>,
    kind: ButtonKind,
    enabled: bool,
) -> Response {
    button_sized(ui, text, icon, kind, enabled, 25.0, 11.5, 0.0)
}

pub fn button_full(
    ui: &mut Ui,
    text: &str,
    icon: Option<Icon>,
    kind: ButtonKind,
    enabled: bool,
    width: f32,
) -> Response {
    button_sized(ui, text, icon, kind, enabled, 32.0, 12.5, width)
}

pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    tooltip: Option<&str>,
    kind: ButtonKind,
    enabled: bool,
    size: f32,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (bg, fg, border) = button_palette(kind, hovered, pressed, enabled);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(6), bg);
    }
    if let Some(b) = border {
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, b),
            StrokeKind::Inside,
        );
    }
    let icon_size = (size * 0.52).clamp(11.0, 17.0);
    let ir = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
    paint_icon(painter, ir, icon, fg);
    let resp = if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    if let Some(t) = tooltip {
        resp.on_hover_text(t)
    } else {
        resp
    }
}

/// Toggle switch that mutates `value` when clicked.
pub fn toggle(ui: &mut Ui, value: &mut bool, enabled: bool) -> Response {
    let size = Vec2::new(36.0, 20.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if enabled && resp.clicked() {
        *value = !*value;
    }
    let on = *value;
    let hovered = enabled && resp.hovered();
    let painter = ui.painter();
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
    painter.rect_filled(rect, CornerRadius::same(10), track);
    if !on {
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, if hovered { BORDER_STRONG } else { BORDER }),
            StrokeKind::Inside,
        );
    }
    let knob_x = if on {
        rect.right() - 10.0
    } else {
        rect.left() + 10.0
    };
    let knob_color = if enabled {
        if on {
            WHITE
        } else {
            TEXT_SOFT
        }
    } else {
        FAINT
    };
    painter.circle_filled(Pos2::new(knob_x, rect.center().y), 7.0, knob_color);
    let resp = if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    resp
}

pub fn text_input(
    ui: &mut Ui,
    id_salt: &str,
    value: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    let id = ui.make_persistent_id(id_salt);
    let focused = ui.memory(|m| m.has_focus(id));
    let stroke = if focused { TEAL } else { BORDER };
    let frame = egui::Frame::NONE
        .fill(INPUT)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(10, 10, 6, 6));
    ui.add(
        egui::TextEdit::singleline(value)
            .id(id)
            .frame(frame)
            .desired_width(width)
            .text_color(TEXT)
            .font(f_reg(12.5))
            .hint_text(egui::RichText::new(hint).color(FAINT)),
    )
}

pub fn text_area(
    ui: &mut Ui,
    id_salt: &str,
    value: &mut String,
    hint: &str,
    width: f32,
    rows: usize,
) -> Response {
    let id = ui.make_persistent_id(id_salt);
    let focused = ui.memory(|m| m.has_focus(id));
    let stroke = if focused { TEAL } else { BORDER };
    let frame = egui::Frame::NONE
        .fill(INPUT)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(10, 10, 8, 8));
    ui.add(
        egui::TextEdit::multiline(value)
            .id(id)
            .frame(frame)
            .desired_width(width)
            .desired_rows(rows)
            .text_color(TEXT)
            .font(f_mono(12.0))
            .hint_text(egui::RichText::new(hint).color(FAINT)),
    )
}

pub fn spinner(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_spinner_at(
        ui.painter(),
        rect.center(),
        size,
        color,
        ui.input(|i| i.time) as f32,
    );
}

pub fn paint_spinner_at(painter: &Painter, center: Pos2, size: f32, color: Color32, time: f32) {
    let r = size * 0.5 - 1.0;
    let start = time * 3.4;
    let mut prev: Option<Pos2> = None;
    for i in 0..=20 {
        let t = i as f32 / 20.0;
        let a = start + t * 4.4;
        let alpha = (t * 255.0).clamp(30.0, 255.0) as u8;
        let p = Pos2::new(center.x + a.cos() * r, center.y + a.sin() * r);
        if let Some(q) = prev {
            painter.line_segment([q, p], Stroke::new(1.8, fade(color, alpha)));
        }
        prev = Some(p);
    }
}

/// Small status check / cross / pending circle used in lists.
pub fn paint_check_circle(painter: &Painter, center: Pos2, ok: Option<bool>, size: f32) {
    let r = size * 0.5;
    let (color, bg) = match ok {
        Some(true) => (GREEN, GREEN_SOFT),
        Some(false) => (RED, RED_SOFT),
        None => (YELLOW, YELLOW_SOFT),
    };
    painter.circle_filled(center, r, bg);
    match ok {
        Some(true) => {
            let stroke = Stroke::new(1.6, color);
            painter.add(Shape::line(
                vec![
                    Pos2::new(center.x - r * 0.42, center.y + r * 0.02),
                    Pos2::new(center.x - r * 0.1, center.y + r * 0.34),
                    Pos2::new(center.x + r * 0.46, center.y - r * 0.32),
                ],
                stroke,
            ));
        }
        Some(false) => {
            let stroke = Stroke::new(1.6, color);
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.34, center.y - r * 0.34),
                    Pos2::new(center.x + r * 0.34, center.y + r * 0.34),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.34, center.y - r * 0.34),
                    Pos2::new(center.x - r * 0.34, center.y + r * 0.34),
                ],
                stroke,
            );
        }
        None => {
            let stroke = Stroke::new(1.4, fade(color, 180));
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.38, center.y),
                    Pos2::new(center.x + r * 0.38, center.y),
                ],
                stroke,
            );
        }
    }
}
