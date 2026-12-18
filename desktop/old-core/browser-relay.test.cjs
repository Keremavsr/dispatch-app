const test = require('node:test');
const assert = require('node:assert/strict');
const relay = require('./browser-relay.cjs');

// Note: browser-relay.cjs hardcodes RELAY_PORT (9556) and has no stop() export, so HTTP/WS
// Origin/extension-id tests against a live relay server are skipped when not configurable.
test('browser-relay: pure helpers (RELAY_PORT, status, endpoint, setAgent, onChange)', () => {
  assert.equal(relay.RELAY_PORT, 9556);
  assert.deepEqual(relay.status(), { mode: 'chrome' });
  assert.equal(
    relay.endpoint('boss-1'),
    'ws://127.0.0.1:9556/devtools/browser/boss-1'
  );

  // setAgent stores session metadata without throwing
  relay.setAgent('boss-1', { provider: 'claude', icon: 'claudecode' });

  // onChange registers and unsubscribes listener cleanly
  let calls = 0;
  const off = relay.onChange(() => { calls += 1; });
  assert.equal(typeof off, 'function');
  off();
  assert.equal(calls, 0);
});
