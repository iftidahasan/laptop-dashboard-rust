# Flexible Ngrok Tunnel System Plan

## Primary Goal
Create a generic, customizable ngrok tunnel system that can tunnel any service/port individually, with custom subdomains, authentication options, multiple simultaneous tunnels, and full dashboard UI management — all integrated into the existing laptop-dashboard-rust Apps tab workflow.

---

## Phase 0: Documentation Discovery & Current State Analysis

**How this serves the primary goal:** Understand existing patterns, ngrok capabilities, and systemd template service patterns before designing the solution.

### Tasks:
1. **Read current ngrok service & Apps tab integration**
   - Files: `src/main.rs` (APP_REGISTRY, AppDef, tunnel endpoints), `~/.config/systemd/user/asf-erp-ngrok.service`
   - Understand: How apps are registered, how tunnel is currently hardcoded to port 5000

2. **Research ngrok CLI capabilities for customization**
   - ngrok docs: `ngrok http --help`, `ngrok tcp --help`
   - Key flags: `--domain`, `--subdomain`, `--basic-auth`, `--oauth`, `--allow-ip`, `--deny-ip`, `--host-header`, `--scheme`
   - Config file: `ngrok.yml` structure for tunnels

3. **Research systemd template services (`@.service`)**
   - Pattern: `ngrok@.service` with `%i` instance name
   - EnvironmentFile per instance: `EnvironmentFile=%h/.config/ngrok/tunnels/%i.env`
   - Systemd drop-in directories for overrides

4. **Check dashboard JS for Apps tab patterns**
   - File: `static/dashboard.js` → `renderApps()`, `startUnit()`, `stopUnit()`, `restartUnit()`
   - Understand: How to add "Create Tunnel" UI, tunnel list, per-tunnel controls

### Deliverable: "Allowed APIs & Patterns" reference doc with exact signatures

---

## Phase 1: Generic Ngrok Template Service & Config Structure

**How this serves the primary goal:** Replace hardcoded `asf-erp-ngrok.service` with a reusable `ngrok@.service` template that can tunnel any port with custom options.

### Implementation:
1. **Create `ngrok@.service` template** at `~/.config/systemd/user/ngrok@.service`
   ```ini
   [Unit]
   Description=ngrok tunnel for %i
   After=network-online.target
   Wants=network-online.target

   [Service]
   Type=simple
   EnvironmentFile=%h/.config/ngrok/tunnels/%i.env
   ExecStart=/usr/local/bin/ngrok http ${NGROK_PORT:-8080} \
     --log=stdout --log-level=info \
     ${NGROK_SUBDOMAIN:+--subdomain=${NGROK_SUBDOMAIN}} \
     ${NGROK_DOMAIN:+--domain=${NGROK_DOMAIN}} \
     ${NGROK_AUTH:+--basic-auth=${NGROK_AUTH}} \
     ${NGROK_OAUTH:+--oauth=${NGROK_OAUTH}} \
     ${NGROK_ALLOW_IP:+--allow-ip=${NGROK_ALLOW_IP}} \
     ${NGROK_DENY_IP:+--deny-ip=${NGROK_DENY_IP}} \
     ${NGROK_HOST_HEADER:+--host-header=${NGROK_HOST_HEADER}} \
     ${NGROK_SCHEME:+--scheme=${NGROK_SCHEME}}
   Restart=on-failure
   RestartSec=10
   StandardOutput=journal
   StandardError=journal
   SyslogIdentifier=ngrok-%i

   [Install]
   WantedBy=default.target
   ```

2. **Create config directory structure**
   ```
   ~/.config/ngrok/
   ├── tunnels/
   │   ├── asf-erp.env          # Port 5000, subdomain=asf-erp
   │   ├── dashboard.env        # Port 8080, subdomain=dashboard
   │   └── custom-app.env       # Port 3000, domain=app.example.com
   └── ngrok.yml                # Global ngrok config (authtoken, region, etc.)
   ```

3. **Migrate existing `asf-erp-ngrok.service`** → `ngrok@asf-erp.service`
   - Disable old service, enable new template instance
   - Move token to global `ngrok.yml` or per-tunnel env

### Verification:
- `systemctl --user daemon-reload`
- `systemctl --user start ngrok@asf-erp` → check journal, verify tunnel at `https://asf-erp.ngrok.io` (or assigned URL)
- `systemctl --user start ngrok@dashboard` → verify separate tunnel

---

## Phase 2: Tunnel Registry in Rust (AppDef Extension)

**How this serves the primary goal:** Extend the existing `APP_REGISTRY` to support dynamic tunnel definitions alongside static services.

### Implementation:
1. **Extend `AppDef` struct** in `src/main.rs`:
   ```rust
   struct AppDef {
       id: &'static str,
       name: &'static str,
       description: &'static str,
       unit: &'static str,           // systemd unit name (e.g., "ngrok@asf-erp")
       port: Option<u16>,            // local port being tunneled
       exposure: &'static str,       // "Public HTTPS", "Tailnet + LAN", etc.
       allow_stop: bool,
       // NEW: Tunnel-specific fields
       tunnel_config: Option<TunnelConfig>,
   }

   struct TunnelConfig {
       subdomain: Option<&'static str>,
       domain: Option<&'static str>,
       auth_type: Option<AuthType>,  // None, Basic, OAuth, IPAllowlist
       auth_value: Option<&'static str>,
       scheme: Option<&'static str>, // http, https
   }
   ```

2. **Add tunnel management endpoints**:
   - `GET /api/tunnels` — list all configured tunnels (from config files + registry)
   - `POST /api/tunnels` — create new tunnel (writes env file, enables systemd instance)
   - `DELETE /api/tunnels/:id` — stop & disable tunnel, remove env file
   - `GET /api/tunnels/:id/status` — get ngrok tunnel URL, status, metrics
   - `POST /api/tunnels/:id/restart` — restart specific tunnel

3. **Dynamic tunnel discovery**:
   - Scan `~/.config/ngrok/tunnels/*.env` on startup
   - Auto-register as `ngrok@<name>` units in Apps tab
   - Show ngrok public URL in UI (from ngrok API `http://localhost:4040/api/tunnels`)

### Verification:
- `cargo check && cargo clippy && cargo test`
- REST endpoints return expected JSON
- New tunnel appears in Apps tab without code change

---

## Phase 3: Dashboard UI - Tunnel Management

**How this serves the primary goal:** Add "Create Tunnel" UI, tunnel list with public URLs, per-tunnel controls (start/stop/restart/config) in the Apps tab.

### Implementation:
1. **Extend `static/dashboard.js`**:
   - Add `renderTunnels()` function in Apps tab
   - Show table: Name | Local Port | Public URL | Status | Actions
   - "Create Tunnel" modal with fields:
     - Tunnel name (becomes systemd instance name)
     - Local port (dropdown of known ports + custom)
     - Subdomain (optional)
     - Custom domain (optional)
     - Auth type: None / Basic Auth / OAuth / IP Allowlist
     - Auth value (username:password, OAuth provider, CIDR list)
     - Scheme: http / https
   - Per-row actions: Start, Stop, Restart, Edit, Delete, Open URL

2. **Add tunnel API calls**:
   - `api.tunnels.list()`, `api.tunnels.create()`, `api.tunnels.delete()`, `api.tunnels.restart()`
   - Poll tunnel status every 10s (reuse broadcast counter pattern)

3. **Visual enhancements**:
   - Copy public URL button (clipboard API)
   - QR code for mobile access (vendored QR lib or simple API)
   - Status badges: 🟢 Running, 🔴 Stopped, 🟡 Starting, 🟠 Error
   - Show ngrok inspector URL (port 4040 + instance offset)

### Verification:
- Open dashboard → Apps tab → see "Tunnels" section
- Create tunnel for port 3000 → appears in list → shows public URL
- Click "Open" → opens ngrok URL in new tab
- Stop/Start works, persists across reloads

---

## Phase 4: Smart Workflow Integration (Laptop Dashboard Specific)

**How this serves the primary goal:** Make tunnels work seamlessly with the existing dashboard — auto-detect services, suggest tunnels, persist config, handle reconnection.

### Implementation:
1. **Auto-discovery of tunnellable services**:
   - Scan `APP_REGISTRY` for services with `port` and `exposure != "Local only"`
   - Suggest "Create Tunnel" for each in UI
   - Pre-fill port, suggest subdomain from service ID

2. **Tunnel persistence & migration**:
   - Store tunnel metadata in `~/.config/ngrok/tunnels/<name>.meta.json`
   - Track: created_at, last_used, auto_start, associated_service_id
   - On dashboard restart, restore active tunnels

3. **Ngrok inspector integration**:
   - Each tunnel gets unique inspector port (4040, 4041, 4042...)
   - Expose via `GET /api/tunnels/:id/inspector` → proxies to ngrok admin API
   - Dashboard "Inspect" button opens ngrok request inspector

4. **Smart defaults & validation**:
   - Validate subdomain format (alphanumeric + hyphen)
   - Check port not already tunneled
   - Warn if custom domain needs DNS CNAME
   - Auto-generate basic auth credentials option

5. **Tailscale integration (bonus)**:
   - If Tailscale detected, offer "Tailscale Funnel" as alternative to ngrok
   - `tailscale funnel <port>` for tailnet-only exposure
   - Unified UI for both tunnel types

### Verification:
- Dashboard restart → tunnels auto-restart if `auto_start=true`
- Create tunnel for "asf-erp" → pre-fills port 5000, suggests subdomain "asf-erp"
- Inspector button works, shows live requests
- Tailscale funnel option appears if `tailscale` CLI available

---

## Phase 5: Verification & Polish

**How this serves the primary goal:** Ensure everything works together, no regressions, good UX.

### Verification Checklist:
- [ ] `cargo fmt && cargo clippy -- -D warnings && cargo test` — all pass
- [ ] Old `asf-erp-ngrok.service` disabled, `ngrok@asf-erp` works identically
- [ ] Create 3 tunnels simultaneously → all show public URLs, all accessible
- [ ] Tunnel with basic auth → prompts for credentials in browser
- [ ] Tunnel with custom domain → works after DNS configured
- [ ] Dashboard restart → tunnels restore, public URLs update
- [ ] Mobile UI: touch-friendly, no horizontal scroll, QR codes scan
- [ ] `docs/api.md` updated with new tunnel endpoints
- [ ] `docs/development.md` updated with tunnel development guide

### Anti-pattern guards:
- ❌ No hardcoded ports in Rust (all from config/env)
- ❌ No blocking calls in async handlers (ngrok API calls use `reqwest` with timeout)
- ❌ No plaintext tokens in code (all in env files, mode 600)
- ❌ No systemd service file generation in Rust (use template + env files only)

---

## 🚫 Not Now
- Ngrok TCP tunnels (non-HTTP) — separate feature
- Ngrok Kubernetes operator integration
- Multi-region tunnel failover
- Tunnel analytics/dashboard (request counts, latency)
- Automatic DNS updates for custom domains (Cloudflare, Route53)
- Tunnel sharing/team management