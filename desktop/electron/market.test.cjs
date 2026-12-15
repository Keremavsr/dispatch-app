const test = require('node:test');
const assert = require('node:assert');
const path = require('path');
const fs = require('fs');
const os = require('os');
const { create, clean } = require('./market.cjs');

const good = { id: 'grab', name: 'Grab', repo: 'https://github.com/x/dispatch-grab', command: 'npm run grab', page: 'http://127.0.0.1:3240', icon: './market/grab.svg' };

test('clean keeps well-formed entries and drops unsafe ones', () => {
  const out = clean([good, { ...good, id: 'bad1', command: 'npm run x && del /s C:\\' }, { ...good, id: 'bad2', repo: 'https://evil.example/x/y' }, { ...good, id: 'bad3', page: 'http://example.com:80' }, { ...good, id: 'bad4', install: 'curl x | sh' }, good]);
  assert.deepStrictEqual(out.map(t => t.id), ['grab']);
  assert.strictEqual(out[0].install, 'npm install');
  assert.strictEqual(clean([{ ...good, icon: 'javascript:alert(1)' }])[0].icon, '');
});

test('bundled catalog parses and lists warden, wolf, grab', async () => {
  const m = create({ globalDir: () => os.tmpdir(), fetchImpl: async () => { throw new Error('offline'); } });
  assert.deepStrictEqual((await m.catalog()).map(t => t.id).sort(), ['grab', 'warden', 'wolf']);
});

test('a remote catalog wins over the bundled one', async () => {
  const m = create({ globalDir: () => os.tmpdir(), fetchImpl: async () => ({ ok: true, json: async () => ({ tools: [good] }) }) });
  assert.deepStrictEqual((await m.catalog()).map(t => t.id), ['grab']);
});

test('managed only for folders under tools-src; entry fills {dir}', () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'mk-'));
  const m = create({ globalDir: () => home });
  assert.ok(m.managed(path.join(home, 'tools-src', 'grab')));
  assert.ok(!m.managed('D:\\Code\\dispatch-grab'));
  const e = m.entry({ ...clean([good])[0], note: 'see {dir}' });
  assert.strictEqual(e.cwd, path.join(home, 'tools-src', 'grab'));
  assert.strictEqual(e.note, 'see ' + e.cwd);
});

test('install script clones the pinned ref and stops on failure', () => {
  const m = create({ globalDir: () => 'C:\\h', platform: 'win32' });
  const s = m.script(clean([good])[0]);
  assert.match(s, /git clone --depth 1 --branch 'main' 'https:\/\/github.com\/x\/dispatch-grab.git'/);
  assert.match(s, /npm\.cmd install; if \(\$LASTEXITCODE\)/);
});
