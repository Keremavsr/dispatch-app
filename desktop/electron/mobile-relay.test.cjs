// End-to-end against a real Supabase project (skipped without one):
// DISPATCH_SUPABASE_URL, DISPATCH_SUPABASE_KEY (anon/publishable), with electron/mobile/setup.sql applied.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs'); const os = require('os'); const path = require('path');
const { createClient } = require('@supabase/supabase-js');
const { createRelay } = require('./mobile/relay.cjs');
const wire = require('./mobile/wire.cjs');

const URL_ = process.env.DISPATCH_SUPABASE_URL, KEY = process.env.DISPATCH_SUPABASE_KEY;
const opts = { skip: !(URL_ && KEY) && 'set DISPATCH_SUPABASE_URL and DISPATCH_SUPABASE_KEY', timeout: 60000 };
const mem = () => { const m = {}; return { getItem: k => m[k] ?? null, setItem: (k, v) => { m[k] = v; }, removeItem: k => { delete m[k]; } }; };
const until = async (fn, ms = 20000) => { const end = Date.now() + ms; for (;;) { const v = await fn(); if (v) return v; if (Date.now() > end) throw new Error('timed out'); await new Promise(r => setTimeout(r, 250)); } };

async function phone() {
  const c = createClient(URL_, KEY, { auth: { storage: mem(), persistSession: true, autoRefreshToken: false } });
  const { data, error } = await c.auth.signInAnonymously(); if (error) throw error;
  await c.realtime.setAuth(data.session.access_token);
  return c;
}
async function joinAs(c, device, key) {
  const topic = `dispatch:${device}`, dec = wire.decoder(key, topic), inbox = [];
  const ch = c.channel(topic, { config: { private: true, broadcast: { self: false } } }).on('broadcast', { event: 'm' }, ({ payload }) => { try { const m = dec.feed(payload); if (m) inbox.push(m); } catch {} });
  const joined = await new Promise(res => ch.subscribe(s => { if (s === 'SUBSCRIBED') res(true); if (s === 'CHANNEL_ERROR' || s === 'TIMED_OUT') res(false); }));
  return { ch, inbox, joined, send: async m => { for (const p of wire.encode(key, topic, m)) await ch.send({ type: 'broadcast', event: 'm', payload: p }); } };
}

test('pair a phone, call the API, receive events; a stranger cannot join', opts, async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mobile-'));
  const calls = [];
  const api = { channels: ['tabs:list'], events: ['chat:update'], invoke: async (ch, args) => { calls.push([ch, args]); if (ch === 'tabs:list') return { open: [{ path: '/p', name: 'p', agentsWorking: 1 }], active: '/p', recent: [] }; throw new Error('nope'); } };
  const relay = createRelay({ dir, api, appVersion: '0.0.0-test', machineName: () => 'Test Mac' });
  let p1, p2;
  try {
    assert.equal((await relay.connect()).state, 'off');
    const st = await relay.setup(URL_, KEY);
    assert.equal(st.state, 'online', st.error);
    assert.equal(fs.statSync(path.join(dir, 'mobile.json')).mode & 0o777, 0o600);
    const { pairing } = await relay.pair();
    const q = new URL(pairing.link).searchParams;
    const device = q.get('d'), key = wire.unb64u(q.get('e'));

    p1 = await phone();
    const bad = await p1.rpc('dispatch_claim_device', { device, code: 'wrong', phone_name: 'x' });
    assert.ok(bad.error, 'a wrong code is refused');
    const ok = await p1.rpc('dispatch_claim_device', { device, code: q.get('c'), phone_name: 'Test iPhone' });
    assert.ifError(ok.error); assert.equal(ok.data.name, 'Test Mac');
    const again = await (await phone()).rpc('dispatch_claim_device', { device, code: q.get('c'), phone_name: 'y' });
    assert.ok(again.error, 'a code works once');

    await until(() => relay.status().devices.find(d => d.id === device)?.online);
    const me = await joinAs(p1, device, key);
    assert.ok(me.joined);
    await me.send({ t: 'hello', id: 'h1' });
    const welcome = await until(() => me.inbox.find(m => m.t === 'welcome'));
    assert.equal(welcome.api, 1); assert.deepEqual(welcome.channels, ['tabs:list']);
    await me.send({ t: 'req', id: 'r1', ch: 'tabs:list', args: [] });
    const res = await until(() => me.inbox.find(m => m.id === 'r1'));
    assert.equal(res.ok, true); assert.equal(res.data.active, '/p');
    await me.send({ t: 'req', id: 'r1', ch: 'tabs:list', args: [] }); // replay
    await me.send({ t: 'req', id: 'r2', ch: 'secret:thing', args: [] });
    const err = await until(() => me.inbox.find(m => m.id === 'r2'));
    assert.equal(err.ok, false);
    assert.equal(calls.filter(c => c[0] === 'tabs:list').length, 1, 'the replay was ignored');
    relay.event('chat:update', { projectId: '/p' });
    await until(() => me.inbox.find(m => m.t === 'evt' && m.ch === 'chat:update'));

    // Another signed-in user cannot read the channel or the device rows.
    p2 = await phone();
    const rows = await p2.from('dispatch_devices').select('id');
    assert.deepEqual(rows.data, []);
    const stranger = await joinAs(p2, device, key);
    if (stranger.joined) { relay.event('chat:update', { projectId: '/q' }, 'x'); await new Promise(r => setTimeout(r, 2500)); assert.equal(stranger.inbox.length, 0); }

    await relay.revoke(device);
    assert.equal(relay.status().devices.length, 0);
    const gone = await p1.from('dispatch_devices').select('id').eq('id', device);
    assert.deepEqual(gone.data, []);
  } finally {
    await relay.forget(); for (const c of [p1, p2]) try { c?.realtime.disconnect(); } catch {}
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
