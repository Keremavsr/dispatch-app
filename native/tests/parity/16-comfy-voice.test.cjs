// ComfyUI and VoiceStudio bridges (mcp-comfy.cjs / mcp-voice.cjs ↔ back/mcp_comfy.rs / back/mcp_voice.rs): a UI workflow as an API
// prompt, the models a template needs, and audio in a tool result saved to Outputs.
const { test, assert, fs, path, rust, js, temp, put } = require('./common.cjs');
const http = require('node:http');

const ROOT = temp(), WS = temp(), LOG = path.join(WS, '.dispatch', 'outputs.jsonl');
// Set before the Rust side starts: it takes this environment with it.
Object.assign(process.env, { COMFY_ROOT: ROOT, DISPATCH_OUTPUTS: LOG, DISPATCH_AGENT: 'singer' });
put(path.join(ROOT, 'ComfyUI'), 'main.py', ''); put(path.join(ROOT, 'ComfyUI', 'models', 'checkpoints'), 'have.safetensors', 'x');
const DEFS = {
  CheckpointLoaderSimple: { input: { required: { ckpt_name: [['have.safetensors', 'b.safetensors']] } }, output: ['MODEL', 'CLIP', 'VAE'] },
  CLIPTextEncode: { input: { required: { text: ['STRING', { multiline: true }], clip: ['CLIP'] } }, output: ['CONDITIONING'] },
  KSampler: { input: { required: { model: ['MODEL'], seed: ['INT', { control_after_generate: true }], steps: ['INT'], cfg: ['FLOAT'], sampler_name: [['euler']], positive: ['CONDITIONING'], negative: ['CONDITIONING'] }, optional: { denoise: ['FLOAT'] } }, output: ['LATENT'] },
  SaveImage: { input: { required: { images: ['IMAGE'], filename_prefix: ['STRING'] } }, output: [] },
};
const GRAPH = { nodes: [
  { id: 1, type: 'CheckpointLoaderSimple', widgets_values: ['have.safetensors'], properties: { models: [{ name: 'have.safetensors', directory: 'checkpoints', url: 'https://x/have' }, { name: 'missing.safetensors', directory: 'loras', url: 'https://x/m' }] } },
  { id: 2, type: 'CLIPTextEncode', title: 'Positive ş', inputs: [{ name: 'clip', link: 10 }], widgets_values: ['a cat'] },
  { id: 3, type: 'PrimitiveNode', widgets_values: ['from primitive'] },
  { id: 4, type: 'CLIPTextEncode', inputs: [{ name: 'clip', link: 11 }, { name: 'text', link: 12 }], widgets_values: ['ignored'] },
  { id: 5, type: 'Reroute', inputs: [{ name: '', link: 13 }] },
  { id: 6, type: 'KSampler', inputs: [{ name: 'model', link: 14 }, { name: 'positive', link: 15 }, { name: 'negative', link: 16 }], widgets_values: [42, 'randomize', 20, 7.5, 'euler', 0.9] },
  { id: 7, type: 'Note', widgets_values: ['hi'] }, { id: 8, type: 'Muted', mode: 2 }, { id: 9, type: 'CustomThing' },
  { id: 12, type: 'SaveImage', mode: 4, inputs: [{ name: 'images', link: 17 }] },
  { id: 13, type: 'SaveImage', inputs: [{ name: 'images', link: 18 }], widgets_values: { filename_prefix: 'named', images: 'no' } },
], links: [[10, 1, 1, 2, 0, 'CLIP'], [11, 5, 0, 4, 0, 'CLIP'], [12, 3, 0, 4, 1, 'STRING'], [13, 1, 1, 5, 0, 'CLIP'], [14, 1, 0, 6, 0, 'MODEL'], { id: 15, origin_id: 2, origin_slot: 0 }, { id: 16, origin_id: 4, origin_slot: 0 }, [17, 6, 0, 12, 0], [18, 12, 0, 13, 0]],
  definitions: { subgraphs: [{ id: 'sg', nodes: [{ properties: { models: [{ name: 'have.safetensors', directory: 'checkpoints', url: 'https://x/have2' }] } }] }] } };

test('comfy: workflow to API prompt, models of a template', async () => {
  const srv = http.createServer((q, r) => { r.setHeader('content-type', 'application/json'); r.end(JSON.stringify(q.url === '/object_info' ? DEFS : {})); });
  await new Promise(r => srv.listen(0, '127.0.0.1', r));
  process.env.COMFY_URL = `http://127.0.0.1:${srv.address().port}`; process.env.COMFY_ROOT = ROOT;
  const c = require(path.join(__dirname, '../../../desktop/old-core/mcp-comfy.cjs'));
  assert.deepEqual(await rust('comfy.toApi', GRAPH, DEFS), await js(() => c.toApi(GRAPH)));
  const sub = { ...GRAPH, nodes: [...GRAPH.nodes, { id: 20, type: 'sg' }] };
  assert.deepEqual(await rust('comfy.toApi', sub, DEFS), await js(() => c.toApi(sub)));
  srv.close();
});
test('comfy: models', async () => {
  const c = require(path.join(__dirname, '../../../desktop/old-core/mcp-comfy.cjs'));
  // The Rust side reads COMFY_ROOT when it is asked; the JS side read it when it was loaded (same value).
  assert.deepEqual(await rust('comfy.models', GRAPH), await js(() => c.collectModels(GRAPH)));
});
test('voice: audio in a result goes to Outputs', async () => {
  process.env.DISPATCH_OUTPUTS = LOG; process.env.DISPATCH_AGENT = 'singer';
  const v = require(path.join(__dirname, '../../../desktop/old-core/mcp-voice.cjs'));
  const file = put(WS, 'made.wav', 'RIFF....');
  const result = () => ({ content: [{ type: 'audio', data: Buffer.from('abc').toString('base64'), mimeType: 'audio/mpeg' }, { type: 'text', text: JSON.stringify({ wav_base64: Buffer.from('w').toString('base64'), name: 'x' }) }, { type: 'text', text: JSON.stringify({ output_path: file }) }, { type: 'text', text: 'not json' }, { type: 'image', data: 'zz' }] });
  const tidy = x => JSON.parse(JSON.stringify(x).replace(/voice_[^"\\]*?\.(mpeg|wav)/g, 'voice_X.$1'));
  const j = await js(() => v.capture(result())); const r = await rust('voice.capture', result());
  assert.deepEqual(tidy(r), tidy(j));
  const lines = fs.readFileSync(LOG, 'utf8').trim().split('\n').map(l => { const o = JSON.parse(l); delete o.time; return tidy(o); });
  assert.equal(lines.length, 6); assert.deepEqual(lines.slice(0, 3), lines.slice(3));
});
