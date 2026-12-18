const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-move-'));
process.env.DISPATCH_HOME = path.join(root, 'home');
const zip = require('./zip.cjs');
const pack = require('./pack.cjs');
const move = require('./settings-move.cjs');

const w = (f, d) => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, d); };
const r = f => fs.readFileSync(f, 'utf8');
const json = f => JSON.parse(r(f));
// A fake vault per computer: sealed values only open with the same computer's vault, like DPAPI / Keychain.
const vault = tag => ({ seal: t => `${tag}:` + Buffer.from(t).toString('hex'), open: s => { if (!s.startsWith(`${tag}:`)) throw new Error('other computer'); return Buffer.from(s.slice(tag.length + 1), 'hex').toString(); } });
const winVault = vault('win'), macVault = vault('mac');

const SECRETS = ['ssh-password-1', 'key-passphrase-2', 'wg-private-3', 'oauth-token-4', 'api-key-5', '123456:telegram-token-6', 'remote-token-7', '-----BEGIN OPENSSH PRIVATE KEY-----\nprivate-key-8'];

function sourceComputer() {
  const home = path.join(root, 'win'), g = path.join(home, '.dispatch');
  const proj = path.join(root, 'win-code', 'site'), proj2 = path.join(root, 'win-other', 'site'), lost = path.join(root, 'win-code', 'later');
  const keyFile = path.join(home, 'keys', 'id_ed25519');
  w(keyFile, SECRETS[7]);
  w(path.join(g, 'ui.json'), JSON.stringify({ theme: 'courier', zoom: 1.1, terminalShell: 'powershell', terminalPath: 'C:\\pwsh.exe', voiceMic: 'mic-1', voiceShortcut: 'Ctrl+Alt+Space', bossDelegation: 'team' }));
  w(path.join(g, 'agents', 'writer.md'), '---\nname: writer\nprovider: claude\n---\nWrite.\n');
  w(path.join(g, 'teams', 'crew.json'), JSON.stringify({ name: 'crew', members: [] }));
  w(path.join(g, 'workflows', 'ship.md'), 'Ship it.\n');
  w(path.join(g, 'skills', 'skills', 'deploy', 'SKILL.md'), '---\nname: deploy\n---\nDeploy.\n');
  w(path.join(g, 'skills', 'disabled', 'old', 'SKILL.md'), '---\nname: old\n---\nOld.\n');
  w(path.join(g, 'skills', 'sources.json'), JSON.stringify({ deploy: { kind: 'github' } }));
  w(path.join(g, 'memory', 'global.jsonl'), JSON.stringify({ type: 'entity', name: 'Me', entityType: 'person', observations: ['likes tea'] }) + '\n');
  w(path.join(g, 'memory-global.json'), JSON.stringify({ enabled: true }));
  w(path.join(g, 'servers.json'), JSON.stringify([{ id: 'srv1', name: 'box', host: 'box.lan', port: 22, user: 'me', key: keyFile, access: 'ask', secret: winVault.seal(SECRETS[0]), passSecret: winVault.seal(SECRETS[1]) }]));
  w(path.join(g, 'vpns.json'), JSON.stringify([{ id: 'v1', name: 'wg', type: 'wireguard', config: '[Interface]', secret: winVault.seal(JSON.stringify({ privateKey: SECRETS[2], presharedKey: '' })) }]));
  w(path.join(g, 'connectors.json'), JSON.stringify({ connections: { canva: { id: 'canva', name: 'Canva', url: 'https://x', auth: 'oauth', secret: winVault.seal(JSON.stringify({ access_token: SECRETS[3] })) } } }));
  w(path.join(g, 'local-ai.json'), JSON.stringify([{ baseURL: 'https://api.example.com', model: 'm1', name: 'Hosted', icon: 'default', key: winVault.seal(SECRETS[4]) }]));
  w(path.join(g, 'telegram.json'), JSON.stringify({ token: SECRETS[5], bot: { username: 'b' }, chatId: 42 }));
  w(path.join(g, 'remote.json'), JSON.stringify({ share: true, token: SECRETS[6], target: { name: 'pc' } }));
  w(path.join(g, 'custom-tools.json'), JSON.stringify([{ id: 'social', name: 'Social', command: 'run.bat', cwd: 'D:\\x' }]));
  w(path.join(g, 'tools.json'), JSON.stringify({ comfyui: { path: 'D:\\ComfyUI' }, blender: { exe: 'C:\\blender.exe' } }));
  w(path.join(proj, '.dispatch', 'agents', 'boss.md'), '---\nname: boss\n---\nLead.\n');
  w(path.join(proj, '.dispatch', 'schedules.json'), JSON.stringify([{ id: 's1', task: 'daily report', status: 'active', runs: 5 }]));
  w(path.join(proj, '.dispatch', 'memory', 'project.jsonl'), JSON.stringify({ type: 'entity', name: 'Stack', entityType: 'fact', observations: ['vite'] }) + '\n');
  w(path.join(proj, '.dispatch', 'operations', 'x.json'), 'runtime, not exported');
  w(path.join(proj2, '.dispatch', 'boss-providers.json'), JSON.stringify(['codex']));
  w(path.join(lost, '.dispatch', 'intellisense.json'), JSON.stringify({ ts: true }));
  w(path.join(g, 'workspaces.json'), JSON.stringify([proj, proj2, lost, path.join(root, 'gone')]));
  return g;
}

const local = { 'dispatch.lang': 'tr', 'dispatch-theme': '{"id":"courier"}', 'dispatch.sidePanes': '{}', 'skills-view': 'board', 'unrelated': 'x' };
let built;
test('export: manifest, contents and no secret in plain text', () => {
  const g = sourceComputer();
  built = move.build({ globalDir: g, password: 'correct horse', vault: winVault, local, appVersion: '0.1.63', host: 'WIN-PC', platform: 'win32' });
  const m = built.manifest;
  assert.strictEqual(m.format, 'dispatch-settings'); assert.strictEqual(m.fromOs, 'win32'); assert.strictEqual(m.fromHost, 'WIN-PC');
  assert.ok(m.crypto.salt && m.crypto.iv && m.crypto.tag); assert.strictEqual(m.crypto.N, 32768);
  assert.deepStrictEqual(m.contents.projects.map(p => p.name), ['site', 'site-2', 'later']);
  assert.deepStrictEqual(m.contents.notMoved.customTools, ['Social']);
  assert.deepStrictEqual(m.contents.notMoved.tools.map(t => t.name), ['ComfyUI', 'Blender']);
  assert.strictEqual(m.contents.secrets, 7);
  const entries = zip.read(built.buffer), names = entries.map(e => e.name);
  for (const n of ['global/ui.json', 'global/agents/writer.md', 'global/skills/disabled/old/SKILL.md', 'global/memory/global.jsonl', 'projects/site/agents/boss.md', 'projects/site-2/boss-providers.json', 'local-storage.json', 'secrets.enc']) assert.ok(names.includes(n), n);
  assert.ok(!names.some(n => /custom-tools|tools\.json|workspaces|operations/.test(n)));
  assert.deepStrictEqual(Object.keys(JSON.parse(entries.find(e => e.name === 'local-storage.json').data)), ['dispatch.lang', 'dispatch-theme', 'dispatch.sidePanes', 'skills-view']);
  assert.deepStrictEqual(JSON.parse(entries.find(e => e.name === 'global/remote.json').data), { share: false });
  const all = [built.buffer, ...entries.map(e => e.data)].map(b => b.toString('latin1')).join('\n');
  for (const s of SECRETS) assert.ok(!all.includes(s) && !all.includes(Buffer.from(s).toString('hex')), `secret leaked: ${s}`);
});

test('import on a Mac: secrets re-sealed, OS keys dropped, SSH key written, projects placed', async () => {
  const home = path.join(root, 'mac'), g = path.join(home, '.dispatch'), code = path.join(home, 'Kodlar');
  fs.mkdirSync(path.join(code, 'site'), { recursive: true });
  w(path.join(g, 'ui.json'), JSON.stringify({ terminalShell: 'zsh', zoom: 1 }));
  w(path.join(g, 'agents', 'writer.md'), 'mine\n');
  w(path.join(g, 'servers.json'), JSON.stringify([{ id: 'mac1', name: 'nas', host: 'nas', secret: '' }]));
  const pkg = move.open(built.buffer);
  assert.strictEqual(move.describe(pkg).fromOs, 'win32');
  const res = await move.apply(pkg, { globalDir: g, password: 'correct horse', vault: macVault, projectsRoot: code, home, platform: 'darwin' });
  const ui = json(path.join(g, 'ui.json'));
  assert.strictEqual(ui.terminalShell, 'zsh'); assert.strictEqual(ui.zoom, 1.1); assert.strictEqual(ui.bossDelegation, 'team');
  for (const k of ['terminalPath', 'voiceMic', 'voiceShortcut']) assert.ok(!(k in ui), k);
  assert.strictEqual(r(path.join(g, 'agents', 'writer.md')), '---\nname: writer\nprovider: claude\n---\nWrite.\n');
  assert.strictEqual(r(path.join(g, 'agents', 'writer.md.bak')), 'mine\n');
  const servers = json(path.join(g, 'servers.json'));
  assert.deepStrictEqual(servers.map(s => s.id), ['mac1', 'srv1']);
  const srv = servers[1];
  assert.strictEqual(macVault.open(srv.secret), SECRETS[0]); assert.strictEqual(macVault.open(srv.passSecret), SECRETS[1]);
  assert.strictEqual(srv.key, path.join(home, '.ssh', 'dispatch-srv1')); assert.ok(!('keyMoved' in srv));
  assert.strictEqual(r(srv.key), SECRETS[7]);
  if (process.platform !== 'win32') { assert.strictEqual(fs.statSync(srv.key).mode & 0o777, 0o600); assert.strictEqual(fs.statSync(path.dirname(srv.key)).mode & 0o777, 0o700); }
  assert.strictEqual(JSON.parse(macVault.open(json(path.join(g, 'vpns.json'))[0].secret)).privateKey, SECRETS[2]);
  assert.strictEqual(JSON.parse(macVault.open(json(path.join(g, 'connectors.json')).connections.canva.secret)).access_token, SECRETS[3]);
  assert.strictEqual(macVault.open(json(path.join(g, 'local-ai.json'))[0].key), SECRETS[4]);
  assert.strictEqual(json(path.join(g, 'telegram.json')).token, SECRETS[5]);
  assert.deepStrictEqual(json(path.join(g, 'remote.json')), { share: false });
  assert.ok(r(path.join(g, 'memory', 'global.jsonl')).includes('likes tea'));
  assert.ok(fs.existsSync(path.join(g, 'skills', 'disabled', 'old', 'SKILL.md')));
  assert.deepStrictEqual(res.local, { 'dispatch.lang': 'tr', 'dispatch-theme': '{"id":"courier"}', 'dispatch.sidePanes': '{}', 'skills-view': 'board' });
  // site: found under Kodlar. site-2 and later: waiting for their folder.
  assert.deepStrictEqual(res.projects.imported.map(p => p.name), ['site']);
  assert.deepStrictEqual(res.projects.pending.map(p => p.name).sort(), ['later', 'site']);
  const sched = json(path.join(code, 'site', '.dispatch', 'schedules.json'));
  assert.strictEqual(sched[0].status, 'paused'); assert.strictEqual(sched[0].runs, 0);
  assert.ok(fs.existsSync(path.join(code, 'site', '.dispatch', 'agents', 'boss.md')));
  assert.ok(fs.existsSync(path.join(g, 'settings-import.json')));
});

test('pending project is applied the first time its folder opens, then removed', async () => {
  const g = path.join(root, 'mac', '.dispatch');
  assert.strictEqual(move.pending(g).length, 2);
  const later = path.join(root, 'mac', 'Elsewhere', 'later'); fs.mkdirSync(later, { recursive: true });
  assert.strictEqual(await move.applyPending({ globalDir: g, workspace: path.join(root, 'mac', 'nothing') }), null);
  const res = await move.applyPending({ globalDir: g, workspace: later });
  assert.strictEqual(res.folder, 'later');
  assert.deepStrictEqual(json(path.join(later, '.dispatch', 'intellisense.json')), { ts: true });
  assert.ok(!fs.existsSync(path.join(later, '.dispatch', '.dispatch-import.json')));
  assert.deepStrictEqual(move.pending(g).map(p => p.folder), ['site']);
  assert.strictEqual(await move.applyPending({ globalDir: g, workspace: later }), null);
});

test('wrong password: clear error, nothing written', async () => {
  const g = path.join(root, 'empty', '.dispatch');
  await assert.rejects(move.apply(move.open(built.buffer), { globalDir: g, password: 'wrong', vault: macVault, home: path.join(root, 'empty'), platform: 'darwin' }), /Wrong password/);
  assert.ok(!fs.existsSync(path.join(root, 'empty')));
});

test('same OS keeps terminal keys and imports into the original project folder', async () => {
  const g = path.join(root, 'win2', '.dispatch');
  await move.apply(move.open(built.buffer), { globalDir: g, password: 'correct horse', vault: winVault, home: path.join(root, 'win2'), platform: 'win32' });
  assert.strictEqual(json(path.join(g, 'ui.json')).terminalPath, 'C:\\pwsh.exe');
  assert.strictEqual(move.pending(g).length, 0);
});

test('a pack is refused by the settings importer, and a settings file by packs', () => {
  const buf = zip.write([{ name: 'dispatch.json', data: JSON.stringify({ format: 'dispatch-pack', version: 1, contents: {} }) }]);
  assert.throws(() => move.open(buf), /workspace pack.*Share/);
  assert.strictEqual(move.peek(built.buffer).format, 'dispatch-settings');
  assert.throws(() => pack.open(built.buffer), /not a Dispatch pack/);
  assert.throws(() => move.build({ globalDir: root, password: '', vault: winVault }), /password/);
  assert.match(move.fileName(new Date(2026, 11, 3)), /^Dispatch settings 2026-12-03\.dispatch$/);
});

// ── git repos: recorded on export, cloned on import ──
const { execFileSync } = require('node:child_process');
const repos = require('./repos.cjs');
const g = (cwd, ...args) => execFileSync('git', args, { cwd, stdio: 'pipe', env: { ...process.env, GIT_AUTHOR_NAME: 't', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 't', GIT_COMMITTER_EMAIL: 't@t' } }).toString().trim();
function makeRepo(dir, origin) {
  fs.mkdirSync(dir, { recursive: true }); g(dir, 'init', '-q', '-b', 'main'); w(path.join(dir, 'README.md'), 'hi\n'); g(dir, 'add', '.'); g(dir, 'commit', '-q', '-m', 'first');
  if (origin) { fs.mkdirSync(origin, { recursive: true }); g(origin, 'init', '-q', '--bare'); g(dir, 'remote', 'add', 'origin', origin); g(dir, 'push', '-q', '-u', 'origin', 'main'); }
}
const gitRoot = path.join(root, 'git'), code = path.join(gitRoot, 'Kodlar'), bare = path.join(gitRoot, 'remotes');
let scanned;

test('export finds nested repos, strips credentials, flags dirty and unpushed', async () => {
  makeRepo(path.join(code, 'lyf', 'lyf-backend'), path.join(bare, 'backend.git'));
  makeRepo(path.join(code, 'site'), path.join(bare, 'site.git'));
  w(path.join(code, 'site', 'new.txt'), 'dirty\n');
  makeRepo(path.join(code, 'app'), path.join(bare, 'app.git'));
  w(path.join(code, 'app', 'b.txt'), 'x'); g(path.join(code, 'app'), 'add', '.'); g(path.join(code, 'app'), 'commit', '-q', '-m', 'ahead');
  makeRepo(path.join(code, 'scratch'));
  makeRepo(path.join(code, 'a', 'b', 'c', 'too-deep'));
  makeRepo(path.join(code, 'node_modules', 'pkg'));
  makeRepo(path.join(code, '.hidden', 'x'));
  g(path.join(code, 'lyf', 'lyf-backend'), 'remote', 'set-url', 'origin', 'https://me:ghp_SECRET123@github.com/me/lyf-backend.git');
  scanned = await repos.scan(code);
  const by = Object.fromEntries(scanned.map(r => [r.path, r]));
  assert.deepStrictEqual(Object.keys(by).sort(), ['app', 'lyf/lyf-backend', 'scratch', 'site']);
  assert.strictEqual(by['lyf/lyf-backend'].url, 'https://github.com/me/lyf-backend.git');
  assert.strictEqual(by['lyf/lyf-backend'].branch, 'main');
  assert.ok(by.site.dirty && !by.site.unpushed);
  assert.ok(by.app.unpushed && !by.app.dirty);
  assert.ok(by.scratch.local && by.scratch.unpushed);
  assert.strictEqual(repos.commonRoot([path.join(code, 'site'), path.join(code, 'app'), path.join(gitRoot, 'x')]), code);
  // into the settings file: no credentials anywhere
  const gh = path.join(root, 'git-home', '.dispatch'); fs.mkdirSync(gh, { recursive: true });
  const b = move.build({ globalDir: gh, password: 'pw-1234', vault: winVault, repos: { root: code, list: scanned } });
  assert.strictEqual(b.manifest.contents.repos, 3); assert.deepStrictEqual(b.manifest.contents.localRepos, ['scratch']);
  const entries = zip.read(b.buffer);
  assert.ok(entries.some(e => e.name === 'repos.json'));
  assert.ok(!entries.some(e => e.data.toString('latin1').includes('ghp_SECRET123')));
  assert.strictEqual(move.repoList(move.open(b.buffer)).length, 4);
});

test('import clones into the same layout, skips same origin, reports a bad URL, applies waiting settings', async () => {
  g(path.join(code, 'lyf', 'lyf-backend'), 'remote', 'set-url', 'origin', path.join(bare, 'backend.git'));
  const list = scanned.map(r => r.path === 'lyf/lyf-backend' ? { ...r, url: path.join(bare, 'backend.git') } : r.path === 'site' ? { ...r, url: path.join(bare, 'site.git') } : r.path === 'app' ? { ...r, url: path.join(bare, 'missing.git') } : r);
  const newRoot = path.join(gitRoot, 'mac-Kodlar');
  makeRepo(path.join(newRoot, 'site'), path.join(bare, 'site.git').replace('site.git', 'site-again.git'));
  g(path.join(newRoot, 'site'), 'remote', 'set-url', 'origin', path.join(bare, 'site.git'));
  const gh = path.join(root, 'git-new', '.dispatch');
  w(path.join(gh, 'import-pending', 'lyf-backend', 'intellisense.json'), JSON.stringify({ ts: true }));
  w(path.join(gh, 'import-pending', 'lyf-backend', '.dispatch-import.json'), JSON.stringify({ folder: 'lyf-backend' }));
  const steps = [];
  const out = await move.cloneRepos({ globalDir: gh, root: newRoot, list, onStatus: s => steps.push(`${s.path}:${s.status}`) });
  const by = Object.fromEntries(out.map(r => [r.path, r]));
  assert.deepStrictEqual(Object.keys(by).sort(), ['app', 'lyf/lyf-backend', 'site']);
  assert.strictEqual(by['lyf/lyf-backend'].status, 'done');
  assert.ok(fs.existsSync(path.join(newRoot, 'lyf', 'lyf-backend', 'README.md')));
  assert.strictEqual(g(path.join(newRoot, 'lyf', 'lyf-backend'), 'rev-parse', '--abbrev-ref', 'HEAD'), 'main');
  assert.deepStrictEqual(json(path.join(newRoot, 'lyf', 'lyf-backend', '.dispatch', 'intellisense.json')), { ts: true });
  assert.strictEqual(move.pending(gh).length, 0);
  assert.strictEqual(by.site.status, 'here');
  assert.strictEqual(by.app.status, 'failed'); assert.ok(by.app.error);
  assert.ok(!fs.existsSync(path.join(newRoot, 'app')));
  assert.ok(steps.includes('app:waiting') && steps.includes('app:cloning'));
  // a different folder in the way is left alone
  const other = await repos.clone({ path: 'scratch2', url: path.join(bare, 'site.git'), branch: 'main' }, (w(path.join(newRoot, 'scratch2', 'mine.txt'), 'x'), newRoot));
  assert.strictEqual(other.status, 'exists');
});

test('repo list from a file is cleaned: no traversal, no credentials, no option-like values', () => {
  const c = repos.clean([{ path: '../evil', url: 'https://x/y' }, { path: 'ok/one', url: 'https://u:p@h.com/r.git', branch: 'dev' }, { path: 'C:/abs', url: 'x' }, { path: 'opt', url: '--upload-pack=x' }]);
  assert.deepStrictEqual(c, [{ path: 'ok/one', url: 'https://h.com/r.git', branch: 'dev', dirty: false, unpushed: false, local: false }]);
  assert.ok(repos.sameUrl('https://github.com/a/b.git', 'https://GitHub.com/a/b/'));
});

test('a repo already here in another layout (ssh origin, https in the export) is not cloned; its settings go there', async () => {
  const newRoot = path.join(gitRoot, 'mac2');
  const here = path.join(newRoot, 'work', 'backend-renamed');
  makeRepo(here); g(here, 'remote', 'add', 'origin', 'git@GitHub.com:me/lyf-backend');
  makeRepo(path.join(newRoot, 'lyf', 'lyf-backend')); g(path.join(newRoot, 'lyf', 'lyf-backend'), 'remote', 'add', 'origin', 'https://github.com/me/other.git');
  const gh = path.join(root, 'git-new2', '.dispatch');
  w(path.join(gh, 'import-pending', 'lyf-backend', 'boss-providers.json'), JSON.stringify(['claude']));
  w(path.join(gh, 'import-pending', 'lyf-backend', '.dispatch-import.json'), JSON.stringify({ folder: 'lyf-backend' }));
  const list = [{ path: 'lyf/lyf-backend', url: 'https://github.com/me/lyf-backend.git/', branch: 'main' }];
  const adopted = await move.adoptExisting({ globalDir: gh, root: newRoot, list });
  assert.deepStrictEqual(adopted.map(r => [r.path, r.status, r.at]), [['lyf/lyf-backend', 'here', 'work/backend-renamed']]);
  assert.deepStrictEqual(json(path.join(here, '.dispatch', 'boss-providers.json')), ['claude']);
  assert.ok(!fs.existsSync(path.join(newRoot, 'lyf', 'lyf-backend', '.dispatch')));
  const out = await move.cloneRepos({ globalDir: gh, root: newRoot, list });
  assert.deepStrictEqual(out.map(r => [r.status, r.at]), [['here', 'work/backend-renamed']]);
  // a different repo at the target path, nothing of the same origin anywhere: left alone
  const out2 = await move.cloneRepos({ globalDir: gh, root: newRoot, list: [{ path: 'lyf/lyf-backend', url: path.join(bare, 'site.git'), branch: 'main' }] });
  assert.strictEqual(out2[0].status, 'exists');
  assert.strictEqual(repos.repoKey('git@github.com:Me/Repo.git'), repos.repoKey('https://github.com/me/repo/'));
  assert.strictEqual(repos.repoKey('ssh://git@github.com:22/me/repo'), 'github.com/me/repo');
});

test('custom tools inside a repo travel with it: portable ones come back with the new folder, others are listed', async () => {
  const oldRoot = path.join(root, 'tools-old', 'Kodlar'), gh = path.join(root, 'tools-old', '.dispatch');
  fs.mkdirSync(path.join(oldRoot, 'apps', 'social', 'server'), { recursive: true });
  fs.mkdirSync(path.join(oldRoot, 'studio'), { recursive: true });
  w(path.join(gh, 'custom-tools.json'), JSON.stringify([
    { id: 'social', name: 'Social', command: 'npm run social', cwd: path.join(oldRoot, 'apps', 'social', 'server'), note: 'posts', page: 'http://127.0.0.1:3220', autostart: true, agents: true, stopped: true },
    { id: 'studio', name: 'Studio', command: String.raw`node scripts\start.js --port 3230`, cwd: path.join(oldRoot, 'studio'), note: '', autostart: false, agents: true },
    { id: 'grab', name: 'Grab', command: 'start-grab.bat', cwd: path.join(oldRoot, 'studio'), note: '', autostart: true, agents: true },
    { id: 'elsewhere', name: 'Elsewhere', command: 'npm start', cwd: path.join(root, 'tools-old', 'other'), note: '', autostart: false, agents: true },
  ]));
  const list = [{ path: 'apps/social', url: 'https://github.com/me/social.git', branch: 'main' }, { path: 'studio', url: 'git@github.com:me/studio.git', branch: 'main' }];
  const b = move.build({ globalDir: gh, password: 'pw-1234', vault: winVault, repos: { root: oldRoot, list } });
  const file = JSON.parse(zip.read(b.buffer).find(e => e.name === 'repos.json').data);
  assert.deepStrictEqual(file.tools.map(t => [t.id, t.repo, t.sub]), [['social', 'apps/social', 'server'], ['studio', 'studio', ''], ['grab', 'studio', '']]);
  assert.ok(!JSON.stringify(file.tools).includes(JSON.stringify(oldRoot).slice(1, -1)) && !JSON.stringify(file.tools).includes('cwd'));
  assert.deepStrictEqual(b.manifest.contents.notMoved.customTools, ['Elsewhere']);
  assert.strictEqual(move.portableCommand(String.raw`C:\tools\run.exe`), null);
  assert.strictEqual(move.portableCommand(String.raw`python D:\x\serve.py`), null);
  assert.strictEqual(move.portableCommand('powershell -File run.ps1'), null);
  assert.strictEqual(move.portableCommand(String.raw`node scripts\start.js`), 'node scripts/start.js');
  // import: the repos are here (social cloned elsewhere in the layout); tools are registered with the new folders
  const ngh = path.join(root, 'tools-new', '.dispatch'), newRoot = path.join(root, 'tools-new', 'code');
  const social = path.join(newRoot, 'social'), studio = path.join(newRoot, 'studio');
  makeRepo(social); g(social, 'remote', 'add', 'origin', 'git@github.com:me/social.git'); fs.mkdirSync(path.join(social, 'server'));
  makeRepo(studio); g(studio, 'remote', 'add', 'origin', 'https://github.com/me/studio');
  w(path.join(ngh, 'custom-tools.json'), JSON.stringify([{ id: 'mine', name: 'Mine', command: 'x', cwd: newRoot, note: '', autostart: false, agents: true }]));
  const rows = await move.adoptExisting({ globalDir: ngh, root: newRoot, list: file.repos, tools: file.tools });
  assert.deepStrictEqual(rows.map(r => r.at).sort(), ['social', 'studio']);
  const tools = Object.fromEntries(json(path.join(ngh, 'custom-tools.json')).map(t => [t.id, t]));
  assert.deepStrictEqual(Object.keys(tools).sort(), ['mine', 'social', 'studio']);
  assert.strictEqual(tools.social.cwd, path.join(social, 'server'));
  assert.strictEqual(tools.social.command, 'npm run social'); assert.strictEqual(tools.social.stopped, true); assert.strictEqual(tools.social.autostart, true); assert.strictEqual(tools.social.page, 'http://127.0.0.1:3220');
  assert.strictEqual(tools.studio.cwd, studio); assert.strictEqual(tools.studio.command, 'node scripts/start.js --port 3230');
  assert.ok(!('repo' in tools.studio) && !('sub' in tools.studio));
  const state = Object.fromEntries(move.repoToolsState({ globalDir: ngh, tools: file.tools }).map(t => [t.id, t]));
  assert.strictEqual(state.grab.status, 'manual'); assert.strictEqual(state.grab.command, 'start-grab.bat');
  assert.strictEqual(state.social.status, 'added'); assert.strictEqual(state.studio.status, 'added');
  // repo not here yet: waiting
  assert.strictEqual(move.repoToolsState({ globalDir: path.join(root, 'nobody'), tools: file.tools }).find(t => t.id === 'social').status, 'waiting');
});

test('decrypt rejects a short GCM tag', () => {
  const { encrypt, decrypt } = move._test;
  const { data, info } = encrypt(Buffer.from('secret-payload'), 'pw');
  const shortTag = Buffer.from(info.tag, 'base64').subarray(0, 8).toString('base64');
  assert.throws(() => decrypt(data, { ...info, tag: shortTag }, 'pw'), /Wrong password/);
});
