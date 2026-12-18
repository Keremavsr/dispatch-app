// Custom AI providers: any OpenAI-compatible server run through OpenCode. A local server (llama.cpp, LM Studio,
// Ollama) needs only an address; a hosted one (EVREN, OpenRouter, Groq, ...) takes an HTTPS address and an API key.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const iconIds = new Set(require('./local-icons.json').map(icon => icon.id));
const file = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch', 'local-ai.json');
const LOCAL_HOSTS = ['127.0.0.1', 'localhost', '[::1]'];
// API keys are sealed with the OS keystore (Electron safeStorage); main.cjs sets the vault.
let vault = { seal: () => { throw new Error('This computer cannot store API keys securely.'); }, open: () => '' };
function setVault(v) { vault = v; }
function raw() { try { const data = JSON.parse(fs.readFileSync(file(), 'utf8')); return (Array.isArray(data) ? data : [data]).map(item => ({ ...validate(item), ...(item.key ? { key: String(item.key) } : {}) })); } catch { return []; } }
// What the renderer sees: never the key itself, only whether one is saved.
const strip = ({ key, ...item }) => ({ ...item, hasKey: !!key });
function list() { return raw().map(strip); }
function find(model) { const items = raw(); return model && model !== 'default' ? items.find(item => item.model === model) || null : items[0] || null; }
function read(model) { const item = find(model); return item ? strip(item) : null; }
function apiKey(model) { const item = find(model); if (!item?.key) return ''; try { return vault.open(item.key); } catch { return ''; } }
function write(items) { fs.mkdirSync(path.dirname(file()), { recursive: true }); fs.writeFileSync(file(), JSON.stringify(items, null, 2)); }
const isLocal = url => LOCAL_HOSTS.includes(new URL(url).hostname);
function validate(config) {
  const url = new URL(String(config.baseURL || '').trim());
  if (url.username || url.password || url.search || url.hash) throw new Error('Enter the server address without credentials or query parameters.');
  if (url.protocol === 'http:' ? !LOCAL_HOSTS.includes(url.hostname) : url.protocol !== 'https:') throw new Error('Use HTTPS for a remote server (plain HTTP only on this computer).');
  const model = String(config.model || '').trim();
  if (!model || model.length > 200 || /[\r\n]/.test(model)) throw new Error('Enter a valid model ID.');
  const icon = config.icon || 'default';
  if (typeof icon !== 'string' || (!iconIds.has(icon) && !/^data:image\/png;base64,[A-Za-z0-9+/=]+$/.test(icon)) || icon.length > 1500000) throw new Error('Invalid provider icon.');
  const name = String(config.name || model).trim(); if (!name || name.length > 100 || /[\r\n]/.test(name)) throw new Error('Enter a valid provider name.');
  const limit = (v, min, max) => { const n = Math.round(Number(v)); return Number.isFinite(n) && n >= min && n <= max ? n : undefined; };
  const context = limit(config.context, 1024, 10000000), output = limit(config.output, 256, 1000000);
  // chat: /chat/completions (OpenAI-compatible, the common case). responses: OpenAI's /responses API, the one Codex speaks.
  const api = config.api === 'responses' ? 'responses' : 'chat';
  return { baseURL: url.toString().replace(/\/+$/, ''), model, icon, name, api, ...(config.probed ? { probed: true } : {}), ...(config.sized ? { sized: true } : {}),...(context ? { context } : {}), ...(output ? { output } : {}) };
}
function cleanKey(k) { const key = String(k || '').trim(); if (key.length > 1000 || /[\s]/.test(key)) throw new Error('Enter a valid API key.'); return key; }
// config.apiKey: a new key; empty keeps the saved one; config.clearKey removes it.
// config.models: several models of one multi-model key (OpenRouter, EVREN...) saved at once; each becomes its own
// provider (local:<model>) sharing the address, key and icon. A model already saved is updated, never duplicated.
function save(config) {
  const models = Array.isArray(config.models) && config.models.length ? [...new Set(config.models.map(m => String(m).trim()).filter(Boolean))] : [config.model];
  if (models.length > 100) throw new Error('Choose at most 100 models at once.');
  const values = models.map(model => validate({ ...config, model, context: config.context || config.contexts?.[model] }));
  const key = cleanKey(config.apiKey); const items = raw();
  const sealed = key ? vault.seal(key) : '';
  const saved = values.map(value => {
    const index = items.findIndex(item => item.model.toLowerCase() === value.model.toLowerCase());
    const keep = config.clearKey ? '' : sealed || (index >= 0 ? items[index].key : '') || items.find(item => item.baseURL === value.baseURL && item.key)?.key || '';
    const entry = { ...value, ...(keep ? { key: keep } : {}) };
    if (index >= 0) items[index] = entry; else items.push(entry);
    return entry;
  });
  write(items); return { ...strip(saved[0]), count: saved.length };
}
// The name shown for one saved model: the provider name, plus the model when one key serves several.
function label(model) { const items = raw(); const item = items.find(x => x.model === model); if (!item) return ''; return items.filter(x => x.name === item.name).length > 1 ? `${item.name} · ${item.model}` : item.name; }
// Model lists mix chat models with embedding, OCR, speech and safety models; those cannot drive an agent.
const NOT_CHAT = /(embed|rerank|ocr|asr|whisper|tts|speech|voxcpm|guard|moderation|dall-?e|image-gen|stable-diffusion|flux)/i;
function remove(model) { const items = raw(); const next = items.filter(item => item.model !== model); if (next.length === items.length) throw new Error('Provider not found.'); write(next); return next.map(strip); }
// Does this server speak the OpenAI Responses API (what the Codex CLI needs)? One small POST <baseURL>/responses:
// only a 2xx counts. A server without it answers 404/405/400 on that path and stays on the OpenCode path.
async function probeResponses(config) {
  let value; try { value = validate({ ...config, model: config.model || (Array.isArray(config.models) && config.models[0]) || 'any' }); } catch { return false; }
  let key = ''; try { key = cleanKey(config.apiKey) || apiKey(value.model); } catch { return false; }
  try {
    const response = await fetch(value.baseURL + '/responses', { method: 'POST', headers: { 'Content-Type': 'application/json', ...headers(key) }, body: JSON.stringify({ model: value.model, input: 'ping', max_output_tokens: 16 }), signal: AbortSignal.timeout(isLocal(value.baseURL) ? 8000 : 20000) });
    try { await response.arrayBuffer(); } catch {}
    return response.status >= 200 && response.status < 300;
  } catch { return false; }
}
// Probe once at save time and store api: 'responses' | 'chat' (an explicit api from the caller wins).
async function detectApi(config) { if (config.api === 'responses' || config.api === 'chat') return config.api; return (await probeResponses(config)) ? 'responses' : 'chat'; }
// Entries saved by older versions were never probed: probe them once, in the background, and keep the result.
async function redetect() {
  const items = raw(); let changed = false; const done = new Map();
  for (const item of items.filter(x => !x.probed && x.key)) {
    if (!done.has(item.baseURL)) done.set(item.baseURL, (await probeResponses({ ...item, apiKey: apiKey(item.model) })) ? 'responses' : 'chat');
    item.api = done.get(item.baseURL); item.probed = true; changed = true;
  }
  // Entries saved before the context window was read from the server: read it once (sized marks that it was asked).
  const sizes = new Map();
  // A server on this computer may be off at start: it is asked again on every start until it answers.
  for (const item of items.filter(x => !x.context && (isLocal(x.baseURL) || !x.sized))) {
    if (!sizes.has(item.baseURL)) { const r = await check({ ...item, apiKey: apiKey(item.model) }).catch(() => null); sizes.set(item.baseURL, r?.ok ? r.contexts || {} : null); }
    const found = sizes.get(item.baseURL); if (!found) continue;
    if (found[item.model]) item.context = found[item.model];
    item.sized = true; changed = true;
  }
  if (changed) write(items); return changed;
}
// The Codex CLI route: a custom provider per run. The key stays in the child environment (DISPATCH_PROVIDER_KEY).
const viaCodex = item => !!item && item.api === 'responses';
const PROVIDER_ENV = 'DISPATCH_PROVIDER_KEY';
const HOSTED_CONTEXT = 1000000;
// A router model ("auto") answers with whichever model the server picks, and /models gives it the smallest window
// (EVREN: 32K). Codex then compacted after every tool call (the Dispatch prompt and tools alone fill most of 32K), the
// turn never ended and the chat showed only "thinking". The server took 35K requests on "auto", so the window is the
// largest of that server's other models.
const ROUTER = /^(auto|router|default|best)$/i;
function routerWindow(value) {
  if (!ROUTER.test(String(value.model || '')) || isLocal(value.baseURL)) return 0;
  const others = raw().filter(item => item.baseURL === value.baseURL && !ROUTER.test(item.model) && item.context);
  return others.length ? Math.max(value.context || 0, ...others.map(item => item.context)) : Math.max(value.context || 0, HOSTED_CONTEXT);
}
function codexArgs(value) {
  const id = 'dispatch_' + (String(value.name || 'custom').toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 30) || 'custom');
  const q = JSON.stringify, p = `model_providers.${id}`;
  // features.apps=false: the user's ChatGPT apps need a ChatGPT sign-in and do not work on another provider anyway, and
  // for a model Codex has no metadata for they are sent inline instead of deferred: ~165K tokens in every request,
  // which filled the context at once (and closed smaller-context models on their first turn).
  // Retries: shared hosted APIs answer 429 "busy" (per-account concurrency caps) and drop streams; Codex's default of
  // 4 quick retries gave up within seconds. 10 with its exponential backoff waits a few minutes before giving up.
  const args = ['-c', 'features.apps=false', '-c', `${p}.name=${q(value.name || 'Custom AI')}`, '-c', `${p}.base_url=${q(value.baseURL)}`, '-c', `${p}.env_key=${q(PROVIDER_ENV)}`, '-c', `${p}.wire_api="responses"`, '-c', `${p}.request_max_retries=10`, '-c', `${p}.stream_max_retries=10`, '-c', `model_provider=${q(id)}`, '-m', value.model];
  // Codex knows no window for a model it has no metadata for and falls back to ~258K. Give it the real one (from the
  // server's /models or set by the user); a hosted model nobody told us about gets 1M.
  const window = routerWindow(value) || value.context || (isLocal(value.baseURL) ? 0 : HOSTED_CONTEXT);
  // Codex compacts at ~90% of the window, checked after a request: one big message on top (a long paste) went past the
  // window with the server's 16K answer reserve (Evren, 262K: 245K + 16K). Compact earlier, leaving room for both.
  if (window) args.push('-c', `model_context_window=${window}`, '-c', `model_auto_compact_token_limit=${Math.max(8192, Math.floor(window * 0.85) - 16384)}`);
  return args;
}
// The context window each model has, when the server's /models says so (EVREN, OpenRouter, vLLM, LM Studio...).
function contextsOf(json) {
  const out = {};
  for (const x of Array.isArray(json?.data) ? json.data : []) {
    const n = Math.round(Number(x?.context_length || x?.context_window || x?.max_context_length || x?.top_provider?.context_length || x?.max_model_len || x?.loaded_context_length || 0));
    if (x?.id && n >= 1024 && n <= 10000000) out[x.id] = n;
  }
  return out;
}
// llama.cpp lists no window in /models; its /props has the one the server was started with (-c).
async function propsWindow(baseURL) {
  try { const r = await fetch(new URL('/props', baseURL), { signal: AbortSignal.timeout(3000) }); if (!r.ok) return 0; const j = await r.json(); const n = Math.round(Number(j?.default_generation_settings?.n_ctx || j?.n_ctx || 0)); return n >= 1024 ? n : 0; } catch { return 0; }
}
// Servers that tag models by task (EVREN: chat, vision chat, ocr, embedding...): every chat kind can run an agent,
// the rest cannot. Matching the non-chat tasks keeps a vision chat model (qwen3-vl) in the list.
const NOT_CHAT_TASK = /ocr|embed|rerank|guard|moderat|transcri|asr|tts|speech|decision|classif/i;
function headers(key) { return key ? { Authorization: `Bearer ${key}` } : {}; }
async function check(config) {
  // The model may still be unchosen: connecting is how the user gets the list to choose from.
  let value; try { value = validate({ ...config, model: config.model || (Array.isArray(config.models) && config.models[0]) || 'any' }); } catch (e) { return { ok: false, error: String(e.message || e) }; }
  const key = cleanKey(config.apiKey) || apiKey(value.model);
  try {
    const response = await fetch(value.baseURL + '/models', { headers: headers(key), signal: AbortSignal.timeout(isLocal(value.baseURL) ? 4000 : 10000) });
    if (!response.ok) {
      let code = ''; try { const body = await response.json(); code = body?.error?.code || ''; } catch {}
      if (response.status === 401) throw new Error(key ? 'The API key was rejected (HTTP 401).' : 'This server needs an API key.');
      if (code === 'terms_not_accepted') throw new Error('Accept the provider\'s terms of use first (on its website), then test again.');
      throw new Error(`Server returned HTTP ${response.status}${code ? ` (${code})` : ''}`);
    }
    const json = await response.json(); const all = Array.isArray(json.data) ? json.data.filter(x => !x.task || !NOT_CHAT_TASK.test(String(x.task))).map(x => x.id).filter(Boolean) : [];
    const ids = [...all.filter(id => !NOT_CHAT.test(id)).sort((a, b) => a.localeCompare(b)), ...all.filter(id => NOT_CHAT.test(id))];
    const contexts = contextsOf(json);
    if (isLocal(value.baseURL) && !Object.keys(contexts).length) { const n = await propsWindow(value.baseURL); if (n) for (const id of ids) contexts[id] = n; }
    return { ok: true, models: ids, other: ids.filter(id => NOT_CHAT.test(id)), matches: ids.includes(value.model), contexts };
  } catch (e) { return { ok: false, error: String(e.message || e) }; }
}
// A model server on this computer before a message goes to it: 'up', 'loading' (llama.cpp answers 503 meanwhile) or 'down'.
async function ready(model) {
  const item = read(model); if (!item || !isLocal(item.baseURL)) return { state: 'up' };
  const at = { url: item.baseURL, name: item.name };
  try {
    const h = await fetch(new URL('/health', item.baseURL), { signal: AbortSignal.timeout(3000) }).catch(e => { throw e; });
    if (h.status === 503) return { state: 'loading', ...at };
  } catch { return { state: 'down', ...at }; }
  // Up and its window never read (it was off when Dispatch started): read it now, for the context warning.
  if (!item.context) measure(model).catch(() => {});
  return { state: 'up', ...at };
}
async function measure(model) {
  const items = raw(); const item = items.find(x => x.model === model); if (!item || item.context) return false;
  const r = await check({ ...item, apiKey: apiKey(item.model) }).catch(() => null);
  const n = r?.ok && r.contexts?.[item.model]; if (!n) return false;
  item.context = n; write(items); onMeasured(); return true;
}
let onMeasured = () => {};
function setOnMeasured(fn) { onMeasured = fn; }
// OpenCode config for one provider. The key goes in the agent's own environment only (OPENCODE_CONFIG_CONTENT).
const contextOf = model => { const v = read(model); return v ? routerWindow(v) || v.context || (isLocal(v.baseURL) ? 16384 : HOSTED_CONTEXT) : null; };
function envConfig(value, key = apiKey(value.model)) {
  const local = isLocal(value.baseURL);
  const limit = { context: value.context || (local ? 16384 : HOSTED_CONTEXT), output: value.output || (local ? 4096 : 16384) };
  return JSON.stringify({ provider: { 'dispatch-local': { npm: value.api === 'responses' ? '@ai-sdk/openai' : '@ai-sdk/openai-compatible', name: value.name || 'Dispatch Custom AI', options: { baseURL: value.baseURL, ...(key ? { apiKey: key } : {}) }, models: { [value.model]: { name: value.model, limit } } } } });
}
module.exports = { setOnMeasured, probeResponses, detectApi, redetect, viaCodex, codexArgs, PROVIDER_ENV, ready, contextOf, label, read, list, save, remove, check, envConfig, apiKey, setVault, isLocal };
