# Development Guide — Laptop Dashboard

## Prerequisites

- Rust 1.70+ (`rustup default stable`)
- Linux (tested on Kali/Ubuntu)
- Optional CLIs: `systemctl`, `docker`, `journalctl`, `dmesg`, `nvidia-smi`,
  `rocm-smi`, `df`, `dpkg`/`rpm`/`pacman`

## Building

```bash
# Debug
cargo build

# Release (optimized, ~5 MB; ~3.7 MB after strip)
cargo build --release

# Run (serves static/ from the repo root)
./target/release/laptop-dashboard
```

## Project Layout

```
src/
└── main.rs          # Entire backend: collectors, WS, REST, control

static/
├── index.html       # SPA shell, 13 tab panels, modals
├── app.css          # Themes, layout, components, responsive rules
├── dashboard.js     # WS client, charts, tables, terminal, settings, palette
├── api-docs.html    # Rendered OpenAPI list at /api/docs
├── manifest.webmanifest # PWA manifest at /manifest.webmanifest
├── icons/           # apple-touch-icon.png, icon-192.png, icon-512.png
└── vendor/
    ├── chart.umd.min.js         # Chart.js 4.4.1 (vendored)
    ├── xterm.js                 # xterm.js 5.5.0
    ├── xterm.css
    ├── xterm-addon-fit.js       # 0.10.0
    └── xterm-addon-web-links.js # 0.11.0

docs/
├── architecture.md
├── api.md
└── development.md
```

No frontend build step. `index.html` and `api-docs.html` are embedded with
`include_str!`; CSS/JS/vendor files are served from `static/` at runtime.

## Key Components

### `AppState`

```rust
struct AppState {
    tx: broadcast::Sender<WsMessage>,       // WS fanout
    system: Arc<Mutex<System>>,             // sysinfo System
    disks: Arc<Mutex<Disks>>,               // sysinfo Disks
    networks: Arc<Mutex<Networks>>,         // sysinfo Networks
    components: Arc<Mutex<Components>>,     // temperatures
    prev_net: Arc<Mutex<Option<(u64, u64, Instant)>>>, // aggregate rates
    prev_iface: Arc<Mutex<RateMap>>,        // per-interface rates
    prev_disk: Arc<Mutex<DiskRateMap>>,     // per-disk rates + IOPS
    counters: Arc<Mutex<Counters>>,         // broadcast intervals
    details: Arc<SystemDetails>,            // static hardware/software inventory
}
```

All locks are `tokio::sync::Mutex` and held only while collecting. Never hold a
lock across a `send().await` to a WebSocket client.

### Collector Functions

| Function | Source | Output |
|----------|--------|--------|
| `get_system_info(&System)` | sysinfo + `/etc/os-release` | `SystemInfo` |
| `get_system_details()` | DMI, `/proc`, package manager | `SystemDetails` |
| `get_resources(…)` | sysinfo + `/proc/loadavg` + components | `ResourceSnapshot` |
| `get_ports(&System)` | `/proc/net/{tcp,tcp6,udp,udp6}` + `/proc/*/fd` | `Vec<PortInfo>` |
| `get_processes(&System)` | sysinfo processes | `Vec<ProcessInfo>` |
| `get_services()` | `systemctl`, `docker ps` | `Vec<ServiceInfo>` |
| `get_sensors(&mut Components)` | sysinfo + hwmon + GPU CLIs | `SensorsSnapshot` |
| `get_battery()` | power_supply, platform_profile, governor | `BatterySnapshot` |
| `get_disks(&Disks, &mut DiskRateMap)` | sysinfo + `/proc/diskstats` + `/proc/mounts` + `df -i` | `Vec<DiskInfo>` |
| `get_network(&mut Networks, &mut RateMap, &System)` | sysinfo + `/proc/net/*` | `NetworkSnapshot` |
| `collect_logs(&LogsQuery)` | journalctl / dmesg / docker | `(ok, message, lines)` |

Most collectors take `&System`/`&mut Disks` and are pure with respect to app
state; rate collectors take a mutable "previous sample" map.

### WebSocket Flow

```
Client connects
    │
    ▼
handle_socket()
    ├─► Lock state, collect full snapshot
    ├─► Send Init (boxed)
    ├─► Split socket: sender/receiver
    ├─► Spawn send_task: rx.recv() → sender.send()
    └─► Spawn recv_task: discard client messages
```

### Terminal Flow (`/ws/terminal`)

```
GET /ws/terminal?cols&rows[&id=<uuid>&after=<offset>] (WS upgrade)
    │
    ▼
ws_terminal_handler()
    ├─► terminal_origin_ok(): Origin must be absent or match Host
    ├─► id present? attach from AppState.terminals (404 if missing)
    │   else: cap check (8 live) → spawn_terminal_session() → insert
    └─► handle_terminal_socket(): subscribe events, send attached + ring replay
          ├─► spawn_terminal(): portable-pty openpty + $SHELL -l
          ├─► writer thread: input/resize channel → PTY writer/master.resize()
          ├─► reader thread: PTY output → 1 MiB ring buffer (byte offsets)
          │                  + broadcast Output events; child.wait() → Exit +
          │                  remove session from registry
          └─► tokio::select loop: broadcast events → WS binary frames;
                                   WS binary/JSON input → session channel
```

Each session is owned by `AppState.terminals` (`TerminalRegistry`), not by a
WebSocket. The reader and writer threads keep running when the socket closes;
output is retained in a 1 MiB ring (absolute byte offsets) and live events go
through a 512-slot broadcast channel. A slow client or reconnect catches up from
the ring using `after=<offset>`. `POST /api/terminal/close` (CSRF header
required) removes the session and SIGHUPs the shell before closing the PTY
master, which also hangs up foreground jobs; natural shell exit removes the
session automatically. Share rules: keep `main.rs` single-file, keep clamps on
cols/rows and id validation, and keep the `Origin` check on `/ws/terminal` (it
is the only guard against a random website opening a shell on the user's
machine).

Frontend terminal flow: `dashboard.js` keeps a `terminals` array of sessions
(`{ id, serverId, number, title, term, fit, ws, status, offset, el, tabEl, ... }`).
Switching to the Terminal tab never creates a session; it only shows the empty
state with **New terminal** (or fits/focuses the active session). On load,
`restoreTerminalSessions()` calls `GET /api/terminal/sessions` and recreates
xterm views for live sessions (attach with no `after` to replay retained
output), restoring tab number/title/active from `localStorage`
`ld.term.sessions.v1`. `createTerminal()` builds the xterm instance and
connects a WebSocket with no `id`; when the server sends `attached`, the
temporary pending UI id is rebound to the server UUID and saved. Each session
tracks `offset` from `attached.offset` + binary bytes; unexpected socket
closes reconnect with `?id=<id>&after=<offset>` and exponential backoff (after
3 failures the client checks `/api/terminal/sessions` and marks the session
ended if it is gone). Page unload only detaches and saves metadata; it never
calls close. **Close**, **Close all**, and **Restart** POST
`/api/terminal/close` (with `X-Requested-With: fetch`) — Restart closes the old
session before creating a fresh shell. Background/font settings live in
`localStorage` under `ld.term.v1`; image uploads are downscaled via canvas to
≤1600px JPEG, with a fallback that drops the image (warning once) if storage
quota is exceeded. Fullscreen toggles `body.term-fullscreen` and updates
`--term-vv-height`/`--term-vv-top` from `visualViewport` (iOS-safe); desktop
fine-pointer devices may also use native `requestFullscreen()`.

Mobile text selection/copy: vendored xterm.js 5.5.0 has no touch selection, so
`setupTerminalTouchSelection()` adds capture listeners on `#terminal-screen`.
A quick swipe/tap is ignored (xterm keeps scrolling/typing); holding still for
~380 ms anchors the word under the finger via `term.select(col, row, length)`
and shows `#term-selection-bar` (Copy/Clear). Dragging extends the selection
using `term.buffer.active.viewportY` + cell dimensions, with edge
auto-scroll; touchmove/touchend update and finish it, and pointermove/pointerup
are also handled because Android/Chrome may stop delivering touchmove after a
long-press (the contextmenu is suppressed while selecting). `Copy` calls
`copyTerminalSelection()` (Clipboard API on secure contexts, `textarea` +
`execCommand('copy')` fallback) and `Clear` calls `term.clearSelection()`.
Paste uses `navigator.clipboard.readText()` in secure contexts when allowed; on
plain `http://` tailnet/LAN origins or when permission is denied, `Paste` opens
`#term-paste-modal` so the user can long-press the textarea and pick the
browser's native Paste action, then tap **Insert** (`insertTerminalPaste()`).

### Broadcast Loop (`start_broadcast`)

The loop ticks every **5 seconds**, refreshing sysinfo once per tick:

| Data | Counter modulo | Effective interval |
|------|----------------|--------------------|
| Resources | every tick | 5 s |
| Processes | `% 2` | 10 s |
| Network | `% 2` | 10 s |
| Ports | `% 3` | 15 s |
| Sensors | `% 3` | 15 s |
| Disks | `% 6` | 30 s |
| Services | `% 6` | 30 s |
| Battery | `% 6` | 30 s |

---

## Extending the Dashboard

### 1. Add a New Metric

**Backend:**

```rust
// 1. Add a field to ResourceSnapshot or a new serializable struct
struct GpuInfo { name: String, utilization: f32, temperature: f32 }

// 2. Pure collector
fn get_gpu() -> Vec<GpuInfo> {
    // parse nvidia-smi / rocm-smi
}

// 3. Include in InitData + broadcast loop
counters.gpu += 1;
if counters.gpu % 4 == 0 {
    let _ = tx.send(WsMessage::Gpu(get_gpu()));
}

// 4. Add the enum variant
enum WsMessage { ..., Gpu(Vec<GpuInfo>) }
```

**Frontend (`dashboard.js`):**

```javascript
handleMessage(msg) {
    switch (msg.type) {
        case 'Gpu': this.renderGpu(msg.data); break;
    }
}
```

### 2. Add a New Tab

1. `index.html`: add the tab button in the tab strip and a
   `<section role="tabpanel" id="tab-gpu" hidden>`.
2. `dashboard.js`: add `'gpu'` to `TABS`, add a `renderGpu` method, call it from
   `handleMessage`, and register it in the palette/keyboard lists.
3. Backend: collector + broadcast counter + `WsMessage` variant.
4. Update `docs/api.md` and `docs/architecture.md`.

### 3. Add a REST Endpoint

```rust
.route("/api/gpu", get(api_gpu))

async fn api_gpu(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_gpu(&sys))
}
```

### 4. Add a Control Action

1. Add the action to `validate_action`.
2. Handle it in `execute_control` with an argument array (no shell strings).
3. Validate any `value` (e.g. `validate_percent_value`).
4. Add the button to the Control tab and to the control allowlist docs.

### 5. Add a Hosted App

1. Create `~/.config/systemd/user/<name>.service` with `WantedBy=default.target`
   and enable it with `systemctl --user enable --now <name>.service`.
2. Add an `AppDef` to `APP_REGISTRY` in `src/main.rs` with the id, display name,
   description, unit, port, exposure label, and whether Stop is allowed.
3. The Apps tab discovers it automatically; `/api/apps/action` resolves the id
   through the registry, so arbitrary unit names can never be controlled.

Mutating endpoints must call `csrf_ok(&headers)` and return
`ControlResponse { success, message }`.

---

## Testing

### Unit tests

```bash
cargo test
```

Existing tests cover `/proc` address parsing, TCP state names, mount escape
decoding, uptime formatting, unit-name/priority validation, percent validation,
the control-action allowlist, terminal binary/JSON frame parsing, terminal ring
buffer offsets/trimming, and cross-origin upgrade rejection.

### Code quality gate

```bash
cargo fmt --check
cargo clippy -- -D warnings
cargo test
```

### Manual testing

```bash
# REST
curl -s http://127.0.0.1:8080/api/health | jq .
curl -s http://127.0.0.1:8080/api/disks | jq '.[0]'
curl -s 'http://127.0.0.1:8080/api/logs?source=kernel&lines=20' | jq '.lines | length'

# CSRF rejection (expect success:false)
curl -s -X POST http://127.0.0.1:8080/api/process/kill \
  -H 'Content-Type: application/json' -d '{"pid":1}'

# Accepted request
curl -s -X POST http://127.0.0.1:8080/api/process/kill \
  -H 'X-Requested-With: XMLHttpRequest' -H 'Content-Type: application/json' \
  -d '{"pid":999999,"signal":"TERM"}'

# WebSocket
python3 -c "
import asyncio, websockets, json
async def t():
    async with websockets.connect('ws://127.0.0.1:8080/ws') as ws:
        print(json.loads(await ws.recv())['type'])
asyncio.run(t())
"

# Persistent terminal sessions (create, list, close)
curl -s http://127.0.0.1:8080/api/terminal/sessions | jq .

# Terminal WebSocket (same-origin Origin required by browsers)
python3 -c "
import asyncio, json, websockets
async def t():
    async with websockets.connect(
        'ws://127.0.0.1:8080/ws/terminal?cols=100&rows=30',
        origin='http://127.0.0.1:8080',
    ) as ws:
        attached = json.loads(await ws.recv())
        print('session', attached['id'])
        await ws.send(b'iecho TERM_OK; stty size; exit\r')
        while True:
            try:
                m = await ws.recv()
            except websockets.ConnectionClosed:
                break
            print(m if isinstance(m, bytes) else m, end='')
asyncio.run(t())
"
```

To test persistence, omit `exit`, close the socket, reattach with
`?id=<session>&after=0` to replay output, then
`curl -s -X POST http://127.0.0.1:8080/api/terminal/close -H 'X-Requested-With: fetch' -H 'Content-Type: application/json' -d '{"id":"<session>"}'`.
Run `curl -s -X POST .../api/terminal/close` without the CSRF header to confirm
it returns `success: false`.

Headless UI smoke test: launch Chrome with `--remote-debugging-port`, drive it
over CDP, assert WS state, chart count, tab visibility, row counts and zero
console errors. Run it at a 390×844 viewport as well as desktop; the mobile
layout should have no page-level horizontal scroll, all tabs should fit in the
scrollable tab strip, and the process/port/service tables should stack into
cards with their action buttons visible (no row buttons hidden off-screen).

### Remote / phone testing

The binary binds `0.0.0.0:8080`, so no port-forward is needed on Tailscale.

```bash
ss -ltnp | grep :8080                     # expect 0.0.0.0:8080
tailscale ip -4                           # e.g. 100.87.73.24
curl -s "http://$(tailscale ip -4):8080/api/health" | jq .

# Open on the phone:
# http://<tailscale-ip>:8080
```

If the phone cannot connect: confirm Tailscale is up on both devices
(`tailscale status`), then check the host firewall (`sudo ufw status`). The
dashboard has no login, so restrict the port to `100.64.0.0/10` if the LAN is
untrusted.

---

## Profiling & Performance

```bash
cargo build --release
perf record ./target/release/laptop-dashboard
perf report

valgrind --tool=massif ./target/release/laptop-dashboard
ms_print massif.out.*

strip target/release/laptop-dashboard
ls -lh target/release/laptop-dashboard
```

Typical release binary: **~5 MB**, **~3.7 MB stripped**, RSS: **~15–25 MB**.

---

## Common Issues

| Issue | Fix |
|-------|-----|
| `Address already in use` | Stop the other instance: `ss -ltnp \| grep :8080` |
| Phone cannot connect over Tailscale | Check `tailscale status`, `ss -ltnp \| grep :8080` (must be `0.0.0.0:8080`), and firewall rules for port 8080 |
| Layout looks cramped on a phone | Verify `viewport-fit=cover` is present and test at 360–430 px; headers hide uptime/palette below 520 px |
| Docker list/logs empty | Install Docker and add the user to the `docker` group |
| No temperatures | CPU/board sensors may be absent in VMs; check `sensors` |
| No battery data | Desktop hardware returns empty arrays (expected) |
| Permission denied for service actions | System units require privileges; run as a user allowed by polkit |
| Charts missing | Confirm `static/vendor/chart.umd.min.js` exists and `/static/vendor/chart.umd.min.js` returns 200 |
| Terminal tab shows "No terminal open" | Intentional — terminals are opt-in. Press **New terminal** (or use palette → New terminal) to spawn a shell. Live server sessions are restored automatically after reload; the server keeps shells across page closes/reloads |
| Terminal blank / "assets failed to load" | Confirm `static/vendor/xterm*.js` and `xterm.css` exist and return 200; the tab lazy-loads xterm on first open |
| Terminal background image not kept after reload | Background config is per-browser `localStorage` (`ld.term.v1`); uploaded images are downscaled and dropped with a warning if storage quota is exceeded |
| iPhone fullscreen button does nothing / no element fullscreen | iOS Safari lacks element fullscreen; **Full** uses CSS fullscreen inside the page. Use Share → Add to Home Screen (manifest `/manifest.webmanifest`) for a standalone app |
| PWA manifest/icons 404 | Confirm `static/manifest.webmanifest` and `static/icons/*.png` exist; the manifest is embedded via `include_str!` so rebuild after editing it |
| Terminal upgrade returns 403 | Browser `Origin` must match `Host`; connect via the same host you loaded the page from (no cross-origin page or `Origin: null` sandbox) |
| Terminal upgrade returns 503 | 8/8 persistent terminal sessions are live; close one in any open dashboard page/device (`POST /api/terminal/close`) |
| Terminal session returns 404 on restore | The shell exited on the server or was explicitly closed; press **Restart** to start a new one |
| Phone long-press does not select text | Long-press and hold ~0.4 s on terminal output, then drag; a quick swipe still scrolls. A selection bar with **Copy**/**Clear** appears above the terminal. Tapping **Copy** uses the clipboard API or an `execCommand` fallback |
| Phone **Paste** button does nothing or shows an error | Phone browsers block clipboard reads on plain HTTP or without permission; the Paste button opens a textarea sheet. Long-press inside it, choose **Paste**, then tap **Insert**. Direct one-tap paste requires HTTPS (e.g. Tailscale Serve) |
| Reload restores terminal tabs but output looks duplicated | Reattach omits `after` to replay the retained buffer. If a client reconnects with `after=<offset>`, the server sends only bytes after that offset; check `session.offset` updates from `attached.offset` + binary byte counts |
| Terminal shell cannot write `$HOME` or run `sudo` | The systemd unit likely has `ProtectHome=read-only`, `ProtectSystem=strict`, or `NoNewPrivileges=true`; remove them and reload/restart |
| WS disconnects on tab switch or network blip | The client reconnects with `?id=<serverId>&after=<last byte offset>` and exponential backoff; the shell keeps running and buffering output in the server (each terminal tab is a separate persistent session; page unload only detaches) |
| Terminal UI test finds no session after opening tab | The tab intentionally starts idle; call `window.dashboard.createTerminal()` or click **New terminal** in automated tests |

---

## Contributing

1. Fork → branch → PR.
2. Keep `main.rs` single-file (deployment philosophy).
3. Frontend stays in `static/` — no bundler, no npm.
4. Update `docs/api.md` for new endpoints/messages.
5. Run `cargo fmt && cargo clippy && cargo test` before committing.

---

## Release Checklist

- [ ] `cargo build --release`
- [ ] `strip target/release/laptop-dashboard`
- [ ] Test on a clean VM
- [ ] Verify `static/` ships alongside the binary (or run from repo root)
- [ ] Update version in `Cargo.toml`
- [ ] Tag: `git tag v0.x.x`
