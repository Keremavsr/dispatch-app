// Custom tools: anything the user wants their agents to know about, added by hand in Tools. A tool is a name, an
// optional command Dispatch keeps running in a terminal of its own, and a note for the agents (what it is, where it
// listens, how to use it). Dispatch knows nothing else about it: a sign-in or any other question the program asks is
// answered by the user in that terminal. One process per tool for the whole app, shared by every project tab.
// Saved in ~/.dispatch/custom-tools.json; the terminal's text is mirrored to ~/.dispatch/tools/<id>.log for agents.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFile } = require('node:child_process');

const LOG_MAX = 200000;
const strip = s => String(s).replace(/\x1b\][^\x07]*(?:\x07|\x1b\\)/g, '').replace(/\x1b\[\d*C/g, ' ').replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, '').replace(/\x1b[()][A-Z0-9]/g, '').replace(/\r(?!\n)/g, '\n');
const cleanId = s => String(s || '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40);
const termName = id => `ctool-${id}`;

// A tool shows its own screen in the rail without any setup: GET /dispatch.json -> {"name","page","icon"} (see docs/custom-tools.md).
const LOCAL_HOSTS = new Set(['127.0.0.1', 'localhost', '[::1]']);
const WORD = /^[a-z][a-z0-9-]{0,23}$/i;
const URL_PORT_RE = /https?:\/\/(?:127\.0\.0\.1|localhost|\[::1\]):(\d+)/gi;
const CMD_PORT_RE = /(?:--port[=\s]+|-p\s+|PORT=)(\d+)/gi;
function portsOf(t) {
  const out = [];
  const add = port => { const n = Number(port); if (Number.isInteger(n) && n >= 1 && n <= 65535 && !out.includes(String(n))) out.push(String(n)); };
  const scan = (s, re) => { for (const m of String(s || '').matchAll(re)) add(m[1]); };
  scan(t?.page, URL_PORT_RE);
  scan(t?.command, URL_PORT_RE);
  scan(t?.command, CMD_PORT_RE);
  scan(t?.note, URL_PORT_RE);
  return out;
}
const portOf = t => portsOf(t)[0] || '';
// The manifest's page and icon: a path or a local URL on the same port as the probed origin. Anything else is dropped.
function resolveLocal(value, origin) {
  try {
    const base = new URL(origin);
    const u = new URL(String(value || ''), origin + '/');
    if (u.protocol !== base.protocol) return '';
    if (!LOCAL_HOSTS.has(u.hostname.toLowerCase())) return '';
    const uPort = u.port || (u.protocol === 'https:' ? '443' : '80');
    const bPort = base.port || (base.protocol === 'https:' ? '443' : '80');
    if (uPort !== bPort) return '';
    return u.toString();
  } catch { return ''; }
}

function create({ dir, spawn, platform = process.platform, fetchImpl = (...a) => fetch(...a), retryMs = [1000, 2000, 3000, 5000, 8000, 12000, 20000], slowRetryMs = 30000, maxRetryMs = 600000 }) {
  const file = () => path.join(dir(), 'custom-tools.json');
  const logFile = id => path.join(dir(), 'tools', `${id}.log`);
  const running = new Map(); // id -> { terminal, output, log, startedAt, exitCode }
  const listeners = new Set();
  const emit = (channel, value) => { for (const fn of listeners) try { fn(channel, value); } catch {} };

  function list() { try { const v = JSON.parse(fs.readFileSync(file(), 'utf8')); return Array.isArray(v) ? v.filter(t => t && t.id && t.name) : []; } catch { return []; } }
  function write(items) { fs.mkdirSync(dir(), { recursive: true }); fs.writeFileSync(file(), JSON.stringify(items, null, 2)); emit('custom-tools-changed', null); }
  // The rail icon must not depend on the tool running. Order: the copy saved the last time it loaded (iconData),
  // else a favicon in the tool's folder (public/ or root), else the renderer's live load, else a globe.
  const ICON_MAX = 256 * 1024;
  const ICON_TYPES = { '.svg': 'image/svg+xml', '.png': 'image/png', '.ico': 'image/x-icon' };
  const diskIcons = new Map(); // cwd -> { at, data }
  function diskIcon(cwd) {
    if (!cwd) return '';
    const hit = diskIcons.get(cwd);
    if (hit && Date.now() - hit.at < 60000) return hit.data;
    let data = '';
    for (const sub of ['public', '']) for (const ext of ['.svg', '.png', '.ico']) {
      if (data) break;
      try { const f = path.join(cwd, sub, 'favicon' + ext); const st = fs.statSync(f); if (st.isFile() && st.size <= ICON_MAX) data = `data:${ICON_TYPES[ext]};base64,${fs.readFileSync(f).toString('base64')}`; } catch {}
    }
    diskIcons.set(cwd, { at: Date.now(), data });
    return data;
  }
  // Called by the rail when it loaded a tool's icon from the running tool: keep a copy for when it is stopped.
  async function rememberIcon(id, url) {
    const t = list().find(x => x.id === id); if (!t) return false;
    const page = t.hidden ? '' : (t.page || t.detectedPage || '');
    let origin = '';
    try { origin = new URL(page).origin; } catch { return false; }
    const target = resolveLocal(url, origin); if (!target) return false;
    try {
      const r = await fetchImpl(target, { signal: AbortSignal.timeout(3000), redirect: 'error' });
      const type = (r.headers.get('content-type') || '').split(';')[0].trim().toLowerCase();
      if (!r.ok || !/^image\//.test(type)) { try { await r.body?.cancel(); } catch {} return false; }
      const buf = Buffer.from(await r.arrayBuffer());
      if (!buf.length || buf.length > ICON_MAX) return false;
      const data = `data:${type};base64,${buf.toString('base64')}`;
      const cur = list().find(x => x.id === id);
      if (!cur || cur.iconData === data) return true;
      write(list().map(x => x.id === id ? { ...x, iconData: data } : x));
      return true;
    } catch { return false; }
  }
  function status() {
    return list().map(t => { const r = running.get(t.id); const pageUrl = t.hidden ? '' : (t.page || t.detectedPage || ''); return { ...t, pageUrl, pageIcon: pageUrl && !t.page ? (t.detectedIcon || '') : '', iconData: pageUrl ? (t.iconData || diskIcon(t.cwd)) : '', terminal: termName(t.id), log: logFile(t.id), running: !!r && r.exitCode == null, exitCode: r?.exitCode ?? null, startedAt: r?.startedAt || null }; });
  }
  function save(input) {
    const name = String(input?.name || '').trim().slice(0, 60);
    if (!name) throw new Error('Give the tool a name.');
    const command = String(input?.command || '').trim(), cwd = String(input?.cwd || '').trim(), note = String(input?.note || '').trim().slice(0, 4000);
    if (!command && !note) throw new Error('Add a command to run, a note for the agents, or both.');
    if (cwd && !fs.existsSync(cwd)) throw new Error(`Folder not found: ${cwd}`);
    const items = list();
    const old = input.id ? items.find(t => t.id === input.id) : null;
    let id = old?.id || cleanId(name) || 'tool';
    if (!old) { const base = id; for (let i = 2; items.some(t => t.id === id); i++) id = `${base}-${i}`; }
    // A local web page the tool serves (its dashboard). Shown as a tab of its own in the rail.
    const page = String(input?.page || '').trim();
    if (page && !/^https?:\/\/(127\.0\.0\.1|localhost)(:\d+)?(\/|$)/i.test(page)) throw new Error('The page must be a local address, like http://127.0.0.1:3220');
    const nextPorts = portsOf({ page, command, note });
    const oldPorts = old ? portsOf(old) : [];
    const samePort = !!old && oldPorts[0] === nextPorts[0] && oldPorts.join(',') === nextPorts.join(',');
    const keepDetected = samePort && !page && !!old.detectedPage;
    const tool = { id, name, command, cwd, note, ...(page ? { page } : {}), ...(keepDetected ? { detectedPage: old.detectedPage, ...(old.detectedIcon ? { detectedIcon: old.detectedIcon } : {}) } : {}), ...(input.hidden ? { hidden: true } : {}), ...(old?.iconData && samePort ? { iconData: old.iconData } : {}), autostart: !!input.autostart && !!command, agents: input.agents !== false, ...(old?.stopped ? { stopped: true } : {}), ...((input.keepAlive ?? old?.keepAlive) ? { keepAlive: true } : {}) };
    write(old ? items.map(t => t.id === id ? tool : t) : [...items, tool]);
    const r = running.get(id);
    detect(id, { retry: !!r && r.exitCode == null });
    return tool;
  }
  // Finds the tool's own screen: /dispatch.json first, else a "/" that serves HTML. Async with a short timeout, never throws.
  // The result is cached on the entry (detectedPage / detectedIcon); a manual "page" always wins over it.
  const get = async url => { const r = await fetchImpl(url, { signal: AbortSignal.timeout(2000), redirect: 'error', headers: { accept: 'application/json, text/html' } }); return r; };
  async function probeOrigin(origin) {
    let responded = false;
    try {
      const r = await get(origin + '/dispatch.json');
      responded = true;
      if (r.ok && /json/i.test(r.headers.get('content-type') || '')) {
        const m = JSON.parse((await r.text()).slice(0, 20000));
        const page = resolveLocal(m?.page || '/', origin);
        if (page) { const raw = String(m?.icon || '').trim(); const icon = raw ? (WORD.test(raw) ? raw : resolveLocal(raw, origin)) : ''; return { found: { page, icon }, responded }; }
      } else { try { await r.body?.cancel(); } catch {} }
    } catch {}
    try {
      const r = await get(origin + '/');
      responded = true;
      const ok = r.ok && /text\/html/i.test(r.headers.get('content-type') || ''); try { await r.body?.cancel(); } catch {}
      if (ok) return { found: { page: origin + '/', icon: '' }, responded };
    } catch {}
    return { found: null, responded };
  }
  async function probe(t) {
    for (const port of portsOf(t)) {
      for (const host of ['127.0.0.1', 'localhost', '[::1]']) {
        const { found, responded } = await probeOrigin(`http://${host}:${port}`);
        if (found) return found;
        if (responded) break;
      }
    }
    return null;
  }
  const detecting = new Map(); // id -> run number, so a newer run replaces an older one
  const timers = new Map(); // id -> () => void, cancels any pending retry sleep
  const cancelDetect = id => {
    detecting.set(id, (detecting.get(id) || 0) + 1);
    const wake = timers.get(id); if (wake) { timers.delete(id); wake(); }
  };
  const clearCache = id => {
    const items = list(); const t = items.find(x => x.id === id);
    if (!t || (!t.detectedPage && !t.detectedIcon)) return;
    write(items.map(x => { if (x.id !== id) return x; const { detectedPage: _a, detectedIcon: _b, ...rest } = x; return rest; }));
  };
  async function detect(id, { retry = false } = {}) {
    cancelDetect(id);
    const run = detecting.get(id);
    const started = Date.now();
    for (let i = 0; ; i++) {
      const t = list().find(x => x.id === id); if (!t || detecting.get(id) !== run) return null;
      if (t.page || !portsOf(t).length) { clearCache(id); return null; }
      const found = await probe(t);
      if (detecting.get(id) !== run) return null;
      if (found) {
        const cur = list().find(x => x.id === id);
        if (cur && !cur.page && (cur.detectedPage !== found.page || (cur.detectedIcon || '') !== found.icon)) write(list().map(x => { if (x.id !== id) return x; const { detectedIcon: _i, ...rest } = x; return { ...rest, detectedPage: found.page, ...(found.icon ? { detectedIcon: found.icon } : {}) }; }));
        return found;
      }
      if (!retry) return null;
      const r = running.get(id);
      const isRunning = !!r && r.exitCode == null;
      let delay = 0;
      if (i < retryMs.length) delay = retryMs[i];
      else if (isRunning && Date.now() - started < maxRetryMs) delay = slowRetryMs;
      else return null;
      await new Promise(resolve => {
        const timer = setTimeout(() => { timers.delete(id); resolve(); }, delay);
        timer.unref?.();
        timers.set(id, () => { clearTimeout(timer); resolve(); });
      });
    }
  }
  function remove(id) { stop(id, { remember: false }); write(list().filter(t => t.id !== id)); try { fs.rmSync(logFile(id), { force: true }); } catch {} return true; }

  // The command line as the user typed it, through the system shell, so "start-api.bat", "npm start" or
  // "python server.py --port 8000" all work. The folder defaults to the folder of a file given by its path.
  // Windows: node-pty takes the command line as one string there, so cmd gets it exactly as typed (quotes intact).
  function shellFor(command) { return platform === 'win32' ? { file: process.env.ComSpec || 'cmd.exe', args: `/d /s /c "${command}"` } : { file: process.env.SHELL || '/bin/sh', args: ['-lc', command] }; }
  function folderFor(t) {
    if (t.cwd) return t.cwd;
    const m = t.command.match(/^"([^"]+)"|^(\S+)/); const first = m ? (m[1] || m[2]) : '';
    if (first && path.isAbsolute(first) && fs.existsSync(first)) return path.dirname(first);
    return dir();
  }
  // A tool the user stopped by hand stays off at the next launch (autostart skips it) until they start it again.
  function remember(id, stopped) { const items = list(); const t = items.find(x => x.id === id); if (!t || !!t.stopped === stopped) return; write(items.map(x => x.id === id ? (stopped ? { ...x, stopped: true } : (({ stopped: _s, ...rest }) => rest)(x)) : x)); }
  function start(id, { auto = false } = {}) {
    const t = list().find(x => x.id === id); if (!t) throw new Error('Tool not found.');
    if (!auto) remember(id, false);
    if (!t.command) throw new Error(`${t.name} has no command to run.`);
    const now = running.get(id); if (now && now.exitCode == null) return termName(id);
    const sh = shellFor(t.command);
    const terminal = spawn(sh.file, sh.args, { name: 'xterm-256color', cols: 110, rows: 30, cwd: folderFor(t), env: process.env });
    fs.mkdirSync(path.dirname(logFile(id)), { recursive: true });
    const header = `[Dispatch] ${new Date().toISOString()} started: ${t.command}\n`;
    const entry = { terminal, output: '', log: header, startedAt: new Date().toISOString(), exitCode: null };
    running.set(id, entry);
    let flush = null;
    const save = () => { flush = null; fs.writeFile(logFile(id), entry.log, () => {}); };
    // Chatty tools (a browser bridge with progress output) send many chunks a second. Running regexes over the whole
    // 200 KB log and sending one message per chunk blocked the main process and froze the window: strip only the
    // new text, trim with slack, write the log at most every 0.5 s (async) and send terminal text in 50 ms batches.
    let pending = '', sendTimer = null;
    const sendOut = () => { sendTimer = null; const d = pending; pending = ''; if (d) emit('terminal', { name: termName(id), data: d }); };
    terminal.onData(data => {
      entry.output += data; if (entry.output.length > LOG_MAX * 1.5) entry.output = entry.output.slice(-LOG_MAX);
      entry.log += strip(data).replace(/\n{3,}/g, '\n\n'); if (entry.log.length > LOG_MAX * 1.5) entry.log = entry.log.slice(-LOG_MAX);
      if (!flush) flush = setTimeout(save, 500);
      pending += data; if (!sendTimer) sendTimer = setTimeout(sendOut, 50);
    });
    terminal.onExit(({ exitCode }) => { entry.exitCode = exitCode ?? 0; entry.log += `\n[Dispatch] stopped (exit code ${entry.exitCode})\n`; clearTimeout(flush); save(); emit('custom-tools-changed', null); });
    save(); emit('custom-tools-changed', null);
    detect(id, { retry: true });
    return termName(id);
  }
  // The whole process tree: a .bat that starts node that starts Chrome must not leave anything behind.
  function stop(id, { remember: keep = true } = {}) {
    cancelDetect(id);
    if (keep) remember(id, true);
    const r = running.get(id); if (!r) return false;
    if (r.exitCode == null) { const pid = r.terminal.pid; try { if (platform === 'win32' && pid) execFile('taskkill', ['/PID', String(pid), '/T', '/F'], { windowsHide: true }, () => {}); else if (pid) { try { process.kill(-pid, 'SIGTERM'); } catch {} r.terminal.kill(); } } catch {} try { r.terminal.kill(); } catch {} }
    running.delete(id); emit('custom-tools-changed', null); return true;
  }
  // Quitting stops everything without counting as the user turning a tool off.
  function stopAll() { for (const id of [...running.keys()]) stop(id, { remember: false }); }
  function autostart() { for (const t of list()) if (!t.page && portOf(t)) detect(t.id, { retry: !t.command || !!t.stopped }); for (const t of list()) if (t.autostart && !t.stopped) try { start(t.id, { auto: true }); } catch (e) { console.error(`Custom tool ${t.name}:`, e.message); } }
  const byTerm = name => [...running.entries()].find(([id]) => termName(id) === name)?.[1];
  // What the agents are told, in their start prompt.
  // The boss may start, stop and restart them (dispatch tool ...); other agents report a broken tool to their lead.
  function prompt(boss = false) {
    const items = status().filter(t => t.agents);
    if (!items.length) return '';
    const manage = boss
      ? 'If one is down or erroring, run dispatch tool log <id> and dispatch tool restart <id> (also list, start, stop); if its terminal waits for the user (a sign-in, a question), tell the user.'
      : 'If a custom tool is not running or its terminal waits for the user (a sign-in, a question), tell your lead; do not try to start it yourself.';
    return `\nCustom tools the user added (use them when they fit the task):\n${items.map(t => `- ${t.name}${t.command ? ` [id ${t.id}] (Dispatch runs it for the user; its terminal output is in ${t.log}, read the end of it to see whether it is up or waiting for something)` : ''}${t.note ? `: ${t.note.replace(/\s*\n\s*/g, ' ')}` : ''}`).join('\n')}\n${manage}`;
  }
  // Last lines of a tool's log, for dispatch tool log.
  function tail(id, lines = 40) { const r = running.get(id); let text = r?.log; if (text == null) try { text = fs.readFileSync(logFile(id), 'utf8'); } catch { text = ''; } return text.split('\n').slice(-Math.max(1, Math.min(200, lines))).join('\n'); }
  return {
    list: status, detect, rememberIcon, save, remove, start, stop, stopAll, autostart, prompt, tail,
    output: name => byTerm(name)?.output ?? null,
    input: (name, data) => { const r = byTerm(name); if (!r || r.exitCode != null) return false; try { r.terminal.write(data); } catch {} return true; },
    resize: (name, cols, rows) => { const r = byTerm(name); if (!r || r.exitCode != null) return false; try { r.terminal.resize(cols, rows); } catch {} return true; },
    on: fn => { listeners.add(fn); return () => listeners.delete(fn); },
  };
}
module.exports = { create, cleanId, strip };
