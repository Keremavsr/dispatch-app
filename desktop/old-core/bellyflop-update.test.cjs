const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

test('bellyflop: a newer downloaded exe wins over the bundled one, an older one does not', () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'bf-'));
  process.env.DISPATCH_HOME = home;
  const bin = path.join(home, 'bin'); fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, 'bellyflop.exe'), 'x'); fs.writeFileSync(path.join(bin, 'bellyflop.version'), '0.1.0');
  const u = require('./bellyflop-update.cjs');
  assert.equal(u.pick(bin, 'bellyflop.exe'), path.join(bin, 'bellyflop.exe'));
  const d = path.join(home, '.dispatch', 'tools', 'bellyflop'); fs.mkdirSync(d, { recursive: true });
  fs.writeFileSync(path.join(d, 'bellyflop-0.1.1.exe'), 'y');
  fs.writeFileSync(path.join(d, 'current.json'), JSON.stringify({ version: '0.1.1', file: 'bellyflop-0.1.1.exe' }));
  assert.equal(u.pick(bin, 'bellyflop.exe'), path.join(d, 'bellyflop-0.1.1.exe'));
  fs.writeFileSync(path.join(bin, 'bellyflop.version'), '0.2.0'); // the app now bundles a newer one
  assert.equal(u.pick(bin, 'bellyflop.exe'), path.join(bin, 'bellyflop.exe'));
  assert.ok(u.newer('0.1.10', '0.1.9'));
});
