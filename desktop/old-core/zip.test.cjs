const test = require('node:test');
const assert = require('node:assert/strict');
const zip = require('./zip.cjs');

test('zip: normal round-trip for text, binary, and nested paths', () => {
  const bin = Buffer.from([0, 1, 2, 255, 128, 64]);
  const big = 'hello world '.repeat(200); // triggers deflate (method 8)
  const tiny = 'ok'; // triggers store (method 0)
  const buf = zip.write([
    { name: 'a/b/tiny.txt', data: tiny },
    { name: 'dir\\nested.txt', data: big },
    { name: 'raw.bin', data: bin },
  ]);
  const entries = zip.read(buf);
  assert.equal(entries.length, 3);
  assert.equal(entries[0].name, 'a/b/tiny.txt');
  assert.equal(entries[0].data.toString('utf8'), tiny);
  assert.equal(entries[1].name, 'dir/nested.txt');
  assert.equal(entries[1].data.toString('utf8'), big);
  assert.equal(entries[2].name, 'raw.bin');
  assert.deepEqual(entries[2].data, bin);
});

test('zip: rejects entries escaping target dir (../, absolute paths, drive letters, control chars)', () => {
  const badNames = [
    '../evil.txt',
    'a/../../evil.txt',
    '..\\evil.txt',
    '/etc/passwd',
    '\\Windows\\System32\\cmd.exe',
    'C:/evil.txt',
    'D:evil.txt',
    'a//b.txt',
    'bad\x00name.txt',
  ];
  for (const name of badNames) {
    assert.equal(Boolean(zip.safeName(name.replace(/\\/g, '/'))), false, `expected safeName(${JSON.stringify(name)}) to be falsy`);
    const buf = zip.write([{ name, data: 'x' }]);
    assert.throws(() => zip.read(buf), /unsafe path/i, `expected read to reject ${name}`);
  }
});

test('zip: rejects non-zip, CRC mismatch, maxEntries, and maxBytes', () => {
  assert.throws(() => zip.read(Buffer.from('not a zip')), /no ZIP directory/i);

  const buf = zip.write([{ name: 'a.txt', data: 'hello' }, { name: 'b.txt', data: 'world' }]);
  assert.throws(() => zip.read(buf, { maxEntries: 1 }), /too many files/i);
  assert.throws(() => zip.read(buf, { maxBytes: 5 }), /too large/i);

  const corrupted = Buffer.from(buf);
  corrupted[30 + 'a.txt'.length] ^= 0xff; // flip a byte in first entry body
  assert.throws(() => zip.read(corrupted), /damaged/i);
});
