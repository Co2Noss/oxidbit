//! Tunnel setup, BoringTun/Wintun event loop and lifecycle management.
//!
//! The hot path is a single async task that owns the BoringTun state machine:
//!
//! * A dedicated OS thread blocks on `Wintun::Session::receive_blocking()` and
//!   forwards whole packets through a bounded channel (no packet copy).
//! * Outbound packets are encrypted by BoringTun and sent to the WireGuard
//!   endpoint over UDP.
//! * Inbound UDP datagrams are decrypted and written back to Wintun.
//! * A 100 ms timer drives handshake retries, rekeying and keepalives.
//!
//! Every route/DNS change is recorded in a [`CleanupPlan`] so normal stop,
//! errors and unexpected `Drop` all remove the endpoint bypass route and the
//! tunnel routes again.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use boringtun::noise::{Packet, Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use ipnet::IpNet;
use tokio::net::UdpSocket;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

use crate::config::WgConfig;
use crate::network::{
    self, CleanupPlan, RouteEntry, add_ip_addresses, add_route, choose_physical_route,
    configure_interface, is_our_adapter, query_default_routes, resolve_dns_servers,
    resolve_endpoint, run_cleanup_async, run_cleanup_sync, tunnel_next_hop,
};
use crate::{ADAPTER_DESCRIPTION, ADAPTER_NAME, WgError};

/// Default WireGuard MTU used when the config does not set one.
pub const DEFAULT_MTU: u16 = 1420;

/// Deterministic adapter GUID so Windows reuses the same OxidBit Wintun
/// adapter identity between sessions.
const WINTUN_ADAPTER_GUID: u128 = 0x4f58_4442_4954_0001_0000_0000_0000_0001;

/// Interface metric for the Wintun adapter. Together with a zero route metric
/// the tunnel default route has effective metric 1 and wins over physical
/// adapters (typically 20+) and NordLynx (typically 6).
const TUNNEL_INTERFACE_METRIC: u32 = 1;

/// Host route metric for the WireGuard endpoint (prefix length wins anyway).
const ENDPOINT_ROUTE_METRIC: u32 = 1;

/// Routes inside the tunnel.
const TUNNEL_ROUTE_METRIC: u32 = 0;

const EVENT_TICK: Duration = Duration::from_millis(100);
const RX_CHANNEL_CAPACITY: usize = 2048;
const HANDSHAKE_HINT_AFTER: Duration = Duration::from_secs(8);

/// Lifecycle state of a tunnel.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub enum TunnelState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

/// Snapshot of a tunnel's runtime state, safe to poll from a GUI thread.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct TunnelStatus {
    pub state: TunnelState,
    pub handshake_ok: bool,
    pub bytes_tx: u64,
    pub bytes_rx: u64,
    pub last_handshake_unix: Option<u64>,
    pub message: Option<String>,
    pub adapter_name: String,
    pub interface_ip: Option<String>,
    pub endpoint: Option<String>,
}

struct StopState {
    flag: AtomicBool,
    notify: Notify,
    session: Arc<wintun::Session>,
}

struct TunnelIo {
    session: Arc<wintun::Session>,
    socket: UdpSocket,
    endpoint: SocketAddr,
    tunn: Tunn,
}

/// Handle to a running WireGuard tunnel.
///
/// The tunnel keeps running until [`TunnelHandle::stop`] is awaited or the
/// handle is dropped. Dropping the handle aborts the tunnel task and performs
/// a blocking cleanup of the routes added by OxidBit.
pub struct TunnelHandle {
    status: Arc<Mutex<TunnelStatus>>,
    stop: Arc<StopState>,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    plan: Arc<CleanupPlan>,
    suppress_drop_cleanup: bool,
}

impl TunnelHandle {
    /// Cheap snapshot for UI polling.
    pub fn status(&self) -> TunnelStatus {
        lock_status(&self.status).clone()
    }

    /// True while the tunnel task is alive and has not reported an error.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
            && !matches!(lock_status(&self.status).state, TunnelState::Error(_))
    }

    /// Stop the tunnel, wait for the event loop to close sockets/routes, and
    /// return once cleanup has run.
    pub async fn stop(mut self) {
        self.suppress_drop_cleanup = true;
        signal_stop(&self.stop);
        self.running.store(false, Ordering::Release);

        if let Some(mut join) = self.join.take() {
            let joined = tokio::time::timeout(Duration::from_secs(6), &mut join).await;
            match joined {
                Ok(Ok(())) => {}
                _ => {
                    // Task panicked, was cancelled, or cleanup is taking too
                    // long. Abort and perform cleanup ourselves.
                    join.abort();
                    let plan = self.plan.clone();
                    let _ = tokio::time::timeout(Duration::from_secs(4), run_cleanup_async(&plan))
                        .await;
                    let plan_sync = self.plan.clone();
                    let _ = tokio::time::timeout(
                        Duration::from_secs(4),
                        tokio::task::spawn_blocking(move || run_cleanup_sync(&plan_sync)),
                    )
                    .await;
                }
            }
        }

        {
            let mut status = lock_status(&self.status);
            status.state = TunnelState::Disconnected;
            status.handshake_ok = false;
            status.message = Some("Tunnel stopped".to_string());
        }
        self.running.store(false, Ordering::Release);
    }
}

impl Drop for TunnelHandle {
    fn drop(&mut self) {
        if self.suppress_drop_cleanup {
            return;
        }
        // Unexpected drop (for example `BuiltInController` replaced without a
        // stop, or a panic unwinding). Signal, abort the task, then remove our
        // routes synchronously so no default route via a dead Wintun adapter
        // or stale endpoint bypass route remains.
        signal_stop(&self.stop);
        self.running.store(false, Ordering::Release);
        if let Some(join) = self.join.take() {
            join.abort();
        }
        run_cleanup_sync(&self.plan);
    }
}

fn signal_stop(stop: &StopState) {
    stop.flag.store(true, Ordering::Release);
    let _ = stop.session.shutdown();
    stop.notify.notify_waiters();
}

fn lock_status(mutex: &Mutex<TunnelStatus>) -> MutexGuard<'_, TunnelStatus> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Set up a WireGuard tunnel from a parsed configuration.
///
/// Requires Administrator rights. The function returns once the Wintun adapter,
/// addresses, DNS, routes, UDP socket and tunnel task are created. The
/// handshake completes asynchronously; poll [`TunnelHandle::status`].
pub async fn connect(
    config: &WgConfig,
    wintun_dll_override: Option<PathBuf>,
) -> Result<TunnelHandle, WgError> {
    config.validate()?;

    if !network::is_elevated() {
        return Err(WgError::NotElevated);
    }

    // Resolve the endpoint and DNS before touching any routes.
    let endpoint = resolve_endpoint(&config.peer.endpoint).await?;
    let dns_ips = resolve_dns_servers(&config.interface.dns).await?;

    // Pick the physical default route for the endpoint's address family.
    let routes = query_default_routes().await?;
    // If the host has any IPv6 default route, IPv6 must be routed into the
    // tunnel without fallback. Ignore stale routes on our own adapter. On
    // IPv4-only hosts an IPv6 setup failure cannot leak IPv6 traffic, so it is
    // tolerated.
    let physical_ipv6_default_exists = routes
        .iter()
        .any(|r| r.is_ipv6 && !r.next_hop.trim().is_empty() && !is_our_adapter(r));
    let physical = choose_physical_route(&routes, endpoint.is_ipv6())?;
    tracing::debug!(
        endpoint = %endpoint,
        underlay = %physical.alias,
        underlay_index = physical.interface_index,
        "selected physical underlay for WireGuard endpoint"
    );

    let dll_path = match wintun_dll_override {
        Some(path) => path,
        None => network::wintun_dll_path()?,
    };

    let private_key = config.private_key_bytes()?;
    let peer_public_key = config.peer_public_key_bytes()?;
    let preshared_key = config.preshared_key_bytes()?;

    let mut plan = CleanupPlan::default();
    let setup = setup_tunnel(
        config,
        &dll_path,
        endpoint,
        &physical,
        dns_ips,
        private_key,
        peer_public_key,
        preshared_key,
        physical_ipv6_default_exists,
        &mut plan,
    )
    .await;

    let io = match setup {
        Ok(io) => io,
        Err(err) => {
            // Wintun adapter/session (if any) have been dropped inside
            // setup_tunnel; remove endpoint route/DNS that may have been added.
            run_cleanup_async(&plan).await;
            return Err(err);
        }
    };

    let alias = plan.wintun_alias.clone();
    let interface_ip = config
        .interface
        .addresses
        .iter()
        .find(|cidr| {
            cidr.parse::<IpNet>()
                .map(|n| n.addr().is_ipv4())
                .unwrap_or(false)
        })
        .or_else(|| config.interface.addresses.first())
        .cloned();

    let status = Arc::new(Mutex::new(TunnelStatus {
        state: TunnelState::Connecting,
        handshake_ok: false,
        bytes_tx: 0,
        bytes_rx: 0,
        last_handshake_unix: None,
        message: Some("Starting WireGuard handshake...".to_string()),
        adapter_name: alias,
        interface_ip,
        endpoint: Some(endpoint.to_string()),
    }));
    let running = Arc::new(AtomicBool::new(true));
    let plan = Arc::new(plan);
    let stop = Arc::new(StopState {
        flag: AtomicBool::new(false),
        notify: Notify::new(),
        session: io.session.clone(),
    });

    let (packet_tx, packet_rx) = mpsc::channel::<wintun::Packet>(RX_CHANNEL_CAPACITY);
    let recv_thread = match spawn_receive_thread(
        io.session.clone(),
        packet_tx,
        stop.clone(),
        status.clone(),
        running.clone(),
    ) {
        Ok(handle) => handle,
        Err(err) => {
            run_cleanup_async(&plan).await;
            return Err(err);
        }
    };

    let task_plan = plan.clone();
    let task_status = status.clone();
    let task_stop = stop.clone();
    let task_running = running.clone();
    let join = tokio::spawn(async move {
        run_tunnel(
            io,
            task_plan,
            task_status,
            task_stop,
            task_running,
            packet_rx,
            Some(recv_thread),
        )
        .await;
    });

    Ok(TunnelHandle {
        status,
        stop,
        running,
        join: Some(join),
        plan,
        suppress_drop_cleanup: false,
    })
}

#[allow(clippy::too_many_arguments)]
async fn setup_tunnel(
    config: &WgConfig,
    dll_path: &std::path::Path,
    endpoint: SocketAddr,
    physical: &RouteEntry,
    dns_ips: Vec<IpAddr>,
    private_key: [u8; 32],
    peer_public_key: [u8; 32],
    preshared_key: Option<[u8; 32]>,
    physical_ipv6_default_exists: bool,
    plan: &mut CleanupPlan,
) -> Result<TunnelIo, WgError> {
    // SAFETY: `dll_path` points to the embedded, signed WireGuard Wintun DLL
    // extracted by `wintun_dll_path` (or an explicit override supplied by the
    // caller). Loading it executes its DllMain, as with any Windows driver DLL.
    let wintun = unsafe { wintun::load_from_path(dll_path) }.map_err(|e| {
        WgError::Wintun(format!(
            "could not load wintun.dll from {}: {e}",
            dll_path.display()
        ))
    })?;

    // Reuse an existing OxidBit adapter if present, otherwise create it.
    let adapter = match wintun::Adapter::open(&wintun, ADAPTER_NAME) {
        Ok(adapter) => adapter,
        Err(_) => match wintun::Adapter::create(
            &wintun,
            ADAPTER_NAME,
            ADAPTER_DESCRIPTION,
            Some(WINTUN_ADAPTER_GUID),
        ) {
            Ok(adapter) => adapter,
            Err(create_err) => wintun::Adapter::open(&wintun, ADAPTER_NAME).map_err(|_| {
                WgError::Adapter(format!(
                    "could not create Wintun adapter '{ADAPTER_NAME}': {create_err}"
                ))
            })?,
        },
    };

    let if_index = adapter
        .get_adapter_index()
        .map_err(|e| WgError::Adapter(format!("could not read Wintun interface index: {e}")))?;
    let alias = adapter
        .get_name()
        .unwrap_or_else(|_| ADAPTER_NAME.to_string());
    plan.wintun_if_index = Some(if_index);
    plan.wintun_alias = alias.clone();

    let session = Arc::new(adapter.start_session(wintun::MAX_RING_CAPACITY).map_err(|e| {
        WgError::Adapter(format!(
            "could not start a Wintun session on '{alias}' (is another WireGuard tunnel already running?): {e}"
        ))
    })?);

    // 1. Interface addresses, MTU, metric, DNS. All changes are scoped to the
    //    OxidBit Wintun interface.
    let mut allowed_nets: Vec<IpNet> = Vec::new();
    for allowed in &config.peer.allowed_ips {
        let net: IpNet = allowed
            .parse()
            .map_err(|_| WgError::Config(format!("invalid AllowedIPs CIDR '{allowed}'")))?;
        allowed_nets.push(net);
    }
    let must_route_ipv6 = ipv6_route_policy(&allowed_nets, physical_ipv6_default_exists)?;

    add_ip_addresses(if_index, &config.interface.addresses, plan).await?;
    let mtu = config.interface.mtu.unwrap_or(DEFAULT_MTU);
    configure_interface(
        if_index,
        mtu,
        TUNNEL_INTERFACE_METRIC,
        must_route_ipv6,
        plan,
    )
    .await?;
    if !dns_ips.is_empty() {
        // Record the reset before changing DNS so a partial failure still
        // restores our adapter to system DNS.
        plan.reset_dns = true;
        // Wintun's helper uses the native SetInterfaceDnsSettings API on the
        // adapter GUID (with a netsh fallback). It targets only our adapter.
        adapter.set_dns_servers(&dns_ips).map_err(|e| {
            WgError::Network(format!(
                "could not set DNS servers on the tunnel adapter: {e}"
            ))
        })?;
    }

    // 2. UDP socket bound before routes are changed. An ephemeral port is used
    //    unless ListenPort is specified.
    let requested_port = config.interface.listen_port.unwrap_or(0);
    let bind_addr = if endpoint.is_ipv4() {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), requested_port)
    } else {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), requested_port)
    };
    let socket = UdpSocket::bind(bind_addr)
        .await
        .map_err(|e| WgError::UdpBind(config.interface.listen_port.unwrap_or(0), e.to_string()))?;

    // 3. BoringTun state machine.
    let keepalive = config.peer.persistent_keepalive.filter(|value| *value > 0);
    let tunn = Tunn::new(
        StaticSecret::from(private_key),
        PublicKey::from(peer_public_key),
        preshared_key,
        keepalive,
        rand::random::<u32>(),
        None,
    );

    // 4. Endpoint bypass host route via the physical underlay (longest-prefix
    //    match wins over the tunnel's default route).
    let endpoint_prefix = if endpoint.is_ipv4() {
        format!("{}/32", endpoint.ip())
    } else {
        format!("{}/128", endpoint.ip())
    };
    add_route(
        plan,
        &endpoint_prefix,
        physical.interface_index,
        &physical.next_hop,
        ENDPOINT_ROUTE_METRIC,
        true,
        false,
    )
    .await
    .map_err(|e| {
        WgError::Network(format!(
            "could not add the WireGuard endpoint route via '{}': {e}",
            physical.alias
        ))
    })?;

    // 5. AllowedIPs routes through the Wintun adapter. The default route is
    //    added last so the handshake path stays valid until the end.
    allowed_nets.sort_by_key(|net| net.prefix_len());
    allowed_nets.dedup();

    for net in &allowed_nets {
        let prefix = net.to_string();
        let is_v6 = net.addr().is_ipv6();
        let next_hop = tunnel_next_hop(is_v6);
        if let Err(err) = add_route(
            plan,
            &prefix,
            if_index,
            next_hop,
            TUNNEL_ROUTE_METRIC,
            false,
            true,
        )
        .await
        {
            // On an IPv4-only host, failing to install an IPv6 route cannot
            // leak IPv6 traffic. Keep the IPv4 tunnel usable but log it.
            if is_v6 && !physical_ipv6_default_exists {
                tracing::debug!(error = %err, "IPv6 tunnel route skipped (host has no IPv6 default route)");
                continue;
            }
            return Err(err);
        }
    }

    Ok(TunnelIo {
        session,
        socket,
        endpoint,
        tunn,
    })
}

/// Decide whether IPv6 must be configured and routed inside the tunnel.
///
/// A full IPv4 tunnel (`0.0.0.0/0`) on a host with an IPv6 default route would
/// leak IPv6 unless `::/0` is also routed through the tunnel. Reject that
/// unsafe config instead of silently leaving IPv6 outside the tunnel. On an
/// IPv4-only host IPv6 setup may fail without leaking IPv6.
fn ipv6_route_policy(
    allowed_nets: &[IpNet],
    physical_ipv6_default_exists: bool,
) -> Result<bool, WgError> {
    let has_v4_default = allowed_nets
        .iter()
        .any(|net| net.addr().is_ipv4() && net.prefix_len() == 0);
    let has_v6_default = allowed_nets
        .iter()
        .any(|net| net.addr().is_ipv6() && net.prefix_len() == 0);
    let has_v6_allowed = allowed_nets.iter().any(|net| net.addr().is_ipv6());

    if physical_ipv6_default_exists && has_v4_default && !has_v6_default {
        return Err(WgError::Config(
            "Full-tunnel AllowedIPs (0.0.0.0/0) must also include ::/0 when the host has an IPv6 default route, so IPv6 traffic cannot bypass the tunnel."
                .into(),
        ));
    }
    Ok(physical_ipv6_default_exists && has_v6_allowed)
}

fn spawn_receive_thread(
    session: Arc<wintun::Session>,
    packet_tx: mpsc::Sender<wintun::Packet>,
    stop: Arc<StopState>,
    status: Arc<Mutex<TunnelStatus>>,
    running: Arc<AtomicBool>,
) -> Result<std::thread::JoinHandle<()>, WgError> {
    std::thread::Builder::new()
        .name("oxidbit-wg-rx".to_string())
        .spawn(move || {
            loop {
                if stop.flag.load(Ordering::Acquire) {
                    break;
                }
                match session.receive_blocking() {
                    Ok(packet) => {
                        if packet_tx.blocking_send(packet).is_err() {
                            // Event loop is gone.
                            break;
                        }
                    }
                    Err(wintun::Error::ShuttingDown) => break,
                    Err(err) => {
                        if !stop.flag.load(Ordering::Acquire) {
                            let message = format!("Wintun receive failed: {err}");
                            {
                                let mut current = lock_status(&status);
                                current.state = TunnelState::Error(message.clone());
                                current.handshake_ok = false;
                                current.message = Some(message);
                            }
                            running.store(false, Ordering::Release);
                            stop.flag.store(true, Ordering::Release);
                            stop.notify.notify_waiters();
                        }
                        break;
                    }
                }
            }
        })
        .map_err(|e| WgError::Tunnel(format!("could not start Wintun receiver thread: {e}")))
}

async fn run_tunnel(
    io: TunnelIo,
    plan: Arc<CleanupPlan>,
    status: Arc<Mutex<TunnelStatus>>,
    stop: Arc<StopState>,
    running: Arc<AtomicBool>,
    mut packet_rx: mpsc::Receiver<wintun::Packet>,
    recv_thread: Option<std::thread::JoinHandle<()>>,
) {
    let TunnelIo {
        session,
        socket,
        endpoint,
        mut tunn,
    } = io;

    // Encrypted UDP datagram buffer (outbound) and decrypted IP packet buffer.
    // BoringTun needs at least src.len() + 32 bytes; allow full IP packets plus
    // WireGuard overhead.
    let mut out_buf = vec![0u8; 65535 + 512];
    let mut in_buf = vec![0u8; 65535 + 512];
    let mut udp_buf = vec![0u8; 65535];

    // Send the first handshake immediately instead of waiting for a timer.
    match tunn.format_handshake_initiation(&mut out_buf, true) {
        TunnResult::WriteToNetwork(packet) => {
            let _ = socket.send_to(packet, endpoint).await;
        }
        TunnResult::Err(err) => {
            tracing::debug!(error = ?err, "initial WireGuard handshake failed to format");
        }
        _ => {}
    }

    let started = Instant::now();
    let mut ticker = tokio::time::interval(EVENT_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await; // consume the immediate tick

    loop {
        if stop.flag.load(Ordering::Acquire) {
            break;
        }

        tokio::select! {
            biased;

            _ = stop.notify.notified() => {
                break;
            }

            received = socket.recv_from(&mut udp_buf) => {
                match received {
                    Ok((len, source)) if source == endpoint && len > 0 => {
                        let parsed = Tunn::parse_incoming_packet(&udp_buf[..len]);
                        let handshake_response = matches!(parsed, Ok(Packet::HandshakeResponse(_)));
                        let data_packet = matches!(parsed, Ok(Packet::PacketData(_)));

                        let mut success = false;
                        let mut need_flush = false;
                        match tunn.decapsulate(Some(source.ip()), &udp_buf[..len], &mut in_buf) {
                            TunnResult::WriteToNetwork(packet) => {
                                let _ = socket.send_to(packet, endpoint).await;
                                success = true;
                                need_flush = true;
                            }
                            TunnResult::WriteToTunnelV4(packet, _src) => {
                                send_to_wintun(&session, packet);
                                success = true;
                            }
                            TunnResult::WriteToTunnelV6(packet, _src) => {
                                send_to_wintun(&session, packet);
                                success = true;
                            }
                            TunnResult::Done => {
                                // Decrypted keepalive.
                                success = true;
                            }
                            TunnResult::Err(err) => {
                                tracing::trace!(error = ?err, "ignored inbound WireGuard packet");
                            }
                        }

                        if need_flush {
                            flush_queued_packets(&mut tunn, &socket, endpoint, &mut in_buf).await;
                        }

                        if success {
                            if handshake_response || data_packet {
                                mark_connected(&status);
                            }
                            refresh_stats(&tunn, &status);
                        }
                    }
                    Ok(_) => {
                        // Datagram from a different source (e.g. stale endpoint): ignore.
                    }
                    Err(err) => {
                        // UDP errors (including ICMP port unreachable) are
                        // transient; keep the tunnel alive and try again.
                        tracing::trace!(error = ?err, "UDP receive error");
                        tokio::time::sleep(Duration::from_millis(2)).await;
                    }
                }
            }

            maybe_packet = packet_rx.recv() => {
                match maybe_packet {
                    Some(packet) => {
                        match tunn.encapsulate(packet.bytes(), &mut out_buf) {
                            TunnResult::WriteToNetwork(encrypted) => {
                                let _ = socket.send_to(encrypted, endpoint).await;
                            }
                            TunnResult::Err(err) => {
                                tracing::trace!(error = ?err, "outbound WireGuard encapsulation failed");
                            }
                            _ => {}
                        }
                        // Release the Wintun receive ring slot as soon as the
                        // packet has been encrypted/queued by BoringTun.
                        drop(packet);
                    }
                    None => {
                        if !stop.flag.load(Ordering::Acquire) {
                            let message = "Wintun packet stream ended unexpectedly".to_string();
                            {
                                let mut current = lock_status(&status);
                                current.state = TunnelState::Error(message.clone());
                                current.handshake_ok = false;
                                current.message = Some(message);
                            }
                        }
                        break;
                    }
                }
            }

            _ = ticker.tick() => {
                handle_timers(&mut tunn, &socket, endpoint, &mut out_buf).await;
                refresh_stats(&tunn, &status);

                if started.elapsed() >= HANDSHAKE_HINT_AFTER {
                    let mut current = lock_status(&status);
                    if current.state == TunnelState::Connecting {
                        current.message = Some(
                            "Waiting for a WireGuard handshake from the endpoint. Check the config and network."
                                .to_string(),
                        );
                    }
                }
            }
        }
    }

    // ---- Shutdown and cleanup ------------------------------------------------
    let _ = stop.session.shutdown();
    drop(packet_rx);
    if let Some(thread) = recv_thread {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::task::spawn_blocking(move || {
                let _ = thread.join();
            }),
        )
        .await;
    }

    {
        let mut current = lock_status(&status);
        if !matches!(current.state, TunnelState::Error(_)) {
            current.state = TunnelState::Disconnected;
            current.handshake_ok = false;
            current.message = Some("Tunnel stopped".to_string());
        }
    }
    running.store(false, Ordering::Release);

    // Remove routes and DNS while the Wintun interface still exists, then drop
    // the session (which closes the adapter).
    let cleanup_plan = plan.clone();
    run_cleanup_async(&cleanup_plan).await;
    drop(session);
}

async fn flush_queued_packets(
    tunn: &mut Tunn,
    socket: &UdpSocket,
    endpoint: SocketAddr,
    in_buf: &mut [u8],
) {
    // After a handshake response or timer event BoringTun may have queued
    // packets to encrypt. Empty input asks it to drain the queue.
    for _ in 0..256 {
        match tunn.decapsulate(None, &[], in_buf) {
            TunnResult::WriteToNetwork(packet) => {
                let _ = socket.send_to(packet, endpoint).await;
            }
            TunnResult::Done => break,
            TunnResult::Err(err) => {
                tracing::trace!(error = ?err, "queued WireGuard packet could not be sent");
                break;
            }
            TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => break,
        }
    }
}

async fn handle_timers(
    tunn: &mut Tunn,
    socket: &UdpSocket,
    endpoint: SocketAddr,
    out_buf: &mut [u8],
) {
    let mut flush = false;
    match tunn.update_timers(out_buf) {
        TunnResult::WriteToNetwork(packet) => {
            let _ = socket.send_to(packet, endpoint).await;
            flush = true;
        }
        TunnResult::Err(err) => {
            tracing::trace!(error = ?err, "WireGuard timer update returned an error");
        }
        TunnResult::Done => {}
        TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => {}
    }
    if flush {
        flush_queued_packets(tunn, socket, endpoint, out_buf).await;
    }
}

fn send_to_wintun(session: &Arc<wintun::Session>, packet: &[u8]) {
    let Ok(len) = u16::try_from(packet.len()) else {
        return;
    };
    if len == 0 {
        return;
    }
    match session.allocate_send_packet(len) {
        Ok(mut send_packet) => {
            send_packet.bytes_mut().copy_from_slice(packet);
            session.send_packet(send_packet);
        }
        Err(err) => {
            // Ring is temporarily full or the session is closing. Dropping an
            // inbound packet under backpressure is normal.
            tracing::trace!(error = ?err, "could not allocate Wintun send packet");
        }
    }
}

fn mark_connected(status: &Mutex<TunnelStatus>) {
    let mut current = lock_status(status);
    if matches!(current.state, TunnelState::Error(_)) {
        return;
    }
    current.state = TunnelState::Connected;
    current.handshake_ok = true;
    current.last_handshake_unix = Some(unix_now());
    current.message = Some("Tunnel established".to_string());
}

fn refresh_stats(tunn: &Tunn, status: &Mutex<TunnelStatus>) {
    let (time_since_handshake, tx_bytes, rx_bytes, _loss, _rtt) = tunn.stats();
    let mut current = lock_status(status);
    current.bytes_tx = tx_bytes as u64;
    current.bytes_rx = rx_bytes as u64;
    if matches!(current.state, TunnelState::Error(_)) {
        return;
    }
    if let Some(elapsed) = time_since_handshake {
        if !current.handshake_ok {
            current.handshake_ok = true;
            current.state = TunnelState::Connected;
            current.message = Some("Tunnel established".to_string());
        }
        if current.last_handshake_unix.is_none() {
            current.last_handshake_unix = Some(unix_now().saturating_sub(elapsed.as_secs()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boringtun::x25519::{PublicKey, StaticSecret};

    /// Build a small valid IPv4/UDP packet for the BoringTun loopback test.
    fn ipv4_udp_packet(payload: &[u8]) -> Vec<u8> {
        let total_len = 20 + 8 + payload.len();
        let mut pkt = vec![0u8; total_len];
        pkt[0] = 0x45; // IPv4, IHL=5
        pkt[1] = 0;
        pkt[2..4].copy_from_slice(&(total_len as u16).to_be_bytes());
        pkt[8] = 64; // TTL
        pkt[9] = 17; // UDP
        pkt[12..16].copy_from_slice(&[10, 7, 0, 2]); // src
        pkt[16..20].copy_from_slice(&[1, 1, 1, 1]); // dst
        // UDP header
        pkt[20..22].copy_from_slice(&12345u16.to_be_bytes());
        pkt[22..24].copy_from_slice(&443u16.to_be_bytes());
        pkt[24..26].copy_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
        pkt[28..].copy_from_slice(payload);
        pkt
    }

    #[test]
    fn boringtun_two_peer_handshake_and_data_roundtrip() {
        let client_secret = StaticSecret::from([7u8; 32]);
        let client_public = PublicKey::from(&client_secret);
        let server_secret = StaticSecret::from([9u8; 32]);
        let server_public = PublicKey::from(&server_secret);
        let psk = Some([3u8; 32]);

        let mut client = Tunn::new(
            client_secret,
            server_public,
            psk,
            Some(25),
            0x1111_2222,
            None,
        );
        let mut server = Tunn::new(server_secret, client_public, psk, None, 0x3333_4444, None);

        let mut buf = vec![0u8; 4096];

        // Handshake initiation: client -> server.
        let init = match client.format_handshake_initiation(&mut buf, true) {
            TunnResult::WriteToNetwork(p) => p.to_vec(),
            other => panic!("expected handshake init, got {other:?}"),
        };
        let resp = match server.decapsulate(Some("192.0.2.1".parse().unwrap()), &init, &mut buf) {
            TunnResult::WriteToNetwork(p) => p.to_vec(),
            other => panic!("expected handshake response, got {other:?}"),
        };
        let keepalive =
            match client.decapsulate(Some("192.0.2.2".parse().unwrap()), &resp, &mut buf) {
                TunnResult::WriteToNetwork(p) => p.to_vec(),
                other => panic!("expected keepalive, got {other:?}"),
            };
        assert!(matches!(
            server.decapsulate(None, &keepalive, &mut buf),
            TunnResult::Done
        ));

        // Client -> server data.
        let payload = b"oxidbit wireguard loopback";
        let plain = ipv4_udp_packet(payload);
        let encrypted = match client.encapsulate(&plain, &mut buf) {
            TunnResult::WriteToNetwork(p) => p.to_vec(),
            other => panic!("expected encrypted packet, got {other:?}"),
        };
        let decrypted = match server.decapsulate(None, &encrypted, &mut buf) {
            TunnResult::WriteToTunnelV4(p, src) => {
                assert_eq!(src, Ipv4Addr::new(10, 7, 0, 2));
                p.to_vec()
            }
            other => panic!("expected tunnel packet, got {other:?}"),
        };
        assert_eq!(decrypted, plain);

        // Server -> client data.
        let encrypted = match server.encapsulate(&plain, &mut buf) {
            TunnResult::WriteToNetwork(p) => p.to_vec(),
            other => panic!("expected encrypted packet, got {other:?}"),
        };
        let decrypted = match client.decapsulate(None, &encrypted, &mut buf) {
            TunnResult::WriteToTunnelV4(p, src) => {
                assert_eq!(src, Ipv4Addr::new(10, 7, 0, 2));
                p.to_vec()
            }
            other => panic!("expected tunnel packet, got {other:?}"),
        };
        assert_eq!(decrypted, plain);

        let (since, tx, rx, _, _) = client.stats();
        assert!(since.is_some(), "handshake age should be known");
        assert!(tx > 0);
        assert!(rx > 0);
    }

    /// Two-peer handshake using freshly generated keys (the same key material
    /// path `connect` uses), plus a packet queued before the handshake.
    #[test]
    fn data_sent_before_handshake_is_flushed_after_it_completes() {
        let (client_priv_b64, client_pub_b64) = crate::generate_keypair();
        let (server_priv_b64, server_pub_b64) = crate::generate_keypair();
        let client_priv = crate::config::decode_key("PrivateKey", &client_priv_b64).unwrap();
        let client_pub = crate::config::decode_key("PublicKey", &client_pub_b64).unwrap();
        let server_priv = crate::config::decode_key("PrivateKey", &server_priv_b64).unwrap();
        let server_pub = crate::config::decode_key("PublicKey", &server_pub_b64).unwrap();

        let mut client = Tunn::new(
            StaticSecret::from(client_priv),
            PublicKey::from(server_pub),
            None,
            None,
            1,
            None,
        );
        let mut server = Tunn::new(
            StaticSecret::from(server_priv),
            PublicKey::from(client_pub),
            None,
            None,
            2,
            None,
        );

        let mut buf = vec![0u8; 4096];
        let plain = ipv4_udp_packet(b"queued-before-handshake");

        // First outbound packet triggers a handshake and is queued.
        let init = match client.encapsulate(&plain, &mut buf) {
            TunnResult::WriteToNetwork(p) => p.to_vec(),
            other => panic!("expected handshake init, got {other:?}"),
        };
        let resp = match server.decapsulate(None, &init, &mut buf) {
            TunnResult::WriteToNetwork(p) => p.to_vec(),
            other => panic!("expected handshake response, got {other:?}"),
        };
        // Client processes the response; BoringTun returns the queued packet
        // (or a keepalive first).
        match client.decapsulate(None, &resp, &mut buf) {
            TunnResult::WriteToNetwork(_) => {}
            other => panic!("expected network output, got {other:?}"),
        }

        // Drain any remaining queued network packets.
        let mut delivered = Vec::new();
        for _ in 0..16 {
            match client.decapsulate(None, &[], &mut buf) {
                TunnResult::WriteToNetwork(pkt) => {
                    let copy = pkt.to_vec();
                    if let TunnResult::WriteToTunnelV4(dec, _) =
                        server.decapsulate(None, &copy, &mut buf)
                    {
                        delivered.push(dec.to_vec());
                    }
                }
                TunnResult::Done => break,
                other => panic!("unexpected result: {other:?}"),
            }
        }
        assert_eq!(delivered, vec![plain]);
    }

    #[test]
    fn tunnel_handle_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<TunnelHandle>();
    }

    #[tokio::test]
    async fn connect_without_admin_fails_cleanly_before_touching_network() {
        if network::is_elevated() {
            // Never create real adapters/routes from the test suite.
            return;
        }
        let config = WgConfig::parse(&crate::sample_config_text()).unwrap();
        match connect(&config, None).await {
            Err(WgError::NotElevated) => {}
            Err(other) => panic!("expected NotElevated, got: {other}"),
            Ok(_) => panic!("connect unexpectedly succeeded without elevation"),
        }
    }

    #[test]
    fn drop_without_stop_performs_noop_for_empty_plan() {
        // A default plan has no routes; sync cleanup is a no-op and must not
        // spawn PowerShell or touch the system.
        let plan = CleanupPlan::default();
        assert!(!plan.needs_cleanup());
        run_cleanup_sync(&plan);
    }

    #[test]
    fn ipv6_route_policy_rejects_full_ipv4_tunnel_when_host_has_ipv6_default() {
        let allowed = vec!["0.0.0.0/0".parse::<IpNet>().unwrap()];
        let err = ipv6_route_policy(&allowed, true).unwrap_err();
        assert!(
            err.to_string().contains("::/0"),
            "expected clear IPv6 leak-guard error, got: {err}"
        );
        // On a host with no IPv6 default, IPv6 routes may be skipped safely.
        assert_eq!(ipv6_route_policy(&allowed, false).unwrap(), false);
    }

    #[test]
    fn ipv6_route_policy_requires_both_routes_for_dual_stack_full_tunnel() {
        let allowed = vec![
            "0.0.0.0/0".parse::<IpNet>().unwrap(),
            "::/0".parse::<IpNet>().unwrap(),
        ];
        assert_eq!(ipv6_route_policy(&allowed, true).unwrap(), true);
        assert_eq!(ipv6_route_policy(&allowed, false).unwrap(), false);
    }

    #[test]
    fn ipv6_route_policy_routes_configured_ipv6_subnets_when_host_has_ipv6() {
        let allowed = vec![
            "10.0.0.0/8".parse::<IpNet>().unwrap(),
            "2001:db8::/32".parse::<IpNet>().unwrap(),
        ];
        assert_eq!(ipv6_route_policy(&allowed, true).unwrap(), true);
        assert_eq!(ipv6_route_policy(&allowed, false).unwrap(), false);
    }
}
