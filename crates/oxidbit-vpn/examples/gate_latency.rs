//! Local gate latency probe: prints the duration of several consecutive local checks.
//! Run with: cargo run -p oxidbit-vpn --example gate_latency

use std::time::Instant;

use oxidbit_vpn::{GateConfig, GateMode, check_local_gate};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cfg = GateConfig {
        mode: GateMode::NordApp,
        baseline_direct_ip: None,
    };
    for i in 1..=5 {
        let started = Instant::now();
        let report = check_local_gate(&cfg).await;
        let ms = started.elapsed().as_millis();
        println!(
            "local check {i}: {ms} ms, open={}, blockers={}, checks={}",
            report.open,
            report.blockers.len(),
            report.checks.len()
        );
    }
}
