use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{get, get_service},
    Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Disks, Networks, Pid, System};
use tokio::sync::{broadcast, Mutex};
use tower_http::services::ServeDir;
use tracing::{info};
use uuid::Uuid;

// ==================== Data Structures ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortInfo {
    port: u16,
    protocol: String,
    pid: u32,
    process_name: String,
    username: String,
    command: String,
    local_address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProcessInfo {
    pid: u32,
    name: String,
    cpu_percent: f32,
    memory_percent: f32,
    memory_mb: f32,
    username: String,
    cmdline: String,
    status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResourceSnapshot {
    timestamp: f64,
    cpu_percent: f32,
    cpu_per_core: Vec<f32>,
    memory_percent: f32,
    memory_used_mb: f32,
    memory_total_mb: f32,
    disk_percent: f32,
    disk_used_gb: f32,
    disk_total_gb: f32,
    net_sent_mb_s: f32,
    net_recv_mb_s: f32,
    load_1m: f32,
    load_5m: f32,
    load_15m: f32,
    temperatures: std::collections::HashMap<String, f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ServiceInfo {
    name: String,
    status: String,
    service_type: String,
    description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SystemInfo {
    hostname: String,
    kernel: String,
    distro: String,
    arch: String,
    uptime_seconds: u64,
    uptime_human: String,
    boot_time: u64,
    cpu_count: usize,
    cpu_count_physical: usize,
    memory_total_gb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
enum WsMessage {
    Init(InitData),
    Resources(ResourceSnapshot),
    Ports(Vec<PortInfo>),
    Processes(Vec<ProcessInfo>),
    Services(Vec<ServiceInfo>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InitData {
    system: SystemInfo,
    resources: ResourceSnapshot,
    ports: Vec<PortInfo>,
    processes: Vec<ProcessInfo>,
    services: Vec<ServiceInfo>,
}

// ==================== App State ====================

struct AppState {
    tx: broadcast::Sender<WsMessage>,
    system: Arc<Mutex<System>>,
    disks: Arc<Mutex<Disks>>,
    networks: Arc<Mutex<Networks>>,
    prev_net: Arc<Mutex<Option<(u64, u64, Instant)>>>,
    counters: Arc<Mutex<Counters>>,
}

struct Counters {
    port: u32,
    proc: u32,
    svc: u32,
}

impl Default for Counters {
    fn default() -> Self {
        Self { port: 0, proc: 0, svc: 0 }
    }
}

// ==================== Collectors ====================

fn get_system_info(sys: &System) -> SystemInfo {
    let uptime = System::uptime();
    let boot_time = System::boot_time();
    SystemInfo {
        hostname: System::host_name().unwrap_or_default(),
        kernel: System::kernel_version().unwrap_or_default(),
        distro: System::distribution_id(),
        arch: std::env::consts::ARCH.to_string(),
        uptime_seconds: uptime,
        uptime_human: human_uptime(uptime),
        boot_time,
        cpu_count: sys.cpus().len(),
        cpu_count_physical: sys.physical_core_count().unwrap_or(0),
        memory_total_gb: sys.total_memory() as f32 / 1024.0 / 1024.0 / 1024.0,
    }
}

fn human_uptime(seconds: u64) -> String {
    let days = seconds / 86400;
    let hours = (seconds % 86400) / 3600;
    let mins = (seconds % 3600) / 60;
    let mut parts = Vec::new();
    if days > 0 { parts.push(format!("{}d", days)); }
    if hours > 0 { parts.push(format!("{}h", hours)); }
    parts.push(format!("{}m", mins));
    parts.join(" ")
}

fn get_ports(sys: &System) -> Vec<PortInfo> {
    let mut ports = Vec::new();
    
    // Parse /proc/net/tcp and /proc/net/udp for Linux
    if let Ok(tcp) = std::fs::read_to_string("/proc/net/tcp") {
        for line in tcp.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 10 { continue; }
            let local_addr = parts[1];
            let state = parts[3];
            // 0A = TCP_LISTEN
            if state != "0A" { continue; }
            
            let port = u16::from_str_radix(&local_addr.split(':').nth(1).unwrap_or("0"), 16).unwrap_or(0);
            let ip_hex = local_addr.split(':').next().unwrap_or("0");
            let ip = parse_hex_ip(ip_hex);
            
            ports.push(PortInfo {
                port,
                protocol: "tcp".to_string(),
                pid: 0,
                process_name: "".to_string(),
                username: "".to_string(),
                command: "".to_string(),
                local_address: format!("{}:{}", ip, port),
            });
        }
    }
    
    if let Ok(udp) = std::fs::read_to_string("/proc/net/udp") {
        for line in udp.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 10 { continue; }
            let local_addr = parts[1];
            let port = u16::from_str_radix(&local_addr.split(':').nth(1).unwrap_or("0"), 16).unwrap_or(0);
            let ip_hex = local_addr.split(':').next().unwrap_or("0");
            let ip = parse_hex_ip(ip_hex);
            
            ports.push(PortInfo {
                port,
                protocol: "udp".to_string(),
                pid: 0,
                process_name: "".to_string(),
                username: "".to_string(),
                command: "".to_string(),
                local_address: format!("{}:{}", ip, port),
            });
        }
    }
    
    // Enrich with process info from sysinfo
    for port in &mut ports {
        if let Some(pid) = find_pid_for_port(port.port, &port.protocol) {
            port.pid = pid.as_u32();
            if let Some(proc) = sys.process(pid) {
                port.process_name = proc.name().to_string();
                port.username = proc.user_id().map(|id| id.to_string()).unwrap_or_default();
                port.command = proc.cmd().join(" ").chars().take(200).collect();
            }
        }
    }
    
    ports.sort_by_key(|p| p.port);
    ports
}

fn parse_hex_ip(hex: &str) -> String {
    if hex.len() != 8 { return "0.0.0.0".to_string(); }
    let bytes: Vec<u8> = (0..4)
        .map(|i| u8::from_str_radix(&hex[i*2..i*2+2], 16).unwrap_or(0))
        .collect();
    format!("{}.{}.{}.{}", bytes[3], bytes[2], bytes[1], bytes[0])
}

fn find_pid_for_port(_port: u16, _proto: &str) -> Option<Pid> {
    // Scan /proc/*/fd for socket inodes matching /proc/net/tcp
    // Simplified: return None for now (would need procfs crate)
    None
}

fn get_processes(sys: &System) -> Vec<ProcessInfo> {
    let mut procs: Vec<ProcessInfo> = sys
        .processes()
        .values()
        .map(|p| ProcessInfo {
            pid: p.pid().as_u32(),
            name: p.name().to_string(),
            cpu_percent: p.cpu_usage(),
            memory_percent: p.memory() as f32 / sys.total_memory() as f32 * 100.0,
            memory_mb: p.memory() as f32 / 1024.0 / 1024.0,
            username: p.user_id().map(|id| id.to_string()).unwrap_or_default(),
            cmdline: p.cmd().join(" ").chars().take(200).collect(),
            status: format!("{:?}", p.status()),
        })
        .collect();
    
    procs.sort_by(|a, b| {
        (b.cpu_percent + b.memory_percent)
            .partial_cmp(&(a.cpu_percent + a.memory_percent))
            .unwrap()
    });
    procs.truncate(50);
    procs
}

fn get_resources(
    sys: &mut System,
    disks: &Disks,
    networks: &mut Networks,
    prev_net: &mut Option<(u64, u64, Instant)>,
) -> ResourceSnapshot {
    sys.refresh_all();
    
    let cpu_percent = sys.global_cpu_info().cpu_usage();
    let cpu_per_core: Vec<f32> = sys.cpus().iter().map(|c| c.cpu_usage()).collect();
    
    let mem_used = sys.used_memory();
    let mem_total = sys.total_memory();
    let memory_percent = mem_used as f32 / mem_total as f32 * 100.0;
    
    let mut disk_used = 0u64;
    let mut disk_total = 0u64;
    for disk in disks.list() {
        disk_used += disk.total_space() - disk.available_space();
        disk_total += disk.total_space();
    }
    let disk_percent = if disk_total > 0 {
        disk_used as f32 / disk_total as f32 * 100.0
    } else { 0.0 };
    
    networks.refresh();
    let (mut sent, mut recv) = (0u64, 0u64);
    for (_, data) in networks.iter() {
        sent += data.transmitted();
        recv += data.received();
    }
    
    let (net_sent_mb_s, net_recv_mb_s) = if let Some((prev_sent, prev_recv, prev_time)) = prev_net {
        let dt = prev_time.elapsed().as_secs_f32().max(0.001);
        let sent_mb_s = (sent.saturating_sub(*prev_sent)) as f32 / dt / 1024.0 / 1024.0;
        let recv_mb_s = (recv.saturating_sub(*prev_recv)) as f32 / dt / 1024.0 / 1024.0;
        *prev_net = Some((sent, recv, Instant::now()));
        (sent_mb_s, recv_mb_s)
    } else {
        *prev_net = Some((sent, recv, Instant::now()));
        (0.0, 0.0)
    };
    
    // Load average (Linux only)
    let (load_1m, load_5m, load_15m) = if let Ok(content) = std::fs::read_to_string("/proc/loadavg") {
        let parts: Vec<&str> = content.split_whitespace().collect();
        (
            parts.get(0).and_then(|s| s.parse().ok()).unwrap_or(0.0),
            parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0),
            parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0),
        )
    } else { (0.0, 0.0, 0.0) };
    
    // Temperatures - sysinfo 0.30 doesn't have components() on System
    let temperatures = std::collections::HashMap::new();
    
    ResourceSnapshot {
        timestamp: SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64(),
        cpu_percent,
        cpu_per_core,
        memory_percent,
        memory_used_mb: mem_used as f32 / 1024.0 / 1024.0,
        memory_total_mb: mem_total as f32 / 1024.0 / 1024.0,
        disk_percent,
        disk_used_gb: disk_used as f32 / 1024.0 / 1024.0 / 1024.0,
        disk_total_gb: disk_total as f32 / 1024.0 / 1024.0 / 1024.0,
        net_sent_mb_s,
        net_recv_mb_s,
        load_1m,
        load_5m,
        load_15m,
        temperatures,
    }
}

fn get_services() -> Vec<ServiceInfo> {
    let mut services = Vec::new();
    
    // systemd
    if let Ok(output) = std::process::Command::new("systemctl")
        .args(["list-units", "--state=active", "--type=service", "--no-legend", "--no-pager"])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 4 {
                services.push(ServiceInfo {
                    name: parts[0].to_string(),
                    status: parts[2].to_string(),
                    service_type: "systemd".to_string(),
                    description: parts[4..].join(" "),
                });
            }
        }
    }
    
    // Docker
    if let Ok(output) = std::process::Command::new("docker")
        .args(["ps", "--format", "{{.Names}}\t{{.Status}}\t{{.Ports}}"])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if !parts.is_empty() {
                services.push(ServiceInfo {
                    name: parts[0].to_string(),
                    status: parts.get(1).copied().unwrap_or("").to_string(),
                    service_type: "docker".to_string(),
                    description: format!("Ports: {}", parts.get(2).copied().unwrap_or("")),
                });
            }
        }
    }
    
    services
}

// ==================== WebSocket Handler ====================

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.tx.subscribe();
    let client_id = Uuid::new_v4();
    info!("WS client connected: {}", client_id);
    
    // Send initial snapshot
    {
        let mut sys = state.system.lock().await;
        let mut disks = state.disks.lock().await;
        let mut networks = state.networks.lock().await;
        let mut prev_net = state.prev_net.lock().await;
        
        sys.refresh_all();
        disks.refresh();
        
        let init = InitData {
            system: get_system_info(&sys),
            resources: get_resources(&mut sys, &disks, &mut networks, &mut prev_net),
            ports: get_ports(&sys),
            processes: get_processes(&sys),
            services: get_services(),
        };
        
        if socket.send(Message::Text(serde_json::to_string(&WsMessage::Init(init)).unwrap())).await.is_err() {
            return;
        }
    }
    
    // Split socket into sender and receiver
    let (mut sender, mut receiver) = socket.split();
    
    // Spawn task to forward broadcast messages to this socket
    let mut send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            if sender.send(Message::Text(serde_json::to_string(&msg).unwrap())).await.is_err() {
                break;
            }
        }
    });
    
    // Keep connection alive (ignore incoming)
    let mut recv_task = tokio::spawn(async move {
        while receiver.next().await.is_some() {}
    });
    
    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    }
    
    info!("WS client disconnected: {}", client_id);
}

// ==================== Periodic Broadcast ====================

async fn start_broadcast(state: Arc<AppState>) {
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    
    loop {
        interval.tick().await;
        
        let mut sys = state.system.lock().await;
        let mut disks = state.disks.lock().await;
        let mut networks = state.networks.lock().await;
        let mut prev_net = state.prev_net.lock().await;
        let mut counters = state.counters.lock().await;
        
        sys.refresh_all();
        disks.refresh();
        
        // Resources every 5s
        let resources = get_resources(&mut sys, &disks, &mut networks, &mut prev_net);
        let _ = state.tx.send(WsMessage::Resources(resources));
        
        // Ports every 15s (every 3rd tick)
        counters.port += 1;
        if counters.port % 3 == 0 {
            let ports = get_ports(&sys);
            let _ = state.tx.send(WsMessage::Ports(ports));
        }
        
        // Processes every 10s (every 2nd tick)
        counters.proc += 1;
        if counters.proc % 2 == 0 {
            let processes = get_processes(&sys);
            let _ = state.tx.send(WsMessage::Processes(processes));
        }
        
        // Services every 30s (every 6th tick)
        counters.svc += 1;
        if counters.svc % 6 == 0 {
            let services = get_services();
            let _ = state.tx.send(WsMessage::Services(services));
        }
    }
}

// ==================== REST Endpoints ====================

async fn api_system(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_system_info(&sys))
}

async fn api_resources(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut sys = state.system.lock().await;
    let mut disks = state.disks.lock().await;
    let mut networks = state.networks.lock().await;
    let mut prev_net = state.prev_net.lock().await;
    sys.refresh_all();
    disks.refresh();
    axum::Json(get_resources(&mut sys, &disks, &mut networks, &mut prev_net))
}

async fn api_ports(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_ports(&sys))
}

async fn api_processes(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_processes(&sys))
}

async fn api_services(State(_state): State<Arc<AppState>>) -> impl IntoResponse {
    axum::Json(get_services())
}

// ==================== Main ====================

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    
    // Initialize sysinfo
    let mut sys = System::new_all();
    sys.refresh_all();
    let disks = Disks::new_with_refreshed_list();
    let mut networks = Networks::new_with_refreshed_list();
    
    let (tx, _rx) = broadcast::channel(100);
    
    let state = Arc::new(AppState {
        tx,
        system: Arc::new(Mutex::new(sys)),
        disks: Arc::new(Mutex::new(disks)),
        networks: Arc::new(Mutex::new(networks)),
        prev_net: Arc::new(Mutex::new(None)),
        counters: Arc::new(Mutex::new(Counters::default())),
    });
    
    // Start background broadcast task
    let broadcast_state = state.clone();
    tokio::spawn(async move {
        start_broadcast(broadcast_state).await;
    });
    
    // Build router
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .route("/api/system", get(api_system))
        .route("/api/resources", get(api_resources))
        .route("/api/ports", get(api_ports))
        .route("/api/processes", get(api_processes))
        .route("/api/services", get(api_services))
        .nest_service("/static", get_service(ServeDir::new("static")).handle_error(|_| async {
            (StatusCode::NOT_FOUND, "Not found")
        }))
        .route("/", get(|| async { Html(include_str!("../static/index.html")) }))
        .with_state(state);
    
    let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
    info!("Laptop Dashboard (Rust) listening on http://{}", addr);
    
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    
    Ok(())
}