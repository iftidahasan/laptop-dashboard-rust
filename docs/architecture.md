# Laptop System Dashboard (Rust)

A real-time, local-only system monitoring dashboard for Linux. Built with **Axum**, **sysinfo**, and **tokio** — single binary, zero dependencies at runtime.

![Dashboard Screenshot](docs/screenshot.png)

---

## Features

| Category | Details |
|----------|---------|
| **Ports** | All listening TCP/UDP ports from `/proc/net/{tcp,udp}` with process enrichment |
| **Resources** | CPU (per-core), RAM, Disk, Network I/O (MB/s), Load average, Temperatures |
| **Processes** | Top 50 by CPU+MEM, searchable, with PID, user, command, status |
| **Services** | Active systemd units + Docker containers (name, status, ports) |
| **System Info** | Hostname, kernel, distro, arch, uptime, CPU cores, total RAM |
| **Real-time** | WebSocket push every 5s (resources), 10s (processes), 15s (ports), 30s (services) |
| **Security** | Binds to `127.0.0.1:8080` only — no auth, no TLS, no external exposure |

---

## Quick Start

```bash
# Build (requires Rust 1.70+)
cargo build --release

# Run
./target/release/laptop-dashboard

# Open browser
# http://127.0.0.1:8080
```

Or use the convenience script:
```bash
./run.sh
```

---

## Architecture

```
┌─────────────────────────────────────────────────────────────┐
│                      Axum HTTP Server                        │
│  ┌──────────────┐  ┌──────────────┐  ┌──────────────┐       │
│  │ REST /api/*  │  │  WebSocket   │  │ Static Files │       │
│  │ (initial)    │◄─┤   /ws        │  │  (SPA)       │       │
│  └──────┬───────┘  └──────┬───────┘  └──────────────┘       │
│         │                 │                                    │
│         ▼                 ▼                                    │
│  ┌──────────────────────────────────────────────┐             │
│  │           AppState (Arc<Mutex<...>>)          │             │
│  │  ┌─────────┐ ┌───────┐ ┌─────────┐ ┌───────┐ │             │
│  │  │ System  │ │Disks  │ │Networks │ │Counters│ │             │
│  │  └─────────┘ └───────┘ └─────────┘ └───────┘ │             │
│  └──────────────────────┬───────────────────────┘             │
│                         │                                      │
│         ┌───────────────┼───────────────┐                      │
│         ▼               ▼               ▼                      │
│  ┌──────────┐    ┌────────────┐ ┌────────────┐                │
│  │ sysinfo  │    │ /proc/net  │ │ systemctl  │                │
│  │ (CPU/MEM)│    │ (ports)    │ │ docker ps  │                │
│  └──────────┘    └────────────┘ └────────────┘                │
└─────────────────────────────────────────────────────────────┘
```

---

## Project Structure

```
laptop-dashboard-rust/
├── Cargo.toml              # Dependencies
├── run.sh                  # Build + run script
├── src/
│   └── main.rs             # Single-file backend (Axum + sysinfo)
├── static/
│   ├── index.html          # SPA layout (Tailwind + Chart.js + htmx via CDN)
│   └── dashboard.js        # WebSocket client + Chart.js rendering
├── docs/
│   ├── architecture.md     # This file
│   ├── api.md              # REST + WS API reference
│   └── development.md      # Contributing / extending guide
└── README.md               # This file
```

---

## API Reference

### REST Endpoints (initial load / non-WS clients)

| Method | Path | Response |
|--------|------|----------|
| GET | `/api/system` | `SystemInfo` |
| GET | `/api/resources` | `ResourceSnapshot` |
| GET | `/api/ports` | `PortInfo[]` |
| GET | `/api/processes` | `ProcessInfo[]` |
| GET | `/api/services` | `ServiceInfo[]` |

### WebSocket `/ws`

**Client → Server:** (none, connection kept alive)

**Server → Client:** JSON messages with `type` tag:

```json
// Initial snapshot (sent immediately on connect)
{ "type": "Init", "data": { "system": {}, "resources": {}, "ports": [], "processes": [], "services": [] } }

// Periodic updates
{ "type": "Resources", "data": { "cpu_percent": 37.6, "memory_percent": 74.2, ... } }
{ "type": "Ports", "data": [ { "port": 8080, "protocol": "tcp", "pid": 1234, ... } ] }
{ "type": "Processes", "data": [ { "pid": 1234, "name": "firefox", "cpu_percent": 12.3, ... } ] }
{ "type": "Services", "data": [ { "name": "docker", "status": "running", "service_type": "systemd", ... } ] }
```

**Broadcast intervals:** Resources=5s, Ports=15s, Processes=10s, Services=30s.

---

## Data Types

```rust
// PortInfo
{ port: u16, protocol: "tcp"|"udp", pid: u32, process_name: String, username: String, command: String, local_address: String }

// ProcessInfo
{ pid: u32, name: String, cpu_percent: f32, memory_percent: f32, memory_mb: f32, username: String, cmdline: String, status: String }

// ResourceSnapshot
{ timestamp: f64, cpu_percent: f32, cpu_per_core: Vec<f32>, memory_percent: f32, memory_used_mb: f32, memory_total_mb: f32, disk_percent: f32, disk_used_gb: f32, disk_total_gb: f32, net_sent_mb_s: f32, net_recv_mb_s: f32, load_1m: f32, load_5m: f32, load_15m: f32, temperatures: HashMap<String, f32> }

// ServiceInfo
{ name: String, status: String, service_type: "systemd"|"docker", description: String }

// SystemInfo
{ hostname: String, kernel: String, distro: String, arch: String, uptime_seconds: u64, uptime_human: String, boot_time: u64, cpu_count: usize, cpu_count_physical: usize, memory_total_gb: f32 }
```

---

## Development

### Prerequisites
- Rust 1.70+ (`rustup install stable`)
- Linux (uses `/proc/net/*`, `/proc/loadavg`, `systemctl`, `docker`)

### Adding a new metric
1. Add field to `ResourceSnapshot` (or new struct)
2. Collect in `get_resources()` using `sysinfo` or `/proc`
3. Add to `Init` and `Resources` WS messages
4. Add chart/card in `static/index.html` + `dashboard.js`

### Adding a new tab
1. Add tab button in `index.html` (follow existing pattern)
2. Add tab panel with table/chart
3. Add WS message type (e.g., `Gpu`, `Containers`)
4. Collect data in `start_broadcast()` with counter
5. Render in `dashboard.js` `handleMessage()`

### Building for distribution
```bash
cargo build --release
strip target/release/laptop-dashboard
# Binary is self-contained, copy anywhere
```

---

## Security Notes

- **Localhost only**: Binds to `127.0.0.1:8080` — no network exposure
- **No authentication**: Intended for single-user local access
- **No HTTPS**: Use SSH tunnel or reverse proxy if remote access needed
- **Process enumeration**: Reads `/proc` — standard Linux permissions apply
- **Docker/systemd**: Requires user in `docker` group for container list

---

## License

MIT — do whatever you want.