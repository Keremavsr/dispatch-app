// Transcripts (activity.cjs ↔ back/activity.rs): tool rows, the four CLIs' transcript lines, and watchers on real files.
const { test, assert, fs, path, old, rust, js, same, temp } = require('./common.cjs');
const DATA = temp();
process.env.XDG_DATA_HOME = DATA; // OpenCode's database, for both sides (the Rust side starts with this environment)
const a = old('activity.cjs');
const { DatabaseSync } = require('node:sqlite');
// The old clip cut a letter outside the basic plane in half (a lone surrogate); Rust keeps whole letters.
const whole = v => JSON.parse(JSON.stringify(v).replace(/\\ud[89ab][0-9a-f]{2}(?!\\ud[c-f])/gi, ''));
const sleep = ms => new Promise(r => setTimeout(r, ms));

// ── a tiny protobuf writer for Antigravity's steps ──
const varint = n => { const b = []; do { let x = n % 128; n = Math.floor(n / 128); if (n) x |= 128; b.push(x); } while (n); return Buffer.from(b); };
const str = (f, s) => { const v = Buffer.isBuffer(s) ? s : Buffer.from(s); return Buffer.concat([varint(f * 8 + 2), varint(v.length), v]); };
const msg = (f, ...kids) => str(f, Buffer.concat(kids));
const int = (f, v) => Buffer.concat([varint(f * 8), varint(v)]);
const b64 = b => Buffer.from(b).toString('base64');

const TOOLS = [
  ['Edit', { file_path: 'a.ts', old_string: 'x\ny', new_string: 'z' }],
  ['MultiEdit', { file_path: 'b', edits: [{ old_string: 'a', new_string: 'b' }, { old_string: '', new_string: 'c\r\nd\n' }] }],
  ['replace_file_content', { TargetFile: 'c', ReplacementChunks: [{ TargetContent: 'q', ReplacementContent: 'w' }] }],
  ['apply_patch', '*** Begin Patch\n*** Update File: src/x.rs\n-old\n+new\n*** Add File: y.md\n+hi\n*** End Patch'],
  ['apply_patch', { input: '*** Begin Patch\n*** Delete File: z\n*** End Patch' }],
  ['str_replace_based_edit_tool', { path: 'p', old_str: 'o', new_str: 'n' }],
  ['Write', { file_path: 'n.txt', content: 'one\ntwo\n' }], ['write_to_file', { TargetFile: 't', CodeContent: '' }],
  ['Bash', { command: 'npm test', description: 'Run   the\ttests' }], ['Bash', { command: 'a '.repeat(200) }],
  ['shell', { command: ['bash', '-lc', 'ls -la'] }], ['shell', { command: ['powershell.exe', '-Command', 'dir'] }], ['shell', { command: ['git', 'status', null] }],
  ['BashOutput', { bash_id: 'b1' }], ['run_command', { CommandLine: 'cargo build' }], ['exec_command', '{"cmd":"echo hi"}'],
  ['Read', { file_path: 'r.md' }], ['Read', { file_path: '𝒳'.repeat(200) }], ['view_image', { path: 'i.png' }], ['ls', {}], ['list_dir', { DirectoryPath: 'd' }],
  ['Grep', { pattern: 'foo', path: 'src' }], ['grep_search', { Query: 'q', SearchPath: 's' }], ['Glob', { glob: 5 }],
  ['WebFetch', { url: 'https://x.test', prompt: 'p'.repeat(700) }], ['WebSearch', { query: 'what' }], ['read_url_content', { Url: 'https://u.test' }],
  ['Task', { description: 'd', prompt: 'do it', subagent_type: 'x' }], ['spawn_agent', { subagent_type: 'y' }],
  ['TodoWrite', { todos: [{ content: 'a', status: 'completed' }, { content: 'b', status: 'in_progress' }, { activeForm: 'c' }] }], ['update_plan', { plan: [{ step: 's', status: 'pending' }] }],
  ['mcp__x__y', { foo: 1, bar: [1, 'a'], raw: 'r' }], ['mcp__x__y', { foo: 1, bar: { a: null }, s: 'ğü' }], ['custom', 'not json'], ['custom', '[1,2]'], ['custom', '"str"'], ['custom', null],
  ['Other', { path: ['a', 'b'] }], ['Other', { url: 'https://o.test' }], ['Other', {}], ['MCP', { query: 7 }],
  ['exec', 'await tools.exec_command({ cmd: "ls \\"x\\" -la" })'], ['exec', "exec_command({cmd: 'echo \\'hi\\'\n'})"], ['exec', 'exec_command({ cmd: `multi\nline` })'],
  ['exec', 'view_image({ path: "p.png" })'], ['exec', 'tools.web.search()'], ['exec', 'print(1)'], ['exec', 'x *** Begin Patch\n*** Update File: a\n+1\n*** End Patch tail'],
  ['exec', 'exec_command({cmd: "unterminated \\" more'], ['exec', 'exec_command({cmd: "none'], ['exec', '*** Begin Patch\n+only\n'],
];

test('tool rows', async () => {
  for (const [name, input] of TOOLS) {
    await same('activity.describeTool', [name, input], () => a.describeTool(name, input));
    await same('activity.toolStep', [name, input, 'id1'], () => a.toolStep(name, input, 'id1'), whole);
  }
  await same('activity.toolStep', ['Bash', { command: 'x' }, null], () => a.toolStep('Bash', { command: 'x' }, null));
});

const CLAUDE = [
  { type: 'user', message: { content: 'hello' } }, { type: 'user', message: { content: [{ type: 'text', text: '[Request interrupted by user]' }] } },
  { type: 'user', message: { content: '  <command-name>/model</command-name>' } }, { type: 'user', message: { content: '<task-notification>x' } },
  { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 't1', content: [{ type: 'text', text: 'ok' }, { type: 'image' }] }, { type: 'tool_result', tool_use_id: 't2', is_error: true, content: '{"output":"bad"}' }] } },
  { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 't3', content: 'x'.repeat(7000) }, { type: 'text', text: 'and' }] } },
  { type: 'user', isMeta: true, message: { content: 'meta' } }, { type: 'user', isSidechain: true, message: { content: 'side' } },
  { type: 'system', subtype: 'compact_boundary' },
  { type: 'assistant', message: { model: 'claude-x', usage: { input_tokens: 10, cache_read_input_tokens: 100, cache_creation_input_tokens: 5, output_tokens: 7 }, content: [{ type: 'thinking', thinking: 'hmm  deep\nthought' }, { type: 'text', text: ' interim ' }, { type: 'tool_use', id: 'u1', name: 'Bash', input: { command: 'ls' } }], stop_reason: 'tool_use' } },
  { type: 'assistant', message: { model: '<synthetic>', usage: { input_tokens: 1 }, content: [{ type: 'text', text: 'Done.' }, { type: 'text', text: 'Bye' }], stop_reason: 'end_turn' } },
  { type: 'assistant', message: { content: [{ type: 'tool_use', id: 'q1', name: 'AskUserQuestion', input: { questions: [{ question: 'Which?', header: 'H', options: [{ label: 'A', description: 'first' }, 'B', { label: '' }] }, { question: '', options: [{ label: 'x' }] }] } }], stop_reason: 'end_turn' } },
  { type: 'assistant', message: { content: [{ type: 'tool_use', id: 'q2', name: 'AskUserQuestion', input: '{"questions":[]}' }], stop_reason: 'end_turn' } },
  { type: 'assistant', message: { usage: { input_tokens: 0 }, content: [], stop_reason: 'stop_sequence' } },
  { type: 'assistant', message: { content: 'plain' } },
];
const CODEX = [
  { type: 'event_msg', payload: { type: 'task_started' } }, { type: 'event_msg', payload: { type: 'task_complete', last_agent_message: ' All done ' } },
  { type: 'event_msg', payload: { type: 'turn_aborted', error: { message: 'boom ' } } },
  { type: 'event_msg', payload: { type: 'token_count', info: { last_token_usage: { input_tokens: 50, cached_input_tokens: 80, output_tokens: 3 }, total_token_usage: { input_tokens: 500 }, model_context_window: 272000 } } },
  { type: 'event_msg', payload: { type: 'agent_reasoning', text: 'thinking...' } }, { type: 'event_msg', payload: { type: 'agent_message', message: ' hi ' } },
  { type: 'response_item', payload: { type: 'reasoning', summary: [] } }, { type: 'response_item', payload: { type: 'reasoning', summary: [{ text: 'x' }] } }, { type: 'response_item', payload: { type: 'reasoning', summary: 7 } },
  { type: 'response_item', payload: { type: 'function_call', name: 'shell', arguments: '{"command":["bash","-lc","ls"]}', call_id: 'c1' } },
  { type: 'response_item', payload: { type: 'custom_tool_call', name: 'exec', input: 'exec_command({cmd:"ls"})', call_id: 'c2' } },
  { type: 'response_item', payload: { type: 'function_call_output', call_id: 'c1', output: 'Script completed\nWall time 0.4 seconds\nOutput:\nfine' } },
  { type: 'response_item', payload: { type: 'custom_tool_call_output', call_id: 'c2', output: [{ type: 'input_text', text: 'Process exited with code 2' }] } },
  { type: 'response_item', payload: { type: 'function_call_output', call_id: 'c3', output: '{"output":"Error: no"}' } },
];

test('transcript lines', async () => {
  for (const o of CLAUDE) { await same('activity.parseClaude', [o], () => a.parseClaude(o)); await same('activity.claudeLive', [o], () => a.claudeLive(o)); }
  for (const o of [{ type: 'permission-mode', permissionMode: 'plan' }, { type: 'assistant', effort: 'high', message: { model: 'claude-opus' } }, { type: 'user', message: { content: '<local-command-stdout>Set effort level to max</local-command-stdout>' } },
    { type: 'user', message: { content: [{ type: 'text', text: '<local-command-stdout>Set model to Opus (claude-opus-5-5)' }] } }, { type: 'user', permissionMode: 'default', message: { content: 'x' } }, { type: 'user', isMeta: true, permissionMode: 'x', message: { content: '' } }])
    await same('activity.claudeLive', [o], () => a.claudeLive(o));
  for (const o of CODEX) await same('activity.parseCodex', [o], () => a.parseCodex(o));
});

test('questions, Antigravity and OpenCode pieces', async () => {
  const qs = [{ question: 'One?', header: 'O', options: [{ label: 'a' }, { label: 'b' }] }, { question: 'Many?', multiSelect: true, options: [{ label: 'x' }, { label: 'y' }, { label: 'z' }] }];
  for (const ans of [[{ picks: [1] }, { picks: [2, 0, 2, 9, '1'] }], [{ other: 'my\nown' }, { other: 'z', picks: [] }], [{ picks: [0] }, {}], [{}], [{ picks: [0] }, { other: 'o' }]])
    await same('activity.questionKeys', [qs, ans], () => a.questionKeys(qs, ans));
  const steps = [
    [14, msg(19, str(2, 'You are boss. You report to you'))], [101, Buffer.alloc(0)], [17, msg(24, msg(3, str(1, 'Quota reached ')))], [17, Buffer.from([0x08, 0x01])],
    [15, msg(20, str(1, 'Final answer'), str(3, 'pondering'))], [15, msg(20, str(1, 'Let me look'), msg(7, str(2, 'view_file'), str(3, '{"AbsolutePath":"C:/a.txt"}')), msg(7, str(2, 'run_command'), str(3, '{"CommandLine":"dir"}')))],
    [15, msg(20, str(1, 'half'), str(3, 't')), 6], [15, Buffer.from([0xff, 0xff])], [15, msg(20, str(1, 'hello'), int(2, 300))], [16, msg(20, str(1, 'x'))],
  ];
  for (const [t, p, st = 3] of steps) await same('activity.parseAgyStep', [t, b64(p), st], () => a.parseAgyStep(t, p, st));
  const meta = Buffer.concat([str(1, 'file:///D:/Kodlar/Peach%20Cord'), str(2, 'file:///C:/Users/x/Masa%C3%BCst%C3%BC/'), str(3, 'file:///bad%E0%A4%A')]);
  for (const cwd of ['D:\\Kodlar\\Peach Cord', 'd:/kodlar/peach cord/', 'C:\\Users\\x\\Masaüstü', 'C:\\Users\\x\\Masau\u0308stu\u0308', 'C:\\other'])
    await same('activity.agyMetaHasFolder', [b64(meta), cwd], () => a.agyMetaHasFolder(meta, cwd));
  for (const [t, n] of [['You are x. \0You report to boss', 'x'], ['You are x. You report to boss', 'y'], ['no name here', 'z']]) await same('activity.agyMatchesAgent', [b64(Buffer.from(t)), n], () => a.agyMatchesAgent(Buffer.from(t), n));
  const gen = msg(1, msg(4, int(2, 120), int(5, 800), int(3, 40)), msg(9, msg(10, int(1, 950), int(4, 1000000))));
  for (const p of [[1, 4, 2], [1, 4, 5], [1, 9, 10, 4], [2], [1, 4, 9]]) await same('activity.pbNumber', [b64(gen), p], () => a.pbNumber(gen, p) ?? null);
  const now = 1e7;
  for (const s of [{}, { turn: true, screenState: 'loading' }, { turn: true, screenState: 'busy' }, { deliveredAt: now - 6000, screenState: 'idle', screenAt: now - 3000 }, { turn: true, spinAt: now - 1000 },
    { turn: true, atPrompt: true, eventAt: now - 30000, lastOutput: now - 25000 }, { turn: true, atPrompt: true, lastOutput: now - 1000 }])
    await same('activity.antigravityWorking', [s, now], () => a.antigravityWorking(s, now));
  const parts = [{ id: 'p1', data: { type: 'reasoning', text: ' why ', time: { end: 1 } } }, { id: 'p2', data: { type: 'tool', tool: 'bash', state: { input: { command: 'ls' }, status: 'completed', output: 'files ' } } },
    { id: 'p3', data: { type: 'text', text: ' between ' } }, { id: 'p4', data: { type: 'text', text: 'syn', synthetic: true } }, { id: 'p5', data: { type: 'tool', tool: 'read', state: { input: {} } } },
    { id: 'p6', data: { type: 'tool', tool: 'edit', state: { input: { filePath: 'f', oldString: 'a', newString: 'b' }, status: 'error', error: 'nope' } } }];
  for (const [d, seen] of [[{ time: {} }, []], [{ time: { completed: 1 }, finish: 'tool-calls' }, ['p1']], [{ time: { completed: 1 }, finish: 'stop', tokens: { input: 5, output: 2, cache: { read: 10, write: 1 } }, modelID: 'm', cost: 0.25 }, []],
    [{ time: { completed: 1 }, error: { name: 'MessageAbortedError' } }, []], [{ time: { completed: 1 }, error: { name: 'APIError', data: { message: 'rate limit' } } }, ['p2', 'p2:done']], [{ time: { completed: 1 }, error: {} }, []]]) {
    const s = new Set(seen), out = a.parseOpencode(d, parts, s);
    assert.deepEqual((await rust('activity.parseOpencode', d, parts, seen)).value, JSON.parse(JSON.stringify({ out, seen: [...s].sort() })));
  }
});

test('transcript files: paths, recent steps, live settings', async () => {
  const acc = temp(), cwd = temp(), session = 'sess-1';
  await same('activity.claudeFile', [cwd, session, acc], () => a.claudeFile(cwd, session, acc));
  await same('activity.claudeFile', ['C:\\Proje 𝒳\\ğ', 's', acc], () => a.claudeFile('C:\\Proje 𝒳\\ğ', 's', acc));
  const cf = a.claudeFile(cwd, session, acc); fs.mkdirSync(path.dirname(cf), { recursive: true });
  const lines = [{ type: 'permission-mode', permissionMode: 'acceptEdits' }, ...CLAUDE.map((o, i) => ({ ...o, timestamp: `2026-01-0${1 + (i % 9)}T00:00:00Z` })), { type: 'assistant', effort: 'low', message: { model: 'claude-y', content: [] } }];
  fs.writeFileSync(cf, lines.map(o => JSON.stringify(o)).join('\n') + '\nnot json\n');
  for (const limit of [120, 3, 0]) await same('activity.readSteps', [{ provider: 'claude', cwd, session, accountDir: acc, limit }], () => a.readSteps({ provider: 'claude', cwd, session, accountDir: acc, limit }));
  await same('activity.lastLive', [cf], () => a.lastLive(cf));
  const day = path.join(acc, 'sessions', '2026', '01', '02'); fs.mkdirSync(day, { recursive: true });
  fs.writeFileSync(path.join(day, 'rollout-2026-01-02T00-00-00-cx-9.jsonl'), CODEX.map(o => JSON.stringify(o)).join('\n'));
  await same('activity.readSteps', [{ provider: 'codex', session: 'cx-9', accountDir: acc }], () => a.readSteps({ provider: 'codex', session: 'cx-9', accountDir: acc }));
  await same('activity.readSteps', [{ provider: 'codex', session: 'none', accountDir: acc }], () => a.readSteps({ provider: 'codex', session: 'none', accountDir: acc }));
  // A new Codex session: the first rollout for this folder made after the start, in today's folder.
  const since = Date.now() - 1000, d = new Date(), today = path.join(acc, 'sessions', String(d.getFullYear()), String(d.getMonth() + 1).padStart(2, '0'), String(d.getDate()).padStart(2, '0'));
  fs.mkdirSync(today, { recursive: true });
  fs.writeFileSync(path.join(today, 'rollout-a-other.jsonl'), JSON.stringify({ type: 'session_meta', payload: { id: 'other', cwd: 'C:\\elsewhere', instructions: 'x'.repeat(70000) } }) + '\n');
  fs.writeFileSync(path.join(today, 'rollout-b-mine.jsonl'), JSON.stringify({ type: 'session_meta', payload: { id: 'mine', cwd } }) + '\n{}');
  await same('activity.newCodexFile', [cwd, since, acc], () => a.newCodexFile(cwd, since, acc));
});

test('Antigravity and OpenCode databases', async () => {
  const acc = temp(), cwd = temp(), conv = path.join(acc, 'conversations'); fs.mkdirSync(conv, { recursive: true });
  const db = new DatabaseSync(path.join(conv, 'c1.db'));
  db.exec('create table steps (idx integer, step_type integer, status integer, step_payload blob); create table trajectory_metadata_blob (id text, data blob); create table gen_metadata (idx integer, data blob)');
  const add = db.prepare('insert into steps values (?, ?, ?, ?)');
  [[0, 14, 3, msg(19, str(2, 'hi'))], [1, 15, 3, msg(20, str(3, 'think'), msg(7, str(2, 'list_dir'), str(3, '{"DirectoryPath":"x"}')))], [2, 15, 3, msg(20, str(1, 'Answer'))], [3, 15, 6, msg(20, str(1, 'cut'))], [4, 15, 3, null]].forEach(r => add.run(...r));
  db.close();
  await same('activity.readSteps', [{ provider: 'antigravity', session: 'c1', accountDir: acc }], () => a.readSteps({ provider: 'antigravity', session: 'c1', accountDir: acc }));
  fs.mkdirSync(path.join(DATA, 'opencode'), { recursive: true });
  const oc = new DatabaseSync(path.join(DATA, 'opencode', 'opencode.db'));
  oc.exec('create table session (id text, directory text, time_created integer, parent_id text); create table message (id text, session_id text, time_created integer, time_updated integer, data text); create table part (id text, message_id text, session_id text, time_created integer, data text)');
  oc.prepare('insert into session values (?, ?, ?, ?)').run('s1', cwd, 1, null);
  const m = oc.prepare('insert into message values (?, ?, ?, ?, ?)'), p = oc.prepare('insert into part values (?, ?, ?, ?, ?)');
  m.run('m1', 's1', 10, 10, JSON.stringify({ role: 'user' })); p.run('p0', 'm1', 's1', 10, JSON.stringify({ type: 'text', text: 'You are boss. You report to you' }));
  m.run('m2', 's1', 20, 20, JSON.stringify({ role: 'assistant', time: { completed: 1 }, finish: 'tool-calls', tokens: { input: 3, output: 1 } }));
  p.run('p1', 'm2', 's1', 21, JSON.stringify({ type: 'tool', tool: 'bash', state: { input: { command: 'ls' }, status: 'completed', output: 'ok' } })); p.run('p2', 'm2', 's1', 22, JSON.stringify({ type: 'text', text: 'checking' }));
  m.run('m3', 's1', 30, 30, JSON.stringify({ role: 'assistant', time: { completed: 1 }, finish: 'stop' })); p.run('p3', 'm3', 's1', 31, JSON.stringify({ type: 'text', text: 'Done' }));
  oc.close();
  for (const s of ['s1', 'nope']) {
    await same('activity.readSteps', [{ provider: 'local:x', session: s }], () => a.readSteps({ provider: 'local:x', session: s }));
    await same('activity.opencodeHas', [s], () => a.opencodeHas(s));
  }
});

/** One watcher on each side over the same files; `step` changes them; both must have seen the same things. */
async function watchBoth(opts, step) {
  const seen = [], stop = a.watch({ ...opts, onEvent: e => seen.push({ event: e }), onSession: id => seen.push({ session: id }), onUsage: u => seen.push({ usage: u }), onLive: l => seen.push({ live: l }) });
  const r = await rust('activity.watch', opts), got = [...r.value.seen];
  for (const s of step) { await s(); await sleep(1600); got.push(...(await rust('activity.poll', r.value.id)).value); }
  stop(); await rust('activity.stop', r.value.id);
  assert.deepEqual(got, JSON.parse(JSON.stringify(seen)), JSON.stringify(opts.provider));
  return got;
}

test('watchers', async () => {
  const acc = temp(), cwd = temp();
  // Claude, resumed: the end of the file gives usage and settings; then only the new lines.
  const cf = a.claudeFile(cwd, 'w1', acc); fs.mkdirSync(path.dirname(cf), { recursive: true });
  fs.writeFileSync(cf, [{ type: 'permission-mode', permissionMode: 'plan' }, CLAUDE[9]].map(o => JSON.stringify(o)).join('\n') + '\n');
  const got = await watchBoth({ provider: 'claude', cwd, session: 'w1', name: 'boss', accountDir: acc }, [
    () => fs.appendFileSync(cf, [CLAUDE[0], CLAUDE[4], CLAUDE[9]].map(o => JSON.stringify(o)).join('\n') + '\n' + JSON.stringify(CLAUDE[10]).slice(0, 30)),
    () => fs.appendFileSync(cf, JSON.stringify(CLAUDE[10]).slice(30) + '\n'),
  ]);
  assert.ok(got.length > 4);
  // Claude, a new session: the file appears later and is read from the top.
  const nf = a.claudeFile(cwd, 'w2', acc);
  await watchBoth({ provider: 'claude', cwd, session: 'w2', name: 'boss', accountDir: acc }, [() => fs.writeFileSync(nf, [CLAUDE[0], CLAUDE[10]].map(o => JSON.stringify(o)).join('\n') + '\n')]);
  // Codex without a session: its rollout shows up after the start.
  const d = new Date(), today = path.join(acc, 'sessions', String(d.getFullYear()), String(d.getMonth() + 1).padStart(2, '0'), String(d.getDate()).padStart(2, '0'));
  fs.mkdirSync(today, { recursive: true });
  await watchBoth({ provider: 'codex', cwd, name: 'c', accountDir: acc }, [() => fs.writeFileSync(path.join(today, 'rollout-z-new1.jsonl'), [{ type: 'session_meta', payload: { id: 'new1', cwd } }, ...CODEX].map(o => JSON.stringify(o)).join('\n') + '\n')]);
  // Antigravity, a new conversation that names its agent.
  const conv = path.join(acc, 'conversations'); fs.mkdirSync(conv, { recursive: true });
  const uri = 'file:///' + cwd.replace(/\\/g, '/').split('/').map(encodeURIComponent).join('/');
  let db;
  await watchBoth({ provider: 'antigravity', cwd, name: 'scout', accountDir: acc }, [
    () => { db = new DatabaseSync(path.join(conv, 'n1.db')); db.exec('create table steps (idx integer, step_type integer, status integer, step_payload blob); create table trajectory_metadata_blob (id text, data blob); create table gen_metadata (idx integer, data blob)');
      db.prepare('insert into trajectory_metadata_blob values (?, ?)').run('main', msg(1, str(3, uri)));
      db.prepare('insert into steps values (?, ?, ?, ?)').run(0, 14, 3, msg(19, str(2, 'You are scout. You report to boss')));
      db.prepare('insert into gen_metadata values (?, ?)').run(0, msg(1, msg(4, int(2, 10), int(5, 90), int(3, 4)))); },
    () => { const s = db.prepare('insert into steps values (?, ?, ?, ?)'); s.run(1, 15, 3, msg(20, str(1, 'Looking'), msg(7, str(2, 'view_file'), str(3, '{"AbsolutePath":"a"}')))); s.run(2, 15, 2, msg(20, str(1, 'running'))); },
    () => { db.prepare('update steps set status = 3 where idx = 2').run(); db.prepare('insert into steps values (?, ?, ?, ?)').run(3, 132, 6, null); db.close(); },
  ]);
  // OpenCode, a new session in this folder.
  const oc = () => new DatabaseSync(path.join(DATA, 'opencode', 'opencode.db')), t0 = Date.now();
  await watchBoth({ provider: 'opencode', cwd, name: 'boss' }, [
    () => { const o = oc(); o.prepare('insert into session values (?, ?, ?, ?)').run('s9', cwd, t0, null); o.prepare('insert into message values (?, ?, ?, ?, ?)').run('n1', 's9', t0, t0, JSON.stringify({ role: 'user' }));
      o.prepare('insert into part values (?, ?, ?, ?, ?)').run('q0', 'n1', 's9', t0, JSON.stringify({ type: 'text', text: 'You are boss. You report to you' })); o.close(); },
    () => { const o = oc(); o.prepare('insert into message values (?, ?, ?, ?, ?)').run('n2', 's9', t0 + 5, t0 + 5, JSON.stringify({ role: 'assistant', time: {}, tokens: { input: 9 } }));
      o.prepare('insert into part values (?, ?, ?, ?, ?)').run('q1', 'n2', 's9', t0 + 6, JSON.stringify({ type: 'tool', tool: 'bash', state: { input: { command: 'ls' }, status: 'running' } })); o.close(); },
    () => { const o = oc(); o.prepare('update message set data = ? where id = ?').run(JSON.stringify({ role: 'assistant', time: { completed: 1 }, finish: 'stop', tokens: { input: 9 } }), 'n2');
      o.prepare('update part set data = ? where id = ?').run(JSON.stringify({ type: 'tool', tool: 'bash', state: { input: { command: 'ls' }, status: 'completed', output: 'ok' } }), 'q1');
      o.prepare('insert into part values (?, ?, ?, ?, ?)').run('q2', 'n2', 's9', t0 + 7, JSON.stringify({ type: 'text', text: 'All good' })); o.close(); },
  ]);
});
