const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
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
function world() {
  const root = tmp(), home = path.join(root, 'home'), gdir = path.join(home, '.dispatch'), vault = path.join(root, 'Beyin');
  const sosyal = path.join(root, 'Projeler', 'Sosyal'), repo = path.join(root, 'Projeler', 'voxpeal'), chat = path.join(root, 'Chats', 'Chat 1');
  put(home, '.claude/beyin/Core.md', '# Core\n\nÖrnek kişi.\n');
  put(home, '.claude/beyin/Kurallar.md', '# Kurallar\n\n- Örnek kural.\n');
  put(home, '.claude/CLAUDE.md', '@~/.claude/beyin/Core.md\n');
  put(gdir, 'memory/global.jsonl', jsonl([{ type: 'entity', name: 'user', entityType: 'user', observations: ['Türkçe yazar'], summary: 'Türkçe', pinned: true }]));
  put(sosyal, 'beyin/Core.md', '# Sosyal\n\nÖrnek proje.\n');
  put(sosyal, 'beyin/Kurallar.md', '# Kurallar\n\n- Örnek proje kuralı.\n');
  put(sosyal, 'CLAUDE.md', '@beyin/Core.md\n');
  put(sosyal, '.dispatch/memory/project.jsonl', jsonl([
    { type: 'entity', name: 'tur-zinciri', entityType: 'decision', observations: ['Turlar rastgele aralıklı', 'Sabit saat yok'], summary: 'Rastgele turlar' },
    { type: 'entity', name: 'Kurallar', entityType: 'convention', observations: ['Örnek proje kuralı.'] },
    { type: 'entity', name: 'eski-anahtar', entityType: 'note', observations: ['token: sahte-deger-123456'] },
    { type: 'relation', from: 'tur-zinciri', to: 'Kurallar', relationType: 'follows' },
  ]));
  put(repo, 'beyin/Core.md', '# Voxpeal\n\nDepodaki beyin.\n');
  fs.mkdirSync(chat, { recursive: true });
  put(gdir, 'workspaces.json', JSON.stringify([sosyal, repo, chat, path.join(root, 'yok')]));
  if (hasGit) { spawnSync('git', ['init', '-q', repo]); spawnSync('git', ['-C', repo, 'add', 'beyin']); }
  else fs.mkdirSync(path.join(repo, '.git'));
  return { root, home, gdir, vault, sosyal, repo, chat };
}
const planOf = (w, extra = {}) => M.plan({ vault: w.vault, home: w.home, globalDir: w.gdir, ...extra });

test('plan: chosen path per project, nothing written', () => {
  const w = world();
  try {
    const p = planOf(w);
    assert.deepEqual(p.projects.map(x => [x.name, x.mode]), [['Sosyal', 'move'], ['voxpeal', 'repo']]);
    const text = M.describe(p);
    assert.match(text, /Sosyal \(.*\): beyin\/ moves into the vault, junction left behind/);
    assert.match(text, /voxpeal \(.*\): beyin\/ stays in git, the vault links to it/);
    assert.match(text, /global brain \(~\/.claude\/beyin\) becomes the main companion folder/);
    assert.match(text, /"eski-anahtar" looks like it holds a password, token or key; it stays only in/);
    assert.equal(fs.existsSync(w.vault), false, 'a plan writes nothing');
    assert.equal(isLink(path.join(w.sosyal, 'beyin')), false);
  } finally { rm(w.root); }
});

test('apply then rollback: junctions keep old paths, memory becomes notes, later edits survive the undo', async () => {
  const w = world();
  try {
    put(w.sosyal, '.dispatch/memory-project.json', JSON.stringify({ instructionBlock: true }));
    const r = M.apply(planOf(w), { backupDir: path.join(w.root, 'Beyin-yedek') });
    // global brain moved, old path is a junction, @imports still resolve
    assert.ok(isLink(path.join(w.home, '.claude', 'beyin')));
    assert.equal(read(path.join(w.home, '.claude', 'beyin', 'Core.md')), '# Core\n\nÖrnek kişi.\n');
    assert.ok(fs.existsSync(path.join(w.vault, 'Ana', 'Core.md')) && !isLink(path.join(w.vault, 'Ana')));
    // workspace beyin moved and linked back
    assert.ok(isLink(path.join(w.sosyal, 'beyin')));
    assert.equal(read(path.join(w.vault, 'projeler', 'Sosyal', 'Kurallar.md')), '# Kurallar\n\n- Örnek proje kuralı.\n');
    // git-tracked beyin stays; the vault links to it and trusts that link
    assert.ok(!isLink(path.join(w.repo, 'beyin')) && isLink(path.join(w.vault, 'projeler', 'voxpeal')));
    assert.deepEqual(V.readLinks(w.vault), { 'projeler/voxpeal': path.join(w.repo, 'beyin') });
    // every memory entity is a note, even the one a brain file repeats; the secret-looking one is not
    assert.deepEqual(fs.readdirSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza')).sort(), ['Kurallar.md', 'tur-zinciri.md']);
    assert.match(read(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md')), /- follows \[\[Kurallar\]\]/);
    assert.ok(fs.existsSync(path.join(w.vault, 'Ana', 'hafiza', 'user.md')));
    // settings: vault on with the undo list, workspaces bound, the instruction block written by the migration
    assert.deepEqual(JSON.parse(read(path.join(w.gdir, 'memory-global.json'))), { vaultEnabled: true, vaultPath: w.vault, vaultCompanionDir: 'Ana', vaultLastManifest: r.manifest });
    assert.equal(JSON.parse(read(path.join(w.repo, '.dispatch', 'memory-project.json'))).vaultProject, 'voxpeal');
    assert.match(read(path.join(w.sosyal, 'CLAUDE.md')), /^@beyin\/Core\.md\n\n<!-- dispatch-vault:start -->[\s\S]*projeler\/Sosyal\//);
    // the vault works: index follows the trusted link, the audit lists the repeated entity
    const v = V.open({ root: w.vault, stateDir: path.join(w.root, 'state') });
    assert.ok(v.search('depodaki beyin').some(h => h.path === 'projeler/voxpeal/Core.md'));
    const pairs = require('./vault-tools.cjs').audit(v, { min_shared: 2, threshold: 0.6 }).nearDuplicates.map(x => [x.a, x.b].sort().join(' | '));
    assert.ok(pairs.includes('projeler/Sosyal/Kurallar.md | projeler/Sosyal/hafiza/Kurallar.md'), pairs.join('\n'));
    v.close();
    assert.ok(fs.existsSync(path.join(w.sosyal, '.dispatch', 'memory', 'project.jsonl')), 'the old JSONL stays');
    assert.equal(JSON.parse(read(r.manifest)).done, true);
    // after the migration: an edit through the old path, a new note, an edit of a migrated entity note, a deleted note
    fs.appendFileSync(path.join(w.sosyal, 'beyin', 'Kurallar.md'), '- Göçten sonra eklendi.\n');
    put(w.vault, 'projeler/Sosyal/Yeni.md', '# Yeni\n');
    fs.appendFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md'), '- elle eklendi\n');
    fs.rmSync(path.join(w.vault, 'projeler', 'Sosyal', 'Core.md'));
    const back = M.rollback(r.manifest);
    assert.ok(!isLink(path.join(w.sosyal, 'beyin')) && fs.statSync(path.join(w.sosyal, 'beyin')).isDirectory());
    assert.match(read(path.join(w.sosyal, 'beyin', 'Kurallar.md')), /Göçten sonra eklendi/);
    assert.ok(fs.existsSync(path.join(w.sosyal, 'beyin', 'Yeni.md')), 'a note added in the vault comes back with the folder');
    assert.equal(read(path.join(w.sosyal, 'beyin', 'Core.md')), '# Sosyal\n\nÖrnek proje.\n', 'a note deleted after the move comes back from the backup');
    assert.deepEqual(back.fromBackup, [path.join(w.sosyal, 'beyin', 'Core.md')]);
    assert.ok(!fs.existsSync(path.join(w.sosyal, 'beyin', 'hafiza', 'Kurallar.md')), 'unchanged migrated notes are removed');
    assert.equal(back.kept.length, 1); assert.match(read(back.kept[0].copy), /elle eklendi/);
    assert.ok(!isLink(path.join(w.home, '.claude', 'beyin')) && fs.existsSync(path.join(w.home, '.claude', 'beyin', 'Core.md')));
    assert.ok(!isLink(path.join(w.vault, 'projeler', 'voxpeal')) && fs.existsSync(path.join(w.repo, 'beyin', 'Core.md')), 'the repo is untouched');
    assert.equal(fs.existsSync(path.join(w.gdir, 'memory-global.json')), false, 'a settings file the migration created is removed');
    assert.equal(read(path.join(w.sosyal, 'CLAUDE.md')), '@beyin/Core.md\n', 'CLAUDE.md is back byte for byte');
    assert.deepEqual(JSON.parse(read(path.join(w.sosyal, '.dispatch', 'memory-project.json'))), { instructionBlock: true });
    // rollback again: nothing left to do, no error
    const again = M.rollback(r.manifest);
    assert.equal(again.already, true); assert.deepEqual(again.restored, []);
  } finally { rm(w.root); }
});

// Review K1: the process dies right after a folder moved, before the manifest marks the step done.
for (const [label, opts] of [['after the rename', { stage: 'done' }], ['after a copy to another disk, before the source is removed', { stage: 'copied', forceCopy: true }]]) {
  test(`a migration cut off ${label} rolls back to the old folders`, () => {
    const w = world();
    try {
      const backup = path.join(w.root, 'yedek');
      const script = `const M = require(${JSON.stringify(path.join(__dirname, 'vault-migrate.cjs'))}); const a = JSON.parse(process.env.MIG);
        M.apply(M.plan(a.plan), { backupDir: a.backup, forceCopy: a.forceCopy, afterOp: (op, stage) => { if (op.type === 'move' && stage === a.stage) process.exit(9); } });`;
      const r = spawnSync(process.execPath, ['-e', script], { env: { ...process.env, MIG: JSON.stringify({ plan: { vault: w.vault, home: w.home, globalDir: w.gdir }, backup, ...opts }) }, encoding: 'utf8' });
      assert.equal(r.status, 9, r.stderr);
      const m = JSON.parse(read(path.join(backup, 'manifest.json')));
      assert.deepEqual(m.ops.filter(o => o.type === 'move').map(o => o.state), ['pending'], 'the move is in the manifest before it finished');
      if (opts.forceCopy) assert.ok(fs.existsSync(path.join(w.home, '.claude', 'beyin', 'Core.md')) && fs.existsSync(path.join(w.vault, 'Ana', 'Core.md')), 'both copies exist at the cut');
      else assert.equal(fs.existsSync(path.join(w.home, '.claude', 'beyin')), false, 'the old folder is gone at the cut');
      M.rollback(path.join(backup, 'manifest.json'));
      assert.ok(!isLink(path.join(w.home, '.claude', 'beyin')));
      assert.equal(read(path.join(w.home, '.claude', 'beyin', 'Core.md')), '# Core\n\nÖrnek kişi.\n');
      assert.deepEqual(fs.readdirSync(path.join(w.home, '.claude', 'beyin')).sort(), ['Core.md', 'Kurallar.md']);
      assert.equal(fs.existsSync(path.join(w.vault, 'Ana')), false);
      assert.equal(M.rollback(path.join(backup, 'manifest.json')).already, true);
    } finally { rm(w.root); }
  });
}

// Review M1: targets that already have files are found by the plan, not halfway through apply.
test('plan checks every target: occupied folders block, and binding to one is an explicit choice', () => {
  const w = world();
  try {
    put(w.vault, 'Ana/Arsiv/eski.md', '# eski\n');
    put(w.vault, 'projeler/Sosyal/Var.md', '# var\n');
    put(w.vault, 'projeler/voxpeal/Baska.md', '# başka\n');
    const p = planOf(w);
    assert.deepEqual(p.projects.map(x => [x.name, x.mode]), [['Sosyal', 'blocked'], ['voxpeal', 'blocked']]);
    assert.ok(!p.steps.some(s => s.type === 'move' || s.type === 'link'), 'nothing moves into an occupied folder');
    assert.ok(!p.steps.some(s => s.type === 'setting' && s.patch.vaultProject), 'a blocked workspace is not bound');
    assert.match(p.warnings.join('\n'), /Ana already has files; ~\/.claude\/beyin is not moved/);
    assert.match(p.warnings.join('\n'), /Sosyal: .* already has files, so beyin\/ is not moved\. The workspace is not bound/);
    assert.match(p.warnings.join('\n'), /voxpeal: .* already has files, so beyin\/ cannot be linked/);
    const bound = planOf(w, { bindExisting: true });
    assert.deepEqual(bound.steps.filter(s => s.type === 'setting' && s.patch.vaultProject).map(s => s.patch.vaultProject), ['Sosyal', 'voxpeal']);
    assert.match(M.describe(bound), /workspace bound to projeler\/Sosyal \(the folder already there\)/);
    // apply on the plain plan: the global brain and the workspace folders stay as they are
    M.apply(p, { backupDir: path.join(w.root, 'yedek') });
    assert.ok(!isLink(path.join(w.home, '.claude', 'beyin')) && !isLink(path.join(w.sosyal, 'beyin')));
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

// Review M3: a second migration and undo on the same day keeps its own copies.
test('rollback copies never overwrite each other', () => {
  const w = world();
  try {
    const copies = [];
    for (const round of [1, 2]) {
      const r = M.apply(planOf(w), { backupDir: path.join(w.root, `yedek-${round}`) });
      fs.appendFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md'), `- tur ${round}\n`);
      const back = M.rollback(r.manifest);
      assert.equal(back.kept.length, 1); copies.push(back.kept[0].copy);
    }
    assert.notEqual(path.dirname(copies[0]), path.dirname(copies[1]));
    assert.match(read(copies[0]), /- tur 1\n$/); assert.match(read(copies[1]), /- tur 2\n$/);
  } finally { rm(w.root); }
});

// Review L1: without junctions, Claude imports are rewritten by where they lead, in every supported form.
test('without junctions: pointer note and @imports rewritten (relative, ~ and absolute), rollback restores them', () => {
  const w = world();
  try {
    const globalClaude = `@~/.claude/beyin/Core.md\n@${slash(path.join(w.home, '.claude', 'beyin', 'Kurallar.md'))}\n\`\`\`\n@~/.claude/beyin/Core.md\n\`\`\`\n@~/.claude/beyin/Yok.md\n`;
    put(w.home, '.claude/CLAUDE.md', globalClaude);
    const r = M.apply(planOf(w, { workspaces: [w.sosyal] }), { backupDir: path.join(w.root, 'yedek'), noLinks: true });
    assert.ok(!isLink(path.join(w.sosyal, 'beyin')));
    assert.match(read(path.join(w.sosyal, 'beyin', 'TASINDI.md')), /Bu klasörün dosyaları kasada/);
    const ana = slash(path.join(w.vault, 'Ana'));
    assert.equal(read(path.join(w.sosyal, 'CLAUDE.md')), `@${slash(path.join(w.vault, 'projeler', 'Sosyal'))}/Core.md\n`);
    assert.equal(read(path.join(w.home, '.claude', 'CLAUDE.md')), `@${ana}/Core.md\n@${ana}/Kurallar.md\n\`\`\`\n@~/.claude/beyin/Core.md\n\`\`\`\n@~/.claude/beyin/Yok.md\n`);
    M.rollback(r.manifest);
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
