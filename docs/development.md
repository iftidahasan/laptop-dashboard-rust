# Development Guide — Laptop Dashboard

## Prerequisites
- Rust 1.70+ (`rustup default stable`)
- Linux (tested on Kali, Ubuntu, Arch)
- `systemctl`, `docker` CLI available for services tab

## Building

```bash
# Debug build
cargo build

# Release build (optimized, ~3MB binary)
cargo build --release

# Run directly
./target/release/laptop-dashboard
```

## Project Layout

```
src/
└── main.rs          # Entire backend (~570 lines)

static/
├── index.html       # SPA (Tailwind + Chart.js + htmx via CDN)
└── dashboard.js     # WS client + rendering logic

docs/
├── architecture.md  # System design
├── api.md           # REST + WS reference
└── development.md   # This file
```

## Key Components

### `AppState` (shared across all handlers)
```rust
struct AppState {
    tx: broadcast::Sender<WsMessage>,      // WS fanout
    system: Arc<Mutex<System>>,            // sysinfo System
    disks: Arc<Mutex<Disks>>,              // sysinfo Disks
    networks: Arc<Mutex<Networks>>,        // sysinfo Networks
    prev_net: Arc<Mutex<Option<(u64,u64,Instant)>>>, // for net rate calc
    counters: Arc<Mutex<Counters>>,        // broadcast interval counters
}
```

### Collector Functions (pure, testable)
| Function | Source | Output |
|----------|--------|--------|
| `get_system_info()` | `System` static methods | `SystemInfo` |
| `get_ports()` | `/proc/net/tcp`, `/proc/net/udp` + `sysinfo` processes | `Vec<PortInfo>` |
| `get_processes()` | `sysinfo::System::processes()` | `Vec<ProcessInfo>` |
| `get_resources()` | `sysinfo` + `/proc/loadavg` | `ResourceSnapshot` |
| `get_services()` | `systemctl`, `docker ps` | `Vec<ServiceInfo>` |

All take `&System` or `&mut System` — no global state, easy to unit test.

### WebSocket Flow
```
Client connects
    │
    ▼
handle_socket()
    │
    ├─► Lock state, collect full snapshot
    ├─► Send Init message
    │
    ├─► Split socket: (sender, receiver)
    │
    ├─► Spawn send_task: rx.recv() → sender.send()
    │
    └─► Spawn recv_task: receiver.next() → discard
```

### Broadcast Loop (`start_broadcast`)
```rust
loop {
    interval.tick().await;  // 5s
    
    // Collect (locks held briefly)
    let resources = get_resources(...);
    tx.send(Resources(resources));
    
    if counter.port % 3 == 0 { tx.send(Ports(get_ports(...))) }
    if counter.proc % 2 == 0 { tx.send(Processes(get_processes(...))) }
    if counter.svc % 6 == 0 { tx.send(Services(get_services())) }
}
```

---

## Extending the Dashboard

### 1. Add a New Metric (e.g., GPU)

**Backend:**
```rust
// 1. Add to ResourceSnapshot or new GpuInfo struct
struct GpuInfo { name: String, temp: f32, mem_used: u64, mem_total: u64, util: f32 }

// 2. Collector
fn get_gpu(sys: &System) -> Vec<GpuInfo> {
    // nvidia-smi / rocm-smi / intel_gpu_top via subprocess
    // or sysinfo components() for temps
}

// 3. Add to InitData and broadcast loop
counters.gpu += 1;
if counters.gpu % 4 == 0 { tx.send(Gpu(get_gpu(&sys))) }

// 4. Add WS message variant
enum WsMessage { ..., Gpu(Vec<GpuInfo>) }
```

**Frontend (`dashboard.js`):**
```javascript
handleMessage(msg) {
    switch(msg.type) {
        case 'Gpu': this.renderGpu(msg.data); break;
    }
}

renderGpu(gpus) {
    // Add chart cards, update DOM
}
```

### 2. Add a New Tab

**HTML (`index.html`):**
```html
<button class="tab-btn" data-tab="gpu" onclick="switchTab('gpu')">GPU</button>
<div id="tab-gpu" class="hidden" role="tabpanel">
    <canvas id="gpu-chart"></canvas>
    <table id="gpu-table">...</table>
</div>
```

**JS (`dashboard.js`):**
```javascript
initCharts() {
    this.charts.gpu = new Chart(document.getElementById('gpu-chart'), { ... });
}

handleMessage(msg) {
    case 'Gpu': this.renderGpu(msg.data); break;
}

renderGpu(data) {
    // Update chart, table
}
```

### 3. Add a REST Endpoint

```rust
// In main.rs router
.route("/api/gpu", get(api_gpu))

async fn api_gpu(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sys = state.system.lock().await;
    axum::Json(get_gpu(&sys))
}
```

---

## Testing

### Unit Tests (add to `main.rs` or separate `tests/`)
```rust
#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_parse_hex_ip() {
        assert_eq!(parse_hex_ip("0100007F"), "127.0.0.1");
        assert_eq!(parse_hex_ip("00000000"), "0.0.0.0");
    }
    
    #[test]
    fn test_human_uptime() {
        assert_eq!(human_uptime(3661), "1h 1m");
        assert_eq!(human_uptime(90061), "1d 1h 1m");
    }
}
```

Run: `cargo test`

### Manual Testing
```bash
# Test REST
curl -s http://127.0.0.1:8080/api/system | jq .

# Test WS
python3 -c "
import asyncio, websockets, json
async def t():
    async with websockets.connect('ws://127.0.0.1:8080/ws') as ws:
        print(json.loads(await ws.recv())['type'])
asyncio.run(t())
"
```

---

## Profiling & Performance

```bash
# CPU profile
cargo build --release
perf record ./target/release/laptop-dashboard
perf report

# Memory
valgrind --tool=massif ./target/release/laptop-dashboard
ms_print massif.out.*

# Binary size
strip target/release/laptop-dashboard
ls -lh target/release/laptop-dashboard
```

Typical release binary: **~3 MB**, RSS: **~15-25 MB** at runtime.

---

## Common Issues

| Issue | Fix |
|-------|-----|
| `Permission denied` reading `/proc/net/tcp` | Run as same user (not root needed) |
| Docker list empty | Add user to `docker` group: `sudo usermod -aG docker $USER` |
| No temperatures | Not wired up — `sysinfo::Components` is available behind the default `component` feature |
| Port PID always 0 | Requires `/proc/*/fd` scanning (procfs crate) — PR welcome |
| WS disconnects on tab switch | Browser throttles background tabs — use `visibilitychange` to reconnect |

---

## Contributing

1. Fork → branch → PR
2. Keep `main.rs` single-file (philosophy: deployable binary)
3. Frontend stays in `static/` — no build step
4. Update `docs/api.md` for new endpoints/messages
5. Run `cargo fmt && cargo clippy` before commit

---

## Release Checklist

- [ ] `cargo build --release`
- [ ] `strip target/release/laptop-dashboard`
- [ ] Test on clean VM (no dev tools)
- [ ] Verify binary runs with only `libc` + `libgcc_s` + `libm` + `libpthread` + `libdl` + `librt`
- [ ] Update version in `Cargo.toml`
- [ ] Tag: `git tag v0.x.x`