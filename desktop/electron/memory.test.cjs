const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { spawn } = require('node:child_process');
const { create } = require('./memory.cjs');
const { KnowledgeGraphManager } = require('./memory-graph.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mem-'));
const make = root => create({ globalDir: path.join(root, 'home'), projectDir: path.join(root, 'ws', '.dispatch'), log: path.join(root, 'ws', '.dispatch', 'memory-log.jsonl') });

test('graph keeps upstream semantics and Dispatch fields', async () => {
  const root = tmp();
  try {
    const file = path.join(root, 'm.jsonl');
    fs.writeFileSync(file, 'not json\n{"type":"entity","name":"old","entityType":"x","observations":["a"],"createdBy":"other"}\n');
    const g = new KnowledgeGraphManager(file);
    assert.deepEqual(await g.createEntities([{ name: 'old', entityType: 'x', observations: [] }, { name: 'pnpm', entityType: 'decision', summary: 'Use pnpm', observations: ['use pnpm', 'use pnpm'] }]), ['pnpm']);
    await g.addObservations([{ entityName: 'pnpm', contents: ['because of workspaces', 'use pnpm'] }]);
    await g.createRelations([{ from: 'pnpm', to: 'old', relationType: 'replaces' }, { from: 'pnpm', to: 'old', relationType: 'replaces' }]);
    await assert.rejects(g.createRelations([{ from: 'pnpm', to: 'nope', relationType: 'x' }]), /nope not found/);
    await g.updateEntity('pnpm', { pinned: true });
    const raw = fs.readFileSync(file, 'utf8');
    assert.match(raw, /not json/, 'unreadable line kept');
    assert.match(raw, /"createdBy":"other"/, 'unknown field kept');
    const graph = await g.readGraph();
    const p = graph.entities.find(e => e.name === 'pnpm');
    assert.deepEqual(p.observations, ['use pnpm', 'because of workspaces']);
    assert.equal(p.summary, 'Use pnpm'); assert.equal(p.pinned, true); assert.ok(p.updatedAt);
    assert.equal(graph.relations.length, 1);
    await Promise.all([1, 2, 3, 4, 5].map(i => g.addObservations([{ entityName: 'old', contents: [`fact ${i}`] }])));
    assert.equal((await g.readGraph()).entities.find(e => e.name === 'old').observations.length, 6, 'concurrent writes are serialized');
    assert.deepEqual(await g.deleteEntities(['old', 'ghost']), { deleted: ['old'], notFound: ['ghost'] });
    assert.equal((await g.readGraph()).relations.length, 0, 'relations of deleted entities go too');
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});

test('scopes, settings, tiered reads and budget', async () => {
  const root = tmp();
  try {
    const m = make(root);
    await m.writable('project').createEntities([
      { name: 'build-system', entityType: 'decision', summary: 'pnpm workspaces, not npm', observations: ['Use pnpm for every install', 'npm broke the lockfile in March', 'CI runs pnpm -r test'] },
      { name: 'deploy', entityType: 'convention', summary: 'Deploy from main only', observations: ['Tags trigger the release workflow'] },
    ]);
    await m.writable('global').createEntities([{ name: 'user', entityType: 'user', summary: 'Answers in Turkish', observations: ['Prefers Turkish replies'], pinned: true }]);
    const hits = await m.search('pnpm lockfile');
    assert.equal(hits[0].name, 'build-system');
    assert.ok(hits[0].observations.length <= 3 && hits[0].observations.every(o => /pnpm|lockfile/i.test(o)), 'L1 returns only matching facts');
    const full = await m.open(['build-system']);
    assert.equal(full.entities[0].observations.length, 3, 'L2 returns everything');
    let o = m.overview();
    assert.match(o.text, /user \[user, global\] \(pinned\)/); assert.match(o.text, /Prefers Turkish replies/);
    assert.match(o.text, /build-system \[decision\]: pnpm workspaces/);
    assert.doesNotMatch(o.text, /npm broke the lockfile/, 'L0 has no unpinned facts');
    o = m.overview(30); assert.ok(o.shown < o.total); assert.match(o.text, /not listed; memory_search/);
    m.saveSettings({ includeGlobal: false });
    assert.deepEqual(m.active(), ['project']);
    await assert.rejects(async () => m.search('turkish', { scope: 'global' }), /turned off/);
    assert.equal((await m.search('turkish')).length, 0);
    m.saveSettings({ bossCanWrite: false });
    assert.throws(() => m.writable('project'), /read-only/);
    assert.equal(JSON.parse(fs.readFileSync(m.settingsFiles.project, 'utf8')).includeGlobal, false, 'project switches stored per workspace');
    assert.equal(JSON.parse(fs.readFileSync(m.settingsFiles.global, 'utf8')).bossCanWrite, false);
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});

test('MCP server speaks JSON-RPC and logs activity', async () => {
  const root = tmp();
  try {
    const env = { ...process.env, DISPATCH_MEMORY_GLOBAL_DIR: path.join(root, 'home'), DISPATCH_MEMORY_PROJECT_DIR: path.join(root, 'ws', '.dispatch'), DISPATCH_MEMORY_LOG: path.join(root, 'log.jsonl'), DISPATCH_AGENT: 'boss' };
    fs.mkdirSync(path.join(root, 'home'), { recursive: true });
    fs.writeFileSync(path.join(root, 'home', 'memory-global.json'), JSON.stringify({ askBeforeSave: false }));
    const child = spawn(process.execPath, [path.join(__dirname, 'mcp-memory.cjs')], { env, stdio: ['pipe', 'pipe', 'inherit'] });
    let buf = ''; const waiting = new Map();
    child.stdout.on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1); waiting.get(msg.id)?.(msg); } });
    let id = 0; const call = (method, params) => new Promise(r => { const n = ++id; waiting.set(n, r); child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n'); });
    const tool = async (name, args) => (await call('tools/call', { name, arguments: args })).result;
    assert.equal((await call('initialize', { protocolVersion: '2025-06-18' })).result.serverInfo.name, 'dispatch-memory');
    const names = (await call('tools/list')).result.tools.map(t => t.name);
    for (const n of ['memory_search', 'memory_open', 'create_entities', 'add_observations', 'delete_observations']) assert.ok(names.includes(n), n);
    await tool('create_entities', { entities: [{ name: 'tests', entityType: 'convention', summary: 'Run node --test', observations: ['Unit tests use node:test'] }] });
    const found = JSON.parse((await tool('memory_search', { query: 'node test' })).content[0].text);
    assert.equal(found[0].name, 'tests');
    const bad = await tool('memory_search', { query: 'x', scope: 'nowhere' });
    assert.equal(bad.isError, true);
    child.kill();
    const log = fs.readFileSync(env.DISPATCH_MEMORY_LOG, 'utf8').trim().split('\n').map(JSON.parse);
    assert.deepEqual(log.map(l => [l.tool, l.ok]), [['create_entities', true], ['memory_search', true], ['memory_search', false]]);
    assert.ok(log[1].tokens > 0 && log[1].by === 'boss');
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});

test('boss writes wait as suggestions; repeated reads skip facts already given', async () => {
  const root = tmp();
  try {
    const env = { ...process.env, DISPATCH_MEMORY_GLOBAL_DIR: path.join(root, 'home'), DISPATCH_MEMORY_PROJECT_DIR: path.join(root, 'ws', '.dispatch'), DISPATCH_MEMORY_LOG: path.join(root, 'log.jsonl'), DISPATCH_AGENT: 'boss' };
    const child = spawn(process.execPath, [path.join(__dirname, 'mcp-memory.cjs')], { env, stdio: ['pipe', 'pipe', 'inherit'] });
    let buf = ''; const waiting = new Map();
    child.stdout.on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1); waiting.get(msg.id)?.(msg); } });
    let id = 0; const call = (method, params) => new Promise(r => { const n = ++id; waiting.set(n, r); child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n'); });
    const tool = async (name, args) => (await call('tools/call', { name, arguments: args })).result.content[0].text;
    const m = create({ globalDir: env.DISPATCH_MEMORY_GLOBAL_DIR, projectDir: env.DISPATCH_MEMORY_PROJECT_DIR, log: env.DISPATCH_MEMORY_LOG });
    const args = { entities: [{ name: 'tests', entityType: 'convention', summary: 'Run node --test', observations: ['Unit tests use node:test', 'E2E uses playwright'] }], note: 'Testler node:test ile koşuyor' };
    assert.match(await tool('create_entities', args), /Not saved yet/);
    assert.match(await tool('create_entities', args), /already waiting/);
    assert.equal((await m.graph('project')).entities.length, 0, 'nothing written before approval');
    const [c] = m.candidates();
    assert.equal(c.note, 'Testler node:test ile koşuyor'); assert.equal(c.args.note, undefined);
    await m.resolve(c.id, true);
    assert.equal((await m.graph('project')).entities[0].name, 'tests');
    assert.equal(m.candidates().length, 0);
    await assert.rejects(m.resolve(c.id, true), /already handled/);
    await tool('delete_entities', { entityNames: ['tests'], note: 'unut' });
    await m.resolve(m.candidates()[0].id, false);
    assert.equal((await m.graph('project')).entities.length, 1, 'rejected change is not applied');
    await assert.rejects(async () => m.propose({ tool: 'delete_entities', args: { entityNames: ['tests'] }, note: 'unut' }), /already skipped/);
    await assert.rejects(async () => m.propose({ tool: 'add_observations', args: { observations: [{ entityName: 'tests', contents: ['x'] }] }, note: '' }), /Give a note/);
    for (const n of ['a', 'b', 'c']) await m.propose({ tool: 'add_observations', args: { observations: [{ entityName: 'tests', contents: [n] }] }, note: n });
    await assert.rejects(async () => m.propose({ tool: 'add_observations', args: { observations: [{ entityName: 'tests', contents: ['d'] }] }, note: 'd' }), /already wait/);
    for (const c of m.candidates()) await m.resolve(c.id, false);
    const first = JSON.parse(await tool('memory_search', { query: 'node test' }));
    assert.equal(first[0].observations.length, 1); assert.equal(first[0].alreadyGiven, undefined);
    const again = JSON.parse(await tool('memory_search', { query: 'node test' }));
    assert.deepEqual(again[0].observations, []); assert.equal(again[0].alreadyGiven, 1);
    const opened = JSON.parse(await tool('memory_open', { names: ['tests'] }));
    assert.deepEqual(opened.entities[0].observations, ['E2E uses playwright']);
    const fresh = JSON.parse(await tool('memory_open', { names: ['tests'], fresh: true }));
    assert.equal(fresh.entities[0].observations.length, 2);
    child.kill();
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});

test('vault off: the boss prompt is byte for byte what the engine built before vault mode', async () => {
  const root = tmp();
  try {
    const m = make(root);
    await m.writable('project').createEntities([{ name: 'deploy', entityType: 'convention', summary: 'Deploy from main', observations: ['Tags release'] }]);
    // The engine's memory text before vault mode existed (engine.cjs, startAgent), kept here verbatim.
    const before = mem => (mem.settings().autoInject ? mem.overview().text : '') + `\nDispatch memory is on (${mem.active().join(' + ')}${mem.settings().bossCanWrite ? '' : ', read-only'}). Use the memory_* tools from the dispatch_memory server for all long-term memory, never your own built-in memory or memory files.${mem.settings().askBeforeSave ? ' Memory writes are suggestions: the user sees each one in a popup and approves or skips it, so give every write a short note in the language the user writes in and save only what is worth asking about.' : ''}`;
    for (const patch of [{}, { askBeforeSave: false }, { bossCanWrite: false, includeGlobal: false }, { autoInject: false }, { vaultPath: path.join(root, 'Beyin') }]) {
      m.saveSettings(patch);
      const fresh = make(root);
      assert.equal(fresh.vault, null);
      assert.equal(fresh.promptText({ provider: 'claude' }), before(fresh), JSON.stringify(patch));
    }
  } finally { fs.rmSync(root, { recursive: true, force: true }); }
});

// Review L2: the vault-off output is pinned to what the code before vault mode (d300b07) produced for fixed
// made-up data: the whole memory part of the boss prompt, and the server's full tools/list (schemas included).
test('vault off: prompt text and tools/list equal the golden output of the code before vault mode', async () => {
  const golden = require('./fixtures/memory-off.json'), DATA = require('./fixtures/memory-off-data.cjs');
  const root = tmp();
  try {
    for (const { patch, text } of golden.prompts) {
      const m = create(DATA.write(root, patch));
      assert.equal(m.vault, null);
      for (const provider of ['claude', 'codex']) assert.equal(m.promptText({ provider }), text, `${provider} ${JSON.stringify(patch)}`);
    }
    const dirs = DATA.write(root, {});
    const child = require('node:child_process').spawn(process.execPath, [path.join(__dirname, 'mcp-memory.cjs')], { env: { ...process.env, DISPATCH_MEMORY_GLOBAL_DIR: dirs.globalDir, DISPATCH_MEMORY_PROJECT_DIR: dirs.projectDir, DISPATCH_MEMORY_LOG: '' } });
    let buf = '';
    const tools = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('no tools/list answer')), 10000);
      child.stdout.on('data', d => { buf += d; const l = buf.split('\n').find(x => x.includes('"id":1')); if (l) { clearTimeout(timer); resolve(JSON.parse(l).result.tools); } });
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }) + '\n');
    });
    child.kill();
    assert.deepEqual(tools, golden.tools);
  } finally { fs.rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});
