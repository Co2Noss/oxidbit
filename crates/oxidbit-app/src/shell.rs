//! Window shell state: tray visibility, minimize/close routing, and the tray
//! tooltip and menu status text.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use oxidbit_gui::{UiModel, VpnModeUi};
use oxidbit_platform::{TrayIcon, format_speed};
use tokio::sync::mpsc;

use crate::backend::Input;

/// Viewport actions chosen by the window shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShellCommand {
    Minimize,
    Unminimize,
    Hide,
    Show,
    Focus,
    CancelClose,
}

pub(crate) fn apply_shell_commands(ctx: &egui::Context, commands: &[ShellCommand]) {
    for command in commands {
        let command = match command {
            ShellCommand::Minimize => egui::ViewportCommand::Minimized(true),
            ShellCommand::Unminimize => egui::ViewportCommand::Minimized(false),
            ShellCommand::Hide => egui::ViewportCommand::Visible(false),
            ShellCommand::Show => egui::ViewportCommand::Visible(true),
            ShellCommand::Focus => egui::ViewportCommand::Focus,
            ShellCommand::CancelClose => egui::ViewportCommand::CancelClose,
        };
        ctx.send_viewport_cmd(command);
    }
}

/// Visibility state of the main window. With an active tray icon, the Minimize
/// to tray and Close to tray settings choose whether minimize and close hide
/// the window in the notification area or keep the normal taskbar minimize and
/// close-to-exit behavior. Without an effective tray icon (no tray support or
/// Show tray icon off), the old behavior always stays.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TrayWindowState {
    tray_present: bool,
    show_tray_icon: bool,
    hidden: bool,
    minimize_to_tray: bool,
    close_to_tray: bool,
    /// After Show, wait until the OS reports the window is no longer minimized
    /// before a native minimize can hide it again.
    awaiting_restore: bool,
    prev_minimized: bool,
    quit_requested: bool,
}

impl TrayWindowState {
    pub(crate) fn new(tray_present: bool, start_hidden: bool) -> Self {
        Self {
            tray_present,
            show_tray_icon: true,
            hidden: tray_present && start_hidden,
            minimize_to_tray: true,
            close_to_tray: true,
            awaiting_restore: false,
            prev_minimized: false,
            quit_requested: false,
        }
    }

    /// Follow the saved Minimize to tray, Close to tray, and Show tray icon
    /// settings. A change applies at once without a restart. When the icon is
    /// turned off while the window is hidden, the window is restored so it
    /// cannot be stranded without a tray icon or taskbar button.
    pub(crate) fn set_preferences(
        &mut self,
        minimize_to_tray: bool,
        close_to_tray: bool,
        show_tray_icon: bool,
    ) -> Vec<ShellCommand> {
        let had_icon = self.tray_active();
        self.minimize_to_tray = minimize_to_tray;
        self.close_to_tray = close_to_tray;
        self.show_tray_icon = show_tray_icon;
        if had_icon && !self.tray_active() && self.hidden {
            self.hidden = false;
            self.awaiting_restore = true;
            self.prev_minimized = true;
            return vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus,
            ];
        }
        Vec::new()
    }

    pub(crate) fn tray_active(&self) -> bool {
        self.tray_present && self.show_tray_icon
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub(crate) fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    pub(crate) fn request_quit(&mut self) {
        self.quit_requested = true;
    }

    /// Title-bar Minimize: hide to the tray when Minimize to tray is on,
    /// otherwise minimize normally to the taskbar.
    pub(crate) fn minimize_requested(&mut self) -> Vec<ShellCommand> {
        if self.tray_active() && self.minimize_to_tray {
            self.hide_in_tray()
        } else {
            vec![ShellCommand::Minimize]
        }
    }

    /// Hide the window in the tray without closing it.
    fn hide_in_tray(&mut self) -> Vec<ShellCommand> {
        if self.hidden {
            return Vec::new();
        }
        self.hidden = true;
        vec![ShellCommand::Hide]
    }

    /// Tray Show (left-click, double-click, Show menu item) or a second
    /// launch restoring the primary window. Works without a tray icon too, so
    /// a taskbar-minimized window still comes back to the front.
    pub(crate) fn show_requested(&mut self) -> Vec<ShellCommand> {
        self.hidden = false;
        self.awaiting_restore = true;
        self.prev_minimized = true;
        vec![
            ShellCommand::Unminimize,
            ShellCommand::Show,
            ShellCommand::Focus,
        ]
    }

    /// Native minimize (taskbar button, Win+Down) hides to the tray once when
    /// Minimize to tray is on.
    pub(crate) fn observe_minimized(&mut self, minimized: bool) -> Vec<ShellCommand> {
        let mut commands = Vec::new();
        if self.awaiting_restore {
            if !minimized {
                self.awaiting_restore = false;
                self.prev_minimized = false;
            }
        } else if self.tray_active()
            && self.minimize_to_tray
            && !self.hidden
            && minimized
            && !self.prev_minimized
        {
            commands = self.hide_in_tray();
        }
        self.prev_minimized = minimized;
        commands
    }

    /// Close request from the title-bar Close button (`from_system` false) or
    /// from the OS close button / Alt+F4 / taskbar Close (`from_system` true).
    /// Returns commands when Close to tray is on and the app stays in the tray,
    /// or `None` when the app must shut down and exit. A close that exits
    /// latches `quit_requested` so the shell keeps driving the shutdown until
    /// the window closes.
    pub(crate) fn close_requested(
        &mut self,
        exit: bool,
        from_system: bool,
    ) -> Option<Vec<ShellCommand>> {
        if exit || !self.tray_active() || !self.close_to_tray {
            if !exit {
                self.quit_requested = true;
            }
            return None;
        }
        let mut commands = Vec::new();
        if from_system {
            commands.push(ShellCommand::CancelClose);
        }
        commands.extend(self.hide_in_tray());
        Some(commands)
    }
}

/// Result of routing a close request through `ShellExit::request_close`.
pub(crate) enum CloseRequest {
    /// Hide to the tray; apply these shell commands.
    Hide(Vec<ShellCommand>),
    /// Close to exit; call `ShellExit::drive`.
    Exit,
}

/// Drives process shutdown after a close request: starts the backend shutdown
/// once, cancels the pending system close while it runs, and closes the window
/// when the backend reports done or after six seconds.
pub(crate) struct ShellExit {
    shutdown_done: Arc<AtomicBool>,
    shutting_down: bool,
    shutdown_sent_at: Option<Instant>,
}

impl ShellExit {
    pub(crate) fn new() -> Self {
        Self {
            shutdown_done: Arc::new(AtomicBool::new(false)),
            shutting_down: false,
            shutdown_sent_at: None,
        }
    }

    pub(crate) fn is_shutting_down(&self) -> bool {
        self.shutting_down
    }

    /// Ask the shell what a close request does: `CloseRequest::Hide` carries
    /// the commands for the caller to apply (one owner for hide side effects),
    /// and `CloseRequest::Exit` means the caller starts `drive`.
    pub(crate) fn request_close(
        &mut self,
        shell: &mut TrayWindowState,
        exit_requested: bool,
        from_system: bool,
    ) -> CloseRequest {
        let exit = shell.quit_requested() || exit_requested;
        match shell.close_requested(exit, from_system) {
            Some(commands) => CloseRequest::Hide(commands),
            None => CloseRequest::Exit,
        }
    }

    /// Send the shutdown input once, then close or cancel-close the viewport.
    pub(crate) fn drive(
        &mut self,
        ctx: &egui::Context,
        input_tx: &mpsc::UnboundedSender<Input>,
        close_requested: bool,
    ) {
        if !self.shutting_down {
            self.shutting_down = true;
            self.shutdown_sent_at = Some(Instant::now());
            let _ = input_tx.send(Input::Shutdown(self.shutdown_done.clone()));
        }
        let finished = self.shutdown_done.load(Ordering::SeqCst)
            || self
                .shutdown_sent_at
                .is_some_and(|t| t.elapsed() > Duration::from_secs(6));
        if finished {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            if close_requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

pub(crate) fn tray_signal(
    flag: Arc<AtomicBool>,
    wake: Arc<OnceLock<egui::Context>>,
) -> Box<dyn Fn() + Send + Sync> {
    Box::new(move || {
        flag.store(true, Ordering::SeqCst);
        if let Some(ctx) = wake.get() {
            ctx.request_repaint();
        }
    })
}

/// Tray tooltip and one-line menu status item for the current model snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrayTexts {
    pub tooltip: String,
    pub status: String,
}

fn activity_label(active: usize) -> String {
    match active {
        0 => "Idle".to_string(),
        1 => "1 active".to_string(),
        n => format!("{n} active"),
    }
}

fn gate_label(model: &UiModel) -> &'static str {
    if model.vpn.mode == VpnModeUi::Direct {
        "Direct"
    } else if model.vpn.gate_open {
        "VPN gate open"
    } else {
        "VPN gate closed"
    }
}

pub(crate) fn tray_texts(model: &UiModel) -> TrayTexts {
    let active = model
        .torrents
        .iter()
        .filter(|torrent| torrent.state.is_active())
        .count();
    let status = format!(
        "{} · ↓ {} · ↑ {} · {}",
        activity_label(active),
        format_speed(model.session.download_bps),
        format_speed(model.session.upload_bps),
        gate_label(model),
    );
    TrayTexts {
        tooltip: format!("OxidBit — {status}"),
        status,
    }
}

/// Differences to send to the tray after a model or settings change.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TrayUpdate {
    pub tooltip: Option<String>,
    pub status: Option<String>,
    pub visible: Option<bool>,
}

/// Remembers the last tooltip, status line and visibility sent to the tray
/// icon, so unchanged values are not sent again.
pub(crate) struct TrayPresenter {
    tooltip: String,
    status: String,
    visible: bool,
}

impl TrayPresenter {
    pub(crate) fn new(texts: TrayTexts, visible: bool) -> Self {
        Self {
            tooltip: texts.tooltip,
            status: texts.status,
            visible,
        }
    }

    /// Return only changed tooltip, status and visibility values.
    pub(crate) fn update(&mut self, texts: &TrayTexts, visible: bool) -> TrayUpdate {
        let mut update = TrayUpdate::default();
        if texts.tooltip != self.tooltip {
            self.tooltip = texts.tooltip.clone();
            update.tooltip = Some(self.tooltip.clone());
        }
        if texts.status != self.status {
            self.status = texts.status.clone();
            update.status = Some(self.status.clone());
        }
        if visible != self.visible {
            self.visible = visible;
            update.visible = Some(visible);
        }
        update
    }

    /// Send only changed tooltip, status and visibility values to the tray.
    pub(crate) fn sync(&mut self, tray: Option<&TrayIcon>, texts: TrayTexts, visible: bool) {
        let update = self.update(&texts, visible);
        let Some(tray) = tray else {
            return;
        };
        if let Some(tooltip) = update.tooltip.as_deref() {
            tray.set_tooltip(tooltip);
        }
        if let Some(status) = update.status.as_deref() {
            tray.set_status(status);
        }
        if let Some(visible) = update.visible {
            tray.set_visible(visible);
        }
    }
}

/// True when a VPN-mode gate was open and is now closed while the window is
/// hidden in the tray. Direct mode on either side never triggers a warning;
/// switching between two VPN modes does warn if the gate closes.
pub(crate) fn gate_closed_warning(
    prev_open: bool,
    prev_mode: VpnModeUi,
    now_open: bool,
    now_mode: VpnModeUi,
    hidden_in_tray: bool,
) -> bool {
    hidden_in_tray
        && prev_mode != VpnModeUi::Direct
        && now_mode != VpnModeUi::Direct
        && prev_open
        && !now_open
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxidbit_gui::{TorrentStateUi, TorrentUi};

    fn set_prefs(state: &mut TrayWindowState, minimize: bool, close: bool) {
        let commands = state.set_preferences(minimize, close, true);
        assert!(commands.is_empty());
    }

    #[test]
    fn minimize_hides_to_tray_and_show_restores() {
        let mut state = TrayWindowState::new(true, false);
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Hide]);
        assert!(state.hidden);
        // A second minimize cannot run while hidden.
        assert!(state.minimize_requested().is_empty());
        assert_eq!(
            state.show_requested(),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
        assert!(!state.hidden);
        // Without a tray, activation still restores a taskbar-minimized window.
        let mut plain = TrayWindowState::new(false, false);
        assert_eq!(
            plain.show_requested(),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
        assert!(!plain.hidden);
    }

    #[test]
    fn native_minimize_hides_once_and_restore_waits_for_unminimize() {
        let mut state = TrayWindowState::new(true, false);
        assert!(state.observe_minimized(false).is_empty());
        assert_eq!(state.observe_minimized(true), vec![ShellCommand::Hide]);
        assert!(state.hidden);
        // Staying minimized while hidden does not send another Hide.
        assert!(state.observe_minimized(true).is_empty());
        // Show restores the window, but a stale "minimized" report must not
        // hide it again before Windows reports the restore.
        let _ = state.show_requested();
        assert!(state.observe_minimized(true).is_empty());
        assert!(!state.hidden);
        assert!(state.observe_minimized(false).is_empty());
        // Once the window is visible again, a new native minimize hides it.
        assert_eq!(state.observe_minimized(true), vec![ShellCommand::Hide]);
        assert!(state.hidden);
    }

    #[test]
    fn close_hides_to_tray_unless_exit_is_requested() {
        let mut state = TrayWindowState::new(true, false);
        assert_eq!(
            state.close_requested(false, false),
            Some(vec![ShellCommand::Hide])
        );
        assert!(state.hidden);
        // A system close while hidden is cancelled without another Hide.
        assert_eq!(
            state.close_requested(false, true),
            Some(vec![ShellCommand::CancelClose])
        );
        // A system close while visible cancels the close and hides.
        let mut visible = TrayWindowState::new(true, false);
        assert_eq!(
            visible.close_requested(false, true),
            Some(vec![ShellCommand::CancelClose, ShellCommand::Hide])
        );
        assert!(visible.hidden);
        // Update installer exit and tray Exit always exit.
        assert_eq!(visible.close_requested(true, false), None);
        let mut quitting = TrayWindowState::new(true, false);
        quitting.request_quit();
        assert!(quitting.quit_requested());
        assert_eq!(quitting.close_requested(true, true), None);
    }

    #[test]
    fn without_tray_minimize_and_close_keep_taskbar_behavior() {
        let mut state = TrayWindowState::new(false, false);
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert!(!state.hidden);
        assert_eq!(state.close_requested(false, false), None);
        assert_eq!(state.close_requested(false, true), None);
        assert_eq!(state.observe_minimized(true), Vec::<ShellCommand>::new());
        assert!(!state.hidden);
    }

    #[test]
    fn start_minimized_starts_hidden_only_with_a_tray() {
        let tray = TrayWindowState::new(true, true);
        assert!(tray.hidden);
        let plain = TrayWindowState::new(false, true);
        assert!(!plain.hidden);
    }

    #[test]
    fn tray_settings_choose_taskbar_minimize_and_close_to_exit() {
        // Both tray options off: minimize uses the taskbar and Close exits.
        let mut state = TrayWindowState::new(true, false);
        set_prefs(&mut state, false, false);
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert!(!state.hidden);
        assert!(state.observe_minimized(true).is_empty());
        assert!(!state.hidden);
        assert!(state.observe_minimized(false).is_empty());
        assert_eq!(state.close_requested(false, false), None);
        assert_eq!(state.close_requested(false, true), None);
        // Tray Exit and update exits still exit.
        assert_eq!(state.close_requested(true, false), None);

        // Minimize to taskbar with Close to tray on: minimize uses the
        // taskbar, Close still hides in the tray.
        let mut mixed = TrayWindowState::new(true, false);
        set_prefs(&mut mixed, false, true);
        assert_eq!(mixed.minimize_requested(), vec![ShellCommand::Minimize]);
        assert_eq!(
            mixed.close_requested(false, false),
            Some(vec![ShellCommand::Hide])
        );
        assert!(mixed.hidden);

        // Minimize to tray with Close to tray off: minimize hides, Close exits.
        let mut mixed = TrayWindowState::new(true, false);
        set_prefs(&mut mixed, true, false);
        assert_eq!(mixed.minimize_requested(), vec![ShellCommand::Hide]);
        assert_eq!(mixed.close_requested(false, false), None);
        assert!(mixed.hidden);
    }

    #[test]
    fn close_to_tray_off_latches_exit_for_system_and_titlebar_close() {
        // Alt+F4 / taskbar Close with Close to tray off: the close is not
        // hidden and quit is latched, so drive_exit keeps running until the
        // window closes instead of stopping after CancelClose.
        let mut state = TrayWindowState::new(true, false);
        set_prefs(&mut state, true, false);
        assert_eq!(state.close_requested(false, true), None);
        assert!(state.quit_requested());

        // The title-bar Close button with Close to tray off does the same.
        let mut state = TrayWindowState::new(true, false);
        set_prefs(&mut state, true, false);
        assert_eq!(state.close_requested(false, false), None);
        assert!(state.quit_requested());

        // Without a tray, Close exits and latches quit too.
        let mut state = TrayWindowState::new(false, false);
        assert_eq!(state.close_requested(false, true), None);
        assert!(state.quit_requested());

        // Close to tray on hides instead and does not latch quit.
        let mut state = TrayWindowState::new(true, false);
        assert!(state.close_requested(false, true).is_some());
        assert!(!state.quit_requested());
    }

    #[test]
    fn start_minimized_to_taskbar_when_minimize_to_tray_is_off() {
        // --minimized with a tray icon but Minimize to tray off must not hide.
        let mut state = TrayWindowState::new(true, false);
        set_prefs(&mut state, false, true);
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert!(!state.hidden);
    }

    #[test]
    fn toggling_tray_options_while_hidden_keeps_window_restorable() {
        let mut state = TrayWindowState::new(true, false);
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Hide]);
        assert!(state.hidden);

        // Turning Minimize to tray off (and Close to tray off) while hidden
        // keeps the window hidden, because the tray icon is still there.
        assert!(state.set_preferences(false, false, true).is_empty());
        assert!(state.hidden);
        assert!(state.tray_active());
        assert_eq!(
            state.show_requested(),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
        assert!(!state.hidden);

        // Once visible, minimize uses the taskbar and Close exits.
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert_eq!(state.close_requested(false, false), None);
        assert!(state.quit_requested());
    }

    #[test]
    fn show_tray_icon_off_behaves_like_no_tray() {
        let mut state = TrayWindowState::new(true, false);
        assert!(state.set_preferences(true, true, false).is_empty());
        assert!(!state.hidden);
        assert!(!state.tray_active());
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert!(state.observe_minimized(true).is_empty());
        assert!(!state.hidden);
        assert!(state.observe_minimized(false).is_empty());
        assert_eq!(
            state.show_requested(),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
        assert!(!state.hidden);
        assert_eq!(state.close_requested(false, false), None);
        assert!(state.quit_requested());
    }

    #[test]
    fn hiding_tray_icon_while_hidden_brings_window_back() {
        let mut state = TrayWindowState::new(true, false);
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Hide]);
        assert!(state.hidden);
        assert_eq!(
            state.set_preferences(true, true, false),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
        assert!(!state.hidden);
        assert!(!state.tray_active());
        // The restored window cannot be hidden again, so Close exits.
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert_eq!(state.close_requested(false, false), None);
        assert!(state.quit_requested());
    }

    #[test]
    fn start_hidden_with_tray_icon_off_restores_window() {
        let mut state = TrayWindowState::new(true, true);
        assert!(state.hidden);
        assert_eq!(
            state.set_preferences(true, true, false),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
        assert!(!state.hidden);
    }

    #[test]
    fn shell_exit_sends_shutdown_once_and_closes_when_done() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let ctx = egui::Context::default();
        let mut exit = ShellExit::new();
        assert!(!exit.is_shutting_down());
        exit.drive(&ctx, &tx, true);
        assert!(exit.is_shutting_down());
        match rx.try_recv() {
            Ok(Input::Shutdown(done)) => done.store(true, Ordering::SeqCst),
            _ => panic!("expected one shutdown input"),
        }
        exit.drive(&ctx, &tx, false);
        assert!(rx.try_recv().is_err(), "shutdown must be sent only once");
    }

    #[test]
    fn tray_presenter_reports_only_changed_values() {
        let texts = TrayTexts {
            tooltip: "OxidBit — s1".to_string(),
            status: "s1".to_string(),
        };
        let mut presenter = TrayPresenter::new(texts.clone(), true);
        assert_eq!(presenter.update(&texts, true), TrayUpdate::default());

        let changed = TrayTexts {
            tooltip: "OxidBit — s2".to_string(),
            status: "s2".to_string(),
        };
        let update = presenter.update(&changed, false);
        assert_eq!(update.tooltip.as_deref(), Some("OxidBit — s2"));
        assert_eq!(update.status.as_deref(), Some("s2"));
        assert_eq!(update.visible, Some(false));
        assert_eq!(presenter.update(&changed, false), TrayUpdate::default());
    }

    #[test]
    fn shell_exit_cancels_system_close_and_closes_after_timeout() {
        use egui::{ViewportCommand, ViewportId};
        let (tx, mut rx) = mpsc::unbounded_channel();
        let ctx = egui::Context::default();
        let mut exit = ShellExit::new();
        exit.drive(&ctx, &tx, true);
        let _ = rx.try_recv();
        let mut output = ctx.run_pass(egui::RawInput::default(), |_| {});
        let commands = &output.viewport_output[&ViewportId::ROOT].commands;
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert!(!commands.contains(&ViewportCommand::Close));
        output.textures_delta.clear();

        exit.shutdown_sent_at = Some(Instant::now() - Duration::from_secs(7));
        exit.drive(&ctx, &tx, false);
        let mut output = ctx.run_pass(egui::RawInput::default(), |_| {});
        let commands = &output.viewport_output[&ViewportId::ROOT].commands;
        assert!(commands.contains(&ViewportCommand::Close));
        output.textures_delta.clear();
    }

    #[test]
    fn shell_exit_routes_close_to_hide_or_exit() {
        let mut state = TrayWindowState::new(true, false);
        let mut exit = ShellExit::new();
        match exit.request_close(&mut state, false, true) {
            CloseRequest::Hide(commands) => {
                assert!(commands.contains(&ShellCommand::CancelClose));
                assert!(commands.contains(&ShellCommand::Hide));
            }
            CloseRequest::Exit => panic!("Close to tray on must hide"),
        }
        assert!(state.hidden);
        assert!(!exit.is_shutting_down());

        state.show_requested();
        state.set_preferences(true, false, true);
        assert!(matches!(
            exit.request_close(&mut state, false, false),
            CloseRequest::Exit
        ));
        assert!(state.quit_requested());
        assert!(!exit.is_shutting_down());
    }

    #[test]
    fn reenabling_tray_icon_restores_tray_behavior() {
        let mut state = TrayWindowState::new(true, false);
        assert!(state.set_preferences(true, true, false).is_empty());
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Minimize]);
        assert!(state.set_preferences(true, true, true).is_empty());
        assert!(state.tray_active());
        assert_eq!(state.minimize_requested(), vec![ShellCommand::Hide]);
        assert!(state.hidden);
        assert_eq!(
            state.show_requested(),
            vec![
                ShellCommand::Unminimize,
                ShellCommand::Show,
                ShellCommand::Focus
            ]
        );
    }

    #[test]
    fn tray_exit_always_exits_even_with_tray_switches_off() {
        let mut state = TrayWindowState::new(true, false);
        assert!(state.set_preferences(false, false, false).is_empty());
        state.request_quit();
        assert_eq!(state.close_requested(true, false), None);
        assert_eq!(state.close_requested(true, true), None);
        assert!(state.quit_requested());
    }

    fn model_with_vpn(mode: VpnModeUi, gate_open: bool) -> UiModel {
        let mut model = UiModel::default();
        model.vpn.mode = mode;
        model.vpn.gate_open = gate_open;
        model
    }

    #[test]
    fn tray_texts_report_idle_direct_state() {
        let model = model_with_vpn(VpnModeUi::Direct, false);
        let texts = tray_texts(&model);
        assert_eq!(texts.status, "Idle · ↓ 0 B/s · ↑ 0 B/s · Direct");
        assert_eq!(texts.tooltip, "OxidBit — Idle · ↓ 0 B/s · ↑ 0 B/s · Direct");
    }

    #[test]
    fn tray_texts_report_active_torrents_speeds_and_gate_state() {
        let mut model = model_with_vpn(VpnModeUi::NordApp, false);
        model.torrents = vec![
            TorrentUi {
                state: TorrentStateUi::Downloading,
                ..Default::default()
            },
            TorrentUi {
                state: TorrentStateUi::Seeding,
                ..Default::default()
            },
            TorrentUi {
                state: TorrentStateUi::Paused,
                ..Default::default()
            },
        ];
        model.session.download_bps = 1024 * 1024 + 512 * 1024;
        model.session.upload_bps = 256 * 1024;
        let texts = tray_texts(&model);
        assert_eq!(
            texts.status,
            "2 active · ↓ 1.5 MiB/s · ↑ 256.0 KiB/s · VPN gate closed"
        );
        assert_eq!(texts.tooltip, format!("OxidBit — {}", texts.status));
        assert!(texts.tooltip.chars().count() <= 127);

        model.vpn.gate_open = true;
        assert_eq!(
            tray_texts(&model).status,
            "2 active · ↓ 1.5 MiB/s · ↑ 256.0 KiB/s · VPN gate open"
        );
        model.vpn.mode = VpnModeUi::BuiltIn;
        assert!(tray_texts(&model).status.ends_with("VPN gate open"));
        model.vpn.mode = VpnModeUi::Direct;
        assert!(tray_texts(&model).status.ends_with("Direct"));
    }

    #[test]
    fn gate_closed_warning_only_when_hidden_and_a_vpn_gate_closes() {
        assert!(gate_closed_warning(
            true,
            VpnModeUi::NordApp,
            false,
            VpnModeUi::NordApp,
            true
        ));
        assert!(gate_closed_warning(
            true,
            VpnModeUi::BuiltIn,
            false,
            VpnModeUi::BuiltIn,
            true
        ));
        // Visible window: no tray warning.
        assert!(!gate_closed_warning(
            true,
            VpnModeUi::NordApp,
            false,
            VpnModeUi::NordApp,
            false
        ));
        // Gate already closed: no repeat warning.
        assert!(!gate_closed_warning(
            false,
            VpnModeUi::NordApp,
            false,
            VpnModeUi::NordApp,
            true
        ));
        // Direct mode and mode changes never warn.
        assert!(!gate_closed_warning(
            true,
            VpnModeUi::Direct,
            false,
            VpnModeUi::NordApp,
            true
        ));
        assert!(!gate_closed_warning(
            true,
            VpnModeUi::Direct,
            false,
            VpnModeUi::Direct,
            true
        ));
        assert!(!gate_closed_warning(
            true,
            VpnModeUi::NordApp,
            false,
            VpnModeUi::Direct,
            true
        ));
        // Gate opening is not a warning.
        assert!(!gate_closed_warning(
            true,
            VpnModeUi::NordApp,
            true,
            VpnModeUi::NordApp,
            true
        ));
    }
}
