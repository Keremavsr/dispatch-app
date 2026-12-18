const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const files = require('./files.cjs');
const { createSkipper, isMarkerFile } = require('./skip-dirs.cjs');

test('files: refuses path traversal and paths outside allowed root', async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-files-'));
  const ws = path.join(tmp, 'ws');
  const outside = path.join(tmp, 'secret.txt');
  fs.mkdirSync(ws, { recursive: true });
  fs.writeFileSync(outside, 'secret', 'utf8');

  try {
    // On Windows a drive path is refused; elsewhere a leading slash is dropped, so an absolute path lands inside the workspace.
    const win = process.platform === 'win32';
    const bads = ['../secret.txt', '..\\secret.txt', 'sub/../../secret.txt', 'sub\\..\\..\\secret.txt', ...(win ? [outside] : [])];
    if (!win) assert.ok(files.resolve(ws, outside).startsWith(path.resolve(ws) + path.sep), 'an absolute path stays inside the workspace');
    for (const bad of bads) {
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

test('files: watch reports edits and skips build output proven by a marker', async () => {
  const ws = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-files-watch-'));
  fs.writeFileSync(path.join(ws, 'package.json'), '{}');
  fs.mkdirSync(path.join(ws, 'dist')); fs.mkdirSync(path.join(ws, 'release')); fs.mkdirSync(path.join(ws, 'node_modules'));
  const seen = [];
  files.watch(ws, batch => seen.push(...batch.map(b => b.path)), 'test-watch');
  try {
    await new Promise(r => setTimeout(r, 400));
    fs.writeFileSync(path.join(ws, 'node_modules', 'x.js'), '1');
    fs.writeFileSync(path.join(ws, 'dist', 'a.js'), '1');   // package.json beside dist: output
    fs.writeFileSync(path.join(ws, 'src.txt'), '1');
    await new Promise(r => setTimeout(r, 1200));
    assert.ok(seen.includes('src.txt'));
    assert.ok(!seen.some(p => p.startsWith('node_modules')));
    assert.ok(!seen.some(p => p === 'dist/a.js'));
  } finally { files.unwatch('test-watch'); fs.rmSync(ws, { recursive: true, force: true }); }
});

test('skip-dirs: case-insensitive skip on win32/darwin and marker file detection', () => {
  assert.equal(isMarkerFile('package.json'), true);
  assert.equal(isMarkerFile('Cargo.toml'), true);
  assert.equal(isMarkerFile('MyApp.csproj'), true);
  assert.equal(isMarkerFile('build.gradle.kts'), true);
  assert.equal(isMarkerFile('pyvenv.cfg'), true);
  assert.equal(isMarkerFile('README.md'), false);

  if (process.platform === 'win32' || process.platform === 'darwin') {
    const ws = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-skip-case-'));
    try {
      fs.writeFileSync(path.join(ws, 'Package.json'), '{}');
      for (const d of ['Node_Modules', 'Build', 'Dist', 'Release', 'src']) fs.mkdirSync(path.join(ws, d));
      const skipper = createSkipper(ws);
      assert.equal(skipper.skipPath('Node_Modules/a.js'), true);
      assert.equal(skipper.skipPath('Dist/bundle.js'), true);
      assert.equal(skipper.skipPath('Release/app.js'), true);
      assert.equal(skipper.skipPath('Build/out.js'), true);
      assert.equal(skipper.skipPath('src/app.js'), false);
    } finally {
      fs.rmSync(ws, { recursive: true, force: true });
    }
  }
});
