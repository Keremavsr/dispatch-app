const { test, before } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { execFileSync } = require('node:child_process');
const S = require('./vault-sync.cjs');

const tmp = n => fs.mkdtempSync(path.join(os.tmpdir(), `dispatch-sync-${n}-`));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const get = (root, rel) => { try { return fs.readFileSync(path.join(root, ...rel.split('/')), 'utf8'); } catch { return null; } };
const git = (cwd, ...args) => { const o = typeof args.at(-1) === 'object' ? args.pop() : {}; return execFileSync('git', args, { cwd, encoding: 'utf8', ...o }); };

// Isolated git: no user config (identity falls back to "Dispatch (<host>)"), no system config.
before(() => { const cfg = path.join(tmp('cfg'), 'gitconfig'); fs.writeFileSync(cfg, ''); process.env.GIT_CONFIG_GLOBAL = cfg; process.env.GIT_CONFIG_NOSYSTEM = '1'; });

function machine(name, remote) {
  const g = tmp(`${name}-g`), v = tmp(`${name}-v`);
  S.saveSettings(g, { enabled: true, remote });
  return { g, v, sync: S.create({ globalDir: g, vaultRoot: v, lockFile: path.join(v, '.dispatch', 'write.lock'), host: name }) };
}
const bare = () => { const d = tmp('remote'); git(d, 'init', '-q', '--bare'); return d; };

test('settings: off by default, remote with credentials refused', async () => {
  const g = tmp('g');
  assert.equal(S.settings(g).enabled, false);
  const r = await S.create({ globalDir: g, vaultRoot: tmp('v') }).run();
  assert.equal(r.state, 'off');
  assert.throws(() => S.saveSettings(g, { remote: 'https://kerem:hunter2secret@github.com/x/y.git' }), /password or token/);
  assert.throws(() => S.saveSettings(g, { remote: '--upload-pack=evil' }), /not a git remote/);
  assert.equal(S.saveSettings(g, { remote: 'git@github.com:x/beyin.git' }).remote, 'git@github.com:x/beyin.git');
});

test('two computers through a bare repo: first push, clone into an empty vault, bytes kept', async () => {
  const remote = bare(), a = machine('pc-a', remote), b = machine('mac-b', remote);
  put(a.v, 'Ana/Core.md', '# Core\r\n\r\nWindows satır sonu.\r\n');
  put(a.v, 'projeler/demo/Kararlar.md', '# Kararlar\n\n- SQLite seçildi.\n');
  put(a.v, '.dispatch/write.lock.x', 'machine-local');
  const r1 = await a.sync.run();
  assert.equal(r1.ok, true, r1.message); assert.equal(r1.pushed, true);
  assert.ok(git(remote, 'ls-tree', '-r', '--name-only', 'main').includes('Ana/Core.md'));
  assert.ok(!git(remote, 'ls-tree', '-r', '--name-only', 'main').includes('.dispatch'), 'the machine-local folder stays out');
  const r2 = await b.sync.run();
  assert.equal(r2.ok, true, r2.message);
  assert.equal(get(b.v, 'Ana/Core.md'), '# Core\r\n\r\nWindows satır sonu.\r\n', 'CRLF arrives byte for byte');
  assert.equal(get(b.v, 'projeler/demo/Kararlar.md'), '# Kararlar\n\n- SQLite seçildi.\n');
  // nothing new: a second run sends nothing and makes no commit
  const count = git(b.v, 'rev-list', '--count', 'HEAD');
  const r3 = await b.sync.run();
  assert.equal(r3.ok, true); assert.equal(r3.pushed, false); assert.equal(git(b.v, 'rev-list', '--count', 'HEAD'), count);
});

test('a conflict keeps both versions; union files keep both cards; delete vs change keeps the change', async () => {
  const remote = bare(), a = machine('pc-a', remote), b = machine('mac-b', remote);
  put(a.v, 'Ana/Kurallar.md', '# Kurallar\n\n- kural bir\n');
  put(a.v, 'Ana/Last-Session.md', '# Last-Session\n\n## 2026-12-01 10:00 · ilk · aaaa\nbaşlangıç\n');
  put(a.v, 'knowledge/silinecek.md', '# Not\n\nilk hali\n');
  assert.equal((await a.sync.run()).ok, true);
  assert.equal((await b.sync.run()).ok, true);
  // both computers change the same line, add their own session card, and one deletes what the other edits
  put(a.v, 'Ana/Kurallar.md', '# Kurallar\n\n- kural bir (Windows)\n');
  put(b.v, 'Ana/Kurallar.md', '# Kurallar\n\n- kural bir (Mac)\n');
  put(a.v, 'Ana/Last-Session.md', '# Last-Session\n\n## 2026-12-02 09:00 · pc · bbbb\nWindows kartı\n\n## 2026-12-01 10:00 · ilk · aaaa\nbaşlangıç\n');
  put(b.v, 'Ana/Last-Session.md', '# Last-Session\n\n## 2026-12-02 09:30 · mac · cccc\nMac kartı\n\n## 2026-12-01 10:00 · ilk · aaaa\nbaşlangıç\n');
  fs.unlinkSync(path.join(a.v, 'knowledge', 'silinecek.md'));
  put(b.v, 'knowledge/silinecek.md', '# Not\n\nMac düzenledi\n');
  assert.equal((await a.sync.run()).pushed, true);
  const rb = await b.sync.run();
  assert.equal(rb.ok, true, rb.message); assert.equal(rb.pushed, true);
  assert.equal(get(b.v, 'Ana/Kurallar.md'), '# Kurallar\n\n- kural bir (Mac)\n', 'this computer keeps its version at the path');
  const copy = rb.conflicts.find(c => c.path === 'Ana/Kurallar.md');
  assert.ok(copy && /^Ana\/Kurallar\.cakisma-\d{8}-\d{6}\.md$/.test(copy.copy), JSON.stringify(rb.conflicts));
  assert.equal(get(b.v, copy.copy), '# Kurallar\n\n- kural bir (Windows)\n', 'the other version is kept next to it');
  const ls = get(b.v, 'Ana/Last-Session.md');
  assert.ok(ls.includes('Windows kartı') && ls.includes('Mac kartı'), 'union merge keeps both cards');
  assert.equal(get(b.v, 'knowledge/silinecek.md'), '# Not\n\nMac düzenledi\n', 'a change wins over a delete');
  for (const f of ['Ana/Kurallar.md', 'Ana/Last-Session.md', copy.copy]) assert.ok(!/^(<<<<<<<|>>>>>>>)/m.test(get(b.v, f)), `no conflict markers in ${f}`);
  // the conflict stays listed until the copy is gone
  assert.equal((await b.sync.status()).last.conflicts.length >= 1, true);
  // the first computer gets the copy and the Mac's version too
  assert.equal((await a.sync.run()).ok, true);
  assert.equal(get(a.v, copy.copy), '# Kurallar\n\n- kural bir (Windows)\n');
  assert.equal(get(a.v, 'Ana/Kurallar.md'), '# Kurallar\n\n- kural bir (Mac)\n');
  fs.unlinkSync(path.join(b.v, ...copy.copy.split('/')));
  assert.equal((await b.sync.status()).last.conflicts.some(c => c.copy === copy.copy), false);
});

test('secrets: nothing is committed or sent; a checked line can be allowed', async () => {
  const remote = bare(), a = machine('pc-a', remote);
  put(a.v, 'Ana/Core.md', '# Core\n');
  assert.equal((await a.sync.run()).ok, true);
  const commits = git(a.v, 'rev-list', '--count', 'HEAD'), sent = git(remote, 'rev-parse', 'main');
  put(a.v, 'projeler/demo/Notlar.md', '# Notlar\n\nnormal satır\ngithub: ghp_abcdefghijklmnopqrstuvwxyz0123456789AB\n');
  const r = await a.sync.run();
  assert.equal(r.ok, false); assert.equal(r.state, 'secret');
  assert.deepEqual(r.secretHits.map(h => [h.path, h.line, h.kind]), [['projeler/demo/Notlar.md', 4, 'GitHub token']]);
  assert.ok(!JSON.stringify(r).includes('ghp_'), 'the secret itself is never reported');
  assert.equal(git(a.v, 'rev-list', '--count', 'HEAD'), commits, 'nothing committed');
  assert.equal(git(a.v, 'diff', '--cached', '--name-only'), '', 'nothing left staged');
  assert.equal(git(remote, 'rev-parse', 'main'), sent, 'nothing sent');
  // the user checked it (here: a test value) and allows that one line
  a.sync.allow(r.secretHits.map(h => h.hash));
  const r2 = await a.sync.run();
  assert.equal(r2.ok, true, r2.message); assert.equal(r2.pushed, true);
  // a commit made by hand with a secret is caught before the push
  put(a.v, 'Ana/elle.md', 'password = hunter2hunter2\n');
  git(a.v, 'add', '-A'); git(a.v, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'elle');
  const r3 = await a.sync.run();
  assert.equal(r3.state, 'secret'); assert.equal(r3.secretHits[0].path, 'Ana/elle.md');
  assert.equal(git(remote, 'rev-parse', 'main'), git(a.v, 'rev-parse', 'dispatch/main'));
});

test('folder links inside the vault are not synced', async () => {
  const remote = bare(), a = machine('pc-a', remote), outside = tmp('repo');
  put(outside, 'beyin/Core.md', '# Kendi deposunda\n');
  put(a.v, 'Ana/Core.md', '# Core\n');
  fs.mkdirSync(path.join(a.v, 'projeler'), { recursive: true });
  fs.symlinkSync(path.join(outside, 'beyin'), path.join(a.v, 'projeler', 'Kendi Depo'), 'junction');
  const r = await a.sync.run();
  assert.equal(r.ok, true, r.message);
  assert.deepEqual(r.excluded, ['projeler/Kendi Depo']);
  assert.ok(!git(remote, 'ls-tree', '-r', '--name-only', 'main').includes('Kendi Depo'));
});

test('content that cannot be checked stops the first commit; an allowed blob passes', async () => {
  const remote = bare(), a = machine('pc-a', remote);
  put(a.v, 'Ana/Core.md', '# Core\n');
  fs.writeFileSync(path.join(a.v, 'Ana', 'resim.png'), Buffer.from([0x89, 0x50, 0x4e, 0x47, 0, 1, 2, 3]));
  const r = await a.sync.run();
  assert.equal(r.state, 'secret');
  assert.deepEqual(r.secretHits.map(h => [h.path, h.line, h.kind]), [['Ana/resim.png', null, 'content that cannot be checked (not UTF-8 text)']]);
  assert.throws(() => git(a.v, 'rev-parse', '--verify', 'HEAD'), 'nothing committed');
  a.sync.allow(r.secretHits.map(h => h.hash));
  const r2 = await a.sync.run();
  assert.equal(r2.ok, true, r2.message); assert.equal(git(remote, 'rev-parse', 'main').trim(), r2.sent, 'exactly the checked commit was sent');
});

test('a merge commit made by hand with a secret in it is caught before the push', async () => {
  const remote = bare(), a = machine('pc-a', remote);
  put(a.v, 'Ana/Core.md', '# Core\n');
  assert.equal((await a.sync.run()).ok, true);
  const id = ['-c', 'user.name=t', '-c', 'user.email=t@t'];
  git(a.v, 'checkout', '-q', '-b', 'yan'); put(a.v, 'Ana/yan.md', 'yan dal\n'); git(a.v, 'add', '-A'); git(a.v, ...id, 'commit', '-q', '-m', 'yan');
  git(a.v, 'checkout', '-q', 'main'); put(a.v, 'Ana/ana.md', 'ana dal\n'); git(a.v, 'add', '-A'); git(a.v, ...id, 'commit', '-q', '-m', 'ana');
  git(a.v, ...id, 'merge', '-q', '--no-commit', 'yan');
  put(a.v, 'Ana/Core.md', '# Core\nslack xoxb-1234567890-abcdefghij\n'); git(a.v, 'add', '-A'); git(a.v, ...id, 'commit', '-q', '-m', 'birleşme');
  const sent = git(remote, 'rev-parse', 'main');
  const r = await a.sync.run();
  assert.equal(r.state, 'secret', r.message);
  assert.deepEqual(r.secretHits.map(h => [h.path, h.line]), [['Ana/Core.md', 2]]);
  assert.equal(git(remote, 'rev-parse', 'main'), sent);
});

test('a folder tracked before it became a junction stops the sync; so does an incoming path under a local junction', async () => {
  const remote = bare(), a = machine('pc-a', remote), b = machine('mac-b', remote), outside = tmp('repo');
  put(a.v, 'Ana/Core.md', '# Core\n');
  put(a.v, 'projeler/Ayri/Core.md', '# Ayrı\n');
  assert.equal((await a.sync.run()).ok, true);
  const sent = git(remote, 'rev-parse', 'main');
  // the folder moves into its own repo and a junction takes its place
  fs.mkdirSync(path.join(outside, 'beyin'), { recursive: true });
  fs.renameSync(path.join(a.v, 'projeler', 'Ayri', 'Core.md'), path.join(outside, 'beyin', 'Core.md'));
  fs.rmdirSync(path.join(a.v, 'projeler', 'Ayri'));
  fs.symlinkSync(path.join(outside, 'beyin'), path.join(a.v, 'projeler', 'Ayri'), 'junction');
  put(outside, 'beyin/Yeni.md', '# Yeni\n');
  const r = await a.sync.run();
  assert.equal(r.state, 'boundary', r.message);
  assert.deepEqual(r.boundary.map(x => x.path), ['projeler/Ayri/Core.md']);
  assert.equal(git(remote, 'rev-parse', 'main'), sent, 'nothing sent');
  // the Mac has a real folder with that name and sends a note in it: this computer must not write through its junction
  assert.equal((await b.sync.run()).ok, true);
  put(b.v, 'projeler/Ayri/Mac.md', '# Mac\n');
  assert.equal((await b.sync.run()).pushed, true);
  git(a.v, 'rm', '-r', '-q', '--cached', 'projeler/Ayri'); git(a.v, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'ayır');
  const r2 = await a.sync.run();
  assert.equal(r2.state, 'boundary', r2.message);
  assert.ok(r2.boundary.some(x => x.path === 'projeler/Ayri/Mac.md'));
  assert.ok(!fs.existsSync(path.join(outside, 'beyin', 'Mac.md')), 'nothing written into the other repo');
  assert.deepEqual(fs.readdirSync(path.join(outside, 'beyin')).sort(), ['Core.md', 'Yeni.md']);
  assert.deepEqual(r2.boundary.map(x => x.path), ['projeler/Ayri/Mac.md'], 'paths the other side did not change do not block');
  // once the other computer stops sending that folder, the sync goes on and the folder leaves the vault repo
  git(b.v, 'rm', '-r', '-q', '--cached', 'projeler/Ayri'); git(b.v, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'ayır');
  fs.rmSync(path.join(b.v, 'projeler', 'Ayri'), { recursive: true });
  assert.equal((await b.sync.run()).pushed, true);
  const r3 = await a.sync.run();
  assert.equal(r3.ok, true, r3.message); assert.equal(r3.pushed, true);
  assert.ok(!git(remote, 'ls-tree', '-r', '--name-only', 'main').includes('Ayri'));
  assert.deepEqual(fs.readdirSync(path.join(outside, 'beyin')).sort(), ['Core.md', 'Yeni.md'], 'the other repo is untouched');
});

test('links are found at any depth', () => {
  const v = tmp('deep'), target = tmp('t');
  const deep = path.join(v, ...Array.from({ length: 15 }, (_, i) => `d${i}`));
  fs.mkdirSync(deep, { recursive: true });
  fs.symlinkSync(target, path.join(deep, 'bag'), 'junction');
  assert.deepEqual(S.linksIn(v), [`${Array.from({ length: 15 }, (_, i) => `d${i}`).join('/')}/bag`]);
  assert.equal(S.conflictName('a/b.md', '20261212-101010', 1), 'a/b.cakisma-20261212-101010.md');
  assert.equal(S.conflictName('a/resim', '20261212-101010', 2), 'a/resim.cakisma-20261212-101010-2');
});

test('every commit to send is checked for paths under a folder link, not only the last one', async () => {
  const remote = bare(), a = machine('pc-a', remote), outside = tmp('repo');
  put(a.v, 'Ana/Core.md', '# Core\n');
  assert.equal((await a.sync.run()).ok, true);
  const sent = git(remote, 'rev-parse', 'main'), id = ['-c', 'user.name=t', '-c', 'user.email=t@t'];
  // a commit made by hand carries a folder; the next one drops it and a junction to another repo takes its place
  put(a.v, 'projeler/Ayri/Core.md', '# Ayrı\n'); git(a.v, 'add', '-A'); git(a.v, ...id, 'commit', '-q', '-m', 'ekle');
  git(a.v, 'rm', '-r', '-q', '--cached', 'projeler/Ayri'); git(a.v, ...id, 'commit', '-q', '-m', 'çıkar');
  fs.mkdirSync(path.join(outside, 'beyin'), { recursive: true });
  fs.renameSync(path.join(a.v, 'projeler', 'Ayri', 'Core.md'), path.join(outside, 'beyin', 'Core.md'));
  fs.rmdirSync(path.join(a.v, 'projeler', 'Ayri'));
  fs.symlinkSync(path.join(outside, 'beyin'), path.join(a.v, 'projeler', 'Ayri'), 'junction');
  assert.deepEqual(await S.boundary(a.v, 'HEAD'), [], 'the last tree alone looks clean');
  const r = await a.sync.run();
  assert.equal(r.state, 'boundary', r.message);
  assert.deepEqual(r.boundary.map(x => x.path), ['projeler/Ayri/Core.md']);
  assert.match(r.message, /the commits to send/);
  assert.equal(git(remote, 'rev-parse', 'main'), sent, 'nothing sent');
});

test('blobs are read in size-bounded batches, so many large notes never overflow one read', async () => {
  const remote = bare(), a = machine('pc-a', remote);
  for (let i = 0; i < 5; i++) put(a.v, `knowledge/buyuk-${i}.md`, `# Büyük ${i}\n${'satır metni\n'.repeat(20000)}`);
  git(a.v, 'init', '-q'); git(a.v, 'add', '-A'); git(a.v, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'x');
  const names = git(a.v, 'ls-files').trim().split('\n').map(p => `HEAD:${p}`);
  let calls = 0;
  const got = await S.readObjects(a.v, names, { batchBytes: 300000, onBatch: () => calls++ });
  assert.equal(calls, 5, 'one blob per batch at this limit');
  for (const n of names) assert.equal(got.get(n).toString('utf8'), fs.readFileSync(path.join(a.v, n.slice(5)), 'utf8'));
  calls = 0; await S.readObjects(a.v, names, { onBatch: () => calls++ });
  assert.equal(calls, 1, 'small enough for one batch by default');
});

test('a path is matched to a folder link with the case rule of the folder that holds the link', async () => {
  const V = require('./vault.cjs'), real = V.caseInsensitive;
  const v = tmp('case'), target = tmp('t');
  git(v, 'init', '-q');
  fs.mkdirSync(path.join(v, 'projeler'));
  fs.symlinkSync(target, path.join(v, 'projeler', 'Ayri'), 'junction');
  // the index holds a path that differs from the link only in case (as another computer may send it)
  const blob = git(v, 'hash-object', '-w', '--stdin', { input: 'x' }).trim();
  execFileSync('git', ['update-index', '--add', '--cacheinfo', `100644,${blob},Projeler/AYRI/x.md`], { cwd: v });
  try {
    V.caseInsensitive = () => false;
    assert.deepEqual(await S.boundary(v, null), [], 'case-sensitive folder: another folder');
    V.caseInsensitive = () => true;
    assert.deepEqual((await S.boundary(v, null)).map(b => b.path), ['Projeler/AYRI/x.md'], 'case-insensitive folder: the same folder');
  } finally { V.caseInsensitive = real; }
});
