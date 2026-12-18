// Vault sync through git: settings, the pure parts, then the same story on two computers per core (each with its own bare remote):
// first push, the second computer pulls, both change one note (a conflict copy), a secret stops the run until allowed, a folder link
// is excluded. Shas, times and folders are put to one word before comparing.
const { test, assert, fs, path, old, rust: raw, temp, files, put } = require('./common.cjs');
const { execFileSync } = require('node:child_process');
const S = old('vault-sync.cjs');
const rust = async (f, ...a) => { const r = await raw(f, ...a); if (r.error !== undefined) throw new Error(r.error); return r.value; };
const tried = async p => { try { return { ok: await p() }; } catch (e) { return { error: String(e?.message || e) }; } };
const HOST = 'test-pc';
// The vault's files, without .git and without following links.
function tree(root) { const out = {}; const walk = (d, rel) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const r = rel ? `${rel}/${e.name}` : e.name; if (r === '.git' || e.isSymbolicLink()) { if (e.isSymbolicLink()) out[r] = '<link>'; continue; } if (e.isDirectory()) walk(path.join(d, e.name), r); else out[r] = fs.readFileSync(path.join(d, e.name), 'utf8'); } }; walk(root, ''); return Object.fromEntries(Object.entries(out).sort()); }
function tidy(x, dirs) {
  let t = JSON.stringify(x ?? null);
  for (const [k, d] of Object.entries(dirs)) for (const f of [JSON.stringify(JSON.stringify(d).slice(1, -1)).slice(1, -1), JSON.stringify(d).slice(1, -1), d.replaceAll('\\', '/'), d]) t = t.replaceAll(f, '@' + k);
  return JSON.parse(t.replace(/\b[0-9a-f]{40}\b/g, 'SHA').replace(/\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+Z/g, 'T').replace(/cakisma-\d{8}-\d{6}/g, 'cakisma-W'));
}

test('settings and pure parts', async () => {
  for (const u of ['', '  https://github.com/a/b.git ', '-x', 'a\nb', 'https://u:p@host/x', 'git@github.com:a/b.git', 'D:\\yedek\\kasa.git', 'https://h/x?token=ghp_abcdefghijklmnopqrstuvwxyz0123456789', 5, null]) assert.deepEqual(await tried(() => rust('sync.remote', u)), await tried(async () => S.checkRemote(u)), String(u));
  const a = temp(), b = temp(); for (const d of [a, b]) put(d, 'vault-sync.json', JSON.stringify({ extra: 1, branch: 'dev', allowSecrets: ['x', 3] }));
  assert.deepEqual(await rust('sync.settings', b), S.settings(a));
  for (const p of [{ enabled: 1, auto: '', intervalMinutes: '2.5' }, { intervalMinutes: 99999 }, { intervalMinutes: 'x' }, { intervalMinutes: 17.5 }, { branch: '' }, { branch: 'feat/x.y' }, { branch: 'a..b' }, { branch: 'x.lock' }, { branch: '-x' }, { remote: 'https://u:p@h/x' }, { remote: 'git@h:a/b' }, { allowSecrets: ['0123456789abcdef', '0123456789abcdef', 'kısa', 7] }, { allowSecrets: 'x' }])
    { assert.deepEqual(await tried(() => rust('sync.save', b, p)), await tried(async () => S.saveSettings(a, p)), JSON.stringify(p)); assert.equal(fs.readFileSync(path.join(b, 'vault-sync.json'), 'utf8'), fs.readFileSync(path.join(a, 'vault-sync.json'), 'utf8')); }
  for (const [r, w, n] of [['notlar/a.md', '20260101-101010', 1], ['a', 'w', 2], ['.gitignore', 'w', 1], ['x/.env.local', 'w', 3], ['a.b/c', 'w', 1], ['a.', 'w', 1]]) assert.equal(await rust('sync.conflictName', r, w, n), S.conflictName(r, w, n));
  for (const [r, t] of [['a.md', '  token: x  '], ['ğ/ü.md', 'satır']]) assert.equal(await rust('sync.lineHash', r, t), S.lineHash(r, t));
  for (const [i, cur] of ['', 'kendi\n', 'a\r\nb\r\n\r\n', '# dispatch-vault-sync:start\nold\n# dispatch-vault-sync:end\nson\n', 'x\n# dispatch-vault-sync:start\n# dispatch-vault-sync:end'].entries()) {
    const fa = path.join(a, `b${i}`), fb = path.join(b, `b${i}`); if (cur) { fs.writeFileSync(fa, cur); fs.writeFileSync(fb, cur); }
    const lines = ['/a\\ b', '*.tmp', 'x$y'];
    assert.equal(await rust('sync.block', fb, lines), S.managedBlock(fa, lines)); assert.equal(fs.readFileSync(fb, 'utf8'), fs.readFileSync(fa, 'utf8'), JSON.stringify(cur));
    assert.equal(await rust('sync.block', fb, lines), S.managedBlock(fa, lines));
  }
  const v = temp(), out = temp(); put(out, 'x.md', 'x'); put(v, 'Projeler/n.md', 'n'); fs.mkdirSync(path.join(v, 'Projeler', 'sub'), { recursive: true }); fs.symlinkSync(out, path.join(v, 'Projeler', 'Kod #1'), 'junction'); fs.symlinkSync(out, path.join(v, 'baglanti'), 'junction'); fs.mkdirSync(path.join(v, '.git'));
  fs.symlinkSync(out, path.join(v, '.git', 'x'), 'junction');
  assert.deepEqual(await rust('sync.links', v), S.linksIn(v));
  for (const l of S.linksIn(v)) assert.equal(await rust('sync.escape', l), `/${l.replace(/([\\*?[\]!# ])/g, '\\$1')}`);
  const rules = S.linksIn(v).map(link => ({ link, ci: true, key: link.toLowerCase() }));
  for (const p of ['Projeler/Kod #1/x.md', 'projeler/kod #1', 'Projeler/Kod #10', 'baglanti', 'x']) assert.equal(await rust('sync.inLink', v, p), S.inLink(rules, p)?.link ?? null, p);
});

async function story(side, dirs) {
  const remote = side.remote, call = side.call;
  const steps = [];
  const step = async (name, fn) => { const r = await tried(fn); steps.push([name, r]); return r; };
  const A = side.A, B = side.B;
  await step('off', () => call(A, 'run'));
  await step('save A', () => call(A, 'save', { enabled: true })); await step('no remote', () => call(A, 'run'));
  await step('remote A', () => call(A, 'save', { remote })); await step('remote B', () => call(B, 'save', { enabled: true, remote }));
  await step('status', () => call(A, 'status'));
  await step('first push', () => call(A, 'run')); await step('B pulls', () => call(B, 'run')); await step('nothing new', () => call(A, 'run'));
  put(A.vault, 'notlar/a.md', '# A\n\nbu bilgisayar\n'); put(B.vault, 'notlar/a.md', '# A\n\nöteki bilgisayar\n'); put(B.vault, 'daily/2026-12-01.md', '# gün\n- B satırı\n'); put(A.vault, 'daily/2026-12-01.md', '# gün\n- A satırı\n');
  await step('A pushes change', () => call(A, 'run')); await step('B conflicts', () => call(B, 'run')); await step('A gets both', () => call(A, 'run'));
  put(A.vault, 'notlar/gizli.md', 'token: cokgizli123456\nnormal\n');
  const stopped = await step('secret stops', () => call(A, 'run'));
  await step('allow', () => call(A, 'allow', (stopped.ok.secretHits || []).map(h => h.hash))); await step('after allow', () => call(A, 'run'));
  const outside = temp(); put(outside, 'kod.rs', 'fn main(){}'); fs.symlinkSync(outside, path.join(B.vault, 'proje-kodu'), 'junction');
  await step('link excluded', () => call(B, 'run'));
  fs.writeFileSync(path.join(A.vault, 'ikili.bin'), Buffer.from([0, 1, 2, 3])); await step('binary stops', () => call(A, 'run'));
  fs.unlinkSync(path.join(A.vault, 'ikili.bin')); await step('status end', () => call(A, 'status')); await step('B status', () => call(B, 'status'));
  return { steps, A: tree(A.vault), B: tree(B.vault) };
}
function computer(tag) { const vault = temp(), global = temp(); put(vault, 'Ana/Core.md', '# Core\n\nKasa.\r\n'); put(vault, 'notlar/a.md', '# A\n\nilk\n'); put(vault, 'Ana/Last-Session.md', '# LS\n'); put(vault, '.dispatch/index.sqlite', 'x'); return { vault, global, tag }; }
test('two computers, old core and new, the same story', async () => {
  const bare = () => { const d = temp(); execFileSync('git', ['init', '-q', '--bare', d]); return d; };
  const js = { remote: bare(), A: computer('JA'), B: computer('JB') }, rs = { remote: bare(), A: computer('RA'), B: computer('RB') };
  const made = new Map(); js.call = async (c, what, arg) => { if (!made.has(c)) made.set(c, S.create({ globalDir: c.global, vaultRoot: c.vault, lockFile: path.join(c.vault, '.dispatch', 'write.lock'), host: HOST })); const y = made.get(c); return what === 'save' ? y.saveSettings(arg) : what === 'allow' ? y.allow(arg) : y[what](); };
  rs.call = (c, what, arg) => rust('sync.' + (what === 'save' ? 'save' : what), ...(what === 'save' ? [c.global, arg] : [c.global, c.vault, HOST, arg]));
  const dirs = { REMOTE_JS: js.remote, REMOTE_RS: rs.remote, VA_JS: js.A.vault, VA_RS: rs.A.vault, VB_JS: js.B.vault, VB_RS: rs.B.vault, GA_JS: js.A.global, GA_RS: rs.A.global, GB_JS: js.B.global, GB_RS: rs.B.global };
  const one = x => JSON.parse(JSON.stringify(tidy(x, dirs)).replace(/@(REMOTE|VA|VB|GA|GB)_(JS|RS)/g, '@$1'));
  const a = await story(js, dirs), b = await story(rs, dirs);
  for (let i = 0; i < a.steps.length; i++) assert.deepEqual(one(b.steps[i]), one(a.steps[i]), a.steps[i][0]);
  assert.deepEqual(one(b.A), one(a.A), 'computer A files'); assert.deepEqual(one(b.B), one(a.B), 'computer B files');
  const log = d => execFileSync('git', ['log', '--format=%s', '--all'], { cwd: d, encoding: 'utf8' });
  assert.equal(log(rs.remote), log(js.remote), 'commit messages on the remote');
});
