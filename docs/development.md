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
├── index.html       # SPA shell, 12 tab panels, modals
├── app.css          # Themes, layout, components, responsive rules
├── dashboard.js     # WS client, charts, tables, settings, palette
├── api-docs.html    # Rendered OpenAPI list at /api/docs
└── vendor/
    └── chart.umd.min.js   # Chart.js 4.4.1 (vendored)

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
decoding, uptime formatting, unit-name/priority validation, percent validation
and the control-action allowlist.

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
```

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
| WS disconnects on tab switch | Browser throttles background tabs; the client reconnects automatically |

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
