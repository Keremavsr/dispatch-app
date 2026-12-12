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
    v.sync({});
    assert.equal(v.search('kurulum').length, 0);
    fs.rmSync(path.join(root, 'knowledge', 'yeni-plan.md'));
    v.sync({});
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
    fs.writeFileSync(path.join(root, V.LINKS_FILE), JSON.stringify({ links: { 'projeler/voxpeal': path.join(repo, 'beyin') } }));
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
    await assert.rejects(v.create('../disari.md', { content: 'x' }), /not a vault path/);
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

test('the vault boundary is the real target: untrusted links and bad paths are refused without side effects', async () => {
  const root = tmp(), state = tmp(), outside = tmp(), repo = tmp();
  try {
    put(outside, 'Gizli.md', '# Gizli\n\nDışarıdaki dosya kasaya girmemeli.\n');
    put(repo, 'Core.md', '# Repo\n\nYetkili depo notu.\n');
    put(root, 'Ana/Core.md', '# Core\n\nKasa notu.\n');
    fs.mkdirSync(path.join(root, 'projeler'), { recursive: true });
    fs.symlinkSync(outside, path.join(root, 'projeler', 'kotu'), 'junction');
    fs.symlinkSync(repo, path.join(root, 'projeler', 'iyi'), 'junction');
    fs.writeFileSync(path.join(root, V.LINKS_FILE), JSON.stringify({ links: { 'projeler/iyi': repo } }));
    const v = V.open({ root, stateDir: state });
    assert.deepEqual(v.search('dosya kasaya'), [], 'an untrusted link is not indexed');
    assert.equal(v.search('yetkili depo')[0].path, 'projeler/iyi/Core.md', 'the trusted link is');
    assert.throws(() => v.read('projeler/kotu/Gizli.md'), /does not trust/);
    await assert.rejects(v.create('projeler/kotu/Yeni.md', { content: '# x' }), /does not trust/);
    await assert.rejects(v.edit({ path: 'projeler/kotu/Gizli.md', expected_sha256: null, content: '# x' }), /does not trust/);
    await assert.rejects(v.create('projeler/kotu/alt/Yeni.md', { content: '# x' }), /does not trust/);
    const before = fs.readdirSync(outside).sort();
    for (const bad of ['', '../x.md', 'a/../../x.md', 'C:/x.md', 'c:\\x.md', '/x.md', '\\\\srv\\x.md', 'a\0b.md']) await assert.rejects(v.create(bad, { content: '# x' }), /not a vault path|must end in .md/, JSON.stringify(bad));
    await assert.rejects(v.edit({ path: 'Ana/notlar.txt', expected_sha256: null, content: 'x' }), /must end in .md/);
    assert.deepEqual(fs.readdirSync(outside).sort(), before, 'nothing written outside');
    assert.deepEqual(fs.readdirSync(root).sort(), ['.dispatch-vault.json', 'Ana', 'projeler']);
    // a trusted entry stops counting when the link is re-pointed elsewhere
    fs.writeFileSync(path.join(root, V.LINKS_FILE), JSON.stringify({ links: { 'projeler/iyi': outside } }));
    assert.throws(() => v.read('projeler/iyi/Core.md'), /does not trust/);
    v.close();
  } finally { for (const d of [root, state, outside, repo]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

test('entity notes: names that map to the same file name never overwrite each other', async () => {
  const root = tmp(), state = tmp();
  try {
    put(root, 'projeler/demo/hafiza/a-b.md', '---\n{"name":"başka"}\n---\n# başka\n\n- önceden vardı\n');
    const v = V.open({ root, stateDir: state });
    const g = v.graph('projeler/demo');
    await g.createEntities([{ name: 'A/B', entityType: 'note', observations: ['bir'] }, { name: 'A-B', entityType: 'note', observations: ['iki'] }, { name: 'a-b', entityType: 'note', observations: ['üç'] }]);
    const back = (await g.readGraph()).entities.map(e => [e.name, e.observations.join()]).sort();
    assert.deepEqual(back, [['A-B', 'iki'], ['A/B', 'bir'], ['a-b', 'üç'], ['başka', 'önceden vardı']]);
    assert.equal(fs.readdirSync(path.join(root, 'projeler', 'demo', 'hafiza')).length, 4);
    v.close();
  } finally { for (const d of [root, state]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

test('one lock for graph and note writes, shared by every state folder; nothing is lost in a race', async () => {
  const root = tmp(), s1 = tmp(), s2 = tmp();
  try {
    const v = V.open({ root, stateDir: s1 }), w = V.open({ root, stateDir: s2 });
    assert.equal(v.lockFile, w.lockFile);
    const g = v.graph('projeler/demo');
    await g.createEntities([{ name: 'kasa', entityType: 'note', observations: ['ilk'] }]);
    const rel = 'projeler/demo/hafiza/kasa.md';
    for (let round = 0; round < 5; round++) {
      const r = w.read(rel);
      const [a, b] = await Promise.allSettled([
        g.addObservations([{ entityName: 'kasa', contents: [`grafik ${round}`] }]),
        w.edit({ path: rel, expected_sha256: r.sha256, content: r.content.replace(/\n$/, `\n- elle ${round}\n`) }),
      ]);
      assert.equal(a.status, 'fulfilled', String(a.reason));
      const text = fs.readFileSync(path.join(root, rel), 'utf8');
      assert.match(text, new RegExp(`grafik ${round}`));
      if (b.status === 'fulfilled') assert.match(text, new RegExp(`elle ${round}`), 'an accepted edit survives the graph write');
      else assert.match(String(b.reason), /Conflict/);
    }
    // an entity note changed by hand behind the graph's back is a conflict, not overwritten
    const g2 = w.graph('projeler/demo');
    const orig = g2.load.bind(g2);
    g2.load = async () => { const out = await orig(); fs.appendFileSync(path.join(root, rel), '- Obsidian\n'); return out; };
    await assert.rejects(g2.addObservations([{ entityName: 'kasa', contents: ['geç'] }]), /changed on disk/);
    assert.match(fs.readFileSync(path.join(root, rel), 'utf8'), /- Obsidian/);
    v.close(); w.close();
  } finally { for (const d of [root, s1, s2]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

for (const store of ['sqlite', 'memory']) test(`search filters before ranking (${store}): a big project never hides the asked one`, () => {
  const root = tmp(), state = tmp();
  try {
    for (let i = 0; i < 410; i++) put(root, `projeler/buyuk/n${i}.md`, `# Not ${i}\n\nkasa kasa kasa kasa anahtar\n`);
    put(root, 'projeler/kucuk/Tek.md', '# Tek\n\nUzun bir metnin içinde bir kez kasa geçiyor ve başka pek çok sözcük var burada.\n');
    put(root, 'projeler/kucuk/Gizli.md', '---\nvisibility: private\n---\n# Gizli\n\nkasa\n');
    const v = V.open({ root, stateDir: state, store });
    assert.deepEqual(v.search('kasa', { project: 'kucuk' }).map(h => h.path), ['projeler/kucuk/Tek.md']);
    assert.deepEqual(v.search('kasa', { filter: n => n.project !== 'buyuk' }).map(h => h.path), ['projeler/kucuk/Tek.md']);
    assert.equal(v.search('kasa', { limit: 25 }).length, 25);
    v.close();
  } finally { for (const d of [root, state]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

test('index: an older scan never overwrites a newer one; with watch on, a quiet vault is not walked again', async () => {
  const root = tmp(), state = tmp();
  try {
    put(root, 'Ana/Core.md', '# Core\n\neski sürüm metni\n');
    const v = V.open({ root, stateDir: state });
    v.sync();
    put(root, 'Ana/Core.md', '# Core\n\nikinci sürüm metni burada\n');
    const stale = v.scan();                       // reads version 2
    put(root, 'Ana/Core.md', '# Core\n\nüçüncü sürüm, en yenisi\n');
    v.sync();                                     // stores version 3
    assert.equal(v.commit(stale), 0, 'the stale scan writes nothing');
    assert.equal(v.search('ikinci').length, 0); assert.equal(v.search('üçüncü').length, 1);
    v.close();
    const w = V.open({ root, stateDir: state, watch: true });
    w.sync(); const walks = w.stats.walks;
    w.search('core'); w.search('core');
    assert.equal(w.stats.walks, walks, 'no full walk while nothing changed');
    put(root, 'Ana/Yeni.md', '# Yeni\n\nizleyici bunu görmeli\n');
    let hits = [];
    for (let i = 0; i < 40 && !hits.length; i++) { await new Promise(r => setTimeout(r, 50)); hits = w.search('izleyici'); }
    assert.equal(hits[0]?.path, 'Ana/Yeni.md');
    assert.equal(w.stats.walks, walks, 'found through the watcher, not a walk');
    w.close();
  } finally { for (const d of [root, state]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});

// Review 2, K3: graph loads and writes, archiving and the incremental index go through the same real-path check.
test('every path the vault touches is checked on its real target: graph notes, archive, incremental index', async t => {
  const root = tmp(), state = tmp(), outside = tmp(), repo = tmp();
  try {
    put(outside, 'Dis.md', '---\n{"name":"dis"}\n---\n# dis\n\n- dışarıda\n');
    put(root, 'projeler/demo/hafiza/ic.md', '---\n{"name":"ic"}\n---\n# ic\n\n- içeride\n');
    // a whole hafiza folder that is an untrusted link: the graph neither reads nor writes there
    fs.mkdirSync(path.join(root, 'projeler', 'kotu'), { recursive: true });
    fs.symlinkSync(outside, path.join(root, 'projeler', 'kotu', 'hafiza'), 'junction');
    const v = V.open({ root, stateDir: state });
    await assert.rejects(v.graph('projeler/kotu').createEntities([{ name: 'yeni', entityType: 'note', observations: ['x'] }]), /does not trust/);
    assert.deepEqual(fs.readdirSync(outside), ['Dis.md'], 'nothing written outside');
    // a single entity file that links outside (needs file-symlink rights on Windows)
    let fileLink = true;
    try { fs.symlinkSync(path.join(outside, 'Dis.md'), path.join(root, 'projeler', 'demo', 'hafiza', 'dis.md'), 'file'); } catch { fileLink = false; }
    const g = v.graph('projeler/demo');
    const names = (await g.readGraph()).entities.map(e => e.name);
    assert.deepEqual(names, ['ic'], 'only the note inside the vault is loaded');
    if (!fileLink) t.diagnostic('file symlinks not allowed here; the single-file case was skipped');
    // archiving: an Arsiv folder that links outside is refused, the note stays where it was
    fs.symlinkSync(outside, path.join(root, 'Arsiv'), 'junction');
    await assert.rejects(g.deleteEntities(['ic']), /does not trust/);
    assert.ok(fs.existsSync(path.join(root, 'projeler', 'demo', 'hafiza', 'ic.md')));
    assert.deepEqual(fs.readdirSync(outside), ['Dis.md']);
    v.close();
    // the incremental index drops a known note once its link stops being trusted
    put(repo, 'Core.md', '# Repo\n\nizlenen depo notu\n');
    fs.symlinkSync(repo, path.join(root, 'projeler', 'iyi'), 'junction');
    fs.writeFileSync(path.join(root, V.LINKS_FILE), JSON.stringify({ links: { 'projeler/iyi': repo } }));
    const w = V.open({ root, stateDir: state, watch: true });
    assert.equal(w.search('izlenen depo')[0]?.path, 'projeler/iyi/Core.md');
    const walks = w.stats.walks;
    fs.writeFileSync(path.join(root, V.LINKS_FILE), JSON.stringify({ links: {} }));
    fs.appendFileSync(path.join(repo, 'Core.md'), 'izlenen satır eklendi\n');
    let hits = [1];
    for (let i = 0; i < 40 && hits.length; i++) { await new Promise(r => setTimeout(r, 50)); hits = w.search('izlenen depo'); }
    assert.deepEqual(hits, [], 'the note left the index');
    assert.equal(w.stats.walks, walks, 'through the incremental path, not a full walk');
    w.close();
  } finally { for (const d of [root, state, outside, repo]) fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 }); }
});
