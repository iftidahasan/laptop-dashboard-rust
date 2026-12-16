/* ============================================================
   Laptop Dashboard — frontend application
   No build step: plain ES2020, Chart.js from /static/vendor.
   ============================================================ */
'use strict';

const $ = (id) => document.getElementById(id);
const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const TABS = ['charts', 'processes', 'ports', 'services', 'apps', 'sensors', 'battery', 'disks', 'network', 'logs', 'system', 'control', 'terminal', 'portal'];
const MAX_TERMINALS = 8;
const TERM_KEYS = {
    esc: '\x1b',
    tab: '\t',
    ctrlc: '\x03',
    left: '\x1b[D',
    up: '\x1b[A',
    down: '\x1b[B',
    right: '\x1b[C',
    pipe: '|',
    tilde: '~',
    slash: '/',
    dash: '-',
};
const DEFAULT_SETTINGS = {
    theme: 'auto',
    width: 'wide',
    contrast: 'normal',
    retention: 86400,
    alertsEnabled: true,
    notifications: false,
    thresholds: { cpu: 90, mem: 85, disk: 90, temp: 80 },
};

const escapeHtml = (value) => String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');

const clamp = (value, min, max) => Math.min(max, Math.max(min, value));

function debounce(fn, ms = 150) {
    let timer;
    return (...args) => {
        clearTimeout(timer);
        timer = setTimeout(() => fn(...args), ms);
    };
}

function formatBytes(bytes) {
    const value = Number(bytes);
    if (!Number.isFinite(value) || value <= 0) return '0 B';
    if (value < 1024) return `${value.toFixed(0)} B`;
    const units = ['KB', 'MB', 'GB', 'TB', 'PB'];
    let size = value;
    let index = -1;
    while (size >= 1024 && index < units.length - 1) {
        size /= 1024;
        index += 1;
    }
    return `${size >= 100 ? size.toFixed(0) : size.toFixed(1)} ${units[index]}`;
}

const formatSpeed = (bytesPerSec) => `${formatBytes(bytesPerSec)}/s`;

function formatDuration(minutes) {
    if (!Number.isFinite(minutes)) return '—';
    const total = Math.max(0, Math.round(minutes));
    const h = Math.floor(total / 60);
    const m = total % 60;
    if (h >= 24) return `${Math.floor(h / 24)}d ${h % 24}h`;
    return h > 0 ? `${h}h ${m}m` : `${m}m`;
}

function hexToRgba(hex, alpha) {
    const value = (hex || '#58a6ff').replace('#', '');
    const full = value.length === 3 ? value.split('').map((c) => c + c).join('') : value;
    const num = parseInt(full, 16);
    const r = (num >> 16) & 255;
    const g = (num >> 8) & 255;
    const b = num & 255;
    return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function download(filename, content, type = 'text/plain') {
    const blob = content instanceof Blob ? content : new Blob([content], { type });
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = filename;
    document.body.appendChild(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function highlight(text, query) {
    const value = String(text ?? '');
    if (!query) return escapeHtml(value);
    const lower = value.toLowerCase();
    const needle = query.toLowerCase();
    if (!lower.includes(needle)) return escapeHtml(value);
    let out = '';
    let index = 0;
    while (index < value.length) {
        const found = lower.indexOf(needle, index);
        if (found === -1) {
            out += escapeHtml(value.slice(index));
            break;
        }
        out += escapeHtml(value.slice(index, found));
        out += `<mark>${escapeHtml(value.slice(found, found + needle.length))}</mark>`;
        index = found + needle.length;
    }
    return out;
}

function statusBadge(status) {
    const value = String(status || '').toLowerCase();
    let variant = 'badge-muted';
    if (/(fail|dead|zombie|error|exited|inactive)/.test(value)) variant = 'badge-red';
    else if (/(run|active|up |listen|established|charging|full)/.test(value)) variant = 'badge-green';
    else if (/(sleep|idle|wait|discharg|suspend|paused)/.test(value)) variant = 'badge-yellow';
    else if (/(stop|unknown|not)/.test(value)) variant = 'badge-muted';
    return `<span class="badge ${variant}">${escapeHtml(status || 'unknown')}</span>`;
}

class Dashboard {
    constructor() {
        this.ws = null;
        this.reconnectAttempts = 0;
        this.reconnectTimer = null;
        this.connected = false;
        this.settings = this.loadSettings();
        this.maxPoints = Math.max(120, Math.floor(this.settings.retention / 5));
        this.range = 900;
        this.activeTab = 'charts';
        this.modalOpen = null;
        this.pendingConfirm = null;
        this.chartsEnabled = typeof Chart !== 'undefined';
        this.charts = {};
        this.chartUpdateQueued = false;

        this.state = {
            system: null,
            details: null,
            resources: null,
            ports: [],
            processes: [],
            services: [],
            apps: [],
            sensors: null,
            battery: null,
            disks: [],
            network: null,
            tunnels: [],
        };

        this.portalView = localStorage.getItem('ld.portal.view') || 'cards';
        this.portalProviders = [];
        this.portalSuggestions = [];
        this.portalDefaultProvider = null;
        this.portalEditingId = null;

        this.history = {
            t: [],
            cpu: [],
            memUsed: [],
            memCached: [],
            memAvail: [],
            disk: [],
            netUp: [],
            netDown: [],
            temp: [],
            cores: [],
            battery: [],
        };
        this.batteryTime = [];

        this.filters = { proc: '', procUser: '', procMinCpu: 0, procMinMem: 0, tree: false, port: '', portProto: '', portState: '', svc: '', svcType: '', conn: '', connState: '', module: '' };
        this.sort = {
            processes: { key: 'cpu', dir: -1 },
            ports: { key: 'port', dir: 1 },
            services: { key: 'name', dir: 1 },
        };
        this.alerts = this.loadAlerts();
        this.alertCooldown = {};
        this.logLines = [];
        this.logTimer = null;
        this.paletteIndex = 0;
        this.paletteItems = [];
        this.lastAnnounce = 0;

        this.terminals = [];
        this.activeTermId = null;
        this.termCounter = 0;
        this.termPendingSeq = 0;
        this.termStatus = 'idle';
        this.termEncoder = new TextEncoder();
        this.termFitRaf = 0;
        this.termResizeObserver = null;
        this.termConfig = this.loadTermConfig();
        this.termFontSize = this.termConfig.fontSize
            || (window.matchMedia('(max-width: 720px)').matches ? 12 : 14);
        this.termFullscreen = false;
        this.termNativeFs = false;
        this.termSaveTimer = null;
        this.termSettingsWarned = false;
        this.termTouch = null;
        this.termLastTouchAt = 0;
        this.termLastPointerId = null;
        this.termSessionSaveTimer = null;
        this.termRestorePromise = null;
        this.termUnloading = false;
        const savedTermMeta = this.loadTermSessionMeta();
        savedTermMeta.sessions.forEach((entry) => {
            const n = Number(entry.number);
            if (Number.isFinite(n) && n > this.termCounter) this.termCounter = Math.floor(n);
        });
        this.init();
    }

    /* ---------------- Settings & theme ---------------- */

    loadSettings() {
        try {
            const parsed = JSON.parse(localStorage.getItem('ld.settings.v1') || '{}');
            return {
                ...DEFAULT_SETTINGS,
                ...parsed,
                thresholds: { ...DEFAULT_SETTINGS.thresholds, ...(parsed.thresholds || {}) },
            };
        } catch {
            return structuredClone(DEFAULT_SETTINGS);
        }
    }

    saveSettings() {
        try {
            localStorage.setItem('ld.settings.v1', JSON.stringify(this.settings));
        } catch {
            /* storage disabled */
        }
    }

    resolvedTheme() {
        if (this.settings.theme === 'auto') {
            return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
        }
        return this.settings.theme;
    }

    applyTheme() {
        const resolved = this.resolvedTheme();
        const root = document.documentElement;
        root.dataset.theme = resolved;
        root.dataset.width = this.settings.width;
        root.dataset.contrast = this.settings.contrast;
        document.querySelector('meta[name="theme-color"]')
            ?.setAttribute('content', resolved === 'dark' ? '#0b0f14' : '#f4f6f9');
        const themeButton = $('theme-btn');
        if (themeButton) {
            themeButton.textContent = resolved === 'dark' ? '☀️' : '🌙';
            themeButton.setAttribute('aria-label', `Switch to ${resolved === 'dark' ? 'light' : 'dark'} theme`);
            themeButton.title = `Switch to ${resolved === 'dark' ? 'light' : 'dark'} theme (T)`;
        }
        this.updateChartTheme();
        this.applyTerminalTheme();
    }

    toggleTheme() {
        this.settings.theme = this.resolvedTheme() === 'dark' ? 'light' : 'dark';
        this.saveSettings();
        this.applyTheme();
        this.syncSettingsForm();
        this.toast(`Theme: ${this.settings.theme}`, 'info');
    }

    /* ---------------- Boot ---------------- */

    init() {
        this.applyTheme();
        this.syncHeaderHeight();
        this.setupTerminal();
        this.setupTabs();
        this.setupFilters();
        this.setupSettings();
        this.setupModals();
        this.setupPalette();
        this.setupKeyboard();
        this.setupControlButtons();
        this.setupChartControls();
        this.setupLogControls();
        this.setupApps();
        this.setupPortal();
        this.initCharts();
        const resizeCharts = () => Object.values(this.charts).forEach((chart) => chart?.resize());
        window.addEventListener('resize', debounce(resizeCharts, 150), { passive: true });
        window.addEventListener('orientationchange', () => setTimeout(resizeCharts, 300));
        this.startClock();
        this.renderAlerts();
        if (this.settings.theme === 'auto') {
            window.matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => {
                if (this.settings.theme === 'auto') this.applyTheme();
            });
        }
        this.connectWS();
        $('footer-version').textContent = `v${this.settingsVersion || '0.1.0'} · local`;
    }

    syncHeaderHeight() {
        const header = document.querySelector('.app-header');
        if (!header) return;
        const apply = () => {
            // Keep this separate from --header-h: that token sets the header's
            // own min-height, so feeding the measured height back into it
            // would make the header grow on every ResizeObserver callback.
            document.documentElement.style.setProperty('--header-offset', `${Math.round(header.getBoundingClientRect().height)}px`);
        };
        apply();
        if (typeof ResizeObserver !== 'undefined') {
            new ResizeObserver(apply).observe(header);
        }
        window.addEventListener('resize', apply, { passive: true });
        window.addEventListener('orientationchange', apply);
    }

    startClock() {
        setInterval(() => {
            if (this.state.system) {
                const elapsed = Math.floor(Date.now() / 1000) - this.state.system.boot_time;
                $('uptime').textContent = `up ${this.uptimeHuman(elapsed)}`;
            }
        }, 30000);
    }

    uptimeHuman(seconds) {
        const days = Math.floor(seconds / 86400);
        const hours = Math.floor((seconds % 86400) / 3600);
        const minutes = Math.floor((seconds % 3600) / 60);
        const parts = [];
        if (days > 0) parts.push(`${days}d`);
        if (hours > 0) parts.push(`${hours}h`);
        parts.push(`${minutes}m`);
        return parts.join(' ');
    }

    /* ---------------- WebSocket ---------------- */

    connectWS() {
        const protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
        this.updateWSStatus('connecting');
        try {
            this.ws = new WebSocket(`${protocol}//${location.host}/ws`);
        } catch {
            this.scheduleReconnect();
            return;
        }

        this.ws.onopen = () => {
            this.connected = true;
            this.reconnectAttempts = 0;
            this.updateWSStatus('connected');
            $('reconnect-banner').classList.add('hidden');
        };

        this.ws.onmessage = (event) => {
            try {
                this.handleMessage(JSON.parse(event.data));
            } catch (error) {
                console.error('WS message error:', error);
            }
        };

        this.ws.onclose = () => {
            this.connected = false;
            this.updateWSStatus('disconnected');
            this.scheduleReconnect();
        };

        this.ws.onerror = () => {
            this.connected = false;
            this.updateWSStatus('disconnected');
        };
    }

    scheduleReconnect() {
        if (this.reconnectTimer) return;
        const delay = Math.min(1000 * 2 ** Math.min(this.reconnectAttempts, 5), 15000);
        this.reconnectAttempts += 1;
        $('reconnect-banner').classList.remove('hidden');
        $('reconnect-banner').textContent = `Connection lost — retrying in ${Math.round(delay / 1000)}s…`;
        this.reconnectTimer = setTimeout(() => {
            this.reconnectTimer = null;
            this.connectWS();
        }, delay);
    }

    updateWSStatus(state) {
        const container = $('ws-status');
        container.dataset.state = state;
        $('ws-text').textContent = state;
        if (state === 'connected') this.announce('Live connection restored');
    }

    announce(text) {
        const now = Date.now();
        if (now - this.lastAnnounce < 5000) return;
        this.lastAnnounce = now;
        $('live-region').textContent = text;
    }

    handleMessage(message) {
        switch (message.type) {
            case 'Init':
                this.handleInit(message.data);
                break;
            case 'Resources':
                this.handleResources(message.data);
                break;
            case 'Ports':
                this.state.ports = message.data || [];
                this.renderPorts();
                this.updatePortUsers();
                break;
            case 'Processes':
                this.state.processes = message.data || [];
                this.renderProcesses();
                break;
            case 'Services':
                this.state.services = message.data || [];
                this.renderServices();
                break;
            case 'Apps':
                this.state.apps = message.data || [];
                this.renderApps();
                break;
            case 'Sensors':
                this.state.sensors = message.data;
                this.renderSensors();
                break;
            case 'Battery':
                this.state.battery = message.data;
                this.renderBattery();
                break;
            case 'Disks':
                this.state.disks = message.data || [];
                this.renderDisks();
                break;
            case 'Network':
                this.state.network = message.data;
                this.renderNetwork();
                break;
            case 'SystemDetails':
                this.state.details = message.data;
                this.renderSystem();
                break;
            case 'Tunnels':
                this.state.tunnels = message.data || [];
                if (this.activeTab === 'portal') this.renderPortal();
                break;
            default:
                break;
        }
    }

    handleInit(data) {
        this.state.system = data.system;
        this.state.details = data.details;
        this.state.sensors = data.sensors;
        this.state.battery = data.battery;
        this.state.network = data.network;
        this.state.tunnels = data.tunnels || [];

        $('hostname').textContent = data.system?.hostname || 'unknown';
        $('uptime').textContent = `up ${data.system?.uptime_human || '—'}`;

        if (data.details) this.renderSystem();

        this.handleResources(data.resources);
        this.state.ports = data.ports || [];
        this.state.processes = data.processes || [];
        this.state.services = data.services || [];
        this.state.apps = data.apps || [];
        this.state.disks = data.disks || [];
        this.renderPorts();
        this.renderProcesses();
        this.renderServices();
        this.renderApps();
        this.renderSensors();
        this.renderBattery();
        this.renderDisks();
        this.renderNetwork();
        this.updatePortUsers();
        $$('.skeleton').forEach((el) => el.classList.remove('skeleton'));
        this.announce(`Connected to ${data.system?.hostname || 'host'}`);
    }

    /* ---------------- Resources ---------------- */

    handleResources(resource) {
        if (!resource) return;
        this.state.resources = resource;
        const r = resource;

        $('cpu-pct').textContent = `${r.cpu_percent.toFixed(1)}%`;
        $('ram-pct').textContent = `${r.memory_percent.toFixed(1)}%`;
        $('disk-pct').textContent = `${r.disk_percent.toFixed(1)}%`;
        $('load-avg').textContent = `${r.load_1m.toFixed(2)} ${r.load_5m.toFixed(2)} ${r.load_15m.toFixed(2)}`;
        $('cpu-cores').textContent = String(r.cpu_per_core.length);

        $('ram-used').textContent = formatBytes(r.memory_used_mb * 1024 * 1024);
        $('ram-total').textContent = formatBytes(r.memory_total_mb * 1024 * 1024);
        $('ram-swap').textContent = r.swap_total_mb > 0
            ? `${formatBytes(r.swap_used_mb * 1024 * 1024)} / ${formatBytes(r.swap_total_mb * 1024 * 1024)}`
            : 'none';
        $('disk-used').textContent = formatBytes(r.disk_used_gb * 1024 ** 3);
        $('disk-total').textContent = formatBytes(r.disk_total_gb * 1024 ** 3);

        const up = r.net_sent_mb_s * 1024 * 1024;
        const down = r.net_recv_mb_s * 1024 * 1024;
        $('net-up').textContent = formatSpeed(up);
        $('net-down').textContent = formatSpeed(down);
        $('net-total').textContent = formatSpeed(up + down);

        const temps = Object.values(r.temperatures || {}).filter((v) => v > 0);
        const maxTemp = temps.length ? Math.max(...temps) : null;
        $('cpu-temp').textContent = maxTemp !== null ? `${maxTemp.toFixed(1)}°C` : '—';

        // History (bounded by retention)
        const t = r.timestamp || Date.now() / 1000;
        this.pushHistory('t', t);
        this.pushHistory('cpu', r.cpu_percent);
        this.pushHistory('memUsed', r.memory_used_mb);
        this.pushHistory('memCached', r.memory_cached_mb);
        this.pushHistory('memAvail', Math.max(0, r.memory_total_mb - r.memory_used_mb - r.memory_cached_mb));
        this.pushHistory('disk', r.disk_percent);
        this.pushHistory('netUp', up);
        this.pushHistory('netDown', down);
        this.pushHistory('temp', maxTemp ?? 0);
        this.pushHistory('cores', Array.isArray(r.cpu_per_core) ? r.cpu_per_core : []);

        $('chart-cpu-now').textContent = `${r.cpu_percent.toFixed(1)}%`;
        $('chart-temp-now').textContent = maxTemp !== null ? `${maxTemp.toFixed(1)}°C` : '—';
        $('chart-mem-now').textContent = `${r.memory_percent.toFixed(1)}%`;
        $('chart-net-now').textContent = `↑${formatSpeed(up)} ↓${formatSpeed(down)}`;

        this.updateSparklines();
        this.scheduleChartUpdate();
        this.checkAlerts(r, maxTemp);
    }

    pushHistory(key, value) {
        const list = this.history[key];
        list.push(value);
        while (list.length > this.maxPoints) list.shift();
    }

    pushBatteryHistory(value) {
        this.history.battery.push(value);
        this.batteryTime.push(Date.now() / 1000);
        while (this.history.battery.length > this.maxPoints) {
            this.history.battery.shift();
            this.batteryTime.shift();
        }
    }

    trimHistory() {
        this.maxPoints = Math.max(120, Math.floor(this.settings.retention / 5));
        Object.entries(this.history).forEach(([key, list]) => {
            while (list.length > this.maxPoints) {
                list.shift();
                if (key === 'battery') this.batteryTime.shift();
            }
        });
    }

    seriesFor(key, seconds = this.range) {
        const times = this.history.t;
        const values = this.history[key];
        if (!times.length) return [];
        const cutoff = times[times.length - 1] - seconds;
        let start = 0;
        while (start < times.length && times[start] < cutoff) start += 1;
        return values.slice(start);
    }

    labelsFor(seconds = this.range) {
        const times = this.history.t;
        if (!times.length) return [];
        const cutoff = times[times.length - 1] - seconds;
        let start = 0;
        while (start < times.length && times[start] < cutoff) start += 1;
        return times.slice(start).map((value) => new Date(value * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }));
    }

    /* ---------------- Charts ---------------- */

    chartColors() {
        const styles = getComputedStyle(document.documentElement);
        const get = (name) => styles.getPropertyValue(name).trim();
        return {
            text: get('--text-muted') || '#94a3b8',
            grid: get('--grid-line') || 'rgba(148,163,184,0.08)',
            accent: get('--accent') || '#58a6ff',
            green: get('--green') || '#3fb950',
            yellow: get('--yellow') || '#d29922',
            red: get('--red') || '#f85149',
            purple: get('--purple') || '#a371f7',
            cyan: get('--cyan') || '#39c5cf',
            border: get('--border') || '#263241',
            bg: get('--bg-elevated') || '#12181f',
        };
    }

    initCharts() {
        if (!this.chartsEnabled) {
            $('chart-note').textContent = 'Chart.js failed to load — charts are unavailable, live values still work.';
            return;
        }
        const colors = this.chartColors();

        const spark = (canvasId, datasets, yMax = null, formatValue = (value) => `${Number(value).toFixed(1)}%`) => {
            const canvas = $(canvasId);
            if (!canvas) return null;
            return new Chart(canvas, {
                type: 'line',
                data: { labels: [], datasets },
                options: {
                    animation: false,
                    responsive: true,
                    maintainAspectRatio: false,
                    interaction: { mode: 'index', intersect: false },
                    plugins: {
                        legend: { display: false },
                        tooltip: {
                            displayColors: false,
                            callbacks: { label: (ctx) => formatValue(ctx.parsed.y) },
                        },
                    },
                    scales: { x: { display: false }, y: { display: false, min: 0, max: yMax ?? undefined } },
                    elements: { point: { radius: 0 }, line: { tension: 0.35, borderWidth: 2 } },
                },
            });
        };

        this.charts.sparkCpu = spark('cpu-chart', [{
            data: [], borderColor: colors.accent, backgroundColor: hexToRgba(colors.accent, 0.12), fill: true,
        }], 100);
        this.charts.sparkRam = spark('ram-chart', [{
            data: [], borderColor: colors.green, backgroundColor: hexToRgba(colors.green, 0.12), fill: true,
        }], 100);
        this.charts.sparkDisk = spark('disk-chart', [{
            data: [], borderColor: colors.yellow, backgroundColor: hexToRgba(colors.yellow, 0.12), fill: true,
        }], 100);
        this.charts.sparkNet = spark('net-chart', [
            { data: [], borderColor: colors.green, fill: false, label: 'up' },
            { data: [], borderColor: colors.red, fill: false, label: 'down' },
        ], undefined, (value) => formatSpeed(value));

        const baseLarge = {
            animation: false,
            responsive: true,
            maintainAspectRatio: false,
            interaction: { mode: 'index', intersect: false },
            plugins: {
                legend: { labels: { color: colors.text, boxWidth: 10, boxHeight: 10, usePointStyle: true, font: { size: 10 } } },
                tooltip: {
                    backgroundColor: colors.bg,
                    borderColor: colors.border,
                    borderWidth: 1,
                    titleColor: colors.text,
                    bodyColor: colors.text,
                    padding: 10,
                },
            },
            scales: {
                x: { ticks: { color: colors.text, maxTicksLimit: 8, font: { size: 10 } }, grid: { color: colors.grid } },
                y: { ticks: { color: colors.text, font: { size: 10 } }, grid: { color: colors.grid }, beginAtZero: true },
            },
            elements: { point: { radius: 0, hoverRadius: 3 }, line: { tension: 0.3, borderWidth: 2 } },
        };

        const large = (canvasId, datasets, yOptions = {}, tooltipUnit = '%', extraScales = {}) => {
            const canvas = $(canvasId);
            if (!canvas) return null;
            return new Chart(canvas, {
                type: 'line',
                data: { labels: [], datasets },
                options: {
                    ...baseLarge,
                    scales: {
                        ...baseLarge.scales,
                        y: { ...baseLarge.scales.y, ...yOptions },
                        ...extraScales,
                    },
                    plugins: {
                        ...baseLarge.plugins,
                        tooltip: {
                            ...baseLarge.plugins.tooltip,
                            callbacks: {
                                label: (ctx) => `${ctx.dataset.label || ''}: ${Number(ctx.parsed.y).toFixed(1)}${ctx.dataset.unit ?? tooltipUnit}`,
                            },
                        },
                    },
                },
            });
        };

        this.charts.cpu = large('cpu-chart-lg', [
            {
                label: 'CPU %', data: [], borderColor: colors.accent, backgroundColor: hexToRgba(colors.accent, 0.16), fill: true, yAxisID: 'y', unit: '%',
            },
            {
                label: 'Temperature', data: [], borderColor: colors.red, backgroundColor: hexToRgba(colors.red, 0.10), fill: false, yAxisID: 'y1', unit: '°C',
            },
        ], { max: 100, min: 0 }, '%', {
            y1: {
                position: 'right',
                beginAtZero: false,
                min: 20,
                max: 100,
                ticks: { color: colors.text, font: { size: 10 }, callback: (value) => `${value}°C` },
                grid: { drawOnChartArea: false },
            },
        });

        this.charts.mem = large('mem-chart-lg', [
            { label: 'Used', data: [], borderColor: colors.green, backgroundColor: hexToRgba(colors.green, 0.28), fill: true, stack: 'mem' },
            { label: 'Cached', data: [], borderColor: colors.yellow, backgroundColor: hexToRgba(colors.yellow, 0.22), fill: true, stack: 'mem' },
            { label: 'Available', data: [], borderColor: colors.text, backgroundColor: hexToRgba(colors.text, 0.12), fill: true, stack: 'mem' },
        ], { stacked: true }, ' MB');

        this.charts.net = large('net-chart-lg', [
            { label: 'Up', data: [], borderColor: colors.green, backgroundColor: hexToRgba(colors.green, 0.25), fill: true, stack: 'net' },
            { label: 'Down', data: [], borderColor: colors.red, backgroundColor: hexToRgba(colors.red, 0.22), fill: true, stack: 'net' },
        ], { stacked: true }, ' MB/s');

        this.charts.disk = large('disk-chart-lg', [{
            label: 'Disk %', data: [], borderColor: colors.yellow, backgroundColor: hexToRgba(colors.yellow, 0.16), fill: true,
        }], { max: 100, min: 0 });

        this.charts.cores = large('core-chart-lg', [], { max: 100, min: 0 });

        this.charts.battery = large('battery-chart', [{
            label: 'Charge %', data: [], borderColor: colors.green, backgroundColor: hexToRgba(colors.green, 0.16), fill: true,
        }], { max: 100, min: 0 });

        this.updateChartTheme();
    }

    updateChartTheme() {
        if (!this.chartsEnabled) return;
        const colors = this.chartColors();
        const setScale = (chart, key, extra = {}) => {
            chart.options.scales[key].ticks.color = colors.text;
            chart.options.scales[key].grid.color = colors.grid;
            Object.assign(chart.options.scales[key], extra);
        };
        const setLegend = (chart) => {
            chart.options.plugins.legend.labels.color = colors.text;
            chart.options.plugins.tooltip.backgroundColor = colors.bg;
            chart.options.plugins.tooltip.borderColor = colors.border;
            chart.options.plugins.tooltip.titleColor = colors.text;
            chart.options.plugins.tooltip.bodyColor = colors.text;
        };
        [this.charts.cpu, this.charts.mem, this.charts.net, this.charts.disk, this.charts.cores, this.charts.battery]
            .filter(Boolean)
            .forEach((chart) => {
                setScale(chart, 'x');
                setScale(chart, 'y');
                if (chart.options.scales.y1) {
                    setScale(chart, 'y1');
                    chart.options.scales.y1.grid.drawOnChartArea = false;
                }
                setLegend(chart);
                chart.update('none');
            });
        Object.entries(this.charts).forEach(([key, chart]) => {
            if (!chart || key.startsWith('spark')) return;
        });
        // Re-tint filled datasets so charts remain readable in both themes.
        const tints = {
            cpu: colors.accent, mem: colors.green, net: colors.green,
            disk: colors.yellow, battery: colors.green,
        };
        if (this.charts.cpu) {
            this.charts.cpu.data.datasets[0].backgroundColor = hexToRgba(colors.accent, 0.16);
            this.charts.cpu.data.datasets[1].backgroundColor = hexToRgba(colors.red, 0.10);
            this.charts.cpu.data.datasets[0].borderColor = colors.accent;
            this.charts.cpu.data.datasets[1].borderColor = colors.red;
        }
        if (this.charts.mem) {
            this.charts.mem.data.datasets[0].backgroundColor = hexToRgba(colors.green, 0.28);
            this.charts.mem.data.datasets[1].backgroundColor = hexToRgba(colors.yellow, 0.22);
            this.charts.mem.data.datasets[2].backgroundColor = hexToRgba(colors.text, 0.12);
        }
        if (this.charts.net) {
            this.charts.net.data.datasets[0].backgroundColor = hexToRgba(colors.green, 0.25);
            this.charts.net.data.datasets[1].backgroundColor = hexToRgba(colors.red, 0.22);
        }
        if (this.charts.disk) this.charts.disk.data.datasets[0].backgroundColor = hexToRgba(colors.yellow, 0.16);
        if (this.charts.battery) this.charts.battery.data.datasets[0].backgroundColor = hexToRgba(colors.green, 0.16);
        Object.keys(tints).forEach((key) => this.charts[key]?.update('none'));
        [this.charts.sparkCpu, this.charts.sparkRam, this.charts.sparkDisk, this.charts.sparkNet]
            .filter(Boolean)
            .forEach((chart) => {
                if (chart === this.charts.sparkCpu) chart.data.datasets[0].borderColor = colors.accent;
                if (chart === this.charts.sparkRam) chart.data.datasets[0].borderColor = colors.green;
                if (chart === this.charts.sparkDisk) chart.data.datasets[0].borderColor = colors.yellow;
                if (chart === this.charts.sparkNet) {
                    chart.data.datasets[0].borderColor = colors.green;
                    chart.data.datasets[1].borderColor = colors.red;
                }
                chart.update('none');
            });
    }

    updateSparklines() {
        if (!this.chartsEnabled) return;
        const tail = 60;
        const cpu = this.history.cpu.slice(-tail);
        const ram = this.history.memUsed.slice(-tail).map((used, index) => {
            const total = this.state.resources?.memory_total_mb || 1;
            return (used / total) * 100;
        });
        const disk = this.history.disk.slice(-tail);
        const netUp = this.history.netUp.slice(-tail);
        const netDown = this.history.netDown.slice(-tail);
        const labels = cpu.map((_, index) => String(index));
        const set = (chart, datasets, labelsIn) => {
            if (!chart) return;
            chart.data.labels = labelsIn;
            chart.data.datasets.forEach((dataset, datasetIndex) => {
                dataset.data = datasets[datasetIndex] || [];
            });
            chart.update('none');
        };
        set(this.charts.sparkCpu, [cpu], labels);
        set(this.charts.sparkRam, [ram], labels);
        set(this.charts.sparkDisk, [disk], labels);
        set(this.charts.sparkNet, [netUp, netDown], labels);
    }

    scheduleChartUpdate() {
        if (this.chartUpdateQueued) return;
        this.chartUpdateQueued = true;
        requestAnimationFrame(() => {
            this.chartUpdateQueued = false;
            this.updateLargeCharts();
        });
    }

    updateLargeCharts() {
        if (!this.chartsEnabled) return;
        const labels = this.labelsFor();
        const update = (chart, seriesList) => {
            if (!chart) return;
            chart.data.labels = labels;
            chart.data.datasets.forEach((dataset, index) => {
                dataset.data = seriesList[index] || [];
            });
            chart.update('none');
        };

        const loadSeries = this.seriesFor('cpu');
        const tempSeries = this.seriesFor('temp').map((v) => (v > 0 ? v : null));
        update(this.charts.cpu, [loadSeries, tempSeries]);
        update(this.charts.mem, [this.seriesFor('memUsed'), this.seriesFor('memCached'), this.seriesFor('memAvail')]);
        update(this.charts.net, [this.seriesFor('netUp').map((v) => v / 1024 / 1024), this.seriesFor('netDown').map((v) => v / 1024 / 1024)]);
        update(this.charts.disk, [this.seriesFor('disk')]);

        // Per-core chart
        const coreToggle = $('core-toggle');
        const coreCard = $('core-chart-card');
        if (coreToggle?.checked && this.charts.cores) {
            coreCard.classList.remove('hidden');
            const times = this.history.t;
            const cutoff = times.length ? times[times.length - 1] - this.range : 0;
            let start = 0;
            while (start < times.length && times[start] < cutoff) start += 1;
            const samples = this.history.cores.slice(start);
            const coreCount = samples.reduce((max, cores) => Math.max(max, cores.length), 0);
            const palette = [this.chartColors().accent, this.chartColors().green, this.chartColors().yellow, this.chartColors().red, this.chartColors().purple, this.chartColors().cyan];
            const datasets = [];
            for (let core = 0; core < coreCount; core += 1) {
                datasets.push({
                    label: `c${core}`,
                    data: samples.map((cores) => cores[core] ?? null),
                    borderColor: palette[core % palette.length],
                    borderWidth: 1,
                    pointRadius: 0,
                    tension: 0.25,
                    fill: false,
                });
            }
            this.charts.cores.data.labels = this.labelsFor();
            this.charts.cores.data.datasets = datasets;
            this.charts.cores.update('none');
        } else if (coreCard) {
            coreCard.classList.add('hidden');
        }

        const buffered = this.history.t.length;
        $('chart-note').textContent = `Buffered ${buffered} samples (${this.settings.retention / 3600}h max) · showing ${this.range >= 3600 ? `${this.range / 3600}h` : `${this.range / 60}m`} window.`;
    }

    setupChartControls() {
        $('chart-range').addEventListener('click', (event) => {
            const button = event.target.closest('[data-range]');
            if (!button) return;
            this.range = Number(button.dataset.range);
            $$('#chart-range [data-range]').forEach((element) => {
                element.setAttribute('aria-pressed', String(element === button));
            });
            this.updateLargeCharts();
        });

        $('core-toggle').addEventListener('change', () => this.updateLargeCharts());

        $$('[data-export]').forEach((button) => {
            button.addEventListener('click', () => this.exportChart(button.dataset.export));
        });

        $('export-csv').addEventListener('click', () => this.exportCsv());
    }

    exportChart(key) {
        const map = { cpu: 'cpu', mem: 'mem', net: 'net', disk: 'disk', cores: 'cores' };
        const chart = this.charts[map[key]];
        if (!chart) {
            this.toast('Chart not available', 'warn');
            return;
        }
        const link = document.createElement('a');
        link.download = `dashboard-${key}-${new Date().toISOString().slice(0, 19).replaceAll(':', '')}.png`;
        link.href = chart.toBase64Image();
        link.click();
        this.toast(`Exported ${key} chart as PNG`, 'success');
    }

    exportCsv() {
        const times = this.history.t;
        if (!times.length) {
            this.toast('No history to export yet', 'warn');
            return;
        }
        const cutoff = times[times.length - 1] - this.range;
        let start = 0;
        while (start < times.length && times[start] < cutoff) start += 1;
        const header = 'timestamp,iso,cpu_percent,memory_used_mb,memory_cached_mb,memory_available_mb,disk_percent,net_up_bytes_s,net_down_bytes_s,cpu_temp_c';
        const rows = times.slice(start).map((time, index) => {
            const i = start + index;
            return [
                time,
                new Date(time * 1000).toISOString(),
                this.history.cpu[i]?.toFixed(2) ?? '',
                this.history.memUsed[i]?.toFixed(1) ?? '',
                this.history.memCached[i]?.toFixed(1) ?? '',
                this.history.memAvail[i]?.toFixed(1) ?? '',
                this.history.disk[i]?.toFixed(2) ?? '',
                this.history.netUp[i]?.toFixed(0) ?? '',
                this.history.netDown[i]?.toFixed(0) ?? '',
                this.history.temp[i]?.toFixed(1) ?? '',
            ].join(',');
        });
        download(`dashboard-${Date.now()}.csv`, [header, ...rows].join('\n'), 'text/csv');
        this.toast(`Exported ${rows.length} rows as CSV`, 'success');
    }

    /* ---------------- Tabs ---------------- */

    setupTabs() {
        this.tabButtons = $$('.tabbar [role="tab"]');
        this.tabButtons.forEach((button, index) => {
            button.addEventListener('click', () => this.switchTab(button.dataset.tab));
            button.addEventListener('keydown', (event) => {
                if (!['ArrowRight', 'ArrowLeft', 'Home', 'End'].includes(event.key)) return;
                event.preventDefault();
                let next = index;
                if (event.key === 'ArrowRight') next = (index + 1) % this.tabButtons.length;
                if (event.key === 'ArrowLeft') next = (index - 1 + this.tabButtons.length) % this.tabButtons.length;
                if (event.key === 'Home') next = 0;
                if (event.key === 'End') next = this.tabButtons.length - 1;
                this.tabButtons[next].focus();
                this.switchTab(this.tabButtons[next].dataset.tab);
            });
        });
        const initial = TABS.includes(location.hash.slice(1)) ? location.hash.slice(1) : 'charts';
        this.switchTab(initial);
        window.addEventListener('hashchange', () => {
            const tab = location.hash.slice(1);
            if (TABS.includes(tab) && tab !== this.activeTab) this.switchTab(tab);
        });
    }

    scrollTabIntoView(button) {
        const bar = button?.parentElement;
        if (!bar) return;
        const pad = 8;
        const barRect = bar.getBoundingClientRect();
        const btnRect = button.getBoundingClientRect();
        if (btnRect.left < barRect.left + pad) {
            bar.scrollBy({ left: btnRect.left - barRect.left - pad, behavior: 'smooth' });
        } else if (btnRect.right > barRect.right - pad) {
            bar.scrollBy({ left: btnRect.right - barRect.right + pad, behavior: 'smooth' });
        }
    }

    async switchTab(tab) {
        if (!TABS.includes(tab)) return;
        if (this.termFullscreen && tab !== 'terminal') this.exitTermFullscreen();
        this.activeTab = tab;
        this.tabButtons.forEach((button) => {
            const selected = button.dataset.tab === tab;
            button.setAttribute('aria-selected', String(selected));
            button.tabIndex = selected ? 0 : -1;
            if (selected) this.scrollTabIntoView(button);
        });
        TABS.forEach((name) => {
            const panel = $(`tab-${name}`);
            if (panel) panel.hidden = name !== tab;
        });
        if (tab === 'logs') {
            this.loadLogs();
            this.startLogAuto();
        } else {
            this.stopLogAuto();
        }
        if (tab === 'terminal') {
            requestAnimationFrame(() => {
                this.updateTermViewport();
                const session = this.getActiveTerminal();
                if (session) {
                    this.fitTerminal(session);
                    this.focusTerminal(session);
                }
            });
        }
        if (tab === 'battery' || tab === 'charts') {
            requestAnimationFrame(() => {
                Object.values(this.charts).forEach((chart) => chart?.resize());
            });
        }
        if (tab === 'portal') {
            if (!this.portalProviders.length) await this.loadPortalProvidersAndSuggestions();
            this.renderPortal();
            // Auto-switch to cards view on mobile
            if (window.matchMedia('(max-width: 600px)').matches) {
                this.portalView = 'cards';
                localStorage.setItem('ld.portal.view', 'cards');
                this.renderPortal();
            }
        }
        history.replaceState(null, '', `#${tab}`);
    }

    /* ---------------- Processes ---------------- */

    setupFilters() {
        const procSearch = $('proc-search');
        procSearch.addEventListener('input', debounce(() => {
            this.filters.proc = procSearch.value.trim().toLowerCase();
            this.renderProcesses();
        }, 120));
        $('proc-user').addEventListener('change', (event) => {
            this.filters.procUser = event.target.value;
            this.renderProcesses();
        });
        $('proc-tree').addEventListener('change', (event) => {
            this.filters.tree = event.target.checked;
            this.renderProcesses();
        });
        const minFilter = (id, key) => {
            const input = $(id);
            input.addEventListener('input', debounce(() => {
                this.filters[key] = clamp(Number(input.value) || 0, 0, 100);
                this.renderProcesses();
            }, 150));
        };
        minFilter('proc-min-cpu', 'procMinCpu');
        minFilter('proc-min-mem', 'procMinMem');

        const portSearch = $('port-search');
        portSearch.addEventListener('input', debounce(() => {
            this.filters.port = portSearch.value.trim().toLowerCase();
            this.renderPorts();
        }, 120));
        $('port-proto').addEventListener('change', (event) => {
            this.filters.portProto = event.target.value;
            this.renderPorts();
        });
        $('port-state').addEventListener('change', (event) => {
            this.filters.portState = event.target.value;
            this.renderPorts();
        });

        const svcSearch = $('svc-search');
        svcSearch.addEventListener('input', debounce(() => {
            this.filters.svc = svcSearch.value.trim().toLowerCase();
            this.renderServices();
        }, 120));
        $('svc-type').addEventListener('change', (event) => {
            this.filters.svcType = event.target.value;
            this.renderServices();
        });

        $('conn-search').addEventListener('input', debounce(() => {
            this.filters.conn = $('conn-search').value.trim().toLowerCase();
            this.renderConnections();
        }, 120));
        $('conn-state').addEventListener('change', (event) => {
            this.filters.connState = event.target.value;
            this.renderConnections();
        });

        $('module-search').addEventListener('input', debounce(() => {
            this.filters.module = $('module-search').value.trim().toLowerCase();
            this.renderModules();
        }, 120));

        $$('#processes-table th.sortable').forEach((header) => {
            header.addEventListener('click', () => {
                const key = header.dataset.sort;
                const sort = this.sort.processes;
                sort.dir = sort.key === key ? -sort.dir : (['name', 'user', 'status'].includes(key) ? 1 : -1);
                sort.key = key;
                this.updateSortIndicators('#processes-table', sort);
                this.renderProcesses();
            });
        });
        $$('#ports-table th.sortable').forEach((header) => {
            header.addEventListener('click', () => {
                const key = header.dataset.sort;
                const sort = this.sort.ports;
                sort.dir = sort.key === key ? -sort.dir : (['local', 'process'].includes(key) ? 1 : 1);
                sort.key = key;
                this.updateSortIndicators('#ports-table', sort);
                this.renderPorts();
            });
        });
        $$('#services-table th.sortable').forEach((header) => {
            header.addEventListener('click', () => {
                const key = header.dataset.sort;
                const sort = this.sort.services;
                sort.dir = sort.key === key ? -sort.dir : 1;
                sort.key = key;
                this.updateSortIndicators('#services-table', sort);
                this.renderServices();
            });
        });

        document.addEventListener('click', (event) => {
            const kill = event.target.closest('[data-kill-pid]');
            if (kill) {
                const pid = Number(kill.dataset.killPid);
                const name = kill.dataset.killName || `PID ${pid}`;
                const signal = kill.dataset.signal || $('proc-signal')?.value || 'TERM';
                this.confirmKill(pid, name, signal);
                return;
            }
            const svc = event.target.closest('[data-svc-action]');
            if (svc) {
                this.serviceAction(svc.dataset.svcName, svc.dataset.svcType, svc.dataset.svcAction);
                return;
            }
            const logs = event.target.closest('[data-svc-logs]');
            if (logs) {
                this.openServiceLogs(logs.dataset.svcName, logs.dataset.svcType);
            }
        });
    }

    updateSortIndicators(selector, sort) {
        $$(`${selector} th.sortable`).forEach((header) => {
            const active = header.dataset.sort === sort.key;
            header.setAttribute('aria-sort', active ? (sort.dir > 0 ? 'ascending' : 'descending') : 'none');
            const arrow = header.querySelector('.sort-arrow');
            if (arrow) arrow.textContent = active ? (sort.dir > 0 ? '↑' : '↓') : '↕';
        });
    }

    sortRows(rows, sort, accessors) {
        const accessor = accessors[sort.key] || ((row) => row[sort.key]);
        return rows.sort((a, b) => {
            const av = accessor(a);
            const bv = accessor(b);
            if (typeof av === 'number' || typeof bv === 'number') {
                return (Number(av) - Number(bv)) * sort.dir;
            }
            return String(av ?? '').localeCompare(String(bv ?? ''), undefined, { numeric: true }) * sort.dir;
        });
    }

    processMatches(process, query) {
        if (!query) return true;
        return `${process.pid} ${process.name} ${process.cmdline} ${process.username}`.toLowerCase().includes(query);
    }

    renderProcesses() {
        const tbody = document.querySelector('#processes-table tbody');
        if (!tbody) return;
        const query = this.filters.proc;
        const user = this.filters.procUser;
        const minCpu = this.filters.procMinCpu;
        const minMem = this.filters.procMinMem;
        const passes = (process) =>
            (!user || process.username === user) &&
            process.cpu_percent >= minCpu &&
            process.memory_percent >= minMem;

        let rows = this.state.processes.filter((process) =>
            passes(process) && this.processMatches(process, query));

        if (!this.filters.tree) {
            const accessors = {
                pid: (p) => p.pid,
                name: (p) => p.name.toLowerCase(),
                cpu: (p) => p.cpu_percent,
                mem: (p) => p.memory_percent,
                mem_mb: (p) => p.memory_mb,
                user: (p) => p.username,
                status: (p) => p.status,
            };
            rows = this.sortRows(rows, this.sort.processes, accessors);
            tbody.innerHTML = rows.map((process) => this.processRow(process, 0, query)).join('');
        } else {
            const all = this.state.processes.filter((process) => (!user || process.username === user) && passes(process));
            const tree = this.buildTree(all, (process) => this.processMatches(process, query));
            tbody.innerHTML = tree.map(({ process, depth }) => this.processRow(process, depth, query)).join('');
            rows = tree.map((entry) => entry.process);
        }

        if (!rows.length) {
            tbody.innerHTML = `<tr><td colspan="9"><div class="empty"><span class="empty-icon">🔍</span><span>${this.state.processes.length ? 'No processes match the current filter.' : 'Waiting for process data…'}</span></div></td></tr>`;
        }
        $('proc-count').textContent = String(this.state.processes.length);
    }

    buildTree(processes, matches) {
        const byPid = new Map();
        processes.forEach((process) => byPid.set(process.pid, { process, children: [] }));
        const roots = [];
        byPid.forEach((node) => {
            const parent = byPid.get(node.process.parent_pid);
            if (parent && parent !== node) parent.children.push(node);
            else roots.push(node);
        });
        const visible = (node) => matches(node.process) || node.children.some(visible);
        const output = [];
        const walk = (node, depth) => {
            if (!visible(node)) return;
            output.push({ process: node.process, depth });
            node.children
                .sort((a, b) => b.process.cpu_percent - a.process.cpu_percent)
                .forEach((child) => walk(child, depth + 1));
        };
        roots.sort((a, b) => b.process.cpu_percent - a.process.cpu_percent).forEach((root) => walk(root, 0));
        return output;
    }

    processRow(process, depth, query) {
        const indent = depth > 0 ? `<span class="muted mono" style="padding-left:${depth * 12}px">└ </span>` : '';
        const canKill = process.pid > 1;
        const cpuTone = process.cpu_percent > 80 ? 'tone-red' : process.cpu_percent > 40 ? 'tone-yellow' : '';
        const memTone = process.memory_percent > 50 ? 'tone-yellow' : '';
        return `<tr>
            <td class="mono">${process.pid}</td>
            <td>${indent}${highlight(process.name, query)}</td>
            <td class="num mono ${cpuTone}">${process.cpu_percent.toFixed(1)}</td>
            <td class="num mono ${memTone}">${process.memory_percent.toFixed(1)}</td>
            <td class="num mono col-mid">${process.memory_mb.toFixed(1)}</td>
            <td class="col-mid">${escapeHtml(process.username || '—')}</td>
            <td class="col-low">${statusBadge(process.status)}</td>
            <td class="command col-low" title="${escapeHtml(process.cmdline)}">${highlight(process.cmdline || '—', query)}</td>
            <td class="num"><div class="row-actions">
                ${canKill ? `<button class="btn btn-sm btn-danger" type="button" data-kill-pid="${process.pid}" data-kill-name="${escapeHtml(process.name)}" aria-label="Kill ${escapeHtml(process.name)} (PID ${process.pid})" title="Kill (SIG${escapeHtml($('proc-signal')?.value || 'TERM')})">Kill</button>` : ''}
            </div></td>
        </tr>`;
    }

    updatePortUsers() {
        const select = $('proc-user');
        if (!select) return;
        const current = select.value;
        const users = [...new Set(this.state.processes.map((process) => process.username).filter(Boolean))].sort();
        select.innerHTML = `<option value="">All users</option>${users.map((user) => `<option value="${escapeHtml(user)}"${user === current ? ' selected' : ''}>${escapeHtml(user)}</option>`).join('')}`;
    }

    confirmKill(pid, name, signal) {
        this.confirm(
            'Kill process?',
            `Send SIG${signal} to “${name}” (PID ${pid})? Unsaved work in this process will be lost.`,
            async () => {
                try {
                    const response = await fetch('/api/process/kill', {
                        method: 'POST',
                        headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                        body: JSON.stringify({ pid, signal }),
                    });
                    const result = await response.json();
                    this.toast(result.message, result.success ? 'success' : 'error');
                    if (result.success) setTimeout(() => this.refreshTab(), 800);
                } catch (error) {
                    this.toast(`Kill failed: ${error.message}`, 'error');
                }
            },
        );
    }

    /* ---------------- Ports ---------------- */

    renderPorts() {
        const tbody = document.querySelector('#ports-table tbody');
        if (!tbody) return;
        const query = this.filters.port;
        const proto = this.filters.portProto;
        const state = this.filters.portState;
        let rows = this.state.ports.filter((port) => {
            if (proto && port.protocol !== proto) return false;
            if (state && port.state !== state) return false;
            if (!query) return true;
            return `${port.port} ${port.protocol} ${port.process_name} ${port.command} ${port.service_name} ${port.username}`.toLowerCase().includes(query);
        });
        const accessors = {
            port: (p) => p.port,
            local: (p) => p.local_address,
            pid: (p) => p.pid,
            process: (p) => p.process_name.toLowerCase(),
        };
        rows = this.sortRows(rows, this.sort.ports, accessors);

        tbody.innerHTML = rows.map((port) => `<tr>
            <td class="mono">${port.port}</td>
            <td class="muted small">${escapeHtml(port.service_name || '—')}</td>
            <td><span class="badge ${port.protocol === 'tcp' ? 'badge-blue' : 'badge-purple'}">${port.protocol.toUpperCase()}</span></td>
            <td class="mono col-mid">${escapeHtml(port.local_address)}</td>
            <td class="mono col-low">${port.pid || '—'}</td>
            <td>${highlight(port.process_name || '—', query)}</td>
            <td class="col-low mono">${escapeHtml(port.username || '—')}</td>
            <td class="command col-low" title="${escapeHtml(port.command)}">${highlight(port.command || '—', query)}</td>
            <td class="num"><div class="row-actions">
                ${port.pid > 1 ? `<button class="btn btn-sm btn-danger" type="button" data-kill-pid="${port.pid}" data-kill-name="${escapeHtml(port.process_name || 'process')} on port ${port.port}" data-signal="${$('port-signal')?.value || 'TERM'}" aria-label="Kill process on port ${port.port}">Kill</button>` : ''}
            </div></td>
        </tr>`).join('');

        if (!rows.length) {
            tbody.innerHTML = `<tr><td colspan="9"><div class="empty"><span class="empty-icon">🔌</span><span>${this.state.ports.length ? 'No ports match the current filter.' : 'No listening ports found.'}</span></div></td></tr>`;
        }
        $('port-count').textContent = String(this.state.ports.length);
    }

    /* ---------------- Services ---------------- */

    renderServices() {
        const tbody = document.querySelector('#services-table tbody');
        if (!tbody) return;
        const query = this.filters.svc;
        const type = this.filters.svcType;
        let rows = this.state.services.filter((service) => {
            if (type && service.service_type !== type) return false;
            if (!query) return true;
            return `${service.name} ${service.status} ${service.description}`.toLowerCase().includes(query);
        });
        rows = this.sortRows(rows, this.sort.services, {
            name: (s) => s.name.toLowerCase(),
            status: (s) => s.status.toLowerCase(),
        });

        tbody.innerHTML = rows.map((service) => {
            const actions = service.service_type === 'docker'
                ? ['start', 'stop', 'restart', 'rm']
                : ['start', 'stop', 'restart', 'enable', 'disable'];
            return `<tr>
                <td class="mono">${highlight(service.name, query)}</td>
                <td><span class="badge ${service.service_type === 'docker' ? 'badge-purple' : 'badge-blue'}">${service.service_type}</span></td>
                <td>${statusBadge(service.status)}</td>
                <td class="command col-low" title="${escapeHtml(service.description)}">${highlight(service.description || '—', query)}</td>
                <td class="num"><div class="row-actions">
                    ${actions.map((action) => `<button class="btn btn-sm" type="button" data-svc-action="${action}" data-svc-name="${escapeHtml(service.name)}" data-svc-type="${service.service_type}" title="${action} ${escapeHtml(service.name)}">${action}</button>`).join('')}
                    <button class="btn btn-sm" type="button" data-svc-logs data-svc-name="${escapeHtml(service.name)}" data-svc-type="${service.service_type}">logs</button>
                </div></td>
            </tr>`;
        }).join('');

        if (!rows.length) {
            tbody.innerHTML = `<tr><td colspan="5"><div class="empty"><span class="empty-icon">🧰</span><span>${this.state.services.length ? 'No services match the current filter.' : 'No systemd units or containers found.'}</span></div></td></tr>`;
        }
        $('svc-count').textContent = String(this.state.services.length);
    }

    async serviceAction(name, type, action) {
        const dangerous = action === 'stop' || action === 'rm';
        const run = async () => {
            try {
                const response = await fetch('/api/service/action', {
                    method: 'POST',
                    headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                    body: JSON.stringify({ name, service_type: type, action }),
                });
                const result = await response.json();
                this.toast(result.message, result.success ? 'success' : 'error');
                if (result.success) {
                    const services = await fetch('/api/services').then((res) => res.json());
                    this.state.services = services;
                    this.renderServices();
                }
            } catch (error) {
                this.toast(`Service action failed: ${error.message}`, 'error');
            }
        };
        if (dangerous) {
            this.confirm(`${action} ${name}?`, `This will ${action} “${name}” (${type}). Continue?`, run);
        } else {
            run();
        }
    }

    async openServiceLogs(name, type) {
        $('logs-title').textContent = `Logs — ${name}`;
        $('service-logs-output').textContent = 'Loading…';
        this.showModal('logs-modal');
        try {
            const source = type === 'docker' ? 'docker' : 'journal';
            const params = new URLSearchParams({ source, unit: name, lines: '300' });
            const response = await fetch(`/api/logs?${params}`);
            const result = await response.json();
            if (!result.success) {
                $('service-logs-output').textContent = result.message || 'Failed to load logs';
                return;
            }
            $('service-logs-output').innerHTML = result.lines.map((line) => escapeHtml(line)).join('\n') || 'No log lines.';
        } catch (error) {
            $('service-logs-output').textContent = `Failed to load logs: ${error.message}`;
        }
    }

    /* ---------------- Hosted Apps ---------------- */

    setupApps() {
        $('apps-refresh').addEventListener('click', () => this.refreshApps(true));
        $('app-grid').addEventListener('click', (event) => {
            const button = event.target.closest('[data-app-action]');
            if (!button) return;
            const app = this.state.apps.find((item) => item.id === button.dataset.appId);
            if (app) this.appAction(app, button.dataset.appAction);
        });
    }

    async refreshApps(showToast = false) {
        try {
            const apps = await fetch('/api/apps').then((response) => response.json());
            this.state.apps = apps;
            this.renderApps();
            if (showToast) this.toast('App status refreshed', 'info');
        } catch (error) {
            if (showToast) this.toast(`Refresh failed: ${error.message}`, 'error');
        }
    }

    appStatus(app) {
        if (app.status === 'active') return { label: 'running', badge: 'badge-green' };
        if (app.status === 'failed') return { label: 'failed', badge: 'badge-red' };
        if (app.status === 'activating' || app.status === 'deactivating') {
            return { label: app.status, badge: 'badge-yellow' };
        }
        if (app.status === 'unknown') return { label: 'unknown', badge: 'badge-muted' };
        return { label: 'stopped', badge: 'badge-muted' };
    }

    appOpenUrl(app) {
        if (app.public_url) return app.public_url;
        if (!app.port || !app.listening || app.exposure === 'Local only') return '';
        return `${location.protocol}//${location.hostname}:${app.port}`;
    }

    renderApps() {
        const grid = $('app-grid');
        if (!grid) return;
        const apps = this.state.apps || [];
        $('apps-count').textContent = String(apps.length);
        const running = apps.filter((app) => app.status === 'active').length;
        $('apps-summary').textContent = apps.length ? `${running}/${apps.length} running` : '—';
        if (!apps.length) {
            grid.innerHTML = '<div class="app-empty">No hosted apps reported. Check that the systemd user units exist.</div>';
            return;
        }

        grid.innerHTML = apps.map((app) => {
            const status = this.appStatus(app);
            const openUrl = this.appOpenUrl(app);
            const autostart = app.enableable
                ? `<button class="btn btn-sm" type="button" data-app-action="${app.enabled ? 'disable' : 'enable'}" data-app-id="${escapeHtml(app.id)}" aria-pressed="${app.enabled}" title="${app.enabled ? 'Autostart is on — click to disable at boot' : 'Autostart is off — click to enable at boot'}">${app.enabled ? 'Autostart on' : 'Autostart off'}</button>`
                : '<span class="badge badge-muted">autostart static</span>';
            const primary = app.status === 'active'
                ? `<button class="btn btn-sm" type="button" data-app-action="restart" data-app-id="${escapeHtml(app.id)}">Restart</button>${app.allow_stop ? `<button class="btn btn-sm btn-danger" type="button" data-app-action="stop" data-app-id="${escapeHtml(app.id)}">Stop</button>` : ''}`
                : `<button class="btn btn-sm btn-primary" type="button" data-app-action="start" data-app-id="${escapeHtml(app.id)}">Start</button>`;
            const live = app.status === 'active';
            return `<article class="app-card" data-status="${escapeHtml(app.status)}">
                <div class="app-head">
                    <div class="app-title">
                        <span class="app-name">${escapeHtml(app.name)}</span>
                        <span class="badge ${status.badge}">${status.label}</span>
                    </div>
                    <span class="app-port ${app.listening ? 'is-up' : ''}" title="${app.listening ? 'Port is listening' : 'Port is closed'}">${app.port ? `:${app.port}` : 'no port'}</span>
                </div>
                <div class="app-desc">${escapeHtml(app.description)}</div>
                <div class="app-metrics">
                    <div><span>CPU</span><b>${live ? `${app.cpu_percent.toFixed(1)}%` : '—'}</b></div>
                    <div><span>RAM</span><b>${live ? formatBytes(app.memory_mb * 1024 * 1024) : '—'}</b></div>
                    <div><span>Uptime</span><b>${live ? this.uptimeHuman(app.uptime_seconds) : '—'}</b></div>
                </div>
                <div class="app-access"><span>Access</span><b>${escapeHtml(app.exposure)}</b></div>
                <div class="app-foot">
                    <span class="app-unit mono" title="${escapeHtml(app.unit)}">${escapeHtml(app.unit)}</span>
                    <div class="app-actions">
                        ${openUrl ? `<a class="btn btn-sm" href="${escapeHtml(openUrl)}" target="_blank" rel="noopener">Open ↗</a>` : ''}
                        ${primary}
                        ${autostart}
                    </div>
                </div>
            </article>`;
        }).join('');
    }

    async appAction(app, action) {
        const run = async () => {
            const payload = {
                method: 'POST',
                headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                body: JSON.stringify({ id: app.id, action }),
            };
            if (app.id === 'dashboard') {
                // Restarting the dashboard kills this request; don't wait for it.
                fetch('/api/apps/action', payload).catch(() => {});
                this.toast('Restarting dashboard — the page will reconnect…', 'info');
                return;
            }
            try {
                const response = await fetch('/api/apps/action', payload);
                const result = await response.json();
                this.toast(result.message, result.success ? 'success' : 'error');
            } catch (error) {
                this.toast(`${action} ${app.name} failed: ${error.message}`, 'error');
            }
            setTimeout(() => this.refreshApps(), 800);
        };
        if (action === 'stop' || action === 'restart') {
            const label = action[0].toUpperCase() + action.slice(1);
            this.confirm(`${label} ${app.name}?`, `This will ${action} ${app.unit}. Continue?`, run);
        } else {
            run();
        }
    }

    /* ---------------- Portal ---------------- */

    setupPortal() {
        // View toggle
        $$('#portal-view-toggle .portal-view-btn').forEach((btn) => {
            btn.addEventListener('click', () => {
                this.portalView = btn.dataset.portalView;
                localStorage.setItem('ld.portal.view', this.portalView);
                this.renderPortal();
            });
        });
        // Refresh
        $('portal-refresh')?.addEventListener('click', () => this.refreshPortal());
        // New tunnel
        $('portal-new')?.addEventListener('click', () => this.openPortalModal());
        $('portal-empty-new')?.addEventListener('click', () => this.openPortalModal());
        // Command bar
        const cmdInput = $('portal-command-input');
        const cmdRun = $('portal-command-run');
        if (cmdInput && cmdRun) {
            cmdInput.addEventListener('keydown', (e) => {
                if (e.key === 'Enter') {
                    e.preventDefault();
                    this.runPortalCommand(cmdInput.value.trim());
                    cmdInput.value = '';
                }
            });
            cmdRun.addEventListener('click', () => {
                this.runPortalCommand(cmdInput.value.trim());
                cmdInput.value = '';
            });
        }
        // Suggestion chips click (delegated)
        $('portal-suggestions-list')?.addEventListener('click', (e) => {
            const chip = e.target.closest('.portal-chip');
            if (!chip) return;
            this.runPortalCommand(chip.dataset.cmd || chip.textContent.trim());
        });
        $('portal-empty-suggestions')?.addEventListener('click', (e) => {
            const chip = e.target.closest('.portal-chip');
            if (!chip) return;
            this.runPortalCommand(chip.dataset.cmd || chip.textContent.trim());
        });
        // View-specific delegated clicks
        $('portal-views')?.addEventListener('click', (e) => {
            const row = e.target.closest('[data-tunnel-id]');
            if (!row) return;
            const id = row.dataset.tunnelId;
            const action = e.target.dataset.portalAction;
            if (!action) return;
            this.portalAction(id, action, e);
        });
        // Modal form
        this.setupPortalModal();
        // QR modal
        this.setupPortalQRModal();
        // Command preview modal
        this.setupPortalCommandModal();
    }

    setupPortalModal() {
        const form = $('portal-form');
        const providerSel = $('portal-provider');
        const authTypeSel = $('portal-auth-type');
        const targetServiceSel = $('portal-target-service');
        const portInput = $('portal-port');
        const portList = $('portal-port-list');

        // Provider change -> show/hide provider-specific fields
        providerSel?.addEventListener('change', () => this.updatePortalProviderFields(providerSel.value));
        // Auth type change -> show/hide auth panels
        authTypeSel?.addEventListener('change', () => this.updatePortalAuthPanels(authTypeSel.value));

        form?.addEventListener('submit', async (e) => {
            e.preventDefault();
            await this.savePortalTunnel();
        });

        // Route rows
        $('portal-add-route')?.addEventListener('click', () => this.addPortalRouteRow());
        $('portal-routes-list')?.addEventListener('click', (e) => {
            const btn = e.target.closest('[data-route-remove]');
            if (btn) btn.closest('.portal-route-row').remove();
        });

        // Clear expiry checkbox visibility
        const clearWrap = $('portal-clear-expiry-wrap');
        const clearCheck = $('portal-clear-expiry');
        const expiryInput = $('portal-expiry');
        expiryInput?.addEventListener('input', () => {
            if (clearWrap) clearWrap.hidden = !expiryInput.value && !this.portalEditingId;
        });
    }

    setupPortalQRModal() {
        $('portal-qr-copy')?.addEventListener('click', () => this.copyPortalQRUrl());
        $('portal-qr-open')?.addEventListener('click', () => {
            const url = $('portal-qr-url').textContent;
            if (url && url !== '(no public URL)') window.open(url, '_blank', 'noopener');
        });
    }

    setupPortalCommandModal() {
        $('portal-command-confirm')?.addEventListener('click', () => this.executePortalCommandPreview());
    }

    async refreshPortal() {
        try {
            const [tunnels, providers, suggestions] = await Promise.all([
                fetch('/api/portal/tunnels').then((r) => r.json()),
                fetch('/api/portal/providers').then((r) => r.json()),
                fetch('/api/portal/suggestions').then((r) => r.json()),
            ]);
            this.state.tunnels = tunnels.tunnels || [];
            this.portalProviders = providers.providers || [];
            this.portalDefaultProvider = providers.default_provider || 'cloudflare';
            this.portalSuggestions = suggestions.suggestions || [];
            this.renderPortal();
            this.renderPortalSuggestions();
            this.updatePortalEmptyState();
        } catch (error) {
            this.toast(`Portal refresh failed: ${error.message}`, 'error');
        }
    }

    async loadPortalProvidersAndSuggestions() {
        try {
            const [providers, suggestions] = await Promise.all([
                fetch('/api/portal/providers').then((r) => r.json()),
                fetch('/api/portal/suggestions').then((r) => r.json()),
            ]);
            this.portalProviders = providers.providers || [];
            this.portalDefaultProvider = providers.default_provider || 'cloudflare';
            this.portalSuggestions = suggestions.suggestions || [];
            this.renderPortalProviders();
            this.renderPortalSuggestions();
            this.updatePortalEmptyState();
        } catch (error) {
            this.toast(`Failed to load portal providers: ${error.message}`, 'error');
        }
    }

    renderPortalProviders() {
        const sel = $('portal-provider');
        if (!sel) return;
        sel.innerHTML = this.portalProviders
            .map((p) => `<option value="${escapeHtml(p.id)}"${p.ready ? '' : ' disabled'}>${escapeHtml(p.name)}${p.ready ? '' : ' (not ready)'}</option>`)
            .join('');
        const hint = $('portal-provider-hint');
        if (hint) {
            const ready = this.portalProviders.filter((p) => p.ready);
            if (ready.length === 0) hint.textContent = 'No providers ready. Install ngrok/cloudflared/bore, and add ngrok token.';
            else hint.textContent = ready.map((p) => p.id).join(', ') + (ready.length < this.portalProviders.length ? ' · others need setup' : '');
        }
    }

    renderPortalSuggestions() {
        const list = $('portal-suggestions-list');
        const emptyList = $('portal-empty-suggestions');
        const chips = this.portalSuggestions
            .map((s) => {
                const cmd = s.target_service
                    ? `expose ${escapeHtml(s.target_service)}`
                    : `expose port ${s.port}`;
                return `<button class="portal-chip" data-kind="${escapeHtml(s.kind)}" data-cmd="${escapeHtml(cmd)}"><span class="portal-chip-dot"></span><span>${escapeHtml(s.title)}</span><small>${escapeHtml(s.subtitle)}</small></button>`;
            })
            .join('');
        if (list) list.innerHTML = chips;
        if (emptyList) emptyList.innerHTML = chips;
        const cont = $('portal-suggestions');
        if (cont) cont.hidden = !this.portalSuggestions.length;
    }

    updatePortalEmptyState() {
        const empty = $('portal-empty');
        const views = $('portal-views');
        const count = this.state.tunnels.length;
        if (count === 0) {
            empty.hidden = false;
            views.hidden = true;
        } else {
            empty.hidden = true;
            views.hidden = false;
        }
    }

    updatePortalProviderFields(provider) {
        $$('#portal-form .field[data-provider-field]').forEach((f) => {
            f.hidden = f.dataset.providerField !== provider;
        });
    }

    updatePortalAuthPanels(authType) {
        $$('.portal-auth-panel').forEach((p) => {
            p.hidden = p.dataset.authField !== authType;
        });
        const hint = $('portal-auth-hint');
        if (hint) {
            const hints = {
                none: 'Anyone with the public URL can reach this service.',
                basic: 'Username/password enforced by the tunnel provider (ngrok) or Portal ingress proxy (others).',
                oauth: 'OAuth via ngrok only. Leave client_id/secret blank to use ngrok\'s built-in app, or supply your own OAuth app credentials.',
                ip: 'IP allowlist/deny enforced by ngrok (native) or Cloudflare (via Portal proxy on CF-Connecting-IP).',
            };
            hint.textContent = hints[authType] || '';
        }
        // Update basic auth password hint
        const basicHint = $('portal-basic-hint');
        if (basicHint) {
            const currentProvider = $('portal-provider')?.value || '';
            basicHint.textContent = currentProvider === 'ngrok' ? 'Min 8 chars (ngrok requirement).' : 'Min 4 chars. Leave blank on edit to keep current password.';
        }
    }

    addPortalRouteRow(prefix = '', port = '', strip = false) {
        const list = $('portal-routes-list');
        if (!list) return;
        const row = document.createElement('div');
        row.className = 'portal-route-row';
        row.innerHTML = `
            <input class="input" type="text" placeholder="/path" value="${escapeHtml(prefix)}" aria-label="Path prefix" autocomplete="off" spellcheck="false" style="min-width:0">
            <input class="input" type="number" min="1" max="65535" placeholder="port" value="${escapeHtml(port)}" aria-label="Target port" inputmode="numeric" style="width:78px;min-width:78px">
            <label class="switch"><input type="checkbox"${strip ? ' checked' : ''}><span>strip</span></label>
            <button class="portal-icon-btn" type="button" data-route-remove aria-label="Remove route">✕</button>
        `;
        list.appendChild(row);
    }

    getPortalFormData() {
        const form = $('portal-form');
        const name = $('portal-name').value.trim().toLowerCase();
        const provider = $('portal-provider').value;
        const target_service = $('portal-target-service').value || null;
        const local_port = parseInt($('portal-port').value, 10);
        const subdomain = $('portal-subdomain').value.trim() || null;
        const custom_domain = $('portal-custom-domain').value.trim() || null;
        const auth_type = $('portal-auth-type').value;
        const scheme = 'http';
        const auto_start = $('portal-autostart').checked;
        const expiryInput = $('portal-expiry').value;
        const expires_in_minutes = expiryInput ? parseInt(expiryInput, 10) : null;
        const clear_expiry = this.portalEditingId && $('portal-clear-expiry').checked;

        let auth_config = {};
        if (auth_type === 'basic') {
            const user = $('portal-basic-user').value.trim();
            const pass = $('portal-basic-pass').value;
            if (!user) throw new Error('Basic auth requires a username');
            if (!pass && !this.portalEditingId) throw new Error('Basic auth requires a password');
            auth_config = { username: user };
            if (pass) auth_config.password = pass;
        } else if (auth_type === 'oauth') {
            const oauth_provider = $('portal-oauth-provider').value;
            const client_id = $('portal-oauth-client-id').value.trim() || null;
            const client_secret = $('portal-oauth-client-secret').value || null;
            if (client_id && !client_secret) throw new Error('client_secret required when client_id is provided');
            if (!client_id && client_secret) throw new Error('client_id required when client_secret is provided');
            auth_config = { provider: oauth_provider };
            if (client_id) auth_config.client_id = client_id;
            if (client_secret) auth_config.client_secret = client_secret;
        } else if (auth_type === 'ip') {
            const allow = $('portal-ip-allow').value
                .split('\n')
                .map((s) => s.trim())
                .filter(Boolean);
            const deny = $('portal-ip-deny').value
                .split('\n')
                .map((s) => s.trim())
                .filter(Boolean);
            if (!allow.length) throw new Error('IP allowlist requires at least one CIDR');
            auth_config = { allow };
            if (deny.length) auth_config.deny = deny;
        }

        const routes = [];
        $$('#portal-routes-list .portal-route-row').forEach((row) => {
            const inputs = row.querySelectorAll('input');
            const prefix = inputs[0]?.value.trim();
            const port = parseInt(inputs[1]?.value, 10);
            const strip = inputs[2]?.checked || false;
            if (prefix && port) routes.push({ path_prefix: prefix, port, strip_prefix: strip });
        });

        return { name, provider, target_service, local_port, subdomain, custom_domain, auth_type, auth_config, routes, scheme, auto_start, expires_in_minutes, clear_expiry };
    }

    openPortalModal(tunnel = null) {
        this.portalEditingId = tunnel?.id || null;
        const title = tunnel ? 'Edit tunnel' : 'New tunnel';
        $('portal-modal-title').textContent = title;
        $('portal-save').textContent = tunnel ? 'Save changes' : 'Create tunnel';
        // Reset form
        const form = $('portal-form');
        form?.reset();
        // Clear route rows
        const list = $('portal-routes-list');
        if (list) list.innerHTML = '';
        // Hide provider fields initially
        this.updatePortalProviderFields('');
        // Hide auth panels
        this.updatePortalAuthPanels('none');
        // Clear expiry wrap
        $('portal-clear-expiry-wrap').hidden = true;
        $('portal-clear-expiry').checked = false;
        // Populate providers
        this.renderPortalProviders();
        // Populate target services
        const targetSel = $('portal-target-service');
        const apps = this.state.apps || [];
        targetSel.innerHTML = '<option value="">— none —</option>' + apps
            .filter((a) => a.port && a.port !== 8080)
            .map((a) => `<option value="${escapeHtml(a.id)}">${escapeHtml(a.name)} (:${a.port})</option>`).join('');
        // Populate port datalist
        const portList = $('portal-port-list');
        const allPorts = [...new Set(apps.filter((a) => a.port).map((a) => a.port))].sort((a, b) => a - b);
        portList.innerHTML = allPorts.map((p) => `<option value="${p}">`).join('');

        if (tunnel) {
            // Fill form with tunnel data
            $('portal-name').value = tunnel.name;
            $('portal-provider').value = tunnel.provider;
            this.updatePortalProviderFields(tunnel.provider);
            if (tunnel.target_service) $('portal-target-service').value = tunnel.target_service;
            $('portal-port').value = String(tunnel.local_port);
            if (tunnel.subdomain) $('portal-subdomain').value = tunnel.subdomain;
            if (tunnel.custom_domain) $('portal-custom-domain').value = tunnel.custom_domain;
            $('portal-auth-type').value = tunnel.auth_type;
            this.updatePortalAuthPanels(tunnel.auth_type);
            if (tunnel.auth_type === 'basic' && tunnel.auth_config?.username) {
                $('portal-basic-user').value = tunnel.auth_config.username;
                // Don't prefill password
            }
            if (tunnel.auth_type === 'oauth' && tunnel.auth_config?.provider) {
                $('portal-oauth-provider').value = tunnel.auth_config.provider;
                if (tunnel.auth_config.client_id) $('portal-oauth-client-id').value = tunnel.auth_config.client_id;
                // Don't prefill secret
            }
            if (tunnel.auth_type === 'ip' && tunnel.auth_config?.allow) {
                $('portal-ip-allow').value = tunnel.auth_config.allow.join('\n');
                if (tunnel.auth_config.deny) $('portal-ip-deny').value = tunnel.auth_config.deny.join('\n');
            }
            if (tunnel.routes?.length) {
                tunnel.routes.forEach((r) => this.addPortalRouteRow(r.path_prefix, r.port, r.strip_prefix));
            }
            $('portal-autostart').checked = tunnel.auto_start;
            if (tunnel.expires_at) {
                const minutes = Math.max(1, Math.round((tunnel.expires_at - Date.now() / 1000) / 60));
                $('portal-expiry').value = String(minutes);
                $('portal-clear-expiry-wrap').hidden = false;
            }
        } else {
            // Default provider
            $('portal-provider').value = this.portalDefaultProvider || 'cloudflare';
            this.updatePortalProviderFields(this.portalDefaultProvider || 'cloudflare');
        }
        this.showModal('portal-modal');
    }

    async savePortalTunnel() {
        try {
            const data = this.getPortalFormData();
            const isEdit = !!this.portalEditingId;
            const url = isEdit ? `/api/portal/tunnels/${encodeURIComponent(this.portalEditingId)}` : '/api/portal/tunnels';
            const method = isEdit ? 'PATCH' : 'POST';
            const response = await fetch(url, {
                method,
                headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                body: JSON.stringify(data),
            });
            const result = await response.json();
            if (!result.success) throw new Error(result.message || 'Request failed');
            this.toast(isEdit ? 'Tunnel updated' : 'Tunnel created', 'success');
            this.hideModal('portal-modal');
            this.portalEditingId = null;
            await this.refreshPortal();
        } catch (error) {
            this.toast(error.message, 'error');
        }
    }

    async portalAction(id, action, event) {
        const tunnel = this.state.tunnels.find((t) => t.id === id);
        if (!tunnel) return;

        const run = async () => {
            try {
                let response, result;
                if (action === 'start' || action === 'stop' || action === 'restart') {
                    response = await fetch(`/api/portal/tunnels/${encodeURIComponent(id)}/${action}`, {
                        method: 'POST',
                        headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                    });
                    result = await response.json();
                } else if (action === 'delete') {
                    this.confirm(`Delete tunnel "${tunnel.name}"?`, 'This cannot be undone. The tunnel will be stopped and removed.', async () => {
                        response = await fetch(`/api/portal/tunnels/${encodeURIComponent(id)}`, {
                            method: 'DELETE',
                            headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                        });
                        result = await response.json();
                        if (result.success) {
                            this.toast('Tunnel deleted', 'success');
                            await this.refreshPortal();
                        } else {
                            this.toast(result.message || 'Delete failed', 'error');
                        }
                    });
                    return;
                } else if (action === 'edit') {
                    this.openPortalModal(tunnel);
                    return;
                } else if (action === 'qr') {
                    this.openPortalQR(tunnel);
                    return;
                } else if (action === 'copy') {
                    if (tunnel.public_url) {
                        await this.copyToClipboard(tunnel.public_url);
                        this.toast('Public URL copied', 'success');
                    }
                    return;
                } else if (action === 'open') {
                    if (tunnel.public_url) window.open(tunnel.public_url, '_blank', 'noopener');
                    return;
                }
                if (result?.success) {
                    this.toast(`${action} ${tunnel.name}: ${result.message}`, 'success');
                    await this.refreshPortal();
                } else {
                    this.toast(`${action} failed: ${result?.message || 'Unknown error'}`, 'error');
                }
            } catch (error) {
                this.toast(`${action} failed: ${error.message}`, 'error');
            }
        };

        if (action === 'delete' || action === 'stop') {
            const label = action[0].toUpperCase() + action.slice(1);
            this.confirm(`${label} "${tunnel.name}"?`, `This will ${action} the tunnel. Continue?`, run);
        } else {
            run();
        }
    }

    async openPortalQR(tunnel) {
        if (!tunnel.public_url) {
            this.toast('No public URL to show QR for', 'error');
            return;
        }
        $('portal-qr-title').textContent = `${escapeHtml(tunnel.name)} · QR`;
        $('portal-qr-img').hidden = true;
        $('portal-qr-loading').hidden = false;
        $('portal-qr-error').hidden = true;
        $('portal-qr-url').textContent = tunnel.public_url;
        this.showModal('portal-qr-modal');
        try {
            const response = await fetch(`/api/portal/tunnels/${encodeURIComponent(tunnel.id)}/qr`);
            if (!response.ok) {
                const err = await response.json();
                throw new Error(err.message || `HTTP ${response.status}`);
            }
            const svg = await response.text();
            const blob = new Blob([svg], { type: 'image/svg+xml' });
            const url = URL.createObjectURL(blob);
            const img = $('portal-qr-img');
            img.onload = () => URL.revokeObjectURL(url);
            img.src = url;
            img.hidden = false;
            $('portal-qr-loading').hidden = true;
        } catch (error) {
            $('portal-qr-loading').hidden = true;
            $('portal-qr-error').textContent = error.message;
            $('portal-qr-error').hidden = false;
        }
    }

    copyPortalQRUrl() {
        const url = $('portal-qr-url').textContent;
        if (url && url !== '(no public URL)') {
            this.copyToClipboard(url);
            this.toast('URL copied', 'success');
        }
    }

    runPortalCommand(text) {
        if (!text) return;
        $('portal-command-echo').textContent = text;
        $('portal-command-preview').innerHTML = '<span class="small muted">Previewing…</span>';
        $('portal-command-confirm').disabled = true;
        this.showModal('portal-command-modal');
        this.previewPortalCommand(text);
    }

    async previewPortalCommand(text) {
        try {
            const response = await fetch('/api/portal/command', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                body: JSON.stringify({ text, dry_run: true }),
            });
            const result = await response.json();
            if (!result.success) {
                $('portal-command-preview').innerHTML = `<div class="portal-intent-error">${escapeHtml(result.message || 'Parse failed')}</div>`;
                $('portal-command-confirm').disabled = true;
                return;
            }
            this.renderPortalIntentPreview(result);
            $('portal-command-confirm').disabled = false;
        } catch (error) {
            $('portal-command-preview').innerHTML = `<div class="portal-intent-error">${escapeHtml(error.message)}</div>`;
            $('portal-command-confirm').disabled = true;
        }
    }

    renderPortalIntentPreview(result) {
        const intent = result;
        const warn = [];
        if (intent.action === 'create' && intent.params?.provider && !this.portalProviders.find((p) => p.id === intent.params.provider && p.ready)) {
            warn.push(`Provider "${intent.params.provider}" is not ready.`);
        }
        if (intent.action === 'create' && intent.params?.auth_type === 'oauth' && intent.params?.provider !== 'ngrok') {
            warn.push('OAuth auth only works with ngrok; falling back to provider default.');
        }
        if (intent.action === 'create' && intent.params?.auth_type === 'ip' && !['ngrok', 'cloudflare'].includes(intent.params?.provider)) {
            warn.push('IP allowlist only enforced by ngrok or Cloudflare.');
        }
        $('portal-command-preview').innerHTML = `
            <div class="portal-intent">
                <div class="portal-intent-head">
                    <span class="portal-intent-action">${escapeHtml(intent.action)}</span>
                    <span class="portal-intent-summary">${escapeHtml(intent.summary)}</span>
                </div>
                <div class="portal-intent-grid">
                    ${Object.entries(intent.params || {})
                        .filter(([k]) => k !== 'auth_config')
                        .map(([k, v]) => `<div class="portal-intent-item"><span>${escapeHtml(k)}</span><b>${escapeHtml(String(v))}</b></div>`)
                        .join('')}
                    ${intent.params?.auth_config ? Object.entries(intent.params.auth_config)
                        .filter(([k]) => k !== 'client_secret' && k !== 'password')
                        .map(([k, v]) => `<div class="portal-intent-item"><span>${escapeHtml('auth.' + k)}</span><b>${escapeHtml(String(v))}</b></div>`)
                        .join('') : ''}
                </div>
                ${warn.length ? `<div class="portal-intent-warn">⚠ ${warn.map(escapeHtml).join(' · ')}</div>` : ''}
            </div>`;
    }

    async executePortalCommandPreview() {
        const text = $('portal-command-echo').textContent;
        if (!text) return;
        this.hideModal('portal-command-modal');
        try {
            const response = await fetch('/api/portal/command', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                body: JSON.stringify({ text }),
            });
            const result = await response.json();
            if (result.success) {
                this.toast(result.message || `Command executed: ${result.action}`, 'success');
                await this.refreshPortal();
            } else {
                this.toast(result.message || 'Command failed', 'error');
            }
        } catch (error) {
            this.toast(`Command failed: ${error.message}`, 'error');
        }
    }

    async copyToClipboard(text) {
        let copied = false;
        if (window.isSecureContext && navigator.clipboard?.writeText) {
            try {
                await navigator.clipboard.writeText(text);
                copied = true;
            } catch {
                /* fallback */
            }
        }
        if (!copied) copied = this.copyTextFallback(text);
        return copied;
    }

    renderPortal() {
        const view = this.portalView || 'cards';
        $$('#portal-view-toggle .portal-view-btn').forEach((btn) => {
            btn.setAttribute('aria-pressed', btn.dataset.portalView === view);
        });
        $('portal-view-table').hidden = view !== 'table';
        $('portal-view-cards').hidden = view !== 'cards';
        $('portal-view-map').hidden = view !== 'map';
        if (view === 'table') this.renderPortalTable();
        else if (view === 'cards') this.renderPortalCards();
        else if (view === 'map') this.renderPortalMap();
        $('portal-count').textContent = String(this.state.tunnels.length);
        const running = this.state.tunnels.filter((t) => t.status === 'running').length;
        const starting = this.state.tunnels.filter((t) => t.status === 'starting' || t.status === 'restarting' || t.status === 'waiting_for_service').length;
        const error = this.state.tunnels.filter((t) => t.status === 'error').length;
        $('portal-summary').textContent = this.state.tunnels.length
            ? `${running} running${starting ? ` · ${starting} starting` : ''}${error ? ` · ${error} error` : ''}`
            : '—';
    }

    renderPortalTable() {
        const table = $('portal-view-table');
        if (!table) return;
        const tunnels = this.state.tunnels || [];
        if (!tunnels.length) {
            table.innerHTML = '<div class="empty" style="padding:32px"><span class="empty-icon">🚇</span><span>No tunnels configured.</span></div>';
            return;
        }
        table.innerHTML = `
            <div class="portal-table-wrap">
                <table id="portal-table">
                    <thead>
                        <tr>
                            <th>Tunnel</th>
                            <th class="num">Port</th>
                            <th>Provider</th>
                            <th>Auth</th>
                            <th class="col-mid">Public URL</th>
                            <th class="col-mid">Health</th>
                            <th class="col-mid">Traffic (req/min · in/out)</th>
                            <th class="col-low">Expiry</th>
                            <th class="col-low">Actions</th>
                        </tr>
                    </thead>
                    <tbody>
                        ${tunnels.map((t) => this.renderPortalTableRow(t)).join('')}
                    </tbody>
                </table>
            </div>`;
    }

    renderPortalTableRow(t) {
        const statusTone = t.status === 'running' ? 'green' : t.status === 'error' ? 'red' : t.status === 'starting' || t.status === 'restarting' || t.status === 'waiting_for_service' ? 'yellow' : 'muted';
        const healthTone = t.health === 'healthy' ? 'green' : t.health === 'unhealthy' ? 'red' : t.health === 'checking' ? 'yellow' : 'muted';
        const urlHtml = t.public_url
            ? `<a class="portal-url-inline" href="${escapeHtml(t.public_url)}" target="_blank" rel="noopener">${escapeHtml(t.public_url)}</a>`
            : '<span class="muted">—</span>';
        const actions = `
            <div class="row-actions">
                ${t.status !== 'running' ? `<button class="btn btn-sm btn-primary" type="button" data-portal-action="start" data-tunnel-id="${escapeHtml(t.id)}">Start</button>` : ''}
                ${t.status === 'running' ? `<button class="btn btn-sm" type="button" data-portal-action="stop" data-tunnel-id="${escapeHtml(t.id)}">Stop</button>` : ''}
                ${t.status !== 'stopped' ? `<button class="btn btn-sm" type="button" data-portal-action="restart" data-tunnel-id="${escapeHtml(t.id)}">Restart</button>` : ''}
                <button class="btn btn-sm" type="button" data-portal-action="edit" data-tunnel-id="${escapeHtml(t.id)}">Edit</button>
                ${t.public_url ? `<button class="btn btn-sm" type="button" data-portal-action="qr" data-tunnel-id="${escapeHtml(t.id)}">QR</button>` : ''}
                ${t.public_url ? `<button class="btn btn-sm" type="button" data-portal-action="copy" data-tunnel-id="${escapeHtml(t.id)}">Copy</button>` : ''}
                ${t.public_url ? `<button class="btn btn-sm" type="button" data-portal-action="open" data-tunnel-id="${escapeHtml(t.id)}">Open</button>` : ''}
                <button class="btn btn-sm btn-danger" type="button" data-portal-action="delete" data-tunnel-id="${escapeHtml(t.id)}">Delete</button>
            </div>`;
        const expiryHtml = t.expires_at
            ? `<span class="portal-tag" data-kind="expiry">${this.formatTimeRemaining(t.expires_at)}</span>`
            : '<span class="muted">never</span>';
        return `<tr data-tunnel-id="${escapeHtml(t.id)}">
            <td class="portal-name-cell">
                <strong>${escapeHtml(t.name)}</strong>
                <small>${escapeHtml(t.provider)} · ${escapeHtml(t.local_port)}${t.target_service ? ` → ${escapeHtml(t.target_service_name || t.target_service)}` : ''}</small>
            </td>
            <td class="num portal-table-port">${t.local_port}</td>
            <td><span class="portal-provider-badge" data-provider="${escapeHtml(t.provider)}">${escapeHtml(t.provider)}</span></td>
            <td><span class="portal-tag" data-kind="auth">${escapeHtml(t.auth_summary)}</span></td>
            <td class="col-mid">${urlHtml}</td>
            <td class="col-mid portal-table-health">
                <span class="portal-status"><span class="portal-dot" data-tone="${healthTone}"></span>${escapeHtml(t.health)}</span>
                ${t.health_latency_ms ? `<small>${t.health_latency_ms} ms</small>` : ''}
            </td>
            <td class="col-mid portal-table-traffic">
                <b>${t.requests_per_min?.toFixed(1) || '0'}</b> req/min · ↑<b>${formatBytes(t.bytes_in || 0)}</b> ↓<b>${formatBytes(t.bytes_out || 0)}</b>
            </td>
            <td class="col-low">${expiryHtml}</td>
            <td class="col-low">${actions}</td>
        </tr>`;
    }

    renderPortalCards() {
        const container = $('portal-view-cards');
        if (!container) return;
        const tunnels = this.state.tunnels || [];
        if (!tunnels.length) {
            container.innerHTML = '<div class="empty" style="padding:32px"><span class="empty-icon">🚇</span><span>No tunnels configured.</span></div>';
            return;
        }
        container.innerHTML = `<div class="portal-grid">${tunnels.map((t) => this.renderPortalCard(t)).join('')}</div>`;
        // Destroy old sparkline charts
        Object.keys(this.charts)
            .filter((k) => k.startsWith('portal-spark-'))
            .forEach((k) => { this.charts[k]?.destroy(); delete this.charts[k]; });
        // Create sparklines
        tunnels.forEach((t) => this.renderPortalSparkline(t));
    }

    renderPortalCard(t) {
        const statusTone = t.status === 'running' ? 'green' : t.status === 'error' ? 'red' : t.status === 'starting' || t.status === 'restarting' || t.status === 'waiting_for_service' ? 'yellow' : 'muted';
        const healthTone = t.health === 'healthy' ? 'green' : t.health === 'unhealthy' ? 'red' : t.health === 'checking' ? 'yellow' : 'muted';
        const urlHtml = t.public_url
            ? `<a class="portal-url" href="${escapeHtml(t.public_url)}" target="_blank" rel="noopener"><span class="portal-url-text">${escapeHtml(t.public_url)}</span></a>`
            : '<div class="portal-url"><span class="portal-url-text portal-url-empty">No public URL — tunnel not running</span></div>';
        const expiryHtml = t.expires_at
            ? `<span class="portal-tag" data-kind="expiry">${this.formatTimeRemaining(t.expires_at)}</span>`
            : '<span class="portal-tag" data-kind="expiry">never</span>';
        const routesHtml = t.routes?.length
            ? `<div class="portal-routes-pills">${t.routes.map((r) => `<span class="portal-route-pill"><b>${escapeHtml(r.path_prefix)}</b> → ${r.port}${r.strip_prefix ? ' (strip)' : ''}</span>`).join('')}</div>`
            : '';
        return `
            <article class="portal-card" data-tunnel-id="${escapeHtml(t.id)}" data-tone="${statusTone}">
                <div class="portal-card-head">
                    <div class="portal-card-title">
                        <strong>${escapeHtml(t.name)}</strong>
                        <small>${escapeHtml(t.provider)} · ${escapeHtml(t.local_port)}${t.target_service ? ` → ${escapeHtml(t.target_service_name || t.target_service)}` : ''}</small>
                    </div>
                    <div class="portal-card-badges">
                        <span class="portal-provider-badge" data-provider="${escapeHtml(t.provider)}">${escapeHtml(t.provider)}</span>
                        <span class="portal-tag" data-kind="auth">${escapeHtml(t.auth_summary)}</span>
                        ${expiryHtml}
                        <span class="portal-status"><span class="portal-dot" data-tone="${healthTone}"></span>${escapeHtml(t.health)}${t.health_latency_ms ? ` · ${t.health_latency_ms} ms` : ''}</span>
                    </div>
                </div>
                <div class="portal-metrics">
                    <div class="portal-metric"><span>Requests/min</span><b class="${t.requests_per_min > 0 ? 'tone-cyan' : ''}">${(t.requests_per_min || 0).toFixed(1)}</b></div>
                    <div class="portal-metric"><span>Errors</span><b class="${t.errors > 0 ? 'tone-red' : ''}">${t.errors}</b></div>
                    <div class="portal-metric"><span>In / Out</span><b class="tone-cyan">${formatBytes(t.bytes_in || 0)} / ${formatBytes(t.bytes_out || 0)}</b></div>
                    <div class="portal-metric"><span>Latency p50</span><b class="${t.latency_p50_ms && t.latency_p50_ms > 500 ? 'tone-yellow' : ''}">${t.latency_p50_ms ? `${t.latency_p50_ms.toFixed(0)} ms` : '—'}</b></div>
                </div>
                <div class="portal-spark-wrap">
                    <span class="portal-spark-label">Requests/min (last 24h)</span>
                    <canvas id="portal-spark-${escapeHtml(t.id)}" role="img" aria-label="Sparkline" hidden></canvas>
                    <div class="portal-spark-empty" id="portal-spark-empty-${escapeHtml(t.id)}">No traffic data</div>
                </div>
                ${t.last_error ? `<div class="portal-error">Last error: ${escapeHtml(t.last_error)}</div>` : ''}
                ${routesHtml}
                <div class="portal-card-foot">
                    ${urlHtml}
                    <div class="portal-actions">
                        ${t.status !== 'running' ? `<button class="btn btn-sm btn-primary" type="button" data-portal-action="start" data-tunnel-id="${escapeHtml(t.id)}">Start</button>` : ''}
                        ${t.status === 'running' ? `<button class="btn btn-sm" type="button" data-portal-action="stop" data-tunnel-id="${escapeHtml(t.id)}">Stop</button>` : ''}
                        ${t.status !== 'stopped' ? `<button class="btn btn-sm" type="button" data-portal-action="restart" data-tunnel-id="${escapeHtml(t.id)}">Restart</button>` : ''}
                        <button class="btn btn-sm" type="button" data-portal-action="edit" data-tunnel-id="${escapeHtml(t.id)}">Edit</button>
                        ${t.public_url ? `<button class="btn btn-sm" type="button" data-portal-action="qr" data-tunnel-id="${escapeHtml(t.id)}">QR</button>` : ''}
                        ${t.public_url ? `<button class="btn btn-sm" type="button" data-portal-action="copy" data-tunnel-id="${escapeHtml(t.id)}">Copy</button>` : ''}
                        ${t.public_url ? `<button class="btn btn-sm" type="button" data-portal-action="open" data-tunnel-id="${escapeHtml(t.id)}">Open</button>` : ''}
                        <button class="btn btn-sm btn-danger" type="button" data-portal-action="delete" data-tunnel-id="${escapeHtml(t.id)}">Delete</button>
                    </div>
                </div>
            </article>`;
    }

    async renderPortalSparkline(t) {
        const canvas = $(`portal-spark-${t.id}`);
        const empty = $(`portal-spark-empty-${t.id}`);
        if (!canvas) return;
        try {
            const stats = await fetch(`/api/portal/tunnels/${encodeURIComponent(t.id)}/stats?hours=24`).then((r) => r.json());
            if (!stats.success || !stats.stats?.length) {
                canvas.hidden = true;
                empty.hidden = false;
                return;
            }
            const points = stats.stats;
            const labels = points.map((p) => new Date(p.sampled_at * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }));
            const data = points.map((p) => p.requests_per_min);
            const colors = this.chartColors();
            this.charts[`portal-spark-${t.id}`] = new Chart(canvas, {
                type: 'line',
                data: { labels, datasets: [{ data, borderColor: colors.accent, backgroundColor: colors.accent_soft, fill: true, tension: 0.3, pointRadius: 0, borderWidth: 2 }] },
                options: {
                    animation: false,
                    responsive: true,
                    maintainAspectRatio: false,
                    plugins: { legend: { display: false }, tooltip: { enabled: false } },
                    scales: { x: { display: false }, y: { display: false, min: 0 } },
                    elements: { line: { spanGaps: true } },
                },
            });
            canvas.hidden = false;
            empty.hidden = true;
        } catch {
            canvas.hidden = true;
            empty.hidden = false;
        }
    }

    renderPortalMap() {
        const container = $('portal-view-map');
        if (!container) return;
        const tunnels = this.state.tunnels || [];
        if (!tunnels.length) {
            container.innerHTML = '<div class="empty" style="padding:32px"><span class="empty-icon">🗺</span><span>No tunnels to map.</span></div>';
            return;
        }
        // Group by target_service (or port if no target_service)
        const groups = new Map();
        tunnels.forEach((t) => {
            const key = t.target_service || `port-${t.local_port}`;
            if (!groups.has(key)) groups.set(key, []);
            groups.get(key).push(t);
        });
        const services = Array.from(groups.entries()).map(([service, ts]) => ({
            service,
            name: service.startsWith('port-') ? `Port ${service.slice(5)}` : this.state.apps?.find((a) => a.id === service)?.name || service,
            port: service.startsWith('port-') ? parseInt(service.slice(5), 10) : (this.state.apps?.find((a) => a.id === service)?.port || ts[0]?.local_port),
            tunnels: ts,
        }));
        container.innerHTML = `
            <div class="portal-map-wrap">
                <div class="portal-map-legend">
                    <span>Services</span>
                    <span><i></i> Healthy</span>
                    <span><i class="warn"></i> Warning</span>
                    <span><i class="off"></i> Down</span>
                </div>
                <div class="portal-map-head-row">
                    <span>Service</span><span></span><span>Tunnels</span><span></span><span>Internet</span>
                </div>
                <div class="portal-map-rows">
                    ${services.map((s) => `
                        <div class="portal-map-row" data-service="${escapeHtml(s.service)}">
                            <div class="pm-service">
                                <strong>${escapeHtml(s.name)}</strong>
                                <small>:${s.port}</small>
                                ${s.tunnels.length > 1 ? `<div class="portal-routes-pills">${s.tunnels.map((t) => `<span class="portal-route-pill">${escapeHtml(t.name)}</span>`).join('')}</div>` : ''}
                            </div>
                            <div class="pm-wire" data-state="${s.tunnels.some((t) => t.health === 'healthy') ? 'live' : s.tunnels.some((t) => t.health === 'checking') ? 'warn' : 'down'}"></div>
                            <div class="pm-tunnel-group">
                                ${s.tunnels.map((t) => `
                                    <div class="pm-tunnel" data-tunnel-id="${escapeHtml(t.id)}" data-tone="${t.status === 'running' ? 'green' : t.status === 'error' ? 'red' : t.status === 'starting' || t.status === 'restarting' || t.status === 'waiting_for_service' ? 'yellow' : 'muted'}">
                                        <div class="pm-tunnel-top">
                                            <strong>${escapeHtml(t.name)}</strong>
                                            <span class="portal-provider-badge" data-provider="${escapeHtml(t.provider)}">${escapeHtml(t.provider)}</span>
                                        </div>
                                        <div class="pm-tunnel-meta">
                                            <span class="portal-tag" data-kind="auth">${escapeHtml(t.auth_summary)}</span>
                                            ${t.expires_at ? `<span class="portal-tag" data-kind="expiry">${this.formatTimeRemaining(t.expires_at)}</span>` : ''}
                                            ${t.health === 'healthy' ? '<span class="portal-tag" data-kind="auth">healthy</span>' : t.health === 'unhealthy' ? '<span class="portal-tag" data-kind="danger">down</span>' : t.health === 'checking' ? '<span class="portal-tag" data-kind="warn">checking…</span>' : ''}
                                        </div>
                                        <div class="pm-tunnel-sub">${t.public_url || 'No public URL'}</div>
                                    </div>
                                `).join('')}
                            </div>
                            <div class="pm-wire" data-state="${s.tunnels.some((t) => t.health === 'healthy') ? 'live' : s.tunnels.some((t) => t.health === 'checking') ? 'warn' : 'down'}"></div>
                            <div class="pm-internet">
                                <span class="pm-cloud">☁</span>
                                <strong>Internet</strong>
                                <small>${s.tunnels.filter((t) => t.public_url).length}/${s.tunnels.length} exposed</small>
                            </div>
                        </div>
                    `).join('')}
                </div>
            </div>`;
    }

    formatTimeRemaining(expiresAt) {
        const now = Date.now() / 1000;
        const remaining = expiresAt - now;
        if (remaining <= 0) return 'expired';
        if (remaining < 60) return `${Math.round(remaining)}s`;
        if (remaining < 3600) return `${Math.round(remaining / 60)}m`;
        if (remaining < 86400) return `${Math.round(remaining / 3600)}h ${Math.round((remaining % 3600) / 60)}m`;
        return `${Math.round(remaining / 86400)}d ${Math.round((remaining % 86400) / 3600)}h`;
    }

    /* ---------------- Sensors ---------------- */

    renderSensors() {
        const sensor = this.state.sensors;
        if (!sensor) return;
        const components = (sensor.components || []).filter((item) => item.temperature > 0);
        const hottest = components.reduce((max, item) => (item.temperature > (max?.temperature || 0) ? item : max), null);
        const grid = $('sensor-grid');
        const summary = hottest ? `<div class="tile"><div class="tile-head"><span class="tile-label">Hottest sensor</span><span class="badge ${hottest.temperature >= 80 ? 'badge-red' : 'badge-green'}">${hottest.temperature >= 80 ? 'hot' : 'ok'}</span></div><div class="tile-value ${hottest.temperature >= 80 ? 'tone-red' : ''}">${hottest.temperature.toFixed(1)}°C</div><div class="tile-sub">${escapeHtml(hottest.label)}</div></div>` : '';

        grid.innerHTML = summary + components
            .sort((a, b) => b.temperature - a.temperature)
            .map((item) => {
                const level = item.temperature >= 80 ? 'crit' : item.temperature >= 65 ? 'warn' : 'ok';
                const color = level === 'crit' ? 'tone-red' : level === 'warn' ? 'tone-yellow' : 'tone-green';
                const limit = item.critical || item.max || 100;
                const pct = clamp((item.temperature / Math.max(limit, 60)) * 100, 2, 100);
                const typeVariant = {
                    cpu: 'badge-blue',
                    gpu: 'badge-purple',
                    disk: 'badge-yellow',
                    wifi: 'badge-cyan',
                }[item.sensor_type] || 'badge-muted';
                return `<div class="tile">
                    <div class="tile-head">
                        <span class="tile-label" title="${escapeHtml(item.label)}">${escapeHtml(item.label)}</span>
                        <span class="badge ${typeVariant}">${escapeHtml(item.sensor_type)}</span>
                    </div>
                    <div class="tile-value ${color}">${item.temperature.toFixed(1)}°C</div>
                    <div class="meter"><div class="meter-fill" style="--pct:${pct}%" data-level="${level}"></div></div>
                    <div class="tile-sub">crit ${item.critical ? `${item.critical.toFixed(0)}°C` : '—'} · max ${item.max ? `${item.max.toFixed(0)}°C` : '—'}</div>
                </div>`;
            }).join('');
        if (!components.length) {
            grid.innerHTML = '<div class="empty"><span class="empty-icon">🌡️</span><span>No temperature sensors exposed by the kernel.</span></div>';
        }
        $('sensor-count').textContent = String(components.length);

        const fanBody = document.querySelector('#fans-table tbody');
        fanBody.innerHTML = (sensor.fans || []).map((fan) => `<tr>
            <td>${escapeHtml(fan.label)}</td>
            <td class="num mono">${fan.rpm}</td>
            <td>${fan.rpm === 0 ? '<span class="badge badge-muted">stopped</span>' : '<span class="badge badge-green">spinning</span>'}</td>
        </tr>`).join('') || '<tr><td colspan="3"><div class="empty"><span class="empty-icon">🌀</span><span>No fans detected (normal on many laptops — they use firmware control).</span></div></td></tr>';

        const gpuGrid = $('gpu-grid');
        gpuGrid.innerHTML = (sensor.gpus || []).map((gpu) => `<div class="tile">
            <div class="tile-head"><span class="tile-label">${escapeHtml(gpu.name)}</span><span class="badge badge-purple">${escapeHtml(gpu.vendor)}</span></div>
            <div class="tile-value ${gpu.temperature >= 80 ? 'tone-red' : ''}">${gpu.temperature != null ? `${gpu.temperature.toFixed(0)}°C` : '—'}</div>
            <div class="tile-sub">util ${gpu.utilization != null ? `${gpu.utilization.toFixed(0)}%` : '—'} · mem ${gpu.memory_used_mb != null && gpu.memory_total_mb != null ? `${gpu.memory_used_mb.toFixed(0)}/${gpu.memory_total_mb.toFixed(0)} MB` : '—'} · ${gpu.power_w != null ? `${gpu.power_w.toFixed(0)} W` : '—'}</div>
        </div>`).join('');
        if (!(sensor.gpus || []).length) {
            gpuGrid.innerHTML = '<div class="empty"><span class="empty-icon">🎮</span><span>No GPU telemetry available (needs nvidia-smi or an amdgpu/i915 hwmon device).</span></div>';
        }
    }

    /* ---------------- Battery ---------------- */

    renderBattery() {
        const battery = this.state.battery;
        if (!battery) return;
        const pack = (battery.batteries || [])[0];
        const hasBattery = Boolean(pack);
        $('battery-empty').classList.toggle('hidden', hasBattery);
        $('battery-hero').classList.toggle('hidden', !hasBattery);
        $('battery-chart-card')?.classList.toggle('hidden', !hasBattery);
        $('battery-tuning').classList.toggle('hidden', !hasBattery);

        const profileSelect = $('battery-profile');
        const profiles = battery.available_profiles || [];
        profileSelect.innerHTML = profiles.length
            ? profiles.map((profile) => `<option value="${escapeHtml(profile)}"${profile === battery.profile ? ' selected' : ''}>${escapeHtml(profile)}</option>`).join('')
            : `<option value="">${escapeHtml(battery.profile || 'not available')}</option>`;
        profileSelect.disabled = !profiles.length;

        const governorSelect = $('battery-governor');
        const governors = battery.available_governors || [];
        governorSelect.innerHTML = governors.length
            ? governors.map((governor) => `<option value="${escapeHtml(governor)}"${governor === battery.governor ? ' selected' : ''}>${escapeHtml(governor)}</option>`).join('')
            : `<option value="">${escapeHtml(battery.governor || 'not available')}</option>`;
        governorSelect.disabled = !governors.length;

        if (!hasBattery) {
            $('battery-note').textContent = 'No battery hardware found.';
            return;
        }

        $('battery-pct').textContent = `${pack.capacity_percent.toFixed(0)}%`;
        $('battery-status').textContent = pack.status;
        $('battery-time').textContent = pack.time_remaining_minutes != null ? formatDuration(pack.time_remaining_minutes) : '—';
        $('battery-power').textContent = `${pack.power_w.toFixed(2)} W`;
        $('battery-health').textContent = pack.health_percent > 0 ? `${pack.health_percent.toFixed(0)}%` : '—';
        $('battery-cycles').textContent = pack.cycle_count ? String(pack.cycle_count) : '—';
        $('battery-voltage').textContent = `${pack.voltage_v.toFixed(2)} V`;
        $('battery-energy').textContent = `${pack.energy_now_wh.toFixed(1)} / ${pack.energy_full_wh.toFixed(1)} Wh`;
        $('battery-design').textContent = pack.energy_design_wh > 0 ? `${pack.energy_design_wh.toFixed(1)} Wh` : '—';
        $('battery-ac').textContent = battery.ac_online ? 'connected' : 'disconnected';

        const level = clamp(pack.capacity_percent, 0, 100);
        const ringColor = level <= 15 ? 'var(--red)' : level <= 35 ? 'var(--yellow)' : 'var(--green)';
        $('battery-ring').style.background = `conic-gradient(${ringColor} ${level}%, var(--bg-inset) 0)`;
        $('battery-ring').style.setProperty('--level', String(level));

        this.pushBatteryHistory(level);
        if (this.charts.battery) {
            this.charts.battery.data.labels = this.batteryTime.map((time) => new Date(time * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }));
            this.charts.battery.data.datasets[0].data = this.history.battery.slice();
            this.charts.battery.update('none');
        }
    }

    setupBatteryControls() {
        $('battery-profile').addEventListener('change', async (event) => {
            const value = event.target.value;
            if (!value) return;
            await this.sendControl('power_profile_set', value);
            this.refreshBattery();
        });
        $('battery-governor').addEventListener('change', async (event) => {
            const value = event.target.value;
            if (!value) return;
            await this.sendControl('governor_set', value);
            this.refreshBattery();
        });
    }

    async refreshBattery() {
        try {
            const battery = await fetch('/api/battery').then((response) => response.json());
            this.state.battery = battery;
            this.renderBattery();
        } catch {
            /* ignored */
        }
    }

    /* ---------------- Disks ---------------- */

    renderDisks() {
        const tbody = document.querySelector('#disks-table tbody');
        if (!tbody) return;
        const disks = this.state.disks || [];
        tbody.innerHTML = disks.map((disk) => {
            const level = disk.percent >= 90 ? 'crit' : disk.percent >= 75 ? 'warn' : 'ok';
            const flags = [disk.removable ? 'removable' : '', disk.read_only ? 'read-only' : ''].filter(Boolean).join(', ') || '—';
            const mountTitle = disk.options ? `${disk.mount_point} — ${disk.options}` : disk.mount_point;
            return `<tr>
                <td class="mono" title="${escapeHtml(mountTitle)}">${escapeHtml(disk.mount_point)}</td>
                <td class="mono col-mid">${escapeHtml(disk.name)}</td>
                <td class="col-mid">${escapeHtml(disk.file_system)}</td>
                <td class="num mono">${disk.used_gb.toFixed(1)} GB</td>
                <td class="num mono col-low">${disk.total_gb.toFixed(1)} GB</td>
                <td><div class="meter-row"><div class="meter"><div class="meter-fill" style="--pct:${clamp(disk.percent, 0, 100)}%" data-level="${level}"></div></div><span class="mono small">${disk.percent.toFixed(0)}%</span></div></td>
                <td class="num mono col-mid">${disk.read_mb_s >= 0.01 ? `${disk.read_mb_s.toFixed(1)} MB/s` : '—'}<div class="xs muted">${disk.read_iops >= 0.1 ? `${disk.read_iops.toFixed(0)} iops` : ''}</div></td>
                <td class="num mono col-mid">${disk.write_mb_s >= 0.01 ? `${disk.write_mb_s.toFixed(1)} MB/s` : '—'}<div class="xs muted">${disk.write_iops >= 0.1 ? `${disk.write_iops.toFixed(0)} iops` : ''}</div></td>
                <td class="num mono col-low" title="${disk.inodes_used} / ${disk.inodes_total} inodes">${disk.inodes_total ? `${disk.inodes_percent.toFixed(1)}%` : '—'}</td>
                <td class="col-low muted small">${flags}</td>
            </tr>`;
        }).join('');
        if (!disks.length) {
            tbody.innerHTML = '<tr><td colspan="10"><div class="empty"><span class="empty-icon">💾</span><span>No filesystems detected.</span></div></td></tr>';
        }
        $('disk-count').textContent = String(disks.length);
    }

    /* ---------------- Network ---------------- */

    renderNetwork() {
        const network = this.state.network;
        if (!network) return;
        const grid = $('iface-grid');
        const interfaces = network.interfaces || [];
        grid.innerHTML = interfaces.map((iface) => {
            const stateVariant = /up/i.test(iface.state) ? 'badge-green' : /down/i.test(iface.state) ? 'badge-red' : 'badge-muted';
            const addresses = (iface.ip_addresses || 'no address')
                .split(',')
                .map((address) => address.trim())
                .filter(Boolean);
            const addressHtml = addresses
                .map((address) => `<div class="iface-addr" title="${escapeHtml(address)}">${escapeHtml(address)}</div>`)
                .join('');
            return `<div class="tile">
                <div class="tile-head">
                    <span class="tile-label mono">${escapeHtml(iface.name)}</span>
                    <span class="badge ${stateVariant}">${escapeHtml(iface.state)}</span>
                </div>
                <div class="iface-addrs">${addressHtml}</div>
                <div class="tile-sub">${escapeHtml(iface.mac)} · MTU ${iface.mtu}${iface.link_speed_mbps ? ` · ${iface.link_speed_mbps} Mbps` : ''}</div>
                <div class="flex" style="justify-content:space-between;font-family:var(--font-mono);font-size:11px">
                    <span class="tone-green">↑ ${formatSpeed(iface.sent_mb_s * 1024 * 1024)}</span>
                    <span class="tone-red">↓ ${formatSpeed(iface.recv_mb_s * 1024 * 1024)}</span>
                </div>
                <div class="tile-sub">total ↑ ${formatBytes(iface.transmitted_total_mb * 1024 * 1024)} · ↓ ${formatBytes(iface.received_total_mb * 1024 * 1024)}</div>
            </div>`;
        }).join('');
        if (!interfaces.length) {
            grid.innerHTML = '<div class="empty"><span class="empty-icon">🌐</span><span>No network interfaces found.</span></div>';
        }
        this.renderConnections();
    }

    renderConnections() {
        const tbody = document.querySelector('#conn-table tbody');
        if (!tbody) return;
        const connections = this.state.network?.connections || [];
        const query = this.filters.conn;
        const state = this.filters.connState;
        const rows = connections.filter((connection) => {
            if (state && connection.state !== state) return false;
            if (!query) return true;
            return `${connection.local_address} ${connection.remote_address} ${connection.state} ${connection.process_name} ${connection.pid}`.toLowerCase().includes(query);
        });
        tbody.innerHTML = rows.map((connection) => `<tr>
            <td><span class="badge ${connection.protocol === 'tcp' ? 'badge-blue' : 'badge-purple'}">${connection.protocol.toUpperCase()}</span></td>
            <td class="mono">${escapeHtml(connection.local_address)}</td>
            <td class="mono col-mid">${escapeHtml(connection.remote_address)}</td>
            <td>${statusBadge(connection.state)}</td>
            <td class="mono col-mid">${connection.pid || '—'}</td>
            <td class="col-mid">${escapeHtml(connection.process_name || '—')}</td>
        </tr>`).join('');
        if (!rows.length) {
            tbody.innerHTML = `<tr><td colspan="6"><div class="empty"><span class="empty-icon">📡</span><span>${connections.length ? 'No connections match the filter.' : 'No active TCP connections.'}</span></div></td></tr>`;
        }
        $('conn-count').textContent = String(connections.length);
    }

    /* ---------------- System ---------------- */

    renderSystem() {
        const system = this.state.system;
        const details = this.state.details;
        if (!system) return;

        const bootTime = system.boot_time ? new Date(system.boot_time * 1000).toLocaleString() : '—';
        const info = $('system-info');
        info.innerHTML = [
            ['Hostname', system.hostname],
            ['Vendor', details?.vendor],
            ['Product', details?.product],
            ['Board', details?.board],
            ['BIOS', details?.bios_version],
            ['Distribution', system.distro],
            ['Kernel', system.kernel],
            ['Architecture', system.arch],
            ['CPU', system.cpu_model],
            ['Cores', `${system.cpu_count} logical · ${system.cpu_count_physical} physical`],
            ['Memory', `${system.memory_total_gb.toFixed(1)} GiB`],
            ['Booted', bootTime],
            ['Uptime', system.uptime_human],
            ['Packages', details ? `${details.package_count} (${details.package_manager})` : '—'],
        ].map(([label, value]) => `<div class="info-item"><span class="info-label">${escapeHtml(label)}</span><span class="info-value">${escapeHtml(value ?? '—')}</span></div>`).join('');

        $('sys-cmdline').textContent = details?.kernel_cmdline || '—';
        this.renderModules();
        $('env-table').querySelector('tbody').innerHTML = (details?.environment || []).map((item) =>
            `<tr><td class="mono">${escapeHtml(item.key)}</td><td class="mono muted" title="${escapeHtml(item.value)}">${escapeHtml(item.value)}</td></tr>`).join('')
            || '<tr><td colspan="2"><div class="empty">No environment variables exposed.</div></td></tr>';
    }

    renderModules() {
        const modules = this.state.details?.modules || [];
        const query = this.filters.module;
        const rows = query ? modules.filter((module) => module.name.toLowerCase().includes(query)) : modules;
        const limit = 300;
        $('module-count').textContent = query ? `${rows.length} / ${modules.length}` : String(modules.length);
        document.querySelector('#modules-table tbody').innerHTML = rows.slice(0, limit).map((module) => `<tr>
            <td class="mono">${highlight(module.name, query)}</td>
            <td class="num mono">${formatBytes(module.size)}</td>
            <td class="num mono">${module.used_by}</td>
        </tr>`).join('') || '<tr><td colspan="3"><div class="empty">No modules match.</div></td></tr>';
    }

    /* ---------------- Logs ---------------- */

    setupLogControls() {
        $('log-refresh').addEventListener('click', () => this.loadLogs());
        $('log-source').addEventListener('change', () => {
            $('log-unit').disabled = $('log-source').value === 'kernel';
            this.loadLogs();
        });
        $('log-unit').addEventListener('keydown', (event) => {
            if (event.key === 'Enter') this.loadLogs();
        });
        ['log-priority', 'log-lines'].forEach((id) => $(id).addEventListener('change', () => this.loadLogs()));
        $('log-auto').addEventListener('change', () => {
            if (this.activeTab === 'logs') this.startLogAuto();
        });
        $('log-search').addEventListener('input', debounce(() => this.renderLogs(), 150));
        $('log-export').addEventListener('click', () => {
            if (!this.logLines.length) {
                this.toast('No log lines to export', 'warn');
                return;
            }
            download(`logs-${new Date().toISOString().slice(0, 19).replaceAll(':', '')}.txt`, this.logLines.join('\n'));
            this.toast(`Exported ${this.logLines.length} log lines`, 'success');
        });
    }

    startLogAuto() {
        this.stopLogAuto();
        if (!$('log-auto').checked) return;
        this.logTimer = setInterval(() => this.loadLogs(true), 5000);
    }

    stopLogAuto() {
        if (this.logTimer) {
            clearInterval(this.logTimer);
            this.logTimer = null;
        }
    }

    async loadLogs(silent = false) {
        const source = $('log-source').value;
        const params = new URLSearchParams({
            source,
            lines: $('log-lines').value,
        });
        const unit = $('log-unit').value.trim();
        if (unit && source !== 'kernel') params.set('unit', unit);
        const priority = $('log-priority').value;
        if (priority && source !== 'kernel') params.set('priority', priority);

        if (!silent) $('log-meta').textContent = 'loading…';
        try {
            const response = await fetch(`/api/logs?${params}`);
            const result = await response.json();
            if (!result.success) {
                this.logLines = [];
                $('log-output').textContent = result.message || 'Failed to load logs.';
                $('log-meta').textContent = 'error';
                return;
            }
            this.logLines = result.lines || [];
            this.renderLogs();
            $('log-meta').textContent = `${this.logLines.length} lines · ${new Date().toLocaleTimeString()}`;
        } catch (error) {
            if (!silent) $('log-output').textContent = `Failed to load logs: ${error.message}`;
        }
    }

    renderLogs() {
        const query = $('log-search').value.trim();
        const output = $('log-output');
        if (!this.logLines.length) {
            output.textContent = 'No log lines returned.';
            return;
        }
        const lines = query ? this.logLines.filter((line) => line.toLowerCase().includes(query.toLowerCase())) : this.logLines;
        output.innerHTML = lines.map((line) => {
            const level = /\b(emerg|alert|crit|err|error|fail|failed)\b/i.test(line) ? 'err'
                : /\b(warn|warning)\b/i.test(line) ? 'warning' : 'info';
            return `<span class="log-line" data-level="${level}">${highlight(line, query)}</span>`;
        }).join('') || 'No matching lines.';
        if ($('log-autoscroll').checked) output.scrollTop = output.scrollHeight;
        if (query) $('log-meta').textContent = `${lines.length} / ${this.logLines.length} lines`;
    }

    /* ---------------- Alerts ---------------- */

    loadAlerts() {
        try {
            const parsed = JSON.parse(localStorage.getItem('ld.alerts.v1') || '[]');
            return Array.isArray(parsed) ? parsed.slice(0, 100) : [];
        } catch {
            return [];
        }
    }

    saveAlerts() {
        try {
            localStorage.setItem('ld.alerts.v1', JSON.stringify(this.alerts.slice(0, 100)));
        } catch {
            /* ignore */
        }
    }

    checkAlerts(resource, maxTemp) {
        if (!this.settings.alertsEnabled) return;
        const thresholds = this.settings.thresholds;
        const rules = [
            { key: 'cpu', label: 'CPU', value: resource.cpu_percent, limit: thresholds.cpu, unit: '%' },
            { key: 'mem', label: 'Memory', value: resource.memory_percent, limit: thresholds.mem, unit: '%' },
            { key: 'disk', label: 'Disk', value: resource.disk_percent, limit: thresholds.disk, unit: '%' },
            { key: 'temp', label: 'Temperature', value: maxTemp ?? 0, limit: thresholds.temp, unit: '°C' },
        ];
        const now = Date.now();
        rules.forEach((rule) => {
            if (rule.value < rule.limit) return;
            if (now - (this.alertCooldown[rule.key] || 0) < 5 * 60 * 1000) return;
            this.alertCooldown[rule.key] = now;
            const message = `${rule.label} at ${rule.value.toFixed(1)}${rule.unit} (threshold ${rule.limit}${rule.unit})`;
            this.pushAlert({ time: now, level: rule.value >= rule.limit + 5 ? 'crit' : 'warn', message });
            this.toast(message, 'warn');
            this.notify(rule.label, message);
        });
    }

    pushAlert(alert) {
        this.alerts.unshift(alert);
        this.alerts = this.alerts.slice(0, 100);
        this.saveAlerts();
        this.renderAlerts();
    }

    renderAlerts() {
        const badge = $('alerts-count');
        badge.textContent = String(this.alerts.length);
        badge.classList.toggle('hidden', this.alerts.length === 0);
        const list = $('alerts-list');
        if (!this.alerts.length) {
            list.innerHTML = '<div class="empty"><span class="empty-icon">✅</span><span>No threshold alerts recorded.</span></div>';
            return;
        }
        list.innerHTML = this.alerts.map((alert) => `<div class="alert-item" data-level="${alert.level}">
            <span aria-hidden="true">${alert.level === 'crit' ? '⛔' : '⚠️'}</span>
            <span>${escapeHtml(alert.message)}</span>
            <span class="alert-meta">${new Date(alert.time).toLocaleTimeString()}</span>
        </div>`).join('');
    }

    clearAlerts() {
        this.alerts = [];
        this.alertCooldown = {};
        this.saveAlerts();
        this.renderAlerts();
        this.toast('Alert history cleared', 'info');
    }

    notify(title, body) {
        if (!this.settings.notifications) return;
        if (!('Notification' in window) || Notification.permission !== 'granted') return;
        try {
            new Notification(`Laptop Dashboard — ${title}`, { body, tag: `ld-${title}` });
        } catch {
            /* ignore */
        }
    }

    /* ---------------- Settings ---------------- */

    setupSettings() {
        this.syncSettingsForm();

        $('settings-theme').addEventListener('change', (event) => {
            this.settings.theme = event.target.value;
            this.saveSettings();
            this.applyTheme();
        });
        $('settings-width').addEventListener('change', (event) => {
            this.settings.width = event.target.value;
            this.saveSettings();
            this.applyTheme();
        });
        $('settings-contrast').addEventListener('change', (event) => {
            this.settings.contrast = event.target.checked ? 'high' : 'normal';
            this.saveSettings();
            this.applyTheme();
        });
        $('settings-retention').addEventListener('change', (event) => {
            this.settings.retention = Number(event.target.value);
            this.saveSettings();
            this.trimHistory();
            this.toast(`History buffer: ${this.settings.retention / 3600}h`, 'info');
        });
        $('settings-alerts').addEventListener('change', (event) => {
            this.settings.alertsEnabled = event.target.checked;
            this.saveSettings();
        });
        ['cpu', 'mem', 'disk', 'temp'].forEach((key) => {
            $(`settings-${key}`).addEventListener('change', (event) => {
                const value = clamp(Number(event.target.value) || DEFAULT_SETTINGS.thresholds[key], 10, 110);
                this.settings.thresholds[key] = value;
                event.target.value = String(value);
                this.saveSettings();
            });
        });
        $('enable-notifications').addEventListener('click', async () => {
            if (!('Notification' in window)) {
                this.toast('Browser notifications are not supported here', 'warn');
                return;
            }
            const permission = await Notification.requestPermission();
            this.updateNotificationState(permission);
            if (permission === 'granted') {
                this.settings.notifications = true;
                this.settings.alertsEnabled = true;
                $('settings-alerts').checked = true;
                this.saveSettings();
                this.toast('Browser notifications enabled', 'success');
            } else {
                this.settings.notifications = false;
                this.saveSettings();
                this.toast('Notification permission denied', 'error');
            }
        });
        $('export-config').addEventListener('click', () => {
            download('dashboard-config.json', JSON.stringify(this.settings, null, 2), 'application/json');
        });
        $('import-config').addEventListener('click', () => $('import-file').click());
        $('import-file').addEventListener('change', async (event) => {
            const file = event.target.files?.[0];
            if (!file) return;
            try {
                const parsed = JSON.parse(await file.text());
                this.settings = {
                    ...DEFAULT_SETTINGS,
                    ...parsed,
                    thresholds: { ...DEFAULT_SETTINGS.thresholds, ...(parsed.thresholds || {}) },
                };
                this.saveSettings();
                this.syncSettingsForm();
                this.applyTheme();
                this.trimHistory();
                this.toast('Configuration imported', 'success');
            } catch (error) {
                this.toast(`Import failed: ${error.message}`, 'error');
            } finally {
                event.target.value = '';
            }
        });
        $('reset-settings').addEventListener('click', () => {
            this.confirm('Reset settings?', 'Theme, layout, retention and alert thresholds return to defaults.', () => {
                this.settings = structuredClone(DEFAULT_SETTINGS);
                this.saveSettings();
                this.syncSettingsForm();
                this.applyTheme();
                this.trimHistory();
                this.toast('Settings reset', 'success');
            });
        });
        $('clear-alerts').addEventListener('click', () => this.clearAlerts());
        $('clear-alerts-modal').addEventListener('click', () => this.clearAlerts());
        $('alerts-btn').addEventListener('click', () => this.showModal('alerts-modal'));
        $('settings-btn').addEventListener('click', () => this.showModal('settings-modal'));
        $('palette-btn').addEventListener('click', () => this.openPalette());
        $('theme-btn').addEventListener('click', () => this.toggleTheme());
    }

    syncSettingsForm() {
        $('settings-theme').value = this.settings.theme;
        $('settings-width').value = this.settings.width;
        $('settings-contrast').checked = this.settings.contrast === 'high';
        $('settings-retention').value = String(this.settings.retention);
        $('settings-alerts').checked = this.settings.alertsEnabled;
        $('settings-cpu').value = String(this.settings.thresholds.cpu);
        $('settings-mem').value = String(this.settings.thresholds.mem);
        $('settings-disk').value = String(this.settings.thresholds.disk);
        $('settings-temp').value = String(this.settings.thresholds.temp);
        if ('Notification' in window) this.updateNotificationState(Notification.permission);
    }

    updateNotificationState(permission) {
        const state = permission || ('Notification' in window ? Notification.permission : 'unsupported');
        $('notification-state').textContent = state === 'granted' ? 'granted' : state === 'denied' ? 'blocked' : 'not requested';
    }

    /* ---------------- Modals ---------------- */

    setupModals() {
        $$('[data-close-modal]').forEach((button) => {
            button.addEventListener('click', () => this.hideModal(button.dataset.closeModal));
        });
        $$('.modal-backdrop').forEach((backdrop) => {
            backdrop.addEventListener('click', (event) => {
                if (event.target === backdrop) this.hideModal(backdrop.id);
            });
        });
        $('confirm-ok').addEventListener('click', async () => {
            const action = this.pendingConfirm;
            this.pendingConfirm = null;
            this.hideModal('confirm-modal');
            if (action) await action();
        });
        this.setupBatteryControls();
    }

    showModal(id) {
        const modal = $(id);
        if (!modal) return;
        modal.hidden = false;
        this.modalOpen = id;
        const focusable = modal.querySelector('input, select, textarea, button, [tabindex]');
        requestAnimationFrame(() => focusable?.focus());
    }

    hideModal(id) {
        const modal = $(id);
        if (!modal) return;
        modal.hidden = true;
        if (this.modalOpen === id) this.modalOpen = null;
        if (id === 'palette-modal') this.paletteItems = [];
        if (id === 'term-paste-modal') {
            const input = $('term-paste-input');
            if (input) input.value = '';
            this.termPasteSessionId = null;
        }
        $('palette-input')?.blur();
    }

    closeTopModal() {
        if (!this.modalOpen) return false;
        this.hideModal(this.modalOpen);
        return true;
    }

    confirm(title, message, onConfirm) {
        $('confirm-title').textContent = title;
        $('confirm-message').textContent = message;
        this.pendingConfirm = onConfirm;
        this.showModal('confirm-modal');
    }

    /* ---------------- Command palette ---------------- */

    setupPalette() {
        const input = $('palette-input');
        input.addEventListener('input', () => this.renderPalette(input.value));
        input.addEventListener('keydown', (event) => {
            if (event.key === 'ArrowDown') {
                event.preventDefault();
                this.movePalette(1);
            } else if (event.key === 'ArrowUp') {
                event.preventDefault();
                this.movePalette(-1);
            } else if (event.key === 'Enter') {
                event.preventDefault();
                this.runPaletteItem(this.paletteIndex);
            }
        });
        $('palette-modal').addEventListener('click', (event) => {
            if (event.target.closest('.modal-backdrop') === event.currentTarget && event.target === event.currentTarget) {
                this.hideModal('palette-modal');
            }
        });
    }

    paletteCommands() {
        const commands = TABS.map((tab) => ({
            id: `tab-${tab}`,
            label: `Go to ${tab[0].toUpperCase()}${tab.slice(1)}`,
            icon: '↗',
            hint: document.querySelector(`#tab-${tab}-btn .kbd`)?.textContent?.trim() || '',
            run: () => this.switchTab(tab),
        }));
        return [
            ...commands,
            { id: 'theme', label: 'Toggle theme', icon: '◐', hint: 'T', run: () => this.toggleTheme() },
            { id: 'settings', label: 'Open settings', icon: '⚙', hint: 'S', run: () => this.showModal('settings-modal') },
            { id: 'export-csv', label: 'Export history as CSV', icon: '⤓', hint: '', run: () => this.exportCsv() },
            { id: 'export-png', label: 'Export CPU chart as PNG', icon: '⤓', hint: 'E', run: () => this.exportChart('cpu') },
            { id: 'refresh', label: 'Refresh current tab data', icon: '↻', hint: 'R', run: () => this.refreshTab() },
            { id: 'alerts', label: 'Show alert history', icon: '🔔', hint: '', run: () => this.showModal('alerts-modal') },
            { id: 'logs', label: 'Open system logs', icon: '📜', hint: '9', run: () => this.switchTab('logs') },
            { id: 'term-new', label: 'New terminal', icon: '>_', hint: 'Terminal', run: () => { this.switchTab('terminal'); this.createTerminal(); } },
            { id: 'term-close-all', label: 'Close all terminals', icon: '×', hint: '', run: () => this.closeAllTerminals() },
            { id: 'portal-new', label: 'New tunnel', icon: '➕', hint: 'Portal', run: () => { this.switchTab('portal'); this.openPortalModal(); } },
            { id: 'portal-refresh', label: 'Refresh tunnels', icon: '↻', hint: '', run: () => { this.switchTab('portal'); this.refreshPortal(); } },
            { id: 'portal-view-table', label: 'Portal: Table view', icon: '📋', hint: '', run: () => { this.portalView = 'table'; localStorage.setItem('ld.portal.view', 'table'); this.renderPortal(); } },
            { id: 'portal-view-cards', label: 'Portal: Cards view', icon: '🃏', hint: '', run: () => { this.portalView = 'cards'; localStorage.setItem('ld.portal.view', 'cards'); this.renderPortal(); } },
            { id: 'portal-view-map', label: 'Portal: Map view', icon: '🗺', hint: '', run: () => { this.portalView = 'map'; localStorage.setItem('ld.portal.view', 'map'); this.renderPortal(); } },
            { id: 'lock', label: 'Lock session', icon: '🔒', hint: '', run: () => this.sendControl('lock') },
            { id: 'sleep', label: 'Suspend laptop', icon: '💤', hint: '', run: () => this.sendControl('sleep') },
            { id: 'help', label: 'Keyboard shortcuts', icon: '?', hint: '?', run: () => this.showModal('help-modal') },
        ];
    }

    openPalette() {
        const input = $('palette-input');
        input.value = '';
        this.renderPalette('');
        this.showModal('palette-modal');
        requestAnimationFrame(() => input.focus());
    }

    renderPalette(query) {
        const needle = query.trim().toLowerCase();
        this.paletteItems = this.paletteCommands().filter((command) =>
            !needle || command.label.toLowerCase().includes(needle) || command.id.includes(needle));
        this.paletteIndex = clamp(this.paletteIndex, 0, Math.max(0, this.paletteItems.length - 1));
        const list = $('palette-list');
        if (!this.paletteItems.length) {
            list.innerHTML = '<div class="palette-empty">No matching commands.</div>';
            return;
        }
        list.innerHTML = this.paletteItems.map((command, index) => `<div class="palette-item" role="option" id="palette-item-${index}" data-index="${index}" aria-selected="${index === this.paletteIndex}">
            <span class="palette-icon" aria-hidden="true">${command.icon}</span>
            <span>${escapeHtml(command.label)}</span>
            ${command.hint ? `<span class="palette-hint">${escapeHtml(command.hint)}</span>` : ''}
        </div>`).join('');
        list.querySelectorAll('.palette-item').forEach((item) => {
            item.addEventListener('click', () => this.runPaletteItem(Number(item.dataset.index)));
            item.addEventListener('mouseenter', () => {
                this.paletteIndex = Number(item.dataset.index);
                this.paintPaletteSelection();
            });
        });
        this.paintPaletteSelection();
    }

    paintPaletteSelection() {
        $$('#palette-list .palette-item').forEach((item) => {
            const selected = Number(item.dataset.index) === this.paletteIndex;
            item.setAttribute('aria-selected', String(selected));
            if (selected) item.scrollIntoView({ block: 'nearest' });
        });
        $('palette-input').setAttribute('aria-activedescendant', `palette-item-${this.paletteIndex}`);
    }

    movePalette(delta) {
        if (!this.paletteItems.length) return;
        this.paletteIndex = (this.paletteIndex + delta + this.paletteItems.length) % this.paletteItems.length;
        this.paintPaletteSelection();
    }

    runPaletteItem(index) {
        const command = this.paletteItems[index];
        if (!command) return;
        this.hideModal('palette-modal');
        command.run();
    }

    /* ---------------- Keyboard ---------------- */

    setupKeyboard() {
        document.addEventListener('keydown', (event) => {
            if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
                event.preventDefault();
                this.openPalette();
                return;
            }
            if (event.key === 'Escape') {
                if (this.closeTopModal()) {
                    event.preventDefault();
                    return;
                }
                const inTerminal = event.target instanceof Element && event.target.closest('.xterm');
                if (this.termFullscreen && !inTerminal) {
                    event.preventDefault();
                    this.exitTermFullscreen();
                }
                return;
            }
            const target = event.target;
            const typing = target instanceof HTMLElement && (
                ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName) || target.isContentEditable);
            if (typing || this.modalOpen) return;
            if (event.ctrlKey || event.metaKey || event.altKey) return;

            if (event.key === '?') {
                event.preventDefault();
                this.showModal('help-modal');
                return;
            }
            if (event.key === '~' || event.key === '`') {
                event.preventDefault();
                this.switchTab('terminal');
                return;
            }
            if (/^[0-9]$/.test(event.key)) {
                const button = this.tabButtons.find(
                    (tabButton) => tabButton.querySelector('.kbd')?.textContent.trim() === event.key
                );
                if (button) {
                    event.preventDefault();
                    this.switchTab(button.dataset.tab);
                    return;
                }
            }
            const key = event.key.toLowerCase();
            if (key === 't') this.toggleTheme();
            else if (key === 's') this.showModal('settings-modal');
            else if (key === 'r') this.refreshTab();
            else if (key === 'e') this.exportChart('cpu');
            else if (key === 'p') this.switchTab('portal');
        });
    }

    async refreshTab() {
        this.toast('Refreshing…', 'info');
        try {
            const endpoints = {
                processes: '/api/processes',
                ports: '/api/ports',
                services: '/api/services',
                apps: '/api/apps',
                sensors: '/api/sensors',
                battery: '/api/battery',
                disks: '/api/disks',
                network: '/api/network',
                resources: '/api/resources',
                charts: '/api/resources',
            };
            if (this.activeTab === 'logs') {
                this.loadLogs();
                return;
            }
            if (this.activeTab === 'terminal') {
                const session = this.getActiveTerminal();
                if (session) {
                    this.fitTerminal(session);
                    if (!session.ws) this.connectTerminal(session);
                }
                return;
            }
            if (this.activeTab === 'portal') {
                await this.refreshPortal();
                return;
            }
            const endpoint = endpoints[this.activeTab];
            if (!endpoint) {
                const [sensors, battery, disks, network, system] = await Promise.all([
                    fetch('/api/sensors').then((r) => r.json()),
                    fetch('/api/battery').then((r) => r.json()),
                    fetch('/api/disks').then((r) => r.json()),
                    fetch('/api/network').then((r) => r.json()),
                    fetch('/api/system').then((r) => r.json()),
                ]);
                this.state.sensors = sensors;
                this.state.battery = battery;
                this.state.disks = disks;
                this.state.network = network;
                this.state.system = system;
                this.renderSensors();
                this.renderBattery();
                this.renderDisks();
                this.renderNetwork();
                this.renderSystem();
                return;
            }
            const data = await fetch(endpoint).then((response) => response.json());
            if (this.activeTab === 'processes') {
                this.state.processes = data;
                this.renderProcesses();
                this.updatePortUsers();
            } else if (this.activeTab === 'ports') {
                this.state.ports = data;
                this.renderPorts();
            } else if (this.activeTab === 'services') {
                this.state.services = data;
                this.renderServices();
            } else if (this.activeTab === 'apps') {
                this.state.apps = data;
                this.renderApps();
            } else if (this.activeTab === 'sensors') {
                this.state.sensors = data;
                this.renderSensors();
            } else if (this.activeTab === 'battery') {
                this.state.battery = data;
                this.renderBattery();
            } else if (this.activeTab === 'disks') {
                this.state.disks = data;
                this.renderDisks();
            } else if (this.activeTab === 'network') {
                this.state.network = data;
                this.renderNetwork();
            } else if (this.activeTab === 'charts') {
                this.handleResources(data);
            }
        } catch (error) {
            this.toast(`Refresh failed: ${error.message}`, 'error');
        }
    }

    /* ---------------- Control panel ---------------- */

    setupControlButtons() {
        $$('.ctrl-btn').forEach((button) => {
            button.addEventListener('click', () => this.sendControl(button.dataset.action, button.dataset.value));
        });
    }

    async sendControl(action, value) {
        try {
            const response = await fetch('/api/control', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                body: JSON.stringify({ action, value: value ?? null }),
            });
            const result = await response.json();
            if (action === 'display_status' && result.success) {
                const status = $('display-status');
                status.textContent = result.message;
                status.classList.remove('hidden');
                setTimeout(() => status.classList.add('hidden'), 5000);
            } else {
                this.toast(result.message, result.success ? 'success' : 'error');
            }
            return result;
        } catch (error) {
            this.toast(`Control request failed: ${error.message}`, 'error');
            return { success: false };
        }
    }

    /* ---------------- Terminal ---------------- */

    loadTermConfig() {
        const defaults = { fontSize: 0, bgUrl: '', bgOpacity: 70, bgBlur: 30, bgDim: 45 };
        try {
            const parsed = JSON.parse(localStorage.getItem('ld.term.v1') || '{}');
            const num = (value, fallback, min, max) => {
                const n = Number(value);
                return Number.isFinite(n) ? clamp(Math.round(n), min, max) : fallback;
            };
            return {
                fontSize: num(parsed.fontSize, 0, 0, 24) || 0,
                bgUrl: typeof parsed.bgUrl === 'string' ? parsed.bgUrl : '',
                bgOpacity: num(parsed.bgOpacity, 70, 0, 100),
                bgBlur: num(parsed.bgBlur, 30, 0, 100),
                bgDim: num(parsed.bgDim, 45, 0, 100),
            };
        } catch {
            return defaults;
        }
    }

    saveTermConfig() {
        const stored = { ...this.termConfig, fontSize: this.termConfig.fontSize || 0 };
        try {
            localStorage.setItem('ld.term.v1', JSON.stringify(stored));
            return true;
        } catch {
            // A large uploaded wallpaper can exceed localStorage quota; keep
            // the look for this session and still persist the other settings.
            try {
                localStorage.setItem('ld.term.v1', JSON.stringify({ ...stored, bgUrl: '' }));
            } catch {
                /* storage disabled */
            }
            if (!this.termSettingsWarned) {
                this.termSettingsWarned = true;
                this.toast('Background image is too large to remember after reload. Try a smaller image or a URL.', 'error');
            }
            return false;
        }
    }

    scheduleTermConfigSave() {
        clearTimeout(this.termSaveTimer);
        this.termSaveTimer = setTimeout(() => this.saveTermConfig(), 250);
    }

    isTermBgUrl(value) {
        const url = String(value || '').trim();
        if (!url) return false;
        if (/^data:image\//i.test(url)) return true;
        if (/^https?:\/\//i.test(url)) return true;
        if (url.startsWith('/') && !url.startsWith('//')) return true;
        return false;
    }

    setupTerminal() {
        $('term-new').addEventListener('click', () => this.createTerminal());
        $('term-start').addEventListener('click', () => this.createTerminal());

        const tabs = $('terminal-tabs');
        tabs.addEventListener('click', (event) => {
            const close = event.target.closest('.term-tab-close');
            if (close) {
                this.closeTerminal(close.closest('.term-tab')?.dataset.id);
                return;
            }
            const main = event.target.closest('.term-tab-main');
            if (main) {
                this.activateTerminal(main.closest('.term-tab')?.dataset.id);
                return;
            }
            if (event.target.closest('.term-tab-add')) this.createTerminal();
        });

        $('term-clear').addEventListener('click', () => {
            const session = this.getActiveTerminal();
            if (!session) return;
            session.term.clear();
            this.focusTerminal(session);
        });
        $('term-copy').addEventListener('click', () => this.copyTerminalSelection());
        $('term-paste').addEventListener('click', () => this.pasteTerminal());
        $('term-paste-insert')?.addEventListener('click', () => this.insertTerminalPaste());
        $('term-paste-try')?.addEventListener('click', () => this.tryTerminalPasteExec());
        $('term-paste-input')?.addEventListener('keydown', (event) => {
            if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
                event.preventDefault();
                this.insertTerminalPaste();
            }
        });
        $('term-reconnect').addEventListener('click', () => {
            const session = this.getActiveTerminal();
            if (!session) return;
            this.clearTermMods(session);
            this.restartTerminal(session);
        });
        $('term-close').addEventListener('click', () => {
            const session = this.getActiveTerminal();
            if (session) this.closeTerminal(session.id);
        });
        $('term-close-all').addEventListener('click', () => this.closeAllTerminals());
        $('term-font-down').addEventListener('click', () => this.setTermFontSize(-1));
        $('term-font-up').addEventListener('click', () => this.setTermFontSize(1));
        $('term-sel-copy')?.addEventListener('click', () => this.copyTerminalSelection());
        $('term-sel-clear')?.addEventListener('click', () => {
            const session = this.getActiveTerminal();
            if (!session) return;
            session.term.clearSelection();
            this.updateTermSelectionBar();
        });
        this.setupTerminalTouchSelection();

        const keys = $('terminal-keys');
        // Keep focus (and the phone's soft keyboard) on the terminal while
        // tapping the special-key row.
        keys.addEventListener('mousedown', (event) => {
            if (event.target.closest('button')) event.preventDefault();
        });
        keys.addEventListener('click', (event) => {
            const button = event.target.closest('button');
            if (!button) return;
            const session = this.getActiveTerminal();
            if (!session) return;
            if (button.dataset.mod) {
                session.mods[button.dataset.mod] = !session.mods[button.dataset.mod];
                this.updateTermModKeys(session);
                this.focusTerminal(session);
                return;
            }
            const sequence = TERM_KEYS[button.dataset.key];
            if (sequence) {
                this.clearTermMods(session);
                this.sendTermInput(session, sequence, true);
            }
            this.focusTerminal(session);
        });

        const bgToggle = $('term-bg-toggle');
        bgToggle.addEventListener('click', () => {
            const panel = $('terminal-bg-panel');
            const open = panel.hidden;
            panel.hidden = !open;
            bgToggle.setAttribute('aria-expanded', String(open));
            if (open) this.scheduleTermFit();
        });
        $('term-bg-file').addEventListener('change', (event) => this.handleTermBgFile(event));
        const applyUrl = () => {
            const input = $('term-bg-url');
            const url = input.value.trim();
            if (!url) {
                this.toast('Paste an image URL first', 'info');
                return;
            }
            if (!this.isTermBgUrl(url)) {
                this.toast('Use an http(s) image URL', 'error');
                return;
            }
            this.setTermBackground(url);
            input.value = '';
        };
        $('term-bg-apply-url').addEventListener('click', applyUrl);
        $('term-bg-url').addEventListener('keydown', (event) => {
            if (event.key === 'Enter') {
                event.preventDefault();
                applyUrl();
            }
        });
        $('term-bg-clear').addEventListener('click', () => {
            this.setTermBackground('');
            $('term-bg-url').value = '';
            $('term-bg-file').value = '';
        });
        const bindSlider = (id, key) => {
            const input = $(id);
            input.value = this.termConfig[key];
            input.addEventListener('input', () => {
                this.termConfig[key] = clamp(Number(input.value) || 0, 0, 100);
                this.applyTermBackground();
                this.scheduleTermConfigSave();
            });
        };
        bindSlider('term-bg-opacity', 'bgOpacity');
        bindSlider('term-bg-blur', 'bgBlur');
        bindSlider('term-bg-dim', 'bgDim');

        $('term-fullscreen').addEventListener('click', () => this.toggleTermFullscreen());
        document.addEventListener('fullscreenchange', () => {
            if (!document.fullscreenElement && this.termNativeFs) {
                this.termNativeFs = false;
                if (this.termFullscreen) this.exitTermFullscreen(true);
            }
        });

        this.termResizeObserver = new ResizeObserver(() => this.scheduleTermFit());
        this.termResizeObserver.observe($('terminal-screen'));
        const onViewport = () => {
            this.updateTermViewport();
            this.scheduleTermFit();
        };
        window.addEventListener('resize', onViewport, { passive: true });
        window.addEventListener('orientationchange', () => setTimeout(onViewport, 250));
        window.visualViewport?.addEventListener('resize', onViewport);
        window.visualViewport?.addEventListener('scroll', onViewport);

        window.addEventListener('pagehide', () => {
            this.termUnloading = true;
            this.saveTermSessionMeta();
        });
        window.addEventListener('pageshow', () => {
            this.termUnloading = false;
            this.terminals.forEach((session) => {
                if (session.serverId && !session.ws && !session.reconnectTimer && !session.hasExited) {
                    this.scheduleTerminalReconnect(session);
                }
            });
        });
        document.addEventListener('visibilitychange', () => {
            if (document.hidden) return;
            this.terminals.forEach((session) => {
                if (session.serverId && !session.ws && !session.reconnectTimer && session.status === 'connecting') {
                    this.scheduleTerminalReconnect(session);
                }
            });
        });

        this.applyTermBackground();
        this.applyTerminalTheme();
        this.renderTerminalTabs();
        this.updateTerminalControls();
        this.updateTermFullscreenUi();
        this.updateTermSelectionBar();
        this.setTermStatus('idle');
        this.restoreTerminalSessions();
    }

    /* ---- Terminal background & fullscreen ---- */

    applyTermBackground() {
        const bg = $('term-bg-image');
        const dim = $('term-bg-overlay');
        const screen = $('terminal-screen');
        if (!bg || !dim || !screen) return;
        const cfg = this.termConfig;
        const url = cfg.bgUrl && this.isTermBgUrl(cfg.bgUrl) ? cfg.bgUrl : '';
        screen.classList.toggle('has-bg', Boolean(url));
        bg.style.backgroundImage = url ? `url("${url.replaceAll('"', '%22')}")` : '';
        bg.style.opacity = String(cfg.bgOpacity / 100);
        bg.style.filter = cfg.bgBlur > 0 ? `blur(${(cfg.bgBlur * 0.24).toFixed(1)}px)` : 'none';
        const light = this.resolvedTheme() === 'light';
        const alpha = (cfg.bgDim / 100).toFixed(2);
        dim.style.background = light
            ? `rgba(244, 246, 249, ${alpha})`
            : `rgba(2, 6, 12, ${alpha})`;
        const opacityOut = $('term-bg-opacity-out');
        const blurOut = $('term-bg-blur-out');
        const dimOut = $('term-bg-dim-out');
        if (opacityOut) opacityOut.textContent = `${cfg.bgOpacity}%`;
        if (blurOut) blurOut.textContent = `${cfg.bgBlur}%`;
        if (dimOut) dimOut.textContent = `${cfg.bgDim}%`;
        const status = $('term-bg-status');
        if (status) {
            if (!url) {
                status.textContent = 'No background image. Upload a photo or paste an image URL, then tune opacity, blur and dim in %.';
            } else if (url.startsWith('data:')) {
                const kb = Math.round((url.length * 0.75) / 1024);
                status.textContent = `Uploaded image · ${kb} KB stored locally in this browser`;
            } else {
                status.textContent = `Background image: ${url.length > 80 ? `${url.slice(0, 77)}…` : url}`;
            }
        }
        const urlInput = $('term-bg-url');
        if (urlInput && document.activeElement !== urlInput) {
            urlInput.value = url && /^https?:\/\//i.test(url) ? url : '';
        }
    }

    setTermBackground(url) {
        this.termConfig.bgUrl = url || '';
        this.applyTermBackground();
        this.saveTermConfig();
    }

    handleTermBgFile(event) {
        const input = event.target;
        const file = input.files?.[0];
        if (!file) return;
        input.value = '';
        if (!file.type.startsWith('image/')) {
            this.toast('Choose an image file', 'error');
            return;
        }
        if (file.size > 15 * 1024 * 1024) {
            this.toast('Image is larger than 15 MB', 'error');
            return;
        }
        const reader = new FileReader();
        reader.onerror = () => this.toast('Could not read that image', 'error');
        reader.onload = () => {
            const img = new Image();
            img.onerror = () => this.toast('Could not decode that image', 'error');
            img.onload = () => {
                const maxDim = 1600;
                const scale = Math.min(1, maxDim / Math.max(img.naturalWidth || 1, img.naturalHeight || 1));
                const width = Math.max(1, Math.round((img.naturalWidth || 1) * scale));
                const height = Math.max(1, Math.round((img.naturalHeight || 1) * scale));
                const canvas = document.createElement('canvas');
                canvas.width = width;
                canvas.height = height;
                const ctx = canvas.getContext('2d');
                if (!ctx) {
                    this.setTermBackground(String(reader.result || ''));
                    return;
                }
                ctx.drawImage(img, 0, 0, width, height);
                let dataUrl = '';
                try {
                    dataUrl = canvas.toDataURL('image/jpeg', 0.82);
                    if (dataUrl.length > 3_500_000) dataUrl = canvas.toDataURL('image/jpeg', 0.65);
                } catch {
                    dataUrl = String(reader.result || '');
                }
                this.setTermBackground(dataUrl);
            };
            img.src = String(reader.result || '');
        };
        reader.readAsDataURL(file);
    }

    toggleTermFullscreen() {
        if (this.termFullscreen) this.exitTermFullscreen();
        else this.enterTermFullscreen();
    }

    async enterTermFullscreen() {
        this.termFullscreen = true;
        document.body.classList.add('term-fullscreen');
        this.updateTermFullscreenUi();
        this.updateTermViewport();
        const panel = $('tab-terminal');
        if (document.fullscreenEnabled && panel?.requestFullscreen && window.matchMedia('(pointer: fine)').matches) {
            try {
                await panel.requestFullscreen({ navigationUI: 'hide' });
                if (!this.termFullscreen) {
                    document.exitFullscreen?.().catch(() => {});
                    return;
                }
                this.termNativeFs = true;
            } catch {
                this.termNativeFs = false;
            }
        }
        this.updateTermViewport();
        this.scheduleTermFit();
        const session = this.getActiveTerminal();
        if (session) setTimeout(() => this.focusTerminal(session), 50);
    }

    exitTermFullscreen(fromNative = false) {
        const was = this.termFullscreen;
        this.termFullscreen = false;
        document.body.classList.remove('term-fullscreen');
        document.documentElement.style.removeProperty('--term-vv-height');
        document.documentElement.style.removeProperty('--term-vv-top');
        this.updateTermFullscreenUi();
        const native = this.termNativeFs;
        this.termNativeFs = false;
        if (native && !fromNative && document.fullscreenElement) {
            document.exitFullscreen?.().catch(() => {});
        }
        if (was) this.scheduleTermFit();
    }

    updateTermFullscreenUi() {
        const button = $('term-fullscreen');
        if (!button) return;
        button.setAttribute('aria-pressed', String(this.termFullscreen));
        button.textContent = this.termFullscreen ? '⛶ Exit' : '⛶ Full';
        button.title = this.termFullscreen ? 'Exit fullscreen terminal' : 'Fullscreen terminal';
    }

    updateTermViewport() {
        const root = document.documentElement;
        if (!this.termFullscreen) {
            root.style.removeProperty('--term-vv-height');
            root.style.removeProperty('--term-vv-top');
            return;
        }
        const vv = window.visualViewport;
        const height = vv ? vv.height : window.innerHeight;
        if (height > 100) root.style.setProperty('--term-vv-height', `${Math.round(height)}px`);
        root.style.setProperty('--term-vv-top', `${Math.round(vv?.offsetTop || 0)}px`);
    }

    /* ---- Terminal sessions ---- */

    loadTermSessionMeta() {
        try {
            const parsed = JSON.parse(localStorage.getItem('ld.term.sessions.v1') || '{}');
            const sessions = Array.isArray(parsed.sessions)
                ? parsed.sessions
                    .filter((entry) => entry
                        && typeof entry.id === 'string'
                        && /^[A-Za-z0-9-]{1,64}$/.test(entry.id))
                    .map((entry) => ({
                        id: entry.id,
                        number: Number.isFinite(Number(entry.number))
                            ? Math.max(1, Math.floor(Number(entry.number)))
                            : 1,
                        title: typeof entry.title === 'string' ? entry.title.slice(0, 80) : '',
                    }))
                : [];
            return {
                sessions,
                activeId: typeof parsed.activeId === 'string' ? parsed.activeId : null,
            };
        } catch {
            return { sessions: [], activeId: null };
        }
    }

    saveTermSessionMeta() {
        const sessions = this.terminals
            .filter((session) => this.terminals.includes(session) && session.serverId)
            .map((session) => ({
                id: session.serverId,
                number: session.number,
                title: session.title || '',
            }));
        const active = this.getActiveTerminal();
        try {
            localStorage.setItem('ld.term.sessions.v1', JSON.stringify({
                sessions,
                activeId: active?.serverId || null,
            }));
        } catch {
            /* storage disabled */
        }
    }

    scheduleTermSessionSave() {
        clearTimeout(this.termSessionSaveTimer);
        this.termSessionSaveTimer = setTimeout(() => this.saveTermSessionMeta(), 150);
    }

    getActiveTerminal() {
        return this.terminals.find((session) => session.id === this.activeTermId) || null;
    }

    terminalAssetsReady() {
        return typeof window.Terminal === 'function'
            && typeof window.FitAddon === 'object'
            && typeof window.FitAddon.FitAddon === 'function';
    }

    nextTermNumber() {
        let max = this.termCounter;
        this.terminals.forEach((session) => {
            if (Number.isFinite(session.number) && session.number > max) max = session.number;
        });
        this.termCounter = max + 1;
        return this.termCounter;
    }

    addTerminalSession({ id, serverId = null, number = null, title = '' }) {
        const num = number || this.nextTermNumber();
        const wrap = document.createElement('div');
        wrap.className = 'terminal-session';
        wrap.dataset.id = id;
        $('terminal-sessions').appendChild(wrap);

        const term = new window.Terminal({
            cursorBlink: true,
            cursorStyle: 'block',
            fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--font-mono').trim() || 'ui-monospace, monospace',
            fontSize: this.termFontSize,
            lineHeight: 1.2,
            scrollback: 5000,
            allowTransparency: true,
            macOptionIsMeta: true,
            theme: this.terminalTheme(),
        });
        const fit = new window.FitAddon.FitAddon();
        term.loadAddon(fit);
        if (window.WebLinksAddon?.WebLinksAddon) {
            term.loadAddon(new window.WebLinksAddon.WebLinksAddon());
        }
        term.open(wrap);

        const session = {
            id,
            serverId,
            number: num,
            title: title || '',
            // Keep a restored saved title until the user interacts; replaying
            // the shell buffer emits OSC title changes that would clobber it.
            pinnedTitle: Boolean(title),
            term,
            fit,
            ws: null,
            status: 'idle',
            detail: '',
            el: wrap,
            tabEl: null,
            titleEl: null,
            dotEl: null,
            sentSize: '',
            mods: { ctrl: false, alt: false },
            opened: false,
            attached: false,
            offset: 0,
            reconnectAttempt: 0,
            reconnectTimer: null,
            hasExited: false,
            verifying: false,
            focusOnAttach: true,
        };
        this.terminals.push(session);
        term.onData((data) => this.sendTermInput(session, data));
        term.onResize(({ cols, rows }) => this.sendTermResize(session, cols, rows));
        term.onTitleChange((value) => this.updateTerminalTitle(session, value));
        term.onSelectionChange(() => {
            if (this.activeTermId === session.id) this.updateTermSelectionBar();
        });
        return session;
    }

    createTerminal() {
        if (!this.terminalAssetsReady()) {
            this.toast('Terminal assets failed to load. Reload the page.', 'error');
            this.setTermStatus('error', 'assets missing');
            return null;
        }
        if (this.terminals.length >= MAX_TERMINALS) {
            this.toast(`Maximum of ${MAX_TERMINALS} terminals open. Close one first.`, 'error');
            return null;
        }
        if ($('tab-terminal')?.hidden) this.switchTab('terminal');
        this.termPendingSeq += 1;
        const id = `term-pending-${this.termPendingSeq}`;
        const session = this.addTerminalSession({ id });
        this.renderTerminalTabs();
        this.activateTerminal(id);
        // Connect once the active panel has been laid out so the PTY gets a real size.
        requestAnimationFrame(() => {
            if (!this.terminals.includes(session)) return;
            if (this.activeTermId === session.id) this.fitTerminal(session);
            this.connectTerminal(session, { create: true });
        });
        return session;
    }

    async restoreTerminalSessions() {
        if (this.termRestorePromise) return this.termRestorePromise;
        this.termRestorePromise = (async () => {
            if (!this.terminalAssetsReady()) return;
            let payload;
            try {
                const response = await fetch('/api/terminal/sessions', { cache: 'no-store' });
                if (!response.ok) return;
                payload = await response.json();
            } catch {
                return;
            }
            if (this.terminals.some((session) => !session.serverId && !session.hasExited && session.status === 'connecting')) {
                setTimeout(() => {
                    this.termRestorePromise = null;
                    this.restoreTerminalSessions();
                }, 300);
                return;
            }
            const live = Array.isArray(payload?.sessions)
                ? payload.sessions.filter((entry) => entry
                    && typeof entry.id === 'string'
                    && /^[A-Za-z0-9-]{1,64}$/.test(entry.id)
                    && this.terminals.length < MAX_TERMINALS)
                : [];
            const meta = this.loadTermSessionMeta();
            const metaById = new Map(meta.sessions.map((entry) => [entry.id, entry]));
            const known = new Set(this.terminals.map((session) => session.serverId || session.id));
            const restored = [];
            live.forEach((info) => {
                if (known.has(info.id) || restored.some((session) => session.id === info.id)) return;
                if (this.terminals.length >= MAX_TERMINALS) return;
                const saved = metaById.get(info.id);
                const session = this.addTerminalSession({
                    id: info.id,
                    serverId: info.id,
                    number: saved?.number || null,
                    title: saved?.title || '',
                });
                restored.push(session);
            });
            if (restored.length) {
                this.renderTerminalTabs();
                let targetId = this.activeTermId;
                if (!targetId || !this.terminals.some((session) => session.id === targetId)) {
                    if (meta.activeId && this.terminals.some((session) => session.id === meta.activeId)) {
                        targetId = meta.activeId;
                    } else {
                        targetId = restored[0].id;
                    }
                }
                this.activateTerminal(targetId, { focus: false });
                restored.forEach((session) => {
                    if (!this.terminals.includes(session)) return;
                    if (this.activeTermId === session.id) this.fitTerminal(session);
                    this.connectTerminal(session, {
                        attachId: session.serverId,
                        after: null,
                        restore: true,
                        focus: false,
                    });
                });
                this.updateTerminalControls();
            }
            this.saveTermSessionMeta();
            this.syncTerminalStatus();
        })();
        return this.termRestorePromise;
    }

    rebindTerminalSessionId(session, newId) {
        const oldId = session.id;
        session.serverId = newId;
        if (oldId === newId) return;
        session.id = newId;
        session.el.dataset.id = newId;
        if (session.tabEl) session.tabEl.dataset.id = newId;
        if (this.activeTermId === oldId) this.activeTermId = newId;
        if (this.termTouch?.sessionId === oldId) this.termTouch.sessionId = newId;
    }

    activateTerminal(id, options = {}) {
        const session = this.terminals.find((entry) => entry.id === id);
        if (!session) return;
        const focus = options.focus !== false;
        if (this.activeTermId && this.activeTermId !== id) {
            const previous = this.terminals.find((entry) => entry.id === this.activeTermId);
            if (previous) this.clearTermMods(previous);
            if (this.termTouch) this.cancelTerminalTouch();
        }
        this.activeTermId = id;
        this.terminals.forEach((entry) => {
            entry.el.classList.toggle('active', entry.id === id);
            entry.tabEl?.classList.toggle('active', entry.id === id);
            entry.tabEl?.querySelector('.term-tab-main')?.setAttribute('aria-selected', String(entry.id === id));
        });
        this.updateTerminalControls();
        this.updateTermSelectionBar();
        this.syncTerminalStatus();
        this.updateTermModKeys(session);
        this.saveTermSessionMeta();
        requestAnimationFrame(() => {
            if (this.activeTermId !== id) return;
            this.fitTerminal(session);
            if (focus && this.activeTab === 'terminal') this.focusTerminal(session);
        });
    }

    destroyTerminalSession(session) {
        if (!session) return;
        if (session.reconnectTimer) {
            clearTimeout(session.reconnectTimer);
            session.reconnectTimer = null;
        }
        this.closeTerminalSocket(session);
        try {
            session.term.dispose();
        } catch {
            /* already disposed */
        }
        session.el.remove();
    }

    closeTerminal(id) {
        if (!id) return;
        const index = this.terminals.findIndex((session) => session.id === id);
        if (index === -1) return;
        const [session] = this.terminals.splice(index, 1);
        if (this.termTouch?.sessionId === id) this.cancelTerminalTouch();
        const serverId = session.serverId;
        if (serverId) this.closeTerminalServer(serverId);
        this.destroyTerminalSession(session);
        if (this.activeTermId === id) {
            const next = this.terminals[index] || this.terminals[index - 1] || null;
            this.activeTermId = next?.id || null;
        }
        this.renderTerminalTabs();
        this.terminals.forEach((session) => session.el.classList.toggle('active', session.id === this.activeTermId));
        this.updateTerminalControls();
        this.updateTermSelectionBar();
        this.syncTerminalStatus();
        this.saveTermSessionMeta();
        const active = this.getActiveTerminal();
        if (active) {
            this.updateTermModKeys(active);
            requestAnimationFrame(() => {
                if (this.getActiveTerminal() !== active) return;
                this.fitTerminal(active);
                if (this.activeTab === 'terminal') this.focusTerminal(active);
            });
        } else if (this.termFullscreen) {
            this.exitTermFullscreen();
        }
    }

    closeAllTerminals() {
        const sessions = this.terminals.slice();
        const count = sessions.length;
        if (!count) return;
        if (this.termTouch) this.cancelTerminalTouch();
        sessions.forEach((session) => {
            if (session.serverId) this.closeTerminalServer(session.serverId);
            this.destroyTerminalSession(session);
        });
        this.terminals = [];
        this.activeTermId = null;
        this.renderTerminalTabs();
        this.updateTerminalControls();
        this.updateTermSelectionBar();
        this.syncTerminalStatus();
        this.saveTermSessionMeta();
        this.setTermStatus('idle');
        if (this.termFullscreen) this.exitTermFullscreen();
        this.toast(`Closed ${count} terminal${count === 1 ? '' : 's'}`, 'info');
    }

    async closeTerminalServer(id) {
        if (!id) return;
        const controller = new AbortController();
        const timer = setTimeout(() => controller.abort(), 2000);
        try {
            await fetch('/api/terminal/close', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json', 'X-Requested-With': 'fetch' },
                body: JSON.stringify({ id }),
                signal: controller.signal,
            });
        } catch {
            /* server unreachable — nothing else to close */
        } finally {
            clearTimeout(timer);
        }
    }

    async restartTerminal(session) {
        if (!session || !this.terminals.includes(session)) return;
        if (session.reconnectTimer) {
            clearTimeout(session.reconnectTimer);
            session.reconnectTimer = null;
        }
        if (this.termTouch?.sessionId === session.id) this.cancelTerminalTouch();
        const oldServerId = session.serverId;
        this.closeTerminalSocket(session);
        session.hasExited = false;
        session.attached = false;
        session.serverId = null;
        session.reconnectAttempt = 0;
        session.offset = 0;
        try {
            session.term.reset();
            session.term.clear();
        } catch {
            /* disposed */
        }
        this.updateTermSelectionBar();
        if (oldServerId) await this.closeTerminalServer(oldServerId);
        if (!this.terminals.includes(session)) return;
        this.saveTermSessionMeta();
        if ($('tab-terminal')?.hidden) this.switchTab('terminal');
        this.setSessionStatus(session, 'connecting');
        this.connectTerminal(session, { create: true });
    }

    renderTerminalTabs() {
        const container = $('terminal-tabs');
        if (!container) return;
        container.innerHTML = '';
        if (!this.terminals.length) {
            container.hidden = true;
            return;
        }
        container.hidden = false;
        this.terminals.forEach((session) => {
            const tab = document.createElement('div');
            tab.className = 'term-tab';
            tab.dataset.id = session.id;
            if (session.id === this.activeTermId) tab.classList.add('active');
            const main = document.createElement('button');
            main.type = 'button';
            main.className = 'term-tab-main';
            main.setAttribute('role', 'tab');
            main.setAttribute('aria-selected', String(session.id === this.activeTermId));
            main.title = session.title || `Terminal ${session.number}`;
            const dot = document.createElement('span');
            dot.className = 'term-tab-dot';
            dot.dataset.state = session.status;
            const title = document.createElement('span');
            title.className = 'term-tab-title';
            title.textContent = session.title || `Terminal ${session.number}`;
            main.append(dot, title);
            const close = document.createElement('button');
            close.type = 'button';
            close.className = 'term-tab-close';
            close.setAttribute('aria-label', `Close terminal ${session.number}`);
            close.title = 'Close terminal';
            close.textContent = '×';
            tab.append(main, close);
            container.appendChild(tab);
            session.tabEl = tab;
            session.titleEl = title;
            session.dotEl = dot;
        });
        const add = document.createElement('button');
        add.type = 'button';
        add.className = 'term-tab-add';
        add.title = this.terminals.length >= MAX_TERMINALS ? 'Maximum 8 terminals open' : 'New terminal';
        add.setAttribute('aria-label', 'New terminal');
        add.textContent = '+';
        add.disabled = this.terminals.length >= MAX_TERMINALS;
        container.appendChild(add);
    }

    updateTerminalTitle(session, raw) {
        if (!this.terminals.includes(session) || session.pinnedTitle) return;
        const clean = String(raw || '').replace(/[\x00-\x1f\x7f]/g, '').trim().slice(0, 80);
        session.title = clean;
        if (session.titleEl) session.titleEl.textContent = clean || `Terminal ${session.number}`;
        if (session.tabEl) session.tabEl.querySelector('.term-tab-main')?.setAttribute('title', clean || `Terminal ${session.number}`);
        this.scheduleTermSessionSave();
    }

    updateTerminalControls() {
        const has = Boolean(this.getActiveTerminal());
        $('terminal-shell')?.classList.toggle('is-empty', !has);
        const empty = $('terminal-empty');
        if (empty) empty.hidden = has;
        const ids = ['term-clear', 'term-copy', 'term-paste', 'term-reconnect', 'term-close', 'term-close-all'];
        ids.forEach((id) => {
            const el = $(id);
            if (el) el.disabled = !has;
        });
        const down = $('term-font-down');
        const up = $('term-font-up');
        if (down) down.disabled = !has || this.termFontSize <= 9;
        if (up) up.disabled = !has || this.termFontSize >= 24;
        $$('#terminal-keys .term-key').forEach((button) => {
            button.disabled = !has;
        });
        const newButton = $('term-new');
        if (newButton) newButton.disabled = this.terminals.length >= MAX_TERMINALS;
    }

    setTermFontSize(delta) {
        const next = clamp(this.termFontSize + delta, 9, 24);
        if (next === this.termFontSize) return;
        this.termFontSize = next;
        this.termConfig.fontSize = next;
        this.saveTermConfig();
        this.terminals.forEach((session) => {
            session.term.options.fontSize = next;
        });
        this.updateTerminalControls();
        this.scheduleTermFit();
        const session = this.getActiveTerminal();
        if (session) this.focusTerminal(session);
    }

    focusTerminal(session) {
        if (!session || this.activeTermId !== session.id) return;
        if ($('tab-terminal')?.hidden) return;
        try {
            session.term.focus();
        } catch {
            /* ignore disposed terminal */
        }
    }

    scheduleTermFit() {
        if (this.termFitRaf) cancelAnimationFrame(this.termFitRaf);
        this.termFitRaf = requestAnimationFrame(() => {
            this.termFitRaf = 0;
            this.fitTerminal();
        });
    }

    fitTerminal(session = this.getActiveTerminal()) {
        if (!session || !this.terminals.includes(session)) return;
        if (session.id !== this.activeTermId) return;
        if ($('tab-terminal')?.hidden) return;
        const screen = $('terminal-screen');
        if (!screen || screen.clientWidth < 40 || screen.clientHeight < 40) return;
        if (session.term.options.fontSize !== this.termFontSize) session.term.options.fontSize = this.termFontSize;
        try {
            session.fit.fit();
        } catch {
            /* transient layout during tab switch */
        }
    }

    terminalTheme() {
        const styles = getComputedStyle(document.documentElement);
        const v = (name, fallback) => styles.getPropertyValue(name).trim() || fallback;
        const dark = this.resolvedTheme() === 'dark';
        return {
            background: 'rgba(0, 0, 0, 0)',
            foreground: v('--text', dark ? '#e6edf3' : '#111827'),
            cursor: v('--accent', '#58a6ff'),
            cursorAccent: v('--bg-inset', '#0e141a'),
            selectionBackground: v('--accent-soft', dark ? 'rgba(88,166,255,0.25)' : 'rgba(9,105,218,0.2)'),
            black: dark ? '#0b0f14' : '#24292f',
            red: v('--red', '#f85149'),
            green: v('--green', '#3fb950'),
            yellow: v('--yellow', '#d29922'),
            blue: v('--accent', '#58a6ff'),
            magenta: v('--purple', '#a371f7'),
            cyan: v('--cyan', '#39c5cf'),
            white: v('--text', '#e6edf3'),
            brightBlack: v('--text-muted', '#94a3b8'),
            brightRed: v('--red', '#f85149'),
            brightGreen: v('--green', '#3fb950'),
            brightYellow: v('--yellow', '#d29922'),
            brightBlue: v('--accent', '#58a6ff'),
            brightMagenta: v('--purple', '#a371f7'),
            brightCyan: v('--cyan', '#39c5cf'),
            brightWhite: v('--text', '#e6edf3'),
        };
    }

    applyTerminalTheme() {
        this.terminals.forEach((session) => {
            try {
                session.term.options.theme = this.terminalTheme();
            } catch {
                /* disposed */
            }
        });
        this.applyTermBackground();
        if (this.activeTab === 'terminal') this.scheduleTermFit();
    }

    setSessionStatus(session, state, detail = '') {
        if (!this.terminals.includes(session)) return;
        session.status = state;
        session.detail = detail;
        if (session.dotEl) session.dotEl.dataset.state = state;
        if (session.tabEl) session.tabEl.dataset.state = state;
        if (this.activeTermId === session.id) this.syncTerminalStatus();
    }

    syncTerminalStatus() {
        const session = this.getActiveTerminal();
        this.setTermStatus(session ? session.status : 'idle', session?.detail || '');
    }

    setTermStatus(state, detail = '') {
        this.termStatus = state;
        const status = $('term-status');
        const text = $('term-status-text');
        if (!status || !text) return;
        status.dataset.state = state;
        const labels = { idle: 'idle', connecting: 'connecting', connected: 'connected', closed: 'disconnected', error: 'error' };
        text.textContent = detail || labels[state] || state;
        status.title = detail || '';
    }

    closeTerminalSocket(session) {
        if (!session) return;
        if (session.reconnectTimer) {
            clearTimeout(session.reconnectTimer);
            session.reconnectTimer = null;
        }
        const ws = session.ws;
        session.ws = null;
        session.sentSize = '';
        session.opened = false;
        session.attached = false;
        if (!ws) return;
        ws.onopen = ws.onmessage = ws.onerror = ws.onclose = null;
        try {
            ws.close();
        } catch {
            /* already closed */
        }
    }

    scheduleTerminalReconnect(session) {
        if (!session || !this.terminals.includes(session) || !session.serverId) return;
        if (session.reconnectTimer) return;
        session.reconnectAttempt = (session.reconnectAttempt || 0) + 1;
        const attempt = session.reconnectAttempt;
        const delay = Math.min(5000, 400 * (2 ** Math.min(attempt - 1, 4)));
        this.setSessionStatus(session, 'connecting', 'reconnecting…');
        session.reconnectTimer = setTimeout(() => {
            session.reconnectTimer = null;
            if (!this.terminals.includes(session) || !session.serverId) return;
            this.connectTerminal(session, {
                attachId: session.serverId,
                after: session.offset || 0,
                reconnect: true,
                focus: false,
            });
        }, delay);
    }

    async verifyTerminalSession(session) {
        if (!session || !this.terminals.includes(session) || !session.serverId) return;
        if (session.verifying) return;
        session.verifying = true;
        const serverId = session.serverId;
        let alive = null;
        try {
            const response = await fetch('/api/terminal/sessions', { cache: 'no-store' });
            if (response.ok) {
                const payload = await response.json();
                const sessions = Array.isArray(payload?.sessions) ? payload.sessions : [];
                alive = sessions.some((entry) => entry && entry.id === serverId);
            }
        } catch {
            alive = null;
        } finally {
            session.verifying = false;
        }
        if (!this.terminals.includes(session) || session.serverId !== serverId) return;
        if (alive === false) {
            this.markTerminalSessionEnded(session, 'session ended');
        } else {
            this.scheduleTerminalReconnect(session);
        }
    }

    markTerminalSessionEnded(session, reason) {
        if (!this.terminals.includes(session)) return;
        if (session.reconnectTimer) {
            clearTimeout(session.reconnectTimer);
            session.reconnectTimer = null;
        }
        session.hasExited = true;
        session.attached = false;
        session.serverId = null;
        session.term.write(`\r\n\x1b[2m[${reason} — press Restart for a new session]\x1b[0m\r\n`);
        this.setSessionStatus(session, 'closed', reason);
        this.saveTermSessionMeta();
    }

    handleTerminalExit(session, rawStatus) {
        if (!this.terminals.includes(session)) return;
        const status = String(rawStatus || 'shell exited').trim();
        const reason = /^success$/i.test(status) ? 'shell exited' : (status || 'shell exited');
        this.markTerminalSessionEnded(session, reason);
    }

    connectTerminal(session, options = {}) {
        if (!session || !this.terminals.includes(session)) return;
        if (session.ws && (session.ws.readyState === WebSocket.OPEN || session.ws.readyState === WebSocket.CONNECTING)) {
            return;
        }
        if (session.reconnectTimer) {
            clearTimeout(session.reconnectTimer);
            session.reconnectTimer = null;
        }
        const attachId = options.attachId || null;
        const hasAfter = options.after !== null && options.after !== undefined && Number.isFinite(Number(options.after));
        const after = hasAfter ? Math.max(0, Math.floor(Number(options.after))) : null;
        if (this.activeTermId === session.id) this.fitTerminal(session);
        const cols = session.term.cols || 80;
        const rows = session.term.rows || 24;
        const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
        let url = `${proto}//${location.host}/ws/terminal?cols=${cols}&rows=${rows}`;
        if (attachId) {
            url += `&id=${encodeURIComponent(attachId)}`;
            if (after !== null) url += `&after=${after}`;
        }
        const ws = new WebSocket(url);
        ws.binaryType = 'arraybuffer';
        session.ws = ws;
        session.sentSize = '';
        session.opened = false;
        session.attached = false;
        session.focusOnAttach = options.focus !== false;
        if (!options.reconnect) session.reconnectAttempt = 0;
        this.setSessionStatus(session, 'connecting', options.reconnect ? 'reconnecting…' : '');
        ws.onopen = () => {
            if (session.ws !== ws) return;
            session.opened = true;
            if (this.activeTermId === session.id) this.fitTerminal(session);
            this.sendTermResize(session, session.term.cols, session.term.rows, true);
            if (session.focusOnAttach && this.activeTermId === session.id && this.activeTab === 'terminal') {
                this.focusTerminal(session);
            }
        };
        ws.onmessage = (event) => {
            if (session.ws !== ws) return;
            if (event.data instanceof ArrayBuffer) {
                const bytes = new Uint8Array(event.data);
                session.offset = (session.offset || 0) + bytes.length;
                session.term.write(bytes);
                return;
            }
            if (typeof event.data !== 'string') return;
            let message;
            try {
                message = JSON.parse(event.data);
            } catch {
                return;
            }
            if (!message || typeof message.type !== 'string') return;
            if (message.type === 'attached') {
                const id = typeof message.id === 'string' ? message.id : '';
                if (id) this.rebindTerminalSessionId(session, id);
                session.attached = true;
                session.opened = true;
                session.hasExited = false;
                session.reconnectAttempt = 0;
                session.offset = Number(message.offset) || 0;
                this.setSessionStatus(session, 'connected');
                this.saveTermSessionMeta();
                if (this.activeTermId === session.id) {
                    this.fitTerminal(session);
                    if (session.focusOnAttach && this.activeTab === 'terminal') this.focusTerminal(session);
                }
            } else if (message.type === 'exit') {
                this.handleTerminalExit(session, message.status);
            } else if (message.type === 'error') {
                const detail = String(message.message || 'terminal error');
                session.term.write(`\r\n\x1b[31m[${detail}]\x1b[0m\r\n`);
                this.setSessionStatus(session, 'error', detail);
            }
        };
        ws.onerror = () => {
            /* onclose follows and reports the likely cause */
        };
        ws.onclose = () => {
            if (session.ws !== ws) return;
            session.ws = null;
            session.sentSize = '';
            session.opened = false;
            const wasAttached = session.attached;
            session.attached = false;
            if (session.hasExited) return;
            if (session.status === 'error') return;
            if (!this.terminals.includes(session) || this.termUnloading) return;
            if (wasAttached || session.serverId) {
                if (options.reconnect && !wasAttached && (session.reconnectAttempt || 0) >= 3) {
                    this.verifyTerminalSession(session);
                    return;
                }
                this.scheduleTerminalReconnect(session);
                return;
            }
            session.term.write('\r\n\x1b[31m[Could not open shell — the 8-session limit may be reached, or the server is unreachable.]\x1b[0m\r\n');
            this.setSessionStatus(session, 'error', 'connection failed');
        };
    }

    transformTerminalInput(session, data) {
        const mods = session.mods;
        if (!mods.ctrl && !mods.alt) return data;
        let output = data;
        if (data.length === 1) {
            if (mods.ctrl) {
                const upper = data.toUpperCase();
                const code = upper.charCodeAt(0);
                if (code >= 64 && code <= 95) output = String.fromCharCode(code - 64);
                else if (data === ' ') output = '\x00';
                else if (data === '?') output = '\x7f';
            }
            if (mods.alt) output = `\x1b${output}`;
        }
        this.clearTermMods(session);
        return output;
    }

    sendTermInput(session, data, raw = false) {
        if (!session) return;
        if (session.pinnedTitle) session.pinnedTitle = false;
        const ws = session.ws;
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        const payload = raw ? data : this.transformTerminalInput(session, data);
        const encoded = this.termEncoder.encode(payload);
        const frame = new Uint8Array(encoded.length + 1);
        frame[0] = 0x69; // 'i'
        frame.set(encoded, 1);
        ws.send(frame);
    }

    sendTermResize(session, cols, rows, force = false) {
        if (!session) return;
        const ws = session.ws;
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        const key = `${cols}x${rows}`;
        if (!force && key === session.sentSize) return;
        const frame = new Uint8Array(5);
        frame[0] = 0x72; // 'r'
        frame[1] = (cols >> 8) & 0xff;
        frame[2] = cols & 0xff;
        frame[3] = (rows >> 8) & 0xff;
        frame[4] = rows & 0xff;
        ws.send(frame);
        session.sentSize = key;
    }

    updateTermModKeys(session) {
        if (!session || this.activeTermId !== session.id) return;
        $$('#terminal-keys [data-mod]').forEach((button) => {
            button.setAttribute('aria-pressed', String(Boolean(session.mods[button.dataset.mod])));
        });
    }

    clearTermMods(session) {
        if (!session) return;
        if (!session.mods.ctrl && !session.mods.alt) return;
        session.mods.ctrl = false;
        session.mods.alt = false;
        this.updateTermModKeys(session);
    }

    /* ---- Mobile touch selection & clipboard ---- */

    setupTerminalTouchSelection() {
        const screen = $('terminal-screen');
        if (!screen) return;
        const capture = { passive: false, capture: true };
        screen.addEventListener('touchstart', (event) => this.onTerminalTouchStart(event), capture);
        screen.addEventListener('touchmove', (event) => this.onTerminalTouchMove(event), capture);
        screen.addEventListener('touchend', (event) => this.onTerminalTouchEnd(event), capture);
        screen.addEventListener('touchcancel', (event) => this.onTerminalTouchEnd(event), capture);
        // Browsers can stop delivering touchmove/touchend after a long-press
        // gesture, but pointer events keep flowing. Use them to drag and end
        // the selection once it has started.
        screen.addEventListener('pointerdown', (event) => {
            if (event.pointerType !== 'mouse') this.termLastPointerId = event.pointerId;
        }, capture);
        screen.addEventListener('pointermove', (event) => this.onTerminalPointerMove(event), capture);
        screen.addEventListener('pointerup', (event) => this.onTerminalPointerEnd(event), capture);
        screen.addEventListener('pointercancel', (event) => this.onTerminalPointerEnd(event), capture);
        screen.addEventListener('contextmenu', (event) => {
            if (this.termTouch?.selecting || Date.now() - this.termLastTouchAt < 1500) {
                event.preventDefault();
            }
        }, true);
    }

    onTerminalPointerMove(event) {
        const state = this.termTouch;
        if (!state || event.pointerType === 'mouse') return;
        if (state.pointerId == null) state.pointerId = event.pointerId;
        if (event.pointerId !== state.pointerId || !state.selecting) return;
        if (event.cancelable) event.preventDefault();
        state.lastX = event.clientX;
        state.lastY = event.clientY;
        this.updateTerminalTouchSelection(state, { clientX: event.clientX, clientY: event.clientY });
    }

    onTerminalPointerEnd(event) {
        const state = this.termTouch;
        if (!state || event.pointerType === 'mouse') return;
        if (state.pointerId != null && event.pointerId !== state.pointerId) return;
        if (state.selecting) {
            if (event.cancelable) event.preventDefault();
            event.stopPropagation();
        }
        this.cancelTerminalTouch();
        this.termLastTouchAt = Date.now();
        this.updateTermSelectionBar();
    }

    onTerminalTouchStart(event) {
        this.termLastTouchAt = Date.now();
        if (event.touches.length !== 1) {
            if (this.termTouch) this.cancelTerminalTouch();
            return;
        }
        if (event.target?.closest?.('.term-selection-bar')) return;
        const session = this.getActiveTerminal();
        if (!session || this.activeTab !== 'terminal' || $('tab-terminal')?.hidden) return;
        if (!event.target?.closest?.('.terminal-session.active')) return;
        if (this.termTouch) this.cancelTerminalTouch();
        const touch = event.touches[0];
        const state = {
            sessionId: session.id,
            identifier: touch.identifier,
            pointerId: this.termLastPointerId,
            startX: touch.clientX,
            startY: touch.clientY,
            lastX: touch.clientX,
            lastY: touch.clientY,
            selecting: false,
            moved: false,
            timer: 0,
            autoScrollTimer: 0,
            edgeDir: 0,
            anchorMin: 0,
            anchorMax: 0,
        };
        state.timer = setTimeout(() => this.beginTerminalTouchSelection(state), 380);
        this.termTouch = state;
    }

    beginTerminalTouchSelection(state) {
        state.timer = 0;
        if (this.termTouch !== state) return;
        const session = this.getActiveTerminal();
        if (!session || session.id !== state.sessionId) return;
        const cell = this.terminalCellAt(session, state.startX, state.startY);
        if (!cell) return;
        state.selecting = true;
        const word = this.terminalWordRange(session, cell);
        const cols = session.term.cols;
        state.anchorMin = cell.row * cols + word.start;
        state.anchorMax = cell.row * cols + word.end;
        try {
            session.term.select(word.start, cell.row, word.end - word.start + 1);
            session.term.textarea?.blur();
        } catch {
            /* ignore transient selection errors */
        }
        $('terminal-screen')?.classList.add('term-touch-selecting');
        this.updateTermSelectionBar();
    }

    onTerminalTouchMove(event) {
        const state = this.termTouch;
        if (!state) return;
        const touch = Array.from(event.touches).find((entry) => entry.identifier === state.identifier);
        if (!touch) return;
        state.lastX = touch.clientX;
        state.lastY = touch.clientY;
        if (state.selecting) {
            event.preventDefault();
            event.stopPropagation();
            this.updateTerminalTouchSelection(state, touch);
            return;
        }
        if (state.moved) return;
        if (Math.abs(touch.clientX - state.startX) > 10 || Math.abs(touch.clientY - state.startY) > 10) {
            state.moved = true;
            if (state.timer) {
                clearTimeout(state.timer);
                state.timer = 0;
            }
        }
    }

    updateTerminalTouchSelection(state, touch) {
        const session = this.getActiveTerminal();
        if (!session || session.id !== state.sessionId) return;
        const screenEl = session.el.querySelector('.xterm-screen');
        if (!screenEl) return;
        const rect = screenEl.getBoundingClientRect();
        const edge = 26;
        if (touch.clientY < rect.top + edge) state.edgeDir = -1;
        else if (touch.clientY > rect.bottom - edge) state.edgeDir = 1;
        else state.edgeDir = 0;
        if (state.edgeDir && !state.autoScrollTimer) {
            state.autoScrollTimer = setInterval(() => {
                const active = this.getActiveTerminal();
                if (this.termTouch !== state || !state.selecting || !active || active.id !== state.sessionId) {
                    this.stopTerminalTouchAutoScroll(state);
                    return;
                }
                active.term.scrollLines(state.edgeDir);
                this.applyTerminalTouchSelection(state, active, { clientX: state.lastX, clientY: state.lastY });
            }, 90);
        } else if (!state.edgeDir && state.autoScrollTimer) {
            this.stopTerminalTouchAutoScroll(state);
        }
        this.applyTerminalTouchSelection(state, session, touch);
    }

    stopTerminalTouchAutoScroll(state) {
        if (state.autoScrollTimer) {
            clearInterval(state.autoScrollTimer);
            state.autoScrollTimer = 0;
        }
    }

    applyTerminalTouchSelection(state, session, point) {
        const cell = this.terminalCellAt(session, point.clientX, point.clientY);
        if (!cell) return;
        const cols = session.term.cols;
        const current = cell.row * cols + cell.col;
        let start;
        let end;
        if (current < state.anchorMin) {
            start = current;
            end = state.anchorMax;
        } else if (current > state.anchorMax) {
            start = state.anchorMin;
            end = current;
        } else {
            start = state.anchorMin;
            end = state.anchorMax;
        }
        const startRow = Math.floor(start / cols);
        const startCol = start - startRow * cols;
        try {
            session.term.select(startCol, startRow, end - start + 1);
        } catch {
            /* ignore out-of-range selections */
        }
        this.updateTermSelectionBar();
    }

    onTerminalTouchEnd(event) {
        const state = this.termTouch;
        if (!state) return;
        const still = Array.from(event.touches || []).some((entry) => entry.identifier === state.identifier);
        if (still) return;
        if (state.selecting) {
            event.preventDefault();
            event.stopPropagation();
        }
        this.cancelTerminalTouch();
        this.termLastTouchAt = Date.now();
        this.updateTermSelectionBar();
    }

    cancelTerminalTouch() {
        const state = this.termTouch;
        if (!state) return;
        if (state.timer) clearTimeout(state.timer);
        this.stopTerminalTouchAutoScroll(state);
        this.termTouch = null;
        $('terminal-screen')?.classList.remove('term-touch-selecting');
    }

    terminalCellAt(session, clientX, clientY) {
        const screenEl = session.el.querySelector('.xterm-screen');
        if (!screenEl) return null;
        const rect = screenEl.getBoundingClientRect();
        if (rect.width < 1 || rect.height < 1) return null;
        const term = session.term;
        const cols = Math.max(1, term.cols);
        const rows = Math.max(1, term.rows);
        const dims = term._core?._renderService?.dimensions?.css;
        let cellW = dims?.cell?.width;
        let cellH = dims?.cell?.height;
        if (!Number.isFinite(cellW) || cellW <= 0) cellW = rect.width / cols;
        if (!Number.isFinite(cellH) || cellH <= 0) cellH = rect.height / rows;
        const relX = clamp(clientX - rect.left, 0, Math.max(0, rect.width - 0.01));
        const relY = clamp(clientY - rect.top, 0, Math.max(0, rect.height - 0.01));
        const col = clamp(Math.floor(relX / cellW), 0, cols - 1);
        const viewRow = clamp(Math.floor(relY / cellH), 0, rows - 1);
        const buffer = term.buffer.active;
        const maxRow = Math.max(0, buffer.length - 1);
        const row = clamp(buffer.viewportY + viewRow, 0, maxRow);
        return { col, row, viewRow };
    }

    terminalWordRange(session, cell) {
        const line = session.term.buffer.active.getLine(cell.row);
        if (!line) return { start: cell.col, end: cell.col };
        const text = line.translateToString(true);
        if (!text) return { start: cell.col, end: cell.col };
        const col = Math.min(cell.col, session.term.cols - 1);
        if (col >= text.length) return { start: col, end: col };
        if (/\s/.test(text[col])) return { start: col, end: col };
        let start = col;
        while (start > 0 && !/\s/.test(text[start - 1])) start -= 1;
        let end = col;
        while (end < text.length - 1 && !/\s/.test(text[end + 1])) end += 1;
        return { start, end };
    }

    updateTermSelectionBar() {
        const bar = $('term-selection-bar');
        if (!bar) return;
        const session = this.getActiveTerminal();
        const text = session ? session.term.getSelection() : '';
        if (!text) {
            bar.hidden = true;
            return;
        }
        const count = $('term-selection-count');
        if (count) count.textContent = `${text.length} selected`;
        bar.hidden = false;
    }

    copyTextFallback(text) {
        const area = document.createElement('textarea');
        area.value = text;
        area.setAttribute('readonly', '');
        area.setAttribute('aria-hidden', 'true');
        area.style.position = 'fixed';
        area.style.top = '0';
        area.style.left = '-9999px';
        area.style.width = '1px';
        area.style.height = '1px';
        area.style.opacity = '0';
        area.style.fontSize = '16px';
        document.body.appendChild(area);
        let copied = false;
        try {
            area.focus({ preventScroll: true });
            area.select();
            area.setSelectionRange(0, text.length);
            copied = document.execCommand('copy');
        } catch {
            copied = false;
        }
        area.remove();
        return copied;
    }

    async copyTerminalSelection() {
        const session = this.getActiveTerminal();
        if (!session) return;
        const text = session.term.getSelection();
        if (!text) {
            this.toast('Select terminal text first (long-press and drag on a phone, or drag on desktop), then tap Copy', 'info');
            if (!window.matchMedia('(pointer: coarse)').matches) this.focusTerminal(session);
            return;
        }
        let copied = false;
        if (window.isSecureContext && navigator.clipboard?.writeText) {
            try {
                await navigator.clipboard.writeText(text);
                copied = true;
            } catch {
                /* fall back to execCommand below */
            }
        }
        if (!copied) copied = this.copyTextFallback(text);
        this.toast(
            copied
                ? `Copied ${text.length} character${text.length === 1 ? '' : 's'}`
                : 'Copy unavailable — select the text and use your browser\'s copy action',
            copied ? 'success' : 'error'
        );
        if (!window.matchMedia('(pointer: coarse)').matches) this.focusTerminal(session);
    }

    openTerminalPasteDialog(session) {
        if (!session) return;
        this.termPasteSessionId = session.id;
        const input = $('term-paste-input');
        if (input) input.value = '';
        this.showModal('term-paste-modal');
        requestAnimationFrame(() => input?.focus({ preventScroll: true }));
    }

    tryTerminalPasteExec() {
        const input = $('term-paste-input');
        if (!input) return;
        input.focus({ preventScroll: true });
        // Try execCommand('paste') — works on some mobile browsers from a button click
        // even on plain HTTP. If it fails, user falls back to manual long-press Paste.
        let ok = false;
        try { ok = document.execCommand('paste'); } catch { ok = false; }
        if (ok && input.value) {
            this.toast('Pasted from clipboard', 'success');
        } else {
            this.toast('Could not auto-paste — long-press the box and choose Paste', 'info');
        }
    }

    insertTerminalPaste() {
        const input = $('term-paste-input');
        const text = input?.value || '';
        const session = this.terminals.find((entry) => entry.id === this.termPasteSessionId)
            || this.getActiveTerminal();
        this.hideModal('term-paste-modal');
        if (!text) {
            this.toast('Nothing to paste', 'info');
            return;
        }
        if (!session) return;
        this.sendTermInput(session, text, true);
        this.focusTerminal(session);
        this.toast(`Pasted ${text.length} character${text.length === 1 ? '' : 's'}`, 'success');
    }

    async pasteTerminal() {
        const session = this.getActiveTerminal();
        if (!session) return;
        if (window.isSecureContext && navigator.clipboard?.readText) {
            try {
                const text = await navigator.clipboard.readText();
                if (text) {
                    this.sendTermInput(session, text, true);
                    this.toast(`Pasted ${text.length} character${text.length === 1 ? '' : 's'}`, 'success');
                } else {
                    this.toast('Clipboard is empty', 'info');
                }
                this.focusTerminal(session);
                return;
            } catch {
                /* permission denied or blocked — fall back to manual paste box */
            }
        }
        this.openTerminalPasteDialog(session);
    }

    // Backwards-compatible getters for the active terminal (used by tests / console).
    get term() {
        return this.getActiveTerminal()?.term || null;
    }

    get termWs() {
        return this.getActiveTerminal()?.ws || null;
    }

    get termFit() {
        return this.getActiveTerminal()?.fit || null;
    }

    get termMods() {
        return this.getActiveTerminal()?.mods || { ctrl: false, alt: false };
    }

    /* ---------------- Toast ---------------- */

    toast(message, type = 'info') {
        const stack = $('toast-stack');
        const toast = document.createElement('div');
        toast.className = 'toast';
        toast.dataset.type = type;
        toast.setAttribute('role', type === 'error' ? 'alert' : 'status');
        toast.innerHTML = `<span class="toast-message">${escapeHtml(message)}</span><button class="toast-close" type="button" aria-label="Dismiss">✕</button>`;
        const remove = () => toast.remove();
        toast.querySelector('.toast-close').addEventListener('click', remove);
        stack.appendChild(toast);
        setTimeout(remove, type === 'error' ? 6000 : 3500);
    }
}

document.addEventListener('DOMContentLoaded', () => {
    window.dashboard = new Dashboard();
});
