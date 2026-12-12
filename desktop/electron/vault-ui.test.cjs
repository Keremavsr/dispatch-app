const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const V = require('./vault.cjs');
const UI = require('./vault-ui.cjs');
const memoryLib = require('./memory.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-vui-'));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const rm = d => fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
const read = (root, rel) => fs.readFileSync(path.join(root, ...rel.split('/')), 'utf8');
const has = (root, rel) => fs.existsSync(path.join(root, ...rel.split('/')));

// A made-up vault: main notes, a project, a lesson, a private note, an archived note and links between them.
function seed(root) {
  put(root, 'Ana/Core.md', '---\nkind: core\nsummary: Kim olduğum\n---\n# Core\n\n- Türkçe yazar\n');
  put(root, 'Ana/Kurallar.md', '# Kurallar\n\n- Kısa yaz\n- Yalnız demo için [kapsam: demo]\n- Yalnız öteki için [kapsam: oteki]\n');
  put(root, 'projeler/demo/Core.md', '# Demo\n\nBkz. [[karar-a]] ve `projeler/demo/Kararlar.md`.\n');
  put(root, 'projeler/demo/Kararlar.md', '---\n{"kind": "decision", "pinned": true}\n---\n# Kararlar\n\nPaket yöneticisi pnpm.\n');
  put(root, 'projeler/demo/karar-a.md', '---\nkind: decision\nreview_at: 2020-01-01\n---\n# Karar A\n\nEski bir karar, gözden geçirilmeli.\n');
  put(root, 'projeler/oteki/Core.md', '# Öteki\n\nBaşka bir proje.\n');
  put(root, 'knowledge/dersler/onbellek.md', '---\nkind: lesson\nsummary: Önbelleği her derlemede temizle\nproject: oteki\n---\n# Önbellek dersi\n\nAyrıntı.\n');
  put(root, 'kisiler/gizli.md', '---\nvisibility: private\n---\n# Gizli kişi\n\nKimse görmesin.\n');
  put(root, 'Arsiv/projeler/demo/eski-not.md', '# Eski not\n\nArşivde duruyor.\n');
}
async function withUi(fn, { project = 'demo' } = {}) {
  const root = tmp(), state = tmp(), home = tmp(); let v;
  try {
    seed(root);
    v = V.open({ root, stateDir: state });
    const settings = { vaultPath: root, vaultBudgetTokens: 3000, sharedBudgetTokens: 400, autoInject: true };
    const trashed = [];
    const ui = UI.create({ memory: () => ({ vault: v, settings: () => settings, vaultProject: () => project }), trash: async f => { trashed.push(f); fs.renameSync(f, path.join(home, path.basename(f))); }, home, stateFile: path.join(state, 'second-brain.json') });
    await fn({ ui, v, root, trashed });
  } finally { v?.close(); rm(root); rm(state); rm(home); }
}

test('list: every note with kind, summary, project, pin, visibility, archive flag, folder tree and links', () => withUi(async ({ ui }) => {
  const l = ui.list();
  assert.equal(l.enabled, true);
  const by = Object.fromEntries(l.notes.map(n => [n.path, n]));
  assert.equal(l.notes.length, 9, 'archived and private notes are listed too');
  assert.equal(by['Ana/Core.md'].summary, 'Kim olduğum');
  assert.equal(by['Ana/Kurallar.md'].summary, 'Kısa yaz', 'no summary: the first line of text');
  assert.equal(by['projeler/demo/Kararlar.md'].pinned, true);
  assert.equal(by['projeler/demo/Kararlar.md'].project, 'demo');
  assert.equal(by['projeler/demo/Kararlar.md'].kind, 'decision');
  assert.equal(by['kisiler/gizli.md'].visibility, 'private');
  assert.equal(by['kisiler/gizli.md'].hidden, true);
  assert.equal(by['Arsiv/projeler/demo/eski-not.md'].archived, true);
  assert.equal(by['Arsiv/projeler/demo/eski-not.md'].project, 'demo');
  assert.equal(by['projeler/demo/karar-a.md'].review_at, '2020-01-01');
  assert.deepEqual(by['Ana/Kurallar.md'].scopes, ['demo', 'oteki']);
  assert.deepEqual(l.projects, ['demo', 'oteki']);
  assert.ok(l.tree.some(t => t.dir === 'projeler/demo' && t.count === 3));
  const edges = l.edges.map(e => `${e.from}>${e.to}:${e.type}`);
  assert.ok(edges.includes('projeler/demo/Core.md>projeler/demo/karar-a.md:link'), 'a [[wikilink]] by file name');
  assert.ok(edges.includes('projeler/demo/Core.md>projeler/demo/Kararlar.md:mention'), 'a vault path in the text');
}));

test('list: vault mode off says so and touches nothing', () => {
  const g = tmp(), p = tmp();
  try {
    const ui = UI.create({ memory: () => memoryLib.create({ globalDir: g, projectDir: p }), trash: async () => { throw new Error('no'); } });
    const l = ui.list();
    assert.equal(l.enabled, false);
    assert.throws(() => ui.read('Ana/Core.md'), /Vault mode is off/);
  } finally { rm(g); rm(p); }
});

test('save: frontmatter form and body against the sha256; a note changed on disk is a conflict, not overwritten', () => withUi(async ({ ui, root }) => {
  const a = ui.read('projeler/demo/karar-a.md');
  assert.equal(a.meta.kind, 'decision');
  await ui.save({ path: a.path, sha256: a.sha256, patch: { summary: 'Karar: A yolu', pinned: true, visibility: 'private', review_at: null } });
  let text = read(root, 'projeler/demo/karar-a.md');
  assert.match(text, /^---\nkind: decision\nsummary: "Karar: A yolu"\npinned: true\nvisibility: private\n---\n# Karar A/, 'YAML stays YAML, review_at removed, other keys kept');
  const b = ui.read('projeler/demo/karar-a.md');
  await ui.save({ path: b.path, sha256: b.sha256, body: '# Karar A\n\nYeni metin.\n' });
  text = read(root, 'projeler/demo/karar-a.md');
  assert.match(text, /visibility: private\n---\n# Karar A\n\nYeni metin.\n$/);
  // someone edits the file (Obsidian, the boss) after the panel read it
  const c = ui.read('projeler/demo/karar-a.md');
  fs.appendFileSync(path.join(root, 'projeler', 'demo', 'karar-a.md'), '\nBaşka biri ekledi.\n');
  await assert.rejects(ui.save({ path: c.path, sha256: c.sha256, body: 'benim metnim' }), /Conflict: .* changed on disk/);
  assert.match(read(root, 'projeler/demo/karar-a.md'), /Başka biri ekledi/, 'their text is kept');
  assert.doesNotMatch(read(root, 'projeler/demo/karar-a.md'), /benim metnim/);
  await assert.rejects(ui.save({ path: c.path, sha256: c.sha256, patch: { status: 'x' } }), /cannot be set here/);
  // JSON frontmatter stays JSON
  const k = ui.read('projeler/demo/Kararlar.md');
  await ui.save({ path: k.path, sha256: k.sha256, patch: { pinned: false } });
  assert.deepEqual(V.parseNote(read(root, 'projeler/demo/Kararlar.md')).meta, { kind: 'decision', pinned: false });
}));

test('archive and restore: the note moves to Arsiv/<its path> and back; nothing is replaced', () => withUi(async ({ ui, root }) => {
  const before = read(root, 'projeler/demo/karar-a.md');
  const r = await ui.bulk({ action: 'archive', paths: ['projeler/demo/karar-a.md'] });
  assert.deepEqual(r.failed, []);
  assert.equal(r.done[0].path, 'Arsiv/projeler/demo/karar-a.md');
  assert.ok(!has(root, 'projeler/demo/karar-a.md'));
  assert.equal(read(root, 'Arsiv/projeler/demo/karar-a.md'), before, 'moved as it is');
  const back = await ui.bulk({ action: 'restore', paths: ['Arsiv/projeler/demo/karar-a.md'] });
  assert.equal(back.done[0].path, 'projeler/demo/karar-a.md');
  assert.equal(read(root, 'projeler/demo/karar-a.md'), before);
  // a restore onto a note that exists again fails for that note only
  put(root, 'projeler/demo/eski-not.md', 'yeni\n');
  const clash = await ui.bulk({ action: 'restore', paths: ['Arsiv/projeler/demo/eski-not.md', 'projeler/demo/Core.md'] });
  assert.equal(clash.done.length, 0);
  assert.match(clash.failed[0].error, /already exists/);
  assert.match(clash.failed[1].error, /not in an archive folder/);
  assert.equal(read(root, 'projeler/demo/eski-not.md'), 'yeni\n');
  // archived notes leave search
  await ui.bulk({ action: 'archive', paths: ['projeler/demo/Kararlar.md'] });
  assert.ok(!ui.search('pnpm').some(x => /Kararlar/.test(x.path)));
}));

test('pin, private and lesson in bulk; a lesson reaches other projects at start, a private note never does', () => withUi(async ({ ui, root, v }) => {
  const r = await ui.bulk({ action: 'lesson', paths: ['projeler/oteki/Core.md'] });
  assert.equal(r.done[0].status, 'written');
  assert.match(read(root, 'projeler/oteki/Core.md'), /^---\nkind: lesson\n---\n# Öteki/);
  let ctx = ui.context({ project: 'demo' });
  assert.ok(ctx.lessons.find(l => l.path === 'projeler/oteki/Core.md').shown, 'shown to demo at start');
  assert.match(ctx.text, /Öteki \[lesson, oteki\]/);
  assert.ok(!ui.context({ project: 'oteki' }).lessons.find(l => l.path === 'projeler/oteki/Core.md').shown, 'not repeated to its own project');

  await ui.bulk({ action: 'pin', paths: ['Ana/Core.md', 'projeler/demo/Core.md'] });
  assert.equal(V.parseNote(read(root, 'Ana/Core.md')).meta.pinned, true);
  await ui.bulk({ action: 'unpin', paths: ['Ana/Core.md'] });
  assert.equal(V.parseNote(read(root, 'Ana/Core.md')).meta.pinned, undefined);

  // private: out of search and out of the start prompt
  assert.ok(v.search('Demo').some(x => x.path === 'projeler/demo/Core.md'));
  await ui.bulk({ action: 'private', paths: ['projeler/demo/Core.md'] });
  assert.ok(!v.search('Demo').some(x => x.path === 'projeler/demo/Core.md'));
  ctx = ui.context({ project: 'demo' });
  assert.equal(ctx.files.find(f => f.path === 'projeler/demo/Core.md').status, 'private');
  assert.doesNotMatch(ctx.text, /### projeler\/demo\/Core\.md/);
  await ui.bulk({ action: 'internal', paths: ['projeler/demo/Core.md'] });
  assert.equal(ui.context({ project: 'demo' }).files.find(f => f.path === 'projeler/demo/Core.md').status, 'full');

  // a stale sha256 fails that note only
  const k = ui.read('Ana/Core.md');
  put(root, 'Ana/Core.md', read(root, 'Ana/Core.md') + '\nek\n');
  const stale = await ui.bulk({ action: 'pin', paths: ['Ana/Core.md'], sha: { 'Ana/Core.md': k.sha256 } });
  assert.match(stale.failed[0].error, /Conflict/);
}));

test('session start: files in full, clipped, private or missing, scoped rules, token count', () => withUi(async ({ ui, root }) => {
  put(root, 'Ana/Last-Session.md', `# Last-Session\n\n## 2026-12-10 10:00 · iş · aaaa\n${'uzun satır\n'.repeat(6000)}`);
  const c = ui.context({ project: 'demo' });
  const st = Object.fromEntries(c.files.map(f => [f.path, f.status]));
  assert.equal(st['Ana/Core.md'], 'full');
  assert.equal(st['Ana/Last-Session.md'], 'clipped');
  assert.equal(st['Ana/Journal.md'], 'missing');
  assert.equal(st['projeler/demo/Core.md'], 'full');
  assert.ok(c.tokens > 0 && c.tokens <= 3000 + 200);
  assert.match(c.text, /Yalnız demo için/);
  assert.doesNotMatch(c.text, /Yalnız öteki için/, '[kapsam: oteki] stays in its project');
  const none = ui.context({ project: '' });
  assert.ok(!none.files.some(f => f.path.startsWith('projeler/')));
}));

test('audit: near duplicates, merge, keep (dismiss) and trash', () => withUi(async ({ ui, root, trashed }) => {
  const words = 'paket yöneticisi pnpm kullanılır lockfile bozulmasın derleme hızlı kalır önbellek temiz tutulur';
  put(root, 'knowledge/kaliplar/pnpm-a.md', `# Pnpm A\n\n${words}\n`);
  put(root, 'knowledge/kaliplar/pnpm-b.md', `# Pnpm B\n\n${words} ek\n`);
  let a = ui.audit();
  const dup = a.duplicates.find(d => [d.a, d.b].sort().join() === 'knowledge/kaliplar/pnpm-a.md,knowledge/kaliplar/pnpm-b.md');
  assert.ok(dup, 'the pair is found');
  assert.ok(a.review.some(r => r.path === 'projeler/demo/karar-a.md'), 'review date passed');
  ui.dismiss({ key: dup.key });
  assert.ok(!ui.audit().duplicates.some(d => d.key === dup.key), 'kept pairs stay hidden');
  ui.dismiss({ key: dup.key, undo: true });
  const m = await ui.merge({ keep: 'knowledge/kaliplar/pnpm-a.md', drop: 'knowledge/kaliplar/pnpm-b.md' });
  assert.equal(m.archived, 'Arsiv/knowledge/kaliplar/pnpm-b.md');
  assert.match(read(root, 'knowledge/kaliplar/pnpm-a.md'), /## Pnpm B \(merged from knowledge\/kaliplar\/pnpm-b\.md\)\n<!-- dispatch-merge [0-9a-f]{16} -->\n\n.*ek\n$/);
  assert.ok(has(root, 'Arsiv/knowledge/kaliplar/pnpm-b.md'));
  const t = await ui.trash({ paths: ['Arsiv/knowledge/kaliplar/pnpm-b.md', '../outside.md'], sha: { 'Arsiv/knowledge/kaliplar/pnpm-b.md': ui.read('Arsiv/knowledge/kaliplar/pnpm-b.md').sha256, '../outside.md': 'x' } });
  assert.deepEqual(t.done, ['Arsiv/knowledge/kaliplar/pnpm-b.md']);
  assert.equal(trashed.length, 1);
  assert.match(t.failed[0].error, /not a vault path/);
}));

test('setMeta keeps YAML lines and block lists, adds a block where there was none', () => {
  assert.equal(UI.setMeta('# T\n', { pinned: true }), '---\npinned: true\n---\n# T\n');
  assert.equal(UI.setMeta('---\ntags:\n  - a\n  - b\nkind: x # yorum\n---\nb', { tags: null, kind: 'lesson' }), '---\nkind: lesson\n---\nb');
  assert.equal(UI.setMeta('---\r\nkind: x\r\n---\r\nb\r\n', { review_at: '2027-01-01' }), '---\r\nkind: x\r\nreview_at: 2027-01-01\r\n---\r\nb\r\n');
  assert.deepEqual(UI.linksIn('[[a|b]] [[c#h]] `projeler/Kerem Sosyal/Y.md` and Ana/Core.md, [x](knowledge/a%20b.md)'), { wiki: ['a', 'c'], paths: ['projeler/Kerem Sosyal/Y.md', 'knowledge/a b.md', 'Ana/Core.md'] });
});

// ---- Review fixes (Codex review of 0.1.27) ----

test('folder bounds: compared component by component, with the case rule given or probed', () => {
  const s = path.sep, a = ['', 'x', 'Vault'].join(s), b = ['', 'x', 'vault'].join(s);
  assert.equal(V.under(`${a}${s}n.md`, b, true), true);
  assert.equal(V.under(`${a}${s}n.md`, b, false), false, 'a case-sensitive file system keeps Vault and vault apart');
  assert.equal(V.under(`${a}x${s}n.md`, a, true), false, 'Vaultx is not inside Vault');
  assert.equal(V.under(a, `${a}${s}`, false), true);
  assert.equal(V.samePath(a, b, false), false);
  assert.equal(V.samePath(a, b, true), true);
  const dir = tmp();
  try { assert.equal(typeof V.caseInsensitive(dir), 'boolean'); if (process.platform === 'linux') assert.equal(V.caseInsensitive(dir), false); } finally { rm(dir); }
});

// A folder whose file names are case-sensitive: Windows can turn this on per folder (fsutil), Linux always is.
function caseSensitiveDir() {
  const dir = tmp();
  if (process.platform === 'win32') { try { require('node:child_process').execFileSync('fsutil.exe', ['file', 'setCaseSensitiveInfo', dir, 'enable'], { stdio: 'ignore' }); } catch { rm(dir); return null; } }
  // a case-insensitive folder (macOS default APFS, Windows without fsutil) refuses the second name: skip there
  try { fs.mkdirSync(path.join(dir, 'Vault')); fs.mkdirSync(path.join(dir, 'vault')); } catch { rm(dir); return null; }
  if (fs.readdirSync(dir).length !== 2) { rm(dir); return null; }
  return dir;
}

test('case-sensitive file system: a link from Vault to its sibling "vault" is outside the vault', async t => {
  const base = caseSensitiveDir();
  if (!base) return t.skip('this file system cannot hold Vault and vault side by side');
  const root = path.join(base, 'Vault'), state = tmp(); let v;
  try {
    put(root, 'Ana/Core.md', '# Core\n');
    put(path.join(base, 'vault'), 'secret.md', '# Not in the vault\n');
    fs.symlinkSync(path.join(base, 'vault'), path.join(root, 'sneak'), process.platform === 'win32' ? 'junction' : 'dir');
    v = V.open({ root, stateDir: state });
    assert.equal(V.caseInsensitive(root), false);
    assert.throws(() => v.guard(path.join(root, 'sneak', 'secret.md')), /outside the vault|link/i);
    const ui = UI.create({ memory: () => ({ vault: v, settings: () => ({}), vaultProject: () => '' }), trash: async () => {} });
    const paths = ui.list().notes.map(n => n.path);
    assert.ok(paths.includes('Ana/Core.md'));
    assert.ok(!paths.some(p => p.startsWith('sneak/')), 'the walk does not follow a link to the sibling folder');
    assert.throws(() => ui.read('sneak/secret.md'));
  } finally { v?.close(); rm(base); rm(state); }
});

test('trash: only the version the panel showed, checked under the vault lock', () => withUi(async ({ ui, root, trashed }) => {
  put(root, 'notlar/a.md', 'Original');
  const { sha256 } = ui.read('notlar/a.md');
  put(root, 'notlar/a.md', 'External edit');
  let r = await ui.trash({ paths: ['notlar/a.md'], sha: { 'notlar/a.md': sha256 } });
  assert.deepEqual(r.done, []); assert.match(r.failed[0].error, /changed on disk/);
  assert.equal(read(root, 'notlar/a.md'), 'External edit');
  r = await ui.trash({ paths: ['notlar/a.md'] });
  assert.deepEqual(r.done, [], 'no sha, no trash'); assert.equal(trashed.length, 0);
  const listed = ui.list().notes.find(n => n.path === 'notlar/a.md');
  assert.equal(listed.sha256, ui.read('notlar/a.md').sha256, 'the list carries each note\'s sha256 for bulk actions');
  r = await ui.trash({ paths: ['notlar/a.md'], sha: { 'notlar/a.md': listed.sha256 } });
  assert.deepEqual(r.done, ['notlar/a.md']); assert.equal(has(root, 'notlar/a.md'), false);
}));

test('merge: a failed step leaves both notes as they were, and a retry adds the text once', () => withUi(async ({ ui, root }) => {
  put(root, 'notlar/keep.md', '# Keep\n');
  put(root, 'notlar/drop.md', '# Drop\n\nText\n');
  put(root, 'Arsiv/notlar', 'A plain file where the archive folder should be.');
  await assert.rejects(ui.merge({ keep: 'notlar/keep.md', drop: 'notlar/drop.md' }));
  assert.equal(read(root, 'notlar/keep.md'), '# Keep\n'); assert.equal(read(root, 'notlar/drop.md'), '# Drop\n\nText\n');
  fs.rmSync(path.join(root, 'Arsiv', 'notlar'));
  // The kept note's write fails (the dropped text holds a secret-looking value): the dropped note comes back.
  const fake = ['sk', 'proj', 'x'.repeat(24)].join('-');
  put(root, 'notlar/drop.md', `# Drop\n\nkey ${fake}\n`);
  await assert.rejects(ui.merge({ keep: 'notlar/keep.md', drop: 'notlar/drop.md' }));
  assert.equal(read(root, 'notlar/keep.md'), '# Keep\n'); assert.ok(has(root, 'notlar/drop.md')); assert.equal(has(root, 'Arsiv/notlar/drop.md'), false);
  // A retry after an earlier merge that already added the text: the text is not added twice.
  put(root, 'notlar/drop.md', '# Drop\n\nText\n');
  put(root, 'notlar/keep.md', `# Keep\n\n## Drop (merged from notlar/drop.md)\n<!-- dispatch-merge ${ui.read('notlar/drop.md').sha256.slice(0, 16)} -->\n\nText\n`);
  const r = await ui.merge({ keep: 'notlar/keep.md', drop: 'notlar/drop.md' });
  assert.equal(read(root, 'notlar/keep.md').split('merged from').length, 2);
  assert.equal(r.archived, 'Arsiv/notlar/drop.md');
}));

test('merge: two spellings of the same file are one note', () => withUi(async ({ ui, root }) => {
  put(root, 'notlar/n.md', '# Original\n');
  await assert.rejects(ui.merge({ keep: 'notlar/n.md', drop: './notlar/n.md' }), /same note/);
  await assert.rejects(ui.merge({ keep: 'notlar/n.md', drop: 'notlar/../notlar/n.md' }));
  if (V.caseInsensitive(root)) await assert.rejects(ui.merge({ keep: 'notlar/n.md', drop: 'NOTLAR/N.md' }), /same note/);
  assert.equal(read(root, 'notlar/n.md'), '# Original\n'); assert.equal(has(root, 'Arsiv/notlar/n.md'), false);
}));

test('moves never replace a file another program made in between, and stop if the source changed', () => withUi(async ({ ui, root }) => {
  put(root, 'notlar/m.md', 'Mine');
  // Another program creates the archive copy right after the check: the move fails, both files stay.
  const exists = fs.existsSync;
  fs.existsSync = p => (String(p).endsWith(path.join('Arsiv', 'notlar', 'm.md')) ? (put(root, 'Arsiv/notlar/m.md', 'Theirs'), false) : exists(p));
  let r; try { r = await ui.bulk({ action: 'archive', paths: ['notlar/m.md'] }); } finally { fs.existsSync = exists; }
  assert.equal(r.done.length, 0); assert.match(r.failed[0].error, /already exists/);
  assert.equal(read(root, 'Arsiv/notlar/m.md'), 'Theirs'); assert.equal(read(root, 'notlar/m.md'), 'Mine');
  fs.rmSync(path.join(root, 'Arsiv', 'notlar', 'm.md'));
  // An editor saves the note while it is being moved: nothing moves.
  const link = fs.linkSync;
  fs.linkSync = (a, b) => { link(a, b); fs.writeFileSync(a + '.tmp', 'Edited'); fs.renameSync(a + '.tmp', a); };
  try { r = await ui.bulk({ action: 'archive', paths: ['notlar/m.md'] }); } finally { fs.linkSync = link; }
  assert.equal(r.done.length, 0); assert.match(r.failed[0].error, /changed on disk/);
  assert.equal(read(root, 'notlar/m.md'), 'Edited'); assert.equal(has(root, 'Arsiv/notlar/m.md'), false);
}));

test('vault edit: a save by another program between the check and the write is a conflict', () => withUi(async ({ v, root }) => {
  const f = put(root, 'notlar/e.md', 'One');
  const { sha256 } = await v.read('notlar/e.md');
  const readFile = fs.readFileSync; let n = 0;
  fs.readFileSync = function (p, ...rest) { const out = readFile.call(this, p, ...rest); if (path.resolve(String(p)) === path.resolve(f) && ++n === 1) fs.writeFileSync(f, 'Theirs'); return out; };
  try { await assert.rejects(v.edit({ path: 'notlar/e.md', expected_sha256: sha256, content: 'Mine' }), /changed on disk while it was being saved/); }
  finally { fs.readFileSync = readFile; }
  assert.equal(read(root, 'notlar/e.md'), 'Theirs');
}));

test('archive record: a note archived under another name goes back to where it came from', () => withUi(async ({ ui, root }) => {
  put(root, 'Arsiv/notlar/r.md', 'Older archived note');
  put(root, 'notlar/r.md', 'New note');
  const a = await ui.bulk({ action: 'archive', paths: ['notlar/r.md'] });
  const archived = a.done[0].path;
  assert.match(archived, /^Arsiv\/notlar\/r-[0-9a-f]{6}\.md$/);
  const back = await ui.bulk({ action: 'restore', paths: [archived] });
  assert.equal(back.done[0].path, 'notlar/r.md'); assert.equal(read(root, 'notlar/r.md'), 'New note');
  assert.equal(read(root, 'Arsiv/notlar/r.md'), 'Older archived note');
  assert.ok(!ui.list().notes.some(n => n.path.endsWith('.dispatch-arsiv.json')));
}));

test('merge: a different note written later at the same path is merged, not skipped as a retry', () => withUi(async ({ ui, root }) => {
  put(root, 'notlar/keep.md', '# Keep\n');
  put(root, 'notlar/drop.md', '# Drop\n\nFirst text\n');
  await ui.merge({ keep: 'notlar/keep.md', drop: 'notlar/drop.md' });
  put(root, 'notlar/drop.md', '# Drop\n\nSecond text\n');
  const r = await ui.merge({ keep: 'notlar/keep.md', drop: 'notlar/drop.md' });
  const kept = read(root, 'notlar/keep.md');
  assert.match(kept, /First text/); assert.match(kept, /Second text/);
  assert.equal(kept.split('dispatch-merge').length, 3);
  assert.match(r.archived, /^Arsiv\/notlar\/drop-[0-9a-f]{6}\.md$/);
  // and the archive record still sends each one back to notlar/drop.md
  fs.rmSync(path.join(root, 'notlar', 'drop.md'), { force: true });
  assert.equal((await ui.bulk({ action: 'restore', paths: [r.archived] })).done[0].path, 'notlar/drop.md');
}));

test('archive: when the archive record cannot be written, the note stays where it was', () => withUi(async ({ ui, root }) => {
  put(root, 'Arsiv/notlar/w.md', 'Older archived note');
  put(root, 'notlar/w.md', 'New note');
  fs.mkdirSync(path.join(root, 'Arsiv', '.dispatch-arsiv.json')); // a folder where the record file goes: every write fails
  const r = await ui.bulk({ action: 'archive', paths: ['notlar/w.md'] });
  assert.equal(r.done.length, 0); assert.match(r.failed[0].error, /archive record could not be written/);
  assert.equal(read(root, 'notlar/w.md'), 'New note');
  assert.deepEqual(fs.readdirSync(path.join(root, 'Arsiv', 'notlar')), ['w.md'], 'no stray archive copy');
  await assert.rejects(ui.merge({ keep: 'Ana/Core.md', drop: 'notlar/w.md' }), /archive record/);
  assert.equal(read(root, 'notlar/w.md'), 'New note'); assert.doesNotMatch(read(root, 'Ana/Core.md'), /New note/);
}));
