# PORTAL_MULTI_APP_ARCHITECTURE.md

## Technical Architecture — Portal Multi-App Gateway

> Version: 1.0
> Status: Design Phase
> Depends on: PORTAL_MULTI_APP_AUDIT.md

---

## 1. High-Level Architecture

```
┌─────────────────────────────────────────────────────────────────────────────────┐
│                              EXTERNAL CLIENTS                                    │
│  (browsers, mobile apps, CLI tools, webhooks)                                   │
└─────────────────────────────────────────────────────────────────────────────────┘
                                        │
                                        ▼ HTTPS/WSS
┌─────────────────────────────────────────────────────────────────────────────────┐
│                           TUNNEL PROVIDERS                                       │
│  ngrok  │  Cloudflare Quick Tunnel  │  localhost.run  │  bore                   │
│  (native auth, inspector)       (CF-Connecting-IP)    (SSH tunnel)      (TCP)   │
└─────────────────────────────────────────────────────────────────────────────────┘
                                        │
                                        ▼ HTTP/WS (127.0.0.1:INGRESS_PORT)
┌─────────────────────────────────────────────────────────────────────────────────┐
│                        PORTAL INGRESS PROXY (axum)                               │
│  ┌─────────────────────────────────────────────────────────────────────────┐    │
│  │  Middleware Chain (per-request, ordered)                                │    │
│  │  1. Expiry Check              → 410 GONE                                │    │
│  │  2. Rate Limiter              → 429 Too Many Requests (per IP/route)    │    │
│  │  3. Authentication            → 401/403 (Basic/OAuth/IP)                │    │
│  │  4. Host Validation           → 400 Bad Request (allowlist)             │    │
│  │  5. SSRF Protection           → 403 Forbidden (private ranges)          │    │
│  │  6. Request Size Limit        → 413 Payload Too Large (per route)       │    │
│  │  7. Circuit Breaker Check     → 503 Service Unavailable (open state)    │    │
│  └─────────────────────────────────────────────────────────────────────────┘    │
│  ┌─────────────────────────────────────────────────────────────────────────┐    │
│  │  Route Resolution                                                      │    │
│  │  • Longest-prefix match (deterministic)                                │    │
│  │  • Reserved paths: /health, /ws, /api/portal/* → internal handlers     │    │
│  │  • Default route (path="/") → Showcase SPA or fallback upstream        │    │
│  │  • Path normalization: strip_prefix, X-Forwarded-Prefix                │    │
│  └─────────────────────────────────────────────────────────────────────────┘    │
│  ┌─────────────────────────────────────────────────────────────────────────┐    │
│  │  Upstream Forwarding                                                   │    │
│  │  • Streaming request body (no full buffering)                          │    │
│  │  • Configurable timeouts (connect, request, idle)                      │    │
│  │  • Header forwarding with sanitization                                 │    │
│  │  • Redirect rewriting (Location header)                                │    │
│  │  • Cookie rewriting (domain, path, secure)                             │    │
│  │  • WebSocket upgrade with subprotocol support                          │    │
│  │  • Response streaming (no buffering)                                   │    │
│  └─────────────────────────────────────────────────────────────────────────┘    │
│  ┌─────────────────────────────────────────────────────────────────────────┐    │
│  │  Observability                                                         │    │
│  │  • Per-route metrics (requests, errors, latency p50/p95/p99)           │    │
│  │  • Access logging (structured, no secrets)                             │    │
│  │  • Health check results                                                │    │
│  └─────────────────────────────────────────────────────────────────────────┘    │
└─────────────────────────────────────────────────────────────────────────────────┘
                                        │
                    ┌───────────────────┼───────────────────┐
                    ▼                   ▼                   ▼
            ┌─────────────┐     ┌─────────────┐     ┌─────────────┐
            │ App: ERP    │     │ App: Proj   │     │ App: API    │
            │ :5000       │     │ :8080       │     │ :3001       │
            └─────────────┘     └─────────────┘     └─────────────┘
```

---

## 2. Data Model Extensions

### 2.1 Core Structures (Extended)

```rust
// src/main.rs — NEW FIELDS MARKED WITH //

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct PortalRoute {
    path_prefix: String,              // "/erp", "/project", "/" (default)
    port: u16,                        // upstream port
    #[serde(default)]
    strip_prefix: bool,               // true → forward "/login" not "/erp/login"

    // NEW: Health & reliability
    #[serde(default)]
    health_check_path: Option<String>,        // "/health", "/api/health"
    #[serde(default)]
    health_check_interval_secs: Option<u64>,  // default 30
    #[serde(default)]
    health_check_timeout_secs: Option<u64>,   // default 5
    #[serde(default)]
    health_check_threshold: Option<u32>,      // consecutive failures → unhealthy

    // NEW: Circuit breaker
    #[serde(default)]
    circuit_breaker: Option<CircuitBreakerConfig>,

    // NEW: Rate limiting
    #[serde(default)]
    rate_limit: Option<RateLimitConfig>,

    // NEW: Request/response limits
    #[serde(default)]
    max_request_body_mb: Option<u32>,         // default 64, per-route override
    #[serde(default)]
    request_timeout_secs: Option<u64>,        // default 30
    #[serde(default)]
    connect_timeout_secs: Option<u64>,        // default 5
    #[serde(default)]
    idle_timeout_secs: Option<u64>,           // default 60

    // NEW: Showcase
    #[serde(default)]
    showcase: Option<ShowcaseEntry>,

    // NEW: Upstream selection (future: multiple upstreams)
    #[serde(default)]
    upstreams: Option<Vec<UpstreamConfig>>,   // [ {port, weight, health_check_path} ]
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CircuitBreakerConfig {
    #[serde(default = "default_cb_threshold")]
    failure_threshold: u32,         // 5xx count to open
    #[serde(default = "default_cb_success_threshold")]
    success_threshold: u32,         // 2xx count to close from half-open
    #[serde(default = "default_cb_timeout_secs")]
    timeout_secs: u64,              // time in open state before half-open
    #[serde(default)]
    half_open_requests: Option<u32>, // max concurrent in half-open
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct RateLimitConfig {
    #[serde(default = "default_rl_requests")]
    requests: u32,                  // max requests
    #[serde(default = "default_rl_window_secs")]
    window_secs: u64,               // time window
    #[serde(default = "default_rl_by")]
    by: RateLimitKey,               // "ip" | "ip_route" | "header:x-api-key"
    #[serde(default)]
    header_name: Option<String>,    // when by="header"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RateLimitKey {
    Ip,
    IpRoute,
    Header,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShowcaseEntry {
    title: String,                  // "ERP System"
    description: String,            // "Financial management suite"
    icon: Option<String>,           // emoji or lucide name: "database", "code", "server"
    category: String,               // "business" | "devtools" | "personal" | custom
    sort_order: i32,                // display order
    show_health: bool,              // show live status badge
    external_url: Option<String>,   // if not proxied (direct link)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UpstreamConfig {
    port: u16,
    weight: u32,                    // for load balancing
    health_check_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ShowcaseConfig {
    enabled: bool,
    title: String,                  // "My App Suite"
    subtitle: String,               // "Internal tools & experiments"
    theme: ShowcaseTheme,           // Grid | Carousel | List
    hero: Option<HeroConfig>,
    footer_links: Vec<FooterLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ShowcaseTheme {
    Grid { columns: u8 },           // responsive: 1/2/3/4 columns
    Carousel,                       // horizontal scroll
    List,                           // vertical list
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HeroConfig {
    background: HeroBackground,
    title: String,
    subtitle: String,
    cta: Option<CTAButton>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum HeroBackground {
    Gradient { from: String, to: String, angle: u16 },
    Image { url: String, overlay_opacity: u8 },
    Animated { variant: String },   // "particles" | "mesh" | "waves" | "grid"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CTAButton {
    text: String,
    url: String,                    // relative or absolute
    variant: String,                // "primary" | "outline" | "ghost"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FooterLink {
    text: String,
    url: String,
    external: bool,
}
```

### 2.2 Tunnel Extensions

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortalTunnel {
    // ... existing fields ...

    // NEW: Showcase configuration
    #[serde(default)]
    showcase: ShowcaseConfig,

    // NEW: Version for migration
    #[serde(default)]
    schema_version: u32,            // current: 2

    // DEPRECATED: local_port kept for backward compat, routes[0] is source of truth
    local_port: u16,
}
```

### 2.3 Proxy Context (Extended)

```rust
struct PortalProxyCtx {
    tunnel_id: String,
    provider: String,
    local_port: u16,                 // deprecated fallback
    scheme: String,
    auth_type: String,
    auth_config: serde_json::Value,
    expires_at: Option<u64>,
    routes: Vec<PortalRoute>,        // all routes including default
    shared: Arc<PortalProxyShared>,

    // NEW: Reserved paths that bypass routing
    reserved_paths: ReservedPaths,
}

struct ReservedPaths {
    health: String,           // "/health"
    websocket: String,        // "/ws"
    api_portal: String,       // "/api/portal"
    showcase_data: String,    // "/_portal/showcase-data" (internal)
}
```

### 2.4 Shared State (Extended)

```rust
struct PortalProxyShared {
    client: HttpClient<HttpConnector, Full<Bytes>>,
    metrics: StdMutex<HashMap<String, PortalProxyMetrics>>,

    // NEW: Circuit breaker state (per tunnel + route)
    circuit_breakers: StdMutex<HashMap<String, CircuitBreakerState>>,

    // NEW: Rate limit buckets (per tunnel + route + key)
    rate_limiters: StdMutex<HashMap<String, RateLimitBucket>>,

    // NEW: Health check state (per tunnel + route)
    health_checks: StdMutex<HashMap<String, HealthCheckState>>,
}

struct CircuitBreakerState {
    state: CircuitBreakerStateEnum,  // Closed | Open | HalfOpen
    failure_count: u32,
    success_count: u32,
    last_failure: Option<Instant>,
    opened_at: Option<Instant>,
    generation: u64,                 // for config change detection
}

struct RateLimitBucket {
    tokens: f64,
    last_refill: Instant,
    // token bucket algorithm
}

struct HealthCheckState {
    healthy: bool,
    consecutive_failures: u32,
    consecutive_successes: u32,
    last_check: Option<Instant>,
    last_latency_ms: Option<u64>,
    last_error: Option<String>,
    generation: u64,
}
```

---

## 3. Routing Design

### 3.1 Resolution Algorithm

```rust
fn portal_resolve_route(
    ctx: &PortalProxyCtx,
    path: &str,
    query: Option<&str>,
) -> RouteResolution {
    // 1. Reserved paths (exact match, highest priority)
    if path == ctx.reserved_paths.health {
        return RouteResolution::Internal(InternalRoute::Health);
    }
    if path.starts_with(&ctx.reserved_paths.websocket) {
        return RouteResolution::Internal(InternalRoute::WebSocket);
    }
    if path.starts_with(&ctx.reserved_paths.api_portal) {
        return RouteResolution::Internal(InternalRoute::ApiPortal);
    }
    if path == ctx.reserved_paths.showcase_data {
        return RouteResolution::Internal(InternalRoute::ShowcaseData);
    }

    // 2. Longest-prefix match on user routes
    let matched = ctx.routes.iter()
        .filter(|r| portal_route_boundary_match(path, &r.path_prefix))
        .max_by_key(|r| r.path_prefix.len());

    match matched {
        Some(route) => {
            let rewritten = if route.strip_prefix && route.path_prefix != "/" {
                let rest = &path[route.path_prefix.len()..];
                if rest.is_empty() || !rest.starts_with('/') {
                    format!("/{rest}")
                } else {
                    rest.to_string()
                }
            } else {
                path.to_string()
            };
            let full = match query {
                Some(q) if !q.is_empty() => format!("{rewritten}?{q}"),
                _ => rewritten,
            };
            RouteResolution::Upstream {
                port: route.port,
                path: full,
                route: route.clone(),
            }
        }
        None => {
            // 3. Fallback: explicit default route (path="/") or 404
            let default_route = ctx.routes.iter().find(|r| r.path_prefix == "/");
            if let Some(route) = default_route {
                // same logic as matched
            } else {
                RouteResolution::NotFound
            }
        }
    }
}
```

### 3.2 Reserved Paths

| Path | Purpose | Handler |
|------|---------|---------|
| `/health` | Proxy health check | Returns 200 + JSON `{status: "ok", tunnel: "id"}` |
| `/ws` | WebSocket endpoint | Upgrades to tunnel's WebSocket (if any) |
| `/api/portal/*` | Portal REST API | Proxies to dashboard API (auth required) |
| `/_portal/showcase-data` | Showcase SPA data | Returns JSON for embedded showcase |

### 3.3 Route Precedence (Deterministic)

```
1. Exact reserved paths (/health, /_portal/*) — highest
2. Prefix reserved paths (/ws, /api/portal)
3. User routes — longest prefix wins
4. Default route (path="/") — if configured
5. 404 Not Found — lowest
```

### 3.4 Path Normalization & Security

```rust
fn normalize_path(path: &str) -> Result<String, PathError> {
    // 1. Decode percent-encoding ONCE
    let decoded = percent_decode(path).map_err(|_| PathError::InvalidEncoding)?;

    // 2. Reject path traversal attempts
    if decoded.contains("..") || decoded.contains("//") {
        return Err(PathError::TraversalAttempt);
    }

    // 3. Ensure absolute path
    if !decoded.starts_with('/') {
        return Err(PathError::RelativePath);
    }

    // 4. Normalize (remove duplicate slashes, resolve .)
    let normalized = decoded
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/");

    Ok(format!("/{normalized}"))
}
```

---

## 4. Security Architecture

### 4.1 Threat Model

| Threat | Mitigation |
|--------|------------|
| SSRF (internal port access) | Deny private ranges (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 127.0.0.0/8, 169.254.0.0/16, ::1, fe80::/10) |
| Host header injection | Validate `Host` against allowlist (tunnel public URL + localhost) |
| Path traversal | Normalize + reject `..`, `//`, encoded variants |
| Auth bypass | Tunnel-level auth enforced before routing; per-route auth additive |
| Rate limiting bypass | Per-(IP, route) token bucket; memory-bounded |
| Circuit breaker abuse | Configurable thresholds; half-open limits |
| Sensitive data in logs | Redact Authorization, Cookie, X-API-Key, Set-Cookie headers |
| Upstream redirect to external | Rewrite Location headers to public tunnel URL |
| Cookie leakage | Rewrite Set-Cookie domain/path/secure |

### 4.2 Trusted Proxy Handling

```rust
fn extract_client_ip(headers: &HeaderMap, trusted_proxies: &[IpNet]) -> Option<IpAddr> {
    // Priority: CF-Connecting-IP (Cloudflare) > X-Forwarded-For (first) > X-Real-IP > peer
    if let Some(cf_ip) = headers.get("cf-connecting-ip").and_then(|v| v.to_str().ok()) {
        if let Ok(ip) = cf_ip.parse() { return Some(ip); }
    }
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        let first = xff.split(',').next().unwrap_or("").trim();
        if let Ok(ip) = first.parse() {
            // Verify proxy is trusted
            if trusted_proxies.iter().any(|net| net.contains(ip)) {
                return Some(ip);
            }
        }
    }
    // ... fallbacks
}
```

### 4.3 Authentication Policies

| Level | Scope | Enforcement |
|-------|-------|-------------|
| Tunnel | All routes | Required (except `none`) |
| Route | Specific routes | Additive (AND with tunnel) |
| Showcase | Root `/` | Same as tunnel (configurable) |

**Policy resolution:**
```
if tunnel.auth_type != "none" → enforce tunnel auth
if route.auth_config exists → enforce route auth (AND)
```

---

## 5. Reliability Architecture

### 5.1 Timeouts (Configurable per Route)

| Timeout | Default | Scope |
|---------|---------|-------|
| Connect | 5s | TCP handshake |
| Request | 30s | Full request/response |
| Idle | 60s | Keep-alive |
| Upgrade | 10s | WebSocket handshake |

### 5.2 Circuit Breaker (Per Route)

```
CLOSED (normal) → failures ≥ threshold → OPEN
OPEN → timeout_secs elapsed → HALF_OPEN
HALF_OPEN → successes ≥ success_threshold → CLOSED
HALF_OPEN → any failure → OPEN (reset timeout)
```

**State stored in `PortalProxyShared.circuit_breakers`** with generation tracking for config changes.

### 5.3 Bounded Retries

```rust
fn should_retry(method: &Method, status: StatusCode, attempt: u32, max: u32) -> bool {
    attempt < max
        && method.is_idempotent()  // GET, HEAD, OPTIONS, PUT, DELETE
        && matches!(status, 502 | 503 | 504 | 429)
}
```

- Exponential backoff: 100ms, 200ms, 400ms, 800ms, 1.6s (max 5 attempts)
- Jitter: ±25%
- Only for idempotent methods

### 5.4 Health Checks (Per Route)

```rust
struct HealthCheckConfig {
    path: String,                    // "/health"
    interval_secs: u64,              // 30
    timeout_secs: u64,               // 5
    healthy_threshold: u32,          // 2 consecutive 2xx
    unhealthy_threshold: u32,        // 3 consecutive non-2xx
    expected_codes: Vec<u16>,        // [200, 201, 204] (default 2xx)
}
```

- Runs in background task per tunnel
- Updates `HealthCheckState` in shared memory
- Results exposed via `/health` reserved path and WebSocket broadcast
- Showcase cards subscribe to health updates

### 5.5 Graceful Shutdown

```rust
async fn graceful_shutdown(signal: Signal) {
    // 1. Stop accepting new connections
    // 2. Wait for in-flight requests (max 30s)
    // 3. Abort background tasks (supervisor, health checks, stats)
    // 4. Teardown provider processes (SIGTERM → wait 3s → SIGKILL)
    // 5. Close DB connections
    // 6. Flush metrics
}
```

---

## 6. Showcase SPA Architecture

### 6.1 Embedded Delivery

```rust
// Served at tunnel's root "/" via showcase_handler
async fn showcase_handler(
    State(ctx): State<Arc<PortalProxyCtx>>,
    req: Request,
) -> Response {
    if !ctx.showcase.enabled {
        return redirect_to_first_route();
    }

    // Inject showcase config + route showcase entries as inline JSON
    let html = include_str!("../../static/showcase.html");
    let data = ShowcaseData {
        config: ctx.showcase,
        apps: ctx.routes.iter()
            .filter_map(|r| r.showcase.as_ref())
            .cloned()
            .collect(),
    };
    let injected = html.replace(
        "<script id=\"showcase-data\"",
        &format!("<script id=\"showcase-data\" type=\"application/json\">{}</script>", 
                 serde_json::to_string(&data).unwrap())
    );

    Response::builder()
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(injected.into())
}
```

### 6.2 Showcase SPA (Vanilla ES2020, No Build)

**File:** `static/showcase.html` (embedded via `include_str!`)

**Components:**
- `Hero` — animated background, title, subtitle, CTA
- `AppGrid` — CSS Grid, responsive columns
- `AppCard` — icon, title, description, live health badge, Open button
- `CategoryFilter` — pill buttons (All + categories from apps)
- `Search` — fuzzy filter (title, description, category)
- `StatusBadge` — 🟢/🟡/🔴 with WebSocket live updates
- `EmptyState` — no apps, loading, degraded, offline

**WebSocket Integration:**
```javascript
// Connect to existing dashboard WS
const ws = new WebSocket(`${location.protocol.replace('http','ws')}//${location.host}/ws`);
ws.onmessage = (e) => {
  const msg = JSON.parse(e.data);
  if (msg.type === 'Tunnels') {
    updateHealthBadges(msg.data);
  }
};
```

**Theme:** Inherits dashboard CSS custom properties (`--accent`, `--bg`, `--radius`, etc.)

**Responsive:** Mobile-first, ≤430px single column, touch targets ≥44px

**Accessibility:** Semantic HTML, ARIA labels, keyboard navigation, focus visible, prefers-reduced-motion

---

## 7. Dashboard Configuration UX

### 7.1 Modal Structure (Extended)

```
┌─────────────────────────────────────────────────────────────┐
│ New Tunnel / Edit Tunnel                                    │
├─────────────────────────────────────────────────────────────┤
│ [Basic] [Routes] [Auth] [Showcase] [Advanced] ← tabs        │
├─────────────────────────────────────────────────────────────┤
│ Showcase tab:                                               │
│   ☑ Enable showcase landing page                            │
│   Title: [________________]  Subtitle: [________________]   │
│   Theme: [Grid ▼]  Columns: [3 ▼]                           │
│   Hero: [Gradient ▼]  ...hero config fields...              │
│   Footer links: [+ Add]                                     │
├─────────────────────────────────────────────────────────────┤
│ Routes tab:                                                 │
│   [+ Add Route]                                             │
│   ┌─────────────────────────────────────────────────────┐  │
│   │ Path: [/erp___] Port: [5000] Strip: [☑]            │  │
│   │ Health: [/health] Interval: [30s]                   │  │
│   │ Circuit: [☑] Threshold: [5] Timeout: [60s]          │  │
│   │ Rate Limit: [☑] 100 req / 60s per IP                │  │
│   │ Showcase: [☑] Title: [ERP] Icon: [database] Cat: [b]│  │
│   │ [⋮] [🗑]                                              │  │
│   └─────────────────────────────────────────────────────┘  │
│   (drag to reorder)                                        │
├─────────────────────────────────────────────────────────────┤
│ Preview button → opens modal with iframe of /               │
└─────────────────────────────────────────────────────────────┘
```

### 7.2 API Extensions

```
GET    /api/portal/tunnels/:id/showcase
PATCH  /api/portal/tunnels/:id/showcase
PATCH  /api/portal/tunnels/:id/routes/:index
PATCH  /api/portal/tunnels/:id/routes/:index/showcase
POST   /api/portal/tunnels/:id/routes/reorder
GET    /api/portal/tunnels/:id/routes/:index/health
GET    /api/portal/tunnels/:id/preview   # iframe-ready HTML
```

---

## 8. Migration Strategy

### 8.1 Schema Versioning

```rust
const CURRENT_SCHEMA_VERSION: u32 = 2;

fn migrate_tunnel(tunnel: &mut PortalTunnel) {
    match tunnel.schema_version {
        0 | 1 => {
            // v1 → v2: routes restructuring
            if tunnel.routes.is_empty() && tunnel.local_port > 0 {
                tunnel.routes = vec![PortalRoute {
                    path_prefix: "/".into(),
                    port: tunnel.local_port,
                    strip_prefix: false,
                    health_check_path: Some("/health".into()),
                    health_check_interval_secs: Some(30),
                    health_check_timeout_secs: Some(5),
                    health_check_threshold: Some(3),
                    circuit_breaker: None,
                    rate_limit: None,
                    max_request_body_mb: Some(64),
                    request_timeout_secs: Some(30),
                    connect_timeout_secs: Some(5),
                    idle_timeout_secs: Some(60),
                    showcase: Some(ShowcaseEntry {
                        title: tunnel.name.clone(),
                        description: format!("Service on port {}", tunnel.local_port),
                        icon: Some("server".into()),
                        category: "uncategorized".into(),
                        sort_order: 0,
                        show_health: true,
                        external_url: None,
                    }),
                    upstreams: None,
                }];
            }
            tunnel.schema_version = 2;
        }
        2 => {} // current
        _ => warn!("Unknown schema version {}", tunnel.schema_version),
    }
}
```

### 8.2 Migration Execution

- Runs at startup in `portal_store` initialization
- Logs each migrated tunnel
- Never discards unknown fields (serde `#[serde(flatten)]` or skip unknown)
- Rollback: DB backup before migration (`.bak` file)

### 8.3 Backward Compatibility

| Old Field | New Source | Handling |
|-----------|------------|----------|
| `local_port` | `routes[0].port` (path="/") | Read from route, write to both |
| `routes` empty | Auto-create default route | On load |
| No showcase | `showcase.enabled = false` | Default |
| No health check | Default `/health`, 30s interval | Default |
| No circuit breaker | Disabled | Default |

---

## 9. Dependencies

### 9.1 Current (Keep)

```toml
axum = { version = "0.8", features = ["ws", "json"] }
tokio = { version = "1.54", features = ["full"] }
hyper = { version = "1.13", features = ["client", "http1"] }
hyper-util = { version = "0.1", features = ["client", "client-legacy", "http1", "tokio"] }
http-body-util = "0.1"
rusqlite = "0.44"
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
uuid = { version = "1.29", features = ["v4", "serde"] }
anyhow = "1.0"
portable-pty = "0.9"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
```

### 9.2 New (Minimal)

```toml
# For circuit breaker / rate limiting / token bucket
# Implement in std — no new deps needed

# For percent-decoding in path normalization
percent-encoding = "2.3"  # lightweight, widely used

# For glob pattern matching in health check paths (optional)
glob = "0.3"  # if needed for wildcard health paths
```

**No heavy deps:** No `tower-governor`, `governor`, `async-circuit-breaker` — implement in std.

---

## 10. Risks & Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|------------|--------|------------|
| Breaking existing tunnels | Medium | High | Migration with defaults, extensive tests |
| Streaming regression | Medium | High | Add streaming tests, feature flag |
| Redirect/cookie rewrite bugs | Medium | Medium | Test with OAuth flows, session cookies |
| Memory leak in rate limiters | Low | High | Bounded HashMap, periodic cleanup |
| Circuit breaker false positives | Medium | Medium | Configurable thresholds, health check separation |
| Showcase SPA bloat | Low | Medium | Size budget, no frameworks, tree-shakeable |
| Migration data loss | Low | Critical | Backup before migrate, dry-run mode |
| SSRF bypass | Low | Critical | Deny private ranges at proxy entry |

---

## 11. Acceptance Criteria (Architecture)

- [ ] Single tunnel serves multiple apps via path prefixes
- [ ] Root `/` serves showcase SPA when enabled
- [ ] Longest-prefix match with reserved path protection
- [ ] Strip prefix + `X-Forwarded-Prefix` header
- [ ] Streaming request/response (no 64MB buffer)
- [ ] Configurable timeouts (connect, request, idle)
- [ ] Redirect rewriting (Location header)
- [ ] Cookie rewriting (domain, path, secure)
- [ ] WebSocket upgrade with subprotocol support
- [ ] Per-route circuit breaker (closed/open/half-open)
- [ ] Per-route rate limiting (token bucket, bounded)
- [ ] Per-route health checks (configurable interval/threshold)
- [ ] SSRF protection (private range deny)
- [ ] Host header validation
- [ ] Path traversal protection
- [ ] Sensitive header redaction in logs
- [ ] Graceful shutdown (30s drain)
- [ ] Migration preserves all existing tunnels
- [ ] Backward compatible with v1 config
- [ ] Showcase SPA: hero, grid, live health, search, filter
- [ ] Dashboard: showcase tab, route config, preview
- [ ] All new code covered by tests
- [ ] Clippy clean, fmt clean