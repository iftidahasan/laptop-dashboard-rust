# UI/UX & New Feature Upgrade Plan

## Current State Assessment

| Aspect | Status | Notes |
|--------|--------|-------|
| Layout | Basic grid | 4 resource cards + tabbed panels |
| Theme | Dark only | CSS variables, no toggle |
| Charts | Sparkline only | Chart.js, 60-point history |
| Responsiveness | Partial | Works mobile but cramped |
| Accessibility | Minimal | No ARIA, keyboard nav limited |
| Real-time | WS broadcasts | 5s/10s/15s/30s intervals |
| Controls | Basic | Display, volume, brightness, media, power |

---

## Phase 1: UI/UX Polish (Week 1-2)

### 1.1 Theme System
- [x] Add light/dark/auto theme toggle (persist in localStorage)
- [x] Define full color palette for both themes in CSS variables
- [x] Add theme transition animation
- [x] Sync with system `prefers-color-scheme`

### 1.2 Layout & Responsiveness
- [x] Resource cards: responsive grid (1/2/4 columns based on width)
- [x] Tab panels: horizontal scroll on mobile, sticky headers
- [x] Tables: column hiding/priority on narrow screens
- [x] Add container max-width option (compact/wide/full)

### 1.3 Charts Upgrade
- [x] Replace sparklines with interactive charts (hover tooltips, time labels)
- [x] Add time-range selector (1m/5m/15m/1h/6h/24h)
- [x] CPU: per-core breakdown toggle
- [x] Network: stacked area chart (up/down)
- [x] Memory: stacked (used/cached/available)
- [x] Export chart as PNG

### 1.4 Accessibility
- [x] Full keyboard navigation (Tab, Arrow keys, Enter/Space)
- [x] ARIA labels on all interactive elements
- [x] Focus visible states
- [ ] Screen reader announcements for WS updates (polite region)
- [x] High contrast mode support
- [x] Reduced motion preference

### 1.5 Visual Polish
- [x] Consistent spacing scale (4px base)
- [x] Loading skeletons for initial data
- [x] Empty states with helpful messages
- [x] Tooltips on truncated text (command columns)
- [x] Badge consistency (status, protocol, etc.)
- [x] Micro-interactions (button press, hover, WS reconnect)

---

## Phase 2: Core Feature Enhancements (Week 2-3)

### 2.1 Process Management
- [x] Kill process button (with confirmation modal)
- [x] Process tree view (parent/child)
- [x] Filter by user, CPU%, memory%
- [x] Sort by any column (click header)
- [x] Search with debounce + highlight matches
- [ ] Show open files / network connections per process (requires `lsof`)

### 2.2 Port Management
- [x] Kill process on port button
- [x] Show process command line on hover
- [x] Filter by protocol (TCP/UDP), state (LISTEN/ESTABLISHED)
- [x] Port lookup (common ports → service names)

### 2.3 Service Management
- [x] systemd: start/stop/restart/enable/disable buttons
- [x] Docker: start/stop/restart/remove buttons
- [x] Service logs viewer (journalctl / docker logs)
- [x] Filter by type (systemd/docker), status

### 2.4 Disk & Filesystem
- [x] Per-mountpoint breakdown (not just aggregate)
- [x] Inode usage
- [x] I/O stats (read/write MB/s, IOPS)
- [x] Mount options on hover

### 2.5 Network Details
- [x] Per-interface breakdown
- [x] Connection table (netstat-like): proto, local, remote, state, pid
- [ ] Bandwidth history per interface
- [ ] Public IP display (with cache)

---

## Phase 3: New Tabs & Features (Week 3-4)

### 3.1 Temperature & Sensors Tab
- [x] CPU package/core temps (sysinfo Components)
- [x] GPU temps (nvidia-smi, radeontop if available)
- [x] Fan speeds
- [x] Thermal thresholds with warnings
- [x] Temperature history charts

### 3.2 GPU Tab
- [ ] NVIDIA: nvidia-smi parsing (utilization, memory, temp, power, processes)
- [ ] AMD: rocm-smi / radeontop
- [ ] Intel: intel_gpu_top
- [ ] Process GPU usage breakdown

### 3.3 Battery & Power Tab (Laptop)
- [x] Battery: percentage, capacity, health, cycles, time remaining
- [x] Power draw (W) from BAT/ACPI
- [x] Charge/discharge rate history
- [x] Power profiles (performance/balanced/powersave) switcher
- [x] CPU frequency scaling governor display/control

### 3.4 Logs & Events Tab
- [x] Journalctl tail (filter by unit, priority, time)
- [x] Kernel messages (dmesg)
- [x] Search + highlight
- [x] Auto-scroll toggle
- [ ] Export selection

### 3.5 System Info Tab
- [x] Hardware details (dmidecode summary)
- [x] Kernel params, boot time, cmdline
- [x] Loaded kernel modules
- [x] Environment variables (filtered)
- [x] Installed packages count (dpkg/rpm/pacman)

### 3.6 Hosted Apps Tab
- [x] Registry of user-level systemd apps (dashboard, AsfErp, tunnel, 9Remote, Hermes, TexRP, Freeflow)
- [x] Live status, cgroup CPU/RAM, uptime, listening port
- [x] Start / stop / restart with confirmation
- [x] Autostart on boot toggle (`systemctl --user enable/disable`)
- [x] Public URL hint from ngrok / Cloudflare quick tunnel when available
- [x] Single-column cards with 36 px touch targets at 360 px wide

---

## Phase 4: Advanced Features (Week 4-5)

### 4.1 Alerts & Notifications
- [x] Threshold rules (CPU > 90%, RAM > 85%, Disk > 90%, Temp > 80°C)
- [ ] Notification channels: browser toast, desktop notification, webhook
- [x] Alert history panel
- [ ] Silence/snooze per rule

### 4.2 Data Persistence & History
- [ ] Local persistence (IndexedDB) for offline viewing
- [ ] 24h/7d/30d data retention options
- [ ] Export CSV/JSON for any time range
- [ ] Compare view (current vs 1h ago vs 1d ago)

### 4.3 Multi-Host / Remote Monitoring
- [ ] Add remote host via SSH (agentless)
- [ ] Host selector in header
- [ ] Aggregate view (cluster overview)
- [ ] SSH key management UI

### 4.4 Custom Dashboards
- [ ] Drag-drop widget grid
- [ ] Save/load layouts
- [ ] Per-widget time range
- [ ] Share layout via URL hash

### 4.5 Keyboard Shortcuts & Command Palette
- [x] Global shortcuts (Ctrl+K command palette)
- [x] Tab switching (1-9, 0)
- [x] Quick actions (lock, sleep, toggle theme)
- [x] Help overlay (?)

---

## Phase 5: Developer Experience & Polish (Week 5-6)

### 5.1 Configuration UI
- [x] Settings modal: intervals, retention, theme, alerts
- [x] Persist to localStorage + sync to server (optional)
- [x] Import/export config JSON

### 5.2 API & Integration
- [x] OpenAPI/Swagger docs at `/api/docs`
- [ ] API key auth for programmatic access
- [ ] Webhook endpoints for alerts
- [x] Prometheus metrics endpoint (`/metrics`)

### 5.3 Performance
- [ ] Virtual scrolling for large tables (1000+ rows)
- [ ] WS message compression (permessage-deflate)
- [ ] Lazy-load tabs (init on first visit)
- [x] Debounced filter inputs
- [x] RequestAnimationFrame for chart updates

### 5.4 Testing & Quality
- [ ] Playwright E2E tests (critical paths)
- [ ] Visual regression tests
- [ ] Load test WS with 100+ connections
- [ ] Bundle size audit (currently CDN-only, track JS payload)

---

## Technical Debt & Architecture

| Item | Priority | Effort |
|------|----------|--------|
| Split main.rs into modules | Low | Medium |
| Add unit tests for collectors | Medium | Low |
| TypeScript for frontend | Medium | High |
| Web Components for widgets | Low | High |
| WASM frontend option | Low | Very High |

---

## Priority Matrix

```
Impact \ Effort  |  Low   |  Medium  |  High
------------------|--------|----------|--------
High             | P1     | P2       | P3
Medium           | P1     | P2       | P4
Low              | P2     | P3       | P4

P1 = Do now      P2 = Next sprint
P3 = Plan        P4 = Maybe later
```

### P1 (Do Now)
- Theme toggle
- Responsive layout fixes
- Keyboard navigation
- Process kill button
- Temperature tab (sysinfo 0.40 ready)

### P2 (Next)
- Interactive charts with time range
- Service management (start/stop)
- Per-interface network
- Battery tab (laptop)

### P3 (Plan)
- Alerts system
- Data persistence
- Multi-host
- GPU tab

### P4 (Maybe)
- Custom dashboards
- Command palette
- Prometheus metrics
- WASM frontend

---

## Dependencies & Risks

| Feature | Dependency | Risk |
|---------|------------|------|
| Temperature tab | sysinfo 0.40 Components | Low - already upgraded |
| GPU tab | nvidia-smi/rocm-smi CLI | Medium - platform specific |
| Battery tab | upower/acpi CLI | Low - standard Linux |
| Service control | systemctl/docker CLI | Low - already used |
| Process kill | kill command | Low - standard |
| Alerts webhook | External endpoint | Medium - network dependency |

---

## Success Metrics

- [ ] Lighthouse score > 90 (perf, a11y, best practices)
- [ ] Time to interactive < 2s on 3G
- [ ] WS reconnect < 3s after network flap
- [x] Zero console errors in normal operation
- [ ] Keyboard-only operation complete
- [x] Mobile usable (no horizontal scroll)

---

## Implementation Order Recommendation

1. **Week 1**: Theme + responsiveness + accessibility (foundation)
2. **Week 2**: Interactive charts + process/port kill + temperature tab
3. **Week 3**: Service management + battery tab + network per-interface
4. **Week 4**: Alerts + data persistence + GPU tab
5. **Week 5**: Multi-host + settings UI + API docs
6. **Week 6**: Polish, testing, performance, docs
---

## Implementation Status — 2026-12-14

**Done:** Phases 1 and 2, plus Phase 3.1/3.3/3.4/3.5, Phase 4.1
(thresholds + history + toasts/notifications), Phase 4.5, and Phase 5.1/5.2
(OpenAPI docs page + Prometheus). Chart.js is vendored under `static/vendor/`;
no CDN or web-font requests remain.

**Partial or deferred:**

| Item | Status |
|------|--------|
| 1.4 Screen-reader announcements for WS updates | Polite live region announces connection loss/restore and host on connect; per-5s metric spam intentionally omitted |
| 2.1 Open files / connections per process | Not implemented (requires `lsof`) |
| 2.5 Per-interface bandwidth history chart | Per-interface live rates exist; the history chart is aggregate |
| 2.5 Public IP display with cache | Not implemented (not needed for Tailscale/LAN access) |
| 3.2 Dedicated GPU tab | GPU tiles live in Sensors via `nvidia-smi`/`rocm-smi`; no per-process GPU usage or Intel `intel_gpu_top` |
| 3.4 Export selection | Export writes all loaded log lines, not a selection |
| 4.1 Webhook channel, per-rule snooze | Not implemented; browser toast + Notification + 5-minute per-rule cooldown exist |
| 4.2 IndexedDB persistence, compare view | Not implemented; history is in-memory with configurable retention, CSV export available |
| 4.3 Multi-host / SSH | Deferred — single-host phone access works over Tailscale; multi-host still out of scope |
| 4.4 Custom dashboards | Deferred |
| 5.2 API key auth, alert webhooks | Not implemented — trusted tailnet/LAN threat model; firewall or Tailscale ACLs instead |
| 5.3 Virtual scrolling, WS compression, lazy tab init | Not implemented; tables are capped (top 100 processes) and tabs render from one snapshot |
| 5.4 Playwright E2E / visual / load tests | Headless Chrome CDP smoke checks run manually; no repo test suite |
| Success metrics (Lighthouse, TTI, load) | Zero console errors and no mobile horizontal scroll verified; Lighthouse/TTI/load not measured |
