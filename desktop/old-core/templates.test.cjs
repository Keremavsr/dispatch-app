const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const templates = require('./templates.cjs');

test('templates: parse and serialize round-trip frontmatter and body', () => {
  const md = templates.serialize({
    name: 'reviewer',
    description: 'Reviews PRs: carefully',
    provider: 'codex',
    model: 'gpt-6.1-sol',
    effort: 'medium',
    permission: 'never',
    extra: { role: 'worker' },
    body: 'Check correctness first.',
  });
  const parsed = templates.parse(md);
  assert.equal(parsed.meta.name, 'reviewer');
  assert.equal(parsed.meta.description, 'Reviews PRs: carefully');
  assert.equal(parsed.meta.provider, 'codex');
  assert.equal(parsed.meta.model, 'gpt-6.1-sol');
  assert.equal(parsed.meta.role, 'worker');
  assert.equal(parsed.body.trim(), 'Check correctness first.');

  // BOM and missing frontmatter
  const plain = templates.parse('\uFEFFJust a body');
  assert.deepEqual(plain.meta, {});
  assert.equal(plain.body, 'Just a body');
});

test('templates: save, list, and remove protect built-in templates', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-tpl-'));
  const ws = path.join(tmp, 'ws');
  const home = path.join(tmp, 'home');
  fs.mkdirSync(ws, { recursive: true });
  fs.mkdirSync(home, { recursive: true });
  const prevHome = process.env.DISPATCH_HOME;
  process.env.DISPATCH_HOME = home;
  try {
    assert.throws(() => templates.save(ws, { name: '' }), /Name is required/);
    const file = templates.save(ws, { name: 'My Agent', scope: 'project', provider: 'claude', body: 'Hello' });
    assert.ok(fs.existsSync(file));
    const items = templates.list(ws);
    assert.ok(items.some(t => t.name === 'My Agent' && t.scope === 'project'));

    assert.throws(() => templates.remove(path.join(__dirname, 'builtin-agents', 'boss.md')), /Built-in templates/);
    assert.equal(templates.remove(file), true);
  } finally {
    if (prevHome === undefined) delete process.env.DISPATCH_HOME;
    else process.env.DISPATCH_HOME = prevHome;
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
