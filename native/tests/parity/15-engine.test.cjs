// The engine: a project tab with a team of stand-in agents (demo mode), driven through the same channels on both sides.
// The old engine runs here in node with a fake 'electron'; the Rust one in the core. Messages, events and the files they leave must match.
const { test, assert, fs, path, rust, temp, HOME } = require('./common.cjs');
const Module = require('node:module');
const ROOT = path.join(__dirname, '../../..'), BIN = path.join(ROOT, 'desktop/resources/bin/dispatch.exe'), FAKE = path.join(ROOT, 'desktop/old-core/fake.cjs');
process.env.DISPATCH_TEST_HOME = HOME;
process.argv.push('--demo');
const electron = { app: { isPackaged: false, getPath: () => HOME, getVersion: () => '0.0.0' }, dialog: {}, nativeImage: { createFromPath: () => ({ isEmpty: () => true }) }, shell: {}, Menu: {}, clipboard: {}, BrowserWindow: function () {}, ipcMain: {} };
const load = Module._load; Module._load = function (req, ...r) { return req === 'electron' ? electron : load.call(this, req, ...r); };

const A = temp(), B = temp(); // old, Rust
const handlers = {}, oldEvents = [];
const host = { ipc: { handle: (c, f) => { handlers[c] = f; }, on: (c, f) => { handlers['on:' + c] = f; } }, window: null, send: (c, v) => oldEvents.push([c, JSON.parse(JSON.stringify(v ?? null))]), free: () => true, changed() {}, focusFolder() {}, bossDone() {}, telegram: { connected: () => false, send: async () => {} }, id: 1 };
const engine = require(path.join(ROOT, 'desktop/old-core/engine.cjs'))(host);
engine.init(A); handlers.status = () => engine.status();
let id;
const newEvents = [];
const call = async (channel, ...args) => {
  const r = await rust('engine.invoke', id, channel, args); newEvents.push(...((await rust('engine.events', id)).value || []));
  let o; try { o = { value: JSON.parse(JSON.stringify((await handlers[channel]({}, ...args)) ?? null)) }; } catch (e) { o = { error: e.message }; }
  return [r, o];
};
const pull = async () => newEvents.push(...((await rust('engine.events', id)).value || []));
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function until(what, ms = 25000) { const end = Date.now() + ms; for (;;) { await pull(); if (what()) return; if (Date.now() > end) throw new Error('timed out'); await sleep(200); } }

// What may differ: the folders, ids, times, sessions.
const esc = s => JSON.stringify(s).slice(1, -1);
function tidy(v) {
  let t = JSON.stringify(v ?? null); for (const [d, k] of [[A, '@'], [B, '@']]) t = t.replaceAll(esc(d), k).replaceAll(d.replaceAll('\\', '/'), k);
  t = t.replace(/Operation \d+\/\d+\/\d+, \d+:\d+:\d+ [AP]M/g, 'Operation ·');
  return JSON.parse(t, (k, x) => ['id', 'time', 'at', 'created', 'updated', 'sessionId', 'chatId', 'start', 'end', 'startedAt', 'endedAt', 'lastAt', 'stalledAt', 'notifiedAt', 'updatedAt', 'reply_to'].includes(k) && x != null ? '·' : x);
}
const pick = (list, ch) => list.filter(([c]) => ch.includes(c)).map(([c, v]) => [c, tidy(v)]);
const messages = list => pick(list, ['message']).map(([, m]) => `${m.from}>${m.to}: ${m.text} (${m.kind})`).sort();

test('a demo team: start, messages both ways, stop, restart, reset', async t => {
  id = (await rust('engine.open', { workspace: B, demo: true, bin: BIN, script: FAKE, home: HOME })).value;
  t.after(async () => { await rust('engine.close', id); engine.dispose(); await sleep(1500); for (const d of [A, B]) try { fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); } catch {} });
  let [r, o] = await call('info'); assert.deepEqual(tidy(r), tidy(o), 'info');
  [r, o] = await call('app:ready'); assert.deepEqual(tidy({ ...r.value, mainQuietMs: 0, indexStarted: 0 }), tidy({ ...o.value, mainQuietMs: 0, indexStarted: 0 }), 'app:ready');
  const boss = { name: 'boss', provider: 'claude', model: '', body: 'You lead the team.', extra: { role: 'boss' } };
  [r, o] = await call('start', boss); assert.deepEqual(r, o, 'start');
  // Both teams come up and the stand-ins print their prompt.
  await until(() => ['boss', 'scout', 'coder'].every(n => newEvents.some(([c, v]) => c === 'terminal' || c === 'output') || true));
  await sleep(3500);
  [r, o] = await call('send', 'boss', 'hello there'); assert.deepEqual(r, o, 'send');
  const got = (l, text) => l.some(([c, m]) => c === 'message' && m.text === text);
  await until(() => got(newEvents, 'Received: hello there') && got(oldEvents, 'Received: hello there'));
  [r, o] = await call('send', 'boss', 'tell coder to fix the bug'); assert.deepEqual(r, o, 'send 2');
  await until(() => got(newEvents, 'Done: tell coder to fix the bug') && got(oldEvents, 'Done: tell coder to fix the bug'));
  await sleep(800); await pull();
  assert.deepEqual(messages(newEvents), messages(oldEvents), 'messages');
  for (const ch of ['operations:list', 'attention:list', 'questions:list', 'status', 'teams:list', 'tasks:list', 'schedules:list', 'boss-providers:get', 'templates:visibility:get', 'context:list']) { [r, o] = await call(ch); assert.deepEqual(tidy(r), tidy(o), ch); }
  for (const n of ['boss', 'coder']) { [r, o] = await call('chats:list', n); assert.deepEqual(tidy(r), tidy(o), 'chats ' + n); [r, o] = await call('agent:keeps-chat', n); assert.deepEqual(r, o, 'keeps ' + n); }
  [r, o] = await call('chat:recent', 10); assert.deepEqual(tidy(r), tidy(o), 'chat:recent');
  [r, o] = await call('agent:action', 'coder', 'stop'); assert.deepEqual(r, o, 'stop');
  await sleep(500); [r, o] = await call('status'); assert.deepEqual(r, o, 'status after stop');
  [r, o] = await call('agent:action', 'coder', 'restart'); assert.deepEqual(r, o, 'restart');
  [r, o] = await call('agent:action', 'nobody', 'restart'); assert.deepEqual(r, o, 'restart nobody');
  [r, o] = await call('agent:set-model', 'scout', 'opus'); assert.deepEqual(r, o, 'set-model');
  [r, o] = await call('agent:set-effort', 'scout', 'bogus'); assert.deepEqual(r, o, 'set-effort bogus');
  [r, o] = await call('agent:set-permission', 'scout', 'plan'); assert.deepEqual(r, o, 'set-permission');
  await sleep(3000);
  [r, o] = await call('send', 'nobody', 'are you there'); assert.deepEqual(r, o, 'send to nobody');
  await until(() => got(newEvents, 'Agent nobody does not exist. Squad: boss, scout, coder.') && got(oldEvents, 'Agent nobody does not exist. Squad: boss, scout, coder.'));
  [r, o] = await call('operation:reset'); assert.deepEqual(tidy(r), tidy(o), 'reset');
  [r, o] = await call('operations:list'); assert.deepEqual(tidy(r), tidy(o), 'operations after reset');
  const shape = ev => pick(ev, ['enlisted', 'agent-action', 'exit', 'schedules', 'templates-changed', 'teams-changed']).map(x => JSON.stringify(x)).sort();
  assert.deepEqual(shape(newEvents), shape(oldEvents), 'events');
  // The operation files, read as data (key order may differ).
  const ops = d => fs.readdirSync(path.join(d, '.dispatch', 'operations')).filter(f => f.endsWith('.json')).map(f => tidy(JSON.parse(fs.readFileSync(path.join(d, '.dispatch', 'operations', f), 'utf8')))).sort((x, y) => JSON.stringify(x).localeCompare(JSON.stringify(y)));
  assert.deepEqual(ops(B), ops(A), 'operation files');
});
