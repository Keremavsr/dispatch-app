const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs'); const os = require('os'); const path = require('path');
const { createPush } = require('./mobile/push.cjs');
const { createMobileApi } = require('./mobile/api.cjs');

const TOKEN = 'ExponentPushToken[abcdefghij123456]';
function setup(over = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-push-'));
  const sent = []; let t = 1_000_000, reply = n => ({ data: Array.from({ length: n }, () => ({ status: 'ok', id: 'x' })) });
  const fetchFn = async (url, init) => { const body = JSON.parse(init.body); sent.push({ url, body }); const n = Array.isArray(body) ? body.length : 1; return { json: async () => reply(n) }; };
  const push = createPush({ dir, fetchFn, now: () => t, ...over });
  return { dir, sent, push, tick: ms => { t += ms; }, setReply: f => { reply = f; } };
}

test('push: registers, sends a short payload to the Expo API', async () => {
  const { sent, push, dir } = setup();
  push.register('p1', { token: TOKEN, prefs: { notifyApproval: true }, foreground: false });
  assert.equal(fs.statSync(path.join(dir, 'mobile-push.json')).mode & 0o777, 0o600);
  assert.equal(await push.notify('approval', { title: 'boss needs you', body: 'x'.repeat(500), badge: 2, data: { screen: 'approvals' } }), 1);
  assert.equal(sent[0].url, 'https://exp.host/--/api/v2/push/send');
  const b = sent[0].body;
  assert.equal(b.to, TOKEN); assert.equal(b.badge, 2); assert.equal(b._contentAvailable, true);
  assert.ok(b.body.length <= 140); assert.equal(b.data.kind, 'approval'); assert.equal(b.data.screen, 'approvals');
});

test('push: bad tokens are refused, switches are respected', async () => {
  const { sent, push } = setup();
  assert.throws(() => push.register('p1', { token: 'nope' }), /Expo push token/);
  push.register('p1', { token: TOKEN, prefs: { notifyApproval: false, notifyBossAsks: true } });
  assert.equal(await push.notify('approval', { title: 'a', body: 'b' }), 0);
  assert.equal(await push.notify('output', { title: 'a', body: 'b' }), 0, 'outputs are opt-in');
  assert.equal(await push.notify('boss', { title: 'a', body: 'b' }), 1);
  push.register('p1', { prefs: { notifyNewOutput: true } });
  assert.equal(await push.notify('output', { title: 'a', body: 'b' }), 1);
  assert.equal(sent.length, 2);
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

test('push: DeviceNotRegistered drops the token; revoke forgets the phone', async () => {
  const s = setup();
  s.push.register('p1', { token: TOKEN }); s.push.register('p2', { token: 'ExponentPushToken[zzzzzzzzzz9999]' });
  s.setReply(() => ({ data: [{ status: 'ok' }, { status: 'error', details: { error: 'DeviceNotRegistered' } }] }));
  await s.push.notify('boss', { title: 'a', body: 'b' });
  assert.deepEqual(s.push.registered(), ['p1']);
  s.push.forget('p1'); assert.deepEqual(s.push.registered(), []);
  const again = createPush({ dir: s.dir, fetchFn: async () => { throw new Error('offline'); } });
  assert.deepEqual(again.registered(), []);
});

test('push: a failing fetch does not throw; push:register goes through the API for the calling phone', async () => {
  const s = setup({ fetchFn: async () => { throw new Error('offline'); } });
  s.push.register('p1', { token: TOKEN });
  assert.equal(await s.push.notify('boss', { title: 'a', body: 'b' }), 0);
  const api = createMobileApi({ tabs: () => ({ tabs: [] }), call: async () => null });
  assert.ok(api.channels.includes('push:register'));
  assert.deepEqual(await api.invoke('push:register', [{ token: TOKEN, prefs: { notifyErrors: false } }], { device: 'p9', push: s.push }), { ok: true, registered: true });
  assert.ok(s.push.registered().includes('p9'));
  await assert.rejects(api.invoke('push:register', [{ token: TOKEN }]), /not available/);
});
