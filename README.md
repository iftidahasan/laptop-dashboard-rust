# Laptop System Dashboard (Rust)

> A real-time, local-only system monitoring dashboard for Linux. Single binary, zero runtime dependencies.

![Dashboard](docs/screenshot.png)

---

## TL;DR

```bash
git clone https://github.com/yourname/laptop-dashboard-rust
cd laptop-dashboard-rust
./run.sh
# Open http://127.0.0.1:8080
```

---

## What You See

| Tab | Data | Refresh |
|-----|------|---------|
| **Overview** | CPU/RAM/Disk/Net sparklines + load + uptime | 5s (WebSocket) |
| **Ports** | All listening TCP/UDP ports, PID, process, user, command | 15s |
| **Processes** | Top 50 by CPU+MEM, searchable, PID, user, status, cmdline | 10s |
| **Services** | Active systemd units + Docker containers | 30s |

**System bar:** hostname, kernel, distro, arch, CPU cores, total RAM, uptime

---

## Why Rust?

| Aspect | Python (psutil) | Rust (sysinfo) |
|--------|-----------------|----------------|
| Binary size | ~50 MB (venv) | **~3 MB** |
| RSS at runtime | ~80 MB | **~15 MB** |
| Startup time | ~2s | **~50ms** |
| CPU overhead | measurable | negligible |
| Deployment | `pip install` + venv | **copy binary** |

---

## Requirements

- **Linux** (uses `/proc`, `systemctl`, `docker`)
- **Rust 1.70+** to build (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`)
- No runtime deps — single statically-linked binary

---

## Installation

### From Source (recommended)
```bash
git clone <this-repo>
cd laptop-dashboard-rust
./run.sh
```

### Pre-built Binary (if released)
```bash
wget https://github.com/.../laptop-dashboard-x86_64-linux
chmod +x laptop-dashboard
./laptop-dashboard
```

---

## Usage

```bash
# Default: http://127.0.0.1:8080
./target/release/laptop-dashboard

# Custom port (edit main.rs: SocketAddr::from(([127,0,0,1], PORT)))
```

Open browser → **http://127.0.0.1:8080**

### Keyboard Shortcuts
| Key | Action |
|-----|--------|
| `1` `2` `3` `4` | Switch tabs (Overview/Ports/Processes/Services) |
| `F` | Focus port filter |
| `P` | Focus process filter |
| `R` | Force reconnect WS |

---

## Architecture

```
┌─────────────┐     ┌──────────────┐     ┌─────────────┐
│   Browser   │────►│  Axum HTTP   │────►│   sysinfo   │
│  (SPA)      │◄───►│  + WebSocket │◄───►│  /proc/*    │
└─────────────┘     └──────────────┘     └─────────────┘
       │                   │                    │
       │                   ▼                    │
       │            ┌──────────────┐            │
       └───────────►│  Broadcast   │◄───────────┘
                    │   Channel    │
                    └──────────────┘
```

- **Backend:** `src/main.rs` (~570 lines) — Axum + tokio + sysinfo
- **Frontend:** `static/index.html` + `dashboard.js` — Tailwind/Chart.js/htmx via CDN
- **Real-time:** WebSocket push (no polling)
- **Security:** `127.0.0.1:8080` only — no auth, no TLS

---

## API

### REST (initial load)
```
GET /api/system      → SystemInfo
GET /api/resources   → ResourceSnapshot
GET /api/ports       → PortInfo[]
GET /api/processes   → ProcessInfo[]
GET /api/services    → ServiceInfo[]
```

### WebSocket `/ws`
```json
// On connect
{ "type": "Init", "data": { "system":{}, "resources":{}, "ports":[], "processes":[], "services":[] } }

// Periodic
{ "type": "Resources", "data": {...} }      // 5s
{ "type": "Ports", "data": [...] }          // 15s
{ "type": "Processes", "data": [...] }      // 10s
{ "type": "Services", "data": [...] }       // 30s
```

Full spec: [`docs/api.md`](docs/api.md)

---

## Extending

| Want to add... | Where |
|----------------|-------|
| New metric (GPU, batteries, etc.) | `get_resources()` + WS message + chart |
| New tab (containers, logs, etc.) | `index.html` tab + `dashboard.js` render |
| New REST endpoint | Router in `main()` + handler fn |
| New collector | Pure fn in collectors section + call from broadcast |

Guide: [`docs/development.md`](docs/development.md)

---

## Screenshots

> **Add your own:** Run dashboard → press `Print Screen` → save as `docs/screenshot.png`

### Overview Tab
![Overview](docs/screenshot-overview.png)

### Ports Tab
![Ports](docs/screenshot-ports.png)

### Processes Tab
![Processes](docs/screenshot-processes.png)

### Services Tab
![Services](docs/screenshot-services.png)

---

## Security

- **Localhost only** — binds to `127.0.0.1`
- **No authentication** — single-user local tool
- **No HTTPS** — use SSH tunnel for remote: `ssh -L 8080:localhost:8080 user@host`
- **Read-only** — no process control, no write operations

---

## License

MIT — use freely.

---

## Related

- [sysinfo](https://github.com/GuillaumeGomez/sysinfo) — cross-platform system info
- [Axum](https://github.com/tokio-rs/axum) — ergonomic web framework
- [Chart.js](https://www.chartjs.org/) — simple charts
- [htmx](https://htmx.org/) — hypermedia-driven UI