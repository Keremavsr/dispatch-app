const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path'), crypto = require('node:crypto');
const { spawnSync } = require('node:child_process');
const M = require('./vault-migrate.cjs');
const V = require('./vault.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-mig-'));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const rm = d => fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
const isLink = p => { try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; } };
const read = f => fs.readFileSync(f, 'utf8');
const jsonl = rows => rows.map(r => JSON.stringify(r)).join('\n') + '\n';
const hasGit = !spawnSync('git', ['--version']).error;
const slash = p => p.split(path.sep).join('/');

// Made-up data only: two workspaces, one with a beyin/ tracked by git, the global brain and both memories.
function world({ base = '', homeName = 'home', vaultName = 'Beyin' } = {}) {
  const root = tmp(), top = path.join(root, base), home = path.join(top, homeName), gdir = path.join(home, '.dispatch'), vault = path.join(top, vaultName);
  const sosyal = path.join(top, 'Projeler', 'Sosyal'), repo = path.join(top, 'Projeler', 'voxpeal'), chat = path.join(top, 'Chats', 'Chat 1');
  put(home, '.claude/beyin/Core.md', '# Core\n\nÖrnek kişi.\n');
  put(home, '.claude/beyin/Kurallar.md', '# Kurallar\n\n- Örnek kural.\n');
  put(home, '.claude/CLAUDE.md', '@~/.claude/beyin/Core.md\n');
  put(gdir, 'memory/global.jsonl', jsonl([{ type: 'entity', name: 'user', entityType: 'user', observations: ['Türkçe yazar'], summary: 'Türkçe', pinned: true, updatedAt: '2026-01-01T00:00:00.000Z' }]));
  put(gdir, 'memory-global.json', JSON.stringify({ budgetTokens: 900 }));
  put(sosyal, 'beyin/Core.md', '# Sosyal\n\nÖrnek proje.\n');
  put(sosyal, 'beyin/Kurallar.md', '# Kurallar\n\n- Örnek proje kuralı.\n');
  put(sosyal, 'CLAUDE.md', '@beyin/Core.md\n');
  put(sosyal, '.dispatch/memory/project.jsonl', jsonl([
    { type: 'entity', name: 'tur-zinciri', entityType: 'decision', observations: ['Turlar rastgele aralıklı', 'Sabit saat yok'], summary: 'Rastgele turlar', updatedAt: '2026-01-02T00:00:00.000Z' },
    { type: 'entity', name: 'Kurallar', entityType: 'convention', observations: ['Örnek proje kuralı.'], updatedAt: '2026-01-02T00:00:00.000Z' },
    { type: 'entity', name: 'eski-anahtar', entityType: 'note', observations: ['token: sahte-deger-123456'] },
    { type: 'entity', name: 'api_key=sahte-ad-777777', entityType: 'note', observations: ['ad gizli'] },
    { type: 'entity', name: 'baglanti', entityType: 'note', observations: ['zararsız'] },
    { type: 'relation', from: 'tur-zinciri', to: 'Kurallar', relationType: 'follows' },
    { type: 'relation', from: 'baglanti', to: 'Kurallar', relationType: 'password: sahte-gizli-999' },
  ]));
  put(repo, 'beyin/Core.md', '# Voxpeal\n\nDepodaki beyin.\n');
  fs.mkdirSync(chat, { recursive: true });
  put(gdir, 'workspaces.json', JSON.stringify([sosyal, repo, chat, path.join(top, 'yok')]));
  // a made-up Claude Code config: Sosyal known under its lower-case drive key with fields of its own, voxpeal not known yet
  const lowKey = slash(sosyal).replace(/^[A-Z]:/, d => d.toLowerCase());
  put(home, '.claude.json', JSON.stringify({ numStartups: 3, projects: { [lowKey]: { allowedTools: [], hasTrustDialogAccepted: true, hasClaudeMdExternalIncludesApproved: false }, 'Z:/baska/proje': { hasClaudeMdExternalIncludesApproved: false } } }, null, 2));
  if (hasGit) { spawnSync('git', ['init', '-q', repo]); spawnSync('git', ['-C', repo, 'add', 'beyin']); }
  else fs.mkdirSync(path.join(repo, '.git'));
  return { root, top, home, gdir, vault, sosyal, repo, chat };
}
const planOf = (w, extra = {}) => M.plan({ vault: w.vault, home: w.home, globalDir: w.gdir, ...extra });
// Everything under root: file hashes, folders, links; .git and the backup folder left out.
function snapshot(root, skip = []) {
  skip = [...skip, 'yedek', 'yedek-1', 'yedek-2', 'Beyin-yedek', 'state'];
  const out = {};
  const walk = (d, rel) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) {
    const r = rel ? `${rel}/${e.name}` : e.name, p = path.join(d, e.name);
    if (e.name === '.git' || skip.some(s => r === s || r.startsWith(`${s}/`))) continue;
    if (e.isSymbolicLink()) out[r] = `link:${fs.readlinkSync(p)}`;
    else if (e.isDirectory()) { out[`${r}/`] = 'dir'; walk(p, r); }
    else out[r] = crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');
  } };
  walk(root, ''); return out;
}
// Runs apply in a child process that exits at the given step and phase, like a crash or a closed app.
function cutAt(w, backup, { n, phase, forceCopy = false, when }) {
  const script = `const M = require(${JSON.stringify(path.join(__dirname, 'vault-migrate.cjs'))}); const a = JSON.parse(process.env.MIG);
    M.apply(M.plan(a.plan), { backupDir: a.backup, forceCopy: a.forceCopy, afterStep: (s, phase) => { if (${when || 's.n === a.n && phase === a.phase'}) process.exit(9); } });`;
  const r = spawnSync(process.execPath, ['-e', script], { env: { ...process.env, MIG: JSON.stringify({ plan: { vault: w.vault, home: w.home, globalDir: w.gdir }, backup, n, phase, forceCopy }) }, encoding: 'utf8' });
  return r;
}

test('plan: chosen path per project, secret-looking entries named masked, nothing written', () => {
  const w = world();
  try {
    const p = planOf(w);
    assert.deepEqual(p.projects.map(x => [x.name, x.mode]), [['Sosyal', 'move'], ['voxpeal', 'repo']]);
    const text = M.describe(p);
    assert.match(text, /Sosyal \(.*\): beyin\/ moves into the vault, junction left behind/);
    assert.match(text, /voxpeal \(.*\): beyin\/ stays in git, the vault links to it/);
    assert.match(text, /global brain \(~\/.claude\/beyin\) becomes the main companion folder/);
    // review 2, M6: the note as written (relations included) is checked, and the warning never shows the value
    assert.match(text, /\("eski-anahtar"\) looks like it holds/);
    assert.match(text, /\("baglanti"\) looks like it holds/);
    assert.match(text, /\("\[gizlendi\]"\) looks like it holds/);
    assert.doesNotMatch(text, /sahte-ad-777777|sahte-gizli-999|sahte-deger/);
    assert.equal(fs.existsSync(w.vault), false, 'a plan writes nothing');
  } finally { rm(w.root); }
});

test('apply then rollback: junctions keep old paths, memory becomes notes, later edits survive the undo', async () => {
  const w = world();
  try {
    put(w.sosyal, '.dispatch/memory-project.json', JSON.stringify({ instructionBlock: true }));
    const before = snapshot(w.top);
    const r = M.apply(planOf(w), { backupDir: path.join(w.root, 'Beyin-yedek') });
    assert.ok(isLink(path.join(w.home, '.claude', 'beyin')));
    assert.equal(read(path.join(w.home, '.claude', 'beyin', 'Core.md')), '# Core\n\nÖrnek kişi.\n');
    assert.ok(isLink(path.join(w.sosyal, 'beyin')));
    assert.ok(!isLink(path.join(w.repo, 'beyin')) && isLink(path.join(w.vault, 'projeler', 'voxpeal')));
    assert.deepEqual(V.readLinks(w.vault), { 'projeler/voxpeal': path.join(w.repo, 'beyin') });
    assert.deepEqual(fs.readdirSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza')).sort(), ['Kurallar.md', 'tur-zinciri.md']);
    assert.match(read(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md')), /- follows \[\[Kurallar\]\]/);
    assert.deepEqual(JSON.parse(read(path.join(w.gdir, 'memory-global.json'))), { budgetTokens: 900, vaultEnabled: true, vaultPath: w.vault, vaultCompanionDir: 'Ana', vaultLastManifest: r.journal });
    assert.match(read(path.join(w.sosyal, 'CLAUDE.md')), /^@beyin\/Core\.md\n\n<!-- dispatch-vault:start -->[\s\S]*projeler\/Sosyal\//);
    const v = V.open({ root: w.vault, stateDir: path.join(w.root, 'state') });
    assert.ok(v.search('depodaki beyin').some(h => h.path === 'projeler/voxpeal/Core.md'));
    const pairs = require('./vault-tools.cjs').audit(v, { min_shared: 2, threshold: 0.6 }).nearDuplicates.map(x => [x.a, x.b].sort().join(' | '));
    assert.ok(pairs.includes('projeler/Sosyal/Kurallar.md | projeler/Sosyal/hafiza/Kurallar.md'), pairs.join('\n'));
    v.close();
    // after the migration: an edit through the old path, a new note, an edit of a migrated entity note, a deleted note
    fs.appendFileSync(path.join(w.sosyal, 'beyin', 'Kurallar.md'), '- Göçten sonra eklendi.\n');
    put(w.vault, 'projeler/Sosyal/Yeni.md', '# Yeni\n');
    fs.appendFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md'), '- elle eklendi\n');
    fs.rmSync(path.join(w.vault, 'projeler', 'Sosyal', 'Core.md'));
    const back = M.rollback(r.journal);
    assert.equal(back.ok, true, back.problems.join('\n'));
    assert.match(read(path.join(w.sosyal, 'beyin', 'Kurallar.md')), /Göçten sonra eklendi/);
    assert.ok(fs.existsSync(path.join(w.sosyal, 'beyin', 'Yeni.md')), 'a note added in the vault comes back with the folder');
    assert.equal(read(path.join(w.sosyal, 'beyin', 'Core.md')), '# Sosyal\n\nÖrnek proje.\n', 'a note deleted after the move comes back from the backup');
    assert.deepEqual(back.fromBackup, [path.join(w.sosyal, 'beyin', 'Core.md')]);
    assert.equal(back.archived.length, 1); assert.match(read(back.archived[0].copy), /elle eklendi/);
    // everything else is exactly as before; the edits made after the migration are the only differences
    const after = snapshot(w.top, ['Beyin']);
    const changed = Object.keys({ ...before, ...after }).filter(k => before[k] !== after[k]).sort();
    assert.deepEqual(changed, ['Projeler/Sosyal/beyin/Kurallar.md', 'Projeler/Sosyal/beyin/Yeni.md']);
    const again = M.rollback(r.journal);
    assert.equal(again.already, true); assert.deepEqual(again.restored, []);
  } finally { rm(w.root); }
});

// Review 1 and 2, K1: a cut at any point of any step rolls back to exactly the state before the migration.
test('a migration cut off before or after any journal step rolls back to exactly where it started', () => {
  const count = (() => { const w = world(); try { return M.apply(planOf(w), { backupDir: path.join(w.root, 'yedek') }).steps; } finally { rm(w.root); } })();
  assert.ok(count > 20, `${count} steps`);
  for (let n = 1; n <= count; n++) for (const phase of ['logged', 'applied']) {
    const w = world();
    try {
      const before = snapshot(w.top), backup = path.join(w.root, 'yedek');
      const r = cutAt(w, backup, { n, phase });
      assert.equal(r.status, 9, `step ${n} ${phase}: ${r.stderr}`);
      const back = M.rollback(path.join(backup, 'journal.json'));
      assert.equal(back.ok, true, `step ${n} ${phase}: ${back.problems.join('\n')}`);
      assert.deepEqual(snapshot(w.top), before, `step ${n} ${phase}`);
      assert.equal(M.rollback(path.join(backup, 'journal.json')).already, true);
    } finally { rm(w.root); }
  }
});

// Review 2, K1: a copy to another disk cut off after the checked copy, after it took the target's place, and
// halfway through removing the source; edits made in the vault after the cut are kept.
for (const phase of ['copied', 'promoted', 'deleting']) {
  test(`a move to another disk cut off (${phase}) rolls back without losing a file`, () => {
    const w = world();
    try {
      const before = snapshot(w.top), backup = path.join(w.root, 'yedek');
      const r = cutAt(w, backup, { forceCopy: true, phase: phase === 'deleting' ? 'promoted' : phase, when: "s.type === 'move' && s.n <= 3 && phase === a.phase" });
      assert.equal(r.status, 9, r.stderr);
      const from = path.join(w.home, '.claude', 'beyin'), to = path.join(w.vault, 'Ana');
      if (phase === 'deleting') fs.rmSync(path.join(from, 'Core.md')); // the source half removed
      if (phase !== 'copied') fs.appendFileSync(path.join(to, 'Kurallar.md'), '- kesintiden sonra kasada yazıldı\n');
      const back = M.rollback(path.join(backup, 'journal.json'));
      assert.equal(back.ok, true, back.problems.join('\n'));
      assert.ok(!isLink(from));
      assert.equal(read(path.join(from, 'Core.md')), '# Core\n\nÖrnek kişi.\n');
      if (phase === 'copied') assert.deepEqual(snapshot(w.top), before);
      else assert.match(read(path.join(from, 'Kurallar.md')), /kesintiden sonra kasada yazıldı/, 'the vault side wins, with its later edit');
      assert.equal(fs.existsSync(to), false);
    } finally { rm(w.root); }
  });
}

// Review 2, new critical: a setting saved after the cut is archived, never silently replaced.
test('a file changed after a cut-off write is archived before the old content comes back', () => {
  const w = world();
  try {
    const backup = path.join(w.root, 'yedek'), settings = path.join(w.gdir, 'memory-global.json');
    const r = cutAt(w, backup, { phase: 'applied', when: `s.type === 'file' && s.path.endsWith('memory-global.json') && phase === a.phase` });
    assert.equal(r.status, 9, r.stderr);
    fs.writeFileSync(settings, JSON.stringify({ budgetTokens: 1500, vaultEnabled: true }));
    const back = M.rollback(path.join(backup, 'journal.json'));
    assert.equal(back.ok, true);
    assert.deepEqual(JSON.parse(read(settings)), { budgetTokens: 900 });
    assert.equal(back.archived.length, 1);
    assert.deepEqual(JSON.parse(read(back.archived[0].copy)), { budgetTokens: 1500, vaultEnabled: true });
  } finally { rm(w.root); }
});

// Review 2, M2: every restore checks the backup; a missing or broken one is reported by name.
// Review 2 and 3, M2: every restore is checked against its backup; a step that could not be finished stays open,
// is reported on every call and is finished by a later call once its backup is repaired.
test('an undo step whose backup is broken stays open until a later undo finishes it', () => {
  const w = world();
  try {
    const original = read(path.join(w.gdir, 'memory-global.json'));
    const r = M.apply(planOf(w), { backupDir: path.join(w.root, 'yedek') });
    const j = JSON.parse(read(r.journal));
    // review 3 repro: the moved Core.md deleted in the vault, its backup damaged
    const move = j.steps.find(s => s.type === 'move' && s.from === path.join(w.sosyal, 'beyin'));
    fs.rmSync(path.join(w.vault, 'projeler', 'Sosyal', 'Core.md'));
    const good = read(path.join(move.backup, 'Core.md'));
    fs.writeFileSync(path.join(move.backup, 'Core.md'), 'bozuk');
    const core = path.join(w.sosyal, 'beyin', 'Core.md');
    for (const round of [1, 2]) {
      const back = M.rollback(r.journal);
      assert.equal(back.ok, false, `round ${round}`); assert.equal(back.already, false);
      assert.ok(back.problems.some(p => p.includes(core)), back.problems.join('\n'));
      assert.equal(fs.existsSync(core), false);
      // the settings that lead the app to this journal are undone last, so Undo stays reachable
      assert.equal(JSON.parse(read(path.join(w.gdir, 'memory-global.json'))).vaultLastManifest, r.journal, `round ${round}`);
    }
    fs.writeFileSync(path.join(move.backup, 'Core.md'), good);
    const fixed = M.rollback(r.journal);
    assert.equal(fixed.ok, true, fixed.problems.join('\n'));
    assert.equal(read(core), '# Sosyal\n\nÖrnek proje.\n');
    assert.equal(read(path.join(w.gdir, 'memory-global.json')), original);
    assert.equal(M.rollback(r.journal).already, true);
  } finally { rm(w.root); }
});

test('both places of a moved folder gone: rebuilt from the backup, a broken backup file named and left open', () => {
  const w = world();
  try {
    const r = M.apply(planOf(w), { backupDir: path.join(w.root, 'yedek') });
    const j = JSON.parse(read(r.journal));
    const move = j.steps.find(s => s.type === 'move' && s.from === path.join(w.sosyal, 'beyin'));
    fs.rmSync(path.join(w.vault, 'projeler', 'Sosyal'), { recursive: true });
    fs.writeFileSync(path.join(move.backup, 'Kurallar.md'), 'bozuk');
    const back = M.rollback(r.journal);
    assert.equal(back.ok, false);
    assert.equal(read(path.join(w.sosyal, 'beyin', 'Core.md')), '# Sosyal\n\nÖrnek proje.\n', 'the good file came back from the backup');
    assert.equal(fs.existsSync(path.join(w.sosyal, 'beyin', 'Kurallar.md')), false, 'the damaged one is not restored');
    assert.ok(back.problems.some(p => p.includes(path.join(w.sosyal, 'beyin', 'Kurallar.md'))), back.problems.join('\n'));
    assert.match(read(path.join(w.gdir, 'memory-global.json')), /vaultLastManifest/);
  } finally { rm(w.root); }
});

test('a broken backup of the settings file itself: named, the settings left as they are', () => {
  const w = world();
  try {
    const r = M.apply(planOf(w), { backupDir: path.join(w.root, 'yedek') });
    const setting = JSON.parse(read(r.journal)).steps.find(s => s.marker);
    assert.equal(setting.path, path.join(w.gdir, 'memory-global.json'));
    fs.writeFileSync(setting.before.backup, 'bozuk');
    const back = M.rollback(r.journal);
    assert.equal(back.ok, false);
    assert.ok(back.problems.some(p => p.includes('memory-global.json')), back.problems.join('\n'));
    assert.equal(JSON.parse(read(path.join(w.gdir, 'memory-global.json'))).vaultLastManifest, r.journal);
    assert.ok(!isLink(path.join(w.sosyal, 'beyin')), 'everything else is undone');
    assert.equal(M.rollback(r.journal).ok, false, 'and it is reported again');
  } finally { rm(w.root); }
});

test('rollback refuses a journal of another version or format, with nothing changed', () => {
  const w = world();
  try {
    const r = M.apply(planOf(w), { backupDir: path.join(w.root, 'yedek') });
    const j = JSON.parse(read(r.journal)), before = snapshot(w.top);
    fs.writeFileSync(r.journal, JSON.stringify({ ...j, version: 2 }));
    assert.throws(() => M.rollback(r.journal), /Unknown vault migration journal version "2".*version 3 only; this journal belongs to an earlier development build.*Nothing was changed\./);
    fs.writeFileSync(r.journal, JSON.stringify({ ...j, version: 4 }));
    assert.throws(() => M.rollback(r.journal), /version "4".*version 3 only\. Nothing was changed\./);
    for (const version of [1, 2]) {
      fs.writeFileSync(r.journal, JSON.stringify({ version, vault: w.vault, ops: [] }));
      assert.throws(() => M.rollback(r.journal), new RegExp(`Not a vault migration journal.*manifest \\(version ${version}\\) of an earlier development build.*Nothing was changed\\.`));
    }
    fs.writeFileSync(r.journal, '{}');
    assert.throws(() => M.rollback(r.journal), /Not a vault migration journal/);
    assert.deepEqual(snapshot(w.top), before);
  } finally { rm(w.root); }
});

// Review 1 and 2, M1: occupied targets block in the plan, and a blocked workspace stays unmapped in vault mode.
test('plan checks every target; a blocked workspace stays unmapped and never sees the occupied folder', () => {
  const w = world();
  try {
    put(w.vault, 'Ana/Arsiv/eski.md', '# eski\n');
    put(w.vault, 'projeler/Sosyal/Core.md', '# Başkasının\n\nBAŞKA-PROJENİN-ÇEKİRDEĞİ\n');
    put(w.vault, 'projeler/voxpeal/Baska.md', '# başka\n');
    const p = planOf(w);
    assert.deepEqual(p.projects.map(x => [x.name, x.mode]), [['Sosyal', 'blocked'], ['voxpeal', 'blocked']]);
    assert.ok(!p.steps.some(s => s.type === 'move' || s.type === 'link'), 'nothing moves into an occupied folder');
    assert.ok(!p.steps.some(s => s.type === 'setting' && s.patch.vaultProject), 'a blocked workspace is not mapped');
    assert.match(p.warnings.join('\n'), /Ana already has files; ~\/.claude\/beyin is not moved/);
    assert.match(p.warnings.join('\n'), /Sosyal: .* already has files, so beyin\/ is not moved or linked\. The workspace stays unmapped/);
    const bound = planOf(w, { bindExisting: true });
    assert.deepEqual(bound.steps.filter(s => s.type === 'setting' && s.patch.vaultProject).map(s => s.patch.vaultProject), ['Sosyal', 'voxpeal']);
    assert.match(M.describe(bound), /workspace mapped to projeler\/Sosyal \(the folder already there\)/);
    M.apply(p, { backupDir: path.join(w.root, 'yedek') });
    assert.ok(!isLink(path.join(w.home, '.claude', 'beyin')) && !isLink(path.join(w.sosyal, 'beyin')));
    // vault mode is on now; the Sosyal workspace has no mapping, so the prompt shows no project notes
    const m = require('./memory.cjs').create({ globalDir: w.gdir, projectDir: path.join(w.sosyal, '.dispatch') });
    assert.ok(m.vault);
    const text = m.promptText({ provider: 'codex' });
    assert.doesNotMatch(text, /BAŞKA-PROJENİN-ÇEKİRDEĞİ/);
    assert.match(text, /this workspace is not mapped to a vault project/);
    assert.throws(() => m.scopesFor('project'), /not mapped to a vault project/);
    m.vault.close();
  } finally { rm(w.root); }
});

test('apply refuses a backup folder inside the vault or a project, and a target filled after planning, with nothing changed', () => {
  const w = world();
  try {
    const p = planOf(w);
    assert.throws(() => M.apply(p, { backupDir: path.join(w.vault, 'yedek') }), /Nothing was changed:[\s\S]*overlaps/);
    assert.throws(() => M.apply(p, { backupDir: path.join(w.sosyal, 'yedek') }), /overlaps/);
    put(w.vault, 'projeler/Sosyal/Sonradan.md', '# sonradan\n');
    assert.throws(() => M.apply(p, { backupDir: path.join(w.root, 'yedek') }), /Sosyal is not empty/);
    assert.equal(fs.existsSync(path.join(w.root, 'yedek')), false);
    assert.ok(!isLink(path.join(w.home, '.claude', 'beyin')), 'the global brain did not move');
  } finally { rm(w.root); }
});

test('rollback copies never overwrite each other', () => {
  const w = world();
  try {
    const copies = [];
    for (const round of [1, 2]) {
      const r = M.apply(planOf(w), { backupDir: path.join(w.root, `yedek-${round}`) });
      fs.appendFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md'), `- tur ${round}\n`);
      const back = M.rollback(r.journal);
      assert.equal(back.archived.length, 1); copies.push(back.archived[0].copy);
    }
    assert.notEqual(path.dirname(copies[0]), path.dirname(copies[1]));
    assert.match(read(copies[0]), /- tur 1\n$/); assert.match(read(copies[1]), /- tur 2\n$/);
  } finally { rm(w.root); }
});

// Review 1 and 2, L1: without junctions, imports are rewritten with the same parser Dispatch reads them with,
// spaces included (escaped as "\ "), in relative, ~ and absolute forms.
test('without junctions: @imports rewritten with the shared parser, spaces kept, rollback restores them', () => {
  const w = world({ base: 'Çalışma alanı', homeName: 'ev dizini', vaultName: 'Beyin Kasası' });
  try {
    const esc = p => slash(p).replace(/ /g, '\\ ');
    const globalClaude = `@~/.claude/beyin/Core.md\n@${esc(path.join(w.home, '.claude', 'beyin', 'Kurallar.md'))}\n\`\`\`\n@~/.claude/beyin/Core.md\n\`\`\`\n@~/.claude/beyin/Yok.md\n`;
    put(w.home, '.claude/CLAUDE.md', globalClaude);
    const r = M.apply(planOf(w, { workspaces: [w.sosyal] }), { backupDir: path.join(w.root, 'yedek'), noLinks: true });
    assert.ok(!isLink(path.join(w.sosyal, 'beyin')));
    assert.match(read(path.join(w.sosyal, 'beyin', 'TASINDI.md')), /Bu klasörün dosyaları kasada/);
    const ana = esc(path.join(w.vault, 'Ana'));
    assert.equal(read(path.join(w.sosyal, 'CLAUDE.md')), `@${esc(path.join(w.vault, 'projeler', 'Sosyal'))}/Core.md\n`);
    assert.equal(read(path.join(w.home, '.claude', 'CLAUDE.md')), `@${ana}/Core.md\n@${ana}/Kurallar.md\n\`\`\`\n@~/.claude/beyin/Core.md\n\`\`\`\n@~/.claude/beyin/Yok.md\n`);
    // Dispatch's own reader finds the rewritten imports
    const found = require('./vault-context.cjs').claudeImports([path.join(w.sosyal, 'CLAUDE.md'), path.join(w.home, '.claude', 'CLAUDE.md')], w.home);
    for (const f of [path.join(w.vault, 'projeler', 'Sosyal', 'Core.md'), path.join(w.vault, 'Ana', 'Core.md'), path.join(w.vault, 'Ana', 'Kurallar.md')]) assert.ok(found.has(fs.realpathSync(f).toLowerCase()), f);
    assert.equal(M.rollback(r.journal).ok, true);
    assert.equal(read(path.join(w.sosyal, 'CLAUDE.md')), '@beyin/Core.md\n');
    assert.equal(read(path.join(w.home, '.claude', 'CLAUDE.md')), globalClaude);
    assert.deepEqual(fs.readdirSync(path.join(w.sosyal, 'beyin')).sort(), ['Core.md', 'Kurallar.md']);
  } finally { rm(w.root); }
});

test('CLI: dry run by default', () => {
  const w = world();
  try {
    const r = spawnSync(process.execPath, [path.join(__dirname, 'vault-migrate.cjs'), '--vault', w.vault, '--home', w.home, '--global-dir', w.gdir], { encoding: 'utf8' });
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /Dry run: nothing was changed/);
    assert.equal(fs.existsSync(w.vault), false);
  } finally { rm(w.root); }
});

test('a second run for one more workspace leaves notes of the first run as they are, no name-2.md copies', () => {
  const w = world();
  try {
    const extra = path.join(w.top, 'Projeler', 'Kanal');
    put(extra, 'beyin/Core.md', '# Kanal\n\nÖrnek ikinci proje.\n');
    M.apply(planOf(w), { backupDir: path.join(w.root, 'yedek-1') });
    const second = planOf(w, { workspaces: [extra] });
    assert.ok(!second.steps.some(s => s.type === 'entities'), JSON.stringify(second.steps.map(s => s.why)));
    M.apply(second, { backupDir: path.join(w.root, 'yedek-2') });
    assert.deepEqual(fs.readdirSync(path.join(w.vault, 'Ana', 'hafiza')), ['user.md']);
    assert.ok(isLink(path.join(extra, 'beyin')));
  } finally { rm(w.root); }
});

// 12 Dec 2026, real install: beyin/ became a junction into the vault and Claude Code silently skipped the
// @beyin/ imports, since ~/.claude.json had not approved imports from outside the project.
const APPROVE = { hasClaudeMdExternalIncludesApproved: true, hasClaudeMdExternalIncludesWarningShown: true };
const upKey = p => slash(p).replace(/^[a-z]:/, d => d.toUpperCase()), lowKey = p => slash(p).replace(/^[A-Z]:/, d => d.toLowerCase());
test('Claude Code approval: set for every linked project, other fields and projects kept, undone exactly', () => {
  const w = world(), cfg = path.join(w.home, '.claude.json');
  try {
    const p = planOf(w), st = p.steps.find(s => s.type === 'claude-approval');
    assert.ok(st, 'the approval is a step of the plan');
    assert.match(M.describe(p), /Claude Code: CLAUDE\.md imports from outside the project approved in ~\/\.claude\.json for Sosyal, voxpeal/);
    assert.deepEqual(st.workspaces, [w.sosyal, w.repo], 'only projects whose beyin/ is linked, never the chat folder');
    const r = M.apply(p, { backupDir: path.join(w.root, 'yedek') });
    const after = JSON.parse(read(cfg));
    assert.equal(after.numStartups, 3);
    assert.deepEqual(after.projects['Z:/baska/proje'], { hasClaudeMdExternalIncludesApproved: false }, 'another project is not touched');
    const sosyalKeys = Object.keys(after.projects).filter(k => k.toLowerCase() === slash(w.sosyal).toLowerCase());
    assert.deepEqual(sosyalKeys, [lowKey(w.sosyal)], 'the existing entry is updated, no second one added');
    assert.deepEqual(after.projects[lowKey(w.sosyal)], { allowedTools: [], hasTrustDialogAccepted: true, ...APPROVE });
    assert.deepEqual(after.projects[upKey(w.repo)], APPROVE, 'a missing entry is added under the upper-case drive key');
    assert.ok(!fs.readdirSync(w.home).some(f => f.endsWith('.tmp')), 'no temporary file left');
    // Claude Code writes on after the migration: a field of its own in the added entry, another project
    after.projects[lowKey(w.sosyal)].lastCost = 1; after.projects['Y:/yeni'] = { x: 1 };
    fs.writeFileSync(cfg, JSON.stringify(after, null, 2));
    const back = M.rollback(r.journal);
    assert.equal(back.ok, true, back.problems.join('\n'));
    const undone = JSON.parse(read(cfg));
    assert.deepEqual(undone.projects[lowKey(w.sosyal)], { allowedTools: [], hasTrustDialogAccepted: true, hasClaudeMdExternalIncludesApproved: false, lastCost: 1 }, 'old values back, an absent field removed, later fields kept');
    assert.equal(undone.projects[upKey(w.repo)], undefined, 'the added entry is removed');
    assert.deepEqual(undone.projects['Y:/yeni'], { x: 1 });
  } finally { rm(w.root); }
});

test('Claude Code approval: both drive-letter forms updated; already approved means no step', { skip: process.platform !== 'win32' && 'drive letters are Windows only' }, () => {
  const w = world(), cfg = path.join(w.home, '.claude.json');
  try {
    fs.writeFileSync(cfg, JSON.stringify({ projects: { [upKey(w.sosyal)]: { a: 1 }, [lowKey(w.sosyal)]: { b: 2, hasClaudeMdExternalIncludesWarningShown: false }, [upKey(w.repo)]: { ...APPROVE } } }, null, 2) + '\n');
    const before = read(cfg);
    const p = planOf(w), r = M.apply(p, { backupDir: path.join(w.root, 'yedek') });
    const after = JSON.parse(read(cfg));
    assert.deepEqual(after.projects[upKey(w.sosyal)], { a: 1, ...APPROVE });
    assert.deepEqual(after.projects[lowKey(w.sosyal)], { b: 2, ...APPROVE });
    assert.deepEqual(after.projects[upKey(w.repo)], APPROVE);
    assert.equal(Object.keys(after.projects).length, 3);
    assert.deepEqual(JSON.parse(read(r.journal)).steps.find(s => s.type === 'claude-approval').changes.map(c => c.key), [upKey(w.sosyal), lowKey(w.sosyal)], 'an approved project is not in the journal');
    assert.equal(M.rollback(r.journal).ok, true);
    assert.equal(read(cfg), before, 'byte for byte, final newline included');
    fs.writeFileSync(cfg, JSON.stringify({ projects: { [upKey(w.sosyal)]: APPROVE, [upKey(w.repo)]: APPROVE } }));
    assert.ok(!planOf(w).steps.some(s => s.type === 'claude-approval'), 'nothing to approve, no step');
  } finally { rm(w.root); }
});

test('Claude Code approval: a missing or broken ~/.claude.json is left alone, with a warning', () => {
  for (const kind of ['missing', 'broken', 'broken at apply']) {
    const w = world(), cfg = path.join(w.home, '.claude.json');
    try {
      if (kind === 'missing') fs.rmSync(cfg); else if (kind === 'broken') fs.writeFileSync(cfg, '{ "projects": { yarım');
      const p = planOf(w);
      if (kind !== 'broken at apply') {
        assert.ok(!p.steps.some(s => s.type === 'claude-approval'), kind);
        assert.match(p.warnings.join('\n'), kind === 'missing' ? /\.claude\.json: it does not exist, so it is left as it is/ : /\.claude\.json: it is not valid JSON, so it is left as it is/);
      } else fs.writeFileSync(cfg, '{ "projects": { yarım'); // broken between plan and apply
      const r = M.apply(p, { backupDir: path.join(w.root, 'yedek') });
      if (kind === 'missing') assert.equal(fs.existsSync(cfg), false, 'no file is created');
      else assert.equal(read(cfg), '{ "projects": { yarım', `${kind}: not touched`);
      if (kind === 'broken at apply') assert.match(r.warnings.join('\n'), /not valid JSON; left as it is/);
      assert.equal(M.rollback(r.journal).ok, true, kind);
    } finally { rm(w.root); }
  }
});
