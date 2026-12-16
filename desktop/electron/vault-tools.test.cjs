const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { spawn } = require('node:child_process');
const V = require('./vault.cjs');
const T = require('./vault-tools.cjs');
const { create } = require('./memory.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-vt-'));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const rm = d => fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
// a killed server keeps its index file open until it has really exited, and rm blocks the exit event while it retries
const stop = servers => Promise.all(servers.map(c => c.exitCode !== null || c.signalCode !== null ? null : new Promise(r => { c.once('exit', r); c.kill(); })));
const read = (root, rel) => fs.readFileSync(path.join(root, ...rel.split('/')), 'utf8');
async function withVault(fn) {
  const root = tmp(), state = tmp(); let v;
  try { v = V.open({ root, stateDir: state }); await fn(v, root); } finally { v?.close(); rm(root); rm(state); }
}
const ctx = { project: 'demo', session: 'abcd1234ef' };

test('session card: one card per session at the top, rewritten in place', () => withVault(async (v, root) => {
  put(root, 'projeler/demo/Last-Session.md', '# Last-Session\n\n## 2026-12-01 10:00 · eski · 99999999\nbaşka oturum\n');
  await T.sessionCard(v, { label: 'kasa', body: '**Açık:** testler' }, ctx);
  await T.sessionCard(v, { label: 'kasa', body: '**Karar:** Ana adı\n**Açık:** yok' }, ctx);
  await T.sessionCard(v, { label: 'başka', body: 'x' }, { ...ctx, session: 'ffff0000' });
  const text = read(root, 'projeler/demo/Last-Session.md');
  assert.equal(text.match(/· abcd1234$/gm).length, 1, 'same session: one card');
  assert.match(text, /· abcd1234\n\*\*Karar:\*\* Ana adı\n\*\*Açık:\*\* yok/);
  assert.ok(text.indexOf('ffff0000') < text.indexOf('abcd1234') && text.indexOf('abcd1234') < text.indexOf('99999999'), 'newest first, older cards kept');
  assert.match(text, /başka oturum/);
  const big = await T.sessionCard(v, { label: 'uzun', body: 'y'.repeat(3100) }, { ...ctx, session: '12121212' });
  assert.match(big.warning, /over its 3000 limit/);
  await T.sessionCard(v, { label: 'genel', body: 'z', where: 'global' }, ctx);
  assert.match(read(root, 'Ana/Last-Session.md'), /^# Last-Session\n\n## \d{4}-\d{2}-\d{2} \d{2}:\d{2} · genel · abcd1234\nz\n$/);
}));

test('receipts in the daily note: idempotent by event_id, refs checked, recap lists them with open tasks', () => withVault(async (v, root) => {
  put(root, 'projeler/demo/Kararlar.md', '# Kararlar\n');
  const r = await T.receipt(v, { summary: 'Kasa çekirdeği yazıldı.\nÖğrenilen: junction izlenmeli.', refs: ['projeler/demo/Kararlar.md'], event_id: 'e1' }, ctx);
  const day = T.stamp().day;
  assert.equal(r.path, `daily/${day}.md`);
  assert.match(read(root, r.path), /^---\n[\s\S]*"kind": "daily"[\s\S]*---\n# \d{4}-\d{2}-\d{2}\n\n## \d{2}:\d{2} · demo\n<!-- receipt:[0-9a-f]{16}:[0-9a-f]{12} -->\nKasa çekirdeği yazıldı\.\nÖğrenilen: junction izlenmeli\.\nKaynaklar: \[\[projeler\/demo\/Kararlar\]\]\n$/);
  assert.equal((await T.receipt(v, { summary: 'Kasa çekirdeği yazıldı.\nÖğrenilen: junction izlenmeli.', refs: ['projeler/demo/Kararlar.md'], event_id: 'e1' }, ctx)).status, 'unchanged');
  await assert.rejects(T.receipt(v, { summary: 'Başka metin', event_id: 'e1' }, ctx), /already recorded with other content/);
  await assert.rejects(T.receipt(v, { summary: 'x', refs: ['yok.md'] }, ctx), /not a note in the vault/);
  await assert.rejects(T.receipt(v, { summary: 'token=abcdefghijk1234' }, ctx), /Refused/);
  await T.receipt(v, { summary: 'İkinci iş.', event_id: 'e2', project: 'hoops' }, ctx);
  await T.task(v, { action: 'create', title: 'Göçü dene', status: 'active' }, ctx);
  const rc = T.recap(v, { days: 3 });
  assert.deepEqual(rc.outcomes.map(o => [o.project, o.summary.split('\n')[0]]), [['hoops', 'İkinci iş.'], ['demo', 'Kasa çekirdeği yazıldı.']]);
  assert.deepEqual(rc.outcomes[1].refs, ['projeler/demo/Kararlar']);
  assert.deepEqual(T.recap(v, { project: 'demo' }).outcomes.length, 1);
  assert.equal(rc.openTasks[0].title, 'Göçü dene');
}));

test('tasks: revision check, allowed fields only, body kept', () => withVault(async (v, root) => {
  const c = await T.task(v, { action: 'create', title: 'Rapor yaz', body: 'Ayrıntı satırı.' }, ctx);
  await assert.rejects(T.task(v, { action: 'update', id: c.id, expected_revision: 2, changes: { status: 'done' } }, ctx), /revision 1, you read 2/);
  await assert.rejects(T.task(v, { action: 'update', id: c.id, expected_revision: 1, changes: { revision: 9 } }, ctx), /Cannot change "revision"/);
  const u = await T.task(v, { action: 'update', id: c.id, expected_revision: 1, changes: { status: 'done' } }, ctx);
  assert.equal(u.revision, 2);
  const note = V.parseNote(read(root, c.path));
  assert.equal(note.meta.status, 'done'); assert.equal(note.meta.project, 'demo'); assert.match(note.body, /Ayrıntı satırı\./);
}));

test('lessons, observations, triage, audit and compaction', () => withVault(async (v, root) => {
  const l = await T.learn(v, { title: 'Junction ile bağla', kind: 'lesson', summary: 'Git deposundaki beyin taşınmaz, kasa ona junction olur' }, ctx);
  assert.equal(l.path, 'knowledge/dersler/junction-ile-bagla.md');
  assert.equal(V.parseNote(read(root, l.path)).meta.project, 'demo');
  const o = await T.observation(v, { type: 'correction', text: 'Kerem seçenek değil karar ister.', quote: 'Tamamen sen de bana bir şey sorma.' });
  assert.deepEqual(Object.keys(V.parseNote(read(root, o.path)).meta).slice(0, 3), ['kind', 'observation', 'validity']);
  // triage
  put(root, 'knowledge/fikir.md', '---\nreview_at: 2020-01-01\n---\n# Fikir\n');
  put(root, 'gorevler/eski.md', '---\n{"id": "eski", "kind": "task", "revision": 1, "status": "active", "created_at": "2020-01-01"}\n---\n# Eski\n');
  put(root, 'Ana/Threads.md', '# Threads\n## Aktif\n### Durgun konu\n2020-02-02 son\n### Taze konu\n' + T.stamp().day + ' bugün\n## Kapanan\n### Bitti\n' + 'k'.repeat(8100) + '\n');
  const tr = T.triage(v, {}, ctx);
  assert.deepEqual(tr.review.map(x => x.path), ['knowledge/fikir.md']);
  assert.deepEqual(tr.staleTasks.map(x => x.path), ['gorevler/eski.md']);
  assert.deepEqual(tr.staleThreads.map(x => x.topic), ['Durgun konu']);
  assert.deepEqual(tr.oversize.map(x => x.path), ['Ana/Threads.md']);
  assert.deepEqual([tr.inbox, tr.inboxTotal], [[], 0]);
  // quick notes: unticked lines are listed for sorting, ticked ones are not
  const C = require('./vault-capture.cjs');
  await C.capture(v, { text: 'Mac sertifikasını sor', project: 'demo', id: 'q1' });
  await C.capture(v, { text: 'bitti bile', id: 'q2' });
  const day = await C.capture(v, { text: 'x'.repeat(300), id: 'q3' });
  await C.settle(v, { path: day.path, id: 'q2' });
  const tr2 = T.triage(v, {}, ctx);
  assert.equal(tr2.inboxTotal, 2);
  assert.deepEqual(tr2.inbox.map(x => [x.id, x.project || '', x.text.length]), [['q1', 'demo', 21], ['q3', '', 201]]);
  assert.equal(tr2.inbox[0].path, day.path);
  // audit: a migrated memory entity that repeats a brain file is listed, unrelated notes are not
  put(root, 'projeler/demo/Kararlar.md', '# Kararlar\n\nPaketleme için pnpm kullanılır, npm kilit dosyasını bozdu, CI pnpm ile test koşar ve sürüm etiketle çıkar.\n');
  put(root, 'projeler/demo/hafiza/build-system.md', '---\n{"name": "build-system", "kind": "decision"}\n---\n# build-system\n\n- Paketleme için pnpm kullanılır\n- npm kilit dosyasını bozdu\n- CI pnpm ile test koşar\n');
  const au = T.audit(v, {});
  assert.deepEqual(au.nearDuplicates.map(p => [p.a, p.b].sort()), [['projeler/demo/Kararlar.md', 'projeler/demo/hafiza/build-system.md']]);
  // compaction: plan, then verbatim move; the newest card and open threads stay
  const cards = Array.from({ length: 12 }, (_, i) => `## 2026-11-${String(20 - i).padStart(2, '0')} 10:00 · iş ${i} · s${i}\n${'metin '.repeat(50)}\n**Açık:** kalan ${i}`).join('\n\n');
  put(root, 'projeler/demo/Last-Session.md', `# Last-Session\n\n${cards}\n`);
  const plan = await T.compact(v, { file: 'Last-Session' }, ctx);
  assert.equal(plan.status, 'plan'); assert.ok(plan.moved.length > 0); assert.equal(read(root, 'projeler/demo/Last-Session.md').length > 3000, true, 'dry run writes nothing');
  const done = await T.compact(v, { file: 'Last-Session', dry_run: false }, ctx);
  const live = read(root, 'projeler/demo/Last-Session.md'), arc = read(root, done.archive);
  assert.ok(live.length <= 3100); assert.match(live, /· iş 0 · s0/); assert.match(live, /Arşivlenen metin: `projeler\/demo\/Arsiv\/Last-Session-\d{4}-\d{2}\.md`/);
  assert.match(arc, /"visibility": "private"/); assert.match(arc, /· iş 11 · s11\nmetin/); assert.match(arc, /\*\*Açık:\*\* kalan 11/);
  for (let i = 0; i < 12; i++) assert.ok(live.includes(`· iş ${i} · s${i}`) !== arc.includes(`· iş ${i} · s${i}`), `card ${i} is in exactly one place`);
  const th = await T.compact(v, { file: 'Threads', where: 'global', dry_run: false }, ctx);
  assert.match(read(root, 'Ana/Threads.md'), /### Durgun konu/); assert.doesNotMatch(read(root, 'Ana/Threads.md'), /### Bitti/); assert.match(read(root, th.archive), /### Bitti/);
}));

function mcp(env) {
  const child = spawn(process.execPath, [path.join(__dirname, 'mcp-memory.cjs')], { env: { ...process.env, ...env }, stdio: ['pipe', 'pipe', 'inherit'] });
  let buf = ''; const waiting = new Map(); let id = 0;
  child.stdout.on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1); waiting.get(msg.id)?.(msg); } });
  const call = (method, params) => new Promise((r, reject) => { const n = ++id; const t = setTimeout(() => reject(new Error(`MCP timeout: ${method}`)), 10000); waiting.set(n, m => { clearTimeout(t); r(m); }); child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: n, method, params }) + '\n'); });
  return { child, call, tool: async (name, args) => (await call('tools/call', { name, arguments: args })).result };
}
const OFF_TOOLS = ['memory_search', 'memory_open', 'memory_overview', 'create_entities', 'add_observations', 'update_entity', 'create_relations', 'delete_observations', 'delete_entities', 'delete_relations'];

test('MCP: vault off keeps the tool list; vault on adds tools, writes wait for approval, SHA rechecked on approve', async () => {
  const root = tmp(), home = tmp(), ws = tmp();
  const env = { DISPATCH_MEMORY_GLOBAL_DIR: path.join(home, '.dispatch'), DISPATCH_MEMORY_PROJECT_DIR: path.join(ws, '.dispatch'), DISPATCH_MEMORY_LOG: path.join(ws, 'log.jsonl'), DISPATCH_AGENT: 'boss' };
  const servers = [];
  try {
    const off = mcp(env); servers.push(off.child);
    assert.deepEqual((await off.call('tools/list')).result.tools.map(t => t.name), OFF_TOOLS);
    off.child.kill();
    put(root, 'projeler/demo/Kararlar.md', '# Kararlar\n\nSQLite seçildi.\n');
    put(home, '.dispatch/memory-global.json', JSON.stringify({ vaultEnabled: true, vaultPath: root }));
    put(ws, '.dispatch/memory-project.json', JSON.stringify({ vaultProject: 'demo' }));
    const on = mcp(env); servers.push(on.child);
    const names = (await on.call('tools/list')).result.tools.map(t => t.name);
    for (const n of [...OFF_TOOLS, 'memory_note_edit', 'memory_receipt', 'memory_recap', 'memory_learn', 'memory_observation', 'memory_triage', 'memory_audit', 'memory_compact', 'memory_session_card', 'memory_task']) assert.ok(names.includes(n), n);
    const hits = JSON.parse((await on.tool('memory_search', { query: 'sqlite' })).content[0].text);
    assert.deepEqual([hits[0].path, hits[0].scope, hits[0].lines], ['projeler/demo/Kararlar.md', 'project', ['L3: SQLite seçildi.']]);
    const again = JSON.parse((await on.tool('memory_search', { query: 'sqlite' })).content[0].text);
    assert.equal(again[0].alreadyGiven, 1);
    const opened = JSON.parse((await on.tool('memory_open', { names: ['projeler/demo/Kararlar.md'] })).content[0].text).notes[0];
    assert.match((await on.tool('memory_note_edit', { path: opened.path, expected_sha256: opened.sha256, edits: [{ old: 'SQLite seçildi.', new: 'SQLite seçildi, kurulum yok.' }], note: 'Karar gerekçesi' })).content[0].text, /Not saved yet/);
    assert.equal(read(root, 'projeler/demo/Kararlar.md'), '# Kararlar\n\nSQLite seçildi.\n', 'nothing written before approval');
    const m = create({ globalDir: env.DISPATCH_MEMORY_GLOBAL_DIR, projectDir: env.DISPATCH_MEMORY_PROJECT_DIR });
    const [c] = m.candidates();
    await m.resolve(c.id, true);
    assert.equal(read(root, 'projeler/demo/Kararlar.md'), '# Kararlar\n\nSQLite seçildi, kurulum yok.\n');
    // A second suggestion built on the old sha256 is not applied after a human edit; it stays pending with the error.
    await on.tool('memory_note_edit', { path: opened.path, expected_sha256: opened.sha256, edits: [{ old: 'Kararlar', new: 'Kararlar listesi' }], note: 'Başlık' });
    const [c2] = m.candidates();
    await assert.rejects(m.resolve(c2.id, true), /changed since you read it/);
    assert.equal(m.candidates().length, 1);
    await m.resolve(c2.id, false);
    // Observations always ask, even with "Ask before saving" off
    put(home, '.dispatch/memory-global.json', JSON.stringify({ vaultEnabled: true, vaultPath: root, askBeforeSave: false }));
    assert.match((await on.tool('memory_observation', { type: 'tendency', text: 'Kısa rapor ister.', quote: 'Rapor Türkçe ve kısa.', note: 'Gözlem' })).content[0].text, /Not saved yet/);
    const learned = await on.tool('memory_learn', { title: 'FTS5 hazır', summary: 'node:sqlite paketlenmiş Electron 45te çalışıyor' });
    assert.notEqual(learned.isError, true, learned.content[0].text);
    assert.ok(fs.existsSync(path.join(root, 'knowledge', 'dersler', 'fts5-hazir.md')));
    const tri = JSON.parse((await on.tool('memory_triage', {})).content[0].text);
    assert.deepEqual(tri.review, []);
    const refused = await on.tool('memory_note_create', { path: 'notes/x.md', content: 'password: hunter22secret' });
    assert.equal(refused.isError, true); assert.match(refused.content[0].text, /Refused/);
    m.vault.close();
  } finally { await stop(servers); for (const d of [root, home, ws]) rm(d); }
});

// A workspace with vault mode on and every boss write asking first (askBeforeSave).
function vaultWorld() {
  const root = tmp(), home = path.join(root, 'home', '.dispatch'), ws = path.join(root, 'ws', '.dispatch'), vault = path.join(root, 'Beyin');
  fs.mkdirSync(vault, { recursive: true });
  put(home, 'memory-global.json', JSON.stringify({ vaultEnabled: true, vaultPath: vault, askBeforeSave: true }));
  put(ws, 'memory-project.json', JSON.stringify({ vaultProject: 'demo' }));
  const store = (session, extra = {}) => create({ globalDir: home, projectDir: ws, log: path.join(ws, 'memory-log.jsonl'), session, ...extra });
  // the index lives in home/.dispatch: close it before the folder goes (Windows keeps open files)
  const done = () => { try { store().vault?.close(); } catch {} rm(root); };
  return { root, vault, home, ws, store, done };
}

// Review M4: the card of one boss session stays one card, whoever approves it.
test('approved session cards of one boss session update the same card', async () => {
  const w = vaultWorld();
  try {
    const boss = w.store('sohbet01'), app = () => w.store(); // the app builds a new store, with a new random session, per click
    for (const body of ['İlk durum.', 'İkinci durum.']) {
      const c = await boss.propose({ tool: 'memory_session_card', args: { label: 'kasa', body }, note: 'Oturum kartı.' });
      assert.equal(c.session, 'sohbet01');
      await app().resolve(c.id, true);
    }
    const card = read(w.vault, 'projeler/demo/Last-Session.md');
    assert.equal((card.match(/^## /gm) || []).length, 1, card);
    assert.match(card, /· sohbet01\nİkinci durum\./);
    boss.vault.close();
  } finally { w.done(); }
});

// Review M5: approving applies the compaction the user was shown, or nothing.
test('an approved compaction is refused when the file changed after the suggestion; archiving never duplicates', async () => {
  const w = vaultWorld();
  try {
    const cards = Array.from({ length: 12 }, (_, i) => `## 2026-12-${String(20 - i).padStart(2, '0')} 10:00 · iş ${i} · s${i}\n${'Uydurma ayrıntı. '.repeat(20)}\n`);
    put(w.vault, 'projeler/demo/Last-Session.md', `# Last-Session\n\n${cards.join('\n')}`);
    const m = w.store('s');
    const c = await m.propose({ tool: 'memory_compact', args: { file: 'Last-Session', dry_run: false }, note: 'Eski kartlar arşive.' });
    assert.deepEqual(Object.keys(c.pre), ['projeler/demo/Last-Session.md']);
    fs.appendFileSync(path.join(w.vault, 'projeler', 'demo', 'Last-Session.md'), '\nElle eklenen satır.\n');
    await assert.rejects(w.store().resolve(c.id, true), /changed after this compaction was suggested/);
    assert.equal(m.candidates().length, 1, 'still waiting');
    assert.equal(fs.existsSync(path.join(w.vault, 'projeler', 'demo', 'Arsiv')), false, 'nothing archived');
    await w.store().resolve(c.id, false);
    // a retry after a half-done run: the archive already holds a card, it is not added again
    put(w.vault, 'projeler/demo/Last-Session.md', `# Last-Session\n\n${cards.join('\n')}`);
    const v = m.vault, last = cards[cards.length - 1].trim();
    put(w.vault, `projeler/demo/Arsiv/Last-Session-${T.stamp().day.slice(0, 7)}.md`, `---\n{"visibility":"private"}\n---\n${last}\n`);
    await T.compact(v, { file: 'Last-Session', dry_run: false }, { project: 'demo' });
    const arc = read(w.vault, `projeler/demo/Arsiv/Last-Session-${T.stamp().day.slice(0, 7)}.md`);
    assert.equal(arc.split(last).length - 1, 1, 'each card once');
    assert.match(read(w.vault, 'projeler/demo/Last-Session.md'), /Arşivlenen metin:/);
    v.close();
  } finally { w.done(); }
});

// Review M6: a secret-looking value never reaches a file, the suggestion queue or the activity log.
test('secret filter covers suggestions of every tool, the activity log and the final text of a partial edit', async () => {
  const w = vaultWorld();
  try {
    const m = w.store('s'), fake = 'api_key = sahte-0000-1111';
    await assert.rejects(m.propose({ tool: 'add_observations', args: { observations: [{ entityName: 'x', contents: [fake] }] }, note: 'not' }), /Refused/);
    await assert.rejects(m.propose({ tool: 'memory_learn', args: { title: 'a', summary: 'b' }, note: `Not: ${fake}` }), /Refused/);
    assert.equal(fs.existsSync(m.candidatesFile) ? read(m.candidatesFile, '').includes('sahte-0000') : false, false);
    m.record({ by: 'boss', tool: 'memory_observation', detail: fake, ok: false, error: `Refused: ${fake}` });
    const log = fs.readFileSync(path.join(w.ws, 'memory-log.jsonl'), 'utf8');
    assert.doesNotMatch(log, /sahte-0000/); assert.match(log, /\[gizlendi\]/);
    // an anchor edit that completes "password = <value>" only in the final text
    put(w.vault, 'Ana/Notlar.md', '# Notlar\n\npassword = X\n');
    const r = m.vault.read('Ana/Notlar.md');
    await assert.rejects(m.vault.edit({ path: 'Ana/Notlar.md', expected_sha256: r.sha256, edits: [{ old: '= X', new: '= X-sahte0000' }] }), /Refused/);
    assert.equal(read(w.vault, 'Ana/Notlar.md'), '# Notlar\n\npassword = X\n');
    m.vault.close();
  } finally { w.done(); }
});

// Review M8: the opening prompt follows the same visibility rule as search.
test('a private or rejected companion note never reaches the opening prompt', () => {
  const w = vaultWorld();
  try {
    put(w.vault, 'Ana/Core.md', '---\nvisibility: private\n---\n# Core\n\nGİZLİ-ÇEKİRDEK metni.\n');
    put(w.vault, 'Ana/Kurallar.md', '---\n{"validity":"rejected"}\n---\n# Kurallar\n\n- REDDEDİLMİŞ kural.\n');
    put(w.vault, 'projeler/demo/Core.md', '# Demo\n\nAçık proje notu.\n');
    const m = w.store('s'), text = m.promptText({ provider: 'codex' });
    assert.match(text, /Açık proje notu/);
    assert.doesNotMatch(text, /GİZLİ-ÇEKİRDEK|REDDEDİLMİŞ/);
    m.vault.close();
  } finally { w.done(); }
});

// Review 2, M5: a suggestion is bound to the vault and project it was made in.
test('a compaction suggested for one project is refused after the workspace is mapped to another', async () => {
  const w = vaultWorld();
  try {
    const long = n => `# Last-Session\n\n${Array.from({ length: 12 }, (_, i) => `## 2026-12-${String(20 - i).padStart(2, '0')} 10:00 · ${n} ${i} · s${i}\n${'Uydurma ayrıntı. '.repeat(20)}\n`).join('\n')}`;
    put(w.vault, 'projeler/demo/Last-Session.md', long('demo'));
    put(w.vault, 'projeler/diger/Last-Session.md', long('diger'));
    const c = await w.store('s').propose({ tool: 'memory_compact', args: { file: 'Last-Session', dry_run: false }, note: 'Eski kartlar arşive.' });
    assert.deepEqual(c.pin.project, 'demo');
    put(w.ws, 'memory-project.json', JSON.stringify({ vaultProject: 'diger' }));
    await assert.rejects(w.store().resolve(c.id, true), /vault project changed after this suggestion/);
    assert.equal(read(w.vault, 'projeler/diger/Last-Session.md'), long('diger'));
    assert.equal(fs.existsSync(path.join(w.vault, 'projeler', 'diger', 'Arsiv')), false);
    // and a compaction approved without the file it was made for is refused too
    put(w.ws, 'memory-project.json', JSON.stringify({ vaultProject: 'demo' }));
    const items = JSON.parse(fs.readFileSync(path.join(w.ws, 'memory-candidates.json'), 'utf8'));
    delete items.items[0].pre; fs.writeFileSync(path.join(w.ws, 'memory-candidates.json'), JSON.stringify(items));
    await assert.rejects(w.store().resolve(c.id, true), /does not say which file it was made for/);
  } finally { w.done(); }
});

// Review 3: the entity tools' suggestions are bound to their target as well (create, add, relate and every delete).
test('every entity write suggested for one project is refused after the workspace is mapped to another', async () => {
  const w = vaultWorld();
  try {
    const map = name => put(w.ws, 'memory-project.json', JSON.stringify({ vaultProject: name }));
    const steps = [
      ['create_entities', { scope: 'project', entities: [{ name: 'ornek-a', entityType: 'note', observations: ['uydurma bir'] }, { name: 'ornek-b', entityType: 'note', observations: ['uydurma iki'] }] }],
      ['add_observations', { scope: 'project', observations: [{ entityName: 'ornek-a', contents: ['uydurma üç'] }] }],
      ['create_relations', { scope: 'project', relations: [{ from: 'ornek-a', to: 'ornek-b', relationType: 'uses' }] }],
      ['delete_relations', { scope: 'project', relations: [{ from: 'ornek-a', to: 'ornek-b', relationType: 'uses' }] }],
      ['delete_observations', { scope: 'project', deletions: [{ entityName: 'ornek-a', observations: ['uydurma üç'] }] }],
      ['delete_entities', { scope: 'project', entityNames: ['ornek-b'] }],
    ];
    for (const [tool, args] of steps) {
      map('first');
      const c = await w.store().propose({ tool, args, note: `Uydurma ${tool}.` });
      assert.equal(c.pin.project, 'first');
      map('second');
      await assert.rejects(w.store().resolve(c.id, true), /vault project changed after this suggestion/, tool);
      assert.equal(fs.existsSync(path.join(w.vault, 'projeler', 'second')), false, `${tool} wrote into the other project`);
      map('first');
      await w.store().resolve(c.id, true); // in its own project it goes through
    }
    const g = await w.store().graph('project');
    assert.deepEqual(g.entities.map(e => [e.name, e.observations]), [['ornek-a', ['uydurma bir']]]);
    // a suggestion made before vault mode (no pin) is refused in vault mode
    const items = JSON.parse(fs.readFileSync(path.join(w.ws, 'memory-candidates.json'), 'utf8'));
    items.items.push({ id: 'eski1', t: new Date().toISOString(), by: 'boss', tool: 'create_entities', scope: 'project', note: 'eski', args: { scope: 'project', entities: [{ name: 'eski', entityType: 'note', observations: ['x'] }] }, status: 'pending' });
    fs.writeFileSync(path.join(w.ws, 'memory-candidates.json'), JSON.stringify(items));
    await assert.rejects(w.store().resolve('eski1', true), /changed after this suggestion/);
  } finally { w.done(); }
});

// 13 Dec 2026: a memory_learn without summary was stored as a suggestion; it could never be saved and its popup
// blanked the whole window. Required fields are now checked before anything is suggested.
test('MCP: a write without its required fields is refused before it becomes a suggestion', async () => {
  const w = vaultWorld(), servers = [];
  try {
    const on = mcp({ DISPATCH_MEMORY_GLOBAL_DIR: w.home, DISPATCH_MEMORY_PROJECT_DIR: w.ws, DISPATCH_AGENT: 'boss' }); servers.push(on.child);
    const noSummary = await on.tool('memory_learn', { title: 'Uydurma ders', kind: 'lesson', body: 'Uzun ayrıntı.', note: 'Bir ders.' });
    assert.equal(noSummary.isError, true); assert.match(noSummary.content[0].text, /memory_learn needs summary/);
    const blank = await on.tool('memory_learn', { title: 'Uydurma ders', summary: '  ', note: 'Bir ders.' });
    assert.equal(blank.isError, true); assert.match(blank.content[0].text, /needs summary/);
    const m = w.store();
    assert.equal(m.candidates().filter(c => c.status === 'pending').length, 0, 'nothing waits for the user');
    assert.match((await on.tool('memory_learn', { title: 'Uydurma ders', summary: 'Tek satır.', body: 'Uzun ayrıntı.', note: 'Bir ders.' })).content[0].text, /Not saved yet/);
    assert.equal(m.candidates().filter(c => c.status === 'pending').length, 1);
    // expected_sha256 may be null (create a missing note): null is allowed where the schema says so
    const create = await on.tool('memory_note_edit', { path: 'notes/yeni.md', expected_sha256: null, content: 'Uydurma not.', note: 'Yeni not.' });
    assert.notEqual(create.isError, true, create.content[0].text);
    m.vault?.close();
  } finally { await stop(servers); w.done(); }
});
