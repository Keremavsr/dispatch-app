const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const V = require('./vault.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-vault-'));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };

function fixture(root) {
  put(root, 'Ana/Core.md', '# Core\n\nKerem Türkçe yazar.\n');
  put(root, 'Ana/Kurallar.md', '---\ntitle: Kurallar\ntype: memory\ntags: [kural]\n---\n# Kurallar\n\n- **kural:** Push yalnız Kerem isteyince. **neden:** depo onun.\n');
  put(root, 'projeler/billsieve/Kararlar.md', '# Kararlar\n\n## Veritabanı\n\nSQLite seçildi, çünkü kurulum yok.\nPostgres sonra düşünülecek.\n\n## Arayüz\n\nTailwind token dosyası tek.\n');
  put(root, 'projeler/billsieve/Gizli.md', '---\n{"visibility": "private"}\n---\nSQLite gizli not.\n');
  put(root, 'gozlemler/red.md', '---\nkind: inference\nvalidity: rejected\nrejected_reason: yanlış\nrejected_at: 2026-12-01\n---\nSQLite sevmez.\n');
  put(root, 'knowledge/eski-plan.md', '# Eski plan\n\nSQLite yerine dosya.\n');
  put(root, 'knowledge/yeni-plan.md', '---\n{"supersedes": ["knowledge/eski-plan.md"], "kind": "lesson"}\n---\n# Yeni plan\n\nSQLite ile indeks.\n');
  put(root, 'Ana/Arsiv/Last-Session-2026-11.md', 'SQLite arşiv.\n');
  put(root, 'Ana/Kurallar.esitleme-oncesi-2026-12-12.md', 'SQLite eski sürüm.\n');
}

test('folding, stemming and frontmatter', () => {
  assert.deepEqual(V.terms('Kurallarını kararlar İŞLER çalışır'), ['kural', 'karar', 'isler', 'calisir']);
  assert.deepEqual(V.parseNote('---\n{"kind": "task", "revision": 2}\n---\n# T\n').meta, { kind: 'task', revision: 2 });
  assert.deepEqual(V.parseYaml('a: 1\ntags:\n  - x\n  - "y z"\nempty:\nc: [p, q]  # yorum'), { a: 1, tags: ['x', 'y z'], empty: null, c: ['p', 'q'] });
  const secs = V.sections('---\ntitle: x\n---\nönsöz\n## A\nbir\n```\n# kod\n```\n## B\niki\n', 'Başlık');
  assert.deepEqual(secs.map(s => [s.heading, s.line]), [['Başlık', 4], ['A', 5], ['B', 10]]);
  assert.equal(secs[1].lines.length, 4, 'a heading inside a code fence is not a section');
});

test('secret filter', () => {
  assert.equal(V.findSecret('parola: hunter2secret'), 'password or token value');
  assert.equal(V.findSecret('ghp_' + 'a'.repeat(36)), 'GitHub token');
  assert.equal(V.findSecret('Parolayı Kerem girer, biz yazmayız.'), null);
});

for (const store of ['sqlite', 'memory']) test(`search (${store}): sections, lines, hidden notes, skipped files`, async () => {
  const root = tmp(), state = tmp();
  try {
    fixture(root);
    const v = V.open({ root, stateDir: state, store });
    assert.equal(v.store, store);
    const hits = v.search('sqlite kurulum');
    assert.equal(hits[0].path, 'projeler/billsieve/Kararlar.md');
    assert.equal(hits[0].heading, 'Veritabanı');
    assert.equal(hits[0].project, 'billsieve');
    assert.deepEqual(hits[0].lines, ['L5: SQLite seçildi, çünkü kurulum yok.']);
    const paths = v.search('sqlite', { limit: 25 }).map(h => h.path);
    for (const gone of ['projeler/billsieve/Gizli.md', 'gozlemler/red.md', 'knowledge/eski-plan.md', 'Ana/Arsiv/Last-Session-2026-11.md', 'Ana/Kurallar.esitleme-oncesi-2026-12-12.md']) assert.ok(!paths.includes(gone), gone);
    assert.ok(paths.includes('knowledge/yeni-plan.md'));
    assert.deepEqual(v.search('sqlite', { project: 'billsieve' }).map(h => h.path), ['projeler/billsieve/Kararlar.md']);
    assert.deepEqual(v.search('indeks', { kind: 'lesson' }).map(h => h.path), ['knowledge/yeni-plan.md']);
    // edits are picked up on the next search
    fs.writeFileSync(path.join(root, 'projeler', 'billsieve', 'Kararlar.md'), '# Kararlar\n\nPostgres seçildi.\n');
    v.sync({ force: true });
    assert.equal(v.search('kurulum').length, 0);
    fs.rmSync(path.join(root, 'knowledge', 'yeni-plan.md'));
    v.sync({ force: true });
    assert.ok(!v.search('indeks').some(h => h.path === 'knowledge/yeni-plan.md'), 'deleted note leaves the index');
    v.close();
  } finally { fs.rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); fs.rmSync(state, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

test('a project folder linked into the vault (junction) is indexed and written through', async () => {
  const root = tmp(), state = tmp(), repo = tmp();
  try {
    put(repo, 'beyin/Kurallar.md', '# Kurallar\n\nDepo içindeki beyin dosyası.\n');
    fs.mkdirSync(path.join(root, 'projeler'), { recursive: true });
    fs.symlinkSync(path.join(repo, 'beyin'), path.join(root, 'projeler', 'voxpeal'), 'junction');
    const v = V.open({ root, stateDir: state });
    const [hit] = v.search('depo beyin');
    assert.equal(hit.path, 'projeler/voxpeal/Kurallar.md'); assert.equal(hit.project, 'voxpeal');
    const r = v.read('projeler/voxpeal/Kurallar.md');
    await v.edit({ path: r.path, expected_sha256: r.sha256, edits: [{ old: 'Depo içindeki', new: 'Repo içindeki' }] });
    assert.match(fs.readFileSync(path.join(repo, 'beyin', 'Kurallar.md'), 'utf8'), /Repo içindeki/);
    v.close();
  } finally { for (const d of [root, state, repo]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

test('note edits: SHA check, unique anchors, CRLF kept, create never overwrites, secrets refused', async () => {
  const root = tmp(), state = tmp();
  try {
    put(root, 'Ana/Threads.md', '# Threads\r\n\r\n## Aktif\r\n\r\n### Ortak beyin\r\n**Durum:** tasarım\r\n**Durum:** eski\r\n');
    const v = V.open({ root, stateDir: state });
    const r = v.read('Ana/Threads.md');
    await assert.rejects(v.edit({ path: 'Ana/Threads.md', expected_sha256: 'x', edits: [{ old: 'tasarım', new: 'kod' }] }), /changed since you read it/);
    await assert.rejects(v.edit({ path: 'Ana/Threads.md', expected_sha256: r.sha256, edits: [{ old: '**Durum:**', new: 'x' }] }), /occurs 2 times/);
    await assert.rejects(v.edit({ path: 'Ana/Threads.md', expected_sha256: r.sha256, edits: [{ old: 'yok', new: 'x' }] }), /not found/);
    const w = await v.edit({ path: 'Ana/Threads.md', expected_sha256: r.sha256, edits: [{ old: '### Ortak beyin\n**Durum:** tasarım', new: '### Ortak beyin\n**Durum:** kod yazılıyor' }] });
    assert.equal(w.status, 'written');
    assert.match(fs.readFileSync(path.join(root, 'Ana', 'Threads.md'), 'utf8'), /### Ortak beyin\r\n\*\*Durum:\*\* kod yazılıyor\r\n/);
    assert.equal((await v.edit({ path: 'Ana/Threads.md', expected_sha256: w.sha256, edits: [{ old: 'eski', new: 'eski' }] })).status, 'unchanged');
    assert.equal(fs.readdirSync(path.join(v.state, 'backups')).length, 1, 'old bytes backed up');
    await assert.rejects(v.create('Ana/Threads.md', { content: 'x' }), /already exists/);
    await assert.rejects(v.create('../disari.md', { content: 'x' }), /outside the vault/);
    await assert.rejects(v.create('notes/a.md', { content: 'api_key = abcdef123456' }), /Refused/);
    const c = await v.create('notes/a.md', { meta: { kind: 'fact' }, body: '# A\n' });
    assert.equal(c.status, 'created');
    assert.deepEqual(V.parseNote(v.read('notes/a.md').content).meta, { kind: 'fact' });
    const off = V.open({ root, stateDir: state, secretFilter: false });
    assert.equal((await off.create('notes/b.md', { content: 'api_key = abcdef123456' })).status, 'created');
    v.close(); off.close();
  } finally { fs.rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); fs.rmSync(state, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

test('entities as notes: graph tools write hafiza/<name>.md; deleting archives the note', async () => {
  const root = tmp(), state = tmp();
  try {
    const v = V.open({ root, stateDir: state });
    const g = v.graph('projeler/demo');
    assert.deepEqual(await g.createEntities([{ name: 'build-system', entityType: 'decision', summary: 'pnpm, not npm', observations: ['Use pnpm', 'npm broke the lockfile'] }, { name: 'deploy', entityType: 'convention', observations: ['Tags release'] }]), ['build-system', 'deploy']);
    await g.createRelations([{ from: 'build-system', to: 'deploy', relationType: 'feeds' }]);
    await g.addObservations([{ entityName: 'deploy', contents: ['Only from main'] }]);
    const file = path.join(root, 'projeler', 'demo', 'hafiza', 'build-system.md');
    const text = fs.readFileSync(file, 'utf8');
    assert.match(text, /"kind": "decision"/); assert.match(text, /- Use pnpm/); assert.match(text, /## İlişkiler\n\n- feeds \[\[deploy\]\]/);
    // a human edit in Obsidian is kept when another entity changes
    fs.writeFileSync(file, text.replace('# build-system\n\n', '# build-system\n\nKerem bunu elle yazdı.\n\n'));
    const before = fs.readFileSync(file, 'utf8');
    await g.addObservations([{ entityName: 'deploy', contents: ['CI checks first'] }]);
    assert.equal(fs.readFileSync(file, 'utf8'), before, 'untouched entity note is not rewritten');
    const graph = await g.readGraph();
    assert.deepEqual(graph.entities.find(e => e.name === 'build-system').observations, ['Use pnpm', 'npm broke the lockfile']);
    assert.equal(graph.entities.find(e => e.name === 'build-system').summary, 'pnpm, not npm');
    assert.deepEqual(graph.relations, [{ from: 'build-system', relationType: 'feeds', to: 'deploy' }]);
    await g.updateEntity('build-system', { pinned: true });
    assert.match(fs.readFileSync(file, 'utf8'), /Kerem bunu elle yazdı\./);
    await assert.rejects(g.addObservations([{ entityName: 'deploy', contents: ['token: abcdefghijkl'] }]), /Refused/);
    await g.deleteEntities(['deploy']);
    assert.ok(!fs.existsSync(path.join(root, 'projeler', 'demo', 'hafiza', 'deploy.md')));
    assert.equal(fs.readdirSync(path.join(root, 'Arsiv', 'silinen')).length, 1, 'deleted entity moved to the archive');
    assert.equal((await g.readGraph()).relations.length, 0);
    v.close();
  } finally { fs.rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); fs.rmSync(state, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});
