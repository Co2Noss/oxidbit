//! Background VPN gate probes.
//!
//! Two independent loops run concurrently:
//! * a fast local loop (adapter + winning default route + DNS) that runs a
//!   check about every 250 ms (checks take about 0.25 s), so a VPN drop stops
//!   torrent traffic in under a second;
//! * a full loop (local + multi-source exit-IP verification), triggered on
//!   demand and at least every 12 seconds.
//!
//! The coordinator decides whether the gate is open. Stale full results are
//! rejected by comparing the epoch captured at probe start with the current
//! epoch.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use oxidbit_vpn::{GateConfig, GateMode, GateReport, check_gate, check_local_gate};
use tokio::sync::{Notify, mpsc};

use crate::backend::{Input, InternalEvent};

#[derive(Clone)]
pub struct GateShared {
    config: Arc<RwLock<GateConfig>>,
    epoch: Arc<AtomicU64>,
    notify: Arc<Notify>,
    /// Latest local-only result written by the fast loop as soon as it returns.
    /// The coordinator checks this flag before and after long awaits so a VPN
    /// drop cannot wait behind an engine start or stop.
    local_ok: Arc<AtomicBool>,
}

impl GateShared {
    pub fn new(config: GateConfig) -> Self {
        Self {
            config: Arc::new(RwLock::new(config)),
            epoch: Arc::new(AtomicU64::new(1)),
            notify: Arc::new(Notify::new()),
            local_ok: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn local_ok(&self) -> bool {
        self.local_ok.load(Ordering::SeqCst)
    }

    pub fn set_local_ok(&self, ok: bool) {
        self.local_ok.store(ok, Ordering::SeqCst);
    }

    pub fn snapshot(&self) -> (GateConfig, u64) {
        let cfg = self.config.read().map(|g| g.clone()).unwrap_or_default();
        (cfg, self.epoch.load(Ordering::SeqCst))
    }

    pub fn set_config(&self, config: GateConfig) {
        if let Ok(mut guard) = self.config.write() {
            *guard = config;
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    pub fn bump_epoch(&self) -> u64 {
        self.epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn trigger(&self) {
        self.notify.notify_one();
    }
}

pub fn spawn_gate_loop(shared: GateShared, tx: mpsc::UnboundedSender<Input>) {
    let local_shared = shared.clone();
    let local_tx = tx.clone();
    let local = tokio::spawn(async move {
        loop {
            let (cfg, epoch) = local_shared.snapshot();
            let mode = cfg.mode;
            let report: GateReport = check_local_gate(&cfg).await;
            if local_shared.epoch() != epoch {
                // The epoch moved while this probe ran (VPN mode or tunnel
                // change). Drop the stale result without touching local_ok.
                tokio::time::sleep(Duration::from_millis(25)).await;
                continue;
            }
            local_shared.set_local_ok(report.open);
            if local_tx
                .send(Input::Internal(InternalEvent::GateLocal {
                    report,
                    epoch,
                    mode,
                }))
                .is_err()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });

    tokio::spawn(async move {
        let mut first = true;
        loop {
            if !first {
                tokio::select! {
                    _ = shared.notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(12)) => {}
                }
            }
            first = false;
            let (cfg, epoch) = shared.snapshot();
            let mode: GateMode = cfg.mode;
            if tx
                .send(Input::Internal(InternalEvent::GateFullStarted {
                    epoch,
                    mode,
                }))
                .is_err()
            {
                break;
            }
            let report = check_gate(&cfg).await;
            if tx
                .send(Input::Internal(InternalEvent::GateFull {
                    report,
                    epoch,
                    mode,
                }))
                .is_err()
            {
                break;
            }
        }
        local.abort();
    });
}
