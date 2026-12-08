const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { excludeDispatch } = require('./git-exclude.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-exclude-'));

test('adds /.dispatch/ to info/exclude once', () => {
  const root = tmp();
  fs.mkdirSync(path.join(root, '.git', 'info'), { recursive: true });
  fs.writeFileSync(path.join(root, '.git', 'info', 'exclude'), '# git ls-files --others --exclude-from=.git/info/exclude\n*.log');
  assert.equal(excludeDispatch(root), true);
  assert.equal(excludeDispatch(root), false);
  const text = fs.readFileSync(path.join(root, '.git', 'info', 'exclude'), 'utf8');
  assert.match(text, /\*\.log\n# Dispatch.*\n\/\.dispatch\/\n$/);
  assert.equal(text.match(/\.dispatch/g).length, 1);
});

test('creates info/exclude when missing and respects an existing entry', () => {
  const root = tmp();
  fs.mkdirSync(path.join(root, '.git'));
  assert.equal(excludeDispatch(root), true);
  assert.ok(fs.readFileSync(path.join(root, '.git', 'info', 'exclude'), 'utf8').includes('/.dispatch/'));
  const other = tmp();
  fs.mkdirSync(path.join(other, '.git', 'info'), { recursive: true });
  fs.writeFileSync(path.join(other, '.git', 'info', 'exclude'), '.dispatch/\n');
  assert.equal(excludeDispatch(other), false);
});

test('follows a worktree .git file to the main repository', () => {
  const main = tmp();
  const wt = path.join(main, '.git', 'worktrees', 'feature');
  fs.mkdirSync(path.join(main, '.git', 'info'), { recursive: true });
  fs.mkdirSync(wt, { recursive: true });
  fs.writeFileSync(path.join(wt, 'commondir'), '../..\n');
  const tree = tmp();
  fs.writeFileSync(path.join(tree, '.git'), `gitdir: ${wt}\n`);
  assert.equal(excludeDispatch(tree), true);
  assert.ok(fs.readFileSync(path.join(main, '.git', 'info', 'exclude'), 'utf8').includes('/.dispatch/'));
});

test('does nothing outside a git work tree', () => {
  assert.equal(excludeDispatch(tmp()), false);
});
