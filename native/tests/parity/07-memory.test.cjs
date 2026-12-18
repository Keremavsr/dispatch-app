// The memory service, the vault's opening text, its tools, quick capture and the boss's memory tool server: old core and new, each on
// its own copy of the same folders. Times, days and generated ids are put to one word before comparing.
const { test, assert, fs, path, old, rust: raw, temp, files, put, HOME } = require('./common.cjs');
const { spawn } = require('node:child_process');
const V = old('vault.cjs'), VC = old('vault-context.cjs'), VT = old('vault-tools.cjs'), CAP = old('vault-capture.cjs'), M = old('memory.cjs');
const rust = async (f, ...a) => { const r = await raw(f, ...a); if (r.error !== undefined) throw new Error(r.error); return r.value; };
const tried = async p => { try { return { ok: await p() }; } catch (e) { return { error: String(e?.message || e) }; } };
const sides = () => { const o = {}; for (const s of ['js', 'rs']) o[s] = { g: temp(), p: path.join(temp(), '.dispatch'), v: temp() }; return o; };
// One way of writing what differs by the moment or the side.
function tidy(x, o) {
  let t = JSON.stringify(x ?? null);
  for (const side of Object.values(o)) for (const [k, d] of Object.entries(side)) for (const form of [JSON.stringify(JSON.stringify(d).slice(1, -1)).slice(1, -1), JSON.stringify(d).slice(1, -1), d.replaceAll('\\', '/'), d, JSON.stringify(d.toLowerCase()).slice(1, -1), JSON.stringify(JSON.stringify(d.toLowerCase()).slice(1, -1)).slice(1, -1)]) t = t.replaceAll(form, '@' + k.toUpperCase());
  t = t.replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z/g, 'T').replace(/\d{4}-\d\d-\d\d/g, 'D').replace(/\d{4}-\d\d/g, 'M').replace(/\b\d\d:\d\d\b/g, 'H');
  t = t.replace(/\.[0-9a-z]+-[0-9a-z]+-[0-9a-f]{8}\.\d+\./g, '.C.').replace(/(\\?"id\\?":\s*\\?")[0-9a-z]{10,}/g, '$1I').replace(/[0-9a-f]{64}/g, 'S').replace(/-[0-9a-z]{4}(\.md|\\"|")/g, '-x$1').replace(/receipt:[0-9a-f]+:[0-9a-f]+/g, 'receipt:R').replace(/"(ms|tokens)":\d+/g, '"$1":0');
  return JSON.parse(t);
}
const eq = (a, b, o, m) => assert.deepEqual(tidy(a, o), tidy(b, o), m);
const seen = (d, o) => tidy(Object.fromEntries(Object.entries(files(d)).filter(([k]) => !/\.lock$|index\.sqlite|backups[\\/]|\.tmp$|^vault[\\/]/.test(k))), o);
function vaultNotes(v) {
  put(v, 'Ana/Core.md', '# Core\n\nKerem Türkçe yazar ve kısa cevap ister.\n'); put(v, 'Ana/Kurallar.md', '# Kurallar\n\n- Push yalnız istenince. **neden:** depo onun.\n- [kapsam: demo] Demo kuralı.\n- [kapsam: baska] Başka kural.\n  devamı\n- [scope: genel] Herkese.\n');
  put(v, 'Ana/Last-Session.md', '# Last-Session\n\n## 2026-12-01 10:00 · eski · aaaa1111\nEski kart.\n\n## Önceki\n- x\n'); put(v, 'Ana/Threads.md', '# Threads\n\n## Aktif\n\n### Ortak beyin\n2026-01-01 başladı\n\n### Yeni iş\nhenüz\n\n## Kapalı\n\n### Bitti\n'); put(v, 'Ana/Journal.md', '# J\n\n## 2026-11-02\nikinci\n\n## 2026-12-05 son\nüçüncü\n\n## 2026-12-05\naynı gün\n');
  put(v, 'projeler/demo/Core.md', '---\nvisibility: internal\n---\n# Demo\n\nDemo projesi SQLite kullanır.\n'); put(v, 'projeler/demo/Kurallar.md', '# K\n\n' + Array.from({ length: 60 }, (_, i) => `- Kural ${i} uzun bir cümle burada duruyor. **neden:** sebep ${i}`).join('\n') + '\n');
  put(v, 'projeler/demo/Threads.md', '---\nvisibility: private\n---\n# gizli\n'); put(v, 'knowledge/dersler/onbellek.md', '---\n{"kind":"lesson","summary":"Önbellek her açılışta temizlenmeli","project":"baska","updated":"2026-10-01"}\n---\n# Önbellek\n');
  put(v, 'knowledge/kaliplar/kurulum.md', '---\n{"kind":"","pinned":true}\n---\n# Kurulum\n\n- Tek komutla kurulum kalıbı.\n'); put(v, 'projeler/demo/knowledge-notu.md', '---\nkind: lesson\nsummary: kendi dersi\n---\n# Kendi\n');
  put(v, 'gorevler/eski-is.md', '---\n{"id":"eski-is","title":"Eski iş","kind":"task","revision":2,"status":"active","created_at":"2026-01-01T00:00:00.000Z","review_at":"2026-02-01"}\n---\n# Eski iş\n');
  put(v, 'notlar/a.md', '# A\n\nkasa anahtar kilit kapı pencere duvar çatı bahçe\n'); put(v, 'notlar/b.md', '# B\n\nkasa anahtar kilit kapı pencere duvar çatı bahçe havuz\n');
}

test('opening text pieces', async () => {
  const o = {};
  for (const t of ['- a\n  b\n- c\n\n1) d\n   e\nf', '* x\r\n  y', '']) eq(await rust('context.blocks', t), VC.blocks(t), o, t);
  const rules = '- a [kapsam: Demo]\n- b [scope: x, genel]\n- c [kapsam: ş]\n  alt\n- düz\ndüz satır'; for (const p of ['', 'demo', 'Ş', 'x']) eq(await rust('context.scoped', rules, p), VC.filterScoped(rules, p), o, p);
  for (const t of ['## Önceki\nx\n## 2026 · a\nkart\n## b', 'tek', 'üst\r\n## Previous\r\n## asıl\r\nmetin', 'önsöz\n## Önceki']) eq(await rust('context.card', t), VC.topCard(t), o, t);
  for (const t of ['## Aktif\nbir\n### alt\n## Kapalı\niki', 'yok', '# T\n## açık işler\nx\n##y\n## z', '## Open\nson']) eq(await rust('context.threads', t), VC.activeThreads(t), o, t);
  for (const t of ['## a\nx\n## 2026-01-02 b\n## c 2026-03-01\n## 2026-03-01 d', '## a\n## b', 'düz', 'önce\n## x']) eq(await rust('context.journal', t), VC.newestJournal(t), o, t);
  const long = Array.from({ length: 30 }, (_, i) => `- madde ${i} **neden:** çünkü ${i}\n  ek satır ğüş`).join('\n');
  for (const [n, k] of [[200, 'rules'], [900, 'rules'], [150, 'card'], [300, 'notes'], [10, 'core'], [5000, 'notes']]) eq(await rust('context.clip', long, n, 'C:\\a\\b.md', k), VC.clip(long, n, 'C:\\a\\b.md', k), o, `${n} ${k}`);
  for (const [l, b] of [[[[100, .4], [50, .15]], 1000], [[[1000, .4], [800, .15], [300, .08], [5000, .06]], 900], [[[7, .1]], 0]]) eq(await rust('context.allocate', l, b), VC.allocate(l.map(([n, w]) => ({ text: 'x'.repeat(n), w })), b), o);
});

test('opening text and vault tools on the same vault', async () => {
  const o = sides(); for (const s of Object.values(o)) vaultNotes(s.v);
  const jv = V.openVault({ root: o.js.v, stateDir: o.js.g }), ask = (f, ...a) => rust('vault.' + f, o.rs.v, o.rs.g, {}, ...a);
  for (const c of [{ project: 'demo' }, {}, { project: 'demo', budget: 300, shared: 30 }, { project: 'baska', budget: 50 }, { project: 'demo', shared: 0 }])
    eq(await ask('context', c), VC.build(jv, { project: c.project, budgetTokens: c.budget ?? 3000, sharedBudgetTokens: c.shared ?? 400, alreadyLoaded: new Set() }), o, JSON.stringify(c));
  const real = s => fs.realpathSync(path.join(s.v, 'Ana', 'Core.md')).toLowerCase();
  eq(await ask('context', { project: 'demo', loaded: [real(o.rs)] }), VC.build(jv, { project: 'demo', alreadyLoaded: new Set([real(o.js)]) }), o, 'loaded by CLAUDE.md');
  const ctx = { project: 'demo', session: 'sess1234' }, both = async (f, a, c = ctx) => { const js = await tried(() => VT[f](jv, a, c)), rs = await tried(() => ask('tool', f, a, c)); eq(rs, js, o, `${f} ${JSON.stringify(a).slice(0, 150)}`); eq(seen(o.rs.v, o), seen(o.js.v, o), o, 'files after ' + f); return js; };
  await both('noteCreate', { path: 'projeler/demo/Olgular.md', meta: { kind: 'fact' }, body: '# Olgular\n' }); await both('noteCreate', { path: 'x.md', content: 'düz' }); await both('noteCreate', { path: '', content: 'x' }); await both('noteCreate', { path: 'y.md' });
  await both('noteEdit', { path: 'x.md', expected_sha256: null, content: 'yeni' }); await both('noteEdit', { path: 'z.md', expected_sha256: null, content: 'yeni' });
  for (const a of [{ label: 'İlk iş', body: 'Bugün **Karar:** X' }, { label: 'ikinci · tur\nsatır', body: '  güncel kart  ' }, { label: 'g', body: 'genel', where: 'global' }, { label: '', body: 'x' }, { label: 'l', body: 'token: abcdefghijk' }, { label: 'p', body: 'x', session: 'başka-oturum!' }]) await both('sessionCard', a);
  await both('sessionCard', { label: 'x', body: 'y' }, { project: '', session: 's' }); await both('sessionCard', { label: 'büyük', body: 'z'.repeat(3100) }, { project: 'demo', session: 'big' });
  for (const a of [{ summary: 'Kasa testleri geçti', refs: ['projeler/demo/Core.md', 'projeler/demo/Core.md'], event_id: 'e1' }, { summary: 'Kasa testleri geçti', refs: ['projeler/demo/Core.md'], event_id: 'e1' }, { summary: 'başka', event_id: 'e1' }, { summary: 'x', refs: ['yok.md'] }, { summary: 'proje\nadı', project: 'a\nb' }, { summary: '  ' }]) await both('receipt', a);
  for (const a of [{}, { days: 0 }, { project: 'DEMO', limit: 1 }, { days: '3' }]) await both('recap', a);
  const made = await both('task', { action: 'create', title: 'Çatıyı onar!', status: 'active', due_at: '2026-12-30', body: ' ayrıntı ' }); await both('task', { action: 'create', title: 'x', status: 'yok' }); await both('task', { action: 'sil' });
  for (const a of [{ action: 'update', id: 'eski-is', expected_revision: 1, changes: {} }, { action: 'update', id: 'eski-is', expected_revision: 2, changes: { color: 1 } }, { action: 'update', id: 'eski-is', expected_revision: '2', changes: { status: 'kötü' } }, { action: 'update', id: 'eski-is', expected_revision: 2, changes: { status: 'done', next_action: 'yok' } }, { action: 'update', id: 'yok' }]) await both('task', a);
  for (const a of [{ title: 'Önbellek dersi', summary: 'satır\nsatır' }, { title: 'Kalıp', kind: 'pattern', summary: 'k', body: 'gövde', project: '' }, { title: 'x' }]) await both('learn', a);
  for (const a of [{ text: 'Kısa ister', quote: 'kısa yaz\nlütfen', type: 'reaction' }, { text: 'x', type: 'başka' }]) await both('observation', a);
  for (const a of [{}, { stale_days: 400 }, { inbox_days: 2 }]) await both('triage', a); for (const a of [{}, { threshold: 0.2, min_shared: 1 }, { threshold: 2, limit: 1 }]) await both('audit', a);
  await both('compact', { file: 'Last-Session' }); await both('compact', { file: 'Threads', where: 'global' }); await both('compact', { file: 'Last-Session', dry_run: false }, { ...ctx, expect: { 'projeler/demo/x.md': 'a' } });
  const pre = jv.read('projeler/demo/Last-Session.md').sha256; await both('compact', { file: 'Last-Session', dry_run: false }, { ...ctx, expect: { 'projeler/demo/Last-Session.md': 'yanlış' } }); await both('compact', { file: 'Last-Session', dry_run: false }, { ...ctx, expect: { 'projeler/demo/Last-Session.md': pre } }); await both('compact', { file: 'Last-Session', dry_run: false });
  assert.ok(made.ok.id); jv.close(); await ask('close');
});

test('quick capture, traces and the request inbox', async () => {
  const o = sides(); const jv = V.openVault({ root: o.js.v, stateDir: o.js.g }), ask = (f, ...a) => rust('vault.' + f, o.rs.v, o.rs.g, {}, ...a);
  for (const [t, h, l] of [['# a\n\n## Gelen kutusu\n\n- x\n\n## Son\ny\n', 'Gelen kutusu', ['- yeni']], ['# a\n', 'Gelen kutusu', ['- a', '  b']], ['# a\n## Gelen kutusu\n', 'Gelen kutusu', ['- c']], ['## Gelen kutusu\n\n\n## B', 'Gelen kutusu', ['z']]]) eq(await rust('capture.section', t, h, l), CAP.addToSection(t, h, l), o, t);
  const both = async (f, a, call) => { const js = await tried(() => call(jv, a)), rs = await tried(() => ask(f, a)); eq(rs, js, o, `${f} ${JSON.stringify(a).slice(0, 150)}`); eq(seen(o.rs.v, o), seen(o.js.v, o), o, 'files after ' + f); return js; };
  const cap = a => both('capture', a, (v, x) => CAP.capture(v, x));
  await cap({ text: 'Fikir: kasa için ön bellek', project: 'demo · <x>', source: 'app', at: '2026-12-10T09:30:00Z' }); await cap({ text: 'Fikir: kasa için ön bellek', project: 'demo · <x>', source: 'app', at: '2026-12-10T09:30:00Z' }); await cap({ text: 'çok\nsatırlı\n  girintili  ', source: 'cli', at: '2026-12-10T10:00:00Z', id: 'özel id!' });
  await cap({ text: '   ', source: 'app' }); await cap({ text: 'x'.repeat(4001), source: 'app' }); await cap({ text: 'parola: gizli123456', source: 'app' }); await cap({ text: 'bugün', source: 'app', id: 'bugun' });
  for (const a of [{ days: 400 }, { days: 400, project: 'DEMO - -X-' }, { days: 400, limit: 1 }, {}]) await both('pending', a, (v, x) => CAP.pending(v, x));
  const id = (await tried(() => CAP.pending(jv, { days: 400 }))).ok.find(x => /çok/.test(x.text)).id;
  for (const a of [{ path: 'daily/2026-12-10.md', id }, { path: 'daily/2026-12-10.md', id }, { path: 'daily/2026-12-10.md', id, done: false }, { path: 'daily/2026-12-10.md', id: 'yok' }, { path: 'x.md', id }, { path: 'daily/2026-12-10.md', id: '!!' }]) await both('settle', a, (v, x) => CAP.settle(v, x));
  const tr = temp(), claude = put(tr, 'c.jsonl', [{ type: 'user', message: { role: 'user', content: 'Merhaba, token: abcdefghijkl olan dosyayı düzelt' }, timestamp: '2026-12-10T08:00:00Z' }, { type: 'user', message: { role: 'user', content: [{ type: 'tool_result' }] } }, { type: 'user', isMeta: true, message: { role: 'user', content: 'meta' } }, { type: 'user', message: { role: 'user', content: '<system-reminder>x' } }, { type: 'assistant', message: { content: [{ type: 'tool_use', name: 'Edit', input: { file_path: path.join(tr, 'src', 'a`b.rs') } }, { type: 'tool_use', name: 'Read', input: { file_path: 'x' } }] } }, { type: 'user', message: { role: 'user', content: [{ type: 'text', text: 'ikinci' }] }, timestamp: '2026-12-10T08:30:00Z' }].map(x => JSON.stringify(x)).join('\n') + '\nbozuk\n');
  const codex = put(tr, 'x.jsonl', [{ type: 'session_meta', payload: { originator: 'codex_cli' } }, { type: 'event_msg', payload: { type: 'user_message', message: 'kod yaz' }, timestamp: '2026-12-11T07:00:00Z' }, { type: 'response_item', payload: { type: 'custom_tool_call', input: '*** Begin Patch\n*** Update File: src/m.rs\n*** Add File: b.txt' } }].map(x => JSON.stringify(x)).join('\n'));
  const exec = put(tr, 'e.jsonl', JSON.stringify({ type: 'session_meta', payload: { originator: 'codex_exec' } }));
  for (const [c, f] of [['claude', claude], ['codex', codex], ['codex', exec], ['claude', path.join(tr, 'yok')]]) eq(await rust('capture.summarize', c, f), CAP.summarize(c, f), o, f);
  for (const a of [{ client: 'claude', session: 's1', transcript: claude, cwd: tr, project: 'demo' }, { client: 'claude', session: 's1', transcript: claude, cwd: tr, project: 'demo' }, { client: 'codex', session: 's2', transcript: codex, cwd: '' }, { client: 'codex', session: 's3', transcript: exec }, { session: '' }, { session: 's4', transcript: path.join(tr, 'yok') }]) await both('trace', a, (v, x) => CAP.trace(v, x));
  fs.appendFileSync(claude, JSON.stringify({ type: 'user', message: { role: 'user', content: 'üçüncü' }, timestamp: '2026-12-10T09:00:00Z' }) + '\n'); await both('trace', { client: 'claude', session: 's1', transcript: claude, cwd: tr, project: 'demo' }, (v, x) => CAP.trace(v, x));
  for (const g of [o.js.g, o.rs.g]) { const q = path.join(g, 'vault-inbox'); put(q, '1-a.json', JSON.stringify({ kind: 'capture', text: 'kuyruktan', at: '2026-12-09T12:00:00Z', wait: true })); put(q, '2-b.json', JSON.stringify({ kind: 'capture', text: 'secret: abcdefghij', id: 'b2' })); put(q, '3-c.json', 'bozuk'); put(q, '4-d.json', JSON.stringify({ kind: 'yok' })); put(q, 'x.5-6-deadbeef.999999.claimed', JSON.stringify({ kind: 'capture', text: 'yarım kalan', at: '2026-12-08T12:00:00Z' })); }
  const jd = await CAP.drain({ globalDir: o.js.g, openVault: () => jv }), rd = await ask('drain', o.rs.g); eq(rd, jd, o, 'drain'); eq(seen(o.rs.v, o), seen(o.js.v, o), o, 'vault after drain');
  const inboxFiles = g => Object.keys(seen(path.join(g, 'vault-inbox'), o)).map(f => f.replace(/\.[0-9a-z]+-[0-9a-z]+-[0-9a-f]{8}\.\d+\.(claimed|json)$/, '.C')).sort(); assert.deepEqual(inboxFiles(o.rs.g), inboxFiles(o.js.g), 'inbox after drain');
  const byFile = x => ({ ...x, rejected: x.rejected.sort((a, b) => (a.file < b.file ? -1 : 1)) }); eq(byFile(await rust('inbox.list', o.rs.g)), byFile(CAP.inbox(o.js.g)), o); for (const f of ['../x.json', 'yok.json']) eq(await tried(() => rust('inbox.dismiss', o.rs.g, f)), await tried(() => CAP.dismiss(o.js.g, f)), o, f);
  for (const f of ['a.b.k3-k4-0123abcd.12.claimed', 'a.k3-0123abcd.12.claimed', 'a.k30123abcd.claimed', 'a.json']) eq(await rust('inbox.claim', f), CAP.claimInfo(f), o, f);
  jv.close(); await ask('close');
});

const store = s => M.create({ globalDir: s.g, projectDir: s.p, log: path.join(s.g, 'log.jsonl'), session: 'sess1234' });
async function service(o, vault) {
  const js = store(o.js), call = (f, ...a) => rust('memory.' + f, o.rs.g, o.rs.p, path.join(o.rs.g, 'log.jsonl'), ...a);
  const both = async (f, a, fn) => { const x = await tried(() => fn(js)), y = await tried(() => call(f, ...a)); eq(y, x, o, `${f} ${JSON.stringify(a).slice(0, 150)}`); for (const k of ['g', 'p']) eq(seen(o.rs[k], o), seen(o.js[k], o), o, `${k} after ${f}`); return x; };
  await both('settings', [], m => m.settings()); await both('overview', [], m => m.overview()); await both('prompt', ['claude', HOME], m => m.promptText({ provider: 'claude', home: HOME })); await both('prompt', ['codex', HOME], m => m.promptText({ provider: 'codex', home: HOME }));
  const ents = [{ name: 'build-system', entityType: 'decision', summary: 'pnpm, not npm', observations: ['Use pnpm always', 'npm broke the lockfile'] }, { name: 'user', entityType: 'user', summary: '', observations: ['Writes Turkish', 'Likes short answers'], pinned: true }];
  const app = (t, a) => both('apply', [t, a], m => m.apply(t, a));
  await app('create_entities', { entities: ents }); await app('create_entities', { entities: ents, scope: 'global' }); await app('add_observations', { observations: [{ entityName: 'user', contents: ['Hates waiting'] }] });
  await app('create_relations', { relations: [{ from: 'user', to: 'build-system', relationType: 'chose' }] }); await app('yok', {}); await app('add_observations', { scope: 'evren' });
  for (const [q, sc, l, p, k] of [['pnpm lockfile'], ['turkish', 'global', 1], [''], ['sqlite kasa', 'all', 25], ['demo', 'project'], ['kural', 'projects'], ['ders', null, null, 'demo'], ['önbellek', null, null, null, 'lesson'], ['x', 'evren']]) await both('search', [q, sc ?? null, l ?? null, p ?? null, k ?? null], m => m.search(q, { scope: sc ?? undefined, limit: l ?? undefined, project: p ?? undefined, kind: k ?? undefined }));
  for (const [n, sc] of [[['user', 'yok'], null], [['build-system'], 'global'], [['Ana/Core.md', 'projeler/demo/Core.md', 'user'], null], [['../x.md'], null]]) await both('open', [n, sc], m => m.open(n, sc ?? undefined));
  await both('overview', [], m => m.overview()); await both('prompt', ['claude', HOME], m => m.promptText({ provider: 'claude', home: HOME }));
  const props = [['add_observations', { observations: [{ entityName: 'user', contents: ['Uses Windows'] }], note: 'Windows kullanıyor' }, 'Windows kullanıyor'], ['add_observations', { observations: [{ entityName: 'user', contents: ['Uses Windows'] }] }, 'tekrar'], ['update_entity', { name: 'user', summary: 'Kerem' }, ''], ['create_entities', { entities: [{ name: 'x', entityType: 't', observations: ['token: abcdefghijklmn'] }] }, 'gizli']];
  if (vault) props.push(['memory_learn', { title: 'Ders', summary: 'Bir ders' }, 'ders'], ['memory_compact', { file: 'Last-Session', where: 'global' }, 'sıkıştır']);
  for (const [t, a, n] of props) await both('propose', [t, a, n], m => m.propose({ tool: t, args: a, note: n }));
  const ids = { js: js.candidates().map(c => c.id), rs: (await call('candidates')).map(c => c.id) }; eq(await call('candidates'), js.candidates(), o, 'candidates');
  for (let i = 0; i < ids.js.length; i++) { const x = await tried(() => js.resolve(ids.js[i], i !== 1)), y = await tried(() => call('resolve', ids.rs[i], i !== 1)); eq(y, x, o, 'resolve ' + i); for (const k of ['g', 'p']) eq(seen(o.rs[k], o), seen(o.js[k], o), o, `${k} after resolve ${i}`); }
  await both('propose', [props[0][0], props[0][1], 'yine'], m => m.propose({ tool: props[0][0], args: props[0][1], note: 'yine' })); await both('graph', ['project'], m => m.graph('project')); await both('graph', ['global'], m => m.graph('global'));
  eq((await call('activity')).map(({ t, ...e }) => e), js.activity().map(({ t, ...e }) => e), o, 'activity');
  await both('save', [{ budgetTokens: '99999', vaultPath: '  ', vaultCompanionDir: '', vaultProject: ' p ', yok: 1 }], m => m.saveSettings({ budgetTokens: '99999', vaultPath: '  ', vaultCompanionDir: '', vaultProject: ' p ', yok: 1 }));
}
test('memory service without a vault', async () => { await service(sides(), false); });
test('memory service with a vault', async () => {
  const o = sides(); for (const s of Object.values(o)) { vaultNotes(s.v); put(s.g, 'memory-global.json', JSON.stringify({ vaultEnabled: true, vaultPath: s.v })); put(s.p, 'memory-project.json', JSON.stringify({ vaultProject: 'demo' })); }
  await service(o, true);
});

// The old server as its own process, the new one played through --core with the same lines.
function oldServer(s, lines) {
  return new Promise((ok, no) => {
    const p = spawn(process.execPath, [path.join(__dirname, '../../../desktop/old-core/mcp-memory.cjs')], { env: { ...process.env, DISPATCH_MEMORY_GLOBAL_DIR: s.g, DISPATCH_MEMORY_PROJECT_DIR: s.p, DISPATCH_MEMORY_LOG: path.join(s.g, 'log.jsonl'), DISPATCH_MEMORY_SESSION: 'sess1234', DISPATCH_AGENT: '' } });
    let out = '', k = 0; const got = [], want = lines.filter(l => l.id !== undefined).length;
    const next = () => { if (got.length >= want) { p.stdin.end(); return ok(got); } while (k < lines.length) { const l = lines[k++]; p.stdin.write(JSON.stringify(l) + '\n'); if (l.id !== undefined) break; } };
    p.stdout.on('data', d => { out += d; let i; while ((i = out.indexOf('\n')) >= 0) { got.push(JSON.parse(out.slice(0, i))); out = out.slice(i + 1); next(); } }); p.on('error', no); next();
  });
}
test('memory tool server: the same lines in, the same lines out', async () => {
  for (const vault of [false, true]) {
    const o = sides(); for (const s of Object.values(o)) { if (vault) { vaultNotes(s.v); put(s.p, 'memory-project.json', JSON.stringify({ vaultProject: 'demo' })); } put(s.g, 'memory-global.json', JSON.stringify({ vaultEnabled: vault, vaultPath: s.v, askBeforeSave: false })); }
    let id = 0; const c = (name, args) => ({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } });
    const lines = [{ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-03-26' } }, { jsonrpc: '2.0', method: 'notifications/initialized' }, { jsonrpc: '2.0', id: ++id, method: 'tools/list' }, { jsonrpc: '2.0', id: ++id, method: 'nope' }, { jsonrpc: '2.0', id: ++id, method: 'ping' },
      c('create_entities', { entities: [{ name: 'a', entityType: 't', summary: 's', observations: ['bir', 'iki'] }, { name: 'a', entityType: 't', summary: 's', observations: [] }] }), c('create_entities', { entities: [{ name: 'a', entityType: 't', summary: 's', observations: [] }] }), c('memory_search', { query: 'bir iki' }), c('memory_search', { query: 'bir iki' }), c('memory_search', { query: 'bir', fresh: true }),
      c('memory_open', { names: ['a'] }), c('memory_open', { names: ['a'] }), c('memory_overview', {}), c('update_entity', { name: 'a' }), c('memory_search', {}), c('add_observations', { observations: [{ entityName: 'a', contents: ['üç'] }] }), c('delete_observations', { deletions: [{ entityName: 'a', observations: ['bir'] }] }), c('yok', {}), c('create_relations', { relations: [{ from: 'a', to: 'b', relationType: 'r' }] }), c('delete_entities', { entityNames: ['a'] }), c('memory_learn', { title: '', summary: 'x' })];
    if (vault) lines.push(c('memory_search', { query: 'kural', scope: 'project' }), c('memory_open', { names: ['Ana/Core.md'] }), c('memory_note_create', { path: 'n.md', content: 'not' }), c('memory_note_edit', { path: 'n.md', expected_sha256: null }), c('memory_recap', {}), c('memory_triage', { stale_days: 3 }), c('memory_audit', {}), c('memory_compact', { file: 'Threads', where: 'global' }), c('memory_observation', { text: 'x', quote: 'y', note: 'gözlem' }), c('memory_session_card', { label: 'l', body: 'b' }), c('memory_receipt', { summary: 'bitti', event_id: 'x' }));
    const js = await oldServer(o.js, lines), rs = await rust('memory.mcp', o.rs.g, o.rs.p, path.join(o.rs.g, 'log.jsonl'), lines);
    for (let i = 0; i < js.length; i++) eq(rs[i], js[i], o, `${vault} line ${i} ${JSON.stringify(lines.filter(l => l.id !== undefined)[i]).slice(0, 120)}`);
    for (const k of ['g', 'p', 'v']) eq(seen(o.rs[k], o), seen(o.js[k], o), o, `${k} at the end`);
  }
});
