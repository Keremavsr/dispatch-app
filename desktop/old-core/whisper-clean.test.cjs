const test = require('node:test');
const assert = require('node:assert');
const { clean } = require('./whisper.cjs');

test('whisper: subtitle credits and outros it invents on silence are dropped, also after real speech', () => {
  assert.equal(clean('Altyaz\u0131 M.K.'), '');
  assert.equal(clean('ALTYAZI M.K.'), '');
  assert.equal(clean('Kerem e selam yaz. Altyaz\u0131 M.K.'), 'Kerem e selam yaz.');
  assert.equal(clean('\u0130zledi\u011finiz i\u00e7in te\u015fekk\u00fcrler.'), '');
  assert.equal(clean('Bunu kaydet. \u0130zledi\u011finiz i\u00e7in te\u015fekk\u00fcr ederim!'), 'Bunu kaydet.');
  assert.equal(clean('[M\u00fczik]'), '');
  assert.equal(clean('Not defterini a\u00e7'), 'Not defterini a\u00e7');
});
