# API Reference — Laptop Dashboard

JSON API + WebSocket feed. The server binds to `0.0.0.0:8080`, so it is
reachable through loopback, Tailscale, and the LAN.

- Interactive endpoint list: <http://127.0.0.1:8080/api/docs>
- OpenAPI document: <http://127.0.0.1:8080/api/openapi.json>
- Prometheus scrape target: <http://127.0.0.1:8080/metrics>
- From a phone/Tailscale device, replace `127.0.0.1` with `tailscale ip -4`
  output (e.g. `http://100.x.y.z:8080`).

---

## Conventions

| Rule | Detail |
|------|--------|
| Content type | `application/json` for all REST endpoints except `/metrics` (`text/plain; version=0.0.4`) |
| CSRF guard | Every `POST` must include `X-Requested-With: XMLHttpRequest` **or** `X-CSRF-Token: <anything>` |
| Validation | Service names, actions, signals, units and priorities are allowlisted/validated server-side |
| Auth | None. CSRF headers block cross-site form posts but are not a login; keep the port on a trusted tailnet/LAN |
| Errors | JSON body `{ "success": false, "message": "..." }`; no structured error envelope |
| Status codes | `200` on success (including rejected control actions), `404` for unknown paths/static files |

Example CSRF-safe request:

```bash
curl -s -X POST http://127.0.0.1:8080/api/process/kill \
  -H 'X-Requested-With: XMLHttpRequest' \
  -H 'Content-Type: application/json' \
  -d '{"pid":4242,"signal":"TERM"}'
```

---

## Endpoint Overview

| Method | Path | Returns |
|--------|------|---------|
| GET | `/api/system` | `SystemInfo` |
| GET | `/api/system/details` | `SystemDetails` |
| GET | `/api/resources` | `ResourceSnapshot` |
| GET | `/api/ports` | `PortInfo[]` |
| GET | `/api/processes` | `ProcessInfo[]` |
| GET | `/api/services` | `ServiceInfo[]` |
| GET | `/api/apps` | `AppInfo[]` |
| GET | `/api/sensors` | `SensorsSnapshot` |
| GET | `/api/battery` | `BatterySnapshot` |
| GET | `/api/disks` | `DiskInfo[]` |
| GET | `/api/network` | `NetworkSnapshot` |
| GET | `/api/logs` | `LogsResponse` |
| GET | `/api/health` | `{ "status": "ok", "version": "..." }` |
| GET | `/api/openapi.json` | OpenAPI 3.0 document |
| GET | `/api/docs` | Rendered API reference (HTML) |
| GET | `/metrics` | Prometheus text exposition |
| POST | `/api/control` | `ControlResponse` |
| POST | `/api/process/kill` | `ControlResponse` |
| POST | `/api/service/action` | `ControlResponse` |
| POST | `/api/apps/action` | `ControlResponse` |

---

## GET `/api/system`

Static host information.

```json
{
  "hostname": "whoami",
  "kernel": "7.1.5+kali-amd64",
  "distro": "kali",
  "arch": "x86_64",
  "uptime_seconds": 255247,
  "uptime_human": "2d 22h 54m",
  "boot_time": 1796898095,
  "cpu_count": 8,
  "cpu_count_physical": 6,
  "memory_total_gb": 7.49
}
```

---

## GET `/api/system/details`

Hardware and software inventory. Collected once at startup and cached.

```json
{
  "vendor": "LENOVO",
  "product": "20XW...",
  "board": "20XW...",
  "bios_version": "N34ET...",
  "kernel_cmdline": "BOOT_IMAGE=/vmlinuz...",
  "package_manager": "dpkg",
  "package_count": 3378,
  "modules": [{ "name": "kvm_intel", "size": 393216, "used_by": 0 }],
  "environment": [{ "key": "SHELL", "value": "/bin/zsh" }]
}
```

`environment` is filtered to `PATH`, `SHELL`, `TERM`, `LANG`, `XDG_*`, `DESKTOP_SESSION`.

---

## GET `/api/resources`

Current resource snapshot. Refreshes sysinfo, disks, components and network counters.

```json
{
  "timestamp": 1797153345.50363,
  "cpu_percent": 37.68,
  "cpu_per_core": [44.8, 28.9, 35.3, 53.6, 34.9, 36.7, 32.2, 34.2],
  "memory_percent": 74.18,
  "memory_used_mb": 5692.8,
  "memory_total_mb": 7673.6,
  "swap_used_mb": 1433.0,
  "swap_total_mb": 7884.0,
  "disk_percent": 17.9,
  "disk_used_gb": 82.6,
  "disk_total_gb": 460.7,
  "net_sent_mb_s": 0.012,
  "net_recv_mb_s": 0.045,
  "load_1m": 1.23,
  "load_5m": 1.15,
  "load_15m": 1.08,
  "temperatures": { "coretemp Package id 0": 46.0 },
  "profile": "balanced",
  "available_profiles": ["performance", "balanced", "power-saver"],
  "governor": "powersave",
  "available_governors": ["performance", "powersave"]
}
```

---

## GET `/api/ports`

Listening TCP sockets plus bound UDP sockets, enriched with the owning process.

```json
[
  {
    "port": 8080,
    "protocol": "tcp",
    "pid": 5678,
    "process_name": "laptop-dashboard",
    "username": "whoami",
    "command": "./target/release/laptop-dashboard",
    "local_address": "127.0.0.1:8080",
    "state": "LISTEN",
    "service_name": "http-alt"
  }
]
```

`service_name` comes from `/etc/services` (falls back to `—`).

---

## GET `/api/processes`

Top 100 processes by combined CPU and memory usage.

`cpu_percent` follows `top(1)` semantics: 100% is one fully busy core, so a
multi-threaded process can report up to `cores × 100`. Rates are measured
between system snapshots, so repeated reads of the same snapshot return the
same value.

```json
[
  {
    "pid": 1469800,
    "parent_pid": 1469700,
    "name": "firefox",
    "cpu_percent": 12.3,
    "memory_percent": 5.6,
    "memory_mb": 433.4,
    "username": "whoami",
    "cmdline": "/usr/lib/firefox/firefox",
    "status": "Run"
  }
]
```

---

## GET `/api/services`

Active systemd units + Docker containers.

```json
[
  {
    "name": "docker.service",
    "status": "active",
    "service_type": "systemd",
    "description": "Docker Application Container Engine"
  },
  {
    "name": "my-container",
    "status": "Up 2 hours",
    "service_type": "docker",
    "description": "Ports: 0.0.0.0:8080->80/tcp"
  }
]
```

---

## GET `/api/apps`

Hosted apps from `APP_REGISTRY` with systemd status, cgroup usage and autostart
state. Only registry entries are returned; the endpoint does not enumerate
arbitrary units.

```json
[
  {
    "id": "asf-erp",
    "name": "AsfErp",
    "description": "Flask ERP and POS web app",
    "unit": "asf-erp-web.service",
    "status": "active",
    "enabled": true,
    "enableable": true,
    "listening": true,
    "port": 5000,
    "exposure": "Tailnet + LAN",
    "pid": 1225179,
    "cpu_percent": 0.4,
    "memory_mb": 92.5,
    "uptime_seconds": 3720,
    "public_url": null,
    "allow_stop": true
  }
]
```

`status` is the systemd `ActiveState` (`active`, `inactive`, `failed`, …).
`cpu_percent` and `memory_mb` are summed across the unit's cgroup, with the
same `top(1)` CPU semantics as `/api/processes`.
`public_url` is filled from the local tunnel admin API when one is available.

---

## GET `/api/sensors`

Temperatures (sysinfo components), fan speeds (`/sys/class/hwmon`) and GPUs
(`nvidia-smi` / `rocm-smi` when installed).

```json
{
  "components": [
    { "label": "Package id 0", "sensor_type": "cpu", "temperature": 46.0, "max": 100.0, "critical": 100.0 }
  ],
  "fans": [{ "label": "thinkpad", "rpm": 0 }],
  "gpus": [
    { "name": "NVIDIA GeForce RTX 3050", "vendor": "NVIDIA", "utilization": 3.0, "memory_used_mb": 512.0, "memory_total_mb": 4096.0, "temperature": 44.0, "power_w": 12.4 }
  ]
}
```

Empty arrays mean the hardware/CLI is unavailable. `sensor_type` is classified
from the hwmon label as `cpu`, `gpu`, `disk`, `wifi`, or `other`.

---

## GET `/api/battery`

Battery, AC state and power tuning from `/sys/class/power_supply` +
`/sys/firmware/acpi/platform_profile` + CPU governor.

```json
{
  "batteries": [
    {
      "name": "BAT0",
      "status": "Discharging",
      "capacity_percent": 67.0,
      "energy_now_wh": 32.1,
      "energy_full_wh": 48.0,
      "energy_design_wh": 51.0,
      "health_percent": 94.1,
      "power_w": 8.7,
      "voltage_v": 12.2,
      "cycle_count": 143,
      "time_remaining_minutes": 221
    }
  ],
  "ac_online": false,
  "profile": "balanced",
  "available_profiles": ["performance", "balanced", "power-saver"],
  "governor": "powersave",
  "available_governors": ["performance", "powersave"]
}
```

Desktops return `{ "batteries": [], "ac_online": true, ... }`.

---

## GET `/api/disks`

Per-mount usage, inode usage, mount options and I/O rates from `/proc/diskstats`.

```json
[
  {
    "name": "nvme0n1p2",
    "mount_point": "/",
    "file_system": "ext4",
    "options": "rw,nosuid,relatime,errors=remount-ro",
    "total_gb": 459.8,
    "used_gb": 82.5,
    "percent": 17.9,
    "inodes_total": 30687232,
    "inodes_used": 1302273,
    "inodes_percent": 4.2,
    "removable": false,
    "read_only": false,
    "read_mb_s": 0.2,
    "write_mb_s": 0.0,
    "read_iops": 23.0,
    "write_iops": 1.0
  }
]
```

Rates are deltas since the previous collection; the first call returns zeros.

---

## GET `/api/network`

Per-interface totals/rates + a connection table.

```json
{
  "interfaces": [
    {
      "name": "wlan0",
      "ip_addresses": "192.168.1.42/24, fe80::.../64",
      "mac": "aa:bb:cc:dd:ee:ff",
      "mtu": 1500,
      "state": "Up",
      "link_speed_mbps": 866,
      "received_total_mb": 12345.6,
      "transmitted_total_mb": 2345.6,
      "recv_mb_s": 0.8,
      "sent_mb_s": 0.1
    }
  ],
  "connections": [
    {
      "protocol": "tcp",
      "local_address": "192.168.1.42:51234",
      "remote_address": "140.82.121.4:443",
      "state": "ESTABLISHED",
      "pid": 4242,
      "process_name": "firefox"
    }
  ]
}
```

Loopback is included and shown as its own interface.

---

## GET `/api/logs`

Tail journald, the kernel ring buffer, or a Docker container.

| Query | Values | Default |
|-------|--------|---------|
| `source` | `journal`, `kernel`, `docker` | `journal` |
| `unit` | systemd unit or container name | — |
| `priority` | `0-7` or `emerg`…`debug` | — |
| `lines` | `10-2000` | `200` |

```json
{
  "success": true,
  "message": "journalctl",
  "lines": ["2026-12-14T04:35:01-0500 host kernel: ..."]
}
```

Docker requires `unit`; without it the response is
`{ "success": false, "message": "docker logs require a container name", "lines": [] }`.
`message` carries the command's stderr (or a status label) on success too.

---

## POST `/api/process/kill`

```json
{ "pid": 4242, "signal": "TERM" }
```

Allowed signals: `TERM`, `KILL`, `INT`, `HUP`, `9`, `15`, `2`, `1`
(case-insensitive, leading `-` stripped). PID `0`/`1` and the dashboard's own
PID are rejected.

```json
{ "success": true, "message": "Sent SIGTERM to PID 4242" }
```

---

## POST `/api/service/action`

```json
{ "service_type": "systemd", "name": "nginx.service", "action": "restart" }
```

| `service_type` | Allowed actions |
|----------------|-----------------|
| `systemd` | `start`, `stop`, `restart`, `reload`, `enable`, `disable` |
| `docker` | `start`, `stop`, `restart`, `rm` |

Names must match `[A-Za-z0-9@._:-]{1,128}` and cannot start with `-`.
Commands run as the dashboard user; `systemctl` without a user flag targets
system units, so privilege errors are returned in `message`.

---

## POST `/api/apps/action`

Lifecycle control for a hosted app. The app `id` must exist in `APP_REGISTRY`.

```json
{ "id": "asf-erp", "action": "restart" }
```

| Action | Effect |
|--------|--------|
| `start` | `systemctl --user start <unit>` |
| `stop` | `systemctl --user stop <unit>` (rejected for the dashboard itself) |
| `restart` | `systemctl --user restart <unit>` |
| `enable` | enable autostart on boot |
| `disable` | disable autostart |

Requires `X-Requested-With` or `X-CSRF-Token`. Returns
`{ "success": true, "message": "Restarted AsfErp" }` or an error message with
systemctl output.

---

## POST `/api/control`

```json
{ "action": "volume_set", "value": "40" }
```

| Action | Value |
|--------|-------|
| `display_off`, `display_on`, `display_status` | — |
| `mute_toggle`, `volume_up`, `volume_down` | — |
| `volume_set` | `0-100[%]` |
| `brightness_up`, `brightness_down` | — |
| `brightness_set` | `0-100[%]` |
| `mic_mute_toggle`, `bluetooth_toggle` | — |
| `keyboard_backlight_up`, `keyboard_backlight_down` | — |
| `media_play_pause`, `media_next`, `media_prev` | — |
| `lock`, `sleep`, `hibernate` | — |
| `power_profile_set` | profile name from `/api/battery` |
| `governor_set` | governor from `/api/battery` |

Unknown actions and malformed percentages are rejected without executing anything.

---

## GET `/api/health`

```json
{ "status": "ok", "version": "0.1.0" }
```

---

## GET `/metrics`

Prometheus text format. Grafana Alloy / Prometheus scrape config:

```yaml
scrape_configs:
  - job_name: laptop-dashboard
    static_configs:
      - targets: ["127.0.0.1:8080"]
```

Exposed series:

| Metric | Type |
|--------|------|
| `laptop_dashboard_cpu_percent` | gauge |
| `laptop_dashboard_memory_percent` | gauge |
| `laptop_dashboard_disk_percent` | gauge |
| `laptop_dashboard_load1` | gauge |
| `laptop_dashboard_uptime_seconds` | counter |
| `laptop_dashboard_net_sent_mb_s` | gauge |
| `laptop_dashboard_net_recv_mb_s` | gauge |
| `laptop_dashboard_temperature_celsius{sensor="..."}` | gauge |

---

## WebSocket `/ws`

```javascript
const ws = new WebSocket('ws://127.0.0.1:8080/ws');
ws.onmessage = (event) => {
  const msg = JSON.parse(event.data); // { type, data }
};
```

The client does not send messages. Browsers keep the socket alive; the server
drops dead connections and the frontend reconnects with exponential backoff.

### Message Types

| Type | Payload | Frequency |
|------|---------|-----------|
| `Init` | `InitData` | Once on connect |
| `Resources` | `ResourceSnapshot` | 5 s |
| `Processes` | `ProcessInfo[]` | 10 s |
| `Network` | `NetworkSnapshot` | 10 s |
| `Ports` | `PortInfo[]` | 15 s |
| `Sensors` | `SensorsSnapshot` | 15 s |
| `Services` | `ServiceInfo[]` | 30 s |
| `Apps` | `AppInfo[]` | 10 s |
| `Battery` | `BatterySnapshot` | 30 s |
| `Disks` | `DiskInfo[]` | 30 s |
| `SystemDetails` | `SystemDetails` | Init only (REST refresh available) |

### InitData

```json
{
  "system": { "...SystemInfo" },
  "details": { "...SystemDetails" },
  "resources": { "...ResourceSnapshot" },
  "ports": [ "...PortInfo" ],
  "processes": [ "...ProcessInfo" ],
  "services": [ "...ServiceInfo" ],
  "apps": [ "...AppInfo" ],
  "sensors": { "...SensorsSnapshot" },
  "battery": { "...BatterySnapshot" },
  "disks": [ "...DiskInfo" ],
  "network": { "...NetworkSnapshot" }
}
```

### Python example

```python
import asyncio, json, websockets

async def monitor():
    async with websockets.connect("ws://127.0.0.1:8080/ws") as ws:
        init = json.loads(await ws.recv())["data"]
        print(f"Host: {init['system']['hostname']}")
        print(f"Disks: {len(init['disks'])}  Interfaces: {len(init['network']['interfaces'])}")

        async for raw in ws:
            msg = json.loads(raw)
            if msg["type"] == "Resources":
                r = msg["data"]
                print(f"CPU {r['cpu_percent']:.1f}%  RAM {r['memory_percent']:.1f}%")

asyncio.run(monitor())
```

### Rust example

```rust
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (ws, _) = connect_async("ws://127.0.0.1:8080/ws").await?;
    let (mut _write, mut read) = ws.split();

    while let Some(Ok(msg)) = read.next().await {
        if let Message::Text(text) = msg {
            let value: serde_json::Value = serde_json::from_str(&text)?;
            match value["type"].as_str() {
                Some("Init") => println!("Connected to {}", value["data"]["system"]["hostname"]),
                Some("Resources") => println!("CPU {}%", value["data"]["cpu_percent"]),
                _ => {}
            }
        }
    }
    Ok(())
}
```

---

## Error Responses

| Status | Condition |
|--------|-----------|
| `200` | Handled request; control failures are reported in JSON |
| `404` | Unknown route or missing static file |

There is no rate limiting or authentication: the server is single-user and
intended for a trusted tailnet/LAN. Anyone who can reach port 8080 can read
metrics and invoke the CSRF-guarded control endpoints.
