// Bellyflop (tools/bellyflop): its settings file and the bridge that lets it ask an image model.
// The settings live in ~/.dispatch/bellyflop.json; bellyflop.exe rereads them before every step, so a change in the
// Bellyflop screen takes effect at once, even for agents already running. The image model is one of the custom AI
// providers (local-ai.cjs). Its API key never leaves Dispatch: bellyflop.exe sends the picture to this bridge, the
// bridge asks the model and hands back text, so the agent driving the computer never pays for the picture.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const http = require('node:http');
const crypto = require('node:crypto');
const { spawn } = require('node:child_process');
const localAI = require('./local-ai.cjs');

const file = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch', 'bellyflop.json');
const bridgeFile = () => path.join(path.dirname(file()), 'bellyflop-bridge.json');
// vision is a model id, visionProvider the provider name it belongs to (two providers can offer the same model).
// driver: who does the steps. 'self' = the agent that called Bellyflop; 'helper' = it hands the whole job to a
// helper agent on a cheaper model (helper), which does the steps and reports back in one line.
// visionProvider and helperProvider: 'claude' or 'codex' (their CLIs, on the user's own sign-in) or a custom provider's
// name (Evren, ...), whose models are called with the key Dispatch keeps.
const CLI = ['claude', 'codex'];
const DEFAULTS = Object.freeze({ pointer: 'own', speed: 'normal', typing: 'normal', vision: '', visionProvider: '', pictures: 'vision', driver: 'self', helper: 'claude-haiku-5-5', helperProvider: 'claude', live: 'off', mic: 'always', talkKey: '0xA3', speak: 'off', touch: 'pause', goggles: 'off' });
const CHOICES = { pointer: ['own', 'real'], speed: ['slow', 'normal', 'fast'], typing: ['careful', 'normal', 'fast'], pictures: ['vision', 'agent'], driver: ['self', 'helper'], live: ['off', 'on'], mic: ['always', 'hold'], talkKey: ['0xA3', '0xA5', '0x91', '0x13'], speak: ['off', 'on'], touch: ['pause', 'keep', 'stop'], goggles: ['off', 'auto', 'gpu', 'cpu'] };
const TEXT = ['vision', 'visionProvider', 'helper', 'helperProvider'];

function get() {
  let saved = {};
  try { saved = JSON.parse(fs.readFileSync(file(), 'utf8')) || {}; } catch {}
  const out = { ...DEFAULTS };
  for (const [k, allowed] of Object.entries(CHOICES)) if (allowed.includes(saved[k])) out[k] = saved[k];
  for (const k of TEXT) if (typeof saved[k] === 'string' && saved[k].length <= 200) out[k] = saved[k];
  if (!out.helper) out.helper = DEFAULTS.helper;
  return out;
}

function set(patch = {}) {
  const next = get();
  for (const [k, allowed] of Object.entries(CHOICES)) if (k in patch) { if (!allowed.includes(patch[k])) throw new Error(`Invalid ${k}`); next[k] = patch[k]; }
  if ('vision' in patch || 'visionProvider' in patch) {
    const model = String(('vision' in patch ? patch.vision : next.vision) || '');
    const provider = String(('visionProvider' in patch ? patch.visionProvider : next.visionProvider) || '');
    if (model && !CLI.includes(provider) && !entry(model, provider)) throw new Error('That model is not one of your custom AI providers.');
    next.vision = model;
    next.visionProvider = model ? provider : String(patch.visionProvider ?? '');
  }
  if ('helper' in patch || 'helperProvider' in patch) {
    const model = String(('helper' in patch ? patch.helper : next.helper) || '').slice(0, 200);
    const provider = String(('helperProvider' in patch ? patch.helperProvider : next.helperProvider) || 'claude').slice(0, 200);
    if (!model) throw new Error('Choose a model for the helper agent.');
    if (!CLI.includes(provider) && !entry(model, provider)) throw new Error('That model is not one of your custom AI providers.');
    next.helper = model; next.helperProvider = provider;
  }
  fs.mkdirSync(path.dirname(file()), { recursive: true });
  // write then rename, so bellyflop.exe never reads half a file
  const tmp = file() + '.tmp';
  fs.writeFileSync(tmp, JSON.stringify(next, null, 2));
  fs.renameSync(tmp, file());
  return next;
}

const SYSTEM = 'You read screenshots for an agent that operates a Windows computer. Answer the question about the picture precisely and briefly, in plain text. '
  + 'When you mention something the agent could click or type into, give its center as (x, y) in this picture\'s pixels, measured from the top-left corner. '
  + 'Quote visible text exactly. If you cannot see what is asked, say so plainly; never guess.';

const providerOf = item => item.name || 'Local AI';
/** The saved provider entry for a model, matched on the provider too when one is given. */
function entry(model, provider) {
  return localAI.list().find(item => item.model === model && (!provider || providerOf(item) === provider)) || null;
}

/** Asks the chosen image model about a PNG (base64). Resolves to the model's text answer. */
async function see({ image, question, width, height }, model = get().vision, provider = model === get().vision ? get().visionProvider : '') {
  if (!model) throw new Error('No image model is chosen in Bellyflop settings.');
  if (CLI.includes(provider)) return seeCli({ image, question, width, height }, provider, model);
  const cfg = entry(model, provider);
  if (!cfg) throw new Error(`The image model "${model}" is no longer one of your custom AI providers.`);
  const key = localAI.apiKey(model);
  const prompt = `The picture is ${width || '?'}x${height || '?'} pixels.\n\n${String(question || 'Describe what is on screen: the app, the main controls and any text that matters.').slice(0, 4000)}`;
  const dataUrl = `data:image/png;base64,${image}`;
  // Images over /chat/completions work on most OpenAI-compatible servers (on Evren, Responses rejects them for
  // several models); a provider set to Responses gets that format as a second try.
  const formats = cfg.api === 'responses' ? ['chat', 'responses'] : ['chat'];
  let lastError = null;
  for (const format of formats) {
    try { return { ...(await ask(cfg, key, format, prompt, dataUrl)), name: cfg.name, model: cfg.model }; }
    catch (e) { lastError = e; }
  }
  throw lastError;
}

async function ask(cfg, key, format, prompt, dataUrl) {
  const responses = format === 'responses';
  const body = responses
    ? { model: cfg.model, instructions: SYSTEM, input: [{ role: 'user', content: [{ type: 'input_text', text: prompt }, { type: 'input_image', image_url: dataUrl }] }], max_output_tokens: 2000 }
    : { model: cfg.model, temperature: 0, max_tokens: 2000, messages: [{ role: 'system', content: SYSTEM }, { role: 'user', content: [{ type: 'text', text: prompt }, { type: 'image_url', image_url: { url: dataUrl } }] }] };
  const label = cfg.name || cfg.model;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), 90000);
  try {
    const res = await fetch(`${cfg.baseURL}/${responses ? 'responses' : 'chat/completions'}`, { method: 'POST', signal: ctl.signal, headers: { 'Content-Type': 'application/json', ...(key ? { Authorization: `Bearer ${key}` } : {}) }, body: JSON.stringify(body) });
    const text = await res.text();
    if (!res.ok) throw new Error(`${label} answered ${res.status}: ${text.slice(0, 300)}`);
    const data = JSON.parse(text);
    const answer = responses
      ? (data.output_text || (data.output || []).flatMap(o => o.content || []).map(c => c.text || '').join(''))
      : (() => { const c = data.choices?.[0]?.message?.content; return Array.isArray(c) ? c.map(p => p.text || '').join('') : c; })();
    if (!String(answer || '').trim()) throw new Error(`${label} (${cfg.model}) returned no text. This model probably does not read images.`);
    return { text: String(answer).trim() };
  } catch (e) {
    if (e.name === 'AbortError') throw new Error(`${label} (${cfg.model}) did not answer within 90 seconds.`);
    throw e;
  } finally { clearTimeout(timer); }
}

// When the image model cannot answer (often: it does not read pictures), Dispatch shows a notice, at most once per
// model every ten minutes, so the user learns it while Bellyflop works instead of from a confused agent.
let notice = () => {};
const noticed = new Map();
function onFailure(fn) { notice = fn; }
function tell(error) {
  const { vision, visionProvider } = get();
  const id = `${visionProvider}|${vision}`;
  if (Date.now() - (noticed.get(id) || 0) < 10 * 60 * 1000) return;
  noticed.set(id, Date.now());
  const text = String(error.message || error);
  const noPictures = /image|vision|multimodal|picture|feature_not_enabled|no text/i.test(text);
  notice(noPictures
    ? `Bellyflop: ${vision}${visionProvider ? ` (${visionProvider})` : ''} does not seem to read pictures. Choose another image model on the Bellyflop page.`
    : `Bellyflop could not ask its image model ${vision}: ${text.slice(0, 200)}`);
}

// The helper agent: Claude Code on the chosen model, with only Bellyflop's tools (its own Bellyflop, marked inner,
// never hands work on again) and the pilot template's instructions. One job at a time; it answers with its report.
let runner = { resolve: cmd => ({ file: cmd, args: [] }), exe: 'bellyflop' };
function setRunner(r) { runner = { ...runner, ...r }; }
let helperBusy = false;
function pilotPrompt() {
  try { return fs.readFileSync(path.join(__dirname, 'builtin-agents', 'pilot.md'), 'utf8').replace(/^---[\s\S]*?---\s*/, '').trim(); }
  catch { return 'You operate the user\'s Windows computer with the Bellyflop tools. Start with look, act by element number, and reply in one or two short lines with what you did and the result.'; }
}
/** Runs a CLI to the end. prompt goes in on stdin when given (a long prompt through codex.cmd's cmd.exe breaks). */
// The helper's processes, so live mode can stop a job (the whole tree: a .cmd shim starts the real CLI).
const running = new Set();
function stopTask() { for (const c of running) { try { if (process.platform === 'win32') spawn('taskkill', ['/pid', String(c.pid), '/T', '/F'], { windowsHide: true }); else c.kill(); } catch {} } }
function runCli(cmd, args, { prompt, env, timeoutMs = 15 * 60 * 1000 } = {}) {
  const dir = path.dirname(file());
  fs.mkdirSync(dir, { recursive: true });
  const bin = runner.resolve(cmd);
  return new Promise((resolve, reject) => {
    let out = '', err = '';
    const child = spawn(bin.file, [...bin.args, ...args], { cwd: dir, env: { ...process.env, ...(env || {}) }, stdio: [prompt ? 'pipe' : 'ignore', 'pipe', 'pipe'], windowsHide: true });
    running.add(child); child.on('close', () => running.delete(child));
    const timer = setTimeout(() => { try { child.kill(); } catch {} }, timeoutMs);
    if (prompt) { child.stdin.on('error', () => {}); child.stdin.end(prompt); }
    child.stdout.on('data', d => { out += d; if (out.length > 4e6) out = out.slice(-2e6); });
    child.stderr.on('data', d => { err += d; if (err.length > 20000) err = err.slice(-10000); });
    child.on('error', e => { clearTimeout(timer); reject(new Error(`${cmd} could not start: ${e.message}`)); });
    child.on('close', code => { clearTimeout(timer); resolve({ out, err, code }); });
  });
}
const lastJson = out => { try { return JSON.parse(out.trim().split('\n').pop()); } catch { return null; } };
function tempFile(name) {
  const dir = path.join(path.dirname(file()), 'bellyflop-tmp');
  fs.mkdirSync(dir, { recursive: true });
  return path.join(dir, `${Date.now()}-${crypto.randomBytes(3).toString('hex')}-${name}`);
}

/** Claude or Codex looks at the picture through its CLI, on the user's own sign-in. */
async function seeCli({ image, question, width, height }, provider, model) {
  const png = tempFile('screen.png');
  fs.writeFileSync(png, Buffer.from(String(image || ''), 'base64'));
  const prompt = `The picture is ${width || '?'}x${height || '?'} pixels.\n\n${String(question || 'Describe what is on screen.').slice(0, 4000)}`;
  try {
    if (provider === 'claude') {
      const r = await runCli('claude', ['-p', '--model', model, '--output-format', 'json', '--tools', 'Read', '--allowedTools', 'Read', '--add-dir', path.dirname(png), '--append-system-prompt', SYSTEM], { prompt: `Read the picture at ${png}, then answer.\n\n${prompt}`, timeoutMs: 120000 });
      const j = lastJson(r.out);
      if (!j || j.is_error) throw new Error(`Claude (${model}) could not answer: ${String(j?.result || r.err || 'no answer').trim().slice(0, 300)}`);
      return { text: String(j.result || '').trim(), name: 'Claude', model };
    }
    const last = tempFile('answer.txt');
    const r = await runCli('codex', ['exec', '--skip-git-repo-check', '--ephemeral', '--sandbox', 'read-only', '-m', model, '-i', png, '-o', last, '-'], { prompt: `${SYSTEM}\n\n${prompt}`, timeoutMs: 120000 });
    const text = fs.existsSync(last) ? fs.readFileSync(last, 'utf8').trim() : '';
    try { fs.unlinkSync(last); } catch {}
    if (!text) throw new Error(`Codex (${model}) could not answer: ${r.err.trim().slice(-300) || 'no answer'}`);
    return { text, name: 'Codex', model };
  } finally { try { fs.unlinkSync(png); } catch {} }
}

/** Hands a whole job to the helper agent: the chosen provider's CLI with only an inner Bellyflop's tools. */
async function runTask(job) {
  const task = String(job || '').trim();
  if (!task) throw new Error('Describe the job in task.');
  if (helperBusy) throw new Error('The helper agent is busy with another job. Try again when it is done.');
  helperBusy = true;
  try {
    const { helper: model, helperProvider: provider } = get();
    const inner = { command: runner.exe, args: ['mcp'], env: { BELLYFLOP_INNER: '1', DISPATCH_BELLYFLOP_SETTINGS: file() } };
    const brief = `${pilotPrompt()}\n\nThe job:\n${task}`;
    if (provider === 'claude') {
      const mcpFile = path.join(path.dirname(file()), 'bellyflop-helper-mcp.json');
      fs.writeFileSync(mcpFile, JSON.stringify({ mcpServers: { bellyflop: inner } }, null, 2));
      const r = await runCli('claude', ['-p', '--model', model, '--output-format', 'json', '--mcp-config', mcpFile, '--strict-mcp-config', '--tools', '', '--allowedTools', 'mcp__bellyflop', '--append-system-prompt', pilotPrompt()], { prompt: task });
      const j = lastJson(r.out);
      if (!j) throw new Error(`The helper agent stopped without a report (exit ${r.code}). ${r.err.trim().slice(-300)}`);
      if (j.is_error) throw new Error(`The helper agent failed: ${String(j.result || j.subtype || 'unknown error').slice(0, 400)}`);
      return { text: String(j.result || '').trim() || 'Done.', model, cost: typeof j.total_cost_usd === 'number' ? j.total_cost_usd : undefined };
    }
    // Codex, and custom providers: those on the Responses API run on Codex too, the others on OpenCode.
    const cfg = provider === 'codex' ? null : entry(model, provider);
    if (provider !== 'codex' && !cfg) throw new Error(`The helper model "${model}" is no longer one of your custom AI providers.`);
    if (provider === 'codex' || localAI.viaCodex?.(cfg)) {
      const q = JSON.stringify;
      const mcp = `mcp_servers.bellyflop={command=${q(inner.command)},args=["mcp"],env={BELLYFLOP_INNER="1",DISPATCH_BELLYFLOP_SETTINGS=${q(file())}},default_tools_approval_mode="approve"}`;
      const last = tempFile('report.txt');
      const extra = cfg ? localAI.codexArgs(cfg) : ['-m', model];
      const env = cfg ? { [localAI.PROVIDER_ENV]: localAI.apiKey(cfg.model) || 'none' } : {};
      const r = await runCli('codex', ['exec', '--skip-git-repo-check', '--ephemeral', '--sandbox', 'read-only', '-c', 'approval_policy="never"', '-c', mcp, ...extra, '-o', last, '-'], { prompt: brief, env });
      const text = fs.existsSync(last) ? fs.readFileSync(last, 'utf8').trim() : '';
      try { fs.unlinkSync(last); } catch {}
      if (!text) throw new Error(`The helper agent stopped without a report (exit ${r.code}). ${r.err.trim().slice(-300)}`);
      return { text, model };
    }
    const config = JSON.parse(localAI.envConfig(cfg));
    config.tools = { bash: false, edit: false, write: false, patch: false, webfetch: false, read: false, grep: false, glob: false, list: false };
    config.mcp = { bellyflop: { type: 'local', command: [inner.command, ...inner.args], environment: inner.env, enabled: true } };
    const r = await runCli('opencode', ['run', '--format', 'json', '-m', `dispatch-local/${cfg.model}`, brief.replace(/\s*\n\s*/g, ' ')], { env: { OPENCODE_CONFIG_CONTENT: JSON.stringify(config) } });
    const text = r.out.split('\n').map(l => { try { const e = JSON.parse(l); return e.type === 'text' ? (e.part?.text || '') : ''; } catch { return ''; } }).filter(Boolean).pop() || '';
    if (!text) throw new Error(`The helper agent stopped without a report (exit ${r.code}). ${r.err.trim().slice(-300)}`);
    return { text: text.trim(), model };
  } finally { helperBusy = false; }
}

// The bridge: 127.0.0.1 only, behind a random path, started on first use.
let bridge = null;
function url() {
  if (bridge) return bridge.url;
  const token = crypto.randomBytes(16).toString('hex');
  bridge = { url: '', server: null };
  bridge.server = http.createServer((req, res) => {
    const reply = (code, v) => { res.writeHead(code, { 'Content-Type': 'application/json', Connection: 'close' }); res.end(JSON.stringify(v)); };
    const route = req.method === 'POST' && req.url.startsWith(`/${token}/`) ? req.url.slice(token.length + 2) : '';
    if (route !== 'see' && route !== 'task') { res.writeHead(404); return res.end(); }
    const chunks = []; let size = 0;
    req.on('data', c => { size += c.length; if (size > 30 * 1024 * 1024) req.destroy(); else chunks.push(c); });
    req.on('end', async () => {
      const body = (() => { try { return JSON.parse(Buffer.concat(chunks).toString('utf8')); } catch { return {}; } })();
      if (route === 'task') {
        try { reply(200, await runTask(body.task)); } catch (e) { reply(200, { error: String(e.message || e) }); }
        return;
      }
      try { reply(200, await see(body)); }
      catch (e) { tell(e); reply(200, { error: String(e.message || e) }); }
    });
  });
  // bellyflop.exe finds the bridge through this file at each request, so it keeps working after Dispatch restarts
  bridge.server.listen(0, '127.0.0.1', () => {
    bridge.url = `http://127.0.0.1:${bridge.server.address().port}/${token}`;
    try { fs.mkdirSync(path.dirname(file()), { recursive: true }); fs.writeFileSync(bridgeFile(), JSON.stringify({ url: bridge.url, pid: process.pid }), { mode: 0o600 }); } catch {}
  });
  bridge.server.unref?.();
  return bridge.url;
}

/** What bellyflop.exe needs to find its settings and the bridge. */
const env = () => { url(); return { DISPATCH_BELLYFLOP_SETTINGS: file() }; };

const exe = () => runner.exe;
module.exports = { exe, stopTask, onFailure, setRunner, runTask,  file, bridgeFile, get, set, see, url, env, DEFAULTS, CHOICES };
