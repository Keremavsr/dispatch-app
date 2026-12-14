const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { PROVIDERS, actionSpec, filterClaudeModels, claudeBundleModels, allModels } = require('./providers.cjs');

test('filterClaudeModels keeps current 5.x+ families and drops dated, -v1, and pre-5 ids', () => {
  const sample = [
    'claude-fable-5',
    'claude-fable-5-1',
    'claude-fable-5-2',
    'claude-fable-5-mythos-5',
    'claude-haiku-3-5',
    'claude-haiku-4-5',
    'claude-haiku-4-5-20251001',
    'claude-haiku-4-5-20251001-v1',
    'claude-haiku-5-5',
    'claude-mythos-5',
    'claude-mythos-5-1',
    'claude-mythos-5-2',
    'claude-mythos-preview',
    'claude-opus-4-8',
    'claude-opus-4-6-v1',
    'claude-opus-5-5',
    'claude-opus-5-5-20251101',
    'claude-opus-5-5-v1',
    'claude-sonnet-3-7',
    'claude-sonnet-4-6',
    'claude-sonnet-5-5',
    'claude-sonnet-latest',
    'claude-opus-6-0',
  ];
  assert.deepEqual(filterClaudeModels(sample), [
    'claude-opus-6-0',
    'claude-opus-5-5',
    'claude-sonnet-5-5',
    'claude-haiku-5-5',
    'claude-fable-5-2',
    'claude-mythos-5-2',
    'claude-fable-5-1',
    'claude-mythos-5-1',
  ]);
});

test('claudeBundleModels reads ids from a bundle file and falls back cleanly when missing', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-claude-bin-'));
  const bin = path.join(dir, 'claude.exe');
  fs.writeFileSync(bin, 'binary...\0claude-mythos-5-2\0claude-opus-4-8\0claude-opus-5-5-v1\0claude-mythos-5-1\0', 'latin1');
  try {
    assert.deepEqual(claudeBundleModels(bin), ['claude-mythos-5-2', 'claude-mythos-5-1']);
    assert.deepEqual(claudeBundleModels(path.join(dir, 'missing.exe')), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('Claude known models include Mythos 5.2 and 5.1 newest first', () => {
  const claude = PROVIDERS.find(p => p.id === 'claude');
  assert.ok(claude.known.includes('claude-mythos-5-2'));
  assert.ok(claude.known.includes('claude-mythos-5-1'));
  assert.ok(claude.known.indexOf('claude-mythos-5-2') < claude.known.indexOf('claude-mythos-5-1'));
  // Without Claude Code's catalog on this computer the known list fills in; with it, the list is exactly /model's.
  const list = allModels().claude, catalog = require('./providers.cjs').claudeCatalogModels();
  if (catalog.length) assert.deepEqual(list, catalog);
  else { assert.ok(list.includes('claude-mythos-5-2')); assert.ok(list.includes('claude-mythos-5-1')); }
});

test('actionSpec passes npm_config_allow_scripts for npm install/update actions', () => {
  const prev = process.env.npm_config_allow_scripts;
  try {
    delete process.env.npm_config_allow_scripts;
    const opInstall = actionSpec(() => ({ file: 'opencode', args: [] }), 'opencode', 'install');
    assert.equal(opInstall.env?.npm_config_allow_scripts, 'opencode-ai');

    const opUpdate = actionSpec(() => ({ file: 'opencode', args: [] }), 'opencode', 'update');
    assert.equal(opUpdate.env?.npm_config_allow_scripts, 'opencode-ai');

    const qoderInstall = actionSpec(() => ({ file: 'qodercli', args: [] }), 'qoder', 'install');
    assert.equal(qoderInstall.env?.npm_config_allow_scripts, '@qoder-ai/qodercli');

    const copilotUpdate = actionSpec(() => ({ file: 'copilot', args: [] }), 'copilot', 'update');
    assert.equal(copilotUpdate.env?.npm_config_allow_scripts, '@github/copilot');
    assert.deepEqual(actionSpec(() => ({ file: 'copilot', args: [] }), 'copilot', 'login'), { file: 'copilot', args: ['login'] });

    const claudeInstall = actionSpec(() => ({ file: 'claude', args: [] }), 'claude', 'install');
    assert.equal(claudeInstall.env, undefined);

    process.env.npm_config_allow_scripts = 'other-pkg';
    const merged = actionSpec(() => ({ file: 'opencode', args: [] }), 'opencode', 'install');
    assert.equal(merged.env?.npm_config_allow_scripts, 'other-pkg,opencode-ai');
  } finally {
    if (prev === undefined) delete process.env.npm_config_allow_scripts;
    else process.env.npm_config_allow_scripts = prev;
  }
});

test('GitHub Copilot: verified commands, effort and modes, and sign-in from token variables only', () => {
  const { EFFORTS, PERMISSIONS, parseAuth } = require('./providers.cjs');
  const p = PROVIDERS.find(x => x.id === 'copilot');
  assert.deepEqual([p.bin, p.login, p.logout, p.status, p.pkg], ['copilot', ['login'], null, null, '@github/copilot']);
  assert.deepEqual(p.known, ['default']);
  assert.ok(!('models' in p), 'copilot has no model-list subcommand');
  assert.deepEqual(EFFORTS.copilot, ['minimal', 'low', 'medium', 'high', 'xhigh', 'max']);
  assert.deepEqual(PERMISSIONS.copilot, ['plan', 'autopilot', 'bypass']);
  const auth = env => parseAuth(p, { ok: true, out: '' }, { env });
  const clean = { COPILOT_GITHUB_TOKEN: '', GH_TOKEN: '', GITHUB_TOKEN: '' };
  assert.equal(auth(clean).auth, 'unknown');
  assert.deepEqual(auth({ ...clean, GH_TOKEN: 'gho_x' }), { auth: 'signed-in', detail: 'Token from GH_TOKEN' });
  assert.equal(auth({ ...clean, COPILOT_GITHUB_TOKEN: 'github_pat_x', GH_TOKEN: 'gho_x' }).detail, 'Token from COPILOT_GITHUB_TOKEN');
  assert.equal(auth({ ...clean, GITHUB_TOKEN: 'ghp_classic' }).auth, 'error');
  assert.equal(allModels().copilot[0], 'default');
});

test('Antigravity has no separate effort setting (effort is part of the model id)', () => {
  const { EFFORTS } = require('./providers.cjs');
  assert.equal(EFFORTS.antigravity, undefined);
});

test('claude models come from Claude Code\'s own catalog (what /model shows), main ones first', () => {
  const { claudeCatalogModels } = require('./providers.cjs');
  const os = require('node:os'), path = require('node:path'), fs = require('node:fs');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'cat-')), old = path.join(root, 'old'), fresh = path.join(root, 'new');
  for (const [dir, at, models] of [[old, 1, [{ id: 'claude-opus-4-6', section: 'main' }]], [fresh, 2, [{ id: 'claude-opus-4-7', section: 'overflow' }, { id: 'claude-opus-5-5', section: 'main' }, { id: 'claude-sonnet-5-5', section: 'main' }]]]) {
    fs.mkdirSync(path.join(dir, 'cache', 'model-catalog'), { recursive: true });
    fs.writeFileSync(path.join(dir, 'cache', 'model-catalog', 'a-b-cc.json'), JSON.stringify({ fetchedAt: at, catalog: { config: { models } } }));
    fs.writeFileSync(path.join(dir, 'cache', 'model-catalog', 'a-b-cc.badges.json'), JSON.stringify({ fetchedAt: 9, catalog: { config: { models: [{ id: 'claude-x', section: 'main' }] } } }));
  }
  assert.deepEqual(claudeCatalogModels([old, fresh]), ['claude-opus-5-5', 'claude-sonnet-5-5', 'claude-opus-4-7']);
  assert.deepEqual(claudeCatalogModels([path.join(root, 'none')]), []);
});
