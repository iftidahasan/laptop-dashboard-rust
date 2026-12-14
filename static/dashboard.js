// Laptop Dashboard - Frontend JS
class Dashboard {
    constructor() {
        this.ws = null;
        this.charts = {};
        this.history = { cpu: [], ram: [], disk: [], net_up: [], net_down: [] };
        this.maxPoints = 60;
        this.reconnectAttempts = 0;
        this.maxReconnectAttempts = 10;
        this.init();
    }

    init() {
        this.initCharts();
        this.connectWS();
        this.setupTabs();
        this.setupFilters();
        this.setupControlButtons();
    }

    initCharts() {
        const commonOptions = {
            animation: false,
            responsive: true,
            maintainAspectRatio: false,
            plugins: { legend: { display: false } },
            scales: {
                x: { display: false },
                y: { display: false, min: 0, max: 100 }
            },
            elements: { point: { radius: 0 }, line: { tension: 0.3, borderWidth: 2 } }
        };

        this.charts.cpu = new Chart(document.getElementById('cpu-chart'), {
            type: 'line', data: { labels: [], datasets: [{ data: [], borderColor: '#58a6ff', backgroundColor: 'rgba(88,166,255,0.1)' }] }, options: commonOptions
        });
        this.charts.ram = new Chart(document.getElementById('ram-chart'), {
            type: 'line', data: { labels: [], datasets: [{ data: [], borderColor: '#3fb950', backgroundColor: 'rgba(63,185,80,0.1)' }] }, options: commonOptions
        });
        this.charts.disk = new Chart(document.getElementById('disk-chart'), {
            type: 'line', data: { labels: [], datasets: [{ data: [], borderColor: '#d29922', backgroundColor: 'rgba(210,153,34,0.1)' }] }, options: { ...commonOptions, scales: { ...commonOptions.scales, y: { ...commonOptions.scales.y, max: 100 } } }
        });
        this.charts.net = new Chart(document.getElementById('net-chart'), {
            type: 'line', data: { 
                labels: [], 
                datasets: [
                    { data: [], borderColor: '#3fb950', backgroundColor: 'rgba(63,185,80,0.1)', label: 'Up' },
                    { data: [], borderColor: '#f85149', backgroundColor: 'rgba(248,81,73,0.1)', label: 'Down' }
                ] 
            }, options: { ...commonOptions, scales: { ...commonOptions.scales, y: { display: false, min: 0 } } }
        });
    }

    connectWS() {
        const wsProto = location.protocol === 'https:' ? 'wss:' : 'ws:';
        this.ws = new WebSocket(`${wsProto}//${location.host}/ws`);

        this.ws.onopen = () => {
            console.log('WS connected');
            this.updateWSStatus(true);
            this.reconnectAttempts = 0;
        };
        
        this.ws.onmessage = (event) => {
            try {
                const msg = JSON.parse(event.data);
                this.handleMessage(msg);
            } catch (e) {
                console.error('WS parse error:', e);
            }
        };
        
        this.ws.onclose = () => {
            console.log('WS disconnected');
            this.updateWSStatus(false);
            this.scheduleReconnect();
        };
        
        this.ws.onerror = (err) => {
            console.error('WS error:', err);
        };
    }

    scheduleReconnect() {
        if (this.reconnectAttempts < this.maxReconnectAttempts) {
            const delay = Math.min(1000 * Math.pow(2, this.reconnectAttempts), 30000);
            this.reconnectAttempts++;
            setTimeout(() => this.connectWS(), delay);
        }
    }

    updateWSStatus(connected) {
        const indicator = document.getElementById('ws-status');
        const text = document.getElementById('ws-text');
        if (connected) {
            indicator.classList.add('ws-connected');
            indicator.classList.remove('ws-disconnected');
            text.textContent = 'connected';
        } else {
            indicator.classList.add('ws-disconnected');
            indicator.classList.remove('ws-connected');
            text.textContent = 'disconnected';
        }
    }

    handleMessage(msg) {
        switch (msg.type) {
            case 'Init':
                this.handleInit(msg.data);
                break;
            case 'Resources':
                this.handleResources(msg.data);
                break;
            case 'Ports':
                this.renderPorts(msg.data);
                break;
            case 'Processes':
                this.renderProcesses(msg.data);
                break;
            case 'Services':
                this.renderServices(msg.data);
                break;
        }
    }

    handleInit(data) {
        // System info
        document.getElementById('hostname').textContent = data.system.hostname;
        document.getElementById('sys-kernel').textContent = data.system.kernel;
        document.getElementById('sys-distro').textContent = data.system.distro;
        document.getElementById('sys-arch').textContent = data.system.arch;
        document.getElementById('sys-cpu').textContent = `${data.system.cpu_count} (${data.system.cpu_count_physical} phys)`;
        document.getElementById('uptime').textContent = data.system.uptime_human;
        
        // Initial render
        this.handleResources(data.resources);
        this.renderPorts(data.ports);
        this.renderProcesses(data.processes);
        this.renderServices(data.services);
    }

    handleResources(r) {
        // Update stat cards
        document.getElementById('cpu-pct').textContent = r.cpu_percent.toFixed(1) + '%';
        document.getElementById('ram-pct').textContent = r.memory_percent.toFixed(1) + '%';
        document.getElementById('disk-pct').textContent = r.disk_percent.toFixed(1) + '%';
        document.getElementById('load-avg').textContent = `${r.load_1m.toFixed(2)} ${r.load_5m.toFixed(2)} ${r.load_15m.toFixed(2)}`;
        document.getElementById('cpu-cores').textContent = r.cpu_per_core.length;
        
        document.getElementById('ram-used').textContent = this.formatBytes(r.memory_used_mb * 1024 * 1024);
        document.getElementById('ram-total').textContent = this.formatBytes(r.memory_total_mb * 1024 * 1024);
        document.getElementById('disk-used').textContent = this.formatBytes(r.disk_used_gb * 1024 * 1024 * 1024);
        document.getElementById('disk-total').textContent = this.formatBytes(r.disk_total_gb * 1024 * 1024 * 1024);

        // Backend sends MB/s, convert to bytes/s for display
        const upBytes = r.net_sent_mb_s * 1024 * 1024;
        const downBytes = r.net_recv_mb_s * 1024 * 1024;
        document.getElementById('net-up').textContent = this.formatSpeed(upBytes);
        document.getElementById('net-down').textContent = this.formatSpeed(downBytes);
        document.getElementById('net-total').textContent = `↑ ${this.formatSpeed(upBytes)} ↓ ${this.formatSpeed(downBytes)}`;

        // Update charts
        this.addPoint('cpu', r.cpu_percent);
        this.addPoint('ram', r.memory_percent);
        this.addPoint('disk', r.disk_percent);
        this.addPoint('net_up', r.net_sent_mb_s * 1024 * 1024); // bytes/s
        this.addPoint('net_down', r.net_recv_mb_s * 1024 * 1024);
        
        this.updateCharts();
    }

    addPoint(key, value) {
        this.history[key].push(value);
        if (this.history[key].length > this.maxPoints) this.history[key].shift();
    }

    updateCharts() {
        const labels = Array.from({ length: this.history.cpu.length }, (_, i) => i);
        
        this.charts.cpu.data.labels = labels;
        this.charts.cpu.data.datasets[0].data = this.history.cpu;
        this.charts.cpu.update('none');

        this.charts.ram.data.labels = labels;
        this.charts.ram.data.datasets[0].data = this.history.ram;
        this.charts.ram.update('none');

        this.charts.disk.data.labels = labels;
        this.charts.disk.data.datasets[0].data = this.history.disk;
        this.charts.disk.update('none');

        this.charts.net.data.labels = labels;
        this.charts.net.data.datasets[0].data = this.history.net_up;
        this.charts.net.data.datasets[1].data = this.history.net_down;
        this.charts.net.update('none');
    }

    renderPorts(ports) {
        const tbody = document.querySelector('#ports-table tbody');
        const filter = document.getElementById('port-filter').value.toLowerCase();
        
        tbody.innerHTML = ports
            .filter(p => p.port.toString().includes(filter) || 
                        p.protocol.includes(filter) || 
                        p.process_name.toLowerCase().includes(filter) ||
                        p.command.toLowerCase().includes(filter))
            .map(p => `
                <tr>
                    <td class="font-mono">${p.port}</td>
                    <td><span class="badge badge-blue">${p.protocol.toUpperCase()}</span></td>
                    <td class="font-mono">${p.pid || '-'}</td>
                    <td>${p.process_name || '-'}</td>
                    <td>${p.username || '-'}</td>
                    <td class="font-mono text-[var(--text-muted)] text-xs max-w-[300px] truncate">${p.command || '-'}</td>
                </tr>
            `).join('');
    }

    renderProcesses(processes) {
        const tbody = document.querySelector('#processes-table tbody');
        const filter = document.getElementById('proc-filter').value.toLowerCase();
        
        tbody.innerHTML = processes
            .filter(p => p.name.toLowerCase().includes(filter) || 
                        p.cmdline.toLowerCase().includes(filter) ||
                        p.pid.toString().includes(filter))
            .map(p => `
                <tr>
                    <td class="font-mono">${p.pid}</td>
                    <td>${p.name}</td>
                    <td class="font-mono">${p.cpu_percent.toFixed(1)}</td>
                    <td class="font-mono">${p.memory_percent.toFixed(1)}</td>
                    <td class="font-mono">${p.memory_mb.toFixed(1)}</td>
                    <td>${p.username}</td>
                    <td><span class="badge ${this.getStatusBadge(p.status)}">${p.status}</span></td>
                    <td class="font-mono text-[var(--text-muted)] text-xs max-w-[300px] truncate">${p.cmdline || '-'}</td>
                </tr>
            `).join('');
    }

    getStatusBadge(status) {
        const s = status.toLowerCase();
        if (s.includes('run')) return 'badge-green';
        if (s.includes('sleep') || s.includes('idle')) return 'badge-yellow';
        if (s.includes('zombie') || s.includes('dead')) return 'badge-red';
        return 'badge-blue';
    }

    renderServices(services) {
        const systemd = services.filter(s => s.service_type === 'systemd');
        const docker = services.filter(s => s.service_type === 'docker');
        
        document.getElementById('svc-systemd-count').textContent = systemd.length;
        document.getElementById('svc-docker-count').textContent = docker.length;
        
        document.querySelector('#services-systemd-table tbody').innerHTML = systemd.map(s => `
            <tr>
                <td class="font-mono text-sm">${s.name}</td>
                <td><span class="badge badge-green">${s.status}</span></td>
                <td class="text-[var(--text-muted)] text-sm">${s.description}</td>
            </tr>
        `).join('');
        
        document.querySelector('#services-docker-table tbody').innerHTML = docker.map(s => `
            <tr>
                <td class="font-mono text-sm">${s.name}</td>
                <td><span class="badge badge-purple">${s.status}</span></td>
                <td class="text-[var(--text-muted)] text-sm font-mono">${s.description.replace('Ports: ', '')}</td>
            </tr>
        `).join('');
    }

    setupTabs() {
        window.switchTab = (tab) => {
            document.querySelectorAll('[role="tabpanel"]').forEach(p => p.classList.add('hidden'));
            document.querySelectorAll('.tab-btn').forEach(b => b.classList.remove('active'));
            document.getElementById('tab-' + tab).classList.remove('hidden');
            document.querySelector(`[data-tab="${tab}"]`).classList.add('active');
        };
    }

    setupFilters() {
        document.getElementById('port-filter').addEventListener('input', (e) => {
            // Re-render will happen on next WS update, or trigger manually
            const msg = { type: 'Ports', data: [] }; // placeholder
        });
        document.getElementById('proc-filter').addEventListener('input', (e) => {
            // Same
        });
    }

    formatBytes(bytes) {
        if (bytes < 1024) return bytes + ' B';
        const units = ['KB', 'MB', 'GB', 'TB'];
        let i = 0;
        while (bytes >= 1024 && i < units.length - 1) {
            bytes /= 1024;
            i++;
        }
        return bytes.toFixed(1) + ' ' + units[i];
    }

    formatSpeed(bytesPerSec) {
        return this.formatBytes(bytesPerSec) + '/s';
    }

    async sendControl(action, value) {
        try {
            const response = await fetch('/api/control', {
                method: 'POST',
                headers: {
                    'Content-Type': 'application/json',
                    'X-Requested-With': 'fetch'
                },
                body: JSON.stringify({ action, value })
            });
            const result = await response.json();
            
            // Special handling for display_status - show in dedicated status div
            if (action === 'display_status' && result.success) {
                this.showDisplayStatus(result.message);
            } else {
                this.showToast(result.message, result.success ? 'success' : 'error');
            }
        } catch (e) {
            this.showToast('Control request failed: ' + e.message, 'error');
        }
    }

    showToast(message, type = 'info') {
        const toast = document.getElementById('ctrl-toast');
        toast.textContent = message;
        toast.className = 'fixed bottom-4 right-4 z-50 px-4 py-3 rounded border transition-all duration-300';
        if (type === 'success') {
            toast.classList.add('bg-[var(--green)]', 'border-[var(--green)]', 'text-black');
        } else if (type === 'error') {
            toast.classList.add('bg-[var(--red)]', 'border-[var(--red)]', 'text-white');
        } else {
            toast.classList.add('bg-[var(--accent)]', 'border-[var(--accent)]', 'text-white');
        }
        toast.classList.remove('hidden');
        setTimeout(() => toast.classList.add('hidden'), 3000);
    }

    showDisplayStatus(message) {
        const statusDiv = document.getElementById('display-status');
        if (statusDiv) {
            statusDiv.textContent = message;
            statusDiv.classList.remove('hidden');
            // Auto-hide after 5 seconds
            setTimeout(() => statusDiv.classList.add('hidden'), 5000);
        }
    }

    setupControlButtons() {
        document.querySelectorAll('.ctrl-btn').forEach(btn => {
            btn.addEventListener('click', () => {
                const action = btn.dataset.action;
                const value = btn.dataset.value;
                this.sendControl(action, value);
            });
        });
    }
}

// Initialize on load
document.addEventListener('DOMContentLoaded', () => {
    window.dashboard = new Dashboard();
});