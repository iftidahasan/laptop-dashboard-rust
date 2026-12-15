# AGENTS.md — Instructions for AI Agents Working on This Repo

## Project Overview
**Laptop System Dashboard** — Real-time Linux system monitor. Single Rust binary (~3.7MB stripped), Axum + sysinfo + tokio. WebSocket live updates. Static SPA (custom CSS, vanilla JS, vendored Chart.js) with 12 tabs: Charts, Processes, Ports, Services, Apps, Sensors, Battery, Disks, Network, Logs, System, Control.

## Critical Rules

### DO NOT
- ❌ Add build steps (npm, webpack, vite, etc.) — frontend is static; Chart.js is vendored under `static/vendor/`
- ❌ Split `main.rs` into multiple files — single-file deployable binary is a feature
- ❌ Add external runtime dependencies — only `sysinfo`, `axum`, `tokio`, `serde`, `uuid`, `tower-http`, `tracing`, `futures-util`, `anyhow`
- ❌ Change bind address from `0.0.0.0:8080` — Tailscale/phone access is a feature
- ❌ Add authentication/HTTPS — not the threat model; document trusted-network use instead
- ❌ Let mutating endpoints run without the CSRF header or argument validation

### DO
- ✅ Keep collectors as pure functions (`fn get_xxx(&System) -> Vec<Xxx>`)
- ✅ Use `tokio::sync::Mutex` for async state (not `std::sync::Mutex`)
- ✅ Broadcast via `tokio::sync::broadcast` channel
- ✅ Require `X-Requested-With`/`X-CSRF-Token` on every POST and allowlist actions/units/signals
- ✅ Update `docs/api.md` when adding WS message types or REST endpoints
- ✅ Keep the UI usable at 360–430 px: no horizontal page scroll, 40 px header/tab controls (30 px dense row actions), safe-area insets
- ✅ Test with `cargo test`, `cargo clippy`, and manual `curl`/`websocat`

## Architecture Notes

### State Management
```rust
AppState {
    tx: broadcast::Sender<WsMessage>,
    system: Arc<Mutex<System>>,
    disks: Arc<Mutex<Disks>>,
    networks: Arc<Mutex<Networks>>,
    components: Arc<Mutex<Components>>,
    prev_net: Arc<Mutex<Option<(u64,u64,Instant)>>>,
    prev_iface: Arc<Mutex<RateMap>>,
    prev_disk: Arc<Mutex<DiskRateMap>>,
    counters: Arc<Mutex<Counters>>,
    details: Arc<SystemDetails>,
}
```
All locks are **short-lived** — acquire, collect, release, broadcast. Never hold
a lock across a WebSocket send.

### WebSocket Protocol
```
Client → Server: (nothing, just keep alive)
Server → Client: { "type": "Init|Resources|Ports|Processes|Services|Apps|Sensors|Battery|Disks|Network|SystemDetails", "data": ... }
```
Message types are **tagged enums** — add new variants to `WsMessage` enum and
include the payload in `InitData`.

### Broadcast Intervals (in `start_broadcast`, 5s tick)
| Data | Counter Modulo | Effective |
|------|----------------|-----------|
| Resources | every tick | 5s |
| Processes | `% 2` | 10s |
| Network | `% 2` | 10s |
| Ports | `% 3` | 15s |
| Sensors | `% 3` | 15s |
| Disks | `% 6` | 30s |
| Services | `% 6` | 30s |
| Apps | `% 2` | 10s |
| Battery | `% 6` | 30s |

## Common Tasks

### Add a New Metric
1. Add field to `ResourceSnapshot` or new struct
2. Collect in `get_resources()` (or new `get_xxx()`)
3. Add to `InitData` and broadcast loop with counter
4. Add WS variant to `WsMessage`
5. Frontend: add chart/card in `index.html` + render in `dashboard.js`

### Add a New Tab
1. `index.html`: button + panel with `id="tab-xxx"`
2. `dashboard.js`: `case 'Xxx': this.renderXxx(msg.data)`
3. Backend: new collector + broadcast counter + WS variant
4. Update `docs/api.md`

### Add REST Endpoint
```rust
// In router
.route("/api/xxx", get(api_xxx))

// Handler
async fn api_xxx(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_xxx(&sys))
}
```
For POST endpoints, take `headers: HeaderMap` and reject unless `csrf_ok(&headers)`.

### Add a Hosted App
1. Create a **user** unit in `~/.config/systemd/user/<name>.service` (`WantedBy=default.target`)
2. Add an `AppDef` entry to `APP_REGISTRY` in `src/main.rs` (id, name, description, unit, port, exposure, allow_stop)
3. The Apps tab picks it up automatically — status, CPU/RAM/uptime, start/stop/restart, autostart
4. Never accept arbitrary unit names: actions are resolved through `APP_REGISTRY` only

## Testing Commands
```bash
# Build check
cargo check

# Tests
cargo test

# Lint
cargo clippy -- -D warnings

# Format
cargo fmt

# Run
./target/release/laptop-dashboard

# Test REST
curl -s http://127.0.0.1:8080/api/system | jq .
curl -s http://127.0.0.1:8080/api/health | jq .
curl -s http://127.0.0.1:8080/api/docs -o /dev/null -w '%{http_code}\n'

# Test WS (Python)
python3 -c "
import asyncio, websockets, json
async def t():
    async with websockets.connect('ws://127.0.0.1:8080/ws') as ws:
        print(json.loads(await ws.recv())['type'])
asyncio.run(t())
"
```

## File Locations
| Purpose | Path |
|---------|------|
| Backend | `src/main.rs` |
| Frontend HTML | `static/index.html` |
| Frontend CSS | `static/app.css` |
| Frontend JS | `static/dashboard.js` |
| Vendored Chart.js | `static/vendor/chart.umd.min.js` |
| API docs page | `static/api-docs.html` (served at `/api/docs`) |
| API Docs | `docs/api.md` |
| Architecture | `docs/architecture.md` |
| Dev Guide | `docs/development.md` |
| Run Script | `run.sh` |

## Dependencies (Cargo.toml)
```toml
axum = { version = "0.8", features = ["ws", "json"] }
tokio = { version = "1.54", features = ["full"] }
sysinfo = "0.40"
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
tower-http = { version = "0.7", features = ["fs", "cors"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
futures-util = "0.3"
uuid = { version = "1.29", features = ["v4", "serde"] }
anyhow = "1.0"
```

## Porting Notes
- **sysinfo 0.40 API**: constructors and static getters are fallible — `System::new_all()?`, `System::host_name()?`, `System::physical_core_count()?`, `Disks::new_with_refreshed_list()?`, `Networks::new_with_refreshed_list()?`
- **CPU usage**: `sys.global_cpu_usage()` and `cpu.usage()` (the old `global_cpu_info()` / `cpu_usage()` names are gone)
- **Disks/Networks**: both refresh with a bool — `disks.refresh(true)`, `networks.refresh(true)` (drop removed entries); `Disks` derefs to `[Disk]`, so iterate with `disks.iter()` (no `list()`)
- **Process names/cmdlines**: `proc.name()` is `&OsStr` and `proc.cmd()` is `&[OsString]` — use `.to_string_lossy()`; `proc.user_id()` returns `Uid`, which derefs to `u32` and has no `Display`
- **Temperatures**: `sysinfo::Components` still exists (default `component` feature) but is not wired up in this project
- **Network rates**: Calculate delta from `NetworkData::transmitted()/received()`
- **Process CPU**: do not trust `Process::cpu_usage()` directly. When a refresh takes longer than sysinfo's 200 ms CPU window, its internal double refresh divides a 5 s process delta by a ~0.2 s CPU delta and spikes to `cores × 100`. `get_processes`/`unit_usage` derive the rate from `accumulated_cpu_time()` deltas and `AppState.sampled_at` (the snapshot time) instead. Keep `sampled_at` updated wherever `get_resources` refreshes sysinfo.
- **axum 0.8**: `Message::Text` takes `Utf8Bytes` — pass `json.into()`; `MethodRouter::handle_error` still exists

## Git Workflow
```bash
# Before commit
cargo fmt && cargo clippy && cargo test

# Commit message format
feat: add GPU monitoring tab
fix: websocket reconnect on tab background
docs: update api.md for new Services fields
```

## Systemd Service (User-level, Auto-start on Boot)

**Service file:** `~/.config/systemd/user/laptop-dashboard.service`

```ini
[Unit]
Description=Laptop System Dashboard (Rust)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/home/whoami/laptop-dashboard-rust/target/release/laptop-dashboard
WorkingDirectory=/home/whoami/laptop-dashboard-rust
Restart=always
RestartSec=5
StandardOutput=journal
StandardError=journal
SyslogIdentifier=laptop-dashboard

# Security hardening
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=/home/whoami/laptop-dashboard-rust

[Install]
WantedBy=default.target
```

**Management commands:**
```bash
# Enable + start now (persists across reboots)
systemctl --user enable --now laptop-dashboard.service

# Status / logs
systemctl --user status laptop-dashboard.service
journalctl --user -u laptop-dashboard.service -f

# Restart / stop
systemctl --user restart laptop-dashboard.service
systemctl --user stop laptop-dashboard.service

# Disable auto-start
systemctl --user disable laptop-dashboard.service
```

**Key points:**
- User-level service (no sudo needed)
- Runs on user login, stops on logout (unless `linger` enabled)
- `Restart=always` — auto-recovers from crashes
- Binds to `0.0.0.0:8080` — reachable via loopback, Tailscale, and LAN
- Remote/phone access is the point; no auth, so keep it on a trusted tailnet
  or firewall the port (`sudo ufw allow from 100.64.0.0/10 to any port 8080`)

**Hosted app units** (managed by the Apps tab): `laptop-dashboard.service`,
`asf-erp-web.service`, `asf-erp-ngrok.service`, `9remote.service`,
`hermes-gateway.service`, `texrp-preview.service`, `freeflow.service` — all in
`~/.config/systemd/user/`. The ngrok token lives in
`~/.config/asf-erp/ngrok.env` (mode `600`, loaded via `EnvironmentFile=`), not
in a world-readable unit file.

**To run across reboots without login:**
```bash
sudo loginctl enable-linger $USER
```
This keeps the user systemd instance active after logout.

## Questions?
Check `docs/` first. If unclear, the single source of truth is `src/main.rs` — read the collector functions and broadcast loop.