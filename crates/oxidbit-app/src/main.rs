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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use oxidbit_gui::{OxidBitApp, VpnModeUi};
use oxidbit_platform::{InstanceRole, SingleInstance};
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
    --minimized          Start with the main window minimized.\n\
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

struct BackendApp {
    app: OxidBitApp,
    model_rx: tokio::sync::watch::Receiver<Arc<oxidbit_gui::UiModel>>,
    input_tx: mpsc::UnboundedSender<Input>,
    shutdown_done: Arc<AtomicBool>,
    shutting_down: bool,
    shutdown_sent_at: Option<Instant>,
    started: bool,
    start_minimized: bool,
}

impl BackendApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        model_rx: tokio::sync::watch::Receiver<Arc<oxidbit_gui::UiModel>>,
        input_tx: mpsc::UnboundedSender<Input>,
        start_minimized: bool,
    ) -> Self {
        let initial = model_rx.borrow().clone();
        Self {
            app: OxidBitApp::new(cc, initial),
            model_rx,
            input_tx,
            shutdown_done: Arc::new(AtomicBool::new(false)),
            shutting_down: false,
            shutdown_sent_at: None,
            started: false,
            start_minimized,
        }
    }
}

impl eframe::App for BackendApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if !self.started {
            self.started = true;
            if self.start_minimized {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }

        if self.model_rx.has_changed().unwrap_or(false) {
            let model = self.model_rx.borrow_and_update().clone();
            self.app.set_model(model);
        }

        <OxidBitApp as eframe::App>::ui(&mut self.app, ui, frame);

        for action in self.app.take_actions() {
            let _ = self.input_tx.send(Input::Ui(action));
        }

        if self.app.is_close_requested() {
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
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ui.ctx().request_repaint_after(Duration::from_millis(80));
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

    // Forward magnet links sent by later OxidBit launches.
    if let Some(instance) = &instance {
        let weak = Arc::downgrade(instance);
        let tx = input_tx.clone();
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
                }
            });
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OxidBit")
            .with_app_id("OxidBit")
            .with_icon(oxidbit_gui::window_icon())
            .with_decorations(false)
            .with_resizable(true)
            .with_inner_size([1600.0, 900.0])
            .with_min_inner_size([1180.0, 720.0]),
        ..Default::default()
    };

    let creator_rx = model_rx;
    let creator_tx = input_tx.clone();
    let wake_handle = rt.handle().clone();
    let result = eframe::run_native(
        "OxidBit",
        native_options,
        Box::new(move |cc| {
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
