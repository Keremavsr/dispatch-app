// Push notifications for paired phones. The phone registers its native APNs device token and notification switches over
// the encrypted link (push:register); the desktop sends through the user's own optional Supabase Edge Function
// (dispatch-push). A push carries a short title and body only: never file contents or secrets.
const fs = require('fs');
const path = require('path');

const RATE_MS = 10_000;
const DISABLE_MS = 60 * 60 * 1000;
const MAX_BATCH = 20;
// Which phone switch gates which kind of event.
const KINDS = { approval: 'notifyApproval', boss: 'notifyBossAsks', done: 'notifyMissionDone', error: 'notifyErrors', output: 'notifyNewOutput' };
const TOKEN_RE = /^[0-9a-fA-F]{32,256}$/;
const clip = (s, n) => { s = String(s ?? '').replace(/\s+/g, ' ').trim(); return s.length > n ? s.slice(0, n - 1) + '…' : s; };

function createPush({ dir, getAuth = async () => null, fetchFn = (...a) => fetch(...a), now = Date.now, isLive = () => false, log = () => {} }) {
  const file = path.join(dir, 'mobile-push.json');
  let data = {};
  try { data = JSON.parse(fs.readFileSync(file, 'utf8')) || {}; } catch {}
  const save = () => { try { fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(file, JSON.stringify(data, null, 2), { mode: 0o600 }); } catch (e) { log('push save failed', e.message); } };
  const lastSent = new Map(); // device|kind -> time
  let disabledUntil = 0;

  /** input: { token, env?, prefs: { notifyApproval, ... }, foreground }. A null token clears the phone's registration. */
  function register(device, input) {
    if (!device) throw new Error('Unknown phone');
    const i = input && typeof input === 'object' ? input : {};
    const rec = data[device] || {};
    if (i.token === null || i.token === '') { delete data[device]; save(); return { ok: true, registered: false }; }
    if (i.token !== undefined) { if (typeof i.token !== 'string' || !TOKEN_RE.test(i.token)) throw new Error('Invalid APNs device token'); rec.token = i.token; }
    if (i.env !== undefined) { if (i.env !== 'sandbox' && i.env !== 'production') throw new Error('Invalid push env'); rec.env = i.env; }
    if (!rec.env) rec.env = 'production';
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
    const t = now();
    if (t < disabledUntil) return 0;
    const pushes = [], devices = [];
    for (const [device, rec] of Object.entries(data)) {
      if (!rec.token || rec.prefs?.[sw] === false || (sw === 'notifyNewOutput' && rec.prefs?.[sw] !== true)) continue;
      if (rec.foreground && isLive(device)) continue; // the app is open and connected: it shows the news itself
      const key = device + '|' + kind;
      if (t - (lastSent.get(key) || 0) < RATE_MS) continue;
      lastSent.set(key, t);
      const p = { token: rec.token, env: rec.env === 'sandbox' ? 'sandbox' : 'production', title: clip(msg.title, 60), body: clip(msg.body, 140), data: { kind, ...(msg.data || {}) } };
      if (Number.isFinite(msg.badge)) p.badge = Math.max(0, Math.floor(msg.badge));
      pushes.push(p); devices.push(device);
    }
    if (!pushes.length) return 0;
    const auth = await getAuth().catch(() => null);
    if (!auth?.url || !auth?.token) return 0;

    let sent = 0;
    for (let i = 0; i < pushes.length; i += MAX_BATCH) {
      const batch = pushes.slice(i, i + MAX_BATCH);
      const batchDevices = devices.slice(i, i + MAX_BATCH);
      try {
        const res = await fetchFn(`${auth.url}/functions/v1/dispatch-push`, {
          method: 'POST',
          headers: {
            'content-type': 'application/json',
            accept: 'application/json',
            authorization: `Bearer ${auth.token}`,
            ...(auth.anonKey ? { apikey: auth.anonKey } : {}),
          },
          body: JSON.stringify({ pushes: batch }),
        });
        const status = res?.status ?? (res?.ok === false ? 500 : 200);
        if (status === 404 || status === 501) {
          disabledUntil = t + DISABLE_MS;
          log('push unavailable', status);
          return sent;
        }
        if (res?.ok === false || status < 200 || status >= 300) {
          log('push failed', status);
          continue;
        }
        const body = await res.json().catch(() => null);
        const results = Array.isArray(body?.results) ? body.results : [];
        results.forEach((r, idx) => {
          if (r?.drop && batchDevices[idx]) {
            log('push token gone', batchDevices[idx]);
            forget(batchDevices[idx]);
          }
        });
        sent += results.length ? results.filter(r => r?.ok !== false).length : batch.length;
      } catch (e) {
        log('push failed', e.message);
      }
    }
    return sent;
  }

  return { register, forget, notify, registered, KINDS };
}

module.exports = { createPush, KINDS, RATE_MS, DISABLE_MS };
