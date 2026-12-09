// Push notifications for paired phones. The phone registers its Expo push token and notification switches over the
// encrypted link (push:register); the desktop sends through the Expo push service (no secret needed). A push carries a
// short title and body only: never file contents or secrets.
const fs = require('fs');
const path = require('path');

const ENDPOINT = 'https://exp.host/--/api/v2/push/send';
const RATE_MS = 10_000;
// Which phone switch gates which kind of event.
const KINDS = { approval: 'notifyApproval', boss: 'notifyBossAsks', done: 'notifyMissionDone', error: 'notifyErrors', output: 'notifyNewOutput' };
const TOKEN_RE = /^Expo(?:nent)?PushToken\[[^\]\s]{4,200}\]$/;
const clip = (s, n) => { s = String(s ?? '').replace(/\s+/g, ' ').trim(); return s.length > n ? s.slice(0, n - 1) + '…' : s; };

function createPush({ dir, fetchFn = (...a) => fetch(...a), now = Date.now, isLive = () => false, log = () => {} }) {
  const file = path.join(dir, 'mobile-push.json');
  let data = {};
  try { data = JSON.parse(fs.readFileSync(file, 'utf8')) || {}; } catch {}
  const save = () => { try { fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(file, JSON.stringify(data, null, 2), { mode: 0o600 }); } catch (e) { log('push save failed', e.message); } };
  const lastSent = new Map(); // device|kind -> time

  /** input: { token, prefs: { notifyApproval, ... }, foreground }. A null token clears the phone's registration. */
  function register(device, input) {
    if (!device) throw new Error('Unknown phone');
    const i = input && typeof input === 'object' ? input : {};
    const rec = data[device] || {};
    if (i.token === null || i.token === '') { delete data[device]; save(); return { ok: true, registered: false }; }
    if (i.token !== undefined) { if (typeof i.token !== 'string' || !TOKEN_RE.test(i.token)) throw new Error('Not an Expo push token'); rec.token = i.token; }
    if (!rec.token) throw new Error('No push token');
    if (i.prefs && typeof i.prefs === 'object') { rec.prefs = rec.prefs || {}; for (const k of Object.values(KINDS)) if (typeof i.prefs[k] === 'boolean') rec.prefs[k] = i.prefs[k]; }
    if (typeof i.foreground === 'boolean') rec.foreground = i.foreground;
    rec.updatedAt = new Date(now()).toISOString();
    data[device] = rec; save();
    return { ok: true, registered: true };
  }
  const forget = device => { if (data[device]) { delete data[device]; save(); } };
  const registered = () => Object.keys(data);

  /** Send one event to every registered phone that wants it. msg: { title, body, data?, badge? } */
  async function notify(kind, msg) {
    const sw = KINDS[kind]; if (!sw) return 0;
    const t = now(), messages = [], devices = [];
    for (const [device, rec] of Object.entries(data)) {
      if (!rec.token || rec.prefs?.[sw] === false || (sw === 'notifyNewOutput' && rec.prefs?.[sw] !== true)) continue;
      if (rec.foreground && isLive(device)) continue; // the app is open and connected: it shows the news itself
      const key = device + '|' + kind;
      if (t - (lastSent.get(key) || 0) < RATE_MS) continue;
      lastSent.set(key, t);
      const m = { to: rec.token, title: clip(msg.title, 60), body: clip(msg.body, 140), data: { kind, ...(msg.data || {}) }, sound: 'default', priority: 'high', channelId: 'default', _contentAvailable: true };
      if (Number.isFinite(msg.badge)) m.badge = Math.max(0, Math.floor(msg.badge));
      messages.push(m); devices.push(device);
    }
    if (!messages.length) return 0;
    try {
      const res = await fetchFn(ENDPOINT, { method: 'POST', headers: { 'content-type': 'application/json', accept: 'application/json' }, body: JSON.stringify(messages.length === 1 ? messages[0] : messages) });
      const body = await res.json().catch(() => null);
      const tickets = Array.isArray(body?.data) ? body.data : body?.data ? [body.data] : [];
      tickets.forEach((tk, i) => { if (tk?.status === 'error' && tk.details?.error === 'DeviceNotRegistered' && devices[i]) { log('push token gone', devices[i]); forget(devices[i]); } });
    } catch (e) { log('push failed', e.message); return 0; }
    return messages.length;
  }

  return { register, forget, notify, registered, KINDS };
}

module.exports = { createPush, KINDS, RATE_MS };
