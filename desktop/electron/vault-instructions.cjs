// A managed block in a workspace's CLAUDE.md and AGENTS.md that points agents and sessions outside Dispatch
// at the vault. Only the text between the markers is Dispatch's; everything around it is left byte for byte.
// Adapted from avenoxai/avenoxbeyin (MIT), the managed AGENTS.md block of its installer; no code taken.
const fs = require('node:fs');
const path = require('node:path');

const START = '<!-- dispatch-vault:start -->', END = '<!-- dispatch-vault:end -->';
const FILES = ['CLAUDE.md', 'AGENTS.md'];
const slash = p => String(p).split(path.sep).join('/');

function block({ root, project, companionDir = 'Ana' }) {
  const v = slash(root), p = `projeler/${project}`;
  return [START,
    '## Memory vault (managed by Dispatch)',
    `This project's memory lives in one Markdown vault: ${v}`,
    `- Main notes, read first: ${v}/${companionDir}/Core.md, Kurallar.md, Last-Session.md, Threads.md`,
    `- This project: ${v}/${p}/ (Core.md, Kurallar.md, Kararlar.md, Olgular.md, Threads.md, Last-Session.md)`,
    `- Lessons and patterns from every project: ${v}/knowledge/dersler/ and ${v}/knowledge/kaliplar/`,
    '- A rule tagged [kapsam: x] applies only in project x.',
    'Write decisions, rules and the session card to these files, not to a memory of your own. Never write passwords, tokens or keys.',
    'Dispatch rewrites only the text between these markers.',
    END].join('\n');
}
const inner = new RegExp(`${START}[\\s\\S]*?${END}`);
const whole = new RegExp(`(\\r?\\n)\\r?\\n${START}[\\s\\S]*?${END}(\\r?\\n)?|^${START}[\\s\\S]*?${END}(\\r?\\n)?`);

// Adds the block at the end, or refreshes only the text between the markers; returns true when the file changed.
// The file text with the block in it (pure; cur null for a missing file).
function withBlock(cur, text) {
  const eol = cur && cur.includes('\r\n') ? '\r\n' : '\n', b = text.replace(/\n/g, eol);
  return cur == null || !cur.trim() ? b + eol : inner.test(cur) ? cur.replace(inner, () => b) : `${cur.replace(/(\r?\n)*$/, '')}${eol}${eol}${b}${eol}`;
}
function writeBlock(file, text) {
  let cur = null; try { cur = fs.readFileSync(file, 'utf8'); } catch {}
  const next = withBlock(cur, text);
  if (next === cur) return false;
  fs.writeFileSync(file, next);
  return true;
}
// Takes the block and the blank line before it out; a file left empty (Dispatch created it) is removed.
function removeBlock(file) {
  let cur; try { cur = fs.readFileSync(file, 'utf8'); } catch { return false; }
  if (!inner.test(cur)) return false;
  const next = whole.test(cur) ? cur.replace(whole, (m, lead) => lead || '') : cur.replace(inner, '');
  if (!next.trim()) fs.rmSync(file); else fs.writeFileSync(file, next);
  return true;
}
// On when the vault is on and the workspace asked for the block; otherwise any block is taken out.
function sync(workspace, memory) {
  const s = memory.settings(), on = !!(s.instructionBlock && memory.vault);
  const changed = [];
  for (const f of FILES) {
    const file = path.join(workspace, f);
    if (on ? writeBlock(file, block({ root: memory.vault.root, project: memory.vaultProject(), companionDir: memory.vault.companionDir })) : removeBlock(file)) changed.push(f);
  }
  return changed;
}

module.exports = { FILES, block, withBlock, writeBlock, removeBlock, sync, START, END };
