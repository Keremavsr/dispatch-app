const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const teams = require('./teams.cjs');

test('teams: save, list, resolve, validation, and remove in temp workspace', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-teams-'));
  const ws = path.join(tmp, 'ws');
  const home = path.join(tmp, 'home');
  fs.mkdirSync(ws, { recursive: true });
  fs.mkdirSync(home, { recursive: true });
  const prevHome = process.env.DISPATCH_HOME;
  process.env.DISPATCH_HOME = home;

  const tpls = [
    { name: 'lead', description: 'Boss', provider: 'claude', model: 'default', extra: { role: 'boss' }, body: 'Lead prompt' },
    { name: 'coder', description: 'Writes code', provider: 'codex', model: 'gpt-6.1-sol', extra: {}, body: 'Coder prompt' },
  ];

  try {
    assert.throws(() => teams.save(ws, { name: '', boss: { template: 'lead' }, members: [] }, tpls), /name is required/i);
    assert.throws(() => teams.save(ws, { name: 't', boss: {}, members: [] }, tpls), /Choose a boss/i);
    assert.throws(
      () => teams.save(ws, { name: 't', boss: { template: 'lead' }, members: [{ name: 'boss', template: 'coder' }] }, tpls),
      /not a valid agent name/i
    );

    const file = teams.save(ws, {
      name: 'Alpha Squad',
      scope: 'project',
      description: 'Core team',
      boss: { template: 'lead', notes: 'Be concise' },
      members: [{ name: 'dev-1', template: 'coder' }],
    }, tpls);
    assert.ok(fs.existsSync(file));

    const listed = teams.list(ws);
    assert.equal(listed.length, 1);
    assert.equal(listed[0].scope, 'project');

    const resolved = teams.resolve(listed[0], tpls);
    assert.ok(resolved.boss.body.includes('Your team: Alpha Squad'));
    assert.ok(resolved.boss.body.includes('Be concise'));
    assert.equal(resolved.members.length, 1);
    assert.equal(resolved.members[0].name, 'dev-1');

    assert.throws(() => teams.remove(ws, path.join(tmp, 'outside.json')), /Not a team file/);
    assert.equal(teams.remove(ws, file), true);
    assert.equal(teams.list(ws).length, 0);
  } finally {
    if (prevHome === undefined) delete process.env.DISPATCH_HOME;
    else process.env.DISPATCH_HOME = prevHome;
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
