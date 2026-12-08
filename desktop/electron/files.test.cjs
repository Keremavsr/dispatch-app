const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const files = require('./files.cjs');

test('files: refuses path traversal and paths outside allowed root', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-files-'));
  const ws = path.join(tmp, 'ws');
  const outside = path.join(tmp, 'secret.txt');
  fs.mkdirSync(ws, { recursive: true });
  fs.writeFileSync(outside, 'secret', 'utf8');

  try {
    for (const bad of ['../secret.txt', '..\\secret.txt', 'sub/../../secret.txt', 'sub\\..\\..\\secret.txt', outside]) {
      assert.throws(() => files.resolve(ws, bad), /outside the workspace/i);
      assert.throws(() => files.read(ws, bad), /outside the workspace/i);
      assert.throws(() => files.write(ws, bad, 'x'), /outside the workspace/i);
      await assert.rejects(() => files.list(ws, bad), /outside the workspace/i);
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test('files: normal write, read, list, all, search, and binary detection work', async () => {
  const ws = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-files-ws-'));
  try {
    const mtime = files.write(ws, 'src/hello.txt', 'alpha\nbeta needle\ngamma');
    assert.equal(typeof mtime, 'number');
    files.write(ws, 'README.md', 'docs');
    fs.writeFileSync(path.join(ws, 'bin.dat'), Buffer.from([1, 2, 0, 3]));

    const readRes = files.read(ws, 'src/hello.txt');
    assert.equal(readRes.text, 'alpha\nbeta needle\ngamma');

    const binRes = files.read(ws, 'bin.dat');
    assert.equal(binRes.binary, true);

    const listed = await files.list(ws, '');
    assert.deepEqual(listed.map(x => ({ name: x.name, dir: x.dir })), [
      { name: 'src', dir: true },
      { name: 'bin.dat', dir: false },
      { name: 'README.md', dir: false },
    ]);

    const allFiles = await files.all(ws);
    assert.ok(allFiles.includes('src/hello.txt'));
    assert.ok(allFiles.includes('README.md'));

    const hits = await files.search(ws, 'needle');
    assert.equal(hits.length, 1);
    assert.equal(hits[0].path, 'src/hello.txt');
    assert.equal(hits[0].line, 2);
  } finally {
    fs.rmSync(ws, { recursive: true, force: true });
  }
});
