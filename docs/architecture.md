# Laptop System Dashboard (Rust)

A real-time system monitoring dashboard for Linux. Built with
**Axum**, **sysinfo**, and **tokio** — one binary, no frontend build step, no
runtime services.

![Dashboard Screenshot](screenshot.png)

---

## Features

| Category | Details |
|----------|---------|
| **Overview** | CPU / RAM / disk / network cards with live sparklines, load average, temperatures |
| **Charts** | Interactive Chart.js charts (CPU usage + temperature dual-axis with optional per-core, memory stack, network stack, disk, battery), 1m–24h range, PNG/CSV export |
| **Processes** | Top 100 by CPU+memory, sortable, tree view, user/CPU/memory filters, kill with signal choice |
| **Ports** | Listening TCP/UDP sockets with PID, process, user, command, `/etc/services` names, state filters, kill-on-port |
| **Services** | systemd units + Docker containers; start/stop/restart/reload/enable/disable, journal/log viewer |
| **Sensors** | CPU/board temperatures, fan RPM, GPU utilization/temperature via `nvidia-smi` or hwmon (`amdgpu`/`i915`/`nouveau`) |
| **Battery** | Charge, health, cycles, power draw, time remaining, history chart, platform profile + governor switching |
| **Disks** | Per-mount usage, inode usage, mount options, read/write MB/s and IOPS |
| **Network** | Per-interface addresses/MAC/MTU/link speed, TX/RX rates, TCP connection table, bandwidth history |
| **Logs** | journalctl, dmesg, docker logs; unit/priority/line filters, search highlighting, auto-scroll, export |
| **System** | DMI hardware summary, kernel cmdline, modules, filtered environment, package count |
| **Control** | Display, volume, brightness, media, mic, Bluetooth, keyboard backlight, lock/sleep/hibernate, power profile |
| **Terminal** | Real PTY login shell (`$SHELL -l` via `portable-pty`) rendered with vendored xterm.js; opt-in multi-tab sessions (up to 8) persisted server-side across reloads/page closes/disconnects, iPhone-friendly CSS fullscreen, custom background image with opacity/blur/dim, fit/resize, copy/paste/restart/clear, long-press touch selection + copy, phone special-key row with sticky Ctrl/Alt/^C |
| **UX** | Dark/light/auto themes, compact/wide/full widths, high contrast, reduced motion, keyboard shortcuts, command palette, threshold alerts, phone layout with 2×2 stat cards, touch targets, scrollable tabs, stacked process/service/port cards, bottom-sheet dialogs, safe-area insets |
| **Security** | Binds `0.0.0.0:8080` for loopback + Tailscale/LAN access; CSRF header + allowlists on all mutating endpoints; `/ws/terminal` same-origin `Origin` check + 8-session cap; no auth |

---

## Quick Start

```bash
# Build (Rust 1.70+)
cargo build --release

# Run
./target/release/laptop-dashboard

# Local: http://127.0.0.1:8080
# Phone: http://<tailscale-ip>:8080  (tailscale ip -4)
```

Or use `./run.sh`.

---

## Architecture

```
┌──────────────────────────────────────────────────────────────────┐
│                         Axum HTTP Server                          │
│  ┌────────────┐   ┌─────────────────────┐   ┌──────────────────┐ │
│  │ REST /api  │   │ WS /ws + /ws/terminal│   │ Static SPA + docs│ │
│  └─────┬──────┘   └──────────┬──────────┘   └──────────────────┘ │
│        │                     │                                    │
│        ▼                     ▼                                    │
│  ┌───────────────────────────────────────────────────────┐       │
│  │            AppState (Arc<tokio::sync::Mutex<…>>)       │       │
│  │  System · Disks · Networks · Components · prev rates   │       │
│  │  broadcast::Sender<WsMessage> · counters · details     │       │
│  └───────────────────────┬───────────────────────────────┘       │
│                          │                                        │
│        ┌─────────────────┼──────────────────┬──────────────┐     │
│        ▼                 ▼                  ▼              ▼     │
│  ┌──────────┐    ┌─────────────┐    ┌────────────┐  ┌──────────┐ │
│  │ sysinfo  │    │ /proc, /sys │    │ systemctl  │  │ nvidia-  │ │
│  │ CPU/MEM  │    │ net/disk/   │    │ docker,    │  │ smi /    │ │
│  │ disks/net│    │ power/hwmon │    │ journalctl │  │ hwmon    │ │
│  └──────────┘    └─────────────┘    └────────────┘  └──────────┘ │
└──────────────────────────────────────────────────────────────────┘
```

Design constraints:

- **Single `src/main.rs`** — deliberate; deployment is copying one binary.
- **Collectors are pure functions** (`get_*`) that take `&System` / `&mut Disks`
  and return serializable structs.
- **All locks are short-lived** — acquire, collect, release, then broadcast.
- **No frontend build** — HTML/CSS/JS are static files; Chart.js and xterm.js
  are vendored so the dashboard works offline.
- **Terminal sessions are server-owned** — `AppState.terminals` holds a
  registry of up to 8 persistent PTY sessions. Each session has a dedicated
  reader/writer thread pair, a 1 MiB output ring keyed by absolute byte
  offsets, and a broadcast event channel. WebSockets attach/detach without
  killing the shell; the terminal never touches the metrics broadcast channel.

---

## Project Structure

```
laptop-dashboard-rust/
├── Cargo.toml
├── run.sh
├── src/
│   └── main.rs                  # Backend: collectors, WS, REST, control
├── static/
│   ├── index.html               # SPA shell (13 tabs, modals)
│   ├── app.css                  # Themes, layout, components, responsive rules
│   ├── dashboard.js             # WS client, charts, tables, terminal, palette
│   ├── api-docs.html            # Rendered OpenAPI endpoint list (/api/docs)
│   ├── manifest.webmanifest     # PWA manifest (/manifest.webmanifest)
│   ├── icons/                   # apple-touch-icon + 192/512 PWA icons
│   └── vendor/
│       ├── chart.umd.min.js     # Chart.js 4.4.1 (vendored, no CDN dependency)
│       ├── xterm.js             # xterm.js 5.5.0
│       ├── xterm.css
│       ├── xterm-addon-fit.js   # fit addon 0.10.0
│       └── xterm-addon-web-links.js # web-links addon 0.11.0
├── docs/
│   ├── architecture.md
│   ├── api.md
│   └── development.md
└── README.md
```

Static assets are served from `/static/*`; `index.html` and `api-docs.html` are
embedded with `include_str!` at compile time so `/` and `/api/docs` work even if
the working directory changes.

---

## Tabs & Data Sources

| Tab | Backend source | Transport |
|-----|----------------|-----------|
| Charts | `get_resources` + histories | WS 5 s |
| Processes | sysinfo + `/proc/<pid>` | WS 10 s |
| Ports | `/proc/net/*` + fd→PID map | WS 15 s |
| Services | `systemctl`, `docker ps` | WS 30 s |
| Apps | `systemctl --user`, cgroup procs, tunnel admin API | WS 10 s |
| Sensors | `Components`, `/sys/class/hwmon`, GPU CLIs | WS 15 s |
| Battery | `/sys/class/power_supply`, platform_profile, governor | WS 30 s |
| Disks | sysinfo `Disks`, `/proc/diskstats`, `/proc/mounts`, `df -i` | WS 30 s |
| Network | sysinfo `Networks`, `/proc/net/*` | WS 10 s |
| Logs | `journalctl`, `dmesg`, `docker logs` | On demand |
| System | DMI, `/proc`, `dpkg`/`rpm`/`pacman` | Init + on demand |
| Control | CLI allowlist | On demand |
| Terminal | PTY (`portable-pty`) running `$SHELL -l` | WS `/ws/terminal` (live) |

### REST Endpoints

| Method | Path | Response |
|--------|------|----------|
| GET | `/api/system` | `SystemInfo` |
| GET | `/api/system/details` | `SystemDetails` |
| GET | `/api/resources` | `ResourceSnapshot` |
| GET | `/api/ports` | `PortInfo[]` |
| GET | `/api/processes` | `ProcessInfo[]` |
| GET | `/api/services` | `ServiceInfo[]` |
| GET | `/api/apps` | `AppInfo[]` |
| GET | `/api/sensors` | `SensorsSnapshot` |
| GET | `/api/battery` | `BatterySnapshot` |
| GET | `/api/disks` | `DiskInfo[]` |
| GET | `/api/network` | `NetworkSnapshot` |
| GET | `/api/logs` | `LogsResponse` |
| GET | `/api/health` | status/version |
| GET | `/api/openapi.json` | OpenAPI 3.0 |
| GET | `/api/docs` | Rendered API reference (HTML) |
| GET | `/manifest.webmanifest` | PWA manifest (`application/manifest+json`) |
| GET | `/metrics` | Prometheus text |
| POST | `/api/control` | `ControlResponse` |
| POST | `/api/process/kill` | `ControlResponse` |
| POST | `/api/service/action` | `ControlResponse` |
| POST | `/api/apps/action` | `ControlResponse` |
| GET | `/api/terminal/sessions` | Live persistent terminal sessions |
| POST | `/api/terminal/close` | `ControlResponse` (terminate a session) |
| WS | `/ws/terminal` | Persistent PTY shell session (create/attach, binary frames + JSON control) |

### WebSocket `/ws`

Server → client only. Messages are `{ "type": "<Type>", "data": <payload> }`.

| Type | Frequency |
|------|-----------|
| `Init` | On connect (full snapshot) |
| `Resources` | 5 s |
| `Processes` | 10 s |
| `Network` | 10 s |
| `Ports` | 15 s |
| `Sensors` | 15 s |
| `Services` | 30 s |
| `Battery` | 30 s |
| `Disks` | 30 s |

### WebSocket `/ws/terminal`

Persistent, server-owned PTY shells. A session is created by upgrading
`/ws/terminal` without `id`; upgrading with `?id=<uuid>&after=<byte-offset>`
attaches to an existing session and replays buffered output from that offset
(or the retained 1 MiB ring when `after` is omitted/out of range). Browser
upgrades are checked for same-origin `Origin` against `Host` (non-browser
clients without `Origin` are allowed), and concurrent sessions are capped at
8. Binary frames carry input (`i` + bytes) and resizes (`r` + big-endian u16
cols/rows) client→server, and raw PTY output server→client; JSON text frames
carry input/resize fallbacks, the initial `attached` message
(`{ "type": "attached", "id": "...", "offset": ... }`), and `exit`/`error`
events. Closing the socket only detaches — shells keep running and buffering
output in the background. Natural shell exit removes the session; explicit
termination uses `POST /api/terminal/close` (CSRF header required). Full
protocol: [`api.md`](api.md#websocket-wsterminal).

The frontend opens one WebSocket per **terminal tab** (never on tab open; the
terminal panel shows an empty state with **New terminal** until requested) and
reconnects with `after=<last byte offset>` after drops. On page load it fetches
`GET /api/terminal/sessions` and restores live sessions with metadata (number,
title, active) from `localStorage` (`ld.term.sessions.v1`). Sessions stay
attached across dashboard tab switches, are capped at 8 in the UI too, and end
only on explicit Close/Close all/Restart (which POST `/api/terminal/close`) or
natural shell exit. Mobile text selection is a custom touch controller because
vendored xterm.js 5.5.0 lacks touch selection: long-press anchors a word, drag
(or edge auto-scroll) uses `term.select()` with buffer coordinates, and a
floating selection bar offers Copy/Clear; copy uses the Clipboard API with an
`execCommand('copy')` fallback. Paste uses `navigator.clipboard.readText()` when
the page is a secure context and permission allows it; otherwise it opens a
textarea modal for the phone's native long-press Paste action. Background/font preferences are stored
per-browser in `localStorage` (`ld.term.v1`); fullscreen uses a CSS fixed layer
driven by `visualViewport` so it works on iOS Safari.

Full payloads: [`api.md`](api.md).

---

## Data Types

```rust
// PortInfo
{ port, protocol, pid, process_name, username, command, local_address, state, service_name }

// ProcessInfo
{ pid, parent_pid, name, cpu_percent, memory_percent, memory_mb, username, cmdline, status }

// ResourceSnapshot
{ timestamp, cpu_percent, cpu_per_core, memory_percent, memory_used_mb,
  memory_total_mb, swap_used_mb, swap_total_mb, disk_percent, disk_used_gb,
  disk_total_gb, net_sent_mb_s, net_recv_mb_s, load_1m, load_5m, load_15m,
  temperatures, profile, available_profiles, governor, available_governors }

// DiskInfo
{ name, mount_point, file_system, options, total_gb, used_gb, percent,
  inodes_total, inodes_used, inodes_percent, removable, read_only,
  read_mb_s, write_mb_s, read_iops, write_iops }

// NetworkSnapshot
{ interfaces: [{ name, ip_addresses, mac, mtu, state, link_speed_mbps,
                  received_total_mb, transmitted_total_mb, recv_mb_s, sent_mb_s }],
  connections: [{ protocol, local_address, remote_address, state, pid, process_name }] }

// SystemDetails
{ vendor, product, board, bios_version, kernel_cmdline, package_manager,
  package_count, modules: [{ name, size, used_by }], environment: [{ key, value }] }
```

Other structs (`SensorsSnapshot`, `BatterySnapshot`, `SystemInfo`,
`ServiceInfo`) are documented in [`api.md`](api.md).

---

## Development

### Prerequisites
- Rust 1.70+
- Linux (`/proc`, `/sys`, `systemctl`; `docker`, `nvidia-smi`, `rocm-smi`,
  `journalctl`, `dmesg` are optional)

### Adding a metric
1. Add a field to `ResourceSnapshot` or a new struct.
2. Implement a pure collector (`get_*`).
3. Include it in `InitData` and/or the broadcast loop with a counter.
4. Add a `WsMessage` variant, render it in `dashboard.js`.
5. Document it in `docs/api.md`.

### Adding a tab
1. Add a tab button + `role="tabpanel"` section in `index.html`.
2. Add a renderer in `dashboard.js` and register it in `handleMessage`.
3. Add backend collector + broadcast counter + WS variant if needed.
4. Add the tab id to the keyboard-shortcut/palette lists and docs.

### Building for distribution
```bash
cargo build --release
strip target/release/laptop-dashboard
# Copy the binary + static/ directory (or run from the repo root)
```

---

## Security Notes

- **All IPv4 interfaces**: hardcoded `0.0.0.0:8080` so the dashboard works on
  loopback, over Tailscale, and on the LAN.
- **No authentication/TLS**: single-user trusted-network tool. Keep it on a
  private tailnet (Tailscale ACLs) or firewall port 8080. An SSH tunnel also
  works (`ssh -L 8080:localhost:8080 user@host`).
- **Mutating endpoints** (`/api/control`, `/api/process/kill`,
  `/api/service/action`) require a CSRF header and validate every action,
  service name, PID and signal against allowlists.
- **No shell interpolation**: commands are executed with argument arrays.
- **Process enumeration** reads `/proc`; standard Linux permissions apply.
- **Docker/systemd control** succeeds only for units/containers the dashboard
  user may manage.

---

## License

MIT — do whatever you want.
