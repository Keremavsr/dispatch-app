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
  assert.deepEqual(args.slice(-2), ['-m', 'deepseek-v4.1-flash']);
  assert.equal(l.viaCodex({ api: 'responses' }), true);
  assert.equal(l.viaCodex({ api: 'chat' }), false);
});
