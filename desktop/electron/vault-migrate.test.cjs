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
const jsonl = rows => rows.map(r => JSON.stringify(r)).join('\n') + '\n';
const hasGit = !spawnSync('git', ['--version']).error;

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
    { type: 'relation', from: 'tur-zinciri', to: 'Kurallar', relationType: 'follows' },
  ]));
  put(repo, 'beyin/Core.md', '# Voxpeal\n\nDepodaki beyin.\n');
  fs.mkdirSync(chat, { recursive: true });
  put(gdir, 'workspaces.json', JSON.stringify([sosyal, repo, chat, path.join(root, 'yok')]));
  if (hasGit) { spawnSync('git', ['init', '-q', repo]); spawnSync('git', ['-C', repo, 'add', 'beyin']); }
  else fs.mkdirSync(path.join(repo, '.git'));
  return { root, home, gdir, vault, sosyal, repo, chat };
}

test('plan: chosen path per project, nothing written', () => {
  const w = world();
  try {
    const p = M.plan({ vault: w.vault, home: w.home, globalDir: w.gdir });
    assert.deepEqual(p.projects.map(x => [x.name, x.mode]), [['Sosyal', 'move'], ['voxpeal', 'repo']]);
    const text = M.describe(p);
    assert.match(text, /Sosyal \(.*\): beyin\/ moves into the vault, junction left behind/);
    assert.match(text, /voxpeal \(.*\): beyin\/ stays in git, the vault links to it/);
    assert.match(text, /global brain \(~\/.claude\/beyin\) becomes the main companion folder/);
    assert.equal(fs.existsSync(w.vault), false, 'a plan writes nothing');
    assert.equal(isLink(path.join(w.sosyal, 'beyin')), false);
  } finally { rm(w.root); }
});

test('apply then rollback: junctions keep old paths, memory becomes notes, later edits survive the undo', async () => {
  const w = world();
  try {
    const p = M.plan({ vault: w.vault, home: w.home, globalDir: w.gdir });
    const r = M.apply(p, { backupDir: path.join(w.root, 'Beyin-yedek') });
    // global brain moved, old path is a junction, @imports still resolve
    assert.ok(isLink(path.join(w.home, '.claude', 'beyin')));
    assert.equal(fs.readFileSync(path.join(w.home, '.claude', 'beyin', 'Core.md'), 'utf8'), '# Core\n\nÖrnek kişi.\n');
    assert.ok(fs.existsSync(path.join(w.vault, 'Ana', 'Core.md')) && !isLink(path.join(w.vault, 'Ana')));
    // workspace beyin moved and linked back
    assert.ok(isLink(path.join(w.sosyal, 'beyin')));
    assert.equal(fs.readFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'Kurallar.md'), 'utf8'), '# Kurallar\n\n- Örnek proje kuralı.\n');
    // git-tracked beyin stays; the vault links to it
    assert.ok(!isLink(path.join(w.repo, 'beyin')) && isLink(path.join(w.vault, 'projeler', 'voxpeal')));
    // every memory entity is a note, even the one a brain file repeats
    const hafiza = fs.readdirSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza')).sort();
    assert.deepEqual(hafiza, ['Kurallar.md', 'tur-zinciri.md']);
    assert.match(fs.readFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md'), 'utf8'), /- follows \[\[Kurallar\]\]/);
    assert.ok(fs.existsSync(path.join(w.vault, 'Ana', 'hafiza', 'user.md')));
    // settings: vault on, workspaces bound
    assert.deepEqual(JSON.parse(fs.readFileSync(path.join(w.gdir, 'memory-global.json'), 'utf8')), { vaultEnabled: true, vaultPath: w.vault, vaultCompanionDir: 'Ana' });
    assert.equal(JSON.parse(fs.readFileSync(path.join(w.repo, '.dispatch', 'memory-project.json'), 'utf8')).vaultProject, 'voxpeal');
    // the vault works: index follows both junction directions, the audit lists the repeated entity
    const v = V.open({ root: w.vault, stateDir: path.join(w.root, 'state') });
    assert.ok(v.search('depodaki beyin').some(h => h.path === 'projeler/voxpeal/Core.md'));
    const pairs = require('./vault-tools.cjs').audit(v, { min_shared: 2, threshold: 0.6 }).nearDuplicates.map(x => [x.a, x.b].sort().join(' | '));
    assert.ok(pairs.includes('projeler/Sosyal/Kurallar.md | projeler/Sosyal/hafiza/Kurallar.md'), pairs.join('\n'));
    v.close();
    // the old JSONL stays, the backup has every moved file
    assert.ok(fs.existsSync(path.join(w.sosyal, '.dispatch', 'memory', 'project.jsonl')));
    const manifest = JSON.parse(fs.readFileSync(r.manifest, 'utf8'));
    assert.equal(manifest.done, true);
    // after the migration: an edit through the old path, a new note, an edit of a migrated entity note
    fs.appendFileSync(path.join(w.sosyal, 'beyin', 'Kurallar.md'), '- Göçten sonra eklendi.\n');
    put(w.vault, 'projeler/Sosyal/Yeni.md', '# Yeni\n');
    fs.appendFileSync(path.join(w.vault, 'projeler', 'Sosyal', 'hafiza', 'tur-zinciri.md'), '- elle eklendi\n');
    const back = M.rollback(r.manifest);
    assert.ok(!isLink(path.join(w.sosyal, 'beyin')) && fs.statSync(path.join(w.sosyal, 'beyin')).isDirectory());
    assert.match(fs.readFileSync(path.join(w.sosyal, 'beyin', 'Kurallar.md'), 'utf8'), /Göçten sonra eklendi/);
    assert.ok(fs.existsSync(path.join(w.sosyal, 'beyin', 'Yeni.md')), 'a note added in the vault comes back with the folder');
    assert.ok(!fs.existsSync(path.join(w.sosyal, 'beyin', 'hafiza', 'Kurallar.md')), 'unchanged migrated notes are removed');
    assert.equal(back.kept.length, 1); assert.match(fs.readFileSync(back.kept[0].copy, 'utf8'), /elle eklendi/);
    assert.ok(!isLink(path.join(w.home, '.claude', 'beyin')) && fs.existsSync(path.join(w.home, '.claude', 'beyin', 'Core.md')));
    assert.ok(!isLink(path.join(w.vault, 'projeler', 'voxpeal')) && fs.existsSync(path.join(w.repo, 'beyin', 'Core.md')), 'the repo is untouched');
    assert.equal(fs.existsSync(path.join(w.gdir, 'memory-global.json')), false, 'a settings file the migration created is removed');
    assert.equal(fs.existsSync(path.join(w.sosyal, '.dispatch', 'memory-project.json')), false);
  } finally { rm(w.root); }
});

test('without junctions: pointer note and @beyin/ imports rewritten, rollback restores them', () => {
  const w = world();
  try {
    const p = M.plan({ vault: w.vault, home: w.home, globalDir: w.gdir, workspaces: [w.sosyal] });
    const r = M.apply(p, { backupDir: path.join(w.root, 'yedek'), noLinks: true });
    assert.ok(!isLink(path.join(w.sosyal, 'beyin')));
    assert.match(fs.readFileSync(path.join(w.sosyal, 'beyin', 'TASINDI.md'), 'utf8'), /Bu klasörün dosyaları kasada/);
    assert.equal(fs.readFileSync(path.join(w.sosyal, 'CLAUDE.md'), 'utf8'), `@${path.join(w.vault, 'projeler', 'Sosyal').split(path.sep).join('/')}/Core.md\n`);
    M.rollback(r.manifest);
    assert.equal(fs.readFileSync(path.join(w.sosyal, 'CLAUDE.md'), 'utf8'), '@beyin/Core.md\n');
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
