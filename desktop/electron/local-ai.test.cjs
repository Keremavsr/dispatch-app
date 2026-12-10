const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
test('migrates an existing configuration, updates duplicates, and removes selected model', () => {
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-local-config-')); const before=process.env.DISPATCH_HOME; process.env.DISPATCH_HOME=dir;
 try {
  const api=require('./local-ai.cjs'); const root=path.join(dir,'.dispatch'); fs.mkdirSync(root,{recursive:true});
  fs.writeFileSync(path.join(root,'local-ai.json'),JSON.stringify({model:'local-qwen',baseURL:'http://127.0.0.1:8080/v1'}));
  assert.equal(api.list().length,1); api.save({model:'local-qwen',baseURL:'http://127.0.0.1:8080/v1',icon:'qwen'});
  assert.equal(api.list().length,1); api.save({model:'local-ornith',baseURL:'http://127.0.0.1:8080/v1'});
  assert.equal(api.read('local-ornith').model,'local-ornith'); assert.equal(api.list().length,2);
  api.remove('local-qwen'); assert.equal(api.read('local-qwen'),null); assert.equal(api.read().model,'local-ornith');
  // Remote provider: HTTPS only, key sealed, kept on re-save, never listed.
  assert.throws(()=>api.save({model:'glm-5.3',baseURL:'http://example.com/v1'}));
  api.setVault({seal:t=>'S:'+t,open:s=>s.slice(2)});
  api.save({model:'glm-5.3',name:'EVREN',baseURL:'https://evren-llmapi.ssyz.org.tr/v1',apiKey:'evren_llm_x'});
  api.save({model:'glm-5.3',name:'EVREN',baseURL:'https://evren-llmapi.ssyz.org.tr/v1'});
  assert.equal(api.apiKey('glm-5.3'),'evren_llm_x'); assert.equal(api.read('glm-5.3').hasKey,true); assert.equal(JSON.stringify(api.list()).includes('evren_llm_x'),false);
  assert.equal(JSON.parse(api.envConfig(api.read('glm-5.3'))).provider['dispatch-local'].options.apiKey,'evren_llm_x');
  // One multi-model key: several models at once share address, key and icon; each is named apart in pickers.
  const many=api.save({models:['deepseek-v4.1-flash','glm-5.3','qwen3.8-flash-next'],name:'EVREN',icon:'evren',api:'responses',baseURL:'https://evren-llmapi.ssyz.org.tr/v1'});
  assert.equal(many.count,3); assert.equal(api.list().filter(x=>x.name==='EVREN').length,3);
  assert.equal(api.apiKey('qwen3.8-flash-next'),'evren_llm_x','a new model of the same server reuses its saved key');
  assert.equal(api.label('glm-5.3'),'EVREN · glm-5.3');
  assert.equal(JSON.parse(api.envConfig(api.read('glm-5.3'))).provider['dispatch-local'].npm,'@ai-sdk/openai');
  assert.equal(JSON.parse(api.envConfig(api.read('local-ornith'))).provider['dispatch-local'].npm,'@ai-sdk/openai-compatible');
 } finally { if (before === undefined) delete process.env.DISPATCH_HOME; else process.env.DISPATCH_HOME=before; fs.rmSync(dir,{recursive:true,force:true}); }
});

test('codexArgs routes a Responses-API provider through a custom Codex provider, key only by env name', () => {
  const l = require('./local-ai.cjs');
  const args = l.codexArgs({ name: 'Evren', baseURL: 'https://example.test/v1', model: 'deepseek-v4.1-flash' });
  assert.ok(args.includes('model_provider="dispatch_evren"'));
  assert.ok(args.includes('model_providers.dispatch_evren.base_url="https://example.test/v1"'));
  assert.ok(args.includes('model_providers.dispatch_evren.env_key="DISPATCH_PROVIDER_KEY"'));
  assert.deepEqual(args.slice(args.indexOf('-m'), args.indexOf('-m') + 2), ['-m', 'deepseek-v4.1-flash']);
  // No size known: a hosted model gets a 1M window (Codex alone would assume ~258K); a known one is passed as is.
  assert.ok(args.includes('model_context_window=1000000'));
  assert.ok(l.codexArgs({ name: 'Evren', baseURL: 'https://example.test/v1', model: 'glm', context: 202752 }).includes('model_context_window=202752'));
  // ChatGPT apps off (they flooded every request on a model Codex has no metadata for); retries for 429 busy answers.
  assert.ok(args.includes('features.apps=false'));
  assert.ok(args.includes('model_providers.dispatch_evren.request_max_retries=10'));
  assert.ok(args.includes('model_providers.dispatch_evren.stream_max_retries=10'));
  assert.equal(l.viaCodex({ api: 'responses' }), true);
  assert.equal(l.viaCodex({ api: 'chat' }), false);
});

test('probeResponses, detectApi, and redetect against stub HTTP server', async () => {
  const http = require('node:http');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-probe-'));
  const before = process.env.DISPATCH_HOME; process.env.DISPATCH_HOME = dir;
  const srv = http.createServer((req, res) => {
    if (req.url === '/resp/v1/responses' && req.method === 'POST') { res.writeHead(200, { 'content-type': 'application/json' }); return res.end('{}'); }
    res.writeHead(404); res.end();
  });
  await new Promise(r => srv.listen(0, '127.0.0.1', r));
  const base = `http://127.0.0.1:${srv.address().port}`;
  try {
    const api = require('./local-ai.cjs');
    api.setVault({ seal: t => 'S:' + t, open: s => s.slice(2) });
    assert.equal(await api.probeResponses({ baseURL: base + '/resp/v1', model: 'm1' }), true);
    assert.equal(await api.probeResponses({ baseURL: base + '/chat/v1', model: 'm1' }), false);
    assert.equal(await api.detectApi({ baseURL: base + '/resp/v1', model: 'm1' }), 'responses');
    assert.equal(await api.detectApi({ baseURL: base + '/chat/v1', model: 'm1' }), 'chat');
    assert.equal(await api.detectApi({ baseURL: base + '/chat/v1', model: 'm1', api: 'responses' }), 'responses');
    const root = path.join(dir, '.dispatch'); fs.mkdirSync(root, { recursive: true });
    fs.writeFileSync(path.join(root, 'local-ai.json'), JSON.stringify([
      { model: 'm1', name: 'Resp', baseURL: base + '/resp/v1', api: 'chat', key: 'S:tok1' },
      { model: 'm2', name: 'Chat', baseURL: base + '/chat/v1', api: 'chat', key: 'S:tok2' },
    ]));
    assert.equal(await api.redetect(), true);
    assert.equal(api.read('m1').api, 'responses');
    assert.equal(api.read('m1').probed, true);
    assert.equal(api.read('m2').api, 'chat');
    assert.equal(api.read('m2').probed, true);
    assert.equal(await api.redetect(), false);
  } finally {
    srv.close();
    if (before === undefined) delete process.env.DISPATCH_HOME; else process.env.DISPATCH_HOME = before;
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('a router model ("auto") gets the largest window of its server, not the small one /models reports', () => {
  const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-router-')); const prev = process.env.DISPATCH_HOME; process.env.DISPATCH_HOME = home;
  try {
    fs.mkdirSync(path.join(home, '.dispatch'));
    fs.writeFileSync(path.join(home, '.dispatch', 'local-ai.json'), JSON.stringify([
      { baseURL: 'https://example.test/v1', model: 'auto', name: 'Evren', context: 32768 },
      { baseURL: 'https://example.test/v1', model: 'big', name: 'Evren', context: 262144 },
    ]));
    const l = require('./local-ai.cjs');
    assert.ok(l.codexArgs({ name: 'Evren', baseURL: 'https://example.test/v1', model: 'auto', context: 32768 }).includes('model_context_window=262144'));
    assert.ok(l.codexArgs({ name: 'Evren', baseURL: 'https://example.test/v1', model: 'small', context: 32768 }).includes('model_context_window=32768'));
  } finally { if (prev === undefined) delete process.env.DISPATCH_HOME; else process.env.DISPATCH_HOME = prev; fs.rmSync(home, { recursive: true, force: true }); }
});
