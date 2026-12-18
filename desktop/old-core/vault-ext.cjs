// Vault extras in the main process: git sync between computers (vault-sync.cjs), quick capture and the request
// inbox for the CLI and hooks (vault-capture.cjs), and the Claude Code / Codex hooks (vault-hooks.cjs).
// All of it is idle while vault mode is off: the IPC answers "vault mode is off", nothing is synced, the inbox waits.
//
// IPC (main-process handlers, reachable from every tab and from remote/mobile through tabCall):
//   vault-sync:status                 -> { enabled, remote, branch, auto, intervalMinutes, vault, repo, running, last }
//   vault-sync:settings (patch)       -> status; patch keys: enabled, remote, branch, auto, intervalMinutes
//   vault-sync:run                    -> the run's result (also stored as status.last)
//   vault-sync:allow (hashes)         -> status; lets reported lines (secretHits[].hash) through after the user checked them
//   vault-capture:add ({ text, project? })  -> { status, path, id, day }; project defaults to the tab's vault project
//   vault-capture:list ({ days?, project? }) -> unticked quick notes [{ path, line, day, time, project, text, id }]
//   vault-capture:done ({ path, id, done? }) -> ticks (or unticks) a quick note
//   vault-capture:inbox               -> { waiting, rejected: [{ file, kind, text, project, error, at }] }
//   vault-capture:dismiss (file)      -> drops a refused request
//   vault-hooks:status                -> { claude: { file, installed, events }, codex: { file, installed, events, hooksFeature, config } }
//   vault-hooks:install (clients?)    -> { claude?: { file, changed, backup }, codex?: ..., status }
//   vault-hooks:uninstall (clients?)  -> same shape
// Event to the windows: 'vault-ext' with { sync } after a sync run, { capture } after the inbox wrote something.
const fs = require('node:fs');
const path = require('node:path');

const readJson = f => { try { const v = JSON.parse(fs.readFileSync(f, 'utf8')); return v && typeof v === 'object' ? v : {}; } catch { return {}; } };

function create({ globalDir, workspaceFor = () => null, bin, notify = () => {}, log = (...a) => console.warn(...a), openVault: openOverride }) {
  const dir = () => (typeof globalDir === 'function' ? globalDir() : globalDir);
  const memSettings = () => ({ vaultEnabled: false, vaultPath: '', vaultCompanionDir: 'Ana', secretFilter: true, ...readJson(path.join(dir(), 'memory-global.json')) });
  const vaultOn = () => { const s = memSettings(); return !!(s.vaultEnabled && s.vaultPath && fs.existsSync(s.vaultPath)); };
  function openVault() {
    if (openOverride) return openOverride();
    const s = memSettings();
    if (!s.vaultEnabled || !s.vaultPath || !fs.existsSync(s.vaultPath)) return null;
    return require('./vault.cjs').open({ root: s.vaultPath, stateDir: dir(), companionDir: s.vaultCompanionDir || 'Ana', secretFilter: s.secretFilter !== false });
  }
  const needVault = () => { const v = openVault(); if (!v) throw new Error('Vault mode is off. Turn it on in Settings > Memory first.'); return v; };
  const sync = require('./vault-sync.cjs').create({ globalDir: dir(), vaultRoot: () => (vaultOn() ? memSettings().vaultPath : ''), lockFile: () => { const v = openVault(); return v ? v.lockFile : ''; } });
  const capture = require('./vault-capture.cjs');
  const hooks = require('./vault-hooks.cjs').create({ bin, stateDir: dir() });
  const projectFor = e => { const ws = workspaceFor(e); return ws ? String(readJson(path.join(ws, '.dispatch', 'memory-project.json')).vaultProject || '').trim() : ''; };

  // ── inbox: drained on start, when a file lands, and every minute ──
  let watcher = null, timer = null, syncTimer = null, draining = null, again = false;
  function drainSoon() {
    if (draining) { again = true; return draining; }
    draining = capture.drain({ globalDir: dir(), openVault }).then(r => { if (r.done || r.rejected) notify('vault-ext', { capture: r }); return r; }, e => { log('Vault inbox:', e.message); return null; })
      .finally(() => { draining = null; if (again) { again = false; drainSoon(); } });
    return draining;
  }
  async function runSync() { const r = await sync.run(); notify('vault-ext', { sync: r }); return r; }
  function schedule() {
    clearTimeout(syncTimer); syncTimer = null;
    const s = sync.settings();
    if (!s.enabled || !s.auto) return;
    const tick = () => { if (vaultOn()) runSync().catch(() => {}); syncTimer = setTimeout(tick, s.intervalMinutes * 60000); syncTimer.unref?.(); };
    syncTimer = setTimeout(tick, 20000); syncTimer.unref?.();
  }
  function start() {
    const inbox = capture.inboxDir(dir());
    try { fs.mkdirSync(inbox, { recursive: true }); watcher = fs.watch(inbox, () => { setTimeout(drainSoon, 150); }); watcher.on('error', () => {}); watcher.unref?.(); } catch {}
    timer = setInterval(drainSoon, 60000); timer.unref?.();
    setTimeout(drainSoon, 3000).unref?.();
    schedule();
  }
  function stop() { try { watcher?.close(); } catch {} clearInterval(timer); clearTimeout(syncTimer); watcher = timer = syncTimer = null; }

  const handlers = {
    'vault-sync:status': () => sync.status(),
    'vault-sync:settings': async (_e, patch) => { sync.saveSettings(patch || {}); schedule(); return sync.status(); },
    'vault-sync:run': () => { if (!vaultOn()) throw new Error('Vault mode is off. Turn it on in Settings > Memory first.'); return runSync(); },
    'vault-sync:allow': async (_e, hashes) => { sync.allow(hashes); return sync.status(); },
    'vault-capture:add': async (e, a = {}) => { const r = await capture.capture(needVault(), { text: a.text, project: a.project != null ? a.project : projectFor(e), source: 'app' }); notify('vault-ext', { capture: { done: 1 } }); return r; },
    'vault-capture:list': (_e, a = {}) => capture.pending(needVault(), a || {}),
    'vault-capture:done': async (_e, a = {}) => capture.settle(needVault(), a || {}),
    'vault-capture:inbox': () => capture.inbox(dir()),
    'vault-capture:dismiss': (_e, file) => capture.dismiss(dir(), file),
    'vault-hooks:status': () => hooks.status(),
    'vault-hooks:install': (_e, clients) => { if (!vaultOn()) throw new Error('Vault mode is off. Turn it on in Settings > Memory first.'); return hooks.install(clients); },
    'vault-hooks:uninstall': (_e, clients) => hooks.uninstall(clients),
  };
  // Written out one by one so the mobile coverage test (mobile-protocol.test.cjs) sees every channel.
  function register(ipc) {
    const h = handlers;
    ipc.handle('vault-sync:status', h['vault-sync:status']); ipc.handle('vault-sync:settings', h['vault-sync:settings']); ipc.handle('vault-sync:run', h['vault-sync:run']); ipc.handle('vault-sync:allow', h['vault-sync:allow']);
    ipc.handle('vault-capture:add', h['vault-capture:add']); ipc.handle('vault-capture:list', h['vault-capture:list']); ipc.handle('vault-capture:done', h['vault-capture:done']); ipc.handle('vault-capture:inbox', h['vault-capture:inbox']); ipc.handle('vault-capture:dismiss', h['vault-capture:dismiss']);
    ipc.handle('vault-hooks:status', h['vault-hooks:status']); ipc.handle('vault-hooks:install', h['vault-hooks:install']); ipc.handle('vault-hooks:uninstall', h['vault-hooks:uninstall']);
  }
  return { register, start, stop, drain: drainSoon, sync, hooks, handlers };
}

module.exports = { create };
