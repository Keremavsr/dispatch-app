const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const gitLib = require('./git.cjs');

test('git: repos and changes report new, modified, and deleted files in a temp git repo', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-git-'));
  try {
    execFileSync('git', ['init'], { cwd: dir, stdio: 'ignore' });
    execFileSync('git', ['config', 'user.email', 'test@example.com'], { cwd: dir, stdio: 'ignore' });
    execFileSync('git', ['config', 'user.name', 'Test'], { cwd: dir, stdio: 'ignore' });
    fs.writeFileSync(path.join(dir, 'a.txt'), 'one\ntwo\n', 'utf8');
    fs.writeFileSync(path.join(dir, 'b.txt'), 'keep\n', 'utf8');
    execFileSync('git', ['add', '.'], { cwd: dir, stdio: 'ignore' });
    execFileSync('git', ['commit', '-m', 'init'], { cwd: dir, stdio: 'ignore' });

    fs.writeFileSync(path.join(dir, 'a.txt'), 'one\ntwo\nthree\n', 'utf8');
    fs.unlinkSync(path.join(dir, 'b.txt'));
    fs.writeFileSync(path.join(dir, 'c.txt'), 'new1\nnew2\n', 'utf8');

    const r = await gitLib.repos(dir);
    assert.equal(r.length, 1);
    const changes = await gitLib.changes(dir);
    const byPath = Object.fromEntries(changes.map(c => [c.path, c]));
    assert.equal(byPath['a.txt'].status, 'modified');
    assert.equal(byPath['a.txt'].add, 1);
    assert.equal(byPath['b.txt'].status, 'deleted');
    assert.equal(byPath['c.txt'].status, 'new');
    assert.equal(byPath['c.txt'].add, 2);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
