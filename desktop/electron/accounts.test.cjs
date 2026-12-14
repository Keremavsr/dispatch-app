const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const accounts = require('./accounts.cjs');

test('accounts: default account is always present and cannot be removed', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-acc-'));
  const home = path.join(root, 'home');
  const globalDir = path.join(root, 'dispatch');
  const store = accounts.create(globalDir, { userHome: home });

  const claude = store.list('claude');
  assert.equal(claude.length, 1);
  assert.equal(claude[0].id, 'default');
  assert.equal(claude[0].label, 'Default');
  assert.equal(claude[0].active, true);
  assert.equal(claude[0].dir, path.join(home, '.claude'));
  assert.throws(() => store.remove('claude', 'default'), /Default account cannot be removed/);

  fs.rmSync(root, { recursive: true, force: true });
});

test('accounts: add seeds settings and skills without copying credentials, respects max 10', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-acc-'));
  const home = path.join(root, 'home');
  const globalDir = path.join(root, 'dispatch');
  const defClaude = path.join(home, '.claude');
  fs.mkdirSync(path.join(defClaude, 'skills', 'my-skill'), { recursive: true });
  fs.writeFileSync(path.join(defClaude, 'settings.json'), '{"theme":"dark"}');
  fs.writeFileSync(path.join(defClaude, '.credentials.json'), '{"claudeAiOauth":{"accessToken":"secret"}}');
  fs.writeFileSync(path.join(defClaude, 'skills', 'my-skill', 'SKILL.md'), '# My skill');

  const store = accounts.create(globalDir, { userHome: home });
  const added = store.add('claude', 'Work');
  assert.equal(added.label, 'Work');
  // Not signed in yet: stays inactive, cannot be activated, Default keeps running agents and the usage meter.
  assert.equal(added.active, false);
  assert.equal(store.active('claude').id, 'default');
  if (process.platform !== 'darwin') assert.throws(() => store.activate('claude', added.id), /not signed in/);
  assert.equal(fs.existsSync(path.join(added.dir, 'settings.json')), true);
  assert.equal(fs.existsSync(path.join(added.dir, 'skills', 'my-skill', 'SKILL.md')), true);
  assert.equal(fs.existsSync(path.join(added.dir, '.credentials.json')), false);

  assert.deepEqual(accounts.envFor('claude', added), { CLAUDE_CONFIG_DIR: added.dir });
  assert.deepEqual(accounts.envFor('claude', store.get('claude', 'default')), {});

  // Fill up to 10 accounts
  for (let i = 3; i <= 10; i++) store.add('claude', `Acc ${i}`);
  assert.equal(store.list('claude').length, 10);
  assert.throws(() => store.add('claude', 'Acc 11'), /Maximum of 10/);

  // Rename and remove
  store.rename('claude', added.id, 'Work Pro');
  assert.equal(store.get('claude', added.id).label, 'Work Pro');
  // Its login finished: now it can be the active account.
  fs.writeFileSync(path.join(added.dir, '.credentials.json'), '{"claudeAiOauth":{"accessToken":"work"}}');
  assert.equal(accounts.hasLogin('claude', added.dir), true);
  store.activate('claude', added.id);
  assert.equal(store.active('claude').id, added.id);
  // An active account whose login disappeared falls back to Default.
  fs.rmSync(path.join(added.dir, '.credentials.json'));
  if (process.platform !== 'darwin') assert.equal(store.active('claude').id, 'default');
  fs.writeFileSync(path.join(added.dir, '.credentials.json'), '{"claudeAiOauth":{"accessToken":"work"}}');
  store.activate('claude', added.id);
  store.remove('claude', added.id);
  assert.equal(store.active('claude').id, 'default');
  assert.equal(fs.existsSync(added.dir), false);

  fs.rmSync(root, { recursive: true, force: true });
});

test('accounts: reads codex JWT email and plan cheaply', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-acc-'));
  const dir = path.join(root, 'codex');
  fs.mkdirSync(dir, { recursive: true });
  const payload = Buffer.from(JSON.stringify({
    email: 'user@example.com',
    'https://api.openai.com/auth': { chatgpt_plan_type: 'plus' },
  })).toString('base64url');
  fs.writeFileSync(path.join(dir, 'auth.json'), JSON.stringify({ tokens: { id_token: `hdr.${payload}.sig` } }));

  const meta = accounts.readAccountMeta('codex', dir);
  assert.equal(meta.email, 'user@example.com');
  assert.equal(meta.plan, 'plus');

  fs.rmSync(root, { recursive: true, force: true });
});

test('accounts: rejects antigravity multi-account add/activate and emits no env vars', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-acc-'));
  const store = accounts.create(path.join(root, 'dispatch'), { userHome: path.join(root, 'home') });
  assert.throws(() => store.add('antigravity', 'Second'), /does not support multiple accounts/);
  assert.throws(() => store.activate('antigravity', 'default'), /does not support multiple accounts/);
  assert.deepEqual(accounts.envFor('antigravity', { id: 'acc-1', dir: root }), {});
  fs.rmSync(root, { recursive: true, force: true });
});

test('accounts: a conversation follows the agent to another account', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-acc-'));
  const oldDir = path.join(root, 'old'), newDir = path.join(root, 'new');
  const cwd = path.join(root, 'project');
  const rel = path.join('projects', path.resolve(cwd).replace(/[^a-zA-Z0-9]/g, '-'));
  fs.mkdirSync(path.join(oldDir, rel, 'sess-1', 'subagents'), { recursive: true });
  fs.writeFileSync(path.join(oldDir, rel, 'sess-1.jsonl'), '{"turn":1}\n');
  fs.writeFileSync(path.join(oldDir, rel, 'sess-1', 'subagents', 'a.jsonl'), 'x');
  assert.equal(accounts.carrySession('claude', { session: 'sess-1', cwd, targetDir: newDir, sourceDirs: [oldDir, newDir] }), true);
  assert.equal(fs.readFileSync(path.join(newDir, rel, 'sess-1.jsonl'), 'utf8'), '{"turn":1}\n');
  assert.ok(fs.existsSync(path.join(newDir, rel, 'sess-1', 'subagents', 'a.jsonl')));
  assert.equal(accounts.carrySession('claude', { session: 'missing', cwd, targetDir: newDir, sourceDirs: [oldDir] }), false);
  // Codex: the rollout file keeps its dated folder.
  const day = path.join(oldDir, 'sessions', '2026', '12', '14');
  fs.mkdirSync(day, { recursive: true });
  fs.writeFileSync(path.join(day, 'rollout-2026-12-14T10-00-00-abc123.jsonl'), 'r');
  assert.equal(accounts.carrySession('codex', { session: 'abc123', cwd, targetDir: newDir, sourceDirs: [oldDir] }), true);
  assert.ok(fs.existsSync(path.join(newDir, 'sessions', '2026', '12', '14', 'rollout-2026-12-14T10-00-00-abc123.jsonl')));
});
