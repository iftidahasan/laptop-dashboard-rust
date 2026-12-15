use anyhow::Context;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, get_service, post},
    Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use sysinfo::{Components, Disks, Networks, Pid, System};
use tokio::sync::{broadcast, Mutex};
use tower_http::services::ServeDir;
use tracing::info;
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
            "/api/health": { "get": { "summary": "Health check" } },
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
        .route("/api/system/details", get(api_system_details))
        .route("/api/resources", get(api_resources))
        .route("/api/ports", get(api_ports))
        .route("/api/processes", get(api_processes))
        .route("/api/services", get(api_services))
        .route("/api/apps", get(api_apps))
        .route("/api/apps/action", post(api_app_action))
        .route("/api/sensors", get(api_sensors))
        .route("/api/battery", get(api_battery))
        .route("/api/disks", get(api_disks))
        .route("/api/network", get(api_network))
        .route("/api/logs", get(api_logs))
        .route("/api/health", get(api_health))
        .route("/api/openapi.json", get(api_openapi))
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
}
