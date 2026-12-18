const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');

const tmp = n => fs.mkdtempSync(path.join(os.tmpdir(), `dispatch-ext-${n}-`));
const fakeIpc = () => { const h = new Map(); return { h, handle: (c, fn) => h.set(c, fn) }; };

test('IPC: every channel is registered; with vault mode off nothing is written or synced', async () => {
  const g = tmp('g'), ipc = fakeIpc(), events = [];
  const ext = require('./vault-ext.cjs').create({ globalDir: () => g, notify: (c, v) => events.push([c, v]), bin: null });
  ext.register(ipc);
  assert.deepEqual([...ipc.h.keys()].sort(), ['vault-capture:add', 'vault-capture:dismiss', 'vault-capture:done', 'vault-capture:inbox', 'vault-capture:list', 'vault-hooks:install', 'vault-hooks:status', 'vault-hooks:uninstall', 'vault-sync:allow', 'vault-sync:run', 'vault-sync:settings', 'vault-sync:status']);
  await assert.rejects(async () => ipc.h.get('vault-capture:add')({}, { text: 'x' }), /Vault mode is off/);
  await assert.rejects(async () => ipc.h.get('vault-sync:run')({}), /Vault mode is off/);
  assert.throws(() => ipc.h.get('vault-hooks:install')({}, ['claude']), /Vault mode is off/);
  const s = await ipc.h.get('vault-sync:status')({});
  assert.equal(s.enabled, false); assert.equal(s.vault, '');
  assert.equal((await ipc.h.get('vault-sync:settings')({}, { remote: 'git@example.com:x/beyin.git', intervalMinutes: 1 })).intervalMinutes, 5, 'interval has a floor');
  assert.deepEqual(await ipc.h.get('vault-capture:inbox')({}), { waiting: 0, rejected: [] });
});

test('IPC: quick note goes to the tab\'s vault project', async () => {
  const g = tmp('g'), v = tmp('v'), ws = tmp('ws'), ipc = fakeIpc();
  fs.writeFileSync(path.join(g, 'memory-global.json'), JSON.stringify({ vaultEnabled: true, vaultPath: v }));
  fs.mkdirSync(path.join(ws, '.dispatch')); fs.writeFileSync(path.join(ws, '.dispatch', 'memory-project.json'), JSON.stringify({ vaultProject: 'demo' }));
  const vault = require('./vault.cjs').openVault({ root: v, stateDir: g, store: 'memory' });
  const ext = require('./vault-ext.cjs').create({ globalDir: g, workspaceFor: () => ws, openVault: () => vault, bin: null });
  ext.register(ipc);
  const r = await ipc.h.get('vault-capture:add')({}, { text: 'panelden not' });
  assert.match(fs.readFileSync(path.join(v, ...r.path.split('/')), 'utf8'), /· demo · panelden not <!-- yakala:/);
  assert.deepEqual((await ipc.h.get('vault-capture:list')({}, {})).map(x => [x.project, x.text]), [['demo', 'panelden not']]);
});
