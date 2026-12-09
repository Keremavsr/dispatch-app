const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs'); const os = require('os'); const path = require('path');
const { createPush, DISABLE_MS } = require('./mobile/push.cjs');
const { createMobileApi } = require('./mobile/api.cjs');

const TOKEN = 'a'.repeat(64);
const TOKEN2 = 'b'.repeat(64);
const SUPABASE_URL = 'https://example.supabase.co';
const JWT = 'test-jwt-token';
const ANON = 'test-anon-key';

function setup(over = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-push-'));
  const sent = [];
  let t = 1_000_000;
  let reply = (n) => ({ status: 200, ok: true, body: { results: Array.from({ length: n }, () => ({ ok: true, status: 200 })) } });
  const fetchFn = async (url, init) => {
    const body = JSON.parse(init.body);
    sent.push({ url, headers: init.headers, body });
    const r = reply(body.pushes.length);
    return { status: r.status ?? 200, ok: r.ok ?? true, json: async () => r.body };
  };
  const getAuth = over.getAuth || (async () => ({ url: SUPABASE_URL, token: JWT, anonKey: ANON }));
  const push = createPush({ dir, getAuth, fetchFn, now: () => t, ...over });
  return { dir, sent, push, tick: ms => { t += ms; }, setReply: f => { reply = f; } };
}

test('push: registers APNs token and sends payload to dispatch-push Edge Function', async () => {
  const { sent, push, dir } = setup();
  push.register('p1', { token: TOKEN, env: 'sandbox', prefs: { notifyApproval: true }, foreground: false });
  if (process.platform !== 'win32') assert.equal(fs.statSync(path.join(dir, 'mobile-push.json')).mode & 0o777, 0o600);
  assert.equal(await push.notify('approval', { title: 'boss needs you', body: 'x'.repeat(500), badge: 2, data: { screen: 'approvals' } }), 1);
  assert.equal(sent[0].url, `${SUPABASE_URL}/functions/v1/dispatch-push`);
  assert.equal(sent[0].headers.authorization, `Bearer ${JWT}`);
  assert.equal(sent[0].headers.apikey, ANON);
  assert.equal(sent[0].body.pushes.length, 1);
  const p = sent[0].body.pushes[0];
  assert.equal(p.token, TOKEN);
  assert.equal(p.env, 'sandbox');
  assert.equal(p.badge, 2);
  assert.ok(p.body.length <= 140);
  assert.equal(p.data.kind, 'approval');
  assert.equal(p.data.screen, 'approvals');
});

test('push: bad tokens and env are refused, switches are respected', async () => {
  const { sent, push } = setup();
  assert.throws(() => push.register('p1', { token: 'nope' }), /APNs device token/);
  assert.throws(() => push.register('p1', { token: TOKEN, env: 'staging' }), /Invalid push env/);
  push.register('p1', { token: TOKEN, prefs: { notifyApproval: false, notifyBossAsks: true } });
  assert.equal(await push.notify('approval', { title: 'a', body: 'b' }), 0);
  assert.equal(await push.notify('output', { title: 'a', body: 'b' }), 0, 'outputs are opt-in');
  assert.equal(await push.notify('boss', { title: 'a', body: 'b' }), 1);
  push.register('p1', { prefs: { notifyNewOutput: true } });
  assert.equal(await push.notify('output', { title: 'a', body: 'b' }), 1);
  assert.equal(sent.length, 2);
  assert.equal(sent[0].body.pushes[0].env, 'production');
});

test('push: rate limit per phone and kind; foreground and live phones are skipped', async () => {
  let live = true;
  const { sent, push, tick } = setup({ isLive: () => live });
  push.register('p1', { token: TOKEN, foreground: true });
  assert.equal(await push.notify('boss', { title: 'a', body: 'b' }), 0, 'foreground + connected');
  live = false;
  assert.equal(await push.notify('boss', { title: 'a', body: 'b' }), 1, 'stale foreground flag does not block');
  assert.equal(await push.notify('boss', { title: 'a', body: 'b' }), 0, 'rate limited');
  assert.equal(await push.notify('error', { title: 'a', body: 'b' }), 1, 'other kind is separate');
  tick(10_001);
  assert.equal(await push.notify('boss', { title: 'a', body: 'b' }), 1);
  assert.equal(sent.length, 3);
});

test('push: 404 and 501 quietly turn push off for an hour', async () => {
  for (const status of [404, 501]) {
    const s = setup();
    s.push.register('p1', { token: TOKEN });
    s.setReply(() => ({ status, ok: false, body: { error: 'not configured' } }));
    assert.equal(await s.push.notify('boss', { title: 'a', body: 'b' }), 0);
    assert.equal(s.sent.length, 1);

    s.tick(15_000);
    s.setReply((n) => ({ status: 200, ok: true, body: { results: Array.from({ length: n }, () => ({ ok: true, status: 200 })) } }));
    assert.equal(await s.push.notify('boss', { title: 'a', body: 'b' }), 0, 'still backed off');
    assert.equal(s.sent.length, 1);

    s.tick(DISABLE_MS);
    assert.equal(await s.push.notify('boss', { title: 'a', body: 'b' }), 1, 'rechecks after an hour');
    assert.equal(s.sent.length, 2);
  }
});

test('push: drop flag removes dead token; revoke forgets the phone', async () => {
  const s = setup();
  s.push.register('p1', { token: TOKEN });
  s.push.register('p2', { token: TOKEN2 });
  s.setReply(() => ({ status: 200, ok: true, body: { results: [{ ok: true, status: 200 }, { ok: false, status: 410, reason: 'Unregistered', drop: true }] } }));
  assert.equal(await s.push.notify('boss', { title: 'a', body: 'b' }), 1);
  assert.deepEqual(s.push.registered(), ['p1']);
  s.push.forget('p1');
  assert.deepEqual(s.push.registered(), []);
  const again = createPush({ dir: s.dir, fetchFn: async () => { throw new Error('offline'); } });
  assert.deepEqual(again.registered(), []);
});

test('push: a failing fetch or missing auth does not throw; push:register goes through the API', async () => {
  const noAuth = setup({ getAuth: async () => null });
  noAuth.push.register('p1', { token: TOKEN });
  assert.equal(await noAuth.push.notify('boss', { title: 'a', body: 'b' }), 0);
  assert.equal(noAuth.sent.length, 0);

  const offline = setup({ fetchFn: async () => { throw new Error('offline'); } });
  offline.push.register('p1', { token: TOKEN });
  assert.equal(await offline.push.notify('boss', { title: 'a', body: 'b' }), 0);

  const api = createMobileApi({ tabs: () => ({ tabs: [] }), call: async () => null });
  assert.ok(api.channels.includes('push:register'));
  assert.deepEqual(await api.invoke('push:register', [{ token: TOKEN, env: 'sandbox', prefs: { notifyErrors: false } }], { device: 'p9', push: offline.push }), { ok: true, registered: true });
  assert.ok(offline.push.registered().includes('p9'));
  await assert.rejects(api.invoke('push:register', [{ token: TOKEN }]), /not available/);
});
