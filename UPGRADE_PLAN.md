# Dependency Upgrade Audit & Plan

## Current vs Latest Versions

| Crate | Current | Latest | Breaking? | Notes |
|-------|---------|--------|-----------|-------|
| axum | 0.7 | 0.8.9 | **YES** | Middleware, extractors, traits changed |
| tokio | 1.38 | 1.54.2 | Minor | MSRV 1.85, features restructured |
| sysinfo | 0.30 | 0.40.5 | **YES** | refresh_all(), Networks, Disks, components removed |
| tower-http | 0.5 | 0.7.1 | Minor | CORS API changes |
| tracing-subscriber | 0.3 | 0.3.23 | No | Patch only |
| uuid | 1.7 | 1.29.3 | No | Minor, serde features stable |
| anyhow | 1.0 | 1.0.105 | No | Patch |
| serde | 1.0 | 1.0.230 | No | Patch |
| futures-util | 0.3 | 0.3.34 | No | Patch |

---

## Audit Summary

### Critical Breaking Changes

1. **sysinfo 0.30 → 0.40**
   - `System::refresh_all()` now requires less/more granular refresh
   - `Components` removed entirely (no temperature support)
   - `Networks::new_with_refreshed_list()` API changed
   - `Disks` API changed
   - Process/CPU APIs adjusted

2. **axum 0.7 → 0.8**
   - Router API mostly compatible
   - Extractor changes (State, Path, Query)
   - Middleware system updated
   - WebSocket extractor path changed

3. **tokio 1.38 → 1.54**
   - MSRV now 1.85
   - Feature flags restructured (rt, rt-multi-thread, macros, etc.)
   - `tokio::main` still works

---

## Upgrade Plan

### Phase 1: Preparation
- [ ] Create `upgrade` branch
- [ ] Backup current working Cargo.lock

### Phase 2: Cargo.toml Updates
- [ ] Update axum to `0.8` with features `["ws", "json"]` (multipart unused)
- [ ] Update sysinfo to `0.40`
- [ ] Update tokio to `1.54` with features `["full", "macros", "rt-multi-thread"]`
- [ ] Update tower-http to `0.7` with features `["fs", "cors"]`
- [ ] Update tracing-subscriber to `0.3`
- [ ] Update uuid to `1.29` with features `["v4", "serde"]`
- [ ] Update anyhow to `1.0`
- [ ] Update serde to `1.0`

### Phase 3: Code Fixes (sysinfo 0.40)
- [ ] Fix `get_resources()` - refresh calls, Networks/Disks initialization
- [ ] Fix `get_ports()` - Networks API if used
- [ ] Fix `get_processes()` - Process API changes
- [ ] Fix `get_services()` - unchanged
- [ ] Fix `start_broadcast()` - counter logic, refresh order

### Phase 4: Code Fixes (axum 0.8)
- [ ] Check WebSocket handler signature
- [ ] Check State extractor usage
- [ ] Check router middleware if any

### Phase 5: Verification
- [ ] `cargo check`
- [ ] `cargo test`
- [ ] `cargo clippy`
- [ ] `cargo fmt`
- [ ] Manual smoke test: start server, verify WS + REST + control panel

---

## Risk Assessment

| Risk | Likelihood | Impact | Mitigation |
|------|------------|--------|------------|
| sysinfo API breaks collectors | High | High | Test each collector in isolation first |
| axum extractor changes | Medium | Medium | Compile errors will pinpoint |
| tokio MSRV 1.85 | Low | Low | Current Rust likely newer |
| tower-http CORS | Low | Low | Only used for static file serving |

---

## Estimated Effort

- **Phase 2-3 (sysinfo)**: 2-3 hours (biggest chunk)
- **Phase 4 (axum)**: 30-60 min
- **Phase 5 (testing)**: 30 min
- **Total**: ~3-4 hours