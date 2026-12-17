// The core behind the window: everything that still runs in Node (agents, terminals, accounts, updates, tray). It loads
// the unchanged electron/main.cjs, without any page of its own, and answers the window over a bridge that only this
// computer reaches. Three ways to run:
//   installed / live   the user's own ~/.dispatch and %APPDATA%\Dispatch, so sealed passwords open as before
//   preview            DISPATCH_HOME points at a home of its own
//   --check            opens every sealed value once, prints how many work, and stops (no values are printed)
const http = require('http'), path = require('path'), fs = require('fs'), os = require('os');
const electron = require('electron');
const { app, ipcMain, BaseWindow, BrowserWindow, WebContentsView, dialog } = electron;
// In the installed app electron/ lies next to this folder; in the source tree it is in desktop/.
const here = f => [[f], ['..', 'electron', f], ['..', '..', 'desktop', 'electron', f]].map(p => path.join(__dirname, ...p)).find(p => fs.existsSync(p));
const take = k => { const v = process.env[k]; delete process.env[k]; return v || ''; };
const port = Number(take('DISPATCH_BRIDGE_PORT')), token = take('DISPATCH_BRIDGE_TOKEN'), parent = Number(take('DISPATCH_PARENT'));
const check = process.argv.includes('--check'), front = take('DISPATCH_FRONT');
// main.cjs forgets DISPATCH_HOME when an agent started it, and would then write into the real ~/.dispatch.
for (const k of ['DISPATCH_AGENT', 'MYARMY_AGENT', 'MYARMY_HOME', 'DISPATCH_INDEX_INFO', 'AGENT_BROWSER_CONFIG']) delete process.env[k];
const live = process.env.DISPATCH_CORE_LIVE === '1'; delete process.env.DISPATCH_CORE_LIVE;
if (live) delete process.env.DISPATCH_HOME; else if (!process.env.DISPATCH_HOME) { console.error('No DISPATCH_HOME: not starting'); process.exit(3); }
const home = process.env.DISPATCH_HOME;
const data = take('DISPATCH_CORE_DATA'); // only for tests: the settings folder of a copy
app.setPath('userData', live ? data || path.join(app.getPath('appData'), 'Dispatch') : path.join(home, 'electron'));
const globalDir = path.join(home || os.homedir(), '.dispatch');

if (check) {
  app.whenReady().then(() => {
    const { safeStorage } = electron, out = {};
    const walk = (v, f) => { if (typeof v === 'string') { if (!v.startsWith('djEw')) return; try { safeStorage.decryptString(Buffer.from(v, 'base64')); f.ok++; } catch { f.bad++; } } else if (v && typeof v === 'object') for (const x of Object.values(v)) walk(x, f); };
    for (const n of fs.readdirSync(globalDir).filter(n => n.endsWith('.json'))) { const f = { ok: 0, bad: 0 }; try { walk(JSON.parse(fs.readFileSync(path.join(globalDir, n), 'utf8')), f); } catch {} if (f.ok || f.bad) out[n] = f; }
    fs.writeFileSync(1, JSON.stringify(out) + '\n'); app.exit(0);
  });
  return;
}

// ── What main.cjs registers, and what it tells its pages ──
const handlers = new Map(), listeners = new Map();
const handle = ipcMain.handle.bind(ipcMain), on = ipcMain.on.bind(ipcMain);
ipcMain.handle = (c, fn) => { handlers.set(c, fn); return handle(c, fn); };
ipcMain.on = (c, fn) => { (listeners.get(c) || listeners.set(c, []).get(c)).push(fn); return on(c, fn); };
const wire = require(here('remote-wire.cjs')), clients = new Set();
const tell = (channel, value) => { if (!clients.size) return; const line = `data: ${JSON.stringify({ channel, value: wire.encode(value) })}\n\n`; for (const c of clients) c.write(line); };
// Of this window, also while it works on another computer.
const SHARED = new Set(['tabs', 'tab-shown', 'voice-toggle', 'voice-result', 'voice-live', 'tray-nav', 'pack-open', 'update']);
// The tab in front: main.cjs shows its view and hides the others. Only that tab speaks to the window.
let ahead = null; const pages = new Map();
const visible = WebContentsView.prototype.setVisible;
WebContentsView.prototype.setVisible = function (v) { const wc = this.webContents; pages.set(wc.id, wc); if (v) ahead = wc; return visible.call(this, v); };
app.on('web-contents-created', (_e, wc) => {
  const send = wc.send.bind(wc), load = wc.loadFile.bind(wc);
  wc.send = (channel, ...args) => { try { if (!wc.isDestroyed() && wc.getURL()) send(channel, ...args); } catch {} if (wc === ahead && (!away.target || LOCAL.test(channel) || SHARED.has(channel))) tell(channel, args[0]); };
  // The window draws the tabs itself: their page is never loaded (the voice overlay and the tray menu are).
  wc.loadFile = (file, o) => { if (path.basename(file) !== 'index.html' || o?.hash) return load(file, o); setImmediate(() => wc.emit('did-finish-load')); return Promise.resolve(); };
});

// ── The window lives in another program ──
const seen = { focus: false, visible: true, minimized: false }; let main = null;
const own = w => !(w instanceof BrowserWindow);
for (const [name, fn] of Object.entries({
  show: () => tell('window:show', true), showInactive: () => tell('window:show', true), focus: () => {}, restore: () => {}, hide: () => tell('window:hide', true),
  isFocused: () => seen.focus, isVisible: () => seen.visible, isMinimized: () => seen.minimized,
  setOverlayIcon: (i, text) => tell('window:badge', { png: i && !i.isEmpty() ? i.toPNG().toString('base64') : '', text: text || '' }),
})) { const old = BaseWindow.prototype[name]; BaseWindow.prototype[name] = function (...a) { if (!own(this)) return old.apply(this, a); main = this; return fn(...a); }; }
// A file picker belongs to the window in front, not to the hidden one.
for (const k of ['showOpenDialog', 'showSaveDialog', 'showMessageBox']) { const old = dialog[k].bind(dialog); dialog[k] = (...a) => old(a.length > 1 ? a[1] : a[0]); }
if (front) {
  const login = app.setLoginItemSettings.bind(app), was = app.getLoginItemSettings.bind(app);
  app.setLoginItemSettings = o => login({ ...o, path: front }); app.getLoginItemSettings = o => was({ ...o, path: front });
}
handlers.set('window:state', (_e, s) => { const f = seen.focus; Object.assign(seen, s); if (s.focus && !f) main?.emit('focus'); return true; });
handlers.set('core:quit', () => { setImmediate(() => app.quit()); return true; });
handlers.set('core:restore-tabs', () => restoreRest());
handlers.set('voice:mic-name', (_e, name) => micByName(String(name || '')));

// The other tabs continue their operations too, as their pages did when they loaded.
let restored = false;
async function restoreRest() {
  if (restored) return false; restored = true;
  for (const [, wc] of pages) {
    if (wc === ahead || wc.isDestroyed()) continue;
    const call = (c, ...a) => handlers.get(c)({ sender: wc }, ...a);
    try { const info = await call('info'), id = info?.operations?.[0]?.id; if (id && !info.needsFolder) await call('operations:resume', id); } catch (e) { console.error('restore', e); }
    await new Promise(r => setTimeout(r, 800));
  }
  return true;
}

// ── Once, on the first start after the old app: what its pages kept for themselves ──
async function inPage(code) {
  const w = new BrowserWindow({ show: false, width: 300, height: 200, webPreferences: { sandbox: true } });
  try { await w.loadFile(here('blank.html')); return await w.webContents.executeJavaScript(code, true); } finally { w.destroy(); }
}
const DEVICES = `navigator.mediaDevices.enumerateDevices().then(l => l.filter(d => d.kind === 'audioinput' && d.deviceId !== 'default' && d.deviceId !== 'communications').map(d => ({ id: d.deviceId, name: d.label.replace(/ \\([0-9a-f]{4}:[0-9a-f]{4}\\)$/i, '') })))`;
const readJson = f => { try { return JSON.parse(fs.readFileSync(f, 'utf8')) || {}; } catch { return {}; } };
const writeJson = (f, v) => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f + '.part', JSON.stringify(v, null, 2)); fs.renameSync(f + '.part', f); };
async function moveIn() {
  const file = path.join(globalDir, 'interface.json'), mine = readJson(file); if (mine.from) return;
  const kept = await inPage('Object.fromEntries(Object.entries(localStorage))');
  const next = { ...mine, from: 'electron' }, put = (to, v) => { if (v && next[to] === undefined) next[to] = v; };
  put('lang', kept['dispatch.lang']); put('skills-view', kept['skills-view']); put('side-panes', kept['dispatch.sidePanes']);
  const ui = readJson(path.join(globalDir, 'ui.json')), patch = {};
  if (!ui.railFolders && kept['dispatch.railFolders']) try { patch.railFolders = JSON.parse(kept['dispatch.railFolders']); } catch {}
  if (ui.voiceMic && !next.mic) { const d = (await inPage(DEVICES)).find(d => d.id === ui.voiceMic); if (d?.name) next.mic = d.name; }
  if (Object.keys(patch).length) writeJson(path.join(globalDir, 'ui.json'), { ...readJson(path.join(globalDir, 'ui.json')), ...patch });
  writeJson(file, next); tell('moved-in', next);
}
// The recorder in other apps is still a page and knows a microphone by its own id.
async function micByName(name) { const id = name ? (await inPage(DEVICES)).find(d => d.name === name)?.id || '' : ''; await handlers.get('ui:set')({ sender: ahead }, { voiceMic: id }); return id; }

// ── The bridge ──
// Working on another computer (Settings > Other computers): calls go there and its events come back, as preload.cjs did.
const LOCAL = /^(remote:|overlay:|tray:|tabs:|window:|core:|update:|voice:mic-name|mobile:)/, client = require('crypto').randomUUID();
const away = { target: null, state: 'local', error: '', ear: null, versions: null, later: '' };
const awayState = () => ({ state: away.state, error: away.error, versions: away.versions, name: away.target?.name || '', host: away.target?.hosts?.[0] || '' });
const setAway = (state, error = '') => { Object.assign(away, { state, error }); tell('remote:state', awayState()); };
const there = p => `http://${away.target.hosts[0]}:${away.target.port}${p}?token=${encodeURIComponent(away.target.token)}&client=${client}`;
async function post(p, payload) {
  const r = await fetch(there(p), { method: 'POST', body: JSON.stringify(payload) }), v = await r.json().catch(() => ({ error: `HTTP ${r.status}` }));
  if (r.status !== 200 || v.error) throw new Error(v.error || `HTTP ${r.status}`); return v;
}
async function listen(mine) {
  while (away.ear === mine) {
    try {
      const r = await fetch(there('/events'), { signal: mine.signal });
      if (r.status !== 200) { if (away.ear === mine) setAway('failed', 'The other computer refused the connection. Its link may have changed.'); return; }
      setAway('connected'); void compare(); let rest = ''; const text = new TextDecoder();
      for await (const part of r.body) {
        rest += text.decode(part, { stream: true }); const lines = rest.split('\n'); rest = lines.pop();
        for (const l of lines) if (l.startsWith('data: ')) {
          const { channel, value } = JSON.parse(l.slice(6));
          if (channel === 'remote:clipboard') { if (value.client === client) electron.clipboard.writeText(String(value.text ?? '')); continue; }
          if (channel === 'remote:dialog') { if (value.client === client) tell(channel, value); continue; }
          if (!LOCAL.test(channel) && !SHARED.has(channel)) tell(channel, wire.decode(value));
        }
      }
    } catch {}
    if (away.ear !== mine) return;
    if (away.state === 'connected') setAway('lost');
    await new Promise(r => setTimeout(r, 3000));
  }
}
// Two computers, two versions: they connect, but much can fail, so it is always said, and stays next to the name after Later. The window offers to
// update the older one, also when that is the other computer.
const older = (a, b) => { const x = String(a).split('.').map(Number), y = String(b).split('.').map(Number); for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) < (y[i] || 0); return false; };
const setVersions = patch => { away.versions = patch && { ...away.versions, ...patch }; setAway(away.state, away.error); };
async function compare() {
  try {
    const mine = (await handlers.get('update:status')()).current, theirs = (await far('update:status')).current, pair = `${mine} ${theirs}`;
    setVersions({ mine, theirs, later: away.later === pair, old: older(theirs, mine) ? 'there' : older(mine, theirs) ? 'here' : '', step: '', progress: 0, error: '' });
  } catch { away.versions = null; }
}
handlers.set('core:later', () => { if (away.versions) { away.later = `${away.versions.mine} ${away.versions.theirs}`; setVersions({ later: true, error: '' }); } return true; });
/** Brings the older one up to date: it looks for the update, loads it and restarts. side: 'there' or 'here'. */
handlers.set('core:update', async (_e, side) => {
  if (!away.versions || away.versions.step) return false;
  const on = (c, ...a) => side === 'there' ? far(c, ...a) : handlers.get(c)(event(), ...a);
  away.later = ''; setVersions({ step: 'checking', progress: 0, error: '', later: false });
  try {
    let s = await on('update:status'); if (!s.ready) s = await on('update:check') || s;
    for (let i = 0; !s.ready; i++) {
      if (s.error) throw new Error(s.error);
      if (!s.available && !s.checking && i > 2) throw new Error('No update was found for it. Install the newest version there by hand.');
      if (i > 800) throw new Error('The download takes too long. Try again later.');
      setVersions({ step: s.available ? 'loading' : 'checking', progress: s.progress || 0 }); await new Promise(r => setTimeout(r, 1500)); s = await on('update:status');
    }
    setVersions({ step: 'installing' }); if (!await on('update:install')) throw new Error('The update could not be started.');
    // It restarts now; the two are compared again when it is back. One that never left did not restart.
    setTimeout(() => { if (away.state === 'connected' && away.versions?.step === 'installing') void compare(); }, process.env.DISPATCH_TEST_UPDATE ? 1500 : 60000); return true;
  } catch (e) { setVersions({ step: '', error: String(e?.message || e) }); return false; }
});
async function reachOut() {
  away.ear?.abort(); away.ear = null; setAway('connecting');
  const r = await handlers.get('remote:reach')().catch(e => ({ ok: false, error: String(e?.message || e) }));
  if (!r.ok) { setAway('failed', r.error); return awayState(); }
  away.target = r.target; const mine = away.ear = new AbortController(); listen(mine); return awayState();
}
handlers.set('remote:state', () => awayState());
handlers.set('remote:retry', () => reachOut());
handlers.set('remote:join', async (_e, link) => { away.target = await handlers.get('remote:connect')({}, link); return reachOut(); });
handlers.set('remote:leave', async () => { await handlers.get('remote:disconnect')(); away.ear?.abort(); away.ear = null; away.target = null; away.versions = null; setAway('local'); return true; });
handlers.set('remote:answer', async (_e, id, result) => { const mine = asked.get(id); if (mine) { asked.delete(id); mine(result); return true; } await post('/dialog', { id, result }); return true; });
// Files while working on another computer. The window reads and writes on this one, so what it shows is fetched into the
// temporary folder first, and what it attaches or drops is sent over.
const asked = new Map(), far = async (channel, ...args) => wire.decode((await post('/invoke', { channel, args: wire.encode(args) })).value);
const kept = (name, bytes) => {
  const dir = path.join(os.tmpdir(), 'dispatch-away', require('crypto').createHash('sha1').update(bytes).digest('hex').slice(0, 16)), file = path.join(dir, path.basename(String(name).replace(/\\/g, '/')).replace(/[<>:"|?*\x00-\x1f]/g, '_') || 'file');
  if (!fs.existsSync(file)) { fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(file, bytes); } return file;
};
const unpacked = (name, url) => { const i = String(url || '').indexOf(';base64,'); return url?.startsWith('data:') && i > 0 ? kept(name, Buffer.from(url.slice(i + 8), 'base64')) : ''; };
/** kind: 'chat' a picture, sound or film an agent shows, 'sent' an attachment, 'project' a file of the project by its path in it. */
handlers.set('core:fetch', async (_e, kind, file) => {
  let got = '';
  if (kind === 'sent') { const r = await far('attachments:preview', file, true); got = unpacked(r?.name || file, r?.image); }
  else if (kind === 'chat') {
    got = unpacked(file, await far('chat:image', file));
    if (!got) { const root = String((await far('info'))?.workspace || '').replace(/\\/g, '/').replace(/\/$/, ''), full = String(file).replace(/\\/g, '/'); if (root && full.toLowerCase().startsWith(root.toLowerCase() + '/')) got = unpacked(file, (await far('files:media', full.slice(root.length + 1)))?.url); }
  } else got = unpacked(file, (await far('files:media', String(file)))?.url);
  if (!got) throw new Error(`${path.basename(String(file).replace(/\\/g, '/'))} is not available from here: it may be gone, or larger than 20 MB.`);
  return got;
});
handlers.set('core:attach', (_e, files) => far('attachments:save', files.map(f => { if (fs.statSync(f).size > 20 * 1024 * 1024) throw new Error(`${path.basename(f)} is larger than 20 MB. Files for another computer must be smaller.`); return { name: path.basename(f), data: new Uint8Array(fs.readFileSync(f)) }; })));
handlers.set('core:drop', async (_e, dir, files) => {
  const items = []; let size = 0;
  const walk = (f, name) => { const st = fs.statSync(f); if (st.isDirectory()) { items.push({ name, data: null }); for (const n of fs.readdirSync(f)) walk(path.join(f, n), `${name}/${n}`); return; } size += st.size; if (size > 200 * 1024 * 1024) throw new Error('Drop at most 200 MB at a time on another computer.'); items.push({ name, data: new Uint8Array(fs.readFileSync(f)) }); };
  for (const f of files) walk(f, path.basename(f)); return far('files:import', dir, items);
});
// A file or folder of the other computer, chosen in the window's own list. Null when nothing was chosen.
handlers.set('core:pick', (_e, options) => new Promise(resolve => { const id = require('crypto').randomUUID(); asked.set(id, r => resolve(r?.canceled ? null : r?.filePaths?.[0] || r?.filePath || null)); tell('remote:dialog', { client, id, mode: options?.save ? 'save' : 'open', options: { properties: options?.folder ? ['openDirectory'] : ['openFile'], defaultPath: options?.name || '', filters: [] } }); }));
handlers.set('remote:list', async (_e, dir) => wire.decode((await post('/invoke', { channel: 'remote-fs:list', args: dir ? [dir] : [] })).value));
// At the start: the computer this Dispatch worked on last, before anything is read.
let first = null;
const settle = () => first ||= (async () => { const s = await handlers.get('remote:status')?.(); if (s?.target) { away.target = s.target; await reachOut(); } })().catch(e => console.error('remote', e));

const reply = (res, code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)); };
const event = () => ({ sender: ahead || undefined, senderFrame: null, returnValue: undefined, reply: () => {} });
http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://x');
  if (req.headers.origin || url.searchParams.get('token') !== token) return reply(res, 401, { error: 'Not allowed' });
  if (url.pathname === '/ping' && ready && handlers.has('info') && ahead) await settle();
  if (url.pathname === '/ping') return reply(res, ready && handlers.has('info') && ahead ? 200 : 503, {});
  if (url.pathname === '/events') { res.writeHead(200, { 'Content-Type': 'text/event-stream' }); res.write(': hello\n\n'); clients.add(res); const beat = setInterval(() => res.write(': beat\n\n'), 15000); req.on('close', () => { clearInterval(beat); clients.delete(res); }); return; }
  try {
    const parts = []; for await (const c of req) parts.push(c);
    const m = JSON.parse(Buffer.concat(parts).toString('utf8')), args = Array.isArray(m.args) ? wire.decode(m.args) : [];
    if (away.target && !LOCAL.test(m.channel)) return reply(res, 200, await post(url.pathname, { channel: m.channel, args: m.args || [] }));
    if (url.pathname === '/send') { for (const fn of listeners.get(m.channel) || []) fn(event(), ...args); return reply(res, 200, { ok: true }); }
    const fn = handlers.get(m.channel); if (!fn) return reply(res, 200, { error: `No handler for ${m.channel}` });
    reply(res, 200, { value: wire.encode(await fn(event(), ...args)) });
  } catch (e) { reply(res, 200, { error: e?.message || String(e) }); }
}).listen(port, '127.0.0.1');
let ready = false; app.whenReady().then(() => { ready = true; if (live) setTimeout(() => moveIn().catch(e => console.error('move in', e)), 4000); });

// Another Dispatch already runs: it came to the front, this one has nothing to do.
const lock = app.requestSingleInstanceLock.bind(app);
app.requestSingleInstanceLock = (...a) => { const ok = lock(...a); if (!ok) process.exit(17); return ok; };
if (live && !app.isPackaged) app.requestSingleInstanceLock();
// The window that started this core is gone: stop too, so nothing is left behind.
// The window is gone without a word. app.quit() could hang here and leave this process behind, so the cleaning up is asked
// for directly and the process then ends for certain.
let alone = false;
if (parent) setInterval(() => { if (alone) return; try { process.kill(parent, 0); } catch { alone = true; setTimeout(() => process.kill(process.pid, 'SIGKILL'), 4000); try { app.emit('before-quit', { preventDefault() {} }); app.emit('will-quit', { preventDefault() {} }); } catch {} } }, 2000);
require(here('main.cjs'));
if (process.env.DISPATCH_HOME !== home) process.exit(3);
