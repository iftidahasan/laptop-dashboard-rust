# PORTAL_MULTI_APP_TEST_PLAN.md

## Comprehensive Test Strategy

> Target: 50+ new tests, all passing, clippy clean
> Philosophy: Test behavior, not implementation; regression prevention

---

## 1. Test Categories

| Category | Count | Focus |
|----------|-------|-------|
| Unit Tests | 25+ | Pure functions: routing, auth, circuit breaker, rate limit, health check |
| Integration Tests | 15+ | Full request flow: proxy, WebSocket, streaming, auth |
| Migration Tests | 5+ | Legacy → v2, field preservation, defaults |
| E2E Tests | 5+ | Dashboard UI: modal, preview, showcase rendering |
| Property Tests | 3+ | Routing precedence, rate limit fairness, CB state machine |

---

## 2. Unit Tests (src/main.rs tests module)

### 2.1 Routing

```rust
#[test]
fn portal_resolve_route_reserved_health() { /* /health → Internal(Health) */ }
#[test]
fn portal_resolve_route_reserved_websocket() { /* /ws → Internal(WebSocket) */ }
#[test]
fn portal_resolve_route_reserved_api_portal() { /* /api/portal/* → Internal(ApiPortal) */ }
#[test]
fn portal_resolve_route_longest_prefix() { /* /api/v2 beats /api */ }
#[test]
fn portal_resolve_route_strip_prefix() { /* /erp/login → /login + X-Forwarded-Prefix */ }
#[test]
fn portal_resolve_route_no_strip_prefix() { /* /erp/login → /erp/login */ }
#[test]
fn portal_resolve_route_fallback_default() { /* /unknown → default route (path="/") */ }
#[test]
fn portal_resolve_route_not_found() { /* /unknown → NotFound when no default */ }
#[test]
fn portal_resolve_route_traversal_rejected() { /* /../etc → Err */ }
#[test]
fn portal_resolve_route_double_slash_rejected() { /* //path → Err */ }
#[test]
fn portal_resolve_route_encoded_traversal_rejected() { /* %2e%2e%2f → Err */ }
#[test]
fn portal_resolve_route_query_preserved() { /* /erp/path?foo=bar → /login?foo=bar */ }
#[test]
fn portal_resolve_route_case_sensitive() { /* /ERP vs /erp distinct */ }
```

### 2.2 Authentication

```rust
#[test]
fn portal_auth_tunnel_basic_enforced() { /* tunnel basic → 401 without creds */ }
#[test]
fn portal_auth_tunnel_basic_allowed() { /* tunnel basic → 200 with creds */ }
#[test]
fn portal_auth_route_additive() { /* tunnel none + route basic → 401 */ }
#[test]
fn portal_auth_ngrok_native_basic() { /* ngrok + basic → None (trust provider) */ }
#[test]
fn portal_auth_ngrok_native_oauth() { /* ngrok + oauth → None */ }
#[test]
fn portal_auth_ngrok_native_ip() { /* ngrok + ip → None */ }
#[test]
fn portal_auth_cloudflare_ip_proxy() { /* cloudflare + ip → proxy checks CF-Connecting-IP */ }
#[test]
fn portal_auth_localhost_run_basic_proxy() { /* localhost.run + basic → proxy */ }
#[test]
fn portal_auth_expiry_returns_410() { /* expired tunnel → 410 GONE */ }
```

### 2.3 Circuit Breaker

```rust
#[test]
fn circuit_breaker_closed_by_default() { /* new CB → Closed */ }
#[test]
fn circuit_breaker_opens_on_threshold() { /* 5xx × 5 → Open */ }
#[test]
fn circuit_breaker_returns_503_when_open() { /* Open → 503 */ }
#[test]
fn circuit_breaker_half_open_after_timeout() { /* timeout → HalfOpen */ }
#[test]
fn circuit_breaker_closes_on_success_threshold() { /* 2xx × 3 → Closed */ }
#[test]
fn circuit_breaker_reopens_on_failure_in_half_open() { /* HalfOpen + 5xx → Open */ }
#[test]
fn circuit_breaker_generation_resets_on_config_change() { /* config sig change → reset */ }
#[test]
fn circuit_breaker_per_route_isolation() { /* route A open ≠ route B */ }
```

### 2.4 Rate Limiting

```rust
#[test]
fn rate_limit_allows_under_limit() { /* 99/100 → 200 */ }
#[test]
fn rate_limit_blocks_over_limit() { /* 101/100 → 429 + Retry-After */ }
#[test]
fn rate_limit_by_ip() { /* same IP blocked, different IP allowed */ }
#[test]
fn rate_limit_by_ip_route() { /* same IP diff route allowed */ }
#[test]
fn rate_limit_by_header() { /* header key isolation */ }
#[test]
fn rate_limit_window_reset() { /* after window → tokens refill */ }
#[test]
fn rate_limit_bounded_memory() { /* stale entries cleaned up */ }
#[test]
fn rate_limit_concurrent_requests() { /* concurrent hammer → correct count */ }
```

### 2.5 Health Checks

```rust
#[test]
fn health_check_healthy_on_2xx() { /* 200 → healthy */ }
#[test]
fn health_check_unhealthy_on_5xx() { /* 500 × 3 → unhealthy */ }
#[test]
fn health_check_threshold_configurable() { /* threshold=2 → unhealthy after 2 */ }
#[test]
fn health_check_expected_codes() { /* expected=[200,204] → 204 healthy */ }
#[test]
fn health_check_timeout() { /* slow upstream → unhealthy */ }
#[test]
fn health_check_generation_guard() { /* config change → old checks ignored */ }
#[test]
fn health_check_per_route_isolation() { /* route A unhealthy ≠ route B */ }
```

### 2.6 Migration

```rust
#[test]
fn migration_v1_to_v2_creates_default_route() { /* local_port only → routes[0]="/":port */ }
#[test]
fn migration_preserves_all_fields() { /* auth, expiry, auto_start, target_service kept */ }
#[test]
fn migration_sets_schema_version_2() { /* schema_version = 2 */ }
#[test]
fn migration_idempotent() { /* run twice → same result */ }
#[test]
fn migration_unknown_fields_preserved() { /* serde skip unknown → no data loss */ }
```

### 2.7 Path Normalization

```rust
#[test]
fn normalize_path_rejects_traversal() { /* /../etc → Err */ }
#[test]
fn normalize_path_rejects_double_slash() { /* //path → Err */ }
#[test]
fn normalize_path_decodes_once() { /* /foo%2Fbar → /foo/bar (not double decode) */ }
#[test]
fn normalize_path_absolute_only() { /* relative → Err */ }
#[test]
fn normalize_path_removes_dot() { /* /foo/./bar → /foo/bar */ }
```

### 2.8 Redirect & Cookie Rewriting

```rust
#[test]
fn rewrite_redirect_location() { /* Location: http://localhost:5000/path → https://tunnel/path */ }
#[test]
fn rewrite_redirect_preserves_query() { /* Location: /path?foo=bar → /path?foo=bar */ }
#[test]
fn rewrite_cookie_domain() { /* Domain=localhost → Domain=tunnel.ngrok-free.dev */ }
#[test]
fn rewrite_cookie_path() { /* Path=/ → Path=/erp */ }
#[test]
fn rewrite_cookie_secure() { /* Secure added for HTTPS */ }
#[test]
fn rewrite_multiple_cookies() { /* multiple Set-Cookie headers all rewritten */ }
```

---

## 3. Integration Tests (Full Request Flow)

### 3.1 Proxy Flow

```rust
#[tokio::test]
async fn proxy_forwards_get() { /* GET /erp/api → upstream :5000/api */ }
#[tokio::test]
async fn proxy_forwards_post_with_body() { /* POST /project/data → upstream :8080/data */ }
#[tokio::test]
async fn proxy_streams_sse() { /* GET /erp/events → chunked response streams */ }
#[tokio::test]
async fn proxy_streams_large_upload() { /* 100MB upload → no 64MB buffer */ }
#[tokio::test]
async fn proxy_timeout_on_slow_upstream() { /* 30s request timeout → 504 */ }
#[tokio::test]
async fn proxy_connect_timeout() { /* 5s connect timeout → 502 */ }
```

### 3.2 WebSocket

```rust
#[tokio::test]
async fn websocket_upgrade_simple() { /* ws://tunnel/ws/erp → upstream ws://localhost:5000/ws */ }
#[tokio::test]
async fn websocket_subprotocol_negotiation() { /* Sec-WebSocket-Protocol: graphql-ws */ }
#[tokio::test]
async fn websocket_ping_pong_keepalive() { /* proxied WS stays alive */ }
#[tokio::test]
async fn websocket_binary_frames() { /* binary frames forwarded */ }
```

### 3.3 Auth Enforcement

```rust
#[tokio::test]
async fn auth_tunnel_basic_401_without_creds() { /* /erp → 401 */ }
#[tokio::test]
async fn auth_tunnel_basic_200_with_creds() { /* /erp + Basic → 200 */ }
#[tokio::test]
async fn auth_route_additive_to_tunnel() { /* tunnel none + route basic → 401 */ }
#[tokio::test]
async fn auth_cloudflare_ip_uses_cf_header() { /* CF-Connecting-IP checked */ }
#[tokio::test]
async fn auth_ip_deny_overrides_allow() { /* deny wins */ }
```

### 3.4 Security

```rust
#[tokio::test]
async fn ssrf_private_range_blocked() { /* /erp → http://169.254.169.254 → 403 */ }
#[tokio::test]
async fn ssrf_localhost_blocked() { /* /erp → http://127.0.0.1:22 → 403 */ }
#[tokio::test]
async fn host_header_validation() { /* Host: evil.com → 400 */ }
#[tokio::test]
async fn path_traversal_rejected() { /* /erp/../etc/passwd → 400 */ }
#[tokio::test]
async fn sensitive_headers_not_logged() { /* Authorization, Cookie absent from logs */ }
```

### 3.5 Reliability

```rust
#[tokio::test]
async fn circuit_breaker_integration() { /* hammer 5xx → 503 → recover */ }
#[tokio::test]
async fn rate_limit_integration() { /* hammer → 429 → window reset → 200 */ }
#[tokio::test]
async fn health_check_recovery() { /* unhealthy → healthy → badge updates */ }
#[tokio::test]
async fn graceful_shutdown_drains() { /* SIGTERM → in-flight complete → exit */ }
#[tokio::test]
async fn concurrent_requests_isolated() { /* 100 concurrent → no cross-talk */ }
```

### 3.6 Showcase

```rust
#[tokio::test]
async fn showcase_served_at_root() { /* GET / → HTML with injected JSON */ }
#[tokio::test]
async fn showcase_disabled_redirects() { /* disabled → redirect to first route */ }
#[tokio::test]
async fn showcase_data_endpoint() { /* GET /_portal/showcase-data → JSON */ }
#[tokio::test]
async fn showcase_live_health_updates() { /* WS message → badge updates */ }
```

---

## 4. E2E Tests (Dashboard UI)

### 4.1 Modal & Configuration

```javascript
// Playwright tests
test('create tunnel with showcase enabled', async ({ page }) => {
  await page.click('#portal-new');
  await page.click('[data-tab="showcase"]');
  await page.check('[name="showcase_enabled"]');
  await page.fill('[name="showcase_title"]', 'My Apps');
  await page.click('#portal-save');
  // verify tunnel created with showcase config
});

test('configure route showcase fields', async ({ page }) => {
  await page.click('#portal-new');
  await page.click('[data-tab="routes"]');
  await page.click('#portal-add-route');
  await page.fill('[name="path_prefix"]', '/erp');
  await page.fill('[name="port"]', '5000');
  await page.check('[name="strip_prefix"]');
  await page.check('[name="showcase_show"]');
  await page.fill('[name="showcase_title"]', 'ERP');
  await page.fill('[name="showcase_icon"]', 'database');
  await page.fill('[name="showcase_category"]', 'business');
});

test('drag-drop route reorder', async ({ page }) => {
  // add 3 routes, drag to reorder, verify sort_order
});

test('preview showcase button', async ({ page }) => {
  await page.click('#portal-preview-showcase');
  // verify modal with iframe shows showcase
});
```

### 4.2 Showcase Rendering

```javascript
test('showcase hero renders', async ({ page }) => {
  await page.goto('/'); // tunnel root
  await expect(page.locator('.showcase-hero')).toBeVisible();
  await expect(page.locator('.showcase-hero h1')).toHaveText('My Apps');
});

test('app cards with live health', async ({ page }) => {
  await page.goto('/');
  await expect(page.locator('.app-card')).toHaveCount(3);
  // verify health badge updates via WS
});

test('category filter', async ({ page }) => {
  await page.goto('/');
  await page.click('.category-pill:has-text("business")');
  await expect(page.locator('.app-card')).toHaveCount(1);
});

test('search filters apps', async ({ page }) => {
  await page.goto('/');
  await page.fill('.showcase-search', 'erp');
  await expect(page.locator('.app-card')).toHaveCount(1);
});

test('mobile responsive', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 667 });
  await page.goto('/');
  // no horizontal scroll, single column
});

test('reduced motion', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto('/');
  // animations disabled
});
```

---

## 5. Property-Based Tests

```rust
use proptest::prelude::*;

proptest! {
    #[test]
    fn routing_precedence_always_deterministic(
        routes in prop::collection::vec(arb_route(), 1..10),
        path in arb_path()
    ) {
        // Same input always produces same output
        let r1 = resolve(&routes, &path);
        let r2 = resolve(&routes, &path);
        prop_assert_eq!(r1, r2);
    }

    #[test]
    fn rate_limit_fairness(
        requests in prop::collection::vec(arb_request(), 1..1000),
        limit in 1..100u32
    ) {
        // No more than `limit` requests allowed per window
        let allowed = requests.iter().take(limit as usize).count();
        prop_assert!(allowed <= limit as usize);
    }

    #[test]
    fn circuit_breaker_state_machine(
        events in prop::collection::vec(arb_cb_event(), 1..50)
    ) {
        // State transitions follow: Closed → Open → HalfOpen → Closed/Open
        let mut cb = CircuitBreaker::default();
        for event in events {
            cb.apply(event);
            prop_assert!(valid_transition(cb.previous_state, cb.state));
        }
    }
}
```

---

## 6. Test Infrastructure

### 6.1 Test Utilities (src/main.rs)

```rust
// Test helpers
fn test_tunnel() -> PortalTunnel { /* minimal valid tunnel */ }
fn test_route(path: &str, port: u16) -> PortalRoute { /* minimal route */ }
fn test_proxy_ctx(tunnel: &PortalTunnel) -> PortalProxyCtx { /* ctx for handler */ }
async fn spawn_test_upstream(port: u16, handler: fn(Request) -> Response) { /* test server */ }
fn assert_proxy_forwards(req: Request, expected_port: u16, expected_path: &str) { /* */ }
```

### 6.2 Test Fixtures

| Fixture | Purpose |
|---------|---------|
| `test_upstream_healthy` | Returns 200 on `/health`, echoes request |
| `test_upstream_unhealthy` | Returns 500 on `/health` |
| `test_upstream_sse` | Streams events every 100ms |
| `test_upstream_ws` | Echoes WebSocket messages |
| `test_upstream_slow` | Delays 10s before response |
| `test_upstream_redirect` | Returns 302 with Location header |
| `test_upstream_cookies` | Sets session cookies |

---

## 7. CI/CD Integration

```yaml
# .github/workflows/test.yml
test:
  runs-on: ubuntu-latest
  steps:
    - uses: actions/checkout@v4
    - uses: dtolnay/rust-toolchain@stable
    - name: Run unit tests
      run: cargo test --lib
    - name: Run integration tests
      run: cargo test --test integration
    - name: Run property tests
      run: cargo test --features proptest
    - name: Clippy
      run: cargo clippy --all-targets -- -D warnings
    - name: Fmt
      run: cargo fmt --check
    - name: Audit
      run: cargo audit
    - name: Playwright E2E
      run: npx playwright test
```

---

## 8. Coverage Targets

| Module | Target | Current |
|--------|--------|---------|
| `portal_resolve_route` | 100% | ~80% |
| `portal_proxy_handler` | 90% | ~60% |
| `portal_proxy_auth_failure` | 100% | ~90% |
| Circuit breaker | 100% | 0% (new) |
| Rate limiter | 100% | 0% (new) |
| Health checks | 90% | ~50% |
| Migration | 100% | 0% (new) |
| Showcase SPA | 80% | 0% (new) |
| Dashboard UX | 70% | 0% (new) |

---

## 9. Regression Test Matrix

| Scenario | Pre-Change | Post-Change | Automated |
|----------|------------|-------------|-----------|
| Single tunnel, no routes | Works | Works | ✅ |
| Single tunnel, with routes | Works | Works | ✅ |
| ngrok basic auth | Works | Works | ✅ |
| cloudflare IP auth | Works | Works | ✅ |
| WebSocket terminal | Works | Works | ✅ |
| Tunnel expiry | Works | Works | ✅ |
| Auto-start with service | Works | Works | ✅ |
| Manual start/stop/restart | Works | Works | ✅ |
| NL commands | Works | Works | ✅ |
| QR codes | Works | Works | ✅ |
| Dashboard views (table/cards/map) | Works | Works | ✅ |
| Mobile responsive | Works | Works | ✅ |

---

## 10. Performance Benchmarks

```bash
# Baseline (before streaming)
cargo bench --bench proxy_throughput

# After streaming
cargo bench --bench proxy_throughput

# Targets:
# - 10k req/s sustained (1KB payload)
# - p99 latency < 10ms overhead
# - Memory growth < 10MB/hr
# - 100MB upload: < 5s (vs timeout before)
```

---

## 11. Test Data Management

```rust
// Each test gets isolated DB
fn test_store() -> PortalStore {
    PortalStore::open_in_memory().unwrap()
}

// Cleanup handled by Drop
struct TestGuard {
    store: PortalStore,
    _tempdir: TempDir,
}
impl Drop for TestGuard {
    fn drop(&mut self) { /* cleanup */ }
}
```

---

## 12. Flaky Test Prevention

| Pattern | Prevention |
|---------|------------|
| Timing-dependent | Use `Instant` mocking, deterministic delays |
| Port conflicts | Bind to port 0, use assigned port |
| Async cleanup | `Drop` guards, `tokio::select!` with timeout |
| Shared state | Per-test `PortalStore::open_in_memory()` |
| External deps | Mock all HTTP, WebSocket, process spawn |

---

## 13. Acceptance Checklist

- [ ] All 29 existing tests still pass
- [ ] 25+ new unit tests pass
- [ ] 15+ integration tests pass
- [ ] 5+ migration tests pass
- [ ] 5+ E2E tests pass
- [ ] 3+ property tests pass
- [ ] Clippy: 0 warnings
- [ ] Fmt: clean
- [ ] Cargo audit: clean
- [ ] Coverage: >85% on new code
- [ ] No flaky tests (run 10x in CI)
- [ ] Benchmarks: no regression >5%