const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');

// A model that rejects pictures: Bellyflop's question fails and Dispatch is told once, naming the model.
test('bellyflop: an image model that cannot read pictures raises one notice', async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'bf-test-'));
  process.env.DISPATCH_HOME = home;
  const server = http.createServer((req, res) => { req.resume(); req.on('end', () => { res.writeHead(400, { 'Content-Type': 'application/json' }); res.end('{"error":{"message":"model glm-5.3 does not support input_image"}}'); }); });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  fs.mkdirSync(path.join(home, '.dispatch'));
  fs.writeFileSync(path.join(home, '.dispatch', 'local-ai.json'), JSON.stringify([{ name: 'Evren', model: 'glm-5.3', baseURL: `http://127.0.0.1:${server.address().port}/v1`, icon: 'default', api: 'chat' }]));
  const bf = require('./bellyflop.cjs');
  const notices = [];
  bf.onFailure(text => notices.push(text));
  bf.set({ visionProvider: 'Evren', vision: 'glm-5.3' });
  bf.url();
  const bridge = () => { try { return JSON.parse(fs.readFileSync(bf.bridgeFile(), 'utf8')).url; } catch { return ''; } };
  for (let i = 0; i < 50 && !bridge(); i++) await new Promise(r => setTimeout(r, 20));
  const ask = () => fetch(bridge() + '/see', { method: 'POST', body: JSON.stringify({ image: 'AA==', question: 'where?', width: 1, height: 1 }) }).then(r => r.json());
  const first = await ask();
  const second = await ask();
  assert.match(first.error, /400/);
  assert.match(second.error, /400/);
  assert.strictEqual(notices.length, 1);
  assert.match(notices[0], /glm-5\.3 \(Evren\) does not seem to read pictures/);
  server.close();
  fs.rmSync(home, { recursive: true, force: true });
});
