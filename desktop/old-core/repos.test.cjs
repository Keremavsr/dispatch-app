const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const repos = require('./repos.cjs');

test('repos: stripCreds, repoKey, and sameUrl normalize URLs and remove credentials', () => {
  assert.equal(repos.stripCreds('https://user:secret@github.com/org/app.git'), 'https://github.com/org/app.git');
  assert.equal(repos.stripCreds('git@github.com:org/app.git'), 'git@github.com:org/app.git');

  assert.equal(repos.repoKey('https://user:tok@GitHub.com/Org/App.git/'), 'github.com/org/app');
  assert.equal(repos.repoKey('git@github.com:Org/App.git'), 'github.com/org/app');
  assert.equal(repos.repoKey('ssh://git@github.com:22/Org/App/'), 'github.com/org/app');
  assert.equal(repos.sameUrl('https://github.com/Org/App', 'git@github.com:org/app.git'), true);
  assert.equal(repos.sameUrl('https://github.com/a/b', 'https://github.com/a/c'), false);
});

test('repos: clean filters unsafe paths and option-injection URLs/branches', () => {
  const cleaned = repos.clean([
    { path: 'sub\\proj', url: 'https://u:p@github.com/a/b.git', branch: 'main', dirty: true, unpushed: false },
    { path: '../escape', url: 'https://github.com/a/b.git', branch: 'main' },
    { path: 'C:/abs', url: 'https://github.com/a/b.git', branch: 'main' },
    { path: 'ok', url: '--upload-pack=evil', branch: 'main' },
    { path: 'ok2', url: 'https://github.com/a/b.git', branch: '-evil' },
  ]);
  assert.equal(cleaned.length, 1);
  assert.equal(cleaned[0].path, 'sub/proj');
  assert.equal(cleaned[0].url, 'https://github.com/a/b.git');
  assert.equal(cleaned[0].dirty, true);
});

test('repos: find discovers .git directories up to depth 3 and commonRoot picks majority parent', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-repos-'));
  try {
    fs.mkdirSync(path.join(root, 'a', '.git'), { recursive: true });
    fs.mkdirSync(path.join(root, 'group', 'b', '.git'), { recursive: true });
    fs.mkdirSync(path.join(root, 'node_modules', 'c', '.git'), { recursive: true });
    const found = repos.find(root).sort();
    assert.deepEqual(found, ['a', 'group/b']);

    const cr = repos.commonRoot([
      path.join(root, 'a'),
      path.join(root, 'b'),
      path.join(root, 'other', 'c'),
    ]);
    assert.equal(cr, path.resolve(root));
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
