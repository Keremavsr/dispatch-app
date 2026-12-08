'use strict';
// Browser relay: one local CDP endpoint (127.0.0.1:9556) for every agent's agent-browser.
// - With the Dispatch extension connected (Chrome, Edge, Brave...), it plays a Chrome DevTools "browser" endpoint and
//   runs each command in the user's own browser through the extension (chrome.debugger). Agents only see tabs they
//   opened there, grouped per agent in a separate Dispatch window; the user's own tabs are never exposed.
// - Without it, it passes the connection straight through to Dispatch's own Chrome (port 9555), started on demand.
// Agents connect to ws://127.0.0.1:9556/devtools/browser/<agent session>, so the relay knows who is driving.
// Only one process can hold the port: the first Dispatch window's main process starts it; later calls reuse it.
const http = require('http');
const fs = require('fs');
const path = require('path');
const { WebSocketServer, WebSocket } = require('ws');

const RELAY_PORT = 9556;
// Store builds get their own ids; the unpacked build keeps this one through the "key" in its manifest.
const EXTENSION_IDS = new Set(['apfenmkglgbpjfigpmkhmbemoohlpcmh']);
const PROTOCOL = '1.3';

let server = null, started = null;
let ensureChrome = null, chromePort = 9555;
const agents = new Map();        // session -> { provider, icon }
const extensions = [];           // connected extensions, newest last: { ws, browser, extVersion, paused, pending: Map }
const clients = new Set();       // CDP clients (agent-browser)
const listeners = new Set();
let nextCmd = 1;

const ext = () => extensions[extensions.length - 1] || null;
const status = () => { const e = ext(); return e ? { mode: 'extension', browser: e.browser, paused: !!e.paused, extVersion: e.extVersion } : { mode: 'chrome' }; };
const changed = () => { for (const fn of listeners) try { fn(status()); } catch {} };

// ── extension link ───────────────────────────────────────────────────────────
function extCall(e, op, args = {}, timeout = 60000) {
  return new Promise((resolve, reject) => {
    const id = nextCmd++;
    const timer = setTimeout(() => { e.pending.delete(id); reject(new Error(`${op} timed out`)); }, timeout);
    e.pending.set(id, { resolve: v => { clearTimeout(timer); resolve(v); }, reject: err => { clearTimeout(timer); reject(err); } });
    try { e.ws.send(JSON.stringify({ type: 'cmd', id, op, ...args })); } catch (err) { e.pending.delete(id); clearTimeout(timer); reject(err); }
  });
}

// ── updates ──────────────────────────────────────────────────────────────────
// Dispatch ships the extension's folder (resources/extension; ../extension while developing). An install loaded from that
// folder gets new files with every Dispatch update, but the browser keeps running the old ones until the extension
// reloads: when the build it reports differs from the shipped one, ask it to reload once. Still different after that
// means it was loaded from another folder (an old download): the popup then says where the new one is.
let bundled = null, triedReload = new Set();
const extensionDir = () => [process.resourcesPath && path.join(process.resourcesPath, 'extension'), path.join(__dirname, '..', '..', 'extension')]
  .find(d => d && fs.existsSync(path.join(d, 'build.js'))) || '';
function bundledBuild() {
  if (bundled) return bundled;
  const dir = extensionDir(); if (!dir) return null;
  try { const b = (fs.readFileSync(path.join(dir, 'build.js'), 'utf8').match(/BUILD\s*=\s*'([^']+)'/) || [])[1]; if (b) bundled = { dir, build: b }; } catch {}
  return bundled;
}
function checkUpdate(e) {
  const b = bundledBuild(); if (!b || !e.build || e.build === b.build) return;
  const key = `${e.browser}|${e.build}`;
  if (!triedReload.has(key)) { triedReload.add(key); return extCall(e, 'reload', {}, 3000).catch(() => {}); }
  try { e.ws.send(JSON.stringify({ type: 'outdated', latest: b.build, folder: b.dir })); } catch {}
}

function onExtension(ws) {
  const e = { ws, browser: 'Browser', extVersion: '', paused: false, pending: new Map() };
  const ping = setInterval(() => { try { ws.send('{"type":"ping"}'); } catch {} }, 20000);
  ws.on('message', data => {
    let m; try { m = JSON.parse(String(data)); } catch { return; }
    if (m.type === 'hello') {
      e.browser = String(m.browser || 'Browser').slice(0, 40); e.extVersion = String(m.extVersion || ''); e.build = String(m.build || ''); e.paused = !!m.paused; extensions.push(e); changed();
      checkUpdate(e);
      return;
    }
    if (m.type === 'reply') { const p = e.pending.get(m.id); if (!p) return; e.pending.delete(m.id); return m.error ? p.reject(new Error(m.error)) : p.resolve(m.result); }
    if (m.type === 'event') return forEachClient(c => c.onTabEvent(m.tabId, m.sessionId, m.method, m.params));
    if (m.type === 'detached') return forEachClient(c => c.onTabDetached(m.tabId, m.reason));
    if (m.type === 'tabRemoved') return forEachClient(c => c.onTabGone(m.tabId));
    if (m.type === 'tabUpdated') return forEachClient(c => c.onTabUpdated(m.tabId, m.url, m.title));
    if (m.type === 'user') {
      if (m.action === 'pause' || m.action === 'resume') { e.paused = m.action === 'pause'; changed(); }
      if (m.action === 'release') forEachClient(c => c.onTabGone(m.tabId));
    }
  });
  ws.on('close', () => {
    clearInterval(ping);
    const i = extensions.indexOf(e); if (i >= 0) extensions.splice(i, 1);
    for (const p of e.pending.values()) p.reject(new Error('The browser extension disconnected'));
    e.pending.clear();
    forEachClient(c => { if (c.ext === e) c.close(); });
    changed();
  });
  ws.on('error', () => {});
}
const forEachClient = fn => { for (const c of clients) try { fn(c); } catch {} };

// ── a CDP client (one agent-browser connection) served by the extension ─────
class Client {
  constructor(ws, session, e) {
    this.ws = ws; this.session = session; this.ext = e;
    this.tabs = new Map();       // tabId -> { targetId, url, title }
    this.sessions = new Map();   // sessionId -> { tabId, child?: chrome child session id }
    this.discover = false; this.autoAttach = false;
    this.n = 0;
  }
  send(obj) { if (this.ws.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(obj)); }
  event(method, params, sessionId) { this.send({ method, params, ...(sessionId ? { sessionId } : {}) }); }
  close() { try { this.ws.close(); } catch {} }
  targetInfo(tabId) {
    const t = this.tabs.get(tabId);
    return { targetId: t.targetId, type: 'page', title: t.title || '', url: t.url || 'about:blank', attached: [...this.sessions.values()].some(s => s.tabId === tabId && !s.child), canAccessOpener: false, browserContextId: 'default' };
  }
  tabOf(targetId) { for (const [tabId, t] of this.tabs) if (t.targetId === targetId) return tabId; return null; }
  attach(tabId, waiting = false) {
    const sessionId = `dispatch-${tabId}-${++this.n}`;
    this.sessions.set(sessionId, { tabId });
    this.event('Target.attachedToTarget', { sessionId, targetInfo: this.targetInfo(tabId), waitingForDebugger: waiting });
    return sessionId;
  }

  async handle(msg) {
    const { id, method, params = {}, sessionId } = msg;
    try {
      const result = sessionId ? await this.onSession(sessionId, method, params) : await this.onBrowser(method, params);
      this.send({ id, result: result || {}, ...(sessionId ? { sessionId } : {}) });
    } catch (err) {
      this.send({ id, error: { code: -32000, message: String(err.message || err) }, ...(sessionId ? { sessionId } : {}) });
    }
  }

  // Adopt this agent's tabs the extension already holds (after an agent-browser daemon or worker restart the
  // pinned tab is still there and keeps its id).
  async sync() {
    if (this.synced) return; this.synced = true;
    const r = await extCall(this.ext, 'listTabs').catch(() => ({ tabs: [] }));
    for (const t of r.tabs || []) if (t.agent === this.session && !this.tabs.has(t.tabId)) {
      if (!t.attached) await extCall(this.ext, 'attach', { tabId: t.tabId }).catch(() => {});
      this.tabs.set(t.tabId, { targetId: `tab-${t.tabId}`, url: t.url, title: t.title });
    }
  }

  async onBrowser(method, p) {
    const agent = agents.get(this.session) || {};
    switch (method) {
      // agent-browser splits product on '/' into name and version
      case 'Browser.getVersion': return { protocolVersion: PROTOCOL, product: `${this.ext.browser.replace(/\//g, ' ')}/${this.ext.extVersion || '0'}`, revision: '', userAgent: '', jsVersion: '' };
      case 'Runtime.runIfWaitingForDebugger': return {};
      case 'Target.setDiscoverTargets':
        await this.sync();
        this.discover = !!p.discover;
        if (this.discover) for (const tabId of this.tabs.keys()) this.event('Target.targetCreated', { targetInfo: this.targetInfo(tabId) });
        return {};
      case 'Target.setAutoAttach':
        await this.sync();
        this.autoAttach = !!p.autoAttach;
        if (this.autoAttach) for (const tabId of this.tabs.keys()) if (![...this.sessions.values()].some(s => s.tabId === tabId && !s.child)) this.attach(tabId);
        return {};
      case 'Target.getTargets': await this.sync(); return { targetInfos: [...this.tabs.keys()].map(t => this.targetInfo(t)) };
      case 'Target.getTargetInfo': {
        const tabId = p.targetId ? this.tabOf(p.targetId) : null;
        if (tabId != null) return { targetInfo: this.targetInfo(tabId) };
        return { targetInfo: { targetId: 'browser', type: 'browser', title: '', url: '', attached: true, canAccessOpener: false } };
      }
      case 'Target.getBrowserContexts': return { browserContextIds: [] };
      case 'Target.createBrowserContext': return { browserContextId: 'default' };
      case 'Target.disposeBrowserContext': return {};
      case 'Target.createTarget': {
        const r = await extCall(this.ext, 'createTab', { url: p.url || 'about:blank', agent: this.session, provider: agent.provider || '', icon: agent.icon || '' });
        const targetId = `tab-${r.tabId}`;
        this.tabs.set(r.tabId, { targetId, url: r.url, title: r.title });
        if (this.discover) this.event('Target.targetCreated', { targetInfo: this.targetInfo(r.tabId) });
        if (this.autoAttach) this.attach(r.tabId);
        return { targetId };
      }
      case 'Target.attachToTarget': {
        const tabId = this.tabOf(p.targetId); if (tabId == null) throw new Error('No target with given id found');
        return { sessionId: this.attach(tabId) };
      }
      case 'Target.detachFromTarget': {
        const s = this.sessions.get(p.sessionId); if (!s) return {};
        this.sessions.delete(p.sessionId);
        this.event('Target.detachedFromTarget', { sessionId: p.sessionId, targetId: this.tabs.get(s.tabId)?.targetId });
        return {};
      }
      case 'Target.closeTarget': {
        const tabId = this.tabOf(p.targetId); if (tabId == null) return { success: false };
        await extCall(this.ext, 'closeTab', { tabId }).catch(() => {});
        this.onTabGone(tabId);
        return { success: true };
      }
      case 'Target.activateTarget': {
        const tabId = this.tabOf(p.targetId); if (tabId != null) await extCall(this.ext, 'activateTab', { tabId });
        return {};
      }
      case 'Browser.setDownloadBehavior': case 'Browser.grantPermissions': case 'Browser.resetPermissions':
      case 'Target.setRemoteLocations': case 'Browser.setWindowBounds':
        return {};
      case 'Browser.close': return {};   // never closes the user's browser
      case 'Browser.getWindowForTarget': return { windowId: 1, bounds: { left: 0, top: 0, width: 1280, height: 860, windowState: 'normal' } };
      default: throw new Error(`${method} is not available in the user's browser`);
    }
  }

  async onSession(sessionId, method, params) {
    const s = this.sessions.get(sessionId);
    if (!s) throw new Error(`Session with given id not found: ${sessionId}`);
    if (!s.child) switch (method) {
      case 'Page.close':
        await extCall(this.ext, 'closeTab', { tabId: s.tabId }).catch(() => {}); this.onTabGone(s.tabId); return {};
      // browser-wide settings: chrome.debugger refuses them, and they would change the user's whole browser
      case 'Browser.setDownloadBehavior': case 'Browser.grantPermissions': case 'Browser.resetPermissions':
      case 'Browser.setContentsSize': case 'Browser.close':
        return {};
      case 'Browser.getWindowForTarget': case 'Browser.getVersion':
      case 'Target.createTarget': case 'Target.attachToTarget': case 'Target.closeTarget':
      case 'Target.activateTarget': case 'Target.getTargets':
        return this.onBrowser(method, params);
      case 'Target.getTargetInfo': return { targetInfo: this.targetInfo(s.tabId) };
      // never sign the user out or wipe their data
      case 'Network.clearBrowserCookies': case 'Network.clearBrowserCache': case 'Storage.clearCookies': case 'Storage.clearDataForOrigin':
        throw new Error(`${method} is blocked in the user's browser: it would sign the user out of their sites`);
      // all cookies of every site the user is signed in to: only the current page's cookies are given out
      case 'Network.getAllCookies': return extCall(this.ext, 'cdp', { tabId: s.tabId, method: 'Network.getCookies', params: {} });
    }
    return extCall(this.ext, 'cdp', { tabId: s.tabId, ...(s.child ? { sessionId: s.child } : {}), method, params });
  }

  // events from the extension
  onTabEvent(tabId, childSession, method, params) {
    if (!this.tabs.has(tabId)) return;
    // child targets (iframes, workers) the page auto-attached: keep Chrome's own session id for them
    if (method === 'Target.attachedToTarget' && params?.sessionId) this.sessions.set(params.sessionId, { tabId, child: params.sessionId });
    if (method === 'Target.detachedFromTarget' && params?.sessionId) this.sessions.delete(params.sessionId);
    if (childSession) { if (this.sessions.has(childSession)) this.event(method, params, childSession); return; }
    for (const [sid, s] of this.sessions) if (s.tabId === tabId && !s.child) this.event(method, params, sid);
  }
  onTabUpdated(tabId, url, title) {
    const t = this.tabs.get(tabId); if (!t) return;
    t.url = url || t.url; t.title = title ?? t.title;
    if (this.discover) this.event('Target.targetInfoChanged', { targetInfo: this.targetInfo(tabId) });
  }
  onTabDetached(tabId, reason) {
    if (!this.tabs.has(tabId)) return;
    for (const [sid, s] of this.sessions) if (s.tabId === tabId) { this.sessions.delete(sid); if (!s.child) this.event('Target.detachedFromTarget', { sessionId: sid, targetId: this.tabs.get(tabId).targetId }); }
    if (reason === 'canceled_by_user') this.onTabGone(tabId);
  }
  onTabGone(tabId) {
    const t = this.tabs.get(tabId); if (!t) return;
    for (const [sid, s] of this.sessions) if (s.tabId === tabId) { this.sessions.delete(sid); if (!s.child) this.event('Target.detachedFromTarget', { sessionId: sid, targetId: t.targetId }); }
    this.tabs.delete(tabId);
    if (this.discover) this.event('Target.targetDestroyed', { targetId: t.targetId });
  }
}

// ── pass-through to Dispatch's own Chrome ────────────────────────────────────
function chromeVersion() {
  return new Promise((resolve, reject) => {
    const r = http.get({ host: '127.0.0.1', port: chromePort, path: '/json/version', timeout: 1500 }, res => {
      let body = ''; res.on('data', d => { body += d; }); res.on('end', () => { try { resolve(JSON.parse(body)); } catch (e) { reject(e); } });
    });
    r.on('error', reject); r.on('timeout', () => { r.destroy(); reject(new Error('Dispatch Chrome did not answer')); });
  });
}
async function pipeToChrome(ws) {
  let v; try { v = await chromeVersion(); } catch { if (ensureChrome) { await ensureChrome(); v = await chromeVersion(); } else throw new Error('Dispatch Chrome is not running'); }
  const up = new WebSocket(v.webSocketDebuggerUrl, { perMessageDeflate: false, maxPayload: 256 * 1024 * 1024 });
  const held = [];
  ws.on('message', (d, bin) => { if (up.readyState === WebSocket.OPEN) up.send(d, { binary: bin }); else held.push([d, bin]); });
  up.on('open', () => { for (const [d, bin] of held.splice(0)) up.send(d, { binary: bin }); });
  up.on('message', (d, bin) => { if (ws.readyState === WebSocket.OPEN) ws.send(d, { binary: bin }); });
  const end = () => { try { ws.close(); } catch {} try { up.close(); } catch {} };
  up.on('close', end); ws.on('close', end); up.on('error', end); ws.on('error', end);
}

// ── server ───────────────────────────────────────────────────────────────────
function start(opts = {}) {
  if (opts.ensureChrome) ensureChrome = opts.ensureChrome;
  if (opts.chromePort) chromePort = opts.chromePort;
  if (started) return started;
  started = new Promise(resolve => {
    const wssExt = new WebSocketServer({ noServer: true, maxPayload: 256 * 1024 * 1024 });
    const wssCdp = new WebSocketServer({ noServer: true, perMessageDeflate: false, maxPayload: 256 * 1024 * 1024 });
    server = http.createServer(async (req, res) => {
      // Only CDP discovery is served; browsers may not read it (no CORS headers), so pages cannot probe it.
      const url = new URL(req.url, 'http://127.0.0.1');
      const json = (code, obj) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(obj)); };
      if (req.headers.origin) return json(403, { error: 'forbidden' });
      if (url.pathname === '/json/version') {
        const e = ext();
        return json(200, { Browser: e ? `${e.browser} (Dispatch)` : 'Dispatch Chrome', 'Protocol-Version': PROTOCOL, 'User-Agent': '', 'V8-Version': '', 'WebKit-Version': '', webSocketDebuggerUrl: `ws://127.0.0.1:${RELAY_PORT}/devtools/browser/dispatch` });
      }
      if (url.pathname === '/json' || url.pathname === '/json/list') return json(200, []);
      // Dispatch (or the boss, while working on the extension) changed its files: every connected browser reloads it.
      if (url.pathname === '/extension/reload' && req.method === 'POST') {
        const done = await Promise.all(extensions.map(e => extCall(e, 'reload', {}, 3000).then(r => ({ browser: e.browser, ...r }), err => ({ browser: e.browser, error: err.message }))));
        return json(200, { reloaded: done });
      }
      json(404, { error: 'not found' });
    });
    server.on('upgrade', (req, socket, head) => {
      const url = new URL(req.url, 'http://127.0.0.1'), origin = req.headers.origin || '';
      if (url.pathname === '/extension') {
        // Only our extension may take this end: browsers always send the real chrome-extension:// origin.
        const id = (origin.match(/^chrome-extension:\/\/([a-p]{32})$/) || [])[1];
        if (!id || !EXTENSION_IDS.has(id)) { socket.destroy(); return; }
        return wssExt.handleUpgrade(req, socket, head, ws => onExtension(ws));
      }
      const m = url.pathname.match(/^\/devtools\/browser\/([\p{L}\p{N}_-]{1,80})$/u);
      // CDP clients are local programs (agent-browser), never web pages: refuse anything that carries an Origin.
      if (!m || origin) { socket.destroy(); return; }
      wssCdp.handleUpgrade(req, socket, head, ws => {
        const e = ext();
        if (!e) { pipeToChrome(ws).catch(err => { try { ws.close(1011, String(err.message).slice(0, 120)); } catch {} }); return; }
        const c = new Client(ws, m[1], e);
        clients.add(c);
        ws.on('message', d => { let msg; try { msg = JSON.parse(String(d)); } catch { return; } c.handle(msg); });
        ws.on('close', () => clients.delete(c));
        ws.on('error', () => {});
      });
    });
    server.on('error', () => resolve(false));   // another Dispatch process holds the port: its relay serves everyone
    server.listen(RELAY_PORT, '127.0.0.1', () => resolve(true));
  });
  return started;
}

module.exports = {
  RELAY_PORT,
  start,
  status,
  onChange: fn => { listeners.add(fn); return () => listeners.delete(fn); },
  setAgent: (session, info) => agents.set(session, info),
  endpoint: session => `ws://127.0.0.1:${RELAY_PORT}/devtools/browser/${session}`,
};
