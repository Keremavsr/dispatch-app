const test = require('node:test');
const assert = require('node:assert/strict');
const Module = require('node:module');

test('updater: create in unpackaged mode returns disabled updater state', async () => {
  const origLoad = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === 'electron') {
      return { app: { isPackaged: false, getVersion: () => '0.1.10', getPath: () => '', whenReady: () => Promise.resolve() } };
    }
    return origLoad.apply(this, arguments);
  };
  try {
    delete require.cache[require.resolve('./updater.cjs')];
    const updater = require('./updater.cjs');
    const events = [];
    const u = updater.create({ notify: (ch, data) => events.push({ ch, data }) });
    const st = u.status();
    assert.equal(st.current, '0.1.10');
    assert.equal(st.enabled, false);
    assert.equal(st.ready, false);
    assert.equal(u.install(), false);
    assert.deepEqual(await u.check(), st);
  } finally {
    Module._load = origLoad;
    delete require.cache[require.resolve('./updater.cjs')];
  }
});

test('updater: only a real note counts', () => {
  const { noteOf } = require('./updater.cjs');
  assert.equal(noteOf({ releaseNotes: '- Faster\n' }), '- Faster'); assert.equal(noteOf({ releaseNotes: '<p>from GitHub</p>' }), ''); assert.equal(noteOf({ releaseNotes: 'No content.' }), ''); assert.equal(noteOf({}), '');
});
