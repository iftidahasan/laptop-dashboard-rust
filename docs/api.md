# API Reference — Laptop Dashboard

## Base URL
`http://127.0.0.1:8080`

---

## REST Endpoints

### GET `/api/system`
Static system information.

**Response:** `SystemInfo`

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

### GET `/api/resources`
Current resource usage snapshot.

**Response:** `ResourceSnapshot`

```json
{
  "timestamp": 1797153345.50363,
  "cpu_percent": 37.68595,
  "cpu_per_core": [44.8, 28.9, 35.3, 53.6, 34.9, 36.7, 32.2, 34.2],
  "memory_percent": 74.18669,
  "memory_used_mb": 5692.832,
  "memory_total_mb": 7673.6562,
  "disk_percent": 17.93212,
  "disk_used_gb": 82.6276,
  "disk_total_gb": 460.779,
  "net_sent_mb_s": 0.012,
  "net_recv_mb_s": 0.045,
  "load_1m": 1.23,
  "load_5m": 1.15,
  "load_15m": 1.08,
  "temperatures": {}
}
```

---

### GET `/api/ports`
All listening TCP/UDP ports.

**Response:** `PortInfo[]`

```json
[
  { "port": 22, "protocol": "tcp", "pid": 1234, "process_name": "sshd", "username": "root", "command": "/usr/sbin/sshd -D", "local_address": "0.0.0.0:22" },
  { "port": 8080, "protocol": "tcp", "pid": 5678, "process_name": "laptop-dashboard", "username": "whoami", "command": "./target/release/laptop-dashboard", "local_address": "127.0.0.1:8080" }
]
```

---

### GET `/api/processes`
Top 50 processes by CPU+Memory.

**Response:** `ProcessInfo[]`

```json
[
  { "pid": 1469800, "name": "firefox", "cpu_percent": 12.3, "memory_percent": 5.6, "memory_mb": 433.4, "username": "whoami", "cmdline": "/usr/lib/firefox/firefox", "status": "Running" }
]
```

---

### GET `/api/services`
Active systemd services + Docker containers.

**Response:** `ServiceInfo[]`

```json
[
  { "name": "docker.service", "status": "active", "service_type": "systemd", "description": "Docker Application Container Engine" },
  { "name": "my-container", "status": "Up 2 hours", "service_type": "docker", "description": "Ports: 0.0.0.0:8080->80/tcp" }
]
```

---

## WebSocket `/ws`

### Connection
```javascript
const ws = new WebSocket('ws://127.0.0.1:8080/ws');
ws.onmessage = (event) => { const msg = JSON.parse(event.data); ... };
```

### Message Format
All messages: `{ "type": "<Type>", "data": <Payload> }`

| Type | Payload | Frequency |
|------|---------|-----------|
| `Init` | `InitData` | Once on connect |
| `Resources` | `ResourceSnapshot` | Every 5s |
| `Ports` | `PortInfo[]` | Every 15s |
| `Processes` | `ProcessInfo[]` | Every 10s |
| `Services` | `ServiceInfo[]` | Every 30s |

### InitData
```json
{
  "system": { ...SystemInfo },
  "resources": { ...ResourceSnapshot },
  "ports": [ ...PortInfo ],
  "processes": [ ...ProcessInfo ],
  "services": [ ...ServiceInfo ]
}
```

### Example: Consuming in Python
```python
import asyncio, websockets, json

async def monitor():
    async with websockets.connect("ws://127.0.0.1:8080/ws") as ws:
        init = json.loads(await ws.recv())
        print(f"Host: {init['data']['system']['hostname']}")
        print(f"Ports: {len(init['data']['ports'])}")
        
        async for msg in ws:
            data = json.loads(msg)
            if data['type'] == 'Resources':
                r = data['data']
                print(f"CPU: {r['cpu_percent']:.1f}%  RAM: {r['memory_percent']:.1f}%")

asyncio.run(monitor())
```

### Example: Consuming in Rust
```rust
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (ws, _) = connect_async("ws://127.0.0.1:8080/ws").await?;
    let (mut write, mut read) = ws.split();
    
    while let Some(Ok(msg)) = read.next().await {
        if let Message::Text(text) = msg {
            let v: serde_json::Value = serde_json::from_str(&text)?;
            match v["type"].as_str() {
                Some("Init") => println!("Connected to {}", v["data"]["system"]["hostname"]),
                Some("Resources") => println!("CPU: {}%", v["data"]["cpu_percent"]),
                _ => {}
            }
        }
    }
    Ok(())
}
```

---

## Error Responses

| Code | Condition |
|------|-----------|
| 404 | Static file not found |
| 500 | Internal error (panic) |

REST endpoints return JSON; no structured error envelopes.

---

## Rate Limits
- None (local-only, single-user)
- WebSocket broadcasts are server-controlled (see intervals above)