# AGENTS.md — Instructions for AI Agents Working on This Repo

## Project Overview
**Laptop System Dashboard** — Real-time Linux system monitor. Single Rust binary (~3.7MB stripped), Axum + sysinfo + tokio + portable-pty. WebSocket live updates. Static SPA (custom CSS, vanilla JS, vendored Chart.js + xterm.js) with 13 tabs: Charts, Processes, Ports, Services, Apps, Sensors, Battery, Disks, Network, Logs, System, Control, Terminal.

## Critical Rules

### DO NOT
- ❌ Add build steps (npm, webpack, vite, etc.) — frontend is static; Chart.js and xterm.js are vendored under `static/vendor/`
- ❌ Split `main.rs` into multiple files — single-file deployable binary is a feature
- ❌ Add external runtime dependencies — only `sysinfo`, `axum`, `tokio`, `serde`, `uuid`, `tower-http`, `tracing`, `futures-util`, `anyhow`, `portable-pty`
- ❌ Change bind address from `0.0.0.0:8080` — Tailscale/phone access is a feature
- ❌ Add authentication/HTTPS — not the threat model; document trusted-network use instead. The PTY terminal is consequently a real shell for anyone who can reach port 8080, so keep `/ws/terminal` gated by the same-origin `Origin` check and warn in docs.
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

### Terminal WebSocket (`/ws/terminal`) and persistent sessions
- Real PTY via `portable-pty`: spawns `$SHELL -l` (fallback `/bin/bash`) as the
  service user with `TERM=xterm-256color`, cwd `$HOME`.
- **Server-owned persistent sessions**: `AppState.terminals` is a
  `TerminalRegistry` (UUID id → `Arc<TerminalSession>`, max 8). Each session
  has a writer thread (input/resize, owns PTY master), a reader thread (drains
  PTY output into a 1 MiB `TerminalBuffer` ring with absolute byte offsets,
  broadcasts `TerminalEvent::Output`/`Exit` on a 512-slot channel, waits the
  child, sets `exit_status`, and removes itself from the registry), and a
  `terminate()` that SIGHUPs the shell + sends `Close` so the writer drops the
  PTY master (hanging up foreground jobs).
- Query params: `cols`, `rows` (clamped to 20–400 × 5–200), optional `id`
  (attach to live session; 404 if missing/exited), optional `after` (byte
  offset; omitted/out-of-range replays the retained ring). No `id` creates a
  new session; 503 at 8 live sessions. **Disconnecting the socket only detaches
  — it never kills the PTY**; output keeps buffering. Natural shell exit sends
  `exit` and removes the session.
- Server → client order: text JSON `{"type":"attached","id":"...","offset":N}`
  first, then binary replay/live PTY output, then text JSON
  `{"type":"exit","status":"..."}` or `{"type":"error","message":"..."}`.
  Client → server binary frames: `b'i'` + UTF-8 input bytes, or `b'r'` +
  big-endian u16 `cols` + big-endian u16 `rows`; text JSON input/resize
  fallbacks accepted.
- `GET /api/terminal/sessions` lists live sessions (`{id, created_at}`);
  `POST /api/terminal/close` with `{"id":...}` (CSRF header required, id
  validated `[A-Za-z0-9-]{1,64}`) removes + terminates a session. Kept in
  OpenAPI and `docs/api.md`.
- Browser upgrades must send an `Origin` matching `Host` (blocks cross-site
  WebSocket hijacking); clients without `Origin` (websocat/scripts) are allowed.
- Frontend: xterm.js + fit/web-links addons vendored under `static/vendor/`
  (loaded with `<script defer>`, no build step).
- Terminal UI is **multi-session and opt-in**: `switchTab('terminal')` never
  spawns a shell; the empty state has a **New terminal** button. Sessions live
  in `dashboard.terminals` (`createTerminal` / `activateTerminal` /
  `closeTerminal` / `closeAllTerminals` / `restartTerminal`), each with its own
  xterm, fit addon and `/ws/terminal` socket, capped at 8 client-side too.
  On load `restoreTerminalSessions()` fetches `/api/terminal/sessions` and
  recreates UI sessions for live server PTYs, restoring number/title/active
  from `localStorage` `ld.term.sessions.v1`; pending UI ids (`term-pending-N`)
  are rebound to the server UUID on `attached`. Reconnect uses `?id=` and
  `after=<session.offset>` with backoff and a sessions-list verify after 3
  failed attempts. **Close/Close all/Restart POST `/api/terminal/close`**
  (`X-Requested-With: fetch`); page unload/`pagehide` only detaches + saves
  metadata and must NEVER call close. `dashboard.term`/`termWs`/`termFit`/
  `termMods` proxy the active session for tests. Session titles come from
  `term.onTitleChange`; each tab has a close button and there is a **Close all**
  action.
- Terminal phone/desktop features: special-key row (Esc/Tab/sticky Ctrl/Alt/
  ^C/arrows/`|`/`~`/`/`/`-`), Clear/Copy/Paste/Restart/A−/A+, and **Full**
  fullscreen. Fullscreen is CSS (`body.term-fullscreen` + `--term-vv-height` /
  `--term-vv-top` driven by `visualViewport`) so it works on iOS Safari; native
  `requestFullscreen()` is only used on `(pointer: fine)` devices. Exits on
  Esc outside xterm, tab switch, or closing the last terminal.
- **Mobile text selection/copy**: vendored xterm.js 5.5.0 has no touch
  selection. `setupTerminalTouchSelection()` attaches capture listeners on
  `#terminal-screen`: quick tap/swipe left alone (xterm scrolls); ~380 ms
  long-press anchors the word with public `term.select(col, row, length)`
  using buffer rows (`buffer.viewportY + viewRow`), dragging extends linear
  selection with edge auto-scroll. Android/Chrome may stop delivering touch
  events after a long-press, so pointermove/pointerup also drive/finish the
  selection; contextmenu is suppressed while selecting. `#term-selection-bar`
  offers Copy (`copyTerminalSelection()`: Clipboard API → textarea
  `execCommand('copy')` fallback) and Clear. Do not call `navigator.vibrate`
  here (headless/without user tap logs a console error).
- **Mobile paste**: `pasteTerminal()` uses `navigator.clipboard.readText()` only
  in a secure context when available; if the API is missing or permission is
  denied (typical for plain `http://` tailnet/LAN access on a phone), it opens
  `#term-paste-modal`, a textarea sheet where the user long-presses and chooses
  their phone's Paste action, then **Insert** sends the text to the PTY via
  `insertTerminalPaste()`.
- Custom background: **Bg** panel sets image (upload downscaled to ≤1600px
  JPEG or http(s) URL), opacity, blur (0–100% → 0–24px) and dim (0–100%),
  rendered by `.term-bg` + `.term-bg-dim` layers under transparent xterm
  (`allowTransparency: true`). Config (`fontSize`, `bgUrl`, `bgOpacity`,
  `bgBlur`, `bgDim`) persists in `localStorage` key `ld.term.v1`, with a
  quota fallback that keeps sliders and warns once if the image is too large.
- PWA: `GET /manifest.webmanifest` (`api_manifest()`, `include_str!`,
  `application/manifest+json`) + iOS meta tags and `static/icons/` make the
  dashboard installable to an iPhone Home Screen (`start_url: /#terminal`).
- The phone key row (Esc/Tab/Ctrl/Alt/^C/arrows/literals) and
  `visualViewport`/`ResizeObserver` refit handle mobile keyboards and rotation.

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
| Vendored xterm.js | `static/vendor/xterm.js`, `xterm.css`, `xterm-addon-fit.js`, `xterm-addon-web-links.js` |
| PWA manifest | `static/manifest.webmanifest` (served at `/manifest.webmanifest`, also embedded via `include_str!`) |
| PWA icons | `static/icons/apple-touch-icon.png`, `icon-192.png`, `icon-512.png` |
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
portable-pty = "0.9"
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

# The Terminal tab spawns a real login shell as this user, so the service must
# be able to write the home directory and use sudo like a normal login session.
# Access control is the network boundary (Tailscale/LAN); keep port 8080 on a
# trusted tailnet or firewall it.
PrivateTmp=true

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
- Remote/phone access is the point; no auth, so keep it on a trusted tailnet.
  The Terminal tab is a real shell as your user, including sudo: anyone who can
  load the page from the tailnet/LAN can run commands on the laptop. Do not
  keep `ProtectSystem=strict`/`ProtectHome=read-only`/`NoNewPrivileges=true` on
  this unit or the shell cannot write `$HOME` or run sudo.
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