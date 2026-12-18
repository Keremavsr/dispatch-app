// Claude Code @imports in CLAUDE.md files: one reader for everything Dispatch does with them (the vault prompt's
// double-load guard reads them, the vault migration rewrites them). An import is "@<path>" at the start of a line
// or after whitespace, outside code fences; a space inside the path is written "\ ". A path is ~/..., absolute,
// or relative to the file it is in (a relative one must end in .md).
// Note: Claude Code's own handling of "\ " in import paths is not documented; the migration only writes such a
// path when the vault folder itself has a space in it.
const os = require('node:os');
const path = require('node:path');

const TOKEN = /(^|\s)@((?:\\ |[^\s`])+)/g;
const unescape = s => s.replace(/\\ /g, ' ');
// Every import in a text: { line, index (of "@"), length, raw (as written), file (resolved absolute path) }.
function imports(text, file, home = os.homedir()) {
  const out = []; let fence = false, offset = 0;
  for (const line of String(text).split(/(?<=\n)/)) {
    if (/^\s*(```|~~~)/.test(line)) fence = !fence;
    else if (!fence) for (const m of line.matchAll(TOKEN)) {
      const raw = m[2].replace(/[),.;]+$/, ''), p = unescape(raw);
      const rooted = /^~[\\/]/.test(p) || /^[A-Za-z]:[\\/]/.test(p) || p.startsWith('/') || p.startsWith('\\');
      if (!rooted && !/\.md$/i.test(p)) continue;
      const resolved = /^~[\\/]/.test(p) ? path.join(home, p.slice(2)) : path.isAbsolute(p) ? p : path.resolve(path.dirname(file), p);
      out.push({ index: offset + m.index + m[1].length, length: raw.length + 1, raw, file: resolved });
    }
    offset += line.length;
  }
  return out;
}
// "@<path>" for an absolute path: forward slashes, spaces escaped.
const format = p => `@${String(p).split(path.sep).join('/').replace(/ /g, '\\ ')}`;
// Replaces the imports for which to(file) returns a new absolute path; the rest of the text stays byte for byte.
function rewrite(text, file, home, to) {
  let out = '', at = 0;
  for (const i of imports(text, file, home)) { const next = to(i.file); if (!next) continue; out += text.slice(at, i.index) + format(next); at = i.index + i.length; }
  return out + text.slice(at);
}

module.exports = { imports, format, rewrite };
