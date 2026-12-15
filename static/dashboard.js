/* ============================================================
   Laptop Dashboard — frontend application
   No build step: plain ES2020, Chart.js from /static/vendor.
   ============================================================ */
'use strict';

const $ = (id) => document.getElementById(id);
const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const TABS = ['charts', 'processes', 'ports', 'services', 'apps', 'sensors', 'battery', 'disks', 'network', 'logs', 'system', 'control'];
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
        };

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

        const large = (canvasId, datasets, yOptions = {}, tooltipUnit = '%') => {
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
                    },
                    plugins: {
                        ...baseLarge.plugins,
                        tooltip: {
                            ...baseLarge.plugins.tooltip,
                            callbacks: {
                                label: (ctx) => `${ctx.dataset.label || ''}: ${Number(ctx.parsed.y).toFixed(1)}${tooltipUnit}`,
                            },
                        },
                    },
                },
            });
        };

        this.charts.cpu = large('cpu-chart-lg', [{
            label: 'CPU %', data: [], borderColor: colors.accent, backgroundColor: hexToRgba(colors.accent, 0.16), fill: true,
        }], { max: 100, min: 0 });

        this.charts.mem = large('mem-chart-lg', [
            { label: 'Used', data: [], borderColor: colors.green, backgroundColor: hexToRgba(colors.green, 0.28), fill: true, stack: 'mem' },
            { label: 'Cached', data: [], borderColor: colors.yellow, backgroundColor: hexToRgba(colors.yellow, 0.22), fill: true, stack: 'mem' },
            { label: 'Available', data: [], borderColor: colors.text, backgroundColor: hexToRgba(colors.text, 0.12), fill: true, stack: 'mem' },
        ], { stacked: true }, ' MB');

        this.charts.net = large('net-chart-lg', [
            { label: 'Up', data: [], borderColor: colors.green, backgroundColor: hexToRgba(colors.green, 0.25), fill: true, stack: 'net' },
            { label: 'Down', data: [], borderColor: colors.red, backgroundColor: hexToRgba(colors.red, 0.22), fill: true, stack: 'net' },
        ], { stacked: true }, ' MB/s');

        this.charts.temp = large('temp-chart-lg', [{
            label: '°C', data: [], borderColor: colors.red, backgroundColor: hexToRgba(colors.red, 0.14), fill: true,
        }], { min: 20, max: 100, beginAtZero: false }, '°C');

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
        [this.charts.cpu, this.charts.mem, this.charts.net, this.charts.temp, this.charts.disk, this.charts.cores, this.charts.battery]
            .filter(Boolean)
            .forEach((chart) => {
                setScale(chart, 'x');
                setScale(chart, 'y');
                setLegend(chart);
                chart.update('none');
            });
        Object.entries(this.charts).forEach(([key, chart]) => {
            if (!chart || key.startsWith('spark')) return;
        });
        // Re-tint filled datasets so charts remain readable in both themes.
        const tints = {
            cpu: colors.accent, mem: colors.green, net: colors.green, temp: colors.red,
            disk: colors.yellow, battery: colors.green,
        };
        if (this.charts.cpu) this.charts.cpu.data.datasets[0].backgroundColor = hexToRgba(colors.accent, 0.16);
        if (this.charts.mem) {
            this.charts.mem.data.datasets[0].backgroundColor = hexToRgba(colors.green, 0.28);
            this.charts.mem.data.datasets[1].backgroundColor = hexToRgba(colors.yellow, 0.22);
            this.charts.mem.data.datasets[2].backgroundColor = hexToRgba(colors.text, 0.12);
        }
        if (this.charts.net) {
            this.charts.net.data.datasets[0].backgroundColor = hexToRgba(colors.green, 0.25);
            this.charts.net.data.datasets[1].backgroundColor = hexToRgba(colors.red, 0.22);
        }
        if (this.charts.temp) this.charts.temp.data.datasets[0].backgroundColor = hexToRgba(colors.red, 0.14);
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
        update(this.charts.cpu, [loadSeries]);
        update(this.charts.mem, [this.seriesFor('memUsed'), this.seriesFor('memCached'), this.seriesFor('memAvail')]);
        update(this.charts.net, [this.seriesFor('netUp').map((v) => v / 1024 / 1024), this.seriesFor('netDown').map((v) => v / 1024 / 1024)]);
        update(this.charts.temp, [this.seriesFor('temp')]);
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
        const map = { cpu: 'cpu', mem: 'mem', net: 'net', temp: 'temp', disk: 'disk', cores: 'cores' };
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

    switchTab(tab) {
        if (!TABS.includes(tab)) return;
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
        if (tab === 'battery' || tab === 'charts') {
            requestAnimationFrame(() => {
                Object.values(this.charts).forEach((chart) => chart?.resize());
            });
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
        const focusable = modal.querySelector('input, select, button, [tabindex]');
        requestAnimationFrame(() => focusable?.focus());
    }

    hideModal(id) {
        const modal = $(id);
        if (!modal) return;
        modal.hidden = true;
        if (this.modalOpen === id) this.modalOpen = null;
        if (id === 'palette-modal') this.paletteItems = [];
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
                if (this.closeTopModal()) event.preventDefault();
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
