const test = require('node:test');
const assert = require('node:assert/strict');
const { lint, parseRuff } = require('./lint.cjs');

test('lint: parseRuff maps Ruff JSON diagnostics and severities', () => {
  const json = JSON.stringify([
    { code: 'F401', message: 'unused import', location: { row: 2, column: 8 }, end_location: { row: 2, column: 12 } },
    { code: 'F821', message: 'undefined name', location: { row: 5, column: 1 }, end_location: { row: 5, column: 4 } },
    { code: null, message: 'SyntaxError: expected :', location: { row: 1, column: 5 }, end_location: { row: 1, column: 6 } },
    { code: 'invalid-syntax', message: 'unexpected token', location: { row: 3, column: 1 }, end_location: { row: 3, column: 2 } },
  ]);
  const res = parseRuff(json);
  assert.equal(res.length, 4);
  assert.deepEqual(res[0], { line: 2, col: 8, endLine: 2, endCol: 12, message: 'unused import (F401)', severity: 'warning' });
  assert.equal(res[1].severity, 'error');
  assert.equal(res[2].severity, 'error');
  assert.equal(res[3].severity, 'error');
  assert.deepEqual(parseRuff('not-json'), []);
});

test('lint: non-Python files return [] without invoking ruff', async () => {
  assert.deepEqual(await lint(process.cwd(), 'app.ts', 'const x = 1;'), []);
  assert.deepEqual(await lint(process.cwd(), 'README.md', '# hi'), []);
});
