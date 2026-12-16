use anyhow::Context;
use axum::{
    body::{Body, Bytes},
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path as AxumPath, Query, State,
    },
    http::{header, HeaderMap, HeaderName, HeaderValue, Request as HttpRequest, StatusCode, Uri},
    response::{Html, IntoResponse, Response},
    routing::{any, get, get_service, post},
    Router,
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::Full;
use hyper_util::{
    client::legacy::{connect::HttpConnector, Client as HttpClient},
    rt::{TokioExecutor, TokioIo},
};
use portable_pty::{
    native_pty_system, Child, ChildKiller, CommandBuilder, MasterPty, PtyPair, PtySize,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Components, Disks, Networks, Pid, System};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child as TokioChild, Command as TokioCommand},
    sync::{broadcast, Mutex},
};
use tower_http::services::ServeDir;
use tracing::{info, warn};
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
    state: String,
    service_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProcessInfo {
    pid: u32,
    parent_pid: u32,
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
    memory_available_mb: f32,
    memory_cached_mb: f32,
    swap_used_mb: f32,
    swap_total_mb: f32,
    disk_percent: f32,
    disk_used_gb: f32,
    disk_total_gb: f32,
    net_sent_mb_s: f32,
    net_recv_mb_s: f32,
    net_sent_total_mb: f32,
    net_recv_total_mb: f32,
    load_1m: f32,
    load_5m: f32,
    load_15m: f32,
    temperatures: HashMap<String, f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ServiceInfo {
    name: String,
    status: String,
    service_type: String,
    description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppInfo {
    id: String,
    name: String,
    description: String,
    unit: String,
    status: String,
    enabled: bool,
    enableable: bool,
    listening: bool,
    port: Option<u16>,
    exposure: String,
    pid: u32,
    cpu_percent: f32,
    memory_mb: f32,
    uptime_seconds: u64,
    public_url: Option<String>,
    allow_stop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SystemInfo {
    hostname: String,
    kernel: String,
    distro: String,
    arch: String,
    cpu_model: String,
    uptime_seconds: u64,
    uptime_human: String,
    boot_time: u64,
    cpu_count: usize,
    cpu_count_physical: usize,
    memory_total_gb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ThermalInfo {
    label: String,
    sensor_type: String,
    temperature: f32,
    max: Option<f32>,
    critical: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FanInfo {
    label: String,
    rpm: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GpuInfo {
    name: String,
    vendor: String,
    utilization: Option<f32>,
    memory_used_mb: Option<f32>,
    memory_total_mb: Option<f32>,
    temperature: Option<f32>,
    power_w: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SensorsSnapshot {
    components: Vec<ThermalInfo>,
    fans: Vec<FanInfo>,
    gpus: Vec<GpuInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BatteryInfo {
    name: String,
    status: String,
    capacity_percent: f32,
    energy_now_wh: f32,
    energy_full_wh: f32,
    energy_design_wh: f32,
    health_percent: f32,
    power_w: f32,
    voltage_v: f32,
    cycle_count: u64,
    time_remaining_minutes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BatterySnapshot {
    batteries: Vec<BatteryInfo>,
    ac_online: bool,
    profile: String,
    available_profiles: Vec<String>,
    governor: String,
    available_governors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskInfo {
    name: String,
    mount_point: String,
    file_system: String,
    options: String,
    total_gb: f32,
    used_gb: f32,
    percent: f32,
    inodes_total: u64,
    inodes_used: u64,
    inodes_percent: f32,
    removable: bool,
    read_only: bool,
    read_mb_s: f32,
    write_mb_s: f32,
    read_iops: f32,
    write_iops: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NetworkInterface {
    name: String,
    ip_addresses: String,
    mac: String,
    mtu: u64,
    state: String,
    link_speed_mbps: Option<u64>,
    received_total_mb: f32,
    transmitted_total_mb: f32,
    recv_mb_s: f32,
    sent_mb_s: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ConnectionInfo {
    protocol: String,
    local_address: String,
    remote_address: String,
    state: String,
    pid: u32,
    process_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NetworkSnapshot {
    interfaces: Vec<NetworkInterface>,
    connections: Vec<ConnectionInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KernelModule {
    name: String,
    size: u64,
    used_by: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EnvVar {
    key: String,
    value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SystemDetails {
    vendor: String,
    product: String,
    board: String,
    bios_version: String,
    kernel_cmdline: String,
    package_manager: String,
    package_count: u64,
    modules: Vec<KernelModule>,
    environment: Vec<EnvVar>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
enum WsMessage {
    // Boxed so the enum (and the broadcast channel buffer) stays small;
    // Init is only sent once per connection.
    Init(Box<InitData>),
    Resources(ResourceSnapshot),
    Ports(Vec<PortInfo>),
    Processes(Vec<ProcessInfo>),
    Services(Vec<ServiceInfo>),
    Apps(Vec<AppInfo>),
    Tunnels(Vec<TunnelView>),
    Sensors(SensorsSnapshot),
    Battery(BatterySnapshot),
    Disks(Vec<DiskInfo>),
    Network(NetworkSnapshot),
    SystemDetails(SystemDetails),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InitData {
    system: SystemInfo,
    details: SystemDetails,
    resources: ResourceSnapshot,
    ports: Vec<PortInfo>,
    processes: Vec<ProcessInfo>,
    services: Vec<ServiceInfo>,
    apps: Vec<AppInfo>,
    tunnels: Vec<TunnelView>,
    sensors: SensorsSnapshot,
    battery: BatterySnapshot,
    disks: Vec<DiskInfo>,
    network: NetworkSnapshot,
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
    let num: u8 = trimmed
        .parse()
        .map_err(|_| format!("Invalid percent value: {}", value))?;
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
            | "power_profile_set"
            | "governor_set"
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
                ControlResponse {
                    success: true,
                    message: "Display turned off".into(),
                }
            } else {
                ControlResponse {
                    success: false,
                    message: "Failed to turn off display (xset not available)".into(),
                }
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
                ControlResponse {
                    success: true,
                    message: "Display turned on".into(),
                }
            } else {
                ControlResponse {
                    success: false,
                    message: "Failed to turn on display (xset not available)".into(),
                }
            }
        }
        "display_status" => {
            // Query display DPMS status using xset
            let output = std::process::Command::new("xset").args(["q"]).output();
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
                        let status_msg = format!(
                            "DPMS: {}, Monitor: {}",
                            if dpms_enabled { "Enabled" } else { "Disabled" },
                            monitor_state
                        );
                        ControlResponse {
                            success: true,
                            message: status_msg,
                        }
                    } else {
                        ControlResponse {
                            success: true,
                            message: "DPMS not available on this display".into(),
                        }
                    }
                }
                Ok(_) => ControlResponse {
                    success: false,
                    message: "xset q failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "xset not found".into(),
                },
            }
        }
        "mute_toggle" => {
            let status = std::process::Command::new("pactl")
                .args(["set-sink-mute", "@DEFAULT_SINK@", "toggle"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Mute toggled".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "pactl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "pactl not found".into(),
                },
            }
        }
        "volume_up" => {
            let step = action.value.as_deref().unwrap_or("5%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => {
                    return ControlResponse {
                        success: false,
                        message: e,
                    }
                }
            };
            let arg = format!("+{}%", pct);
            let status = std::process::Command::new("pactl")
                .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: format!("Volume up {}%", pct),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "pactl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "pactl not found".into(),
                },
            }
        }
        "volume_down" => {
            let step = action.value.as_deref().unwrap_or("5%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => {
                    return ControlResponse {
                        success: false,
                        message: e,
                    }
                }
            };
            let arg = format!("-{}%", pct);
            let status = std::process::Command::new("pactl")
                .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: format!("Volume down {}%", pct),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "pactl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "pactl not found".into(),
                },
            }
        }
        "volume_set" => {
            let level = action.value.as_deref().unwrap_or("50%");
            let pct = match validate_percent_value(level) {
                Ok(v) => v,
                Err(e) => {
                    return ControlResponse {
                        success: false,
                        message: e,
                    }
                }
            };
            let arg = format!("{}%", pct);
            let status = std::process::Command::new("pactl")
                .args(["set-sink-volume", "@DEFAULT_SINK@", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: format!("Volume set to {}%", pct),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "pactl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "pactl not found".into(),
                },
            }
        }
        "brightness_up" => {
            let step = action.value.as_deref().unwrap_or("10%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => {
                    return ControlResponse {
                        success: false,
                        message: e,
                    }
                }
            };
            let arg = format!("+{}%", pct);
            let status = std::process::Command::new("brightnessctl")
                .args(["set", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: format!("Brightness up {}%", pct),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl not found".into(),
                },
            }
        }
        "brightness_down" => {
            let step = action.value.as_deref().unwrap_or("10%");
            let pct = match validate_percent_value(step) {
                Ok(v) => v,
                Err(e) => {
                    return ControlResponse {
                        success: false,
                        message: e,
                    }
                }
            };
            let arg = format!("-{}%", pct);
            let status = std::process::Command::new("brightnessctl")
                .args(["set", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: format!("Brightness down {}%", pct),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl not found".into(),
                },
            }
        }
        "brightness_set" => {
            let level = action.value.as_deref().unwrap_or("50%");
            let pct = match validate_percent_value(level) {
                Ok(v) => v,
                Err(e) => {
                    return ControlResponse {
                        success: false,
                        message: e,
                    }
                }
            };
            let arg = format!("{}%", pct);
            let status = std::process::Command::new("brightnessctl")
                .args(["set", &arg])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: format!("Brightness set to {}%", pct),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl not found".into(),
                },
            }
        }
        "mic_mute_toggle" => {
            let status = std::process::Command::new("pactl")
                .args(["set-source-mute", "@DEFAULT_SOURCE@", "toggle"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Mic mute toggled".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "pactl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "pactl not found".into(),
                },
            }
        }
        "lock" => {
            // Try multiple lockers
            let lockers = [
                ("loginctl", vec!["lock-session"]),
                ("gnome-screensaver-command", vec!["-l"]),
                ("dm-tool", vec!["lock"]),
                ("slock", vec![]),
                ("i3lock", vec![]),
            ];
            for (cmd, args) in lockers {
                if std::process::Command::new(cmd)
                    .args(&args)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
                {
                    return ControlResponse {
                        success: true,
                        message: format!("Locked via {}", cmd),
                    };
                }
            }
            ControlResponse {
                success: false,
                message: "No screen locker found".into(),
            }
        }
        "sleep" => {
            let status = std::process::Command::new("systemctl")
                .args(["suspend"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Sleep initiated".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "systemctl suspend failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "systemctl not found".into(),
                },
            }
        }
        "hibernate" => {
            let status = std::process::Command::new("systemctl")
                .args(["hibernate"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Hibernate initiated".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "systemctl hibernate failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "systemctl not found".into(),
                },
            }
        }
        "bluetooth_toggle" => {
            let status = std::process::Command::new("rfkill")
                .args(["toggle", "bluetooth"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Bluetooth toggled".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "rfkill failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "rfkill not found".into(),
                },
            }
        }
        "keyboard_backlight_up" => {
            let status = std::process::Command::new("brightnessctl")
                .args(["-d", "*::kbd_backlight", "set", "+10%"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Keyboard backlight up".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl failed (no keyboard backlight?)".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl not found".into(),
                },
            }
        }
        "keyboard_backlight_down" => {
            let status = std::process::Command::new("brightnessctl")
                .args(["-d", "*::kbd_backlight", "set", "10%-"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Keyboard backlight down".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl failed (no keyboard backlight?)".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "brightnessctl not found".into(),
                },
            }
        }
        "media_play_pause" => {
            let status = std::process::Command::new("playerctl")
                .args(["play-pause"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Play/Pause".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "playerctl failed (no player?)".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "playerctl not found".into(),
                },
            }
        }
        "media_next" => {
            let status = std::process::Command::new("playerctl")
                .args(["next"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Next track".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "playerctl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "playerctl not found".into(),
                },
            }
        }
        "media_prev" => {
            let status = std::process::Command::new("playerctl")
                .args(["previous"])
                .status();
            match status {
                Ok(s) if s.success() => ControlResponse {
                    success: true,
                    message: "Previous track".into(),
                },
                Ok(_) => ControlResponse {
                    success: false,
                    message: "playerctl failed".into(),
                },
                Err(_) => ControlResponse {
                    success: false,
                    message: "playerctl not found".into(),
                },
            }
        }
        "power_profile_set" => {
            let value = action.value.as_deref().unwrap_or("").trim().to_lowercase();
            let available = read_trim("/sys/firmware/acpi/platform_profile_choices")
                .map(|s| {
                    s.split_whitespace()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if value.is_empty() || (!available.is_empty() && !available.contains(&value)) {
                return ControlResponse {
                    success: false,
                    message: format!(
                        "Invalid power profile '{}' (available: {})",
                        value,
                        if available.is_empty() {
                            "none".to_string()
                        } else {
                            available.join(", ")
                        }
                    ),
                };
            }
            match write_first_line("/sys/firmware/acpi/platform_profile", &value) {
                Ok(()) => ControlResponse {
                    success: true,
                    message: format!("Power profile set to {}", value),
                },
                Err(e) => ControlResponse {
                    success: false,
                    message: format!("Failed to set power profile: {}", e),
                },
            }
        }
        "governor_set" => {
            let value = action.value.as_deref().unwrap_or("").trim().to_lowercase();
            let available =
                read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors")
                    .map(|s| {
                        s.split_whitespace()
                            .map(|v| v.to_string())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
            if value.is_empty() || (!available.is_empty() && !available.contains(&value)) {
                return ControlResponse {
                    success: false,
                    message: format!(
                        "Invalid CPU governor '{}' (available: {})",
                        value,
                        if available.is_empty() {
                            "none".to_string()
                        } else {
                            available.join(", ")
                        }
                    ),
                };
            }
            let mut applied = 0usize;
            if let Ok(cpus) = std::fs::read_dir("/sys/devices/system/cpu") {
                for cpu in cpus.flatten() {
                    let name = cpu.file_name().to_string_lossy().into_owned();
                    let suffix = name.strip_prefix("cpu").unwrap_or("");
                    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    let path = cpu.path().join("cpufreq/scaling_governor");
                    if path.exists() && write_first_line(&path.to_string_lossy(), &value).is_ok() {
                        applied += 1;
                    }
                }
            }
            if applied > 0 {
                ControlResponse {
                    success: true,
                    message: format!("CPU governor set to {} on {} CPUs", value, applied),
                }
            } else {
                ControlResponse {
                    success: false,
                    message: "Failed to set CPU governor (permission denied?)".into(),
                }
            }
        }
        _ => ControlResponse {
            success: false,
            message: format!("Unknown action: {}", action.action),
        },
    }
}

// ==================== App State ====================

type RateMap = HashMap<String, (u64, u64, Instant)>;
type DiskRateMap = HashMap<String, (u64, u64, u64, u64, Instant)>;

/// Previous CPU sample per PID. Rates are derived from `accumulated_cpu_time`
/// instead of `sysinfo`'s `cpu_usage()`: when a process refresh outlasts
/// sysinfo's 200 ms CPU interval, its internal double refresh makes process
/// usage spike to `cores * 100`.
#[derive(Clone, Copy)]
struct ProcCpuSample {
    cpu_ms: u64,
    /// Time of the `System` snapshot that produced `cpu_ms`.
    at: Instant,
    percent: f32,
}
type ProcCpuMap = HashMap<u32, ProcCpuSample>;

struct AppState {
    tx: broadcast::Sender<WsMessage>,
    system: Arc<Mutex<System>>,
    disks: Arc<Mutex<Disks>>,
    networks: Arc<Mutex<Networks>>,
    components: Arc<Mutex<Components>>,
    prev_net: Arc<Mutex<Option<(u64, u64, Instant)>>>,
    prev_iface: Arc<Mutex<RateMap>>,
    prev_disk: Arc<Mutex<DiskRateMap>>,
    prev_proc_cpu: Arc<Mutex<ProcCpuMap>>,
    /// When the current `System` snapshot was refreshed. Process CPU rates must
    /// be measured against the snapshot time, not the wall clock of a reader.
    sampled_at: Arc<Mutex<Instant>>,
    details: Arc<SystemDetails>,
    counters: Arc<Mutex<Counters>>,
    terminals: Arc<Mutex<TerminalRegistry>>,
    portal_store: Arc<Mutex<PortalStore>>,
    portal: Arc<Mutex<PortalRuntime>>,
    portal_alerts: Arc<Mutex<HashMap<String, Instant>>>,
}

#[derive(Default)]
struct Counters {
    port: u32,
    proc: u32,
    svc: u32,
    apps: u32,
    sensors: u32,
    net: u32,
    battery: u32,
    disks: u32,
}

// ==================== Small fs helpers ====================

fn read_trim(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
}

fn write_first_line(path: &str, value: &str) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(value.as_bytes()).map_err(|e| e.to_string())
}

fn read_file_or(path: &str, fallback: &str) -> String {
    read_trim(path).unwrap_or_else(|| fallback.to_string())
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
        cpu_model: cpu_model(),
        uptime_seconds: uptime,
        uptime_human: human_uptime(uptime),
        boot_time,
        cpu_count: sys.cpus().len(),
        cpu_count_physical: System::physical_core_count().unwrap_or(0),
        memory_total_gb: sys.total_memory() as f32 / 1024.0 / 1024.0 / 1024.0,
    }
}

fn cpu_model() -> String {
    if let Ok(content) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("model name") {
                if let Some(value) = rest.split(':').nth(1) {
                    return value.trim().to_string();
                }
            }
        }
    }
    std::env::consts::ARCH.to_string()
}

fn get_system_details() -> SystemDetails {
    let dmi = |name: &str| read_file_or(&format!("/sys/class/dmi/id/{}", name), "unknown");

    let modules = std::fs::read_to_string("/proc/modules")
        .map(|content| {
            let mut modules: Vec<KernelModule> = content
                .lines()
                .filter_map(|line| {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    let name = parts.first()?.to_string();
                    let size = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                    let used_by = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                    Some(KernelModule {
                        name,
                        size,
                        used_by,
                    })
                })
                .collect();
            modules.sort_by(|a, b| a.name.cmp(&b.name));
            modules
        })
        .unwrap_or_default();

    let (package_manager, package_count) = package_inventory();

    let allowlist = [
        "USER",
        "LOGNAME",
        "SHELL",
        "TERM",
        "LANG",
        "LANGUAGE",
        "PATH",
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "DESKTOP_SESSION",
        "WAYLAND_DISPLAY",
        "DISPLAY",
    ];
    let environment = allowlist
        .iter()
        .filter_map(|key| {
            std::env::var(key).ok().map(|value| EnvVar {
                key: (*key).to_string(),
                value,
            })
        })
        .collect();

    SystemDetails {
        vendor: dmi("sys_vendor"),
        product: dmi("product_name"),
        board: dmi("board_name"),
        bios_version: dmi("bios_version"),
        kernel_cmdline: read_file_or("/proc/cmdline", ""),
        package_manager,
        package_count,
        modules,
        environment,
    }
}

fn package_inventory() -> (String, u64) {
    // dpkg is the common case; fall back to rpm/pacman without adding a dependency.
    let attempts: [(&str, &[&str]); 3] = [
        ("dpkg-query", &["-f", "${binary:Package}\n", "-W"]),
        ("rpm", &["-qa"]),
        ("pacman", &["-Q"]),
    ];
    for (manager, args) in attempts {
        if let Ok(output) = std::process::Command::new(manager).args(args).output() {
            if output.status.success() {
                let count = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .count() as u64;
                if count > 0 {
                    return (manager.to_string(), count);
                }
            }
        }
    }
    ("unknown".to_string(), 0)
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
    if days > 0 {
        parts.push(format!("{}d", days));
    }
    if hours > 0 {
        parts.push(format!("{}h", hours));
    }
    parts.push(format!("{}m", mins));
    parts.join(" ")
}

// ==================== Socket / connection collectors ====================

#[derive(Debug, Clone)]
struct RawSocket {
    local: String,
    remote: String,
    state: String,
    inode: u64,
    port: u16,
}

fn tcp_state_name(code: &str) -> String {
    match code {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECV",
        "04" => "FIN_WAIT1",
        "05" => "FIN_WAIT2",
        "06" => "TIME_WAIT",
        "07" => "CLOSE",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" => "LISTEN",
        "0B" => "CLOSING",
        "0C" => "NEW_SYN_RECV",
        _ => "UNKNOWN",
    }
    .to_string()
}

fn parse_hex_addr(hex: &str) -> String {
    match hex.len() {
        8 => {
            let mut bytes = [0u8; 4];
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
            }
            format!("{}", Ipv4Addr::new(bytes[3], bytes[2], bytes[1], bytes[0]))
        }
        32 => {
            let mut bytes = [0u8; 16];
            for word in 0..4 {
                for i in 0..4 {
                    let idx = word * 8 + i * 2;
                    bytes[word * 4 + i] = u8::from_str_radix(&hex[idx..idx + 2], 16).unwrap_or(0);
                }
                bytes[word * 4..word * 4 + 4].reverse();
            }
            format!("{}", std::net::Ipv6Addr::from(bytes))
        }
        _ => "?".to_string(),
    }
}

fn parse_proc_net(path: &str, protocol: &str) -> Vec<RawSocket> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    content
        .lines()
        .skip(1)
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 10 {
                return None;
            }
            let (local_ip, local_port) = parts[1].split_once(':')?;
            let (remote_ip, remote_port) = parts[2].split_once(':')?;
            let port = u16::from_str_radix(local_port, 16).ok()?;
            let remote = format!(
                "{}:{}",
                parse_hex_addr(remote_ip),
                u16::from_str_radix(remote_port, 16).unwrap_or(0)
            );
            Some(RawSocket {
                local: format!("{}:{}", parse_hex_addr(local_ip), port),
                remote,
                state: if protocol == "udp" {
                    "UNCONN".to_string()
                } else {
                    tcp_state_name(parts[3])
                },
                inode: parts[9].parse().unwrap_or(0),
                port,
            })
        })
        .collect()
}

/// Map socket inode -> owning pid by walking /proc/<pid>/fd symlinks.
fn socket_inode_map() -> HashMap<u64, u32> {
    let mut map = HashMap::new();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return map;
    };
    for proc_entry in procs.flatten() {
        let Ok(pid) = proc_entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(fds) = std::fs::read_dir(format!("/proc/{}/fd", pid)) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let link = target.to_string_lossy();
            if let Some(inode) = link
                .strip_prefix("socket:[")
                .and_then(|value| value.strip_suffix(']'))
                .and_then(|value| value.parse::<u64>().ok())
            {
                map.entry(inode).or_insert(pid);
            }
        }
    }
    map
}

fn service_name_lookup(port: u16, protocol: &str) -> String {
    static SERVICES: OnceLock<HashMap<(u16, String), String>> = OnceLock::new();
    let map = SERVICES.get_or_init(|| {
        let mut map = HashMap::new();
        if let Ok(content) = std::fs::read_to_string("/etc/services") {
            for line in content.lines() {
                let line = line.split('#').next().unwrap_or("").trim();
                let mut fields = line.split_whitespace();
                let Some(name) = fields.next() else { continue };
                let Some(port_proto) = fields.next() else {
                    continue;
                };
                let mut parts = port_proto.split('/');
                let Some(port) = parts.next().and_then(|p| p.parse::<u16>().ok()) else {
                    continue;
                };
                let proto = parts.next().unwrap_or("tcp").to_string();
                map.entry((port, proto)).or_insert_with(|| name.to_string());
            }
        }
        for (port, name) in [
            (3000u16, "dev-server"),
            (5000, "upnp"),
            (5173, "vite"),
            (8000, "http-alt"),
            (8080, "http-alt"),
            (8443, "https-alt"),
            (25565, "minecraft"),
            (27017, "mongodb"),
        ] {
            map.entry((port, "tcp".to_string()))
                .or_insert_with(|| name.to_string());
        }
        map
    });
    map.get(&(port, protocol.to_string()))
        .cloned()
        .unwrap_or_default()
}

fn uid_name(uid: u32) -> String {
    static UIDS: OnceLock<HashMap<u32, String>> = OnceLock::new();
    let map = UIDS.get_or_init(|| {
        let mut map = HashMap::new();
        if let Ok(content) = std::fs::read_to_string("/etc/passwd") {
            for line in content.lines() {
                let fields: Vec<&str> = line.split(':').collect();
                if fields.len() >= 3 {
                    if let Ok(id) = fields[2].parse::<u32>() {
                        map.insert(id, fields[0].to_string());
                    }
                }
            }
        }
        map
    });
    map.get(&uid).cloned().unwrap_or_else(|| uid.to_string())
}

fn process_lookup(sys: &System, pid: u32) -> (String, String, String) {
    if pid == 0 {
        return (String::new(), String::new(), String::new());
    }
    match sys.process(Pid::from_u32(pid)) {
        Some(proc) => (
            proc.name().to_string_lossy().into_owned(),
            proc.user_id().map(|id| uid_name(**id)).unwrap_or_default(),
            cmdline_short(proc.cmd()),
        ),
        None => (String::new(), String::new(), String::new()),
    }
}

fn get_ports(sys: &System) -> Vec<PortInfo> {
    let inodes = socket_inode_map();
    let mut ports: Vec<PortInfo> = Vec::new();

    for (path, protocol) in [
        ("/proc/net/tcp", "tcp"),
        ("/proc/net/tcp6", "tcp"),
        ("/proc/net/udp", "udp"),
        ("/proc/net/udp6", "udp"),
    ] {
        for socket in parse_proc_net(path, protocol) {
            if protocol == "tcp" && socket.state != "LISTEN" {
                continue;
            }
            let pid = inodes.get(&socket.inode).copied().unwrap_or(0);
            let (process_name, username, command) = process_lookup(sys, pid);
            ports.push(PortInfo {
                port: socket.port,
                protocol: protocol.to_string(),
                pid,
                process_name,
                username,
                command,
                local_address: socket.local,
                state: socket.state,
                service_name: service_name_lookup(socket.port, protocol),
            });
        }
    }

    // Drop unresolved dual-stack duplicates when a resolved process exists for the same port.
    let resolved: std::collections::HashSet<(u16, String)> = ports
        .iter()
        .filter(|p| p.pid > 0)
        .map(|p| (p.port, p.protocol.clone()))
        .collect();
    ports.retain(|p| p.pid > 0 || !resolved.contains(&(p.port, p.protocol.clone())));

    ports.sort_by(|a, b| {
        a.port
            .cmp(&b.port)
            .then_with(|| a.protocol.cmp(&b.protocol))
            .then_with(|| a.local_address.cmp(&b.local_address))
    });
    ports
}

fn get_connections(sys: &System) -> Vec<ConnectionInfo> {
    let inodes = socket_inode_map();
    let mut connections = Vec::new();

    for (path, protocol) in [("/proc/net/tcp", "tcp"), ("/proc/net/tcp6", "tcp")] {
        for socket in parse_proc_net(path, protocol) {
            if socket.state == "LISTEN" {
                continue;
            }
            let pid = inodes.get(&socket.inode).copied().unwrap_or(0);
            let (process_name, _, _) = process_lookup(sys, pid);
            connections.push(ConnectionInfo {
                protocol: protocol.to_string(),
                local_address: socket.local,
                remote_address: socket.remote,
                state: socket.state,
                pid,
                process_name,
            });
        }
    }

    connections.sort_by(|a, b| {
        a.state
            .cmp(&b.state)
            .then_with(|| a.process_name.cmp(&b.process_name))
            .then_with(|| a.local_address.cmp(&b.local_address))
    });
    connections.truncate(500);
    connections
}

fn cpu_delta_percent(old_ms: u64, new_ms: u64, elapsed_ms: u64, max: f32) -> f32 {
    let elapsed = elapsed_ms.max(1) as f32;
    (new_ms.saturating_sub(old_ms) as f32 / elapsed * 100.0).min(max)
}

/// Per-PID CPU percent from accumulated CPU milliseconds, measured against the
/// snapshot time so repeated reads of the same snapshot reuse the same rate.
fn proc_cpu_percent(
    prev: &mut ProcCpuMap,
    pid: u32,
    cpu_ms: u64,
    sampled_at: Instant,
    max: f32,
) -> f32 {
    match prev.get(&pid).copied() {
        Some(sample)
            if sampled_at.saturating_duration_since(sample.at) >= Duration::from_secs(1) =>
        {
            let elapsed = sampled_at.duration_since(sample.at).as_millis() as u64;
            let percent = cpu_delta_percent(sample.cpu_ms, cpu_ms, elapsed, max);
            prev.insert(
                pid,
                ProcCpuSample {
                    cpu_ms,
                    at: sampled_at,
                    percent,
                },
            );
            percent
        }
        Some(sample) => sample.percent,
        None => {
            prev.insert(
                pid,
                ProcCpuSample {
                    cpu_ms,
                    at: sampled_at,
                    percent: 0.0,
                },
            );
            0.0
        }
    }
}

fn get_processes(sys: &System, prev_cpu: &mut ProcCpuMap, sampled_at: Instant) -> Vec<ProcessInfo> {
    let max_cpu = sys.cpus().len().max(1) as f32 * 100.0;
    let mut procs: Vec<ProcessInfo> = sys
        .processes()
        .values()
        .map(|p| {
            let pid = p.pid().as_u32();
            ProcessInfo {
                pid,
                parent_pid: p.parent().map(|pid| pid.as_u32()).unwrap_or(0),
                name: p.name().to_string_lossy().into_owned(),
                cpu_percent: proc_cpu_percent(
                    prev_cpu,
                    pid,
                    p.accumulated_cpu_time(),
                    sampled_at,
                    max_cpu,
                ),
                memory_percent: p.memory() as f32 / sys.total_memory() as f32 * 100.0,
                memory_mb: p.memory() as f32 / 1024.0 / 1024.0,
                username: p.user_id().map(|id| uid_name(**id)).unwrap_or_default(),
                cmdline: cmdline_short(p.cmd()),
                status: format!("{:?}", p.status()),
            }
        })
        .collect();

    prev_cpu.retain(|pid, _| sys.process(Pid::from_u32(*pid)).is_some());

    procs.sort_by(|a, b| {
        (b.cpu_percent + b.memory_percent)
            .partial_cmp(&(a.cpu_percent + a.memory_percent))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    procs.truncate(100);
    procs
}

fn get_resources(
    sys: &mut System,
    disks: &mut Disks,
    networks: &mut Networks,
    prev_net: &mut Option<(u64, u64, Instant)>,
    components: &mut Components,
    sampled_at: &mut Instant,
) -> ResourceSnapshot {
    sys.refresh_all();
    *sampled_at = Instant::now();
    disks.refresh(true);

    let cpu_percent = sys.global_cpu_usage();
    let cpu_per_core: Vec<f32> = sys.cpus().iter().map(|c| c.usage()).collect();

    let mem_used = sys.used_memory();
    let mem_total = sys.total_memory();
    let mem_available = sys.available_memory();
    let mem_free = sys.free_memory();
    let memory_percent = if mem_total > 0 {
        mem_used as f32 / mem_total as f32 * 100.0
    } else {
        0.0
    };
    let memory_cached = mem_available.saturating_sub(mem_free);
    let swap_used = sys.used_swap();
    let swap_total = sys.total_swap();

    let mut disk_used = 0u64;
    let mut disk_total = 0u64;
    for disk in disks.iter() {
        disk_used += disk.total_space() - disk.available_space();
        disk_total += disk.total_space();
    }
    let disk_percent = if disk_total > 0 {
        disk_used as f32 / disk_total as f32 * 100.0
    } else {
        0.0
    };

    networks.refresh(true);
    let (mut sent, mut recv) = (0u64, 0u64);
    for data in networks.values() {
        sent += data.total_transmitted();
        recv += data.total_received();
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
    let (load_1m, load_5m, load_15m) = if let Ok(content) = std::fs::read_to_string("/proc/loadavg")
    {
        let parts: Vec<&str> = content.split_whitespace().collect();
        (
            parts.first().and_then(|s| s.parse().ok()).unwrap_or(0.0),
            parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0),
            parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0),
        )
    } else {
        (0.0, 0.0, 0.0)
    };

    components.refresh(true);
    let mut temperatures = HashMap::new();
    for component in components.iter() {
        if let Some(temp) = component.temperature() {
            let label = if component.label().is_empty() {
                component.id().unwrap_or("sensor").to_string()
            } else {
                component.label().to_string()
            };
            temperatures.insert(label, (temp * 10.0).round() / 10.0);
        }
    }

    ResourceSnapshot {
        timestamp: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64(),
        cpu_percent,
        cpu_per_core,
        memory_percent,
        memory_used_mb: mem_used as f32 / 1024.0 / 1024.0,
        memory_total_mb: mem_total as f32 / 1024.0 / 1024.0,
        memory_available_mb: mem_available as f32 / 1024.0 / 1024.0,
        memory_cached_mb: memory_cached as f32 / 1024.0 / 1024.0,
        swap_used_mb: swap_used as f32 / 1024.0 / 1024.0,
        swap_total_mb: swap_total as f32 / 1024.0 / 1024.0,
        disk_percent,
        disk_used_gb: disk_used as f32 / 1024.0 / 1024.0 / 1024.0,
        disk_total_gb: disk_total as f32 / 1024.0 / 1024.0 / 1024.0,
        net_sent_mb_s,
        net_recv_mb_s,
        net_sent_total_mb: sent as f32 / 1024.0 / 1024.0,
        net_recv_total_mb: recv as f32 / 1024.0 / 1024.0,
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
        .args([
            "list-units",
            "--state=active",
            "--type=service",
            "--no-legend",
            "--no-pager",
        ])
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

// ==================== Hosted Apps ====================

/// The hosted apps this machine runs. The dashboard can only start, stop and
/// toggle autostart for units listed here — never arbitrary unit names.
struct AppDef {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    unit: &'static str,
    port: Option<u16>,
    exposure: &'static str,
    allow_stop: bool,
}

const APP_REGISTRY: &[AppDef] = &[
    AppDef {
        id: "dashboard",
        name: "System Dashboard",
        description: "This real-time system monitor",
        unit: "laptop-dashboard.service",
        port: Some(8080),
        exposure: "Tailnet + LAN",
        allow_stop: false,
    },
    AppDef {
        id: "asf-erp",
        name: "AsfErp",
        description: "Flask ERP and POS web app",
        unit: "asf-erp-web.service",
        port: Some(5000),
        exposure: "Tailnet + LAN",
        allow_stop: true,
    },
    AppDef {
        id: "asf-erp-tunnel",
        name: "AsfErp Tunnel",
        description: "ngrok HTTPS tunnel to AsfErp",
        unit: "asf-erp-ngrok.service",
        port: Some(4040),
        exposure: "Public HTTPS",
        allow_stop: true,
    },
    AppDef {
        id: "9remote",
        name: "9Remote",
        description: "Remote terminal access from anywhere",
        unit: "9remote.service",
        port: Some(2208),
        exposure: "Tailnet + tunnel",
        allow_stop: true,
    },
    AppDef {
        id: "hermes",
        name: "Hermes Gateway",
        description: "Agent messaging gateway",
        unit: "hermes-gateway.service",
        port: Some(44965),
        exposure: "Local only",
        allow_stop: true,
    },
    AppDef {
        id: "texrp",
        name: "TexRP Preview",
        description: "Static build of the TexRP web app",
        unit: "texrp-preview.service",
        port: Some(5173),
        exposure: "Tailnet + LAN",
        allow_stop: true,
    },
    AppDef {
        id: "freeflow",
        name: "Freeflow",
        description: "Local LLM gateway for coding agents",
        unit: "freeflow.service",
        port: Some(4141),
        exposure: "Local only",
        allow_stop: true,
    },
];

#[derive(Debug, Clone, Default)]
struct UnitState {
    active: String,
    file_state: String,
    main_pid: u32,
    control_group: String,
}

fn systemctl_user_unit_states() -> HashMap<String, UnitState> {
    let mut states = HashMap::new();
    let units: Vec<&str> = APP_REGISTRY.iter().map(|app| app.unit).collect();

    let mut command = std::process::Command::new("systemctl");
    command.args(["--user", "show", "--no-pager"]);
    for property in [
        "Id",
        "ActiveState",
        "UnitFileState",
        "MainPID",
        "ControlGroup",
    ] {
        command.args(["-p", property]);
    }
    command.args(&units);

    let Ok(output) = command.output() else {
        return states;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut current: Option<(String, UnitState)> = None;

    for line in stdout.lines() {
        if line.trim().is_empty() {
            if let Some((id, state)) = current.take() {
                states.insert(id, state);
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "Id" => {
                if let Some((id, state)) = current.take() {
                    states.insert(id, state);
                }
                current = Some((value.to_string(), UnitState::default()));
            }
            _ => {
                let Some((_, state)) = current.as_mut() else {
                    continue;
                };
                match key {
                    "ActiveState" => state.active = value.to_string(),
                    "UnitFileState" => state.file_state = value.to_string(),
                    "MainPID" => state.main_pid = value.parse().unwrap_or(0),
                    "ControlGroup" => state.control_group = value.to_string(),
                    _ => {}
                }
            }
        }
    }
    if let Some((id, state)) = current {
        states.insert(id, state);
    }
    states
}

fn listening_ports() -> HashSet<u16> {
    let mut ports = HashSet::new();
    for path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        for socket in parse_proc_net(path, "tcp") {
            if socket.state == "LISTEN" {
                ports.insert(socket.port);
            }
        }
    }
    ports
}

/// Sum CPU and memory across every process in the unit's cgroup, so wrappers
/// and tunnel children are counted with their app.
fn unit_usage(
    sys: &System,
    state: &UnitState,
    prev_cpu: &mut ProcCpuMap,
    sampled_at: Instant,
) -> (u32, f32, f32, u64) {
    let mut pids: Vec<u32> = Vec::new();
    if !state.control_group.is_empty() {
        let path = format!("/sys/fs/cgroup{}/cgroup.procs", state.control_group);
        if let Ok(contents) = std::fs::read_to_string(path) {
            pids = contents
                .lines()
                .filter_map(|line| line.trim().parse().ok())
                .collect();
        }
    }
    if pids.is_empty() && state.main_pid > 0 {
        pids.push(state.main_pid);
    }

    let max_cpu = sys.cpus().len().max(1) as f32 * 100.0;
    let mut cpu = 0.0f32;
    let mut memory = 0u64;
    let mut uptime = 0u64;
    for pid in &pids {
        if let Some(process) = sys.process(Pid::from_u32(*pid)) {
            cpu += proc_cpu_percent(
                prev_cpu,
                *pid,
                process.accumulated_cpu_time(),
                sampled_at,
                max_cpu,
            );
            memory += process.memory();
            uptime = uptime.max(process.run_time());
        }
    }
    (
        state.main_pid,
        cpu.min(max_cpu),
        memory as f32 / 1024.0 / 1024.0,
        uptime,
    )
}

/// Minimal localhost HTTP GET used only for tunnel admin endpoints.
fn local_http_json(port: u16, path: &str) -> Option<serde_json::Value> {
    use std::io::{Read, Write};

    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        std::net::TcpStream::connect_timeout(&address, Duration::from_millis(120)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(150)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(150)))
        .ok()?;
    write!(
        stream,
        "GET {} HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        path
    )
    .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let body = response.split_once("\r\n\r\n")?.1;
    serde_json::from_str(body).ok()
}

fn app_public_url(app: &AppDef, listening: bool, active: bool) -> Option<String> {
    if !listening || !active {
        return None;
    }
    match app.id {
        "asf-erp-tunnel" => local_http_json(4040, "/api/tunnels").and_then(|json| {
            json.get("tunnels")?
                .as_array()?
                .iter()
                .filter_map(|tunnel| tunnel.get("public_url")?.as_str())
                .find(|url| url.starts_with("https://"))
                .map(str::to_string)
        }),
        "9remote" => local_http_json(20241, "/quicktunnel").and_then(|json| {
            json.get("hostname")?
                .as_str()
                .map(|host| format!("https://{host}"))
        }),
        _ => None,
    }
}

fn get_apps(sys: &System, prev_cpu: &mut ProcCpuMap, sampled_at: Instant) -> Vec<AppInfo> {
    let states = systemctl_user_unit_states();
    let listening = listening_ports();

    APP_REGISTRY
        .iter()
        .map(|app| {
            let state = states.get(app.unit).cloned().unwrap_or_default();
            let status = if state.active.is_empty() {
                "unknown".to_string()
            } else {
                state.active.clone()
            };
            let active = status == "active";
            let port_listening = app.port.is_some_and(|port| listening.contains(&port));
            let (pid, cpu_percent, memory_mb, uptime_seconds) =
                unit_usage(sys, &state, prev_cpu, sampled_at);

            AppInfo {
                id: app.id.to_string(),
                name: app.name.to_string(),
                description: app.description.to_string(),
                unit: app.unit.to_string(),
                status,
                enabled: state.file_state.starts_with("enabled"),
                enableable: !state.file_state.is_empty()
                    && state.file_state != "static"
                    && !state.file_state.starts_with("masked"),
                listening: port_listening,
                port: app.port,
                exposure: app.exposure.to_string(),
                pid,
                cpu_percent,
                memory_mb,
                uptime_seconds,
                public_url: app_public_url(app, port_listening, active),
                allow_stop: app.allow_stop,
            }
        })
        .collect()
}

// ==================== Sensors / Battery / Disks / Network / Logs ====================

fn get_sensors(components: &mut Components) -> SensorsSnapshot {
    components.refresh(true);

    let mut thermal = Vec::new();
    for component in components.iter() {
        let Some(temperature) = component.temperature() else {
            continue;
        };
        let id = component.id().unwrap_or("").to_lowercase();
        let label = if component.label().is_empty() {
            component.id().unwrap_or("sensor").to_string()
        } else {
            component.label().to_string()
        };
        let key = format!("{} {}", id, label.to_lowercase());
        let sensor_type = if key.contains("gpu")
            || key.contains("amdgpu")
            || key.contains("nvidia")
            || key.contains("nouveau")
            || key.contains("i915")
        {
            "gpu"
        } else if key.contains("nvme") || key.contains("ssd") || key.contains("disk") {
            "disk"
        } else if key.contains("wifi") || key.contains("iwl") || key.contains("wlan") {
            "wifi"
        } else if key.contains("acpi") || key.contains("acpitz") {
            "other"
        } else {
            "cpu"
        };
        thermal.push(ThermalInfo {
            label,
            sensor_type: sensor_type.to_string(),
            temperature: (temperature * 10.0).round() / 10.0,
            max: component.max().map(|v| (v * 10.0).round() / 10.0),
            critical: component.critical().map(|v| (v * 10.0).round() / 10.0),
        });
    }
    thermal.sort_by(|a, b| {
        a.sensor_type
            .cmp(&b.sensor_type)
            .then(a.label.cmp(&b.label))
    });

    let mut fans = Vec::new();
    if let Ok(hwmons) = std::fs::read_dir("/sys/class/hwmon") {
        for hwmon in hwmons.flatten() {
            let base = hwmon.path();
            let chip = read_trim(&base.join("name").to_string_lossy()).unwrap_or_default();
            if let Ok(entries) = std::fs::read_dir(&base) {
                for entry in entries.flatten() {
                    let file = entry.file_name().to_string_lossy().into_owned();
                    let Some(idx) = file
                        .strip_prefix("fan")
                        .and_then(|rest| rest.strip_suffix("_input"))
                    else {
                        continue;
                    };
                    let Ok(raw) = std::fs::read_to_string(entry.path()) else {
                        continue;
                    };
                    let Ok(rpm) = raw.trim().parse::<u64>() else {
                        continue;
                    };
                    let label =
                        read_trim(&base.join(format!("fan{}_label", idx)).to_string_lossy())
                            .filter(|v| !v.is_empty())
                            .unwrap_or_else(|| {
                                format!(
                                    "{} fan{}",
                                    if chip.is_empty() { "hwmon" } else { &chip },
                                    idx
                                )
                            });
                    fans.push(FanInfo { label, rpm });
                }
            }
        }
    }

    SensorsSnapshot {
        components: thermal,
        fans,
        gpus: get_gpus(),
    }
}

fn get_gpus() -> Vec<GpuInfo> {
    let mut gpus = Vec::new();

    if let Ok(output) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let parts: Vec<&str> = line.split(',').map(|v| v.trim()).collect();
                if parts.len() >= 6 {
                    gpus.push(GpuInfo {
                        name: parts[0].to_string(),
                        vendor: "nvidia".to_string(),
                        utilization: parts[1].parse().ok(),
                        memory_used_mb: parts[2].parse().ok(),
                        memory_total_mb: parts[3].parse().ok(),
                        temperature: parts[4].parse().ok(),
                        power_w: parts[5].parse().ok(),
                    });
                }
            }
        }
    }

    if gpus.is_empty() {
        if let Ok(hwmons) = std::fs::read_dir("/sys/class/hwmon") {
            for hwmon in hwmons.flatten() {
                let base = hwmon.path();
                let chip = read_trim(&base.join("name").to_string_lossy()).unwrap_or_default();
                if !matches!(chip.as_str(), "amdgpu" | "nouveau" | "i915" | "xe") {
                    continue;
                }
                let temperature = read_trim(&base.join("temp1_input").to_string_lossy())
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|v| v / 1000.0);
                gpus.push(GpuInfo {
                    name: chip.clone(),
                    vendor: if chip == "amdgpu" {
                        "amd".to_string()
                    } else {
                        "intel".to_string()
                    },
                    utilization: None,
                    memory_used_mb: None,
                    memory_total_mb: None,
                    temperature,
                    power_w: None,
                });
            }
        }
    }

    gpus
}

fn uevent_map(dir: &std::path::Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string(dir.join("uevent")) else {
        return map;
    };
    for line in content.lines() {
        if let Some((key, value)) = line.split_once('=') {
            map.insert(key.to_string(), value.to_string());
        }
    }
    map
}

fn get_battery() -> BatterySnapshot {
    let mut batteries = Vec::new();
    let mut ac_online = false;

    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let map = uevent_map(&dir);
            let Some(kind) = map.get("POWER_SUPPLY_TYPE") else {
                continue;
            };
            if kind == "Mains" || kind == "USB_PD" {
                if map
                    .get("POWER_SUPPLY_ONLINE")
                    .map(|v| v == "1")
                    .unwrap_or(false)
                {
                    ac_online = true;
                }
                continue;
            }
            if kind != "Battery" {
                continue;
            }

            let num =
                |key: &str| -> Option<f64> { map.get(key).and_then(|v| v.parse::<f64>().ok()) };
            let voltage_v = num("POWER_SUPPLY_VOLTAGE_NOW").unwrap_or(0.0) / 1_000_000.0;

            // Energy is reported either in µWh or as charge (µAh) * voltage.
            let energy = |now: &str, fallback: &str| -> f64 {
                if let Some(wh) = num(now) {
                    return (wh / 1_000_000.0 * 10.0).round() / 10.0;
                }
                if let Some(charge) = num(fallback) {
                    return ((charge / 1_000_000.0) * voltage_v * 10.0).round() / 10.0;
                }
                0.0
            };
            let energy_now_wh = energy("POWER_SUPPLY_ENERGY_NOW", "POWER_SUPPLY_CHARGE_NOW");
            let energy_full_wh = energy("POWER_SUPPLY_ENERGY_FULL", "POWER_SUPPLY_CHARGE_FULL");
            let energy_design_wh = energy(
                "POWER_SUPPLY_ENERGY_FULL_DESIGN",
                "POWER_SUPPLY_CHARGE_FULL_DESIGN",
            );

            let power_w = if let Some(uw) = num("POWER_SUPPLY_POWER_NOW") {
                uw / 1_000_000.0
            } else if let Some(ua) = num("POWER_SUPPLY_CURRENT_NOW") {
                ua / 1_000_000.0 * voltage_v
            } else {
                0.0
            };

            let health_percent = if energy_design_wh > 0.0 {
                ((energy_full_wh / energy_design_wh) * 100.0).clamp(0.0, 150.0)
            } else {
                0.0
            };

            let status = map
                .get("POWER_SUPPLY_STATUS")
                .cloned()
                .unwrap_or_else(|| "Unknown".to_string());
            let time_remaining_minutes =
                if power_w > 0.1 && energy_now_wh > 0.0 && status == "Discharging" {
                    Some(((energy_now_wh / power_w) * 60.0).round() as u64)
                } else {
                    None
                };

            batteries.push(BatteryInfo {
                name: map.get("POWER_SUPPLY_NAME").cloned().unwrap_or_else(|| {
                    dir.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }),
                status,
                capacity_percent: num("POWER_SUPPLY_CAPACITY").unwrap_or(0.0) as f32,
                energy_now_wh: energy_now_wh as f32,
                energy_full_wh: energy_full_wh as f32,
                energy_design_wh: energy_design_wh as f32,
                health_percent: health_percent as f32,
                power_w: (power_w * 100.0).round() as f32 / 100.0,
                voltage_v: (voltage_v * 100.0).round() as f32 / 100.0,
                cycle_count: num("POWER_SUPPLY_CYCLE_COUNT").unwrap_or(0.0) as u64,
                time_remaining_minutes,
            });
        }
    }

    let profile = read_file_or("/sys/firmware/acpi/platform_profile", "");
    let available_profiles = read_trim("/sys/firmware/acpi/platform_profile_choices")
        .map(|v| v.split_whitespace().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let governor = read_file_or("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor", "");
    let available_governors =
        read_trim("/sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors")
            .map(|v| v.split_whitespace().map(|s| s.to_string()).collect())
            .unwrap_or_default();

    BatterySnapshot {
        batteries,
        ac_online,
        profile,
        available_profiles,
        governor,
        available_governors,
    }
}

fn diskstats_map() -> HashMap<String, (u64, u64, u64, u64)> {
    // device -> (reads completed, sectors read, writes completed, sectors written)
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string("/proc/diskstats") else {
        return map;
    };
    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 10 {
            continue;
        }
        let reads = parts[3].parse::<u64>().unwrap_or(0);
        let sectors_read = parts[5].parse::<u64>().unwrap_or(0);
        let writes = parts[7].parse::<u64>().unwrap_or(0);
        let sectors_written = parts[9].parse::<u64>().unwrap_or(0);
        map.insert(
            parts[2].to_string(),
            (reads, sectors_read * 512, writes, sectors_written * 512),
        );
    }
    map
}

fn inode_usage() -> HashMap<String, (u64, u64)> {
    // mount point -> (total inodes, used inodes), via coreutils df.
    let mut map = HashMap::new();
    let Ok(output) = std::process::Command::new("df").args(["-i", "-P"]).output() else {
        return map;
    };
    if !output.status.success() {
        return map;
    }
    for line in String::from_utf8_lossy(&output.stdout).lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        let total = parts[1].parse::<u64>().unwrap_or(0);
        let used = parts[2].parse::<u64>().unwrap_or(0);
        let mount = parts[5..].join(" ");
        map.insert(mount, (total, used));
    }
    map
}

fn mount_options() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string("/proc/mounts") else {
        return map;
    };
    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        map.insert(decode_mount_path(parts[1]), parts[3].to_string());
    }
    map
}

fn decode_mount_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&path[i + 1..i + 4], 8) {
                out.push(value as char);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

/// mount point -> block device basename (e.g. "/" -> "nvme0n1p2")
fn mount_devices() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string("/proc/mounts") else {
        return map;
    };
    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let device = parts[0].trim_start_matches("/dev/");
        if !parts[0].starts_with("/dev/") {
            continue;
        }
        map.insert(decode_mount_path(parts[1]), device.to_string());
    }
    map
}

fn get_disks(disks: &Disks, prev: &mut DiskRateMap) -> Vec<DiskInfo> {
    let stats = diskstats_map();
    let mounts = mount_devices();
    let options = mount_options();
    let inodes = inode_usage();
    let now = Instant::now();
    let mut result = Vec::new();

    for disk in disks.iter() {
        let mount_point = disk.mount_point().to_string_lossy().into_owned();
        let device = mounts
            .get(&mount_point)
            .cloned()
            .unwrap_or_else(|| disk.name().to_string_lossy().into_owned());

        let total = disk.total_space();
        let available = disk.available_space();
        let used = total.saturating_sub(available);

        let (read_mb_s, write_mb_s, read_iops, write_iops) = match stats.get(&device) {
            Some((reads, read_bytes, writes, write_bytes)) => {
                let rates = prev
                    .get(&device)
                    .map(
                        |(
                            prev_reads,
                            prev_read_bytes,
                            prev_writes,
                            prev_write_bytes,
                            prev_time,
                        )| {
                            let dt = prev_time.elapsed().as_secs_f32().max(0.001);
                            (
                                read_bytes.saturating_sub(*prev_read_bytes) as f32
                                    / dt
                                    / 1024.0
                                    / 1024.0,
                                write_bytes.saturating_sub(*prev_write_bytes) as f32
                                    / dt
                                    / 1024.0
                                    / 1024.0,
                                reads.saturating_sub(*prev_reads) as f32 / dt,
                                writes.saturating_sub(*prev_writes) as f32 / dt,
                            )
                        },
                    )
                    .unwrap_or((0.0, 0.0, 0.0, 0.0));
                prev.insert(
                    device.clone(),
                    (*reads, *read_bytes, *writes, *write_bytes, now),
                );
                rates
            }
            None => (0.0, 0.0, 0.0, 0.0),
        };

        let (inodes_total, inodes_used) = inodes.get(&mount_point).copied().unwrap_or((0, 0));

        result.push(DiskInfo {
            name: device,
            mount_point: mount_point.clone(),
            file_system: disk.file_system().to_string_lossy().into_owned(),
            options: options.get(&mount_point).cloned().unwrap_or_default(),
            total_gb: total as f32 / 1024.0 / 1024.0 / 1024.0,
            used_gb: used as f32 / 1024.0 / 1024.0 / 1024.0,
            percent: if total > 0 {
                used as f32 / total as f32 * 100.0
            } else {
                0.0
            },
            inodes_total,
            inodes_used,
            inodes_percent: if inodes_total > 0 {
                inodes_used as f32 / inodes_total as f32 * 100.0
            } else {
                0.0
            },
            removable: disk.is_removable(),
            read_only: disk.is_read_only(),
            read_mb_s,
            write_mb_s,
            read_iops,
            write_iops,
        });
    }

    result.sort_by(|a, b| {
        b.total_gb
            .partial_cmp(&a.total_gb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    result
}

fn get_network(networks: &mut Networks, prev: &mut RateMap, sys: &System) -> NetworkSnapshot {
    networks.refresh(true);
    let now = Instant::now();
    let mut interfaces = Vec::new();

    for (name, data) in networks.iter() {
        let name = name.to_string_lossy().into_owned();
        let received = data.total_received();
        let transmitted = data.total_transmitted();
        let (recv_mb_s, sent_mb_s) = prev
            .get(&name)
            .map(|(prev_recv, prev_sent, prev_time)| {
                let dt = prev_time.elapsed().as_secs_f32().max(0.001);
                (
                    (received.saturating_sub(*prev_recv)) as f32 / dt / 1024.0 / 1024.0,
                    (transmitted.saturating_sub(*prev_sent)) as f32 / dt / 1024.0 / 1024.0,
                )
            })
            .unwrap_or((0.0, 0.0));
        prev.insert(name.clone(), (received, transmitted, now));

        let addresses: Vec<String> = data
            .ip_networks()
            .iter()
            .map(|network| network.to_string())
            .collect();

        // sysinfo reports loopback (and some virtual links) as "Unknown".
        // If an interface has addresses, present it as up rather than unknown.
        let raw_state = format!("{:?}", data.operational_state());
        let state = if raw_state == "Unknown" && !addresses.is_empty() {
            "Up".to_string()
        } else {
            raw_state
        };

        interfaces.push(NetworkInterface {
            name: name.clone(),
            ip_addresses: addresses.join(", "),
            mac: data.mac_address().to_string(),
            mtu: data.mtu(),
            state,
            link_speed_mbps: data
                .transmit_link_speed()
                .or_else(|| data.receive_link_speed()),
            received_total_mb: received as f32 / 1024.0 / 1024.0,
            transmitted_total_mb: transmitted as f32 / 1024.0 / 1024.0,
            recv_mb_s,
            sent_mb_s,
        });
    }

    interfaces.sort_by(|a, b| {
        b.recv_mb_s
            .partial_cmp(&a.recv_mb_s)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    NetworkSnapshot {
        interfaces,
        connections: get_connections(sys),
    }
}

// ==================== Service / process actions ====================

fn valid_unit_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '-' | ':'))
}

fn valid_log_priority(priority: &str) -> bool {
    matches!(
        priority,
        "0" | "1"
            | "2"
            | "3"
            | "4"
            | "5"
            | "6"
            | "7"
            | "emerg"
            | "alert"
            | "crit"
            | "err"
            | "warning"
            | "notice"
            | "info"
            | "debug"
    )
}

fn run_service_action(service_type: &str, name: &str, action: &str) -> ControlResponse {
    if !valid_unit_name(name) {
        return ControlResponse {
            success: false,
            message: "Invalid service name".into(),
        };
    }
    let (program, allowed): (&str, &[&str]) = match service_type {
        "systemd" => (
            "systemctl",
            &["start", "stop", "restart", "reload", "enable", "disable"],
        ),
        "docker" => ("docker", &["start", "stop", "restart", "rm"]),
        _ => {
            return ControlResponse {
                success: false,
                message: "Invalid service type".into(),
            }
        }
    };
    if !allowed.contains(&action) {
        return ControlResponse {
            success: false,
            message: format!("Invalid action '{}' for {}", action, service_type),
        };
    }

    let output = std::process::Command::new(program)
        .args([action, name])
        .output();
    match output {
        Ok(out) if out.status.success() => ControlResponse {
            success: true,
            message: format!("{} {} {}: ok", service_type, action, name),
        },
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout
            } else {
                stderr
            };
            ControlResponse {
                success: false,
                message: format!(
                    "{} {} failed: {}",
                    program,
                    action,
                    detail.trim().chars().take(300).collect::<String>()
                ),
            }
        }
        Err(_) => ControlResponse {
            success: false,
            message: format!("{} not available", program),
        },
    }
}

fn kill_process(pid: u32, signal: &str) -> ControlResponse {
    if pid <= 1 {
        return ControlResponse {
            success: false,
            message: "Refusing to kill PID 0/1".into(),
        };
    }
    if pid == std::process::id() {
        return ControlResponse {
            success: false,
            message: "Refusing to kill the dashboard itself".into(),
        };
    }
    let signal = signal.trim().trim_start_matches('-').to_uppercase();
    if !matches!(
        signal.as_str(),
        "TERM" | "KILL" | "INT" | "HUP" | "9" | "15" | "2" | "1"
    ) {
        return ControlResponse {
            success: false,
            message: "Unsupported signal".into(),
        };
    }
    match std::process::Command::new("kill")
        .args([format!("-{}", signal), pid.to_string()])
        .output()
    {
        Ok(out) if out.status.success() => ControlResponse {
            success: true,
            message: format!("Sent SIG{} to PID {}", signal, pid),
        },
        Ok(out) => ControlResponse {
            success: false,
            message: format!(
                "kill failed: {}",
                String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .chars()
                    .take(300)
                    .collect::<String>()
            ),
        },
        Err(_) => ControlResponse {
            success: false,
            message: "kill not available".into(),
        },
    }
}

#[derive(Debug, Deserialize)]
struct LogsQuery {
    source: Option<String>,
    unit: Option<String>,
    priority: Option<String>,
    lines: Option<u32>,
}

fn collect_logs(query: &LogsQuery) -> (bool, String, Vec<String>) {
    let lines = query.lines.unwrap_or(200).clamp(10, 2000);
    let source = query.source.as_deref().unwrap_or("journal");

    if source == "kernel" {
        let output = std::process::Command::new("dmesg")
            .args(["--color=never", "-T"])
            .output();
        return match output {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout);
                let collected: Vec<String> = text
                    .lines()
                    .rev()
                    .take(lines as usize)
                    .map(|line| line.to_string())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                (true, "dmesg".into(), collected)
            }
            Err(_) => (false, "dmesg not available".into(), Vec::new()),
        };
    }

    if source == "docker" {
        let Some(unit) = query.unit.as_deref().filter(|u| !u.is_empty()) else {
            return (
                false,
                "docker logs require a container name".into(),
                Vec::new(),
            );
        };
        if !valid_unit_name(unit) {
            return (false, "Invalid container name".into(), Vec::new());
        }
        return match std::process::Command::new("docker")
            .args(["logs", "--tail", &lines.to_string(), unit])
            .output()
        {
            Ok(out) if out.status.success() => {
                let mut combined: Vec<String> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.to_string())
                    .collect();
                combined.extend(
                    String::from_utf8_lossy(&out.stderr)
                        .lines()
                        .map(|l| l.to_string()),
                );
                (true, "docker logs".into(), combined)
            }
            Ok(out) => (
                false,
                format!(
                    "docker logs failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
                Vec::new(),
            ),
            Err(_) => (false, "docker not available".into(), Vec::new()),
        };
    }

    let mut cmd = std::process::Command::new("journalctl");
    cmd.args(["--no-pager", "--output=short-iso", "-n", &lines.to_string()]);
    if let Some(unit) = query.unit.as_deref().filter(|u| !u.is_empty()) {
        if !valid_unit_name(unit) {
            return (false, "Invalid unit name".into(), Vec::new());
        }
        cmd.args(["-u", unit]);
    }
    if let Some(priority) = query.priority.as_deref().filter(|p| !p.is_empty()) {
        if !valid_log_priority(priority) {
            return (false, "Invalid priority".into(), Vec::new());
        }
        cmd.args(["-p", priority]);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => (
            true,
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.to_string())
                .collect(),
        ),
        Ok(out) => (
            false,
            format!(
                "journalctl failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Vec::new(),
        ),
        Err(_) => (false, "journalctl not available".to_string(), Vec::new()),
    }
}

// ==================== WebSocket Handler ====================

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.tx.subscribe();
    let client_id = Uuid::new_v4();
    info!("WS client connected: {}", client_id);

    let portal_views_snapshot = portal_views(&state).await;
    // Send initial snapshot
    let init = {
        let mut sys = state.system.lock().await;
        let mut disks = state.disks.lock().await;
        let mut networks = state.networks.lock().await;
        let mut components = state.components.lock().await;
        let mut prev_net = state.prev_net.lock().await;

        let mut sampled = state.sampled_at.lock().await;
        let resources = get_resources(
            &mut sys,
            &mut disks,
            &mut networks,
            &mut prev_net,
            &mut components,
            &mut sampled,
        );
        let sampled_at = *sampled;
        drop(sampled);
        let sensors = get_sensors(&mut components);
        let mut prev_iface = state.prev_iface.lock().await;
        let network = get_network(&mut networks, &mut prev_iface, &sys);
        let mut prev_disk = state.prev_disk.lock().await;
        let mut prev_proc_cpu = state.prev_proc_cpu.lock().await;

        InitData {
            system: get_system_info(&sys),
            details: (*state.details).clone(),
            resources,
            ports: get_ports(&sys),
            processes: get_processes(&sys, &mut prev_proc_cpu, sampled_at),
            services: get_services(),
            apps: get_apps(&sys, &mut prev_proc_cpu, sampled_at),
            tunnels: portal_views_snapshot,
            sensors,
            battery: get_battery(),
            disks: get_disks(&disks, &mut prev_disk),
            network,
        }
    };

    if socket
        .send(Message::Text(
            serde_json::to_string(&WsMessage::Init(Box::new(init)))
                .unwrap_or_default()
                .into(),
        ))
        .await
        .is_err()
    {
        return;
    }

    // Split socket into sender and receiver
    let (mut sender, mut receiver) = socket.split();

    // Spawn task to forward broadcast messages to this socket
    let mut send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            let Ok(payload) = serde_json::to_string(&msg) else {
                continue;
            };
            if sender.send(Message::Text(payload.into())).await.is_err() {
                break;
            }
        }
    });

    // Keep connection alive (ignore incoming)
    let mut recv_task = tokio::spawn(async move { while receiver.next().await.is_some() {} });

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
        let mut components = state.components.lock().await;
        let mut prev_net = state.prev_net.lock().await;
        let mut counters = state.counters.lock().await;

        // Resources every 5s (refreshes sysinfo, disks, components)
        let mut sampled = state.sampled_at.lock().await;
        let resources = get_resources(
            &mut sys,
            &mut disks,
            &mut networks,
            &mut prev_net,
            &mut components,
            &mut sampled,
        );
        let sampled_at = *sampled;
        drop(sampled);
        let _ = state.tx.send(WsMessage::Resources(resources));

        counters.proc += 1;
        if counters.proc % 2 == 0 {
            let mut prev_cpu = state.prev_proc_cpu.lock().await;
            let procs = get_processes(&sys, &mut prev_cpu, sampled_at);
            drop(prev_cpu);
            let _ = state.tx.send(WsMessage::Processes(procs));
        }

        counters.net += 1;
        if counters.net % 2 == 0 {
            let mut prev_iface = state.prev_iface.lock().await;
            let _ = state.tx.send(WsMessage::Network(get_network(
                &mut networks,
                &mut prev_iface,
                &sys,
            )));
        }

        counters.port += 1;
        if counters.port % 3 == 0 {
            let _ = state.tx.send(WsMessage::Ports(get_ports(&sys)));
        }

        counters.sensors += 1;
        if counters.sensors % 3 == 0 {
            let _ = state
                .tx
                .send(WsMessage::Sensors(get_sensors(&mut components)));
        }

        counters.disks += 1;
        if counters.disks % 6 == 0 {
            let mut prev_disk = state.prev_disk.lock().await;
            let _ = state
                .tx
                .send(WsMessage::Disks(get_disks(&disks, &mut prev_disk)));
        }

        counters.svc += 1;
        if counters.svc % 6 == 0 {
            let _ = state.tx.send(WsMessage::Services(get_services()));
        }

        counters.apps += 1;
        if counters.apps % 2 == 0 {
            let mut prev_cpu = state.prev_proc_cpu.lock().await;
            let apps = get_apps(&sys, &mut prev_cpu, sampled_at);
            drop(prev_cpu);
            let _ = state.tx.send(WsMessage::Apps(apps));
        }

        counters.battery += 1;
        if counters.battery % 6 == 0 {
            let _ = state.tx.send(WsMessage::Battery(get_battery()));
        }
    }
}

// ==================== Terminal (persistent PTY over WebSocket) ====================

const MAX_TERMINAL_SESSIONS: usize = 8;
const TERMINAL_BUFFER_LIMIT: usize = 1024 * 1024;
const TERMINAL_EVENT_CAPACITY: usize = 512;

#[derive(Default)]
struct TerminalRegistry {
    sessions: HashMap<String, Arc<TerminalSession>>,
}

struct TerminalBuffer {
    bytes: VecDeque<u8>,
    total: u64,
}

impl TerminalBuffer {
    fn new() -> Self {
        Self {
            bytes: VecDeque::new(),
            total: 0,
        }
    }

    fn start(&self) -> u64 {
        self.total - self.bytes.len() as u64
    }

    fn append(&mut self, chunk: &[u8]) -> u64 {
        let offset = self.total;
        self.total += chunk.len() as u64;
        self.bytes.extend(chunk.iter().copied());
        if self.bytes.len() > TERMINAL_BUFFER_LIMIT {
            let overflow = self.bytes.len() - TERMINAL_BUFFER_LIMIT;
            self.bytes.drain(..overflow);
        }
        offset
    }

    fn slice_from(&self, offset: u64) -> (u64, Vec<u8>) {
        let start = self.start();
        let from = offset.clamp(start, self.total);
        let skip = (from - start) as usize;
        let bytes = self.bytes.iter().skip(skip).copied().collect();
        (from, bytes)
    }
}

#[derive(Clone)]
enum TerminalEvent {
    Output { offset: u64, bytes: Arc<[u8]> },
    Exit(String),
}

enum TerminalCommand {
    Input(TerminalInput),
    Close,
}

struct TerminalSession {
    id: String,
    created_at: u64,
    input_tx: std::sync::mpsc::Sender<TerminalCommand>,
    killer: std::sync::Mutex<Box<dyn ChildKiller + Send + Sync>>,
    output: std::sync::Mutex<TerminalBuffer>,
    events: broadcast::Sender<TerminalEvent>,
    exit_status: std::sync::Mutex<Option<String>>,
}

impl TerminalSession {
    fn send_input(&self, input: TerminalInput) -> bool {
        self.input_tx.send(TerminalCommand::Input(input)).is_ok()
    }

    /// End the shell and foreground jobs: SIGHUP the login shell, then close
    /// the PTY master (drop it in the writer thread) so the kernel hangs up
    /// the controlling terminal and foreground process group.
    fn terminate(&self) {
        let mut killer = self
            .killer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = killer.kill();
        let _ = self.input_tx.send(TerminalCommand::Close);
    }
}

/// Browsers always send an Origin header on WebSocket upgrades. Requiring it
/// to match the request Host blocks cross-site WebSocket hijacking (a random
/// website opening ws://127.0.0.1:8080/ws/terminal), while non-browser clients
/// such as websocat (no Origin header) keep working on the trusted network.
fn terminal_origin_ok(headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return true;
    };
    if origin == "null" {
        return false;
    }
    let Some((_, rest)) = origin.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    !authority.is_empty() && authority.eq_ignore_ascii_case(host)
}

fn terminal_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.trim().is_empty() && std::path::Path::new(shell).is_file())
        .unwrap_or_else(|| "/bin/bash".to_string())
}

struct TerminalSpawn {
    master: Box<dyn MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

fn spawn_terminal(cols: u16, rows: u16) -> anyhow::Result<TerminalSpawn> {
    let shell = terminal_shell();
    let PtyPair { slave, master } = native_pty_system().openpty(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    let mut command = CommandBuilder::new(&shell);
    command.arg("-l");
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            command.cwd(home);
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("TERM_PROGRAM", "laptop-dashboard");
    command.env("SHELL", &shell);
    if std::env::var_os("LANG").is_none() {
        command.env("LANG", "C.UTF-8");
    }

    let child = slave.spawn_command(command)?;
    let killer = child.clone_killer();
    drop(slave);

    let reader = master.try_clone_reader()?;
    let writer = master.take_writer()?;
    Ok(TerminalSpawn {
        master,
        reader,
        writer,
        child,
        killer,
    })
}

fn spawn_terminal_session(
    registry: Arc<Mutex<TerminalRegistry>>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> anyhow::Result<Arc<TerminalSession>> {
    let TerminalSpawn {
        master,
        reader,
        writer,
        mut child,
        killer,
    } = spawn_terminal(cols, rows)?;

    let (input_tx, in_rx) = std::sync::mpsc::channel::<TerminalCommand>();
    let (events_tx, _) = broadcast::channel::<TerminalEvent>(TERMINAL_EVENT_CAPACITY);
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let session = Arc::new(TerminalSession {
        id: session_id.clone(),
        created_at,
        input_tx,
        killer: std::sync::Mutex::new(killer),
        output: std::sync::Mutex::new(TerminalBuffer::new()),
        events: events_tx,
        exit_status: std::sync::Mutex::new(None),
    });

    let writer_handle = std::thread::Builder::new()
        .name("terminal-writer".into())
        .spawn(move || {
            // Owning master + writer keeps resize/input serialized. Dropping
            // them on Close or session teardown closes the PTY and hangs up
            // the shell's controlling terminal (including foreground jobs).
            let master = master;
            let mut writer = writer;
            while let Ok(command) = in_rx.recv() {
                match command {
                    TerminalCommand::Close => break,
                    TerminalCommand::Input(TerminalInput::Data(bytes)) => {
                        if writer.write_all(&bytes).is_err() {
                            break;
                        }
                        let _ = writer.flush();
                    }
                    TerminalCommand::Input(TerminalInput::Resize { cols, rows }) => {
                        let _ = master.resize(PtySize {
                            rows,
                            cols,
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                }
            }
        });

    if let Err(err) = writer_handle {
        session.terminate();
        let _ = child.wait();
        return Err(anyhow::anyhow!("failed to start terminal writer: {err}"));
    }

    let runtime = tokio::runtime::Handle::current();
    let reader_session = session.clone();
    let reader_registry = registry;
    let reader_id = session_id;
    let reader_handle = std::thread::Builder::new()
        .name("terminal-reader".into())
        .spawn(move || {
            let mut reader = reader;
            let mut buffer = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        let chunk = &buffer[..n];
                        let offset = {
                            let mut output = reader_session
                                .output
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            output.append(chunk)
                        };
                        let bytes: Arc<[u8]> = Arc::from(chunk);
                        let _ = reader_session
                            .events
                            .send(TerminalEvent::Output { offset, bytes });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let status = match child.wait() {
                Ok(status) => status.to_string(),
                Err(err) => format!("wait failed: {err}"),
            };
            {
                let mut exit = reader_session
                    .exit_status
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *exit = Some(status.clone());
            }
            let _ = reader_session.events.send(TerminalEvent::Exit(status));
            let cleanup_session = reader_session;
            runtime.spawn(async move {
                let mut registry = reader_registry.lock().await;
                let remove = registry
                    .sessions
                    .get(&reader_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &cleanup_session));
                if remove {
                    registry.sessions.remove(&reader_id);
                }
            });
        });

    if let Err(err) = reader_handle {
        session.terminate();
        return Err(anyhow::anyhow!("failed to start terminal reader: {err}"));
    }

    Ok(session)
}

#[derive(Debug, Deserialize, Default)]
struct TerminalQuery {
    cols: Option<u16>,
    rows: Option<u16>,
    id: Option<String>,
    after: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
enum TerminalInput {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

fn clamp_terminal_cols(cols: u16) -> u16 {
    cols.clamp(20, 400)
}

fn clamp_terminal_rows(rows: u16) -> u16 {
    rows.clamp(5, 200)
}

/// Binary client frame: tag byte `i` + UTF-8 input bytes, or tag byte `r` +
/// big-endian u16 cols + big-endian u16 rows.
fn parse_terminal_frame(data: &[u8]) -> Option<TerminalInput> {
    match *data.first()? {
        b'i' => Some(TerminalInput::Data(data[1..].to_vec())),
        b'r' if data.len() >= 5 => Some(TerminalInput::Resize {
            cols: clamp_terminal_cols(u16::from_be_bytes([data[1], data[2]])),
            rows: clamp_terminal_rows(u16::from_be_bytes([data[3], data[4]])),
        }),
        _ => None,
    }
}

fn parse_terminal_control(text: &str) -> Option<TerminalInput> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    match value.get("type")?.as_str()? {
        "resize" => {
            let cols = value.get("cols")?.as_u64()? as u16;
            let rows = value.get("rows")?.as_u64()? as u16;
            Some(TerminalInput::Resize {
                cols: clamp_terminal_cols(cols),
                rows: clamp_terminal_rows(rows),
            })
        }
        "input" => Some(TerminalInput::Data(
            value.get("data")?.as_str()?.as_bytes().to_vec(),
        )),
        _ => None,
    }
}

async fn ws_terminal_handler(
    State(state): State<Arc<AppState>>,
    ws: WebSocketUpgrade,
    Query(query): Query<TerminalQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !terminal_origin_ok(&headers) {
        return (
            StatusCode::FORBIDDEN,
            "Cross-origin terminal connection rejected",
        )
            .into_response();
    }
    let cols = clamp_terminal_cols(query.cols.unwrap_or(80));
    let rows = clamp_terminal_rows(query.rows.unwrap_or(24));

    let session = if let Some(id) = query.id.as_deref().filter(|id| !id.is_empty()) {
        let registry = state.terminals.lock().await;
        match registry.sessions.get(id).cloned() {
            Some(session) => session,
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    "Terminal session not found or already exited",
                )
                    .into_response();
            }
        }
    } else {
        let mut registry = state.terminals.lock().await;
        if registry.sessions.len() >= MAX_TERMINAL_SESSIONS {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "Too many terminal sessions",
            )
                .into_response();
        }
        let id = Uuid::new_v4().to_string();
        match spawn_terminal_session(state.terminals.clone(), id.clone(), cols, rows) {
            Ok(session) => {
                registry.sessions.insert(id, session.clone());
                session
            }
            Err(err) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed to start terminal: {err}"),
                )
                    .into_response();
            }
        }
    };

    // A client can request output after the last byte offset it received so a
    // reconnect resumes without duplicating replay bytes. Omitting `after`
    // replays the retained scrollback (used when restoring a session on a new
    // page load).
    ws.on_upgrade(move |socket| handle_terminal_socket(socket, session, query.after))
}

async fn handle_terminal_socket(
    mut socket: WebSocket,
    session: Arc<TerminalSession>,
    after: Option<u64>,
) {
    let mut events = session.events.subscribe();
    let (start_offset, snapshot) = {
        let output = session
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let buffer_start = output.start();
        let from = match after {
            Some(offset) if offset >= buffer_start && offset <= output.total => offset,
            _ => buffer_start,
        };
        output.slice_from(from)
    };
    let mut next_offset = start_offset + snapshot.len() as u64;

    let attached = serde_json::json!({
        "type": "attached",
        "id": session.id,
        "offset": start_offset,
    })
    .to_string();
    if socket.send(Message::Text(attached.into())).await.is_err() {
        return;
    }
    if !snapshot.is_empty() && socket.send(Message::Binary(snapshot.into())).await.is_err() {
        return;
    }
    let exited = session
        .exit_status
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if let Some(status) = exited {
        let payload = serde_json::json!({ "type": "exit", "status": status }).to_string();
        let _ = socket.send(Message::Text(payload.into())).await;
        let _ = socket.send(Message::Close(None)).await;
        return;
    }

    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            event = events.recv() => {
                match event {
                    Ok(TerminalEvent::Output { offset, bytes }) => {
                        let end = offset + bytes.len() as u64;
                        if end <= next_offset {
                            continue;
                        }
                        if offset > next_offset {
                            let (from, missing) = {
                                let output = session
                                    .output
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                output.slice_from(next_offset)
                            };
                            if !missing.is_empty() {
                                let missing_end = from + missing.len() as u64;
                                if sink.send(Message::Binary(missing.into())).await.is_err() {
                                    break;
                                }
                                next_offset = missing_end;
                            }
                        }
                        if end > next_offset {
                            let skip = next_offset.saturating_sub(offset) as usize;
                            if skip < bytes.len() {
                                let slice = bytes[skip..].to_vec();
                                if sink.send(Message::Binary(slice.into())).await.is_err() {
                                    break;
                                }
                                next_offset = end;
                            }
                        }
                    }
                    Ok(TerminalEvent::Exit(status)) => {
                        let payload = serde_json::json!({ "type": "exit", "status": status }).to_string();
                        let _ = sink.send(Message::Text(payload.into())).await;
                        let _ = sink.send(Message::Close(None)).await;
                        break;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let (from, missing) = {
                            let output = session
                                .output
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            output.slice_from(next_offset)
                        };
                        if !missing.is_empty() {
                            let end = from + missing.len() as u64;
                            if sink.send(Message::Binary(missing.into())).await.is_err() {
                                break;
                            }
                            next_offset = end;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        if let Some(input) = parse_terminal_frame(&data) {
                            if !session.send_input(input) {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Some(input) = parse_terminal_control(&text) {
                            if !session.send_input(input) {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
    // Detaching never kills the PTY: the shell keeps running in the background
    // and output continues to be buffered until a client attaches again.
}

#[derive(Debug, Serialize)]
struct TerminalSessionInfo {
    id: String,
    created_at: u64,
}

async fn api_terminal_sessions(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let registry = state.terminals.lock().await;
    let mut sessions: Vec<TerminalSessionInfo> = registry
        .sessions
        .values()
        .map(|session| TerminalSessionInfo {
            id: session.id.clone(),
            created_at: session.created_at,
        })
        .collect();
    drop(registry);
    sessions.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    axum::Json(serde_json::json!({ "sessions": sessions }))
}

#[derive(Debug, Deserialize)]
struct TerminalCloseRequest {
    id: String,
}

async fn api_terminal_close(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    axum::Json(request): axum::Json<TerminalCloseRequest>,
) -> impl IntoResponse {
    if !csrf_ok(&headers) {
        return axum::Json(ControlResponse {
            success: false,
            message: "Missing required header (X-Requested-With or X-CSRF-Token)".into(),
        });
    }
    let id = request.id.trim();
    if id.is_empty()
        || id.len() > 64
        || !id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return axum::Json(ControlResponse {
            success: false,
            message: "Invalid terminal session id".into(),
        });
    }
    let removed = {
        let mut registry = state.terminals.lock().await;
        registry.sessions.remove(id)
    };
    if let Some(session) = removed {
        session.terminate();
        axum::Json(ControlResponse {
            success: true,
            message: format!("Closed terminal {}", session.id),
        })
    } else {
        axum::Json(ControlResponse {
            success: true,
            message: "Terminal already closed".into(),
        })
    }
}

// ==================== Portal (tunnel hub) ====================
//
// Portal turns local services into self-managing public tunnels. Config,
// events, and traffic samples live in SQLite
// (~/.local/share/laptop-dashboard/portal.db). Provider processes are spawned
// directly by the supervisor task (never through a shell), health-checked,
// restarted with exponential backoff, auto-stopped when their target service
// stops, and deleted when they expire.

const PORTAL_MAX_TUNNELS: usize = 16;
const PORTAL_PROVIDERS: &[&str] = &["ngrok", "cloudflare", "localhost.run", "bore"];
const PORTAL_AUTH_TYPES: &[&str] = &["none", "basic", "oauth", "ip"];
const PORTAL_OAUTH_PROVIDERS: &[&str] = &[
    "google",
    "github",
    "microsoft",
    "facebook",
    "gitlab",
    "linkedin",
    "twitch",
    "amazon",
];
const PORTAL_BACKOFF_SECS: &[u64] = &[5, 10, 30, 60, 300];
const PORTAL_HEALTH_FAIL_THRESHOLD: u32 = 3;
const PORTAL_STATS_RETENTION_DAYS: u64 = 30;
const PORTAL_ALERT_DEDUPE_SECS: u64 = 600;
const PORTAL_MAX_ROUTES: usize = 16;
const PORTAL_TICK: Duration = Duration::from_secs(1);
const PORTAL_HEALTH_EVERY: Duration = Duration::from_secs(15);
const PORTAL_STATS_EVERY: Duration = Duration::from_secs(60);
const PORTAL_MAX_EXPIRY_MINUTES: u64 = 43_200;

fn portal_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn portal_data_dir() -> PathBuf {
    portal_home().join(".local/share/laptop-dashboard")
}

fn portal_config_dir() -> PathBuf {
    portal_home().join(".config/portal")
}

fn portal_db_path() -> PathBuf {
    portal_data_dir().join("portal.db")
}

fn portal_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn valid_portal_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.ends_with('-')
}

fn valid_portal_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct PortalRoute {
    path_prefix: String,
    port: u16,
    #[serde(default)]
    strip_prefix: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortalTunnel {
    id: String,
    name: String,
    provider: String,
    local_port: u16,
    target_service: Option<String>,
    subdomain: Option<String>,
    custom_domain: Option<String>,
    auth_type: String,
    auth_config: serde_json::Value,
    routes: Vec<PortalRoute>,
    scheme: String,
    auto_start: bool,
    created_at: u64,
    updated_at: u64,
    expires_at: Option<u64>,
}

/// Input accepted by create/update endpoints. Missing fields are left as-is on
/// update and defaulted on create.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
struct PortalTunnelInput {
    name: Option<String>,
    provider: Option<String>,
    local_port: Option<u16>,
    target_service: Option<String>,
    subdomain: Option<String>,
    custom_domain: Option<String>,
    auth_type: Option<String>,
    auth_config: Option<serde_json::Value>,
    routes: Option<Vec<PortalRoute>>,
    scheme: Option<String>,
    auto_start: Option<bool>,
    expires_in_minutes: Option<u64>,
    expires_at: Option<u64>,
    clear_expiry: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TunnelView {
    id: String,
    name: String,
    provider: String,
    local_port: u16,
    target_service: Option<String>,
    target_service_name: Option<String>,
    subdomain: Option<String>,
    custom_domain: Option<String>,
    auth_type: String,
    auth_summary: String,
    auth_config: serde_json::Value,
    routes: Vec<PortalRoute>,
    scheme: String,
    auto_start: bool,
    created_at: u64,
    updated_at: u64,
    expires_at: Option<u64>,
    status: String,
    public_url: Option<String>,
    inspector_url: Option<String>,
    pid: Option<u32>,
    restarts: u32,
    consecutive_failures: u32,
    health: String,
    health_latency_ms: Option<u64>,
    health_fails: u32,
    last_error: Option<String>,
    last_log: Option<String>,
    started_at: Option<u64>,
    requests_total: u64,
    requests_per_min: f64,
    bytes_in: u64,
    bytes_out: u64,
    errors: u64,
    latency_p50_ms: Option<f64>,
    last_request_at: Option<u64>,
    ingress_port: Option<u16>,
    proxy_active: bool,
    native_auth: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StatsPoint {
    sampled_at: u64,
    requests: u64,
    bytes_in: u64,
    bytes_out: u64,
    errors: u64,
    latency_p50_ms: f64,
    requests_per_min: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TunnelEvent {
    id: i64,
    tunnel_id: String,
    event: String,
    message: String,
    at: u64,
}

struct PortalStore {
    conn: Connection,
}

fn portal_migrate(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tunnels (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            provider TEXT NOT NULL,
            local_port INTEGER NOT NULL,
            target_service TEXT,
            subdomain TEXT,
            custom_domain TEXT,
            auth_type TEXT NOT NULL DEFAULT 'none',
            auth_config TEXT NOT NULL DEFAULT '{}',
            routes TEXT NOT NULL DEFAULT '[]',
            scheme TEXT NOT NULL DEFAULT 'http',
            auto_start INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            expires_at INTEGER
        );
        CREATE TABLE IF NOT EXISTS tunnel_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tunnel_id TEXT NOT NULL,
            event TEXT NOT NULL,
            message TEXT NOT NULL,
            at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS tunnel_stats (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tunnel_id TEXT NOT NULL,
            requests INTEGER NOT NULL DEFAULT 0,
            bytes_in INTEGER NOT NULL DEFAULT 0,
            bytes_out INTEGER NOT NULL DEFAULT 0,
            errors INTEGER NOT NULL DEFAULT 0,
            latency_p50_ms REAL NOT NULL DEFAULT 0,
            requests_per_min REAL NOT NULL DEFAULT 0,
            sampled_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_tunnel_events_tunnel ON tunnel_events(tunnel_id, at DESC);
        CREATE INDEX IF NOT EXISTS idx_tunnel_stats_tunnel ON tunnel_stats(tunnel_id, sampled_at DESC);",
    )
    .context("failed to create portal schema")?;
    Ok(())
}

fn portal_row_to_tunnel(row: &rusqlite::Row<'_>) -> rusqlite::Result<PortalTunnel> {
    let auth_raw: String = row.get(8)?;
    let routes_raw: String = row.get(9)?;
    Ok(PortalTunnel {
        id: row.get(0)?,
        name: row.get(1)?,
        provider: row.get(2)?,
        local_port: row.get::<_, i64>(3)? as u16,
        target_service: row.get(4)?,
        subdomain: row.get(5)?,
        custom_domain: row.get(6)?,
        auth_type: row.get(7)?,
        auth_config: serde_json::from_str(&auth_raw).unwrap_or_else(|_| serde_json::json!({})),
        routes: serde_json::from_str(&routes_raw).unwrap_or_default(),
        scheme: row.get(10)?,
        auto_start: row.get::<_, i64>(11)? != 0,
        created_at: row.get::<_, i64>(12)? as u64,
        updated_at: row.get::<_, i64>(13)? as u64,
        expires_at: row.get::<_, Option<i64>>(14)?.map(|v| v as u64),
    })
}

fn portal_list_tunnels(conn: &Connection) -> anyhow::Result<Vec<PortalTunnel>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, provider, local_port, target_service, subdomain, custom_domain,
                auth_type, auth_config, routes, scheme, auto_start, created_at, updated_at,
                expires_at
         FROM tunnels ORDER BY created_at ASC, name ASC",
    )?;
    let rows = stmt.query_map([], portal_row_to_tunnel)?;
    let mut tunnels = Vec::new();
    for row in rows {
        tunnels.push(row?);
    }
    Ok(tunnels)
}

fn portal_get_tunnel(conn: &Connection, id: &str) -> anyhow::Result<Option<PortalTunnel>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, provider, local_port, target_service, subdomain, custom_domain,
                auth_type, auth_config, routes, scheme, auto_start, created_at, updated_at,
                expires_at
         FROM tunnels WHERE id = ?1",
    )?;
    let mut rows = stmt.query_map([id], portal_row_to_tunnel)?;
    match rows.next() {
        Some(row) => Ok(Some(row?)),
        None => Ok(None),
    }
}

fn portal_insert_tunnel(conn: &Connection, tunnel: &PortalTunnel) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO tunnels (id, name, provider, local_port, target_service, subdomain,
            custom_domain, auth_type, auth_config, routes, scheme, auto_start, created_at,
            updated_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            tunnel.id,
            tunnel.name,
            tunnel.provider,
            tunnel.local_port as i64,
            tunnel.target_service,
            tunnel.subdomain,
            tunnel.custom_domain,
            tunnel.auth_type,
            tunnel.auth_config.to_string(),
            serde_json::to_string(&tunnel.routes)?,
            tunnel.scheme,
            tunnel.auto_start as i64,
            tunnel.created_at as i64,
            tunnel.updated_at as i64,
            tunnel.expires_at.map(|v| v as i64),
        ],
    )?;
    Ok(())
}

fn portal_update_tunnel_row(conn: &Connection, tunnel: &PortalTunnel) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE tunnels SET name = ?2, provider = ?3, local_port = ?4, target_service = ?5,
            subdomain = ?6, custom_domain = ?7, auth_type = ?8, auth_config = ?9, routes = ?10,
            scheme = ?11, auto_start = ?12, updated_at = ?13, expires_at = ?14
         WHERE id = ?1",
        params![
            tunnel.id,
            tunnel.name,
            tunnel.provider,
            tunnel.local_port as i64,
            tunnel.target_service,
            tunnel.subdomain,
            tunnel.custom_domain,
            tunnel.auth_type,
            tunnel.auth_config.to_string(),
            serde_json::to_string(&tunnel.routes)?,
            tunnel.scheme,
            tunnel.auto_start as i64,
            tunnel.updated_at as i64,
            tunnel.expires_at.map(|v| v as i64),
        ],
    )?;
    Ok(())
}

fn portal_delete_tunnel_row(conn: &Connection, id: &str) -> anyhow::Result<()> {
    conn.execute("DELETE FROM tunnels WHERE id = ?1", [id])?;
    Ok(())
}

fn portal_record_event(
    conn: &Connection,
    tunnel_id: &str,
    event: &str,
    message: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO tunnel_events (tunnel_id, event, message, at) VALUES (?1, ?2, ?3, ?4)",
        params![tunnel_id, event, message, portal_now_secs() as i64],
    )?;
    // Keep the event log bounded per tunnel.
    conn.execute(
        "DELETE FROM tunnel_events WHERE tunnel_id = ?1 AND id NOT IN (
            SELECT id FROM tunnel_events WHERE tunnel_id = ?1 ORDER BY id DESC LIMIT 500
         )",
        [tunnel_id],
    )?;
    Ok(())
}

fn portal_list_events(
    conn: &Connection,
    tunnel_id: &str,
    limit: u32,
) -> anyhow::Result<Vec<TunnelEvent>> {
    let mut stmt = conn.prepare(
        "SELECT id, tunnel_id, event, message, at FROM tunnel_events
         WHERE tunnel_id = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![tunnel_id, limit as i64], |row| {
        Ok(TunnelEvent {
            id: row.get(0)?,
            tunnel_id: row.get(1)?,
            event: row.get(2)?,
            message: row.get(3)?,
            at: row.get::<_, i64>(4)? as u64,
        })
    })?;
    let mut events = Vec::new();
    for row in rows {
        events.push(row?);
    }
    Ok(events)
}

#[allow(clippy::too_many_arguments)]
fn portal_record_stats(
    conn: &Connection,
    tunnel_id: &str,
    requests: u64,
    bytes_in: u64,
    bytes_out: u64,
    errors: u64,
    latency_p50_ms: f64,
    requests_per_min: f64,
    sampled_at: u64,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO tunnel_stats (tunnel_id, requests, bytes_in, bytes_out, errors,
            latency_p50_ms, requests_per_min, sampled_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            tunnel_id,
            requests as i64,
            bytes_in as i64,
            bytes_out as i64,
            errors as i64,
            latency_p50_ms,
            requests_per_min,
            sampled_at as i64,
        ],
    )?;
    Ok(())
}

fn portal_list_stats(
    conn: &Connection,
    tunnel_id: &str,
    hours: u64,
) -> anyhow::Result<Vec<StatsPoint>> {
    let since = portal_now_secs().saturating_sub(hours.saturating_mul(3600)) as i64;
    let mut stmt = conn.prepare(
        "SELECT sampled_at, requests, bytes_in, bytes_out, errors, latency_p50_ms,
                requests_per_min
         FROM tunnel_stats WHERE tunnel_id = ?1 AND sampled_at >= ?2
         ORDER BY sampled_at ASC LIMIT 5000",
    )?;
    let rows = stmt.query_map(params![tunnel_id, since], |row| {
        Ok(StatsPoint {
            sampled_at: row.get::<_, i64>(0)? as u64,
            requests: row.get::<_, i64>(1)? as u64,
            bytes_in: row.get::<_, i64>(2)? as u64,
            bytes_out: row.get::<_, i64>(3)? as u64,
            errors: row.get::<_, i64>(4)? as u64,
            latency_p50_ms: row.get(5)?,
            requests_per_min: row.get(6)?,
        })
    })?;
    let mut stats = Vec::new();
    for row in rows {
        stats.push(row?);
    }
    Ok(stats)
}

fn portal_prune_stats(conn: &Connection) -> anyhow::Result<usize> {
    let cutoff = portal_now_secs().saturating_sub(PORTAL_STATS_RETENTION_DAYS * 86_400) as i64;
    Ok(conn.execute("DELETE FROM tunnel_stats WHERE sampled_at < ?1", [cutoff])?)
}

impl PortalStore {
    fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open portal database {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(2))?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        portal_migrate(&conn)?;
        Ok(Self { conn })
    }

    #[cfg(test)]
    fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        portal_migrate(&conn)?;
        Ok(Self { conn })
    }
}

/// Read `KEY=VALUE` lines from an env file, tolerating comments/quotes.
fn portal_parse_env_file(path: &Path) -> HashMap<String, String> {
    let mut values = HashMap::new();
    let Ok(contents) = std::fs::read_to_string(path) else {
        return values;
    };
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        values.insert(key.trim().to_string(), value);
    }
    values
}

fn portal_env_value(key: &str, files: &[PathBuf]) -> Option<String> {
    if let Ok(value) = std::env::var(key) {
        if !value.trim().is_empty() {
            return Some(value.trim().to_string());
        }
    }
    for file in files {
        if let Some(value) = portal_parse_env_file(file).get(key) {
            if !value.is_empty() {
                return Some(value.clone());
            }
        }
    }
    None
}

fn portal_ngrok_token() -> Option<String> {
    portal_env_value(
        "NGROK_AUTHTOKEN",
        &[
            portal_config_dir().join("ngrok.env"),
            portal_home().join(".config/asf-erp/ngrok.env"),
        ],
    )
}

fn portal_telegram_creds() -> Option<(String, String)> {
    let files = [portal_config_dir().join("telegram.env")];
    let token = portal_env_value("PORTAL_TELEGRAM_BOT_TOKEN", &files)?;
    let chat = portal_env_value("PORTAL_TELEGRAM_CHAT_ID", &files)?;
    Some((token, chat))
}

fn portal_write_secret_file(path: &Path, contents: &str) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, contents)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// One-time migration: copy the legacy ngrok token to Portal's own config and
/// seed an `erp` tunnel when the database is still empty.
fn portal_seed_legacy(store: &mut PortalStore) -> anyhow::Result<()> {
    let legacy_env = portal_home().join(".config/asf-erp/ngrok.env");
    if !legacy_env.exists() {
        return Ok(());
    }
    let portal_env = portal_config_dir().join("ngrok.env");
    if !portal_env.exists() {
        if let Ok(contents) = std::fs::read_to_string(&legacy_env) {
            portal_write_secret_file(&portal_env, &contents)?;
        }
    }
    let existing = portal_list_tunnels(&store.conn)?;
    if !existing.is_empty() {
        return Ok(());
    }
    let now = portal_now_secs();
    let tunnel = PortalTunnel {
        id: "erp".into(),
        name: "erp".into(),
        provider: "ngrok".into(),
        local_port: 5000,
        target_service: Some("asf-erp".into()),
        subdomain: None,
        custom_domain: None,
        auth_type: "none".into(),
        auth_config: serde_json::json!({}),
        routes: Vec::new(),
        scheme: "http".into(),
        auto_start: true,
        created_at: now,
        updated_at: now,
        expires_at: None,
    };
    portal_insert_tunnel(&store.conn, &tunnel)?;
    portal_record_event(
        &store.conn,
        "erp",
        "migrated",
        "Seeded from legacy asf-erp-ngrok.service configuration",
    )?;
    Ok(())
}

// ---------- Auth, CIDR, base64 helpers ----------

fn portal_base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Some(output)
}

#[cfg(test)]
fn portal_base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn portal_constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

#[derive(Debug, Clone, PartialEq)]
enum PortalCidr {
    V4 { network: u32, mask: u32 },
    V6 { network: u128, mask: u128 },
}

fn portal_parse_cidr(text: &str) -> Option<PortalCidr> {
    let text = text.trim();
    let (addr_part, prefix_part) = match text.split_once('/') {
        Some((addr, prefix)) => (addr, Some(prefix)),
        None => (text, None),
    };
    let ip: IpAddr = addr_part.parse().ok()?;
    match ip {
        IpAddr::V4(v4) => {
            let prefix: u32 = match prefix_part {
                Some(p) => p.parse().ok()?,
                None => 32,
            };
            if prefix > 32 {
                return None;
            }
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            Some(PortalCidr::V4 {
                network: u32::from(v4) & mask,
                mask,
            })
        }
        IpAddr::V6(v6) => {
            let prefix: u32 = match prefix_part {
                Some(p) => p.parse().ok()?,
                None => 128,
            };
            if prefix > 128 {
                return None;
            }
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            Some(PortalCidr::V6 {
                network: u128::from(v6) & mask,
                mask,
            })
        }
    }
}

impl PortalCidr {
    fn contains(&self, ip: IpAddr) -> bool {
        match (self, ip) {
            (PortalCidr::V4 { network, mask }, IpAddr::V4(v4)) => {
                (u32::from(v4) & mask) == *network
            }
            (PortalCidr::V6 { network, mask }, IpAddr::V6(v6)) => {
                (u128::from(v6) & mask) == *network
            }
            _ => false,
        }
    }
}

fn portal_ip_allowed(ip: &str, allow: &[String], deny: &[String]) -> bool {
    let Ok(parsed) = ip.trim().parse::<IpAddr>() else {
        return false;
    };
    let allowed = allow
        .iter()
        .filter_map(|cidr| portal_parse_cidr(cidr))
        .any(|cidr| cidr.contains(parsed));
    let denied = deny
        .iter()
        .filter_map(|cidr| portal_parse_cidr(cidr))
        .any(|cidr| cidr.contains(parsed));
    allowed && !denied
}

fn portal_basic_authorized(headers: &HeaderMap, username: &str, password: &str) -> bool {
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(encoded) = value
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        .map(|(_, token)| token.trim())
    else {
        return false;
    };
    let Some(decoded) = portal_base64_decode(encoded) else {
        return false;
    };
    let Some((user, pass)) = String::from_utf8(decoded).ok().and_then(|s| {
        s.split_once(':')
            .map(|(user, pass)| (user.to_string(), pass.to_string()))
    }) else {
        return false;
    };
    portal_constant_time_eq(user.as_bytes(), username.as_bytes())
        & portal_constant_time_eq(pass.as_bytes(), password.as_bytes())
}

fn portal_native_auth(tunnel: &PortalTunnel) -> bool {
    tunnel.provider == "ngrok" && matches!(tunnel.auth_type.as_str(), "basic" | "oauth" | "ip")
}

/// Auth that must be enforced by the hub's built-in ingress proxy because the
/// provider has no native equivalent (or IP checks need trustworthy headers).
fn portal_hub_enforces_auth(tunnel: &PortalTunnel) -> bool {
    match tunnel.auth_type.as_str() {
        "basic" => tunnel.provider != "ngrok",
        "ip" => tunnel.provider == "cloudflare",
        _ => false,
    }
}

fn portal_needs_proxy(tunnel: &PortalTunnel) -> bool {
    !tunnel.routes.is_empty() || portal_hub_enforces_auth(tunnel)
}

fn portal_auth_summary(tunnel: &PortalTunnel) -> String {
    match tunnel.auth_type.as_str() {
        "basic" => {
            let user = tunnel
                .auth_config
                .get("username")
                .and_then(|v| v.as_str())
                .unwrap_or("admin");
            format!("Basic · {user}")
        }
        "oauth" => {
            let provider = tunnel
                .auth_config
                .get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("oauth");
            format!("OAuth · {provider}")
        }
        "ip" => {
            let count = tunnel
                .auth_config
                .get("allow")
                .and_then(|v| v.as_array())
                .map(Vec::len)
                .unwrap_or(0);
            format!(
                "IP allowlist · {count} CIDR{}",
                if count == 1 { "" } else { "s" }
            )
        }
        _ => "Public".into(),
    }
}

fn portal_string_list(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

// ---------- Validation / modelling ----------

fn portal_target_app(id: &str) -> Option<&'static AppDef> {
    APP_REGISTRY.iter().find(|app| app.id == id)
}

fn portal_build_tunnel(
    input: &PortalTunnelInput,
    existing: Option<&PortalTunnel>,
    now: u64,
) -> Result<PortalTunnel, String> {
    let provider = input
        .provider
        .clone()
        .or_else(|| existing.map(|t| t.provider.clone()))
        .unwrap_or_else(|| "cloudflare".into());
    if !PORTAL_PROVIDERS.contains(&provider.as_str()) {
        return Err(format!(
            "Unsupported provider '{}' (allowed: {})",
            provider,
            PORTAL_PROVIDERS.join(", ")
        ));
    }

    let target_service = match input.target_service.as_ref() {
        Some(value) => {
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        None => existing.and_then(|t| t.target_service.clone()),
    };
    if let Some(service) = &target_service {
        if portal_target_app(service).is_none() {
            return Err(format!("Unknown target_service '{service}'"));
        }
    }

    let derived_port = target_service
        .as_deref()
        .and_then(portal_target_app)
        .and_then(|app| app.port);
    let local_port = input
        .local_port
        .or_else(|| existing.map(|t| t.local_port))
        .or(derived_port)
        .ok_or_else(|| {
            "local_port is required (or pick a target_service with a known port)".to_string()
        })?;
    if local_port == 0 {
        return Err("local_port must be between 1 and 65535".into());
    }

    let raw_name = input
        .name
        .clone()
        .or_else(|| existing.map(|t| t.name.clone()))
        .or_else(|| target_service.clone())
        .unwrap_or_else(|| format!("port-{local_port}"));
    let name = raw_name.trim().to_ascii_lowercase();
    if !valid_portal_name(&name) {
        return Err("name must match [a-z0-9][a-z0-9-]{0,31} and not end with '-'".into());
    }
    let id = existing
        .map(|t| t.id.clone())
        .unwrap_or_else(|| name.clone());

    let normalize_optional_host =
        |value: Option<&String>, field: &str| -> Result<Option<String>, String> {
            match value {
                None => Ok(None),
                Some(raw) => {
                    let trimmed = raw
                        .trim()
                        .trim_start_matches("https://")
                        .trim_start_matches("http://")
                        .trim_end_matches('/')
                        .to_ascii_lowercase();
                    if trimmed.is_empty() {
                        Ok(None)
                    } else if !valid_portal_hostname(&trimmed) {
                        Err(format!("{field} must be a valid hostname"))
                    } else {
                        Ok(Some(trimmed))
                    }
                }
            }
        };
    let subdomain = match input.subdomain.as_ref() {
        Some(raw) if raw.trim().is_empty() => None,
        Some(raw) => {
            let normalized = raw.trim().to_ascii_lowercase();
            if normalized.contains('.') || !valid_portal_hostname(&normalized) {
                return Err("subdomain must be a single lowercase DNS label".into());
            }
            Some(normalized)
        }
        None => existing.and_then(|t| t.subdomain.clone()),
    };
    let custom_domain = match input.custom_domain.as_ref() {
        Some(raw) => normalize_optional_host(Some(raw), "custom_domain")?,
        None => existing.and_then(|t| t.custom_domain.clone()),
    };
    if custom_domain.is_some() && provider != "ngrok" {
        return Err("custom_domain is only supported by ngrok".into());
    }
    if subdomain.is_some() && provider != "localhost.run" {
        return Err("subdomain is only supported by localhost.run".into());
    }

    let auth_type = input
        .auth_type
        .clone()
        .or_else(|| existing.map(|t| t.auth_type.clone()))
        .unwrap_or_else(|| "none".into());
    if !PORTAL_AUTH_TYPES.contains(&auth_type.as_str()) {
        return Err(format!(
            "Unsupported auth_type '{}' (allowed: {})",
            auth_type,
            PORTAL_AUTH_TYPES.join(", ")
        ));
    }

    let old_config = existing
        .map(|t| t.auth_config.clone())
        .unwrap_or_else(|| serde_json::json!({}));
    let requested_config = input
        .auth_config
        .clone()
        .unwrap_or_else(|| old_config.clone());
    let config_str = |cfg: &serde_json::Value, key: &str| -> Option<String> {
        cfg.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let auth_config = match auth_type.as_str() {
        "none" => serde_json::json!({}),
        "basic" => {
            let username = config_str(&requested_config, "username")
                .or_else(|| config_str(&old_config, "username"))
                .unwrap_or_else(|| "admin".into());
            if username.len() > 64
                || !username
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
            {
                return Err("username must be 1-64 chars of [A-Za-z0-9._@-]".into());
            }
            let supplied_password = requested_config
                .get("password")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let password = if supplied_password.is_empty() {
                if existing.is_some_and(|t| t.auth_type == "basic") {
                    config_str(&old_config, "password").unwrap_or_default()
                } else {
                    String::new()
                }
            } else {
                supplied_password.to_string()
            };
            let min_password = if provider == "ngrok" { 8 } else { 4 };
            let password_len = password.chars().count();
            if password_len < min_password || password_len > 128 {
                return Err(format!(
                    "password must be {min_password}-128 characters for {provider}"
                ));
            }
            if password.chars().any(|c| c.is_control()) {
                return Err("password must not contain control characters".into());
            }
            serde_json::json!({ "username": username, "password": password })
        }
        "oauth" => {
            if provider != "ngrok" {
                return Err(
                    "OAuth is only enforced natively by ngrok; pick ngrok or use basic auth".into(),
                );
            }
            let oauth_provider = config_str(&requested_config, "provider")
                .or_else(|| {
                    (existing.is_some_and(|t| t.auth_type == "oauth"))
                        .then(|| config_str(&old_config, "provider"))
                        .flatten()
                })
                .ok_or_else(|| "OAuth provider is required".to_string())?;
            if !PORTAL_OAUTH_PROVIDERS.contains(&oauth_provider.as_str()) {
                return Err(format!(
                    "Unsupported OAuth provider '{}' (allowed: {})",
                    oauth_provider,
                    PORTAL_OAUTH_PROVIDERS.join(", ")
                ));
            }
            let old_same_oauth = existing.is_some_and(|t| t.auth_type == "oauth")
                && config_str(&old_config, "provider").as_deref() == Some(oauth_provider.as_str());
            let requested_client_id = config_str(&requested_config, "client_id");
            let requested_client_secret = config_str(&requested_config, "client_secret");
            let (client_id, client_secret) = if requested_client_id.is_none()
                && requested_client_secret.is_none()
                && old_same_oauth
            {
                // Neither field was supplied: preserve any existing custom OAuth app.
                (
                    config_str(&old_config, "client_id"),
                    config_str(&old_config, "client_secret"),
                )
            } else {
                let secret = if requested_client_secret.is_none()
                    && old_same_oauth
                    && config_str(&old_config, "client_id") == requested_client_id
                {
                    // Re-submitting the same client_id with a blank secret keeps the stored secret.
                    config_str(&old_config, "client_secret")
                } else {
                    requested_client_secret
                };
                (requested_client_id, secret)
            };
            if client_id.is_some() != client_secret.is_some() {
                return Err("client_id and client_secret must be provided together".into());
            }
            let mut cfg = serde_json::json!({ "provider": oauth_provider });
            if let (Some(id), Some(secret)) = (client_id, client_secret) {
                cfg["client_id"] = serde_json::Value::String(id);
                cfg["client_secret"] = serde_json::Value::String(secret);
            }
            cfg
        }
        "ip" => {
            if !matches!(provider.as_str(), "ngrok" | "cloudflare") {
                return Err(
                    "IP allowlisting is only supported with ngrok or cloudflare (trusted client-IP headers)".into(),
                );
            }
            let allow = portal_string_list(requested_config.get("allow"));
            let deny = portal_string_list(requested_config.get("deny"));
            if allow.is_empty() {
                return Err("IP allowlist requires at least one CIDR in auth_config.allow".into());
            }
            if allow.len() + deny.len() > 64 {
                return Err("Too many IP rules (max 64)".into());
            }
            if let Some(bad) = allow
                .iter()
                .chain(deny.iter())
                .find(|cidr| portal_parse_cidr(cidr).is_none())
            {
                return Err(format!("Invalid CIDR '{bad}'"));
            }
            let mut cfg = serde_json::json!({ "allow": allow });
            if !deny.is_empty() {
                cfg["deny"] = serde_json::json!(deny);
            }
            cfg
        }
        _ => unreachable!(),
    };

    let mut routes = match input.routes.as_ref() {
        Some(routes) => routes.clone(),
        None => existing.map(|t| t.routes.clone()).unwrap_or_default(),
    };
    if routes.len() > PORTAL_MAX_ROUTES {
        return Err(format!("Too many routes (max {PORTAL_MAX_ROUTES})"));
    }
    let mut seen_prefixes = HashSet::new();
    for route in &mut routes {
        let mut prefix = route.path_prefix.trim().to_string();
        if !prefix.starts_with('/') {
            return Err(format!("Route prefix '{prefix}' must start with '/'"));
        }
        if prefix.len() > 128
            || prefix
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#'))
            || prefix.split('/').any(|segment| segment == "..")
        {
            return Err(format!("Invalid route prefix '{prefix}'"));
        }
        while prefix.len() > 1 && prefix.ends_with('/') {
            prefix.pop();
        }
        if route.port == 0 {
            return Err("Route port must be 1-65535".into());
        }
        if !seen_prefixes.insert(prefix.clone()) {
            return Err(format!("Duplicate route prefix '{prefix}'"));
        }
        route.path_prefix = prefix;
    }

    let scheme = input
        .scheme
        .clone()
        .or_else(|| existing.map(|t| t.scheme.clone()))
        .unwrap_or_else(|| "http".into());
    if !matches!(scheme.as_str(), "http" | "https") {
        return Err("scheme must be http or https".into());
    }
    if scheme != "http" {
        return Err(
            "Local https upstreams are not supported yet; use scheme http (TLS terminates at the tunnel provider)"
                .into(),
        );
    }
    let auto_start = input
        .auto_start
        .or_else(|| existing.map(|t| t.auto_start))
        .unwrap_or(true);

    let expires_at = if input.clear_expiry == Some(true) {
        None
    } else if let Some(minutes) = input.expires_in_minutes {
        if minutes == 0 || minutes > PORTAL_MAX_EXPIRY_MINUTES {
            return Err(format!(
                "expires_in_minutes must be between 1 and {PORTAL_MAX_EXPIRY_MINUTES}"
            ));
        }
        Some(now.saturating_add(minutes.saturating_mul(60)))
    } else if let Some(ts) = input.expires_at {
        if ts <= now {
            return Err("expires_at must be in the future".into());
        }
        Some(ts)
    } else {
        existing.and_then(|t| t.expires_at)
    };

    Ok(PortalTunnel {
        id,
        name,
        provider,
        local_port,
        target_service,
        subdomain,
        custom_domain,
        auth_type,
        auth_config,
        routes,
        scheme,
        auto_start,
        created_at: existing.map(|t| t.created_at).unwrap_or(now),
        updated_at: now,
        expires_at,
    })
}

fn portal_redact_config(auth_type: &str, config: &serde_json::Value) -> serde_json::Value {
    let mut redacted = config.clone();
    match auth_type {
        "basic" => {
            if let Some(obj) = redacted.as_object_mut() {
                obj.remove("password");
            }
        }
        "oauth" => {
            if let Some(obj) = redacted.as_object_mut() {
                obj.remove("client_secret");
            }
        }
        _ => {}
    }
    redacted
}

// ---------- Provider engine ----------

#[derive(Debug, Clone, Serialize)]
struct ProviderInfo {
    id: String,
    name: String,
    installed: bool,
    ready: bool,
    install_hint: String,
    description: String,
    native_auth: Vec<String>,
    supports_subdomain: bool,
    supports_custom_domain: bool,
}

fn portal_find_binary(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    for fallback in ["/usr/local/bin", "/usr/bin", "/bin"] {
        let path = PathBuf::from(fallback);
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    }
    dirs.into_iter()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

fn portal_provider_installed(provider: &str) -> bool {
    match provider {
        "ngrok" => portal_find_binary("ngrok").is_some(),
        "cloudflare" => portal_find_binary("cloudflared").is_some(),
        "localhost.run" => portal_find_binary("ssh").is_some(),
        "bore" => portal_find_binary("bore").is_some(),
        _ => false,
    }
}

/// A provider is ready when its binary exists and, for ngrok, an authtoken is
/// configured. Used for auto-picking and UI warnings, not hard validation.
fn portal_provider_ready(provider: &str) -> bool {
    if !portal_provider_installed(provider) {
        return false;
    }
    match provider {
        "ngrok" => portal_ngrok_token().is_some(),
        _ => true,
    }
}

fn portal_provider_infos() -> Vec<ProviderInfo> {
    vec![
        ProviderInfo {
            id: "ngrok".into(),
            name: "ngrok".into(),
            installed: portal_provider_installed("ngrok"),
            ready: portal_provider_ready("ngrok"),
            install_hint: "Install the ngrok v3 agent and add NGROK_AUTHTOKEN to ~/.config/portal/ngrok.env".into(),
            description: "HTTPS endpoints with native basic auth, OAuth and IP restrictions; traffic inspector on :4040".into(),
            native_auth: vec!["basic".into(), "oauth".into(), "ip".into()],
            supports_subdomain: false,
            supports_custom_domain: true,
        },
        ProviderInfo {
            id: "cloudflare".into(),
            name: "Cloudflare Quick Tunnel".into(),
            installed: portal_provider_installed("cloudflare"),
            ready: portal_provider_ready("cloudflare"),
            install_hint: "curl -L -o /usr/local/bin/cloudflared https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64 && chmod +x /usr/local/bin/cloudflared".into(),
            description: "Free trycloudflare.com HTTPS URLs, no account required. Auth and multi-service routing enforced by the Portal ingress proxy.".into(),
            native_auth: vec![],
            supports_subdomain: false,
            supports_custom_domain: false,
        },
        ProviderInfo {
            id: "localhost.run".into(),
            name: "localhost.run".into(),
            installed: portal_provider_installed("localhost.run"),
            ready: portal_provider_ready("localhost.run"),
            install_hint: "Requires OpenSSH (ssh).".into(),
            description: "Free SSH reverse tunnel (lhr.life HTTPS URL), no install or account. Basic auth and routing enforced by the Portal ingress proxy.".into(),
            native_auth: vec![],
            supports_subdomain: true,
            supports_custom_domain: false,
        },
        ProviderInfo {
            id: "bore".into(),
            name: "bore".into(),
            installed: portal_provider_installed("bore"),
            ready: portal_provider_ready("bore"),
            install_hint: "curl -L https://github.com/ekzhang/bore/releases/latest/download/bore-v0.6.0-x86_64-unknown-linux-musl.tar.gz | tar xz -C /usr/local/bin bore".into(),
            description: "Minimal TCP tunnel to bore.pub (plain HTTP URL). Basic auth and routing enforced by the Portal ingress proxy.".into(),
            native_auth: vec![],
            supports_subdomain: false,
            supports_custom_domain: false,
        },
    ]
}

/// Build the ngrok Traffic Policy for native auth, if the tunnel uses any.
fn portal_ngrok_policy_json(tunnel: &PortalTunnel) -> Result<Option<serde_json::Value>, String> {
    if !portal_native_auth(tunnel) {
        return Ok(None);
    }
    let action = match tunnel.auth_type.as_str() {
        "basic" => {
            let username = tunnel
                .auth_config
                .get("username")
                .and_then(|v| v.as_str())
                .unwrap_or("admin");
            let password = tunnel
                .auth_config
                .get("password")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "basic auth password missing".to_string())?;
            serde_json::json!({
                "type": "basic-auth",
                "config": {
                    "realm": "Portal",
                    "credentials": [format!("{username}:{password}")],
                    "enforce": true
                }
            })
        }
        "oauth" => {
            let provider = tunnel
                .auth_config
                .get("provider")
                .and_then(|v| v.as_str())
                .unwrap_or("google");
            let mut config = serde_json::json!({ "provider": provider });
            if let (Some(id), Some(secret)) = (
                tunnel.auth_config.get("client_id").and_then(|v| v.as_str()),
                tunnel
                    .auth_config
                    .get("client_secret")
                    .and_then(|v| v.as_str()),
            ) {
                config["client_id"] = serde_json::Value::String(id.to_string());
                config["client_secret"] = serde_json::Value::String(secret.to_string());
            }
            serde_json::json!({ "type": "oauth", "config": config })
        }
        "ip" => {
            let allow = portal_string_list(tunnel.auth_config.get("allow"));
            let deny = portal_string_list(tunnel.auth_config.get("deny"));
            let mut config = serde_json::json!({ "enforce": true, "allow": allow });
            if !deny.is_empty() {
                config["deny"] = serde_json::json!(deny);
            }
            serde_json::json!({ "type": "restrict-ips", "config": config })
        }
        _ => return Ok(None),
    };
    Ok(Some(
        serde_json::json!({ "on_http_request": [{ "actions": [action] }] }),
    ))
}

/// Writes the ngrok Traffic Policy JSON for native auth and returns its path.
fn portal_write_ngrok_policy(tunnel: &PortalTunnel) -> Result<Option<PathBuf>, String> {
    let Some(policy) = portal_ngrok_policy_json(tunnel)? else {
        return Ok(None);
    };
    let dir = portal_data_dir().join("policies");
    std::fs::create_dir_all(&dir).map_err(|e| format!("failed to create policy dir: {e}"))?;
    let path = dir.join(format!("{}.json", tunnel.id));
    portal_write_secret_file(&path, &policy.to_string())
        .map_err(|e| format!("failed to write traffic policy: {e}"))?;
    Ok(Some(path))
}

/// Pure argument builder for each provider. Kept separate from process spawning
/// so the exact CLI flags can be unit tested without touching the network.
fn portal_provider_args(
    tunnel: &PortalTunnel,
    target_port: u16,
    ngrok_token: Option<&str>,
    ngrok_policy_path: Option<&Path>,
) -> Result<(String, Vec<String>), String> {
    let args: Vec<String> = match tunnel.provider.as_str() {
        "ngrok" => {
            let token = ngrok_token.ok_or_else(|| {
                "NGROK_AUTHTOKEN is not configured (~/.config/portal/ngrok.env)".to_string()
            })?;
            let mut args = vec![
                "http".into(),
                format!("http://127.0.0.1:{target_port}"),
                "--authtoken".into(),
                token.into(),
                "--log".into(),
                "stdout".into(),
                "--log-format".into(),
                "json".into(),
                "--log-level".into(),
                "info".into(),
            ];
            if let Some(domain) = tunnel.custom_domain.as_deref() {
                args.push("--url".into());
                args.push(format!("https://{domain}"));
            }
            if let Some(policy) = ngrok_policy_path {
                args.push("--traffic-policy-file".into());
                args.push(policy.to_string_lossy().into_owned());
            }
            args
        }
        "cloudflare" => vec![
            "tunnel".into(),
            "--no-autoupdate".into(),
            "--url".into(),
            format!("http://127.0.0.1:{target_port}"),
        ],
        "localhost.run" => {
            let forward = match tunnel.subdomain.as_deref() {
                Some(subdomain) => format!("{subdomain}:80:localhost:{target_port}"),
                None => format!("80:localhost:{target_port}"),
            };
            vec![
                "-T".into(),
                "-o".into(),
                "StrictHostKeyChecking=no".into(),
                "-o".into(),
                "UserKnownHostsFile=/dev/null".into(),
                "-o".into(),
                "LogLevel=ERROR".into(),
                "-o".into(),
                "BatchMode=yes".into(),
                "-o".into(),
                "ExitOnForwardFailure=yes".into(),
                "-o".into(),
                "ServerAliveInterval=30".into(),
                "-o".into(),
                "ServerAliveCountMax=3".into(),
                "-R".into(),
                forward,
                "nokey@localhost.run".into(),
            ]
        }
        "bore" => vec![
            "local".into(),
            target_port.to_string(),
            "--to".into(),
            "bore.pub".into(),
        ],
        other => return Err(format!("Unsupported provider '{other}'")),
    };
    let program = match tunnel.provider.as_str() {
        "ngrok" => "ngrok",
        "cloudflare" => "cloudflared",
        "localhost.run" => "ssh",
        "bore" => "bore",
        other => return Err(format!("Unsupported provider '{other}'")),
    };
    Ok((program.to_string(), args))
}

/// Build the provider command. `target_port` is either the local service port
/// or the hub ingress proxy port (when routes/auth need the proxy).
fn portal_provider_command(
    tunnel: &PortalTunnel,
    target_port: u16,
) -> Result<TokioCommand, String> {
    if tunnel.provider == "localhost.run" && !portal_provider_installed("localhost.run") {
        return Err("ssh is required for localhost.run".into());
    }
    let token = if tunnel.provider == "ngrok" {
        portal_ngrok_token()
    } else {
        None
    };
    let policy_path = portal_write_ngrok_policy(tunnel)?;
    let (program, args) = portal_provider_args(
        tunnel,
        target_port,
        token.as_deref(),
        policy_path.as_deref(),
    )?;
    let mut command = TokioCommand::new(program);
    command.args(args);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    Ok(command)
}

fn portal_extract_url(line: &str, tunnel: &PortalTunnel) -> Option<String> {
    match tunnel.provider.as_str() {
        "ngrok" => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                if let Some(url) = json.get("url").and_then(|v| v.as_str()) {
                    let url = url.trim_end_matches('/');
                    let host_matches = url.contains("ngrok")
                        || tunnel
                            .custom_domain
                            .as_deref()
                            .is_some_and(|domain| url.contains(domain));
                    if url.starts_with("https://") && host_matches {
                        return Some(url.to_string());
                    }
                }
            }
            None
        }
        "bore" => {
            let (_, after) = line.split_once("bore.pub:")?;
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                None
            } else {
                Some(format!("http://bore.pub:{digits}"))
            }
        }
        "cloudflare" => portal_scan_http_url(line, &[".trycloudflare.com"]),
        "localhost.run" => portal_scan_http_url(line, &[".lhr.life", ".localhost.run"]),
        _ => None,
    }
}

fn portal_scan_http_url(line: &str, hosts: &[&str]) -> Option<String> {
    let mut rest = line;
    while let Some(index) = rest.find("https://") {
        let candidate = &rest[index..];
        let end = candidate
            .find(|c: char| {
                c.is_whitespace()
                    || c.is_control()
                    || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | '\\')
            })
            .unwrap_or(candidate.len());
        let url = candidate[..end]
            .trim_end_matches(['.', ',', ';', ':'])
            .to_string();
        let host_part = url
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("");
        if hosts.iter().any(|needle| host_part.contains(needle)) {
            return Some(url);
        }
        rest = &candidate[8..];
    }
    None
}

fn portal_extract_log_error(line: &str, provider: &str) -> Option<String> {
    let cleaned = line.trim();
    if cleaned.is_empty() {
        return None;
    }
    if provider == "ngrok" {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(cleaned) {
            if let Some(err) = json.get("err").and_then(|v| v.as_str()) {
                if !err.trim().is_empty() {
                    return Some(format!(
                        "ngrok: {}",
                        err.trim().chars().take(240).collect::<String>()
                    ));
                }
            }
        }
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower.contains("err") || lower.contains("failed") || lower.contains("error") {
        Some(cleaned.chars().take(240).collect())
    } else {
        None
    }
}

// ---------- Built-in ingress proxy (path routing + hub-enforced auth) ----------

#[derive(Debug, Clone, Default)]
struct PortalProxyMetrics {
    requests: u64,
    errors: u64,
    bytes_in: u64,
    bytes_out: u64,
    last_request_at: u64,
    latency_total_ms: f64,
    latency_count: u64,
}

struct PortalProxyShared {
    client: HttpClient<HttpConnector, Full<Bytes>>,
    metrics: StdMutex<HashMap<String, PortalProxyMetrics>>,
}

impl PortalProxyShared {
    fn new() -> Self {
        let client = HttpClient::builder(TokioExecutor::new())
            .pool_idle_timeout(Duration::from_secs(30))
            .build_http();
        Self {
            client,
            metrics: StdMutex::new(HashMap::new()),
        }
    }

    fn record(&self, tunnel_id: &str, status: u16, bytes_in: u64, bytes_out: u64, latency_ms: f64) {
        let mut guard = self.metrics.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entry(tunnel_id.to_string()).or_default();
        entry.requests += 1;
        if status == 0 || status >= 400 {
            entry.errors += 1;
        }
        entry.bytes_in += bytes_in;
        entry.bytes_out += bytes_out;
        entry.last_request_at = portal_now_secs();
        entry.latency_total_ms += latency_ms;
        entry.latency_count += 1;
    }

    fn snapshot(&self, tunnel_id: &str) -> PortalProxyMetrics {
        self.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(tunnel_id)
            .cloned()
            .unwrap_or_default()
    }

    fn reset(&self, tunnel_id: &str) {
        self.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(tunnel_id);
    }
}

struct PortalProxyCtx {
    tunnel_id: String,
    provider: String,
    local_port: u16,
    scheme: String,
    auth_type: String,
    auth_config: serde_json::Value,
    expires_at: Option<u64>,
    routes: Vec<PortalRoute>,
    shared: Arc<PortalProxyShared>,
}

fn portal_hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn portal_plain_response(status: StatusCode, message: &str) -> Response {
    let mut response = Response::new(Body::from(message.to_string()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn portal_proxy_auth_failure(ctx: &PortalProxyCtx, headers: &HeaderMap) -> Option<Response> {
    if ctx.expires_at.is_some_and(|exp| exp <= portal_now_secs()) {
        return Some(portal_plain_response(
            StatusCode::GONE,
            "Portal tunnel has expired",
        ));
    }
    // ngrok enforces basic/OAuth/IP natively through its Traffic Policy. The
    // proxy does not second-guess it (and OAuth sessions are only known to ngrok).
    if ctx.provider == "ngrok" {
        return None;
    }
    match ctx.auth_type.as_str() {
        "basic" => {
            let username = ctx
                .auth_config
                .get("username")
                .and_then(|v| v.as_str())
                .unwrap_or("admin");
            let password = ctx
                .auth_config
                .get("password")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if portal_basic_authorized(headers, username, password) {
                None
            } else {
                let mut response =
                    portal_plain_response(StatusCode::UNAUTHORIZED, "Authentication required");
                response.headers_mut().insert(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Basic realm=\"Portal\", charset=\"UTF-8\""),
                );
                Some(response)
            }
        }
        "ip" => {
            let ip = headers
                .get("cf-connecting-ip")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .unwrap_or("");
            let allow = portal_string_list(ctx.auth_config.get("allow"));
            let deny = portal_string_list(ctx.auth_config.get("deny"));
            if portal_ip_allowed(ip, &allow, &deny) {
                None
            } else {
                Some(portal_plain_response(
                    StatusCode::FORBIDDEN,
                    "Source IP is not allowed",
                ))
            }
        }
        _ => None,
    }
}

fn portal_route_boundary_match(path: &str, prefix: &str) -> bool {
    prefix == "/" || path == prefix || path.starts_with(&format!("{prefix}/"))
}

/// Resolve the upstream `(port, path_and_query)` for a request using the
/// longest matching route prefix, falling back to the tunnel's local_port.
fn portal_resolve_route(ctx: &PortalProxyCtx, path: &str, query: Option<&str>) -> (u16, String) {
    let matched = ctx
        .routes
        .iter()
        .filter(|route| portal_route_boundary_match(path, &route.path_prefix))
        .max_by_key(|route| route.path_prefix.len());
    let (port, rewritten) = match matched {
        Some(route) => {
            let new_path = if route.strip_prefix && route.path_prefix != "/" {
                let rest = &path[route.path_prefix.len()..];
                if rest.is_empty() {
                    "/".to_string()
                } else if rest.starts_with('/') {
                    rest.to_string()
                } else {
                    format!("/{rest}")
                }
            } else {
                path.to_string()
            };
            (route.port, new_path)
        }
        None => (ctx.local_port, path.to_string()),
    };
    let full = match query {
        Some(q) if !q.is_empty() => format!("{rewritten}?{q}"),
        _ => rewritten,
    };
    (port, full)
}

async fn portal_proxy_handler(
    State(ctx): State<Arc<PortalProxyCtx>>,
    mut req: axum::extract::Request,
) -> Response {
    let started = Instant::now();
    if let Some(failure) = portal_proxy_auth_failure(&ctx, req.headers()) {
        ctx.shared
            .record(&ctx.tunnel_id, failure.status().as_u16(), 0, 0, 0.0);
        return failure;
    }

    let path = req.uri().path().to_string();
    let query = req.uri().query().map(str::to_string);
    let (port, upstream_path) = portal_resolve_route(&ctx, &path, query.as_deref());

    let is_upgrade = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let downstream_upgrade = if is_upgrade {
        Some(hyper::upgrade::on(&mut req))
    } else {
        None
    };

    let (parts, body) = req.into_parts();
    let body_bytes = match axum::body::to_bytes(body, 64 * 1024 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => {
            ctx.shared.record(&ctx.tunnel_id, 413, 0, 0, 0.0);
            return portal_plain_response(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large");
        }
    };
    let bytes_in = body_bytes.len() as u64;

    let uri: Uri = match format!("http://127.0.0.1:{port}{upstream_path}").parse() {
        Ok(uri) => uri,
        Err(_) => {
            ctx.shared.record(&ctx.tunnel_id, 400, bytes_in, 0, 0.0);
            return portal_plain_response(StatusCode::BAD_REQUEST, "Invalid upstream path");
        }
    };
    let mut upstream = HttpRequest::new(Full::new(body_bytes));
    *upstream.method_mut() = parts.method.clone();
    *upstream.uri_mut() = uri;
    *upstream.version_mut() = hyper::Version::HTTP_11;
    let existing_xff = parts
        .headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    for (name, value) in parts.headers.iter() {
        if name == header::HOST || name == header::CONTENT_LENGTH {
            continue;
        }
        if portal_hop_by_hop(name) {
            continue;
        }
        if is_upgrade && name == header::UPGRADE {
            upstream.headers_mut().append(name.clone(), value.clone());
            continue;
        }
        upstream.headers_mut().append(name.clone(), value.clone());
    }
    if is_upgrade {
        upstream
            .headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        upstream
            .headers_mut()
            .insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    }
    if let Some(host) = parts.headers.get(header::HOST) {
        upstream.headers_mut().insert(header::HOST, host.clone());
    }
    let forwarded_for = match existing_xff {
        Some(existing) if !existing.is_empty() => format!("{existing}, 127.0.0.1"),
        _ => "127.0.0.1".to_string(),
    };
    if let Ok(value) = HeaderValue::from_str(&forwarded_for) {
        upstream.headers_mut().insert("x-forwarded-for", value);
    }
    if let Ok(value) = HeaderValue::from_str(ctx.scheme.as_str()) {
        upstream.headers_mut().insert("x-forwarded-proto", value);
    }
    if let Ok(value) = HeaderValue::from_str(&ctx.tunnel_id) {
        upstream.headers_mut().insert("x-portal-tunnel", value);
    }

    let upstream_response = match ctx.shared.client.request(upstream).await {
        Ok(response) => response,
        Err(error) => {
            warn!(
                "portal proxy upstream failed for {} -> 127.0.0.1:{}: {}",
                ctx.tunnel_id, port, error
            );
            let latency = started.elapsed().as_secs_f64() * 1000.0;
            ctx.shared.record(&ctx.tunnel_id, 502, bytes_in, 0, latency);
            return portal_plain_response(StatusCode::BAD_GATEWAY, "Portal upstream unavailable");
        }
    };

    let status = upstream_response.status();
    let mut upstream_response = upstream_response;
    let response_headers = upstream_response.headers().clone();
    let response_bytes = response_headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    if status == StatusCode::SWITCHING_PROTOCOLS {
        if let (Some(downstream), is_upgrade) = (downstream_upgrade, is_upgrade) {
            if is_upgrade {
                let upstream_upgrade = hyper::upgrade::on(&mut upstream_response);
                tokio::spawn(async move {
                    match tokio::try_join!(downstream, upstream_upgrade) {
                        Ok((downstream_io, upstream_io)) => {
                            let mut downstream_io = TokioIo::new(downstream_io);
                            let mut upstream_io = TokioIo::new(upstream_io);
                            let _ =
                                tokio::io::copy_bidirectional(&mut downstream_io, &mut upstream_io)
                                    .await;
                        }
                        Err(error) => warn!("portal proxy websocket upgrade failed: {}", error),
                    }
                });
            }
        }
    } else if let Some(downstream) = downstream_upgrade {
        drop(downstream);
    }

    let mut builder = Response::builder().status(status);
    for (name, value) in response_headers.iter() {
        let keep_upgrade_headers = status == StatusCode::SWITCHING_PROTOCOLS
            && matches!(name.as_str(), "connection" | "upgrade");
        if portal_hop_by_hop(name) && !keep_upgrade_headers {
            continue;
        }
        builder = builder.header(name, value);
    }
    let response = builder
        .body(Body::new(upstream_response.into_body()))
        .unwrap_or_else(|_| {
            portal_plain_response(StatusCode::BAD_GATEWAY, "Invalid upstream response")
        });
    let latency = started.elapsed().as_secs_f64() * 1000.0;
    ctx.shared.record(
        &ctx.tunnel_id,
        status.as_u16(),
        bytes_in,
        response_bytes,
        latency,
    );
    response
}

// ---------- Runtime + supervisor ----------

#[derive(Default)]
struct PortalRuntime {
    entries: HashMap<String, PortalRuntimeEntry>,
}

struct PortalRuntimeEntry {
    child: Option<TokioChild>,
    logs: Option<Arc<StdMutex<VecDeque<String>>>>,
    pid: Option<u32>,
    public_url: Option<String>,
    inspector_url: Option<String>,
    status: String,
    health: String,
    health_fails: u32,
    health_latency_ms: Option<u64>,
    started_at: Option<u64>,
    restarts: u32,
    consecutive_failures: u32,
    next_restart_at: Option<Instant>,
    manually_stopped: bool,
    request_start: bool,
    restart_requested: bool,
    service_was_active: Option<bool>,
    last_health_at: Option<Instant>,
    last_stats_at: Option<Instant>,
    config_sig: String,
    ingress_port: Option<u16>,
    proxy_handle: Option<tokio::task::JoinHandle<()>>,
    proxy_active: bool,
    native_auth: bool,
    generation: u64,
    requests_total: u64,
    requests_per_min: f64,
    bytes_in: u64,
    bytes_out: u64,
    errors: u64,
    latency_p50_ms: Option<f64>,
    last_request_at: Option<u64>,
    last_error: Option<String>,
    last_log: Option<String>,
    ngrok_prev: Option<(u64, Instant)>,
    proxy_prev: Option<(u64, Instant)>,
}

impl Default for PortalRuntimeEntry {
    fn default() -> Self {
        Self {
            child: None,
            logs: None,
            pid: None,
            public_url: None,
            inspector_url: None,
            status: "stopped".into(),
            health: "unknown".into(),
            health_fails: 0,
            health_latency_ms: None,
            started_at: None,
            restarts: 0,
            consecutive_failures: 0,
            next_restart_at: None,
            manually_stopped: false,
            request_start: false,
            restart_requested: false,
            service_was_active: None,
            last_health_at: None,
            last_stats_at: None,
            config_sig: String::new(),
            ingress_port: None,
            proxy_handle: None,
            proxy_active: false,
            native_auth: false,
            generation: 0,
            requests_total: 0,
            requests_per_min: 0.0,
            bytes_in: 0,
            bytes_out: 0,
            errors: 0,
            latency_p50_ms: None,
            last_request_at: None,
            last_error: None,
            last_log: None,
            ngrok_prev: None,
            proxy_prev: None,
        }
    }
}

fn portal_config_sig(tunnel: &PortalTunnel) -> String {
    serde_json::json!({
        "provider": tunnel.provider,
        "local_port": tunnel.local_port,
        "subdomain": tunnel.subdomain,
        "custom_domain": tunnel.custom_domain,
        "auth_type": tunnel.auth_type,
        "auth_config": tunnel.auth_config,
        "routes": tunnel.routes,
        "scheme": tunnel.scheme,
        "expires_at": tunnel.expires_at,
    })
    .to_string()
}

fn portal_backoff(failures: u32) -> Duration {
    let index = failures.saturating_sub(1) as usize;
    let secs = PORTAL_BACKOFF_SECS
        .get(index)
        .copied()
        .unwrap_or_else(|| *PORTAL_BACKOFF_SECS.last().unwrap_or(&300));
    Duration::from_secs(secs)
}

async fn portal_teardown_handles(
    child: Option<TokioChild>,
    proxy: Option<tokio::task::JoinHandle<()>>,
) {
    if let Some(handle) = proxy {
        handle.abort();
    }
    if let Some(mut child) = child {
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    }
}

/// Remove process/proxy handles from an entry without holding the runtime lock
/// across awaits.
async fn portal_teardown_entry(rt: &Arc<Mutex<PortalRuntime>>, tunnel_id: &str) {
    let (child, proxy) = {
        let mut guard = rt.lock().await;
        match guard.entries.get_mut(tunnel_id) {
            Some(entry) => {
                entry.generation = entry.generation.wrapping_add(1);
                entry.pid = None;
                entry.public_url = None;
                entry.ingress_port = None;
                entry.proxy_active = false;
                entry.health_fails = 0;
                entry.health_latency_ms = None;
                entry.logs = None;
                (entry.child.take(), entry.proxy_handle.take())
            }
            None => (None, None),
        }
    };
    portal_teardown_handles(child, proxy).await;
}

async fn portal_log_event(state: &Arc<AppState>, tunnel_id: &str, event: &str, message: &str) {
    let store = state.portal_store.lock().await;
    if let Err(error) = portal_record_event(&store.conn, tunnel_id, event, message) {
        warn!("portal event write failed: {error}");
    }
    info!("portal [{}] {}: {}", tunnel_id, event, message);
}

/// Send a desktop notification (best-effort) and, when configured, a Telegram
/// message. Deduplicated per tunnel+kind for 10 minutes.
async fn portal_alert(state: &Arc<AppState>, tunnel_id: &str, kind: &str, title: &str, body: &str) {
    let key = format!("{tunnel_id}:{kind}");
    {
        let mut guard = state.portal_alerts.lock().await;
        let now = Instant::now();
        if let Some(last) = guard.get(&key) {
            if now.duration_since(*last) < Duration::from_secs(PORTAL_ALERT_DEDUPE_SECS) {
                return;
            }
        }
        guard.insert(key, now);
        guard.retain(|_, seen| now.duration_since(*seen) < Duration::from_secs(3600));
    }
    let title = title.to_string();
    let body = body.to_string();
    let desktop_title = title.clone();
    let desktop_body = body.clone();
    tokio::spawn(async move {
        let _ = std::process::Command::new("notify-send")
            .arg("--app-name=Portal")
            .arg(&desktop_title)
            .arg(&desktop_body)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    });
    if let Some((token, chat)) = portal_telegram_creds() {
        tokio::spawn(async move {
            let url = format!("https://api.telegram.org/bot{token}/sendMessage");
            let text = format!("{title}\n{body}");
            let chat_arg = format!("chat_id={chat}");
            let text_arg = format!("text={text}");
            let result = tokio::time::timeout(
                Duration::from_secs(8),
                TokioCommand::new("curl")
                    .args([
                        "-sS",
                        "--max-time",
                        "6",
                        "-X",
                        "POST",
                        &url,
                        "--data-urlencode",
                        &chat_arg,
                        "--data-urlencode",
                        &text_arg,
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status(),
            )
            .await;
            match result {
                Ok(Ok(status)) if status.success() => {}
                Ok(Ok(status)) => warn!("portal Telegram alert failed (curl status {status})"),
                Ok(Err(error)) => warn!("portal Telegram alert failed: {error}"),
                Err(_) => warn!("portal Telegram alert timed out"),
            }
        });
    }
}

fn portal_build_view(tunnel: &PortalTunnel, entry: Option<&PortalRuntimeEntry>) -> TunnelView {
    let target_service_name = tunnel
        .target_service
        .as_deref()
        .and_then(portal_target_app)
        .map(|app| app.name.to_string());
    let default_entry = PortalRuntimeEntry::default();
    let e = entry.unwrap_or(&default_entry);
    TunnelView {
        id: tunnel.id.clone(),
        name: tunnel.name.clone(),
        provider: tunnel.provider.clone(),
        local_port: tunnel.local_port,
        target_service: tunnel.target_service.clone(),
        target_service_name,
        subdomain: tunnel.subdomain.clone(),
        custom_domain: tunnel.custom_domain.clone(),
        auth_type: tunnel.auth_type.clone(),
        auth_summary: portal_auth_summary(tunnel),
        auth_config: portal_redact_config(&tunnel.auth_type, &tunnel.auth_config),
        routes: tunnel.routes.clone(),
        scheme: tunnel.scheme.clone(),
        auto_start: tunnel.auto_start,
        created_at: tunnel.created_at,
        updated_at: tunnel.updated_at,
        expires_at: tunnel.expires_at,
        status: e.status.clone(),
        public_url: e.public_url.clone(),
        inspector_url: e.inspector_url.clone(),
        pid: e.pid,
        restarts: e.restarts,
        consecutive_failures: e.consecutive_failures,
        health: e.health.clone(),
        health_latency_ms: e.health_latency_ms,
        health_fails: e.health_fails,
        last_error: e.last_error.clone(),
        last_log: e.last_log.clone(),
        started_at: e.started_at,
        requests_total: e.requests_total,
        requests_per_min: e.requests_per_min,
        bytes_in: e.bytes_in,
        bytes_out: e.bytes_out,
        errors: e.errors,
        latency_p50_ms: e.latency_p50_ms,
        last_request_at: e.last_request_at,
        ingress_port: e.ingress_port,
        proxy_active: e.proxy_active,
        native_auth: portal_native_auth(tunnel),
    }
}

async fn portal_views(state: &Arc<AppState>) -> Vec<TunnelView> {
    let tunnels = {
        let store = state.portal_store.lock().await;
        portal_list_tunnels(&store.conn).unwrap_or_default()
    };
    let runtime = state.portal.lock().await;
    tunnels
        .iter()
        .map(|tunnel| portal_build_view(tunnel, runtime.entries.get(&tunnel.id)))
        .collect()
}

fn portal_spawn_reader<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    reader: Option<R>,
    buffer: Arc<StdMutex<VecDeque<String>>>,
) {
    let Some(reader) = reader else {
        return;
    };
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut guard = buffer.lock().unwrap_or_else(|e| e.into_inner());
            if guard.len() >= 80 {
                guard.pop_front();
            }
            guard.push_back(line);
        }
    });
}

async fn portal_spawn_tunnel(
    state: &Arc<AppState>,
    tunnel: &PortalTunnel,
    proxy_shared: &Arc<PortalProxyShared>,
    spawn_reason: &str,
) -> Result<(), String> {
    let needs_proxy = portal_needs_proxy(tunnel);
    let mut proxy_handle: Option<tokio::task::JoinHandle<()>> = None;
    let mut ingress_port: Option<u16> = None;
    if needs_proxy {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| format!("failed to bind ingress proxy: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("failed to read ingress proxy address: {e}"))?
            .port();
        let ctx = Arc::new(PortalProxyCtx {
            tunnel_id: tunnel.id.clone(),
            provider: tunnel.provider.clone(),
            local_port: tunnel.local_port,
            scheme: tunnel.scheme.clone(),
            auth_type: tunnel.auth_type.clone(),
            auth_config: tunnel.auth_config.clone(),
            expires_at: tunnel.expires_at,
            routes: tunnel.routes.clone(),
            shared: proxy_shared.clone(),
        });
        let router = Router::new()
            .fallback(any(portal_proxy_handler))
            .with_state(ctx);
        let handle = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                warn!("portal ingress proxy stopped: {}", error);
            }
        });
        proxy_handle = Some(handle);
        ingress_port = Some(port);
    }
    let target_port = ingress_port.unwrap_or(tunnel.local_port);
    let mut command = match portal_provider_command(tunnel, target_port) {
        Ok(command) => command,
        Err(error) => {
            if let Some(handle) = proxy_handle {
                handle.abort();
            }
            return Err(error);
        }
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            if let Some(handle) = proxy_handle {
                handle.abort();
            }
            return Err(format!("failed to start {}: {error}", tunnel.provider));
        }
    };
    proxy_shared.reset(&tunnel.id);
    let pid = child.id();
    let buffer = Arc::new(StdMutex::new(VecDeque::new()));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    portal_spawn_reader(stdout, buffer.clone());
    portal_spawn_reader(stderr, buffer.clone());

    let sig = portal_config_sig(tunnel);
    let inspector_url = (tunnel.provider == "ngrok").then(|| "http://127.0.0.1:4040".to_string());
    let now_inst = Instant::now();
    let now = portal_now_secs();
    {
        let mut runtime = state.portal.lock().await;
        let entry = runtime.entries.entry(tunnel.id.clone()).or_default();
        entry.generation = entry.generation.wrapping_add(1);
        entry.child = Some(child);
        entry.logs = Some(buffer);
        entry.pid = pid;
        entry.public_url = None;
        entry.inspector_url = inspector_url;
        entry.status = "starting".into();
        entry.health = "checking".into();
        entry.health_fails = 0;
        entry.health_latency_ms = None;
        entry.started_at = Some(now);
        entry.config_sig = sig;
        entry.ingress_port = ingress_port;
        entry.proxy_handle = proxy_handle;
        entry.proxy_active = ingress_port.is_some();
        entry.native_auth = portal_native_auth(tunnel);
        entry.last_health_at = Some(now_inst);
        entry.last_stats_at = Some(now_inst);
        entry.ngrok_prev = None;
        entry.proxy_prev = None;
        entry.requests_total = 0;
        entry.requests_per_min = 0.0;
        entry.bytes_in = 0;
        entry.bytes_out = 0;
        entry.errors = 0;
        entry.latency_p50_ms = None;
        entry.last_request_at = None;
        entry.last_error = None;
        entry.request_start = false;
        entry.restart_requested = false;
        entry.next_restart_at = None;
    }
    portal_log_event(
        state,
        &tunnel.id,
        spawn_reason,
        &format!("Started {} tunnel", tunnel.provider),
    )
    .await;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct NgrokMetricsSample {
    requests: u64,
    latency_p50_ms: Option<f64>,
}

fn portal_fetch_ngrok_metrics(public_url: &str) -> Option<NgrokMetricsSample> {
    let json = local_http_json(4040, "/api/tunnels")?;
    let tunnels = json.get("tunnels")?.as_array()?;
    let tunnel = tunnels.iter().find(|t| {
        t.get("public_url")
            .and_then(|v| v.as_str())
            .is_some_and(|url| url.trim_end_matches('/') == public_url.trim_end_matches('/'))
    })?;
    let metrics = tunnel.get("metrics")?;
    let requests = metrics
        .get("http")
        .and_then(|h| h.get("count"))
        .and_then(|v| v.as_u64())
        .or_else(|| {
            metrics
                .get("conns")
                .and_then(|c| c.get("count"))
                .and_then(|v| v.as_u64())
        })
        .unwrap_or(0);
    let latency_p50_ms = metrics
        .get("conns")
        .and_then(|c| c.get("p50"))
        .and_then(|v| v.as_f64())
        .map(|ns| ns / 1_000_000.0);
    Some(NgrokMetricsSample {
        requests,
        latency_p50_ms,
    })
}

async fn portal_health_check(url: String) -> (bool, Option<u64>, String) {
    let output = tokio::time::timeout(
        Duration::from_secs(7),
        TokioCommand::new("curl")
            .args([
                "-sS",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code} %{time_total}",
                "--max-time",
                "5",
                "-L",
                "--max-redirs",
                "3",
                "-A",
                "PortalHealthCheck/1.0",
                &url,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await;
    let output = match output {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return (false, None, error.to_string()),
        Err(_) => return (false, None, "health check timed out".into()),
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text.split_whitespace();
    let code: u16 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let time_secs: f64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let latency_ms = Some((time_secs * 1000.0).round() as u64);
    // 2xx-4xx means the tunnel and upstream are reachable. Auth-protected
    // tunnels answer 401/403 to the prober, which still proves liveness.
    let healthy = (200..=499).contains(&code);
    (healthy, latency_ms, format!("HTTP {code}"))
}

async fn portal_supervisor(state: Arc<AppState>) {
    let proxy_shared = Arc::new(PortalProxyShared::new());
    let mut ticker = tokio::time::interval(PORTAL_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut services: HashMap<String, UnitState> = HashMap::new();
    let mut last_service_poll: Option<Instant> = None;
    let mut last_prune = Instant::now() - Duration::from_secs(3600);
    let mut last_views_sig = String::new();
    let mut last_broadcast = Instant::now() - Duration::from_secs(11);

    loop {
        ticker.tick().await;
        let now = portal_now_secs();

        let mut tunnels = {
            let store = state.portal_store.lock().await;
            match portal_list_tunnels(&store.conn) {
                Ok(tunnels) => tunnels,
                Err(error) => {
                    warn!("portal failed to load tunnels: {error}");
                    Vec::new()
                }
            }
        };

        if tunnels.iter().any(|t| t.target_service.is_some())
            && last_service_poll.is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            services = tokio::task::spawn_blocking(systemctl_user_unit_states)
                .await
                .unwrap_or_default();
            last_service_poll = Some(Instant::now());
        }

        // Ensure runtime entries exist for configured tunnels and tear down
        // entries whose tunnels were deleted.
        let stale_entries: Vec<PortalRuntimeEntry> = {
            let mut runtime = state.portal.lock().await;
            for tunnel in &tunnels {
                runtime.entries.entry(tunnel.id.clone()).or_default();
            }
            let live_ids: HashSet<String> = tunnels.iter().map(|t| t.id.clone()).collect();
            let stale_ids: Vec<String> = runtime
                .entries
                .keys()
                .filter(|id| !live_ids.contains(*id))
                .cloned()
                .collect();
            stale_ids
                .into_iter()
                .filter_map(|id| runtime.entries.remove(&id))
                .collect()
        };
        for entry in stale_entries {
            portal_teardown_handles(entry.child, entry.proxy_handle).await;
        }

        // Automatic expiry: stop, remove, alert.
        let expired_ids: Vec<String> = tunnels
            .iter()
            .filter(|tunnel| tunnel.expires_at.is_some_and(|exp| exp <= now))
            .map(|tunnel| tunnel.id.clone())
            .collect();
        for id in &expired_ids {
            let entry = { state.portal.lock().await.entries.remove(id) };
            if let Some(entry) = entry {
                portal_teardown_handles(entry.child, entry.proxy_handle).await;
            }
            portal_log_event(
                &state,
                id,
                "expired",
                "Tunnel expired and was removed automatically",
            )
            .await;
            {
                let store = state.portal_store.lock().await;
                if let Err(error) = portal_delete_tunnel_row(&store.conn, id) {
                    warn!("portal failed to delete expired tunnel {id}: {error}");
                }
            }
            portal_alert(
                &state,
                id,
                "expired",
                &format!("Portal: tunnel {id} expired"),
                &format!("Tunnel '{id}' reached its expiry time and was stopped and removed."),
            )
            .await;
        }
        if !expired_ids.is_empty() {
            tunnels.retain(|tunnel| !expired_ids.contains(&tunnel.id));
        }

        for tunnel in &tunnels {
            portal_supervisor_tunnel(&state, tunnel, &services, &proxy_shared, now).await;
        }

        if last_prune.elapsed() >= Duration::from_secs(3600) {
            last_prune = Instant::now();
            let store = state.portal_store.lock().await;
            if let Err(error) = portal_prune_stats(&store.conn) {
                warn!("portal failed to prune stats: {error}");
            }
        }

        // Broadcast at most every 10s, immediately when something changes.
        let views = portal_views(&state).await;
        let signature = serde_json::to_string(&views).unwrap_or_default();
        let due = last_broadcast.elapsed() >= Duration::from_secs(10);
        if due || signature != last_views_sig {
            let _ = state.tx.send(WsMessage::Tunnels(views));
            last_views_sig = signature;
            last_broadcast = Instant::now();
        }
    }
}

fn portal_service_active(
    service_id: Option<&str>,
    services: &HashMap<String, UnitState>,
) -> Option<bool> {
    let service_id = service_id?;
    let app = portal_target_app(service_id)?;
    // An empty state map means systemctl --user was unavailable (for example
    // when the binary runs outside the user manager's session). In that case
    // report unknown rather than blocking every tunnel as "service inactive".
    if services.is_empty() {
        return None;
    }
    let state = services.get(app.unit);
    Some(state.is_some_and(|unit| unit.active == "active"))
}

async fn portal_supervisor_tunnel(
    state: &Arc<AppState>,
    tunnel: &PortalTunnel,
    services: &HashMap<String, UnitState>,
    proxy_shared: &Arc<PortalProxyShared>,
    now: u64,
) {
    let id = tunnel.id.as_str();
    let sig = portal_config_sig(tunnel);

    // 1. Configuration changed while a process/proxy was active: tear down so
    // the new config is picked up on the next spawn.
    let config_changed = {
        let runtime = state.portal.lock().await;
        runtime.entries.get(id).is_some_and(|entry| {
            !entry.config_sig.is_empty()
                && entry.config_sig != sig
                && (entry.child.is_some() || entry.proxy_handle.is_some())
        })
    };
    if config_changed {
        portal_teardown_entry(&state.portal, id).await;
        {
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            entry.config_sig.clear();
            entry.status = "stopped".into();
            entry.health = "unknown".into();
            entry.consecutive_failures = 0;
            entry.next_restart_at = None;
            entry.last_error = None;
        }
        portal_log_event(
            state,
            id,
            "reconfigured",
            "Configuration changed; provider restarted",
        )
        .await;
    }

    // 2. Manual restart requests.
    let restart_requested = {
        let runtime = state.portal.lock().await;
        runtime
            .entries
            .get(id)
            .is_some_and(|entry| entry.restart_requested)
    };
    if restart_requested {
        let had_process = {
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            entry.restart_requested = false;
            entry.request_start = true;
            entry.manually_stopped = false;
            entry.next_restart_at = None;
            entry.consecutive_failures = 0;
            entry.child.is_some() || entry.proxy_handle.is_some()
        };
        if had_process {
            portal_teardown_entry(&state.portal, id).await;
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            entry.status = "stopped".into();
            entry.health = "unknown".into();
        }
    }

    // 3. Manual stop: kill a live process/proxy and stay stopped.
    let (manual, has_process) = {
        let runtime = state.portal.lock().await;
        runtime.entries.get(id).map_or((false, false), |entry| {
            (
                entry.manually_stopped,
                entry.child.is_some() || entry.proxy_handle.is_some(),
            )
        })
    };
    if manual && has_process {
        portal_teardown_entry(&state.portal, id).await;
        {
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            entry.status = "stopped".into();
            entry.health = "unknown".into();
            entry.next_restart_at = None;
            entry.consecutive_failures = 0;
            entry.public_url = None;
        }
        portal_log_event(state, id, "stopped", "Tunnel stopped manually").await;
    }

    // 4. Process exit detection + self-healing backoff.
    let exit_status = {
        let mut runtime = state.portal.lock().await;
        if let Some(entry) = runtime.entries.get_mut(id) {
            if let Some(child) = entry.child.as_mut() {
                match child.try_wait() {
                    Ok(Some(status)) => Some(status.to_string()),
                    Ok(None) => None,
                    Err(error) => Some(format!("wait error: {error}")),
                }
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some(exit_text) = exit_status {
        let (child, proxy) = {
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            entry.generation = entry.generation.wrapping_add(1);
            (entry.child.take(), entry.proxy_handle.take())
        };
        if let Some(mut child) = child {
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
        }
        if let Some(proxy) = proxy {
            proxy.abort();
        }
        let service_active = portal_service_active(tunnel.target_service.as_deref(), services);
        let (record_exit, failures, alert_down) = {
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            entry.pid = None;
            entry.public_url = None;
            entry.ingress_port = None;
            entry.proxy_active = false;
            entry.logs = None;
            entry.health = "unknown".into();
            entry.health_fails = 0;
            entry.health_latency_ms = None;
            entry.last_health_at = None;
            if entry.manually_stopped {
                entry.status = "stopped".into();
                (false, entry.consecutive_failures, false)
            } else if service_active == Some(false) {
                entry.status = "waiting_for_service".into();
                entry.next_restart_at = None;
                (false, entry.consecutive_failures, false)
            } else {
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                entry.restarts = entry.restarts.saturating_add(1);
                let failures = entry.consecutive_failures;
                let delay = portal_backoff(failures);
                entry.next_restart_at = Some(Instant::now() + delay);
                entry.status = "restarting".into();
                entry.last_error = Some(format!(
                    "provider exited ({exit_text}); restarting in {}s",
                    delay.as_secs()
                ));
                (true, failures, failures == PORTAL_HEALTH_FAIL_THRESHOLD)
            }
        };
        if record_exit {
            portal_log_event(
                state,
                id,
                "exited",
                &format!("Provider exited ({exit_text})"),
            )
            .await;
            if alert_down {
                portal_alert(
                    state,
                    id,
                    "down",
                    &format!("Portal: tunnel {} down", tunnel.name),
                    &format!(
                        "Tunnel '{}' failed {} times in a row; retrying with backoff.",
                        tunnel.name, failures
                    ),
                )
                .await;
            }
        }
    }

    // 5. Public URL discovery from provider logs.
    let (log_lines, has_child) = {
        let runtime = state.portal.lock().await;
        runtime
            .entries
            .get(id)
            .map_or((Vec::new(), false), |entry| {
                let lines = entry
                    .logs
                    .as_ref()
                    .map(|buffer| {
                        buffer
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .iter()
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                (lines, entry.child.is_some())
            })
    };
    if has_child && !log_lines.is_empty() {
        let mut found_url: Option<String> = None;
        let mut found_error: Option<String> = None;
        let mut last_line: Option<String> = None;
        for line in &log_lines {
            if found_url.is_none() {
                found_url = portal_extract_url(line, tunnel);
            }
            if let Some(error) = portal_extract_log_error(line, &tunnel.provider) {
                found_error = Some(error);
            }
            if !line.trim().is_empty() {
                last_line = Some(line.clone());
            }
        }
        let mut acquired: Option<String> = None;
        let mut recovered = false;
        {
            let mut runtime = state.portal.lock().await;
            if let Some(entry) = runtime.entries.get_mut(id) {
                if entry.child.is_some() {
                    entry.last_log = last_line;
                    if found_url.is_none() && found_error.is_some() && entry.public_url.is_none() {
                        entry.last_error = found_error;
                    }
                    if let Some(url) = found_url {
                        if entry.public_url.as_deref() != Some(url.as_str()) {
                            recovered = entry.restarts > 0
                                || entry.consecutive_failures > 0
                                || entry.last_error.is_some();
                            entry.public_url = Some(url.clone());
                            entry.status = "running".into();
                            entry.health = "checking".into();
                            entry.health_fails = 0;
                            entry.health_latency_ms = None;
                            entry.last_error = None;
                            entry.consecutive_failures = 0;
                            entry.next_restart_at = None;
                            // Check health immediately.
                            entry.last_health_at = Some(Instant::now() - PORTAL_HEALTH_EVERY);
                            acquired = Some(url);
                        }
                    }
                }
            }
        }
        if let Some(url) = acquired {
            portal_log_event(state, id, "url", &format!("Public URL acquired: {url}")).await;
            if recovered {
                portal_log_event(
                    state,
                    id,
                    "recovered",
                    "Tunnel recovered and is serving again",
                )
                .await;
            }
        }
    }

    // 6. Follow the target service's state.
    let service_active = portal_service_active(tunnel.target_service.as_deref(), services);
    if let Some(active) = service_active {
        if !active {
            let (child_alive, was_manual) = {
                let runtime = state.portal.lock().await;
                runtime.entries.get(id).map_or((false, false), |entry| {
                    (
                        entry.child.is_some() || entry.proxy_handle.is_some(),
                        entry.manually_stopped,
                    )
                })
            };
            if child_alive {
                portal_teardown_entry(&state.portal, id).await;
                {
                    let mut runtime = state.portal.lock().await;
                    let entry = runtime.entries.entry(id.to_string()).or_default();
                    entry.status = if was_manual {
                        "stopped".into()
                    } else {
                        "waiting_for_service".into()
                    };
                    entry.next_restart_at = None;
                    entry.request_start = false;
                    entry.public_url = None;
                    entry.health = "unknown".into();
                    entry.consecutive_failures = 0;
                    entry.service_was_active = Some(false);
                }
                portal_log_event(
                    state,
                    id,
                    "auto_stopped",
                    "Target service stopped; tunnel stopped automatically",
                )
                .await;
            } else {
                let changed = {
                    let mut runtime = state.portal.lock().await;
                    let entry = runtime.entries.entry(id.to_string()).or_default();
                    let changed = entry.service_was_active != Some(false);
                    entry.service_was_active = Some(false);
                    entry.next_restart_at = None;
                    entry.status = if was_manual {
                        "stopped".into()
                    } else {
                        "waiting_for_service".into()
                    };
                    changed
                };
                if changed && !was_manual {
                    portal_log_event(
                        state,
                        id,
                        "waiting_for_service",
                        "Waiting for target service to start",
                    )
                    .await;
                }
            }
            return;
        }

        // Service is active.
        let was_inactive = {
            let mut runtime = state.portal.lock().await;
            let entry = runtime.entries.entry(id.to_string()).or_default();
            let was_inactive = entry.service_was_active == Some(false);
            entry.service_was_active = Some(true);
            if was_inactive {
                entry.consecutive_failures = 0;
                entry.next_restart_at = None;
                if entry.status == "waiting_for_service" {
                    entry.status = "stopped".into();
                }
            }
            was_inactive
        };
        if was_inactive {
            portal_log_event(state, id, "service_started", "Target service became active").await;
        }
    }

    // 7. Spawn when allowed (auto-start, manual start, or eligible retry).
    let (child_exists, manually_stopped, request_start, next_restart_at) = {
        let runtime = state.portal.lock().await;
        runtime
            .entries
            .get(id)
            .map_or((false, false, false, None), |entry| {
                (
                    entry.child.is_some(),
                    entry.manually_stopped,
                    entry.request_start,
                    entry.next_restart_at,
                )
            })
    };
    let target_ok = match service_active {
        Some(true) => true,
        None => true,
        Some(false) => false,
    };
    let retrying = next_restart_at.is_some();
    let allow_auto = tunnel.auto_start || retrying;
    if !child_exists && !manually_stopped && target_ok && (request_start || allow_auto) {
        let backoff_pending =
            !request_start && next_restart_at.is_some_and(|at| Instant::now() < at);
        if !backoff_pending {
            let reason = if request_start {
                "manual_start"
            } else if retrying {
                "restarted"
            } else {
                "auto_started"
            };
            match portal_spawn_tunnel(state, tunnel, proxy_shared, reason).await {
                Ok(()) => {}
                Err(error) => {
                    let (failures, delay_secs) = {
                        let mut runtime = state.portal.lock().await;
                        let entry = runtime.entries.entry(id.to_string()).or_default();
                        entry.status = "error".into();
                        entry.last_error = Some(error.clone());
                        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
                        entry.restarts = entry.restarts.saturating_add(1);
                        let failures = entry.consecutive_failures;
                        let delay = portal_backoff(failures);
                        entry.next_restart_at = Some(Instant::now() + delay);
                        entry.request_start = false;
                        (failures, delay.as_secs())
                    };
                    portal_log_event(
                        state,
                        id,
                        "error",
                        &format!("{error} (retry in {delay_secs}s)"),
                    )
                    .await;
                    if failures == PORTAL_HEALTH_FAIL_THRESHOLD {
                        portal_alert(
                            state,
                            id,
                            "down",
                            &format!("Portal: tunnel {} down", tunnel.name),
                            &format!("Tunnel '{}' failed to start: {error}", tunnel.name),
                        )
                        .await;
                    }
                }
            }
        }
    }

    // 8. Health checks (async, generation-guarded).
    let health_job = {
        let mut runtime = state.portal.lock().await;
        runtime.entries.get_mut(id).and_then(|entry| {
            if entry.child.is_some()
                && entry.status == "running"
                && entry.public_url.is_some()
                && entry
                    .last_health_at
                    .is_none_or(|at| at.elapsed() >= PORTAL_HEALTH_EVERY)
            {
                entry.last_health_at = Some(Instant::now());
                Some((
                    entry.public_url.clone().unwrap_or_default(),
                    entry.generation,
                    entry.pid,
                    entry.health.clone(),
                    entry.health_fails,
                ))
            } else {
                None
            }
        })
    };
    if let Some((url, generation, pid, prev_health, prev_fails)) = health_job {
        let state_clone = state.clone();
        let tunnel_id = id.to_string();
        let tunnel_name = tunnel.name.clone();
        tokio::spawn(async move {
            let (ok, latency_ms, _detail) = portal_health_check(url.clone()).await;
            let mut recovered = false;
            let mut became_unhealthy = false;
            let mut failures = 0u32;
            {
                let mut runtime = state_clone.portal.lock().await;
                if let Some(entry) = runtime.entries.get_mut(&tunnel_id) {
                    if entry.generation == generation
                        && entry.pid == pid
                        && entry.public_url.as_deref() == Some(url.as_str())
                    {
                        entry.health_latency_ms = latency_ms;
                        if ok {
                            entry.health_fails = 0;
                            if entry.health != "healthy" {
                                entry.health = "healthy".into();
                                recovered = prev_health == "unhealthy"
                                    || prev_fails >= PORTAL_HEALTH_FAIL_THRESHOLD;
                            }
                        } else {
                            entry.health_fails = entry.health_fails.saturating_add(1);
                            failures = entry.health_fails;
                            if entry.health_fails >= PORTAL_HEALTH_FAIL_THRESHOLD
                                && entry.health != "unhealthy"
                            {
                                entry.health = "unhealthy".into();
                                entry.last_error =
                                    Some(format!("health check failed {failures} times in a row"));
                                became_unhealthy = true;
                            }
                        }
                    }
                }
            }
            if recovered {
                portal_log_event(
                    &state_clone,
                    &tunnel_id,
                    "healthy",
                    "Health check recovered",
                )
                .await;
            }
            if became_unhealthy {
                portal_log_event(
                    &state_clone,
                    &tunnel_id,
                    "unhealthy",
                    &format!("{failures} consecutive health checks failed"),
                )
                .await;
                portal_alert(
                    &state_clone,
                    &tunnel_id,
                    "unhealthy",
                    &format!("Portal: tunnel {tunnel_name} unhealthy"),
                    &format!("Tunnel '{tunnel_name}' failed {failures} consecutive health checks."),
                )
                .await;
            }
        });
    }

    // 9. Traffic sampling every 60s.
    let stats_job = {
        let mut runtime = state.portal.lock().await;
        runtime.entries.get_mut(id).and_then(|entry| {
            if entry.child.is_some()
                && entry.status == "running"
                && entry.public_url.is_some()
                && entry
                    .last_stats_at
                    .is_none_or(|at| at.elapsed() >= PORTAL_STATS_EVERY)
            {
                entry.last_stats_at = Some(Instant::now());
                Some((
                    entry.public_url.clone().unwrap_or_default(),
                    entry.generation,
                    entry.pid,
                ))
            } else {
                None
            }
        })
    };
    if let Some((public_url, generation, pid)) = stats_job {
        let ngrok_sample = if tunnel.provider == "ngrok" {
            tokio::task::spawn_blocking(move || portal_fetch_ngrok_metrics(&public_url))
                .await
                .unwrap_or(None)
        } else {
            None
        };
        let proxy_metrics = proxy_shared.snapshot(id);
        let point = {
            let mut runtime = state.portal.lock().await;
            runtime.entries.get_mut(id).and_then(|entry| {
                if entry.generation != generation || entry.pid != pid {
                    return None;
                }
                let now_inst = Instant::now();
                if let Some(sample) = ngrok_sample {
                    let rate = match entry.ngrok_prev {
                        Some((previous, at)) => {
                            let elapsed = now_inst.duration_since(at).as_secs_f64();
                            if elapsed > 0.5 {
                                sample.requests.saturating_sub(previous) as f64 / (elapsed / 60.0)
                            } else {
                                0.0
                            }
                        }
                        None => 0.0,
                    };
                    entry.ngrok_prev = Some((sample.requests, now_inst));
                    entry.requests_total = sample.requests;
                    entry.requests_per_min = rate;
                    if let Some(latency) = sample.latency_p50_ms {
                        entry.latency_p50_ms = Some(latency);
                    }
                    if entry.proxy_active {
                        entry.bytes_in = proxy_metrics.bytes_in;
                        entry.bytes_out = proxy_metrics.bytes_out;
                        entry.errors = proxy_metrics.errors;
                        if proxy_metrics.last_request_at > 0 {
                            entry.last_request_at = Some(proxy_metrics.last_request_at);
                        }
                    }
                } else if entry.proxy_active {
                    let rate = match entry.proxy_prev {
                        Some((previous, at)) => {
                            let elapsed = now_inst.duration_since(at).as_secs_f64();
                            if elapsed > 0.5 {
                                proxy_metrics.requests.saturating_sub(previous) as f64
                                    / (elapsed / 60.0)
                            } else {
                                0.0
                            }
                        }
                        None => 0.0,
                    };
                    entry.proxy_prev = Some((proxy_metrics.requests, now_inst));
                    entry.requests_total = proxy_metrics.requests;
                    entry.requests_per_min = rate;
                    entry.bytes_in = proxy_metrics.bytes_in;
                    entry.bytes_out = proxy_metrics.bytes_out;
                    entry.errors = proxy_metrics.errors;
                    entry.latency_p50_ms = (proxy_metrics.latency_count > 0).then(|| {
                        proxy_metrics.latency_total_ms / proxy_metrics.latency_count as f64
                    });
                    if proxy_metrics.last_request_at > 0 {
                        entry.last_request_at = Some(proxy_metrics.last_request_at);
                    }
                } else {
                    entry.requests_per_min = 0.0;
                }
                Some(StatsPoint {
                    sampled_at: now,
                    requests: entry.requests_total,
                    bytes_in: entry.bytes_in,
                    bytes_out: entry.bytes_out,
                    errors: entry.errors,
                    latency_p50_ms: entry.latency_p50_ms.unwrap_or(0.0),
                    requests_per_min: entry.requests_per_min,
                })
            })
        };
        if let Some(point) = point {
            let store = state.portal_store.lock().await;
            if let Err(error) = portal_record_stats(
                &store.conn,
                id,
                point.requests,
                point.bytes_in,
                point.bytes_out,
                point.errors,
                point.latency_p50_ms,
                point.requests_per_min,
                point.sampled_at,
            ) {
                warn!("portal failed to record stats for {id}: {error}");
            }
        }
    }
}

// ---------- QR encoder (byte mode, ECC M, versions 1-10, SVG output) ----------

fn portal_qr_rs_blocks(version: usize) -> &'static [(usize, usize, usize)] {
    // (block count, total codewords per block, data codewords per block)
    match version {
        1 => &[(1, 26, 16)],
        2 => &[(1, 44, 28)],
        3 => &[(1, 70, 44)],
        4 => &[(2, 50, 32)],
        5 => &[(2, 67, 43)],
        6 => &[(4, 43, 27)],
        7 => &[(4, 49, 31)],
        8 => &[(2, 60, 38), (2, 61, 39)],
        9 => &[(3, 58, 36), (2, 59, 37)],
        10 => &[(4, 69, 43), (1, 70, 44)],
        _ => &[],
    }
}

fn portal_qr_data_codewords(version: usize) -> usize {
    portal_qr_rs_blocks(version)
        .iter()
        .map(|(count, _, data)| count * data)
        .sum()
}

fn portal_qr_capacity(version: usize) -> usize {
    let data = portal_qr_data_codewords(version);
    // 4-bit mode + 8-bit length (versions 1-9) or 16-bit length (10+).
    if version <= 9 {
        data.saturating_sub(2)
    } else {
        data.saturating_sub(3)
    }
}

fn portal_qr_alignment_positions(version: usize) -> &'static [usize] {
    match version {
        1 => &[],
        2 => &[6, 18],
        3 => &[6, 22],
        4 => &[6, 26],
        5 => &[6, 30],
        6 => &[6, 34],
        7 => &[6, 22, 38],
        8 => &[6, 24, 42],
        9 => &[6, 26, 46],
        10 => &[6, 28, 50],
        _ => &[],
    }
}

fn portal_gf_tables() -> ([u8; 512], [u8; 256]) {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x: u16 = 1;
    for (i, slot) in exp.iter_mut().take(255).enumerate() {
        *slot = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
    }
    for i in 255..512 {
        exp[i] = exp[i - 255];
    }
    (exp, log)
}

fn portal_gf_mul(a: u8, b: u8, exp: &[u8; 512], log: &[u8; 256]) -> u8 {
    if a == 0 || b == 0 {
        0
    } else {
        exp[log[a as usize] as usize + log[b as usize] as usize]
    }
}

fn portal_qr_generator(ec_count: usize, exp: &[u8; 512], log: &[u8; 256]) -> Vec<u8> {
    let mut poly = vec![1u8];
    for i in 0..ec_count {
        let alpha = exp[i];
        let mut next = vec![0u8; poly.len() + 1];
        for (j, &coef) in poly.iter().enumerate() {
            next[j] ^= coef;
            next[j + 1] ^= portal_gf_mul(coef, alpha, exp, log);
        }
        poly = next;
    }
    poly
}

fn portal_qr_ec_codewords(
    data: &[u8],
    ec_count: usize,
    exp: &[u8; 512],
    log: &[u8; 256],
) -> Vec<u8> {
    let generator = portal_qr_generator(ec_count, exp, log);
    let mut rem = vec![0u8; ec_count];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.remove(0);
        rem.push(0);
        if factor != 0 {
            for i in 0..ec_count {
                rem[i] ^= portal_gf_mul(generator[i + 1], factor, exp, log);
            }
        }
    }
    rem
}

fn portal_qr_bch(data: u32, generator: u32, generator_bits: u32) -> u32 {
    let degree = generator_bits - 1;
    let mut remainder = data << degree;
    while remainder != 0 {
        let top = 31 - remainder.leading_zeros();
        if top < degree {
            break;
        }
        remainder ^= generator << (top - degree);
    }
    (data << degree) | remainder
}

fn portal_qr_type_info(mask: usize) -> u32 {
    // ECC level M has format bits 00, so the 5 data bits are just the mask.
    portal_qr_bch(mask as u32, 0x537, 11) ^ 0x5412
}

fn portal_qr_type_number(version: usize) -> u32 {
    portal_qr_bch(version as u32, 0x1f25, 13)
}

fn portal_qr_mask(mask: usize, row: usize, col: usize) -> bool {
    match mask {
        0 => (row + col).is_multiple_of(2),
        1 => row.is_multiple_of(2),
        2 => col.is_multiple_of(3),
        3 => (row + col).is_multiple_of(3),
        4 => (row / 2 + col / 3).is_multiple_of(2),
        5 => (row * col) % 2 + (row * col) % 3 == 0,
        6 => ((row * col) % 2 + (row * col) % 3).is_multiple_of(2),
        7 => ((row + col) % 2 + (row * col) % 3).is_multiple_of(2),
        _ => false,
    }
}

fn portal_qr_setup_finder(modules: &mut [Vec<Option<bool>>], row: isize, col: isize) {
    let size = modules.len() as isize;
    for r in -1..=7 {
        for c in -1..=7 {
            let rr = row + r;
            let cc = col + c;
            if rr < 0 || cc < 0 || rr >= size || cc >= size {
                continue;
            }
            let dark = (0..=6).contains(&r)
                && (0..=6).contains(&c)
                && ((r == 0 || r == 6) && (0..=6).contains(&c)
                    || (c == 0 || c == 6) && (0..=6).contains(&r)
                    || (2..=4).contains(&r) && (2..=4).contains(&c));
            modules[rr as usize][cc as usize] = Some(dark);
        }
    }
}

fn portal_qr_setup_alignment(modules: &mut [Vec<Option<bool>>], version: usize) {
    let positions = portal_qr_alignment_positions(version);
    for &center_row in positions {
        for &center_col in positions {
            if modules[center_row][center_col].is_some() {
                continue;
            }
            for dr in -2isize..=2 {
                for dc in -2isize..=2 {
                    let r = (center_row as isize + dr) as usize;
                    let c = (center_col as isize + dc) as usize;
                    let dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
                    modules[r][c] = Some(dark);
                }
            }
        }
    }
}

fn portal_qr_setup_type_number(modules: &mut [Vec<Option<bool>>], version: usize) {
    if version < 7 {
        return;
    }
    let size = modules.len();
    let bits = portal_qr_type_number(version);
    for i in 0..18 {
        let dark = ((bits >> i) & 1) == 1;
        modules[i / 3][size - 11 + i % 3] = Some(dark);
        modules[size - 11 + i % 3][i / 3] = Some(dark);
    }
}

fn portal_qr_setup_type_info(modules: &mut [Vec<Option<bool>>], mask: usize) {
    let size = modules.len();
    let bits = portal_qr_type_info(mask);
    for i in 0..15 {
        let dark = ((bits >> i) & 1) == 1;
        let (r, c) = if i < 6 {
            (i, 8)
        } else if i < 8 {
            (i + 1, 8)
        } else {
            (size - 15 + i, 8)
        };
        modules[r][c] = Some(dark);
    }
    for i in 0..15 {
        let dark = ((bits >> i) & 1) == 1;
        let (r, c) = if i < 8 {
            (8, size - i - 1)
        } else if i < 9 {
            (8, 15 - i)
        } else {
            (8, 15 - i - 1)
        };
        modules[r][c] = Some(dark);
    }
    modules[size - 8][8] = Some(true);
}

fn portal_qr_base_matrix(version: usize, mask: usize) -> Vec<Vec<Option<bool>>> {
    let size = 17 + 4 * version;
    let mut modules = vec![vec![None; size]; size];
    let s = size as isize;
    portal_qr_setup_finder(&mut modules, 0, 0);
    portal_qr_setup_finder(&mut modules, 0, s - 7);
    portal_qr_setup_finder(&mut modules, s - 7, 0);
    portal_qr_setup_type_number(&mut modules, version);
    portal_qr_setup_alignment(&mut modules, version);
    for i in 8..size - 8 {
        if modules[i][6].is_none() {
            modules[i][6] = Some(i % 2 == 0);
        }
        if modules[6][i].is_none() {
            modules[6][i] = Some(i % 2 == 0);
        }
    }
    portal_qr_setup_type_info(&mut modules, mask);
    modules
}

fn portal_qr_map_data(modules: &mut [Vec<Option<bool>>], codewords: &[u8], mask: usize) {
    let size = modules.len() as isize;
    let mut inc: isize = -1;
    let mut row = size - 1;
    let mut col = size - 1;
    let mut byte_index = 0usize;
    let mut bit_index = 7i32;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        loop {
            for c in 0..2 {
                let cc = (col - c) as usize;
                let rr = row as usize;
                if modules[rr][cc].is_none() {
                    let dark = if byte_index < codewords.len() {
                        ((codewords[byte_index] >> bit_index) & 1) == 1
                    } else {
                        false
                    };
                    modules[rr][cc] = Some(dark ^ portal_qr_mask(mask, rr, cc));
                    bit_index -= 1;
                    if bit_index < 0 {
                        byte_index += 1;
                        bit_index = 7;
                    }
                }
            }
            row += inc;
            if row < 0 || row >= size {
                row -= inc;
                inc = -inc;
                break;
            }
        }
        col -= 2;
    }
}

#[allow(clippy::needless_range_loop)]
fn portal_qr_penalty(modules: &[Vec<bool>]) -> f64 {
    let size = modules.len();
    let mut score = 0.0;
    for row in 0..size {
        for col in 0..size {
            let dark = modules[row][col];
            let mut same = 0;
            for dr in -1isize..=1 {
                for dc in -1isize..=1 {
                    if dr == 0 && dc == 0 {
                        continue;
                    }
                    let r = row as isize + dr;
                    let c = col as isize + dc;
                    if r < 0 || c < 0 || r >= size as isize || c >= size as isize {
                        continue;
                    }
                    if modules[r as usize][c as usize] == dark {
                        same += 1;
                    }
                }
            }
            if same > 5 {
                score += 3.0 + (same - 5) as f64;
            }
        }
    }
    for row in 0..size - 1 {
        for col in 0..size - 1 {
            let count = modules[row][col] as u8
                + modules[row + 1][col] as u8
                + modules[row][col + 1] as u8
                + modules[row + 1][col + 1] as u8;
            if count == 0 || count == 4 {
                score += 3.0;
            }
        }
    }
    let finder_pattern = [true, false, true, true, true, false, true];
    for row in 0..size {
        for col in 0..=size - 7 {
            if (0..7).all(|i| modules[row][col + i] == finder_pattern[i]) {
                score += 40.0;
            }
        }
    }
    for col in 0..size {
        for row in 0..=size - 7 {
            if (0..7).all(|i| modules[row + i][col] == finder_pattern[i]) {
                score += 40.0;
            }
        }
    }
    let dark_count = modules
        .iter()
        .map(|row| row.iter().filter(|&&v| v).count())
        .sum::<usize>() as f64;
    let total = (size * size) as f64;
    let ratio = (100.0 * dark_count / total - 50.0).abs() / 5.0;
    score + ratio * 10.0
}

/// Build the byte-mode ECC-M QR matrix for `text`.
fn portal_qr_matrix(text: &str) -> Result<(usize, Vec<Vec<bool>>), String> {
    let bytes = text.as_bytes();
    let version = (1..=10)
        .find(|&v| bytes.len() <= portal_qr_capacity(v))
        .ok_or_else(|| {
            format!(
                "Text is too long for QR (max {} bytes)",
                portal_qr_capacity(10)
            )
        })?;
    let data_codewords = portal_qr_data_codewords(version);
    let capacity_bits = data_codewords * 8;
    let mut bits: Vec<bool> = Vec::with_capacity(capacity_bits);
    let push_bits = |bits: &mut Vec<bool>, value: u32, count: usize| {
        for i in (0..count).rev() {
            bits.push(((value >> i) & 1) == 1);
        }
    };
    push_bits(&mut bits, 0b0100, 4);
    push_bits(
        &mut bits,
        bytes.len() as u32,
        if version <= 9 { 8 } else { 16 },
    );
    for &byte in bytes {
        push_bits(&mut bits, byte as u32, 8);
    }
    let terminator = (capacity_bits - bits.len()).min(4);
    bits.extend(std::iter::repeat_n(false, terminator));
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut data = Vec::with_capacity(data_codewords);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        data.push(byte);
    }
    let mut pad = [0xECu8, 0x11].into_iter().cycle();
    while data.len() < data_codewords {
        data.push(pad.next().unwrap_or(0));
    }

    let (exp, log) = portal_gf_tables();
    let groups = portal_qr_rs_blocks(version);
    let mut block_data: Vec<Vec<u8>> = Vec::new();
    let mut block_ec: Vec<Vec<u8>> = Vec::new();
    let mut ec_count = 0usize;
    let mut offset = 0usize;
    for &(count, total, data_count) in groups {
        ec_count = total - data_count;
        for _ in 0..count {
            let slice = data[offset..offset + data_count].to_vec();
            offset += data_count;
            let ec = portal_qr_ec_codewords(&slice, ec_count, &exp, &log);
            block_data.push(slice);
            block_ec.push(ec);
        }
    }
    let max_data = block_data.iter().map(Vec::len).max().unwrap_or(0);
    let mut codewords = Vec::with_capacity(
        portal_qr_rs_blocks(version)
            .iter()
            .map(|(c, t, _)| c * t)
            .sum(),
    );
    for i in 0..max_data {
        for block in &block_data {
            if let Some(&byte) = block.get(i) {
                codewords.push(byte);
            }
        }
    }
    for i in 0..ec_count {
        for block in &block_ec {
            if let Some(&byte) = block.get(i) {
                codewords.push(byte);
            }
        }
    }

    let mut best: Option<(f64, Vec<Vec<bool>>)> = None;
    for mask in 0..8 {
        let mut modules = portal_qr_base_matrix(version, mask);
        portal_qr_map_data(&mut modules, &codewords, mask);
        let matrix: Vec<Vec<bool>> = modules
            .into_iter()
            .map(|row| row.into_iter().map(|v| v.unwrap_or(false)).collect())
            .collect();
        let score = portal_qr_penalty(&matrix);
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score < *best_score)
        {
            best = Some((score, matrix));
        }
    }
    let size = 17 + 4 * version;
    Ok((
        version,
        best.map(|(_, m)| m)
            .unwrap_or_else(|| vec![vec![false; size]; size]),
    ))
}

fn portal_qr_svg(text: &str) -> Result<String, String> {
    let (version, matrix) = portal_qr_matrix(text)?;
    let size = matrix.len();
    let border = 4usize;
    let dim = size + border * 2;
    let mut path = String::new();
    for (row, modules) in matrix.iter().enumerate() {
        for (col, &dark) in modules.iter().enumerate() {
            if dark {
                path.push_str(&format!("M{} {}h1v1h-1z", col + border, row + border));
            }
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {dim} {dim}\" width=\"{dim}\" height=\"{dim}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"QR code\">\
         <rect width=\"{dim}\" height=\"{dim}\" fill=\"#ffffff\"/>\
         <path d=\"{path}\" fill=\"#000000\"/>\
         </svg><!-- qr version {version} -->"
    ))
}

// ---------- Portal API helpers: suggestions, NL intent, CRUD ----------

#[derive(Debug, Clone, Serialize)]
struct PortalSuggestion {
    port: u16,
    title: String,
    subtitle: String,
    target_service: Option<String>,
    suggested_name: String,
    kind: String,
}

fn portal_next_free_name(conn: &Connection, base: &str) -> String {
    let existing: HashSet<String> = portal_list_tunnels(conn)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|t| [t.id, t.name])
        .collect();
    if valid_portal_name(base) && !existing.contains(base) {
        return base.to_string();
    }
    let truncated: String = base.chars().take(28).collect();
    for suffix in 2..1000 {
        let candidate = format!("{}-{}", truncated.trim_end_matches('-'), suffix);
        if valid_portal_name(&candidate) && !existing.contains(&candidate) {
            return candidate;
        }
    }
    base.to_string()
}

fn portal_build_suggestions(conn: &Connection, listening: &HashSet<u16>) -> Vec<PortalSuggestion> {
    let tunnels = portal_list_tunnels(conn).unwrap_or_default();
    let mut tunneled_ports: HashSet<u16> = HashSet::new();
    for tunnel in &tunnels {
        tunneled_ports.insert(tunnel.local_port);
        for route in &tunnel.routes {
            tunneled_ports.insert(route.port);
        }
    }
    let mut suggestions = Vec::new();
    let mut seen_ports: HashSet<u16> = HashSet::new();
    for app in APP_REGISTRY {
        let Some(port) = app.port else {
            continue;
        };
        if matches!(app.id, "dashboard" | "asf-erp-tunnel")
            || port == 4040
            || port == 8080
            || tunneled_ports.contains(&port)
            || !listening.contains(&port)
            || !seen_ports.insert(port)
        {
            continue;
        }
        suggestions.push(PortalSuggestion {
            port,
            title: app.name.to_string(),
            subtitle: app.description.to_string(),
            target_service: Some(app.id.to_string()),
            suggested_name: portal_next_free_name(conn, app.id),
            kind: "service".into(),
        });
    }
    let mut unknown_ports: Vec<u16> = listening
        .iter()
        .copied()
        .filter(|port| {
            (1..=32768).contains(port)
                && *port != 4040
                && *port != 8080
                && !tunneled_ports.contains(port)
                && !seen_ports.contains(port)
                && !APP_REGISTRY.iter().any(|app| app.port == Some(*port))
        })
        .collect();
    unknown_ports.sort_unstable();
    for port in unknown_ports {
        suggestions.push(PortalSuggestion {
            port,
            title: format!("Port {port}"),
            subtitle: "Listening service — create a tunnel to share it".into(),
            target_service: None,
            suggested_name: portal_next_free_name(conn, &format!("port-{port}")),
            kind: "port".into(),
        });
    }
    suggestions.sort_by_key(|s| (s.kind != "service", s.port));
    suggestions
}

fn portal_candidate_providers(
    auth_type: &str,
    auth_config: &serde_json::Value,
) -> Vec<&'static str> {
    let password_len = auth_config
        .get("password")
        .and_then(|v| v.as_str())
        .map(|p| p.chars().count())
        .unwrap_or(0);
    let mut candidates = Vec::new();
    for provider in PORTAL_PROVIDERS {
        if !portal_provider_ready(provider) {
            continue;
        }
        let allowed = match auth_type {
            "oauth" => *provider == "ngrok",
            "ip" => matches!(*provider, "ngrok" | "cloudflare"),
            "basic" => *provider != "ngrok" || password_len >= 8,
            _ => true,
        };
        if allowed {
            candidates.push(*provider);
        }
    }
    candidates
}

#[derive(Debug)]
struct PortalOpError {
    status: StatusCode,
    message: String,
}

impl PortalOpError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

async fn portal_view_by_id(state: &Arc<AppState>, id: &str) -> Option<TunnelView> {
    let tunnel = {
        let store = state.portal_store.lock().await;
        portal_get_tunnel(&store.conn, id).ok().flatten()
    }?;
    let runtime = state.portal.lock().await;
    Some(portal_build_view(&tunnel, runtime.entries.get(id)))
}

async fn portal_create_tunnel(
    state: &Arc<AppState>,
    input: PortalTunnelInput,
) -> Result<TunnelView, PortalOpError> {
    let now = portal_now_secs();
    let tunnel = {
        let store = state.portal_store.lock().await;
        let existing = portal_list_tunnels(&store.conn).map_err(|e| {
            PortalOpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("database error: {e}"),
            )
        })?;
        if existing.len() >= PORTAL_MAX_TUNNELS {
            return Err(PortalOpError::new(
                StatusCode::CONFLICT,
                format!("Maximum of {PORTAL_MAX_TUNNELS} tunnels reached"),
            ));
        }
        let tunnel = portal_build_tunnel(&input, None, now)
            .map_err(|e| PortalOpError::new(StatusCode::BAD_REQUEST, e))?;
        if existing
            .iter()
            .any(|t| t.name == tunnel.name || t.id == tunnel.id)
        {
            return Err(PortalOpError::new(
                StatusCode::CONFLICT,
                format!("A tunnel named '{}' already exists", tunnel.name),
            ));
        }
        portal_insert_tunnel(&store.conn, &tunnel).map_err(|e| {
            PortalOpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("database error: {e}"),
            )
        })?;
        let _ = portal_record_event(
            &store.conn,
            &tunnel.id,
            "created",
            &format!("Tunnel created via {}", tunnel.provider),
        );
        tunnel
    };
    portal_view_by_id(state, &tunnel.id).await.ok_or_else(|| {
        PortalOpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Tunnel was created but could not be read back",
        )
    })
}

async fn portal_update_tunnel(
    state: &Arc<AppState>,
    id: &str,
    input: PortalTunnelInput,
) -> Result<TunnelView, PortalOpError> {
    let now = portal_now_secs();
    let target_changed;
    let tunnel = {
        let store = state.portal_store.lock().await;
        let existing = portal_get_tunnel(&store.conn, id)
            .map_err(|e| {
                PortalOpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {e}"),
                )
            })?
            .ok_or_else(|| {
                PortalOpError::new(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"))
            })?;
        let tunnel = portal_build_tunnel(&input, Some(&existing), now)
            .map_err(|e| PortalOpError::new(StatusCode::BAD_REQUEST, e))?;
        let all = portal_list_tunnels(&store.conn).unwrap_or_default();
        if all
            .iter()
            .any(|t| t.id != id && (t.name == tunnel.name || t.id == tunnel.name))
        {
            return Err(PortalOpError::new(
                StatusCode::CONFLICT,
                format!("A tunnel named '{}' already exists", tunnel.name),
            ));
        }
        target_changed = existing.target_service != tunnel.target_service;
        portal_update_tunnel_row(&store.conn, &tunnel).map_err(|e| {
            PortalOpError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("database error: {e}"),
            )
        })?;
        let _ = portal_record_event(
            &store.conn,
            &tunnel.id,
            "updated",
            "Tunnel configuration updated",
        );
        tunnel
    };
    if target_changed {
        let mut runtime = state.portal.lock().await;
        if let Some(entry) = runtime.entries.get_mut(id) {
            entry.service_was_active = None;
        }
    }
    portal_view_by_id(state, &tunnel.id).await.ok_or_else(|| {
        PortalOpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Tunnel was updated but could not be read back",
        )
    })
}

async fn portal_delete_tunnel(state: &Arc<AppState>, id: &str) -> Result<String, PortalOpError> {
    let name = {
        let store = state.portal_store.lock().await;
        let existing = portal_get_tunnel(&store.conn, id)
            .map_err(|e| {
                PortalOpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {e}"),
                )
            })?
            .ok_or_else(|| {
                PortalOpError::new(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"))
            })?;
        let _ = portal_delete_tunnel_row(&store.conn, id);
        let _ = store
            .conn
            .execute("DELETE FROM tunnel_stats WHERE tunnel_id = ?1", [id]);
        let _ = store
            .conn
            .execute("DELETE FROM tunnel_events WHERE tunnel_id = ?1", [id]);
        existing.name
    };
    let entry = {
        let mut runtime = state.portal.lock().await;
        runtime.entries.remove(id)
    };
    if let Some(entry) = entry {
        portal_teardown_handles(entry.child, entry.proxy_handle).await;
    }
    Ok(name)
}

async fn portal_stop_tunnel(
    state: &Arc<AppState>,
    id: &str,
) -> Result<(TunnelView, String), PortalOpError> {
    let name = {
        let store = state.portal_store.lock().await;
        let existing = portal_get_tunnel(&store.conn, id)
            .map_err(|e| {
                PortalOpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {e}"),
                )
            })?
            .ok_or_else(|| {
                PortalOpError::new(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"))
            })?;
        existing.name
    };
    {
        let mut runtime = state.portal.lock().await;
        let entry = runtime.entries.entry(id.to_string()).or_default();
        entry.manually_stopped = true;
        entry.request_start = false;
        entry.restart_requested = false;
        entry.next_restart_at = None;
        entry.consecutive_failures = 0;
        entry.last_error = None;
    }
    portal_teardown_entry(&state.portal, id).await;
    {
        let mut runtime = state.portal.lock().await;
        let entry = runtime.entries.entry(id.to_string()).or_default();
        entry.status = "stopped".into();
        entry.health = "unknown".into();
        entry.health_fails = 0;
        entry.health_latency_ms = None;
        entry.public_url = None;
        entry.inspector_url = None;
        entry.last_health_at = None;
    }
    portal_log_event(state, id, "stopped", "Tunnel stopped manually").await;
    let view = portal_view_by_id(state, id).await.ok_or_else(|| {
        PortalOpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Tunnel could not be read back",
        )
    })?;
    Ok((view, format!("Stopped tunnel '{name}'")))
}

async fn portal_start_tunnel(
    state: &Arc<AppState>,
    id: &str,
) -> Result<(TunnelView, String), PortalOpError> {
    let name = {
        let store = state.portal_store.lock().await;
        let existing = portal_get_tunnel(&store.conn, id)
            .map_err(|e| {
                PortalOpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {e}"),
                )
            })?
            .ok_or_else(|| {
                PortalOpError::new(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"))
            })?;
        existing.name
    };
    let already_running = {
        let mut runtime = state.portal.lock().await;
        let entry = runtime.entries.entry(id.to_string()).or_default();
        let running = entry.child.is_some();
        if !running {
            entry.manually_stopped = false;
            entry.request_start = true;
            entry.restart_requested = false;
            entry.next_restart_at = None;
            entry.consecutive_failures = 0;
            entry.last_error = None;
            entry.status = "starting".into();
            entry.health = "unknown".into();
        }
        running
    };
    let view = portal_view_by_id(state, id).await.ok_or_else(|| {
        PortalOpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Tunnel could not be read back",
        )
    })?;
    if already_running {
        Ok((view, format!("Tunnel '{name}' is already running")))
    } else {
        Ok((view, format!("Start requested for tunnel '{name}'")))
    }
}

async fn portal_restart_tunnel(
    state: &Arc<AppState>,
    id: &str,
) -> Result<(TunnelView, String), PortalOpError> {
    let name = {
        let store = state.portal_store.lock().await;
        let existing = portal_get_tunnel(&store.conn, id)
            .map_err(|e| {
                PortalOpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {e}"),
                )
            })?
            .ok_or_else(|| {
                PortalOpError::new(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"))
            })?;
        existing.name
    };
    {
        let mut runtime = state.portal.lock().await;
        let entry = runtime.entries.entry(id.to_string()).or_default();
        let had_process = entry.child.is_some() || entry.proxy_handle.is_some();
        entry.manually_stopped = false;
        entry.request_start = true;
        entry.restart_requested = had_process;
        entry.next_restart_at = None;
        entry.consecutive_failures = 0;
        entry.last_error = None;
        entry.status = "starting".into();
    }
    let view = portal_view_by_id(state, id).await.ok_or_else(|| {
        PortalOpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Tunnel could not be read back",
        )
    })?;
    Ok((view, format!("Restart requested for tunnel '{name}'")))
}

// ---------- Natural-language tunnel commands (pattern based) ----------

#[derive(Debug, Clone)]
struct PortalIntent {
    action: String,
    input: Option<PortalTunnelInput>,
    tunnel_id: Option<String>,
    confidence: f64,
    summary: String,
}

fn portal_tokenize(raw: &str) -> Vec<String> {
    raw.replace(',', " ")
        .split_whitespace()
        .map(|token| {
            let token = token.trim_matches(|c: char| {
                matches!(c, ';' | '!' | '?' | '"' | '\'' | '`' | '(' | ')')
            });
            let mut token = token.to_string();
            while token.ends_with('.') {
                token.pop();
            }
            token
        })
        .filter(|token| !token.is_empty())
        .collect()
}

fn portal_phrase_index(tokens_lower: &[String], phrase: &str) -> Option<usize> {
    let parts: Vec<&str> = phrase.split_whitespace().collect();
    if parts.is_empty() || parts.len() > tokens_lower.len() {
        return None;
    }
    tokens_lower
        .windows(parts.len())
        .position(|window| window.iter().zip(&parts).all(|(word, part)| word == part))
}

fn portal_ttl_unit_minutes(unit: &str, amount: u64) -> Option<u64> {
    let multiplier = match unit {
        "s" | "sec" | "secs" | "second" | "seconds" => return Some(amount.div_ceil(60).max(1)),
        "m" | "min" | "mins" | "minute" | "minutes" => 1,
        "h" | "hr" | "hrs" | "hour" | "hours" => 60,
        "d" | "day" | "days" => 1440,
        _ => return None,
    };
    amount.checked_mul(multiplier)
}

fn portal_parse_ttl(
    tokens_lower: &[String],
    consumed: &mut HashSet<usize>,
) -> Result<Option<u64>, String> {
    let mut ttl: Option<u64> = None;
    let mut index = 0usize;
    while index < tokens_lower.len() {
        if consumed.contains(&index) {
            index += 1;
            continue;
        }
        let token = &tokens_lower[index];
        let mut found: Option<(u64, usize)> = None;
        if token.chars().all(|c| c.is_ascii_digit()) && !token.is_empty() {
            if let Some(unit) = tokens_lower.get(index + 1) {
                if let Ok(amount) = token.parse::<u64>() {
                    if let Some(minutes) = portal_ttl_unit_minutes(unit, amount) {
                        found = Some((minutes, index + 1));
                    }
                }
            }
        } else {
            let digits_end = token
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(token.len());
            if digits_end > 0 && digits_end < token.len() {
                let (digits, unit) = token.split_at(digits_end);
                if let Ok(amount) = digits.parse::<u64>() {
                    if let Some(minutes) = portal_ttl_unit_minutes(unit, amount) {
                        found = Some((minutes, index));
                    }
                }
            }
        }
        if let Some((minutes, end_index)) = found {
            if minutes == 0 || minutes > PORTAL_MAX_EXPIRY_MINUTES {
                return Err(format!(
                    "Expiry must be between 1 minute and {PORTAL_MAX_EXPIRY_MINUTES} minutes"
                ));
            }
            ttl = Some(ttl.unwrap_or(0).saturating_add(minutes));
            for idx in index..=end_index {
                consumed.insert(idx);
            }
            if index > 0 && tokens_lower[index - 1] == "for" {
                consumed.insert(index - 1);
            }
            index = end_index + 1;
            continue;
        }
        index += 1;
    }
    Ok(ttl)
}

fn portal_detect_target(tokens_lower: &[String]) -> Option<&'static str> {
    const ALIASES: &[(&str, &[&str])] = &[
        ("asf-erp", &["asf-erp", "asf erp", "asferp", "erp"]),
        ("dashboard", &["dashboard", "system dashboard"]),
        ("texrp", &["texrp", "tex-rp", "tex rp"]),
        ("9remote", &["9remote", "9-remote", "9 remote"]),
        ("hermes", &["hermes", "hermes gateway"]),
        ("freeflow", &["freeflow", "free flow"]),
    ];
    let mut best: Option<(usize, &'static str)> = None;
    for (id, aliases) in ALIASES {
        let first = aliases
            .iter()
            .filter_map(|alias| portal_phrase_index(tokens_lower, alias))
            .min();
        if let Some(index) = first {
            if best.is_none_or(|(best_index, _)| index < best_index) {
                best = Some((index, id));
            }
        }
    }
    best.map(|(_, id)| id)
}

fn portal_parse_intent(raw: &str) -> Result<PortalIntent, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("Command is empty".into());
    }
    if text.len() > 500 {
        return Err("Command is too long (max 500 chars)".into());
    }
    let lower_full = text.to_ascii_lowercase();
    let tokens = portal_tokenize(text);
    if tokens.is_empty() {
        return Err("Command is empty".into());
    }
    let tokens_lower: Vec<String> = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();

    // Read/list commands.
    let list_phrases = [
        "list tunnels",
        "list my tunnels",
        "list all tunnels",
        "show tunnels",
        "show all tunnels",
        "show my tunnels",
        "what's exposed",
        "whats exposed",
        "what is exposed",
        "what is currently exposed",
        "tunnel status",
        "portal status",
        "show portal",
    ];
    let list_verb = matches!(
        tokens_lower.first().map(String::as_str),
        Some("tunnels" | "ls" | "list" | "status")
    );
    if (list_phrases
        .iter()
        .any(|phrase| lower_full.contains(phrase))
        || list_verb)
        && (tokens_lower.first().map(String::as_str) != Some("list")
            || tokens_lower
                .iter()
                .any(|t| t.contains("tunnel") || t == "portal")
            || tokens_lower.len() == 1)
    {
        return Ok(PortalIntent {
            action: "list".into(),
            input: None,
            tunnel_id: None,
            confidence: 0.99,
            summary: "List all tunnels".into(),
        });
    }

    // Stop/start all.
    let all_control = tokens_lower.iter().any(|t| t == "all" || t == "everything");
    if tokens_lower.first().map(String::as_str) == Some("stop") && all_control {
        return Ok(PortalIntent {
            action: "stop_all".into(),
            input: None,
            tunnel_id: None,
            confidence: 0.98,
            summary: "Stop all tunnels".into(),
        });
    }
    if tokens_lower.first().map(String::as_str) == Some("start") && all_control {
        return Ok(PortalIntent {
            action: "start_all".into(),
            input: None,
            tunnel_id: None,
            confidence: 0.98,
            summary: "Start all tunnels".into(),
        });
    }

    // Single-tunnel control commands.
    let first = tokens_lower[0].as_str();
    let control_action = match first {
        "start" => Some("start"),
        "stop" | "shutdown" | "kill" => Some("stop"),
        "restart" | "recycle" => Some("restart"),
        "delete" | "remove" | "destroy" | "teardown" => Some("delete"),
        _ => None,
    };
    if let Some(action) = control_action {
        let target = tokens_lower[1..]
            .iter()
            .find(|token| !matches!(token.as_str(), "tunnel" | "the" | "my" | "portal" | "a"));
        let Some(target) = target else {
            return Err("Which tunnel? For example: 'restart erp' or 'stop all tunnels'".into());
        };
        if !valid_portal_name(target) {
            return Err(format!("'{target}' is not a valid tunnel name"));
        }
        return Ok(PortalIntent {
            action: action.into(),
            input: None,
            tunnel_id: Some(target.clone()),
            confidence: 0.97,
            summary: format!("{} tunnel '{}'", action, target),
        });
    }

    // Create/expose commands.
    let create_trigger = ["expose", "tunnel", "share", "publish", "open"]
        .iter()
        .any(|word| tokens_lower.iter().any(|t| t == word));
    if !create_trigger {
        return Err(
            "I didn't understand that. Try: 'expose port 3000 for 2 hours', 'expose erp with password secret123', 'restart erp', 'list tunnels', or 'stop all tunnels'".into(),
        );
    }

    let mut consumed: HashSet<usize> = HashSet::new();
    let ttl = portal_parse_ttl(&tokens_lower, &mut consumed)?;

    // IP allowlist.
    let allow_trigger = tokens_lower.iter().any(|t| {
        t.starts_with("allow")
            || matches!(t.as_str(), "whitelist" | "cidr" | "cidrs" | "ip" | "ips")
    });
    let mut allowlist: Option<Vec<String>> = None;
    if allow_trigger {
        let mut allowed = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            if consumed.contains(&index) {
                continue;
            }
            if portal_parse_cidr(token).is_some() {
                allowed.push(token.clone());
                consumed.insert(index);
            }
        }
        if allowed.is_empty() {
            return Err(
                "IP allowlist needs at least one IP or CIDR, e.g. 'expose erp allow 1.2.3.4'"
                    .into(),
            );
        }
        allowlist = Some(allowed);
    }

    // OAuth.
    let oauth_trigger = tokens_lower
        .iter()
        .any(|t| matches!(t.as_str(), "oauth" | "sso" | "login" | "signin" | "sign-in"));
    let oauth_provider = if oauth_trigger {
        let provider = tokens_lower
            .iter()
            .find(|t| PORTAL_OAUTH_PROVIDERS.contains(&t.as_str()))
            .cloned()
            .ok_or_else(|| {
                format!(
                    "OAuth needs a provider: {}",
                    PORTAL_OAUTH_PROVIDERS.join(", ")
                )
            })?;
        Some(provider)
    } else {
        None
    };

    // Basic auth (password / basic).
    let basic_trigger = tokens_lower.iter().any(|t| {
        matches!(
            t.as_str(),
            "password" | "passwd" | "pass" | "basic" | "basic-auth"
        ) || t.starts_with("password=")
    });
    let mut basic_creds: Option<(String, String)> = None;
    if basic_trigger {
        let mut username = "admin".to_string();
        let mut password: Option<String> = None;
        let mut index = 0usize;
        while index < tokens_lower.len() {
            if consumed.contains(&index) {
                index += 1;
                continue;
            }
            let token_lower = tokens_lower[index].as_str();
            if token_lower == "username" || token_lower == "user" {
                if let Some(next) = tokens.get(index + 1) {
                    username = next.clone();
                    consumed.insert(index + 1);
                    consumed.insert(index);
                    index += 2;
                    continue;
                }
            }
            if let Some(value) = tokens_lower[index].strip_prefix("username=") {
                username = tokens[index][9..].to_string();
                let _ = value;
                consumed.insert(index);
            } else if let Some(value) = tokens[index].strip_prefix("password=") {
                if value.is_empty() {
                    return Err("Password value is missing after 'password='".into());
                }
                password = Some(value.to_string());
                consumed.insert(index);
            } else if matches!(token_lower, "password" | "passwd" | "pass") {
                let Some(value) = tokens.get(index + 1) else {
                    return Err("Password value is missing (e.g. 'with password secret123')".into());
                };
                if password.is_none() {
                    password = Some(value.clone());
                }
                consumed.insert(index);
                consumed.insert(index + 1);
                index += 2;
                continue;
            } else if matches!(token_lower, "basic" | "basic-auth" | "basicauth") {
                let mut cred_index = index + 1;
                if tokens_lower.get(cred_index).map(String::as_str) == Some("auth") {
                    consumed.insert(cred_index);
                    cred_index += 1;
                }
                if let Some(next) = tokens.get(cred_index) {
                    if next.contains(':') && !next.contains('/') && next.matches(':').count() == 1 {
                        let (user, pass) = next.split_once(':').unwrap_or(("", ""));
                        if !user.is_empty() && !pass.is_empty() {
                            username = user.to_string();
                            password = Some(pass.to_string());
                            consumed.insert(cred_index);
                        }
                    }
                }
                consumed.insert(index);
            }
            index += 1;
        }
        let Some(password) = password else {
            return Err(
                "Basic auth needs a password (e.g. 'with password secret123' or 'with basic auth admin:secret123')".into(),
            );
        };
        basic_creds = Some((username, password));
    }

    let auth_kinds = [
        oauth_provider.is_some(),
        allowlist.is_some(),
        basic_creds.is_some(),
    ]
    .into_iter()
    .filter(|v| *v)
    .count();
    if auth_kinds > 1 {
        return Err("Specify only one auth method (password, oauth, or IP allowlist)".into());
    }

    // Provider.
    let provider = tokens_lower.iter().find_map(|t| match t.as_str() {
        "ngrok" => Some("ngrok"),
        "cloudflare" | "cloudflared" | "trycloudflare" => Some("cloudflare"),
        "localhost.run" | "localhostrun" | "lhr" | "lhr.life" => Some("localhost.run"),
        "bore" | "bore.pub" => Some("bore"),
        _ => None,
    });

    let target_service = portal_detect_target(&tokens_lower).map(str::to_string);

    // Explicit name ("as erp", "named erp", "called erp").
    let mut name: Option<String> = None;
    for (index, token) in tokens_lower.iter().enumerate() {
        if matches!(token.as_str(), "as" | "named" | "called") && !consumed.contains(&index) {
            if let Some(next) = tokens.get(index + 1) {
                if !consumed.contains(&(index + 1)) {
                    name = Some(next.to_ascii_lowercase());
                    consumed.insert(index + 1);
                    consumed.insert(index);
                }
            }
        }
    }

    // Port: explicit "port N" / "on N" / "localhost:N" first, then a lone number.
    let mut port: Option<u16> = None;
    let parse_port_number = |value: &str| -> Result<u16, String> {
        let parsed = value
            .parse::<u32>()
            .map_err(|_| format!("Invalid port '{value}'"))?;
        if !(1..=65535).contains(&parsed) {
            return Err(format!("Port '{value}' must be between 1 and 65535"));
        }
        Ok(parsed as u16)
    };
    'port_scan: for index in 0..tokens_lower.len() {
        if consumed.contains(&index) {
            continue;
        }
        let token = tokens_lower[index].as_str();
        if token == "port" || token == "on" {
            let mut next_index = index + 1;
            if token == "on" && tokens_lower.get(next_index).map(String::as_str) == Some("port") {
                next_index += 1;
            }
            if let Some(next) = tokens_lower.get(next_index) {
                if !consumed.contains(&next_index) && next.chars().all(|c| c.is_ascii_digit()) {
                    port = Some(parse_port_number(next)?);
                    consumed.insert(next_index);
                    break 'port_scan;
                }
            }
        }
        if let Some(value) = token.strip_prefix("port=") {
            port = Some(parse_port_number(value)?);
            consumed.insert(index);
            break 'port_scan;
        }
        for prefix in ["localhost:", "127.0.0.1:", "0.0.0.0:"] {
            if let Some(value) = token.strip_prefix(prefix) {
                if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) {
                    port = Some(parse_port_number(value)?);
                    consumed.insert(index);
                    break 'port_scan;
                }
            }
        }
        if token.starts_with("http://") || token.starts_with("https://") {
            if let Some((_, tail)) = token.rsplit_once(':') {
                if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
                    port = Some(parse_port_number(tail)?);
                    consumed.insert(index);
                    break 'port_scan;
                }
            }
        }
    }
    if port.is_none() {
        for (index, token) in tokens_lower.iter().enumerate() {
            if consumed.contains(&index) {
                continue;
            }
            let token = token.as_str();
            if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()) {
                let parsed = token
                    .parse::<u32>()
                    .map_err(|_| format!("Invalid port '{token}'"))?;
                if parsed == 0 || parsed > 65535 {
                    return Err(format!("Port '{token}' must be between 1 and 65535"));
                }
                port = Some(parsed as u16);
                break;
            }
        }
    }

    // Match a port to a known service when possible.
    let mut target_service = target_service;
    if target_service.is_none() {
        if let Some(found_port) = port {
            target_service = APP_REGISTRY
                .iter()
                .find(|app| app.port == Some(found_port) && app.id != "asf-erp-tunnel")
                .map(|app| app.id.to_string());
        }
    }
    if port.is_none() {
        port = target_service
            .as_deref()
            .and_then(portal_target_app)
            .and_then(|app| app.port);
    }
    let Some(port) = port else {
        return Err(
            "Include a port or a known service, e.g. 'expose port 3000' or 'expose erp'".into(),
        );
    };
    let name = name.unwrap_or_else(|| {
        target_service
            .clone()
            .filter(|id| valid_portal_name(id))
            .unwrap_or_else(|| format!("port-{port}"))
    });

    let (auth_type, auth_config, auth_summary) = if let Some(oauth_provider) = oauth_provider {
        (
            "oauth",
            serde_json::json!({ "provider": oauth_provider }),
            format!("{} OAuth", oauth_provider),
        )
    } else if let Some(allow) = allowlist {
        let count = allow.len();
        (
            "ip",
            serde_json::json!({ "allow": allow }),
            format!(
                "IP allowlist ({count} CIDR{})",
                if count == 1 { "" } else { "s" }
            ),
        )
    } else if let Some((username, password)) = basic_creds {
        (
            "basic",
            serde_json::json!({ "username": username, "password": password }),
            "basic auth".to_string(),
        )
    } else {
        ("none", serde_json::json!({}), "no auth".to_string())
    };

    let mut summary = format!("Expose port {port} as '{name}'");
    if let Some(service) = &target_service {
        if let Some(app) = portal_target_app(service) {
            summary = format!("Expose {} ({}) as '{}'", app.name, port, name);
        }
    }
    summary.push_str(" with ");
    summary.push_str(&auth_summary);
    if let Some(provider) = provider {
        summary.push_str(&format!(" via {provider}"));
    }
    if let Some(minutes) = ttl {
        summary.push_str(&format!(" for {minutes} min"));
    }

    Ok(PortalIntent {
        action: "create".into(),
        input: Some(PortalTunnelInput {
            name: Some(name),
            provider: provider.map(str::to_string),
            local_port: Some(port),
            target_service,
            subdomain: None,
            custom_domain: None,
            auth_type: Some(auth_type.to_string()),
            auth_config: Some(auth_config),
            routes: None,
            scheme: None,
            auto_start: None,
            expires_in_minutes: ttl,
            expires_at: None,
            clear_expiry: None,
        }),
        tunnel_id: None,
        confidence: 0.95,
        summary,
    })
}

// ---------- Portal REST handlers ----------

fn portal_json_response(status: StatusCode, body: serde_json::Value) -> Response {
    let mut response = axum::Json(body).into_response();
    *response.status_mut() = status;
    response
}

fn portal_error(status: StatusCode, message: impl Into<String>) -> Response {
    portal_json_response(
        status,
        serde_json::json!({ "success": false, "message": message.into() }),
    )
}

fn portal_op_error(error: PortalOpError) -> Response {
    portal_error(error.status, error.message)
}

fn portal_require_csrf(headers: &HeaderMap) -> Result<(), Response> {
    if csrf_ok(headers) {
        Ok(())
    } else {
        Err(portal_error(
            StatusCode::FORBIDDEN,
            "Missing required header (X-Requested-With or X-CSRF-Token)",
        ))
    }
}

fn portal_valid_id(id: &str) -> bool {
    valid_portal_name(id)
}

fn portal_intent_params(intent: &PortalIntent) -> serde_json::Value {
    if let Some(input) = &intent.input {
        let mut value = serde_json::to_value(input).unwrap_or_else(|_| serde_json::json!({}));
        if let (Some(object), Some(auth_type)) = (value.as_object_mut(), input.auth_type.as_deref())
        {
            if let Some(config) = object.get("auth_config").cloned() {
                let mut redacted = portal_redact_config(auth_type, &config);
                if auth_type == "basic" {
                    if let Some(obj) = redacted.as_object_mut() {
                        obj.remove("password");
                    }
                }
                object.insert("auth_config".into(), redacted);
            }
        }
        value
    } else if let Some(id) = &intent.tunnel_id {
        serde_json::json!({ "id": id })
    } else {
        serde_json::json!({})
    }
}

async fn portal_run_intent(
    state: &Arc<AppState>,
    intent: &PortalIntent,
) -> Result<serde_json::Value, PortalOpError> {
    match intent.action.as_str() {
        "list" => {
            let tunnels = portal_views(state).await;
            Ok(serde_json::json!({
                "message": format!("{} tunnel{} configured", tunnels.len(), if tunnels.len() == 1 { "" } else { "s" }),
                "tunnels": tunnels,
            }))
        }
        "create" => {
            let mut input = intent.input.clone().ok_or_else(|| {
                PortalOpError::new(StatusCode::BAD_REQUEST, "Missing tunnel parameters")
            })?;
            if input.provider.is_none() {
                let auth_type = input.auth_type.clone().unwrap_or_else(|| "none".into());
                let auth_config = input
                    .auth_config
                    .clone()
                    .unwrap_or_else(|| serde_json::json!({}));
                let candidates = portal_candidate_providers(&auth_type, &auth_config);
                if candidates.is_empty() {
                    return Err(PortalOpError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "No ready tunnel provider. Install cloudflared or bore, or configure ngrok in ~/.config/portal/ngrok.env",
                    ));
                }
                let mut last_error: Option<PortalOpError> = None;
                for provider in candidates {
                    input.provider = Some(provider.to_string());
                    match portal_create_tunnel(state, input.clone()).await {
                        Ok(view) => {
                            return Ok(serde_json::json!({
                                "message": format!("Tunnel '{}' created via {}", view.name, view.provider),
                                "tunnel": view,
                            }));
                        }
                        Err(error) if error.status == StatusCode::BAD_REQUEST => {
                            last_error = Some(error);
                        }
                        Err(error) => return Err(error),
                    }
                }
                return Err(last_error.unwrap_or_else(|| {
                    PortalOpError::new(
                        StatusCode::BAD_REQUEST,
                        "Could not create tunnel with any provider",
                    )
                }));
            }
            let view = portal_create_tunnel(state, input).await?;
            Ok(serde_json::json!({
                "message": format!("Tunnel '{}' created via {}", view.name, view.provider),
                "tunnel": view,
            }))
        }
        "start" | "stop" | "restart" => {
            let id = intent
                .tunnel_id
                .as_deref()
                .ok_or_else(|| PortalOpError::new(StatusCode::BAD_REQUEST, "Missing tunnel id"))?;
            let (view, message) = match intent.action.as_str() {
                "start" => portal_start_tunnel(state, id).await?,
                "stop" => portal_stop_tunnel(state, id).await?,
                _ => portal_restart_tunnel(state, id).await?,
            };
            Ok(serde_json::json!({ "message": message, "tunnel": view }))
        }
        "delete" => {
            let id = intent
                .tunnel_id
                .as_deref()
                .ok_or_else(|| PortalOpError::new(StatusCode::BAD_REQUEST, "Missing tunnel id"))?;
            let name = portal_delete_tunnel(state, id).await?;
            Ok(serde_json::json!({
                "message": format!("Deleted tunnel '{name}'"),
                "deleted": id,
            }))
        }
        "stop_all" | "start_all" => {
            let ids: Vec<String> = {
                let store = state.portal_store.lock().await;
                portal_list_tunnels(&store.conn)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|tunnel| tunnel.id)
                    .collect()
            };
            let mut changed = 0usize;
            for id in &ids {
                let result = if intent.action == "stop_all" {
                    portal_stop_tunnel(state, id).await
                } else {
                    portal_start_tunnel(state, id).await
                };
                if result.is_ok() {
                    changed += 1;
                }
            }
            let tunnels = portal_views(state).await;
            let verb = if intent.action == "stop_all" {
                "Stopped"
            } else {
                "Start requested for"
            };
            Ok(serde_json::json!({
                "message": format!("{verb} {changed} tunnel{}", if changed == 1 { "" } else { "s" }),
                "tunnels": tunnels,
            }))
        }
        other => Err(PortalOpError::new(
            StatusCode::BAD_REQUEST,
            format!("Unsupported command action '{other}'"),
        )),
    }
}

async fn api_portal_tunnels(State(state): State<Arc<AppState>>) -> Response {
    let tunnels = portal_views(&state).await;
    portal_json_response(
        StatusCode::OK,
        serde_json::json!({ "success": true, "tunnels": tunnels }),
    )
}

async fn api_portal_tunnel(
    AxumPath(id): AxumPath<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    match portal_view_by_id(&state, &id).await {
        Some(view) => portal_json_response(
            StatusCode::OK,
            serde_json::json!({ "success": true, "tunnel": view }),
        ),
        None => portal_error(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found")),
    }
}

async fn api_portal_create_tunnel(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    axum::Json(input): axum::Json<PortalTunnelInput>,
) -> Response {
    if let Err(response) = portal_require_csrf(&headers) {
        return response;
    }
    match portal_create_tunnel(&state, input).await {
        Ok(view) => portal_json_response(
            StatusCode::CREATED,
            serde_json::json!({
                "success": true,
                "message": format!("Tunnel '{}' created", view.name),
                "tunnel": view,
            }),
        ),
        Err(error) => portal_op_error(error),
    }
}

async fn api_portal_update_tunnel(
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    axum::Json(input): axum::Json<PortalTunnelInput>,
) -> Response {
    if let Err(response) = portal_require_csrf(&headers) {
        return response;
    }
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    match portal_update_tunnel(&state, &id, input).await {
        Ok(view) => portal_json_response(
            StatusCode::OK,
            serde_json::json!({
                "success": true,
                "message": format!("Tunnel '{}' updated", view.name),
                "tunnel": view,
            }),
        ),
        Err(error) => portal_op_error(error),
    }
}

async fn api_portal_delete_tunnel(
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
) -> Response {
    if let Err(response) = portal_require_csrf(&headers) {
        return response;
    }
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    match portal_delete_tunnel(&state, &id).await {
        Ok(name) => portal_json_response(
            StatusCode::OK,
            serde_json::json!({ "success": true, "message": format!("Deleted tunnel '{name}'"), "deleted": id }),
        ),
        Err(error) => portal_op_error(error),
    }
}

async fn api_portal_tunnel_action(
    AxumPath((id, action)): AxumPath<(String, String)>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
) -> Response {
    if let Err(response) = portal_require_csrf(&headers) {
        return response;
    }
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    let result = match action.as_str() {
        "start" => portal_start_tunnel(&state, &id).await,
        "stop" => portal_stop_tunnel(&state, &id).await,
        "restart" => portal_restart_tunnel(&state, &id).await,
        _ => return portal_error(StatusCode::NOT_FOUND, "Unknown tunnel action"),
    };
    match result {
        Ok((view, message)) => portal_json_response(
            StatusCode::OK,
            serde_json::json!({ "success": true, "message": message, "tunnel": view }),
        ),
        Err(error) => portal_op_error(error),
    }
}

async fn api_portal_tunnel_start(
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
) -> Response {
    api_portal_tunnel_action(AxumPath((id, "start".to_string())), headers, State(state)).await
}

async fn api_portal_tunnel_stop(
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
) -> Response {
    api_portal_tunnel_action(AxumPath((id, "stop".to_string())), headers, State(state)).await
}

async fn api_portal_tunnel_restart(
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
) -> Response {
    api_portal_tunnel_action(AxumPath((id, "restart".to_string())), headers, State(state)).await
}

#[derive(Debug, Deserialize)]
struct PortalStatsQuery {
    hours: Option<u64>,
}

async fn api_portal_tunnel_stats(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PortalStatsQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    let hours = query.hours.unwrap_or(24).clamp(1, 30 * 24);
    let result = {
        let store = state.portal_store.lock().await;
        match portal_get_tunnel(&store.conn, &id) {
            Ok(Some(_)) => portal_list_stats(&store.conn, &id, hours),
            Ok(None) => {
                return portal_error(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"));
            }
            Err(error) => {
                return portal_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {error}"),
                );
            }
        }
    };
    match result {
        Ok(stats) => portal_json_response(
            StatusCode::OK,
            serde_json::json!({ "success": true, "tunnel_id": id, "hours": hours, "stats": stats }),
        ),
        Err(error) => portal_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("database error: {error}"),
        ),
    }
}

#[derive(Debug, Deserialize)]
struct PortalEventsQuery {
    limit: Option<u32>,
}

async fn api_portal_tunnel_events(
    AxumPath(id): AxumPath<String>,
    Query(query): Query<PortalEventsQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let result = {
        let store = state.portal_store.lock().await;
        match portal_get_tunnel(&store.conn, &id) {
            Ok(Some(_)) => portal_list_events(&store.conn, &id, limit),
            Ok(None) => {
                return portal_error(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"));
            }
            Err(error) => {
                return portal_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("database error: {error}"),
                );
            }
        }
    };
    match result {
        Ok(events) => portal_json_response(
            StatusCode::OK,
            serde_json::json!({ "success": true, "tunnel_id": id, "events": events }),
        ),
        Err(error) => portal_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("database error: {error}"),
        ),
    }
}

async fn api_portal_tunnel_qr(
    AxumPath(id): AxumPath<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !portal_valid_id(&id) {
        return portal_error(StatusCode::BAD_REQUEST, "Invalid tunnel id");
    }
    let Some(view) = portal_view_by_id(&state, &id).await else {
        return portal_error(StatusCode::NOT_FOUND, format!("Tunnel '{id}' not found"));
    };
    let Some(public_url) = view.public_url else {
        return portal_error(
            StatusCode::CONFLICT,
            "Tunnel has no public URL yet (start it and wait for the provider URL)",
        );
    };
    match portal_qr_svg(&public_url) {
        Ok(svg) => {
            let mut response = Response::new(Body::from(svg));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("image/svg+xml; charset=utf-8"),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response.headers_mut().insert(
                "x-content-type-options",
                HeaderValue::from_static("nosniff"),
            );
            response
        }
        Err(message) => portal_error(StatusCode::UNPROCESSABLE_ENTITY, message),
    }
}

async fn api_portal_providers() -> Response {
    portal_json_response(
        StatusCode::OK,
        serde_json::json!({
            "success": true,
            "providers": portal_provider_infos(),
            "telegram_configured": portal_telegram_creds().is_some(),
        }),
    )
}

async fn api_portal_suggestions(State(state): State<Arc<AppState>>) -> Response {
    let suggestions = {
        let store = state.portal_store.lock().await;
        let listening = tokio::task::spawn_blocking(listening_ports)
            .await
            .unwrap_or_default();
        portal_build_suggestions(&store.conn, &listening)
    };
    let providers = portal_provider_infos();
    let default_provider = providers.iter().find(|p| p.ready).map(|p| p.id.clone());
    portal_json_response(
        StatusCode::OK,
        serde_json::json!({
            "success": true,
            "suggestions": suggestions,
            "default_provider": default_provider,
        }),
    )
}

#[derive(Debug, Deserialize)]
struct PortalCommandRequest {
    text: String,
    #[serde(default)]
    dry_run: Option<bool>,
}

async fn api_portal_command(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    axum::Json(request): axum::Json<PortalCommandRequest>,
) -> Response {
    if let Err(response) = portal_require_csrf(&headers) {
        return response;
    }
    let intent = match portal_parse_intent(&request.text) {
        Ok(intent) => intent,
        Err(message) => {
            return portal_json_response(
                StatusCode::UNPROCESSABLE_ENTITY,
                serde_json::json!({
                    "success": false,
                    "message": message,
                    "confidence": 0.0,
                }),
            );
        }
    };
    if request.dry_run == Some(true) {
        return portal_json_response(
            StatusCode::OK,
            serde_json::json!({
                "success": true,
                "dry_run": true,
                "action": intent.action,
                "confidence": intent.confidence,
                "summary": intent.summary,
                "params": portal_intent_params(&intent),
            }),
        );
    }
    match portal_run_intent(&state, &intent).await {
        Ok(result) => {
            let mut body = serde_json::json!({
                "success": true,
                "action": intent.action,
                "confidence": intent.confidence,
                "summary": intent.summary,
                "params": portal_intent_params(&intent),
            });
            if let (Some(target), Some(source)) = (body.as_object_mut(), result.as_object()) {
                for (key, value) in source {
                    target.insert(key.clone(), value.clone());
                }
            }
            portal_json_response(StatusCode::OK, body)
        }
        Err(error) => portal_json_response(
            error.status,
            serde_json::json!({
                "success": false,
                "action": intent.action,
                "summary": intent.summary,
                "message": error.message,
            }),
        ),
    }
}

// ==================== REST Endpoints ====================

fn csrf_ok(headers: &HeaderMap) -> bool {
    headers.contains_key("x-requested-with") || headers.contains_key("x-csrf-token")
}

async fn api_system(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_system_info(&sys))
}

async fn api_system_details(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    axum::Json((*state.details).clone())
}

async fn api_resources(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut sys = state.system.lock().await;
    let mut disks = state.disks.lock().await;
    let mut networks = state.networks.lock().await;
    let mut components = state.components.lock().await;
    let mut prev_net = state.prev_net.lock().await;
    let mut sampled = state.sampled_at.lock().await;
    axum::Json(get_resources(
        &mut sys,
        &mut disks,
        &mut networks,
        &mut prev_net,
        &mut components,
        &mut sampled,
    ))
}

async fn api_ports(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_ports(&sys))
}

async fn api_processes(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    let sampled_at = *state.sampled_at.lock().await;
    let mut prev_cpu = state.prev_proc_cpu.lock().await;
    axum::Json(get_processes(&sys, &mut prev_cpu, sampled_at))
}

async fn api_services(State(_state): State<Arc<AppState>>) -> impl IntoResponse {
    axum::Json(get_services())
}

async fn api_apps(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    let sampled_at = *state.sampled_at.lock().await;
    let mut prev_cpu = state.prev_proc_cpu.lock().await;
    axum::Json(get_apps(&sys, &mut prev_cpu, sampled_at))
}

#[derive(Debug, Deserialize)]
struct AppActionRequest {
    id: String,
    action: String,
}

fn run_app_action(id: &str, action: &str) -> ControlResponse {
    let Some(app) = APP_REGISTRY.iter().find(|app| app.id == id) else {
        return ControlResponse {
            success: false,
            message: format!("Unknown app: {}", id),
        };
    };
    if !matches!(action, "start" | "stop" | "restart" | "enable" | "disable") {
        return ControlResponse {
            success: false,
            message: format!("Invalid app action: {}", action),
        };
    }
    if action == "stop" && !app.allow_stop {
        return ControlResponse {
            success: false,
            message: format!("{} cannot be stopped from the dashboard", app.name),
        };
    }

    let output = std::process::Command::new("systemctl")
        .args(["--user", action, app.unit])
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let verb = match action {
                "start" => "Started",
                "stop" => "Stopped",
                "restart" => "Restarted",
                "enable" => "Autostart enabled for",
                _ => "Autostart disabled for",
            };
            ControlResponse {
                success: true,
                message: format!("{} {}", verb, app.name),
            }
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout
            } else {
                stderr
            };
            ControlResponse {
                success: false,
                message: format!(
                    "systemctl --user {} {} failed: {}",
                    action,
                    app.unit,
                    detail.trim().chars().take(300).collect::<String>()
                ),
            }
        }
        Err(_) => ControlResponse {
            success: false,
            message: "systemctl not available".into(),
        },
    }
}

async fn api_app_action(
    headers: HeaderMap,
    axum::Json(request): axum::Json<AppActionRequest>,
) -> impl IntoResponse {
    if !csrf_ok(&headers) {
        return axum::Json(ControlResponse {
            success: false,
            message: "Missing required header (X-Requested-With or X-CSRF-Token)".into(),
        });
    }
    let (id, action) = (request.id, request.action);
    let result = tokio::task::spawn_blocking(move || run_app_action(&id, &action))
        .await
        .unwrap_or(ControlResponse {
            success: false,
            message: "app action task failed".into(),
        });
    axum::Json(result)
}

async fn api_sensors(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut components = state.components.lock().await;
    axum::Json(get_sensors(&mut components))
}

async fn api_battery(State(_state): State<Arc<AppState>>) -> impl IntoResponse {
    axum::Json(get_battery())
}

async fn api_disks(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let disks = state.disks.lock().await;
    let mut prev_disk = state.prev_disk.lock().await;
    axum::Json(get_disks(&disks, &mut prev_disk))
}

async fn api_network(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    let mut networks = state.networks.lock().await;
    let mut prev_iface = state.prev_iface.lock().await;
    axum::Json(get_network(&mut networks, &mut prev_iface, &sys))
}

#[derive(Debug, Deserialize)]
struct KillRequest {
    pid: u32,
    #[serde(default)]
    signal: Option<String>,
}

async fn api_kill_process(
    headers: HeaderMap,
    axum::Json(request): axum::Json<KillRequest>,
) -> impl IntoResponse {
    if !csrf_ok(&headers) {
        return axum::Json(ControlResponse {
            success: false,
            message: "Missing required header (X-Requested-With or X-CSRF-Token)".into(),
        });
    }
    axum::Json(kill_process(
        request.pid,
        request.signal.as_deref().unwrap_or("TERM"),
    ))
}

#[derive(Debug, Deserialize)]
struct ServiceActionRequest {
    name: String,
    service_type: String,
    action: String,
}

async fn api_service_action(
    headers: HeaderMap,
    axum::Json(request): axum::Json<ServiceActionRequest>,
) -> impl IntoResponse {
    if !csrf_ok(&headers) {
        return axum::Json(ControlResponse {
            success: false,
            message: "Missing required header (X-Requested-With or X-CSRF-Token)".into(),
        });
    }
    axum::Json(run_service_action(
        &request.service_type,
        &request.name,
        &request.action,
    ))
}

#[derive(Serialize, Deserialize)]
struct LogsResponse {
    success: bool,
    message: String,
    lines: Vec<String>,
}

async fn api_logs(Query(query): Query<LogsQuery>) -> impl IntoResponse {
    let (success, message, lines) = tokio::task::spawn_blocking(move || collect_logs(&query))
        .await
        .unwrap_or((false, "log task failed".to_string(), Vec::new()));
    axum::Json(LogsResponse {
        success,
        message,
        lines,
    })
}

async fn api_control(
    State(_state): State<Arc<AppState>>,
    headers: HeaderMap,
    axum::Json(action): axum::Json<ControlAction>,
) -> impl IntoResponse {
    if !csrf_ok(&headers) {
        return axum::Json(ControlResponse {
            success: false,
            message: "Missing required header (X-Requested-With or X-CSRF-Token)".into(),
        });
    }

    if !validate_action(&action.action) {
        return axum::Json(ControlResponse {
            success: false,
            message: format!("Invalid action: {}", action.action),
        });
    }

    let result = execute_control(&action);
    axum::Json(result)
}

async fn api_health() -> impl IntoResponse {
    axum::Json(serde_json::json!({ "status": "ok", "version": env!("CARGO_PKG_VERSION") }))
}

async fn api_metrics(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut sys = state.system.lock().await;
    let mut disks = state.disks.lock().await;
    let mut networks = state.networks.lock().await;
    let mut components = state.components.lock().await;
    let mut prev_net = state.prev_net.lock().await;
    let mut sampled = state.sampled_at.lock().await;
    let r = get_resources(
        &mut sys,
        &mut disks,
        &mut networks,
        &mut prev_net,
        &mut components,
        &mut sampled,
    );
    let uptime = System::uptime().unwrap_or(0);

    let mut output = String::new();
    output.push_str("# HELP laptop_dashboard_cpu_percent CPU usage percentage\n");
    output.push_str("# TYPE laptop_dashboard_cpu_percent gauge\n");
    output.push_str(&format!(
        "laptop_dashboard_cpu_percent {:.2}\n",
        r.cpu_percent
    ));
    output.push_str("# HELP laptop_dashboard_memory_percent Memory usage percentage\n");
    output.push_str("# TYPE laptop_dashboard_memory_percent gauge\n");
    output.push_str(&format!(
        "laptop_dashboard_memory_percent {:.2}\n",
        r.memory_percent
    ));
    output.push_str("# HELP laptop_dashboard_disk_percent Disk usage percentage\n");
    output.push_str("# TYPE laptop_dashboard_disk_percent gauge\n");
    output.push_str(&format!(
        "laptop_dashboard_disk_percent {:.2}\n",
        r.disk_percent
    ));
    output.push_str("# HELP laptop_dashboard_load1 One minute load average\n");
    output.push_str("# TYPE laptop_dashboard_load1 gauge\n");
    output.push_str(&format!("laptop_dashboard_load1 {:.2}\n", r.load_1m));
    output.push_str("# HELP laptop_dashboard_uptime_seconds System uptime in seconds\n");
    output.push_str("# TYPE laptop_dashboard_uptime_seconds counter\n");
    output.push_str(&format!("laptop_dashboard_uptime_seconds {}\n", uptime));
    output.push_str("# HELP laptop_dashboard_net_sent_mb_s Current TX rate\n");
    output.push_str("# TYPE laptop_dashboard_net_sent_mb_s gauge\n");
    output.push_str(&format!(
        "laptop_dashboard_net_sent_mb_s {:.4}\n",
        r.net_sent_mb_s
    ));
    output.push_str("# HELP laptop_dashboard_net_recv_mb_s Current RX rate\n");
    output.push_str("# TYPE laptop_dashboard_net_recv_mb_s gauge\n");
    output.push_str(&format!(
        "laptop_dashboard_net_recv_mb_s {:.4}\n",
        r.net_recv_mb_s
    ));
    for (label, temp) in &r.temperatures {
        let label = label.replace(['\\', '"'], "");
        output.push_str(&format!(
            "laptop_dashboard_temperature_celsius{{sensor=\"{}\"}} {:.1}\n",
            label, temp
        ));
    }

    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        output,
    )
}

async fn api_manifest() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/manifest+json")],
        include_str!("../static/manifest.webmanifest"),
    )
}

async fn api_openapi() -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "openapi": "3.0.3",
        "info": {
            "title": "Laptop Dashboard API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Local-only system monitoring API. All control endpoints require the X-Requested-With header."
        },
        "servers": [{ "url": "/", "description": "Current host" }],
        "paths": {
            "/api/system": { "get": { "summary": "Static system information" } },
            "/api/system/details": { "get": { "summary": "Hardware, modules, packages, environment" } },
            "/api/resources": { "get": { "summary": "Resource snapshot" } },
            "/api/ports": { "get": { "summary": "Listening ports" } },
            "/api/processes": { "get": { "summary": "Top processes" } },
            "/api/services": { "get": { "summary": "systemd units and docker containers" } },
            "/api/apps": { "get": { "summary": "Hosted apps with status, usage and autostart" } },
            "/api/apps/action": { "post": { "summary": "Start, stop, restart, enable or disable a hosted app" } },
            "/api/terminal/sessions": { "get": { "summary": "List persistent background terminal sessions" } },
            "/api/terminal/close": { "post": { "summary": "Terminate a persistent terminal session" } },
            "/api/sensors": { "get": { "summary": "Temperatures, fans, GPUs" } },
            "/api/battery": { "get": { "summary": "Battery, AC, power profile, governor" } },
            "/api/disks": { "get": { "summary": "Per-mount disk usage and I/O rates" } },
            "/api/network": { "get": { "summary": "Per-interface rates and TCP connections" } },
            "/api/logs": { "get": { "summary": "journalctl, dmesg, or docker logs tail", "parameters": [
                { "name": "source", "in": "query", "schema": { "type": "string", "enum": ["journal", "kernel", "docker"] } },
                { "name": "unit", "in": "query", "schema": { "type": "string" }, "description": "systemd unit (journal) or container name (docker)" },
                { "name": "priority", "in": "query", "schema": { "type": "string" } },
                { "name": "lines", "in": "query", "schema": { "type": "integer", "maximum": 2000 } }
            ] } },
            "/api/control": { "post": { "summary": "Laptop control actions" } },
            "/api/process/kill": { "post": { "summary": "Send a signal to a PID" } },
            "/api/service/action": { "post": { "summary": "systemd/docker lifecycle action" } },
            "/api/portal/tunnels": {
                "get": { "summary": "List all Portal tunnels with live runtime status" },
                "post": { "summary": "Create a Portal tunnel (X-CSRF-Token required)" }
            },
            "/api/portal/tunnels/{id}": {
                "get": { "summary": "Get a single Portal tunnel" },
                "patch": { "summary": "Update a Portal tunnel (CSRF required)" },
                "delete": { "summary": "Delete a Portal tunnel and tear down its process (CSRF required)" }
            },
            "/api/portal/tunnels/{id}/start": { "post": { "summary": "Request tunnel start (CSRF required)" } },
            "/api/portal/tunnels/{id}/stop": { "post": { "summary": "Stop tunnel and mark manually stopped (CSRF required)" } },
            "/api/portal/tunnels/{id}/restart": { "post": { "summary": "Restart tunnel process (CSRF required)" } },
            "/api/portal/tunnels/{id}/stats": { "get": { "summary": "Traffic/health stats history", "parameters": [
                { "name": "hours", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 720 } }
            ] } },
            "/api/portal/tunnels/{id}/events": { "get": { "summary": "Recent tunnel events", "parameters": [
                { "name": "limit", "in": "query", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } }
            ] } },
            "/api/portal/tunnels/{id}/qr": { "get": { "summary": "QR code SVG for the public tunnel URL" } },
            "/api/portal/providers": { "get": { "summary": "Tunnel provider installation and readiness" } },
            "/api/portal/suggestions": { "get": { "summary": "Smart suggestions from listening ports and hosted apps" } },
            "/api/portal/command": { "post": { "summary": "Natural-language tunnel command (CSRF required)" } },
            "/api/health": { "get": { "summary": "Health check" } },
            "/ws/terminal": { "get": { "summary": "WebSocket PTY shell (Origin-checked, max 8 sessions; protocol in docs/api.md)" } },
            "/ws": { "get": { "summary": "WebSocket real-time updates (includes Tunnels messages)" } },
            "/manifest.webmanifest": { "get": { "summary": "PWA manifest (standalone terminal shortcut)" } },
            "/metrics": { "get": { "summary": "Prometheus metrics" } }
        }
    }))
}

// ==================== Main ====================

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    // Initialize sysinfo
    let sys = System::new_all().context("failed to initialize sysinfo")?;
    let disks = Disks::new_with_refreshed_list().context("failed to list disks")?;
    let networks =
        Networks::new_with_refreshed_list().context("failed to list network interfaces")?;
    let components = Components::new_with_refreshed_list().context("failed to list sensors")?;
    let details = get_system_details();

    let mut portal_store = PortalStore::open(&portal_db_path())
        .context("failed to initialize the Portal tunnel database")?;
    if let Err(error) = portal_seed_legacy(&mut portal_store) {
        warn!("portal legacy seed failed: {error}");
    }

    let (tx, _rx) = broadcast::channel(100);

    let state = Arc::new(AppState {
        tx,
        system: Arc::new(Mutex::new(sys)),
        disks: Arc::new(Mutex::new(disks)),
        networks: Arc::new(Mutex::new(networks)),
        components: Arc::new(Mutex::new(components)),
        prev_net: Arc::new(Mutex::new(None)),
        prev_iface: Arc::new(Mutex::new(HashMap::new())),
        prev_disk: Arc::new(Mutex::new(HashMap::new())),
        prev_proc_cpu: Arc::new(Mutex::new(HashMap::new())),
        sampled_at: Arc::new(Mutex::new(Instant::now())),
        details: Arc::new(details),
        counters: Arc::new(Mutex::new(Counters::default())),
        terminals: Arc::new(Mutex::new(TerminalRegistry::default())),
        portal_store: Arc::new(Mutex::new(portal_store)),
        portal: Arc::new(Mutex::new(PortalRuntime::default())),
        portal_alerts: Arc::new(Mutex::new(HashMap::new())),
    });

    // Start background broadcast task
    let broadcast_state = state.clone();
    tokio::spawn(async move {
        start_broadcast(broadcast_state).await;
    });

    // Start the Portal supervisor (tunnels, health, stats, alerts)
    let portal_state = state.clone();
    tokio::spawn(async move {
        portal_supervisor(portal_state).await;
    });

    // Build router
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .route("/ws/terminal", get(ws_terminal_handler))
        .route("/api/system", get(api_system))
        .route("/api/system/details", get(api_system_details))
        .route("/api/resources", get(api_resources))
        .route("/api/ports", get(api_ports))
        .route("/api/processes", get(api_processes))
        .route("/api/services", get(api_services))
        .route("/api/apps", get(api_apps))
        .route("/api/apps/action", post(api_app_action))
        .route("/api/terminal/sessions", get(api_terminal_sessions))
        .route("/api/terminal/close", post(api_terminal_close))
        .route("/api/sensors", get(api_sensors))
        .route("/api/battery", get(api_battery))
        .route("/api/disks", get(api_disks))
        .route("/api/network", get(api_network))
        .route("/api/logs", get(api_logs))
        .route(
            "/api/portal/tunnels",
            get(api_portal_tunnels).post(api_portal_create_tunnel),
        )
        .route(
            "/api/portal/tunnels/{id}",
            get(api_portal_tunnel)
                .patch(api_portal_update_tunnel)
                .delete(api_portal_delete_tunnel),
        )
        .route(
            "/api/portal/tunnels/{id}/start",
            post(api_portal_tunnel_start),
        )
        .route(
            "/api/portal/tunnels/{id}/stop",
            post(api_portal_tunnel_stop),
        )
        .route(
            "/api/portal/tunnels/{id}/restart",
            post(api_portal_tunnel_restart),
        )
        .route(
            "/api/portal/tunnels/{id}/stats",
            get(api_portal_tunnel_stats),
        )
        .route(
            "/api/portal/tunnels/{id}/events",
            get(api_portal_tunnel_events),
        )
        .route("/api/portal/tunnels/{id}/qr", get(api_portal_tunnel_qr))
        .route("/api/portal/providers", get(api_portal_providers))
        .route("/api/portal/suggestions", get(api_portal_suggestions))
        .route("/api/portal/command", post(api_portal_command))
        .route("/api/health", get(api_health))
        .route("/api/openapi.json", get(api_openapi))
        .route("/manifest.webmanifest", get(api_manifest))
        .route("/metrics", get(api_metrics))
        .route("/api/control", post(api_control))
        .route("/api/process/kill", post(api_kill_process))
        .route("/api/service/action", post(api_service_action))
        .nest_service(
            "/static",
            get_service(ServeDir::new("static"))
                .handle_error(|_| async { (StatusCode::NOT_FOUND, "Not found") }),
        )
        .route(
            "/",
            get(|| async { Html(include_str!("../static/index.html")) }),
        )
        .route(
            "/api/docs",
            get(|| async { Html(include_str!("../static/api-docs.html")) }),
        )
        .with_state(state);

    // Bind every IPv4 interface so the dashboard is reachable over Tailscale
    // (and the LAN). The dashboard has no authentication; keep it on a trusted
    // tailnet and use Tailscale ACLs/firewall rules if the LAN is untrusted.
    let addr = SocketAddr::from(([0, 0, 0, 0], 8080));
    info!("Laptop Dashboard (Rust) listening on http://{}", addr);
    info!("Remote access: http://<tailscale-ip>:8080 (see `tailscale ip -4`)");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_terminal_binary_frames() {
        assert_eq!(
            parse_terminal_frame(b"ils -la\r"),
            Some(TerminalInput::Data(b"ls -la\r".to_vec()))
        );
        // 'r' + cols=120 (0x0078) + rows=40 (0x0028)
        assert_eq!(
            parse_terminal_frame(&[b'r', 0, 120, 0, 40]),
            Some(TerminalInput::Resize {
                cols: 120,
                rows: 40
            })
        );
        // Out-of-range sizes are clamped, unknown tags ignored.
        assert_eq!(
            parse_terminal_frame(&[b'r', 0, 1, 0, 1]),
            Some(TerminalInput::Resize { cols: 20, rows: 5 })
        );
        assert_eq!(parse_terminal_frame(b""), None);
        assert_eq!(parse_terminal_frame(b"xhello"), None);
        assert_eq!(parse_terminal_frame(&[b'r', 0, 80]), None);
    }

    #[test]
    fn parses_terminal_json_control() {
        assert_eq!(
            parse_terminal_control(r#"{"type":"input","data":"echo hi\n"}"#),
            Some(TerminalInput::Data(b"echo hi\n".to_vec()))
        );
        assert_eq!(
            parse_terminal_control(r#"{"type":"resize","cols":100,"rows":30}"#),
            Some(TerminalInput::Resize {
                cols: 100,
                rows: 30
            })
        );
        assert_eq!(parse_terminal_control(r#"{"type":"ping"}"#), None);
        assert_eq!(parse_terminal_control("not json"), None);
    }

    #[test]
    fn rejects_cross_origin_terminal_upgrades() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "100.64.0.5:8080".parse().unwrap());
        // Non-browser clients without Origin (websocat, scripts) are allowed.
        assert!(terminal_origin_ok(&headers));

        headers.insert(header::ORIGIN, "http://100.64.0.5:8080".parse().unwrap());
        assert!(terminal_origin_ok(&headers));

        headers.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
        assert!(!terminal_origin_ok(&headers));

        headers.insert(header::ORIGIN, "null".parse().unwrap());
        assert!(!terminal_origin_ok(&headers));

        headers.remove(header::HOST);
        headers.insert(header::ORIGIN, "http://localhost:8080".parse().unwrap());
        assert!(!terminal_origin_ok(&headers));
    }

    #[test]
    fn terminal_buffer_tracks_offsets_and_trims() {
        let mut buffer = TerminalBuffer::new();
        assert_eq!(buffer.append(b"abc"), 0);
        assert_eq!(buffer.append(b"def"), 3);
        assert_eq!(buffer.start(), 0);
        assert_eq!(buffer.slice_from(2), (2, b"cdef".to_vec()));
        // Offsets beyond the newest byte clamp to the end; old ones clamp to
        // the retained window.
        assert_eq!(buffer.slice_from(99), (6, Vec::new()));
        let big = vec![b'x'; TERMINAL_BUFFER_LIMIT + 10];
        let offset = buffer.append(&big);
        assert_eq!(offset, 6);
        assert_eq!(buffer.start(), 16);
        assert_eq!(buffer.slice_from(0).0, 16);
        assert_eq!(buffer.slice_from(0).1.len(), TERMINAL_BUFFER_LIMIT);
    }

    #[test]
    fn parses_proc_ipv4_hex() {
        assert_eq!(parse_hex_addr("0100007F"), "127.0.0.1");
        assert_eq!(parse_hex_addr("00000000"), "0.0.0.0");
    }

    #[test]
    fn parses_proc_ipv6_hex() {
        assert_eq!(parse_hex_addr("00000000000000000000000001000000"), "::1");
        assert_eq!(parse_hex_addr("nothex"), "?");
    }

    #[test]
    fn maps_tcp_states() {
        assert_eq!(tcp_state_name("0A"), "LISTEN");
        assert_eq!(tcp_state_name("01"), "ESTABLISHED");
        assert_eq!(tcp_state_name("06"), "TIME_WAIT");
        assert_eq!(tcp_state_name("FF"), "UNKNOWN");
    }

    #[test]
    fn decodes_mount_escapes() {
        assert_eq!(decode_mount_path("/home/user"), "/home/user");
        assert_eq!(decode_mount_path("/tmp/foo\\040bar"), "/tmp/foo bar");
        assert_eq!(decode_mount_path("/tmp/back\\134slash"), "/tmp/back\\slash");
    }

    #[test]
    fn formats_uptime() {
        assert_eq!(human_uptime(0), "0m");
        assert_eq!(human_uptime(90), "1m");
        assert_eq!(human_uptime(3661), "1h 1m");
        assert_eq!(human_uptime(90061), "1d 1h 1m");
    }

    #[test]
    fn validates_unit_names() {
        assert!(valid_unit_name("nginx.service"));
        assert!(valid_unit_name("user@1000.service"));
        assert!(valid_unit_name("docker:container"));
        assert!(!valid_unit_name(""));
        assert!(!valid_unit_name("-rf"));
        assert!(!valid_unit_name("foo bar"));
        assert!(!valid_unit_name(&"x".repeat(129)));
    }

    #[test]
    fn validates_log_priority() {
        assert!(valid_log_priority("err"));
        assert!(valid_log_priority("3"));
        assert!(!valid_log_priority("8"));
        assert!(!valid_log_priority(""));
    }

    #[test]
    fn validates_percent_values() {
        assert_eq!(validate_percent_value("50"), Ok(50));
        assert_eq!(validate_percent_value("50%"), Ok(50));
        assert_eq!(validate_percent_value(" 42 "), Ok(42));
        assert!(validate_percent_value("101").is_err());
        assert!(validate_percent_value("abc").is_err());
        assert!(validate_percent_value("-1").is_err());
    }

    #[test]
    fn validates_control_actions() {
        assert!(validate_action("volume_up"));
        assert!(validate_action("power_profile_set"));
        assert!(!validate_action("rm -rf /"));
        assert!(!validate_action(""));
    }

    #[test]
    fn computes_process_cpu_percent() {
        // 1000 cpu-ms over a 5 s window = 20% of one core.
        assert_eq!(cpu_delta_percent(0, 1_000, 5_000, 800.0), 20.0);
        // Full core.
        assert_eq!(cpu_delta_percent(0, 5_000, 5_000, 800.0), 100.0);
        // Multi-threaded process: top(1) semantics allow up to cores * 100.
        assert_eq!(cpu_delta_percent(0, 40_000, 5_000, 800.0), 800.0);
        // Counter reset or shorter sample clamps instead of going negative.
        assert_eq!(cpu_delta_percent(2_000, 1_000, 5_000, 800.0), 0.0);
        assert_eq!(cpu_delta_percent(0, 1_000, 0, 400.0), 400.0);
    }

    fn test_tunnel_input(provider: &str, port: u16) -> PortalTunnelInput {
        PortalTunnelInput {
            name: Some("test-tunnel".into()),
            provider: Some(provider.into()),
            local_port: Some(port),
            ..Default::default()
        }
    }

    fn test_tunnel(
        provider: &str,
        port: u16,
        auth_type: &str,
        auth_config: serde_json::Value,
    ) -> PortalTunnel {
        let mut input = test_tunnel_input(provider, port);
        input.auth_type = Some(auth_type.into());
        input.auth_config = Some(auth_config);
        portal_build_tunnel(&input, None, 1_000).expect("valid test tunnel")
    }

    #[test]
    fn portal_qr_encodes_versions_and_rejects_overflow() {
        let (version, matrix) = portal_qr_matrix("").unwrap();
        assert_eq!(version, 1);
        assert_eq!(matrix.len(), 21);
        assert!(matrix.iter().all(|row| row.len() == 21));
        // Finder patterns (top-left, top-right, bottom-left) have dark corners;
        // the bottom-right is data/timing, not a finder.
        for &(r, c) in &[
            (0, 0),
            (0, 6),
            (6, 0),
            (6, 6),
            (0, 20),
            (6, 20),
            (20, 0),
            (20, 6),
        ] {
            assert!(matrix[r][c], "finder at ({r},{c}) must be dark");
        }
        assert!(!matrix[7][0]);
        assert!(!matrix[0][7]);
        // Timing pattern alternates starting dark at index 8.
        assert!(matrix[6][8]);
        assert!(!matrix[6][9]);
        assert!(matrix[8][6]);
        assert!(!matrix[9][6]);

        assert_eq!(portal_qr_matrix(&"a".repeat(14)).unwrap().0, 1);
        assert_eq!(portal_qr_matrix(&"a".repeat(15)).unwrap().0, 2);
        assert_eq!(portal_qr_matrix(&"a".repeat(26)).unwrap().0, 2);
        assert_eq!(portal_qr_matrix(&"a".repeat(27)).unwrap().0, 3);
        assert_eq!(portal_qr_matrix(&"a".repeat(213)).unwrap().0, 10);
        let error = portal_qr_matrix(&"a".repeat(214)).unwrap_err();
        assert!(error.contains("max 213"), "{error}");

        let svg = portal_qr_svg("https://example.com").unwrap();
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("viewBox=\"0 0 33 33\"")); // version 2: 25 modules + 2*4 border
        assert!(svg.contains("aria-label=\"QR code\""));
        assert!(svg.ends_with("</svg><!-- qr version 2 -->"));
    }

    #[test]
    fn portal_parse_intent_creates_tunnels() {
        let create = |text: &str| {
            let intent = portal_parse_intent(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(intent.action, "create", "{text}");
            intent.input.expect("create input")
        };

        let input = create("expose port 3000 for 2 hours");
        assert_eq!(input.local_port, Some(3000));
        assert_eq!(input.expires_in_minutes, Some(120));
        assert_eq!(input.name.as_deref(), Some("port-3000"));
        assert_eq!(input.auth_type.as_deref(), Some("none"));
        assert_eq!(input.provider, None);

        let input = create("tunnel my erp on 5000 as erp");
        assert_eq!(input.target_service.as_deref(), Some("asf-erp"));
        assert_eq!(input.local_port, Some(5000));
        assert_eq!(input.name.as_deref(), Some("erp"));

        let input = create("expose dashboard with password secret123");
        assert_eq!(input.target_service.as_deref(), Some("dashboard"));
        assert_eq!(input.local_port, Some(8080));
        assert_eq!(input.auth_type.as_deref(), Some("basic"));
        assert_eq!(input.auth_config.as_ref().unwrap()["username"], "admin");
        assert_eq!(input.auth_config.as_ref().unwrap()["password"], "secret123");

        let input = create(
            "expose the blog on port 8081 via cloudflare for 30m with basic auth admin:letmein",
        );
        assert_eq!(input.provider.as_deref(), Some("cloudflare"));
        assert_eq!(input.local_port, Some(8081));
        assert_eq!(input.expires_in_minutes, Some(30));
        assert_eq!(input.auth_type.as_deref(), Some("basic"));
        assert_eq!(input.auth_config.as_ref().unwrap()["username"], "admin");
        assert_eq!(input.auth_config.as_ref().unwrap()["password"], "letmein");

        let input = create("share port 5173 with google oauth via ngrok");
        assert_eq!(input.local_port, Some(5173));
        assert_eq!(input.provider.as_deref(), Some("ngrok"));
        assert_eq!(input.auth_type.as_deref(), Some("oauth"));
        assert_eq!(input.auth_config.as_ref().unwrap()["provider"], "google");

        let input = create("expose 4141 allow 1.2.3.4 and 10.0.0.0/8 via ngrok");
        assert_eq!(input.local_port, Some(4141));
        assert_eq!(input.provider.as_deref(), Some("ngrok"));
        assert_eq!(input.auth_type.as_deref(), Some("ip"));
        assert_eq!(
            input.auth_config.as_ref().unwrap()["allow"],
            serde_json::json!(["1.2.3.4", "10.0.0.0/8"])
        );

        let input = create("open port 3000 as demo");
        assert_eq!(input.name.as_deref(), Some("demo"));
        assert_eq!(input.local_port, Some(3000));

        let input = create("expose erp");
        assert_eq!(input.target_service.as_deref(), Some("asf-erp"));
        assert_eq!(input.local_port, Some(5000));
        assert_eq!(input.name.as_deref(), Some("asf-erp"));

        let input = create("expose localhost:3001 named api for 1d");
        assert_eq!(input.local_port, Some(3001));
        assert_eq!(input.name.as_deref(), Some("api"));
        assert_eq!(input.expires_in_minutes, Some(1440));

        let input = create("expose port 3000 on ngrok");
        assert_eq!(input.provider.as_deref(), Some("ngrok"));
        assert_eq!(input.local_port, Some(3000));

        let input = create("publish http://127.0.0.1:4400 via bore with password hunter2");
        assert_eq!(input.local_port, Some(4400));
        assert_eq!(input.provider.as_deref(), Some("bore"));
        assert_eq!(input.auth_type.as_deref(), Some("basic"));
        assert_eq!(input.auth_config.as_ref().unwrap()["password"], "hunter2");

        let input = create("expose port 3000 for 2 hours, password=my-secret-pass");
        assert_eq!(input.expires_in_minutes, Some(120));
        assert_eq!(
            input.auth_config.as_ref().unwrap()["password"],
            "my-secret-pass"
        );
    }

    #[test]
    fn portal_parse_intent_controls_and_errors() {
        for text in [
            "list tunnels",
            "list all tunnels",
            "show my tunnels",
            "what's exposed?",
            "tunnel status",
            "tunnels",
            "ls",
            "list",
        ] {
            let intent = portal_parse_intent(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(intent.action, "list", "{text}");
        }

        let intent = portal_parse_intent("restart erp").unwrap();
        assert_eq!(intent.action, "restart");
        assert_eq!(intent.tunnel_id.as_deref(), Some("erp"));
        let intent = portal_parse_intent("start my erp").unwrap();
        assert_eq!(intent.action, "start");
        assert_eq!(intent.tunnel_id.as_deref(), Some("erp"));
        let intent = portal_parse_intent("stop demo").unwrap();
        assert_eq!(intent.action, "stop");
        assert_eq!(intent.tunnel_id.as_deref(), Some("demo"));
        let intent = portal_parse_intent("delete port-3000").unwrap();
        assert_eq!(intent.action, "delete");
        assert_eq!(intent.tunnel_id.as_deref(), Some("port-3000"));
        let intent = portal_parse_intent("stop all tunnels").unwrap();
        assert_eq!(intent.action, "stop_all");
        let intent = portal_parse_intent("start everything").unwrap();
        assert_eq!(intent.action, "start_all");

        for text in [
            "",
            "do something weird",
            "expose",
            "expose port 99999",
            "expose port 0",
            "expose port 3000 with password secret and oauth google",
            "expose port 3000 oauth",
            "expose port 3000 oauth google allow 1.2.3.4",
            "expose port 3000 allow",
            "expose port 3000 with password",
            "expose port 3000 for 0m",
            "stop",
            "restart !!",
            "list widgets",
        ] {
            assert!(portal_parse_intent(text).is_err(), "{text} should fail");
        }
    }

    #[test]
    fn portal_validation_defaults_and_redaction() {
        let input = PortalTunnelInput {
            local_port: Some(3000),
            ..Default::default()
        };
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.provider, "cloudflare");
        assert_eq!(tunnel.name, "port-3000");
        assert_eq!(tunnel.id, "port-3000");
        assert_eq!(tunnel.auth_type, "none");
        assert!(tunnel.auto_start);
        assert_eq!(tunnel.scheme, "http");
        assert_eq!(tunnel.created_at, 1_000);

        let input = PortalTunnelInput {
            target_service: Some("asf-erp".into()),
            ..Default::default()
        };
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.local_port, 5000);
        assert_eq!(tunnel.id, "asf-erp");
        let view = portal_build_view(&tunnel, None);
        assert_eq!(view.target_service_name.as_deref(), Some("AsfErp"));
        assert_eq!(view.status, "stopped");
        assert!(!view.native_auth);

        let mut input = test_tunnel_input("cloudflare", 3000);
        input.name = Some("My-Tunnel".into());
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.name, "my-tunnel");

        let mut input = test_tunnel_input("cloudflare", 3000);
        input.name = Some("bad name".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());

        let mut input = test_tunnel_input("cloudflare", 3000);
        input.target_service = Some("missing".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
    }

    #[test]
    fn portal_validation_provider_specific_options() {
        // subdomain only for localhost.run.
        let mut input = test_tunnel_input("localhost.run", 3000);
        input.subdomain = Some("myapp".into());
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.subdomain.as_deref(), Some("myapp"));
        input.subdomain = Some("bad.sub".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.subdomain = Some("myapp".into());
        input.provider = Some("cloudflare".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());

        // custom_domain only for ngrok and normalized.
        let mut input = test_tunnel_input("ngrok", 3000);
        input.custom_domain = Some("https://Example.COM/".into());
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.custom_domain.as_deref(), Some("example.com"));
        input.provider = Some("cloudflare".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());

        // https upstream rejected.
        let mut input = test_tunnel_input("cloudflare", 3000);
        input.scheme = Some("https".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.scheme = Some("ftp".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());

        // unsupported provider.
        let input = test_tunnel_input("tp-link", 3000);
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
    }

    #[test]
    fn portal_validation_auth_matrix() {
        // Basic auth: 4 chars ok for cloudflare proxy, not for ngrok.
        let tunnel = test_tunnel(
            "cloudflare",
            3000,
            "basic",
            serde_json::json!({"username": "alice", "password": "abcd"}),
        );
        assert_eq!(tunnel.auth_config["password"], "abcd");
        assert!(portal_hub_enforces_auth(&tunnel));
        assert!(portal_needs_proxy(&tunnel));
        assert!(!portal_native_auth(&tunnel));
        let view = portal_build_view(&tunnel, None);
        assert!(view.auth_config.get("password").is_none());
        assert_eq!(view.auth_config["username"], "alice");
        assert_eq!(view.auth_summary, "Basic · alice");

        let mut input = test_tunnel_input("ngrok", 3000);
        input.auth_type = Some("basic".into());
        input.auth_config = Some(serde_json::json!({"username": "alice", "password": "abcd"}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.auth_config = Some(serde_json::json!({"username": "alice", "password": "abcdefgh"}));
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert!(portal_native_auth(&tunnel));
        assert!(!portal_hub_enforces_auth(&tunnel));
        assert!(!portal_needs_proxy(&tunnel));

        // Password preserved on update when omitted; username can change.
        let update = PortalTunnelInput {
            name: Some("test-tunnel".into()),
            auth_type: Some("basic".into()),
            auth_config: Some(serde_json::json!({"username": "bob"})),
            ..Default::default()
        };
        let updated = portal_build_tunnel(&update, Some(&tunnel), 2_000).unwrap();
        assert_eq!(updated.auth_config["username"], "bob");
        assert_eq!(updated.auth_config["password"], "abcdefgh");
        assert_eq!(updated.created_at, 1_000);
        assert_eq!(updated.updated_at, 2_000);

        // OAuth only on ngrok.
        let mut input = test_tunnel_input("ngrok", 3000);
        input.auth_type = Some("oauth".into());
        input.auth_config = Some(serde_json::json!({"provider": "google"}));
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert!(portal_native_auth(&tunnel));
        let view = portal_build_view(&tunnel, None);
        assert_eq!(view.auth_config["provider"], "google");
        assert_eq!(view.auth_summary, "OAuth · google");
        input.auth_config = Some(serde_json::json!({"provider": "google", "client_id": "id"}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.auth_config = Some(
            serde_json::json!({"provider": "google", "client_id": "id", "client_secret": "shh"}),
        );
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.auth_config["client_secret"], "shh");
        assert!(portal_build_view(&tunnel, None)
            .auth_config
            .get("client_secret")
            .is_none());
        input.auth_config = Some(serde_json::json!({"provider": "myspace"}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.provider = Some("cloudflare".into());
        input.auth_config = Some(serde_json::json!({"provider": "google"}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());

        // IP allowlist only on ngrok/cloudflare.
        let tunnel = test_tunnel(
            "cloudflare",
            3000,
            "ip",
            serde_json::json!({"allow": ["1.2.3.4", "10.0.0.0/8"], "deny": ["10.1.0.0/16"]}),
        );
        assert!(portal_hub_enforces_auth(&tunnel));
        assert!(portal_needs_proxy(&tunnel));
        assert_eq!(
            tunnel.auth_config["allow"],
            serde_json::json!(["1.2.3.4", "10.0.0.0/8"])
        );
        let view = portal_build_view(&tunnel, None);
        assert_eq!(view.auth_summary, "IP allowlist · 2 CIDRs");
        let mut input = test_tunnel_input("ngrok", 3000);
        input.auth_type = Some("ip".into());
        input.auth_config = Some(serde_json::json!({"allow": ["1.2.3.4"]}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_ok());
        input.provider = Some("localhost.run".into());
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.provider = Some("ngrok".into());
        input.auth_config = Some(serde_json::json!({"allow": []}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.auth_config = Some(serde_json::json!({"allow": ["not-an-ip"]}));
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
    }

    #[test]
    fn portal_validation_routes_and_expiry() {
        let mut input = test_tunnel_input("cloudflare", 3000);
        input.routes = Some(vec![
            PortalRoute {
                path_prefix: "/api/".into(),
                port: 5000,
                strip_prefix: false,
            },
            PortalRoute {
                path_prefix: "/admin".into(),
                port: 8080,
                strip_prefix: true,
            },
        ]);
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.routes[0].path_prefix, "/api");
        assert!(portal_needs_proxy(&tunnel));

        for bad in [
            vec![PortalRoute {
                path_prefix: "api".into(),
                port: 5000,
                strip_prefix: false,
            }],
            vec![PortalRoute {
                path_prefix: "/../etc".into(),
                port: 5000,
                strip_prefix: false,
            }],
            vec![PortalRoute {
                path_prefix: "/api?x=1".into(),
                port: 5000,
                strip_prefix: false,
            }],
            vec![PortalRoute {
                path_prefix: "/api".into(),
                port: 0,
                strip_prefix: false,
            }],
            vec![
                PortalRoute {
                    path_prefix: "/api".into(),
                    port: 5000,
                    strip_prefix: false,
                },
                PortalRoute {
                    path_prefix: "/api/".into(),
                    port: 5001,
                    strip_prefix: false,
                },
            ],
        ] {
            input.routes = Some(bad);
            assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        }

        // Expiry.
        let mut input = test_tunnel_input("cloudflare", 3000);
        input.expires_in_minutes = Some(60);
        let tunnel = portal_build_tunnel(&input, None, 1_000).unwrap();
        assert_eq!(tunnel.expires_at, Some(4_600));
        input.expires_in_minutes = Some(0);
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.expires_in_minutes = Some(PORTAL_MAX_EXPIRY_MINUTES + 1);
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        input.expires_in_minutes = None;
        input.expires_at = Some(999);
        assert!(portal_build_tunnel(&input, None, 1_000).is_err());
        let mut clear = PortalTunnelInput {
            clear_expiry: Some(true),
            ..Default::default()
        };
        let tunnel2 = portal_build_tunnel(&clear, Some(&tunnel), 2_000).unwrap();
        assert_eq!(tunnel2.expires_at, None);
        clear.clear_expiry = None;
        clear.expires_at = Some(5_000);
        let tunnel3 = portal_build_tunnel(&clear, Some(&tunnel), 2_000).unwrap();
        assert_eq!(tunnel3.expires_at, Some(5_000));
    }

    #[test]
    fn portal_ngrok_policy_json_formats() {
        let basic = test_tunnel(
            "ngrok",
            3000,
            "basic",
            serde_json::json!({"username": "admin", "password": "supersecret"}),
        );
        let policy = portal_ngrok_policy_json(&basic).unwrap().unwrap();
        assert_eq!(
            policy,
            serde_json::json!({"on_http_request": [{"actions": [{
                "type": "basic-auth",
                "config": {"realm": "Portal", "credentials": ["admin:supersecret"], "enforce": true}
            }]}]})
        );

        let oauth = test_tunnel(
            "ngrok",
            3000,
            "oauth",
            serde_json::json!({"provider": "google", "client_id": "cid", "client_secret": "csec"}),
        );
        let policy = portal_ngrok_policy_json(&oauth).unwrap().unwrap();
        assert_eq!(
            policy,
            serde_json::json!({"on_http_request": [{"actions": [{
                "type": "oauth",
                "config": {"provider": "google", "client_id": "cid", "client_secret": "csec"}
            }]}]})
        );

        let ip = test_tunnel(
            "ngrok",
            3000,
            "ip",
            serde_json::json!({"allow": ["1.2.3.4/32"], "deny": ["5.6.7.8"]}),
        );
        let policy = portal_ngrok_policy_json(&ip).unwrap().unwrap();
        assert_eq!(
            policy,
            serde_json::json!({"on_http_request": [{"actions": [{
                "type": "restrict-ips",
                "config": {"enforce": true, "allow": ["1.2.3.4/32"], "deny": ["5.6.7.8"]}
            }]}]})
        );

        // Hub-enforced auth and non-ngrok providers produce no native policy.
        let proxy_basic = test_tunnel(
            "cloudflare",
            3000,
            "basic",
            serde_json::json!({"password": "abcd"}),
        );
        assert_eq!(portal_ngrok_policy_json(&proxy_basic).unwrap(), None);
        let none = test_tunnel("ngrok", 3000, "none", serde_json::json!({}));
        assert_eq!(portal_ngrok_policy_json(&none).unwrap(), None);
    }

    #[test]
    fn portal_provider_args_are_exact_and_shell_free() {
        let tunnel = test_tunnel("cloudflare", 3000, "none", serde_json::json!({}));
        let (program, args) = portal_provider_args(&tunnel, 4321, None, None).unwrap();
        assert_eq!(program, "cloudflared");
        assert_eq!(
            args,
            [
                "tunnel",
                "--no-autoupdate",
                "--url",
                "http://127.0.0.1:4321"
            ]
        );

        let tunnel = test_tunnel("bore", 3000, "none", serde_json::json!({}));
        let (program, args) = portal_provider_args(&tunnel, 4321, None, None).unwrap();
        assert_eq!(program, "bore");
        assert_eq!(args, ["local", "4321", "--to", "bore.pub"]);

        let mut tunnel = test_tunnel("localhost.run", 3000, "none", serde_json::json!({}));
        let (program, args) = portal_provider_args(&tunnel, 4321, None, None).unwrap();
        assert_eq!(program, "ssh");
        assert_eq!(args.last().unwrap(), "nokey@localhost.run");
        let r_index = args.iter().position(|a| a == "-R").unwrap();
        assert_eq!(args[r_index + 1], "80:localhost:4321");
        assert!(args.contains(&"StrictHostKeyChecking=no".to_string()));
        assert!(args.contains(&"ExitOnForwardFailure=yes".to_string()));
        tunnel.subdomain = Some("myapp".into());
        let (_, args) = portal_provider_args(&tunnel, 4321, None, None).unwrap();
        let r_index = args.iter().position(|a| a == "-R").unwrap();
        assert_eq!(args[r_index + 1], "myapp:80:localhost:4321");

        let mut tunnel = test_tunnel(
            "ngrok",
            3000,
            "basic",
            serde_json::json!({"password": "password123"}),
        );
        tunnel.custom_domain = Some("example.com".into());
        let (program, args) = portal_provider_args(
            &tunnel,
            4321,
            Some("tok_123"),
            Some(Path::new("/tmp/policy file.json")),
        )
        .unwrap();
        assert_eq!(program, "ngrok");
        assert_eq!(
            args,
            [
                "http",
                "http://127.0.0.1:4321",
                "--authtoken",
                "tok_123",
                "--log",
                "stdout",
                "--log-format",
                "json",
                "--log-level",
                "info",
                "--url",
                "https://example.com",
                "--traffic-policy-file",
                "/tmp/policy file.json",
            ]
        );
        // Missing token is a clean error, not a panic.
        assert!(portal_provider_args(&tunnel, 4321, None, None).is_err());
    }

    #[test]
    fn portal_log_parsers_extract_urls_and_errors() {
        let ngrok = test_tunnel("ngrok", 3000, "none", serde_json::json!({}));
        assert_eq!(
            portal_extract_url(
                r#"{"url":"https://abc-123.ngrok-free.app","msg":"started tunnel"}"#,
                &ngrok
            ),
            Some("https://abc-123.ngrok-free.app".into())
        );
        assert_eq!(
            portal_extract_url(r#"{"url":"http://abc.ngrok-free.app"}"#, &ngrok),
            None
        );
        assert_eq!(
            portal_extract_url(r#"{"url":"https://evil.example"}"#, &ngrok),
            None
        );
        assert_eq!(
            portal_extract_log_error(r#"{"err":"authentication failed","lvl":"eror"}"#, "ngrok"),
            Some("ngrok: authentication failed".into())
        );
        assert_eq!(
            portal_extract_log_error(r#"{"msg":"no error here"}"#, "ngrok"),
            None
        );

        let cloudflare = test_tunnel("cloudflare", 3000, "none", serde_json::json!({}));
        assert_eq!(
            portal_extract_url(
                "INF +-------------------------------------------------------------------------------------+ https://random-words-here.trycloudflare.com",
                &cloudflare
            ),
            Some("https://random-words-here.trycloudflare.com".into())
        );
        assert_eq!(
            portal_extract_url(
                r#"{"url":"https://x.trycloudflare.com"} trailing"#,
                &cloudflare
            ),
            Some("https://x.trycloudflare.com".into())
        );
        assert_eq!(portal_extract_url("https://example.com", &cloudflare), None);
        assert_eq!(
            portal_extract_log_error("ERR failed to request quick Tunnel: dial tcp", "cloudflare"),
            Some("ERR failed to request quick Tunnel: dial tcp".into())
        );

        let lhr = test_tunnel("localhost.run", 3000, "none", serde_json::json!({}));
        assert_eq!(
            portal_extract_url(
                "abc123.lhr.life tunneled with tls termination, https://abc123.lhr.life",
                &lhr
            ),
            Some("https://abc123.lhr.life".into())
        );
        assert_eq!(portal_extract_url("https://elsewhere.example", &lhr), None);

        let bore = test_tunnel("bore", 3000, "none", serde_json::json!({}));
        assert_eq!(
            portal_extract_url("listening at bore.pub:45678", &bore),
            Some("http://bore.pub:45678".into())
        );
        assert_eq!(portal_extract_url("listening at bore.pub:", &bore), None);
    }

    #[test]
    fn portal_cidr_auth_and_base64_helpers() {
        let cidr = portal_parse_cidr("10.0.0.0/8").unwrap();
        assert!(cidr.contains("10.20.30.40".parse().unwrap()));
        assert!(!cidr.contains("11.0.0.1".parse().unwrap()));
        assert!(portal_parse_cidr("10.0.0.1")
            .unwrap()
            .contains("10.0.0.1".parse().unwrap()));
        let cidr6 = portal_parse_cidr("2001:db8::/32").unwrap();
        assert!(cidr6.contains("2001:db8::1".parse().unwrap()));
        assert!(!cidr6.contains("2001:db9::1".parse().unwrap()));
        assert!(portal_parse_cidr("10.0.0.0/33").is_none());
        assert!(portal_parse_cidr("not-an-ip").is_none());

        let allow = vec!["10.0.0.0/8".to_string()];
        let deny = vec!["10.1.0.0/16".to_string()];
        assert!(portal_ip_allowed("10.0.1.5", &allow, &deny));
        assert!(!portal_ip_allowed("10.1.2.3", &allow, &deny));
        assert!(!portal_ip_allowed("192.168.1.1", &allow, &deny));
        assert!(!portal_ip_allowed("garbage", &allow, &deny));

        let encoded = portal_base64_encode(b"admin:s3cret");
        assert_eq!(encoded, "YWRtaW46czNjcmV0");
        assert_eq!(portal_base64_decode(&encoded).unwrap(), b"admin:s3cret");
        assert_eq!(portal_base64_decode("YWRtaW4=").unwrap(), b"admin");
        assert!(portal_base64_decode("!!!").is_none());
        assert!(portal_constant_time_eq(b"abc", b"abc"));
        assert!(!portal_constant_time_eq(b"abc", b"abd"));
        assert!(!portal_constant_time_eq(b"abc", b"ab"));

        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Basic {encoded}").parse().unwrap(),
        );
        assert!(portal_basic_authorized(&headers, "admin", "s3cret"));
        assert!(!portal_basic_authorized(&headers, "admin", "wrong"));
        assert!(!portal_basic_authorized(&headers, "other", "s3cret"));
        headers.insert(header::AUTHORIZATION, "Bearer token".parse().unwrap());
        assert!(!portal_basic_authorized(&headers, "admin", "s3cret"));
    }

    #[test]
    fn portal_env_file_and_secret_permissions() {
        let path = std::env::temp_dir().join(format!("portal_env_test_{}.env", std::process::id()));
        std::fs::write(
            &path,
            "# comment\nNGROK_AUTHTOKEN=\"tok_test\"\n\nPORTAL_TELEGRAM_CHAT_ID='12345'\nBAD LINE\n",
        )
        .unwrap();
        let parsed = portal_parse_env_file(&path);
        assert_eq!(
            parsed.get("NGROK_AUTHTOKEN").map(String::as_str),
            Some("tok_test")
        );
        assert_eq!(
            parsed.get("PORTAL_TELEGRAM_CHAT_ID").map(String::as_str),
            Some("12345")
        );
        assert_eq!(parsed.len(), 2);
        assert!(portal_parse_env_file(Path::new("/nonexistent/portal.env")).is_empty());
        let _ = std::fs::remove_file(&path);

        use std::os::unix::fs::PermissionsExt;
        let secret =
            std::env::temp_dir().join(format!("portal_secret_test_{}.env", std::process::id()));
        portal_write_secret_file(&secret, "KEY=value\n").unwrap();
        let mode = std::fs::metadata(&secret).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_file(&secret);
    }

    #[test]
    fn portal_store_crud_events_and_stats() {
        let store = PortalStore::open_in_memory().unwrap();
        let tunnel = test_tunnel("cloudflare", 3000, "none", serde_json::json!({}));
        portal_insert_tunnel(&store.conn, &tunnel).unwrap();
        assert_eq!(
            portal_get_tunnel(&store.conn, "test-tunnel")
                .unwrap()
                .unwrap()
                .local_port,
            3000
        );
        assert!(portal_get_tunnel(&store.conn, "missing").unwrap().is_none());
        assert_eq!(portal_list_tunnels(&store.conn).unwrap().len(), 1);

        let mut updated = tunnel.clone();
        updated.local_port = 3001;
        updated.auth_type = "basic".into();
        updated.auth_config = serde_json::json!({"username": "u", "password": "password"});
        updated.routes = vec![PortalRoute {
            path_prefix: "/api".into(),
            port: 5000,
            strip_prefix: true,
        }];
        portal_update_tunnel_row(&store.conn, &updated).unwrap();
        let loaded = portal_get_tunnel(&store.conn, "test-tunnel")
            .unwrap()
            .unwrap();
        assert_eq!(loaded.local_port, 3001);
        assert_eq!(loaded.auth_type, "basic");
        assert_eq!(loaded.auth_config["password"], "password");
        assert_eq!(loaded.routes, updated.routes.clone());

        portal_record_event(&store.conn, "test-tunnel", "started", "first").unwrap();
        portal_record_event(&store.conn, "test-tunnel", "stopped", "second").unwrap();
        let events = portal_list_events(&store.conn, "test-tunnel", 10).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event, "stopped");
        assert_eq!(events[1].message, "first");
        assert_eq!(
            portal_list_events(&store.conn, "test-tunnel", 1)
                .unwrap()
                .len(),
            1
        );

        let now = portal_now_secs();
        portal_record_stats(&store.conn, "test-tunnel", 10, 100, 200, 1, 12.5, 2.0, now).unwrap();
        portal_record_stats(
            &store.conn,
            "test-tunnel",
            20,
            300,
            400,
            2,
            20.0,
            4.0,
            now + 1,
        )
        .unwrap();
        let stats = portal_list_stats(&store.conn, "test-tunnel", 24).unwrap();
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].requests, 10);
        assert_eq!(stats[1].requests, 20);
        let old = now.saturating_sub(PORTAL_STATS_RETENTION_DAYS * 86_400 + 60);
        portal_record_stats(&store.conn, "test-tunnel", 1, 1, 1, 0, 1.0, 0.1, old).unwrap();
        assert_eq!(portal_prune_stats(&store.conn).unwrap(), 1);
        assert_eq!(
            portal_list_stats(&store.conn, "test-tunnel", 24)
                .unwrap()
                .len(),
            2
        );

        portal_delete_tunnel_row(&store.conn, "test-tunnel").unwrap();
        assert!(portal_get_tunnel(&store.conn, "test-tunnel")
            .unwrap()
            .is_none());
        assert!(portal_list_tunnels(&store.conn).unwrap().is_empty());
    }

    #[test]
    fn portal_suggestions_find_listening_services_and_ports() {
        let store = PortalStore::open_in_memory().unwrap();
        let listening: HashSet<u16> = [5000, 3000, 5001, 4040, 8080, 40000].into_iter().collect();
        let suggestions = portal_build_suggestions(&store.conn, &listening);
        let ids: Vec<(u16, String, String)> = suggestions
            .iter()
            .map(|s| (s.port, s.kind.clone(), s.suggested_name.clone()))
            .collect();
        assert_eq!(
            ids,
            vec![
                (5000, "service".into(), "asf-erp".into()),
                (3000, "port".into(), "port-3000".into()),
                (5001, "port".into(), "port-5001".into()),
            ]
        );
        assert_eq!(suggestions[0].target_service.as_deref(), Some("asf-erp"));

        // Tunneled ports and names are excluded/avoided.
        let tunnel = test_tunnel("cloudflare", 3000, "none", serde_json::json!({}));
        portal_insert_tunnel(&store.conn, &tunnel).unwrap();
        let suggestions = portal_build_suggestions(&store.conn, &listening);
        assert!(suggestions.iter().all(|s| s.port != 3000));
        let mut erp = tunnel.clone();
        erp.id = "erp".into();
        erp.name = "erp".into();
        erp.local_port = 5000;
        portal_insert_tunnel(&store.conn, &erp).unwrap();
        let suggestions = portal_build_suggestions(&store.conn, &listening);
        assert!(suggestions.iter().all(|s| s.port != 5000));

        assert_eq!(portal_next_free_name(&store.conn, "erp"), "erp-2");
        assert_eq!(portal_next_free_name(&store.conn, "fresh"), "fresh");
        let fake = test_tunnel("cloudflare", 3002, "none", serde_json::json!({}));
        let mut fake = fake;
        fake.id = "port-5001".into();
        fake.name = "port-5001".into();
        portal_insert_tunnel(&store.conn, &fake).unwrap();
        assert_eq!(
            portal_next_free_name(&store.conn, "port-5001"),
            "port-5001-2"
        );
    }

    #[test]
    fn portal_route_matching_and_auth_checks() {
        let routes = vec![
            PortalRoute {
                path_prefix: "/".into(),
                port: 3000,
                strip_prefix: false,
            },
            PortalRoute {
                path_prefix: "/api".into(),
                port: 5000,
                strip_prefix: false,
            },
            PortalRoute {
                path_prefix: "/api/v2".into(),
                port: 5001,
                strip_prefix: true,
            },
        ];
        let make_ctx = |auth_type: &str,
                        auth_config: serde_json::Value,
                        expires_at: Option<u64>| PortalProxyCtx {
            tunnel_id: "t".into(),
            provider: "cloudflare".into(),
            local_port: 3000,
            scheme: "http".into(),
            auth_type: auth_type.into(),
            auth_config,
            expires_at,
            routes: routes.clone(),
            shared: Arc::new(PortalProxyShared::new()),
        };
        let ctx = make_ctx("none", serde_json::json!({}), None);
        assert_eq!(portal_resolve_route(&ctx, "/", None), (3000, "/".into()));
        assert_eq!(
            portal_resolve_route(&ctx, "/apix", None),
            (3000, "/apix".into())
        );
        assert_eq!(
            portal_resolve_route(&ctx, "/api", Some("a=1")),
            (5000, "/api?a=1".into())
        );
        assert_eq!(
            portal_resolve_route(&ctx, "/api/users", None),
            (5000, "/api/users".into())
        );
        assert_eq!(
            portal_resolve_route(&ctx, "/api/v2", None),
            (5001, "/".into())
        );
        assert_eq!(
            portal_resolve_route(&ctx, "/api/v2/items", Some("x=1")),
            (5001, "/items?x=1".into())
        );

        // Basic auth enforced by the hub for non-ngrok tunnels.
        let basic = make_ctx(
            "basic",
            serde_json::json!({"username": "alice", "password": "s3cret"}),
            None,
        );
        let empty = HeaderMap::new();
        let failure = portal_proxy_auth_failure(&basic, &empty).expect("401 expected");
        assert_eq!(failure.status(), StatusCode::UNAUTHORIZED);
        assert!(failure.headers().contains_key(header::WWW_AUTHENTICATE));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Basic {}", portal_base64_encode(b"alice:s3cret"))
                .parse()
                .unwrap(),
        );
        assert!(portal_proxy_auth_failure(&basic, &headers).is_none());

        // ngrok handles basic/OAuth/IP natively; proxy must not double-check.
        let mut ngrok_ctx = make_ctx("basic", serde_json::json!({"password": "password"}), None);
        ngrok_ctx.provider = "ngrok".into();
        assert!(portal_proxy_auth_failure(&ngrok_ctx, &empty).is_none());

        // IP allowlist enforced from CF-Connecting-IP only, for cloudflare.
        let ip = make_ctx("ip", serde_json::json!({"allow": ["10.0.0.0/8"]}), None);
        assert_eq!(
            portal_proxy_auth_failure(&ip, &empty).unwrap().status(),
            StatusCode::FORBIDDEN
        );
        let mut headers = HeaderMap::new();
        headers.insert("cf-connecting-ip", "10.1.2.3".parse().unwrap());
        assert!(portal_proxy_auth_failure(&ip, &headers).is_none());
        let mut spoof = HeaderMap::new();
        spoof.insert("x-forwarded-for", "10.1.2.3".parse().unwrap());
        assert_eq!(
            portal_proxy_auth_failure(&ip, &spoof).unwrap().status(),
            StatusCode::FORBIDDEN
        );

        // Expired tunnels are rejected even with valid auth.
        let expired = make_ctx(
            "basic",
            serde_json::json!({"username": "alice", "password": "s3cret"}),
            Some(portal_now_secs().saturating_sub(1)),
        );
        assert_eq!(
            portal_proxy_auth_failure(&expired, &headers)
                .unwrap()
                .status(),
            StatusCode::GONE
        );
    }
}
