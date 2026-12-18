const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

function startMcpMemory(envExtra) {
  const child = spawn(process.execPath, [path.join(__dirname, 'mcp-memory.cjs')], {
    env: { ...process.env, ...envExtra },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  let buf = '';
  const pending = new Map();
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', chunk => {
    buf += chunk;
    let idx;
    while ((idx = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, idx).trim();
      buf = buf.slice(idx + 1);
      if (!line) continue;
      const msg = JSON.parse(line);
      const p = pending.get(msg.id);
      if (p) { pending.delete(msg.id); p(msg); }
    }
  });
  let nextId = 1;
  const call = (method, params) => new Promise((resolve, reject) => {
    const id = nextId++;
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`RPC timeout for ${method}`)); }, 5000);
    pending.set(id, msg => { clearTimeout(timer); resolve(msg); });
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
  return { child, call };
}

test('mcp-memory: initialize, tools/list, create, search, open, add, delete, project vs global scope', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mcpmem-'));
  const globalDir = path.join(tmp, 'global');
  const projectDir = path.join(tmp, 'project');
  fs.mkdirSync(globalDir, { recursive: true });
  fs.mkdirSync(projectDir, { recursive: true });
  fs.writeFileSync(path.join(globalDir, 'memory-global.json'), JSON.stringify({ askBeforeSave: false }), 'utf8');

  const { child, call } = startMcpMemory({
    DISPATCH_MEMORY_GLOBAL_DIR: globalDir,
    DISPATCH_MEMORY_PROJECT_DIR: projectDir,
    DISPATCH_AGENT: 'boss',
  });

  try {
    const init = await call('initialize', { protocolVersion: '2025-06-18' });
    assert.equal(init.result.serverInfo.name, 'dispatch-memory');

    const list = await call('tools/list', {});
    const names = list.result.tools.map(t => t.name);
    assert.ok(names.includes('create_entities'));
    assert.ok(names.includes('memory_search'));
    assert.ok(names.includes('memory_open'));

    const callTool = async (name, args) => {
      const r = await call('tools/call', { name, arguments: args });
      assert.notEqual(r.result.isError, true, r.result.content[0].text);
      return JSON.parse(r.result.content[0].text);
    };

    // Create in project scope and global scope
    const cProj = await callTool('create_entities', {
      scope: 'project',
      entities: [{ name: 'repo-build', entityType: 'component', summary: 'Vite + Electron', observations: ['uses vite'] }],
    });
    assert.deepEqual(cProj.created, ['repo-build']);

    const cGlob = await callTool('create_entities', {
      scope: 'global',
      entities: [{ name: 'user-pref', entityType: 'preference', summary: 'Prefers concise answers', observations: ['short replies'] }],
    });
    assert.deepEqual(cGlob.created, ['user-pref']);

    // Add observation
    const addRes = await callTool('add_observations', {
      scope: 'project',
      observations: [{ entityName: 'repo-build', contents: ['node:test for unit tests'] }],
    });
    assert.deepEqual(addRes[0].addedObservations, ['node:test for unit tests']);

    // Search project-only vs global-only
    const sProj = await callTool('memory_search', { query: 'vite', scope: 'project', fresh: true });
    assert.equal(sProj.length, 1);
    assert.equal(sProj[0].scope, 'project');

    const sGlob = await callTool('memory_search', { query: 'concise', scope: 'global', fresh: true });
    assert.equal(sGlob.length, 1);
    assert.equal(sGlob[0].scope, 'global');

    // Open entity
    const opened = await callTool('memory_open', { names: ['repo-build'], scope: 'project', fresh: true });
    assert.equal(opened.entities.length, 1);
    assert.ok(opened.entities[0].observations.includes('node:test for unit tests'));

    // Delete observation and entity
    const delObs = await callTool('delete_observations', {
      scope: 'project',
      deletions: [{ entityName: 'repo-build', observations: ['uses vite'] }],
    });
    assert.equal(delObs.deletedCount, 1);

    const delEnt = await callTool('delete_entities', { scope: 'project', entityNames: ['repo-build'] });
    assert.deepEqual(delEnt.deleted, ['repo-build']);
  } finally {
    child.kill();
    await new Promise(r => child.once('exit', r));
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
