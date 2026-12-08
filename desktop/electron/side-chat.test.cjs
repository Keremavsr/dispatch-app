const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { create, command, parse } = require('./side-chat.cjs');

function withTempHome(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-side-chat-'));
  const before = process.env.DISPATCH_HOME;
  process.env.DISPATCH_HOME = dir;
  return Promise.resolve()
    .then(() => fn(dir))
    .finally(() => {
      if (before === undefined) delete process.env.DISPATCH_HOME;
      else process.env.DISPATCH_HOME = before;
      fs.rmSync(dir, { recursive: true, force: true });
    });
}

test('command builds claude, codex, and local CLI invocations', async () => {
  await withTempHome(dir => {
    // claude: first question vs follow-up + model/effort
    const first = command({ provider: 'claude', model: 'sonnet', effort: 'high', session: '', text: 'hi' });
    assert.equal(first.cmd, 'claude');
    assert.match(first.session, /^[0-9a-f-]{36}$/i);
    assert.ok(first.args.includes('--session-id'));
    assert.equal(first.args[first.args.indexOf('--session-id') + 1], first.session);
    assert.ok(first.args.includes('--append-system-prompt'));
    const toolsIdx = first.args.indexOf('--tools');
    assert.notEqual(toolsIdx, -1);
    assert.equal(first.args[toolsIdx + 1], '');
    assert.equal(first.args.includes('--resume'), false);
    assert.equal(first.args[first.args.indexOf('--model') + 1], 'sonnet');
    assert.equal(first.args[first.args.indexOf('--effort') + 1], 'high');

    const follow = command({ provider: 'claude', model: 'sonnet', effort: 'low', session: first.session, text: 'more' });
    assert.equal(follow.cmd, 'claude');
    assert.equal(follow.session, first.session);
    assert.equal(follow.args[follow.args.indexOf('--resume') + 1], first.session);
    assert.equal(follow.args.includes('--session-id'), false);
    assert.equal(follow.args.includes('--append-system-prompt'), false);

    // codex: first question vs follow-up
    const c1 = command({ provider: 'codex', model: 'gpt-5', effort: 'medium', session: '', text: 'q1' });
    assert.equal(c1.cmd, 'codex');
    assert.deepEqual(c1.args.slice(0, 4), ['exec', '--sandbox', 'read-only', '-C']);
    assert.equal(c1.args[4], path.join(dir, '.dispatch', 'side-chat'));
    assert.equal(c1.args[c1.args.indexOf('-m') + 1], 'gpt-5');
    assert.equal(c1.args[c1.args.indexOf('-c') + 1], 'model_reasoning_effort="medium"');

    const c2 = command({ provider: 'codex', model: '', effort: '', session: 'thr-1', text: 'q2' });
    assert.equal(c2.cmd, 'codex');
    assert.deepEqual(c2.args.slice(0, 3), ['exec', 'resume', 'thr-1']);

    // local: throws when missing, otherwise disables bash and returns opencode run
    assert.throws(() => command({ provider: 'local', model: 'missing', session: '', text: 'hi' }, { localAI: { read: () => null, envConfig: () => '{}' } }));
    const fakeLocalAI = {
      read: m => (m === 'local-qwen' ? { model: 'local-qwen', baseURL: 'http://127.0.0.1:8080/v1' } : null),
      envConfig: () => JSON.stringify({ provider: { 'dispatch-local': {} }, tools: { bash: true } }),
    };
    const l1 = command({ provider: 'local', model: 'local-qwen', session: '', text: 'hi' }, { localAI: fakeLocalAI });
    assert.equal(l1.cmd, 'opencode');
    assert.deepEqual(l1.args.slice(0, 5), ['run', '--format', 'json', '-m', 'dispatch-local/local-qwen']);
    const cfg = JSON.parse(l1.env.OPENCODE_CONFIG_CONTENT);
    assert.equal(cfg.tools.bash, false);
  });
});

test('parse extracts deltas, sessions, and completion for claude, codex, and local', () => {
  assert.deepEqual(
    parse('claude', JSON.stringify({ type: 'stream_event', event: { type: 'content_block_delta', delta: { type: 'text_delta', text: 'hel' } } })),
    { delta: 'hel' }
  );
  assert.deepEqual(
    parse('claude', JSON.stringify({ type: 'result', result: 'hello', is_error: false })),
    { done: true, final: 'hello', error: '' }
  );
  assert.deepEqual(
    parse('claude', JSON.stringify({ type: 'result', result: 'boom', is_error: true })),
    { done: true, final: 'boom', error: 'boom' }
  );

  assert.deepEqual(
    parse('codex', JSON.stringify({ type: 'thread.started', thread_id: 'thr-9' })),
    { session: 'thr-9' }
  );
  assert.deepEqual(
    parse('codex', JSON.stringify({ type: 'item.completed', item: { type: 'agent_message', text: 'codex reply' } })),
    { delta: 'codex reply', block: true }
  );

  assert.deepEqual(
    parse('local', JSON.stringify({ type: 'text', sessionID: 's1', part: { text: 'hi' } })),
    { delta: 'hi', block: true, session: 's1' }
  );
});

test('create streams JSON lines from fake CLI script and preserves session on follow-up', async () => {
  await withTempHome(async dir => {
    const script = path.join(dir, 'fake-cli.js');
    const argvLog = path.join(dir, 'argv.jsonl');
    fs.writeFileSync(
      script,
      [
        'const fs = require("node:fs");',
        `fs.appendFileSync(${JSON.stringify(argvLog)}, JSON.stringify(process.argv.slice(2)) + "\\n");`,
        'console.log(JSON.stringify({ type: "thread.started", thread_id: "thr-42" }));',
        'console.log(JSON.stringify({ type: "item.completed", item: { type: "agent_message", text: "answer-" + process.argv[process.argv.length - 1] } }));',
      ].join('\n')
    );

    const events = [];
    const sc = create({
      resolve: () => ({ file: process.execPath, args: [script] }),
      send: (_ch, payload) => events.push(payload),
    });

    sc.choose({ provider: 'codex', model: 'gpt-5' });
    const askDone = () => new Promise(resolve => {
      const check = () => (events.some(e => e.done) ? resolve() : setTimeout(check, 15));
      check();
    });

    const first = sc.ask('first question');
    await askDone();
    const firstDone = events.find(e => e.id === first.id && e.done);
    assert.ok(firstDone);
    assert.equal(firstDone.error, '');
    assert.match(firstDone.text, /answer-/);
    assert.equal(sc.state().session, 'thr-42');

    events.length = 0;
    const second = sc.ask('second question');
    await askDone();
    const secondDone = events.find(e => e.id === second.id && e.done);
    assert.ok(secondDone);
    assert.equal(secondDone.text, 'answer-second question');

    const calls = fs.readFileSync(argvLog, 'utf8').trim().split('\n').map(l => JSON.parse(l));
    assert.equal(calls.length, 2);
    assert.deepEqual(calls[1].slice(0, 3), ['exec', 'resume', 'thr-42']);

    sc.reset();
    assert.equal(sc.state().session, '');
    assert.deepEqual(sc.state().messages, []);
  });
});
