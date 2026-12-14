# AGENTS.md — Instructions for AI Agents Working on This Repo

## Project Overview
**Laptop System Dashboard** — Real-time Linux system monitor. Single Rust binary (~3MB), Axum + sysinfo + tokio. WebSocket live updates. SPA frontend (Tailwind/Chart.js/htmx via CDN).

## Critical Rules

### DO NOT
- ❌ Add build steps (npm, webpack, vite, etc.) — frontend is static CDN-only
- ❌ Split `main.rs` into multiple files — single-file deployable binary is a feature
- ❌ Add external runtime dependencies — only `sysinfo`, `axum`, `tokio`, `serde`, `uuid`
- ❌ Change bind address from `127.0.0.1:8080` — security by design
- ❌ Add authentication/HTTPS — not the threat model

### DO
- ✅ Keep collectors as pure functions (`fn get_xxx(&System) -> Vec<Xxx>`)
- ✅ Use `tokio::sync::Mutex` for async state (not `std::sync::Mutex`)
- ✅ Broadcast via `tokio::sync::broadcast` channel
- ✅ Update `docs/api.md` when adding WS message types or REST endpoints
- ✅ Test with `cargo test` and manual `curl`/`websocat`

## Architecture Notes

### State Management
```rust
AppState {
    tx: broadcast::Sender<WsMessage>,
    system: Arc<Mutex<System>>,
    disks: Arc<Mutex<Disks>>,
    networks: Arc<Mutex<Networks>>,
    prev_net: Arc<Mutex<Option<(u64,u64,Instant)>>>,
    counters: Arc<Mutex<Counters>>,
}
```
All locks are **short-lived** — acquire, collect, release, broadcast.

### WebSocket Protocol
```
Client → Server: (nothing, just keep alive)
Server → Client: { "type": "Init|Resources|Ports|Processes|Services", "data": ... }
```
Message types are **tagged enums** — add new variants to `WsMessage` enum.

### Broadcast Intervals (in `start_broadcast`)
| Data | Interval | Counter Modulo |
|------|----------|----------------|
| Resources | 5s | every tick |
| Ports | 15s | `port % 3 == 0` |
| Processes | 10s | `proc % 2 == 0` |
| Services | 30s | `svc % 6 == 0` |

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

## Testing Commands
```bash
# Build check
cargo check

# Tests
cargo test

# Lint
cargo clippy

# Format
cargo fmt

# Run
./target/release/laptop-dashboard

# Test REST
curl -s http://127.0.0.1:8080/api/system | jq .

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
| Frontend JS | `static/dashboard.js` |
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
- Binds to `127.0.0.1:8080` — no port conflicts if only one instance

**To run across reboots without login:**
```bash
sudo loginctl enable-linger $USER
```
This keeps the user systemd instance active after logout.

## Questions?
Check `docs/` first. If unclear, the single source of truth is `src/main.rs` — read the collector functions and broadcast loop.