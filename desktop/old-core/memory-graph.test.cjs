const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const fsp = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { KnowledgeGraphManager, withFileLock } = require('./memory-graph.cjs');

test('memory-graph: CRUD for entities, observations, relations, and unreadable/extra preservation', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mg-'));
  const file = path.join(dir, 'memory.jsonl');
  try {
    // Seed with an unreadable line and an entity with an unknown extra field
    fs.writeFileSync(file, 'not-json\n{"type":"entity","name":"legacy","entityType":"tool","observations":["old"],"customTag":42}\n', 'utf8');

    const mg = new KnowledgeGraphManager(file);
    const created = await mg.createEntities([
      { name: 'db', entityType: 'component', summary: 'SQLite store', observations: ['uses WAL', 'uses WAL'] },
      { name: 'api', entityType: 'component', summary: 'REST layer', observations: ['port 3000'] },
    ]);
    assert.deepEqual(created, ['db', 'api']);

    const added = await mg.addObservations([
      { entityName: 'db', contents: ['file-backed', 'uses WAL'] },
    ]);
    assert.deepEqual(added, [{ entityName: 'db', addedObservations: ['file-backed'] }]);

    const updated = await mg.updateEntity('db', { summary: 'SQLite WAL store', pinned: true });
    assert.equal(updated.summary, 'SQLite WAL store');
    assert.equal(updated.pinned, true);

    const rels = await mg.createRelations([{ from: 'api', to: 'db', relationType: 'reads' }]);
    assert.equal(rels.length, 1);

    const delObs = await mg.deleteObservations([{ entityName: 'db', observations: ['uses WAL'] }]);
    assert.equal(delObs.deletedCount, 1);

    const graph = await mg.readGraph();
    assert.equal(graph.entities.length, 3);
    assert.deepEqual(graph.entities.find(e => e.name === 'db').observations, ['file-backed']);
    assert.equal(graph.relations.length, 1);

    // Deleting entity cascades its relations
    const delEnt = await mg.deleteEntities(['api', 'missing']);
    assert.deepEqual(delEnt, { deleted: ['api'], notFound: ['missing'] });
    const after = await mg.readGraph();
    assert.equal(after.relations.length, 0);

    // Unreadable line and customTag are preserved on disk
    const raw = fs.readFileSync(file, 'utf8');
    assert.ok(raw.includes('not-json'));
    assert.ok(raw.includes('"customTag":42'));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('memory-graph: concurrent writes across two managers lose no data', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mg-conc-'));
  const file = path.join(dir, 'memory.jsonl');
  try {
    const m1 = new KnowledgeGraphManager(file);
    const m2 = new KnowledgeGraphManager(file);
    await m1.createEntities([{ name: 'counter', entityType: 'test', observations: [] }]);

    const tasks = [];
    for (let i = 0; i < 20; i++) {
      const mgr = i % 2 === 0 ? m1 : m2;
      tasks.push(mgr.addObservations([{ entityName: 'counter', contents: [`obs-${i}`] }]));
    }
    await Promise.all(tasks);

    const g = await m1.readGraph();
    const obs = g.entities.find(e => e.name === 'counter').observations;
    assert.equal(obs.length, 20);
    for (let i = 0; i < 20; i++) assert.ok(obs.includes(`obs-${i}`));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('memory-graph: withFileLock breaks stale lock and cleans up', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mg-lock-'));
  const lock = path.join(dir, 'test.lock');
  try {
    // Write a stale lock (old mtime)
    await fsp.writeFile(lock, JSON.stringify({ pid: 999999, hostname: os.hostname(), token: 'stale' }));
    const old = new Date(Date.now() - 60000);
    await fsp.utimes(lock, old, old);

    const ran = await withFileLock(lock, async () => 'ok', { staleMs: 1000, timeoutMs: 3000 });
    assert.equal(ran, 'ok');
    assert.equal(fs.existsSync(lock), false);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
