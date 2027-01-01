//! Settings view with a locally edited draft, validation and backend sync.

use crate::app::{banner, page_header};
use crate::theme::*;
use crate::*;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Layout, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

#[derive(Clone, Debug)]
pub struct SettingsState {
    base: SettingsUi,
    draft: SettingsUi,
    rev: u64,
    initialized: bool,
    last_platform_handler: bool,
    port_text: String,
    down_text: String,
    up_text: String,
    peers_text: String,
    refresh_text: String,
    max_downloads_text: String,
    max_seeds_text: String,
    seed_ratio_text: String,
    seed_time_text: String,
    schedule_start_text: String,
    schedule_stop_text: String,
    error: Option<String>,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            base: SettingsUi::default(),
            draft: SettingsUi::default(),
            rev: 0,
            initialized: false,
            last_platform_handler: false,
            port_text: String::new(),
            down_text: String::new(),
            up_text: String::new(),
            peers_text: String::new(),
            refresh_text: String::new(),
            max_downloads_text: String::new(),
            max_seeds_text: String::new(),
            seed_ratio_text: String::new(),
            seed_time_text: String::new(),
            schedule_start_text: String::new(),
            schedule_stop_text: String::new(),
            error: None,
        }
    }
}

impl SettingsState {
    pub fn new(model: &UiModel) -> Self {
        let mut s = Self::default();
        let handlers = platform_handlers_registered(model);
        s.full_sync(&model.settings, model.settings_rev, handlers);
        // Also respect a settings flag that is ahead of the platform status.
        if model.settings.magnet_handler_registered && !s.draft.magnet_handler_registered {
            s.draft.magnet_handler_registered = true;
            s.base.magnet_handler_registered = true;
            s.last_platform_handler = true;
        }
        s
    }

    fn full_sync(&mut self, src: &SettingsUi, rev: u64, platform_handler: bool) {
        self.base = src.clone();
        self.draft = src.clone();
        self.rev = rev;
        self.initialized = true;
        self.last_platform_handler = platform_handler;
        if platform_handler != self.draft.magnet_handler_registered {
            self.draft.magnet_handler_registered = platform_handler;
            self.base.magnet_handler_registered = platform_handler;
        }
        self.fill_texts();
        self.error = None;
    }

    fn fill_texts(&mut self) {
        let src = &self.base;
        self.port_text = src.listen_port.to_string();
        self.down_text = src.download_limit_kib.to_string();
        self.up_text = src.upload_limit_kib.to_string();
        self.peers_text = src.max_peers_per_torrent.to_string();
        self.refresh_text = src.tracker_refresh_hours.to_string();
        self.max_downloads_text = src.max_active_downloads.to_string();
        self.max_seeds_text = src.max_active_seeds.to_string();
        self.seed_ratio_text = src.seed_ratio_limit.to_string();
        self.seed_time_text = src.seed_time_limit_minutes.to_string();
        self.schedule_start_text = src.schedule_start_hour.to_string();
        self.schedule_stop_text = src.schedule_stop_hour.to_string();
    }

    /// Merge backend changes while preserving unrelated unsaved local edits.
    fn apply_model(&mut self, model: &UiModel) {
        if !self.initialized {
            let handlers = platform_handlers_registered(model);
            self.full_sync(&model.settings, model.settings_rev, handlers);
            return;
        }
        let handlers = platform_handlers_registered(model);
        if handlers != self.last_platform_handler {
            self.last_platform_handler = handlers;
            self.draft.magnet_handler_registered = handlers;
            self.base.magnet_handler_registered = handlers;
        }
        if model.settings_rev != self.rev {
            let new = &model.settings;
            let old = &self.base;
            if new.download_dir != old.download_dir {
                self.draft.download_dir = new.download_dir.clone();
            }
            if new.listen_port != old.listen_port {
                self.draft.listen_port = new.listen_port;
                self.port_text = new.listen_port.to_string();
            }
            if new.download_limit_kib != old.download_limit_kib {
                self.draft.download_limit_kib = new.download_limit_kib;
                self.down_text = new.download_limit_kib.to_string();
            }
            if new.upload_limit_kib != old.upload_limit_kib {
                self.draft.upload_limit_kib = new.upload_limit_kib;
                self.up_text = new.upload_limit_kib.to_string();
            }
            if new.max_peers_per_torrent != old.max_peers_per_torrent {
                self.draft.max_peers_per_torrent = new.max_peers_per_torrent;
                self.peers_text = new.max_peers_per_torrent.to_string();
            }
            if new.dht_enabled != old.dht_enabled {
                self.draft.dht_enabled = new.dht_enabled;
            }
            if new.lsd_enabled != old.lsd_enabled {
                self.draft.lsd_enabled = new.lsd_enabled;
            }
            if new.ipv4_only != old.ipv4_only {
                self.draft.ipv4_only = new.ipv4_only;
            }
            if new.tracker_refresh_hours != old.tracker_refresh_hours {
                self.draft.tracker_refresh_hours = new.tracker_refresh_hours;
                self.refresh_text = new.tracker_refresh_hours.to_string();
            }
            if new.peer_encryption != old.peer_encryption {
                self.draft.peer_encryption = new.peer_encryption;
            }
            if new.start_minimized != old.start_minimized {
                self.draft.start_minimized = new.start_minimized;
            }
            if new.minimize_to_tray != old.minimize_to_tray {
                self.draft.minimize_to_tray = new.minimize_to_tray;
            }
            if new.close_to_tray != old.close_to_tray {
                self.draft.close_to_tray = new.close_to_tray;
            }
            if new.show_tray_icon != old.show_tray_icon {
                self.draft.show_tray_icon = new.show_tray_icon;
            }
            if new.start_with_windows != old.start_with_windows {
                self.draft.start_with_windows = new.start_with_windows;
            }
            // The backend bumps settings_rev after a handler action. Sync the
            // draft from the real platform state even when the result is still
            // false (for example if only one of the two handlers registered).
            let handlers = platform_handlers_registered(model);
            if new.magnet_handler_registered != old.magnet_handler_registered
                || self.draft.magnet_handler_registered != handlers
            {
                self.draft.magnet_handler_registered = handlers;
                self.last_platform_handler = handlers;
            }
            if new.show_external_ip != old.show_external_ip {
                self.draft.show_external_ip = new.show_external_ip;
            }
            if new.show_health_column != old.show_health_column {
                self.draft.show_health_column = new.show_health_column;
            }
            if new.watch_folder_enabled != old.watch_folder_enabled {
                self.draft.watch_folder_enabled = new.watch_folder_enabled;
            }
            if new.watch_folder != old.watch_folder {
                self.draft.watch_folder = new.watch_folder.clone();
            }
            if new.rss_feeds != old.rss_feeds {
                self.draft.rss_feeds = new.rss_feeds.clone();
            }
            if new.rss_filter != old.rss_filter {
                self.draft.rss_filter = new.rss_filter.clone();
            }
            if new.max_active_downloads != old.max_active_downloads {
                self.draft.max_active_downloads = new.max_active_downloads;
                self.max_downloads_text = new.max_active_downloads.to_string();
            }
            if new.max_active_seeds != old.max_active_seeds {
                self.draft.max_active_seeds = new.max_active_seeds;
                self.max_seeds_text = new.max_active_seeds.to_string();
            }
            if new.seed_ratio_limit != old.seed_ratio_limit {
                self.draft.seed_ratio_limit = new.seed_ratio_limit;
                self.seed_ratio_text = new.seed_ratio_limit.to_string();
            }
            if new.seed_time_limit_minutes != old.seed_time_limit_minutes {
                self.draft.seed_time_limit_minutes = new.seed_time_limit_minutes;
                self.seed_time_text = new.seed_time_limit_minutes.to_string();
            }
            if new.schedule_enabled != old.schedule_enabled {
                self.draft.schedule_enabled = new.schedule_enabled;
            }
            if new.schedule_start_hour != old.schedule_start_hour {
                self.draft.schedule_start_hour = new.schedule_start_hour;
                self.schedule_start_text = new.schedule_start_hour.to_string();
            }
            if new.schedule_stop_hour != old.schedule_stop_hour {
                self.draft.schedule_stop_hour = new.schedule_stop_hour;
                self.schedule_stop_text = new.schedule_stop_hour.to_string();
            }
            if new.notify_on_completion != old.notify_on_completion {
                self.draft.notify_on_completion = new.notify_on_completion;
            }
            if new.open_folder_on_completion != old.open_folder_on_completion {
                self.draft.open_folder_on_completion = new.open_folder_on_completion;
            }
            if new.bind_interface != old.bind_interface {
                self.draft.bind_interface = new.bind_interface.clone();
            }
            if new.proxy_url != old.proxy_url {
                self.draft.proxy_url = new.proxy_url.clone();
            }
            if new.pex_enabled != old.pex_enabled {
                self.draft.pex_enabled = new.pex_enabled;
            }
            if new.move_completed_enabled != old.move_completed_enabled {
                self.draft.move_completed_enabled = new.move_completed_enabled;
            }
            if new.move_completed_dir != old.move_completed_dir {
                self.draft.move_completed_dir = new.move_completed_dir.clone();
            }
            if new.extract_completed_enabled != old.extract_completed_enabled {
                self.draft.extract_completed_enabled = new.extract_completed_enabled;
            }
            if new.language != old.language {
                self.draft.language = new.language;
            }
            self.base = new.clone();
            self.rev = model.settings_rev;
        }
    }

    fn collect(&self) -> Result<SettingsUi, String> {
        let mut out = self.draft.clone();
        out.download_dir = out.download_dir.trim().to_owned();
        if out.download_dir.is_empty() {
            return Err("Download folder cannot be empty.".to_owned());
        }
        let port: u32 = self
            .port_text
            .trim()
            .parse()
            .map_err(|_| "Listen port must be a number between 1024 and 65535.".to_owned())?;
        if !(1024..=65535).contains(&port) {
            return Err("Listen port must be between 1024 and 65535.".to_owned());
        }
        out.listen_port = port as u16;
        let down: u32 = self.down_text.trim().parse().map_err(|_| {
            "Download limit must be a whole number in KiB/s (0 = unlimited).".to_owned()
        })?;
        if down > 10_000_000 {
            return Err("Download limit is too large. Use KiB/s (0 = unlimited).".to_owned());
        }
        out.download_limit_kib = down;
        let up: u32 = self.up_text.trim().parse().map_err(|_| {
            "Upload limit must be a whole number in KiB/s (0 = unlimited).".to_owned()
        })?;
        if up > 10_000_000 {
            return Err("Upload limit is too large. Use KiB/s (0 = unlimited).".to_owned());
        }
        out.upload_limit_kib = up;
        let peers: u32 = self
            .peers_text
            .trim()
            .parse()
            .map_err(|_| "Max peers must be a whole number (0 = auto).".to_owned())?;
        if peers > 5000 {
            return Err("Max peers per torrent must be between 0 and 5000 (0 = auto).".to_owned());
        }
        out.max_peers_per_torrent = peers;
        let refresh: u32 = self.refresh_text.trim().parse().map_err(|_| {
            "Tracker refresh interval must be a whole number of hours (0 = manual).".to_owned()
        })?;
        if refresh > 168 {
            return Err("Tracker refresh interval must be between 0 and 168 hours.".to_owned());
        }
        out.tracker_refresh_hours = refresh;

        let max_downloads: u32 = self.max_downloads_text.trim().parse().map_err(|_| {
            "Max active downloads must be a whole number (0 = unlimited).".to_owned()
        })?;
        if max_downloads > 1000 {
            return Err("Max active downloads must be between 0 and 1000 (0 = unlimited).".to_owned());
        }
        out.max_active_downloads = max_downloads;
        let max_seeds: u32 = self.max_seeds_text.trim().parse().map_err(|_| {
            "Max active seeds must be a whole number (0 = unlimited).".to_owned()
        })?;
        if max_seeds > 1000 {
            return Err("Max active seeds must be between 0 and 1000 (0 = unlimited).".to_owned());
        }
        out.max_active_seeds = max_seeds;
        let seed_ratio: f64 = self.seed_ratio_text.trim().parse().map_err(|_| {
            "Seed ratio limit must be a number (0 = off).".to_owned()
        })?;
        if !seed_ratio.is_finite() || !(0.0..=100.0).contains(&seed_ratio) {
            return Err("Seed ratio limit must be between 0 and 100 (0 = off).".to_owned());
        }
        out.seed_ratio_limit = seed_ratio;
        let seed_time: u32 = self.seed_time_text.trim().parse().map_err(|_| {
            "Seed time limit must be a whole number of minutes (0 = off).".to_owned()
        })?;
        if seed_time > 525_600 {
            return Err("Seed time limit must be at most 525,600 minutes (1 year).".to_owned());
        }
        out.seed_time_limit_minutes = seed_time;
        let start_hour: u32 = self.schedule_start_text.trim().parse().map_err(|_| {
            "Schedule start hour must be a number between 0 and 23.".to_owned()
        })?;
        if start_hour > 23 {
            return Err("Schedule start hour must be between 0 and 23.".to_owned());
        }
        out.schedule_start_hour = start_hour as u8;
        let stop_hour: u32 = self.schedule_stop_text.trim().parse().map_err(|_| {
            "Schedule stop hour must be a number between 0 and 23.".to_owned()
        })?;
        if stop_hour > 23 {
            return Err("Schedule stop hour must be between 0 and 23.".to_owned());
        }
        out.schedule_stop_hour = stop_hour as u8;

        out.watch_folder = out.watch_folder.trim().to_owned();
        if out.watch_folder_enabled && out.watch_folder.is_empty() {
            return Err("Choose a watch folder or turn off Watch folder.".to_owned());
        }
        let rss_lines: Vec<&str> = out
            .rss_feeds
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if rss_lines.len() > 32 {
            return Err("Use at most 32 RSS feeds.".to_owned());
        }
        if rss_lines
            .iter()
            .any(|url| (!url.starts_with("https://") && !url.starts_with("http://")) || url.len() > 2048)
        {
            return Err("RSS feeds must be http:// or https:// URLs, one per line.".to_owned());
        }
        out.rss_feeds = rss_lines.join("\n");
        out.rss_filter = out.rss_filter.trim().to_owned();
        if out.rss_filter.chars().count() > 200 {
            return Err("RSS filter must be at most 200 characters.".to_owned());
        }
        out.bind_interface = out.bind_interface.trim().to_owned();
        if out.bind_interface.len() > 128 || out.bind_interface.chars().any(char::is_control) {
            return Err("Interface name must be at most 128 characters.".to_owned());
        }
        out.proxy_url = out.proxy_url.trim().to_owned();
        if !out.proxy_url.is_empty()
            && (!out.proxy_url.starts_with("socks5://") || out.proxy_url.len() > 512)
        {
            return Err("Proxy URL must start with socks5:// and be at most 512 characters.".to_owned());
        }
        out.move_completed_dir = out.move_completed_dir.trim().to_owned();
        if out.move_completed_enabled && out.move_completed_dir.is_empty() {
            return Err(
                "Choose a folder for completed downloads or turn off Move completed downloads."
                    .to_owned(),
            );
        }
        if out.move_completed_dir.chars().count() > 4096 {
            return Err("Move completed folder must be at most 4096 characters.".to_owned());
        }
        Ok(out)
    }

    fn dirty(&self) -> bool {
        match self.collect() {
            Ok(d) => d != self.base,
            Err(_) => true,
        }
    }

    fn reset(&mut self) {
        self.draft = self.base.clone();
        self.fill_texts();
        self.error = None;
    }

    fn save(&mut self, actions: &mut Vec<UiAction>) {
        match self.collect() {
            Ok(d) => {
                self.error = None;
                actions.push(UiAction::SaveSettings(d));
            }
            Err(e) => {
                self.error = Some(e);
            }
        }
    }
}

pub(crate) fn settings_view(
    ui: &mut Ui,
    model: &UiModel,
    state: &mut SettingsState,
    actions: &mut Vec<UiAction>,
) {
    state.apply_model(model);
    let dirty = state.dirty();
    let version = if model.version.trim().is_empty() {
        env!("CARGO_PKG_VERSION")
    } else {
        model.version.trim()
    };

    let lang = state.draft.language;
    ScrollArea::vertical()
        .id_salt("ox_settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut save_clicked = false;
            let mut reset_clicked = false;

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    page_header(
                        ui,
                        tr(lang, "Settings"),
                        "Tune downloads, engine behavior and system integration.",
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        tr(lang, "Save Changes"),
                        Some(Icon::Check),
                        ButtonKind::Primary,
                        dirty,
                    )
                    .clicked()
                    {
                        save_clicked = true;
                    }
                    if button(
                        ui,
                        tr(lang, "Reset"),
                        Some(Icon::Refresh),
                        ButtonKind::Secondary,
                        dirty,
                    )
                    .clicked()
                    {
                        reset_clicked = true;
                    }
                    if dirty {
                        dot_pill(
                            ui,
                            tr(lang, "Unsaved changes"),
                            YELLOW,
                            YELLOW_SOFT,
                            Some(YELLOW_BORDER),
                            YELLOW,
                        );
                    } else {
                        dot_pill(
                            ui,
                            tr(lang, "All changes saved"),
                            GREEN,
                            GREEN_SOFT,
                            Some(GREEN_BORDER),
                            GREEN,
                        );
                    }
                });
            });
            ui.add_space(10.0);

            if let Some(err) = &state.error {
                banner(
                    ui,
                    Icon::Alert,
                    RED,
                    RED_SOFT,
                    RED_BORDER,
                    "Fix these settings before saving",
                    err,
                );
                ui.add_space(10.0);
            }

            let full_w = ui.available_width();
            let gap = 12.0;
            let left_w = ((full_w - gap) * 0.53).clamp(440.0, 900.0);
            let right_w = (full_w - gap - left_w).max(320.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        downloads_card(ui, state, actions);
                        ui.add_space(10.0);
                        connection_card(ui, state);
                        ui.add_space(10.0);
                        automation_card(ui, state);
                        ui.add_space(10.0);
                        completion_card(ui, state);
                    },
                );
                ui.add_space(gap);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(right_w);
                        language_card(ui, state);
                        ui.add_space(10.0);
                        privacy_card(ui, state);
                        ui.add_space(10.0);
                        trackers_card(ui, state);
                        ui.add_space(10.0);
                        logs_card(ui, state, actions);
                        ui.add_space(10.0);
                        crate::updates::updates_card(ui, version, &model.update, actions);
                        ui.add_space(10.0);
                        window_tray_card(ui, state);
                        ui.add_space(10.0);
                        handlers_card(ui, model, state, actions);
                        ui.add_space(10.0);
                        about_card(ui, version, model);
                    },
                );
            });
            ui.add_space(8.0);

            if save_clicked {
                state.save(actions);
            }
            if reset_clicked {
                state.reset();
            }
        });
}

pub(crate) fn settings_card(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    title: &str,
    add: impl FnOnce(&mut Ui),
) {
    Frame::NONE
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 14, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                ui.painter().rect_filled(ir, CornerRadius::same(6), PANEL2);
                paint_icon(ui.painter(), ir.shrink(6.0), icon, color);
                ui.add_space(2.0);
                ui.label(RichText::new(title).font(f_semi(14.0)).color(TEXT));
            });
            ui.add_space(10.0);
            add(ui);
        });
}

fn field_label(ui: &mut Ui, label: &str, hint: &str) {
    ui.label(RichText::new(label).font(f_semi(11.0)).color(TEXT_SOFT));
    if !hint.is_empty() {
        ui.label(RichText::new(hint).font(f_reg(10.5)).color(FAINT));
    }
}

fn numeric_field(ui: &mut Ui, id: &str, label: &str, hint: &str, value: &mut String) {
    let w = ui.available_width();
    field_label(ui, label, hint);
    ui.add_space(3.0);
    text_input(ui, id, value, "", (w - 22.0).max(60.0));
}

fn downloads_card(ui: &mut Ui, state: &mut SettingsState, actions: &mut Vec<UiAction>) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Download, TEAL, tr(lang, "Downloads"), |ui| {
        field_label(
            ui,
            "Download folder",
            "New torrents save here. Multi-file torrents get their own folder inside.",
        );
        ui.add_space(4.0);
        let w = ui.available_width();
        let browse_w = 84.0;
        let open_w = 32.0;
        let spacing = 6.0;
        let input_w = (w - browse_w - open_w - spacing * 2.0).max(140.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            text_input(
                ui,
                "ox_set_download_dir",
                &mut state.draft.download_dir,
                "C:\\Users\\you\\Downloads\\OxidBit",
                input_w - 20.0,
            );
            if button_sized(
                ui,
                tr(lang, "Browse"),
                Some(Icon::Folder),
                ButtonKind::Secondary,
                true,
                30.0,
                12.0,
                browse_w,
            )
            .clicked()
            {
                actions.push(UiAction::PickDownloadDir);
            }
            let can_open = !state.draft.download_dir.trim().is_empty();
            if icon_button(
                ui,
                Icon::External,
                Some("Open download folder"),
                ButtonKind::Secondary,
                can_open,
                30.0,
            )
            .clicked()
            {
                actions.push(UiAction::OpenPath(
                    state.draft.download_dir.trim().to_owned(),
                ));
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Tip: keep the folder on a drive with enough free space for the largest torrent.",
            )
            .font(f_reg(10.5))
            .color(FAINT),
        );
    });
}

fn connection_card(ui: &mut Ui, state: &mut SettingsState) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Globe, ACCENT, tr(lang, "Connection"), |ui| {
        ui.columns(2, |cols| {
            numeric_field(
                &mut cols[0],
                "ox_set_port",
                "Listen port",
                "TCP + UDP, 1024–65535",
                &mut state.port_text,
            );
            numeric_field(
                &mut cols[1],
                "ox_set_peers",
                "Max peers per torrent",
                "0 = automatic",
                &mut state.peers_text,
            );
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            numeric_field(
                &mut cols[0],
                "ox_set_down_limit",
                "Download limit (KiB/s)",
                "0 = unlimited",
                &mut state.down_text,
            );
            numeric_field(
                &mut cols[1],
                "ox_set_up_limit",
                "Upload limit (KiB/s)",
                "0 = unlimited",
                &mut state.up_text,
            );
        });
        ui.add_space(10.0);

        let w = ui.available_width();
        peer_encryption_row(ui, w, &mut state.draft.peer_encryption);
        ui.add_space(6.0);
        let mut changed = false;
        changed |= switch_row(
            ui,
            w,
            "DHT",
            "Find peers without a tracker. Needs UDP over your VPN or direct connection.",
            &mut state.draft.dht_enabled,
        );
        changed |= switch_row(
            ui,
            w,
            "Local Service Discovery",
            "Find peers on the same local network.",
            &mut state.draft.lsd_enabled,
        );
        changed |= switch_row(
            ui,
            w,
            tr(lang, "Peer exchange (PEX)"),
            tr(lang, "Allow peers to share peer addresses (BEP 11)."),
            &mut state.draft.pex_enabled,
        );
        changed |= switch_row(
            ui,
            w,
            "IPv4 only",
            "Avoids IPv6 leaks on networks with partial IPv6 support.",
            &mut state.draft.ipv4_only,
        );
        let _ = changed;

        ui.add_space(8.0);
        banner(
            ui,
            Icon::Alert,
            YELLOW,
            YELLOW_SOFT,
            YELLOW_BORDER,
            "NordVPN and port forwarding",
            "NordVPN does not offer port forwarding on shared IPs. Incoming connections can be limited, so some torrents show fewer seeds or slower speeds. Outgoing connections still work. Do not forward ports on your router for a VPN interface.",
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new("Changing the port, DHT, LSD, PEX, limits, peer encryption, interface binding or proxy restarts the torrent engine after the VPN gate verifies, or at once in direct mode.")
                .font(f_reg(10.5))
                .color(FAINT),
        );
    });
}

fn privacy_card(ui: &mut Ui, state: &mut SettingsState) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Shield, BLUE, tr(lang, "Network privacy"), |ui| {
        let w = (ui.available_width() - 22.0).max(60.0);
        field_label(
            ui,
            "Bind to interface",
            "Linux and macOS only; ignored on Windows. Example: wg0 or tun0. Leave empty to use the default route.",
        );
        ui.add_space(3.0);
        text_input(
            ui,
            "ox_set_bind_interface",
            &mut state.draft.bind_interface,
            "wg0 or tun0",
            w,
        );
        ui.add_space(8.0);
        field_label(
            ui,
            "SOCKS5 proxy",
            "Routes peer TCP connections through a proxy. Format: socks5://host:port. UDP trackers and DHT are not proxied. Leave empty for no proxy.",
        );
        ui.add_space(3.0);
        text_input(
            ui,
            "ox_set_proxy_url",
            &mut state.draft.proxy_url,
            "socks5://127.0.0.1:1080",
            w,
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new("Changes to the interface or proxy restart the torrent engine after the VPN gate verifies, or at once in direct mode.")
                .font(f_reg(10.5))
                .color(FAINT),
        );
    });
}

fn automation_card(ui: &mut Ui, state: &mut SettingsState) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Clock, TEAL, tr(lang, "Automation"), |ui| {
        let w = ui.available_width();
        switch_row(
            ui,
            w,
            "Watch folder",
            "Add new .torrent files from a folder automatically.",
            &mut state.draft.watch_folder_enabled,
        );
        field_label(
            ui,
            "Watch folder path",
            "OxidBit checks this folder while it runs and adds each new .torrent file once.",
        );
        ui.add_space(3.0);
        text_input(
            ui,
            "ox_set_watch_folder",
            &mut state.draft.watch_folder,
            "C:\\Users\\you\\Torrents\\watch",
            (w - 22.0).max(60.0),
        );
        ui.add_space(10.0);
        field_label(
            ui,
            "RSS feeds",
            "One http:// or https:// feed URL per line, up to 32 feeds. OxidBit polls about every 15 minutes.",
        );
        ui.add_space(3.0);
        text_area(
            ui,
            "ox_set_rss_feeds",
            &mut state.draft.rss_feeds,
            "https://example.com/feed.xml",
            (w - 22.0).max(60.0),
            3,
        );
        ui.add_space(8.0);
        field_label(
            ui,
            "RSS keyword filter",
            "Space-separated keywords. Empty accepts every item with a magnet or .torrent link.",
        );
        ui.add_space(3.0);
        text_input(
            ui,
            "ox_set_rss_filter",
            &mut state.draft.rss_filter,
            "linux iso 4k",
            (w - 22.0).max(60.0),
        );
        ui.add_space(10.0);
        ui.columns(2, |cols| {
            numeric_field(
                &mut cols[0],
                "ox_set_max_downloads",
                "Max active downloads",
                "0 = unlimited",
                &mut state.max_downloads_text,
            );
            numeric_field(
                &mut cols[1],
                "ox_set_max_seeds",
                "Max active seeds",
                "0 = unlimited",
                &mut state.max_seeds_text,
            );
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            numeric_field(
                &mut cols[0],
                "ox_set_seed_ratio",
                "Seed ratio limit",
                "0 = off. Decimals allowed, e.g. 1.5",
                &mut state.seed_ratio_text,
            );
            numeric_field(
                &mut cols[1],
                "ox_set_seed_time",
                "Seed time limit (minutes)",
                "0 = off",
                &mut state.seed_time_text,
            );
        });
        ui.add_space(8.0);
        switch_row(
            ui,
            w,
            "Schedule",
            "Pause transfers outside the daily window and resume them when it opens.",
            &mut state.draft.schedule_enabled,
        );
        ui.columns(2, |cols| {
            numeric_field(
                &mut cols[0],
                "ox_set_schedule_start",
                "Start hour (UTC)",
                "0-23",
                &mut state.schedule_start_text,
            );
            numeric_field(
                &mut cols[1],
                "ox_set_schedule_stop",
                "Stop hour (UTC)",
                "0-23. Start == stop means all day",
                &mut state.schedule_stop_text,
            );
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new("Queue limits, seed limits and the schedule apply while the torrent engine runs. Seed ratio is the session upload/download ratio.")
                .font(f_reg(10.5))
                .color(FAINT),
        );
    });
}

fn completion_card(ui: &mut Ui, state: &mut SettingsState) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Check, GREEN, tr(lang, "Completion"), |ui| {
        let w = ui.available_width();
        switch_row(
            ui,
            w,
            "Notify when a download finishes",
            "Show a system notification through the tray icon.",
            &mut state.draft.notify_on_completion,
        );
        switch_row(
            ui,
            w,
            "Open folder when a download finishes",
            "Open the completed torrent's folder in your file manager. Turn off to stay in OxidBit.",
            &mut state.draft.open_folder_on_completion,
        );
        ui.add_space(6.0);
        switch_row(
            ui,
            w,
            tr(lang, "Move completed downloads"),
            "Move finished torrent data out of the download folder, then remove the finished torrent from the list.",
            &mut state.draft.move_completed_enabled,
        );
        field_label(
            ui,
            tr(lang, "Move folder"),
            "Target folder. It must be outside the torrent download folder. Existing files are never overwritten.",
        );
        ui.add_space(3.0);
        text_input(
            ui,
            "ox_set_move_completed_dir",
            &mut state.draft.move_completed_dir,
            "D:\\\\Completed",
            (w - 22.0).max(60.0),
        );
        ui.add_space(8.0);
        switch_row(
            ui,
            w,
            tr(lang, "Extract completed archives"),
            tr(lang, "Extract .zip, .tar, .tar.gz and .gz archives next to the data."),
            &mut state.draft.extract_completed_enabled,
        );
    });
}

fn language_card(ui: &mut Ui, state: &mut SettingsState) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Globe, ACCENT, tr(lang, "Language"), |ui| {
        field_label(
            ui,
            tr(lang, "Interface language"),
            tr(lang, "Applies after saving settings."),
        );
        ui.add_space(4.0);
        let w = ui.available_width();
        let gap = 6.0;
        let btn_w = ((w - gap) * 0.5).max(70.0);
        for pair in LanguageUi::ALL.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &option in pair {
                    let selected = state.draft.language == option;
                    let kind = if selected {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    };
                    if button_full(ui, option.native_name(), None, kind, true, btn_w).clicked()
                        && !selected
                    {
                        state.draft.language = option;
                    }
                }
            });
            ui.add_space(4.0);
        }
    });
}

fn logs_card(ui: &mut Ui, state: &mut SettingsState, actions: &mut Vec<UiAction>) {
    let lang = state.draft.language;
    settings_card(ui, Icon::File, TEAL, tr(lang, "Logs and history"), |ui| {
        let w = ui.available_width();
        let gap = 6.0;
        let btn_w = ((w - gap * 2.0) / 3.0).max(90.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            if button_full(ui, tr(lang, "Open logs folder"), None, ButtonKind::Secondary, true, btn_w)
                .clicked()
            {
                actions.push(UiAction::OpenLogsFolder);
            }
            if button_full(ui, tr(lang, "Clear logs"), None, ButtonKind::Secondary, true, btn_w)
                .clicked()
            {
                actions.push(UiAction::ClearLogs);
            }
            if button_full(
                ui,
                tr(lang, "Clear speed history"),
                None,
                ButtonKind::Secondary,
                true,
                btn_w,
            )
            .clicked()
            {
                actions.push(UiAction::ClearHistory);
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(tr(lang, "Logs are stored locally in the OxidBit config folder."))
                .font(f_reg(10.5))
                .color(FAINT),
        );
    });
}

/// Peer encryption choice: Off, On (prefer), Forced (require).
fn peer_encryption_row(ui: &mut Ui, width: f32, value: &mut PeerEncryptionUi) {
    field_label(
        ui,
        "Peer encryption (MSE/PE)",
        "Like qBittorrent: Off, On (prefer encryption), or Forced (require encryption). Hides BitTorrent traffic from simple filtering. It is not a VPN.",
    );
    ui.add_space(5.0);
    let gap = 6.0;
    let btn_w = ((width - gap * 2.0) / 3.0).max(60.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (option, label) in [
            (PeerEncryptionUi::Off, "Off"),
            (PeerEncryptionUi::On, "On"),
            (PeerEncryptionUi::Forced, "Forced"),
        ] {
            let selected = *value == option;
            let kind = if selected {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            };
            if button_full(ui, label, None, kind, true, btn_w).clicked() && !selected {
                *value = option;
            }
        }
    });
    ui.add_space(4.0);
    let detail = match *value {
        PeerEncryptionUi::Off => {
            "Plain connections only. Peers that require encryption cannot connect."
        }
        PeerEncryptionUi::On => {
            "Uses MSE/PE when the peer supports it. Falls back to a plain connection if the peer does not."
        }
        PeerEncryptionUi::Forced => {
            "Encrypted connections only. Peers that cannot use MSE/PE are dropped, in both directions."
        }
    };
    ui.label(RichText::new(detail).font(f_reg(10.5)).color(FAINT));
}

fn trackers_card(ui: &mut Ui, state: &mut SettingsState) {
    let lang = state.draft.language;
    settings_card(ui, Icon::Globe, TEAL, tr(lang, "Trackers"), |ui| {
        let w = ((ui.available_width() * 0.42).clamp(130.0, 220.0) - 22.0).max(80.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                field_label(
                    ui,
                    "Auto-refresh interval (hours)",
                    "0 = manual only. Lists are fetched from GitHub and merged for new torrents.",
                );
                ui.add_space(3.0);
                text_input(ui, "ox_set_refresh", &mut state.refresh_text, "6", w);
            });
        });
        ui.add_space(5.0);
        ui.label(
            RichText::new("Refresh lists on the Trackers page at any time with Refresh Now.")
                .font(f_reg(10.5))
                .color(FAINT),
        );
    });
}

/// Magnets and .torrent files count as registered only when both handlers are.
fn platform_handlers_registered(model: &UiModel) -> bool {
    model.platform.magnet_handler_registered && model.platform.torrent_handler_registered
}

fn window_tray_card(ui: &mut Ui, state: &mut SettingsState) {
    let tray_note = if cfg!(windows) {
        "Minimize to tray and Close to tray apply to the title-bar buttons, Win+Down, Alt+F4 and the taskbar menu. The tray icon menu has Show OxidBit, Pause all, Resume all, Open download folder and Exit OxidBit."
    } else {
        "Minimize to tray and Close to tray apply to the title-bar buttons and the window manager's minimize and close actions. The tray icon menu has Show OxidBit, Pause all, Resume all, Open download folder and Exit OxidBit."
    };
    let lang = state.draft.language;
    settings_card(ui, Icon::Gear, BLUE, tr(lang, "Window and tray"), |ui| {
        let w = ui.available_width();
        switch_row(
            ui,
            w,
            "Minimize to tray",
            "Hide OxidBit in the tray when minimized. Turn off to minimize to the taskbar.",
            &mut state.draft.minimize_to_tray,
        );
        switch_row(
            ui,
            w,
            "Close to tray",
            "Hide OxidBit in the tray when closed. Turn off to exit when you close the window.",
            &mut state.draft.close_to_tray,
        );
        let start_minimized_hint = if state.draft.minimize_to_tray {
            "Launch OxidBit in the tray instead of showing the main window."
        } else {
            "Launch OxidBit minimized to the taskbar instead of showing the main window."
        };
        switch_row(
            ui,
            w,
            "Start minimized",
            start_minimized_hint,
            &mut state.draft.start_minimized,
        );
        switch_row(
            ui,
            w,
            "Show tray icon",
            "Show the OxidBit icon in the notification area. Turn off to use only the taskbar and exit when the window closes.",
            &mut state.draft.show_tray_icon,
        );
        if cfg!(windows) {
            switch_row(
                ui,
                w,
                "Start with Windows",
                "Launch OxidBit when you sign in to Windows. Start minimized decides whether it opens in the tray.",
                &mut state.draft.start_with_windows,
            );
        }
        ui.add_space(6.0);
        let (line, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
        ui.painter().line_segment(
            [line.left_center(), line.right_center()],
            Stroke::new(1.0, BORDER_SOFT),
        );
        ui.add_space(4.0);
        switch_row(
            ui,
            w,
            "Show external IP in status bar",
            "Shows your public IP at the bottom right when it is known, including Direct connection mode.",
            &mut state.draft.show_external_ip,
        );
        ui.add_space(6.0);
        ui.label(RichText::new(tray_note).font(f_reg(10.5)).color(FAINT));
    });
}

fn handlers_card(
    ui: &mut Ui,
    model: &UiModel,
    state: &mut SettingsState,
    actions: &mut Vec<UiAction>,
) {
    let card_title = if cfg!(windows) {
        "File handlers"
    } else if cfg!(target_os = "linux") {
        "Desktop integration"
    } else {
        "System integration"
    };
    let card_desc = if cfg!(windows) {
        "Register OxidBit for magnet: links and .torrent files in Windows."
    } else if cfg!(target_os = "linux") {
        "Register OxidBit for magnet: links and .torrent files with a desktop entry and xdg-mime."
    } else if cfg!(target_os = "macos") {
        "Registering OxidBit for magnet: links and .torrent files is not available on macOS in this version (it needs an app bundle Info.plist)."
    } else {
        "Registering OxidBit for magnet: links and .torrent files is not available on this platform yet."
    };
    let card_note = if cfg!(windows) {
        "Stored in your user profile (HKCU). No administrator rights needed. Adds OxidBit to the .torrent \"Open with\" list too."
    } else if cfg!(target_os = "linux") {
        "Writes ~/.local/share/applications/oxidbit.desktop and makes it the default handler with xdg-mime. No administrator rights needed."
    } else if cfg!(target_os = "macos") {
        "macOS sets file handlers from the app bundle Info.plist; runtime registration is not available in this version."
    } else {
        "File handler registration is not available on this platform."
    };
    settings_card(ui, Icon::File, TEAL, card_title, |ui| {
        let w = ui.available_width();
        if cfg!(any(windows, target_os = "linux")) {
            let mut handler = state.draft.magnet_handler_registered;
            let before = handler;
            switch_row(
                ui,
                w,
                "Open magnets and .torrent files with OxidBit",
                card_desc,
                &mut handler,
            );
            if handler != before {
                state.draft.magnet_handler_registered = handler;
                actions.push(UiAction::SetMagnetHandler(handler));
            }
        } else {
            // No runtime registration exists here, so do not show a dead switch.
            ui.label(RichText::new(card_desc).font(f_reg(10.5)).color(MUTED));
        }
        ui.horizontal_wrapped(|ui| {
            for (label, registered) in [
                ("Magnet links", model.platform.magnet_handler_registered),
                (".torrent files", model.platform.torrent_handler_registered),
            ] {
                if registered {
                    dot_pill(
                        ui,
                        &format!("{label} registered"),
                        GREEN,
                        GREEN_SOFT,
                        Some(GREEN_BORDER),
                        GREEN,
                    );
                } else {
                    dot_pill(
                        ui,
                        &format!("{label} not registered"),
                        MUTED,
                        PANEL2,
                        Some(BORDER),
                        FAINT,
                    );
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(card_note)
                .font(f_reg(10.5))
                .color(FAINT),
        );
    });
}

fn about_card(ui: &mut Ui, version: &str, model: &UiModel) {
    Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(margin(16, 16, 14, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (lr, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                paint_logo(ui.painter(), lr);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.add_space(-2.0);
                    ui.label(RichText::new("OxidBit").font(f_bold(16.0)).color(TEXT));
                    ui.label(
                        RichText::new(format!("Version {version}"))
                            .font(f_reg(11.0))
                            .color(MUTED),
                    );
                });
            });
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "A native Rust torrent client for Windows, Linux, and macOS with a direct connection mode, an optional VPN gate on Windows (NordVPN app or built-in WireGuard using official NordVPN configs), and automatic GitHub tracker lists.",
                    )
                    .font(f_reg(11.5))
                    .color(TEXT_SOFT),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                let tags: &[&str] = if cfg!(windows) {
                    &["Rust engine", "BoringTun + Wintun", "egui", "Windows"]
                } else if cfg!(target_os = "macos") {
                    &["Rust engine", "egui", "macOS"]
                } else {
                    &["Rust engine", "egui", "Linux"]
                };
                for tag in tags {
                    pill(ui, tag, MUTED, PANEL2, Some(BORDER));
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let admin = model.platform.is_admin || model.vpn.is_admin;
                dot_pill(
                    ui,
                    if admin { "Running as Administrator" } else { "Running as standard user" },
                    if admin { GREEN } else { MUTED },
                    if admin { GREEN_SOFT } else { PANEL2 },
                    Some(if admin { GREEN_BORDER } else { BORDER }),
                    if admin { GREEN } else { FAINT },
                );
            });
        });
}

/// Accessible name and description for a custom switch.
fn switch_accessibility<'a>(title: &'a str, desc: &'a str) -> (&'a str, &'a str) {
    (title.trim(), desc.trim())
}

/// Custom toggle row. Returns true when the value changed.
fn switch_row(ui: &mut Ui, width: f32, title: &str, desc: &str, value: &mut bool) -> bool {
    let height = 44.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let sw = Rect::from_min_size(
        Pos2::new(rect.right() - 38.0, rect.center().y - 10.0),
        Vec2::new(36.0, 20.0),
    );
    let hit = Rect::from_min_size(
        Pos2::new(sw.left() - 5.0, rect.top() + 4.0),
        Vec2::new(46.0, height - 8.0),
    );
    let resp = ui.interact(
        hit,
        ui.scope_id().with(("ox_set_switch", title)),
        Sense::click(),
    );
    let changed = resp.clicked();
    if changed {
        *value = !*value;
    }
    let on = *value;
    // Expose the painted switch to screen readers and UI Automation as a
    // named switch with a checked state and its description as help text.
    let (name, description) = switch_accessibility(title, desc);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), on, name)
    });
    let _ = ui
        .ctx()
        .accesskit_node_builder(resp.id, |node| node.set_description(description));
    let hovered = resp.hovered();
    let p = ui.painter().clone();
    if hovered {
        p.rect_filled(
            rect.shrink2(Vec2::new(0.0, 2.0)),
            CornerRadius::same(5),
            fade(ROW_HOVER, 140),
        );
    }
    let text_w = (sw.left() - rect.left() - 14.0).max(60.0);
    draw_fit(
        &p,
        Rect::from_min_max(
            Pos2::new(rect.left() + 2.0, rect.top() + 4.0),
            Pos2::new(rect.left() + 2.0 + text_w, rect.top() + 22.0),
        ),
        Align2::LEFT_CENTER,
        title,
        f_semi(12.0),
        TEXT,
    );
    draw_fit(
        &p,
        Rect::from_min_max(
            Pos2::new(rect.left() + 2.0, rect.top() + 22.0),
            Pos2::new(rect.left() + 2.0 + text_w, rect.top() + 39.0),
        ),
        Align2::LEFT_CENTER,
        desc,
        f_reg(10.8),
        MUTED,
    );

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
    p.rect_filled(sw, CornerRadius::same(10), track);
    if !on {
        p.rect_stroke(
            sw,
            CornerRadius::same(10),
            Stroke::new(1.0, if hovered { BORDER_STRONG } else { BORDER }),
            StrokeKind::Inside,
        );
    }
    let kx = if on {
        sw.right() - 10.0
    } else {
        sw.left() + 10.0
    };
    p.circle_filled(
        Pos2::new(kx, sw.center().y),
        7.0,
        if on { WHITE } else { TEXT_SOFT },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_switches_sync_into_the_settings_draft() {
        let mut model = UiModel::default();
        model.settings.download_dir = "C:/Downloads".to_owned();
        model.settings.listen_port = 51413;
        model.settings.minimize_to_tray = true;
        model.settings.close_to_tray = true;
        model.settings.show_tray_icon = true;
        model.settings.start_with_windows = false;
        model.settings_rev = 1;
        let mut state = SettingsState::new(&model);
        assert!(!state.dirty());

        // Turning tray options off and enabling startup saves them in the
        // draft; the backend stores them without an engine restart.
        state.draft.minimize_to_tray = false;
        state.draft.close_to_tray = false;
        state.draft.show_tray_icon = false;
        state.draft.start_with_windows = true;
        let mut actions = Vec::new();
        state.save(&mut actions);
        assert!(
            matches!(
                actions.as_slice(),
                [UiAction::SaveSettings(s)]
                    if !s.minimize_to_tray
                        && !s.close_to_tray
                        && !s.show_tray_icon
                        && s.start_with_windows
            ),
            "unexpected actions: {actions:?}"
        );

        // A model snapshot with the new saved values syncs into the draft.
        model.settings_rev = 2;
        model.settings.minimize_to_tray = false;
        model.settings.close_to_tray = false;
        model.settings.show_tray_icon = false;
        model.settings.start_with_windows = true;
        state.apply_model(&model);
        assert!(!state.dirty());
        let saved = state.collect().unwrap();
        assert!(!saved.minimize_to_tray);
        assert!(!saved.close_to_tray);
        assert!(!saved.show_tray_icon);
        assert!(saved.start_with_windows);
    }

    #[test]
    fn switch_accessibility_names_the_switch_and_describes_it() {
        let (name, description) = switch_accessibility(
            "Minimize to tray",
            "Hide OxidBit in the tray when minimized.",
        );
        assert_eq!(name, "Minimize to tray");
        assert_eq!(description, "Hide OxidBit in the tray when minimized.");
        assert_eq!(switch_accessibility("DHT", "  "), ("DHT", ""));
    }

    #[test]
    fn health_column_change_syncs_into_the_settings_draft() {
        let mut model = UiModel::default();
        model.settings.download_dir = "C:/Downloads".to_owned();
        model.settings.listen_port = 51413;
        model.settings.show_external_ip = true;
        model.settings.show_health_column = false;
        model.settings_rev = 1;
        let mut state = SettingsState::new(&model);
        state.apply_model(&model);
        assert!(!state.dirty());

        // Toggling the column in the transfers table bumps the settings
        // revision. The draft must take the new value so that opening Settings
        // does not look dirty and Save Changes does not turn the column off.
        model.settings_rev = 2;
        model.settings.show_health_column = true;
        state.apply_model(&model);
        assert!(!state.dirty());
        assert!(state.collect().unwrap().show_health_column);
        let mut actions = Vec::new();
        state.save(&mut actions);
        assert!(
            matches!(actions.as_slice(), [UiAction::SaveSettings(s)] if s.show_health_column),
            "unexpected actions: {actions:?}"
        );
    }
}
