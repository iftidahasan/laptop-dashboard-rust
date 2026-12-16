# Portal Multi-App Showcase & Path Routing — Construction Plan

## Objective

Transform Portal into a **multi-app gateway** with:
1. **Single tunnel → multiple apps** via path prefixes (`/erp/...`, `/project/...`)
2. **Root `/` showcase page** — modern futuristic app gallery listing all exposed apps
3. **Load balancer style** routing with health checks, retries, circuit breakers
4. **Futuristic UI** — animated cards, live status, one-click access

---

## Architecture

```
┌─────────────────────────────────────────────────────────────────────┐
│                        INTERNET                                     │
└─────────────────────────────────────────────────────────────────────┘
                                 │
                                 ▼
┌─────────────────────────────────────────────────────────────────────┐
│  ngrok / Cloudflare / etc. (single public URL)                     │
│  https://unmoralistic-pedro-nonorthographical.ngrok-free.dev       │
└─────────────────────────────────────────────────────────────────────┘
                                 │
                                 ▼
┌─────────────────────────────────────────────────────────────────────┐
│  Portal Ingress Proxy (127.0.0.1:INGRESS_PORT)                     │
│  ┌─────────────────────────────────────────────────────────────┐   │
│  │  Request Router (longest-prefix match)                       │   │
│  │  /                    → Showcase Handler (static SPA)        │   │
│  │  /erp/...             → localhost:5000 (strip /erp)          │   │
│  │  /project/...         → localhost:8080 (strip /project)      │   │
│  │  /api/...             → localhost:3001 (strip /api)          │   │
│  │  /health              → Proxy Health Check                   │   │
│  └─────────────────────────────────────────────────────────────┘   │
│  ┌─────────────────────────────────────────────────────────────┐   │
│  │  Per-Route Middleware                                        │   │
│  │  • Auth (Basic/OAuth/IP) — applies to ALL routes             │   │
│  │  • Rate limiting (per IP, per route)                         │   │
│  │  • Circuit breaker (consecutive 5xx → open)                  │   │
│  │  • Request/response logging                                  │   │
│  └─────────────────────────────────────────────────────────────┘   │
└─────────────────────────────────────────────────────────────────────┘
```

---

## Data Model Extensions

### Tunnel → Route Mapping (already exists, enhance)

```rust
// Existing: PortalRoute { path_prefix, port, strip_prefix }
// Add: health_check_path, circuit_breaker, rate_limit, showcase_config
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortalRoute {
    path_prefix: String,          // "/erp", "/project"
    port: u16,                    // 5000, 8080
    strip_prefix: bool,           // true → forward "/login" not "/erp/login"
    health_check_path: Option<String>, // "/health" or "/api/health"
    circuit_breaker: Option<CircuitBreakerConfig>,
    rate_limit: Option<RateLimitConfig>,
    showcase: Option<ShowcaseEntry>,   // for root page
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShowcaseEntry {
    title: String,                // "ERP System"
    description: String,          // "Financial management suite"
    icon: Option<String>,         // emoji or lucide icon name
    category: String,             // "business", "devtools", "personal"
    sort_order: i32,              // display order
    show_health: bool,            // show live status badge
    external_url: Option<String>, // if not proxied (direct link)
}
```

### Showcase Config (per tunnel)

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShowcaseConfig {
    enabled: bool,
    title: String,                // "My App Suite"
    subtitle: String,             // "Internal tools & experiments"
    theme: ShowcaseTheme,         // "grid", "carousel", "list"
    hero: Option<HeroConfig>,     // optional hero section
    footer_links: Vec<FooterLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum ShowcaseTheme {
    Grid { columns: u8 },         // responsive grid
    Carousel,                     // horizontal scroll
    List,                         // vertical list
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HeroConfig {
    background: HeroBackground,   // gradient, image, animated
    title: String,
    subtitle: String,
    cta: Option<CTAButton>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum HeroBackground {
    Gradient { from: String, to: String, angle: u16 },
    Image { url: String, overlay_opacity: u8 },
    Animated { type: String },    // "particles", "mesh", "waves"
}
```

---

## Phase 1: Core Routing Engine (Backend)

### Step 1.1: Enhanced Route Matching
- **File**: `src/main.rs` (portal_resolve_route, portal_proxy_handler)
- **Changes**:
  - Longest-prefix match (already works)
  - Add `strip_prefix` logic: rewrite request path before forwarding
  - Add catch-all `/` → showcase handler
  - Preserve `Host`, `X-Forwarded-*` headers correctly

### Step 1.2: Showcase Handler
- **New**: `async fn showcase_handler(req, state) -> Response`
- Serves embedded SPA (HTML + JS + CSS) at `/`
- Injects tunnel's `ShowcaseConfig` + route `ShowcaseEntry` as JSON
- If no showcase config → 404 or redirect to first route

### Step 1.3: Per-Route Middleware Chain
- **New**: `RouteMiddleware` trait + implementations
- **Auth**: already exists (basic/oauth/ip) — apply before routing
- **RateLimit**: token bucket per (IP, route)
- **CircuitBreaker**: track 5xx, open after N failures, half-open probe
- **Retry**: configurable retries with backoff for idempotent methods

### Step 1.4: Health Checks & Upstream Selection
- Each route can have `health_check_path`
- Background task polls `/health` on each upstream
- Mark route `healthy`/`unhealthy` → used by showcase badges
- If all upstreams down → showcase shows "degraded" state

---

## Phase 2: Showcase Frontend (Embedded SPA)

### Step 2.1: Showcase HTML/CSS/JS (vendored in binary via `include_str!`)
- Single HTML file served at `/`
- No build step — vanilla ES2020 + CSS custom properties
- Uses same design tokens as dashboard (`--accent`, `--bg`, etc.)

### Step 2.2: Components
| Component | Description |
|-----------|-------------|
| **Hero** | Full-width animated background, title, subtitle, CTA |
| **AppGrid** | Responsive cards (CSS Grid), sortable, filterable |
| **AppCard** | Icon, title, description, live status badge, "Open" button |
| **StatusBadge** | 🟢 Healthy / 🟡 Degraded / 🔴 Down (WebSocket live) |
| **CategoryFilter** | Pills: All / Business / DevTools / Personal |
| **Search** | Fuzzy filter by title/description |
| **Footer** | Links, version, "Powered by Portal" |

### Step 2.3: Futuristic Visual Polish
- **Hero backgrounds**: CSS animated gradients, canvas particles, or WebGL mesh
- **Card hover**: 3D tilt (transform: perspective + rotateX/Y), glow
- **Staggered entrance**: intersection observer + CSS animations
- **Live status**: WebSocket connection to `/ws` for real-time health
- **Reduced motion**: respects `prefers-reduced-motion`
- **Dark/Light**: inherits dashboard theme tokens

### Step 2.4: Data Injection
```html
<script id="showcase-data" type="application/json">
{
  "config": { "title": "...", "theme": "grid", ... },
  "apps": [
    { "path": "/erp", "title": "ERP", "icon": "📊", "category": "business", "health": "healthy" },
    { "path": "/project", "title": "Project", "icon": "🚀", "category": "devtools", "health": "degraded" }
  ]
}
</script>
```

---

## Phase 3: Dashboard UI for Configuration

### Step 3.1: Enhanced Tunnel Modal
- **Showcase tab** in create/edit modal
- Toggle: "Enable showcase landing page"
- Form fields: title, subtitle, theme selector, hero config
- Per-route: "Add to showcase" checkbox + showcase fields (icon, description, category, sort_order)

### Step 3.2: Route Management
- Drag-and-drop reorder routes
- Per-route: health check path, circuit breaker settings, rate limit
- Visual indicator: which routes appear in showcase

### Step 3.3: Preview Button
- "Preview Showcase" → opens modal with iframe of `/` endpoint

---

## Phase 4: Advanced Features

### Step 4.1: Load Balancing (Multiple Upstreams per Route)
- Route can have multiple `upstreams: [{port, weight, health_check}]`
- Round-robin / least-connections / IP-hash
- Health-aware: skip unhealthy upstreams

### Step 4.2: WebSocket Proxy Support
- Upgrade `/erp/ws` → upstream WebSocket
- Required for apps with live features (Terminal, chat, etc.)

### Step 4.3: Custom Error Pages
- Per-tunnel error pages (502, 503, 504) with showcase branding
- Friendly "App starting..." page with auto-refresh

### Step 4.4: Analytics / Observability
- Request counting per route
- Latency histograms (p50, p95, p99)
- Export to dashboard charts

---

## API Extensions

```
# Showcase config
GET    /api/portal/tunnels/:id/showcase
PATCH  /api/portal/tunnels/:id/showcase

# Route showcase config
PATCH  /api/portal/tunnels/:id/routes/:index/showcase

# Showcase data (for embedded SPA)
GET    /api/portal/tunnels/:id/showcase/data

# Route health
GET    /api/portal/tunnels/:id/routes/:index/health
```

---

## Migration Path

| Current | Target |
|---------|--------|
| Single `local_port` per tunnel | `local_port` becomes default route (`/`) |
| `routes[]` optional | `routes[]` required (at least one) |
| No showcase | `showcase.enabled` default false |
| Auth per tunnel | Auth per tunnel (applies to all routes) |

**Backward compat**: On load, if tunnel has no `routes` but has `local_port`, auto-create route `{ path_prefix: "/", port: local_port, strip_prefix: false, showcase: {...} }`.

---

## Implementation Order

```
1. Backend routing enhancements (Steps 1.1–1.4)
   ↓
2. Embedded showcase SPA (Steps 2.1–2.4)
   ↓
3. Dashboard config UI (Steps 3.1–3.3)
   ↓
4. Advanced features (Steps 4.1–4.4) — parallelizable
```

---

## Verification Checklist

- [ ] Single tunnel serves multiple apps via path prefixes
- [ ] Root `/` shows showcase page with all configured apps
- [ ] Showcase cards show live health status (WebSocket)
- [ ] Click card → navigates to app (proxied path)
- [ ] Auth applies to all routes including showcase
- [ ] Circuit breaker trips on upstream failures
- [ ] Rate limiting works per IP per route
- [ ] Mobile responsive (≤430px no horizontal scroll)
- [ ] Theme inherits dashboard tokens (dark/light/high-contrast)
- [ ] Reduced motion respected
- [ ] Backward compatible with existing tunnels
- [ ] All tests pass, clippy clean

---

## Future Ideas (Not in Scope)

- **Multi-tunnel showcase**: aggregate apps across tunnels
- **SSO integration**: OIDC/SAML for showcase + apps
- **Deployment preview**: temporary showcase for PRs
- **App marketplace**: discover/install from registry
- **Custom domains per route**: `erp.mydomain.com` → `/erp`