const { test } = require('node:test');
const assert = require('node:assert/strict');
const { parseClaude, parseCodex } = require('./activity.cjs');
const line = (content, stop_reason, extra = {}) => ({ type: 'assistant', message: { content, stop_reason }, ...extra });
test('claude: text between tools is a step, the closing text is the reply', () => {
 assert.deepEqual(parseClaude(line([{ type: 'text', text: 'Looking at the tests.' }], 'tool_use')), { steps: [{ kind: 'text', text: 'Looking at the tests.' }] });
 const end = parseClaude(line([{ type: 'text', text: '## Done\n\n- a\n- b' }], 'end_turn'));
 assert.equal(end.turn, false); assert.equal(end.final, '## Done\n\n- a\n- b'); assert.deepEqual(end.steps, []);
 assert.deepEqual(parseClaude(line([{ type: 'tool_use', id: 'toolu_9', name: 'Bash', input: { command: 'npm test' } }], 'tool_use')).steps, [{ kind: 'tool', text: 'Bash · npm test', id: 'toolu_9', tool: 'Bash', act: 'run', target: 'npm test', detail: { command: 'npm test' } }]);
});
test('claude: slash commands, skill bodies and sub-agents do not start a turn', () => {
 assert.equal(parseClaude({ type: 'user', message: { content: '[Dispatch] message from you (id 1): hi' } }).turn, true);
 assert.equal(parseClaude({ type: 'user', message: { content: '<command-name>/model</command-name>' } }).turn, undefined);
 assert.equal(parseClaude({ type: 'user', isMeta: true, message: { content: [{ type: 'text', text: 'Base directory for this skill' }] } }).turn, undefined);
 assert.equal(parseClaude({ type: 'user', isSidechain: true, message: { content: 'sub-agent task' } }).turn, undefined);
 assert.equal(parseClaude({ type: 'user', message: { content: '[Request interrupted by user]' } }).turn, false);
 // A background task's notice starts no turn by itself (seen on resume: the agent showed as working for 27 min).
 assert.equal(parseClaude({ type: 'user', message: { content: '<task-notification>\n<task-id>b1</task-id>\n<status>stopped</status>' } }).turn, undefined);
});
test('codex: messages, turn start and the final reply', () => {
 assert.equal(parseCodex({ type: 'event_msg', payload: { type: 'task_started' } }).turn, true);
 assert.deepEqual(parseCodex({ type: 'event_msg', payload: { type: 'agent_message', message: 'Checking.' } }).steps, [{ kind: 'text', text: 'Checking.' }]);
 const end = parseCodex({ type: 'event_msg', payload: { type: 'task_complete', last_agent_message: 'All good.' } });
 assert.equal(end.turn, false); assert.equal(end.final, 'All good.');
});
test('claude: AskUserQuestion becomes a question the chat can answer, its tool result closes it', () => {
 const ask = parseClaude(line([{ type: 'tool_use', id: 'toolu_1', name: 'AskUserQuestion', input: { questions: [{ question: 'Pick a color', header: 'Color', multiSelect: false, options: [{ label: 'Red', description: 'warm' }, { label: 'Blue' }] }, { question: 'Toppings?', header: 'Toppings', multiSelect: true, options: [{ label: 'Cheese' }, { label: 'Olives' }, { label: 'Ham' }] }] } }], 'tool_use'));
 assert.equal(ask.ask.id, 'toolu_1'); assert.equal(ask.ask.questions.length, 2);
 assert.deepEqual(ask.ask.questions[0].options[0], { label: 'Red', description: 'warm' }); assert.equal(ask.ask.questions[1].multiSelect, true);
 assert.match(ask.steps[0].text, /^Asks you · Pick a color/);
 assert.deepEqual(parseClaude({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'toolu_1', content: 'answered' }] } }).answered, ['toolu_1']);
 // Multi-question AskUserQuestion with end_turn or stringified input still keeps the ask open (never marks turn=false).
 const endAsk = parseClaude(line([{ type: 'tool_use', id: 'toolu_2', name: 'AskUserQuestion', input: JSON.stringify({ questions: [{ question: 'Resend?', header: 'Resend', multiSelect: false, options: [{ label: 'A' }, { label: 'B' }] }, { question: 'Once $19?', header: 'Once $19', multiSelect: false, options: [{ label: 'C' }, { label: 'D' }] }, { question: 'Paddle?', header: 'Paddle', multiSelect: false, options: [{ label: 'E' }, { label: 'F' }] }] }) }], 'end_turn'));
 assert.equal(endAsk.turn, undefined);
 assert.equal(endAsk.ask.id, 'toolu_2');
 assert.equal(endAsk.ask.questions.length, 3);
});
test('question keys: a number per single choice, toggles then Submit for several, own text in "Type something"', () => {
 const { questionKeys } = require('./activity.cjs');
 const D = '\x1b[B';
 const qs = [{ question: 'Color', multiSelect: false, options: [{ label: 'Red' }, { label: 'Green' }, { label: 'Blue' }] }, { question: 'Toppings', multiSelect: true, options: [{ label: 'Cheese' }, { label: 'Olives' }, { label: 'Ham' }] }];
 assert.deepEqual(questionKeys(qs, [{ picks: [2] }, { picks: [0, 2] }]), [['3'], ['1', '3', D, D, D, D, '\r']]);
 assert.deepEqual(questionKeys(qs, [{ picks: [], other: 'Purple\nsky' }, { picks: [1], other: 'Pineapple' }]), [[D, D, D, 'Purple sky', '\r'], ['2', D, D, D, 'Pineapple', D, '\r']]);
 assert.throws(() => questionKeys(qs, [{ picks: [] }, { picks: [0] }]), /Pick an answer/);
 assert.throws(() => questionKeys(qs, [{ picks: [7] }, { picks: [0] }]), /Pick an answer/);
});

// Antigravity steps are protobuf rows: a tiny encoder builds them (length-delimited fields only).
const { parseAgyStep, agyMatchesAgent, antigravityWorking } = require('./activity.cjs');
const pb = fields => Buffer.concat(fields.map(([f, v]) => {
  const body = Array.isArray(v) ? pb(v) : Buffer.from(v, 'utf8');
  const varint = n => { const out = []; do { let b = n & 0x7f; n >>>= 7; if (n) b |= 0x80; out.push(b); } while (n); return Buffer.from(out); };
  return Buffer.concat([varint(f * 8 + 2), varint(body.length), body]);
}));
test('antigravity: tool steps, text between them and the closing reply', () => {
 const tool = parseAgyStep(15, pb([[20, [[1, 'Checking the logs.'], [7, [[2, 'run_command'], [3, '{"CommandLine":"npm test"}']]]]]]));
 assert.equal(tool.turn, true);
 assert.deepEqual(tool.steps, [{ kind: 'text', text: 'Checking the logs.' }, { kind: 'tool', text: 'run_command · npm test', tool: 'run_command', act: 'run', target: 'npm test', detail: { command: 'npm test' } }]);
 const end = parseAgyStep(15, pb([[20, [[1, '## Done']]]]));
 assert.equal(end.turn, false); assert.equal(end.final, '## Done');
 assert.equal(parseAgyStep(14, pb([[19, [[2, 'hi']]]])).turn, true);
});
test('antigravity: a failed turn (quota reached) ends the turn and says why', () => {
 const e = parseAgyStep(17, pb([[24, [[3, [[1, 'Individual quota reached. Resets in 97h.'], [2, 'RESOURCE_EXHAUSTED (code 429)']]]]]]));
 assert.equal(e.turn, false); assert.equal(e.error, true);
 assert.equal(e.final, 'Antigravity error: Individual quota reached. Resets in 97h.');
});
test('antigravity: the first message names its agent even with the NULs newer agy versions store', () => {
 const msg = Buffer.from('Senior engineer. \0You are ui-theme. \0You report to boss. \0Squad', 'latin1');
 assert.equal(agyMatchesAgent(msg, 'ui-theme'), true);
 assert.equal(agyMatchesAgent(msg, 'ui-tree'), false);
 assert.equal(agyMatchesAgent(Buffer.from('a conversation the user started by hand'), 'ui-tree'), true);
});
test('antigravity: loading or signing in is not working; a delivered message or a real turn is', () => {
 const now = 100000;
 // Spinner while it signs in, no prompt on screen: nothing was asked yet.
 assert.equal(antigravityWorking({ spinAt: now - 100, atPrompt: false, lastOutput: now }, now), false);
 // A message went in: working right away, before the transcript shows the turn.
 assert.equal(antigravityWorking({ deliveredAt: now - 500, atPrompt: false, lastOutput: now }, now), true);
 // The transcript ended the turn after that message: idle again, even with the prompt box redrawn.
 assert.equal(antigravityWorking({ deliveredAt: now - 9000, turnEndAt: now - 1000, turn: false, spinAt: now - 100, lastOutput: now }, now), false);
 // A turn running with long thinking (spinner, no transcript lines): working.
 assert.equal(antigravityWorking({ turn: true, spinAt: now - 500, atPrompt: true, eventAt: now - 60000, lastOutput: now - 60000 }, now), true);
 // Stopped with Esc: the turn never ended in the transcript, but it is back at its prompt and quiet.
 assert.equal(antigravityWorking({ turn: true, atPrompt: true, eventAt: now - 30000, lastOutput: now - 25000 }, now), false);
});
// Windows drive paths only resolve on Windows; the macOS test below checks the same matching with /Users paths.
test('agy conversation folder: percent-encoded URIs, spaces and non-ASCII letters match', { skip: process.platform !== 'win32' }, () => {
  const { agyMetaHasFolder } = require('./activity.cjs');
  const meta = Buffer.concat([Buffer.from([0x0a, 0x30]), Buffer.from('file:///C:/Users/kerem/OneDrive/Masa%C3%BCst%C3%BC/Kerem%20CV'), Buffer.from([0x12, 0x05]), Buffer.from('file:///C:/Users/kerem/OneDrive/Masa%C3%BCst%C3%BC/Kerem%20CVz'), Buffer.from([0xff])]);
  assert.equal(agyMetaHasFolder(meta, 'C:/Users/kerem/OneDrive/Masaüstü/Kerem CV'), true);
  assert.equal(agyMetaHasFolder(meta, 'C:/Users/kerem/OneDrive/Masaüstü/Kerem'), false);
  assert.equal(agyMetaHasFolder(Buffer.from('\x0afile:///D:/Work/Dispatch\x12'), 'D:/Work/Dispatch'), true);
  assert.equal(agyMetaHasFolder(Buffer.from('\x0afile:///D:/Work/Dispatch2\x12'), 'D:/Work/Dispatch'), false);
});
test('agy conversation folder on macOS: percent-encoded URIs, spaces and non-ASCII letters match', { skip: process.platform === 'win32' }, () => {
  const { agyMetaHasFolder } = require('./activity.cjs');
  const meta = Buffer.concat([Buffer.from([0x0a, 0x30]), Buffer.from('file:///Users/kerem/Masa%C3%BCst%C3%BC/Kerem%20CV'), Buffer.from([0x12, 0x05]), Buffer.from('file:///Users/kerem/Masa%C3%BCst%C3%BC/Kerem%20CVz'), Buffer.from([0xff])]);
  assert.equal(agyMetaHasFolder(meta, '/Users/kerem/Masaüstü/Kerem CV'), true);
  assert.equal(agyMetaHasFolder(meta, '/Users/kerem/Masaüstü/Kerem'), false);
  assert.equal(agyMetaHasFolder(Buffer.from('\x0afile:///Users/dev/Work/Dispatch\x12'), '/Users/dev/Work/Dispatch'), true);
  assert.equal(agyMetaHasFolder(Buffer.from('\x0afile:///Users/dev/Work/Dispatch2\x12'), '/Users/dev/Work/Dispatch'), false);
});
test('agy: a conversation in a folder with a space and Turkish letters is found (chat no longer stuck on Thinking)', async () => {
  const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
  const { DatabaseSync } = require('node:sqlite');
  const { watch } = require('./activity.cjs');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'agy-'));
  const cwd = path.join(root, 'Masaüstü', 'Kerem CV'); fs.mkdirSync(cwd, { recursive: true });
  const conv = path.join(root, 'account', 'conversations'); fs.mkdirSync(conv, { recursive: true });
  // What agy writes: the folder as a percent-encoded URI in the metadata, the first user message as step type 14.
  const uri = 'file:///' + cwd.split(path.sep).join('/').split('/').map((s, i) => (i === 0 ? s : encodeURIComponent(s))).join('/');
  const db = new DatabaseSync(path.join(conv, 'c1.db'));
  db.exec('create table trajectory_metadata_blob (id text, data blob); create table steps (idx integer, step_type integer, status integer, step_payload blob)');
  db.prepare("insert into trajectory_metadata_blob values ('main', ?)").run(Buffer.concat([Buffer.from([0x0a, uri.length]), Buffer.from(uri), Buffer.from([0x12, 0x01, 0x7a])]));
  db.prepare('insert into steps values (0, 14, 3, ?)').run(Buffer.from('You are boss. You report to you'));
  db.close();
  let session = null;
  const stop = watch({ provider: 'antigravity', cwd, name: 'boss', accountDir: path.join(root, 'account'), onEvent: () => {}, onSession: id => { session = id; } });
  try { for (let i = 0; i < 30 && !session; i++) await new Promise(r => setTimeout(r, 100)); } finally { stop(); fs.rmSync(root, { recursive: true, force: true }); }
  assert.equal(session, 'c1');
});

test('opencode: steps once, tool calls go on, a stop is the reply, an abort is not', () => {
  const { parseOpencode } = require('./activity.cjs'), seen = new Set();
  const parts = [{ id: 'a', data: { type: 'reasoning', text: 'Let me look', time: { start: 1, end: 2 } } }, { id: 'b', data: { type: 'tool', tool: 'bash', state: { status: 'running', input: { command: 'git status' } } } }];
  const one = parseOpencode({ role: 'assistant', time: { created: 1 } }, parts, seen);
  assert.deepStrictEqual(one.steps.map(s => s.kind), ['thinking', 'tool']); assert.strictEqual(one.turn, true);
  assert.strictEqual(parseOpencode({ time: { created: 1, completed: 2 }, finish: 'tool-calls' }, parts, seen).steps.length, 0);
  const end = parseOpencode({ time: { created: 1, completed: 2 }, finish: 'stop', tokens: { input: 100, output: 5, cache: { read: 900, write: 0 } } }, [{ id: 'c', data: { type: 'text', text: 'Done.' } }], seen);
  assert.strictEqual(end.final, 'Done.'); assert.strictEqual(end.turn, false); assert.strictEqual(end.usage.used, 1000); assert.strictEqual(end.usage.cached, 900);
  const stop = parseOpencode({ time: { completed: 2 }, error: { name: 'MessageAbortedError' } }, [{ id: 'd', data: { type: 'text', text: 'half' } }], seen);
  assert.strictEqual(stop.interrupted, true); assert.strictEqual(stop.final, undefined);
  assert.match(parseOpencode({ time: { completed: 2 }, error: { name: 'APIError', data: { message: 'no balance' } } }, [], seen).final, /no balance/);
});
test('context usage from claude and codex lines, and numbers out of protobuf', () => {
  const { parseClaude, parseCodex, pbNumber } = require('./activity.cjs');
  const u = parseClaude({ type: 'assistant', message: { model: 'claude-x', content: [], usage: { input_tokens: 2, cache_creation_input_tokens: 1000, cache_read_input_tokens: 9000, output_tokens: 50 } } }).usage;
  assert.deepStrictEqual([u.used, u.cached, u.fresh, u.output], [10002, 9000, 1002, 50]);
  assert.strictEqual(parseClaude({ type: 'assistant', isSidechain: true, message: { content: [], usage: { input_tokens: 5 } } }).usage, undefined);
  const c = parseCodex({ type: 'event_msg', payload: { type: 'token_count', info: { last_token_usage: { input_tokens: 500, cached_input_tokens: 400, output_tokens: 9 }, total_token_usage: { input_tokens: 700, output_tokens: 20 }, model_context_window: 272000 } } }).usage;
  assert.deepStrictEqual([c.used, c.cached, c.window, c.session.output], [500, 400, 272000, 20]);
  // 1 { 4 { 2: 300 } }
  assert.strictEqual(pbNumber(Buffer.from([0x0a, 5, 0x22, 3, 0x10, 0xac, 0x02]), [1, 4, 2]), 300);
});

test('codex: newCodexFile and watch find and parse a rollout whose session_meta exceeds 64 KB', async () => {
  const fs = require('node:fs');
  const os = require('node:os');
  const path = require('node:path');
  const { newCodexFile, watch } = require('./activity.cjs');
  const accountDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-codex-meta-'));
  const cwd = path.join(accountDir, 'proj'); fs.mkdirSync(cwd, { recursive: true });
  try {
    const now = new Date();
    const dayDir = path.join(accountDir, 'sessions', String(now.getFullYear()), String(now.getMonth() + 1).padStart(2, '0'), String(now.getDate()).padStart(2, '0'));
    fs.mkdirSync(dayDir, { recursive: true });
    const file = path.join(dayDir, 'rollout-2026-12-09T00-00-00-bigmeta.jsonl');
    const pad = 'x'.repeat(70 * 1024);
    const meta = JSON.stringify({ type: 'session_meta', payload: { id: 'sess-big-meta', cwd, instructions: pad } });
    const msg = JSON.stringify({ type: 'event_msg', payload: { type: 'task_complete', last_agent_message: 'Parsed after big meta.' } });
    fs.writeFileSync(file, meta + '\n' + msg + '\n');
    const hit = newCodexFile(cwd, Date.now() - 1000, accountDir);
    assert.deepStrictEqual(hit, { file, id: 'sess-big-meta' });
    const lines = fs.readFileSync(hit.file, 'utf8').trim().split('\n').map(l => JSON.parse(l));
    assert.strictEqual(parseCodex(lines[1]).final, 'Parsed after big meta.');
  } finally {
    fs.rmSync(accountDir, { recursive: true, force: true });
  }
});

// ── Tool steps as chat rows: what each call did, and its result once it returns.
const { describeTool, parseOpencode } = require('./activity.cjs');
test('tool rows: an edit carries its diff and line counts', () => {
 const [step] = parseClaude(line([{ type: 'tool_use', id: 'toolu_e', name: 'Edit', input: { file_path: 'C:/app/src/App.tsx', old_string: 'const a = 1;\nconst b = 2;', new_string: 'const a = 3;' } }], 'tool_use')).steps;
 assert.equal(step.act, 'edit'); assert.equal(step.target, 'C:/app/src/App.tsx'); assert.equal(step.id, 'toolu_e');
 assert.equal(step.detail.diff, '-const a = 1;\n-const b = 2;\n+const a = 3;'); assert.equal(step.detail.added, 1); assert.equal(step.detail.removed, 2);
 const multi = describeTool('MultiEdit', { file_path: 'x.ts', edits: [{ old_string: 'a', new_string: 'b' }, { old_string: 'c', new_string: 'd' }] });
 assert.equal(multi.detail.diff, '-a\n+b\n@@\n-c\n+d');
 const write = describeTool('Write', { file_path: 'new.md', content: 'one\ntwo\n' });
 assert.equal(write.act, 'write'); assert.equal(write.detail.added, 2); assert.equal(write.detail.removed, 0);
});
test('tool rows: reads, searches, web and plans are named by what they touch', () => {
 assert.deepEqual(describeTool('Read', { file_path: 'a/b.ts' }), { act: 'read', target: 'a/b.ts', detail: { path: 'a/b.ts' } });
 assert.equal(describeTool('Grep', { pattern: 'TODO', path: 'src' }).target, 'TODO');
 assert.equal(describeTool('Glob', { pattern: '**/*.ts' }).act, 'search');
 assert.deepEqual(describeTool('WebFetch', { url: 'https://example.com/x' }).detail, { url: 'https://example.com/x' });
 assert.equal(describeTool('TodoWrite', { todos: [{ content: 'Write tests', status: 'completed' }, { content: 'Ship', status: 'pending' }] }).detail.text, '[x] Write tests\n[ ] Ship');
 // Antigravity passes its arguments as JSON text.
 assert.equal(describeTool('view_file', '{"AbsolutePath":"D:/p/readme.md"}').target, 'D:/p/readme.md');
 // Unknown tools (MCP) still get a row: the tool name and its arguments.
 const mcp = describeTool('mcp__dispatch__send', { to: 'boss', text: 'hi' });
 assert.equal(mcp.act, 'other'); assert.match(mcp.detail.text, /"to": "boss"/);
});
test('tool rows: claude tool results close their step, with the output and whether it failed', () => {
 const r = parseClaude({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 'toolu_9', content: [{ type: 'text', text: '3 passing' }] }, { type: 'tool_result', tool_use_id: 'toolu_8', is_error: true, content: 'Exit code 1\nboom' }] } });
 assert.deepEqual(r.results, [{ id: 'toolu_9', ok: true, output: '3 passing' }, { id: 'toolu_8', ok: false, output: 'Exit code 1\nboom' }]);
 assert.deepEqual(r.answered, ['toolu_9', 'toolu_8']); assert.equal(r.turn, undefined);
});
test('tool rows: codex shell calls, its exec scripts and their outputs', () => {
 const shell = parseCodex({ type: 'response_item', payload: { type: 'function_call', name: 'shell', call_id: 'c1', arguments: JSON.stringify({ command: ['bash', '-lc', 'npm test'] }) } }).steps[0];
 assert.equal(shell.act, 'run'); assert.equal(shell.target, 'npm test'); assert.equal(shell.id, 'c1');
 const run = parseCodex({ type: 'response_item', payload: { type: 'custom_tool_call', name: 'exec', call_id: 'c2', input: 'text((await tools.exec_command({cmd:`git status --short`})).output)' } }).steps[0];
 assert.equal(run.act, 'run'); assert.equal(run.target, 'git status --short');
 const patch = parseCodex({ type: 'response_item', payload: { type: 'custom_tool_call', name: 'exec', call_id: 'c3', input: 'await tools.apply_patch(`*** Begin Patch\n*** Update File: src/a.ts\n@@\n-old\n+new\n+more\n*** End Patch`)' } }).steps[0];
 assert.equal(patch.act, 'edit'); assert.equal(patch.target, 'src/a.ts'); assert.equal(patch.detail.added, 2); assert.equal(patch.detail.removed, 1);
 assert.match(patch.detail.diff, /-old\n\+new/);
 const out = parseCodex({ type: 'response_item', payload: { type: 'custom_tool_call_output', call_id: 'c2', output: [{ type: 'input_text', text: 'Script completed\nWall time 0.4 seconds\nOutput:\n' }, { type: 'input_text', text: ' M src/a.ts' }] } });
 assert.deepEqual(out.results, [{ id: 'c2', ok: true, output: 'M src/a.ts' }]);
 const failed = parseCodex({ type: 'response_item', payload: { type: 'function_call_output', call_id: 'c1', output: 'Exit code: 1\nWall time: 2s\nOutput:\nnpm ERR!' } });
 assert.equal(failed.results[0].ok, false);
});
test('tool rows: an opencode tool part gives its step first, then its result once, when it completes', () => {
 const seen = new Set();
 const running = parseOpencode({}, [{ id: 'p1', data: { type: 'tool', tool: 'bash', state: { status: 'running', input: { command: 'ls' } } } }], seen);
 assert.equal(running.steps[0].act, 'run'); assert.equal(running.results, undefined);
 const done = parseOpencode({}, [{ id: 'p1', data: { type: 'tool', tool: 'bash', state: { status: 'completed', input: { command: 'ls' }, output: 'a.txt' } } }], seen);
 assert.deepEqual(done.steps, []); assert.deepEqual(done.results, [{ id: 'p1', ok: true, output: 'a.txt' }]);
 assert.equal(parseOpencode({}, [{ id: 'p1', data: { type: 'tool', tool: 'bash', state: { status: 'completed', input: { command: 'ls' }, output: 'a.txt' } } }], seen).results, undefined);
});

test('claude: the transcript says which model, effort and permission mode the agent really runs with', () => {
  const { claudeLive } = require('./activity.cjs');
  assert.deepEqual(claudeLive({ type: 'permission-mode', permissionMode: 'bypassPermissions' }), { permission: 'bypassPermissions' });
  assert.deepEqual(claudeLive({ type: 'assistant', effort: 'high', message: { model: 'claude-opus-5-5', content: [] } }), { model: 'claude-opus-5-5', effort: 'high' });
  assert.equal(claudeLive({ type: 'assistant', message: { model: '<synthetic>', content: [] } }), null);
  assert.deepEqual(claudeLive({ type: 'user', message: { content: '<local-command-stdout>Set effort level to xhigh (saved as your default for new sessions)</local-command-stdout>' } }), { effort: 'xhigh' });
  assert.deepEqual(claudeLive({ type: 'user', message: { content: '<local-command-stdout>Set model to Sonnet 5.5 (claude-sonnet-5-5)</local-command-stdout>' } }), { model: 'claude-sonnet-5-5' });
  assert.equal(claudeLive({ type: 'assistant', isSidechain: true, message: { model: 'claude-haiku-5-5', content: [] } }), null);
});

test('claude: a resumed agent reads the newest of each setting from the end of its transcript', () => {
  const { lastLive } = require('./activity.cjs');
  const os = require('node:os'), path = require('node:path'), fs = require('node:fs');
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'live-')), 't.jsonl');
  fs.writeFileSync(file, [
    { type: 'permission-mode', permissionMode: 'default' },
    { type: 'assistant', effort: 'medium', message: { model: 'claude-sonnet-5-5', content: [] } },
    { type: 'permission-mode', permissionMode: 'bypassPermissions' },
    { type: 'user', message: { content: '<local-command-stdout>Set effort level to high (saved)</local-command-stdout>' } },
  ].map(x => JSON.stringify(x)).join('\n') + '\n');
  assert.deepEqual(lastLive(file), { effort: 'high', permission: 'bypassPermissions', model: 'claude-sonnet-5-5' });
});
