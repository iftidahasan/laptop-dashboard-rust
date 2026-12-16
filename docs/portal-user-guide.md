# Portal — Tunnel Hub User Guide

> **Quick start:** Open the **Portal** tab (press `P`) → click **+ New tunnel** → fill form → **Create tunnel** → click **Start**.

---

## What is Portal?

Portal exposes local services (running on your laptop) to the internet via **free tunnel providers**:

| Provider | Best for | Auth support | Custom domain |
|----------|----------|--------------|---------------|
| **ngrok** | HTTPS, inspect traffic | Basic, OAuth, IP allowlist | ✅ (paid/free tier) |
| **Cloudflare Quick Tunnel** | Free HTTPS, no account | Via Portal proxy (Basic, IP) | ❌ |
| **localhost.run** | SSH-based, instant | Via Portal proxy (Basic, IP) | Subdomain only |
| **bore** | Minimal TCP tunnel | Via Portal proxy (Basic, IP) | ❌ |

**Key features:**
- Tunnels **auto-start/stop** with their target systemd service
- **Multi-service routing**: one tunnel → multiple local ports via path prefixes
- **Per-tunnel auth**: none / basic / OAuth / IP allowlist
- **Expiry**: tunnels self-delete after TTL
- **Live traffic/health** + **QR codes** for mobile
- **Natural language commands**: type `"expose erp for 1h with basic auth user:pass"`

---

## UI Overview

```
┌─────────────────────────────────────────────────────────────┐
│ Portal  [3]  2 running · 1 starting                        │
├─────────────────────────────────────────────────────────────┤
│ [Table] [Cards] [Map]    ↻ Refresh    + New tunnel         │
│ ⌘ Ask Portal: "expose erp for 2h with password..." [Run]   │
│ Suggested: [9Remote] [Freeflow] [TexRP Preview] [Port 3000] │
├─────────────────────────────────────────────────────────────┤
│ Cards view (default on mobile)                              │
│ ┌─────────────────────────────────────────────────────────┐ │
│ │ erp                    ngrok  ● healthy  582ms         │ │
│ │ ngrok · 5000 → AsfErp                                    │ │
│ │ Requests/min 0.0  Errors 0  In/Out 0B/0B  Latency —    │ │
│ │ ████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░  │ │
│ │ https://unmoralistic-pedro...  [Start] [QR] [Copy] [✎] [🗑]│ │
│ └─────────────────────────────────────────────────────────┘ │
└─────────────────────────────────────────────────────────────┘
```

**Views (toggle, persisted):**
- **Table** — compact list, good for many tunnels
- **Cards** — rich: sparkline, metrics, actions (default on mobile ≤600px)
- **Map** — network diagram: services → tunnels → internet with animated health

---

## Creating a Tunnel

**Click + New tunnel** or press `Ctrl+K` → "New tunnel"

| Field | Required? | Notes |
|-------|-----------|-------|
| **Name** | ✅ | Lowercase slug (`a-z`, `0-9`, `-`, max 32). Used as tunnel ID. |
| **Provider** | ✅ | ngrok / Cloudflare / localhost.run / bore |
| **Target service** | | Pick a systemd user unit (auto-starts/stops with it) |
| **Local port** | ✅ | Port the service listens on (e.g., `5000`) |
| **Custom domain** | ngrok only | Your own domain (requires ngrok account) |
| **Subdomain** | localhost.run only | Desired subdomain (e.g., `myapp` → `https://myapp.lhr.life`) |
| **Access control** | | See **Auth types** below |
| **Expire after (min)** | | Optional TTL (max 43200 = 30 days). Tunnel self-deletes. |
| **Auto-start** | | Start when target service runs; restore on dashboard boot |
| **Routes** | | Add path prefixes → other local ports (multi-service) |

### Auth Types

| Type | Where enforced | Provider support | Config |
|------|----------------|------------------|--------|
| **None** | — | All | Public URL, no auth |
| **Basic auth** | ngrok: native<br>Others: Portal proxy | All | Username + password (min 8 chars for ngrok) |
| **OAuth** | ngrok only (native) | ngrok | Provider (Google/GitHub/…), optional client_id/secret |
| **IP allowlist** | ngrok: native<br>Cloudflare: Portal proxy (CF-Connecting-IP) | ngrok, Cloudflare | Allow CIDRs (one/line), optional Deny CIDRs |

### Multi-Service Routes

One tunnel can front multiple local services:

```
https://tunnel.trycloudflare.com/erp    →  localhost:5000
https://tunnel.trycloudflare.com/api   →  localhost:8080 (strip_prefix=true)
https://tunnel.trycloudflare.com/      →  localhost:3000 (catch-all)
```

- Longest prefix wins
- Auth applies to **all** routes
- Add/remove routes in the modal

---

## Managing Tunnels

| Action | How |
|--------|-----|
| **Start/Stop/Restart** | Card/Table: click button; or `Ctrl+K` → "Restart erp" |
| **Edit** | Click ✎ pencil icon |
| **Delete** | Click 🗑 trash (stops + removes) |
| **QR code** | Click QR → modal with SVG, copy URL, open in browser |
| **Copy URL** | Click Copy button |
| **Open in browser** | Click Open ↗ |
| **View events** | Click tunnel name → events log (not yet in UI; use API) |

---

## Natural Language Commands

Type in the **command bar** (or `Ctrl+K` → "Portal command"):

```
expose erp for 1 hour with basic auth user:pass1234
expose port 3000 via cloudflare for 30m
restart erp
stop all tunnels
list tunnels
delete tunnel test-tunnel
expose freeflow with oauth google
expose 9remote with ip allowlist 10.0.0.0/8
```

- Press **Run** → preview modal shows parsed intent (dry-run)
- Confirm → executes via `/api/portal/command`
- Supports: create, start, stop, restart, delete, list

---

## Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `P` | Open Portal tab |
| `Ctrl+K` | Command palette (includes Portal actions) |
| `?` | Help modal |
| `1`–`9` | Switch tabs by number |

---

## API Reference (for scripts)

```
GET    /api/portal/tunnels              # List all
POST   /api/portal/tunnels              # Create
GET    /api/portal/tunnels/:id          # Get one
PATCH  /api/portal/tunnels/:id          # Update
DELETE /api/portal/tunnels/:id          # Delete
POST   /api/portal/tunnels/:id/start    # Start
POST   /api/portal/tunnels/:id/stop     # Stop
POST   /api/portal/tunnels/:id/restart  # Restart
GET    /api/portal/tunnels/:id/stats    # Traffic stats (24h)
GET    /api/portal/tunnels/:id/events   # Event log
GET    /api/portal/tunnels/:id/qr       # QR code (SVG)
GET    /api/portal/providers            # Provider status
GET    /api/portal/suggestions          # Suggested services/ports
POST   /api/portal/command              # NL command (dry_run: true for preview)
```

All mutating endpoints require header: `X-Requested-With: fetch`

---

## Configuration Files

| File | Purpose | Permissions |
|------|---------|-------------|
| `~/.config/portal/ngrok.env` | `NGROK_AUTHTOKEN=...` | 600 |
| `~/.config/portal/telegram.env` | `PORTAL_TELEGRAM_BOT_TOKEN=...`<br>`PORTAL_TELEGRAM_CHAT_ID=...` | 600 |

Telegram alerts: tunnel down/recovered/expiry (deduped 10 min per tunnel/kind).

---

## Troubleshooting

| Symptom | Fix |
|---------|-----|
| Tunnel stuck "starting" | Check provider logs in events; kill stale provider process (`pkill ngrok`) |
| "Provider not ready" | Install binary; for ngrok add token to `~/.config/portal/ngrok.env` |
| OAuth fails | Only works with ngrok; leave client_id/secret blank to use ngrok's built-in app |
| IP allowlist ignored on Cloudflare | Ensure tunnel uses Cloudflare; Portal proxy validates `CF-Connecting-IP` |
| QR shows "no public URL" | Tunnel must be running with a public URL first |
| Mobile: cards only | Auto-switches to Cards view ≤600px; toggle in toolbar |

---

## Persistence

- Tunnels stored in SQLite: `~/.local/share/laptop-dashboard/portal.db`
- Survives reboots, dashboard restarts
- Legacy `asf-erp-ngrok.service` auto-migrated on first run

---

## Security Note

> **Terminal tab = real shell as your user (with sudo).**
> Anyone who can reach port 8080 gets full shell access.
> **Only expose on trusted networks (Tailscale, firewalled LAN).**
> Portal tunnels are separate — they only expose the specific local service.