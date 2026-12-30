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

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use oxidbit_gui::{OxidBitApp, VpnModeUi};
use oxidbit_platform::{InstanceRole, SingleInstance, TrayIcon, TrayOptions};
use oxidbit_vpn::check_gate;
use tokio::sync::mpsc;

use crate::backend::{Backend, Input, smoke_summary};
use crate::settings::{PersistedSettings, app_config_dir};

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
    --minimized          Start minimized. On Windows, starts in the tray when Minimize to tray is on.\n\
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

/// Viewport actions chosen by the window shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellCommand {
    Minimize,
    Unminimize,
    Hide,
    Show,
    Focus,
    CancelClose,
}

fn apply_shell_commands(ctx: &egui::Context, commands: &[ShellCommand]) {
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

/// Visibility state of the main window. With the tray icon, the Minimize to
/// tray and Close to tray settings choose whether minimize and close hide the
/// window in the notification area or keep the normal taskbar minimize and
/// close-to-exit behavior. Without a tray, the old behavior always stays.
#[derive(Clone, Copy, Debug)]
struct TrayWindowState {
    tray: bool,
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
    fn new(tray: bool, start_hidden: bool) -> Self {
        Self {
            tray,
            hidden: tray && start_hidden,
            minimize_to_tray: true,
            close_to_tray: true,
            awaiting_restore: false,
            prev_minimized: false,
            quit_requested: false,
        }
    }

    /// Follow the saved Minimize to tray and Close to tray settings. A change
    /// applies at once without a restart.
    fn set_preferences(&mut self, minimize_to_tray: bool, close_to_tray: bool) {
        self.minimize_to_tray = minimize_to_tray;
        self.close_to_tray = close_to_tray;
    }

    fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    fn request_quit(&mut self) {
        self.quit_requested = true;
    }

    /// Title-bar Minimize: hide to the tray when Minimize to tray is on,
    /// otherwise minimize normally to the taskbar.
    fn minimize_requested(&mut self) -> Vec<ShellCommand> {
        if self.tray && self.minimize_to_tray {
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

    /// Tray Show (left-click, double-click, Show menu item, or a second launch).
    fn show_requested(&mut self) -> Vec<ShellCommand> {
        if !self.tray {
            return Vec::new();
        }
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
    fn observe_minimized(&mut self, minimized: bool) -> Vec<ShellCommand> {
        let mut commands = Vec::new();
        if self.awaiting_restore {
            if !minimized {
                self.awaiting_restore = false;
                self.prev_minimized = false;
            }
        } else if self.tray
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
    /// from Windows (Alt+F4, taskbar Close). Returns commands when Close to
    /// tray is on and the app stays in the tray, or `None` when the app must
    /// shut down and exit. A close that exits latches `quit_requested` so the
    /// shell keeps driving the shutdown until the window closes.
    fn close_requested(&mut self, exit: bool, from_system: bool) -> Option<Vec<ShellCommand>> {
        if exit || !self.tray || !self.close_to_tray {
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

fn tray_signal(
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

struct BackendApp {
    app: OxidBitApp,
    model_rx: tokio::sync::watch::Receiver<Arc<oxidbit_gui::UiModel>>,
    input_tx: mpsc::UnboundedSender<Input>,
    shutdown_done: Arc<AtomicBool>,
    shutting_down: bool,
    shutdown_sent_at: Option<Instant>,
    started: bool,
    start_minimized: bool,
    start_in_tray: bool,
    tray: Option<TrayIcon>,
    tray_show: Arc<AtomicBool>,
    tray_exit: Arc<AtomicBool>,
    shell: TrayWindowState,
}

impl BackendApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        model_rx: tokio::sync::watch::Receiver<Arc<oxidbit_gui::UiModel>>,
        input_tx: mpsc::UnboundedSender<Input>,
        start_minimized: bool,
        start_in_tray: bool,
        minimize_to_tray: bool,
        close_to_tray: bool,
        tray: Option<TrayIcon>,
        tray_show: Arc<AtomicBool>,
        tray_exit: Arc<AtomicBool>,
    ) -> Self {
        let initial = model_rx.borrow().clone();
        let mut shell = TrayWindowState::new(tray.is_some(), start_in_tray);
        shell.set_preferences(minimize_to_tray, close_to_tray);
        Self {
            app: OxidBitApp::new(cc, initial),
            model_rx,
            input_tx,
            shutdown_done: Arc::new(AtomicBool::new(false)),
            shutting_down: false,
            shutdown_sent_at: None,
            started: false,
            start_minimized,
            start_in_tray,
            tray,
            tray_show,
            tray_exit,
            shell,
        }
    }

    fn sync_model(&mut self) {
        if self.model_rx.has_changed().unwrap_or(false) {
            let model = self.model_rx.borrow_and_update().clone();
            self.app.set_model(model);
        }
    }

    /// Tell the backend to shut down, then close the window when it finishes.
    fn drive_exit(&mut self, ctx: &egui::Context, close_requested: bool) {
        if !self.shutting_down {
            self.shutting_down = true;
            self.shutdown_sent_at = Some(Instant::now());
            let _ = self
                .input_tx
                .send(Input::Shutdown(self.shutdown_done.clone()));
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

impl eframe::App for BackendApp {
    /// Runs before `ui` on visible frames and alone while the window is hidden
    /// in the tray, so tray clicks and exit requests work while hidden.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_model();
        {
            let model = self.model_rx.borrow();
            self.shell.set_preferences(
                model.settings.minimize_to_tray,
                model.settings.close_to_tray,
            );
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
        if self.tray.is_some() {
            if self.tray_exit.swap(false, Ordering::SeqCst) {
                self.shell.request_quit();
            }
            if self.tray_show.swap(false, Ordering::SeqCst) {
                let commands = self.shell.show_requested();
                apply_shell_commands(ctx, &commands);
            }
        }
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let commands = self.shell.observe_minimized(minimized);
        apply_shell_commands(ctx, &commands);

        let close_requested = ctx.input(|i| i.viewport().close_requested());
        let exit = self.shell.quit_requested() || self.app.is_exit_requested();
        if exit || self.shutting_down {
            self.drive_exit(ctx, close_requested);
        } else if close_requested {
            if let Some(commands) = self.shell.close_requested(false, true) {
                apply_shell_commands(ctx, &commands);
            } else {
                self.drive_exit(ctx, true);
            }
        } else if self.tray.is_none() && self.app.is_close_requested() {
            // Title-bar Close on a platform without a tray.
            self.drive_exit(ctx, false);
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
            apply_shell_commands(&ctx, &commands);
        }
        if self.app.is_close_requested() {
            let exit = self.shell.quit_requested() || self.app.is_exit_requested();
            if let Some(commands) = self.shell.close_requested(exit, false) {
                self.app.clear_close_request();
                apply_shell_commands(&ctx, &commands);
            } else {
                self.drive_exit(&ctx, false);
            }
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
    let tray_show = Arc::new(AtomicBool::new(false));
    let tray_exit = Arc::new(AtomicBool::new(false));

    // Forward magnet links sent by later OxidBit launches, and show the window
    // when another launch arrives, even while it is hidden in the tray.
    if let Some(instance) = &instance {
        let weak = Arc::downgrade(instance);
        let tx = input_tx.clone();
        let show = tray_show.clone();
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

    let tray = match TrayIcon::spawn(TrayOptions {
        tooltip: "OxidBit".to_string(),
        show_label: "Show OxidBit".to_string(),
        exit_label: "Exit OxidBit".to_string(),
        on_show: tray_signal(tray_show.clone(), wake_ctx.clone()),
        on_exit: tray_signal(tray_exit.clone(), wake_ctx.clone()),
    }) {
        Ok(tray) => Some(tray),
        Err(err) => {
            log::info("app", &format!("tray icon not available: {err}"));
            None
        }
    };
    let minimize_to_tray = prefs.minimize_to_tray;
    let close_to_tray = prefs.close_to_tray;
    let start_in_tray = start_minimized && tray.is_some() && minimize_to_tray;
    log::info(
        "app",
        &format!(
            "tray icon {} (minimize to tray: {minimize_to_tray}, close to tray: {close_to_tray}, start in tray: {start_in_tray})",
            if tray.is_some() { "enabled" } else { "disabled" }
        ),
    );

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OxidBit")
            .with_app_id("OxidBit")
            .with_icon(oxidbit_gui::window_icon())
            .with_decorations(false)
            .with_resizable(true)
            .with_visible(!start_in_tray)
            .with_inner_size([1600.0, 900.0])
            .with_min_inner_size([1180.0, 720.0]),
        ..Default::default()
    };

    let creator_rx = model_rx;
    let creator_tx = input_tx.clone();
    let wake_handle = rt.handle().clone();
    let creator_wake = wake_ctx.clone();
    let creator_show = tray_show.clone();
    let creator_exit = tray_exit.clone();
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
                minimize_to_tray,
                close_to_tray,
                tray,
                creator_show,
                creator_exit,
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

#[cfg(test)]
mod tests {
    use super::{ShellCommand, TrayWindowState};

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
        // Show is a no-op without a tray.
        let mut plain = TrayWindowState::new(false, false);
        assert!(plain.show_requested().is_empty());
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
        state.set_preferences(false, false);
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
        mixed.set_preferences(false, true);
        assert_eq!(mixed.minimize_requested(), vec![ShellCommand::Minimize]);
        assert_eq!(
            mixed.close_requested(false, false),
            Some(vec![ShellCommand::Hide])
        );
        assert!(mixed.hidden);

        // Minimize to tray with Close to tray off: minimize hides, Close exits.
        let mut mixed = TrayWindowState::new(true, false);
        mixed.set_preferences(true, false);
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
        state.set_preferences(true, false);
        assert_eq!(state.close_requested(false, true), None);
        assert!(state.quit_requested());

        // The title-bar Close button with Close to tray off does the same.
        let mut state = TrayWindowState::new(true, false);
        state.set_preferences(true, false);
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
}
