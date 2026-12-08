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

test('every desktop channel the mobile API calls still exists and is reachable by tabCall', () => {
  const have = new Set(desktopChannels());
  const engineSrc = fs.readFileSync(path.join(__dirname, 'engine.cjs'), 'utf8');
  const mainSrc = fs.readFileSync(path.join(__dirname, 'main.cjs'), 'utf8');
  const reachable = new Set([
    ...[...engineSrc.matchAll(/(?:ipcMain|ipc)\.handle\('([^']+)'/g)].map(m => m[1]),
    ...[...mainSrc.matchAll(/\bipc\.handle\('([^']+)'/g)].map(m => m[1]),
  ]);
  const api = fs.readFileSync(path.join(__dirname, 'mobile', 'api.cjs'), 'utf8');
  const used = [...new Set([...api.matchAll(/call\((?:projectPath|null),\s*'([^']+)'/g)].map(m => m[1]))];
  assert.deepEqual(used.filter(c => !have.has(c)), []);
  assert.deepEqual(used.filter(c => !reachable.has(c)), [], 'Channels called by mobile api.cjs must be registered in engine.cjs or via ipc.handle in main.cjs so tabCall can invoke them');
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

test('providers:list includes svg icon when available and null otherwise', async () => {
  const api = createMobileApi({
    tabs: () => ({ tabs: [] }),
    call: async (_tab, ch) => {
      if (ch === 'providers:list') return [{ id: 'copilot' }, { id: 'unknown-provider' }];
      if (ch === 'providers:models') return ['gpt-5'];
      return {};
    },
  });
  const list = await api.invoke('providers:list', []);
  assert.equal(list.length, 2);
  assert.equal(list[0].id, 'copilot');
  assert.ok(typeof list[0].icon === 'string' && list[0].icon.includes('<svg'), 'copilot should include svg icon');
  assert.equal(list[1].id, 'unknown-provider');
  assert.equal(list[1].icon, null);
});

test('plugin catalog and connections carry a brand image the phone can draw', async () => {
  const api = createMobileApi({
    tabs: () => ({ tabs: [] }),
    call: async (_tab, ch) => {
      if (ch === 'connectors:catalog') return { groups: [], items: [{ id: 'github', name: 'GitHub', icon: '' }, { id: 'no-such-plugin', name: 'X' }] };
      if (ch === 'connectors:list') return { connections: [{ id: 'github__2', catalog: 'github', name: 'GitHub' }] };
      return {};
    },
  });
  const cat = await api.invoke('extensions:catalog', []);
  assert.match(cat.items[0].iconUri, /^data:image\//);
  assert.equal(cat.items[1].iconUri, null);
  const [conn] = await api.invoke('extensions:plugins', []);
  assert.match(conn.iconUri, /^data:image\//);
});

test('servers:list enriches authType, vpnName and icon for mobile', async () => {
  const api = createMobileApi({
    tabs: () => ({ tabs: [] }),
    call: async (_tab, ch) => {
      if (ch === 'servers:list') {
        return [
          { id: 's1', name: 'Prod', host: '10.0.0.1', port: 2222, user: 'deploy', key: '/Users/a/.ssh/id_ed25519', hasPassphrase: true, hasPassword: false, access: 'ask', vpnId: 'v1', note: 'api box', icon: 'data:image/png;base64,abc' },
          { id: 's2', name: 'Staging', host: '10.0.0.2', port: 22, user: '', key: '', hasPassphrase: false, hasPassword: true, access: 'off', vpnId: '', note: '', icon: '' },
        ];
      }
      if (ch === 'vpns:list') return [{ id: 'v1', name: 'Home WG', type: 'wireguard' }];
      return null;
    },
  });
  const list = await api.invoke('servers:list', []);
  assert.equal(list.length, 2);
  assert.deepEqual(
    { name: list[0].name, user: list[0].user, port: list[0].port, authType: list[0].authType, vpnName: list[0].vpnName, vpnType: list[0].vpnType, access: list[0].access, icon: list[0].icon },
    { name: 'Prod', user: 'deploy', port: 2222, authType: 'SSH key + passphrase', vpnName: 'Home WG', vpnType: 'wireguard', access: 'ask', icon: 'data:image/png;base64,abc' },
  );
  for (const forbidden of ['key', 'hasPassword', 'hasPassphrase', 'secret', 'passSecret', 'vpnId']) {
    assert.equal(Object.hasOwn(list[0], forbidden), false, `servers:list must not leak ${forbidden}`);
  }
  assert.deepEqual(
    { name: list[1].name, user: list[1].user, port: list[1].port, authType: list[1].authType, vpnName: list[1].vpnName, access: list[1].access, icon: list[1].icon },
    { name: 'Staging', user: '', port: 22, authType: 'Password', vpnName: undefined, access: 'off', icon: '' },
  );
});

test('overview:agentActivity returns AgentActivityPage with pagination', async () => {
  const api = createMobileApi({
    tabs: () => ({ tabs: [] }),
    call: async (_tab, ch) => {
      if (ch === 'info') return { workspace: '/w/app', operations: [{ name: 'Build', agents: [{ name: 'hyd2', template: { provider: 'claude', description: 'Mobile UI' } }] }] };
      if (ch === 'chat:recent') return [
        { id: 'm1', from: 'boss', to: 'hyd2', text: 'Check servers', time: '2026-01-01T10:00:00Z' },
        { id: 'm2', from: 'hyd2', to: 'boss', text: 'Done', time: '2026-01-01T10:05:00Z' },
        { id: 'm3', from: 'boss', to: 'hyd1', text: 'Other agent', time: '2026-01-01T10:06:00Z' },
      ];
      if (ch === 'agent:working') return true;
      return null;
    },
  });
  const page1 = await api.invoke('overview:agentActivity', ['hyd2', undefined, 1]);
  assert.equal(page1.events.length, 1);
  assert.equal(page1.nextCursor, 1);
  assert.equal(page1.events[0].live, true);
  assert.equal(page1.events[0].task, 'Mobile UI');
  assert.equal(page1.events[0].direction, 'out');
  const page2 = await api.invoke('overview:agentActivity', ['hyd2', page1.nextCursor, 10]);
  assert.equal(page2.events.length, 1);
  assert.equal(page2.nextCursor, null);
  assert.equal(page2.events[0].direction, 'in');
});

test('extensions:tools and extensions:restartTool map custom tools for mobile', async () => {
  const started = [];
  let grabRunning = false;
  const api = createMobileApi({
    tabs: () => ({ tabs: [] }),
    call: async (_tab, ch, ...args) => {
      if (ch === 'custom-tools:list') {
        return [
          { id: 'grab', name: 'Grab', command: 'npm run grab', cwd: '/tmp/grab', note: 'Downloads media', page: 'http://127.0.0.1:3240', autostart: true, running: grabRunning, log: '/tmp/grab.log' },
          { id: 'studio', name: 'Studio', command: 'npm run studio', note: 'Design library', page: 'http://127.0.0.1:3230', autostart: false, running: true },
        ];
      }
      if (ch === 'custom-tools:start') {
        started.push(args[0]);
        if (args[0] === 'grab') grabRunning = true;
        return 'ctool-grab';
      }
      return null;
    },
  });
  const before = await api.invoke('extensions:tools', []);
  assert.deepEqual(before, [
    { id: 'grab', name: 'Grab', note: 'Downloads media', page: 'http://127.0.0.1:3240', autostart: true, running: false },
    { id: 'studio', name: 'Studio', note: 'Design library', page: 'http://127.0.0.1:3230', autostart: false, running: true },
  ]);
  const after = await api.invoke('extensions:restartTool', ['grab']);
  assert.deepEqual(started, ['grab']);
  assert.equal(after[0].running, true);
});
