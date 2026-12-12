const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const I = require('./vault-instructions.cjs');
const { create } = require('./memory.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-vi-'));
const rm = d => fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });

test('managed block: added at the end, refreshed in place, removed byte for byte; CRLF kept', () => {
  const ws = tmp();
  // A drive path only means a folder on Windows; elsewhere the same check runs with a POSIX vault path.
  const win = process.platform === 'win32', R1 = win ? 'C:\\Beyin' : '/Users/ornek/Beyin', R2 = win ? 'D:\\Kasa' : '/Volumes/Kasa';
  const E1 = win ? 'C:/Beyin' : '/Users/ornek/Beyin', E2 = win ? 'D:/Kasa' : '/Volumes/Kasa', esc = x => x.replace(/[/.]/g, m => '\\' + m);
  try {
    const file = path.join(ws, 'CLAUDE.md'), mine = '# Proje\r\n\r\n@beyin/Core.md\r\nKendi satırım.\r\n';
    fs.writeFileSync(file, mine);
    assert.equal(I.writeBlock(file, I.block({ root: R1, project: 'demo' })), true);
    const text = fs.readFileSync(file, 'utf8');
    assert.ok(text.startsWith(mine.replace(/\r\n$/, '') + '\r\n\r\n<!-- dispatch-vault:start -->\r\n'));
    assert.match(text, new RegExp(esc(E1) + '\\/projeler\\/demo\\/ \\(Core\\.md')); assert.doesNotMatch(text.replace(/\r\n/g, ''), /\n/, 'all line ends stay CRLF');
    assert.equal(I.writeBlock(file, I.block({ root: R1, project: 'demo' })), false, 'same block: no write');
    fs.appendFileSync(file, 'Blokdan sonra yazdım.\r\n');
    I.writeBlock(file, I.block({ root: R2, project: 'demo' }));
    assert.match(fs.readFileSync(file, 'utf8'), new RegExp(esc(E2) + '\\/Ana\\/Core\\.md[\\s\\S]*<!-- dispatch-vault:end -->\\r\\nBlokdan sonra yazdım\\.\\r\\n$'));
    I.removeBlock(file);
    assert.equal(fs.readFileSync(file, 'utf8'), mine + 'Blokdan sonra yazdım.\r\n');
    const agents = path.join(ws, 'AGENTS.md');
    I.writeBlock(agents, I.block({ root: '/v', project: 'demo' }));
    assert.match(fs.readFileSync(agents, 'utf8'), /^<!-- dispatch-vault:start -->\n/);
    I.removeBlock(agents);
    assert.equal(fs.existsSync(agents), false, 'a file that only held the block goes');
  } finally { rm(ws); }
});

test('sync follows the settings: on with vault and instructionBlock, off removes it', () => {
  const root = tmp(), vault = path.join(root, 'Beyin'), ws = path.join(root, 'ws'), home = path.join(root, 'home');
  try {
    fs.mkdirSync(vault, { recursive: true }); fs.mkdirSync(ws, { recursive: true });
    fs.writeFileSync(path.join(ws, 'CLAUDE.md'), 'Benim.\n');
    const make = () => create({ globalDir: path.join(home, '.dispatch'), projectDir: path.join(ws, '.dispatch') });
    assert.deepEqual(I.sync(ws, make()), [], 'vault off: nothing written');
    make().saveSettings({ vaultEnabled: true, vaultPath: vault, instructionBlock: true, vaultProject: 'ornek' });
    let m = make();
    assert.deepEqual(I.sync(ws, m), ['CLAUDE.md', 'AGENTS.md']);
    assert.match(fs.readFileSync(path.join(ws, 'AGENTS.md'), 'utf8'), /projeler\/ornek\//);
    m.saveSettings({ instructionBlock: false }); m = make();
    assert.deepEqual(I.sync(ws, m), ['CLAUDE.md', 'AGENTS.md']);
    assert.equal(fs.readFileSync(path.join(ws, 'CLAUDE.md'), 'utf8'), 'Benim.\n');
    assert.equal(fs.existsSync(path.join(ws, 'AGENTS.md')), false);
    m.vault?.close();
  } finally { rm(root); }
});
