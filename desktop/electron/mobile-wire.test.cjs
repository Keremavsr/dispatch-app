const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('crypto');
const wire = require('./mobile/wire.cjs');
const vectors = require('./mobile/test-vectors.json');

const key = crypto.randomBytes(32), topic = 'dispatch:test';

test('seal matches the shared vectors (the mobile codec checks the same file)', () => {
  const k = Buffer.from(vectors.key, 'hex');
  for (const v of vectors.seal) {
    assert.equal(wire.seal(k, vectors.topic, v.text, Buffer.from(v.nonce, 'hex')), v.sealed);
    assert.equal(wire.open(k, vectors.topic, v.sealed), v.text);
  }
});

test('round trip, small and split into parts, unicode intact', () => {
  const dec = wire.decoder(key, topic);
  const small = { t: 'req', id: 'a', ch: 'tabs:list', args: [] };
  const [frame] = wire.encode(key, topic, small);
  assert.deepEqual({ ...dec.feed(frame), ts: 0 }, { ...small, w: 1, ts: 0 });
  const big = { t: 'res', id: 'b', ok: true, data: 'ğüşiöç✓'.repeat(40000) };
  const frames = wire.encode(key, topic, big);
  assert.ok(frames.length > 1);
  let out = null;
  for (const f of frames.reverse()) out = dec.feed(f) || out; // order does not matter
  assert.equal(out.data, big.data);
});

test('a frame from another key or topic is rejected', () => {
  const [frame] = wire.encode(key, topic, { t: 'req', id: 'x' });
  assert.throws(() => wire.decoder(crypto.randomBytes(32), topic).feed(frame));
  assert.throws(() => wire.decoder(key, 'dispatch:other').feed(frame));
});

test('tampered and stale frames are rejected', () => {
  const [frame] = wire.encode(key, topic, { t: 'req', id: 'x' });
  const bad = { c: frame.c.slice(0, -2) + (frame.c.endsWith('A') ? 'BB' : 'AA') };
  assert.throws(() => wire.decoder(key, topic).feed(bad));
  const [old] = wire.encode(key, topic, { t: 'req', id: 'y', ts: Date.now() - 60 * 60 * 1000 });
  assert.throws(() => wire.decoder(key, topic).feed(old), /stale/);
});
