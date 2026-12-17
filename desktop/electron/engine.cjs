// One open project (a tab in the window): its workspace, operation, agents and IPC handlers. main.cjs creates one
// engine per tab, so every project's agents keep running while another tab is in front.
const { app, dialog, nativeImage, shell, Menu, clipboard } = require('electron');
const path = require('node:path');
const fs = require('node:fs');
const { spawn, execFile } = require('node:child_process');
const chokidar = require('chokidar');
const pty = require('node-pty');
const activity = require('./activity.cjs');
const { restartRoster } = require('./roster.cjs');
const gitLib = require('./git.cjs');
const { parseMessage } = require('./bus.cjs');
const { createDemoTerminal } = require('./demo-terminal.cjs');
const screenLib = require('./screen.cjs');
const { attentionFrom, shouldClearAttention, trustAnswer, nudgeAnswer, parsePluginQuestion, pluginQuestionKeys, BLOCKING, normalize, progressKey, approvalSummary } = require('./attention.cjs');
const localAI = require('./local-ai.cjs');
const mcp = require('./mcp.cjs');
const storage = require('./storage.cjs');
const crypto = require('node:crypto');
const { Worker } = require('node:worker_threads');
const os = require('node:os');
const providersLib = require('./providers.cjs');
const accountsLib = require('./accounts.cjs');
const templates = require('./templates.cjs');
const workflowsLib = require('./workflows.cjs');
const tools = require('./tools.cjs');
const browserRelay = require('./browser-relay.cjs');
const teams = require('./teams.cjs');
const { createTaskBoard } = require('./tasks.cjs');
const liveSwitch = require('./live-switch.cjs');
const { explain: explainSkipped, normalizeIndexing } = require('./skip-dirs.cjs');
module.exports = function createEngine(host) {
const ipcMain = host.ipc, win = host.window;
let workspace = process.cwd(), watcher, operation = null, needsFolder = false;
const intervals = [];
let codeIndexWorker, codeIndexInfo, codeIndexTimer = null, codeIndexWorkspace = null;
function startCodeIndex(target) {
  if (codeIndexWorker) codeIndexWorker.postMessage('close');
  codeIndexWorkspace = target;
  const dir = path.join(os.tmpdir(), 'dispatch-code-index', crypto.createHash('sha256').update(path.resolve(target)).digest('hex'));
  codeIndexInfo = path.join(dir, `connection-${crypto.randomUUID()}.json`);
  // Its own heap limit: a huge project (a whole website's code dumped into the folder) used to take the app down with it
  // and the window stayed black. Now only the index stops; agents fall back to grep, the app keeps working.
  const worker = new Worker(path.join(__dirname, 'code-index-worker.cjs'), { workerData: { root: target, dir, info: codeIndexInfo, token: crypto.randomBytes(24).toString('hex'), indexing: readIndexing() }, resourceLimits: { maxOldGenerationSizeMb: 1024, maxYoungGenerationSizeMb: 64 } });
  codeIndexWorker = worker;
  worker.on('message', m => { if (m.type === 'error') console.error('Code index:', m.message); else if (m.type === 'too-big') console.warn(`Code index: ${target} has more than ${m.limit} source files; only the first ${m.limit} are indexed.`); });
  worker.on('error', e => console.error('Code index worker:', e.message));
  worker.on('exit', code => {
    if (codeIndexWorker !== worker) return;
    codeIndexWorker = null;
    if (code !== 0) { console.error(`Code index stopped (exit ${code}) for ${target}; the app goes on without it.`); try { fs.rmSync(codeIndexInfo, { force: true }); } catch {} }
  });
}

const globalDir = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch');
const operationsDir = () => path.join(workspace, '.dispatch', 'operations');
const logPath = () => path.join(workspace, '.dispatch', 'log.jsonl');
const logSize = () => { try { return fs.statSync(logPath()).size; } catch { return 0; } };
function saveOperation() { if (!operation) return; fs.mkdirSync(operationsDir(), { recursive: true }); fs.writeFileSync(path.join(operationsDir(), operation.id + '.json'), JSON.stringify(operation, null, 2)); }
function finishOperation() { for (const name of exited) notify('attention', { name, reason: null }); exited.clear(); if (!operation) return; const segment = operation.segments.at(-1); if (segment && segment.end == null) segment.end = logSize(); saveOperation(); operation = null; }
function newOperation() { finishOperation(); operation = { id: crypto.randomUUID(), name: 'Operation ' + new Date().toLocaleString(), created: new Date().toISOString(), agents: [], segments: [{ start: logSize(), end: null }] }; saveOperation(); }
function listOperations() { try { return fs.readdirSync(operationsDir()).filter(f => /^[\w-]+\.json$/.test(f)).map(f => { try { return JSON.parse(fs.readFileSync(path.join(operationsDir(), f), 'utf8')); } catch { return null; } }).filter(Boolean).sort((a,b) => b.created.localeCompare(a.created)); } catch { return []; } }
// The dev mock workspace is never reopened at launch and never kept in the recent list once left.
// Each load gets its own folder (dispatch-mock-<id>), so a folder Windows still holds open never blocks a reload.
const mockDir = () => path.join(os.tmpdir(), 'dispatch-mock-' + crypto.randomBytes(3).toString('hex'));
const isMock = w => !!w && path.resolve(path.dirname(w)).toLowerCase() === path.resolve(os.tmpdir()).toLowerCase() && /^dispatch-mock(-[0-9a-f]+)?$/i.test(path.basename(w));
const cleanMocks = keep => { try { for (const n of fs.readdirSync(os.tmpdir())) { const p = path.join(os.tmpdir(), n); if (isMock(p) && p !== keep) try { fs.rmSync(p, { recursive: true, force: true, maxRetries: 2, retryDelay: 100 }); } catch {} } } catch {} };
let mockPrevious = null;
function recentWorkspaces() { try { return JSON.parse(fs.readFileSync(path.join(globalDir(), 'workspaces.json'), 'utf8')).filter(w => !isMock(w) || isMock(workspace)); } catch { return []; } }
function rememberWorkspace() { fs.mkdirSync(globalDir(), { recursive: true }); fs.writeFileSync(path.join(globalDir(), 'workspaces.json'), JSON.stringify([workspace, ...recentWorkspaces().filter(w => w !== workspace)].slice(0, 20), null, 2));
  // Settings imported from another computer that waited for this folder name are applied now.
  const opened = workspace; require('./settings-move.cjs').applyPending({ globalDir: globalDir(), workspace: opened }).then(r => { if (r && opened === workspace) notify('settings-imported', r.folder); }).catch(e => console.error('Imported settings could not be applied:', e.message));
}
function stopAgents() { for (const [name, a] of processes) { clearTimeout(a.timer); setAttention(name, a, null); a.terminal.kill(); } processes.clear(); stopBrowserDaemons(); }
function history(op) { let log; try { log = fs.readFileSync(logPath()); } catch { return []; } const tg = new Set(op.viaTelegram || []); return (op.segments || []).flatMap(s => log.subarray(s.start, s.end ?? log.length).toString('utf8').split('\n').map(parseMessage).filter(Boolean)).map(m => tg.has(m.id) && !m.via ? { ...m, via: 'telegram' } : m); }
// A reply also sent to Telegram: marked on the message and remembered by id (the CLI writes the log line itself, without it).
function markTelegram(msg) { msg.via = 'telegram'; if (!operation) return; operation.viaTelegram = [...(operation.viaTelegram || []), msg.id].slice(-500); saveOperation(); }

function chatPath(name, id) { return path.join(operationsDir(), operation.id, 'chats', name, id + '.json'); }
function readChat(name, id) { try { return JSON.parse(fs.readFileSync(chatPath(name, id), 'utf8')); } catch { return null; } }
function writeChat(name, chat) { const file = chatPath(name, chat.id); fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, JSON.stringify(chat, null, 2)); }
function chats(name) { try { return fs.readdirSync(path.dirname(chatPath(name, '_'))).filter(f => f.endsWith('.json')).map(f => readChat(name, f.slice(0, -5))).filter(Boolean).sort((a,b) => b.created.localeCompare(a.created)); } catch { return []; } }
function createChat(saved) { const chat = { id: crypto.randomUUID(), title: 'New chat', sessionId: demo || saved.provider === 'claude' || saved.provider === 'copilot' ? crypto.randomUUID() : null, created: new Date().toISOString(), messages: [] }; writeChat(saved.name, chat); saved.chatId = chat.id; saved.sessionId = chat.sessionId; saveOperation(); return chat; }
function recordMessage(msg) { noteSent(msg); const sender = processes.get(msg.from); if (sender && msg.to !== 'orchestrator') sender.owes = null; if (!operation) return msg; const refs = {}; for (const name of new Set([msg.from, msg.to])) { const saved = operation.agents.find(a => a.name === name); if (!saved?.chatId) continue; const chat = readChat(name, saved.chatId); if (!chat) continue; refs[name] = chat.id; if (!chat.messages.some(m => m.id === msg.id)) { chat.messages.push(msg); if (chat.title === 'New chat') chat.title = msg.text.slice(0, 80); writeChat(name, chat); } } return { ...msg, chats: refs }; }
// A message Dispatch itself adds to the conversation (an agent's own reply, a notice). It goes into the log too,
// so it is still there when the operation is resumed.
function emitMessage({ from, to, text, kind = 'send' }) {
  const msg = { id: crypto.randomUUID(), from, to, text, kind, time: new Date().toISOString() };
  if (to === 'you' && kind === 'send' && tgWillForward({ from })) markTelegram(msg);
  try { fs.mkdirSync(path.dirname(logPath()), { recursive: true }); fs.appendFileSync(logPath(), JSON.stringify(msg) + '\n'); } catch {}
  notify('message', recordMessage(msg));
  if (to === 'you' && kind === 'send') tgForward(msg);
}
// Agents about to start in the same batch (a team, a reset), so the first ones already know who else is on board.
let rosterHint = [];
function switchChat(name, id) { const saved = operation?.agents.find(a => a.name === name); if (!saved) throw new Error('Agent not found'); if (name !== 'boss' && id) throw new Error('Only Boss chats can be resumed'); const target = id ? readChat(name, id) : null; if (id && !target) throw new Error('Chat not found'); if (target && !demo && (!target.sessionId || !(['claude','codex','antigravity','opencode','local','copilot'].includes(saved.provider) || String(saved.provider).startsWith('local:')))) throw new Error(`Cannot resume this ${saved.provider} chat: provider session ID or resume support is unavailable.`); const old = processes.get(name); const queued = old ? [...(old.inFlight ? [old.inFlight] : []), ...old.queue] : []; if (old) { clearTimeout(old.timer); setAttention(name, old, null); processes.delete(name); old.terminal.kill(); } const chat = target || createChat(saved); if (name !== 'boss') { for (const previous of chats(name)) if (previous.id !== chat.id) fs.unlinkSync(chatPath(name, previous.id)); } saved.chatId = chat.id; saved.sessionId = chat.sessionId; saved.stopped = false; saveOperation(); const agent = startAgent(name, saved.template, saved.enlistedBy, saved, !!target); for (const item of queued) if (!agent.queue.some(x => x.file === item.file)) agent.queue.push(item); agent.queue = agent.queue.map(item => ({ ...item, previous: true })); return chat; }
const processes = new Map();
const pendingAsks = new Set();
const trustFile = () => path.join(workspace, '.dispatch', 'trust.json');
function trusted() { try { return JSON.parse(fs.readFileSync(trustFile(), 'utf8')).trusted === true; } catch { return false; } }
function setAttention(name, agent, reason) {
  if (agent.attention === reason) return; if (reason !== 'Trust folder') agent.trustInteracted = false; agent.attention = reason; agent.blocked = BLOCKING.includes(reason);
  if (agent.blocked) hold(agent);
  if (agent.question?.kind === 'menu' && !['Approve command', 'Question'].includes(reason)) clearQuestion(name, agent);
  notify('attention', { name, reason });
  if (reason === 'Approve command') tgApprovalSoon(name, agent); else if (agent.tgApproval) tgApprovalGone(name, agent);
}
// ── Command approvals on the phone: a menu still open after 20 s (nobody at the desk) goes to Telegram with
// Approve / Deny buttons. Every menu of the three CLIs starts on "1. Yes": Enter approves, Esc declines. ──
function tgApprovalSoon(name, agent) {
  if (agent.tgApproval || !telegram.connected()) return;
  const a = agent.tgApproval = { nonce: crypto.randomBytes(5).toString('hex'), summary: '', messageId: null };
  a.timer = setTimeout(async () => {
    if (agent.tgApproval !== a) return;
    if (processes.get(name) !== agent || agent.attention !== 'Approve command') { agent.tgApproval = null; return; }
    // Only a menu that really stands on the screen, and each one once: a false alarm that came and went sent the phone
    // the same "needs your approval" over and over.
    const sig = menuSig(agent.menu);
    if (screenLib.menuKind(agent.menu) !== 'Approve command' || (agent.tgSig === sig && Date.now() - (agent.tgSigAt || 0) < 10 * 60e3)) { agent.tgApproval = null; return; }
    agent.tgSig = sig; agent.tgSigAt = Date.now();
    a.summary = (agent.menu?.question && [agent.menu.title, agent.menu.body, agent.menu.question].filter(Boolean).join('\n').slice(-400)) || approvalSummary(agent.promptBuffer) || 'A command waits for approval.';
    a.head = `[${path.basename(workspace)} · ${name}] needs your approval:`;
    try { a.messageId = await telegram.send(`${a.head}\n${a.summary}`, { buttons: [[{ text: 'Approve', data: `ap:${a.nonce}:y` }, { text: 'Deny', data: `ap:${a.nonce}:n` }]] }); } catch { agent.tgApproval = null; }
  }, 20e3);
}
// The menu went away (answered in Dispatch, or the screen redrew). Checked again after a moment: the detection
// flickers while the TUI redraws, and a flicker must not mark the phone's message answered.
function tgApprovalGone(name, agent) {
  const a = agent.tgApproval; if (!a || a.answered) return;
  setTimeout(() => {
    if (agent.tgApproval !== a || (processes.get(name) === agent && agent.attention === 'Approve command')) return;
    clearTimeout(a.timer); agent.tgApproval = null;
    if (a.messageId) void telegram.edit(a.messageId, `${a.head}\n${a.summary}\n\nAnswered in Dispatch.`);
  }, 3000);
}
function telegramButton(data) {
  const pm = /^pq:([0-9a-f]+):([ad])$/.exec(data);
  if (pm) {
    const entry = [...processes.entries()].find(([, ag]) => ag.question?.kind === 'plugin' && ag.question?.tgNonce === pm[1]);
    if (!entry) return null;
    const [name, agent] = entry, accept = pm[2] === 'a', title = agent.question.title || 'Plugin question';
    void answerQuestion(name, { action: accept ? 'accept' : 'decline' }, 'Telegram').catch(() => {});
    return { toast: accept ? 'Accepted' : 'Declined', text: `${title}\n\n${accept ? 'Accepted' : 'Declined'} from Telegram.` };
  }
  const m = /^ap:([0-9a-f]+):([yn])$/.exec(data); if (!m) return null;
  const entry = [...processes.entries()].find(([, ag]) => ag.tgApproval?.nonce === m[1]); if (!entry) return null;
  const [name, agent] = entry, a = agent.tgApproval, yes = m[2] === 'y';
  if (agent.attention !== 'Approve command' || a.answered) { agent.tgApproval = null; return { toast: 'Already answered.', text: `${a.head}\n${a.summary}\n\nAlready answered.` }; }
  a.answered = true; clearTimeout(a.timer);
  menuAnswered(agent); typeKeys(agent, yes ? '\r' : '\x1b', 0);
  setTimeout(() => { if (agent.tgApproval === a) agent.tgApproval = null; }, 5000);
  emitMessage({ from: 'you', to: name, text: `[via Telegram] ${yes ? 'Approved' : 'Denied'}: ${a.summary.split('\n')[0]}` });
  // Declined, the CLI stops its turn and waits: the lead must know, or it waits for a report that never comes.
  if (!yes && name !== 'boss') { const lead = agent.enlistedBy && processes.has(agent.enlistedBy) ? agent.enlistedBy : processes.has('boss') ? 'boss' : null; if (lead) void sendMessage(lead, `${name}: the user denied its command from Telegram (${a.summary.split('\n')[0]}). It has stopped; give it new instructions.`, 'dispatch').catch(() => {}); }
  return { toast: yes ? 'Approved' : 'Denied', text: `${a.head}\n${a.summary}\n\n${yes ? 'Approved' : 'Denied'} from Telegram.` };
}
// One line per agent for /status on Telegram.
function teamStatus() {
  return (operation?.agents || []).map(a => { const p = processes.get(a.name); let s = 'stopped'; if (p) { let w = false; try { w = isWorking(a.name); } catch {} s = p.attention ? p.attention.toLowerCase() : w ? 'working' : 'idle'; } return { name: a.name, state: s }; });
}
function clearAttention(name, agent) {
  if (!agent.attention && !agent.blocked && !agent.awaitingAnswer && !agent.held) return;
  agent.awaitingAnswer = false; agent.held = false; clearTimeout(agent.trustTimer); agent.trustTimer = null;
  agent.promptBuffer = '';
  if (agent.attention) setAttention(name, agent, null); else agent.blocked = false;
  if (!agent.ready) setTimeout(agent.initialize, 1000); else if (agent.queue.length) deliver(agent);
}
// Nothing may be pasted while a prompt waits for a key. A message being pasted when the prompt came up must not get
// its Enter (in Claude's trust menu that picks "No, exit" and the agent quits): it goes back to the front of the queue.
function hold(agent) {
  agent.blocked = true; clearTimeout(agent.timer);
  if (agent.submitting) { const item = agent.inFlight; agent.submitting = false; agent.inFlight = null; if (item && !agent.queue.some(x => x.file === item.file)) agent.queue.unshift(item); }
}
function answerTrust(agent) {
  if (agent.attention !== 'Trust folder' || !trusted() || agent.trustInteracted) return false;
  // Already answered a moment ago and the CLI has not redrawn yet: sending the keys again would hit the next screen.
  if (agent.awaitingAnswer && Date.now() - (agent.answeredAt || 0) < 10000) return true;
  const answer = trustKeys(agent);
  if (!answer) return false;
  menuAnswered(agent); typeKeys(agent, answer);
  return true;
}
// Antigravity's trust question is read from its screen; its redraws split the words in the stream.
function trustKeys(agent) {
  if (agent.template.provider === 'antigravity' && screenLib.menuKind(agent.menu) === 'Trust folder') {
    const yes = agent.menu.options.findIndex(o => /^(?:yes|trust)\b/i.test(o) && !/parent/i.test(o));
    return yes < 0 ? null : screenLib.menuKeys(agent.menu, yes);
  }
  return trustAnswer(agent.engine || agent.template.provider, agent.promptBuffer || '');
}
// An answer is on its way: the menu still stands on the screen for a moment and must not be asked again.
const menuSig = m => m ? [m.title, m.body, m.question, ...m.options].join('|') : '';
function menuAnswered(agent) { agent.promptBuffer = ''; agent.awaitingAnswer = true; agent.answeredSig = menuSig(agent.menu); agent.answeredAt = Date.now(); nudgeAfterAnswer(agent); }
// After a menu answer (Claude's trust question in a new folder) the CLI sometimes draws nothing until its terminal
// is resized, so the screen stayed blank and "needs you" stayed up until the user clicked the terminal. If no output
// came by then, resize it by one column and back, like that click did.
function nudgeAfterAnswer(agent) {
  const at = agent.answeredAt;
  for (const wait of [2500, 6000]) setTimeout(() => {
    if (agent.answeredAt !== at || !agent.awaitingAnswer || (agent.lastOutput || 0) > at + 1200 || ![...processes.values()].includes(agent)) return;
    try { const { cols, rows } = agent.view.size(); agent.terminal.resize(cols + 1, rows); setTimeout(() => { try { agent.terminal.resize(cols, rows); } catch {} }, 150); } catch {}
  }, wait);
}
// A menu the CLI waits on, shown in the chat with its own choices (approvals, file access, tool calls).
function showMenu(name, agent) {
  const sig = menuSig(agent.menu);
  if (agent.question && (agent.question.kind !== 'menu' || agent.question.sig === sig)) return;
  showQuestion(name, agent, { id: `menu-${Date.now()}`, kind: 'menu', sig, title: agent.menu.title, message: agent.menu.body, question: agent.menu.question, options: agent.menu.options });
}
// Menu keys one at a time, after the menu has settled. Down and Enter in one write reached Claude's trust menu as
// one input: Enter took the row that was selected before (No, exit) and the agent quit.
function typeKeys(agent, keys, first = 400) {
  const parts = String(keys).match(/\x1b\[[A-D]|\x1b|\r|\x7f|[^\x1b\r\x7f]+/g) || [];
  agent.answering = true; // no message is pasted between the keys
  parts.forEach((k, i) => setTimeout(() => { try { agent.terminal.write(k); } catch {} }, first + i * 250));
  setTimeout(() => { agent.answering = false; if (agent.ready && !agent.blocked && agent.queue.length) deliver(agent); }, first + parts.length * 250 + 300);
}

// ── Questions an agent asks with Claude's AskUserQuestion or MCP elicitation: shown in chat (and Telegram) ──
function showQuestion(name, agent, ask) {
  const tgNonce = ask.kind === 'plugin' ? crypto.randomBytes(5).toString('hex') : undefined;
  agent.question = { ...ask, ...(tgNonce ? { tgNonce } : {}), at: new Date().toISOString() };
  notify('question', { name, question: agent.question });
  // A conversation from the phone is going on with this agent: ask there too, the reply answers it.
  // (A menu goes there by itself, with Approve / Deny buttons: tgApprovalSoon.)
  if (ask.kind !== 'menu' && telegram.connected() && tgOwner() === name && Date.now() - tgWaiting < 30 * 60e3) {
    if (ask.kind === 'plugin') {
      const fields = (ask.fields || []).slice(0, 8).map(f => `- ${f.label}${f.required ? ' *' : ''}${f.value !== '' && f.value !== false ? `: ${f.value}` : ''}`).join('\n');
      const body = [ask.title || `MCP server "${ask.server || 'plugin'}" requests your input`, ask.message, fields].filter(Boolean).join('\n');
      void telegram.send(`[${path.basename(workspace)}${name !== 'boss' ? ` · ${name}` : ''}] ${name} asks:\n${body}\n\nTap Accept or Decline, or reply "accept" / "decline".`, { buttons: [[{ text: 'Accept', data: `pq:${tgNonce}:a` }, { text: 'Decline', data: `pq:${tgNonce}:d` }]] }).catch(() => {});
    } else {
      const text = ask.questions.map(q => `${q.question}${q.multiSelect ? ' (several allowed: 1,3)' : ''}\n${q.options.map((o, i) => `${i + 1}. ${o.label}${o.description ? ` (${o.description})` : ''}`).join('\n')}`).join('\n\n');
      void telegram.send(`[${path.basename(workspace)}${name !== 'boss' ? ` · ${name}` : ''}] ${name} asks:\n${text}\n\nReply with a number, or write your own answer.`).catch(() => {});
    }
  }
}
function clearQuestion(name, agent) { if (!agent?.question) return; agent.question = null; notify('question', { name, question: null }); }
// A typed reply to a one-question menu: "2" or "1, 3" picks options, anything else is the user's own answer.
function replyAsAnswer(q, text) {
  const t = String(text).trim();
  if (/^\d+(\s*[,\s]\s*\d+)*$/.test(t)) { const picks = t.split(/[,\s]+/).map(n => Number(n) - 1).filter(p => p >= 0 && p < q.options.length); if (picks.length) return { picks: q.multiSelect ? picks : picks.slice(0, 1) }; }
  return { picks: [], other: t };
}
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function answerQuestion(name, answers, via = '') {
  const agent = processes.get(name), q = agent?.question;
  if (!q) throw new Error(`${name} has no open question. It may have been answered in its terminal.`);
  if (agent.answering) throw new Error(`${name} is already taking an answer.`);
  if (q.kind === 'menu') {
    const label = answers?.label, menu = screenLib.parseMenu(agent.view.lines());
    const to = menu ? menu.options.indexOf(label) : -1;
    if (to < 0) { clearQuestion(name, agent); throw new Error(`${name} is no longer asking this. Look at its terminal.`); }
    clearTimeout(agent.timer); agent.menu = menu; menuAnswered(agent);
    typeKeys(agent, screenLib.menuKeys(menu, to), 0);
    emitMessage({ from: 'you', to: name, text: `${via ? `[via ${via}] ` : ''}${label}` });
    clearQuestion(name, agent);
    return true;
  }
  if (q.kind === 'plugin') {
    const resp = answers && !Array.isArray(answers) ? answers : { action: 'accept' };
    const keys = pluginQuestionKeys(q, resp);
    clearTimeout(agent.timer);
    agent.promptBuffer = ''; agent.awaitingAnswer = true;
    typeKeys(agent, keys, 0);
    const label = resp.action === 'decline' ? 'Declined' : 'Accepted';
    const extra = resp.action !== 'decline' && q.parseable && resp.values
      ? q.fields.map((f, i) => resp.values[i] !== undefined && resp.values[i] !== f.value ? `${f.label}: ${resp.values[i]}` : '').filter(Boolean).join(', ')
      : '';
    const said = extra ? `${label} (${extra})` : label;
    emitMessage({ from: 'you', to: name, text: via ? `[via ${via}] ${said}` : said });
    clearQuestion(name, agent);
    return true;
  }
  const groups = activity.questionKeys(q.questions, Array.isArray(answers) ? answers : []);
  agent.answering = true; clearTimeout(agent.timer);
  try {
    agent.promptBuffer = '';
    for (const keys of groups) { for (const k of keys) { agent.terminal.write(k); await sleep(k.length > 4 ? 300 : 140); } await sleep(500); }
    // Several questions, or several choices, end on a "Review your answers" step; its first row submits.
    for (let i = 0; i < 16; i++) { if (/ready to submit your answers\?|review your answers[\s\S]*submit answers/.test(normalize(String(agent.promptBuffer || '').slice(-3000)))) { agent.terminal.write('\r'); break; } await sleep(150); }
  } finally { agent.answering = false; }
  agent.promptBuffer = ''; agent.awaitingAnswer = true;
  const said = q.questions.map((x, i) => { const a = answers[i] || {}; const picked = (a.picks || []).map(p => x.options[p]?.label).filter(Boolean); if (a.other) picked.push(String(a.other).trim()); return `${q.questions.length > 1 ? `${x.header || x.question}: ` : ''}${picked.join(', ')}`; }).join('\n');
  emitMessage({ from: 'you', to: name, text: via ? `[via ${via}] ${said}` : said });
  clearQuestion(name, agent);
  setTimeout(() => { if (processes.get(name) === agent && !agent.blocked && agent.queue.length) deliver(agent); }, 1500);
  return true;
}

let demo = process.argv.includes('--demo');
const bin = () => { const local = path.join(app.isPackaged ? process.resourcesPath : path.join(__dirname, '..', 'resources'), 'bin', process.platform === 'win32' ? 'dispatch.exe' : 'dispatch'); return fs.existsSync(local) ? local : 'dispatch'; };
// Resolve a CLI name to something node-pty can spawn (Windows needs full paths; .cmd/.ps1 shims need a host shell).
function resolveCommand(cmd) {
  if (path.isAbsolute(cmd) && fs.existsSync(cmd)) return { file: cmd, args: [] };
  const extraDirs = process.platform === 'win32'
    ? [path.join(process.env.LOCALAPPDATA || '', 'agy', 'bin'), path.join(process.env.APPDATA || '', 'npm'), path.join(process.env.USERPROFILE || '', '.local', 'bin')]
    : [path.join(process.env.HOME || '', '.local', 'bin'), '/opt/homebrew/bin', '/usr/local/bin'];
  const dirs = [...tools.binDirs(), ...(process.env.PATH || '').split(path.delimiter), ...extraDirs].filter(Boolean);
  const exts = process.platform === 'win32' ? ['.exe', '.cmd', '.bat', '.ps1'] : [''];
  for (const dir of dirs) for (const ext of exts) {
    const full = path.join(dir, cmd + ext);
    if (!fs.existsSync(full)) continue;
    if (ext === '.cmd' || ext === '.bat') return { file: process.env.ComSpec || 'cmd.exe', args: ['/d', '/s', '/c', full] };
    if (ext === '.ps1') return { file: 'powershell.exe', args: ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', full] };
    return { file: full, args: [] };
  }
  throw new Error(`"${cmd}" was not found. Install it or set its path in Settings.`);
}
function notify(channel, value) { host.send(channel, value); taskEvent(channel, value); }
// Task board (tasks.cjs): work a lead hands an agent, as cards. Fed by the same events the window gets.
const leadOf = name => {
  const saved = name !== 'boss' && operation?.agents.find(a => a.name === name); if (!saved) return null;
  const by = saved.enlistedBy || processes.get(name)?.enlistedBy;
  return by && !['you', 'user'].includes(by) && operation.agents.some(a => a.name === by) ? by : 'boss';
};
const taskBoard = createTaskBoard({ file: () => operation ? path.join(operationsDir(), operation.id, 'tasks.json') : null, leadOf, onChange: list => host.send('tasks', list), mirror: () => path.join(workspace, '.dispatch', 'tasks.json') });
function taskEvent(channel, value) {
  try {
    if (channel === 'message') taskBoard.message(value);
    else if (channel === 'attention' && value?.name) taskBoard.attention(value.name, value.reason);
    else if (channel === 'exit') taskBoard.stopped(value, 'Exited');
    else if (channel === 'agent-action' && ['stop', 'dismiss', 'restart'].includes(value?.action)) taskBoard.stopped(value.name, value.action === 'restart' ? 'Restarted' : 'Stopped');
  } catch (error) { console.error('Task board:', error.message); }
}
// Terminal text goes to the window in batches (every 30 ms), not one IPC message per chunk: many busy agents sent
// hundreds a second and the window stuttered.
const termBatch = new Map(); let termTimer = null;
function terminalOut(name, data) {
  termBatch.set(name, (termBatch.get(name) || '') + data);
  if (!termTimer) termTimer = setTimeout(() => { termTimer = null; const items = [...termBatch]; termBatch.clear(); for (const [n, d] of items) notify('terminal', { name: n, data: d }); }, 30);
}
const bossProviderFile = () => path.join(workspace, '.dispatch', 'boss-providers.json');
function bossProviders() { try { const data = JSON.parse(fs.readFileSync(bossProviderFile(), 'utf8')); return data && typeof data === 'object' && !Array.isArray(data) ? data : {}; } catch { return {}; } }
const providerEnabled = (id) => bossProviders()[id]?.enabled !== false;
const visibilityFile = () => path.join(workspace, '.dispatch', 'boss-visible-templates.json');
// The boss is only offered templates whose CLI is on this computer; a built-in Codex coder on a machine without Codex
// only ended in "codex" was not found" errors. Cached for a minute so an install is picked up.
const installedCache = new Map();
function providerInstalled(provider) {
  if (demo) return true;
  const localCfg = provider === 'local' || String(provider).startsWith('local:') ? localAI.read(String(provider).startsWith('local:') ? decodeURIComponent(String(provider).slice(6)) : undefined) : null;
  const command = provider === 'antigravity' ? 'agy' : provider === 'qoder' ? 'qodercli' : localCfg ? (localAI.viaCodex(localCfg) ? 'codex' : 'opencode') : provider === 'local' || String(provider).startsWith('local:') ? 'opencode' : provider;
  const hit = installedCache.get(command); if (hit && Date.now() - hit.at < 60000) return hit.ok;
  let ok = true; try { resolveCommand(command); } catch { ok = false; }
  installedCache.set(command, { ok, at: Date.now() }); return ok;
}
function bossVisibleTemplates() {
  let selected = null;
  try { const value = JSON.parse(fs.readFileSync(visibilityFile(), 'utf8')); if (Array.isArray(value)) selected = new Set(value); } catch {}
  return templates.list(workspace).filter(t => t.extra?.role !== 'boss' && providerEnabled(t.provider) && providerInstalled(t.provider) && (selected === null || selected.has(t.file)));
}
function watch() {
  watcher?.close();
  if (!isMock(workspace)) require('./git-exclude.cjs').excludeDispatch(workspace);
  clearTimeout(codeIndexTimer);
  codeIndexWorkspace = null;
  storage.migrate(workspace);
  // Defer full-repo tree-sitter + chokidar indexing until after first paint so boot I/O stays fast.
  const indexTarget = workspace;
  codeIndexTimer = setTimeout(() => { codeIndexTimer = null; if (workspace === indexTarget) startCodeIndex(indexTarget); }, 1500);
  const inbox = path.join(workspace, '.dispatch', 'inbox');
  fs.mkdirSync(inbox, { recursive: true });
  for (const scope of templates.scopes(workspace).filter(s => !s.readonly)) fs.mkdirSync(scope.dir, { recursive: true });
  watchTools();
  watchMemory();
  watcher = chokidar.watch([inbox, ...templates.scopes(workspace).map(s => s.dir)], { ignoreInitial: false, awaitWriteFinish: { stabilityThreshold: 100 } });
  watcher.on('all', (event, file) => {
    if (file.endsWith('.md')) { notify('templates-changed', null); return; }
    if (event !== 'add' || !file.endsWith('.json')) return;
    let msg = null;
    try {
      msg = parseMessage(fs.readFileSync(file, 'utf8')); if (!msg) { if (file.startsWith(inbox)) fs.unlinkSync(file); return; }
      if (msg.kind === 'spawn' && msg.to === 'orchestrator') {
        const [name, templateName, ...task] = msg.text.split('\n');
        if (!templateName) throw new Error('Missing template name');
        let template;
        if (templateName.startsWith('{')) {
          // Temporary agent: inline role prompt, nothing saved to disk. Provider/model default to the caller's.
          const inline = JSON.parse(templateName); const parent = processes.get(msg.from)?.template || {};
          template = { name: inline.name || name, description: 'Temporary agent', scope: 'temporary', temporary: true, provider: inline.provider || parent.provider || 'claude', model: inline.model || (inline.provider ? '' : parent.model) || 'default', body: inline.body || '', extra: { ...(inline.tools ? { dispatch_mcp: String(inline.tools) } : {}), ...(inline.autoApprove ? { dispatch_approve: 'auto' } : {}), ...(inline.apps ? { dispatch_apps: String(inline.apps) } : {}) } };
        } else {
          const candidates = msg.from === 'boss' ? bossVisibleTemplates() : templates.list(workspace);
          // Per-agent overrides ride on the name: "+auto-approve" and "+apps=<none|list>".
          const [tplName, ...flags] = templateName.split('+'); const auto = flags.includes('auto-approve'), apps = flags.find(f => f.startsWith('apps='))?.slice(5);
          template = candidates.find(t => t.name === tplName);
          if (template && (auto || apps)) template = { ...template, extra: { ...(template.extra || {}), ...(auto ? { dispatch_approve: 'auto' } : {}), ...(apps ? { dispatch_apps: apps } : {}) } };
        }
        if (!template) throw new Error(`Template ${templateName} not found`);
        const firstMember = !['boss', 'you', 'user'].includes(msg.from) && !operation?.agents.some(a => a.enlistedBy === msg.from);
        startAgent(name, template, msg.from); notify('enlisted', { name, template, enlistedBy: msg.from });
        // An agent that enlists its first member becomes a team lead: only now does it learn about schedules.
        if (firstMember && processes.has(msg.from)) void sendMessage(msg.from, `You now lead a team. ${SCHEDULE_HELP} As a team lead, a schedule you add waits until the boss approves it, and you only see your team's schedules.`, 'dispatch').catch(() => {});
        fs.unlinkSync(file); if (task.join('\n')) sendMessage(name, task.join('\n'), msg.from); return;
      }
      if (msg.to === 'orchestrator' && msg.kind === 'schedule') {
        fs.unlinkSync(file); handleSchedule(msg); return;
      }
      if (msg.to === 'orchestrator' && msg.kind === 'browser') {
        fs.unlinkSync(file); browserStart().then(t => replySchedule(msg.id, t), e => replySchedule(msg.id, `ERROR: ${e.message}`)); return;
      }
      if (msg.to === 'orchestrator' && msg.kind === 'tool') {
        fs.unlinkSync(file); void handleTool(msg); return;
      }
      if (msg.to === 'orchestrator' && msg.kind === 'telegram') {
        fs.unlinkSync(file); void handleTelegram(msg); return;
      }
      if (msg.to === 'orchestrator' && ['kill', 'stop', 'restart'].includes(msg.kind)) {
        agentAction(msg.text, msg.kind === 'kill' ? 'dismiss' : msg.kind);
        fs.unlinkSync(file); return;
      }
      if ((msg.to === 'you' || msg.to === 'user') && tgWillForward(msg)) markTelegram(msg);
      const recorded = recordMessage(msg); notify('message', recorded);
      if (msg.kind === 'ask-wait') pendingAsks.add(msg.id);
      if (msg.reply_to && pendingAsks.delete(msg.reply_to)) return;
      if (msg.to === 'you' || msg.to === 'user') { const from = processes.get(msg.from); if (from) from.toldYou = true; tgForward(msg); fs.unlinkSync(file); return; }
      const agent = processes.get(msg.to);
      if (!agent) {
        // Without a loaded roster (launch) agents are not started yet: keep the file and stay quiet.
        const saved = operation?.agents.find(a => a.name === msg.to);
        if (!operation) return;
        if (!saved) { fs.unlinkSync(file); feedback(msg, `Agent ${msg.to} does not exist. Squad: ${operation.agents.map(a => a.name).join(', ') || 'none'}.`); }
        else if (saved.stopped) feedback(msg, `${msg.to} is stopped. Your message is waiting; dispatch restart ${msg.to} starts it.`);
        return;
      }
      if (!agent.queue.some(item => item.file === file)) agent.queue.push({ msg, file });
      deliver(agent);
    } catch (error) {
      console.error(error);
      if (msg?.to === 'orchestrator') { try { fs.unlinkSync(file); } catch {} feedback(msg, `${msg.kind}${['spawn', 'kill', 'stop', 'restart'].includes(msg.kind) ? ' ' + String(msg.text).split('\n')[0].trim() : ''} failed: ${error.message}`); }
    }
  });
}
// Notes delivered with an agent's next message instead of as a message of their own, so they never wake it up.
const quietNotes = new Map();
function deliver(agent) {
  if (agent.submitting || agent.blocked || agent.answering || !agent.ready) return;
  clearTimeout(agent.timer);
  if (!agent.queue.length) return;
  // The user is writing in its terminal right now: a message pasted in between would end up inside their text.
  if (agent.typedAt && Date.now() - agent.typedAt < 6000) { agent.timer = setTimeout(() => deliver(agent), 1500); return; }
  if (agent.command === 'codex' && agent.codexStateKnown && !agent.atPrompt) return;
  // A model server on this computer that is not running: the message waits for it instead of failing in OpenCode.
  if (agent.localModel !== undefined && !demo && Date.now() - (agent.serverUpAt || 0) > 5000) {
    if (!agent.serverCheck) agent.serverCheck = localAI.ready(agent.localModel).catch(() => ({ state: 'up' })).then(r => {
      agent.serverCheck = null; const name = [...processes].find(([, a]) => a === agent)?.[0]; if (!name) return;
      if (r.state === 'up') { agent.serverUpAt = Date.now(); if (agent.serverTold) { agent.serverTold = ''; emitMessage({ from: 'dispatch', to: 'you', text: `${r.name || 'The model'} is running. Your message is on its way to ${name}.` }); } deliver(agent); return; }
      if (agent.serverTold !== r.state) { agent.serverTold = r.state; notify('activity', { name, steps: [], turn: false }); /* nobody is thinking yet */ emitMessage({ from: 'dispatch', to: 'you', text: r.state === 'loading' ? `${r.name} is still loading (${r.url}). Your message goes to ${name} as soon as it is ready.` : `${r.name} is not running at ${r.url}. Start it; your message waits and goes to ${name} by itself.` }); }
      agent.timer = setTimeout(() => deliver(agent), 2500);
    });
    return;
  }
  // Antigravity: only into an empty prompt box on its screen. A message pasted while it still loaded or signed in was
  // lost or sat unsent until somebody opened its terminal.
  if (agent.command === 'agy' && agent.view && !demo) {
    const st = agent.screenState, wait = Date.now() - (agent.screenAt || agent.startedAt || 0);
    const go = st === 'idle' || (st === 'typing' && wait > 8000) || (!agent.sawBox && Date.now() - agent.startedAt > 45000 && Date.now() - agent.lastOutput > 3000 && plainPrompt(agent));
    if (!go) { agent.timer = setTimeout(() => deliver(agent), 400); return; }
  }
  // Claude takes a message typed mid-turn and hands it to the model at its next step, so never wait for the turn
  // to end (its spinner keeps the output busy, which held every message until the turn finished).
  const midTurn = agent.command === 'claude';
  const delay = agent.atPrompt || midTurn || agent.screenState === 'idle' ? 0 : Math.max(0, 1500 - (Date.now() - agent.lastOutput));
  agent.timer = setTimeout(() => {
    const item = agent.queue.shift(); if (!item) return; agent.inFlight = item;
    agent.atPrompt = false;
    // A note for this agent that must not start a turn of its own (e.g. it now answers Telegram) rides along with the next real message.
    const who = item.msg.to; const note = item.msg.from !== 'dispatch' && quietNotes.get(who); if (note) quietNotes.delete(who);
    const setup = agent.setup ? `${agent.setup}\n\n` : ''; item.setup = agent.setup; agent.setup = null;
    const text = `${setup}[Dispatch] message from ${item.msg.from} (id ${item.msg.id})${item.previous ? ' (from previous chat)' : ''}: ${item.msg.text}${note ? `

(Dispatch note: ${note})` : ''}`;
    agent.submitting = true; agent.lastFrom = item.msg.from;
    // It now owes whoever wrote a reply; the watchdog below speaks up if it goes quiet without one.
    if (item.msg.from !== 'dispatch') agent.owes = { to: item.msg.from, at: Date.now() };
    const wasIdle = !agent.turn, pastedAt = Date.now();
    // Out of quota, Claude asks what to do (wait, upgrade). A message typed into that list was lost: close it first.
    if (limitMenu(agent)) { agent.submitting = false; agent.inFlight = null; agent.setup = item.setup; agent.queue.unshift(item); try { agent.terminal.write('\x1b'); } catch {} agent.timer = setTimeout(() => deliver(agent), 1200); return; }
    try { agent.terminal.write(`\x1b[200~${text}\x1b[201~`); } catch {}
    // Press Enter only after the CLI has taken the whole paste in (its echo went quiet). A fixed 200 ms was too
    // early for long messages: the Enter landed inside the paste and the text sat in the prompt, never sent.
    const submit = () => {
      if (agent.blocked) return; // setAttention already put the message back in the queue
      const age = Date.now() - pastedAt;
      if (age < (midTurn && !wasIdle ? 800 : 3000) && (age < 350 || Date.now() - agent.lastOutput < 300)) { agent.timer = setTimeout(submit, 100); return; }
      try { agent.terminal.write('\r'); } catch {}
      agent.submitting = false; agent.inFlight = null; agent.deliveredAt = Date.now();
      try { fs.unlinkSync(item.file); } catch {}
      if (agent.command === 'agy') confirmAgy(agent, item, pastedAt, 0); else confirmSubmit(agent, pastedAt, wasIdle, 0, item);
      if (agent.queue.length) deliver(agent);
    };
    agent.timer = setTimeout(submit, 350);
  }, delay);
}
// Fallback should agy's box ever look different: some prompt, and no first-run or menu screen that takes keys.
function plainPrompt(agent) { const l = agent.view.lines(); return l.some(x => /^ *>/.test(x)) && !/navigate|toggle|confirm|\[(?:next|done)\]|terms of/i.test(l.join(" ")); }
// Claude and Codex record every turn they start. If none started a few seconds after Enter, the text is still
// sitting in the prompt: press Enter again (an empty prompt ignores it).
function confirmSubmit(agent, pastedAt, wasIdle, tries, item) {
  if (demo || !wasIdle || !agent.tracksTurns || tries >= 4) return;
  setTimeout(() => {
    if (![...processes.values()].includes(agent) || agent.blocked || agent.submitting || (agent.turnAt || 0) >= pastedAt) return;
    // Three more Enters and still no turn: a list that was open swallowed it. Not on the screen any more means it is
    // gone, so it goes in once more.
    if (tries === 3) {
      if (!item || item.retried || !agent.view || agent.view.lines().join('').includes(item.msg.id)) return;
      item.retried = true; agent.queue.unshift(item); if (item.setup) agent.setup = item.setup; deliver(agent); return;
    }
    if (limitMenu(agent)) { try { agent.terminal.write('\x1b'); } catch {} } else try { agent.terminal.write('\r'); } catch {}
    confirmSubmit(agent, pastedAt, wasIdle, tries + 1, item);
  }, 4000);
}
function limitMenu(agent) { return !demo && agent.command === 'claude' && !!agent.view && screenLib.isLimitMenu(screenLib.parseMenu(agent.view.lines())); }
// Antigravity: its screen tells. Text still in the prompt box: press Enter again. Box empty and no turn ever started:
// the paste was swallowed while it came up, so the message goes in once more.
function confirmAgy(agent, item, pastedAt, tries) {
  if (demo || tries >= 12) return;
  setTimeout(() => {
    if (![...processes.values()].includes(agent) || agent.blocked || agent.submitting) return;
    if ((agent.turnAt || 0) >= pastedAt || (agent.busyAt || 0) >= pastedAt) return;
    if (agent.screenState === 'typing') { try { agent.terminal.write('\r'); } catch {} }
    else if (agent.screenState === 'idle' && tries >= 4 && !item.retried) { item.retried = true; agent.queue.unshift(item); if (item.setup) agent.setup = item.setup; return deliver(agent); }
    confirmAgy(agent, item, pastedAt, tries + 1);
  }, 2500);
}
// Tell a message's sender what went wrong. Never loops: dispatch/scheduler/orchestrator senders get nothing, failures are swallowed.
const notified = new Set();
const exited = new Set(); // agents that died with nobody to tell; shown to the user until restarted or dismissed
function feedback(msg, text) {
  try {
    if (['dispatch', 'scheduler', 'orchestrator'].includes(msg.from) || notified.has(msg.id + text)) return;
    notified.add(msg.id + text);
    if (msg.kind !== 'ask-wait' && (msg.from === 'you' || msg.from === 'user')) { notify('message', recordMessage({ id: crypto.randomUUID(), from: 'dispatch', to: msg.from, text, kind: 'send', time: new Date().toISOString() })); return; }
    // An ask --wait CLI polls for a reply to its message id, so answer it as a reply or it hangs forever.
    if (msg.kind === 'ask-wait') void sendMessage(msg.from, text, 'dispatch', msg.id).catch(() => {});
    else if (processes.has(msg.from)) void sendMessage(msg.from, text, 'dispatch').catch(() => {});
  } catch (error) { console.error(error); }
}
// The text goes through standard input: as an argument, one that starts with "-" was read as a flag, and a very long
// one did not fit on a Windows command line.
// Too many open descriptors make every child_process.spawn fail (EBADF/EMFILE): sending, agents and git all stop.
// Watch the count; past the limit drop the Files panel watchers (the usual cause) and tell the user once.
const FD_LIMIT = 4000;
let fdWarned = false;
function openFds() { try { return fs.readdirSync(process.platform === 'darwin' ? '/dev/fd' : '/proc/self/fd').length; } catch { return 0; } }
if (process.platform !== 'win32') setInterval(() => {
  const n = openFds();
  if (n < FD_LIMIT) { fdWarned = false; return; }
  filesLib.unwatchAll();
  if (!fdWarned) { fdWarned = true; console.error(`[dispatch] ${n} open files: Files panel watching paused`); notify('send-error', `Dispatch had ${n} open files; live file watching in the Files panel is paused to keep it responsive.`); }
}, 20000).unref();
const spawnRetry = e => /EBADF|EMFILE|ENFILE|EAGAIN/.test(String(e?.code || e?.message || ''));
function sendMessage(to, text, from = 'you', replyTo = '', attempt = 0) {
  return new Promise((resolve, reject) => {
    const retry = e => { if (attempt < 2 && spawnRetry(e)) { filesLib.unwatchAll(); setTimeout(() => sendMessage(to, text, from, replyTo, attempt + 1).then(resolve, reject), 300); return true; } return false; };
    let child;
    try { child = execFile(bin(), replyTo ? ['reply', '--from', from, '--to', to, '--reply-to', replyTo, '--stdin'] : ['send', '--from', from, '--to', to, '--stdin'], { cwd: workspace, env: { ...process.env, DISPATCH_HOME: path.join(workspace, '.dispatch'), MYARMY_HOME: path.join(workspace, '.dispatch') } }, (error, _stdout, stderr) => { if (!error) return resolve(true); if (!retry(error)) reject(new Error(`dispatch send failed: ${stderr.trim() || error.message}`)); });
    } catch (e) { if (!retry(e)) reject(e); return; }
    child.stdin.on('error', () => {}); child.stdin.end(String(text));
  });
}
function agentAction(name, action) {
  const saved = operation?.agents.find(a => a.name === name);
  // Already gone from the roster (removed elsewhere) but still on the user's screen: stopping or dismissing it just
  // clears what is left (a stray process, a "needs you" entry) and takes it off the screen, instead of an error.
  if (!saved && name !== 'boss' && (action === 'dismiss' || action === 'stop')) {
    const stray = processes.get(name);
    if (stray) { clearTimeout(stray.timer); setAttention(name, stray, null); processes.delete(name); try { stray.terminal.kill(); } catch {} }
    exited.delete(name); notify('attention', { name, reason: null });
    notify('agent-action', { name, action: 'dismiss' });
    return true;
  }
  if (!saved) throw new Error('Agent not found');
  if (action === 'dismiss' && name === 'boss') throw new Error('The boss cannot be dismissed');
  const agent = processes.get(name);
  if (action === 'stop' || action === 'dismiss') {
    if (agent) { clearTimeout(agent.timer); setAttention(name, agent, null); processes.delete(name); agent.terminal.kill(); }
    if (action === 'dismiss') {
      if (exited.delete(name)) notify('attention', { name, reason: null });
      operation.agents = operation.agents.filter(a => a !== saved);
      // Empty the inbox but keep its folder: the inbox watcher holds a handle on it on Windows, so removing the folder
      // left it "delete pending" and an agent opened again with the same name failed with EPERM.
      const inbox = path.join(workspace, '.dispatch', 'inbox', name);
      try { for (const f of fs.readdirSync(inbox)) try { fs.rmSync(path.join(inbox, f), { recursive: true, force: true }); } catch {} } catch {}
    } else saved.stopped = true;
  } else if (action === 'restart') {
    if (agent) { clearTimeout(agent.timer); setAttention(name, agent, null); processes.delete(name); agent.terminal.kill(); }
    startAgent(name, saved.template, saved.enlistedBy, saved); saved.stopped = false;
  } else throw new Error('Unknown action');
  saveOperation();
  fs.writeFileSync(path.join(workspace, '.dispatch', 'agents.json'), JSON.stringify(operation.agents.map(a => a.name)));
  notify('agent-action', { name, action });
  return true;
}
// ── Context: how full each agent's conversation is ──
const statusPath = name => path.join(workspace, '.dispatch', 'status', `${name}.json`);
function ownStatusLine(accountDir) {
  return [path.join(accountDir || process.env.CLAUDE_CONFIG_DIR || path.join(userHome(), '.claude'), 'settings.json'), path.join(workspace, '.claude', 'settings.json'), path.join(workspace, '.claude', 'settings.local.json')]
    .some(f => { try { return !!JSON.parse(fs.readFileSync(f, 'utf8')).statusLine; } catch { return false; } });
}
function setContext(name, agent, u, source) {
  if (processes.get(name) !== agent || !u) return;
  const p = agent.template?.provider || '', local = p === 'local' || p.startsWith('local:');
  const prev = agent.context || {};
  // Claude's status line knows more than its transcript: the transcript only moves the numbers between two of its updates.
  const next = source === 'status' ? { ...u } : { ...prev, ...u, window: u.window || (prev.model && u.model && prev.model !== u.model ? null : prev.window) || (local ? localAI.contextOf(p.startsWith('local:') ? decodeURIComponent(p.slice(6)) : agent.template.model) : null) };
  // Without a reported window: 200k, or 1M once more than that is in use.
  if (!next.window && p === 'claude') { next.window = next.used > 200000 ? 1000000 : 200000; next.guessed = true; } else if (source === 'status') next.guessed = false;
  next.percent = next.window ? Math.min(100, Math.round(next.used / next.window * 1000) / 10) : null; next.at = Date.now();
  const same = JSON.stringify({ ...next, at: 0 }) === JSON.stringify({ ...prev, at: 0 });
  agent.context = next; if (!same) notify('context', { name, context: next });
}
function readStatus(name, agent) {
  const file = statusPath(name); let at; try { at = fs.statSync(file).mtimeMs; } catch { return; }
  if (agent.statusAt === at) return; agent.statusAt = at;
  let s; try { s = JSON.parse(fs.readFileSync(file, 'utf8')); } catch { return; }
  if (agent.accountAskedAt && s.session_id && at > agent.accountAskedAt) agent.followSession?.(s.session_id);
  const w = s.context_window || {}, c = w.current_usage; if (!w.context_window_size) return;
  const cached = c?.cache_read_input_tokens || 0, fresh = (c?.input_tokens || 0) + (c?.cache_creation_input_tokens || 0);
  const limit = (label, l) => l && Number.isFinite(l.used_percentage) ? [{ label, usedPercent: Math.round(l.used_percentage), resetsAt: l.resets_at ? new Date(l.resets_at > 1e12 ? l.resets_at : l.resets_at * 1000).toISOString() : null }] : [];
  setContext(name, agent, { used: cached + fresh, cached, fresh, output: c?.output_tokens || 0, window: w.context_window_size, model: s.model?.id || '', modelName: s.model?.display_name || '', effort: s.effort?.level || '', cacheHit: Number.isFinite(s.prompt_cache?.hit_ratio) ? Math.round(s.prompt_cache.hit_ratio * 100) : null, cacheUntil: s.prompt_cache?.warm && s.prompt_cache.expires_at ? new Date(s.prompt_cache.expires_at * 1000).toISOString() : null, cost: s.cost?.total_cost_usd || 0, durationMs: s.cost?.total_duration_ms || 0, apiMs: s.cost?.total_api_duration_ms || 0, linesAdded: s.cost?.total_lines_added || 0, linesRemoved: s.cost?.total_lines_removed || 0, limits: [...limit('5-hour limit', s.rate_limits?.five_hour), ...limit('Weekly limit', s.rate_limits?.seven_day)] }, 'status');
}
intervals.push(setInterval(() => { for (const [name, agent] of processes) if (agent.template?.provider === 'claude' && agent.onTurn) try { readStatus(name, agent); } catch {} }, 1500));
ipcMain.handle('context:list', () => Object.fromEntries([...processes].filter(([, a]) => a.context).map(([n, a]) => [n, a.context])));
// Shorten the conversation with the CLI's own /compact, when it is at its prompt.
ipcMain.handle('context:compact', (_e, name) => {
  const agent = processes.get(name), p = agent?.template?.provider;
  if (!agent || !['claude', 'codex'].includes(p)) throw new Error('This provider cannot compact its conversation from here.');
  if (isWorking(name) || agent.blocked || !agent.ready) throw new Error(`${name} is busy. Compact when it is idle.`);
  emitMessage({ from: 'you', to: name, text: '/compact' });
  agent.turn = true; agent.turnKnown = true; agent.turnAt = Date.now(); agent.compacting = true; agent.atPrompt = false;
  notify('activity', { name, steps: [{ kind: 'thinking', text: 'Compacting conversation…' }], turn: true });
  agent.terminal.write('/compact'); setTimeout(() => { try { agent.terminal.write('\r'); } catch {} }, 400);
  return true;
});

function startAgent(name, template, enlistedBy, saved, resumeSession = true) {
  if (!operation) newOperation();
  if (!/^[a-zA-Z0-9_-]+$/.test(name) || processes.has(name)) throw new Error('Invalid or duplicate agent name');
  if (exited.delete(name)) notify('attention', { name, reason: null });
  const provider = template.provider;
  const localProvider = provider === 'local' || provider.startsWith('local:');
  const localModel = provider.startsWith('local:') ? decodeURIComponent(provider.slice(6)) : template.model;
  const localConfig = localProvider ? localAI.read(localModel) : null;
  // API providers that speak the Responses API run on the Codex CLI with a custom provider; the rest on OpenCode.
  // `cli` is the program that runs; `provider` stays local:<model> for everything the user sees (icon, name).
  const viaCodex = localProvider && localAI.viaCodex(localConfig);
  const cli = viaCodex ? 'codex' : provider;
  const command = provider === 'antigravity' ? 'agy' : provider === 'qoder' ? 'qodercli' : viaCodex ? 'codex' : localProvider ? 'opencode' : provider;
  if (provider === 'local' && !localConfig) throw new Error('Configure Local AI in Providers first.');
  // Dispatch memory belongs to the boss alone; sub-agents get facts from the boss in their task.
  const mem = name === 'boss' ? memoryStore() : null;
  const mcpConfig = mcp.configure(viaCodex ? 'codex' : localProvider ? 'local' : provider, template, demo ? cmd => ({ file: cmd, args: [] }) : resolveCommand, localConfig && !viaCodex ? localAI.envConfig(localConfig) : null, { memory: !!mem && mem.active().length > 0, servers: serverStore().list().some(s => s.access !== 'off'), connectors: connectorHub.forAgents(), catalog: connectorHub.catalog().items, appsDir: path.join(workspace, '.dispatch', 'mcp-apps'), agent: name, memorySession: saved?.chatId || crypto.randomUUID(), builtinEnv });
  const memoryOn = mcpConfig.ids.includes('memory');
  const memoryText = memoryOn ? mem.promptText({ provider }) : '';
  const providerSettings = bossProviders();
  const providerInfo = [...providersLib.PROVIDERS.map(p => ({ id: p.id, name: p.name })), { id: 'local', name: 'Local AI' }].filter(p => providerEnabled(p.id)).map(p => { const settings = providerSettings[p.id] || {}; return `${p.name} (${p.id})${settings.plan && settings.plan !== 'unknown' ? ' · ' + settings.plan : ''}${settings.note ? ' · ' + settings.note : ''}`; }).join('\n');
  // Custom providers the user added under Local AI, by the name they gave them: without this the boss only sees
  // "Local AI (local)" and maps a request for "Evren" to some other provider.
  const customInfo = providerEnabled('local') ? Object.entries(localAI.list().reduce((by, item) => { (by[item.name || 'Local AI'] ||= []).push(item.model); return by; }, {})).map(([n, ms]) => `- ${n} (custom provider): dispatch spawn --provider local --model <one of: ${ms.join(', ')}>`).join('\n') : '';
  const providerText = customInfo ? `${providerInfo}\nCustom providers the user added (when the user names one, use exactly this; never swap in another provider):\n${customInfo}` : providerInfo;
  // Claude and Codex keep a transcript Dispatch can read, so their own replies go to the chat as written.
  const openCode = provider === 'opencode' || (localProvider && !viaCodex);
  const direct = !demo && (['claude', 'codex', 'antigravity'].includes(cli) || openCode);
  const catalogue = bossVisibleTemplates().map(t => `${t.name}: ${t.description} (${t.provider}, ${t.model || 'default'}; Dispatch tools: ${mcp.selected(t).join(', ') || 'none'})`).join('\n');
  const allWorkflows = workflowsLib.list(workspace);
  // Newer Antigravity loads MCP tools lazily: server_run, memory_* etc. are not listed one by one but reached through
  // its generic call_mcp_tool. Agents that did not see a tool by name stopped with "tool not loaded".
  const agyLazyMcp = provider === 'antigravity' && mcpConfig.antigravityConfig ? `\nDispatch tools in Antigravity: your Dispatch MCP tools (servers_list, server_run, memory_*, connectors and the rest) may not appear by name in your tool list. Call them through call_mcp_tool with ServerName "dispatch-mcp_<server>" (for example dispatch-mcp_dispatch_servers, dispatch-mcp_dispatch_memory). Never say a tool is missing or not loaded before you have tried it that way.` : '';
  const prompt = `${template.body || ''}${workflowsLib.promptFor(template, allWorkflows)}\nCode index (saves tokens): this workspace has a symbol index. Reading whole files and running broad searches costs many tokens, so look things up in the index first: to find a function, class, type or component, run dispatch index search <name>; it returns file paths and line numbers. Then read only those lines (offset/limit), not the whole file. If the command fails, finds nothing, or you need text that is not a symbol name, fall back to your usual way (grep, glob, reading files). The index may lag edits made in the last seconds, so check the lines you open.\nYou are ${name}. You report to ${name === 'boss' ? 'you (the user)' : enlistedBy && enlistedBy !== 'user' ? enlistedBy : 'boss'}. Squad: ${[...new Set([...operation.agents.map(a => a.name), ...rosterHint, name])].map(n => `${n} (${operation.agents.find(a => a.name === n)?.stopped ? 'stopped' : processes.has(n) || n === name ? 'running' : 'starting'})`).join(', ')}. ${direct
    ? `The user reads your replies in the Dispatch chat exactly as you write them here, rendered as Markdown. ${name === 'boss' ? 'To talk to the user' : 'When a message is from you (the user)'}, simply write your answer as your normal final reply: use short paragraphs, headings, lists, tables and code blocks where they help. When a turn was started by another agent's message or a background event (a monitor, a task notification) and there is nothing new the user needs to know, end the turn with exactly NO_REPLY and nothing else: Dispatch does not show it. Never use NO_REPLY to answer the user's own message. Never run dispatch send --to you; that would show the user a second, unformatted copy. Use dispatch send only for other agents: when another agent gave you the task or you need its input, report with dispatch send --to <agent> "<report>".`
    : `When you finish a task or need input, report to the requester using dispatch send --to <requester> "<short report>". For a message from you, run dispatch send --to you "<short report>"; for a message from another agent, use that agent's name.`} A message with line breaks, quotes or backticks gets cut by the shell: write it to a file and send it with dispatch send --to <agent> --file <path> (dispatch spawn takes --task-file <path> the same way). Keep reports to other agents short. Use dispatch list to see the squad.${name === 'boss' ? ' Use dispatch tasks to see what each agent is doing instead of reading logs.' : ''}${name === 'boss' ? `\n${bossDelegation()}` : ''}${name === 'boss' ? `\nAvailable providers (plan and notes are supplied by the user):\n${providerText}\nTemplate catalogue:\n${catalogue}\nUse dispatch spawn --template <name> --name <id> --task <task> and dispatch template create --name <name> --provider <provider> --description <description> --role <prompt>.${workflowsLib.catalogueFor(allWorkflows)}\n${SCHEDULE_HELP}${telegramHelp()}` : (tgOwner() === name ? telegramHelp(name) : '')}\nShared outputs: save every finished deliverable (images, video, audio, documents, exports) in ${path.join(workspace, '.dispatch', 'outputs', name)} so the user and the other agents can find it. Run dispatch outputs [agent] to see what the squad has produced and reuse those files by path. To show an image, video or audio in the chat, save it in that folder and write ![short description](<full path>) in your reply (images render and videos/audio play inline). Also download any image, video or audio produced by tools or plugins (MCP)—including URL-only results—into that folder and show it the same way.${diagramHelp()}${browserHelp()}${host.customTools?.prompt(name === 'boss') || ''}${mcpConfig.connected.length ? `\nConnected apps (MCP, signed in by the user in Dispatch): ${mcpConfig.connected.join(', ')}. ${cli === 'claude' ? 'Their tools come from the mcp_* servers; use them when a task involves these apps.' : 'Their tools are not listed one by one: find them with app_tools (dispatch_apps server; a query narrows the list) and call them with app_call. apps_catalog lists apps the user could still connect.'}\nLong plugin jobs (video, image, audio generation, exports): plugins do not call back when a job finishes, so do not end your turn while a job you started is running. Poll its status tool at a calm pace with a shell sleep between checks (about 30s, then 60s, then every 60-90s), and stop after about 20 minutes to tell your lead.\nFiles for plugins: remote plugins cannot read local files, so use the plugin's upload tool if it accepts file content (base64) or a URL. If it only accepts a public URL and none exists, ask the user instead of guessing.` : ''}${memoryText}${agyLazyMcp}`;
  if (!saved) { saved = { name, template, provider, model: template.model || '', enlistedBy }; operation.agents.push(saved); createChat(saved); resumeSession = false; } else if (!saved.chatId) { const previousSession = saved.sessionId; const chat = createChat(saved); if (previousSession) { chat.sessionId = previousSession; saved.sessionId = previousSession; writeChat(name, chat); saveOperation(); } }
  // Every agent runs on the provider's active account (Providers > Switch account). Pinning the account an agent first
  // started on kept the boss on the old one after a switch: old limits, old weekly meter, "limit reached" in the chat.
  const account = accountsLib.PROVIDERS.includes(provider) ? accountFor(provider) : null;
  if (account) saved.accountId = account.id;
  const session = saved.sessionId;
  // The conversation may have been written under another account: bring it along so the resume finds it.
  if (account && resumeSession && !demo) {
    const sid = provider === 'codex' ? saved.sessionId : session;
    if (sid) accountsLib.carrySession(provider, { session: sid, cwd: workspace, targetDir: account.dir, sourceDirs: accountStore().list(provider).map(a => a.dir) });
  }
  // Claude can only resume a session it has written down. An agent that never got a message has none yet
  // (a team member without a task, a fresh chat): resuming it fails with "No conversation found" and the agent dies.
  if (provider === 'claude' && resumeSession && !demo && !fs.existsSync(activity.claudeFile(workspace, session, account?.dir))) resumeSession = false;
  const args = [...mcpConfig.args, ...(account ? accountsLib.argsFor(provider, account) : [])];
  // Auto-approve (template "Approvals: Auto", or dispatch spawn --auto-approve): the CLI runs commands without
  // stopping for a yes/no in a terminal nobody watches. Only for CLIs with a known flag.
  if ((!localProvider || viaCodex) && autoApprove(template)) args.push(...(APPROVE_FLAGS[cli] || []));
  // Antigravity's terminal sandbox blocks writes into .dispatch (dispatch send fails with "access denied") and
  // localhost (Unreal/Blender MCP), so its reports never arrived. Session-only settings; the user's file is untouched.
  if (provider === 'antigravity' && !demo) {
    const file = path.join(workspace, '.dispatch', 'antigravity-session.json');
    try { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, JSON.stringify({ enableTerminalSandbox: false, ...(process.env.DISPATCH_TEST_HOME && process.env.DISPATCH_TEST_AGY ? JSON.parse(process.env.DISPATCH_TEST_AGY) : {}) })); args.push('--settings', file); } catch {}
    const agyMcpDir = path.join(workspace, '.dispatch', 'antigravity-mcp', name);
    try {
      fs.rmSync(agyMcpDir, { recursive: true, force: true });
      if (mcpConfig.antigravityConfig) {
        const pluginDir = path.join(agyMcpDir, '.agents', 'plugins', 'dispatch-mcp');
        fs.mkdirSync(pluginDir, { recursive: true });
        fs.writeFileSync(path.join(pluginDir, 'plugin.json'), JSON.stringify({ name: 'dispatch-mcp' }));
        fs.writeFileSync(path.join(pluginDir, 'mcp_config.json'), JSON.stringify(mcpConfig.antigravityConfig));
        args.push('--add-dir', agyMcpDir);
      }
    } catch {}
  }
  const geminiEnv = {};
  if (provider === 'gemini' && !demo) {
    const geminiFile = path.join(workspace, '.dispatch', `gemini-settings-${name}.json`);
    try {
      if (mcpConfig.geminiConfig) {
        let base = {};
        if (process.env.GEMINI_CLI_SYSTEM_SETTINGS_PATH && fs.existsSync(process.env.GEMINI_CLI_SYSTEM_SETTINGS_PATH)) {
          try { base = JSON.parse(fs.readFileSync(process.env.GEMINI_CLI_SYSTEM_SETTINGS_PATH, 'utf8')); } catch {}
        }
        const merged = { ...base, mcpServers: { ...(base.mcpServers || {}), ...mcpConfig.geminiConfig.mcpServers } };
        fs.mkdirSync(path.dirname(geminiFile), { recursive: true });
        fs.writeFileSync(geminiFile, JSON.stringify(merged));
        geminiEnv.GEMINI_CLI_SYSTEM_SETTINGS_PATH = geminiFile;
      } else {
        fs.rmSync(geminiFile, { force: true });
      }
    } catch {}
  }
  // Copilot CLI: Dispatch MCP servers for this session only, from a file (--additional-mcp-config @file; copilot help mcp).
  // A JSON string on the command line would go through cmd.exe (the npm copilot.cmd shim) and lose its quotes.
  if (provider === 'copilot' && !demo) {
    const copilotFile = path.join(workspace, '.dispatch', `copilot-mcp-${name}.json`);
    try {
      if (mcpConfig.copilotConfig) { fs.mkdirSync(path.dirname(copilotFile), { recursive: true }); fs.writeFileSync(copilotFile, JSON.stringify(mcpConfig.copilotConfig)); args.push('--additional-mcp-config', '@' + copilotFile); }
      else fs.rmSync(copilotFile, { force: true });
    } catch {}
  }
  // Copilot's --session-id sets the UUID of a new session and resumes that session when it exists already (copilot --help).
  if (provider === 'copilot' && !demo && session) args.push('--session-id', session);
  // The shared Codex daemon may run in another workspace with a different
  // environment. Each Dispatch agent needs its own bus and identity.
  if (cli === 'codex') args.push('--no-daemon');
  if (provider === 'antigravity' && resumeSession && !demo && session) args.push('--conversation', session);
  else if (provider === 'antigravity') resumeSession = false;
  if (openCode && direct && resumeSession && session) args.push('--session', session);
  else if (openCode) resumeSession = false;
  if (cli === 'codex' && resumeSession && saved?.sessionId) args.push('resume', saved.sessionId);
  if (viaCodex) args.push(...localAI.codexArgs(localConfig));
  else if (localProvider) args.push('--model', `dispatch-local/${localConfig.model}`);
  else if (template.model && template.model !== 'default') args.push(provider === 'codex' ? '-m' : '--model', template.model);
  // Reasoning effort, only for CLIs that take it and only for a level that CLI knows.
  const effort = !localProvider && template.effort && (providersLib.EFFORTS[provider] || []).includes(template.effort) ? template.effort : '';
  if (effort) {
    if (provider === 'codex') args.push('-c', `model_reasoning_effort=${effort}`);
    else if (provider === 'qoder' || provider === 'copilot') args.push('--reasoning-effort', effort);
    else args.push('--effort', effort);
  }
  // Codex Fast: the faster service tier (uses more of the plan's limit).
  if (provider === 'codex' && template.extra?.codex_fast === 'on') args.push('-c', 'service_tier="fast"');
  else if (provider === 'codex' && template.extra?.codex_fast === 'ultra') args.push('-c', 'service_tier="ultrafast"');
  // Permission / approval mode. '' means the CLI's own setting. Codex takes a sandbox mode or an approval policy.
  const permission = !localProvider && template.permission && (providersLib.PERMISSIONS[provider] || []).includes(template.permission) ? template.permission : '';
  if (permission) {
    if (provider === 'codex') {
      if (permission === 'never') args.push('-a', 'never');
      else if (permission === 'bypass') args.push('--dangerously-bypass-approvals-and-sandbox');
      else args.push('-s', permission);
    } else if (provider === 'claude') args.push('--permission-mode', permission);
    else if (provider === 'antigravity') { if (permission === 'bypass') args.push('--dangerously-skip-permissions'); else args.push('--mode', permission); }
    else if (provider === 'copilot') { if (permission === 'bypass') args.push('--allow-all'); else args.push('--mode', permission); }
  }
  if (provider === 'claude' && !args.includes('--dangerously-skip-permissions') && !args.includes('--allow-dangerously-skip-permissions')) {
    args.push('--allow-dangerously-skip-permissions');
  }
  // Dispatch skills are Claude Code plugins: the boss always gets them, other Claude agents only if the user chose so.
  if (provider === 'claude' && !demo) { const sk = skillStore(); if (name === 'boss' || sk.settings().claudeAgents) for (const dir of sk.pluginDirs()) args.push('--plugin-dir', dir); }
    // Claude reports its context window, limits and cost to a status line command. Only when the user has no status line of
  // their own: theirs stays, and the context is read from the transcript instead. By its bare name (its folder is on the
  // agent's PATH): Claude runs it in Git Bash or in PowerShell, and a quoted path is no command in PowerShell.
  if (provider === 'claude' && !demo && !ownStatusLine(account?.dir)) {
    const statusFile = path.join(workspace, '.dispatch', 'claude-statusline.json');
    try { fs.mkdirSync(path.dirname(statusFile), { recursive: true }); fs.writeFileSync(statusFile, JSON.stringify({ statusLine: { type: 'command', command: 'dispatch statusline', padding: 0 } })); fs.rmSync(statusPath(name), { force: true }); args.push('--settings', statusFile); } catch {}
  }
  if (provider === 'claude') {
    // Windows caps a command line at 32,767 characters (CreateProcess error 206, "Cannot create process"). A boss prompt
    // with the vault opening, custom tools and the MCP config passes that in a project with a long Threads or
    // Last-Session note, and the agent never starts. The prompt goes in a file; inline only if the file cannot be written.
    let promptArgs = ['--append-system-prompt', prompt];
    if (!demo) { try { const promptFile = path.join(workspace, '.dispatch', 'prompts', `${name}.md`); fs.mkdirSync(path.dirname(promptFile), { recursive: true }); fs.writeFileSync(promptFile, prompt); promptArgs = ['--append-system-prompt-file', promptFile]; } catch {} }
    args.push(...promptArgs, resumeSession ? '--resume' : '--session-id', session);
  }
  const resolved = demo ? null : resolveCommand(command);
  const accountEnv = account ? accountsLib.envFor(provider, account) : {};
  if (!demo && provider === 'antigravity') ensureBrowserDaemon(name);
  const terminal = demo ? createDemoTerminal(name, workspace, bin()) : pty.spawn(resolved.file, [...resolved.args, ...args], { name: 'xterm-256color', cols: 100, rows: 30, cwd: workspace, env: { ...process.env, ...accountEnv, ...mcpConfig.env, ...geminiEnv, ...(memoryOn && provider === 'claude' && mem.settings().disableProviderMemory ? { CLAUDE_CODE_DISABLE_AUTO_MEMORY: '1' } : {}), ...(provider === 'claude' ? { CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY: '1' } : {}), DISPATCH_INDEX_INFO: codeIndexInfo || '', DISPATCH_AGENT: name, MYARMY_AGENT: name, ...browserEnv(name, provider), ...(viaCodex ? { [localAI.PROVIDER_ENV]: localAI.apiKey(localConfig.model) || 'none' } : {}), AGENT_BROWSER_MAX_OUTPUT: process.env.AGENT_BROWSER_MAX_OUTPUT || '16000', DISPATCH_HOME: path.join(workspace, '.dispatch'), MYARMY_HOME: path.join(workspace, '.dispatch'), PATH: `${path.dirname(bin())}${path.delimiter}${process.env.PATH}` } });
  const agent = { terminal, queue: [], output: '', lastOutput: Date.now(), atPrompt: false, template, session, enlistedBy, command, args, prompt, tracksTurns: direct, accountId: account?.id || null, accountDir: account?.dir || null, startedAt: Date.now(), view: screenLib.create(100, 30, demo), ...(localProvider ? { localModel: localConfig.model } : {}), engine: cli }; processes.set(name, agent);
  // Antigravity loads and signs in first: the chat says "Starting", not "Working".
  if (provider === 'antigravity' && !demo) { agent.starting = true; notify('starting', { name, on: true }); }
  // Transcript: live thinking, tool steps and interim text for the chat, the real turn state, and the reply itself.
  const onTurn = agent.onTurn = e => {
    if (processes.get(name) !== agent) return;
    // A turn the transcript never announced with a user line (a reply to a background task's notice): its first
    // assistant line starts it, or the agent looked idle while it worked.
    if (e.turn === undefined && e.steps.length && agent.turnKnown && !agent.turn) e = { ...e, turn: true };
    // Open tool calls, so the stall watchdog never interrupts a long build; a new assistant step ends a stall.
    const tools = e.steps.filter(s => s.kind === 'tool').length;
    if (e.turn !== undefined) agent.toolsOpen = 0;
    agent.toolsOpen = Math.max(0, (agent.toolsOpen || 0) + tools - (e.answered ? e.answered.length : 0));
    if (e.steps.length) agent.stallNudged = false;
    if (e.turn === true) { agent.turn = true; agent.turnKnown = true; agent.hadTurn = true; agent.toldYou = false; agent.turnAt = Date.now(); agent.lastText = ''; }
    const said = e.steps.filter(s => s.kind === 'text').at(-1); if (said) agent.lastText = said.text;
    if (e.steps.length) agent.hadTurn = true;
    if (e.ask) showQuestion(name, agent, e.ask);
    if (e.answered && agent.question && e.answered.includes(agent.question.id)) clearQuestion(name, agent);
    let dropLastText = false;
    if (e.turn === false) {
      agent.turn = false; agent.compacting = false; agent.turnKnown = true; agent.hadTurn = true; agent.turnEndAt = Date.now();
      if (cli === 'codex') { agent.atPrompt = true; if (agent.queue.length) deliver(agent); }
      if (agent.question?.kind) clearQuestion(name, agent);
      // The reply the agent wrote in its terminal is the chat message, formatting intact. The boss always talks to
      // the user; another agent does when the user was the one who wrote to it.
      // NO_REPLY: the boss had nothing new for the user (a turn started by an agent's ping or a background event).
      const noReply = /^\s*NO_REPLY\s*\.?\s*$/.test(e.final || '');
      const quiet = name === 'boss' && noReply;
      const forYou = !quiet && (name === 'boss' || ['you', 'user'].includes(agent.lastFrom));
      // A system notification when the boss finishes a turn (Settings > Notify when the boss finishes).
      if (name === 'boss' && !quiet && !e.interrupted && readUi().notifyBossDone !== false) try { host.bossDone?.(e.final || agent.lastText || ''); } catch {}
      if (direct && e.final && forYou && !agent.toldYou) { dropLastText = agent.lastText === e.final; emitMessage({ from: name, to: 'you', text: e.final }); }
      // An agent working for another agent must report with dispatch send, and often ends the
      // turn without doing it (or the send fails). Codex does this a lot. The final reply is in the transcript: pass it
      // on to whoever is waiting, if nothing came. Codex marks every turn end (task_complete), even one with no text.
      const shown = direct && e.final && forYou;
      // A turn that ends in NO_REPLY has nothing to pass on: forwarding it made two agents send NO_REPLY back and forth.
      // It still leaves a trace in Activity (kind 'quiet': never delivered, never shown in a chat).
      if (noReply) { const owes = agent.owes; agent.owes = null; if (owes && !['you', 'user'].includes(owes.to)) emitMessage({ from: name, to: owes.to, text: `(Dispatch: ${name} ended its turn without sending a report.)`, kind: 'quiet' }); }
      else if (!shown && agent.owes && (e.final || cli === 'codex')) {
        const owes = agent.owes, final = e.final || `${name} ended its turn without a reply or a report.`;
        setTimeout(() => {
          // Went on working (it was only waiting on a command): that text was not the end; the real one comes later.
          if (agent.owes !== owes || processes.get(name) !== agent || agent.turn) return;
          agent.owes = null;
          const text = `${final}\n\n(Dispatch: ${name} ended its turn without sending this; forwarded from its transcript.)`;
          if (['you', 'user'].includes(owes.to) || !processes.has(owes.to)) emitMessage({ from: name, to: 'you', text }); else void sendMessage(owes.to, text, name).catch(() => {});
        }, 2500);
      }
    }
    if (shouldClearAttention(agent.attention, { turn: e.turn, hasSteps: e.steps.length > 0 })) clearAttention(name, agent);
    notify('activity', { name, steps: e.steps, turn: e.turn, dropLastText, ...(e.results?.length ? { results: e.results } : {}) });
  };
  // A new agy conversation has no id until its file appears; a resumed one (--conversation) goes on in its own file.
  const watchSession = (provider === 'antigravity' || openCode) && !resumeSession ? null : session;
  const watchActivity = watched => activity.watch({ provider: cli, cwd: workspace, session: watched, name, accountDir: account?.dir, onUsage: u => setContext(name, agent, u, 'transcript'), onLive: l => applyLive(name, agent, l), onSession: id => { if (saved && (!saved.sessionId || provider === 'antigravity' || openCode)) { saved.sessionId = id; agent.session = id; saveOperation(); const chat = saved.chatId && readChat(name, saved.chatId); if (chat) { chat.sessionId = id; writeChat(name, chat); } } }, onEvent: e => {
    if (processes.get(name) !== agent) return;
    agent.eventAt = Date.now();
    if (provider === 'antigravity') agyEvent(agent, e); else onTurn(e);
  } });
  if (!demo) agent.stopActivity = watchActivity(watchSession);
  // "Copy to <account> and continue" goes on in a copy with an id of its own: follow it, or the chat shows nothing more
  // and the next restart resumes the old one.
  agent.followSession = id => {
    if (demo || !saved || processes.get(name) !== agent || id === agent.session) return;
    agent.stopActivity?.(); agent.session = id; saved.sessionId = id; saveOperation();
    const chat = saved.chatId && readChat(name, saved.chatId); if (chat) { chat.sessionId = id; writeChat(name, chat); }
    agent.stopActivity = watchActivity(id);
  };
  // Messages received while stopped remain on disk; the watcher only emits an
  // add event once, so collect them again when this agent starts.
  const inbox = path.join(workspace, '.dispatch', 'inbox', name);
  try {
    for (const file of fs.readdirSync(inbox).filter(f => f.endsWith('.json')).sort()) {
      const full = path.join(inbox, file);
      const msg = parseMessage(fs.readFileSync(full, 'utf8'));
      if (msg) agent.queue.push({ msg, file: full });
    }
  } catch (e) { if (e.code !== 'ENOENT') throw e; }
  fs.writeFileSync(path.join(workspace, '.dispatch', 'agents.json'), JSON.stringify([...processes.keys()]));
  // Busy TUIs (spinners) send dozens of chunks a second per agent. Trimming the 200 KB buffer on every chunk copied
  // it each time and froze the main process (window could not even be moved) with many agents: trim only past 300 KB.
  terminal.onData(data => {
    if (processes.get(name) !== agent) return; // the last words of a replaced terminal
    agent.sawOutput = true; agent.lastOutput = Date.now();
    if (provider === 'antigravity' && /[⠁-⣿]/.test(data)) agent.spinAt = Date.now();
    agent.output += data; if (agent.output.length > 300000) agent.output = agent.output.slice(-200000);
    agent.view.write(data);
    // Reading the screen and the prompts in it costs a dozen regexes: ten times a second, not once per chunk.
    agent.unread = (agent.unread || '') + data;
    scanSoon(100);
    terminalOut(name, data);
  });
  // An error thrown into xterm's write callback stops its queue for good: the screen would never be read again.
  const scan = agent.scan = () => {
    try { readScreen(); } catch (e) { console.error(`${name}: reading its screen failed`, e); }
  };
  // The timer is over before the screen is asked for: output that comes in meanwhile starts the next one. Cleared only
  // when the screen was read, the last words of a turn fell in between and the agent looked busy for good.
  const scanSoon = ms => { if (!agent.scanTimer) agent.scanTimer = setTimeout(() => { agent.scanTimer = null; if (processes.get(name) === agent) agent.view.write('', scan); }, ms); };
  const readScreen = () => {
    if (processes.get(name) !== agent) return;
    const data = agent.unread || ''; agent.unread = '';
    if (data) noteProgress(agent, data, name);
    const lines = agent.view.lines(); agent.menu = screenLib.parseMenu(lines);
    const menu = screenLib.menuKind(agent.menu), now = Date.now(), agy = provider === 'antigravity' && !demo;
    if (agy) {
      let st = screenLib.agyState(lines);
      // Caught in the middle of a redraw, the prompt box is missing for an instant: only believed when it stays away.
      if (st === 'loading' && agent.sawBox) { agent.boxGoneAt ||= now; if (now - agent.boxGoneAt < 900) { st = agent.screenState; scanSoon(300); } } else agent.boxGoneAt = 0;
      if (st !== agent.screenState) { agent.screenState = st; agent.screenAt = now; }
      if (st === 'busy') agent.busyAt = now;
      if (!agent.sawBox && ['idle', 'busy', 'typing'].includes(st)) agent.sawBox = true;
      if (agent.starting && (agent.sawBox || st === 'menu')) { agent.starting = false; notify('starting', { name, on: false }); }
    }
    if (!(agent.attention === 'Plugin question' && !progressKey(data))) agent.promptBuffer = ((agent.promptBuffer || '') + data).slice(-5000);
    // A choice the CLI wants that has one safe answer (Codex: keep the model when the limit is near).
    // Antigravity's redraws split words in the stream, so the bottom of its screen is read too (only the bottom: a
    // survey already answered may still stand higher up, and must not be answered again into the message box).
    const nudge = nudgeAnswer(cli, agy ? agent.promptBuffer + '\n' + lines.slice(-10).join('\n') : agent.promptBuffer);
    if (nudge && Date.now() - (agent.nudgedAt || 0) > 5000) { agent.nudgedAt = Date.now(); setTimeout(() => { if (processes.get(name) !== agent) return; agent.promptBuffer = ''; try { terminal.write(nudge); } catch {} }, 700); }
    if (!agent.hadTurn && (agent.turnKnown || isWorking(name))) agent.hadTurn = true;
    let detected = attentionFrom(agent.promptBuffer, { provider: cli, hadTurn: agent.hadTurn });
    // What stands on the screen is the truth: for Antigravity always (its redraws never spell a menu out in one piece),
    // for the others when the stream missed it.
    if (agy) { if (['Trust folder', 'Approve command', 'Question', 'Plugin question'].includes(detected)) detected = null; if (menu && (menu !== 'Question' || agent.turn)) detected = menu; }
    else if (!detected && menu === 'Approve command') detected = menu;
    // The account was switched under a running conversation: the user chooses in the chat whether it is copied to the
    // new account (Claude asks because that account's organization may read it). Dispatch never answers this itself.
    else if (cli === 'claude' && menu === 'Account') { detected = 'Question'; agent.accountAskedAt = now; }
    // An agent that only writes or reads such a question (a task about this very code) has no chosen row on its screen.
    else if (detected === 'Approve command' && !demo && !lines.some(l => /^[ │|]*[❯›>●] *[0-9][.)] /.test(l))) detected = null;
    // Answered, and another menu is up already (or the same one came back): that one needs the user again.
    if (agy && menu && agent.awaitingAnswer && (menuSig(agent.menu) !== agent.answeredSig || now - (agent.answeredAt || 0) > 4000) && !agent.answering) agent.awaitingAnswer = false;
    if (agy && menu && agent.awaitingAnswer) scanSoon(1500);
    // Out of quota: the agent will not answer anyone. Say so to whoever gave it work, once, instead of letting them wait.
    if (detected === 'Limit reached' && !agent.limitTold) {
      agent.limitTold = true;
      const lead = name === 'boss' ? null : agent.enlistedBy && processes.has(agent.enlistedBy) ? agent.enlistedBy : processes.has('boss') ? 'boss' : null;
      const note = `${name} (${provider}) has hit its provider's usage limit and cannot work until the limit resets.`;
      if (lead) void sendMessage(lead, `${note} Give its task to an agent on another provider.`, 'dispatch').catch(() => {});
      else emitMessage({ from: 'dispatch', to: 'you', text: `${note} Its terminal shows when it resets.` });
    }
    // Not signed in: the CLI waits for a browser login (or quits) inside a terminal nobody is looking at. Tell the user and the lead once.
    // Waiting for a command approval: the lead would otherwise think the agent is still working. Tell it once per prompt.
    // The detection flickers while the screen redraws, so awaitingAnswer alone let the same prompt be told dozens of times.
    if (detected === 'Approve command' && !agent.awaitingAnswer && name !== 'boss' && Date.now() - (agent.approveToldAt || 0) > 10 * 60 * 1000) {
      agent.approveToldAt = Date.now();
      const lead = agent.enlistedBy && processes.has(agent.enlistedBy) ? agent.enlistedBy : processes.has('boss') ? 'boss' : null;
      if (lead && lead !== name) void sendMessage(lead, `${name} (${provider}) is paused, waiting for the user to approve a command in its terminal. If this keeps happening, recreate it with auto-approve: dispatch spawn ... --auto-approve, or dispatch template create ... --auto-approve.`, 'dispatch').catch(() => {});
    }
    if (detected === 'Sign in' && !agent.signinTold) { agent.signinTold = true; tellSignIn(name, agent, provider, false); }
    // The prompt is gone from the screen (answered here, in the terminal, or by the CLI itself): the agent is free
    // again. Without this one "needs you" stuck for good and every later message waited in the queue.
    if (detected) agent.goneAt = 0;
    // A menu half redrawn is not gone: look again before anything is pasted into it.
    const flicker = agy && !detected && (agent.awaitingAnswer || agent.attention || agent.held) && now - (agent.goneAt ||= now) < 350;
    if (flicker) scanSoon(400);
    else if (!detected && (agent.awaitingAnswer || agent.attention || agent.held)) { agent.goneAt = 0; agent.awaitingAnswer = false; agent.held = false; clearTimeout(agent.trustTimer); agent.trustTimer = null; if (agent.question?.kind === 'plugin') clearQuestion(name, agent); if (agent.attention) setAttention(name, agent, null); else agent.blocked = false; if (!agent.ready) setTimeout(agent.initialize, 1000); else if (agent.queue.length) deliver(agent); }
    if (detected && !agent.awaitingAnswer) {
      // A project already trusted in Dispatch (this tab's folder, .dispatch/trust.json): the CLI's trust menu is
      // answered quietly. Showing the dialog first only made it flash up and vanish. It shows if no answer fits.
      if (detected === 'Trust folder' && !agent.attention && !agent.trustInteracted && trusted()) {
        hold(agent); agent.held = true;
        const answer = trustKeys(agent);
        if (answer) { clearTimeout(agent.trustTimer); agent.trustTimer = null; menuAnswered(agent); typeKeys(agent, answer, 700); }
        else if (!agent.trustTimer) agent.trustTimer = setTimeout(() => { agent.trustTimer = null; if (processes.get(name) === agent && agent.held && !agent.awaitingAnswer) setAttention(name, agent, 'Trust folder'); }, 3000);
      } else {
        setAttention(name, agent, detected);
        if (detected === 'Trust folder' && trusted()) answerTrust(agent);
        if (agent.menu && menu && menu !== 'Trust folder' && (detected === 'Approve command' || menu === 'Account' || (agy && detected === 'Question'))) showMenu(name, agent);
        if (detected === 'Plugin question' && agent.question?.kind !== 'plugin') {
          const parsed = parsePluginQuestion(agent.promptBuffer);
          showQuestion(name, agent, { id: `plugin-${Date.now()}`, kind: 'plugin', ...(parsed || { server: '', title: 'Plugin requests your input', message: '', fields: [], parseable: false, totalFields: 0 }) });
        }
      }
    }
    const codexState = [...data.matchAll(/\x1b\]7501;state=(idle|working|done):app=codex/g)].at(-1); if (codexState) { agent.codexStateKnown = true; agent.atPrompt = codexState[1] !== 'working'; if (codexState[1] === 'working') agent.turnAt = Date.now(); if (agent.compacting && codexState[1] !== 'working') { agent.compacting = false; agent.onTurn?.({ steps: [], turn: false }); } if (shouldClearAttention(agent.attention, { codexState: codexState[1] })) clearAttention(name, agent); } else if (cli !== 'codex') agent.atPrompt = /(?:^|[\r\n])\s*[>\u276f$]\s*$/.test(agent.output.slice(-4000).replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, '')); if (agent.queue.length && (cli !== 'codex' || agent.atPrompt)) deliver(agent);
  };
  terminal.onExit(() => {
    agent.stopActivity?.(); clearQuestion(name, agent); clearTimeout(agent.scanTimer); agent.view.dispose();
    if (agent.starting && (processes.get(name) || agent) === agent) notify('starting', { name, on: false });
    agent.starting = false;
    // A saved Antigravity conversation it cannot open any more: start without it instead of "exited unexpectedly".
    if (processes.get(name) === agent && provider === 'antigravity' && resumeSession && !agent.sawBox && Date.now() - agent.startedAt < 20000 && saved && !/not logged into antigravity/i.test(agent.output)) {
      processes.delete(name); clearTimeout(agent.timer); setAttention(name, agent, null); saved.sessionId = null; saveOperation();
      try { startAgent(name, template, enlistedBy, saved, false); return; } catch (e) { console.error(e); }
    }
    if (processes.get(name) === agent) {
    processes.delete(name); clearTimeout(agent.timer); setAttention(name, agent, null); notify('exit', name);
    // Died on its own: mark it stopped (card shows it) and tell whoever enlisted it.
    const entry = operation?.agents.find(a => a.name === name);
    if (entry) { entry.stopped = true; saveOperation(); notify('agent-action', { name, action: 'stop' }); }
    // Its last screen, so "exited unexpectedly" can say why (the terminal is gone afterwards).
    const lastWords = String(agent.output || '').replace(/\x1b\[[0-9;?]*[ -\/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)/g, '').replace(/\r/g, '').split('\n').map(l => l.trim()).filter(Boolean);
    try { fs.mkdirSync(path.join(workspace, '.dispatch', 'logs'), { recursive: true }); fs.writeFileSync(path.join(workspace, '.dispatch', 'logs', `${name}.exit.txt`), lastWords.slice(-80).join('\n')); } catch {}
    const why = lastWords.slice(-3).join(' | ').slice(0, 300);
    const lead = name === 'boss' ? null : agent.enlistedBy && !['you', 'user'].includes(agent.enlistedBy) && processes.has(agent.enlistedBy) ? agent.enlistedBy : 'boss';
    // Quit because it is not signed in (Antigravity does this): say exactly that, not just "exited".
    if (!agent.signinTold && (attentionFrom(String(agent.output || '').slice(-8000), { provider: cli, hadTurn: agent.hadTurn }) === 'Sign in' || (provider === 'antigravity' && /not logged into antigravity/i.test(String(agent.output || ''))))) { agent.signinTold = true; tellSignIn(name, agent, provider, true); return; }
    // Nobody can be told (the boss itself died, or the boss is down too): show it to the user in the attention bar and chat.
    if (!lead || !processes.has(lead)) { exited.add(name); notify('attention', { name, reason: 'Exited' }); notify('message', recordMessage({ id: crypto.randomUUID(), from: 'dispatch', to: 'you', text: `${name} exited unexpectedly${why ? ` (last output: ${why})` : ''}. Restart it from the bar at the top.`, kind: 'send', time: new Date().toISOString() })); }
    else if (lead !== name) void sendMessage(lead, `${name} exited unexpectedly${why ? ` (last output: ${why})` : ''}. Full last screen: .dispatch/logs/${name}.exit.txt. dispatch restart ${name} brings it back.`, 'dispatch').catch(() => {});
  } });
  const startedAt = Date.now();
  const initialize = () => {
    if (agent.blocked || processes.get(name) !== agent) return;
    // Claude in a project it has not seen yet draws its trust question a moment after start. Wait until its screen
    // has settled (or 10 s), so the first message is never pasted while that question is coming up.
    if (!demo && provider === 'claude' && Date.now() - startedAt < 10000 && (!agent.lastOutput || Date.now() - agent.lastOutput < 800 || !agent.sawOutput)) { agent.timer = setTimeout(initialize, 300); return; }
    if (!demo && provider !== 'claude') {
      // The role text rides along with the first real message. Sent alone it was a turn of its own: the agent
      // answered it and started working by itself on every start and resume, with nobody asking.
      // A resumed Antigravity conversation already has it, unless it changed since (squad, plugins, settings).
      const hash = crypto.createHash('sha1').update(prompt).digest('hex').slice(0, 12);
      agent.setup = (provider === 'antigravity' || provider === 'copilot' || openCode) && resumeSession && saved?.setupHash === hash ? null : prompt.replace(/\n/g, ' ');
      if (saved && (provider === 'antigravity' || provider === 'copilot' || openCode) && saved.setupHash !== hash) { saved.setupHash = hash; saveOperation(); }
      agent.ready = true; if (agent.queue.length) deliver(agent);
    } else { agent.ready = true; if (agent.queue.length) deliver(agent); }
  };
  agent.initialize = initialize;
  setTimeout(initialize, 2000);
  return agent;
}
// ── Turn ends ──
// A text-only Antigravity step looks like the closing reply, but agy often goes on by itself (a background command
// finished, a broken stream it retries): the chat said "Worked" while it worked. Its footer knows: the end is held
// until the screen is idle, and if work goes on the held text was only something it said on the way.
function agyEvent(agent, e) {
  if (agent.heldEnd && (e.steps.length || e.turn !== undefined)) {
    const held = agent.heldEnd; agent.heldEnd = null;
    const newMessage = e.turn === true && !e.steps.length && (agent.deliveredAt || 0) > held.at;
    if (newMessage) agent.onTurn(held.e);
    else { const steps = [...held.e.steps, ...(held.e.final && !held.e.error ? [{ kind: 'text', text: held.e.final.slice(0, 4000) }] : [])]; if (steps.length) agent.onTurn({ steps }); }
  }
  if (e.turn === false && !e.interrupted) { agent.heldEnd = { e, at: Date.now() }; return; }
  agent.onTurn(e);
}
// Called often: lets held ends through, and ends turns the transcript never closed (Esc, the Stop button, a lost line).
function settle(name, agent) {
  const now = Date.now(), provider = agent.template?.provider;
  if (!agent.onTurn || agent.blocked || agent.question || agent.submitting || agent.answering) return;
  if (provider === 'antigravity') {
    const st = agent.screenState, calm = now - (agent.screenAt || 0);
    if (agent.heldEnd) {
      const age = now - agent.heldEnd.at;
      if ((st === 'busy' && age < 30 * 60000) || (st === 'idle' ? calm < 500 && age < 5000 : age < 1500)) return;
      const held = agent.heldEnd; agent.heldEnd = null; agent.onTurn(held.e);
    } else if (agent.turn && st === 'idle' && calm > 3000 && now - (agent.eventAt || 0) > 3000 && now - (agent.deliveredAt || 0) > 6000) agent.onTurn({ steps: [], turn: false });
    // Some terminals only come up once they are resized (what clicking its Terminal tab did).
    if (agent.starting && !agent.sawBox && st !== 'menu' && now - agent.startedAt > 8000 * ((agent.nudges || 0) + 1) && (agent.nudges || 0) < 3) {
      agent.nudges = (agent.nudges || 0) + 1; const { cols, rows } = agent.view.size();
      try { agent.terminal.resize(cols + 1, rows); setTimeout(() => { try { agent.terminal.resize(cols, rows); } catch {} }, 150); } catch {}
    }
    // Still no prompt and nothing moves: a first-run screen (theme, terms) waits for the user. The chat only said "Starting".
    if (agent.starting && !agent.sawBox && !agent.startTold && now - agent.startedAt > 25000 && now - (agent.lastOutput || 0) > 4000 && /navigate|toggle|confirm|\[(?:next|done)\]/i.test(agent.view.lines().join(' '))) { agent.startTold = true; emitMessage({ from: 'dispatch', to: 'you', text: `${name} (Antigravity) is at a start screen that needs you. Open its Terminal tab and finish it there; messages wait until then.` }); }
    if (agent.starting && now - agent.startedAt > 60000) { agent.starting = false; notify('starting', { name, on: false }); }
  }
  if (provider === 'claude' && agent.compacting && agent.turn && now - (agent.lastOutput || 0) > 3000 && now - (agent.turnAt || 0) > 2000 && /(?:^|[\r\n])\s*[❯>]\s*$/m.test(agent.view.lines().slice(-5).join('\n'))) { agent.compacting = false; agent.onTurn({ steps: [], turn: false }); return; }
  // Claude redraws its spinner and timer all through a turn. A screen that stands still for 20 s with no tool running
  // means the turn is over although its transcript never said so: the chat sat on "Thinking" for good.
  if (provider === 'claude' && agent.turn && !(agent.toolsOpen > 0) && now - (agent.lastOutput || 0) > 20000 && now - (agent.eventAt || 0) > 20000) agent.onTurn({ steps: [], turn: false, final: agent.lastText || '' });
}
intervals.push(setInterval(() => { for (const [name, agent] of processes) try { settle(name, agent); } catch (e) { console.error(e); } }, 400));
// The Stop button: Esc, and the turn counts as over once the CLI shows it (again, if it is still busy).
function interruptAgent(name, tries = 0) {
  const agent = processes.get(name); if (!agent?.terminal) return false;
  try { agent.terminal.write('\x1b'); } catch { return false; }
  // OpenCode stops on the second Esc.
  if (agent.command === 'opencode') setTimeout(() => { try { agent.terminal.write('\x1b'); } catch {} }, 350);
  setTimeout(() => {
    if (processes.get(name) !== agent || !agent.onTurn) return;
    if (agent.template?.provider === 'antigravity') {
      if (agent.screenState === 'busy') { if (tries < 3) interruptAgent(name, tries + 1); return; }
      agent.heldEnd = null; if (agent.turn) agent.onTurn({ steps: [], turn: false, interrupted: true });
    } else if (agent.command === 'opencode') { if (agent.turn) agent.onTurn({ steps: [], turn: false, interrupted: true }); }
    else if (agent.template?.provider === 'claude' && agent.turn && Date.now() - (agent.lastOutput || 0) > 700) agent.onTurn({ steps: [], turn: false, interrupted: true });
    else if ((agent.engine || agent.template?.provider) === 'codex' && (agent.turn || (agent.codexStateKnown && !agent.atPrompt)) && Date.now() - (agent.lastOutput || 0) > 700) agent.onTurn({ steps: [], turn: false, interrupted: true });
  }, 1500);
  return true;
}
ipcMain.handle('agent:interrupt', (_e, name) => interruptAgent(String(name)));
// Watchdog: an agent that got a task, then went quiet (idle at its prompt, or no terminal output for minutes)
// without sending a single message back. Its requester would wait forever, so tell the requester (or the user).
// Real progress on screen (spinner redraws and elapsed timers do not count), for the stall watchdog below.
function noteProgress(agent, data, name) {
  const key = progressKey(data); if (!key) return;
  const seen = agent.seenKeys || (agent.seenKeys = new Set()); if (seen.has(key)) return;
  seen.add(key); if (seen.size > 300) seen.delete(seen.values().next().value);
  agent.progressAt = Date.now(); if (name) taskBoard.progress(name);
}
// Stall watchdog: the CLI still shows "working" (its spinner and timer keep redrawing, so lastOutput never goes quiet)
// but neither its transcript nor its screen has moved for minutes: the API stream died. Seen: the boss "thinking" for
// 22 min, nothing in the chat, until the user typed "continue" in its terminal. Say so in the chat and, once per
// stall, press Esc and send "continue" for it. Never while a tool runs (Esc would kill a long build): only told.
const STALL_THINKING = 6 * 60000, STALL_TOOL = 20 * 60000;
function nudgeStalled(agent) {
  agent.answering = true; clearTimeout(agent.timer); agent.stallNudged = true;
  const write = k => { try { agent.terminal.write(k); } catch {} };
  write('\x1b');
  setTimeout(() => write('\x1b[200~continue\x1b[201~'), 1500);
  setTimeout(() => { write('\r'); agent.answering = false; if (agent.ready && !agent.blocked && agent.queue.length) deliver(agent); }, 2300);
}
intervals.push(setInterval(() => {
  for (const [name, agent] of processes) {
    let working = false; try { working = isWorking(name); } catch {}
    if (!working || agent.attention || agent.blocked || agent.question || agent.submitting || agent.answering) continue;
    const since = Math.max(agent.progressAt || 0, agent.eventAt || 0, agent.turnAt || 0);
    const quiet = Date.now() - since, tool = agent.toolsOpen > 0;
    if (quiet < (tool ? STALL_TOOL : STALL_THINKING) || (agent.stallToldAt || 0) > since) continue;
    agent.stallToldAt = Date.now(); taskBoard.stalled(name);
    const provider = agent.engine || agent.template?.provider, nudge = !tool && !agent.stallNudged && ['claude', 'codex'].includes(provider);
    const note = `${name} looks stuck: it shows as working, but nothing has changed in its terminal or transcript for ${Math.round(quiet / 60000)} min${tool ? ' (a command is still running)' : ''}.${nudge ? ' Dispatch pressed Esc and sent "continue" to it.' : ` Check its terminal; Esc then "continue" usually gets it going.`}`;
    if (nudge) nudgeStalled(agent);
    const lead = name === 'boss' ? null : agent.enlistedBy && processes.has(agent.enlistedBy) ? agent.enlistedBy : processes.has('boss') ? 'boss' : null;
    if (lead && lead !== name) void sendMessage(lead, note, 'dispatch').catch(() => {}); else emitMessage({ from: 'dispatch', to: 'you', text: note });
  }
}, 20000));
// A card waiting 3 min (approval, question, sign in) is told to its lead once; stalls are told by the watchdog above.
intervals.push(setInterval(() => { for (const n of taskBoard.dueNotices()) if (processes.has(n.lead)) void sendMessage(n.lead, n.text, 'dispatch').catch(() => {}); }, 20000));
const QUIET_IDLE = 60000, QUIET_ANY = 4 * 60000;
intervals.push(setInterval(() => {
  for (const [name, agent] of processes) {
    const owes = agent.owes; if (!owes || agent.attention || name === 'boss' && owes.to === 'you' && ['claude', 'codex'].includes(agent.command)) continue;
    const silent = Date.now() - (agent.lastOutput || owes.at);
    if (Date.now() - owes.at < QUIET_IDLE || !(agent.atPrompt ? silent > QUIET_IDLE : silent > QUIET_ANY)) continue;
    agent.owes = null; taskBoard.stalled(name);
    const tail = String(agent.output || '').replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, '').replace(/\x1b\][^\x07]*\x07/g, '').split(/\r?\n/).map(l => l.trim()).filter(Boolean).slice(-6).join(' | ').slice(-500);
    const note = `${name} stopped working without reporting back (${agent.atPrompt ? 'idle at its prompt' : `no output for ${Math.round(silent / 60000)} min`}). Last lines in its terminal: ${tail || '(none)'}`;
    const to = owes.to === 'you' || owes.to === 'user' || !processes.has(owes.to) ? null : owes.to;
    if (to) void sendMessage(to, `${note}\nAsk it for a status with dispatch send --to ${name}, or restart it with dispatch restart ${name}.`, 'dispatch').catch(() => {});
    else emitMessage({ from: 'dispatch', to: 'you', text: note });
  }
}, 20000));
const APPROVE_FLAGS ={ claude: ['--dangerously-skip-permissions'], codex: ['--dangerously-bypass-approvals-and-sandbox'], antigravity: ['--dangerously-skip-permissions'], gemini: ['--yolo'], copilot: ['--allow-all'] };
const autoApprove = t => String(t?.extra?.dispatch_approve || '').toLowerCase() === 'auto';
// An agent's CLI is not signed in. The user must sign in once (Providers > Sign in); the boss/lead should not wait for it.
function tellSignIn(name, agent, provider, quit) {
  const label = providersLib.PROVIDERS.find(p => p.id === provider)?.name || provider;
  const what = quit ? `${name} stopped: ${label} is not signed in.` : `${name} is waiting for a ${label} sign-in.`;
  emitMessage({ from: 'dispatch', to: 'you', text: `${what} Open Providers and press Sign in next to ${label} (a browser window opens), then restart ${name}.` });
  notify('attention', { name, reason: 'Sign in' });
  const lead = name === 'boss' ? null : agent.enlistedBy && processes.has(agent.enlistedBy) ? agent.enlistedBy : processes.has('boss') ? 'boss' : null;
  if (lead && lead !== name) void sendMessage(lead, `${what} The user has to sign in to ${label}; do not wait for ${name}. Give its task to an agent on another provider, or wait until the user signs in and run dispatch restart ${name}.`, 'dispatch').catch(() => {});
}
// Opens this tab's project: a given folder, or (first tab at launch) the last one used that no other tab has.
function init(target) {
  if (target) workspace = path.resolve(target);
  else {
    const last = recentWorkspaces().find(w => { try { return fs.statSync(w).isDirectory() && host.free(w); } catch { return false; } });
    // First start of an installed app: no folder yet. The window asks for one instead of quietly using the install folder.
    if (last) workspace = last; else if (app.isPackaged && !process.env.DISPATCH_TEST_HOME) needsFolder = true;
  }
  if (!needsFolder) { rememberWorkspace(); watch(); }
}
ipcMain.handle('workspace', async (_e, target) => { if (!target) { const r = await dialog.showOpenDialog(win, { properties: ['openDirectory'] }); if (r.canceled) return workspace; target = r.filePaths[0]; } if (!fs.statSync(target).isDirectory()) throw new Error('Workspace is not a directory'); if (!host.free(target)) { host.focusFolder(target); return workspace; } switchWorkspace(target); host.changed(); return workspace; });
function switchWorkspace(target) { if (needsFolder || path.resolve(target) !== path.resolve(workspace)) { needsFolder = false; finishOperation(); stopAgents(); if (isMock(workspace) && !isMock(target)) { demo = process.argv.includes('--demo'); mockPrevious = null; } workspace = path.resolve(target); rememberWorkspace(); watch(); } }
// Measure main-process event-loop lag so the renderer loader stays up until the main thread is responsive.
let lastLagTick = performance.now(), lastMainLagAt = lastLagTick;
intervals.push(setInterval(() => {
  const now = performance.now();
  const drift = now - lastLagTick - 100;
  lastLagTick = now;
  if (drift >= 50) lastMainLagAt = now;
}, 100));
ipcMain.handle('app:ready', () => {
  const now = performance.now();
  if (now - lastLagTick - 100 >= 50) lastMainLagAt = now;
  return {
    ok: true,
    workspace,
    needsFolder,
    indexStarted: needsFolder || codeIndexWorkspace === workspace,
    mainQuietMs: Math.round(now - lastMainLagAt),
  };
});
ipcMain.handle('info', () => ({ workspace, needsFolder, demo, mock: isMock(workspace), operations: listOperations(), workspaces: recentWorkspaces() }));
ipcMain.handle('operations:list', () => listOperations());
ipcMain.handle('operations:delete', (_e, id) => { if (!/^[\w-]+$/.test(id)) throw new Error('Invalid operation'); if (operation?.id === id) { stopAgents(); operation = null; } fs.rmSync(path.join(operationsDir(), id + '.json'), { force: true }); void fs.promises.rm(path.join(operationsDir(), id), { recursive: true, force: true, maxRetries: 20, retryDelay: 250 }).catch(() => {}); return listOperations(); });
ipcMain.handle('operations:resume', async (_e, id) => {
  // The page was only loaded again (Ctrl+R): the operation and its agents are running, the page just needs to see them.
  // Restarting them killed whatever they were doing.
  const attached = operation?.id === id && operation.agents.some(a => processes.has(a.name));
  const op = attached ? operation : listOperations().find(o => o.id === id); if (!op) throw new Error('Operation not found');
  if (!attached) { finishOperation(); stopAgents(); }
  let log = null; try { log = await fs.promises.readFile(logPath()); } catch {}
  // Commands to Dispatch itself (dispatch tool restart, spawn, kill …) are logged too, but they are no chat messages.
  const messages = log ? (op.segments || []).flatMap(s => log.subarray(s.start, s.end ?? log.length).toString('utf8').split('\n').map(parseMessage).filter(m => m && m.to !== 'orchestrator')) : [];
  const byId = new Map(messages.map(m => [m.id, m]));
  messages.forEach(noteSent);
  for (const a of op.agents) {
    if (a.name !== 'boss' && a.chatId) for (const m of messages) if (m.from === a.name || m.to === a.name) (m.chats ||= {})[a.name] = 'previous';
    const dir = path.join(operationsDir(), op.id, 'chats', a.name);
    try {
      const files = await fs.promises.readdir(dir);
      for (const file of files) {
        if (a.name !== 'boss' && file !== a.chatId + '.json') continue;
        const chat = JSON.parse(await fs.promises.readFile(path.join(dir, file), 'utf8'));
        for (const item of chat.messages) { const m = byId.get(item.id); if (m) (m.chats ||= {})[a.name] = chat.id; }
      }
    } catch {}
  }
  if (attached) return { operation: op, messages, notes: [], starting: op.agents.filter(a => processes.get(a.name)?.starting).map(a => a.name) };
  if (op.segments?.length && op.segments.at(-1).end == null) op.segments.at(-1).end = logSize();
  op.segments ||= []; op.segments.push({ start: logSize(), end: null });
  operation = op; saveOperation();
  const failed = [];
  for (const a of op.agents) if (!a.stopped || a.name === 'boss') {
    a.stopped = false;
    try { startAgent(a.name, a.template, a.enlistedBy, a); } catch (e) { a.stopped = true; failed.push({ name: a.name, text: `${a.name} could not start: ${e.message}` }); }
    await new Promise(r => setImmediate(r));
  }
  saveOperation();
  return { operation: op, messages, notes: [...failed, ...op.agents.filter(a => !a.stopped && a.provider !== 'claude' && !((a.provider === 'codex' || processes.get(a.name)?.engine === 'codex') && a.sessionId) && !['--conversation', '--session', '--session-id'].some(f => processes.get(a.name)?.args?.includes(f))).map(a => ({ name: a.name, text: `${a.name}: started a fresh ${a.provider} session; prior conversation is shown in chat.` }))] };
});
// Dispatch Mobile: the boss conversation of this operation, newest last.
ipcMain.handle('chat:recent', (_e, limit = 80) => operation ? history(operation).filter(m => (m.from === 'boss' && m.to === 'you') || (['you', 'user'].includes(m.from) && m.to === 'boss')).slice(-Math.max(1, Math.min(500, Number(limit) || 80))) : []);
ipcMain.handle('chats:list', (_e, name) => chats(name).filter(c => name === 'boss' || c.id === operation?.agents.find(a => a.name === name)?.chatId).map(c => ({ ...c, active: c.id === operation?.agents.find(a => a.name === name)?.chatId })));
ipcMain.handle('chats:switch', (_e, name, id) => switchChat(name, id));
const unreal = require('./unreal.cjs');
mcp.setRemoteUrl(id => id === 'unreal' ? unreal.url() : '');
ipcMain.handle('boss-providers:get', () => bossProviders());
ipcMain.handle('boss-providers:set', (_e, data) => {
  const allowed = new Set([...providersLib.PROVIDERS.map(p => p.id), 'local']);
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw new Error('Invalid provider settings');
  const clean = {};
  for (const [id, value] of Object.entries(data)) {
    if (!allowed.has(id) || !value || typeof value !== 'object' || !['unknown', 'free', 'paid'].includes(value.plan || 'unknown') || typeof value.note !== 'string' || value.note.length > 500 || typeof value.enabled !== 'boolean') throw new Error('Invalid provider settings');
    clean[id] = { enabled: value.enabled, plan: value.plan || 'unknown', note: value.note };
  }
  fs.mkdirSync(path.dirname(bossProviderFile()), { recursive: true }); fs.writeFileSync(bossProviderFile(), JSON.stringify(clean, null, 2)); return true;
});
ipcMain.handle('templates:visibility:get', () => { try { const value = JSON.parse(fs.readFileSync(visibilityFile(), 'utf8')); return Array.isArray(value) ? value : null; } catch { return null; } });
ipcMain.handle('templates:visibility:set', (_e, files) => {
  if (!Array.isArray(files) || files.some(file => typeof file !== 'string')) throw new Error('Invalid template selection');
  fs.mkdirSync(path.dirname(visibilityFile()), { recursive: true });
  fs.writeFileSync(visibilityFile(), JSON.stringify([...new Set(files)], null, 2));
  return true;
});
ipcMain.handle('mcp:status', () => Object.fromEntries(Object.entries(mcp.PRESETS).map(([id, preset]) => { if (preset.remote) return [id, id === 'unreal' ? !!unreal.config().engine : true]; if (preset.builtin) return [id, id === 'blender' ? !!require('./blender.cjs').exe() : id === 'comfyui' ? !!tools.comfyConfig().layout : id === 'voicestudio' ? !!tools.toolFile('voicestudio') : true]; try { resolveCommand(preset.command); return [id, true]; } catch { return [id, false]; } })));
// ── Tools (ComfyUI) and their outputs ────────────────────────────
const outputsFile = () => path.join(workspace, '.dispatch', 'outputs.jsonl');
// ── Skills (Claude Code plugins managed by Dispatch) ────────────
const skillsLib = require('./skills.cjs');
const skillStore = () => skillsLib.create({ globalDir: globalDir(), projectDir: path.join(workspace, '.dispatch') });
const skillScope = s => { if (!skillsLib.SCOPES.includes(s)) throw new Error('Unknown skill scope'); return s; };
// Tiny UI preferences (office scene choice), stored in ~/.dispatch/ui.json so the renderer never touches localStorage.
const uiFile = () => path.join(globalDir(), 'ui.json');
const readUi = () => { try { return JSON.parse(fs.readFileSync(uiFile(), 'utf8')); } catch { return {}; } };
const readIndexing = () => normalizeIndexing(readUi().indexing);
const applyIndexingChange = indexing => {
  if (workspace && !needsFolder) startCodeIndex(workspace);
  if (filesLib.isWatching(host.id)) filesLib.watch(workspace, batch => notify('files-changed', batch), host.id, indexing);
};
// Diagrams in the chat: an agent draws one as a self-contained HTML/SVG file and the chat shows it in a frame.
// Kept rare on purpose: a picture only where it teaches more than a paragraph.
const diagramHelp = () => {
  const skill = path.join(globalDir(), 'skills', 'skills', 'diagram-design', 'SKILL.md');
  const has = fs.existsSync(skill);
  return `\nDiagrams: only when a picture teaches more than a few sentences would (how parts connect, a flow or sequence, states, a small chart). Most replies need none; never draw one for lists, short answers or status reports, and at most one per reply. Draw it for the chat, small: a self-contained .html with one inline SVG, viewBox about 640 wide and 160-300 high, 3-6 nodes, short labels, no title, eyebrow, subtitle or legend (your message says what it shows), no dashed or dotted lines, no background rect (the chat puts it on the message background; fill nodes with var(--color-paper), ink var(--color-ink), one accent). Save it in your outputs folder and show it on its own line as ![short title](<full path>.html). Only a genuinely big diagram (a whole system) may be drawn full size; the chat then shows it small with an "Open full size" link.${has ? ` For layout per diagram type, follow the diagram-design skill (use it if you have it, else read ${skill}) with its dark template tokens, but the chat rules above win over its page layout; skip its first-run style question: the user chose the default style.` : ''}`;
};
// Browser for agents: agent-browser (vercel-labs, Apache-2.0) ships next to dispatch.exe in resources/bin,
// which is already on every agent's PATH. Each agent gets its own session (AGENT_BROWSER_SESSION = its name).
const agentBrowser = () => path.join(path.dirname(bin()), process.platform === 'win32' ? 'agent-browser.exe' : 'agent-browser');
const browserSession = name => String(name).replace(/[^\p{L}\p{N}_-]/gu, '-');
let browserLogo;
// Per-agent config that registers the Dispatch overlay (glow, Dispatch cursor, name pill) as an init script.
// The agent's provider icon as inline SVG (inline markup is not blocked by a page's Content-Security-Policy).
function providerSvg(provider) {
  const file = [path.join(__dirname, '..', 'dist', 'providers', `${provider}.svg`), path.join(__dirname, '..', 'public', 'providers', `${provider}.svg`)].find(f => /^[a-z0-9-]+$/.test(String(provider)) && fs.existsSync(f));
  if (!file) return '';
  return fs.readFileSync(file, 'utf8').replace(/<title>[\s\S]*?<\/title>/, '').replace(/\s(width|height|style)="[^"]*"/g, '');
}
// The provider's colour logo (lobehub icons) for the browser extension's popup, where it stands for the agent.
const PROVIDER_COLOR_ICON = { claude: 'claudecode', codex: 'codex', antigravity: 'antigravity', gemini: 'geminicli', qoder: 'qoder' };
function providerColorSvg(provider) {
  const name = PROVIDER_COLOR_ICON[provider]; if (!name) return '';
  try { return fs.readFileSync(require.resolve(`@lobehub/icons-static-svg/icons/${name}-color.svg`), 'utf8').replace(/<title>[\s\S]*?<\/title>/, '').replace(/\s(width|height|style)="[^"]*"/g, ''); } catch { return ''; }
}
// Antigravity ends every shell command by killing what it started, so the browser daemon agent-browser spawns
// on demand died after each step (new session, closed window). For those agents Dispatch starts the daemon
// itself, outside the agent's process tree; the agent's commands find it by session name and reuse it.
// Only `debug` must match for reuse (agent-browser cli/src/connection.rs, daemon_config_compatible).
const BROWSER_DAEMON_CONFIG = '{"action_policy":null,"confirm_actions":null,"debug":false,"default_timeout":null,"idle_timeout":null,"no_auto_dialog":false}';
const browserDaemons = new Map();
function ensureBrowserDaemon(name) {
  if (!fs.existsSync(agentBrowser())) return;
  const session = browserSession(name), dir = path.join(os.homedir(), '.agent-browser'), file = ext => path.join(dir, `${session}.${ext}`);
  try { const pid = Number(fs.readFileSync(file('pid'), 'utf8')); if (pid) { process.kill(pid, 0); return; } } catch {}
  try {
    fs.mkdirSync(dir, { recursive: true });
    for (const ext of ['pid', 'port', 'stream', 'target', 'engine', 'version', 'config']) fs.rmSync(file(ext), { force: true });
    const child = spawn(agentBrowser(), [], { detached: true, stdio: 'ignore', windowsHide: true, env: { ...process.env, AGENT_BROWSER_DAEMON: '1', AGENT_BROWSER_SESSION: session, AGENT_BROWSER_IDLE_TIMEOUT_MS: '0' } });
    child.on('error', () => browserDaemons.delete(session)); child.unref();
    browserDaemons.set(session, child);
    fs.writeFileSync(file('config'), BROWSER_DAEMON_CONFIG);
  } catch {}
}
// Dispatch's own Chrome: the user's installed Chrome started normally (no automation flags, so Google and other
// sites let the user sign in) with a profile of its own that keeps those sign-ins. Every agent's agent-browser
// connects to it over CDP, each pinned to its own tab. Started on demand by dispatch browser start.
const DISPATCH_CHROME_PORT = 9555;
function chromeExe() {
  const env = process.env, mac = process.platform === 'darwin';
  const found = (mac ? ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', path.join(os.homedir(), 'Applications/Google Chrome.app/Contents/MacOS/Google Chrome')]
    : process.platform === 'win32' ? [env.ProgramFiles, env['ProgramFiles(x86)'], env.LOCALAPPDATA].filter(Boolean).map(d => path.join(d, 'Google', 'Chrome', 'Application', 'chrome.exe'))
    : ['/usr/bin/google-chrome', '/usr/bin/google-chrome-stable', '/usr/bin/chromium']).find(f => fs.existsSync(f));
  return found || '';
}
const chromeUp = () => new Promise(resolve => { const r = require('http').get({ host: '127.0.0.1', port: DISPATCH_CHROME_PORT, path: '/json/version', timeout: 800 }, res => { res.resume(); resolve(res.statusCode === 200); }); r.on('error', () => resolve(false)); r.on('timeout', () => { r.destroy(); resolve(false); }); });
async function ensureDispatchChrome() {
  if (await chromeUp()) return 'Dispatch Chrome is running.';
  const exe = chromeExe(); if (!exe) throw new Error('Google Chrome is not installed; agent-browser will use its own browser.');
  const profile = path.join(globalDir(), 'browser', 'chrome-profile'); fs.mkdirSync(profile, { recursive: true });
  spawn(exe, [`--user-data-dir=${profile}`, `--remote-debugging-port=${DISPATCH_CHROME_PORT}`, '--no-first-run', '--no-default-browser-check', 'about:blank'], { detached: true, stdio: 'ignore' }).unref();
  for (let i = 0; i < 40; i++) { await new Promise(r => setTimeout(r, 250)); if (await chromeUp()) return 'Dispatch Chrome started. Sites the user signed in to there stay signed in.'; }
  throw new Error('Dispatch Chrome did not start.');
}
// The relay (browser-relay.cjs) is every agent's CDP endpoint: the user's own browser when the Dispatch extension
// is connected there, else Dispatch's own Chrome above.
browserRelay.start({ ensureChrome: ensureDispatchChrome, chromePort: DISPATCH_CHROME_PORT });
// agent-browser keeps each agent's pinned tab in ~/.agent-browser/<session>.target. When the relay switches between
// Dispatch Chrome and the user's browser, those tabs live in the other browser: forget them so agents open new ones
// instead of failing with tab_gone.
let relayMode = browserRelay.status().mode;
browserRelay.onChange(s => {
  if (s.mode === relayMode) return; relayMode = s.mode;
  const dir = path.join(os.homedir(), '.agent-browser');
  try { for (const f of fs.readdirSync(dir)) if (f.endsWith('.target')) fs.rmSync(path.join(dir, f), { force: true }); } catch {}
});
async function browserStart() {
  const s = browserRelay.status();
  if (s.mode === 'extension') return `The user's ${s.browser} is connected through the Dispatch extension (with their sign-ins). Your tabs open in a separate Dispatch window there.${s.paused ? ' The user has paused agents in the browser: commands wait until they resume.' : ''}`;
  return ensureDispatchChrome();
}
function stopBrowserDaemons() { for (const child of browserDaemons.values()) try { child.kill(); } catch {} browserDaemons.clear(); }
function browserEnv(name, provider) {
  if (!fs.existsSync(agentBrowser())) return {};
  try {
    const session = browserSession(name), dir = path.join(globalDir(), 'agent-browser');
    fs.mkdirSync(dir, { recursive: true });
    if (browserLogo === undefined) {
      const src = [path.join(__dirname, '..', 'dist', 'logo-dispatch.png'), path.join(__dirname, '..', 'public', 'logo-dispatch.png')].find(f => fs.existsSync(f));
      const img = src ? nativeImage.createFromPath(src) : null;
      browserLogo = img && !img.isEmpty() ? img.resize({ width: 32, quality: 'best' }).toDataURL() : '';
    }
    const script = fs.readFileSync(path.join(__dirname, 'browser-overlay.js'), 'utf8')
      .replaceAll('__AGENT__', () => JSON.stringify(session)).replaceAll('__LOGO__', () => JSON.stringify(browserLogo)).replaceAll('__ICON__', () => JSON.stringify(providerSvg(provider)));
    const js = path.join(dir, `${session}.js`), cfg = path.join(dir, `${session}.json`);
    fs.writeFileSync(js, script);
    fs.writeFileSync(cfg, JSON.stringify({ initScripts: [js] }));
    browserRelay.setAgent(session, { provider: provider || '', icon: providerColorSvg(provider) || providerSvg(provider) });
    const relayed = chromeExe() || browserRelay.status().mode === 'extension';
    return { AGENT_BROWSER_SESSION: session, AGENT_BROWSER_CONFIG: cfg, ...(relayed ? { AGENT_BROWSER_CDP: browserRelay.endpoint(session), AGENT_BROWSER_PIN_TAB: '1' } : {}) };
  } catch { return { AGENT_BROWSER_SESSION: browserSession(name) }; }
}
// One line only: the browser is a tool agents know about, used when the user (or a lead) asks for it.
const browserHelp = () => fs.existsSync(agentBrowser()) ? '\nBrowser tool: agent-browser (CLI) drives the user\'s own browser through the Dispatch extension (or else Dispatch\'s own Chrome), where the user\'s sign-ins stay (click, fill forms, signed-in sites). Use it only when the user or your lead asks for a browser; for search and reading use your web tools. Run dispatch browser start first, and agent-browser skills get core once before the first use. If a site needs a sign-in, ask the user to sign in there once. Save tokens: read pages with agent-browser snapshot -i (text with refs to click) and get text; take a screenshot only when the text is not enough (a canvas, a chart, a layout to check, or you are stuck).' : '';
// How freely the boss hands work to sub-agents (Settings > Boss and sub-agents); read when the boss starts.
const BOSS_DELEGATION = {
  balanced: 'How much to delegate: do small and quick work yourself (a question, a lookup, a one-file edit, a short fix, a check, a status report). Spawning an agent costs a cold start, so enlist agents only when it pays: the work has several independent parts that can run in parallel, it is long, it needs a tool you do not have (media, Blender, Unreal), or the user asks for it. If a big job could go either way, you may ask the user once whether they want a team.',
  solo: 'Work alone: this user wants to talk only to you. Do the work yourself and do not spawn agents, unless the user asks for one in this chat. If a job would clearly go much faster with a team, say so in one line and let the user decide.',
  team: 'Delegate freely: split the mission into tasks and keep agents busy in parallel. Still do trivial one-step things (a question, a quick check) yourself.',
};
const bossDelegation = () => BOSS_DELEGATION[readUi().bossDelegation] || BOSS_DELEGATION.balanced;
ipcMain.handle('ui:get', () => ({ ...readUi(), material: host.material ? host.material() : false }));
// ── Voice typing: local whisper.cpp, an in-chat mic and a global shortcut with a small overlay (FoneCue style) ──
const whisper = require('./whisper.cjs');
const voiceKeys = require('./voice-key.cjs');
const voiceLang = () => readUi().voiceLang || 'tr';
const voiceKey = () => voiceKeys.of(readUi());
ipcMain.handle('voice:status', () => ({ ...whisper.status(), lang: voiceLang(), mic: readUi().voiceMic || '', shortcut: voiceKey(), shortcutOk: host.voiceKeyOk() }));
ipcMain.handle('voice:warm', () => whisper.ensure(voiceLang()).then(() => true));
ipcMain.handle('voice:transcribe', (_e, wav) => whisper.transcribe(Buffer.from(wav), voiceLang()));
ipcMain.handle('ui:set', (_e, patch) => {
  const next = { ...readUi() };
  if (patch && ['studio', 'pixel', 'office', 'music'].includes(patch.scene)) next.scene = patch.scene;
  if (patch && typeof patch.hintSeen === 'boolean') next.hintSeen = patch.hintSeen;
  if (patch && typeof patch.ideOpen === 'boolean') next.ideOpen = patch.ideOpen;
  // The office / music scene above the chat: closed stays closed on the next start, and it keeps its height.
  if (patch && typeof patch.officeOpen === 'boolean') next.officeOpen = patch.officeOpen;
  if (patch && Number.isFinite(patch.officeHeight)) next.officeHeight = Math.max(160, Math.min(1600, Math.round(patch.officeHeight)));
  // Home > live usage switch. Off by default: nothing reads limits (or the Claude sign-in) until the user turns it on.
  if (patch && typeof patch.usageTracking === 'boolean') next.usageTracking = patch.usageTracking;
  // Settings > Notify when the boss finishes (on unless turned off).
  if (patch && typeof patch.notifyBossDone === 'boolean') next.notifyBossDone = patch.notifyBossDone;
  if (patch && ['tr', 'en', 'auto'].includes(patch.voiceLang)) { if (next.voiceLang !== patch.voiceLang) whisper.stop(); next.voiceLang = patch.voiceLang; }
  if (patch && typeof patch.voiceMic === 'string' && patch.voiceMic.length <= 300) next.voiceMic = patch.voiceMic;
  if (patch && voiceKeys.valid(patch.voiceShortcut)) { next.voiceShortcut = patch.voiceShortcut; setImmediate(host.registerVoiceKey); }
  // Terminal (Settings > Terminal): which shell the side panel opens, and where.
  if (patch && typeof patch.terminalShell === 'string' && /^[\w-]{1,20}$/.test(patch.terminalShell)) next.terminalShell = patch.terminalShell;
  for (const k of ['terminalPath', 'terminalArgs', 'terminalCwd']) if (patch && typeof patch[k] === 'string' && patch[k].length <= 1000) next[k] = patch[k].trim();
  // Settings > Appearance: menu icon set and how the Files panel behaves.
  if (patch && ['mono', 'color', 'art'].includes(patch.navIcons)) next.navIcons = patch.navIcons;
  // Settings > Appearance > Theme: id plus the user's color overrides (hex only). The window material follows the theme.
  if (patch && ['courier', 'dark', 'light', 'frosted'].includes(patch.theme)) { next.theme = patch.theme; next.themeMigrated = true; setImmediate(() => host.setTheme && host.setTheme(patch.theme)); }
  if (patch && patch.themeColors && typeof patch.themeColors === 'object') {
    const clean = {};
    for (const [t, own] of Object.entries(patch.themeColors)) if (['courier', 'dark', 'light', 'frosted'].includes(t) && own && typeof own === 'object') {
      clean[t] = {}; for (const k of ['accent', 'background', 'surface', 'text']) if (typeof own[k] === 'string' && /^#[0-9a-fA-F]{6}$/.test(own[k])) clean[t][k] = own[k];
    }
    next.themeColors = clean;
  }
  for (const k of ['ideEditorOnFile', 'ideTreeToggle']) if (patch && typeof patch[k] === 'boolean') next[k] = patch[k];
  if (patch && ['balanced', 'solo', 'team'].includes(patch.bossDelegation)) next.bossDelegation = patch.bossDelegation;
  if (patch && Number.isFinite(patch.ideWidth)) next.ideWidth = Math.max(420, Math.min(3000, Math.round(patch.ideWidth)));
  // Rail tool folders: one layout for every tab, kept across restarts and updates (was per-tab localStorage).
  if (patch && patch.railFolders && typeof patch.railFolders === 'object' && Array.isArray(patch.railFolders.order) && Array.isArray(patch.railFolders.folders)) {
    const str = (v, n) => typeof v === 'string' ? v.slice(0, n) : '';
    next.railFolders = {
      order: patch.railFolders.order.slice(0, 200).map(x => str(x, 200)).filter(Boolean),
      folders: patch.railFolders.folders.slice(0, 50).filter(f => f && typeof f === 'object').map(f => ({ id: str(f.id, 20), name: str(f.name, 24) || 'Folder', open: !!f.open, items: Array.isArray(f.items) ? f.items.slice(0, 100).map(x => str(x, 200)).filter(Boolean) : [] })).filter(f => f.id),
    };
  }
  let indexingChanged = false;
  if (patch && patch.indexing && typeof patch.indexing === 'object') { next.indexing = normalizeIndexing(patch.indexing); indexingChanged = true; }
  fs.mkdirSync(globalDir(), { recursive: true }); fs.writeFileSync(uiFile(), JSON.stringify(next, null, 2));
  if (indexingChanged) applyIndexingChange(next.indexing);
  return next;
});
ipcMain.handle('indexing:get', async () => {
  const indexing = readIndexing();
  const skipped = workspace && !needsFolder ? await explainSkipped(workspace, indexing) : [];
  return { ...indexing, skipped };
});
ipcMain.handle('indexing:set', async (_e, patch) => {
  const next = readUi();
  const indexing = normalizeIndexing(patch);
  next.indexing = indexing;
  fs.mkdirSync(globalDir(), { recursive: true }); fs.writeFileSync(uiFile(), JSON.stringify(next, null, 2));
  applyIndexingChange(indexing);
  const skipped = workspace && !needsFolder ? await explainSkipped(workspace, indexing) : [];
  return { ...indexing, skipped };
});
ipcMain.handle('skills:list',() => ({ skills: skillStore().list(), settings: skillStore().settings(), roots: skillStore().roots }));
ipcMain.handle('skills:settings', (_e, patch) => skillStore().saveSettings({ claudeAgents: !!patch?.claudeAgents }));
// Skill board: the user's groups and which skill sits in which, kept with the other skill settings.
ipcMain.handle('skills:board', () => skillStore().settings().board || null);
ipcMain.handle('skills:board-save', (_e, board) => { const groups = Array.isArray(board?.groups) ? board.groups.slice(0, 60).map(g => ({ id: String(g.id), name: String(g.name).slice(0, 60), x: Number(g.x) || 0, y: Number(g.y) || 0 })) : []; const assign = Object.fromEntries(Object.entries(board?.assign || {}).slice(0, 5000).map(([k, v]) => [String(k), String(v)])); skillStore().saveSettings({ board: { groups, assign } }); return true; });
// One store per preview, so the downloaded files stay until install or discard.
let skillPreviewStore = null;
ipcMain.handle('skills:preview', async (_e, input) => { skillPreviewStore = skillStore(); return skillPreviewStore.preview(String(input || '')); });
ipcMain.handle('skills:choose-folder', async () => { const r = await dialog.showOpenDialog(win, { properties: ['openDirectory'], title: 'Folder with SKILL.md' }); if (r.canceled || !r.filePaths[0]) return null; skillPreviewStore = skillStore(); return skillPreviewStore.preview(r.filePaths[0]); });
ipcMain.handle('skills:install', (_e, id, names, scope) => { if (!skillPreviewStore) throw new Error('Look the link up first.'); return skillPreviewStore.install(String(id), (names || []).map(String), skillScope(scope)); });
ipcMain.handle('skills:discard', (_e, id) => { skillPreviewStore?.discard(String(id)); return true; });
ipcMain.handle('skills:update', (_e, name, scope) => skillStore().update(String(name), skillScope(scope)));
ipcMain.handle('skills:enabled', (_e, name, scope, on) => skillStore().setEnabled(String(name), skillScope(scope), !!on));
ipcMain.handle('skills:remove', (_e, name, scope) => skillStore().remove(String(name), skillScope(scope)));
ipcMain.handle('skills:reveal', (_e, name, scope) => { const s = skillStore().list().find(x => x.name === name && x.scope === scope); if (s) shell.showItemInFolder(s.file); else { const d = skillStore().roots[skillScope(scope)]; fs.mkdirSync(d, { recursive: true }); void shell.openPath(d); } return true; });
// Skills Claude Code loads by itself (~/.claude/skills, <workspace>/.claude/skills, plugins). Delete goes to the Recycle Bin.
const userHome = () => process.env.DISPATCH_TEST_HOME || os.homedir();
const accountStore = () => accountsLib.create(globalDir(), { userHome: userHome() });
const accountFor = (provider, accountId) => {
  if (!accountsLib.PROVIDERS.includes(provider)) return null;
  const st = accountStore();
  return (accountId && st.get(provider, accountId)) || st.active(provider);
};
const agentSkills = () => skillsLib.claudeSkills({ claudeHome: accountFor('claude')?.dir || path.join(userHome(), '.claude'), codexHome: accountFor('codex')?.dir || (process.env.DISPATCH_TEST_HOME ? path.join(userHome(), '.codex') : (process.env.CODEX_HOME || path.join(userHome(), '.codex'))), agentsHome: path.join(userHome(), '.agents'), workspace });
const claudeSkill = id => { const s = agentSkills().find(x => x.id === id); if (!s) throw new Error('Skill not found'); return s; };
ipcMain.handle('skills:claude', () => agentSkills());
ipcMain.handle('skills:claude-read', (_e, id) => fs.readFileSync(claudeSkill(String(id)).file, 'utf8'));
ipcMain.handle('skills:claude-reveal', (_e, id) => { shell.showItemInFolder(claudeSkill(String(id)).file); return true; });
ipcMain.handle('skills:claude-remove', async (_e, id) => { const s = claudeSkill(String(id)); if (!s.removable) throw new Error('Plugin skills are managed with /plugin in Claude Code.'); await shell.trashItem(s.dir); return true; });
ipcMain.handle('skills:read', (_e, name, scope) => { const s = skillStore().list().find(x => x.name === name && x.scope === scope); return s ? fs.readFileSync(s.file, 'utf8') : ''; });

// ── Schedules (boss and team leads only) ────────────────────────
const schedulesLib = require('./schedules.cjs');
const SCHEDULE_HELP = 'Schedules: for recurring or later work, run dispatch schedule add --title "<short name>" --why "<one line for the user>" --task "<the message to send>" [--to <agent>] --every <30m|2h|1d|1w> [--at HH:MM], or --at "YYYY-MM-DD HH:MM" for a single run. Dispatch sends the task to that agent on time. Manage them with dispatch schedule list|pause|resume|remove <id> (the boss also approves team leads\' schedules with dispatch schedule approve <id>). Only create one when the user asks for repeated or timed work; keep the task self-contained, since the agent may start fresh.';
const scheduleStore = () => schedulesLib.create({ dir: path.join(workspace, '.dispatch') });
function replySchedule(id, text) { const dir = path.join(workspace, '.dispatch', 'replies'); fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(path.join(dir, `${id}.txt`), text); }
function handleSchedule(msg) {
  let req = {}; try { req = JSON.parse(msg.text); } catch {}
  try {
    const store = scheduleStore();
    const acc = schedulesLib.access(msg.from, operation?.agents || []);
    if (!acc) throw new Error('Only the boss and team leads can use schedules.');
    const mine = s => acc.role !== 'lead' || acc.team.has(s.by) || acc.team.has(s.to);
    const own = id => { const s = store.find(String(id || '')); if (!mine(s)) throw new Error(`No schedule ${id}.`); return s; };
    let out;
    if (req.action === 'list') {
      const rows = store.list().filter(mine);
      out = rows.length ? rows.map(s => `${s.id}\t${s.status}\t${s.when}\tnext ${s.next ? new Date(s.next).toLocaleString() : '-'}\tto ${s.to}\t${s.title}: ${s.why}${s.lastNote ? `\tlast: ${s.lastNote}` : ''}`).join('\n') : 'No schedules.';
    } else if (req.action === 'add') {
      const to = String(req.to || msg.from);
      if (!/^[a-zA-Z0-9_-]+$/.test(to)) throw new Error('Invalid --to agent name.');
      if (acc.role === 'lead' && !acc.team.has(to)) throw new Error('A team lead can only schedule work for itself or its own team.');
      const s = store.add(req, { by: msg.from, approved: acc.role !== 'lead' });
      out = `Saved schedule ${s.id}: ${s.title}, ${s.when}, to ${s.to}. ${s.status === 'pending' ? 'It waits for the boss to approve it.' : `Next run ${new Date(s.next).toLocaleString()}.`}`;
      if (s.status === 'pending' && processes.has('boss')) void sendMessage('boss', `${msg.from} wants a schedule: "${s.title}" (${s.when}, to ${s.to}). Why: ${s.why}. Task: ${s.task}. Approve with dispatch schedule approve ${s.id}, or remove it with dispatch schedule remove ${s.id}.`, 'dispatch').catch(() => {});
    } else if (req.action === 'approve') {
      if (acc.role === 'lead') throw new Error('Only the boss can approve schedules.');
      const s = own(req.id); if (s.status !== 'pending') throw new Error(`Schedule ${s.id} is ${s.status}, not waiting for approval.`);
      out = `Approved ${s.id}. Next run ${new Date(store.setStatus(s.id, 'active').next).toLocaleString()}.`;
    } else if (req.action === 'pause' || req.action === 'resume') {
      const s = own(req.id);
      if (s.status === 'pending') throw new Error(`Schedule ${s.id} still waits for approval.`);
      store.setStatus(s.id, req.action === 'pause' ? 'paused' : 'active'); out = `${req.action === 'pause' ? 'Paused' : 'Resumed'} ${s.id}.`;
    } else if (req.action === 'remove') { const s = own(req.id); store.remove(s.id); out = `Removed ${s.id}.`; }
    else throw new Error('Unknown schedule command.');
    replySchedule(msg.id, out); notify('schedules', store.list());
  } catch (e) { replySchedule(msg.id, `ERROR: ${e.message}`); }
}
// Every 30 s: send due tasks. A stopped target is restarted; a target outside the current operation goes to the boss.
function runSchedules() {
  // No operation open (e.g. right after launch): keep due runs waiting instead of dropping them.
  if (!operation || !operation.agents.length) return;
  let due; try { due = scheduleStore().due(); } catch { return; }
  for (const s of due) {
    let to = s.to, note;
    const saved = operation?.agents.find(a => a.name === to);
    if (!saved && operation?.agents.some(a => a.name === 'boss')) { note = `${to} was not in the operation, sent to boss`; to = 'boss'; }
    const target = operation?.agents.find(a => a.name === to);
    if (!target) { scheduleStore().note(s.id, `Skipped ${new Date().toLocaleString()}: no operation was open`); continue; }
    try { if (!processes.has(to)) agentAction(to, 'restart'); } catch {}
    void sendMessage(to, `[Schedule ${s.id} · ${s.title}${note ? ` · ${note}` : ''}] ${s.task}`, 'scheduler').then(() => scheduleStore().note(s.id, `Sent to ${to}`)).catch(e => scheduleStore().note(s.id, `Failed: ${e.message}`)).finally(() => notify('schedules', scheduleStore().list()));
  }
  if (due.length) notify('schedules', scheduleStore().list());
}
intervals.push(setInterval(runSchedules, 30000));
ipcMain.handle('schedules:list', () => scheduleStore().list());
ipcMain.handle('schedules:status', (_e, id, status) => { if (!['active', 'paused'].includes(status)) throw new Error('Unknown status'); scheduleStore().setStatus(String(id), status); return scheduleStore().list(); });
// The user makes and edits automations from the app too; theirs need no approval.
ipcMain.handle('schedules:add', (_e, input) => { scheduleStore().add(input || {}, { by: 'you', approved: true }); notify('schedules', scheduleStore().list()); return scheduleStore().list(); });
ipcMain.handle('schedules:edit', (_e, id, input) => { scheduleStore().edit(String(id), input || {}); notify('schedules', scheduleStore().list()); return scheduleStore().list(); });
ipcMain.handle('schedules:remove', (_e, id) => { scheduleStore().remove(String(id)); return scheduleStore().list(); });
ipcMain.handle('schedules:run-now', (_e, id) => {
  if (!operation || !operation.agents.length) throw new Error('Open a chat with your team first; schedules run inside the open operation.');
  scheduleStore().runNow(String(id)); runSchedules(); return scheduleStore().list();
});

// ── Telegram (talk to the boss from the phone) ──────────────────
const telegram = host.telegram;
// A message from the phone for this project (main.cjs picked this tab by @name, a reply, or the default).
async function telegramIn(text, files = []) {
  const owner = tgOwner();
  if (!operation || !operation.agents.some(a => a.name === owner)) throw new Error(`No team is open in ${path.basename(workspace)}. Start a chat with the boss in Dispatch first.`);
  if (!processes.has(owner)) agentAction(owner, 'restart');
  tgWaiting = Date.now();
  // The owner is waiting on its own question: the message from the phone is the answer (a number picks an option).
  const asking = processes.get(owner)?.question;
  if (asking && !files.length && String(text).trim()) {
    if (asking.kind === 'plugin') {
      const t = String(text).trim().toLowerCase();
      if (/^(?:accept|yes|ok)$/.test(t)) { await answerQuestion(owner, { action: 'accept' }, 'Telegram'); return; }
      if (/^(?:decline|cancel|no)$/.test(t)) { await answerQuestion(owner, { action: 'decline' }, 'Telegram'); return; }
      await telegram.send(`[${path.basename(workspace)}] ${owner} is waiting on a plugin form; tap Accept/Decline, reply "accept" / "decline", or answer it in Dispatch.`).catch(() => {});
      return;
    }
    if (asking.questions.length > 1) { await telegram.send(`[${path.basename(workspace)}] ${owner} asked several questions at once; answer them in Dispatch.`).catch(() => {}); return; }
    await answerQuestion(owner, [replyAsAnswer(asking.questions[0], text)], 'Telegram'); return;
  }
  const saved = [];
  for (const f of files) { try { saved.push(await telegram.download(f, path.join(workspace, '.dispatch', 'telegram'))); } catch (e) { saved.push(`(not received: ${e.message})`); } }
  const body = [text, saved.length ? `Files from the user (open them with your tools): ${saved.join(', ')}` : ''].filter(Boolean).join('\n');
  await sendMessage(owner, `[via Telegram, keep the answer short and plain text] ${body}`, 'you');
}
let tgWaiting = 0;
// The boss learns the Telegram commands (dispatch telegram owner ...) in its start prompt, but only if Telegram was
// already connected then. Connected later, it never knew it could hand Telegram over itself: tell it now, once.
let tgToldBoss = false;
// A message of its own would start a turn the user never asked for, so it rides along with the boss's next message.
function onTelegramChange() { const on = telegram.connected(); if (on && !tgToldBoss && processes.has('boss')) { tgToldBoss = true; quietNotes.set('boss', `Telegram is connected now.${telegramHelp('boss')}`); } if (!on) { tgToldBoss = false; quietNotes.delete('boss'); } }
// Who answers Telegram in this operation: the boss unless the boss or the user handed it to another agent.
function tgOwner() { const o = operation?.telegramOwner; return o && operation.agents.some(a => a.name === o) ? o : 'boss'; }
function setTgOwner(name) {
  if (!operation || !operation.agents.some(a => a.name === name)) throw new Error(`No agent ${name} in this operation.`);
  const before = tgOwner(); operation.telegramOwner = name === 'boss' ? undefined : name; saveOperation(); notify('telegram-owner', tgOwner());
  if (before !== name) {
    // Told with its next message (the first Telegram message, usually), not now: a message now made it start working by itself.
    quietNotes.delete(before);
    quietNotes.set(name, `You now answer the user's Telegram messages.${telegramHelp(name)}`);
    if (telegram.connected()) void telegram.send(`[${path.basename(workspace)}] Telegram is now answered by ${name}.`).catch(() => {});
  }
  return tgOwner();
}
// The owner's replies and Dispatch's own notices (limit, sign-in, an agent gone quiet) go back to Telegram only while
// a Telegram conversation with this project is going (30 min). Before, every newly opened project tab sent its
// start-up notices to the phone although the user never talked to it from there; they still show in Dispatch.
// Would tgForward send this one to the phone? Asked before the message is saved, so it is saved with via: 'telegram'
// and the chat shows a Telegram mark on it.
function tgWillForward(msg) { const owner = tgOwner(); return telegram.connected() && Date.now() - tgWaiting < 30 * 60e3 && (msg.from === owner || msg.from === 'dispatch'); }
function tgForward(msg) {
  if (!tgWillForward(msg)) return;
  const owner = tgOwner();
  const where = `[${path.basename(workspace)}${owner !== 'boss' ? ` · ${owner}` : ''}]`;
  void telegram.send(msg.from === owner ? `${where} ${msg.text}` : `${where} Dispatch: ${msg.text}`).catch(() => {});
}
function telegramHelp(name = 'boss') {
  if (!telegram.connected()) return '';
  const owner = tgOwner();
  return `\nTelegram: the user is on their phone; ${owner === name ? 'you answer it' : `${owner} answers it now`}. Messages starting with [via Telegram] come from there (files they send are listed with their paths); your reply goes back automatically. Answer those like a chat message on a phone: a few short lines of plain text, no headings, tables or long lists. Send a file with dispatch telegram send --text "<message>" --file <path>; bot profile: dispatch telegram profile [--photo <jpg|png>] [--name "<name>"] [--description "<text>"] [--about "<short text>"].${name === 'boss' ? ' Hand Telegram to another agent with dispatch telegram owner <agent>, back with dispatch telegram owner boss.' : ''}`;
}
// dispatch tool list|start|stop|restart|log: the boss runs the user's custom tools (Tools page) when one hangs or errors.
async function handleTool(msg) {
  let req = {}; try { req = JSON.parse(msg.text); } catch {}
  const ct = host.customTools;
  try {
    if (!ct) throw new Error('Custom tools are not available here.');
    if (!['boss', 'user', 'you'].includes(msg.from)) throw new Error('Only the boss manages tools; tell the boss what is wrong.');
    const items = ct.list(), want = String(req.id || '').toLowerCase();
    if (req.action === 'list') return replySchedule(msg.id, items.length ? items.map(t => `${t.id}: ${t.name} - ${!t.command ? 'note only' : t.running ? `running since ${t.startedAt}` : t.exitCode != null ? `stopped (exit code ${t.exitCode})` : 'stopped'}`).join('\n') : 'No custom tools.');
    const t = items.find(x => x.id === want) || items.find(x => x.name.toLowerCase() === want);
    if (!t) throw new Error(`No tool "${req.id}". Run dispatch tool list.`);
    let out;
    if (req.action === 'log') out = ct.tail(t.id, Number(req.lines) || 40) || '(empty log)';
    else if (req.action === 'stop') { ct.stop(t.id); out = `${t.name} stopped.`; }
    else if (req.action === 'start') { ct.start(t.id); out = `${t.name} started. Check it with dispatch tool log ${t.id}.`; }
    else if (req.action === 'restart') { ct.stop(t.id, { remember: false }); await new Promise(r => setTimeout(r, 1500)); ct.start(t.id); out = `${t.name} restarted. Check it with dispatch tool log ${t.id}.`; }
    else throw new Error('usage: dispatch tool list | start|stop|restart|log <id>');
    replySchedule(msg.id, out);
  } catch (e) { replySchedule(msg.id, `ERROR: ${e.message}`); }
}
async function handleTelegram(msg) {
  let req = {}; try { req = JSON.parse(msg.text); } catch {}
  try {
    const boss = ['boss', 'user', 'you'].includes(msg.from), owner = msg.from === tgOwner();
    let out = 'Sent to Telegram.';
    if (req.action === 'owner') {
      if (!boss) throw new Error('Only the boss can hand Telegram to another agent.');
      out = `Telegram is now answered by ${setTgOwner(String(req.agent || 'boss'))}.`;
    } else if (req.action === 'profile') {
      if (!boss && !owner) throw new Error('Only the boss or the Telegram owner can change the bot.');
      const photo = req.photo ? path.resolve(workspace, String(req.photo)) : '';
      if (photo && !fs.existsSync(photo)) throw new Error(`No file ${photo}.`);
      out = await telegram.setProfile({ photo, name: req.name, description: req.description, about: req.about });
    } else {
      if (!boss && !owner) throw new Error('Only the boss or the Telegram owner can send to Telegram.');
      if (req.file) { const f = path.resolve(workspace, String(req.file)); if (!fs.existsSync(f)) throw new Error(`No file ${f}.`); await telegram.sendFile(f, req.text || ''); }
      else await telegram.send(req.text);
    }
    replySchedule(msg.id, out);
  } catch (e) { replySchedule(msg.id, `ERROR: ${e.message}`); }
}
ipcMain.handle('telegram:owner', () => tgOwner());
ipcMain.handle('telegram:set-owner', (_e, name) => setTgOwner(String(name)));

// ── .dispatch packs (share a trained workspace or an agent) ─────
const packLib = require('./pack.cjs');
const packs = new Map();
const packArgs = { get workspace() { return workspace; }, get globalDir() { return globalDir(); }, get claudeHome() { return accountFor('claude')?.dir || path.join(userHome(), '.claude'); } };
function openPackFile(file) {
  const stat = fs.statSync(file);
  if (stat.size > 300 * 1024 * 1024) throw new Error('This pack is larger than 300 MB.');
  const buffer = fs.readFileSync(file);
  // A settings file (Move to another computer) opened from Share or the OS goes to Settings instead.
  if (settingsMove.peek(buffer)?.format === settingsMove.FORMAT) return { settingsFile: file };
  const pack = packLib.open(buffer);
  const id = crypto.randomUUID(); packs.set(id, { pack, file });
  return { id, file, ...packLib.describe(pack, packArgs) };
}
ipcMain.handle('packs:inventory', () => packLib.inventory(packArgs));
ipcMain.handle('packs:export', async (_e, selection, meta, target) => {
  const { buffer, manifest } = packLib.build({ ...packArgs, selection: selection || {}, meta: meta || {}, appVersion: app.getVersion() });
  let file = process.env.DISPATCH_TEST_HOME && target ? String(target) : null;
  if (!file) {
    const r = await dialog.showSaveDialog(win, { title: 'Export Dispatch pack', defaultPath: path.join(app.getPath('documents'), `${manifest.name.replace(/[<>:"/\\|?*\x00-\x1f]+/g, '-').trim() || 'workspace'}.${packLib.EXT}`), filters: [{ name: 'Dispatch pack', extensions: [packLib.EXT] }] });
    if (r.canceled || !r.filePath) return null; file = r.filePath;
  }
  fs.writeFileSync(file, buffer);
  return { file, size: buffer.length, manifest };
});
ipcMain.handle('packs:choose', async () => { const r = await dialog.showOpenDialog(win, { title: 'Open Dispatch pack', properties: ['openFile'], filters: [{ name: 'Dispatch pack', extensions: [packLib.EXT] }] }); if (r.canceled || !r.filePaths[0]) return null; return openPackFile(r.filePaths[0]); });
ipcMain.handle('packs:open', (_e, file) => openPackFile(String(file)));
ipcMain.handle('packs:pending', () => host.takePendingPack());
ipcMain.handle('packs:discard', (_e, id) => { packs.delete(String(id)); return true; });
ipcMain.handle('packs:reveal', (_e, file) => { shell.showItemInFolder(String(file)); return true; });
ipcMain.handle('packs:import', async (_e, id, choice, newFolder) => {
  const entry = packs.get(String(id)); if (!entry) throw new Error('Open the pack again.');
  let target = workspace;
  if (newFolder) {
    target = process.env.DISPATCH_TEST_HOME && typeof newFolder === 'string' ? newFolder : null;
    if (!target) { const r = await dialog.showOpenDialog(win, { title: 'Folder for the imported workspace', properties: ['openDirectory', 'createDirectory'] }); if (r.canceled || !r.filePaths[0]) return null; target = r.filePaths[0]; }
    fs.mkdirSync(target, { recursive: true });
  }
  const result = await packLib.apply(entry.pack, { workspace: target, globalDir: globalDir(), choice: choice || {} });
  packs.delete(String(id));
  return { ...result, workspace: path.resolve(target) };
});

// ── Move to another computer: every setting in one password-protected .dispatch file ──
const settingsMove = require('./settings-move.cjs');
const moves = new Map();
function openMoveFile(file) {
  if (fs.statSync(file).size > 300 * 1024 * 1024) throw new Error('This file is larger than 300 MB.');
  const pkg = settingsMove.open(fs.readFileSync(file));
  const id = crypto.randomUUID(); moves.set(id, pkg);
  return { id, file, ...settingsMove.describe(pkg) };
}
const reposLib = require('./repos.cjs');
// Export: the projects folder defaults to where most recent workspaces sit; the scan lists its git repos.
ipcMain.handle('move:export-info', () => ({ root: reposLib.commonRoot(recentWorkspaces()) }));
ipcMain.handle('move:scan', async (_e, root) => { root = String(root || ''); if (!root) return []; if (!fs.existsSync(root)) throw new Error('That folder is not on this computer.'); return reposLib.scan(root); });
ipcMain.handle('move:export', async (_e, password, local, target, repos) => {
  const extraTools = (() => { try { return require('./whisper.cjs').status().installed ? ['whisper'] : []; } catch { return []; } })();
  const { buffer, manifest } = settingsMove.build({ globalDir: globalDir(), password: String(password || ''), vault: serverVault, local: local || {}, appVersion: app.getVersion(), extraTools, repos: repos && typeof repos === 'object' ? repos : null });
  let file = process.env.DISPATCH_TEST_HOME && target ? String(target) : null;
  if (!file) {
    const r = await dialog.showSaveDialog(win, { title: 'Export settings', defaultPath: path.join(app.getPath('documents'), settingsMove.fileName()), filters: [{ name: 'Dispatch settings', extensions: [settingsMove.EXT] }] });
    if (r.canceled || !r.filePath) return null; file = r.filePath;
  }
  fs.writeFileSync(file, buffer);
  return { file, size: buffer.length, contents: manifest.contents };
});
ipcMain.handle('move:choose', async () => { const r = await dialog.showOpenDialog(win, { title: 'Import settings', properties: ['openFile'], filters: [{ name: 'Dispatch settings', extensions: [settingsMove.EXT] }] }); if (r.canceled || !r.filePaths[0]) return null; return openMoveFile(r.filePaths[0]); });
ipcMain.handle('move:open', (_e, file) => openMoveFile(String(file)));
ipcMain.handle('move:discard', (_e, id) => { moves.delete(String(id)); return true; });
ipcMain.handle('move:choose-folder', async () => { const r = await dialog.showOpenDialog(win, { title: 'Folder that holds your projects', properties: ['openDirectory'] }); return r.canceled || !r.filePaths[0] ? null : r.filePaths[0]; });
ipcMain.handle('move:import', async (_e, id, password, projectsRoot, cloneRepos) => {
  const pkg = moves.get(String(id)); if (!pkg) throw new Error('Open the settings file again.');
  const result = await settingsMove.apply(pkg, { globalDir: globalDir(), password: String(password || ''), vault: serverVault, projectsRoot: projectsRoot ? String(projectsRoot) : '', home: userHome(), cloneRepos: cloneRepos !== false });
  cloneStatus.clear();
  // Repos already in the projects folder (any layout) are marked and get their settings now.
  if (result.report.repos?.root) for (const row of await settingsMove.adoptExisting({ globalDir: globalDir(), root: result.report.repos.root, list: result.report.repos.list, tools: result.report.repos.tools }).catch(() => [])) cloneStatus.set(row.path, row);
  moves.delete(String(id)); providerChecks.clear(); notify('custom-tools-changed', null);
  // This workspace may be one of the projects that waited for its folder.
  if (!needsFolder) await settingsMove.applyPending({ globalDir: globalDir(), workspace }).catch(() => null);
  notify('connectors-changed', null);
  return result;
});
// The setup list after an import: what to install, sign in to and add again on this computer.
ipcMain.handle('move:checklist', async () => {
  let report = null; try { report = JSON.parse(fs.readFileSync(path.join(globalDir(), 'settings-import.json'), 'utf8')); } catch {}
  if (!report) return null;
  const providers = await Promise.all(providersLib.PROVIDERS.map(async p => { const s = await checkProvider(p.id).catch(() => ({ installed: false, auth: 'n/a' })); return { id: p.id, name: p.name, installed: !!s.installed, auth: s.auth, install: p.install }; }));
  const pending = settingsMove.pending(globalDir()).map(p => p.folder);
  const git = report.repos?.list?.length ? await reposLib.installed() : true;
  const repoTools = report.repos?.tools?.length ? settingsMove.repoToolsState({ globalDir: globalDir(), tools: report.repos.tools }) : [];
  return { ...report, os: process.platform, providers, pending, git, clones: Object.fromEntries(cloneStatus), repoTools };
});
// Clone the chosen repos in the main process; each row's progress goes to the page as 'move-clone' (also in remote mode).
const cloneStatus = new Map();
let cloning = false;
ipcMain.handle('move:clone', async (_e, paths, root) => {
  if (cloning) throw new Error('Cloning is already running.');
  const reportFile = path.join(globalDir(), 'settings-import.json');
  let report = null; try { report = JSON.parse(fs.readFileSync(reportFile, 'utf8')); } catch {}
  if (!report?.repos) throw new Error('Import a settings file first.');
  root = String(root || report.repos.root || '');
  if (!root) throw new Error('Choose the folder for your projects first.');
  if (!(await reposLib.installed())) throw new Error(process.platform === 'darwin' ? 'Install git first: xcode-select --install' : 'Install git first.');
  if (report.repos.root !== root) { report.repos.root = root; fs.writeFileSync(reportFile, JSON.stringify(report, null, 2)); }
  const want = new Set((Array.isArray(paths) ? paths : []).map(String));
  cloning = true;
  try {
    return await settingsMove.cloneRepos({ globalDir: globalDir(), root, list: report.repos.list.filter(r => want.has(r.path)), tools: report.repos.tools || [], onStatus: row => { cloneStatus.set(row.path, row); notify('move-clone', row); if (row.tools?.length) notify('custom-tools-changed', null); } });
  } finally { cloning = false; }
});
ipcMain.handle('move:dismiss', () => { fs.rmSync(path.join(globalDir(), 'settings-import.json'), { force: true }); return true; });

// ── Boss memory (project + global knowledge graphs) ─────────────
const memoryLib = require('./memory.cjs');
const memoryStore = () => memoryLib.create({ globalDir: globalDir(), projectDir: path.join(workspace, '.dispatch'), log: path.join(workspace, '.dispatch', 'memory-log.jsonl') });
let memoryWatcher = null;
function watchMemory() {
  memoryWatcher?.close();
  const m = memoryStore();
  // In vault mode the vault folder is watched too (notes edited in Obsidian or by hand show up at once).
  memoryWatcher = chokidar.watch([...Object.values(m.files), ...Object.values(m.settingsFiles), path.join(workspace, '.dispatch', 'memory-log.jsonl'), m.candidatesFile, ...(m.vault ? [m.vault.root] : [])], { ignoreInitial: true, ignored: p => /[\\/](\.[^\\/]+|node_modules)$/.test(p), awaitWriteFinish: { stabilityThreshold: 120 } });
  memoryWatcher.on('all', file => notify(path.resolve(file) === path.resolve(m.candidatesFile) ? 'memory-candidates' : 'memory-changed', null));
}
async function memorySnapshot() {
  const m = memoryStore(), scopes = {};
  for (const s of memoryLib.SCOPES) { const g = await m.graph(s); scopes[s] = { file: m.files[s], enabled: m.enabled(s), entities: g.entities, relations: g.relations, tokens: m.tokens(g.entities.map(e => [e.name, e.entityType, e.summary, ...e.observations].join(' ')).join('\n')) }; }
  const o = m.overview(undefined, {});
  const vault = m.vault ? { root: m.vault.root, project: m.vaultProject(), companionDir: m.vault.companionDir, store: m.vault.store, projects: m.vault.projects(), notes: m.vault.notes().length } : null;
  return { vault, settings: m.settings(), scopes, overview: { text: o.text, shown: o.shown, total: o.total, tokens: o.tokens }, activity: m.activity() };
}
const memScope = s => { if (!memoryLib.SCOPES.includes(s)) throw new Error('Unknown memory scope'); return s; };
ipcMain.handle('memory:get', () => memorySnapshot());
ipcMain.handle('memory:candidates', () => memoryStore().candidates());
ipcMain.handle('memory:resolve', (_e, id, approve) => memoryStore().resolve(String(id), !!approve));
// The CLAUDE.md / AGENTS.md block (vault-instructions.cjs) follows the vault and instructionBlock settings.
const vaultInstructions = require('./vault-instructions.cjs');
const syncInstructions = () => { try { vaultInstructions.sync(workspace, memoryStore()); } catch {} };
ipcMain.handle('memory:settings', (_e, patch) => { const out = memoryStore().saveSettings(patch || {}); if (patch && ('vaultEnabled' in patch || 'vaultPath' in patch)) watchMemory(); if (patch && ['instructionBlock', 'vaultEnabled', 'vaultPath', 'vaultProject'].some(k => k in patch)) syncInstructions(); return out; });
// Vault migration (vault-migrate.cjs): plan shows what would happen; apply backs up, moves and turns vault mode on.
const vaultMigrate = require('./vault-migrate.cjs');
const vaultPlan = vaultPath => vaultMigrate.plan({ vault: String(vaultPath || '').trim(), globalDir: globalDir(), home: process.env.DISPATCH_TEST_HOME || os.homedir(), workspaces: [...new Set([workspace, ...recentWorkspaces()])] });
ipcMain.handle('memory:vault-plan', (_e, vaultPath) => { const p = vaultPlan(vaultPath); return { text: vaultMigrate.describe(p), steps: p.steps.length, warnings: p.warnings }; });
ipcMain.handle('memory:vault-apply', (_e, vaultPath) => { const r = vaultMigrate.apply(vaultPlan(vaultPath)); watchMemory(); notify('memory-changed', null); return r; });
ipcMain.handle('memory:vault-rollback', () => { const f = memoryStore().settings().vaultLastManifest; if (!f) throw new Error('No migration to undo.'); const r = vaultMigrate.rollback(f); watchMemory(); notify('memory-changed', null); if (!r.ok) throw new Error(`Undo finished with problems:\n${r.problems.join('\n')}`); notify('memory-changed', null); return r; });
ipcMain.handle('memory:save', async (_e, scope, entity, isNew) => {
  const m = memoryStore(), g = m.graphs[memScope(scope)];
  const name = String(entity?.name || '').trim(); if (!name) throw new Error('Name is required');
  const clean = { entityType: String(entity.entityType || 'note').trim() || 'note', summary: String(entity.summary || '').replace(/[\r\n]+/g, ' ').trim(), observations: (entity.observations || []).map(o => String(o).trim()).filter(Boolean), pinned: !!entity.pinned };
  if (isNew) { const created = await g.createEntities([{ name, ...clean }]); if (!created.length) throw new Error(`"${name}" already exists`); }
  else await g.updateEntity(name, clean);
  m.record({ by: 'user', tool: isNew ? 'create_entities' : 'update_entity', scope, detail: name, ok: true });
  return true;
});
ipcMain.handle('memory:delete', async (_e, scope, name) => { const m = memoryStore(); await m.graphs[memScope(scope)].deleteEntities([String(name)]); m.record({ by: 'user', tool: 'delete_entities', scope, detail: String(name), ok: true }); return true; });
ipcMain.handle('memory:relation', async (_e, scope, relation, remove) => { const m = memoryStore(), g = m.graphs[memScope(scope)]; const r = { from: String(relation.from), to: String(relation.to), relationType: String(relation.relationType || '').trim() }; if (!r.relationType) throw new Error('Relation type is required'); if (remove) await g.deleteRelations([r]); else await g.createRelations([r]); m.record({ by: 'user', tool: remove ? 'delete_relations' : 'create_relations', scope, detail: `${r.from} ${r.relationType} ${r.to}`, ok: true }); return true; });
ipcMain.handle('memory:reveal', (_e, scope) => { const m = memoryStore(); if (m.vault) { const dir = m.vault.abs(memScope(scope) === 'global' ? m.vault.companionDir : m.vault.projectDir(m.vaultProject())); fs.mkdirSync(dir, { recursive: true }); void shell.openPath(dir); return true; } const f = m.files[memScope(scope)]; fs.mkdirSync(path.dirname(f), { recursive: true }); if (fs.existsSync(f)) shell.showItemInFolder(f); else void shell.openPath(path.dirname(f)); return true; });
// Brain > Second brain panel (vault-ui.cjs): browse, edit, archive and audit the vault's notes.
require('./vault-ui.cjs').register(ipcMain, { memory: memoryStore, shell, notify, workspace: () => workspace, home: process.env.DISPATCH_TEST_HOME || os.homedir() });
ipcMain.handle('memory:clear-activity', () => { try { fs.writeFileSync(path.join(workspace, '.dispatch', 'memory-log.jsonl'), ''); } catch {} return true; });
const builtinEnv = (id, opts = {}) => id === 'bellyflop' ? require('./bellyflop.cjs').env() : id === 'blender' ? { DISPATCH_BLENDER_EXE: require('./blender.cjs').exe() } : id === 'servers' ? { DISPATCH_SERVERS_URL: serversBridge.url, DISPATCH_AGENT: opts.agent || 'agent' } : id === 'memory' ? { DISPATCH_MEMORY_GLOBAL_DIR: globalDir(), DISPATCH_MEMORY_PROJECT_DIR: path.join(workspace, '.dispatch'), DISPATCH_MEMORY_LOG: path.join(workspace, '.dispatch', 'memory-log.jsonl'), DISPATCH_AGENT: 'boss', ...(opts.memorySession ? { DISPATCH_MEMORY_SESSION: String(opts.memorySession).replace(/\W/g, '').slice(0, 8) } : {}) } : id === 'comfyui' ? { COMFY_URL: tools.comfyConfig().url, COMFY_ROOT: tools.comfyConfig().layout?.root || '', DISPATCH_OUTPUTS: outputsFile() } : id === 'voicestudio' ? { VOICE_URL: tools.voiceUrl(), DISPATCH_OUTPUTS: outputsFile() } : {};
let outputsWatcher = null, galleryWatcher = null, outputsOffset = 0;
function readOutputs(onlyNew = false) { let lines = []; try { lines = fs.readFileSync(outputsFile(), 'utf8').split('\n').filter(Boolean); } catch {} const start = onlyNew ? Math.min(outputsOffset, lines.length) : 0; outputsOffset = lines.length; return lines.slice(start).map(l => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean); }
function appendOutput(event) { try { fs.mkdirSync(path.dirname(outputsFile()), { recursive: true }); fs.appendFileSync(outputsFile(), JSON.stringify({ time: Date.now(), ...event }) + '\n'); } catch {} }
let toolDirWatchers = [];
// A ComfyUI job that is still running: listen to ComfyUI as the client that queued it, for progress and preview frames.
const comfyLive = require('./comfy-live.cjs');
const comfyJobs = new Map(); // client id -> { ids, stop }
function comfyDone(id) { for (const [client, c] of comfyJobs) if (c.ids.delete(id) && !c.ids.size) { c.stop(); comfyJobs.delete(client); } }
function trackComfy(items) {
  for (const e of items || []) {
    if (e.kind !== 'job' || e.tool !== 'comfyui' || !e.id) continue;
    if (e.status !== 'queued') { comfyDone(e.id); continue; }
    if (!e.client || Date.now() - (e.time || 0) > 2 * 3600e3) continue;
    let c = comfyJobs.get(e.client);
    if (!c) {
      const url = tools.comfyConfig().url; if (!url) continue;
      c = { ids: new Set() }; comfyJobs.set(e.client, c);
      c.stop = comfyLive.listen(url, e.client, ev => { notify('comfy:live', ev); if (ev.done) comfyDone(ev.id); });
    }
    c.ids.add(e.id);
  }
}
function watchTools() {
  outputsWatcher?.close(); toolDirWatchers.forEach(w => w.close()); toolDirWatchers = [];
  outputsWatcher = chokidar.watch([outputsFile()], { ignoreInitial: true });
  outputsWatcher.on('all', () => { const items = readOutputs(true); if (items.length) { notify('outputs', items); trackComfy(items); } });
  trackComfy(readOutputs(true));
  // Shared gallery: files agents save under .dispatch/outputs/<agent>/ are logged like tool outputs
  // (tools log their own files, so those are skipped).
  galleryWatcher?.close();
  fs.mkdirSync(outputsDir(), { recursive: true });
  const logAgentFile = file => {
    let logged = ''; try { logged = fs.readFileSync(outputsFile(), 'utf8'); } catch {}
    if (logged.includes(JSON.stringify(file).slice(1, -1))) return;
    let st; try { st = fs.statSync(file); } catch { return; }
    const first = path.relative(outputsDir(), file).split(path.sep);
    appendOutput({ tool: 'agent', kind: 'file', agent: first.length > 1 ? first[0] : undefined, file, size: st.size });
  };
  if (process.platform === 'darwin' || process.platform === 'win32') {
    // chokidar opens a descriptor per file on macOS: a cloned repo under outputs alone held 1,400 of them.
    // One native recursive watch; a new file counts once it stopped changing for 2.5 s (like awaitWriteFinish).
    const root = outputsDir(), waiting = new Map();
    let native; try { native = fs.watch(root, { recursive: true }, (_type, name) => {
      if (!name) return; const rel = String(name);
      const parts = rel.split(/[\\/]/); if (parts.length > 7 || parts.some(x => x.startsWith('.'))) return;
      const file = path.join(root, rel);
      clearTimeout(waiting.get(file)); waiting.set(file, setTimeout(() => {
        waiting.delete(file);
        let st; try { st = fs.statSync(file); } catch { return; }
        if (st.isFile() && Date.now() - st.birthtimeMs < 10 * 60000) logAgentFile(file);
      }, 2500));
    }); native.on('error', () => {}); } catch {}
    galleryWatcher = { close: () => { native?.close(); waiting.forEach(t => clearTimeout(t)); } };
  } else {
    galleryWatcher = chokidar.watch(outputsDir(), { ignoreInitial: true, depth: 6, ignored: p => path.basename(p).startsWith('.'), awaitWriteFinish: { stabilityThreshold: 2500 } });
    galleryWatcher.on('add', logAgentFile);
  }
  const layout = tools.comfyConfig().layout; if (!layout) return;
  // Native recursive watch: ComfyUI output folders can hold tens of thousands of files.
  const pending = new Map();
  const seen = (dir, kind) => (event, name) => {
    if (!name || /\.part$|_temp_|^\.|[\\/]\./.test(name)) return;
    const file = path.join(dir, name);
    clearTimeout(pending.get(file)); pending.set(file, setTimeout(() => {
      pending.delete(file);
      let st; try { st = fs.statSync(file); } catch { return; } if (!st.isFile() || Date.now() - st.birthtimeMs > 120000) return;
      if (kind === 'model' && !/\.(safetensors|ckpt|pt|pth|bin|gguf|onnx)$/i.test(file)) return;
      appendOutput({ tool: 'comfyui', kind, file, size: st.size });
    }, 1500));
  };
  // ComfyUI's own output/ is not watched: Dispatch keeps agent results in <workspace>/.dispatch/outputs.
  for (const [dir, kind] of [[path.join(layout.app, 'models'), 'model']]) {
    try { toolDirWatchers.push(fs.watch(dir, { recursive: true }, seen(dir, kind))); } catch {}
  }
}ipcMain.handle('outputs:list', () => readOutputs().slice(-300));
const outputsDir = () => path.join(workspace, '.dispatch', 'outputs');
const inside = (root, file) => !!root && path.resolve(file).toLowerCase().startsWith(path.resolve(root).toLowerCase() + path.sep);
const outputAllowed = file => inside(outputsDir(), file) || inside(tools.comfyConfig().layout?.root, file);
// Thumbnail for an output image; only files in Dispatch outputs or the ComfyUI install are served.
ipcMain.handle('outputs:preview', (_e, file) => { const full = path.resolve(String(file)); if (!outputAllowed(full) || !/\.(png|jpe?g|webp|gif)$/i.test(full)) return null; try { const img = nativeImage.createFromPath(full); if (img.isEmpty()) return null; return img.resize({ width: 96 }).toDataURL(); } catch { return null; } });
ipcMain.handle('tools:status', () => tools.comfyStatus());
ipcMain.handle('tools:voice-status', () => tools.voiceStatus());
ipcMain.handle('tools:voice-start', () => tools.voiceStart());
ipcMain.handle('tools:voice-choose', async () => { const r = await dialog.showOpenDialog(win, { properties: ['openFile'], title: process.platform === 'darwin' ? 'VoiceStudio.app' : 'VoiceStudio.exe', filters: [{ name: 'VoiceStudio', extensions: [process.platform === 'darwin' ? 'app' : 'exe'] }] }); if (r.canceled || !r.filePaths[0]) return null; tools.setVoiceExe(r.filePaths[0]); return r.filePaths[0]; });
ipcMain.handle('tools:file', (_e, id) => { const f = tools.toolFile(id); return f ? path.basename(f) : null; });
ipcMain.handle('tools:reveal', (_e, id) => { const f = tools.toolFile(id); if (!f) return false; shell.showItemInFolder(f); return true; });
ipcMain.handle('tools:start', () => { tools.comfyStart(); return true; });
ipcMain.handle('tools:unreal-status', () => unreal.status());
ipcMain.handle('tools:blender-status', () => require('./blender.cjs').status());
ipcMain.handle('tools:blender-start', () => require('./blender.cjs').start());
ipcMain.handle('tools:blender-choose', async () => { const r = await dialog.showOpenDialog(win, { properties: ['openFile'], title: process.platform === 'darwin' ? 'Blender.app' : 'blender.exe', filters: [{ name: 'Blender', extensions: [process.platform === 'darwin' ? 'app' : 'exe'] }] }); if (r.canceled || !r.filePaths[0]) return null; require('./blender.cjs').setExe(r.filePaths[0]); return r.filePaths[0]; });
ipcMain.handle('tools:unreal-choose', async () => { const r = await dialog.showOpenDialog(win, { properties: ['openFile'], title: 'Unreal project', filters: [{ name: 'Unreal project', extensions: ['uproject'] }] }); if (r.canceled || !r.filePaths[0]) return null; unreal.setProject(r.filePaths[0]); return r.filePaths[0]; });
ipcMain.handle('tools:unreal-enable', () => unreal.enablePlugins());
ipcMain.handle('tools:unreal-open', () => unreal.openEditor());
ipcMain.handle('tools:stop', () => tools.comfyStop());
ipcMain.handle('tools:choose-path', async () => { const r = await dialog.showOpenDialog(win, { properties: ['openDirectory'], title: 'ComfyUI folder' }); if (r.canceled || !r.filePaths[0]) return null; tools.setComfyPath(r.filePaths[0]); watchTools(); return r.filePaths[0]; });
// Opens the folder with the file selected (falls back to the outputs folder if the file is gone).
// Images an agent shows in the chat with ![alt](path): only files under this project's .dispatch folder (outputs, attachments) or ComfyUI's.
const chatImage = require('./chat-image.cjs');
const chatImageRoots = () => [path.join(workspace, '.dispatch'), tools.comfyConfig().layout?.root].filter(Boolean);
ipcMain.handle('chat:image', (_e, file) => chatImage.imageData(file, chatImageRoots()));
ipcMain.handle('chat:media', (_e, file) => { const info = chatImage.mediaInfo(file, chatImageRoots()); return info ? { kind: info.kind, url: `dispatch-media://local?path=${encodeURIComponent(info.path)}` } : null; });
ipcMain.handle('chat:diagram', (_e, file) => chatImage.diagramData(file, chatImageRoots()));
ipcMain.handle('chat:open-diagram', (_e, file) => { const d = chatImage.diagramData(file, chatImageRoots()); if (!d) return false; void shell.openPath(d.path); return true; });
ipcMain.handle('chat:open-image', (_e, file) => { const full = chatImage.allowedImage(file, chatImageRoots()); if (!full) return false; void shell.openPath(full); return true; });
// A file or folder an agent linked in the chat (file:///D:/x/y.md): inside the project the editor opens it, anything else is shown in its folder.
ipcMain.handle('chat:open-path', (_e, target) => {
  if (/^[\\/]{2}/.test(String(target || ''))) return { missing: true }; // no network shares
  const full = path.resolve(workspace, String(target || ''));
  let dir; try { dir = fs.statSync(full).isDirectory(); } catch { return { missing: true }; }
  const rel = path.relative(workspace, full);
  if (!dir && rel && !rel.startsWith('..') && !path.isAbsolute(rel)) return { rel: rel.replace(/\\/g, '/') };
  if (dir) void shell.openPath(full); else shell.showItemInFolder(full);
  return {};
});
// Music scene: what Windows is playing (Spotify app, YouTube / YouTube Music in a browser...), read only while the scene is open.
const mediaLib = require('./media.cjs');
let mediaStop = null;
ipcMain.handle('media:watch', (_e, on) => {
  mediaStop?.(); mediaStop = null;
  if (on) mediaStop = mediaLib.watch(u => notify('media:update', u));
  return true;
});
ipcMain.handle('media:control', (_e, cmd) => mediaLib.send(String(cmd)));
ipcMain.handle('outputs:reveal', (_e, file) => { const full = file ? path.resolve(String(file)) : ''; if (full && outputAllowed(full) && fs.existsSync(full)) { shell.showItemInFolder(full); return true; } fs.mkdirSync(outputsDir(), { recursive: true }); void shell.openPath(outputsDir()); return false; });
// Bellyflop settings (the Bellyflop screen under Tools). test: asks the chosen image model about a picture of this window.
require('./bellyflop.cjs').onFailure(text => notify('send-error', text));
require('./bellyflop.cjs').setRunner({ resolve: resolveCommand, exe: require('./mcp.cjs').PRESETS?.bellyflop?.command || 'bellyflop' });
require('./bellyflop.cjs').url();
ipcMain.handle('bellyflop:get', () => ({ settings: require('./bellyflop.cjs').get(), models: localAI.list().map(item => ({ model: item.model, name: localAI.label(item.model) || item.name, group: item.name || 'Local AI', local: localAI.isLocal(item.baseURL) })) }));
ipcMain.handle('bellyflop:set', (_e, patch) => { const r = require('./bellyflop.cjs').set(patch); if (patch && ('live' in patch || 'mic' in patch)) try { host.registerVoiceKey(); } catch {} return r; });
// goggles: downloaded when the user asks on the Bellyflop page, and switched on once it is here. Files that went missing
// while it is on are fetched again at start.
ipcMain.handle('bellyflop:goggles', (_e, action) => {
  const g = require('./goggles.cjs'), bf = require('./bellyflop.cjs');
  if (action === 'download') g.ensure().then(() => { if (bf.get().goggles === 'off') bf.set({ goggles: 'auto' }); }).catch(e => console.warn('[goggles]', e.message));
  if (action === 'remove') { bf.set({ goggles: 'off' }); g.remove(); }
  return g.status();
});
if (process.platform === 'win32' && require('./bellyflop.cjs').get().goggles !== 'off') setTimeout(() => require('./goggles.cjs').ensure().catch(e => console.warn('[goggles]', e.message)), 15000).unref?.();
ipcMain.handle('bellyflop:test', async (e, model, provider) => {
  const img = await e.sender.capturePage();
  const small = img.getSize().width > 1280 ? img.resize({ width: 1280 }) : img;
  const t = Date.now();
  const r = await require('./bellyflop.cjs').see({ image: small.toPNG().toString('base64'), question: 'Which app is this, and what is the main thing on screen? Answer in one sentence.', width: small.getSize().width, height: small.getSize().height }, model, provider);
  return { ...r, ms: Date.now() - t };
});
ipcMain.handle('tools:can-uninstall', () => Object.fromEntries(['comfyui', 'voicestudio', 'rustxng', 'ddgs', 'whisper', 'blender'].map(id => [id, tools.canUninstall(id)])));
ipcMain.handle('tools:unreal-disable', () => unreal.disablePlugins());
ipcMain.handle('tools:install', (_e, id = 'comfyui', mode = 'install') => {
  const uninstall = mode === 'uninstall';
  const script = uninstall ? tools.TOOL_UNINSTALL[id]?.() : id === 'comfyui' ? tools.installScript() : tools.TOOL_INSTALL[id]?.();
  if (!script) throw new Error(`Unknown tool: ${id}`);
  const name = `tool-${id}-${uninstall ? 'uninstall' : 'install'}`;
  processes.get(name)?.terminal.kill(); processes.delete(name);
  // Windows runs the PowerShell script; macOS and Linux get the bash version each tool module returns there.
  const [shellFile, shellArgs] = process.platform === 'win32' ? ['powershell.exe', ['-NoProfile', '-Command', script]] : ['/bin/bash', ['-lc', script]];
  const terminal = pty.spawn(shellFile, shellArgs, { name: 'xterm-256color', cols: 100, rows: 24, cwd: os.homedir(), env: process.env });
  const entry = { terminal, queue: [], output: '' }; processes.set(name, entry);
  terminal.onData(data => { entry.output += data; if (entry.output.length > 300000) entry.output = entry.output.slice(-200000); terminalOut(name, data); });
  terminal.onExit(({ exitCode }) => { watchTools(); notify('tool:done', { id, exitCode, name }); });
  return name;
});
// Tool market: the hand-picked GitHub tools (market.cjs). Installed = registered as a custom tool with that id.
const market = require('./market.cjs').create({ globalDir });
ipcMain.handle('market:list', async () => {
  const mine = host.customTools?.list() || [];
  return (await market.catalog()).map(t => { const own = mine.find(x => x.id === t.id); return { ...t, installed: !!own, managed: !!own && market.managed(own.cwd) }; });
});
ipcMain.handle('market:install', async (_e, id) => {
  const t = (await market.catalog()).find(x => x.id === String(id));
  if (!t) throw new Error(`Not in the market: ${id}`);
  const own = host.customTools?.list().find(x => x.id === t.id);
  if (own && !market.managed(own.cwd)) throw new Error(`${t.name} is already set up from ${own.cwd}.`);
  const name = `market-${t.id}`;
  processes.get(name)?.terminal.kill(); processes.delete(name);
  const script = market.script(t);
  const [shellFile, shellArgs] = process.platform === 'win32' ? ['powershell.exe', ['-NoProfile', '-Command', script]] : ['/bin/bash', ['-lc', script]];
  const terminal = pty.spawn(shellFile, shellArgs, { name: 'xterm-256color', cols: 100, rows: 24, cwd: os.homedir(), env: process.env });
  const entry = { terminal, queue: [], output: '' }; processes.set(name, entry);
  terminal.onData(data => { entry.output += data; if (entry.output.length > 300000) entry.output = entry.output.slice(-200000); terminalOut(name, data); });
  terminal.onExit(({ exitCode }) => {
    if (exitCode === 0) try { host.customTools.stop(t.id, { remember: false }); host.customTools.save(market.entry(t)); host.customTools.start(t.id); } catch (e) { terminalOut(name, `\r\n${e.message || e}\r\n`); }
    notify('tool:done', { id: t.id, exitCode, name });
  });
  return name;
});
ipcMain.handle('market:remove', (_e, id) => {
  const own = host.customTools?.list().find(x => x.id === String(id));
  if (!own) return false;
  host.customTools.remove(own.id);
  if (market.managed(own.cwd)) market.removeFolder(own.id);
  return true;
});
ipcMain.handle('templates:list', () => ({ items: templates.list(workspace), efforts: providersLib.EFFORTS, permissions: providersLib.PERMISSIONS, models: { ...templates.MODELS, ...providersLib.allModels(), local: localAI.list().length ? localAI.list().map(item => item.model) : ['default'], ...Object.fromEntries(localAI.list().map(item => ['local:' + encodeURIComponent(item.model), [item.model]])) }, localProviders: localAI.list().map(item => ({ id: 'local:' + encodeURIComponent(item.model), name: localAI.label(item.model) || item.name, group: item.name || 'Local AI', model: item.model, icon: item.icon, context: item.context || 0, local: localAI.isLocal(item.baseURL) })) }));
const sideChat = require('./side-chat.cjs').create({ resolve: resolveCommand, localAI, workspace: () => workspace, send: (channel, value) => notify(channel, value) });
ipcMain.handle('side:state', () => sideChat.state());
ipcMain.handle('side:ask', (_e, text) => sideChat.ask(text));
ipcMain.handle('side:stop', () => sideChat.stop());
ipcMain.handle('side:reset', () => sideChat.reset());
ipcMain.handle('side:choose', (_e, choice) => sideChat.choose(choice || {}));
ipcMain.handle('local-ai:get', () => localAI.read());
ipcMain.handle('local-ai:list', () => localAI.list());
ipcMain.handle('local-ai:remove', (_e, model) => { const result = localAI.remove(model); notify('templates-changed', null); notify('local-ai-changed', result[0] || null); return result; });
ipcMain.handle('local-ai:save', async (_e, config) => { const api = await localAI.probeResponses(config) ? 'responses' : 'chat'; const listed = await localAI.check(config).catch(() => null); const saved = localAI.save({ ...config, api, probed: true, sized: true, contexts: listed?.ok ? listed.contexts : {} }); notify('templates-changed', null); notify('local-ai-changed', saved); return saved; });
ipcMain.handle('local-ai:choose-icon', async () => {
  const result = await dialog.showOpenDialog(win, { title: 'Choose local AI icon', properties: ['openFile'], filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'ico', 'webp'] }] });
  if (result.canceled || !result.filePaths.length) return null;
  const selected = result.filePaths[0];
  if ((await fs.promises.stat(selected)).size > 5 * 1024 * 1024) throw new Error('Choose an image smaller than 5 MB.');
  const image = nativeImage.createFromPath(selected);
  if (image.isEmpty()) throw new Error('Could not open this image.');
  return image.resize({ width: 256, height: 256, quality: 'best' }).toDataURL();
});
ipcMain.handle('local-ai:check', (_e, config) => localAI.check(config));
ipcMain.handle('providers:list', () => providersLib.PROVIDERS.map(p => ({ id: p.id, name: p.name }))); 
// Checking a provider starts its CLI; opening the Providers page again within a minute reuses the answer. A sign-in or
// install run (provider:done) clears it, so the page shows the new state right away.
const providerChecks = new Map();
const providerAccountOpts = id => {
  const acc = accountFor(id);
  return acc ? { env: accountsLib.envFor(id, acc), args: accountsLib.argsFor(id, acc), accountDir: acc.dir, account: acc, accountId: acc.id } : {};
};
// Usage limits belong to the account the boss is actually running on (if boss uses this provider), even if
// another unsigned-in account was newly added and auto-activated in Providers.
const usageAccountOpts = id => {
  const boss = operation?.agents?.find(a => a.name === 'boss');
  const acc = boss?.provider === id && boss.accountId ? accountFor(id, boss.accountId) : accountFor(id);
  return acc ? { env: accountsLib.envFor(id, acc), args: accountsLib.argsFor(id, acc), accountDir: acc.dir, account: acc, accountId: acc.id } : {};
};
function checkProvider(id) { const hit = providerChecks.get(id); if (hit && Date.now() - hit.at < 60000) return hit.value; const value = Promise.resolve(providersLib.check(resolveCommand, id, providerAccountOpts(id))); providerChecks.set(id, { at: Date.now(), value }); value.catch(() => providerChecks.delete(id)); return value; }
ipcMain.handle('providers:check', async (_e, id) => { if (id !== 'local' && !id.startsWith('local:')) return checkProvider(id); const config = localAI.read(id.startsWith('local:') ? decodeURIComponent(id.slice(6)) : undefined); const cliName = config && localAI.viaCodex(config) ? 'codex' : 'opencode'; let installed = true; try { resolveCommand(cliName); } catch { installed = false; } const status = config && installed ? await localAI.check(config) : null; return { id, name: (config && localAI.label(config.model)) || config?.name || 'Custom AI', installed, auth: status?.ok && status.matches ? 'signed-in' : 'error', detail: !installed ? (cliName === 'codex' ? 'The Codex CLI is required.' : 'OpenCode is required.') : !config ? 'Configure a custom AI provider in Providers.' : !status.ok ? status.error || 'Server is offline.' : !status.matches ? 'Configured model was not found on the server.' : config.baseURL, models: config ? [config.model] : [] }; });
ipcMain.handle('providers:update-info', (_e, id, version) => providersLib.updateInfo(id, version));
ipcMain.handle('providers:models', (_e, id) => providersLib.refreshModels(resolveCommand, id, undefined, providerAccountOpts(id)));
ipcMain.handle('providers:action', (_e, id, kind) => {
  const name = `provider-${id}-${kind}`;
  processes.get(name)?.terminal.kill(); processes.delete(name);
  const opts = providerAccountOpts(id);
  const spec = providersLib.actionSpec(resolveCommand, id, kind, opts);
  const terminal = pty.spawn(spec.file, spec.args, { name: 'xterm-256color', cols: 100, rows: 24, cwd: os.homedir(), env: { ...process.env, ...(opts.env || {}), ...(spec.env || {}) } });
  const entry = { terminal, queue: [], output: '' }; processes.set(name, entry);
  terminal.onData(data => { entry.output += data; if (entry.output.length > 300000) entry.output = entry.output.slice(-200000); terminalOut(name, data); });
  terminal.onExit(({ exitCode }) => { providerChecks.delete(id); notify('provider:done', { id, kind, exitCode, name }); if (kind === 'switch' && exitCode === 0) accountSwitched(id); else notify('accounts-changed', id); });
  return name;
});
ipcMain.handle('accounts:list', (_e, provider) => accountStore().list(provider));
ipcMain.handle('accounts:add', (_e, provider, label) => {
  const account = accountStore().add(provider, label);
  providerChecks.delete(provider);
  notify('accounts-changed', provider);
  const name = `provider-${provider}-login-${account.id}`;
  processes.get(name)?.terminal.kill(); processes.delete(name);
  const env = accountsLib.envFor(provider, account);
  const spec = providersLib.actionSpec(resolveCommand, provider, 'login', { account });
  const terminal = pty.spawn(spec.file, spec.args, { name: 'xterm-256color', cols: 100, rows: 24, cwd: os.homedir(), env: { ...process.env, ...env, ...(spec.env || {}) } });
  const entry = { terminal, queue: [], output: '' }; processes.set(name, entry);
  terminal.onData(data => { entry.output += data; if (entry.output.length > 300000) entry.output = entry.output.slice(-200000); terminalOut(name, data); });
  terminal.onExit(({ exitCode }) => {
    providerChecks.delete(provider);
    const meta = accountsLib.readAccountMeta(provider, account.dir);
    if (meta.email || meta.plan) accountStore().updateMeta(provider, account.id, meta);
    // Signed in: switch to it now (that is what "Add account" is for). Not signed in: it stays inactive.
    let switched = false;
    if (accountsLib.hasLogin(provider, account.dir) !== false) { try { accountStore().activate(provider, account.id); switched = true; } catch {} }
    notify('provider:done', { id: provider, kind: 'login', exitCode, name });
    if (switched) accountSwitched(provider); else notify('accounts-changed', provider);
    if (usageTracking()) usageAll(true).then(shareUsage).catch(() => {});
  });
  return { account, terminal: name, list: accountStore().list(provider) };
});
const accountSwitched = provider => { if (host.accountChanged) host.accountChanged(provider); else onAccountChange(provider); };
ipcMain.handle('accounts:activate', (_e, provider, id) => {
  accountStore().activate(provider, id);
  providerChecks.delete(provider);
  accountSwitched(provider);
  if (usageTracking()) usageAll(true).then(shareUsage).catch(() => {});
  return accountStore().list(provider);
});
ipcMain.handle('accounts:rename', (_e, provider, id, label) => {
  const list = accountStore().rename(provider, id, label);
  notify('accounts-changed', provider);
  return list;
});
ipcMain.handle('accounts:remove', (_e, provider, id) => {
  const wasActive = accountStore().active(provider)?.id === id;
  const list = accountStore().remove(provider, id);
  providerChecks.delete(provider);
  if (wasActive) accountSwitched(provider); else notify('accounts-changed', provider);
  if (usageTracking()) usageAll(true).then(shareUsage).catch(() => {});
  return list;
});
// User shells (Terminal tab in the side panel): PowerShell in the workspace. Kept apart from agents so stopping
// or restarting the team never touches them; they share the 'terminal' event and the input/resize/output channels.
const shells = new Map(); let shellSeq = 0;
// Shells found on this computer for Settings > Terminal. Git Bash is looked up next to git.exe on PATH and in the usual folders.
function findOnPath(exe) { for (const dir of String(process.env.PATH || '').split(path.delimiter)) { try { const f = path.join(dir, exe); if (dir && fs.statSync(f).isFile()) return f; } catch {} } return null; }
function gitBash() {
  const git = findOnPath('git.exe'), roots = [];
  if (git) roots.push(path.resolve(path.dirname(git), '..'), path.resolve(path.dirname(git), '..', '..'));
  roots.push(path.join(process.env.ProgramFiles || 'C:/Program Files', 'Git'), path.join(process.env.LOCALAPPDATA || '', 'Programs', 'Git'), path.join(process.env['ProgramFiles(x86)'] || '', 'Git'));
  for (const r of roots) { const f = path.join(r, 'bin', 'bash.exe'); try { if (fs.statSync(f).isFile()) return f; } catch {} }
  return null;
}
function shellChoices() {
  if (process.platform !== 'win32') return [{ id: 'default', label: `Default (${path.basename(process.env.SHELL || 'bash')})`, path: process.env.SHELL || 'bash' }, { id: 'custom', label: 'Custom…', path: '' }];
  const list = [{ id: 'powershell', label: 'Windows PowerShell', path: 'powershell.exe' }];
  const pwsh = findOnPath('pwsh.exe'); if (pwsh) list.push({ id: 'pwsh', label: 'PowerShell 7', path: pwsh });
  list.push({ id: 'cmd', label: 'Command Prompt', path: 'cmd.exe' });
  const bash = gitBash(); if (bash) list.push({ id: 'gitbash', label: 'Git Bash', path: bash });
  const wsl = findOnPath('wsl.exe'); if (wsl) list.push({ id: 'wsl', label: 'WSL', path: wsl });
  list.push({ id: 'custom', label: 'Custom…', path: '' });
  return list;
}
function shellSpec(ui) {
  const id = ui.terminalShell || (process.platform === 'win32' ? 'powershell' : 'default');
  if (id === 'custom' && ui.terminalPath) return { file: ui.terminalPath, args: (ui.terminalArgs || '').match(/"[^"]*"|\S+/g)?.map(a => a.replace(/^"|"$/g, '')) || [], env: {} };
  if (process.platform !== 'win32') return { file: process.env.SHELL || 'bash', args: [], env: {} };
  const hit = shellChoices().find(c => c.id === id);
  // CHERE_INVOKING keeps Git Bash in the folder it was started in instead of jumping to the home folder.
  if (id === 'gitbash' && hit) return { file: hit.path, args: ['--login', '-i'], env: { CHERE_INVOKING: '1', MSYSTEM: 'MINGW64' } };
  if (id === 'cmd') return { file: 'cmd.exe', args: [], env: {} };
  if (id === 'pwsh' && hit) return { file: hit.path, args: ['-NoLogo'], env: {} };
  if (id === 'wsl' && hit) return { file: hit.path, args: [], env: {} };
  return { file: 'powershell.exe', args: ['-NoLogo'], env: {} };
}
ipcMain.handle('shell:list', () => [...shells.entries()].map(([name, s]) => ({ name, title: s.title, cwd: s.cwd, exited: s.exited, server: s.server || null })));
ipcMain.handle('terminal:shells', () => shellChoices());
const isDir = p => { try { return !!p && fs.statSync(p).isDirectory(); } catch { return false; } };
ipcMain.handle('shell:open', (_e, requestedCwd) => {
  const name = `shell-${++shellSeq}`, ui = readUi();
  const explicit = typeof requestedCwd === 'string' && requestedCwd.trim()
    ? (path.isAbsolute(requestedCwd) ? path.resolve(requestedCwd) : (workspace ? path.resolve(workspace, requestedCwd) : null))
    : null;
  const wanted = ui.terminalCwd && isDir(ui.terminalCwd) ? ui.terminalCwd : null;
  const cwd = (explicit && isDir(explicit) ? explicit : null) || wanted || workspace || os.homedir();
  const spec = shellSpec(ui);
  let terminal;
  try { terminal = pty.spawn(spec.file, spec.args, { name: 'xterm-256color', cols: 100, rows: 24, cwd, env: { ...process.env, ...spec.env } }); }
  catch (e) { throw new Error(`Could not start ${spec.file}: ${e.message}. Pick another shell in Settings > Terminal.`); }
  const entry = { terminal, output: '', cwd, title: `Terminal ${shellSeq}`, exited: false };
  shells.set(name, entry);
  terminal.onData(data => { entry.output += data; if (entry.output.length > 600000) entry.output = entry.output.slice(-400000); terminalOut(name, data); });
  terminal.onExit(() => { entry.exited = true; notify('shells-changed', null); });
  notify('shells-changed', null);
  return name;
});
ipcMain.handle('shell:close', (_e, name) => { const s = shells.get(name); if (s) { try { s.terminal.kill(); } catch {} shells.delete(name); notify('shells-changed', null); } return true; });
ipcMain.handle('shell:rename', (_e, name, title) => { const s = shells.get(name); if (s && String(title).trim()) { s.title = String(title).trim().slice(0, 40); notify('shells-changed', null); } return true; });
// ── SSH servers (electron/servers.cjs): saved list, terminals, and the agents' servers MCP bridge ──
const serversLib = require('./servers.cjs');
const vpnsLib = require('./vpns.cjs');
const { safeStorage } = require('electron');
const serverVault = { seal: text => { if (!safeStorage.isEncryptionAvailable()) throw new Error('This computer cannot store passwords securely'); return safeStorage.encryptString(text).toString('base64'); }, open: s => safeStorage.decryptString(Buffer.from(s, 'base64')) };
localAI.setVault(serverVault);
// Providers saved before the Codex route existed: find out once, in the background, which speak the Responses API.
localAI.setOnMeasured(() => { notify('templates-changed', null); notify('local-ai-changed', null); });
setTimeout(() => { localAI.redetect().then(changed => { if (changed) { notify('templates-changed', null); notify('local-ai-changed', null); } }).catch(() => {}); }, 5000);
const serverStore = () => serversLib.create(path.join(globalDir(), 'servers.json'), serverVault);
const vpnStore = () => vpnsLib.create(path.join(globalDir(), 'vpns.json'), serverVault, { dataDir: globalDir() });
const serverPassword = id => { const st = serverStore(), s = st.get(id); return s ? st.secrets(s) : ''; };
// servers.json edited outside the Servers page (by hand or by an agent): refresh the page without a restart.
fs.watchFile(path.join(globalDir(), 'servers.json'), { interval: 2000 }, (cur, prev) => { if (cur.mtimeMs !== prev.mtimeMs) notify('servers-changed', null); });
// ── MCP connectors (electron/connectors.cjs): browser sign-in, tokens sealed, served to agents on a loopback proxy ──
const connectorHub = require('./connectors.cjs').shared({ file: path.join(globalDir(), 'connectors.json'), vault: serverVault, open: url => shell.openExternal(url), notify: () => notify('connectors-changed', null) });
const connectorError = e => { throw new Error(String(e?.message || e)); };
ipcMain.handle('connectors:catalog', () => connectorHub.catalog());
ipcMain.handle('connectors:list', () => ({ connections: connectorHub.list(), pending: connectorHub.pending() }));
ipcMain.handle('connectors:connect', (_e, input) => connectorHub.connect(input).catch(connectorError));
ipcMain.handle('connectors:cancel', (_e, id) => { connectorHub.cancel(String(id)); return true; });
ipcMain.handle('connectors:remove', (_e, id) => connectorHub.remove(String(id)));
ipcMain.handle('connectors:rename', (_e, id, label) => connectorHub.rename(String(id), String(label || '')));
ipcMain.handle('connectors:check', (_e, id) => connectorHub.check(String(id)));
const prepareVpn = async s => s?.vpnId ? vpnStore().prepareForServer(s, serverStore().list()) : { vpn: null, tunnel: null, env: null, proxyScript: '' };
ipcMain.handle('servers:list', () => serverStore().list());
ipcMain.handle('servers:save', (_e, s) => { if (s?.vpnId && !vpnStore().get(s.vpnId)) throw new Error('Selected VPN was not found'); const saved = serverStore().save(s); notify('servers-changed', null); return saved; });
ipcMain.handle('servers:remove', (_e, id) => { serverStore().remove(id); notify('servers-changed', null); return true; });
ipcMain.handle('servers:order', (_e, ids) => { serverStore().order(Array.isArray(ids) ? ids.map(String) : []); notify('servers-changed', null); return true; });
ipcMain.handle('servers:test', async (_e, s) => { const vpnOpts = await prepareVpn(s); const saved = s.id ? serverPassword(s.id) : { password: '', passphrase: '' }; return serversLib.test(s, { password: typeof s.password === 'string' ? s.password : saved.password, passphrase: typeof s.passphrase === 'string' ? s.passphrase : saved.passphrase }, vpnOpts); });
ipcMain.handle('vpns:list', () => vpnStore().list());
ipcMain.handle('vpns:save', (_e, v) => { const saved = vpnStore().save(v); notify('vpns-changed', null); return saved; });
ipcMain.handle('vpns:remove', (_e, id) => { vpnStore().remove(id); serverStore().clearVpn(id); notify('vpns-changed', null); notify('servers-changed', null); return true; });
ipcMain.handle('vpns:test', (_e, v, targetHost, targetPort) => vpnStore().test(v, targetHost, targetPort, serverStore().list()));
ipcMain.handle('vpns:choose-conf', async () => {
  const r = await dialog.showOpenDialog(win, { title: 'Import WireGuard config', properties: ['openFile'], filters: [{ name: 'WireGuard config', extensions: ['conf'] }, { name: 'All files', extensions: ['*'] }] });
  if (r.canceled || !r.filePaths[0]) return null;
  const file = r.filePaths[0];
  return { name: path.basename(file, path.extname(file)), text: fs.readFileSync(file, 'utf8') };
});
ipcMain.handle('servers:choose-key', async () => { const r = await dialog.showOpenDialog(win, { title: 'SSH private key', defaultPath: path.join(os.homedir(), '.ssh'), properties: ['openFile', 'showHiddenFiles'] }); return r.canceled ? null : r.filePaths[0] || null; });
ipcMain.handle('servers:choose-icon', async () => {
  const r = await dialog.showOpenDialog(win, { title: 'Server icon', properties: ['openFile'], filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp', 'ico', 'svg'] }] });
  if (r.canceled || !r.filePaths[0]) return null;
  const file = r.filePaths[0];
  if (/\.svg$/i.test(file)) { const data = fs.readFileSync(file); if (data.length > 200000) throw new Error('That SVG is too large'); return 'data:image/svg+xml;base64,' + data.toString('base64'); }
  const img = nativeImage.createFromPath(file); if (img.isEmpty()) throw new Error('Could not read that image');
  return img.resize({ width: 96, height: 96, quality: 'best' }).toDataURL();
});
ipcMain.handle('servers:connect', async (_e, id) => {
  const s = serverStore().get(id); if (!s) throw new Error('Server not found');
  const vpnOpts = await prepareVpn(s);
  const name = `shell-${++shellSeq}`;
  const terminal = pty.spawn(process.platform === 'win32' ? 'ssh.exe' : 'ssh', serversLib.sshArgs(s, vpnOpts), { name: 'xterm-256color', cols: 100, rows: 24, cwd: os.homedir(), env: vpnOpts.env ? { ...process.env, ...vpnOpts.env } : process.env });
  const entry = { terminal, output: '', cwd: `${s.user ? s.user + '@' : ''}${s.host}`, title: s.name, exited: false, server: s.id };
  shells.set(name, entry);
  const answer = serversLib.answerer(serverPassword(s.id), text => terminal.write(text), () => {});
  terminal.onData(data => { entry.output += data; if (entry.output.length > 600000) entry.output = entry.output.slice(-400000); terminalOut(name, data); answer(data); });
  terminal.onExit(() => { entry.exited = true; notify('shells-changed', null); });
  notify('shells-changed', null);
  return name;
});
// Agents reach servers through mcp-servers.cjs, which posts here (loopback only, random token).
const serversBridge = { url: '', pending: new Map(), log: [] };
ipcMain.handle('servers:approve', (_e, id, ok) => { const done = serversBridge.pending.get(id); serversBridge.pending.delete(id); done?.(!!ok); return true; });
ipcMain.handle('servers:pending', () => [...serversBridge.pending.keys()].map(id => serversBridge.log.find(l => l.id === id)).filter(Boolean));
ipcMain.handle('servers:log', () => serversBridge.log.slice(-100));
{
  const token = crypto.randomBytes(16).toString('hex');
  const logCall = entry => { serversBridge.log.push(entry); if (serversBridge.log.length > 200) serversBridge.log.shift(); notify('servers-log', entry); };
  const bridge = require('http').createServer((req, res) => {
    const reply = v => { res.writeHead(200, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)); };
    if (req.method !== 'POST' || req.url !== '/' + token) { res.writeHead(404); return res.end(); }
    const chunks = []; req.on('data', c => chunks.push(c)); req.on('end', async () => {
      try {
        const { tool, args = {}, agent = 'agent' } = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        // An agent may add a server the user asked for; it starts as "ask", so every command still needs the user.
        if (tool === 'server_add') {
          const exists = serverStore().get(String(args.name || ''));
          if (exists) return reply({ error: `A server named "${exists.name}" already exists.` });
          const saved = serverStore().save({ name: args.name, host: args.host, port: args.port, user: args.user, key: args.key_file, note: args.note, access: 'ask', ...(typeof args.password === 'string' ? { password: args.password } : {}), ...(typeof args.passphrase === 'string' ? { passphrase: args.passphrase } : {}) });
          notify('servers-changed', null);
          logCall({ id: crypto.randomUUID(), time: Date.now(), agent: String(agent), server: saved.name, serverId: saved.id, tool, action: `add ${saved.user ? saved.user + '@' : ''}${saved.host}:${saved.port}`, status: 'done' });
          return reply({ text: `Added ${saved.name}. It is set to "ask": the user approves each command (they can change that under Servers). Test it with server_run "echo ok".` });
        }
        const usable = serverStore().list().filter(s => s.access !== 'off');
        if (tool === 'servers_list') return reply({ text: usable.length ? usable.map(s => `- ${s.name} (${s.user ? s.user + '@' : ''}${s.host}${s.port !== 22 ? ':' + s.port : ''})${s.access === 'ask' ? ' [each command needs the user\'s approval]' : ''}${s.note ? ': ' + s.note : ''}`).join('\n') : 'No servers are shared with agents. The user can allow them under Servers in Dispatch.' });
        const s = usable.find(x => x.name.toLowerCase() === String(args.server || '').toLowerCase());
        if (!s) return reply({ error: `No server named "${args.server}" is shared with agents. Call servers_list.` });
        const action = tool === 'server_run' ? String(args.command || '') : tool === 'server_upload' ? `upload ${args.local_path} -> ${args.remote_path}` : tool === 'server_download' ? `download ${args.remote_path} -> ${args.local_path}` : '';
        if (!action.trim()) return reply({ error: 'Unknown tool or empty command' });
        const entry = { id: crypto.randomUUID(), time: Date.now(), agent: String(agent), server: s.name, serverId: s.id, tool, action, status: s.access === 'ask' ? 'waiting' : 'running' };
        logCall(entry);
        if (s.access === 'ask') {
          const ok = await new Promise(resolve => serversBridge.pending.set(entry.id, resolve));
          if (!ok) { entry.status = 'denied'; notify('servers-log', entry); return reply({ error: 'The user denied this. Do not retry it; ask the user what to do instead.' }); }
          entry.status = 'running'; notify('servers-log', entry);
        }
        const timeout = Math.min(1800, Math.max(5, Number(args.timeout_s) || 120)) * 1000;
        const pw = serverPassword(s.id);
        let vpnOpts;
        try { vpnOpts = await prepareVpn(s); } catch (e) { entry.status = 'failed'; notify('servers-log', entry); return reply({ error: String(e.message || e) }); }
        const r = tool === 'server_run' ? await serversLib.exec(s, action, timeout, pw, vpnOpts) : tool === 'server_upload' ? await serversLib.upload(s, path.resolve(workspace, String(args.local_path)), String(args.remote_path), 600000, pw, vpnOpts) : await serversLib.download(s, String(args.remote_path), path.resolve(workspace, String(args.local_path)), 600000, pw, vpnOpts);
        entry.status = r.code === 0 ? 'done' : 'failed'; entry.code = r.code; notify('servers-log', entry);
        reply({ text: `exit code ${r.code}\n${r.output || '(no output)'}` });
      } catch (e) { reply({ error: String(e.message || e) }); }
    });
  });
  serversBridge.server = bridge;
  bridge.listen(0, '127.0.0.1', () => { serversBridge.url = `http://127.0.0.1:${bridge.address().port}/${token}`; if (process.env.DISPATCH_TEST_HOME) fs.writeFileSync(path.join(process.env.DISPATCH_TEST_HOME, 'servers-bridge-url'), serversBridge.url); });
}
ipcMain.handle('providers:close', (_e, name) => { try { processes.get(name)?.terminal.kill(); } catch {} processes.delete(name); return true; });
// Remaining usage limits (session / weekly). Polled every 3 min only while the window is visible.
const usageLib = require('./usage.cjs');
const usageIds = () => usageLib.SUPPORTED.filter(providerEnabled);
if (!demo) usageLib.setCacheFile(path.join(globalDir(), 'usage.json'));
// A failed reading (rate limit, timeout, token being refreshed) is retried soon instead of waiting for the next 3-minute poll.
let usageRetry = null;
function retryUsageSoon(all) {
  const failed = Object.values(all || {}).filter(u => u.error && !['unsupported', 'not-installed', 'off', 'manual'].includes(u.errorCode));
  if (!failed.length || usageRetry) return;
  const wait = Math.min(300, Math.max(30, ...failed.map(u => u.retryAfter || 30)));
  usageRetry = setTimeout(() => { usageRetry = null; if (!host.isActive()) return; usageLib.getAll({ providers: failed.map(u => u.provider), resolveCommand, force: true, forProvider: usageAccountOpts }).then(shareUsage).catch(() => {}); }, wait * 1000);
}
// Limits belong to the account, not the project: a new reading goes to every tab (each keeps only the providers it
// has enabled), so two tabs never show different numbers for the same limit.
const shareUsage = all => (host.usage ? host.usage(all) : onUsage(all));
function onUsage(all) { if (demo) return; const ids = usageIds(); const mine = Object.fromEntries(Object.entries(all || {}).filter(([id]) => ids.includes(id))); if (Object.keys(mine).length) notify('usage:update', mine); }
// Off until the user turns it on from Home: then no CLI is asked and the Claude sign-in token is never read.
const usageTracking = () => readUi().usageTracking === true;
const usageOff = () => Object.fromEntries(usageIds().map(id => [id, { provider: id, windows: [], updatedAt: new Date().toISOString(), source: 'none', error: 'Live usage is off. Turn it on from Home.', errorCode: 'off' }]));
async function usageAll(force) {
  if (demo) return usageLib.demo();
  if (!usageTracking()) return usageOff();
  // Antigravity is manual only (its /usage spends a model turn): automatic polls fetch the free providers and just
  // carry its last saved reading, so the section can show the last number and when it was read.
  const auto = usageIds().filter(id => usageLib.AUTO.includes(id));
  const all = await usageLib.getAll({ providers: auto, resolveCommand, force, forProvider: usageAccountOpts });
  if (usageIds().includes('antigravity')) all.antigravity = await usageLib.getUsage('antigravity', { resolveCommand, force: false, ...usageAccountOpts('antigravity') });
  retryUsageSoon(all); return all;
}
ipcMain.handle('usage:get', () => usageAll(false));
ipcMain.handle('usage:refresh', async (_e, id) => { if (demo) { const all = usageLib.demo(); notify('usage:update', all); return all; } if (!usageTracking()) { const all = usageOff(); shareUsage(all); return all; } const all = id ? await usageLib.getAll({ providers: [id], resolveCommand, force: true, forProvider: usageAccountOpts }) : await usageAll(true); shareUsage(all); return all; });
intervals.push(setInterval(() => { if (usageTracking() && host.isActive() && win && !win.isDestroyed() && win.isVisible() && !win.isMinimized()) usageAll(true).then(shareUsage).catch(() => {}); }, 180000));
ipcMain.handle('templates:save', (_e, t) => templates.save(workspace, t));
ipcMain.handle('templates:delete', (_e, file) => templates.remove(file));
ipcMain.handle('workflows:list', () => workflowsLib.list(workspace));
ipcMain.handle('workflows:save', (_e, w) => { const file = workflowsLib.save(workspace, w); notify('workflows-changed', null); return file; });
ipcMain.handle('workflows:remove', (_e, file) => { workflowsLib.remove(file); notify('workflows-changed', null); return true; });
ipcMain.handle('templates:reveal', (_e, file) => { require('electron').shell.showItemInFolder(file); return true; });
ipcMain.handle('output', (_e, name) => processes.get(name)?.output || shells.get(name)?.output || host.customTools?.output(name) || '');
ipcMain.handle('start', (_e, template, teamFile) => {
  if (teamFile) {
    const team = teams.list(workspace).find(t => t.file === teamFile); if (!team) throw new Error('Team not found.');
    const { boss, members } = teams.resolve(team, templates.list(workspace));
    stopAgents(); newOperation(); rosterHint = members.map(m => m.name);
    try {
      startAgent('boss', boss);
      for (const m of members) { startAgent(m.name, m.template, 'boss'); notify('enlisted', { name: m.name, template: m.template, enlistedBy: 'boss' }); }
    } finally { rosterHint = []; }
    return ['boss', ...members.map(m => m.name)];
  }
  if (!template?.provider || template.extra?.role !== 'boss') throw new Error('Choose a boss template'); stopAgents(); newOperation(); const names = demo ? ['boss', 'scout', 'coder'] : ['boss']; for (const name of names) startAgent(name, name === 'boss' ? template : { provider: template.provider, model: '', body: '' }); return names;
});
// Unload: back to the workspace that was open before, real agents again, and the mock leaves the recent list.
ipcMain.handle('dev:unmock', () => {
  finishOperation(); stopAgents();
  demo = process.argv.includes('--demo');
  const back = [mockPrevious, ...recentWorkspaces()].find(w => w && !isMock(w) && (() => { try { return fs.statSync(w).isDirectory(); } catch { return false; } })()) || os.homedir();
  workspace = back; mockPrevious = null;
  rememberWorkspace(); watch();
  cleanMocks(null);
  return workspace;
});
// Dev only (npm run dev): switch to a mock workspace full of data and a saved demo operation, then the renderer reloads and resumes it.
ipcMain.handle('dev:mock', () => {
  if (!process.env.VITE_DEV_SERVER_URL) throw new Error('Mock data is only available in npm run dev.');
  const mock = require('./mock.cjs');
  const target = mockDir();
  if (!isMock(workspace)) mockPrevious = workspace;
  finishOperation(); stopAgents();
  demo = true;
  mock.seed(target, { nativeImage });
  workspace = target; cleanMocks(target); rememberWorkspace(); watch();
  const team = teams.list(workspace).find(t => t.scope === 'project');
  const { boss, members } = teams.resolve(team, templates.list(workspace));
  newOperation(); operation.name = 'Daily short · Wi-Fi at night';
  if (process.env.DISPATCH_MOCK_LOG) fs.appendFileSync(logPath(), fs.readFileSync(process.env.DISPATCH_MOCK_LOG)); // tests: a long conversation
  for (const [from, to, text] of mock.MESSAGES) fs.appendFileSync(logPath(), JSON.stringify({ id: crypto.randomBytes(8).toString('hex'), from, to, text, kind: 'send', time: new Date().toISOString() }) + '\n');
  for (const [name, template, enlistedBy] of [['boss', boss, undefined], ...members.map(m => [m.name, m.template, m.name === 'studio-lead' ? 'boss' : 'studio-lead'])]) {
    const saved = { name, template, provider: template.provider, model: template.model || '', enlistedBy };
    operation.agents.push(saved); createChat(saved);
  }
  finishOperation();
  return target;
});
// New chat: the same agents, an empty conversation and no tasks, as if the team had just been started from a
// template. The old conversation stays under Recent operations.
ipcMain.handle('operation:reset', () => {
  if (!operation?.agents.length) throw new Error('No operation is open.');
  const roster = operation.agents.map(a => ({ name: a.name, template: a.template, enlistedBy: a.enlistedBy, stopped: !!a.stopped }));
  stopAgents();
  // Undelivered orders belong to the old conversation. Only the files go: the watcher holds the folders open.
  for (const a of roster) { const dir = path.join(workspace, '.dispatch', 'inbox', a.name); try { for (const f of fs.readdirSync(dir)) try { fs.unlinkSync(path.join(dir, f)); } catch {} } catch {} }
  newOperation(); rosterHint = roster.filter(a => !a.stopped).map(a => a.name);
  // Stopped agents stay stopped, and one that cannot start (its CLI is gone) is kept as stopped instead of failing
  // the whole reset halfway: the window then never switched to the new chat.
  const park = a => { let saved = operation.agents.find(x => x.name === a.name); if (!saved) { saved = { name: a.name, template: a.template, provider: a.template.provider, model: a.template.model || '', enlistedBy: a.enlistedBy }; operation.agents.push(saved); createChat(saved); } saved.stopped = true; saveOperation(); };
  let failed; try { failed = restartRoster(roster, { start: a => startAgent(a.name, a.template, a.enlistedBy), park }); } finally { rosterHint = []; }
  return operation.agents.map(a => ({ name: a.name, template: a.template, enlistedBy: a.enlistedBy, stopped: !!a.stopped, error: failed.find(f => f.name === a.name)?.text }));
});
// Save the agents of the open operation as a team template (the boss may have built the team itself).
// One running agent kept as a template: its current provider, model, effort and prompt (minus a team roster).
ipcMain.handle('templates:save-agent', (_e, agentName, name, scope) => {
  const saved = operation?.agents.find(a => a.name === agentName);
  if (!saved) throw new Error(`Agent ${agentName} is not on this team.`);
  const t = saved.template || {};
  const file = templates.save(workspace, { name, scope: scope === 'global' ? 'global' : 'project', description: t.description || '', provider: t.provider || 'claude', model: t.model || '', effort: t.effort || '', permission: t.permission || '', extra: {}, body: String(t.body || '').split('\n\n## Your team:')[0] });
  notify('templates-changed', null);
  return file;
});
ipcMain.handle('teams:save-current', (_e, name, scope) => {
  const boss = operation?.agents.find(a => a.name === 'boss');
  if (!boss) throw new Error('No operation with a boss is open.');
  const members = operation.agents.filter(a => a.name !== 'boss');
  if (!members.length) throw new Error('This operation has no agents besides the boss yet.');
  // A boss started from a team carries that team's roster at the end of its prompt; the saved team gets its own.
  const bossTemplate = { ...boss.template, body: String(boss.template.body || '').split('\n\n## Your team:')[0] };
  const file = teams.save(workspace, {
    name, scope: scope === 'project' ? 'project' : 'global',
    boss: { template: bossTemplate.name || 'boss', provider: bossTemplate.provider, model: bossTemplate.model || '', snapshot: teams.pick(bossTemplate) },
    members: members.map(a => ({ name: a.name.toLowerCase().replace(/_/g, '-'), template: a.template.name || a.name, snapshot: teams.pick({ ...a.template, name: a.template.name || a.name }) })),
  }, templates.list(workspace));
  notify('teams-changed', null);
  return file;
});
ipcMain.handle('teams:list', () => teams.list(workspace));
ipcMain.handle('tasks:list', () => {
  // Cards left open for agents that were stopped or removed meanwhile (e.g. while the app was closed).
  if (operation) taskBoard.reconcile(name => !processes.has(name) && (operation.agents.find(a => a.name === name)?.stopped ?? true));
  return taskBoard.list();
});
ipcMain.handle('teams:save', (_e, team) => { const file = teams.save(workspace, team, templates.list(workspace)); notify('teams-changed', null); return file; });
ipcMain.handle('teams:remove', (_e, file) => { teams.remove(workspace, file); notify('teams-changed', null); return true; });
ipcMain.handle('git:changes', () => workspace ? gitLib.changes(workspace) : []);
// IDE panel. The watcher only runs while the panel is open.
const filesLib = require('./files.cjs');
ipcMain.handle('files:list', (_e, rel) => filesLib.list(workspace, rel));
ipcMain.handle('files:read', (_e, rel) => filesLib.read(workspace, rel));
// Image, video or audio opened in the Files panel: streamed here, sent as data to another computer (up to 20 MB).
ipcMain.handle('files:media', (e, rel) => {
  const info = chatImage.workspaceMedia(filesLib.resolve(workspace, String(rel)), workspace); if (!info) return null;
  const out = { kind: info.kind, size: info.size };
  if (!e?.remote) return { ...out, url: `dispatch-media://workspace?path=${encodeURIComponent(info.path)}&v=${Math.round(info.mtime)}` };
  return info.size > 20 * 1024 * 1024 ? null : { ...out, url: `data:${info.mime};base64,${fs.readFileSync(info.path).toString('base64')}` };
});
ipcMain.handle('files:write', (_e, rel, text) => filesLib.write(workspace, rel, text));
// Files dropped on the tree (like VS Code): copied into the folder under the drop, existing names get " copy".
ipcMain.handle('files:import', (_e, dir, items) => {
  if (!Array.isArray(items)) throw new Error('Nothing to copy');
  const root = filesLib.resolve(workspace, dir || '.');
  const tops = new Map(); const out = [];
  for (const { name, data } of items) {
    const parts = String(name).split('/').filter(p => p && p !== '.' && p !== '..');
    if (!parts.length) continue;
    if (!tops.has(parts[0])) { let top = parts[0], n = 1; const ext = path.extname(top), stem = top.slice(0, top.length - ext.length); while (fs.existsSync(path.join(root, top))) top = `${stem} copy${n++ > 1 ? ' ' + (n - 1) : ''}${ext}`; tops.set(parts[0], top); }
    const file = path.join(root, tops.get(parts[0]), ...parts.slice(1));
    if (!file.startsWith(root)) continue;
    fs.mkdirSync(path.dirname(file), { recursive: true });
    if (data == null) fs.mkdirSync(file, { recursive: true }); else fs.writeFileSync(file, Buffer.from(data));
    out.push(file);
  }
  return out.length;
});
ipcMain.handle('files:head', (_e, rel) => filesLib.head(workspace, rel));
let lspHub = null; const lsp = () => lspHub ||= require('./lsp.cjs').create(d => notify('lsp-diagnostics', d), s => notify('lsp-status', { lang: s.lang, text: s.text }));
process.on('exit', () => lspHub?.stopAll());
ipcMain.handle('lsp:open', (_e, lang, rel, text) => lsp().open(String(lang), workspace, String(rel), String(text ?? '')));
ipcMain.handle('lsp:change', (_e, lang, rel, version, text) => lsp().change(String(lang), workspace, String(rel), Number(version) || 1, String(text ?? '')));
ipcMain.handle('lsp:resolve', (_e, lang, rel, item) => lsp().resolve(String(lang), workspace, String(rel), item));
ipcMain.handle('lsp:c-options', (_e, rel) => lsp().cOptions(workspace, String(rel)));
ipcMain.handle('lsp:c-choose', (_e, rel, value) => lsp().cChoose(workspace, String(rel), String(value)));
ipcMain.handle('lsp:close', (_e, lang, rel) => lsp().close(String(lang), workspace, String(rel)));
ipcMain.handle('lsp:request', (_e, lang, method, rel, position) => { if (!/^textDocument\/(completion|hover|signatureHelp)$/.test(method)) throw new Error('Not allowed'); return lsp().request(String(lang), workspace, method, String(rel), position); });
ipcMain.handle('files:lint', (_e, rel, text) => require('./lint.cjs').lint(workspace, String(rel), String(text ?? '')).catch(() => []));
ipcMain.handle('files:all', () => filesLib.all(workspace, readIndexing()));
ipcMain.handle('files:search', (_e, query, opts) => filesLib.search(workspace, query, { ...opts, indexing: readIndexing() }));
ipcMain.handle('files:watch', (_e, on) => { if (on) filesLib.watch(workspace, batch => notify('files-changed', batch), host.id, readIndexing()); else filesLib.unwatch(host.id); return true; });
ipcMain.handle('files:reveal', (_e, rel) => { shell.showItemInFolder(filesLib.resolve(workspace, rel)); return true; });
// Right-click menu of the Files tree. Native menu; returns 'open' or 'deleted' when the renderer has to react.
ipcMain.handle('files:context', (_e, rel, isDir) => new Promise(resolve => {
  const full = filesLib.resolve(workspace, rel);
  let result = null, pending = false;
  const items = [
    ...(isDir ? [] : [{ label: 'Open', click: () => { result = 'open'; } }, { type: 'separator' }]),
    { label: process.platform === 'darwin' ? 'Reveal in Finder' : 'Reveal in File Explorer', click: () => shell.showItemInFolder(full) },
    { label: isDir ? 'Open folder' : 'Open with default app', click: () => void shell.openPath(full) },
    { label: 'Open terminal here', click: () => { const cwd = isDir ? full : path.dirname(full); if (process.platform === 'darwin') spawn('open', ['-a', 'Terminal', cwd], { detached: true, stdio: 'ignore' }).unref(); else spawn('cmd.exe', ['/c', 'start', 'powershell.exe', '-NoExit'], { cwd, detached: true, stdio: 'ignore' }).unref(); } },
    { type: 'separator' },
    { label: 'Copy path', click: () => clipboard.writeText(full) },
    { label: 'Copy relative path', click: () => clipboard.writeText(String(rel).replace(/\\/g, '/')) },
    { label: 'Copy name', click: () => clipboard.writeText(path.basename(full)) },
    { type: 'separator' },
    { label: process.platform === 'darwin' ? 'Delete (Trash)' : 'Delete (Recycle Bin)', click: async () => { pending = true; const r = await dialog.showMessageBox(win, { type: 'warning', buttons: ['Delete', 'Cancel'], defaultId: 1, cancelId: 1, message: `Move ${path.basename(full)} to the ${process.platform === 'darwin' ? 'Trash' : 'Recycle Bin'}?` }); if (r.response === 0) { await shell.trashItem(full); result = 'deleted'; } resolve(result); } },
  ];
  Menu.buildFromTemplate(items).popup({ window: win, callback: () => setTimeout(() => { if (!pending) resolve(result); }, 0) });
}));
// Tree actions on one or many selected items (renderer draws the menu). Delete goes to the OS trash.
ipcMain.handle('files:act', async (_e, action, rels) => {
  const list = (Array.isArray(rels) ? rels : []).map(String); const fulls = list.map(r => filesLib.resolve(workspace, r)); if (!fulls.length) return [];
  if (action === 'reveal') shell.showItemInFolder(fulls[0]);
  else if (action === 'open') for (const f of fulls) await shell.openPath(f);
  else if (action === 'copy-path') clipboard.writeText(fulls.join('\n'));
  else if (action === 'copy-rel') clipboard.writeText(list.map(r => r.replace(/\\/g, '/')).join('\n'));
  else if (action === 'copy-name') clipboard.writeText(fulls.map(f => path.basename(f)).join('\n'));
  else if (action === 'trash') { const failed = []; for (let i = 0; i < fulls.length; i++) { try { await shell.trashItem(fulls[i]); } catch { failed.push(list[i]); } } return failed; }
  return [];
});
// Claude's screen has a footer under its prompt, so "at prompt" guessing fails there: trust its transcript instead.
ipcMain.handle('agent:working', (_e, name) => isWorking(name));
function isWorking(name) { const a = processes.get(name); if (!a) return false; if (a.submitting || a.inFlight) return true; const p = a.engine || a.template?.provider; if (p === 'claude') return !!a.turn; if (p === 'codex') return !!a.codexStateKnown && !a.atPrompt;
  // Antigravity: its transcript says when a turn starts and ends; the prompt-character guess stays on after it finishes.
  // Stopped with Esc, nothing ends the turn in the transcript: back at the prompt and quiet for 20 s means done.
  // Its spinner (braille dots: "Running command", "Thought for 8m") on screen in the last 3 s also means working: long
  // thinking writes nothing to the transcript, and its prompt box is always drawn, so the prompt guess said idle.
  // Only after a real turn started (transcript) or a message went in since the last turn ended: the same spinner
  // and a screen without a prompt also show while agy loads and signs in, which read as working on every start.
  if (p === 'antigravity') return activity.antigravityWorking(a, Date.now());
  // OpenCode (and custom AI): its database says when a turn runs; a message just handed over counts until it shows there.
  if (a.command === 'opencode' && a.tracksTurns) return !!a.turn || ((a.deliveredAt || 0) > (a.turnEndAt || 0) && Date.now() - a.deliveredAt < 8000);
  return !!a.ready && !a.atPrompt; }
ipcMain.handle('boss:change', (_e, template, source) => {
  const saved = operation?.agents.find(a => a.name === 'boss');
  if (!saved) throw new Error('Boss not found');
  if (source) { const other = operation.agents.find(a => a.name === source); if (!other || source === 'boss') throw new Error('Agent not found'); template = other.template; agentAction(source, 'dismiss'); }
  if (!template?.provider) throw new Error('Choose a boss');
  const old = processes.get('boss'); if (old) { clearTimeout(old.timer); setAttention('boss', old, null); processes.delete('boss'); old.terminal.kill(); }
  saved.template = template; saved.provider = template.provider; saved.model = template.model || ''; saved.accountId = accountFor(template.provider)?.id; saved.stopped = false;
  createChat(saved); startAgent('boss', template, undefined, saved, false); saveOperation(); return template;
});
ipcMain.handle('boss:switch', (_e, { provider, accountId } = {}) => {
  const saved = operation?.agents.find(a => a.name === 'boss');
  if (!saved) throw new Error('Boss not found');
  const nextProvider = provider || saved.provider;
  const sameProvider = nextProvider === saved.provider;
  const old = processes.get('boss');
  if (old) { clearTimeout(old.timer); setAttention('boss', old, null); processes.delete('boss'); old.terminal.kill(); }
  if (sameProvider) {
    if (accountId && accountsLib.PROVIDERS.includes(nextProvider)) {
      accountStore().activate(nextProvider, accountId);
      providerChecks.delete(nextProvider);
      saved.accountId = accountId;
      accountSwitched(nextProvider);
      if (usageTracking()) usageAll(true).then(shareUsage).catch(() => {});
      saved.accountId = accountId;
    }
    saved.stopped = false;
    startAgent('boss', saved.template, undefined, saved, true);
    saveOperation();
    notify('agent-action', { name: 'boss', action: 'restart' });
    return { provider: saved.provider, accountId: saved.accountId, template: saved.template };
  }
  const bossTmpl = templates.list(workspace).find(t => t.extra?.role === 'boss' && t.provider === nextProvider);
  const nextTemplate = bossTmpl ? { ...bossTmpl, body: saved.template?.body || bossTmpl.body } : { ...(saved.template || {}), provider: nextProvider, model: '' };
  saved.template = nextTemplate;
  saved.provider = nextProvider;
  saved.model = nextTemplate.model || '';
  saved.accountId = accountFor(nextProvider)?.id;
  saved.sessionId = undefined;
  saved.stopped = false;
  createChat(saved);
  startAgent('boss', nextTemplate, undefined, saved, false);
  saveOperation();
  notify('agent-action', { name: 'boss', action: 'restart' });
  return { provider: saved.provider, accountId: saved.accountId, template: nextTemplate };
});
ipcMain.handle('enlist', async (_e, name, template, task) => { const agent = startAgent(name, template); if (task) await sendMessage(name, task); return { name, template: agent.template }; });
ipcMain.handle('agent:action', (_e, name, action) => agentAction(name, action));
// Change an agent's model without losing the conversation. Claude + Codex: /model in the live pty (queued until at its prompt). Others: restart with resume.
ipcMain.handle('agent:set-model', (_e, name, model) => {
  const saved = operation?.agents.find(a => a.name === name);
  if (!saved) throw new Error('Agent not found');
  model = String(model || '').trim(); if (!model || /[\r\n]/.test(model)) throw new Error('Invalid model');
  saved.template = { ...saved.template, model }; saved.model = model; saveOperation();
  return runAgentSwitch(name, saved, 'model', model);
});
// Effort '' means the CLI's own default. Claude + Codex switch live with /effort; the others restart with the new flag.
ipcMain.handle('agent:set-effort', (_e, name, effort) => {
  const saved = operation?.agents.find(a => a.name === name);
  if (!saved) throw new Error('Agent not found');
  effort = String(effort || '');
  if (effort && !(providersLib.EFFORTS[saved.template.provider] || []).includes(effort)) throw new Error('This provider does not take that effort level');
  saved.template = { ...saved.template, effort }; saveOperation();
  return runAgentSwitch(name, saved, 'effort', effort);
});
// Can a restart go on in the same conversation? Nothing said yet counts as yes: there is nothing to lose.
function keepsChat(name, saved) {
  const p = saved.template.provider, agent = processes.get(name);
  if (demo || (agent && !agent.hadTurn && !agent.turn && !agent.deliveredAt && !agent.args?.includes('--conversation'))) return true;
  if (p === 'claude' || p === 'codex' || p === 'antigravity' || p === 'copilot') return !!saved.sessionId;
  if (p === 'opencode' || p === 'local' || p.startsWith('local:')) return !!saved.sessionId;
  return false;
}
ipcMain.handle('agent:keeps-chat', (_e, name) => { const saved = operation?.agents.find(a => a.name === name); return !!saved && keepsChat(name, saved); });
// Claude (all modes incl. bypassPermissions) and Antigravity (accept-edits/auto/plan) change their mode live with Shift+Tab; the footer says which one is on.
async function liveMode(agent, provider, permission) {
  if (!liveSwitch.supportsLivePermission(provider, permission) || !agent.ready || agent.blocked || agent.submitting || agent.answering) return false;
  if (provider === 'antigravity' && !['idle', 'busy'].includes(agent.screenState)) return false;
  const targetMode = provider === 'claude' && permission === 'bypass' ? 'bypassPermissions' : permission;
  agent.answering = true;
  try {
    for (let i = 0; i < 6; i++) {
      if (screenLib.shownMode(provider, agent.view.lines()) === targetMode) return true;
      if (i === 5) break;
      agent.terminal.write('\x1b[Z'); await sleep(500);
    }
    return false;
  } catch { return false; } finally { agent.answering = false; if (agent.queue.length) deliver(agent); }
}
// Permission mode: switched live where the CLI can (queued if mid-turn), otherwise the agent restarts in the same conversation.
ipcMain.handle('agent:set-permission', (_e, name, permission) => {
  const saved = operation?.agents.find(a => a.name === name);
  if (!saved) throw new Error('Agent not found');
  permission = String(permission || '');
  if (permission && !(providersLib.PERMISSIONS[saved.template.provider] || []).includes(permission)) throw new Error('This provider does not take that permission mode');
  saved.template = { ...saved.template, permission }; saveOperation();
  return runAgentSwitch(name, saved, 'permission', permission);
});
// The model, effort and permission mode the agent's transcript says it runs with (also after /effort, /model or
// Shift+Tab typed in its terminal) become the saved ones, so the chat's pickers show the truth. A change the user asked
// for and that still waits in the queue is left alone until it went in.
function applyLive(name, agent, live) {
  const saved = operation?.agents.find(a => a.name === name);
  if (!saved || processes.get(name) !== agent || saved.template?.provider !== 'claude') return;
  const pending = agent.pendingSwitches || {}, t = saved.template, next = {};
  if (live.permission !== undefined && !('permission' in pending)) {
    const v = live.permission === 'default' ? '' : live.permission;
    if ((v === '' || (providersLib.PERMISSIONS.claude || []).includes(v)) && (t.permission || '') !== v) next.permission = v;
  }
  if (live.effort && !('effort' in pending) && (providersLib.EFFORTS.claude || []).includes(live.effort) && (t.effort || '') !== live.effort) next.effort = live.effort;
  if (live.model && !('model' in pending) && /^claude-/.test(live.model) && t.model !== live.model) next.model = live.model;
  if (!Object.keys(next).length) return;
  saved.template = { ...t, ...next }; if (next.model) saved.model = next.model; saveOperation();
  for (const [field, value] of Object.entries(next)) notify('agent-setting-applied', { name, field, value });
}
function runAgentSwitch(name, saved, field, value) {
  const agent = processes.get(name);
  return liveSwitch.applyAgentSwitch({
    name,
    agent,
    saved,
    field,
    value,
    isCurrentAgent: (n, a) => processes.get(n) === a,
    applySlash: (a, slash) => { a.terminal.write(`${slash}\r`); a.atPrompt = false; },
    applyPermission: (a, p, perm) => !demo && liveMode(a, p, perm),
    restart: () => {
      liveSwitch.clearPendingSwitches(agent);
      const fresh = !keepsChat(name, saved);
      agentAction(name, 'restart');
      return { mode: fresh ? 'fresh' : 'restarted' };
    },
    notify,
  });
}
ipcMain.handle('debug:agent', (_e, name) => { const a = processes.get(name); return a && { command: a.command, args: a.args, prompt: a.prompt }; });
// Files the user sent: copies kept with the operation, or files of this computer named in a message of theirs.
// Nothing else can be previewed through this channel.
const sentFiles = new Set();
function noteSent(msg) {
  if (msg?.from !== 'you') return;
  const i = String(msg.text || '').lastIndexOf('Attachments (open these files):\n'); if (i < 0) return;
  for (const line of msg.text.slice(i).split('\n').slice(1)) if (line.startsWith('- ')) sentFiles.add(path.resolve(line.slice(2).trim()).toLowerCase());
}
async function sentFile(target) {
  if (!operation || typeof target !== 'string' || !path.isAbsolute(target)) return null;
  const dir = await fs.promises.realpath(path.join(operationsDir(), operation.id, 'attachments')).catch(() => null);
  const actual = await fs.promises.realpath(target);
  if (dir && path.dirname(actual) === dir) { const n = path.basename(actual); return /^[a-f0-9-]{36}-/i.test(n) ? { actual, name: n.slice(37) } : null; }
  return sentFiles.has(path.resolve(target).toLowerCase()) ? { actual, name: path.basename(actual) } : null;
}
const RAW_IMAGE = { '.webp': 'image/webp', '.gif': 'image/gif', '.bmp': 'image/bmp', '.ico': 'image/x-icon' };
ipcMain.handle('attachments:preview', async (_e, target, large) => {
  try {
    const hit = await sentFile(target); if (!hit) return null;
    const { actual, name } = hit, ext = path.extname(name).toLowerCase();
    if (!/\.(png|jpe?g|webp|gif|bmp|ico)$/i.test(name)) return { name };
    const info = await fs.promises.stat(actual);
    if (!info.isFile() || info.size > 40 * 1024 * 1024) return { name };
    const image = nativeImage.createFromPath(actual);
    // Types the system decoder does not know go to the page as they are.
    if (image.isEmpty()) return RAW_IMAGE[ext] && info.size < 10 * 1024 * 1024 ? { name, image: `data:${RAW_IMAGE[ext]};base64,${(await fs.promises.readFile(actual)).toString('base64')}` } : { name };
    const size = image.getSize();
    const scale = Math.min(1, (large ? 2200 : 480) / Math.max(size.width, size.height));
    const shown = scale < 1 ? image.resize({ width: Math.max(1, Math.round(size.width * scale)), height: Math.max(1, Math.round(size.height * scale)), quality: 'good' }) : image;
    return { name, image: /\.jpe?g$/i.test(name) ? `data:image/jpeg;base64,${shown.toJPEG(88).toString('base64')}` : shown.toDataURL() };
  } catch { return null; }
});
ipcMain.handle('attachments:save', async (_e, files) => {
  if (!operation) throw new Error('Start an operation before attaching files.');
  if (!Array.isArray(files) || files.length > 20) throw new Error('Attach up to 20 files at a time.');
  const dir = path.join(operationsDir(), operation.id, 'attachments');
  await fs.promises.mkdir(dir, { recursive: true });
  const saved = [];
  try {
    for (const file of files) {
      const bytes = Buffer.from(file.data);
      if (bytes.length > 20 * 1024 * 1024) throw new Error('Each attachment must be 20 MB or smaller.');
      const name = path.basename(String(file.name).replace(/[\\/]/g, '_')).replace(/[<>:"|?*\x00-\x1f]/g, '_').slice(0, 160) || 'attachment';
      const destination = path.join(dir, crypto.randomUUID() + '-' + name);
      await fs.promises.writeFile(destination, bytes, { flag: 'wx' });
      saved.push(destination);
    }
    return saved;
  } catch (error) { await Promise.all(saved.map(file => fs.promises.unlink(file).catch(() => {}))); throw error; }
});
// A message typed in the chat while the agent waits on a one-question menu is the answer to it (a number picks).
// Written in Dispatch: the user is back at the desk, so replies stop going to the phone until the next Telegram message.
ipcMain.handle('send', (_e, to, text) => { if (to === tgOwner()) tgWaiting = 0; const q = processes.get(to)?.question; if (q?.kind === 'menu' && /^\d{1,2}$/.test(String(text).trim()) && q.options[Number(text) - 1]) return answerQuestion(to, { label: q.options[Number(text) - 1] }); if (q && !q.kind && q.questions?.length === 1 && String(text || '').trim() && !/\n/.test(String(text).trim())) return answerQuestion(to, [replyAsAnswer(q.questions[0], text)]); return sendMessage(to, text); });
ipcMain.handle('questions:list', () => Object.fromEntries([...processes].filter(([, a]) => a.question).map(([name, a]) => [name, a.question])));
ipcMain.handle('question:answer', (_e, name, answers) => answerQuestion(String(name), answers));
ipcMain.on('input', (_e, name, data) => { if (host.customTools?.input(name, data)) return; const shell = shells.get(name); if (shell) { if (!shell.exited) shell.terminal.write(data); return; } const agent = processes.get(name); if (!agent) return; agent.typedAt = data.endsWith(String.fromCharCode(13)) ? 0 : data.charCodeAt(0) >= 32 ? Date.now() : agent.typedAt; if (agent.attention === 'Trust folder') agent.trustInteracted = true; if (agent.blocked && /[\r\n]/.test(data)) { menuAnswered(agent); if (agent.question?.kind === 'menu') clearQuestion(name, agent); } agent.terminal.write(data); });
ipcMain.handle('attention:list', () => ({ ...Object.fromEntries([...exited].map(name => [name, 'Exited'])), ...Object.fromEntries([...processes].filter(([, a]) => a.attention).map(([name, a]) => [name, a.attention])) }));
ipcMain.handle('attention:trust', () => { fs.mkdirSync(path.dirname(trustFile()), { recursive: true }); fs.writeFileSync(trustFile(), JSON.stringify({ trusted: true }, null, 2)); const manual = []; for (const [name, agent] of processes) if (agent.attention === 'Trust folder' && !answerTrust(agent)) manual.push(name); return manual; });
ipcMain.on('resize', (_e, name, cols, rows) => { if (host.customTools?.resize(name, cols, rows)) return; try { (processes.get(name) || shells.get(name))?.terminal.resize(cols, rows); processes.get(name)?.view?.resize(cols, rows); } catch {} });
// On quit every agent goes down with everything it started. A child left behind without its terminal (a git
// fetch, a login helper) falls back to desktop prompts such as Git's credential helper window.
function killTrees() {
  const { execFileSync } = require('node:child_process');
  // macOS/Linux: each pty child leads its own process group, so signal the whole group.
  if (process.platform !== 'win32') { for (const a of processes.values()) { const pid = a.terminal?.pid; if (pid) try { process.kill(-pid, 'SIGTERM'); } catch {} } return; }
  for (const a of processes.values()) { const pid = a.terminal?.pid; if (pid) try { execFileSync('taskkill', ['/PID', String(pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore', timeout: 4000 }); } catch {} }
}
// Tab closed or app quitting: every agent goes down with everything it started, and nothing keeps watching.
function dispose() {
  mediaStop?.(); mediaStop = null;
  for (const c of comfyJobs.values()) c.stop(); comfyJobs.clear();
  finishOperation(); watcher?.close(); memoryWatcher?.close(); outputsWatcher?.close(); galleryWatcher?.close(); toolDirWatchers.forEach(w => w.close());
  clearTimeout(codeIndexTimer); filesLib.unwatch(host.id); codeIndexWorker?.postMessage('close'); killTrees(); stopAgents();
  for (const s of shells.values()) try { s.terminal.kill(); } catch {}
  for (const i of intervals) clearInterval(i);
  try { serversBridge.server?.close(); } catch {}
  try { connectorHub.close(); } catch {}
}
// What the tab strip shows: agents running, someone needs the user, someone is working.
function status() {
  const names = (operation?.agents || []).map(a => a.name).filter(n => processes.has(n));
  return { running: names.length, needs: exited.size + names.filter(n => processes.get(n).attention).length, working: names.filter(n => { try { return isWorking(n); } catch { return false; } }).length };
}
// Providers > Switch account (in any tab): running agents of that provider move to the new account right away, an idle
// one now and a working one as soon as its turn ends, and resume their conversation there. Stopped ones pick it up
// on their next start.
const accountMoves = new Map();
function onAccountChange(provider) {
  if (!operation) return;
  // CLIs with one login per computer (Antigravity, OpenCode, ...) just signed in again: every running agent restarts.
  const multi = accountsLib.PROVIDERS.includes(provider);
  const target = multi ? accountFor(provider) : null; if (multi && !target) return;
  notify('accounts-changed', provider);
  for (const saved of operation.agents) {
    if (saved.provider !== provider && saved.template?.provider !== provider) continue;
    if (target) saved.accountId = target.id;
    const agent = processes.get(saved.name);
    if (!agent || saved.stopped || (target && agent.accountId === target.id)) continue;
    clearInterval(accountMoves.get(saved.name));
    let tries = 0;
    const move = () => {
      const now = processes.get(saved.name);
      if (!now || now !== agent || saved.stopped || ++tries > 3600) { clearInterval(accountMoves.get(saved.name)); accountMoves.delete(saved.name); return; }
      let busy = false; try { busy = isWorking(saved.name) || agent.answering || agent.submitting; } catch {}
      if (busy) return;
      clearInterval(accountMoves.get(saved.name)); accountMoves.delete(saved.name);
      try { agentAction(saved.name, 'restart'); } catch (e) { console.error('account switch restart', saved.name, e); }
    };
    accountMoves.set(saved.name, setInterval(move, 1000));
    move();
  }
  saveOperation();
}
return { init, dispose, status, telegramIn, telegramButton, teamStatus, onTelegramChange, onUsage, onAccountChange, workspace: () => workspace, needsFolder: () => needsFolder, owner: () => tgOwner(), chatMediaRoots: chatImageRoots };
};


