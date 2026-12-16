# PORTAL_MULTI_APP_IMPLEMENTATION_PLAN.md

## Phased Implementation Plan

> Based on: PORTAL_MULTI_APP_AUDIT.md, PORTAL_MULTI_APP_ARCHITECTURE.md
> Target: 8-10 PRs over 2-3 weeks
> Branch strategy: `feat/portal-multiapp-*` → `main` via PR

---

## Phase 0: Foundation & Migration (PR #1)

**Branch:** `feat/portal-multiapp-migration`
**Model:** Strongest (Opus)
**Duration:** 1-2 days

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Add `schema_version` to `PortalTunnel`, migration logic in `portal_migrate` / load |
| `src/main.rs` | Extend `PortalRoute` with new optional fields (health_check, circuit_breaker, rate_limit, showcase, timeouts, upstreams) |
| `src/main.rs` | Extend `PortalTunnel` with `showcase: ShowcaseConfig` |
| `src/main.rs` | Update `portal_build_tunnel` / `portal_build_view` for defaults |
| `src/main.rs` | Update `PortalTunnelInput` for new route fields |
| `src/main.rs` | Add migration tests |

### Tasks
- [ ] Add `schema_version: u32` to `PortalTunnel` (default 2)
- [ ] Extend `PortalRoute` with all new optional fields (serde default)
- [ ] Add `ShowcaseConfig`, `ShowcaseEntry`, `CircuitBreakerConfig`, `RateLimitConfig`, `UpstreamConfig`, `HeroConfig` types
- [ ] Implement `migrate_tunnel_v1_to_v2()` in `portal_migrate` / tunnel load path
- [ ] Default route creation: if `routes.is_empty() && local_port > 0` → create `path="/"` route
- [ ] Update `portal_build_tunnel` to populate new fields with defaults
- [ ] Update `PortalTunnelInput` to accept new route fields
- [ ] Update `portal_config_sig` to include new fields
- [ ] Add migration tests: legacy tunnel → v2, preserves all fields

### Verification
```bash
cargo test portal_migration
cargo test portal_validation
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

### Acceptance Criteria
- [ ] Existing tunnels load without data loss
- [ ] New tunnels get schema_version=2
- [ ] Legacy tunnel with only `local_port` gets implicit `path="/"` route
- [ ] All 29 existing tests pass
- [ ] New migration tests pass

### Rollback
- DB backup before migration (`.bak`)
- `schema_version` allows future migrations
- Unknown fields preserved via `serde(flatten)` or skip

---

## Phase 1: Routing Core (PR #2)

**Branch:** `feat/portal-multiapp-routing`
**Model:** Default
**Duration:** 2-3 days

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Rewrite `portal_resolve_route` with reserved paths, explicit default, traversal protection |
| `src/main.rs` | Add `normalize_path`, `portal_route_boundary_match` enhancements |
| `src/main.rs` | Add `ReservedPaths` to `PortalProxyCtx` |
| `src/main.rs` | Add internal route handlers: health, ws, api_portal, showcase_data |

### Tasks
- [ ] Define `RouteResolution` enum: `Upstream { port, path, route }`, `Internal(InternalRoute)`, `NotFound`
- [ ] Define `InternalRoute` enum: `Health`, `WebSocket`, `ApiPortal`, `ShowcaseData`
- [ ] Implement reserved path constants: `/health`, `/ws`, `/api/portal`, `/_portal/showcase-data`
- [ ] Rewrite `portal_resolve_route` with precedence: reserved → longest-prefix → default → 404
- [ ] Add path normalization: percent-decode once, reject traversal, ensure absolute
- [ ] Add `strip_prefix` → `X-Forwarded-Prefix` header
- [ ] Add internal handler for `/health` (returns 200 + JSON)
- [ ] Add internal handler for `/_portal/showcase-data` (returns showcase JSON)
- [ ] Update `portal_proxy_handler` to use new resolution

### Verification
```bash
cargo test portal_route_matching
cargo test portal_resolve_route
# Manual: curl routes with various prefixes, verify strip_prefix, fallback
```

### Acceptance Criteria
- [ ] Longest-prefix match works (e.g., `/api/v2` beats `/api`)
- [ ] Reserved paths bypass routing (`/health` → 200, not proxied)
- [ ] Strip prefix: `/erp/login` → `/login` with `X-Forwarded-Prefix: /erp`
- [ ] Traversal attempts (`/../etc`, `//`, encoded) rejected with 400
- [ ] Default route (path="/") serves as catch-all when no other match
- [ ] Query string preserved through resolution
- [ ] All existing routing tests pass

### Rollback
- Feature flag: `PORTAL_NEW_ROUTING=1` env var to toggle
- Old `portal_resolve_route` kept as fallback function

---

## Phase 2: Proxy Enhancements — Streaming & Timeouts (PR #3)

**Branch:** `feat/portal-multiapp-proxy-streaming`
**Model:** Strongest (Opus)
**Duration:** 2-3 days

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Rewrite `portal_proxy_handler` for streaming body |
| `src/main.rs` | Add configurable timeouts (connect, request, idle, upgrade) |
| `src/main.rs` | Add redirect rewriting (Location header) |
| `src/main.rs` | Add cookie rewriting (domain, path, secure) |
| `src/main.rs` | Add `X-Forwarded-Prefix` header |
| `src/main.rs` | Add SSRF protection (private range deny) |
| `src/main.rs` | Add Host header validation |

### Tasks
- [ ] Replace `to_bytes(body, 64MB)` with streaming `Body` forwarding
- [ ] Use `http_body_util::BodyExt` for streaming request to upstream
- [ ] Stream response body back to client (no buffering)
- [ ] Add `connect_timeout`, `request_timeout`, `idle_timeout` from route config
- [ ] Implement redirect rewriting: `Location: http://localhost:5000/path` → `https://tunnel.ngrok-free.dev/erp/path`
- [ ] Implement cookie rewriting: `Set-Cookie: session=x; Domain=localhost; Path=/` → `Domain=tunnel.ngrok-free.dev; Path=/erp; Secure`
- [ ] Add `X-Forwarded-Prefix` header with matched route prefix
- [ ] Add SSRF check: deny private ranges (10/8, 172.16/12, 192.168/16, 127/8, 169.254/16, ::1, fe80::/10)
- [ ] Add Host header validation: allow only tunnel public URL host + localhost
- [ ] Add sensitive header redaction in logs (Authorization, Cookie, Set-Cookie, X-API-Key)

### Verification
```bash
cargo test portal_proxy
# Manual: SSE endpoint, large file upload, OAuth redirect, cookie session
```

### Acceptance Criteria
- [ ] SSE / chunked responses stream without buffering
- [ ] 100MB+ file upload works (no 64MB limit)
- [ ] OAuth redirect rewritten correctly
- [ ] Session cookies rewritten with correct domain/path/secure
- [ ] SSRF attempt to `http://169.254.169.254` returns 403
- [ ] Host header injection attempt returns 400
- [ ] Logs contain no Authorization/Cookie values
- [ ] All existing proxy tests pass

### Rollback
- Feature flag: `PORTAL_STREAMING=1`
- Keep old buffered handler as fallback

---

## Phase 3: Circuit Breaker & Rate Limiting (PR #4)

**Branch:** `feat/portal-multiapp-reliability`
**Model:** Default
**Duration:** 2-3 days

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Add `CircuitBreakerState`, `RateLimitBucket` to `PortalProxyShared` |
| `src/main.rs` | Implement circuit breaker logic in middleware chain |
| `src/main.rs` | Implement token bucket rate limiter |
| `src/main.rs` | Add middleware ordering in `portal_proxy_handler` |

### Tasks
- [ ] Add `CircuitBreakerState` with states: Closed, Open, HalfOpen
- [ ] Implement circuit breaker check before upstream call
- [ ] On 5xx: increment failures, open if ≥ threshold
- [ ] Half-open: allow N concurrent probes, success threshold to close
- [ ] Generation tracking: reset on config change
- [ ] Add token bucket rate limiter: `requests`, `window_secs`, `by` (ip|ip_route|header)
- [ ] Rate limit key extraction: IP, IP+route, or custom header
- [ ] Bounded HashMap cleanup: periodic removal of stale entries (>1hr)
- [ ] Add middleware chain ordering in `portal_proxy_handler`:
  1. Expiry → 2. Rate Limit → 3. Auth → 4. Host Validation → 5. SSRF → 6. Circuit Breaker → 7. Route Resolution → 8. Proxy

### Verification
```bash
cargo test portal_circuit_breaker
cargo test portal_rate_limit
# Manual: hammer endpoint, verify 429/503 responses
```

### Acceptance Criteria
- [ ] Circuit breaker opens after N 5xx, returns 503
- [ ] Half-open allows probes, closes on success threshold
- [ ] Rate limiter returns 429 with `Retry-After` header
- [ ] Rate limit key: IP, IP+route, or header (configurable)
- [ ] Memory bounded: stale entries cleaned up
- [ ] Middleware order correct (rate limit before auth)
- [ ] Config change resets circuit breaker generation

### Rollback
- Feature flags: `PORTAL_CIRCUIT_BREAKER=1`, `PORTAL_RATE_LIMIT=1`
- Default configs disable both (thresholds = 0)

---

## Phase 4: Health Checks & WebSocket (PR #5)

**Branch:** `feat/portal-multiapp-health-ws`
**Model:** Default
**Duration:** 2 days

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Per-route health check background task |
| `src/main.rs` | WebSocket upgrade with subprotocol support |
| `src/main.rs` | Health check state in `PortalProxyShared` |
| `src/main.rs` | Broadcast health updates via existing WebSocket |

### Tasks
- [ ] Add `HealthCheckState` to `PortalProxyShared`
- [ ] Background task per tunnel: iterate routes with `health_check_path`
- [ ] Configurable: interval, timeout, healthy/unhealthy thresholds, expected codes
- [ ] Update health state atomically (generation-guarded)
- [ ] Emit `health_changed` event via existing broadcast channel
- [ ] WebSocket upgrade: support `Sec-WebSocket-Protocol` negotiation
- [ ] Forward subprotocol to upstream, negotiate with client
- [ ] Ping/pong keepalive for proxied WebSockets

### Verification
```bash
cargo test portal_health_check
cargo test portal_websocket
# Manual: start unhealthy app, verify health → unhealthy, recover → healthy
```

### Acceptance Criteria
- [ ] Per-route health checks run at configured interval
- [ ] Health state: healthy / unhealthy / checking (3 consecutive)
- [ ] Health updates broadcast to dashboard WebSocket
- [ ] Showcase cards receive live health updates
- [ ] WebSocket upgrade works with subprotocol (e.g., `graphql-ws`)
- [ ] Proxied WebSocket stays alive with ping/pong

### Rollback
- Health checks default disabled (no `health_check_path`)
- WebSocket upgrade falls through to existing handler

---

## Phase 5: Showcase SPA (PR #6)

**Branch:** `feat/portal-multiapp-showcase-spa`
**Model:** Default
**Duration:** 2-3 days

### Files to Create
| File | Purpose |
|------|---------|
| `static/showcase.html` | Embedded SPA (via `include_str!`) |
| `static/showcase.css` | Showcase-specific styles (optional, inline in HTML) |

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Add `showcase_handler` at root `/` |
| `src/main.rs` | Add `/_portal/showcase-data` internal endpoint |
| `src/main.rs` | Inject showcase config + apps JSON into HTML |

### Tasks
- [ ] Create `static/showcase.html` with:
  - Hero section (gradient/image/animated background)
  - AppGrid with responsive CSS Grid
  - AppCard: icon, title, description, live health badge, Open button
  - CategoryFilter pills (All + dynamic categories)
  - Search input (fuzzy filter)
  - Empty/Loading/Degraded/Offline states
  - Footer with links
- [ ] Inline CSS using dashboard design tokens (no external deps)
- [ ] Vanilla ES2020: WebSocket connection to `/ws`, health badge updates
- [ ] Respect `prefers-reduced-motion` (disable animations)
- [ ] Theme: inherits `--accent`, `--bg`, `--radius`, etc.
- [ ] Mobile-first: ≤430px single column, 44px touch targets
- [ ] Accessibility: semantic HTML, ARIA, keyboard nav, focus visible
- [ ] Add `showcase_handler` in proxy: serves HTML with injected JSON
- [ ] Add `/_portal/showcase-data` endpoint for SPA hydration

### Verification
```bash
# Manual: open tunnel root /, verify showcase loads, health badges update
# Test: theme toggle, reduced motion, mobile viewport
```

### Acceptance Criteria
- [ ] Root `/` serves showcase when enabled
- [ ] Hero renders with configured background
- [ ] App cards show title, icon, description, health badge
- [ ] Health badges update in real-time via WebSocket
- [ ] Category filter works
- [ ] Search filters by title/description/category
- [ ] Theme toggle works (dark/light)
- [ ] Reduced motion disables animations
- [ ] Mobile ≤430px: no horizontal scroll, usable
- [ ] No console errors

### Rollback
- `showcase.enabled = false` by default
- Feature flag: `PORTAL_SHOWCASE=1`

---

## Phase 6: Dashboard Configuration UX (PR #7)

**Branch:** `feat/portal-multiapp-dashboard-ux`
**Model:** Default
**Duration:** 2-3 days

### Files to Modify
| File | Changes |
|------|---------|
| `static/index.html` | Add Showcase tab to modal, route showcase fields |
| `static/dashboard.js` | Add showcase tab logic, route showcase config, preview |
| `static/app.css` | Styles for showcase tab, route showcase fields |
| `src/main.rs` | Add showcase API endpoints |

### Tasks
- [ ] Add "Showcase" tab to tunnel create/edit modal
- [ ] Showcase tab fields: enable, title, subtitle, theme selector, hero config
- [ ] Routes tab: per-route showcase fields (title, icon, category, sort_order, show_health)
- [ ] Drag-and-drop route reordering (affects sort_order)
- [ ] "Preview Showcase" button → modal with iframe of `/`
- [ ] API endpoints:
  - `GET/PATCH /api/portal/tunnels/:id/showcase`
  - `PATCH /api/portal/tunnels/:id/routes/:index/showcase`
  - `POST /api/portal/tunnels/:id/routes/reorder`
  - `GET /api/portal/tunnels/:id/preview`
- [ ] Update `renderPortal` to show showcase badge on cards

### Verification
```bash
# Manual: create tunnel, configure showcase, preview, verify live
```

### Acceptance Criteria
- [ ] Showcase tab in modal with all config fields
- [ ] Route showcase fields in routes tab
- [ ] Drag-drop reorder updates sort_order
- [ ] Preview modal shows live showcase
- [ ] API endpoints work with CSRF protection
- [ ] Dashboard cards show showcase indicator

### Rollback
- Showcase tab hidden behind feature flag
- Existing modal tabs unchanged

---

## Phase 7: Advanced — Multi-Upstream & Load Balancing (PR #8)

**Branch:** `feat/portal-multiapp-load-balance`
**Model:** Default
**Duration:** 1-2 days (optional, future-compatible)

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | `UpstreamConfig` with weight, health_check_path |
| `src/main.rs` | Load balancer: round-robin, least-connections, IP-hash |
| `src/main.rs` | Health-aware upstream selection |

### Tasks
- [ ] Add `upstreams: Vec<UpstreamConfig>` to `PortalRoute`
- [ ] Implement load balancer trait: `RoundRobin`, `LeastConnections`, `IpHash`
- [ ] Health-aware: skip unhealthy upstreams
- [ ] Per-upstream health checks
- [ ] Configurable algorithm per route

### Acceptance Criteria
- [ ] Multiple upstreams per route
- [ ] Algorithm selection works
- [ ] Unhealthy upstreams skipped
- [ ] Weight distribution correct

---

## Phase 8: Polish, Tests & Documentation (PR #9)

**Branch:** `feat/portal-multiapp-polish`
**Model:** Strongest (Opus)
**Duration:** 2-3 days

### Files to Modify
| File | Changes |
|------|---------|
| `src/main.rs` | Comprehensive test coverage |
| `docs/api.md` | Update API docs |
| `docs/portal-user-guide.md` | Update with multi-app features |
| `README.md` | Update with showcase screenshot |

### Tasks
- [ ] Integration tests for:
  - Routing precedence (reserved, longest-prefix, default)
  - Strip prefix + X-Forwarded-Prefix
  - Redirect rewriting
  - Cookie rewriting
  - Auth enforcement (tunnel + route)
  - SSRF protection
  - Rate limiting (429, Retry-After)
  - Circuit breaker (503, half-open)
  - Health check recovery
  - WebSocket upgrade + subprotocol
  - Streaming (SSE, large upload)
  - Concurrent requests
  - Graceful shutdown
  - Legacy migration
  - Mobile showcase responsiveness
- [ ] Update `docs/api.md` with new endpoints
- [ ] Update `docs/portal-user-guide.md` with multi-app guide
- [ ] Add showcase screenshot to README
- [ ] Performance benchmarks (baseline vs streaming)

### Verification
```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo bench  # if benchmarks added
```

### Acceptance Criteria
- [ ] All tests pass (target: 50+ tests)
- [ ] Clippy clean, fmt clean
- [ ] API docs accurate
- [ ] User guide complete
- [ ] No regressions in existing functionality

---

## Phase 9: Production Hardening (PR #10)

**Branch:** `feat/portal-multiapp-hardening`
**Model:** Default
**Duration:** 1-2 days

### Tasks
- [ ] Graceful shutdown implementation (30s drain)
- [ ] Background task cleanup on signal
- [ ] Metrics flush on shutdown
- [ ] DB backup before migration
- [ ] Config validation at startup (warn on deprecated fields)
- [ ] Startup health check (verify providers, DB)
- [ ] Memory leak detection (rate limiter cleanup, circuit breaker cleanup)
- [ ] Log sanitization audit (no secrets in any log path)
- [ ] Dependency audit (`cargo audit`)

### Verification
```bash
cargo audit
cargo test
# Manual: SIGTERM, verify clean shutdown
```

### Acceptance Criteria
- [ ] Clean shutdown on SIGTERM
- [ ] No memory leaks in long-running (1hr+)
- [ ] No secrets in logs
- [ ] `cargo audit` clean
- [ ] Config validation warns on deprecated `local_port` usage

---

## Dependency Graph

```
Phase 0 (Migration)
    │
    ├── Phase 1 (Routing) ──→ Phase 2 (Proxy Streaming)
    │                            │
    │                            ├── Phase 3 (Circuit Breaker + Rate Limit)
    │                            │
    │                            ├── Phase 4 (Health + WS)
    │                            │
    │                            └── Phase 5 (Showcase SPA)
    │
    └── Phase 6 (Dashboard UX) ← depends on Phase 5 API
    │
    ├── Phase 7 (Load Balance) ← optional, after Phase 3
    │
    ├── Phase 8 (Tests + Docs) ← after all features
    │
    └── Phase 9 (Hardening) ← last
```

---

## Parallelizable Groups

| Group | Phases | Can Run In Parallel |
|-------|--------|---------------------|
| Core Proxy | 1, 2 | No (2 depends on 1) |
| Reliability | 3, 4 | Yes (independent) |
| Frontend | 5, 6 | Yes (6 needs 5 API) |
| Advanced | 7 | After 3 |
| Quality | 8, 9 | After all features |

---

## Risk Register

| ID | Risk | Phase | Mitigation |
|----|------|-------|------------|
| R1 | Migration breaks existing tunnels | 0 | Backup, dry-run, extensive tests |
| R2 | Streaming breaks large uploads | 2 | Feature flag, fallback handler |
| R3 | Circuit breaker false positives | 3 | Conservative defaults, per-route config |
| R4 | Showcase SPA bundle too large | 5 | Size budget (<50KB), no frameworks |
| R5 | Dashboard UX regressions | 6 | Preserve existing patterns, E2E tests |
| R6 | WebSocket upgrade regression | 4 | Subprotocol test matrix |
| R7 | Redirect/cookie rewrite bugs | 2 | OAuth flow test, session cookie test |

---

## Success Metrics

| Metric | Target |
|--------|--------|
| Test coverage (new code) | >90% |
| Total tests | 50+ |
| Clippy warnings | 0 |
| Fmt violations | 0 |
| Cargo audit | Clean |
| Memory growth (1hr) | <10MB |
| Request latency (p99) | <100ms overhead |
| Concurrent connections | 1000+ |
| Mobile showcase LCP | <2s |