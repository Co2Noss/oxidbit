//! GitHub Releases updater UI: the Settings card and the top-bar hint pill.

use crate::settings::settings_card;
use crate::theme::*;
use crate::*;
use eframe::egui::{
    Color32, CornerRadius, Frame, Label, RichText, ScrollArea, Sense, Stroke, Ui, Vec2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StatusStyle {
    pub label: &'static str,
    pub fg: Color32,
    pub bg: Color32,
    pub border: Color32,
    pub dot: Color32,
}

pub(crate) fn status_style(status: UpdateStatusUi) -> StatusStyle {
    match status {
        UpdateStatusUi::Idle => StatusStyle {
            label: "Not checked",
            fg: MUTED,
            bg: PANEL2,
            border: BORDER,
            dot: FAINT,
        },
        UpdateStatusUi::Checking => StatusStyle {
            label: "Checking…",
            fg: BLUE,
            bg: BLUE_SOFT,
            border: BORDER_STRONG,
            dot: BLUE,
        },
        UpdateStatusUi::UpToDate => StatusStyle {
            label: "Up to date",
            fg: GREEN,
            bg: GREEN_SOFT,
            border: GREEN_BORDER,
            dot: GREEN,
        },
        UpdateStatusUi::Available => StatusStyle {
            label: "Update available",
            fg: YELLOW,
            bg: YELLOW_SOFT,
            border: YELLOW_BORDER,
            dot: YELLOW,
        },
        UpdateStatusUi::Downloading => StatusStyle {
            label: "Downloading",
            fg: TEAL,
            bg: TEAL_SOFT,
            border: TEAL_DIM,
            dot: TEAL,
        },
        UpdateStatusUi::ReadyToInstall => StatusStyle {
            label: "Ready to install",
            fg: GREEN,
            bg: GREEN_SOFT,
            border: GREEN_BORDER,
            dot: GREEN,
        },
        UpdateStatusUi::Installing => StatusStyle {
            label: "Installing",
            fg: YELLOW,
            bg: YELLOW_SOFT,
            border: YELLOW_BORDER,
            dot: YELLOW,
        },
        UpdateStatusUi::Error => StatusStyle {
            label: "Update error",
            fg: RED,
            bg: RED_SOFT,
            border: RED_BORDER,
            dot: RED,
        },
    }
}

fn clean_version(version: &str) -> Option<String> {
    let trimmed = version.trim().trim_start_matches(|c| c == 'v' || c == 'V');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn latest_version(update: &UpdateUi) -> Option<String> {
    update.latest_version.as_deref().and_then(clean_version)
}

/// Short label for the top-bar update pill. `None` when no hint is needed.
pub(crate) fn top_bar_badge_text(update: &UpdateUi) -> Option<String> {
    match update.status {
        UpdateStatusUi::Available => Some(match latest_version(update) {
            Some(version) => format!("Update v{version}"),
            None => "Update available".to_owned(),
        }),
        UpdateStatusUi::ReadyToInstall => Some("Update ready".to_owned()),
        UpdateStatusUi::Downloading => {
            let pct = (update.progress.clamp(0.0, 1.0) * 100.0).round() as u32;
            if pct > 0 {
                Some(format!("Updating {pct}%"))
            } else {
                Some("Updating…".to_owned())
            }
        }
        _ => None,
    }
}

pub(crate) fn top_bar_badge_tooltip(update: &UpdateUi) -> String {
    match update.status {
        UpdateStatusUi::Available => match latest_version(update) {
            Some(version) => format!("Open Settings to download OxidBit v{version}"),
            None => "Open Settings to download the update".to_owned(),
        },
        UpdateStatusUi::ReadyToInstall => {
            "Open Settings to install the update and restart OxidBit".to_owned()
        }
        UpdateStatusUi::Downloading => "Open Settings to see update progress".to_owned(),
        _ => "Open Settings".to_owned(),
    }
}

/// Foreground, background and border colors for the top-bar update pill.
pub(crate) fn badge_colors(status: UpdateStatusUi) -> (Color32, Color32, Color32) {
    match status {
        UpdateStatusUi::Available => (
            Color32::from_rgb(255, 196, 146),
            ACCENT_SOFT,
            ACCENT_BORDER,
        ),
        UpdateStatusUi::ReadyToInstall => (TEAL, TEAL_SOFT, TEAL_DIM),
        _ => (Color32::from_rgb(180, 230, 226), TEAL_SOFT, TEAL_DIM),
    }
}

fn download_detail(update: &UpdateUi) -> String {
    let pct = (update.progress.clamp(0.0, 1.0) * 100.0).round() as u32;
    match update.asset_size.filter(|size| *size > 0) {
        Some(total) if update.downloaded_bytes > 0 => format!(
            "{} / {} ({pct}%)",
            format_bytes(update.downloaded_bytes.min(total)),
            format_bytes(total)
        ),
        Some(total) if pct > 0 => format!("{} ({pct}%)", format_bytes(total)),
        None if update.downloaded_bytes > 0 => {
            format!("{} downloaded (+{pct}%)", format_bytes(update.downloaded_bytes))
        }
        _ if pct > 0 => format!("{pct}%"),
        _ => "Starting download…".to_owned(),
    }
}

/// Release notes box: five whole text rows tall and a slim scrollbar that is
/// visible at rest, so long notes never end on a half-cut line.
const NOTES_VISIBLE_ROWS: f32 = 5.0;

fn release_notes(ui: &mut Ui, update: &UpdateUi) {
    let notes = update.notes.trim();
    if notes.is_empty() {
        return;
    }
    ui.add_space(8.0);
    Frame::NONE
        .fill(PANEL3)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(margin(9, 9, 7, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Release notes").font(f_semi(10.0)).color(FAINT));
            ui.add_space(2.0);
            // Lay out the notes once to find the exact top of the first row
            // that should be hidden. Clipping there never cuts a text line.
            let thin_scroll = egui::style::ScrollStyle::thin();
            let wrap_width = (ui.available_width() - thin_scroll.allocated_width()).max(40.0);
            let (notes_height, has_more) = {
                let galley = ui.ctx().fonts_mut(|fonts| {
                    fonts.layout(notes.to_owned(), f_reg(10.5), MUTED, wrap_width)
                });
                let visible = NOTES_VISIBLE_ROWS as usize;
                match (galley.rows.get(visible), galley.rows.last()) {
                    (Some(next), _) => (next.pos.y.max(1.0), true),
                    (None, Some(last)) => (last.rect().bottom().max(1.0), false),
                    (None, None) => (40.0, false),
                }
            };
            ui.scope(|ui| {
                if has_more {
                    // The default egui scrollbar floats and hides at rest. Use
                    // the thin always-allocated style so its track stays visible.
                    ui.style_mut().spacing.scroll = thin_scroll;
                }
                let visibility = if has_more {
                    egui::scroll_area::ScrollBarVisibility::AlwaysVisible
                } else {
                    egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                };
                ScrollArea::vertical()
                    .id_salt("ox_update_notes")
                    .max_height(notes_height)
                    .min_scrolled_height(notes_height)
                    .auto_shrink([false, true])
                    .scroll_bar_visibility(visibility)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            Label::new(RichText::new(notes).font(f_reg(10.5)).color(MUTED))
                                .wrap(),
                        );
                    });
            });
        });
}

fn view_release_button(ui: &mut Ui, update: &UpdateUi, actions: &mut Vec<UiAction>) {
    let Some(url) = update
        .release_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    else {
        return;
    };
    if button(
        ui,
        "View release",
        Some(Icon::External),
        ButtonKind::Ghost,
        true,
    )
    .clicked()
    {
        actions.push(UiAction::OpenUrl(url.to_owned()));
    }
}

fn check_button(ui: &mut Ui, update: &UpdateUi, primary: bool, actions: &mut Vec<UiAction>) {
    let kind = if primary {
        ButtonKind::Primary
    } else {
        ButtonKind::Secondary
    };
    if button(
        ui,
        "Check for updates",
        Some(Icon::Refresh),
        kind,
        update.can_check(),
    )
    .clicked()
    {
        actions.push(UiAction::CheckForUpdates);
    }
}

fn download_button(ui: &mut Ui, update: &UpdateUi, label: &str, actions: &mut Vec<UiAction>) {
    if button(
        ui,
        label,
        Some(Icon::Download),
        ButtonKind::Primary,
        update.can_download(),
    )
    .clicked()
    {
        actions.push(UiAction::DownloadUpdate);
    }
}

fn install_button(ui: &mut Ui, update: &UpdateUi, actions: &mut Vec<UiAction>) {
    if button(
        ui,
        "Install and restart",
        Some(Icon::Check),
        ButtonKind::Primary,
        update.can_install(),
    )
    .clicked()
    {
        actions.push(UiAction::InstallUpdate);
    }
}

pub(crate) fn updates_card(
    ui: &mut Ui,
    version: &str,
    update: &UpdateUi,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, Icon::Refresh, TEAL, "Updates", |ui| {
        let installed = clean_version(&update.current_version)
            .or_else(|| clean_version(version))
            .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("Installed v{installed}"))
                    .font(f_semi(11.5))
                    .color(TEXT_SOFT),
            );
            let style = status_style(update.status);
            dot_pill(
                ui,
                style.label,
                style.fg,
                style.bg,
                Some(style.border),
                style.dot,
            );
        });
        ui.add_space(6.0);

        let latest = latest_version(update);
        match update.status {
            UpdateStatusUi::Idle => {
                ui.label(
                    RichText::new("OxidBit checks GitHub Releases for newer versions.")
                        .font(f_reg(11.0))
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    check_button(ui, update, true, actions);
                });
            }
            UpdateStatusUi::Checking => {
                ui.horizontal(|ui| {
                    spinner(ui, 14.0, TEAL);
                    ui.label(
                        RichText::new("Checking GitHub Releases…")
                            .font(f_reg(11.0))
                            .color(MUTED),
                    );
                });
            }
            UpdateStatusUi::UpToDate => {
                ui.label(
                    RichText::new("You have the latest version from GitHub Releases.")
                        .font(f_reg(11.0))
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    check_button(ui, update, false, actions);
                });
            }
            UpdateStatusUi::Available => {
                let text = match latest.as_deref() {
                    Some(version) => format!("OxidBit v{version} is available on GitHub Releases."),
                    None => "A newer version is available on GitHub Releases.".to_owned(),
                };
                ui.label(RichText::new(text).font(f_reg(11.0)).color(MUTED));
                release_notes(ui, update);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    download_button(ui, update, "Download update", actions);
                    view_release_button(ui, update, actions);
                });
            }
            UpdateStatusUi::Downloading => {
                ui.label(
                    RichText::new("Downloading the update from GitHub Releases…")
                        .font(f_reg(11.0))
                        .color(MUTED),
                );
                ui.add_space(6.0);
                let frac = if update.progress.is_finite() {
                    update.progress.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (bar, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width().max(40.0), 6.0),
                    Sense::hover(),
                );
                progress_bar(ui.painter(), bar, frac, TEAL);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(download_detail(update))
                        .font(f_mono(10.5))
                        .color(TEXT_SOFT),
                );
            }
            UpdateStatusUi::ReadyToInstall => {
                let text = match latest.as_deref() {
                    Some(version) => format!(
                        "OxidBit v{version} is ready to install. OxidBit will close and reopen."
                    ),
                    None => "The update is ready to install. OxidBit will close and reopen."
                        .to_owned(),
                };
                ui.label(RichText::new(text).font(f_reg(11.0)).color(MUTED));
                release_notes(ui, update);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    install_button(ui, update, actions);
                    view_release_button(ui, update, actions);
                });
            }
            UpdateStatusUi::Installing => {
                ui.horizontal(|ui| {
                    spinner(ui, 14.0, TEAL);
                    ui.label(
                        RichText::new("Installing update. OxidBit will close and reopen.")
                            .font(f_reg(11.0))
                            .color(MUTED),
                    );
                });
            }
            UpdateStatusUi::Error => {
                if let Some(err) = update
                    .error
                    .as_deref()
                    .map(str::trim)
                    .filter(|err| !err.is_empty())
                {
                    Frame::NONE
                        .fill(RED_SOFT)
                        .stroke(Stroke::new(1.0, RED_BORDER))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(margin(9, 9, 7, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (ir, _) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                paint_icon(ui.painter(), ir, Icon::Alert, RED);
                                ui.add(
                                    Label::new(
                                        RichText::new(err)
                                            .font(f_reg(11.0))
                                            .color(Color32::from_rgb(255, 184, 184)),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                } else {
                    ui.label(
                        RichText::new("The update request failed.")
                            .font(f_reg(11.0))
                            .color(RED),
                    );
                }
                if latest.is_some() {
                    release_notes(ui, update);
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if update.can_install() {
                        install_button(ui, update, actions);
                    } else if update.can_download() {
                        download_button(ui, update, "Retry download", actions);
                    }
                    if update.can_check() {
                        if button(
                            ui,
                            "Check again",
                            Some(Icon::Refresh),
                            ButtonKind::Secondary,
                            true,
                        )
                        .clicked()
                        {
                            actions.push(UiAction::CheckForUpdates);
                        }
                    }
                    view_release_button(ui, update, actions);
                });
            }
        }

        if !matches!(
            update.status,
            UpdateStatusUi::Idle | UpdateStatusUi::Checking | UpdateStatusUi::Downloading
        ) {
            if let Some(checked) = update.last_checked_unix.filter(|t| *t > 0) {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("Last checked {}", format_ago(Some(checked))))
                        .font(f_reg(10.5))
                        .color(FAINT),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(status: UpdateStatusUi) -> UpdateUi {
        UpdateUi {
            current_version: "0.1.0".to_owned(),
            status,
            latest_version: Some("0.2.0".to_owned()),
            release_url: Some("https://github.com/Co2Noss/oxidbit/releases/tag/v0.2.0".to_owned()),
            asset_name: Some("OxidBit-Setup-0.2.0.exe".to_owned()),
            asset_size: Some(1000),
            ..Default::default()
        }
    }

    #[test]
    fn status_styles_cover_every_state_with_distinct_labels() {
        let statuses = [
            UpdateStatusUi::Idle,
            UpdateStatusUi::Checking,
            UpdateStatusUi::UpToDate,
            UpdateStatusUi::Available,
            UpdateStatusUi::Downloading,
            UpdateStatusUi::ReadyToInstall,
            UpdateStatusUi::Installing,
            UpdateStatusUi::Error,
        ];
        let mut labels = std::collections::BTreeSet::new();
        for status in statuses {
            let style = status_style(status);
            assert!(!style.label.is_empty());
            assert!(labels.insert(style.label), "duplicate label {}", style.label);
        }
        assert_eq!(status_style(UpdateStatusUi::Available).label, "Update available");
        assert_eq!(status_style(UpdateStatusUi::Error).label, "Update error");
    }

    #[test]
    fn top_bar_badge_only_shows_for_actionable_states() {
        assert_eq!(top_bar_badge_text(&model(UpdateStatusUi::Available)).as_deref(), Some("Update v0.2.0"));
        assert_eq!(top_bar_badge_text(&model(UpdateStatusUi::ReadyToInstall)).as_deref(), Some("Update ready"));

        let mut downloading = model(UpdateStatusUi::Downloading);
        downloading.progress = 0.42;
        assert_eq!(top_bar_badge_text(&downloading).as_deref(), Some("Updating 42%"));
        downloading.progress = 0.0;
        assert_eq!(top_bar_badge_text(&downloading).as_deref(), Some("Updating…"));

        for status in [
            UpdateStatusUi::Idle,
            UpdateStatusUi::Checking,
            UpdateStatusUi::UpToDate,
            UpdateStatusUi::Installing,
            UpdateStatusUi::Error,
        ] {
            assert!(top_bar_badge_text(&model(status)).is_none(), "{status:?}");
        }
        let mut missing = model(UpdateStatusUi::Available);
        missing.latest_version = None;
        assert_eq!(top_bar_badge_text(&missing).as_deref(), Some("Update available"));
    }

    #[test]
    fn download_detail_shows_bytes_and_percentage() {
        let mut update = model(UpdateStatusUi::Downloading);
        update.progress = 0.5;
        update.downloaded_bytes = 500;
        let detail = download_detail(&update);
        assert!(detail.contains("500 B / 1000 B"), "{detail}");
        assert!(detail.contains("50%"), "{detail}");
        update.asset_size = None;
        assert!(download_detail(&update).contains("500 B downloaded"));
        update.downloaded_bytes = 0;
        update.progress = 0.0;
        assert_eq!(download_detail(&update), "Starting download…");
    }

    #[test]
    fn error_state_offers_retry_and_install_helpers_match_flags() {
        let mut update = model(UpdateStatusUi::Error);
        assert!(update.can_download());
        assert!(!update.can_install());
        assert!(update.can_check());

        update.installer_ready = true;
        assert!(!update.can_download());
        assert!(update.can_install());

        update.installer_ready = false;
        update.asset_name = None;
        assert!(!update.can_download());
        assert!(update.can_check());
    }
}
