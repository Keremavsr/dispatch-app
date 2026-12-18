const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');

test('goggles: downloads only what is missing, and never keeps a wrong file', async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'goggles-'));
  const before = process.env.DISPATCH_HOME;
  process.env.DISPATCH_HOME = home;
  try {
    const g = require('./goggles.cjs');
    const body = Buffer.from('a model');
    const src = { part: 'model.part', size: body.length, sha256: crypto.createHash('sha256').update(body).digest('hex'), files: ['m.onnx'], url: 'https://example.invalid/m' };
    let calls = 0;
    const get = data => async () => { calls++; return new Response(data); };
    await assert.rejects(g.ensure([src], get('something else')), /not the expected one/);
    assert.deepEqual(fs.readdirSync(g.dir()), []);
    assert.match(g.status([src]).error, /not the expected one/);
    await Promise.all([g.ensure([src], get(body)), g.ensure([src], get(body))]);
    assert.equal(calls, 2);
    assert.deepEqual(g.status([src]), { ready: true, busy: false, done: body.length, total: body.length, error: '' });
    await g.ensure([src], get(body));
    assert.equal(calls, 2);
    fs.rmSync(path.join(g.dir(), 'm.onnx')); // a file that goes missing comes back
    await g.ensure([src], get(body));
    assert.equal(fs.readFileSync(path.join(g.dir(), 'm.onnx'), 'utf8'), 'a model');
    g.remove([src]);
    assert.deepEqual(fs.readdirSync(g.dir()), []);
    assert.equal(g.status([src]).ready, false);
  } finally { if (before === undefined) delete process.env.DISPATCH_HOME; else process.env.DISPATCH_HOME = before; fs.rmSync(home, { recursive: true, force: true }); }
});
