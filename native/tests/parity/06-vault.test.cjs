// The vault: words, secrets, frontmatter, sections, index, search, edits, bounds, entity notes. Old core and new on copies of the same folder.
const { test, assert, fs, path, old, rust: raw, temp, files, put } = require('./common.cjs');
const V = old('vault.cjs');
const rust = async (f, ...a) => { const r = await raw(f, ...a); if (r.error !== undefined) throw new Error(r.error); return r.value; };
const same = (a, b, m) => { const j = x => JSON.parse(JSON.stringify(x ?? null)); assert.deepEqual(j(a), j(b), m); };
const wait = ms => new Promise(r => setTimeout(r, ms));
const say = e => String(e?.message || e);
const tried = async p => { try { return { ok: await p() }; } catch (e) { return { error: say(e) }; } };
const link = (to, at) => { fs.mkdirSync(path.dirname(at), { recursive: true }); fs.symlinkSync(to, at, 'junction'); };
function notes(root) {
  put(root, 'Ana/Core.md', '# Core\n\nKerem Türkçe yazar.\n'); put(root, 'Ana/Kurallar.md', '---\ntitle: Kurallar\ntype: memory\ntags: [kural]\n---\n# Kurallar\n\n- **kural:** Push yalnız Kerem isteyince. **neden:** depo onun.\n');
  put(root, 'projeler/billsieve/Kararlar.md', '# Kararlar\n\n## Veritabanı\n\nSQLite seçildi, çünkü kurulum yok.\nPostgres sonra düşünülecek.\n\n## Arayüz\n\nTailwind token dosyası tek.\n'); put(root, 'projeler/billsieve/Gizli.md', '---\n{"visibility": "private"}\n---\nSQLite gizli not.\n');
  put(root, 'gozlemler/red.md', '---\nkind: inference\nvalidity: rejected\n---\nSQLite sevmez.\n'); put(root, 'knowledge/eski-plan.md', '# Eski plan\n\nSQLite yerine dosya.\n'); put(root, 'knowledge/yeni-plan.md', '---\n{"supersedes": ["[[eski-plan.md]]"], "kind": "lesson", "id": 7}\n---\n# Yeni plan\n\nSQLite ile indeks.\n');
  put(root, 'knowledge/elden.md', '---\nstatus: Arşiv\n---\nSQLite elden.\n'); put(root, 'knowledge/crlf.md', '\ufeff---\r\nname: "Satır sonu"\r\nupdated: 2026-01-02\r\n---\r\n# Baska\r\n\r\nİndeks SQLite ile kuruldu.\r\n'); put(root, 'Ana/Arsiv/eski.md', 'SQLite arşiv.\n'); put(root, 'Ana/Kurallar.esitleme-oncesi-2026.md', 'SQLite eski sürüm.\n'); put(root, '.gizli/x.md', 'SQLite\n'); put(root, 'a.txt', 'SQLite');
}
// The same notes twice, one for each side.
const two = make => { const r = {}; for (const s of ['js', 'rs']) { r[s] = temp(); r[s + 'State'] = temp(); make?.(r[s]); } r.v = V.openVault({ root: r.js, stateDir: r.jsState }); r.ask = (f, ...a) => rust('vault.' + f, r.rs, r.rsState, {}, ...a); return r; };

test('words, secrets, frontmatter, sections', async () => {
  for (const t of ['Kurallarını kararlar İŞLER çalışır', 've ile bir the kitaplardan evlerinden 2026da a1b2c3lar', 'Éclair naïve Straße ÇĞÖŞÜ iI ıİ', '', 'x', 'masalar masa masada', '日本語 test_ali veri-tabanı', 'ÀÉÎ ẞ Ω'])
    same(await rust('vault.terms', t), V.terms(t), t);
  const secrets = ['parola: hunter2secret', 'ghp_' + 'a'.repeat(36), 'Parolayı Kerem girer, biz yazmayız.', 'sk-ant-' + 'b'.repeat(30), '-----BEGIN RSA PRIVATE KEY-----', 'xoxb-1234567890ab', 'AKIA' + 'A'.repeat(16), 'AIza' + 'x'.repeat(35) + ' son', 'Bearer ' + 'q'.repeat(25), 'eyJ' + 'a'.repeat(12) + '.eyJ' + 'b'.repeat(12) + '.' + 'c'.repeat(12), 'api_key = "abcdef123"', 'API-KEY=abc', 'token: abcdefghijkl ve password=qwerty123', 'tokens: abcdefghijkl', 'şifre', '{"new":"secret: abcdefg"}'];
  for (const t of secrets) { same(await rust('vault.findSecret', t), V.findSecret(t), t); same(await rust('vault.secretCount', t), V.secretCount(t), t); same(await rust('vault.maskSecrets', t), V.maskSecrets(t), t); }
  assert.equal(await rust('vault.findSecret', 'şifre: gizli12345'), 'password or token value', 'the old one missed this: \\b does not know ş');
  for (const t of ['a: 1\ntags:\n  - x\n  - "y z"\nempty:\nc: [p, q]  # yorum', "t: 'it''s'\nn: -2.50\nb: false\n# x\nurl: https://a.b/c#d\nbad line\nx y: z", 'a:\r\n- 1\r\n- true\r\nb: "q\\"w"\r\nc: []\nd: "açık', 'k: 007\nj: 1.0\nuzun: 12345678901234567890']) same(await rust('vault.parseYaml', t), V.parseYaml(t), t);
  for (const t of ['---\n{"kind": "task", "revision": 2}\n---\n# T\n', '---\n{bozuk\n---\ngövde', '---\n[1]\n---\nx', '\ufeff---\r\na: b\r\n---\r\nx\r\ny', '---\na: b\n---', '---\nkapanmadı\n', 'düz', '---\na: b\n---   \n\nx']) same(await rust('vault.parseNote', t), V.parseNote(t), t);
  for (const t of ['---\ntitle: x\n---\nönsöz\n## A\nbir\n```\n# kod\n```\n## B\niki\n', '# Tek #\r\n\r\n  girinti  \r\n~~~\r\n# x\r\n~~~\r\n####### yedi\r\n#yok\r\n## Son ##', '', '# boş\n# dolu\nx']) same(await rust('vault.sections', t, 'Başlık'), V.sections(t, 'Başlık'), t);
  for (const m of [{}, { visibility: 'Private' }, { trust: 'UNTRUSTED' }, { kind: 'untrusted' }, { trust: 'ok', kind: 'untrusted' }, { validity: 'rejected' }, { status: 'Arşiv' }, { status: 'open' }, { status: null }]) same(await rust('vault.hiddenMeta', m), V.hiddenMeta(m), JSON.stringify(m));
});

test('search, notes, projects: the same answers, and an index the other side can go on with', async () => {
  const r = two(notes); await wait(2100);
  const both = async (q, o = {}) => { const a = r.v.search(q, o.not ? { ...o, filter: n => n.project !== o.not } : o), b = await r.ask('search', q, o); same(b, a, q); return a; };
  assert.equal((await both('sqlite kurulum'))[0].heading, 'Veritabanı');
  for (const [q, o] of [['sqlite', { limit: 25 }], ['sqlite', { project: 'BillSieve' }], ['indeks', { kind: 'lesson' }], ['yok böyle', {}], ['', {}], ['sqlite', { limit: 1 }], ['kurallar kerem push', {}], ['sqlite', { not: 'billsieve' }], ['"tırnak" OR NEAR(sqlite)', {}]]) await both(q, o);
  const byPath = l => [...l].sort((a, b) => (a.path < b.path ? -1 : 1)); same(byPath(await r.ask('notes')), byPath(r.v.notes())); same(await r.ask('projects'), r.v.projects()); for (const n of ['a/b:c ', 'düz']) same(await r.ask('projectDir', n), r.v.projectDir(n));
  same(path.basename(await r.ask('state')).length, path.basename(r.v.state).length);
  // Both on one folder and one state: nothing is read again, so the signatures are written the same way.
  const st = await rust('vault.state', r.js, r.jsState, {}); assert.equal(st, r.v.state); r.v.sync(); assert.equal(await rust('vault.sync', r.js, r.jsState, {}), 0, 'the old index serves the new core');
  fs.writeFileSync(path.join(r.js, 'knowledge/yeni-plan.md'), '# Yeni\n\nbambaşka sözler\n'); fs.rmSync(path.join(r.js, 'Ana/Core.md')); await wait(2100);
  assert.equal(await rust('vault.sync', r.js, r.jsState, {}), 2); const reads = r.v.stats.reads; assert.equal(r.v.sync().changed, 0); assert.equal(r.v.stats.reads, reads, 'and the new one the old core'); assert.equal(r.v.search('bambaşka').length, 1);
  await r.ask('close'); r.v.close();
});

test('edits: SHA, single anchors, CRLF, no overwriting, secrets, backups, archive', async () => {
  const r = two(d => { put(d, 'Ana/Threads.md', '# Threads\r\n\r\n### Ortak beyin\r\n**Durum:** tasarım\r\n**Durum:** eski\r\n'); put(d, 'Ana/sir.md', 'token: eskideneberi\nbaşka\n'); });
  const sha = {}; const both = async (f, rel, ...a) => {
    const js = await tried(() => f === 'read' ? r.v.read(rel) : f === 'create' ? r.v.create(rel, { content: a[0] }) : r.v.edit({ path: rel, expected_sha256: a[0], edits: a[1], content: a[2] }));
    const rs = await tried(() => r.ask(f, rel, ...a.map(x => x ?? null))); same(rs, js, `${f} ${rel} ${JSON.stringify(a)}`); sha[rel] = js.ok?.sha256; return js; };
  const T = 'Ana/Threads.md'; await both('read', T); const s = sha[T];
  await both('edit', T, 'x', [{ old: 'tasarım', new: 'kod' }]); await both('edit', T, s, [{ old: '**Durum:**', new: 'x' }]); await both('edit', T, s, [{ old: 'yok', new: 'x' }]); await both('edit', T, s, []); await both('edit', T, s, [{ new: 'x' }]); await both('edit', T, null, null, 'tamamı');
  assert.equal((await both('edit', T, s, [{ old: '### Ortak beyin\n**Durum:** tasarım', new: '### Ortak beyin\n**Durum:** $& kod' }])).ok.status, 'written');
  assert.equal((await both('edit', T, sha[T], [{ old: 'eski', new: 'eski' }])).ok.status, 'unchanged'); await both('edit', T, sha[T], [{ old: 'eski', new: 'token: abcdefghijk' }]);
  await both('read', 'Ana/sir.md'); assert.equal((await both('edit', 'Ana/sir.md', sha['Ana/sir.md'], [{ old: 'başka', new: 'yeni' }])).ok.status, 'written', 'an old secret does not block other edits');
  await both('create', T, 'x'); await both('create', 'notes/a.md', 'api_key = abcdef123456'); await both('create', 'notes/a.md', '# A\n'); await both('edit', 'notes/b.md', null, null, '# B\n'); await both('edit', 'notes/c.md', 'abc', null, 'x'); await both('edit', 'notes/c.md', null, [{ old: 'a', new: 'b' }]); await both('read', 'notes/yok.md');
  for (const bad of ['', ' ', '../x.md', 'a/../../x.md', 'C:/x.md', 'c:\\x.md', '/x.md', '\\\\srv\\x.md', 'a\0b.md', 'Ana/notlar.txt', './Ana/./yeni.md', 'Ana\\ters.md']) await both('create', bad, '# x');
  const seen = d => Object.fromEntries(Object.entries(files(d)).filter(([k]) => !k.includes('.lock') && !k.startsWith('.dispatch'))); same(seen(r.rs), seen(r.js)); assert.deepEqual([fs.readdirSync(path.join(await r.ask('state'), 'backups')).length, fs.readdirSync(path.join(r.v.state, 'backups')).length], [2, 2]);
  r.v.retire('notes/a.md'); await r.ask('retire', 'notes/a.md'); same(seen(r.rs), seen(r.js)); await r.ask('close'); r.v.close();
  assert.equal((await rust('vault.create', r.rs, r.rsState, { off: true }, 'notes/s.md', 'api_key = abcdef123456')).status, 'created');
});

test('bounds: only trusted links, nothing written outside', async () => {
  const out = temp(), repo = temp(); put(out, 'Gizli.md', '# Gizli\n\nDışarıdaki dosya kasaya girmemeli.\n'); put(repo, 'Core.md', '# Repo\n\nYetkili depo notu.\n');
  const r = two(d => { put(d, 'Ana/Core.md', '# Core\n\nKasa notu.\n'); link(out, path.join(d, 'projeler/kotu')); link(out, path.join(d, 'projeler/kotu2/hafiza')); link(repo, path.join(d, 'projeler/iyi')); link(path.join(d, 'Ana'), path.join(d, 'projeler/dongu')); put(d, V.LINKS_FILE, JSON.stringify({ links: { 'projeler/iyi': repo } })); });
  for (const q of ['dosya kasaya', 'yetkili depo', 'kasa notu']) { const a = r.v.search(q), b = await r.ask('search', q); same(b, a, q); } assert.equal(r.v.search('yetkili depo')[0].path, 'projeler/iyi/Core.md');
  for (const p of ['projeler/kotu/Gizli.md', 'projeler/kotu/alt/Yeni.md', 'projeler/iyi/Core.md']) { same(await tried(() => r.ask('read', p)), await tried(() => r.v.read(p)), p); same(await tried(() => r.ask('create', p, 'x')), await tried(() => r.v.create(p, { content: 'x' })), p); }
  same(await tried(() => r.ask('graph', 'projeler/kotu2', 'createEntities', [{ name: 'y', entityType: 'note', observations: ['x'] }])), await tried(() => r.v.graph('projeler/kotu2').createEntities([{ name: 'y', entityType: 'note', observations: ['x'] }])));
  assert.deepEqual(fs.readdirSync(out), ['Gizli.md']);
  // An archive folder that leads outside is refused; the note stays.
  for (const d of [r.js, r.rs]) { put(d, 'projeler/demo/hafiza/ic.md', '---\n{"name":"ic"}\n---\n# ic\n\n- içeride\n'); link(out, path.join(d, 'Arsiv')); } assert.match((await tried(() => r.ask('graph', 'projeler/demo', 'deleteEntities', ['ic']))).error, /does not trust/); assert.ok(fs.existsSync(path.join(r.rs, 'projeler/demo/hafiza/ic.md'))); assert.deepEqual(fs.readdirSync(out), ['Gizli.md']);
  // A link that was pointed elsewhere stops counting.
  for (const d of [r.js, r.rs]) put(d, V.LINKS_FILE, JSON.stringify({ links: { 'projeler/iyi': out } })); same(await tried(() => r.ask('read', 'projeler/iyi/Core.md')), await tried(() => r.v.read('projeler/iyi/Core.md'))); await r.ask('close'); r.v.close();
});

const noDate = d => Object.fromEntries(Object.entries(files(d)).filter(([k]) => !k.startsWith('.dispatch')).map(([k, v]) => [k, String(v).replace(/"updated_at": "[^"]*"/g, '"updated_at": "?"')]));
test('entities as notes: the same files on both sides', async () => {
  for (const t of ['---\n{"name":"x","kind":"decision","pinned":true,"ek":[1]}\n---\n# x\n\nelle yazı\n\n- bir\n* iki\n\n## İlişkiler\n\n- uses [[y]]\n- bozuk\n- knows [[z|Z adı]]\n\n## Notlar\n\n- burada kalır\n', '# Ad\n- a', 'başsız\n', '---\nname: 5\nentityType: t\nupdated: x\nsummary: öz\n---\n- b  \n## relations\n- r [[q]]'])
    { const a = V.parseEntity(t, 'taban'), b = await rust('vault.entity', t, 'taban'); const f = s => s.replace(/"updated_at": "[^"]*"/, ''); same({ entity: b.entity, extra: b.extra, relations: b.relations }, a, t); same(f(b.again), f(V.renderEntity(a.entity, a.extra, a.relations)), t); }
  const r = two(d => put(d, 'projeler/demo/hafiza/a-b.md', '---\n{"name":"başka"}\n---\n# başka\n\nelle yazdım\n\n- önceden vardı\n\n## Ek\n\nkalsın\n')); const g = r.v.graph('projeler/demo');
  const both = async (f, ...a) => { const js = await tried(() => g[f](...a)), rs = await tried(() => r.ask('graph', 'projeler/demo', f, ...a)); const clean = x => JSON.parse(JSON.stringify(x ?? null).replace(/\d{4}-\d\d-\d\dT[\d:.]+Z/g, '?')); same(clean(rs), clean(js), `${f} ${JSON.stringify(a)}`); same(noDate(r.rs), noDate(r.js), f); return js; };
  await both('createEntities', [{ name: 'A/B', entityType: 'note', observations: ['bir'] }, { name: 'A-B', entityType: 'decision', summary: 'öz', observations: ['iki', 'üç'] }, { name: 'a-b', entityType: 'note', observations: [] }, { name: 'nokta. ', entityType: 'n', observations: ['x'] }]);
  await both('createRelations', [{ from: 'A/B', to: 'başka', relationType: 'feeds' }, { from: 'başka', to: 'a-b', relationType: 'uses' }]); await both('addObservations', [{ entityName: 'başka', contents: ['yeni', 'önceden vardı'] }]); await both('addObservations', [{ entityName: 'yok', contents: ['x'] }]);
  await both('updateEntity', 'A-B', { pinned: true, summary: 'yeni öz' }); await both('addObservations', [{ entityName: 'A-B', contents: ['token: abcdefghijkl'] }]); await both('deleteObservations', [{ entityName: 'A-B', observations: ['iki'] }]); await both('deleteRelations', [{ from: 'A/B', to: 'başka', relationType: 'feeds' }]); await both('deleteEntities', ['a-b', 'yok']); await both('readGraph');
  await r.ask('close'); r.v.close();
});

test('both cores on one vault: one lock, nothing lost', async () => {
  const root = temp(), s1 = temp(), s2 = temp(); const v = V.openVault({ root, stateDir: s1 }), g = v.graph('p'); await g.createEntities([{ name: 'kasa', entityType: 'note', observations: ['ilk'] }]);
  const all = []; for (let i = 0; i < 12; i++) all.push(g.addObservations([{ entityName: 'kasa', contents: [`js ${i}`] }]), rust('vault.graph', root, s2, {}, 'p', 'addObservations', [{ entityName: 'kasa', contents: [`rs ${i}`] }])); await Promise.all(all);
  const l = (await g.readGraph()).entities[0].observations; assert.equal(l.length, 25); assert.equal(new Set(l).size, 25); await rust('vault.close', root, s2, {}); v.close();
});

test('index: a late scan never wins, the watcher finds changes without a walk, filters come before ranking', async () => {
  const root = temp(), st = temp(), ask = (f, ...a) => rust('vault.' + f, root, st, {}, ...a); put(root, 'Ana/Core.md', '# Core\n\neski sürüm metni\n'); await ask('sync'); put(root, 'Ana/Core.md', '# Core\n\nikinci sürüm metni burada\n');
  assert.equal(await ask('stale', path.join(root, 'Ana/Core.md'), '# Core\n\nüçüncü sürüm, en yenisi\n'), 0); assert.equal((await ask('search', 'ikinci')).length, 0); assert.equal((await ask('search', 'üçüncü')).length, 1);
  const repo = temp(); put(repo, 'Core.md', '# Repo\n\nizlenen depo notu\n'); link(repo, path.join(root, 'projeler/iyi')); put(root, V.LINKS_FILE, JSON.stringify({ links: { 'projeler/iyi': repo } }));
  const w = (f, ...a) => rust('vault.' + f, root, st, { watch: true }, ...a); const until = async (q, ok) => { for (let i = 0; i < 60; i++) { const h = await w('search', q); if (ok(h)) return h; await wait(50); } assert.fail('never: ' + q); };
  assert.equal((await w('search', 'izlenen depo'))[0].path, 'projeler/iyi/Core.md'); const walks = await w('walks'); await w('search', 'core'); put(root, 'Ana/Yeni.md', '# Yeni\n\nizleyici bunu görmeli\n'); await until('izleyici', h => h[0]?.path === 'Ana/Yeni.md');
  put(root, 'tasinan/alt/n.md', 'taşınacak söz\n'); await until('taşınacak', h => h.length === 1); fs.renameSync(path.join(root, 'tasinan'), path.join(root, 'varilan')); await until('taşınacak', h => h.length === 1 && h[0].path.startsWith('varilan/')); fs.rmSync(path.join(root, 'varilan'), { recursive: true }); await until('taşınacak', h => !h.length);
  put(root, V.LINKS_FILE, JSON.stringify({ links: {} })); fs.appendFileSync(path.join(repo, 'Core.md'), 'izlenen satır eklendi\n'); await until('izlenen depo', h => !h.length); assert.equal(await w('walks'), walks);
  const big = two(d => { for (let i = 0; i < 410; i++) put(d, `projeler/buyuk/n${i}.md`, `# Not ${i}\n\nkasa kasa kasa kasa anahtar\n`); put(d, 'projeler/kucuk/Tek.md', '# Tek\n\nUzun bir metnin içinde bir kez kasa geçiyor ve başka pek çok sözcük var.\n'); });
  for (const o of [{ project: 'kucuk' }, { not: 'buyuk' }]) same((await big.ask('search', 'kasa', o)).map(h => h.path), ['projeler/kucuk/Tek.md']); assert.equal((await big.ask('search', 'kasa', { limit: 25 })).length, 25); await ask('close'); big.v.close();
});
