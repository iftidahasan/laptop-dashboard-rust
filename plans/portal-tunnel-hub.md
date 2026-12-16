# Portal — Futuristic Tunnel Hub for Laptop Dashboard

> **Name:** "Portal" (fun, futuristic). Alt names: TunnelForge, Wormhole, Gatekeeper.
> One portal, any service, any provider, any auth — managed from the dashboard.

## Primary Goal
Turn the single hardcoded `asf-erp-ngrok.service` into a **self-managing tunnel hub**: the dashboard auto-detects running services, suggests tunnels, creates them in one click, picks the best free provider (ngrok / Cloudflare / localhost.run / bore), enforces per-tunnel auth (none / basic / OAuth / IP allowlist / expiring), follows service lifecycle automatically, self-heals failures, shows live traffic + health, and can be driven by natural language ("expose my ERP for 2 hours with a password").

---

## Phase 0: Recon & Documentation Discovery (grounded findings)

**How this serves the primary goal:** Know exactly what exists on this machine before designing the provider abstraction.

### Recon findings (already gathered):
- `ngrok 3.39.13` installed at `/usr/local/bin/ngrok`, **currently running** on port 5000 → `https://unmoralistic-pedro-nonorthographical.ngrok-free.dev` (free `ngrok-free.dev` domain, random subdomain)
- ngrok admin API works at `http://127.0.0.1:4040/api/tunnels` with live metrics (conns, rates, p50)
- `cloudflared` NOT installed (available via apt or GitHub release)
- `sqlite3` CLI 3.53.4 available (but no Rust SQLite crate in Cargo.toml)
- Listening ports now: 3000, 3001, 4040, 4141, 5000, 5173, 8080, 2208, plus ephemeral
- Existing app units: `asf-erp-web`, `asf-erp-ngrok`, `9remote`, `hermes-gateway`, `texrp-preview`, `freeflow`, `laptop-dashboard`
- Apps tab API: `GET /api/apps`, `POST /api/apps/action` (`src/main.rs:3940`), `renderApps()` (`static/dashboard.js:1456`), CSRF via `csrf_ok()`

### Tasks:
1. Read ngrok v3 docs for: `--domain`, `--subdomain`, `--basic-auth`, `--oauth`, `--allow-ip`, `--deny-ip`, `--host-header`, `--scheme`, `--region`, `ngrok.yml` v3 schema, and `api/tunnels` + `api/requests/http` endpoints
2. Read Cloudflare quick-tunnel docs (`cloudflared tunnel --url`) + named tunnel config
3. Read localhost.run / pinggy / bore usage (SSH-based free tunnels)
4. Read systemd template unit (`@.service`) + `%i` env-file patterns
5. Decide storage: **rusqlite with `bundled` feature** (statically links SQLite into the single binary — preserves the no-runtime-deps rule) vs sqlite3 CLI subprocess. Flag decision for user.
6. Verify free-domain constraints: ngrok free = random subdomain on `ngrok-free.dev` (custom subdomain requires paid); Cloudflare quick tunnel = random `trycloudflare.com`; localhost.run = random or subdomain on free tier

### Deliverable: "Allowed APIs & Providers" reference with exact flags, endpoints, limits

---

## Phase 1: SQLite Store + Core Domain Model

**How this serves the primary goal:** Persistent tunnels, history, stats, events, and expiry survive restarts — the hub's memory.

### New module (inside `main.rs`, per single-file rule):
```rust
// --- Portal: tunnel hub ---
struct PortalStore { conn: Mutex<rusqlite::Connection> } // or sqlite3 CLI wrapper
```

### Schema (created on boot, idempotent):
```sql
CREATE TABLE IF NOT EXISTS tunnels (
  id TEXT PRIMARY KEY,              -- uuid or slug
  name TEXT NOT NULL UNIQUE,        -- slug: erp, dash, texrp
  provider TEXT NOT NULL,           -- ngrok | cloudflare | localhost.run | bore | custom
  local_port INTEGER NOT NULL,
  target_service TEXT,              -- AppDef.id (for lifecycle follow)
  subdomain TEXT,
  custom_domain TEXT,
  auth_type TEXT NOT NULL DEFAULT 'none', -- none|basic|oauth|ip|expiring
  auth_config TEXT,                 -- JSON: {user,pass} | {provider:"google"} | {cidrs:[...]} | {expires_at}
  scheme TEXT DEFAULT 'http',
  auto_start INTEGER DEFAULT 1,
  created_at INTEGER, updated_at INTEGER, expires_at INTEGER
);
CREATE TABLE IF NOT EXISTS tunnel_events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  tunnel_id TEXT, event TEXT, message TEXT, at INTEGER
);
CREATE TABLE IF NOT EXISTS tunnel_stats (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  tunnel_id TEXT, requests INTEGER, bytes_in INTEGER, bytes_out INTEGER,
  errors INTEGER, latency_p50 INTEGER, sampled_at INTEGER
);
```

### Tasks:
1. Add `rusqlite = { version = "0.32", features = ["bundled"] }` (confirm with user — only Cargo change in the whole plan)
2. `PortalStore::open(path)` at `~/.local/share/laptop-dashboard/portal.db` (XDG, create dirs)
3. Migrations on boot (idempotent CREATE IF NOT EXISTS)
4. CRUD helpers: `list_tunnels`, `get_tunnel`, `upsert_tunnel`, `delete_tunnel`, `record_event`, `record_stats`, `prune_stats(older_than_days)`
5. Seed migration: import existing `asf-erp-ngrok` config into DB as tunnel `erp` (provider=ngrok, port=5000, target_service=asf-erp)

### Verification:
- `cargo test` — unit tests for CRUD + seed migration
- DB file created, schema present (`sqlite3 .schema`)
- Restart dashboard → tunnels persist

---

## Phase 2: Provider Engine (any free tunnel)

**How this serves the primary goal:** One interface, many free providers — pick per tunnel, auto-pick best available.

### Design:
```rust
#[async_trait] // or enum dispatch (no new dep: plain enum + match)
enum ProviderKind { Ngrok, Cloudflare, LocalhostRun, Bore, Custom }

struct TunnelHandle {
    id: String,
    child: tokio::process::Child,     // provider process
    public_url: tokio::sync::watch::Sender<Option<String>>,
    inspector_url: Option<String>,
    started_at: Instant,
    restarts: u32,
}

impl TunnelHandle {
    fn spawn(spec: &TunnelSpec) -> Result<Self>;
    fn public_url(&self) -> Option<String>;
    fn stop(&mut self) -> Result<()>;
}
```

### Provider command builders:
| Provider | Command | URL discovery |
|---|---|---|
| ngrok | `ngrok http {port} --log=json --log-level=info [--subdomain=..] [--domain=..] [--basic-auth=..] [--oauth=..] [--allow-ip=..] [--scheme=..]` | parse stdout JSON `"url":"https://..."` or poll `127.0.0.1:4040/api/tunnels` |
| cloudflare | `cloudflared tunnel --url http://localhost:{port} --no-autoupdate` | parse stderr `https://*.trycloudflare.com` |
| localhost.run | `ssh -o StrictHostKeyChecking=no -R 80:localhost:{port} nokey@localhost.run` | parse stdout `https://*.lhr.life` |
| bore | `bore local {port} --to bore.pub` | parse stdout `bore.pub:{remote_port}` |
| custom | `$TUNNEL_CMD` from env (escape hatch) | user-provided regex or manual URL field |

### Auth mapping per provider (graceful degradation):
- ngrok: native `--basic-auth`, `--oauth=google|github|microsoft`, `--allow-ip`
- cloudflare: no basic-auth on quick tunnels → enforce auth via the **path-routing proxy** (Phase 7) or warn
- localhost.run/bore: no auth → enforce via proxy or warn in UI
- expiring: enforced by hub timer (stop + delete at `expires_at`), not provider

### Tasks:
1. `spawn_tunnel(spec) -> TunnelHandle` with per-provider command builder
2. URL discovery: stdout regex parsers + ngrok API poll fallback (2s timeout)
3. Provider availability detection on boot (`which ngrok`, `which cloudflared`, `which ssh`, `which bore`) → UI shows only available providers + "Install" hint
4. Inspector URL: ngrok → `http://127.0.0.1:4040`; others → none
5. Kill-on-drop guard (process group) so restarts don't orphan children
6. Keep the systemd template `ngrok@.service` for boot-time tunnels (auto_start) — hub manages runtime, systemd handles boot persistence

### Verification:
- Start tunnel per provider (where installed) → public URL appears within 10s
- Kill provider process manually → hub detects and restarts (Phase 3)
- `cargo clippy -- -D warnings`

---

## Phase 3: Lifecycle Brain (auto-follow, self-heal, expiry)

**How this serves the primary goal:** Tunnels behave like a smart assistant — they follow services, heal themselves, and expire on their own.

### Tasks:
1. **Follow service lifecycle** — reuse `systemctl_user_unit_states()` (src/main.rs:1743); every 15s tick:
   - service active + tunnel `auto_start` + not running → start tunnel
   - service inactive + tunnel was auto-started → stop tunnel
   - record event (`auto_started`, `auto_stopped`)
2. **Self-healing** — every 15s:
   - process exited → restart with backoff 5s→10s→30s→60s→300s (cap), `restarts += 1`
   - after 3 consecutive failures → event `error` + health alert (Phase 4)
   - successful URL re-acquired → event `recovered`, reset backoff
3. **Expiry** — every 30s: `expires_at < now` → stop + delete tunnel + event `expired`; UI toast "Tunnel erp expired"
4. **Boot restore** — on startup: load `auto_start=1` tunnels; if target service active → start; else mark `waiting_for_service`
5. **Health checks** — every 15s per tunnel: HTTP GET public URL (HEAD, 5s timeout, accept 2xx/3xx/401/403); 3 fails → `unhealthy` + alert; recover → `healthy`
6. **Concurrency safety** — `Arc<Mutex<HashMap<String, TunnelHandle>>>`; never hold lock across await; supervisor task owns the map

### Verification:
- `systemctl --user stop asf-erp-web` → tunnel auto-stops within 15s (event logged)
- `systemctl --user start asf-erp-web` → tunnel auto-starts
- `kill -9` ngrok → restarts with backoff, URL updates
- Create expiring tunnel (60s) → disappears after 60s + event

---

## Phase 4: Live Analytics + Health Alerts

**How this serves the primary goal:** See traffic and know when something breaks — no more silent tunnel deaths.

### Tasks:
1. **Stats collection** — every 60s:
   - ngrok: `GET 127.0.0.1:4040/api/tunnels` → conns count, rates; `GET /api/requests/http` (paged) → requests, status codes, latency
   - others: count supervisor restarts + health-check latency; bytes unavailable → store 0 (documented)
   - insert `tunnel_stats` row; prune > 30 days
2. **Broadcast** — new `WsMessage::Tunnels(Vec<TunnelView>)` every 10s (counter `% 2`) with status, URL, requests/min, p50, health, restarts
3. **Alerts**:
   - desktop: `notify-send "Portal: tunnel erp down"` (spawn, ignore failure)
   - Telegram (optional): `PORTAL_TELEGRAM_BOT_TOKEN` + `PORTAL_TELEGRAM_CHAT_ID` env → sendMessage (blocking in spawn_blocking, 5s timeout)
   - dashboard toast via WS event
   - alert dedupe: 1 per tunnel per 10 min
4. **History API** — `GET /api/tunnels/:id/stats?hours=24` → arrays for sparklines

### Verification:
- Trigger health failure (stop target service while tunnel stays up) → toast + notify-send
- Stats rows accumulate; sparkline data non-empty
- No blocking calls in async (clippy + review)

---

## Phase 5: REST API + Auto-Detection + NL Commands

**How this serves the primary goal:** Everything is scriptable and the hub suggests work before you ask.

### REST endpoints (all POSTs require `csrf_ok`):
```
GET    /api/tunnels                    → list + status + urls + health
POST   /api/tunnels                    → create {name, provider, port, target_service?, auth…}
PATCH  /api/tunnels/:id                → update config (restart if running)
DELETE /api/tunnels/:id                → stop + delete
POST   /api/tunnels/:id/start|stop|restart
GET    /api/tunnels/:id/stats?hours=24
GET    /api/tunnels/:id/events?limit=50
GET    /api/tunnels/:id/qr             → SVG QR (small vendored QR generator or hand-rolled)
GET    /api/tunnels/suggestions        → detected ports not yet tunneled
POST   /api/tunnels/command            → NL command {text}
GET    /api/tunnels/providers          → availability + install hints
```

### Auto-detection (suggestions):
- Read listening TCP ports from `/proc/net/tcp`+`tcp6` (parse hex) or `ss -tln` subprocess (simpler, linux-only — fine)
- Map port → APP_REGISTRY service name/description
- Unmatched ports → suggest "Port 3000 (node?) — create tunnel?"
- Suppress: 4040 (ngrok), 8080 (self), ephemeral >32768

### NL command parser (pattern-based, no LLM needed):
```
"tunnel my erp on 5000 as erp"        → create{name:erp, port:5000, target:asf-erp}
"expose port 3000 for 2 hours"        → create{port:3000, auth:expiring, ttl:2h}
"expose dashboard with password pass" → create{target:dashboard, auth:basic, user:admin, pass:pass}
"stop all tunnels" / "restart erp"    → control actions
"list tunnels" / "what's exposed"     → read
```
- Regex + keyword table; return `{action, params, confidence}`; low confidence → 422 with suggestions
- Optional future: proxy to `freeflow` (port 4141) for fuzzy commands — behind `PORTAL_NL_LLM=1`

### Tasks:
1. Add routes to router (src/main.rs:3940 area) + OpenAPI entries (src/main.rs:3865 area)
2. `api_tunnels_*` handlers with CSRF + validation (name `[a-z0-9-]{1,32}`, port 1–65535, provider allowlist, auth allowlist)
3. Suggestions handler + 15s cache
4. NL parser + handler + tests (table-driven)
5. Update `docs/api.md`

### Verification:
- `curl` each endpoint with/without CSRF header → 200/403
- NL tests: 12+ phrases → expected actions
- Suggestions show port 3000/3001/5173/2208 as untunneled

---

## Phase 6: Dashboard UI — Portal Tab (table + cards + map + palette)

**How this serves the primary goal:** The hub is usable at a glance and fun to drive — four views, one toggle.

### New tab "Portal" (or inside Apps tab as section — decide in Phase 0):
1. **View toggle:** Table | Cards | Map (persist in `localStorage ld.portal.view`)
2. **Table view** — compact rows: status dot, name, provider icon, port, public URL (copy + open + QR), requests/min, health, actions (start/stop/restart/edit/delete). Reuse Apps tab row styling.
3. **Cards view** — rich cards: provider badge, live URL, sparkline (vendored Chart.js), QR, inspector link (ngrok), auth badge, restart count, expiry countdown
4. **Network map** — hand-rolled SVG: services (left) → tunnel nodes (middle) → internet cloud (right); animated dashes when healthy; red when down; click node → card. No new libs.
5. **Command palette** — `Ctrl/Cmd+K`: fuzzy list of tunnels/actions + NL input ("expose erp for 2h"); Enter executes via `/api/tunnels/command`; shows parsed intent preview before confirm
6. **Create/Edit modal** — name, provider (available only), port (datalist from suggestions), target service, auth type + dynamic fields (basic user/pass; oauth provider; CIDR list; expiry minutes), scheme; live validation
7. **Empty state** — "No tunnels yet — we found 4 services you could expose" + suggestion chips
8. **Mobile** — 360–430px: cards only (auto-switch), 40px controls, QR full-screen sheet, no horizontal scroll
9. **WS integration** — handle `Tunnels` message in `handleMessage`, 10s cadence

### Tasks:
1. `index.html`: tab button + panels + modal + palette markup
2. `app.css`: portal styles (reuse tokens), map SVG styles, palette overlay
3. `dashboard.js`: `renderPortal()` (dispatch by view), `renderTunnelsTable/Cards/Map()`, palette logic, modal CRUD, QR sheet, WS handler
4. Vendored QR: tiny hand-rolled QR encoder (~150 lines, byte mode, ECC M) in `static/vendor/qr.js` — no build step (or use `qrcode` API only if offline forbidden — prefer vendored)
5. a11y: focus trap in modal/palette, aria-labels, Esc closes, tab order

### Verification:
- Create tunnel via modal → appears in all 3 views within 10s
- Palette `Ctrl+K` → "expose erp for 1 hour" → confirm → tunnel created with expiry
- Mobile 390px: cards view, no horizontal scroll
- Lighthouse a11y spot-check (focus trap, labels)

---

## Phase 7: Multi-Service Path Routing (one tunnel, many services)

**How this serves the primary goal:** One public URL can front several local services — fewer tunnels, prettier URLs.

### Design:
- Built-in reverse proxy in the dashboard: `PORTAL_PROXY_PORT` (default 9090)
- Route table per "portal" tunnel: `[{path_prefix:"/erp", port:5000}, {path_prefix:"/dash", port:8080}]`
- Tunnel provider points at the proxy port; proxy forwards by prefix (strip prefix option)
- Auth (basic/OAuth/IP) enforced **at the proxy** → works for providers without native auth
- SSE/WS passthrough via axum `WebSocketUpgrade` proxy + streaming body (tower-http)
- Config stored as JSON in `tunnels.auth_config`/new `routes` column (migration)

### Tasks:
1. Add `routes TEXT` column (JSON) to `tunnels` via idempotent migration
2. Proxy router: `/portal/{name}/*path` → match longest prefix → `reqwest`-free? use `hyper`/`axum` client… simplest: `reqwest` new dep — **avoid**; use `hyper-util` legacy client (already transitively available via axum? verify) or raw `tokio::net::TcpStream` HTTP/1.1 forwarder (~120 lines, no dep)
3. Basic-auth middleware + IP allowlist middleware + expiry middleware (applies to all providers)
4. UI: "Routes" editor in tunnel modal (add path→port rows), "Multi-service" toggle
5. Docs + tests (route matching, auth 401, prefix strip)

### Verification:
- Tunnel proxy port → `/erp/` serves Flask app, `/dash/` serves dashboard
- Basic auth on proxy → 401 without creds, 200 with
- WS through proxy works (dashboard terminal)

---

## Phase 8: Verification & Polish

**How this serves the primary goal:** Prove the hub is trustworthy before calling it done.

### Checklist:
- [ ] `cargo fmt && cargo clippy -- -D warnings && cargo test`
- [ ] Existing behavior intact: old Apps tab, `/api/apps/action`, dashboard WS, terminal
- [ ] `asf-erp-ngrok.service` migrated → `erp` tunnel; boot restore works after reboot
- [ ] 3 concurrent tunnels (ngrok + cloudflare + localhost.run) → all healthy
- [ ] Auth matrix: none/basic/oauth/ip/expiring each verified on at least one provider
- [ ] Self-heal: kill -9 ×3 → backoff events → alert → recovery
- [ ] Expiry: 1-minute tunnel self-deletes
- [ ] NL commands: 12-phrase suite passes
- [ ] Mobile 360px + 430px: no horizontal scroll, palette usable
- [ ] `docs/api.md` + `docs/development.md` + README app table updated
- [ ] OpenAPI page lists all tunnel endpoints
- [ ] No new runtime deps beyond `rusqlite (bundled)`; binary still single-file, size delta noted
- [ ] Security review: CSRF on all POST/PATCH/DELETE, name/port/provider/auth allowlists, no shell interpolation (use `Command` args, never `sh -c` with user input)

---

## 🚫 Not Now
- Paid ngrok reserved domains / Cloudflare named tunnels with account auth (quick tunnels only)
- TCP/UDP tunnels (HTTP/HTTPS only)
- Multi-region failover · tunnel analytics dashboards beyond sparklines
- Team sharing / multi-user auth · Kubernetes operator
- Auto-DNS updates for custom domains · tunnel load balancing

## Decisions (locked)
1. **SQLite:** `rusqlite` with `bundled` feature (static, single binary preserved). Only Cargo change.
2. **UI:** new **Portal** tab.
3. **Name:** Portal → API prefix `/api/portal/*`, localStorage `ld.portal.*`.
4. **cloudflared:** install official binary to `/usr/local/bin/cloudflared`.
5. **Alerts:** desktop (`notify-send`) + Telegram env vars `PORTAL_TELEGRAM_BOT_TOKEN` / `PORTAL_TELEGRAM_CHAT_ID`. User will provide creds; wire now, active once set.

## Open Decisions (confirm before Phase 1)
1. **SQLite:** `rusqlite` with `bundled` (static, +~1.5MB binary, no runtime dep) — OK? Alternative: sqlite3 CLI subprocess (zero new deps, clunkier).
2. **Tab placement:** new "Portal" tab vs. section inside "Apps" tab.
3. **Branding:** "Portal" name OK, or pick another (TunnelForge/Wormhole)?
4. **cloudflared install:** OK to `apt install cloudflared` (or download binary) during Phase 2 verification?
5. **Telegram alerts:** do you have a bot token/chat id to wire, or desktop-only for now?
