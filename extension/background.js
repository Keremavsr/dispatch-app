// Dispatch extension: lets Dispatch's agents drive tabs of their own in the user's browser (with the user's sign-ins).
// Dispatch runs a local relay (127.0.0.1:9556) that speaks the Chrome DevTools Protocol to agent-browser; this worker
// is the other end: it opens the agents' tabs, attaches chrome.debugger to them and passes commands and events through.
// Agents only ever see tabs Dispatch opened for them (grouped per agent in a "Dispatch" window); the user's tabs stay private.

import { BUILD } from './build.js';
const RELAY = 'ws://127.0.0.1:9556/extension';
const VERSION = chrome.runtime.getManifest().version;

let ws = null, wsState = 'offline';          // offline | connecting | online
let retry = 0, retryTimer = null;
let paused = false;
const queue = [];                            // cdp commands held while paused
// tabId -> { agent, provider, icon, groupId, attached, ops: number[] (timestamps of recent commands) }
const tabs = new Map();
let dispatchWindowId = null;

const browserName = () => {
  const brands = navigator.userAgentData?.brands?.map(b => b.brand) || [];
  return ['Microsoft Edge', 'Brave', 'Opera', 'Vivaldi', 'Google Chrome', 'Chromium'].find(b => brands.includes(b)) || 'Chrome';
};

// ── connection ───────────────────────────────────────────────────────────────
function connect() {
  if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) return;
  clearTimeout(retryTimer);
  setState('connecting');
  let sock;
  try { sock = new WebSocket(RELAY); } catch { return scheduleRetry(); }
  ws = sock;
  sock.onopen = () => {
    retry = 0;
    // a fresh Dispatch decides again whether this build is outdated; an old notice must not outlive the Dispatch that sent it
    outdated = null; broadcast();
    send({ type: 'hello', browser: browserName(), extVersion: VERSION, build: BUILD, paused });
    setState('online');
  };
  sock.onmessage = e => { let msg; try { msg = JSON.parse(e.data); } catch { return; } handle(msg); };
  sock.onclose = () => { if (ws === sock) { ws = null; setState('offline'); dropAll('Dispatch disconnected'); scheduleRetry(); } };
  sock.onerror = () => {};
}
function scheduleRetry() {
  clearTimeout(retryTimer);
  const wait = Math.min(30000, 1000 * 2 ** Math.min(retry++, 5));
  retryTimer = setTimeout(connect, wait);
}
let outdated = null;
const send = msg => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(msg)); };
function setState(s) { wsState = s; broadcast(); }

// Keep the worker (and the socket) alive: an open socket with traffic keeps an MV3 worker running; the alarm
// brings it back (and reconnects) if the browser stopped it anyway.
chrome.alarms.create('keepalive', { periodInMinutes: 0.5 });
// Updates itself: when the files in its folder change (a Dispatch update, or new files copied in), it reloads from them.
// An unpacked extension reads its own folder from disk, so build.js on disk is the newest build there is.
async function checkBuild() {
  try {
    const text = await (await fetch(chrome.runtime.getURL('build.js'), { cache: 'no-store' })).text();
    const disk = (text.match(/BUILD\s*=\s*'([^']+)'/) || [])[1];
    if (disk && disk !== BUILD) { saveTabs(); setTimeout(() => chrome.runtime.reload(), 150); }
  } catch {}
}
chrome.alarms.onAlarm.addListener(a => { if (a.name === 'keepalive') { checkBuild(); if (wsState === 'online') send({ type: 'ping' }); else connect(); } });
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);

// ── commands from the relay ──────────────────────────────────────────────────
async function handle(msg) {
  if (msg.type === 'ping') return send({ type: 'pong' });
  // a newer extension came with Dispatch, but this one was loaded from another folder: the popup points to it
  if (msg.type === 'outdated') { outdated = { latest: String(msg.latest || ''), folder: String(msg.folder || '') }; return broadcast(); }
  if (msg.type !== 'cmd') return;
  const reply = (result, error) => send({ type: 'reply', id: msg.id, ...(error ? { error: String(error.message || error) } : { result: result ?? {} }) });
  if (msg.op === 'cdp' && paused) return queue.push({ msg, reply });
  try { reply(await run(msg)); } catch (e) { reply(null, e); }
}

async function run(msg) {
  switch (msg.op) {
    case 'createTab': return createTab(msg);
    case 'closeTab': await chrome.tabs.remove(msg.tabId).catch(() => {}); return {};
    case 'activateTab': await focusTab(msg.tabId); return {};
    case 'listTabs': return { tabs: await describeTabs() };
    case 'attach': await attach(msg.tabId); return {};
    case 'detach': await detach(msg.tabId); return {};
    case 'cdp': return cdp(msg);
    // Dispatch updated the extension's files: start again from them (agent tabs stay open and are taken back)
    case 'reload': saveTabs(); setTimeout(() => chrome.runtime.reload(), 150); return { build: BUILD };
    default: throw new Error(`Unknown op ${msg.op}`);
  }
}

async function dispatchWindow() {
  if (dispatchWindowId != null) {
    try { await chrome.windows.get(dispatchWindowId); return dispatchWindowId; } catch { dispatchWindowId = null; }
  }
  const win = await chrome.windows.create({ url: 'about:blank', focused: false, width: 1280, height: 860, type: 'normal' });
  dispatchWindowId = win.id;
  // the window opens with one blank tab; drop it once an agent tab is in
  setTimeout(() => win.tabs?.[0]?.id && chrome.tabs.remove(win.tabs[0].id).catch(() => {}), 1500);
  return dispatchWindowId;
}

async function createTab({ url, agent, provider, icon }) {
  const windowId = await dispatchWindow();
  const tab = await chrome.tabs.create({ windowId, url: url || 'about:blank', active: true });
  const info = { agent: agent || 'agent', provider: provider || '', icon: icon || '', groupId: null, attached: false, ops: [] };
  tabs.set(tab.id, info);
  try {
    // one group per agent in the Dispatch window, so the user sees who owns which tab
    const existing = [...tabs.values()].find(t => t !== info && t.agent === info.agent && t.groupId != null);
    const groupId = await chrome.tabs.group({ tabIds: [tab.id], ...(existing ? { groupId: existing.groupId } : { createProperties: { windowId } }) });
    info.groupId = groupId;
    if (!existing) await chrome.tabGroups.update(groupId, { title: info.agent, color: 'grey', collapsed: false });
  } catch {}
  await attach(tab.id);
  broadcast();
  return { tabId: tab.id, url: tab.pendingUrl || tab.url || url || 'about:blank', title: tab.title || '' };
}

async function attach(tabId) {
  const info = tabs.get(tabId);
  if (!info) throw new Error('Not a Dispatch tab');
  if (info.attached) return;
  await chrome.debugger.attach({ tabId }, '1.3');
  info.attached = true;
  startIconLoop();
}
async function detach(tabId) {
  const info = tabs.get(tabId);
  if (info?.attached) { info.attached = false; await chrome.debugger.detach({ tabId }).catch(() => {}); }
  broadcast();
}

async function cdp({ tabId, sessionId, method, params }) {
  const info = tabs.get(tabId);
  if (!info?.attached) throw new Error('Tab is not attached');
  info.ops.push(Date.now()); if (info.ops.length > 40) info.ops.shift();
  // A background tab draws no frames, so a screenshot would wait forever: bring it to the front of its own
  // (unfocused) Dispatch window first. The user's window keeps its focus.
  if (method === 'Page.captureScreenshot') await chrome.tabs.update(tabId, { active: true }).catch(() => {});
  const target = sessionId ? { tabId, sessionId } : { tabId };
  const result = await chrome.debugger.sendCommand(target, method, params || {});
  // the agent's own screenshots double as the popup's picture of the tab
  if (method === 'Page.captureScreenshot' && !sessionId && result?.data) { info.thumb = `data:image/${params?.format === 'jpeg' ? 'jpeg' : params?.format === 'webp' ? 'webp' : 'png'};base64,${result.data}`; }
  return result;
}

// A small live picture of each agent tab for the popup. A tab that draws no frames (behind another tab in the
// Dispatch window) keeps its last picture.
const withTimeout = (p, ms) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error('timeout')), ms))]);
async function thumbs() {
  const out = {};
  await Promise.all([...tabs].map(async ([tabId, info]) => {
    if (info.attached) try {
      const m = await withTimeout(chrome.debugger.sendCommand({ tabId }, 'Page.getLayoutMetrics'), 600);
      const vp = m.cssVisualViewport || m.visualViewport || { pageX: 0, pageY: 0, clientWidth: 1280, clientHeight: 800 };
      const shot = await withTimeout(chrome.debugger.sendCommand({ tabId }, 'Page.captureScreenshot', {
        format: 'jpeg', quality: 60, clip: { x: vp.pageX || 0, y: vp.pageY || 0, width: vp.clientWidth, height: vp.clientHeight, scale: 420 / vp.clientWidth } }), 1000);
      if (shot?.data) info.thumb = `data:image/jpeg;base64,${shot.data}`;
    } catch {}
    if (info.thumb) out[tabId] = info.thumb;
  }));
  return out;
}

chrome.debugger.onEvent.addListener((source, method, params) => {
  if (!tabs.has(source.tabId)) return;
  send({ type: 'event', tabId: source.tabId, ...(source.sessionId ? { sessionId: source.sessionId } : {}), method, params });
});
chrome.debugger.onDetach.addListener(async (source, reason) => {
  const info = tabs.get(source.tabId);
  if (!info) return;
  info.attached = false;
  // Chrome sometimes reports target_closed while the tab is still open (a frame navigating to an odd scheme):
  // attach again quietly instead of dropping the agent's tab.
  if (reason === 'target_closed') {
    await new Promise(r => setTimeout(r, 150));
    const alive = await chrome.tabs.get(source.tabId).catch(() => null);
    if (alive && tabs.has(source.tabId) && Date.now() - (info.reattachedAt || 0) > 3000) {
      info.reattachedAt = Date.now();
      try { await chrome.debugger.attach({ tabId: source.tabId }, '1.3'); info.attached = true; broadcast(); return; } catch {}
    }
  }
  // canceled_by_user: the user pressed Cancel on the browser's "is debugging this browser" bar
  send({ type: 'detached', tabId: source.tabId, reason });
  broadcast();
});
chrome.tabs.onRemoved.addListener(tabId => {
  if (!tabs.has(tabId)) return;
  tabs.delete(tabId);
  send({ type: 'tabRemoved', tabId });
  broadcast();
});
chrome.tabs.onUpdated.addListener((tabId, change, tab) => {
  if (!tabs.has(tabId) || !(change.title || change.url || change.status)) return;
  send({ type: 'tabUpdated', tabId, url: tab.url, title: tab.title });
  broadcast();
});
chrome.windows.onRemoved.addListener(id => { if (id === dispatchWindowId) dispatchWindowId = null; });

function dropAll(reason) {
  for (const [tabId, info] of tabs) if (info.attached) { info.attached = false; chrome.debugger.detach({ tabId }).catch(() => {}); }
  for (const q of queue.splice(0)) q.reply(null, reason);
  broadcast();
}

async function describeTabs() {
  const out = [];
  for (const [tabId, info] of tabs) {
    const tab = await chrome.tabs.get(tabId).catch(() => null);
    if (!tab) { tabs.delete(tabId); continue; }
    const now = Date.now();
    out.push({ tabId, agent: info.agent, provider: info.provider, icon: info.icon, attached: info.attached, url: tab.url || tab.pendingUrl || '',
      title: tab.title || '', favicon: tab.favIconUrl || '', rate: info.ops.filter(t => now - t < 4000).length });
  }
  return out;
}

async function focusTab(tabId) {
  const tab = await chrome.tabs.update(tabId, { active: true });
  await chrome.windows.update(tab.windowId, { focused: true });
}

// ── user controls (popup) ────────────────────────────────────────────────────
async function setPaused(on) {
  paused = on;
  send({ type: 'user', action: on ? 'pause' : 'resume' });
  if (!on) for (const { msg, reply } of queue.splice(0)) cdp(msg).then(r => reply(r), e => reply(null, e));
  broadcast();
}
async function takeOver(tabId) {
  // the agent lets go of the tab; the tab itself stays open and becomes the user's
  await detach(tabId);
  const info = tabs.get(tabId);
  tabs.delete(tabId);
  send({ type: 'user', action: 'release', tabId });
  if (info?.groupId != null) chrome.tabs.ungroup(tabId).catch(() => {});
  broadcast();
}
async function stopAll() {
  for (const tabId of [...tabs.keys()]) await takeOver(tabId);
  send({ type: 'user', action: 'stopAll' });
}

// ── popup bridge ─────────────────────────────────────────────────────────────
const ports = new Set();
chrome.runtime.onConnect.addListener(port => {
  if (port.name !== 'popup') return;
  ports.add(port);
  port.onDisconnect.addListener(() => ports.delete(port));
  port.onMessage.addListener(async m => {
    if (m.action === 'pause') await setPaused(!!m.on);
    else if (m.action === 'takeOver') await takeOver(m.tabId);
    else if (m.action === 'watch') await focusTab(m.tabId).catch(() => {});
    else if (m.action === 'stopAll') await stopAll();
    else if (m.action === 'retry') { retry = 0; connect(); }
    else if (m.action === 'thumbs') { const t = await thumbs(); try { port.postMessage({ thumbs: t }); } catch {} return; }
    broadcast();
  });
  if (wsState === 'offline') connect();
  broadcast();
});
let broadcastTimer = null;
function broadcast() {
  clearTimeout(broadcastTimer);
  broadcastTimer = setTimeout(async () => {
    saveTabs();
    const list = await describeTabs();
    const active = list.filter(t => t.attached).length;
    chrome.action.setBadgeText({ text: active ? String(active) : '' });
    chrome.action.setBadgeBackgroundColor({ color: '#ebe7dc' });
    chrome.action.setBadgeTextColor?.({ color: '#131417' });
    if (!active) stopIconLoop();
    const state = { conn: wsState, browser: browserName(), paused, tabs: list, build: BUILD, outdated };
    for (const p of ports) try { p.postMessage(state); } catch {}
  }, 30);
}
// live activity in the popup follows the real command rate
setInterval(() => { if (ports.size) broadcast(); }, 700);

// ── toolbar icon: a courier dot circles the mark while an agent is working ───
let iconTimer = null, iconFrame = 0, iconBase = null;
async function loadBase() {
  if (iconBase) return iconBase;
  const blob = await (await fetch(chrome.runtime.getURL('icons/32.png'))).blob();
  iconBase = await createImageBitmap(blob);
  return iconBase;
}
function startIconLoop() {
  if (iconTimer) return;
  iconTimer = setInterval(async () => {
    const base = await loadBase().catch(() => null); if (!base) return;
    const c = new OffscreenCanvas(32, 32), g = c.getContext('2d');
    g.drawImage(base, 0, 0, 32, 32);
    const busy = [...tabs.values()].some(t => t.ops.some(ts => Date.now() - ts < 1500));
    const a = (iconFrame++ / (busy ? 10 : 24)) * Math.PI * 2;
    g.fillStyle = '#ebe7dc'; g.strokeStyle = '#131417'; g.lineWidth = 2;
    g.beginPath(); g.arc(16 + Math.cos(a) * 12, 16 + Math.sin(a) * 12, 3.4, 0, Math.PI * 2); g.fill(); g.stroke();
    chrome.action.setIcon({ imageData: { 32: g.getImageData(0, 0, 32, 32) } }).catch(() => {});
  }, 90);
}
function stopIconLoop() {
  if (!iconTimer) return;
  clearInterval(iconTimer); iconTimer = null;
  chrome.action.setIcon({ path: { 16: 'icons/16.png', 32: 'icons/32.png', 48: 'icons/48.png', 128: 'icons/128.png' } }).catch(() => {});
}

// ── surviving a worker restart ───────────────────────────────────────────────
// The browser may stop this worker; the agents' tabs stay open. Remember them for the session and take them back.
function saveTabs() {
  const list = [...tabs].map(([tabId, t]) => [tabId, { agent: t.agent, provider: t.provider, icon: t.icon, groupId: t.groupId }]);
  chrome.storage.session.set({ tabs: list, dispatchWindowId, paused }).catch(() => {});
}
async function restore() {
  const saved = await chrome.storage.session.get(['tabs', 'dispatchWindowId', 'paused']).catch(() => ({}));
  dispatchWindowId = saved.dispatchWindowId ?? null;
  paused = !!saved.paused;
  const attachedNow = new Set((await chrome.debugger.getTargets().catch(() => [])).filter(t => t.attached && t.tabId != null).map(t => t.tabId));
  for (const [tabId, t] of saved.tabs || []) {
    if (!(await chrome.tabs.get(tabId).catch(() => null))) continue;
    tabs.set(tabId, { ...t, attached: false, ops: [] });
    // a debugger left over from the stopped worker: detach it, then attach fresh so events reach this worker
    if (attachedNow.has(tabId)) await chrome.debugger.detach({ tabId }).catch(() => {});
    try { await chrome.debugger.attach({ tabId }, '1.3'); tabs.get(tabId).attached = true; } catch {}
  }
  if ([...tabs.values()].some(t => t.attached)) startIconLoop();
}

restore().finally(connect);
