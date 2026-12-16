# PORTAL_MULTI_APP_AUDIT.md

## Repository Audit — Portal Multi-App Gateway

> Generated: 2026-12-17
> Scope: `src/main.rs` (backend), `static/dashboard.js` (frontend), `static/app.css` (design tokens), `static/index.html` (Portal tab markup)

---

## 1. Existing Tunnel Lifecycle & Configuration

### 1.1 Data Model (Current)

```rust
// src/main.rs:3621-3649
struct PortalRoute {
    path_prefix: String,      // e.g., "/erp", "/api"
    port: u16,                // upstream port
    strip_prefix: bool,       // true → forward "/login" not "/erp/login"
}

struct PortalTunnel {
    id: String,
    name: String,
    provider: String,         // "ngrok" | "cloudflare" | "localhost.run" | "bore"
    local_port: u16,          // default upstream (fallback when no route matches)
    target_service: Option<String>,  // systemd user unit id (e.g., "asf-erp")
    subdomain: Option<String>,       // localhost.run only
    custom_domain: Option<String>,   // ngrok only
    auth_type: String,        // "none" | "basic" | "oauth" | "ip"
    auth_config: serde_json::Value,  // varies by auth_type
    routes: Vec<PortalRoute>,  // optional path-based routes
    scheme: String,           // always "http" (TLS terminates at provider)
    auto_start: bool,         // follow target_service state
    created_at: u64,
    updated_at: u64,
    expires_at: Option<u64>,  // auto-delete on expiry
}
```

**Key observations:**
- `local_port` is the **fallback** when no route matches (catch-all)
- `routes` is optional — empty means all traffic → `local_port`
- Auth is **tunnel-level**, applies to all routes
- No per-route health checks, circuit breakers, rate limits
- No showcase configuration exists

### 1.2 Persistence

- SQLite via bundled `rusqlite` at `~/.local/share/laptop-dashboard/portal.db`
- Tables: `tunnels`, `tunnel_events`, `tunnel_stats`
- No migration framework — schema changes require manual handling
- `PortalStore` provides CRUD + events + stats + pruning

### 1.3 Lifecycle (Supervisor Loop — 5s tick)

```
portal_supervisor() → for each tunnel:
  1. Config changed? → teardown, restart with new config
  2. Manual restart requested? → teardown, restart
  3. Manual stop? → teardown, stay stopped
  4. Process exited? → backoff restart (5,10,30,60,300s), alert at threshold
  5. Public URL discovery (ngrok JSON logs, cloudflare stdout, etc.)
  6. Target service inactive? → auto-stop (waiting_for_service)
  7. Target service active + allowed? → spawn (auto_start, retry, manual)
  8. Health check (curl with 7s timeout, every 30s)
  9. Traffic stats sampling (every 60s, ngrok inspector + proxy metrics)
```

**Spawn flow (`portal_spawn_tunnel`):**
```
if needs_proxy (routes non-empty OR hub auth):
  bind 127.0.0.1:0 → ingress_port
  spawn axum proxy (PortalProxyCtx with routes + auth)
  target_port = ingress_port
else:
  target_port = local_port (direct to provider)

spawn provider process:
  ngrok:  ngrok http http://127.0.0.1:{target_port} --authtoken ... --traffic-policy-file ...
  cloudflare: cloudflared tunnel --url http://127.0.0.1:{target_port} --no-autoupdate
  localhost.run: ssh -R [sub:]80:localhost:{target_port} nokey@localhost.run
  bore: bore local {target_port} --to bore.pub
```

**Auth enforcement:**
- ngrok: native via Traffic Policy JSON (basic, oauth, ip)
- cloudflare: IP allowlist at proxy (uses `CF-Connecting-IP`)
- others (localhost.run, bore): basic auth at proxy
- OAuth: ngrok only

---

## 2. Current Route Model & Resolution

### 2.1 `portal_resolve_route` (src/main.rs:5277-5306)

```rust
fn portal_resolve_route(ctx: &PortalProxyCtx, path: &str, query: Option<&str>) -> (u16, String) {
    // Longest-prefix match on routes
    let matched = ctx.routes.iter()
        .filter(|r| portal_route_boundary_match(path, &r.path_prefix))
        .max_by_key(|r| r.path_prefix.len());

    match matched {
        Some(route) => {
            let new_path = if route.strip_prefix && route.path_prefix != "/" {
                // strip prefix, ensure leading slash
                let rest = &path[route.path_prefix.len()..];
                if rest.is_empty() || !rest.starts_with('/') { format!("/{rest}") } else { rest.to_string() }
            } else { path.to_string() };
            (route.port, new_path)
        }
        None => (ctx.local_port, path.to_string())  // fallback to local_port
    }
}
```

**Boundary matching (src/main.rs:5269-5275):**
```rust
fn portal_route_boundary_match(path: &str, prefix: &str) -> bool {
    prefix == "/" || path == prefix || path.starts_with(&format!("{prefix}/"))
}
```

**Current limitations:**
- No reserved path protection (e.g., `/health`, `/ws`, `/api/portal/*`)
- No query string preservation in strip_prefix (actually preserved — good)
- No redirect/cookie rewriting
- No trailing slash normalization beyond boundary match
- Fallback to `local_port` is implicit — no explicit "default route" concept

### 2.2 Proxy Handler (`portal_proxy_handler`)

- Reads full body into memory (64MB limit)
- Forwards headers (skips hop-by-hop, Host, Content-Length)
- Adds: `X-Forwarded-For`, `X-Forwarded-Proto`, `X-Portal-Tunnel`
- WebSocket upgrade: bidirectional copy (proxied via hyper upgrade)
- Response: strips hop-by-hop headers, records metrics
- **No streaming** — full body buffered before upstream request

---

## 3. Authentication & Authorization

### 3.1 Tunnel-Level Auth (src/main.rs:5214-5273)

| Provider | Auth Type | Where Enforced |
|----------|-----------|----------------|
| ngrok | basic, oauth, ip | Native (Traffic Policy) |
| cloudflare | ip | Proxy (checks `CF-Connecting-IP`) |
| localhost.run, bore | basic | Proxy |
| all | none | — |

**Auth flow:**
1. Expiry check → 410 GONE
2. If ngrok + (basic|oauth|ip) → None (trust provider)
3. basic → proxy validates `Authorization: Basic` header
4. ip → proxy validates `CF-Connecting-IP` against allow/deny CIDRs

**Security notes:**
- No SSRF protection — any `http://127.0.0.1:PORT` reachable
- No host-header validation — forwards `Host` from client
- Rate limiting: none
- Circuit breaker: none
- Logging: no sensitive data redaction (passwords in auth_config stored in DB, redacted in views)

---

## 4. Reverse Proxy Implementation

### 4.1 Current Architecture

```
Client → Provider (ngrok/cloudflare/...) → [Ingress Proxy?] → Local App(s)
                │
                ├── No proxy: provider → localhost:local_port (direct)
                └── Proxy: provider → 127.0.0.1:ingress_port → PortalProxyCtx → route → localhost:port
```

### 4.2 Proxy Components

| Component | Location | Purpose |
|-----------|----------|---------|
| `PortalProxyShared` | 5128-5159 | HTTP client pool, metrics (requests, errors, bytes, latency) |
| `PortalProxyCtx` | 5175-5191 | Per-tunnel config for proxy (routes, auth, expiry) |
| `portal_proxy_handler` | 5308-5449 | Axum fallback handler — auth → resolve route → forward |
| `portal_resolve_route` | 5277-5306 | Longest-prefix match, strip_prefix, fallback to local_port |

### 4.3 WebSocket Support

- Detected via `Upgrade: websocket` header
- `hyper::upgrade::on()` for bidirectional copy
- Upgrade headers forwarded
- **No subprotocol negotiation, no ping/pong**

### 4.4 Gaps for Production

| Gap | Impact |
|-----|--------|
| Full body buffering (64MB) | Breaks streaming, large uploads |
| No timeouts on upstream | Hangs indefinitely on slow/unresponsive apps |
| No connection pooling limits | Resource exhaustion under load |
| No redirect rewriting | Location headers point to internal ports |
| No cookie rewriting | `Set-Cookie` domain/path not adjusted |
| No `X-Forwarded-Prefix` | Upstream can't generate correct absolute URLs |
| No circuit breaker | Cascade failures under load |
| No rate limiting | No abuse protection |

---

## 5. Dashboard Architecture & Design Tokens

### 5.1 Design Tokens (static/app.css:1-150)

```css
:root {
  --bg: #0b0f14;           --bg-elevated: #12181f;
  --bg-inset: #0e141a;     --bg-hover: rgba(148,163,184,0.08);
  --border: #263241;       --border-strong: #3a4a5f;
  --text: #e6edf3;         --text-muted: #94a3b8;
  --accent: #58a6ff;       --accent-soft: rgba(88,166,255,0.14);
  --green: #3fb950;        --green-soft: rgba(63,185,80,0.15);
  --yellow: #d29922;       --yellow-soft: rgba(210,153,34,0.15);
  --red: #f85149;          --red-soft: rgba(248,81,73,0.15);
  --purple: #a371f7;       --purple-soft: rgba(163,113,247,0.15);
  --cyan: #39c5cf;         --cyan-soft: rgba(57,197,207,0.15);
  --radius: 10px;          --radius-sm: 6px;
  --space-1..6: 4px..24px; --font-mono: ui-monospace...;
  --shadow: 0 10px 30px rgba(0,0,0,0.35);
}
[data-theme="light"] { /* light variants */ }
[data-contrast="high"] { /* high contrast variants */ }
```

### 5.2 Portal-Specific Styles (static/app.css:1681+)

- `.portal-head`, `.portal-toolbar`, `.portal-view-toggle` — tab header
- `.portal-command-bar` — NL command input with gradient border
- `.portal-suggestions` / `.portal-chip` — suggestion pills
- `.portal-empty` — empty state with animated orb
- `.portal-grid` / `.portal-card` — card view with metrics + sparkline
- `.portal-map-wrap` — network diagram with animated wires
- `.portal-form-grid`, `.portal-auth-panel`, `.portal-routes-section` — modal
- `.portal-qr-modal`, `.portal-command-modal` — special modals
- Responsive: ≤720px (toolbar full-width), ≤600px (cards-only auto), ≤520px (bottom-sheet modals)

### 5.3 Frontend State (static/dashboard.js)

```javascript
this.state = { ..., tunnels: [] }
this.portalView = localStorage.getItem('ld.portal.view') || 'cards'
this.portalProviders = []
this.portalSuggestions = []
this.portalDefaultProvider = null
this.portalEditingId = null
```

**Views:** Table | Cards | Map (toggle persisted in localStorage)
**Modals:** Create/Edit, QR, Command Preview
**Real-time:** WebSocket `Tunnels` message → `renderPortal()`

---

## 6. Existing APIs

| Endpoint | Method | Purpose |
|----------|--------|---------|
| `/api/portal/tunnels` | GET | List all tunnels |
| `/api/portal/tunnels` | POST | Create tunnel |
| `/api/portal/tunnels/:id` | PATCH | Update tunnel |
| `/api/portal/tunnels/:id` | DELETE | Delete tunnel |
| `/api/portal/tunnels/:id/start\|stop\|restart` | POST | Actions |
| `/api/portal/tunnels/:id/stats` | GET | 24h traffic stats |
| `/api/portal/tunnels/:id/events` | GET | Event log |
| `/api/portal/tunnels/:id/qr` | GET | QR code (SVG) |
| `/api/portal/providers` | GET | Provider status + telegram config |
| `/api/portal/suggestions` | GET | Suggested services/ports |
| `/api/portal/command` | POST | NL command (dry_run supported) |

**CSRF:** All mutating endpoints require `X-Requested-With: fetch` header

---

## 7. Tests (src/main.rs tests module)

| Test | Coverage |
|------|----------|
| `portal_validation_*` | Auth matrix, routes, expiry, provider options |
| `portal_ngrok_policy_json_formats` | Traffic Policy JSON for basic/oauth/ip |
| `portal_provider_args_are_exact_and_shell_free` | Command arg generation (no shell) |
| `portal_route_matching_and_auth_checks` | Prefix match, strip_prefix, auth, expiry |
| `portal_parse_intent_*` | NL parser for create/list/start/stop/restart/delete |
| `portal_store_crud_events_and_stats` | DB CRUD + events + stats + pruning |
| `portal_qr_encodes_versions_and_rejects_overflow` | QR versions 1-10, overflow rejection |
| `portal_env_file_and_secret_permissions` | 600 file perms, env parsing |

**Missing test coverage:**
- WebSocket upgrade proxy
- Streaming/large bodies
- Concurrent requests
- Redirect/cookie rewriting
- SSRF protection
- Rate limiting
- Circuit breaker
- Health check recovery
- Graceful shutdown
- Legacy migration

---

## 8. Reusable Components

| Component | Reusable? | Notes |
|-----------|-----------|-------|
| `PortalRoute` model | ✅ | Extend with health_check, circuit_breaker, rate_limit, showcase |
| `PortalTunnel` model | ✅ | Add showcase config, version for migration |
| `portal_resolve_route` | ✅ | Enhance with reserved paths, default route concept |
| `portal_proxy_handler` | ✅ | Refactor middleware chain, add timeouts, streaming |
| `PortalProxyShared` | ✅ | Add circuit breaker state, rate limit buckets |
| `portal_supervisor` | ✅ | Add health check per-route, per-upstream |
| `portal_spawn_tunnel` | ✅ | Support multiple upstreams per route |
| Design tokens | ✅ | Use for showcase SPA |
| Dashboard modal patterns | ✅ | Extend for showcase config |
| WebSocket broadcast | ✅ | Add showcase health updates |
| QR generation | ✅ | Reuse for showcase page URLs |

---

## 9. Existing Limitations (Critical)

1. **No reserved paths** — `/health`, `/ws`, `/api/*` could conflict with app routes
2. **Implicit fallback** — `local_port` catch-all, no explicit default route
3. **No streaming** — 64MB body buffer breaks SSE, large uploads, file streaming
4. **No timeouts** — Upstream hangs = proxy hangs
5. **No circuit breaker / rate limit** — No overload protection
6. **No redirect/cookie rewriting** — Breaks apps with auth redirects
6. **No `X-Forwarded-Prefix`** — Upstream can't generate correct asset URLs
7. **No SSRF protection** — Any localhost port reachable via path traversal
8. **No host validation** — Host header forwarded blindly
9. **No per-route health** — Only tunnel-level health via public URL
10. **No showcase config** — Root `/` returns 404 or fallback app
11. **No migration framework** — Schema changes manual
12. **No graceful shutdown** — Background tasks not cleaned up on signal
13. **No request size limit per-route** — Global 64MB only
14. **No WebSocket subprotocol support** — Raw upgrade only

---

## 10. Migration Strategy for Existing Tunnels

```rust
// On tunnel load (portal_build_view / DB read):
if tunnel.routes.is_empty() && tunnel.local_port > 0 {
    // Legacy: create implicit default route
    tunnel.routes = vec![PortalRoute {
        path_prefix: "/".into(),
        port: tunnel.local_port,
        strip_prefix: false,
        // new fields with defaults
        health_check_path: Some("/health".into()),
        circuit_breaker: None,
        rate_limit: None,
        showcase: Some(ShowcaseEntry { /* from tunnel name */ }),
    }];
    tunnel.local_port = 0; // deprecated, keep for backward compat
}
```

**Must preserve:** All existing fields, auth config, expiry, auto_start, target_service
**Never silently discard:** Any user configuration

---

## Summary

| Aspect | Current State | Production Gaps |
|--------|---------------|-----------------|
| Routing | Longest-prefix, strip_prefix, fallback to local_port | Reserved paths, explicit default, traversal protection |
| Auth | Tunnel-level, provider-native or proxy | Per-route policies, OAuth token validation |
| Proxy | Full body buffer, WebSocket upgrade | Streaming, timeouts, redirect/cookie rewrite, X-Forwarded-Prefix |
| Reliability | Backoff restart, health check (tunnel-level) | Circuit breaker, rate limit, per-route health, graceful shutdown |
| Security | Basic auth, IP allowlist (CF), expiry | SSRF protection, host validation, sensitive logging |
| Showcase | None | Full SPA with hero, grid, live health |
| Dashboard UI | Table/Cards/Map, modal forms | Showcase tab, per-route config, preview |
| Tests | 29 unit tests | Integration: routing, auth, streaming, WS, migration |