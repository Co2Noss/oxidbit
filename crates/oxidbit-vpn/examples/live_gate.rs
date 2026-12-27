//! Run a live gate check and print the JSON report.
//! Usage: cargo run -p oxidbit-vpn --example live_gate -- [nordapp|builtin]
//! Optional env: OXIDBIT_BASELINE=<direct public ip>

use oxidbit_vpn::{GateConfig, GateMode, check_gate};

#[tokio::main]
async fn main() {
    let mode = match std::env::args().nth(1).as_deref() {
        Some("builtin") => GateMode::BuiltIn,
        _ => GateMode::NordApp,
    };
    let baseline_direct_ip = std::env::var("OXIDBIT_BASELINE")
        .ok()
        .and_then(|s| s.trim().parse().ok());
    let report = check_gate(&GateConfig {
        mode,
        baseline_direct_ip,
    })
    .await;
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
