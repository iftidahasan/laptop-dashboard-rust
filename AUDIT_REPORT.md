# Audit Report — Laptop Dashboard Rust

Date: 2026-12-13 · Version 0.1.0 · 2 commits · HEAD `f243c57` + uncommitted bind-addr fix in `src/main.rs`

## Executive Summary

Solid skeleton, but **3 shipped features are silently dead** (port→PID, temperatures, port filter) and the data layer skips IPv6, battery, swap, per-disk, and GPU. Dependencies are 1–2 minor versions behind with breaking APIs between. Biggest bang for next update: fix the dead features + add battery/GPU/per-disk + upgrade sysinfo.

- **Top 3 priorities:** (1) port→PID enrichment, (2) temperatures via `Components`, (3) sysinfo 0.30 → 0.33 upgrade
- **Estimated total effort for P0+P1:** 2–4 days

---

## 1. Dead/Broken Features (bugs shipped as features)

| # | Issue | Location | Impact | Effort |
|---|-------|----------|--------|--------|
| B1 | `find_pid_for_port()` always returns `None` — PID, Process, User, Command columns in Ports tab are permanently empty | `src/main.rs:236` | Ports tab shows ports only, no owner | 2–4h |
| B2 | `temperatures` HashMap always empty — "Temperatures" advertised in README but never collected. sysinfo 0.30 **does** have temps via the separate `Components` struct (`Components::new_with_refreshed_list()`), not via `System`. AGENTS.md note is half-wrong | `src/main.rs:320` | No CPU/battery temps on a *laptop* dashboard | 1–2h |
| B3 | Port filter input does nothing until next WS push (up to 15s). `setupFilters` is placeholder code | `static/dashboard.js:277-285` | Feels broken | 30min |
| B4 | Broadcast `Lagged` error kills a slow client's feed: `while let Ok(msg) = rx.recv()` exits on `Err(Lagged)`, socket stays open but silent | `src/main.rs:428` | Client freeze after GC pause/tab sleep | 30min |
| B5 | WS URL hardcoded `ws://127.0.0.1:8080` — breaks when `DASHBOARD_BIND_ADDR` (your uncommitted change) points elsewhere, or via hostname/proxy. Use `(location.protocol==='https:'?'wss':'ws')+'://'+location.host+'/ws'` | `static/dashboard.js:54` | Remote/tunnel access dead | 15min |
| B6 | IPv6 sockets not listed — only `/proc/net/tcp` and `/proc/net/udp` parsed, never `tcp6`/`udp6` | `src/main.rs:166-210` | Half the listening ports on modern systems missing | 1h |
| B7 | `systemctl`/`docker` subprocesses run **while holding all 5 state locks** — in `handle_socket` init (blocks every other client's init) and in broadcast loop every 30s | `src/main.rs:401-421`, `src/main.rs:484-488` | UI stalls up to subprocess timeout when docker hangs | 1h |
| B8 | Frontend uses absolute `127.0.0.1:8080` port too — same fix as B5 | `static/index.html` (indirect) | — | — |

---

## 2. Dependency Upgrades

| Crate | Current | Latest stable | Breaking? | Notes |
|-------|---------|--------------|-----------|-------|
| `sysinfo` | 0.30 | 0.33+ | **Yes** | `global_cpu_info()` removed (0.31) → compute avg from `cpus()`; `refresh_processes()` signature changed; gains `Components` API maturity, disk I/O stats via `Disk::usage()`. Fix B2 as part of this |
| `axum` | 0.7 | 0.8 | **Yes** | Path syntax `/api/processes/{pid}` replaces `:pid`; `async_trait` gone. Low migration cost here (no path params yet) |
| `tokio` | 1.38 | 1.4x | No | Semver-compatible, just bump |
| `tower-http` | 0.5 | 0.6 | Minor | Tracks axum 0.8 |
| `uuid` | 1.7 | 1.x | No | Current |
| `serde`/`serde_json`/`anyhow`/`tracing`/`futures-util` | current | current | No | Current |

**Dead weight:** `htmx` loaded in `index.html:9` but never used — remove. `axum` `multipart` feature and `tower-http` `cors` feature unused — drop both.

**Rust edition:** 2021 → 2024 available; do it with the axum 0.8 bump.

---

## 3. Missing Features (ranked for next update)

| Feature | Value | Effort | New deps | How |
|---------|-------|--------|----------|-----|
| **Battery status** (it's a *laptop* dashboard — no battery is the #1 gap) | High | 2h | none | Read `/sys/class/power_supply/BAT*/{capacity,status,power_now}` |
| **Per-disk table** (mount, fs, used/total, I/O rate) | High | 3h | none | sysinfo `Disks` list; I/O from `/proc/diskstats` or sysinfo 0.33 `Disk::usage()` |
| **Swap monitoring** | Med | 30min | none | `sys.total_swap()`, `sys.used_swap()` — add 2 fields + 1 line in card |
| **GPU** (util, VRAM, temp) | Med-High | 4h | none | `nvidia-smi --query-gpu=...` for NVIDIA; Intel/AMD need `drm` sysfs read (fallback: skip if absent) |
| **Process kill** (button + `POST /api/processes/{pid}/kill`) | Med | 2h | none | Confirm dialog client-side; localhost-only already guaranteed by bind |
| **Service restart** (systemctl --user restart) | Med | 2h | none | Only user units; guard against root units |
| **Sortable tables** (click header) | Med | 2h | none | 20-line sort state in dashboard.js |
| **Per-core CPU history** (data already sent, never charted) | Med | 1h | none | `cpu_per_core` field exists; render heatmap or small chart |
| **CPU model name** in footer | Low | 15min | none | `sys.cpus()[0].brand()` |
| **Alerts** (threshold → desktop notify or WS `Alert` message) | Med | 4h | none | CPU>90% for N ticks, disk>90%, temp>85°C |
| **Prometheus `/metrics`** | Med | 3h | none (hand-rolled text format) | exposes dashboard to Grafana |
| **History persistence** (ring buffer → JSON file on SIGTERM) | Low | 3h | none | Survive restarts, 24h retention |
| **Process pagination / server-side limit config** (hard truncate 50) | Low | 1h | none | Query param `?limit=` |
| **Config file** (port, intervals, thresholds) | Low | 3h | none | Simple TOML read, keep env override |
| **Light theme toggle** | Low | 1h | none | CSS vars already tokenized in `:root` |

---

## 4. Architectural Improvements

| Area | Current | Recommended | Effort |
|------|---------|-------------|--------|
| Graceful shutdown | none | `tokio::signal::ctrl_c()` + `axum::serve(...).with_graceful_shutdown()` | 30min |
| Port config | hard `8080` (bind addr is env-configurable, port is not — inconsistent) | `DASHBOARD_PORT` env, default 8080 | 15min |
| Subprocess timeouts | none — `systemctl`/`docker` calls can hang forever | `tokio::time::timeout(2s, ...)` or `Command::output` with kill-on-timeout | 1h |
| Port→PID lookup | stub (B1) | Parse `ss -tlnp` output (no new dep, no /proc fd scan), fallback `/proc/*/fd` inode match | 2–4h |
| Error envelopes | none (docs admit it) | Skip — localhost tool, adds nothing. Keep as-is | — |
| Health/version endpoint | none | `GET /api/health` → `{"version":"0.1.0"}` for systemd probes | 15min |

---

## 5. Frontend Enhancements

| Item | Value | Effort |
|------|-------|--------|
| Re-render on filter input (B3) | High | 30min |
| Mobile: tables overflow-x only; services grid OK; cards OK | Med | 2h (card view for tables <640px) |
| Toast/banner on WS disconnect beyond dot+text | Low | 30min |
| Relative time on "last update" | Low | 15min |
| Number formatting consistency (`net-total` vs cards) | Low | 15min |

---

## 6. DevOps / Operations

| Item | Status | Gap |
|------|--------|-----|
| systemd service | ✅ configured in AGENTS.md (hardened: NoNewPrivileges, ProtectSystem=strict) | Fine. Consider `CapabilityBoundingSet=` empty + `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK` |
| Tests | ❌ **zero** `#[cfg(test)]` in repo | Add unit tests for `parse_hex_ip`, `human_uptime`, `/proc/net/tcp` line parsing (pure functions — already testable per AGENTS.md rule) |
| CI | ❌ none | GitHub Actions: `cargo fmt --check && cargo clippy -- -D warnings && cargo test` |
| Dockerfile | ❌ none | 2-stage rust:alpine → distroless, ~5MB image |
| Release automation | ❌ none | cargo-release or tag-triggered CI build |
| Binary size | ~3MB claimed | `strip = true` + `lto = "fat"` + `codegen-units = 1` in `[profile.release]` → likely ~2MB |

---

## 7. Quick Wins (<1h each, do first)

1. B5 WS URL from `location.host` — 15min
2. Swap fields — 30min
3. B3 filter re-render — 30min
4. B4 Lagged handling (`Err(Lagged(n))` → log + continue) — 30min
5. CPU model in footer — 15min
6. Drop htmx + unused cargo features — 15min
7. Graceful shutdown — 30min
8. `DASHBOARD_PORT` env — 15min
9. `/api/health` — 15min
10. Release profile strip+lto — 15min

## 8. Strategic Investments (days+)

1. **sysinfo 0.33 migration** (unlocks temps fix, disk I/O, keeps deps current) — 1 day incl. regression testing
2. **Battery + GPU + per-disk** = the "next update" feature bundle — 1–2 days
3. **Tests + CI baseline** — 1 day
4. **axum 0.8 + edition 2024** — 0.5–1 day

## 9. Recommended Order (next update = v0.2)

```
1. Quick wins 1–10 (half day)
2. B1 port→PID via ss, B2 temps via Components, B6 IPv6, B7 lock scope (1 day)
3. sysinfo 0.33 + tokio/tower-http bumps (1 day)
4. Battery + swap + per-disk + per-core (1 day)
5. Tests for pure parsers + CI (1 day)
→ v0.2 tag. GPU, process kill, alerts → v0.3
```

---

## 10. Notes

- Uncommitted diff in `src/main.rs` (`DASHBOARD_BIND_ADDR`, default changed `0.0.0.0` → `127.0.0.1`) is a correct security fix and aligns with AGENTS.md — commit it. Update AGENTS.md "Do not change bind address" note since it is now env-overridable.
- `docs/api.md` already documents `temperatures: {}` — becomes truthful after B2.
- Port parsing of `/proc/net/tcp` assumes 8-hex IPv4; `parse_hex_ip` returns `0.0.0.0` for IPv6 rows — B6 fix must handle `parse_hex_ip6` too.