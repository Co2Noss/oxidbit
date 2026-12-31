//! OxidBit entry point: CLI flags, single-instance handling, headless smoke
//! mode, and the eframe wrapper that connects the UI to the backend actor.

// Release builds use the Windows GUI subsystem so no console window opens when
// the app starts. CLI modes attach to the parent console (see `main`).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod gate;
mod log;
mod parse;
mod safety;
mod settings;
mod shell;
mod window_state;

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use oxidbit_gui::{OxidBitApp, UiAction, VpnModeUi};
use oxidbit_platform::{InstanceRole, SingleInstance, TrayIcon, TrayOptions};
use oxidbit_vpn::check_gate;
use tokio::sync::mpsc;

use crate::backend::{Backend, Input, smoke_summary};
use crate::settings::{PersistedSettings, app_config_dir};
use crate::shell::{
    CloseRequest, ShellCommand, ShellExit, TrayWindowState, apply_shell_commands,
    gate_closed_warning, tray_signal, tray_texts,
};
use crate::window_state::WindowPlacement;

struct Cli {
    help: bool,
    version: bool,
    check_vpn: bool,
    smoke: bool,
    smoke_secs: u64,
    force_minimized: bool,
    inputs: Vec<String>,
}

fn parse_cli() -> Cli {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cli = Cli {
        help: false,
        version: false,
        check_vpn: false,
        smoke: false,
        smoke_secs: 10,
        force_minimized: false,
        inputs: Vec::new(),
    };
    for arg in &args {
        let trimmed = arg.trim();
        match trimmed {
            "--help" | "-h" | "/?" => cli.help = true,
            "--version" | "-V" => cli.version = true,
            "--check-vpn" => cli.check_vpn = true,
            "--smoke" => cli.smoke = true,
            "--minimized" => cli.force_minimized = true,
            _ => {
                if let Some(value) = trimmed.strip_prefix("--smoke-seconds=") {
                    if let Ok(secs) = value.parse::<u64>() {
                        cli.smoke_secs = secs.clamp(3, 600);
                    }
                } else if trimmed.starts_with("--")
                    || trimmed.starts_with('/') && trimmed.len() <= 2
                {
                    // Unknown flag: ignore it.
                } else if trimmed.to_ascii_lowercase().starts_with("magnet:") {
                    if let Some(link) =
                        oxidbit_platform::extract_magnet_links(std::slice::from_ref(arg))
                            .into_iter()
                            .next()
                    {
                        cli.inputs.push(link);
                    }
                } else {
                    cli.inputs.push(trimmed.to_string());
                }
            }
        }
    }
    cli
}

fn help_text() -> String {
    format!(
        "OxidBit {version} — fast Rust BitTorrent client for Windows, Linux, and macOS with optional VPN modes and a direct connection mode\n\
\n\
USAGE:\n\
    oxidbit [OPTIONS] [MAGNET | TORRENT_URL | TORRENT_FILE ...]\n\
\n\
OPTIONS:\n\
    --check-vpn          Run one gate check with the saved connection mode, print the JSON\n\
                         report, and exit. Exit code 0 means the gate is open; 1 means it\n\
                         is closed. In Direct connection mode the report is open and no\n\
                         VPN checks run.\n\
    --smoke              Headless diagnostic run (no window). Uses a temporary config folder\n\
                         unless OXIDBIT_CONFIG_DIR is set. Prints gate and engine state.\n\
                         Exit code 0 when the final state matches the mode: Direct\n\
                         needs gate open + engine running; VPN modes need closed + stopped.\n\
    --smoke-seconds=N    Duration of the headless run in seconds (3 to 600, default 10).\n\
    --minimized          Start minimized. Starts in the tray when Show tray icon and Minimize to tray are on.\n\
    -h, --help           Show this help.\n\
    -V, --version        Show the version.\n\
\n\
WHAT THE VPN GATE CHECKS (VPN MODES ONLY):\n\
    1. A NordVPN (NordLynx / OpenVPN DCO / TAP) or built-in OxidBit WireGuard adapter is up.\n\
    2. The winning IPv4 default route uses that adapter, and DNS is configured on it.\n\
    3. Independent public-IP sources agree on the exit IP.\n\
    4. The exit IP belongs to a NordVPN network (ASN / organisation).\n\
    5. The exit IP differs from your recorded direct-connection IP.\n\
\n\
In Direct connection mode no VPN is required and none of these checks run.\n\
In a VPN mode the gate fails closed: if any check fails, the torrent engine is stopped\n\
and replaced, and torrents stay held until the VPN is verified end-to-end again.\n\
\n\
LINUX AND MACOS:\n\
Direct connection mode works. The NordVPN gate and the built-in WireGuard tunnel are\n\
available on Windows only in this version.\n\
\n\
CONFIG FOLDER: {config}\n\
Downloads default to your user Downloads/OxidBit folder.\n",
        version = env!("CARGO_PKG_VERSION"),
        config = app_config_dir().display()
    )
}

fn worker_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|n| (n.get() as u32).clamp(2, 16))
        .unwrap_or(4)
}

fn build_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads() as usize)
        .thread_name("oxidbit-worker")
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start async runtime: {e}"))
}

fn main() -> ExitCode {
    let cli = parse_cli();
    // In the release Windows GUI build there is no console of its own. CLI
    // modes print to the terminal that started the program when one exists.
    if cli.help || cli.version || cli.check_vpn || cli.smoke {
        oxidbit_platform::attach_parent_console();
    }
    if cli.help {
        print!("{}", help_text());
        return ExitCode::SUCCESS;
    }
    if cli.version {
        println!("oxidbit {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    // Smoke runs use an isolated config folder so they never touch real settings.
    let mut smoke_temp_dir = None;
    if cli.smoke && std::env::var_os("OXIDBIT_CONFIG_DIR").is_none() {
        let dir = std::env::temp_dir().join(format!("oxidbit-smoke-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: single-threaded at this point, before any worker threads start.
        unsafe {
            std::env::set_var("OXIDBIT_CONFIG_DIR", &dir);
        }
        smoke_temp_dir = Some(dir);
    }

    let config_dir = app_config_dir();
    let settings_path = config_dir.join("settings.json");
    let trackers_path = config_dir.join("trackers.json");
    log::init();
    log::write(
        "INFO",
        "app",
        &format!("OxidBit {} starting", env!("CARGO_PKG_VERSION")),
    );

    if cli.check_vpn {
        let settings = PersistedSettings::load(&settings_path);
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                let msg = format!("cannot start async runtime: {err}");
                eprintln!("OxidBit: {msg}");
                log::error("app", &msg);
                return ExitCode::from(2);
            }
        };
        let report = rt.block_on(check_gate(&settings.gate_config()));
        match serde_json::to_string_pretty(&report) {
            Ok(json) => println!("{json}"),
            Err(err) => {
                let msg = format!("cannot serialize report: {err}");
                eprintln!("OxidBit: {msg}");
                log::error("app", &msg);
            }
        }
        return if report.open {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }

    if cli.smoke {
        let code = run_smoke(cli, &settings_path, &trackers_path);
        if let Some(dir) = smoke_temp_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
        return code;
    }

    let code = run_gui(cli, settings_path, trackers_path);
    if let Some(dir) = smoke_temp_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    code
}

fn run_smoke(cli: Cli, settings_path: &Path, trackers_path: &Path) -> ExitCode {
    let rt = match build_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("OxidBit: {err}");
            log::error("app", &err);
            return ExitCode::from(2);
        }
    };
    let workers = worker_threads();
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let (backend, model_rx) = Backend::bootstrap(
        settings_path.to_path_buf(),
        trackers_path.to_path_buf(),
        input_tx.clone(),
        workers,
        cli.inputs.clone(),
    );
    let mut model = model_rx.borrow().clone();
    println!("config_dir={}", app_config_dir().display());
    println!("smoke start: {}", smoke_summary(&model));
    let backend_task = rt.spawn(backend.run(input_rx));

    let started = Instant::now();
    let mut last_print = Instant::now();
    while started.elapsed() < Duration::from_secs(cli.smoke_secs) {
        std::thread::sleep(Duration::from_millis(250));
        model = model_rx.borrow().clone();
        if last_print.elapsed() >= Duration::from_secs(2) {
            last_print = Instant::now();
            println!(
                "smoke t+{:.1}s: {}",
                started.elapsed().as_secs_f32(),
                smoke_summary(&model)
            );
        }
    }
    model = model_rx.borrow().clone();
    println!("smoke final: {}", smoke_summary(&model));
    println!("--- gate checks ---");
    for check in &model.vpn.checks {
        let mark = match check.ok {
            Some(true) => "PASS",
            Some(false) => "FAIL",
            None => "PENDING",
        };
        println!("[{mark}] {} — {}", check.label, check.detail);
    }
    println!("--- blockers ---");
    for blocker in &model.vpn.blockers {
        println!("- {blocker}");
    }
    println!("--- pending ---");
    for item in &model.pending {
        println!("- {} ({})", item.label, item.state);
    }
    println!("--- notices ---");
    for notice in &model.notices {
        println!("- {:?}: {}", notice.level, notice.message);
    }

    let done = Arc::new(AtomicBool::new(false));
    let _ = input_tx.send(Input::Shutdown(done.clone()));
    let shutdown_started = Instant::now();
    while !done.load(Ordering::SeqCst) && shutdown_started.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let shutdown_complete = done.load(Ordering::SeqCst);
    let _ =
        rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), backend_task).await });
    let settings_saved = settings_path.is_file();
    let trackers_saved = trackers_path.is_file();
    let persisted = PersistedSettings::load(settings_path);
    println!(
        "baseline_direct_ip={:?} pending_saved={:?} total_downloaded_base={}",
        persisted.baseline_direct_ip, persisted.pending_inputs, persisted.total_downloaded_base
    );
    println!(
        "shutdown_complete={shutdown_complete} settings_saved={settings_saved} trackers_saved={trackers_saved}"
    );
    let safe = if model.vpn.mode == VpnModeUi::Direct {
        model.vpn.gate_open && model.session.engine_running
    } else {
        !model.vpn.gate_open && !model.session.engine_running
    };
    if safe && shutdown_complete && settings_saved {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

#[derive(Clone)]
struct TraySignals {
    show: Arc<AtomicBool>,
    exit: Arc<AtomicBool>,
    pause_all: Arc<AtomicBool>,
    resume_all: Arc<AtomicBool>,
    open_downloads: Arc<AtomicBool>,
}

struct BackendApp {
    app: OxidBitApp,
    model_rx: tokio::sync::watch::Receiver<Arc<oxidbit_gui::UiModel>>,
    input_tx: mpsc::UnboundedSender<Input>,
    exit: ShellExit,
    started: bool,
    start_minimized: bool,
    start_in_tray: bool,
    tray: Option<TrayIcon>,
    signals: TraySignals,
    shell: TrayWindowState,
    tray_tooltip: String,
    tray_status: String,
    tray_visible: bool,
    prev_gate_open: bool,
    prev_vpn_mode: VpnModeUi,
    tray_hint_shown: bool,
    hint_path: std::path::PathBuf,
    window_path: std::path::PathBuf,
    last_placement: Option<WindowPlacement>,
    pending_placement: Option<WindowPlacement>,
    last_geometry_save: Option<Instant>,
}

impl BackendApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        model_rx: tokio::sync::watch::Receiver<Arc<oxidbit_gui::UiModel>>,
        input_tx: mpsc::UnboundedSender<Input>,
        start_minimized: bool,
        start_in_tray: bool,
        tray: Option<TrayIcon>,
        signals: TraySignals,
    ) -> Self {
        let initial = model_rx.borrow().clone();
        let mut shell = TrayWindowState::new(tray.is_some(), start_in_tray);
        let _ = shell.set_preferences(
            initial.settings.minimize_to_tray,
            initial.settings.close_to_tray,
            initial.settings.show_tray_icon,
        );
        let texts = tray_texts(&initial);
        let tray_visible = initial.settings.show_tray_icon;
        if let Some(tray) = tray.as_ref() {
            tray.set_visible(tray_visible);
        }
        let config_dir = app_config_dir();
        let hint_path = config_dir.join("tray-hint-shown");
        let window_path = config_dir.join("window.json");
        let tray_hint_shown = hint_path.exists();
        let last_placement = window_state::load(&window_path);
        Self {
            app: OxidBitApp::new(cc, initial.clone()),
            model_rx,
            input_tx,
            exit: ShellExit::new(),
            started: false,
            start_minimized,
            start_in_tray,
            tray,
            signals,
            shell,
            tray_tooltip: texts.tooltip,
            tray_status: texts.status,
            tray_visible,
            prev_gate_open: initial.vpn.gate_open,
            prev_vpn_mode: initial.vpn.mode,
            tray_hint_shown,
            hint_path,
            window_path,
            last_placement,
            pending_placement: last_placement,
            last_geometry_save: None,
        }
    }

    fn sync_model(&mut self) {
        if self.model_rx.has_changed().unwrap_or(false) {
            let model = self.model_rx.borrow_and_update().clone();
            self.app.set_model(model);
        }
    }

    /// Apply shell commands. A real hide-to-tray saves the window placement
    /// and shows the one-time "still running in the tray" notice.
    fn apply_shell(&mut self, ctx: &egui::Context, commands: Vec<ShellCommand>) {
        if commands.contains(&ShellCommand::Hide) {
            self.flush_placement();
            self.maybe_show_tray_hint();
        }
        apply_shell_commands(ctx, &commands);
    }

    fn maybe_show_tray_hint(&mut self) {
        if self.tray_hint_shown || !self.shell.tray_active() {
            return;
        }
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        let delivered = tray.notify(
            "OxidBit is still running",
            "Click the tray icon to reopen OxidBit. Choose Exit OxidBit in the tray menu to quit.",
        );
        if !delivered {
            // Keep the hint pending so the next hide can try again.
            return;
        }
        self.tray_hint_shown = true;
        if let Some(parent) = self.hint_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&self.hint_path, b"1\n");
    }

    /// Track the current window placement for `window.json`. Skipped while
    /// hidden or minimized so the saved placement stays the normal window.
    fn observe_placement(&mut self, ctx: &egui::Context) {
        if self.shell.is_hidden() {
            return;
        }
        let viewport = ctx.input(|i| i.viewport().clone());
        if viewport.minimized.unwrap_or(false) {
            return;
        }
        let Some(size_rect) = viewport.inner_rect.or(viewport.outer_rect) else {
            return;
        };
        let pos_rect = viewport.outer_rect.unwrap_or(size_rect);
        let maximized = viewport.maximized.unwrap_or(false);
        let placement = if maximized {
            match self.pending_placement.or(self.last_placement) {
                Some(mut normal) => {
                    normal.maximized = true;
                    normal
                }
                None => WindowPlacement {
                    x: pos_rect.min.x,
                    y: pos_rect.min.y,
                    width: size_rect.width(),
                    height: size_rect.height(),
                    maximized: true,
                },
            }
        } else {
            WindowPlacement {
                x: pos_rect.min.x,
                y: pos_rect.min.y,
                width: size_rect.width(),
                height: size_rect.height(),
                maximized: false,
            }
        };
        let Some(placement) = placement.sanitized() else {
            return;
        };
        if self.pending_placement != Some(placement) {
            self.pending_placement = Some(placement);
        }
        if self.pending_placement != self.last_placement {
            let due = self
                .last_geometry_save
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(800));
            if due {
                self.flush_placement();
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    fn flush_placement(&mut self) {
        let Some(placement) = self.pending_placement else {
            return;
        };
        if self.last_placement == Some(placement) {
            return;
        }
        self.last_geometry_save = Some(Instant::now());
        if window_state::save(&self.window_path, &placement) {
            self.last_placement = Some(placement);
        }
    }

    /// Route a title-bar or OS close request through the shell: hide in the
    /// tray when Close to tray is on, otherwise latch quit and shut down.
    fn handle_close(&mut self, ctx: &egui::Context, from_system: bool) {
        let exit_requested = self.app.is_exit_requested();
        match self
            .exit
            .request_close(&mut self.shell, exit_requested, from_system)
        {
            CloseRequest::Hide(commands) => self.apply_shell(ctx, commands),
            CloseRequest::Exit => {
                self.flush_placement();
                self.exit.drive(ctx, &self.input_tx, from_system);
            }
        }
    }
}

impl eframe::App for BackendApp {
    /// Runs before `ui` on visible frames and alone while the window is hidden
    /// in the tray, so tray clicks and exit requests work while hidden.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_model();
        let snapshot = self.model_rx.borrow().clone();

        let pref_commands = self.shell.set_preferences(
            snapshot.settings.minimize_to_tray,
            snapshot.settings.close_to_tray,
            snapshot.settings.show_tray_icon,
        );
        apply_shell_commands(ctx, &pref_commands);
        if let Some(tray) = self.tray.as_ref() {
            if self.tray_visible != snapshot.settings.show_tray_icon {
                self.tray_visible = snapshot.settings.show_tray_icon;
                tray.set_visible(self.tray_visible);
            }
        }

        if !self.started {
            self.started = true;
            if self.start_minimized {
                if self.start_in_tray {
                    // eframe shows the window after painting its first frame;
                    // this command runs after that show in the same pass, so a
                    // tray start with --minimized stays hidden.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                } else {
                    apply_shell_commands(ctx, &[ShellCommand::Minimize]);
                }
            }
        }

        if let Some(tray) = self.tray.as_ref() {
            let texts = tray_texts(&snapshot);
            if texts.tooltip != self.tray_tooltip {
                self.tray_tooltip = texts.tooltip;
                tray.set_tooltip(&self.tray_tooltip);
            }
            if texts.status != self.tray_status {
                self.tray_status = texts.status;
                tray.set_status(&self.tray_status);
            }
        }
        // Activation from a second launch must restore the window even when
        // there is no tray handle at all (spawn failed or tray unavailable).
        if self.signals.show.swap(false, Ordering::SeqCst) {
            let commands = self.shell.show_requested();
            self.apply_shell(ctx, commands);
        }
        if self.tray.is_some() {
            if self.signals.exit.swap(false, Ordering::SeqCst) {
                self.shell.request_quit();
            }
            if self.signals.pause_all.swap(false, Ordering::SeqCst) {
                let _ = self.input_tx.send(Input::Ui(UiAction::PauseAll));
            }
            if self.signals.resume_all.swap(false, Ordering::SeqCst) {
                let _ = self.input_tx.send(Input::Ui(UiAction::ResumeAll));
            }
            if self.signals.open_downloads.swap(false, Ordering::SeqCst) {
                let _ = self
                    .input_tx
                    .send(Input::Ui(UiAction::OpenPath(String::new())));
            }
        }

        if gate_closed_warning(
            self.prev_gate_open,
            self.prev_vpn_mode,
            snapshot.vpn.gate_open,
            snapshot.vpn.mode,
            self.shell.is_hidden(),
        ) {
            if let Some(tray) = self.tray.as_ref() {
                let _ = tray.notify("OxidBit", "VPN gate closed. The torrent engine stopped.");
            }
        }
        self.prev_gate_open = snapshot.vpn.gate_open;
        self.prev_vpn_mode = snapshot.vpn.mode;

        self.observe_placement(ctx);

        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let commands = self.shell.observe_minimized(minimized);
        self.apply_shell(ctx, commands);

        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if self.shell.quit_requested()
            || self.exit.is_shutting_down()
            || self.app.is_exit_requested()
        {
            self.flush_placement();
            self.exit.drive(ctx, &self.input_tx, close_requested);
        } else if close_requested {
            self.handle_close(ctx, true);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        <OxidBitApp as eframe::App>::ui(&mut self.app, ui, frame);

        for action in self.app.take_actions() {
            let _ = self.input_tx.send(Input::Ui(action));
        }

        let ctx = ui.ctx().clone();
        if self.app.take_minimize_request() {
            let commands = self.shell.minimize_requested();
            self.apply_shell(&ctx, commands);
        }
        if self.app.is_close_requested() {
            self.app.clear_close_request();
            self.handle_close(&ctx, false);
        }

        // Backend model changes wake the renderer through the watch-task below;
        // no periodic snapshot poll is needed while the window is idle.
    }
}

fn run_gui(
    cli: Cli,
    settings_path: std::path::PathBuf,
    trackers_path: std::path::PathBuf,
) -> ExitCode {
    let prefs = PersistedSettings::load(&settings_path);
    let start_minimized = cli.force_minimized || prefs.start_minimized;
    let window_path = app_config_dir().join("window.json");
    let saved_window = window_state::load(&window_path);
    log::info(
        "app",
        &format!(
            "GUI starting (mode={:?}, minimized={start_minimized})",
            prefs.vpn_mode
        ),
    );

    let instance: Option<Arc<SingleInstance>> = match SingleInstance::acquire_or_forward() {
        Ok(InstanceRole::Primary(instance)) => Some(Arc::new(instance)),
        Ok(InstanceRole::Forwarded) => {
            log::info("app", "forwarded to existing instance");
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            // Never start a second GUI copy when exclusivity cannot be confirmed.
            let msg = err.to_string();
            eprintln!("OxidBit: {msg}");
            log::error("app", &msg);
            return ExitCode::from(1);
        }
    };

    let rt = match build_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("OxidBit: {err}");
            log::error("app", &err);
            return ExitCode::from(2);
        }
    };
    let workers = worker_threads();
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let (backend, model_rx) = Backend::bootstrap(
        settings_path,
        trackers_path,
        input_tx.clone(),
        workers,
        cli.inputs,
    );
    let backend_task = rt.spawn(backend.run(input_rx));

    let wake_ctx: Arc<OnceLock<egui::Context>> = Arc::new(OnceLock::new());
    let signals = TraySignals {
        show: Arc::new(AtomicBool::new(false)),
        exit: Arc::new(AtomicBool::new(false)),
        pause_all: Arc::new(AtomicBool::new(false)),
        resume_all: Arc::new(AtomicBool::new(false)),
        open_downloads: Arc::new(AtomicBool::new(false)),
    };

    // Forward magnet links sent by later OxidBit launches, and show the window
    // when another launch arrives, even while it is hidden in the tray.
    if let Some(instance) = &instance {
        let weak = Arc::downgrade(instance);
        let tx = input_tx.clone();
        let show = signals.show.clone();
        let wake = wake_ctx.clone();
        let _ = std::thread::Builder::new()
            .name("oxidbit-forward".to_string())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(120));
                    let Some(instance) = weak.upgrade() else {
                        break;
                    };
                    for item in instance.poll_forwarded() {
                        let _ = tx.send(Input::ForwardedMagnet(item));
                    }
                    if instance.take_activation_request() {
                        show.store(true, Ordering::SeqCst);
                        if let Some(ctx) = wake.get() {
                            ctx.request_repaint();
                        }
                    }
                }
            });
    }

    let initial_model = model_rx.borrow().clone();
    let initial_texts = tray_texts(&initial_model);
    let tray = match TrayIcon::spawn(TrayOptions {
        tooltip: initial_texts.tooltip,
        status: initial_texts.status,
        show_label: "Show OxidBit".to_string(),
        pause_label: "Pause all".to_string(),
        resume_label: "Resume all".to_string(),
        open_downloads_label: "Open download folder".to_string(),
        exit_label: "Exit OxidBit".to_string(),
        on_show: tray_signal(signals.show.clone(), wake_ctx.clone()),
        on_pause_all: tray_signal(signals.pause_all.clone(), wake_ctx.clone()),
        on_resume_all: tray_signal(signals.resume_all.clone(), wake_ctx.clone()),
        on_open_downloads: tray_signal(signals.open_downloads.clone(), wake_ctx.clone()),
        on_exit: tray_signal(signals.exit.clone(), wake_ctx.clone()),
    }) {
        Ok(tray) => Some(tray),
        Err(err) => {
            log::info("app", &format!("tray icon not available: {err}"));
            None
        }
    };
    let show_tray_icon = prefs.show_tray_icon;
    let minimize_to_tray = prefs.minimize_to_tray;
    let close_to_tray = prefs.close_to_tray;
    if let Some(tray) = tray.as_ref() {
        tray.set_visible(show_tray_icon);
    }
    let start_in_tray = start_minimized && tray.is_some() && show_tray_icon && minimize_to_tray;
    log::info(
        "app",
        &format!(
            "tray icon {} (show tray icon: {show_tray_icon}, minimize to tray: {minimize_to_tray}, close to tray: {close_to_tray}, start in tray: {start_in_tray})",
            if tray.is_some() {
                "enabled"
            } else {
                "disabled"
            }
        ),
    );

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("OxidBit")
        .with_app_id("OxidBit")
        .with_icon(oxidbit_gui::window_icon())
        .with_decorations(false)
        .with_resizable(true)
        .with_visible(!start_in_tray)
        .with_inner_size([1600.0, 900.0])
        .with_min_inner_size([window_state::MIN_WIDTH, window_state::MIN_HEIGHT]);
    if let Some(placement) = saved_window {
        viewport = viewport
            .with_position(egui::pos2(placement.x, placement.y))
            .with_inner_size([placement.width, placement.height])
            .with_maximized(placement.maximized);
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let creator_rx = model_rx;
    let creator_tx = input_tx.clone();
    let wake_handle = rt.handle().clone();
    let creator_wake = wake_ctx.clone();
    let creator_signals = signals;
    let result = eframe::run_native(
        "OxidBit",
        native_options,
        Box::new(move |cc| {
            let _ = creator_wake.set(cc.egui_ctx.clone());
            let mut wake_rx = creator_rx.clone();
            let wake_ctx = cc.egui_ctx.clone();
            wake_handle.spawn(async move {
                while wake_rx.changed().await.is_ok() {
                    wake_ctx.request_repaint();
                }
            });
            Ok(Box::new(BackendApp::new(
                cc,
                creator_rx,
                creator_tx,
                start_minimized,
                start_in_tray,
                tray,
                creator_signals,
            )))
        }),
    );

    // Window is closed: make sure the backend has flushed and stopped everything.
    let _ = input_tx.send(Input::Shutdown(Arc::new(AtomicBool::new(false))));
    let _ =
        rt.block_on(async { tokio::time::timeout(Duration::from_secs(15), backend_task).await });
    drop(instance);

    match result {
        Ok(()) => {
            log::info("app", "GUI exited normally");
            ExitCode::SUCCESS
        }
        Err(err) => {
            let msg = format!("the window could not start: {err}");
            eprintln!("OxidBit: {msg}");
            log::error("app", &msg);
            ExitCode::from(2)
        }
    }
}
