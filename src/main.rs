use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, get_service, post},
    Router,
};
use anyhow::Context;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    net::{IpAddr, Ipv4Addr, SocketAddr},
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

// ==================== Control Panel ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ControlAction {
    action: String,
    #[serde(default)]
    value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ControlResponse {
    success: bool,
    message: String,
}

// Validate numeric percentage values (e.g., "5%", "50", "100%")
fn validate_percent_value(value: &str) -> Result<u8, String> {
    let trimmed = value.trim().trim_end_matches('%');
    let num: u8 = trimmed.parse().map_err(|_| format!("Invalid percent value: {}", value))?;
    if num > 100 {
        return Err("Percent value must be 0-100".into());
    }
    Ok(num)
}

// Validate action string against allowlist
fn validate_action(action: &str) -> bool {
    matches!(
        action,
        "display_off"
            | "display_on"
            | "display_status"
            | "mute_toggle"
            | "volume_up"
            | "volume_down"
            | "volume_set"
            | "brightness_up"
            | "brightness_down"
            | "brightness_set"
            | "mic_mute_toggle"
            | "lock"
            | "sleep"
            | "hibernate"
            | "bluetooth_toggle"
            | "keyboard_backlight_up"
            | "keyboard_backlight_down"
            | "media_play_pause"
            | "media_next"
            | "media_prev"
    )
}

fn execute_control(action: &ControlAction) -> ControlResponse {
    match action.action.as_str() {
        "display_off" => {
            // Turn off display using xset (X11) or dpms
            if std::process::Command::new("xset")
                .args(["dpms", "force", "off"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
            {
                ControlResponse { success: true, message: "Display turned off".into() }
            } else {
                ControlResponse { success: false, message: "Failed to turn off display (xset not available)".into() }
            }
        }
        "display_on" => {
            // Turn on display using xset (X11)
            if std::process::Command::new("xset")
                .args(["dpms", "force", "on"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
            {
                ControlResponse { success: true, message: "Display turned on".into() }
            } else {
                ControlResponse { success: false, message: "Failed to turn on display (xset not available)".into() }
            }
        }
        "display_status" => {
            // Query display DPMS status using xset
            let output = std::process::Command::new("xset")
                .args(["q"])
                .output();
            match output {
                Ok(out) if out.status.success() => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    // Parse DPMS status from xset q output
                    // Look for "DPMS is Enabled/Disabled" and "Monitor is On/Off/Standby/Suspend/Off"
                    let mut dpms_enabled = false;
                    let mut monitor_state = "unknown";
                    let mut dpms_available = false;
                    for line in stdout.lines() {
                        let line = line.trim();
                        if line.starts_with("DPMS is") {
                            dpms_available = true;
                            dpms_enabled = line.contains("Enabled");
                        } else if line.starts_with("Monitor is") {
                            monitor_state = line.strip_prefix("Monitor is ").unwrap_or("unknown");
                        }
                    }
                    if dpms_available {
                        let status_msg = format!("DPMS: {}, Monitor: {}", if dpms_enabled { "Enabled" } else { "Disabled" }, monitor_state);
                        ControlResponse { success: true, message: status_msg }
                    } else {
                        ControlResponse { success: true, message: "DPMS not available on this display".into() }
                    }
                }
                Ok(_) => ControlResponse { success: false, message: "xset q failed".into() },
                Err(_) => ControlResponse { success: false, message: "xset not found".into() },
            }
        }
        "mute_toggle" => {
            let status = std::process::Command::new("pactl")
                .args(["set-sink-mute", "@DEFAULT_SINK@", "toggle"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Mute toggled".into() },
                Ok(_) => ControlResponse { success: false, message: "pactl failed".into() },
                Err(_) => ControlResponse { success: false, message: "pactl not found".into() },
            }
        }
        "volume_up" => {
            let step = action.value.as_deref().unwrap_or("5%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => return ControlResponse { success: false, message: e },
            };
            let arg = format!("+{}%", pct);
            let status = std::process::Command::new("pactl")
                .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: format!("Volume up {}%", pct) },
                Ok(_) => ControlResponse { success: false, message: "pactl failed".into() },
                Err(_) => ControlResponse { success: false, message: "pactl not found".into() },
            }
        }
        "volume_down" => {
            let step = action.value.as_deref().unwrap_or("5%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => return ControlResponse { success: false, message: e },
            };
            let arg = format!("-{}%", pct);
            let status = std::process::Command::new("pactl")
                .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: format!("Volume down {}%", pct) },
                Ok(_) => ControlResponse { success: false, message: "pactl failed".into() },
                Err(_) => ControlResponse { success: false, message: "pactl not found".into() },
            }
        }
        "volume_set" => {
            let level = action.value.as_deref().unwrap_or("50%");
            let pct = match validate_percent_value(level) {
                Ok(v) => v,
                Err(e) => return ControlResponse { success: false, message: e },
            };
            let arg = format!("{}%", pct);
            let status = std::process::Command::new("pactl")
                .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: format!("Volume set to {}%", pct) },
                Ok(_) => ControlResponse { success: false, message: "pactl failed".into() },
                Err(_) => ControlResponse { success: false, message: "pactl not found".into() },
            }
        }
        "brightness_up" => {
            let step = action.value.as_deref().unwrap_or("10%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => return ControlResponse { success: false, message: e },
            };
            let arg = format!("+{}%", pct);
            let status = std::process::Command::new("brightnessctl")
                .args(["set", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: format!("Brightness up {}%", pct) },
                Ok(_) => ControlResponse { success: false, message: "brightnessctl failed".into() },
                Err(_) => ControlResponse { success: false, message: "brightnessctl not found".into() },
            }
        }
        "brightness_down" => {
            let step = action.value.as_deref().unwrap_or("10%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => return ControlResponse { success: false, message: e },
            };
            let arg = format!("-{}%", pct);
            let status = std::process::Command::new("brightnessctl")
                .args(["set", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: format!("Brightness down {}%", pct) },
                Ok(_) => ControlResponse { success: false, message: "brightnessctl failed".into() },
                Err(_) => ControlResponse { success: false, message: "brightnessctl not found".into() },
            }
        }
        "brightness_set" => {
            let level = action.value.as_deref().unwrap_or("50%");
            let pct = match validate_percent_value(level) {
                Ok(v) => v,
                Err(e) => return ControlResponse { success: false, message: e },
            };
            let arg = format!("{}%", pct);
            let status = std::process::Command::new("brightnessctl")
                .args(["set", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: format!("Brightness set to {}%", pct) },
                Ok(_) => ControlResponse { success: false, message: "brightnessctl failed".into() },
                Err(_) => ControlResponse { success: false, message: "brightnessctl not found".into() },
            }
        }
        "mic_mute_toggle" => {
            let status = std::process::Command::new("pactl")
                .args(["set-source-mute", "@DEFAULT_SOURCE@", "toggle"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Mic mute toggled".into() },
                Ok(_) => ControlResponse { success: false, message: "pactl failed".into() },
                Err(_) => ControlResponse { success: false, message: "pactl not found".into() },
            }
        }
        "lock" => {
            // Try multiple lockers
            let lockers = [("loginctl", vec!["lock-session"]), ("gnome-screensaver-command", vec!["-l"]), ("dm-tool", vec!["lock"]), ("slock", vec![]), ("i3lock", vec![])];
            for (cmd, args) in lockers {
                if std::process::Command::new(cmd).args(&args).status().map(|s| s.success()).unwrap_or(false) {
                    return ControlResponse { success: true, message: format!("Locked via {}", cmd) };
                }
            }
            ControlResponse { success: false, message: "No screen locker found".into() }
        }
        "sleep" => {
            let status = std::process::Command::new("systemctl")
                .args(["suspend"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Sleep initiated".into() },
                Ok(_) => ControlResponse { success: false, message: "systemctl suspend failed".into() },
                Err(_) => ControlResponse { success: false, message: "systemctl not found".into() },
            }
        }
        "hibernate" => {
            let status = std::process::Command::new("systemctl")
                .args(["hibernate"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Hibernate initiated".into() },
                Ok(_) => ControlResponse { success: false, message: "systemctl hibernate failed".into() },
                Err(_) => ControlResponse { success: false, message: "systemctl not found".into() },
            }
        }
        "bluetooth_toggle" => {
            let status = std::process::Command::new("rfkill")
                .args(["toggle", "bluetooth"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Bluetooth toggled".into() },
                Ok(_) => ControlResponse { success: false, message: "rfkill failed".into() },
                Err(_) => ControlResponse { success: false, message: "rfkill not found".into() },
            }
        }
        "keyboard_backlight_up" => {
            let status = std::process::Command::new("brightnessctl")
                .args(["-d", "*::kbd_backlight", "set", "+10%"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Keyboard backlight up".into() },
                Ok(_) => ControlResponse { success: false, message: "brightnessctl failed (no keyboard backlight?)".into() },
                Err(_) => ControlResponse { success: false, message: "brightnessctl not found".into() },
            }
        }
        "keyboard_backlight_down" => {
            let status = std::process::Command::new("brightnessctl")
                .args(["-d", "*::kbd_backlight", "set", "10%-"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Keyboard backlight down".into() },
                Ok(_) => ControlResponse { success: false, message: "brightnessctl failed (no keyboard backlight?)".into() },
                Err(_) => ControlResponse { success: false, message: "brightnessctl not found".into() },
            }
        }
        "media_play_pause" => {
            let status = std::process::Command::new("playerctl")
                .args(["play-pause"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Play/Pause".into() },
                Ok(_) => ControlResponse { success: false, message: "playerctl failed (no player?)".into() },
                Err(_) => ControlResponse { success: false, message: "playerctl not found".into() },
            }
        }
        "media_next" => {
            let status = std::process::Command::new("playerctl")
                .args(["next"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Next track".into() },
                Ok(_) => ControlResponse { success: false, message: "playerctl failed".into() },
                Err(_) => ControlResponse { success: false, message: "playerctl not found".into() },
            }
        }
        "media_prev" => {
            let status = std::process::Command::new("playerctl")
                .args(["previous"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse { success: true, message: "Previous track".into() },
                Ok(_) => ControlResponse { success: false, message: "playerctl failed".into() },
                Err(_) => ControlResponse { success: false, message: "playerctl not found".into() },
            }
        }
        _ => ControlResponse { success: false, message: format!("Unknown action: {}", action.action) },
    }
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
    let uptime = System::uptime().unwrap_or(0);
    let boot_time = System::boot_time().unwrap_or(0);
    SystemInfo {
        hostname: System::host_name().unwrap_or_default(),
        kernel: System::kernel_version().unwrap_or_default(),
        distro: System::distribution_id(),
        arch: std::env::consts::ARCH.to_string(),
        uptime_seconds: uptime,
        uptime_human: human_uptime(uptime),
        boot_time,
        cpu_count: sys.cpus().len(),
        cpu_count_physical: System::physical_core_count().unwrap_or(0),
        memory_total_gb: sys.total_memory() as f32 / 1024.0 / 1024.0 / 1024.0,
    }
}

// Join a process command line into a single, length-capped string.
fn cmdline_short(cmd: &[OsString]) -> String {
    cmd.iter()
        .map(|s| s.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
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
                port.process_name = proc.name().to_string_lossy().into_owned();
                port.username = proc.user_id().map(|id| format!("{}", **id)).unwrap_or_default();
                port.command = cmdline_short(proc.cmd());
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
            name: p.name().to_string_lossy().into_owned(),
            cpu_percent: p.cpu_usage(),
            memory_percent: p.memory() as f32 / sys.total_memory() as f32 * 100.0,
            memory_mb: p.memory() as f32 / 1024.0 / 1024.0,
            username: p.user_id().map(|id| format!("{}", **id)).unwrap_or_default(),
            cmdline: cmdline_short(p.cmd()),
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
    
    let cpu_percent = sys.global_cpu_usage();
    let cpu_per_core: Vec<f32> = sys.cpus().iter().map(|c| c.usage()).collect();
    
    let mem_used = sys.used_memory();
    let mem_total = sys.total_memory();
    let memory_percent = mem_used as f32 / mem_total as f32 * 100.0;
    
    let mut disk_used = 0u64;
    let mut disk_total = 0u64;
    for disk in disks.iter() {
        disk_used += disk.total_space() - disk.available_space();
        disk_total += disk.total_space();
    }
    let disk_percent = if disk_total > 0 {
        disk_used as f32 / disk_total as f32 * 100.0
    } else { 0.0 };
    
    networks.refresh(true);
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
    
    // Temperatures - available via sysinfo::Components, not wired up here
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
        disks.refresh(true);
        
        let init = InitData {
            system: get_system_info(&sys),
            resources: get_resources(&mut sys, &disks, &mut networks, &mut prev_net),
            ports: get_ports(&sys),
            processes: get_processes(&sys),
            services: get_services(),
        };
        
        if socket.send(Message::Text(serde_json::to_string(&WsMessage::Init(init)).unwrap().into())).await.is_err() {
            return;
        }
    }
    
    // Split socket into sender and receiver
    let (mut sender, mut receiver) = socket.split();
    
    // Spawn task to forward broadcast messages to this socket
    let mut send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            if sender.send(Message::Text(serde_json::to_string(&msg).unwrap().into())).await.is_err() {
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
        disks.refresh(true);
        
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
    disks.refresh(true);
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

async fn api_control(
    State(_state): State<Arc<AppState>>,
    headers: HeaderMap,
    axum::Json(action): axum::Json<ControlAction>,
) -> impl IntoResponse {
    // CSRF protection: require custom header (SPA pattern)
    if !headers.contains_key("x-requested-with") && !headers.contains_key("x-csrf-token") {
        return axum::Json(ControlResponse {
            success: false,
            message: "Missing required header (X-Requested-With or X-CSRF-Token)".into(),
        });
    }

    // Validate action against allowlist
    if !validate_action(&action.action) {
        return axum::Json(ControlResponse {
            success: false,
            message: format!("Invalid action: {}", action.action),
        });
    }

    let result = execute_control(&action);
    axum::Json(result)
}

// ==================== Main ====================

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    
    // Initialize sysinfo
    let mut sys = System::new_all().context("failed to initialize sysinfo")?;
    sys.refresh_all();
    let disks = Disks::new_with_refreshed_list().context("failed to list disks")?;
    let networks = Networks::new_with_refreshed_list().context("failed to list network interfaces")?;
    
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
        .route("/api/control", post(api_control))
        .nest_service("/static", get_service(ServeDir::new("static")).handle_error(|_| async {
            (StatusCode::NOT_FOUND, "Not found")
        }))
        .route("/", get(|| async { Html(include_str!("../static/index.html")) }))
        .with_state(state);
    
    let bind_addr = std::env::var("DASHBOARD_BIND_ADDR")
        .ok()
        .and_then(|s| s.parse::<IpAddr>().ok())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let addr = SocketAddr::from((bind_addr, 8080));
    info!("Laptop Dashboard (Rust) listening on http://{}", addr);
    
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    
    Ok(())
}