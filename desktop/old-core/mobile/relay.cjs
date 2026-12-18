// Dispatch Mobile relay: connects this desktop to the user's own Supabase project and serves paired phones.
// Both sides only dial out (no port to open). Each phone has its own private Realtime channel "dispatch:<device>",
// which Row Level Security opens only to that phone and this machine (mobile/setup.sql), and its own AES key
// from the pairing QR, so messages are end-to-end encrypted on top. Revoking a phone deletes its row and key.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const wire = require('./wire.cjs');
const protocol = require('./protocol.json');
const { createPush } = require('./push.cjs');

const PAIR_TTL_MS = 10 * 60 * 1000;
const SCHEMA = '1';
const EVENT_GAP_MS = 700;

function createRelay({ dir, api, appVersion, machineName, createClient = require('@supabase/supabase-js').createClient, fetchFn, log = () => {} }) {
  const file = path.join(dir, 'mobile.json');
  const sessionFile = path.join(dir, 'mobile-session.json');
  let config = read(file) || {};
  let client = null, userId = null, state = 'off', error = '', schemaOk = false;
  const channels = new Map();      // device id -> { channel, key, decoder, seen }
  const listeners = new Set();
  let pairing = null;              // { device, code, key, expiresAt, timer }
  const lastEvent = new Map();     // event key -> pending { data }
  // A phone counts as in the foreground only while it keeps greeting us (it greets every ~15 s).
  const getAuth = async () => {
    if (!config.url || !client) return null;
    const { data } = await client.auth.getSession();
    const token = data?.session?.access_token;
    return token ? { url: config.url, token, anonKey: config.key } : null;
  };
  const push = createPush({ dir, getAuth, fetchFn, log, isLive: id => { const e = channels.get(id); return !!(e?.joined && Date.now() - (e.lastSeen || 0) < 45_000); } });

  function read(f) { try { return JSON.parse(fs.readFileSync(f, 'utf8')); } catch { return null; } }
  function writePrivate(f, data) { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, JSON.stringify(data, null, 2), { mode: 0o600 }); try { fs.chmodSync(f, 0o600); } catch {} }
  const save = () => writePrivate(file, config);
  const setState = (s, err = '') => { state = s; error = err; for (const fn of listeners) try { fn(status()); } catch {} };

  const storage = {
    getItem: k => (read(sessionFile) || {})[k] ?? null,
    setItem: (k, v) => writePrivate(sessionFile, { ...(read(sessionFile) || {}), [k]: v }),
    removeItem: k => { const s = read(sessionFile) || {}; delete s[k]; writePrivate(sessionFile, s); },
  };

  function status() {
    return {
      state, error, url: config.url || '', configured: !!(config.url && config.key), schemaOk, machineId: config.machineId || '',
      devices: Object.entries(config.devices || {}).map(([id, d]) => ({ id, name: d.name || 'Phone', pairedAt: d.pairedAt || '', online: channels.get(id)?.joined || false })),
      pairing: pairing ? { device: pairing.device, link: pairing.link, qr: pairing.qr, expiresAt: pairing.expiresAt } : null,
      api: protocol.api, wire: protocol.wire,
    };
  }

  async function connect() {
    if (!config.url || !config.key) { setState('off'); return status(); }
    setState('connecting');
    try {
      client = createClient(config.url, config.key, { auth: { storage, persistSession: true, autoRefreshToken: true, detectSessionInUrl: false } });
      let { data: { session } } = await client.auth.getSession();
      if (!session) {
        const r = await client.auth.signInAnonymously();
        if (r.error) throw new Error(/anonymous/i.test(r.error.message) ? 'Turn on anonymous sign-ins in Supabase: Authentication > Sign In / Providers.' : r.error.message);
        session = r.data.session;
      }
      userId = session.user.id;
      await client.realtime.setAuth(session.access_token);
      client.auth.onAuthStateChange((_ev, s) => { if (s?.access_token) client.realtime.setAuth(s.access_token); });
      const meta = await client.from('dispatch_meta').select('value').eq('key', 'schema').maybeSingle();
      schemaOk = !meta.error && meta.data?.value === SCHEMA;
      if (!schemaOk) { setState('needs-setup', 'Run the setup SQL in your Supabase project first.'); return status(); }
      await ensureMachine();
      await syncDevices();
      setState('online');
    } catch (e) { setState('error', e?.message || String(e)); }
    return status();
  }

  async function ensureMachine() {
    if (config.machineId) {
      const r = await client.from('dispatch_machines').select('id').eq('id', config.machineId).maybeSingle();
      if (r.data) { await client.from('dispatch_machines').update({ name: machineName() }).eq('id', config.machineId); return; }
    }
    const r = await client.from('dispatch_machines').insert({ name: machineName() }).select('id').single();
    if (r.error) throw new Error(r.error.message);
    config.machineId = r.data.id; config.devices = {}; save();
  }

  // Paired devices are rows with a user; drop local keys whose row is gone (revoked elsewhere), join the rest.
  async function syncDevices() {
    const r = await client.from('dispatch_devices').select('id,name,paired_at,user_id').eq('machine_id', config.machineId);
    if (r.error) throw new Error(r.error.message);
    const rows = new Map(r.data.filter(d => d.user_id).map(d => [d.id, d]));
    config.devices ||= {};
    for (const id of Object.keys(config.devices)) if (!rows.has(id)) { delete config.devices[id]; leave(id); push.forget(id); }
    for (const [id, row] of rows) if (config.devices[id]) { config.devices[id].name = row.name; config.devices[id].pairedAt = row.paired_at; join(id); }
    save();
  }

  function join(id) {
    if (channels.has(id) || !client) return;
    const key = Buffer.from(config.devices[id].key, 'hex'), topic = `dispatch:${id}`;
    const entry = { key, topic, decoder: wire.decoder(key, topic), seen: new Map(), joined: false };
    entry.channel = client.channel(topic, { config: { private: true, broadcast: { self: false } } })
      .on('broadcast', { event: 'm' }, ({ payload }) => onFrame(id, entry, payload))
      .subscribe(s => { entry.joined = s === 'SUBSCRIBED'; if (s === 'CHANNEL_ERROR') log('mobile channel error', id); setState(state, error); });
    channels.set(id, entry);
  }
  function leave(id) { const e = channels.get(id); if (e) { try { client?.removeChannel(e.channel); } catch {} channels.delete(id); } }

  async function send(entry, msg) {
    for (const payload of wire.encode(entry.key, entry.topic, msg)) await entry.channel.send({ type: 'broadcast', event: 'm', payload });
  }

  async function onFrame(id, entry, payload) {
    let msg; try { msg = entry.decoder.feed(payload); } catch (e) { log('mobile frame dropped', e.message); return; }
    if (!msg) return;
    entry.lastSeen = Date.now();
    if (msg.t === 'hello') return send(entry, { t: 'welcome', id: msg.id, wire: protocol.wire, api: protocol.api, minApi: protocol.minApi, channels: api.channels, events: api.events, app: appVersion, machine: machineName() });
    if (msg.t !== 'req' || typeof msg.id !== 'string' || typeof msg.ch !== 'string') return;
    // A replayed request (same id within the freshness window) is ignored.
    const now = Date.now();
    for (const [k, at] of entry.seen) if (now - at > 11 * 60 * 1000) entry.seen.delete(k);
    if (entry.seen.has(msg.id)) return; entry.seen.set(msg.id, now);
    let reply;
    try { reply = { t: 'res', id: msg.id, ok: true, data: await api.invoke(msg.ch, msg.args, { device: id, push }) }; }
    catch (e) { reply = { t: 'res', id: msg.id, ok: false, err: e?.message || String(e) }; }
    try { await send(entry, reply); } catch (e) { log('mobile reply failed', e.message); }
  }

  /** An event for every paired phone. Bursts of the same event collapse into one, sent with the latest data. */
  function event(ch, data, key = ch) {
    if (!channels.size || !Object.hasOwn(protocol.events, ch)) return;
    const pending = lastEvent.get(key);
    if (pending) { pending.data = data; return; } // throttled: one send per gap, with the latest data
    const slot = { data };
    lastEvent.set(key, slot);
    setTimeout(async () => {
      lastEvent.delete(key);
      let value = slot.data; try { if (typeof value === 'function') value = await value(); } catch { return; }
      for (const entry of channels.values()) if (entry.joined) send(entry, { t: 'evt', ch, data: value }).catch(() => {});
    }, EVENT_GAP_MS);
  }

  async function pair() {
    if (state !== 'online') throw new Error('Connect to Supabase first');
    cancelPairing();
    const code = wire.b64u(crypto.randomBytes(18)), key = crypto.randomBytes(32);
    const expiresAt = new Date(Date.now() + PAIR_TTL_MS).toISOString();
    const r = await client.from('dispatch_devices').insert({ machine_id: config.machineId, code_hash: crypto.createHash('sha256').update(code).digest('hex'), expires_at: expiresAt }).select('id').single();
    if (r.error) throw new Error(r.error.message);
    const q = new URLSearchParams({ u: config.url, k: config.key, d: r.data.id, c: code, e: wire.b64u(key), m: machineName(), v: String(protocol.wire) });
    pairing = { device: r.data.id, key: key.toString('hex'), expiresAt, link: `dispatch-mobile://pair?${q}` };
    try { pairing.qr = await require('qrcode').toDataURL(pairing.link, { margin: 1, width: 320, errorCorrectionLevel: 'M', color: { dark: '#000000', light: '#ffffff' } }); } catch {}
    const started = Date.now();
    pairing.timer = setInterval(async () => {
      if (!pairing) return;
      if (Date.now() - started > PAIR_TTL_MS) { const dead = pairing.device; cancelPairing(); await client.from('dispatch_devices').delete().eq('id', dead); return; }
      const row = await client.from('dispatch_devices').select('id,name,paired_at,user_id').eq('id', pairing.device).maybeSingle();
      if (row.data?.user_id) {
        config.devices[row.data.id] = { key: pairing.key, name: row.data.name, pairedAt: row.data.paired_at }; save();
        cancelPairing(); join(row.data.id); setState('online');
      }
    }, 2000);
    setState('online');
    return status();
  }
  function cancelPairing() { if (pairing) { clearInterval(pairing.timer); pairing = null; } }

  async function revoke(id) {
    leave(id); push.forget(id); delete config.devices?.[id]; save();
    if (client) await client.from('dispatch_devices').delete().eq('id', id);
    setState(state, error); return status();
  }

  async function setup(url, key) {
    url = String(url || '').trim().replace(/\/+$/, ''); key = String(key || '').trim();
    if (!/^https:\/\/[\w.-]+(:\d+)?$/.test(url) && !/^http:\/\/(127\.0\.0\.1|localhost)(:\d+)?$/.test(url)) throw new Error('Enter your project URL, like https://abcd.supabase.co');
    if (!key || key.length < 20) throw new Error('Enter the project\'s anon or publishable key');
    if (/service_role|^sb_secret_/.test(key) || jwtRole(key) === 'service_role') throw new Error('That is the secret key. Use the anon or publishable key: the secret key must never leave the server.');
    if (config.url !== url) { stop(); config = { url, key }; try { fs.rmSync(sessionFile, { force: true }); } catch {} }
    else config.key = key;
    save();
    return connect();
  }
  function jwtRole(k) { try { return JSON.parse(Buffer.from(k.split('.')[1], 'base64').toString()).role; } catch { return ''; } }

  function stop() { cancelPairing(); for (const id of [...channels.keys()]) leave(id); try { client?.realtime.disconnect(); } catch {} client = null; }
  async function forget() {
    stop(); config = {}; save(); try { fs.rmSync(sessionFile, { force: true }); } catch {} schemaOk = false; setState('off'); return status();
  }

  return { status, connect, setup, pair, cancelPairing: async () => { const dead = pairing?.device; cancelPairing(); if (dead && client) await client.from('dispatch_devices').delete().eq('id', dead).is('user_id', null); setState(state, error); return status(); }, revoke, forget, stop, event, push, onStatus: fn => (listeners.add(fn), () => listeners.delete(fn)), _test: { onFrame, channels } };
}

module.exports = { createRelay };
