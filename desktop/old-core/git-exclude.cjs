// Keeps a project's .dispatch folder (chats, operations, outputs, per-agent MCP configs with tokens) out of git.
// The line goes into .git/info/exclude: local to this clone, never committed, and the project's .gitignore stays untouched.
const fs = require('fs');
const path = require('path');

const LINE = '/.dispatch/';
const covers = text => text.split(/\r?\n/).some(l => /^\/?\.dispatch\/?$/.test(l.trim()));

// The git directory of a work tree: .git is a folder, or a file "gitdir: <path>" in worktrees and submodules.
function gitDir(root) {
  const dotGit = path.join(root, '.git');
  let stat;
  try { stat = fs.statSync(dotGit); } catch { return null; }
  if (stat.isDirectory()) return dotGit;
  const m = /^gitdir:\s*(.+)$/m.exec(fs.readFileSync(dotGit, 'utf8'));
  if (!m) return null;
  const dir = path.resolve(root, m[1].trim());
  // A linked worktree keeps info/exclude in the main repository (commondir).
  try { return path.resolve(dir, fs.readFileSync(path.join(dir, 'commondir'), 'utf8').trim()); } catch { return dir; }
}

/** Adds /.dispatch/ to info/exclude when root is a git work tree. Returns true when it wrote the line. */
function excludeDispatch(root) {
  try {
    const dir = gitDir(root);
    if (!dir) return false;
    const file = path.join(dir, 'info', 'exclude');
    const text = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '';
    if (covers(text)) return false;
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text + (text && !text.endsWith('\n') ? '\n' : '') + '# Dispatch: chats, operations and agent configs stay local\n' + LINE + '\n');
    return true;
  } catch { return false; }
}

module.exports = { excludeDispatch, gitDir };
