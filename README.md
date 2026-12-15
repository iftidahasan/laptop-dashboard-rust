# Laptop System Dashboard (Rust)

> A real-time system monitor for Linux. One Rust binary, a static SPA, no build
> step, no runtime services. Open it locally or from your phone over Tailscale.

![Dashboard](docs/screenshot.png)

---

## TL;DR

```bash
git clone <this-repo>
cd laptop-dashboard-rust
./run.sh
# Local:  http://127.0.0.1:8080
# Phone:  http://<tailscale-ip>:8080   (get it with: tailscale ip -4)
```

---

## What You Get

| Tab | Data | Refresh |
|-----|------|---------|
| **Charts** | CPU (per-core), memory stack, network stack, temperature, disk, battery; 1m–24h ranges; PNG/CSV export | 5 s |
| **Processes** | Top 100 by CPU+memory, sortable, tree view, user/CPU/memory filters, kill with confirmation | 10 s |
| **Ports** | Listening TCP/UDP sockets with PID, process, user, command, service name; state filters; kill-on-port | 15 s |
| **Services** | systemd units + Docker containers; start/stop/restart/reload/enable/disable + logs | 30 s |
| **Apps** | Hosted apps with running state, CPU/RAM/uptime, port, start/stop/restart, autostart on boot | 10 s |
| **Sensors** | CPU/board temperatures, fan RPM, GPU utilization/temperature | 15 s |
| **Battery** | Charge, health, cycles, power draw, time remaining, history, profile/governor switching | 30 s |
| **Disks** | Per-mount usage, inodes, mount options, read/write MB/s + IOPS | 30 s |
| **Network** | Per-interface addresses/rates/link speed, connection table, bandwidth chart | 10 s |
| **Logs** | journalctl, dmesg, docker logs; filters, search highlight, auto-scroll, export | On demand |
| **System** | DMI hardware, kernel cmdline, modules, environment, package count | On demand |
| **Control** | Display, volume, brightness, media, mic, Bluetooth, keyboard backlight, lock/sleep/hibernate | On demand |

Plus: dark/light/auto theme, 3 width modes, high-contrast mode, threshold alerts
with browser notifications, command palette, keyboard shortcuts, and a
phone-optimized layout (compact 2×2 cards, touch-sized controls, scrollable
tabs, stacked process/service cards, bottom-sheet dialogs, notch/safe-area
insets).

---

## Why Rust?

| Aspect | Python (psutil) | Rust (sysinfo) |
|--------|-----------------|----------------|
| Binary size | ~50 MB (venv) | **~3.7 MB stripped** |
| RSS at runtime | ~80 MB | **~15 MB** |
| Startup time | ~2 s | **~50 ms** |
| CPU overhead | measurable | negligible |
| Deployment | `pip install` + venv | **copy binary** |

---

## Requirements

- **Linux** (reads `/proc`, `/sys`; uses `systemctl`, `docker`, `journalctl`,
  `nvidia-smi` when present)
- **Rust 1.70+** to build
- No runtime dependencies; Chart.js is vendored under `static/vendor/` so the
  dashboard works without internet access

---

## Installation

```bash
cargo build --release
./target/release/laptop-dashboard
```

The process serves `static/` from the current working directory, so either run
it from the repository root or install the binary alongside `static/`.

### Optional: user service

```bash
mkdir -p ~/.config/systemd/user
# Create ~/.config/systemd/user/laptop-dashboard.service (full unit in AGENTS.md)
systemctl --user enable --now laptop-dashboard.service
```

See `AGENTS.md` for a complete unit file. The server binds `0.0.0.0:8080`, so
the same dashboard is reachable through loopback, Tailscale, and the LAN.

### Hosted apps

The **Apps** tab manages a fixed registry (`APP_REGISTRY` in `src/main.rs`) of
`systemctl --user` units: live status, cgroup CPU/RAM/uptime, start, stop,
restart, and autostart on boot. Current entries:

| App | Unit | Port |
|-----|------|------|
| System Dashboard | `laptop-dashboard.service` | 8080 |
| AsfErp | `asf-erp-web.service` | 5000 |
| AsfErp Tunnel | `asf-erp-ngrok.service` | 4040 |
| 9Remote | `9remote.service` | 2208 |
| Hermes Gateway | `hermes-gateway.service` | 44965 |
| TexRP Preview | `texrp-preview.service` | 5173 |
| Freeflow | `freeflow.service` | 4141 |

All units are user-level, so they start at boot with linger
(`loginctl enable-linger $USER`) and need no root. Add a new app by creating a
unit under `~/.config/systemd/user/` and adding an `AppDef` entry to the
registry; see `AGENTS.md`.

---

## Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `1`…`9`, `0` | Switch tabs |
| `←` / `→` / `Home` / `End` | Move between tabs when the tab strip is focused |
| `Ctrl/Cmd+K` or `/` | Command palette |
| `T` | Toggle theme |
| `S` | Settings |
| `R` | Refresh current tab |
| `E` | Export CPU chart as PNG |
| `?` | Help overlay |
| `Esc` | Close modal/palette |

---

## Architecture

```
┌─────────────┐     ┌──────────────────┐     ┌─────────────────┐
│   Browser   │────►│   Axum HTTP      │────►│ sysinfo         │
│  static SPA │◄───►│   + WebSocket    │◄───►│ /proc, /sys     │
└─────────────┘     └──────────────────┘     └─────────────────┘
       │                    │                        │
       │                    ▼                        │
       │             ┌──────────────┐                │
       └────────────►│  Broadcast   │◄───────────────┘
                     │   Channel    │
                     └──────────────┘
```

- **Backend:** `src/main.rs` — collectors, WebSocket fanout, REST, control allowlist
- **Frontend:** `static/index.html`, `app.css`, `dashboard.js`, vendored Chart.js
- **Real-time:** WebSocket push (no polling); exponential-backoff reconnect
- **Security:** no auth; keep it on a trusted tailnet/LAN; CSRF header + validation on mutating endpoints

---

## API

Interactive docs: <http://127.0.0.1:8080/api/docs>
OpenAPI JSON: <http://127.0.0.1:8080/api/openapi.json>
Prometheus: <http://127.0.0.1:8080/metrics>

### REST

```
GET  /api/system            → SystemInfo
GET  /api/system/details    → SystemDetails
GET  /api/resources         → ResourceSnapshot
GET  /api/ports             → PortInfo[]
GET  /api/processes         → ProcessInfo[]
GET  /api/services          → ServiceInfo[]
GET  /api/apps              → AppInfo[]
GET  /api/sensors           → SensorsSnapshot
GET  /api/battery           → BatterySnapshot
GET  /api/disks             → DiskInfo[]
GET  /api/network           → NetworkSnapshot
GET  /api/logs              → LogsResponse
GET  /api/health            → { status, version }
POST /api/control           → ControlResponse
POST /api/process/kill      → ControlResponse
POST /api/service/action    → ControlResponse
POST /api/apps/action       → ControlResponse
```

### WebSocket `/ws`

```json
// On connect
{ "type": "Init", "data": { "system": {}, "details": {}, "resources": {},
  "ports": [], "processes": [], "services": [], "apps": [], "sensors": {},
  "battery": {}, "disks": [], "network": {} } }

// Periodic
{ "type": "Resources", "data": {...} }   // 5s
{ "type": "Processes", "data": [...] }   // 10s
{ "type": "Network",   "data": {...} }   // 10s
{ "type": "Ports",     "data": [...] }   // 15s
{ "type": "Sensors",   "data": {...} }   // 15s
{ "type": "Services",  "data": [...] }   // 30s
{ "type": "Apps",      "data": [...] }   // 10s
{ "type": "Battery",   "data": {...} }   // 30s
{ "type": "Disks",     "data": [...] }   // 30s
```

Full spec: [`docs/api.md`](docs/api.md)

---

## Extending

| Want to add... | Where |
|----------------|-------|
| New metric | Collector + `InitData`/broadcast + `WsMessage` variant + chart |
| New tab | `index.html` panel + `dashboard.js` renderer + tab/palette lists |
| New REST endpoint | Route in `main()` + handler |
| New control action | Allowlist in `validate_action` + `execute_control` |

Guide: [`docs/development.md`](docs/development.md)

---

## Screenshots

| Charts (dark) | Processes |
|---------------|-----------|
| ![Charts](docs/screenshot.png) | ![Processes](docs/screenshot-processes.png) |

| Sensors | Network |
|---------|---------|
| ![Sensors](docs/screenshot-sensors.png) | ![Network](docs/screenshot-network.png) |

| Battery | Light theme |
|---------|-------------|
| ![Battery](docs/screenshot-battery.png) | ![Light theme](docs/screenshot-light.png) |

Mobile (390 px):

<img src="docs/screenshot-mobile.png" alt="Mobile layout" width="320">

Captures are taken headlessly from the running dashboard at 1440×1120 (mobile
at 390×844) and stored under `docs/`.

---

## Security

- **Binds `0.0.0.0:8080`** — reachable on loopback, the LAN, and Tailscale. It
  has no login, so keep the host on a trusted network.
- **Tailscale is the recommended remote path** — install Tailscale on the phone
  and open `http://<tailscale-ip>:8080`. Restrict access with Tailscale ACLs.
- **Untrusted LAN? Firewall the port** — e.g.
  `sudo ufw deny 8080/tcp` (or allow it only from `100.64.0.0/10`). An SSH
  tunnel still works: `ssh -L 8080:localhost:8080 user@host`.
- **No HTTPS** — Tailscale/WireGuard already encrypts traffic on the tailnet.
- **Mutating endpoints are guarded** — CSRF header required; actions, PIDs,
  signals, units and service names are validated/allowlisted. CSRF protection
  is not authentication: anyone who can load the page can also use the API.
- **App controls are registry-scoped** — `/api/apps/action` only accepts ids
  from `APP_REGISTRY` and only runs `systemctl --user`; it cannot touch
  arbitrary system units.
- **Read-only monitoring by default** — control actions only run when you click
  them; the backend never shells out with interpolated strings

---

## License

MIT — use freely.

---

## Related

- [sysinfo](https://github.com/GuillaumeGomez/sysinfo) — cross-platform system info
- [Axum](https://github.com/tokio-rs/axum) — ergonomic web framework
- [Chart.js](https://www.chartjs.org/) — charts (vendored 4.4.1)
