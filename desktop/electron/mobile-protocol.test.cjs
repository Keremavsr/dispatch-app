const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs'); const path = require('path');
const protocol = require('./mobile/protocol.json');
const coverage = require('./mobile/coverage.json').channels;
const { createMobileApi, _test } = require('./mobile/api.cjs');

const sources = () => fs.readdirSync(__dirname).filter(f => f.endsWith('.cjs') && !f.endsWith('.test.cjs')).map(f => fs.readFileSync(path.join(__dirname, f), 'utf8')).join('\n');
const desktopChannels = () => [...new Set([...sources().matchAll(/(?:ipcMain|ipc)\.handle\('([^']+)'/g)].map(m => m[1]))];

test('every desktop channel is classified for mobile (mobile, todo or desktop-only)', () => {
  const missing = desktopChannels().filter(c => !coverage[c]);
  assert.deepEqual(missing, [], `New desktop channels: decide whether the phone needs them and list them in electron/mobile/coverage.json: ${missing.join(', ')}`);
  for (const [c, v] of Object.entries(coverage)) assert.ok(['mobile', 'todo', 'desktop-only'].includes(v), `${c}: ${v}`);
});

test('every desktop channel the mobile API calls still exists', () => {
  const have = new Set(desktopChannels());
  const api = fs.readFileSync(path.join(__dirname, 'mobile', 'api.cjs'), 'utf8');
  const used = [...new Set([...api.matchAll(/call\((?:projectPath|null),\s*'([^']+)'/g)].map(m => m[1]))];
  assert.deepEqual(used.filter(c => !have.has(c)), []);
  for (const c of used) assert.equal(coverage[c], 'mobile', `${c} is used by the phone: mark it mobile in coverage.json`);
});

test('protocol: only additions, every channel served', () => {
  assert.ok(protocol.minApi <= protocol.api);
  const api = createMobileApi({ tabs: () => ({ tabs: [] }), call: async () => null });
  for (const [ch, def] of Object.entries(protocol.channels)) {
    assert.ok(Number.isInteger(def.since) && def.since >= 1 && def.since <= protocol.api, ch);
    assert.equal(typeof api._handlers[ch], 'function', `${ch} is in protocol.json but has no handler`);
  }
  for (const ch of Object.keys(api._handlers)) assert.ok(protocol.channels[ch], `${ch} has a handler but is not in protocol.json`);
  // Frozen list of api 1: a released channel is never removed or renamed (add foo:barV2 instead).
  const API1 = ['tabs:list', 'tabs:switch', 'tabs:open', 'tabs:close', 'chat:list', 'chat:send', 'overview:agents', 'overview:agentSetting', 'overview:agentAction', 'overview:tasks', 'overview:messages', 'approvals:list', 'approvals:resolve', 'providers:list', 'servers:list', 'outputs:list', 'brain:skills', 'brain:templates', 'brain:memory', 'more:schedules', 'more:toggleSchedule', 'more:runSchedule', 'extensions:tools', 'extensions:restartTool', 'extensions:plugins'];
  for (const ch of API1) assert.ok(protocol.channels[ch], `${ch} was released in api 1 and must stay`);
});

test('an unknown channel is refused', async () => {
  const api = createMobileApi({ tabs: () => ({ tabs: [] }), call: async () => { throw new Error('must not be called'); } });
  await assert.rejects(api.invoke('files:write', ['x', 'y']), /Not available/);
  await assert.rejects(api.invoke('__proto__', []), /Not available/);
});

test('shapes the phone expects', async () => {
  const calls = [];
  const ctx = {
    tabs: () => ({ tabs: [{ id: 1, name: 'app', path: '/w/app', active: true, working: 2 }, { id: 2, name: 'New tab', path: '' }] }),
    call: async (tab, ch, ...args) => {
      calls.push([tab, ch, ...args]);
      if (ch === 'chat:recent') return [{ id: 'a', from: 'you', to: 'boss', text: 'hi', time: '2026-01-01T10:05:00Z' }, { id: 'b', from: 'boss', to: 'you', text: 'hello', time: '2026-01-01T10:06:00Z' }];
      if (ch === 'info') return { operations: [{ agents: [{ name: 'boss', template: { provider: 'claude', model: 'opus' } }, { name: 'coder', stopped: true, template: { provider: 'codex' } }] }] };
      if (ch === 'attention:list') return {};
      if (ch === 'agent:working') return args[0] === 'boss';
      if (ch === 'schedules:list') return [{ id: 's', title: 'Nightly', cron: '0 3 * * *', status: 'paused' }];
      return null;
    },
  };
  const api = createMobileApi(ctx);
  assert.deepEqual(await api.invoke('tabs:list', []), { open: [{ path: '/w/app', name: 'app', agentsWorking: 2 }], active: '/w/app', recent: [] });
  const chat = await api.invoke('chat:list', [null, '/w/app']);
  assert.deepEqual(chat.map(c => [c.id, c.sender, c.text]), [['a', 'user', 'hi'], ['b', 'boss', 'hello']]);
  assert.equal(calls.at(-1)[0], 1, 'the project path picks its tab');
  const agents = await api.invoke('overview:agents', ['mac', '/w/app']);
  assert.deepEqual(agents.map(a => [a.id, a.provider, a.status]), [['boss', 'claude', 'working'], ['coder', 'codex', 'idle']]);
  assert.deepEqual((await api.invoke('more:schedules', []))[0], { id: 's', title: 'Nightly', cron: '0 3 * * *', paused: true, nextRun: 'Paused' });
  await assert.rejects(api.invoke('chat:send', ['  ']), /Empty/);
  await assert.rejects(api.invoke('overview:agentAction', ['boss', 'rm -rf']), /Unknown action/);
});
