const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createSkipper, explain, normalizeIndexing } = require('./skip-dirs.cjs');

function makeTempWorkspace() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-skip-dirs-'));
}

function mkdirs(root, ...rels) {
  for (const r of rels) fs.mkdirSync(path.join(root, r), { recursive: true });
}

function writeFile(root, rel, content = '') {
  const full = path.join(root, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content, 'utf8');
}

test('skip and keep by folder name', () => {
  const root = makeTempWorkspace();
  try {
    mkdirs(root, 'node_modules', 'generated', 'apps/web/generated', 'apps/web/dist');
    writeFile(root, 'apps/web/package.json', '{}');

    const s1 = createSkipper(root, { skip: ['generated'] });
    assert.equal(s1.dirSkipped('generated'), true);
    assert.equal(s1.dirSkipped('apps/web/generated'), true);
    assert.equal(s1.skipPath('apps/web/generated/foo.ts'), true);
    assert.equal(s1.dirSkipped('apps/web/dist'), true);

    // keep wins over ALWAYS, marker, and skip
    const s2 = createSkipper(root, { skip: ['generated'], keep: ['generated', 'node_modules', 'dist'] });
    assert.equal(s2.dirSkipped('generated'), false);
    assert.equal(s2.dirSkipped('apps/web/generated'), false);
    assert.equal(s2.dirSkipped('node_modules'), false);
    assert.equal(s2.dirSkipped('apps/web/dist'), false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('skip and keep by workspace-relative path', () => {
  const root = makeTempWorkspace();
  try {
    mkdirs(root, 'apps/web/custom', 'apps/api/custom', 'apps/web/dist', 'apps/api/dist');
    writeFile(root, 'apps/web/package.json', '{}');
    writeFile(root, 'apps/api/package.json', '{}');

    const s = createSkipper(root, {
      skip: ['apps/web/custom'],
      keep: ['apps/web/dist'],
    });
    assert.equal(s.dirSkipped('apps/web/custom'), true);
    assert.equal(s.skipPath('apps/web/custom/index.ts'), true);
    assert.equal(s.dirSkipped('apps/api/custom'), false);

    assert.equal(s.dirSkipped('apps/web/dist'), false);
    assert.equal(s.dirSkipped('apps/api/dist'), true);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('keep can never unskip .git or .dispatch', () => {
  const root = makeTempWorkspace();
  try {
    mkdirs(root, '.git', '.dispatch', 'sub/.git', 'sub/.dispatch');
    const s = createSkipper(root, { keep: ['.git', '.dispatch', 'sub/.git', 'sub/.dispatch'] });
    assert.equal(s.dirSkipped('.git'), true);
    assert.equal(s.dirSkipped('.dispatch'), true);
    assert.equal(s.dirSkipped('sub/.git'), true);
    assert.equal(s.dirSkipped('sub/.dispatch'), true);
    assert.equal(s.skipPath('.git/config'), true);
    assert.equal(s.skipPath('.dispatch/log.jsonl'), true);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('explain() reports reasons, respects depth 3, does not descend into skipped dirs', async () => {
  const root = makeTempWorkspace();
  try {
    mkdirs(
      root,
      '.git/objects',
      'node_modules/pkg/dist',
      'dist',
      'tmp',
      'custom_skip',
      'a/b/c/d/node_modules',
      'a/b/dist',
    );
    writeFile(root, 'package.json', '{}');
    writeFile(root, '.gitignore', 'tmp/\n');
    writeFile(root, 'a/b/package.json', '{}');

    const rows = await explain(root, { skip: ['custom_skip'], keep: [] });
    const byPath = Object.fromEntries(rows.map(r => [r.path, r.reason]));

    assert.equal(byPath['.git'], 'always');
    assert.equal(byPath['node_modules'], 'always');
    assert.equal(byPath['dist'], 'marker:package.json');
    assert.equal(byPath['tmp'], 'gitignore');
    assert.equal(byPath['custom_skip'], 'user');
    assert.equal(byPath['a/b/dist'], 'marker:package.json');

    // Does not descend into skipped folders
    assert.equal(byPath['node_modules/pkg/dist'], undefined);
    // Beyond depth 3 is not included
    assert.equal(byPath['a/b/c/d/node_modules'], undefined);

    // Keeping dist removes it from explain()
    const rows2 = await explain(root, { skip: ['custom_skip'], keep: ['dist'] });
    const byPath2 = Object.fromEntries(rows2.map(r => [r.path, r.reason]));
    assert.equal(byPath2['dist'], undefined);
    assert.equal(byPath2['a/b/dist'], undefined);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('normalizeIndexing trims, normalizes slashes, deduplicates, and caps', () => {
  const many = Array.from({ length: 250 }, (_, i) => `dir_${i}`);
  const res = normalizeIndexing({
    skip: ['  apps\\web\\build/ ', 'apps/web/build', '', '   ', 'a'.repeat(250), ...many],
    keep: ['/dist/', 'dist', '  '],
  });
  assert.equal(res.skip.length, 200);
  assert.equal(res.skip[0], 'apps/web/build');
  assert.equal(res.skip[1].length, 200);
  assert.deepEqual(res.keep, ['dist']);
});
