// Side chat: ask a quick question next to the work without touching it. Each answer is one print-mode run of a CLI
// (Claude Code, Codex, Antigravity, or a custom AI through Codex or OpenCode) in a folder of its own, continuing the
// same CLI session so follow-up questions keep their context. It starts with no project context (cheap); when a
// question needs it, it may read the workspace, never change it. Nothing is sent to the team.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawn } = require('node:child_process');

const home = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch');
const file = () => path.join(home(), 'side-chat.json');
const dir = () => { const d = path.join(home(), 'side-chat'); fs.mkdirSync(d, { recursive: true }); return d; };
const PROVIDERS = ['claude', 'codex', 'antigravity', 'local'];
const system = workspace => `You are a side assistant in Dispatch. Answer questions briefly and clearly. You start with no context about the user's project, and most questions need none.${workspace ? ` Only when a question needs it, look at the project in ${workspace}: read just the few files you need (to find a function or component, run dispatch index search <name> if you can run commands, then read only those lines).` : ''} You cannot change anything there.`;

function read() { try { const v = JSON.parse(fs.readFileSync(file(), 'utf8')); return { provider: v.provider || 'claude', model: v.model || '', effort: v.effort || '', session: v.session || '', messages: Array.isArray(v.messages) ? v.messages.slice(-200) : [] }; } catch { return { provider: 'claude', model: '', effort: '', session: '', messages: [] }; } }
function write(state) { fs.mkdirSync(home(), { recursive: true }); fs.writeFileSync(file(), JSON.stringify(state, null, 2)); return state; }

/** Command line for one question. session: the CLI's own id from the previous answer ('' starts a new one). */
// parser: which CLI's JSON stream comes back (a custom AI on the Responses API runs on Codex, like its agents).
function command({ provider, model, effort, session, text }, { localAI, workspace = '' } = {}) {
  const SYSTEM = system(workspace);
  if (provider === 'claude') {
    const id = session || crypto.randomUUID();
    // Read-only tools: nothing is loaded up front, a file is read only when the question needs it.
    return { cmd: 'claude', parser: 'claude', session: id, args: ['-p', text, '--output-format', 'stream-json', '--include-partial-messages', '--verbose', '--tools', workspace ? 'Read,Grep,Glob' : '', ...(workspace ? ['--add-dir', workspace] : []), ...(session ? ['--resume', id] : ['--session-id', id, '--append-system-prompt', SYSTEM]), ...(model ? ['--model', model] : []), ...(effort ? ['--effort', effort] : [])] };
  }
  const codex = (extra, env) => {
    const common = ['--json', '--skip-git-repo-check', ...extra];
    return { cmd: 'codex', parser: 'codex', env, args: session ? ['exec', 'resume', session, ...common, text] : ['exec', '--sandbox', 'read-only', '-C', dir(), ...(workspace ? ['--add-dir', workspace] : []), ...common, `${SYSTEM}\n\n${text}`] };
  };
  if (provider === 'codex') return codex([...(model ? ['-m', model] : []), ...(effort ? ['-c', `model_reasoning_effort="${effort}"`] : [])]);
  if (provider === 'antigravity') {
    // Plan mode: it may look at files but changes nothing.
    return { cmd: 'agy', parser: 'antigravity', args: ['-p', session ? text : `${SYSTEM}\n\n${text}`, '--output-format', 'stream-json', '--mode', 'plan', ...(workspace ? ['--add-dir', workspace] : []), ...(session ? ['--conversation', session] : []), ...(model ? ['--model', model] : []), ...(effort ? ['--effort', effort] : [])] };
  }
  if (provider === 'local') {
    const item = localAI?.read(model); if (!item) throw new Error('Add this model under Providers, Custom AI first.');
    // OpenCode lost the conversation on a Responses API server: the first answer came, every follow-up came back empty.
    if (localAI.viaCodex?.(item)) return codex(localAI.codexArgs(item), { [localAI.PROVIDER_ENV]: localAI.apiKey(item.model) || 'none' });
    const config = JSON.parse(localAI.envConfig(item));
    config.tools = { bash: false, edit: false, write: false, patch: false, webfetch: false, ...(workspace ? {} : { read: false, grep: false, glob: false, list: false }) };
    return { cmd: 'opencode', parser: 'opencode', env: { OPENCODE_CONFIG_CONTENT: JSON.stringify(config) }, args: ['run', '--format', 'json', '-m', `dispatch-local/${item.model}`, ...(session ? ['--session', session] : []), session ? text : `${SYSTEM}\n\n${text}`] };
  }
  throw new Error(`Side chat does not support ${provider}.`);
}

/** Text pieces and the session id out of one line of the CLI's JSON stream. */
function parse(provider, line) {
  let e; try { e = JSON.parse(line); } catch { return {}; }
  if (provider === 'claude') {
    if (e.type === 'stream_event' && e.event?.type === 'content_block_delta' && e.event.delta?.type === 'text_delta') return { delta: e.event.delta.text };
    if (e.type === 'result') return { done: true, final: typeof e.result === 'string' ? e.result : '', error: e.is_error ? String(e.result || 'The answer failed.') : '' };
    return {};
  }
  if (provider === 'codex') {
    if (e.type === 'thread.started') return { session: e.thread_id };
    if (e.type === 'item.completed' && e.item?.type === 'agent_message') return { delta: e.item.text, block: true };
    if (e.type === 'turn.failed' || e.type === 'error') return { error: e.error?.message || e.message || 'The answer failed.' };
    return {};
  }
  if (provider === 'antigravity') {
    if (e.event === 'init') return { session: e.conversation_id };
    if (e.event === 'result') return { done: true, session: e.result?.conversation_id, final: String(e.result?.response || ''), error: e.result?.status === 'ERROR' ? String(e.result.error || 'The answer failed.').split('\n')[0] : '' };
    return {};
  }
  if (e.sessionID && !e.part?.text) return { session: e.sessionID };
  if (e.type === 'text' && e.part?.text) return { delta: e.part.text, block: true, session: e.sessionID };
  if (e.type === 'error') return { error: e.error?.data?.message || e.error?.message || 'The answer failed.' };
  return {};
}

function create({ resolve, localAI, send, workspace = () => '' }) {
  let running = null;
  function state() { return read(); }
  function reset(choice = {}) { stop(); const s = read(); return write({ ...s, ...pick(choice), session: '', messages: [] }); }
  const pick = c => ({ ...(PROVIDERS.includes(c.provider) ? { provider: c.provider } : {}), ...(typeof c.model === 'string' ? { model: c.model } : {}), ...(typeof c.effort === 'string' ? { effort: c.effort } : {}) });
  // Changing the model starts a fresh CLI session: another CLI cannot resume this one.
  function choose(choice) { const s = read(); const next = { ...s, ...pick(choice) }; if (next.provider !== s.provider || next.model !== s.model) next.session = ''; return write(next); }
  function stop() { if (running) { try { running.child.kill(); } catch {} running = null; } }
  function ask(text) {
    const question = String(text || '').trim(); if (!question) throw new Error('Write a question.');
    if (running) throw new Error('Wait for the answer, or stop it.');
    const s = read(); const id = crypto.randomUUID(); const resumed = !!s.session;
    const spec = command({ ...s, text: question }, { localAI, workspace: workspace() });
    const bin = resolve(spec.cmd);
    s.messages.push({ id: id + 'q', role: 'you', text: question, t: Date.now() }, { id, role: 'ai', text: '', t: Date.now(), provider: s.provider, model: s.model, pending: true });
    if (spec.session) s.session = spec.session;
    write(s);
    const child = spawn(bin.file, [...bin.args, ...spec.args], { cwd: dir(), env: { ...process.env, ...(spec.env || {}) }, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
    running = { child, id };
    let answer = '', session = s.session, error = '', buf = '', stderr = '';
    const finish = code => {
      if (running?.id === id) running = null;
      const now = read(); const m = now.messages.find(x => x.id === id);
      if (m) { m.text = answer.trim() || m.text; m.pending = false; if (!answer.trim()) m.error = error || (code === null ? 'Stopped.' : (stderr.trim().split('\n').pop() || 'No answer came back.').slice(0, 300)); }
      // A first question that got no answer leaves no session behind to resume.
      write({ ...now, session: !answer.trim() && !resumed ? '' : session });
      send('side-chat', { id, done: true, text: m?.text || '', error: m?.error || '' });
    };
    child.stdout.on('data', d => {
      buf += d; let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i); buf = buf.slice(i + 1);
        const r = parse(spec.parser || s.provider, line);
        if (r.session) session = r.session;
        if (r.error) error = r.error;
        if (r.delta) { const piece = r.block && answer ? '\n\n' + r.delta : r.delta; answer += piece; send('side-chat', { id, delta: piece }); }
        if (r.done && r.final && !answer) { answer = r.final; send('side-chat', { id, delta: r.final }); }
      }
    });
    child.stderr.on('data', d => { stderr = (stderr + d).slice(-4000); });
    child.on('error', e => { error = String(e.message || e); finish(1); });
    child.on('close', code => finish(code));
    return { id };
  }
  return { state, reset, choose, ask, stop };
}

module.exports = { create, command, parse };
