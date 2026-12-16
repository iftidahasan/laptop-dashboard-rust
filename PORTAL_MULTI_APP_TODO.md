# PORTAL_MULTI_APP_TODO.md

## Execution Checklist — Portal Multi-App Gateway

> Source: PORTAL_MULTI_APP_IMPLEMENTATION_PLAN.md
> Format: Phase → PR → Tasks with checkboxes
> Update: Check items as completed

---

## Phase 0: Foundation & Migration (PR #1)
**Branch:** `feat/portal-multiapp-migration` | **Model:** Opus

### Core Types
- [ ] Add `schema_version: u32` to `PortalTunnel` (default 2)
- [ ] Extend `PortalRoute` with new optional fields:
  - [ ] `health_check_path: Option<String>`
  - [ ] `health_check_interval_secs: Option<u64>`
  - [ ] `health_check_timeout_secs: Option<u64>`
  - [ ] `health_check_threshold: Option<u32>`
  - [ ] `circuit_breaker: Option<CircuitBreakerConfig>`
  - [ ] `rate_limit: Option<RateLimitConfig>`
  - [ ] `max_request_body_mb: Option<u32>`
  - [ ] `request_timeout_secs: Option<u64>`
  - [ ] `connect_timeout_secs: Option<u64>`
  - [ ] `idle_timeout_secs: Option<u64>`
  - [ ] `showcase: Option<ShowcaseEntry>`
  - [ ] `upstreams: Option<Vec<UpstreamConfig>>`
- [ ] Define new types:
  - [ ] `CircuitBreakerConfig`
  - [ ] `RateLimitConfig` + `RateLimitKey`
  - [ ] `ShowcaseConfig` + `ShowcaseTheme` + `HeroConfig` + `CTAButton` + `FooterLink`
  - [ ] `ShowcaseEntry`
  - [ ] `UpstreamConfig`
- [ ] Add `showcase: ShowcaseConfig` to `PortalTunnel`
- [ ] Update `PortalTunnelInput` for new route fields

### Migration Logic
- [ ] Implement `migrate_tunnel_v1_to_v2()` in tunnel load path
- [ ] Default route creation: `routes.is_empty() && local_port > 0` → `path="/"` route
- [ ] Update `portal_build_tunnel` with new field defaults
- [ ] Update `portal_config_sig` to include new fields
- [ ] Add migration tests: legacy → v2, preserves all fields, idempotent

### Verification
- [ ] `cargo test portal_migration`
- [ ] `cargo test portal_validation`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo fmt --check`

---

## Phase 1: Routing Core (PR #2)
**Branch:** `feat/portal-multiapp-routing` | **Model:** Default

### Resolution Engine
- [ ] Define `RouteResolution` enum: `Upstream`, `Internal`, `NotFound`
- [ ] Define `InternalRoute` enum: `Health`, `WebSocket`, `ApiPortal`, `ShowcaseData`
- [ ] Add reserved path constants to `PortalProxyCtx`
- [ ] Rewrite `portal_resolve_route` with precedence:
  1. Reserved exact (`/health`, `/_portal/*`)
  2. Reserved prefix (`/ws`, `/api/portal`)
  3. User routes (longest-prefix)
  4. Default route (`path="/"`)
  5. NotFound
- [ ] Add `normalize_path`: percent-decode once, reject traversal, ensure absolute
- [ ] Add `strip_prefix` → `X-Forwarded-Prefix` header
- [ ] Add internal handlers:
  - [ ] `/health` → 200 JSON
  - [ ] `/_portal/showcase-data` → showcase JSON
- [ ] Update `portal_proxy_handler` to use new resolution

### Tests
- [ ] Reserved paths bypass routing
- [ ] Longest-prefix match
- [ ] Strip prefix + X-Forwarded-Prefix
- [ ] Traversal rejected
- [ ] Query string preserved
- [ ] Default route fallback
- [ ] All existing routing tests pass

### Verification
- [ ] `cargo test portal_route_matching`
- [ ] `cargo test portal_resolve_route`

---

## Phase 2: Proxy Enhancements — Streaming & Timeouts (PR #3)
**Branch:** `feat/portal-multiapp-proxy-streaming` | **Model:** Opus

### Streaming Body
- [ ] Replace `to_bytes(body, 64MB)` with streaming `Body` forwarding
- [ ] Use `http_body_util::BodyExt` for streaming request to upstream
- [ ] Stream response body back to client (no buffering)

### Timeouts
- [ ] Add `connect_timeout`, `request_timeout`, `idle_timeout` from route config
- [ ] Apply timeouts via `hyper_util::client::legacy::connect::HttpConnector` config

### Header Rewriting
- [ ] Redirect rewriting: `Location` header → public tunnel URL
- [ ] Cookie rewriting: `Set-Cookie` domain/path/secure
- [ ] Add `X-Forwarded-Prefix` header with matched route prefix

### Security
- [ ] SSRF protection: deny private ranges (10/8, 172.16/12, 192.168/16, 127/8, 169.254/16, ::1, fe80::/10)
- [ ] Host header validation: allow only tunnel public URL host + localhost
- [ ] Sensitive header redaction in logs (Authorization, Cookie, Set-Cookie, X-API-Key)

### Verification
- [ ] SSE / chunked responses stream
- [ ] 100MB+ upload works
- [ ] OAuth redirect rewritten
- [ ] Session cookies rewritten
- [ ] SSRF blocked (403)
- [ ] Host injection blocked (400)
- [ ] Logs contain no secrets
- [ ] All existing proxy tests pass

---

## Phase 3: Circuit Breaker & Rate Limiting (PR #4)
**Branch:** `feat/portal-multiapp-reliability` | **Model:** Default

### Circuit Breaker
- [ ] Add `CircuitBreakerState` to `PortalProxyShared`
- [ ] States: Closed, Open, HalfOpen
- [ ] Check before upstream call
- [ ] On 5xx: increment failures, open if ≥ threshold
- [ ] Half-open: allow N probes, success threshold to close
- [ ] Generation tracking: reset on config change

### Rate Limiting
- [ ] Add token bucket `RateLimitBucket` to `PortalProxyShared`
- [ ] Config: `requests`, `window_secs`, `by` (ip|ip_route|header)
- [ ] Key extraction: IP, IP+route, custom header
- [ ] Bounded HashMap cleanup (stale >1hr)
- [ ] Return 429 with `Retry-After` header

### Middleware Chain
- [ ] Order in `portal_proxy_handler`:
  1. Expiry → 410
  2. Rate Limit → 429
  3. Auth → 401/403
  4. Host Validation → 400
  5. SSRF → 403
  6. Circuit Breaker → 503
  7. Route Resolution
  8. Proxy

### Verification
- [ ] CB opens on 5xx threshold, returns 503
- [ ] Half-open probes, closes on success
- [ ] Rate limit 429 with Retry-After
- [ ] Key isolation (ip, ip_route, header)
- [ ] Memory bounded (cleanup)
- [ ] Middleware order correct

---

## Phase 4: Health Checks & WebSocket (PR #5)
**Branch:** `feat/portal-multiapp-health-ws` | **Model:** Default

### Health Checks
- [ ] Add `HealthCheckState` to `PortalProxyShared`
- [ ] Background task per tunnel: iterate routes with `health_check_path`
- [ ] Config: interval, timeout, healthy/unhealthy thresholds, expected codes
- [ ] Atomic generation-guarded updates
- [ ] Emit `health_changed` via broadcast channel

### WebSocket
- [ ] Support `Sec-WebSocket-Protocol` negotiation
- [ ] Forward subprotocol to upstream
- [ ] Ping/pong keepalive for proxied WS

### Verification
- [ ] Per-route health checks at interval
- [ ] Health states: healthy/unhealthy/checking
- [ ] Broadcast updates to dashboard
- [ ] Showcase cards receive live updates
- [ ] WS upgrade with subprotocol
- [ ] Proxied WS stays alive

---

## Phase 5: Showcase SPA (PR #6)
**Branch:** `feat/portal-multiapp-showcase-spa` | **Model:** Default

### Files to Create
- [ ] `static/showcase.html` (embedded via `include_str!`)

### SPA Components
- [ ] Hero: gradient/image/animated background, title, subtitle, CTA
- [ ] AppGrid: CSS Grid, responsive columns
- [ ] AppCard: icon, title, description, live health badge, Open button
- [ ] CategoryFilter: pills (All + dynamic categories)
- [ ] Search: fuzzy filter (title, description, category)
- [ ] States: Empty, Loading, Degraded, Offline
- [ ] Footer: links

### Technical
- [ ] Inline CSS using dashboard design tokens
- [ ] Vanilla ES2020, no frameworks
- [ ] WebSocket to `/ws` for live health
- [ ] `prefers-reduced-motion` respected
- [ ] Theme inherits dashboard tokens
- [ ] Mobile-first: ≤430px single column, 44px touch targets
- [ ] Accessibility: semantic HTML, ARIA, keyboard nav

### Backend
- [ ] `showcase_handler` at root `/` (injects JSON into HTML)
- [ ] `/_portal/showcase-data` internal endpoint

### Verification
- [ ] Root `/` serves showcase when enabled
- [ ] Hero renders with config
- [ ] App cards show live health badges
- [ ] Category filter works
- [ ] Search works
- [ ] Theme toggle works
- [ ] Reduced motion works
- [ ] Mobile ≤430px no horizontal scroll
- [ ] No console errors

---

## Phase 6: Dashboard Configuration UX (PR #7)
**Branch:** `feat/portal-multiapp-dashboard-ux` | **Model:** Default

### Modal Tabs
- [ ] Add "Showcase" tab to create/edit modal
- [ ] Showcase fields: enable, title, subtitle, theme selector, hero config
- [ ] Routes tab: per-route showcase fields (title, icon, category, sort_order, show_health)
- [ ] Drag-drop route reordering (updates sort_order)
- [ ] "Preview Showcase" button → iframe modal

### API Endpoints
- [ ] `GET/PATCH /api/portal/tunnels/:id/showcase`
- [ ] `PATCH /api/portal/tunnels/:id/routes/:index/showcase`
- [ ] `POST /api/portal/tunnels/:id/routes/reorder`
- [ ] `GET /api/portal/tunnels/:id/preview`

### Dashboard Integration
- [ ] Showcase badge on cards
- [ ] Update `renderPortal` for showcase indicator

### Verification
- [ ] Showcase tab with all fields
- [ ] Route showcase fields work
- [ ] Drag-drop reorder works
- [ ] Preview modal shows live showcase
- [ ] API endpoints with CSRF

---

## Phase 7: Advanced — Load Balancing (PR #8)
**Branch:** `feat/portal-multiapp-load-balance` | **Model:** Default | **Optional**

- [ ] `upstreams: Vec<UpstreamConfig>` in `PortalRoute`
- [ ] Load balancer trait: RoundRobin, LeastConnections, IpHash
- [ ] Health-aware upstream selection
- [ ] Per-upstream health checks
- [ ] Configurable algorithm per route

---

## Phase 8: Polish, Tests & Documentation (PR #9)
**Branch:** `feat/portal-multiapp-polish` | **Model:** Opus

### Tests
- [ ] Routing precedence (reserved, longest-prefix, default)
- [ ] Strip prefix + X-Forwarded-Prefix
- [ ] Redirect rewriting
- [ ] Cookie rewriting
- [ ] Auth enforcement (tunnel + route)
- [ ] SSRF protection
- [ ] Rate limiting (429, Retry-After)
- [ ] Circuit breaker (503, half-open)
- [ ] Health check recovery
- [ ] WebSocket upgrade + subprotocol
- [ ] Streaming (SSE, large upload)
- [ ] Concurrent requests
- [ ] Graceful shutdown
- [ ] Legacy migration
- [ ] Mobile showcase responsiveness

### Documentation
- [ ] Update `docs/api.md` with new endpoints
- [ ] Update `docs/portal-user-guide.md` with multi-app guide
- [ ] Add showcase screenshot to README

### Code Quality
- [ ] `cargo test` all pass
- [ ] `cargo clippy --all-targets -- -D warnings` clean
- [ ] `cargo fmt --check` clean
- [ ] `cargo audit` clean
- [ ] Benchmarks: no regression >5%

---

## Phase 9: Production Hardening (PR #10)
**Branch:** `feat/portal-multiapp-hardening` | **Model:** Default

- [ ] Graceful shutdown (30s drain)
- [ ] Background task cleanup on signal
- [ ] Metrics flush on shutdown
- [ ] DB backup before migration
- [ ] Config validation at startup
- [ ] Memory leak detection
- [ ] Log sanitization audit
- [ ] `cargo audit` clean

---

## Dependency Tracker

| Phase | Blocks | Blocked By |
|-------|--------|------------|
| 0 | 1,2,3,4,5,6 | — |
| 1 | 2,3,4,5,6 | 0 |
| 2 | 3,4,5,6 | 1 |
| 3 | 4,5,6 | 2 |
| 4 | 5,6 | 2 |
| 5 | 6 | 2,4 |
| 6 | — | 5 |
| 7 | — | 3 |
| 8 | — | 1-7 |
| 9 | — | 8 |

---

## Parallel Execution Groups

| Group | Phases | Notes |
|-------|--------|-------|
| Core Proxy | 1 → 2 | Sequential |
| Reliability | 3, 4 | Parallel after 2 |
| Frontend | 5, 6 | 6 needs 5 API |
| Advanced | 7 | After 3 |
| Quality | 8, 9 | After all |

---

## Risk Mitigation Checklist

- [ ] R1: Migration backup + dry-run + tests
- [ ] R2: Streaming feature flag + fallback
- [ ] R3: CB conservative defaults + per-route config
- [ ] R4: SPA size budget (<50KB) + no frameworks
- [ ] R5: Preserve dashboard patterns + E2E tests
- [ ] R6: WS subprotocol test matrix
- [ ] R7: OAuth flow test + cookie test

---

## Sign-Off

| Phase | Reviewer | Approved | Date |
|-------|----------|----------|------|
| 0 | | ☐ | |
| 1 | | ☐ | |
| 2 | | ☐ | |
| 3 | | ☐ | |
| 4 | | ☐ | |
| 5 | | ☐ | |
| 6 | | ☐ | |
| 7 | | ☐ | |
| 8 | | ☐ | |
| 9 | | ☐ | |

---

## Notes

- Update this file as work progresses
- Commit after each phase with descriptive message
- Push to feature branches, PR to main
- Run full test suite before each PR