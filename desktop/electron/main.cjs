// The app shell: one window with up to five project tabs. Each tab is its own renderer (WebContentsView) with its
// own engine (engine.cjs: workspace, operation, agents), so a project's agents keep working while another tab is in
// front. Global pieces live here: the window, tray, voice shortcut, Telegram bot, updater and .dispatch files.
// Started from inside an agent (a release script, `open` in a boss terminal): the agent's own variables would point
// Dispatch at the project's .dispatch folder instead of ~/.dispatch, so settings and tools look gone. Tests set
// DISPATCH_TEST_HOME and keep theirs.
if (!process.env.DISPATCH_TEST_HOME && (process.env.DISPATCH_AGENT || process.env.MYARMY_AGENT)) {
  for (const key of ['DISPATCH_HOME', 'MYARMY_HOME', 'DISPATCH_AGENT', 'MYARMY_AGENT', 'DISPATCH_INDEX_INFO', 'AGENT_BROWSER_CONFIG']) delete process.env[key];
}
const { app, BaseWindow, WebContentsView, ipcMain, dialog, nativeImage, shell, protocol } = require('electron');
// Must run before any ipcMain.handle: it records the handlers so another computer can call them (remote mode).
const remote = require('./remote.cjs')(ipcMain, dialog);
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const { Readable } = require('node:stream');
const chatImage = require('./chat-image.cjs');
const storage = require('./storage.cjs');
const createEngine = require('./engine.cjs');

protocol.registerSchemesAsPrivileged([
  { scheme: 'dispatch-media', privileges: { standard: true, secure: true, supportFetchAPI: true, stream: true } },
]);
// Dispatch started from inside a Claude Code session (npm run dev in its terminal) inherits that session's markers.
// An agent that sees them thinks it is a child session and stops saving its transcript: no live steps, no turn
// state, no resume. Agents must start as sessions of their own.
for (const key of ['CLAUDECODE', 'CLAUDE_PID', 'CLAUDE_CODE_CHILD_SESSION', 'CLAUDE_CODE_ENTRYPOINT', 'CLAUDE_CODE_MESSAGING_SOCKET', 'CLAUDE_CODE_MESSAGING_TOKEN', 'CLAUDE_CODE_SESSION_ATTENDED', 'CLAUDE_CODE_SESSION_ID', 'CLAUDE_CODE_SSE_PORT']) delete process.env[key];
app.setName('Dispatch');
if (process.platform === 'win32') app.setAppUserModelId('com.dispatch.desktop');
if (process.platform === 'darwin') {
  try {
    const shellPath = require('node:child_process').execFileSync(process.env.SHELL || '/bin/zsh', ['-lc', 'printf "%s" "$PATH"'], { timeout: 1500, encoding: 'utf8' }).trim();
    const extra = [shellPath, process.env.PATH, '/opt/homebrew/bin', '/opt/homebrew/sbin', '/usr/local/bin', path.join(os.homedir(), '.local', 'bin')].filter(Boolean).join(':').split(':');
    process.env.PATH = [...new Set(extra.filter(Boolean))].join(':');
  } catch {}
  for (const base of [path.join(process.resourcesPath || '', 'app.asar.unpacked'), path.join(__dirname, '..')]) {
    for (const rel of ['node_modules/node-pty/prebuilds/darwin-arm64/spawn-helper', 'node_modules/node-pty/prebuilds/darwin-x64/spawn-helper', 'node_modules/node-pty/build/Release/spawn-helper']) {
      try { fs.chmodSync(path.join(base, rel), 0o755); } catch {}
    }
  }
}

const MAX_TABS = 5;
const globalDir = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch');
const iconPath = () => path.join(__dirname, '..', app.isPackaged ? 'dist' : 'public', 'icon-256.png');
const same = (a, b) => !!a && !!b && path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
let win = null, tray = null, trayWin = null, trayPlace = null, quitting = false;
const tabs = []; let active = null, tabSeq = 0;
const byContents = new Map(); // webContents id -> tab

// ── IPC routing: every engine registers the same channels; a call goes to the engine of the tab that made it ──
const routed = new Set();
const tabFor = e => byContents.get(e?.sender?.id) || active;
function ipcFor(tab) {
  tab.handlers = new Map(); tab.listeners = new Map();
  return {
    handle(channel, fn) {
      tab.handlers.set(channel, fn);
      if (routed.has('h:' + channel)) return; routed.add('h:' + channel);
      ipcMain.handle(channel, (e, ...args) => { const t = tabFor(e), f = t?.handlers.get(channel); if (!f) throw new Error('This project tab is closed.'); return f(e, ...args); });
    },
    on(channel, fn) {
      (tab.listeners.get(channel) || tab.listeners.set(channel, []).get(channel)).push(fn);
      if (routed.has('o:' + channel)) return; routed.add('o:' + channel);
      ipcMain.on(channel, (e, ...args) => { for (const f of tabFor(e)?.listeners.get(channel) || []) f(e, ...args); });
    },
  };
}
const sendTo = (tab, channel, value) => { try { if (tab && !tab.view.webContents.isDestroyed()) tab.view.webContents.send(channel, value); } catch {} mobileEvent(tab, channel, value); };
// ── Dispatch Mobile: paired phones reach this desktop through the user's own Supabase (electron/mobile) ──
const { createMobileApi } = require('./mobile/api.cjs');
const { createRelay } = require('./mobile/relay.cjs');
const mainHandlers = new Map();
const ipc = { handle(channel, fn) { mainHandlers.set(channel, fn); ipcMain.handle(channel, fn); } };
const tabCall = async (id, channel, ...args) => {
  const tab = (id != null ? tabs.find(t => t.id === id) : null) || active;
  const fn = tab?.handlers?.get(channel) || mainHandlers.get(channel);
  if (!fn) throw new Error(`Not available: ${channel}`);
  return fn({ sender: tab?.view?.webContents, remote: true, mobile: true }, ...args);
};
const mobileApi = createMobileApi({ tabs: () => tabsState(), activate: id => activate(tabs.find(t => t.id === id)), open: folder => openTab(folder, active), close: id => closeTab(tabs.find(t => t.id === id)), call: tabCall });
let mobileRelay = null;
// The name people gave this computer ("Fatih's Mac mini"), not its network name.
let computerNameCache = '';
function computerName() {
  if (computerNameCache) return computerNameCache;
  try { if (process.platform === 'darwin') computerNameCache = require('child_process').execFileSync('scutil', ['--get', 'ComputerName'], { encoding: 'utf8', timeout: 2000 }).trim(); } catch {}
  if (process.platform === 'win32') computerNameCache = process.env.COMPUTERNAME || '';
  return computerNameCache ||= os.hostname().split('.')[0];
}
function relayFor() {
  if (mobileRelay) return mobileRelay;
  mobileRelay = createRelay({ dir: globalDir(), api: mobileApi, appVersion: app.getVersion(), machineName: computerName, log: (...a) => console.warn(...a) });
  mobileRelay.onStatus(s => broadcast('mobile:status', s));
  return mobileRelay;
}
const MOBILE_AGENTS = new Set(['agent-action', 'starting', 'enlisted', 'attention', 'question', 'activity']);
function mobileEvent(tab, channel, value) {
  if (!mobileRelay || !tab?.engine || tab.engine.needsFolder()) return;
  const projectId = tab.engine.workspace();
  if (channel === 'message' && value && (value.from === 'boss' && value.to === 'you' || ['you', 'user'].includes(value.from) && value.to === 'boss'))
    mobileRelay.event('chat:update', () => mobileApi.invoke('chat:list', [null, projectId]).then(messages => ({ projectId, messages })), 'chat:' + projectId);
  if (MOBILE_AGENTS.has(channel)) mobileRelay.event('agents:changed', { projectId }, 'agents:' + projectId);
  if (channel === 'attention' || channel === 'question') mobileRelay.event('approvals:changed', { projectId }, 'approvals:' + projectId);
  mobilePush(tab, channel, value, projectId);
}
// Pushes to paired phones (mobile/push.cjs). Short plain text only: names and a few words, never file contents.
const pushedOutputs = new WeakMap();
function mobilePush(tab, channel, value, projectId) {
  const push = mobileRelay?.push; if (!push?.registered().length) return;
  const project = path.basename(projectId) || 'Dispatch', data = { projectId };
  const approvals = () => mobileApi.invoke('approvals:list', []).then(l => l.length).catch(() => undefined);
  if (channel === 'message' && value?.from === 'boss' && value.to === 'you') {
    push.notify(/(done|complete[d]?|finished|shipped)/i.test(String(value.text || '').slice(0, 200)) ? 'done' : 'boss', { title: `Boss · ${project}`, body: String(value.text || '').replace(/^\[via [^\]]*\]\s*/, '').replace(/!\[[^\]]*\]\([^)]*\)/g, '').slice(0, 140) || 'New message', data: { ...data, screen: 'chat' } });
  } else if (channel === 'message' && value?.from === 'dispatch' && value.to === 'you' && /exited unexpectedly/.test(String(value.text || ''))) {
    push.notify('error', { title: `Agent stopped · ${project}`, body: String(value.text).slice(0, 100), data: { ...data, screen: 'agents' } });
  } else if (channel === 'question' && value?.question) {
    approvals().then(badge => push.notify('approval', { title: `${value.name} needs you`, body: `${project}: waiting for your answer`, badge, data: { ...data, screen: 'approvals' } }));
  } else if (channel === 'attention' && value?.reason && value.reason !== 'Exited') {
    approvals().then(badge => push.notify('approval', { title: `${value.name} needs you`, body: `${project}: ${String(value.reason).slice(0, 80)}`, badge, data: { ...data, screen: 'approvals' } }));
  } else if (channel === 'outputs' && Array.isArray(value)) {
    const ids = new Set(value.map(o => o.id || o.file || o.path)), seen = pushedOutputs.get(tab);
    pushedOutputs.set(tab, ids);
    if (!seen) return;
    const fresh = value.filter(o => !seen.has(o.id || o.file || o.path));
    if (fresh.length) push.notify('output', { title: `New output · ${project}`, body: fresh.length > 1 ? `${fresh.length} new files` : String(fresh[0].name || path.basename(String(fresh[0].file || fresh[0].path || '')) || 'New file').slice(0, 80), data: { ...data, screen: 'outputs' } });
  }
}
const broadcast = (channel, value) => { for (const t of tabs) sendTo(t, channel, value); };

// ── Tabs ──
const tabsFile = () => path.join(globalDir(), 'tabs.json');
function saveTabs() {
  if (process.env.DISPATCH_TEST_HOME && !process.env.DISPATCH_TEST_TABS) return;
  try { fs.mkdirSync(globalDir(), { recursive: true }); fs.writeFileSync(tabsFile(), JSON.stringify({ tabs: tabs.filter(t => !t.engine.needsFolder()).map(t => t.engine.workspace()), active: active && !active.engine.needsFolder() ? active.engine.workspace() : null }, null, 2)); } catch {}
}
const tabName = t => t.engine.needsFolder() ? 'New tab' : path.basename(t.engine.workspace()) || t.engine.workspace();
function tabsState(from) {
  return { max: MAX_TABS, from: from ?? null, telegram: tgDefault, tabs: tabs.map(t => { let s = {}; try { s = t.engine.status(); } catch {} return { id: t.id, name: tabName(t), path: t.engine.needsFolder() ? '' : t.engine.workspace(), active: t === active, ...s }; }) };
}
let lastTabs = '';
function broadcastTabs(from) { const state = tabsState(from); lastTabs = JSON.stringify({ ...state, from: null }); broadcast('tabs', state); updateTitle(); mobileRelay?.event('tabs:changed', () => mobileApi.invoke('tabs:list', [])); }
// Running / working / needs-you dots on background tabs.
setInterval(() => { if (!tabs.length) return; const s = JSON.stringify(tabsState()); if (s !== lastTabs) { lastTabs = s; broadcast('tabs', JSON.parse(s)); } }, 1500).unref?.();
// Frosted Glass: native blur behind the window (Windows acrylic, macOS vibrancy) where the system has it; the page then draws
// translucent panels. Without a material the renderer falls back to an opaque tint (data-material is absent).
let materialOn = false;
// Window colour behind the page before it paints: Courier (the default) is true black.
const initialTheme = () => { const u = readUi(); return !u.themeMigrated && (!u.theme || u.theme === 'dark') ? 'courier' : (u.theme || 'courier'); };
let windowTheme = null;
const isCourier = () => (windowTheme ??= initialTheme()) === 'courier';
function windowBg(id) { return id === 'light' ? '#f4f4f2' : id === 'dark' || id === 'frosted' ? '#0d0e10' : '#000000'; }
function setWindowTheme(id) {
  if (!win || win.isDestroyed()) return;
  windowTheme = id || initialTheme();
  const frosted = id === 'frosted';
  let ok = false;
  try {
    if (frosted && process.platform === 'win32' && typeof win.setBackgroundMaterial === 'function') { win.setBackgroundMaterial('acrylic'); ok = true; }
    else if (frosted && process.platform === 'darwin' && typeof win.setVibrancy === 'function') { win.setVibrancy('under-window'); ok = true; }
    else { if (process.platform === 'win32' && typeof win.setBackgroundMaterial === 'function') win.setBackgroundMaterial('none'); if (process.platform === 'darwin' && typeof win.setVibrancy === 'function') win.setVibrancy(null); }
  } catch {}
  materialOn = ok;
  const light = id === 'light';
  const bg = ok ? '#00000000' : windowBg(id);
  try { win.setBackgroundColor(bg); } catch {}
  for (const t of tabs) try { t.view.setBackgroundColor(bg); } catch {}
  if (process.platform === 'darwin') placeButtons();
  else try { win.setTitleBarOverlay({ color: ok ? '#00000000' : light ? '#ffffff' : '#131417', symbolColor: light ? '#55585f' : '#a3a6ad', height: barHeight() }); } catch {}
  broadcast('material', ok);
}
// ── Zoom: the whole window, every tab, like VS Code. Kept in ui.json. The title bar buttons follow the bar's height. ──
const ZOOMS = [0.7, 0.8, 0.9, 1, 1.1, 1.2, 1.3, 1.5, 1.75, 2];
let zoom = null;
const zoomNow = () => zoom ??= ZOOMS.includes(readUi().zoom) ? readUi().zoom : 1;
const topbarHeight = () => isCourier() ? 56 : 44;
const barHeight = () => Math.round(44 * zoomNow()) - 1;
const placeButtons = () => { if (process.platform === 'darwin' && win && !win.isDestroyed()) try { win.setWindowButtonPosition({ x: isCourier() ? 16 : 14, y: Math.max(4, Math.round((topbarHeight() * zoomNow() - 12) / 2)) }); } catch {} };
function setZoom(next) {
  if (next === zoomNow()) return next;
  zoom = next;
  try { fs.mkdirSync(globalDir(), { recursive: true }); fs.writeFileSync(path.join(globalDir(), 'ui.json'), JSON.stringify({ ...readUi(), zoom }, null, 2)); } catch {}
  for (const t of tabs) try { t.view.webContents.setZoomFactor(zoom); } catch {}
  if (win && !win.isDestroyed()) { if (process.platform === 'darwin') placeButtons(); else try { win.setTitleBarOverlay({ height: barHeight() }); } catch {} }
  broadcast('zoom', zoom);
  return zoom;
}
const stepZoom = dir => setZoom(!dir ? 1 : ZOOMS[Math.max(0, Math.min(ZOOMS.length - 1, ZOOMS.indexOf(zoomNow()) + (dir < 0 ? -1 : 1)))]);
// Read by character, so it follows the keyboard layout. On Turkish keyboards + needs Shift and 4, so the * key next to - zooms in too.
function zoomKey(input) {
  if (input.type !== 'keyDown' || input.alt || !(process.platform === 'darwin' ? input.meta && !input.control : input.control && !input.meta)) return null;
  if (input.key === '+' || input.key === '=' || (input.key === '*' && input.code === 'Minus')) return 1;
  if (input.key === '-' || input.key === '_') return -1;
  return input.key === '0' && !input.shift ? 0 : null;
}
function updateTitle() { if (win && !win.isDestroyed() && active) win.setTitle(`${tabName(active)} · Dispatch`); }
function layout() {
  if (!win || win.isDestroyed()) return;
  const [width, height] = win.getContentSize();
  // A tab in the back keeps its agents running (they live here, in the main process); its page is throttled like a
  // background browser tab, so its office scene and timers stop costing CPU and GPU. While the window is dragged to a
  // new size only the page in front is laid out; the hidden ones follow once it rests.
  for (const t of tabs) {
    const front = t === active;
    if (front) t.view.setBounds({ x: 0, y: 0, width, height });
    if (t.front !== front) { t.front = front; t.view.setVisible(front); try { t.view.webContents.setBackgroundThrottling(!front); } catch {} }
  }
  clearTimeout(layoutRest);
  layoutRest = setTimeout(() => { if (!win || win.isDestroyed()) return; const [w, h] = win.getContentSize(); for (const t of tabs) if (t !== active) try { t.view.setBounds({ x: 0, y: 0, width: w, height: h }); } catch {} }, 350);
}
// While the window moves the page holds its animations and scenes still: on a busy desktop they made dragging stutter.
let layoutRest = null, moveEnd = null, moving = false;
function windowMoves() {
  if (!moving) { moving = true; sendTo(active, 'win-moving', true); }
  clearTimeout(moveEnd); moveEnd = setTimeout(() => { moving = false; broadcast('win-moving', false); }, 220);
}
function rendererUrl(view, hash) {
  if (process.env.VITE_DEV_SERVER_URL) return view.webContents.loadURL(process.env.VITE_DEV_SERVER_URL + (hash ? '#' + hash : ''));
  return view.webContents.loadFile(path.join(__dirname, '../dist/index.html'), hash ? { hash, query: { window: hash } } : undefined); // Own query: zoom is kept per address, the small voice window must not grow with the tabs.
}
// Tabs restored at start load their page one after another, not all at once (each is a full app): the window is usable sooner.
function loadTab(tab) { if (tab.loaded) return; tab.loaded = true; void rendererUrl(tab.view); }
function createTab(folder, { defer = false } = {}) {
  const view = new WebContentsView({ webPreferences: { preload: path.join(__dirname, 'preload.cjs'), contextIsolation: true, nodeIntegration: false, backgroundThrottling: false, zoomFactor: zoomNow() } });
  view.webContents.on('before-input-event', (e, input) => { const dir = zoomKey(input); if (dir !== null) { e.preventDefault(); stepZoom(dir); } });
  view.setBackgroundColor(materialOn ? '#00000000' : windowBg(readUi().theme));
  const tab = { id: ++tabSeq, view };
  const host = {
    id: 'tab' + tab.id, ipc: ipcFor(tab), window: win, telegram,
    send: (channel, value) => sendTo(tab, channel, value),
    free: f => !tabs.some(t => t !== tab && t.engine && !t.engine.needsFolder() && same(t.engine.workspace(), f)),
    focusFolder: f => { const t = tabs.find(x => !x.engine.needsFolder() && same(x.engine.workspace(), f)); if (t) activate(t); },
    changed: () => { saveTabs(); broadcastTabs(); },
    isActive: () => active === tab,
    usage: all => { for (const t of tabs) try { t.engine?.onUsage(all); } catch {} },
    accountChanged: provider => { for (const t of tabs) try { t.engine?.onAccountChange(provider); } catch (e) { console.error(e); } },
    customTools,
    material: () => materialOn, setTheme: id => setWindowTheme(id),
    voiceKeyOk: () => voiceKeyOk, registerVoiceKey,
    takePendingPack: () => { const f = pendingPack; pendingPack = null; return f; },
    bossDone: text => notifyBossDone(tab, text),
  };
  tab.engine = createEngine(host);
  byContents.set(view.webContents.id, tab);
  tab.engine.init(folder);
  tabs.push(tab);
  win.contentView.addChildView(view);
  view.webContents.on('did-finish-load', () => { try { view.webContents.setZoomFactor(zoomNow()); } catch {} if (win && !win.isDestroyed()) sendTo(tab, 'window-fullscreen', win.isFullScreen()); });
  view.webContents.setWindowOpenHandler(({ url, frameName }) => {
    // A tool's pop-out (Wolf's call window): a blank window its page fills itself, resizable like any window and on top.
    // It gets an empty preload, so it never sees Dispatch's own API.
    if (frameName === 'dispatch-popout' && (!url || url === 'about:blank')) {
      return { action: 'allow', overrideBrowserWindowOptions: { width: 720, height: 440, minWidth: 260, minHeight: 170, alwaysOnTop: true, autoHideMenuBar: true, backgroundColor: '#08090a', title: 'Wolf', webPreferences: { preload: path.join(__dirname, 'popout-preload.cjs'), contextIsolation: true, nodeIntegration: false, sandbox: true, backgroundThrottling: false } } };
    }
    if (/^https?:\/\//.test(url)) void shell.openExternal(url);
    return { action: 'deny' };
  });
  // The tab's page died (out of memory on a huge project, a GPU hiccup): draw it again instead of leaving a black
  // window. Three deaths within two minutes means it dies on load: show a plain page with a way out.
  view.webContents.on('render-process-gone', (_e, details) => {
    if (!details || details.reason === 'clean-exit' || quitting || !tabs.includes(tab)) return;
    console.error('Tab page gone:', details.reason, details.exitCode);
    const now = Date.now(); tab.crashes = (tab.crashes || []).filter(t => now - t < 120000); tab.crashes.push(now);
    if (tab.crashes.length < 3) { setTimeout(() => { try { if (!view.webContents.isDestroyed()) { tab.loaded = false; loadTab(tab); } } catch (e) { console.error(e); } }, 600); return; }
    const folder = (() => { try { return tab.engine.workspace() || ''; } catch { return ''; } })().replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
    const html = `<!doctype html><meta charset="utf-8"><body style="margin:0;height:100vh;display:grid;place-items:center;background:#0b0b0c;color:#e5e5ea;font:14px system-ui,sans-serif"><div style="max-width:440px;text-align:center"><p style="font-size:16px;margin:0 0 8px">This tab keeps stopping</p><p style="color:#8e8e93;margin:0 0 18px;line-height:1.5">${folder || 'This project'} may be too large to show. Your other tabs and agents still run.</p><button onclick="location.href='https://dispatch.invalid/retry'" style="height:32px;padding:0 14px;border-radius:8px;border:1px solid #3a3a3c;background:#1c1c1e;color:#f5f5f7;font:inherit;cursor:pointer">Try again</button></div></body>`;
    setTimeout(() => { try { view.webContents.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(html)); tab.loaded = true; } catch {} }, 300);
  });
  view.webContents.on('will-navigate', (e, url) => { if (url !== 'https://dispatch.invalid/retry') return; e.preventDefault(); tab.crashes = []; tab.loaded = false; loadTab(tab); });
  // The preload asks remote:target synchronously on load: attach before the first page starts loading.
  if (tabs.length === 1) remote.attach({ webContents: view.webContents }, globalDir(), require('electron'));
  if (!defer) loadTab(tab);
  return tab;
}
function activate(tab) {
  if (!tab || tab === active) return;
  const from = active ? tabs.indexOf(active) : null;
  active = tab; loadTab(tab); layout();
  if (!process.env.DISPATCH_TEST_HIDDEN) try { tab.view.webContents.focus(); } catch {}
  saveTabs(); broadcastTabs(from); sendTo(tab, 'tab-shown', null);
}
function closeTab(tab) {
  const i = tabs.indexOf(tab); if (i < 0) return;
  if (tabs.length === 1) throw new Error('This is the last tab.');
  try { tab.engine.dispose(); } catch (e) { console.error(e); }
  tabs.splice(i, 1); byContents.delete(tab.view.webContents.id);
  try { win.contentView.removeChildView(tab.view); } catch {}
  try { tab.view.webContents.close(); } catch {}
  if (tgDefault === tab.id) tgDefault = null;
  remote.retarget({ webContents: tabs[0].view.webContents });
  if (active === tab) { active = null; activate(tabs[Math.min(i, tabs.length - 1)]); } else { saveTabs(); broadcastTabs(); }
}
async function openTab(folder, caller) {
  if (!folder) { const r = await dialog.showOpenDialog(win, { title: 'Open a project in a new tab', properties: ['openDirectory'] }); if (r.canceled || !r.filePaths[0]) return null; folder = r.filePaths[0]; }
  if (!fs.statSync(folder).isDirectory()) throw new Error('Not a folder.');
  const open = tabs.find(t => !t.engine.needsFolder() && same(t.engine.workspace(), folder));
  if (open) { activate(open); return open.id; }
  // An empty "New tab" (first start) takes the folder itself.
  const blank = caller && caller.engine.needsFolder() ? caller : null;
  if (!blank && tabs.length >= MAX_TABS) throw new Error(`Up to ${MAX_TABS} projects can be open. Close a tab first.`);
  const tab = createTab(folder);
  activate(tab);
  if (blank) closeTab(blank);
  return tab.id;
}
// A tab without a project: agents still need a folder to run in, so it gets one of its own, "Dispatch Chats/Chat 1"
// in the user's home. One that was opened and never used is taken again.
function chatFolder() {
  const base = path.join(process.env.DISPATCH_TEST_HOME || os.homedir(), 'Dispatch Chats');
  for (let n = 1; ; n++) {
    const dir = path.join(base, `Chat ${n}`);
    if (tabs.some(t => !t.engine.needsFolder() && same(t.engine.workspace(), dir))) continue;
    if (fs.existsSync(dir)) {
      let used = true; try { used = fs.readdirSync(dir).some(f => !['.dispatch', '.claude'].includes(f)) || fs.readdirSync(path.join(dir, '.dispatch', 'operations')).length > 0; } catch (e) { used = e.code !== 'ENOENT'; }
      if (used) continue;
    }
    fs.mkdirSync(dir, { recursive: true }); return dir;
  }
}
ipcMain.handle('tabs:open-blank', e => { const caller = tabFor(e); if (!caller?.engine.needsFolder() && tabs.length >= MAX_TABS) throw new Error(`Up to ${MAX_TABS} projects can be open. Close a tab first.`); return openTab(chatFolder(), caller); });
ipcMain.handle('zoom:get', () => zoomNow());
ipcMain.handle('zoom:step', (_e, dir) => stepZoom(Number(dir) || 0));
ipcMain.handle('tabs:list', () => tabsState());
// Settings > Mobile. Local only (remote.cjs refuses mobile:* from another computer).
ipcMain.handle('mobile:status', () => relayFor().status());
ipcMain.handle('mobile:setup', (_e, url, key) => relayFor().setup(url, key));
ipcMain.handle('mobile:connect', () => relayFor().connect());
ipcMain.handle('mobile:pair', () => relayFor().pair());
ipcMain.handle('mobile:cancel-pair', () => relayFor().cancelPairing());
ipcMain.handle('mobile:revoke', (_e, id) => relayFor().revoke(String(id)));
ipcMain.handle('mobile:forget', () => relayFor().forget());
ipcMain.handle('mobile:setup-sql', () => fs.readFileSync(path.join(__dirname, 'mobile', 'setup.sql'), 'utf8'));
ipcMain.handle('tabs:open', (e, folder) => openTab(folder ? String(folder) : '', tabFor(e)));
ipcMain.handle('tabs:switch', (_e, id) => { activate(tabs.find(t => t.id === id)); return true; });
ipcMain.handle('tabs:step', (_e, dir) => { const i = tabs.indexOf(active); activate(tabs[(i + (dir < 0 ? -1 : 1) + tabs.length) % tabs.length]); return true; });
ipcMain.handle('tabs:close', (_e, id) => { closeTab(tabs.find(t => t.id === id)); return true; });
ipcMain.handle('tabs:move', (_e, id, to) => { const i = tabs.findIndex(t => t.id === id); if (i < 0) return false; const [t] = tabs.splice(i, 1); tabs.splice(Math.max(0, Math.min(tabs.length, Number(to) || 0)), 0, t); saveTabs(); broadcastTabs(); return true; });

// ── Telegram: one bot for every tab. A message goes to the project named with @name, the project of the message
// it replies to, or the default project (the last one used, else the tab in front). Each project keeps its own
// Telegram owner (boss, or the agent it was handed to). ──
let tgDefault = null;
const openTabs = () => tabs.filter(t => !t.engine.needsFolder());
function findTab(name) {
  const n = String(name || '').trim().toLowerCase(); if (!n) return null;
  const list = openTabs();
  return list.find(t => tabName(t).toLowerCase() === n) || (list.filter(t => tabName(t).toLowerCase().startsWith(n)).length === 1 ? list.find(t => tabName(t).toLowerCase().startsWith(n)) : null);
}
const tgTarget = () => openTabs().find(t => t.id === tgDefault) || (active && !active.engine.needsFolder() ? active : openTabs()[0]);
const telegram = require('./telegram.cjs').create({
  dir: globalDir(),
  log: t => console.log(t),
  onMessage: async (text, files = [], replyTo = '') => {
    let target = null, body = text;
    const at = text.match(/^@([^\s:]+)[:,]?\s*([\s\S]*)$/);
    if (at) {
      target = findTab(at[1]);
      if (!target) throw new Error(`no open project "${at[1]}". Open: ${openTabs().map(tabName).join(', ') || 'none'}.`);
      body = at[2]; tgDefault = target.id; broadcastTabs();
    } else if (replyTo) { const r = replyTo.match(/^\[([^\]·]+?)(?:\s·\s[^\]]*)?\]/); if (r) target = findTab(r[1]); }
    target ||= tgTarget();
    if (!target) throw new Error('no project is open in Dispatch.');
    if (!body.trim() && !files.length) { tgDefault = target.id; broadcastTabs(); await telegram.send(`Now talking to ${tabName(target)}.`); return; }
    await target.engine.telegramIn(body, files);
  },
  // The "/" menu in Telegram (the bot sets it itself).
  commands: [['projects', 'Open projects: tap one to talk to it'], ['status', 'What every agent is doing'], ['use', 'Talk to a project: /use <number or name>'], ['help', 'How to use this chat']],
  onCommand: async (cmd, arg) => {
    const list = openTabs(), def = tgTarget();
    // Telegram suggests no custom words after @: projects are buttons instead.
    const pick = () => list.map(t => [{ text: `${t === def ? '● ' : ''}${tabName(t)}`, data: `use:${t.id}` }]);
    if (cmd === 'projects' || cmd === 'where') return list.length ? { text: `Open projects. Tap one to talk to it; ${def ? `now: ${tabName(def)}` : 'none chosen'}.\nA reply to a message goes back to that message's project.`, buttons: pick() } : 'No project is open in Dispatch.';
    if (cmd === 'use') {
      if (!arg) return list.length ? { text: 'Which project?', buttons: pick() } : 'No project is open in Dispatch.';
      const n = Number(arg); const t = Number.isInteger(n) && n >= 1 ? list[n - 1] : findTab(arg);
      if (!t) return `No open project "${arg}". Send /projects to see them.`;
      tgDefault = t.id; broadcastTabs();
      return `Messages now go to ${tabName(t)} (${t.engine.owner()} answers).`;
    }
    if (cmd === 'status') {
      if (!list.length) return 'No project is open in Dispatch.';
      return list.map(t => { let team = []; try { team = t.engine.teamStatus(); } catch {} return `${tabName(t)}${t === def ? ' (now)' : ''}\n${team.length ? team.map(a => `  ${a.name}: ${a.state}`).join('\n') : '  no team'}`; }).join('\n\n');
    }
    if (cmd === 'help') return { text: `Write anything and ${def ? tabName(def) : 'the open project'} answers.\nTap / for commands. /projects switches project; @name message also works.\nReply to a message: the answer goes to that project.\nWhen an agent waits 20 s for a command approval, it comes here with Approve / Deny buttons.`, buttons: list.length > 1 ? pick() : [] };
    return null;
  },
  onButton: async data => {
    const use = /^use:(.+)$/.exec(data);
    if (use) {
      const t = openTabs().find(x => String(x.id) === use[1]);
      if (!t) return { toast: 'That project is no longer open.' };
      tgDefault = t.id; broadcastTabs();
      return { toast: `Now: ${tabName(t)}`, text: `Messages now go to ${tabName(t)} (${t.engine.owner()} answers).` };
    }
    for (const t of openTabs()) { let r = null; try { r = t.engine.telegramButton(data); } catch (e) { return { toast: e.message }; } if (r) return r; }
    return { toast: 'This is no longer open.' };
  },
});
telegram.onChange(s => { broadcast('telegram', s); for (const t of tabs) try { t.engine.onTelegramChange(); } catch {} });
ipcMain.handle('telegram:status', () => telegram.status());
ipcMain.handle('telegram:set-token', (_e, token) => telegram.setToken(token));
ipcMain.handle('telegram:link', () => { const url = telegram.linkUrl(); void shell.openExternal(url); return url; });
ipcMain.handle('telegram:unlink', () => telegram.unlink());
ipcMain.handle('telegram:disconnect', () => telegram.disconnect());
ipcMain.handle('telegram:test', () => telegram.send('Test from Dispatch. Your boss can reach you here.'));
ipcMain.handle('telegram:botfather', () => shell.openExternal('https://t.me/BotFather?start'));
ipcMain.handle('telegram:clipboard-token', () => { const t = require('electron').clipboard.readText().trim(); return require('./telegram.cjs').looksLikeToken(t) ? t : null; });

// ── Custom tools (Tools > Add tool): one process per tool for the whole app, every tab sees its terminal ──
const customTools = require('./custom-tools.cjs').create({ dir: globalDir, spawn: (...a) => require('node-pty').spawn(...a) });
customTools.on((channel, value) => broadcast(channel, value));
ipc.handle('custom-tools:list', () => customTools.list());
ipc.handle('custom-tools:save', (_e, tool) => customTools.save(tool));
ipc.handle('custom-tools:remove', (_e, id) => customTools.remove(String(id)));
ipc.handle('custom-tools:icon-loaded', (_e, id, url) => customTools.rememberIcon(String(id), String(url || '')));
ipc.handle('custom-tools:start',(_e, id) => customTools.start(String(id)));
ipc.handle('custom-tools:stop', (_e, id) => customTools.stop(String(id), { remember: true }));
ipcMain.handle('custom-tools:choose-file', async () => {
  const r = await dialog.showOpenDialog(win, { title: 'Program or script to run', properties: ['openFile'], filters: process.platform === 'win32' ? [{ name: 'Programs and scripts', extensions: ['bat', 'cmd', 'exe', 'ps1', 'js', 'mjs', 'py'] }, { name: 'All files', extensions: ['*'] }] : [] });
  if (r.canceled || !r.filePaths[0]) return null;
  const f = r.filePaths[0], ext = path.extname(f).toLowerCase(), q = /\s/.test(f) ? `"${f}"` : f;
  const command = ext === '.js' || ext === '.mjs' ? `node ${q}` : ext === '.py' ? `${process.platform === 'win32' ? 'python' : 'python3'} ${q}` : ext === '.ps1' ? `powershell -NoProfile -ExecutionPolicy Bypass -File ${q}` : q;
  return { command, cwd: path.dirname(f), name: path.basename(f, ext).replace(/[-_]+/g, ' ') };
});
ipcMain.handle('custom-tools:choose-folder', async () => { const r = await dialog.showOpenDialog(win, { title: 'Folder to run it in', properties: ['openDirectory'] }); return r.canceled ? null : r.filePaths[0] || null; });

// ── Vault extras (vault mode only): git sync between computers, quick capture and the CLI/hook inbox, Claude Code / Codex hooks ──
const vaultExt = require('./vault-ext.cjs').create({ globalDir, workspaceFor: e => { try { return tabFor(e)?.engine.workspace() || null; } catch { return null; } }, bin: () => { const f = path.join(app.isPackaged ? process.resourcesPath : path.join(__dirname, '..', 'resources'), 'bin', process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'); return fs.existsSync(f) ? f : null; }, notify: broadcast });
vaultExt.register(ipc);
app.whenReady().then(() => setTimeout(() => vaultExt.start(), 2500));
app.on('before-quit', () => vaultExt.stop());

// ── Updates ──
const updater = require('./updater.cjs').create({ notify: broadcast, onBeforeInstall: () => { quitting = true; } });
// Bellyflop updates apart from the app (its own releases); the new exe is used from the next start.
if (app.isPackaged && !process.env.DISPATCH_TEST_HOME) {
  const bellyflopUpdate = require('./bellyflop-update.cjs');
  const binDir = path.join(process.resourcesPath, 'bin');
  app.whenReady().then(() => { setTimeout(() => bellyflopUpdate.check(binDir).catch(e => console.warn('[bellyflop]', e.message)), 20000); setInterval(() => bellyflopUpdate.check(binDir).catch(() => {}), 6 * 3600e3).unref?.(); });
}
ipcMain.handle('update:status', () => updater.status());
ipcMain.handle('update:check', () => updater.check());
ipcMain.handle('update:install', () => updater.install());

// ── Voice shortcut and its overlay (types into whatever app has focus, or into the tab in front) ──
const whisper = require('./whisper.cjs');
const voiceKeys = require('./voice-key.cjs');
// The boss finished a turn: a system notification (Dispatch icon), unless the user is looking at that chat.
function notifyBossDone(tab, text) {
  const { Notification } = require('electron');
  if (!Notification.isSupported()) return;
  if (win && win.isFocused() && active === tab) return;
  const line = String(text || '').replace(/[*_`#>]/g, '').split('\n').map(s => s.trim()).find(Boolean) || 'Finished.';
  const n = new Notification({ title: `Boss finished · ${tabName(tab)}`, body: line.length > 140 ? line.slice(0, 139) + '…' : line, silent: false });
  n.on('click', () => { try { if (win) { if (win.isMinimized()) win.restore(); win.show(); win.focus(); } if (tabs.includes(tab)) activate(tab); } catch {} });
  n.show();
}
const readUi = () => { try { return JSON.parse(fs.readFileSync(path.join(globalDir(), 'ui.json'), 'utf8')); } catch { return {}; } };
const voiceKey = () => voiceKeys.of(readUi());
let overlay = null, overlayOn = false, overlayReady = false, overlayPending = false, voiceKeyOk = false, voiceCapture = false, voiceRetry = null;
function overlayWindow() {
  if (overlay && !overlay.isDestroyed()) return overlay;
  const { BrowserWindow } = require('electron');
  overlay = new BrowserWindow({ width: 120, height: 36, show: false, frame: false, transparent: true, hasShadow: false, alwaysOnTop: true, focusable: true, skipTaskbar: true, resizable: false, movable: false, minimizable: false, maximizable: false, fullscreenable: false, backgroundColor: '#00000000', webPreferences: { preload: path.join(__dirname, 'preload.cjs'), contextIsolation: true, nodeIntegration: false, backgroundThrottling: false } });
  overlayReady = false;
  void rendererUrl(overlay, 'overlay');
  overlay.on('closed', () => { overlay = null; overlayOn = false; overlayReady = false; });
  overlay.webContents.on('render-process-gone', () => { try { overlay?.destroy(); } catch {} });
  return overlay;
}
function showOverlay() {
  const { screen } = require('electron');
  const o = overlayWindow();
  const wa = screen.getDisplayNearestPoint(screen.getCursorScreenPoint()).workArea;
  o.setBounds({ x: wa.x + Math.round((wa.width - 120) / 2), y: wa.y + wa.height - 36 - 60, width: 120, height: 36 });
  o.setAlwaysOnTop(true, 'screen-saver', 1);
  // Inactive: the user keeps typing focus in whatever app they were in.
  o.showInactive(); o.moveTop(); overlayOn = true;
  // The page says when it listens. Sent on "page loaded", the first press came before that and was lost: an invisible
  // recorder stayed open and every later press only told it to stop.
  if (overlayReady) o.webContents.send('overlay-start'); else overlayPending = true;
}
ipcMain.on('overlay:ready', e => { if (!overlay || e.sender !== overlay.webContents) return; overlayReady = true; if (overlayPending) { overlayPending = false; e.sender.send('overlay-start'); } });
// e2e only: press the shortcut (forceOverlay = as if another app had focus).
if (process.env.DISPATCH_TEST_HOME) global.__dispatchVoiceKey = forceOverlay => onVoiceKey(forceOverlay);
function onVoiceKey(forceOverlay = false) {
  if (!forceOverlay && win && !win.isDestroyed() && win.isVisible() && win.isFocused()) return sendTo(active, 'voice-toggle', null);
  if (overlayOn && overlay && !overlay.isDestroyed() && overlay.isVisible() && overlayReady) return overlay.webContents.send('overlay-stop');
  showOverlay();
}
function registerVoiceKey() {
  const { globalShortcut } = require('electron');
  clearTimeout(voiceRetry); globalShortcut.unregisterAll();
  try { require('./bellyflop-live.cjs').register(globalShortcut, rendererUrl); } catch {}
  if (voiceCapture) return; // Settings is listening for the new key
  if (process.env.DISPATCH_TEST_HOME && !process.env.DISPATCH_TEST_VOICE_KEY) { voiceKeyOk = true; return; }
  try { voiceKeyOk = globalShortcut.register(voiceKey(), () => onVoiceKey()); } catch { voiceKeyOk = false; }
  // Another app holds it right now: try again, it may let go.
  if (!voiceKeyOk) voiceRetry = setTimeout(registerVoiceKey, 30000);
}
ipcMain.on('overlay:done', (_e, text) => { overlay?.hide(); overlayOn = false; if (text && String(text).trim()) sendTo(active, 'voice-result', String(text).trim()); });
ipcMain.on('overlay:live', (_e, text) => sendTo(active, 'voice-live', String(text || '')));
ipcMain.handle('voice:capture', (_e, on) => { voiceCapture = !!on; registerVoiceKey(); return true; });
ipcMain.on('overlay:close', () => { overlay?.hide(); overlayOn = false; });

// ── Tray ──
// A call in a tool page (Wolf) shows my voice on the tray and taskbar icon: talking, muted or deafened.
// Every tab's page reports its own state; the one that is in a call wins.
let trayIdle = null;
const trayVoices = new Map();
function trayVoiceIcon(name) {
  const file = path.join(__dirname, '..', app.isPackaged ? 'dist' : 'public', `tray-${name}.png`);
  const img = nativeImage.createFromPath(file);
  return img.isEmpty() ? null : img;
}
function showTrayVoice() {
  const st = [...trayVoices.values()].find(Boolean) || null;
  const name = !st ? null : st.deafened ? 'deafened' : st.muted ? 'muted' : st.speaking ? 'speaking' : 'call';
  const tip = { deafened: 'Dispatch · in a call, mic and sound off', muted: 'Dispatch · in a call, mic off', speaking: 'Dispatch · talking', call: 'Dispatch · in a call' }[name] || 'Dispatch';
  if (tray && !tray.isDestroyed()) {
    const img = (name && name !== 'call' && trayVoiceIcon(name)) || trayIdle;
    if (img) tray.setImage(process.platform === 'darwin' ? img.resize({ width: 18, height: 18 }) : img);
    tray.setToolTip(tip);
  }
  if (process.platform === 'win32' && win && !win.isDestroyed()) {
    const badge = name && name !== 'call' ? trayVoiceIcon(name) : null;
    win.setOverlayIcon(badge ? badge.resize({ width: 16, height: 16 }) : null, badge ? tip : '');
  }
}
ipcMain.on('tray:voice', (e, st) => {
  const id = e.sender.id;
  if (!trayVoices.has(id)) e.sender.once('destroyed', () => { trayVoices.delete(id); showTrayVoice(); });
  trayVoices.set(id, st && typeof st === 'object' ? { speaking: !!st.speaking, muted: !!st.muted, deafened: !!st.deafened } : null);
  showTrayVoice();
});

function createTray() {
  const { Tray, BrowserWindow, screen } = require('electron');
  const trayFile = path.join(__dirname, '..', app.isPackaged ? 'dist' : 'public', 'tray.png');
  let trayImg = nativeImage.createFromPath(trayFile);
  if (process.platform === 'darwin') {
    try {
      const retina = nativeImage.createEmpty();
      retina.addRepresentation({ scaleFactor: 2, width: 16, height: 16, buffer: fs.readFileSync(trayFile) });
      if (!retina.isEmpty()) trayImg = retina;
      else trayImg = trayImg.resize({ width: 18, height: 18 });
    } catch { trayImg = trayImg.resize({ width: 18, height: 18 }); }
  }
  tray = new Tray(trayImg);
  tray.setToolTip('Dispatch');
  trayIdle = trayImg;
  // Custom right-click menu: one hidden, reused window (opens instantly), placed next to the tray icon.
  trayWin = new BrowserWindow({ width: 280, height: 300, show: false, frame: false, transparent: true, resizable: false, movable: false, minimizable: false, maximizable: false, fullscreenable: false, skipTaskbar: true, alwaysOnTop: true, hasShadow: false, webPreferences: { backgroundThrottling: false, preload: path.join(__dirname, 'tray-preload.cjs'), contextIsolation: true, nodeIntegration: false } });
  void trayWin.loadFile(path.join(__dirname, 'tray-menu.html'));
  // Blur fires when the right-click itself lands on the tray icon; ignore it for a moment so the menu is not hidden right after opening.
  trayWin.on('blur', () => { if (Date.now() - (trayWin.shownAt || 0) > 300) trayWin.hide(); });
  trayWin.webContents.on('before-input-event', (e, input) => { if (input.type === 'keyDown' && input.key === 'Escape') { e.preventDefault(); trayWin.hide(); } });
  trayPlace = height => {
    const b = tray.getBounds(), wa = screen.getDisplayNearestPoint({ x: b.x + b.width / 2, y: b.y + b.height / 2 }).workArea, w = 280, h = Math.min(Math.max(height, 80), wa.height);
    trayWin.setBounds({ x: Math.round(Math.min(Math.max(b.x + b.width / 2 - w / 2, wa.x), wa.x + wa.width - w)), y: Math.round(Math.min(Math.max(b.y < wa.y + wa.height / 2 ? b.y + b.height : b.y - h, wa.y), wa.y + wa.height - h)), width: w, height: h });
    // A hidden window still holds the picture of last time, in last time's size: it comes up unseen and is shown once the
    // new menu is painted. Without this the menu seemed to open twice.
    const fresh = !trayWin.isVisible(); if (fresh) trayWin.setOpacity(0);
    trayWin.shownAt = Date.now(); trayWin.show(); trayWin.focus();
    if (fresh) setTimeout(() => { if (trayWin && !trayWin.isDestroyed()) trayWin.setOpacity(1); }, 70);
  };
  let trayAsked = 0;
  const showTrayMenu = () => {
    // One press, one menu: Windows can report the same right click twice.
    if (Date.now() - trayAsked < 250) return; trayAsked = Date.now();
    const open = openTabs(), sum = open.reduce((a, t) => { const s = t.engine.status(); return { running: a.running + s.running, needs: a.needs + s.needs }; }, { running: 0, needs: 0 });
    let recent = []; try { recent = JSON.parse(fs.readFileSync(path.join(globalDir(), 'workspaces.json'), 'utf8')); } catch {}
    trayWin.webContents.send('tray:state', { icon: nativeImage.createFromPath(iconPath()).resize({ width: 44 }).toDataURL(), folder: open.map(tabName).join(', ') || 'No project', running: sum.running, attention: sum.needs, recent: recent.filter(w => !open.some(t => same(t.engine.workspace(), w)) && !path.resolve(w).toLowerCase().startsWith(path.resolve(os.tmpdir()).toLowerCase()) && fs.existsSync(w)).slice(0, 5).map(w => ({ name: path.basename(w) || w, path: w })) });
  };
  tray.on('right-click', showTrayMenu);
  ipcMain.on('tray:ready', (_e, height) => trayPlace(Number(height) || 300));
  ipcMain.on('tray:action', (_e, action, arg) => {
    trayWin.hide();
    if (action === 'quit') { quitting = true; return app.quit(); }
    if (!win || win.isDestroyed() || action === 'hide') return;
    revealWin();
    if (action === 'view') sendTo(active, 'tray-nav', { view: String(arg) });
    else if (action === 'workspace') openTab(String(arg), active).catch(e => sendTo(active, 'send-error', e.message));
  });
  // Click always brings the window back (no toggle): a double click used to show then hide it again.
  // macOS menu bar icons open their menu on a left click (the menu has Show Dispatch).
  tray.on('click', process.platform === 'darwin' ? showTrayMenu : revealWin);
  tray.on('double-click', revealWin);
}
// show() alone does not undo a minimize on Windows, so restore first.
function revealWin() {
  if (!win || win.isDestroyed()) return;
  if (win.isMinimized()) win.restore();
  win.show(); win.focus();
}

// ── .dispatch packs: double-clicked files arrive in argv (a second instance) or open-file (macOS) ──
let pendingPack = null;
const PACK_EXT = require('./pack.cjs').EXT;
function packFromArgv(argv) { return argv.slice(1).find(a => a.toLowerCase().endsWith('.' + PACK_EXT) && fs.existsSync(a)) || null; }
function showPack(file) { if (!file) return; pendingPack = file; if (win) { revealWin(); sendTo(active, 'pack-open', file); } }
if (app.isPackaged && !app.requestSingleInstanceLock()) app.quit();
app.on('second-instance', (_e, argv) => { const f = packFromArgv(argv); if (f) showPack(f); else revealWin(); });
app.on('open-file', (e, file) => { e.preventDefault(); if (file.toLowerCase().endsWith('.' + PACK_EXT)) showPack(file); });
pendingPack = packFromArgv(process.argv);

// Hardening: the app's own pages (file://) never navigate away to a web page in place: links open in the browser.
// Tool pages and other views keep working, they are not file:// pages.
app.on('web-contents-created', (_e, contents) => {
  contents.on('will-navigate', (event, url) => {
    const from = contents.getURL();
    if (!from.startsWith('file:') || url.startsWith('file:') || (process.env.VITE_DEV_SERVER_URL && url.startsWith(process.env.VITE_DEV_SERVER_URL))) return;
    event.preventDefault();
    if (/^https?:\/\//.test(url)) void shell.openExternal(url);
  });
});
app.whenReady().then(() => {
  // Permissions no part of Dispatch needs are refused for every page (microphone, clipboard and notifications stay).
  const DENIED = new Set(['geolocation', 'midi', 'midiSysex', 'hid', 'serial', 'usb', 'idle-detection', 'window-management', 'keyboardLock', 'pointerLock', 'storage-access', 'top-level-storage-access']);
  const ses = require('electron').session.defaultSession;
  ses.setPermissionRequestHandler((_wc, permission, callback) => callback(!DENIED.has(permission)));
  ses.setPermissionCheckHandler((_wc, permission) => !DENIED.has(permission));
  // Paired phones: reconnect to the user's Supabase on start (only once it was set up in Settings > Mobile).
  if (fs.existsSync(path.join(globalDir(), 'mobile.json'))) relayFor().connect().catch(() => {});
  // Stream local chat video/audio over dispatch-media:// with byte-range support and strict root/type checks.
  protocol.handle('dispatch-media', request => {
    let filePath = '', from = '';
    try {
      const u = new URL(request.url); from = u.hostname;
      if (from === 'local' || from === 'workspace') filePath = u.searchParams.get('path') || '';
    } catch {}
    let info = null;
    // local: media in a chat (project .dispatch and ComfyUI folders). workspace: a file opened in the Files panel of an open project.
    if (from === 'workspace') for (const t of tabs) { if (!info && !t.engine.needsFolder()) info = chatImage.workspaceMedia(filePath, t.engine.workspace()); }
    else info = chatImage.mediaInfo(filePath, tabs.flatMap(t => { try { return t.engine?.chatMediaRoots?.() || []; } catch { return []; } }));
    if (!info) return new Response('Not found', { status: 404 });
    const rangeHeader = request.headers.get('range');
    if (rangeHeader) {
      const range = chatImage.parseRange(rangeHeader, info.size);
      if (!range) return new Response(null, { status: 416, headers: { 'Content-Range': `bytes */${info.size}` } });
      const length = range.end - range.start + 1;
      const stream = fs.createReadStream(info.path, { start: range.start, end: range.end });
      return new Response(Readable.toWeb(stream), {
        status: 206,
        headers: {
          'Content-Type': info.mime,
          'Content-Length': String(length),
          'Content-Range': `bytes ${range.start}-${range.end}/${info.size}`,
          'Accept-Ranges': 'bytes',
        },
      });
    }
    const stream = fs.createReadStream(info.path);
    return new Response(Readable.toWeb(stream), {
      status: 200,
      headers: {
        'Content-Type': info.mime,
        'Content-Length': String(info.size),
        'Accept-Ranges': 'bytes',
      },
    });
  });
  // getDisplayMedia: the music visualizer takes the system sound silently; tool pages and their pop-outs (all in this
  // session) get a screen / window picker.
  try { require('./share-picker.cjs').install(ses, { isOwn: wc => byContents.has(wc.id), mainWindow: () => win, show: !process.env.DISPATCH_TEST_HIDDEN }); } catch (e) { console.error(e); }
  if (process.env.DISPATCH_TEST_HOME) process.env.USERPROFILE = process.env.DISPATCH_TEST_HOME;
  storage.migrate(process.env.DISPATCH_HOME || os.homedir());
  // DISPATCH_TEST_HIDDEN: e2e runs never show a window or take focus from what the user is doing.
  const hidden = !!process.env.DISPATCH_TEST_HIDDEN;
  win = new BaseWindow({ show: !hidden, focusable: !hidden, title: 'Dispatch', icon: iconPath(), width: 1280, height: 800, minWidth: 800, minHeight: 560, backgroundColor: '#0d0e10', titleBarStyle: process.platform === 'darwin' ? 'hiddenInset' : 'hidden', ...(process.platform === 'darwin' ? { trafficLightPosition: { x: isCourier() ? 16 : 14, y: Math.max(4, Math.round((topbarHeight() * zoomNow() - 12) / 2)) } } : { titleBarOverlay: { color: '#131417', symbolColor: '#a3a6ad', height: 43 } }) });
  win.on('resize', layout); win.on('move', windowMoves);
  setWindowTheme(readUi().theme); placeButtons();
  win.on('enter-full-screen', () => broadcast('window-fullscreen', true));
  win.on('leave-full-screen', () => { placeButtons(); broadcast('window-fullscreen', false); });
  win.on('focus', () => updater.focus());
  // The close button keeps Dispatch (and its agents) running in the tray; Quit in the tray menu ends it.
  win.on('close', e => { if (!quitting && tray && !process.env.DISPATCH_TEST_HOME) { e.preventDefault(); win.hide(); } });
  win.on('closed', () => { if (!quitting) app.quit(); });
  // The tabs that were open last time come back, each continuing its own operation.
  let saved = { tabs: [], active: null };
  if (!process.env.DISPATCH_TEST_HOME || process.env.DISPATCH_TEST_TABS) try { saved = JSON.parse(fs.readFileSync(tabsFile(), 'utf8')); } catch {}
  const folders = (saved.tabs || []).filter(f => { try { return fs.statSync(f).isDirectory(); } catch { return false; } }).slice(0, MAX_TABS);
  if (folders.length) for (const f of folders) createTab(f, { defer: true }); else createTab();
  activate(tabs.find(t => same(t.engine.workspace(), saved.active)) || tabs[0]);
  const loadRest = () => { const next = tabs.find(t => !t.loaded); if (!next) return; loadTab(next); let went = false; const go = () => { if (!went) { went = true; setTimeout(loadRest, 800); } }; next.view.webContents.once('did-finish-load', go); setTimeout(go, 6000); };
  // Tray and the bot come after the first tab has loaded: the window is up sooner, and the tab is the first page.
  let rest = false; const startRest = () => { if (rest) return; rest = true; createTray(); registerVoiceKey(); for (const ev of ['resume', 'unlock-screen']) try { require('electron').powerMonitor.on(ev, () => { setTimeout(registerVoiceKey, 1500); setTimeout(require('./connectors.cjs').wake, 6000); }); } catch {} telegram.start(); if (!process.env.DISPATCH_TEST_HOME || process.env.DISPATCH_TEST_TOOLS) customTools.autostart(); setTimeout(loadRest, 1500); };
  active.view.webContents.once('did-finish-load', () => setTimeout(startRest, 600)); setTimeout(startRest, 8000);
});
// On quit every project's agents go down with everything they started.
app.on('before-quit', () => { quitting = true; for (const t of tabs) try { t.engine.dispose(); } catch {} customTools.stopAll(); require('./vpns.cjs').stopAll(); telegram.stop(); try { tray?.destroy(); } catch {} });
app.on('will-quit', () => { try { require('electron').globalShortcut.unregisterAll(); } catch {} whisper.stop(); });
app.on('activate', () => { if (win && !win.isDestroyed()) revealWin(); });
app.on('window-all-closed', () => app.quit());
