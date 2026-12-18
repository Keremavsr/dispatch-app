// One skip policy for everything that crawls a workspace (Files watcher, code index walk, quick-open fallback walk).
// Only watching and indexing use it: the Files panel tree still lists every folder.
const fs = require('node:fs');
const path = require('node:path');
const ignore = require('ignore');

// Unambiguous generated/vendored/tooling folders across ecosystems.
const ALWAYS = new Set([
  '.git', 'node_modules', 'bower_components', 'jspm_packages', '__pycache__', '.pytest_cache', '.mypy_cache', '.ruff_cache',
  '.tox', '.nox', '.venv', '.gradle', '.dart_tool', '.pub-cache', 'Pods', 'DerivedData', '.build', '.next', '.nuxt',
  '.svelte-kit', '.turbo', '.parcel-cache', '.vercel', '.angular', '.expo', '.terraform', '.serverless', '.cache', 'coverage',
  '.nyc_output', '.dispatch', '.myarmy', 'win-unpacked', 'win-unpacked.tmp', '.vs', '.idea', 'zig-cache', '.zig-cache', '_build',
  '.stack-work', 'dist-newstyle', 'elm-stuff', '.cargo', 'CMakeFiles',
]);
// Names a user may also give a real source folder: skipped only when gitignored or a build-tool marker proves output.
const AMBIGUOUS = new Set(['build', 'dist', 'out', 'release', 'target', 'bin', 'obj', 'vendor', 'lib', 'output', 'tmp']);

const CASE_INSENSITIVE = process.platform === 'win32' || process.platform === 'darwin';
const normName = name => CASE_INSENSITIVE ? name.toLowerCase() : name;
const ALWAYS_MATCH = CASE_INSENSITIVE ? new Set([...ALWAYS].map(s => s.toLowerCase())) : ALWAYS;
const AMBIGUOUS_MATCH = CASE_INSENSITIVE ? new Set([...AMBIGUOUS].map(s => s.toLowerCase())) : AMBIGUOUS;

const NEVER_KEEP = new Set(['.git', '.dispatch']);
const NEVER_KEEP_MATCH = CASE_INSENSITIVE ? new Set([...NEVER_KEEP].map(s => s.toLowerCase())) : NEVER_KEEP;

const findExact = (names, ...wanted) => wanted.find(w => names.has(normName(w))) || null;
const findExt = (names, ...exts) => {
  for (const n of names) {
    const l = n.toLowerCase();
    if (exts.some(e => l.endsWith(e))) return n;
  }
  return null;
};
const MARKERS = {
  target: n => findExact(n, 'Cargo.toml', 'pom.xml'),
  build: n => findExact(n, 'build.gradle', 'build.gradle.kts', 'CMakeLists.txt', 'package.json', 'setup.py', 'pubspec.yaml'),
  bin: n => findExt(n, '.csproj', '.fsproj', '.vbproj'),
  obj: n => findExt(n, '.csproj', '.fsproj', '.vbproj'),
  dist: n => findExact(n, 'package.json'),
  out: n => findExact(n, 'package.json'),
  release: n => findExact(n, 'package.json'),
  vendor: n => findExact(n, 'go.mod', 'composer.json'),
};

const TTL = 15000;

function normalizeEntries(list) {
  if (!Array.isArray(list)) return [];
  const out = [];
  const seen = new Set();
  for (const raw of list) {
    if (typeof raw !== 'string') continue;
    const clean = raw.trim().replace(/\\/g, '/').replace(/^\/+|\/+$/g, '').slice(0, 200);
    if (!clean) continue;
    const key = normName(clean);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(clean);
    if (out.length >= 200) break;
  }
  return out;
}

function normalizeIndexing(raw) {
  return {
    skip: normalizeEntries(raw && raw.skip),
    keep: normalizeEntries(raw && raw.keep),
  };
}

function createSkipper(root, { skip = [], keep = [] } = {}) {
  const ignoreCache = new Map();   // .gitignore path -> ignore() | null
  const listCache = new Map();     // dir -> { t, names:Set }
  const decided = new Map();       // absolute dir -> { t, reason }

  const skipNames = new Set(), skipPaths = new Set();
  for (const entry of normalizeEntries(skip)) {
    const k = normName(entry);
    if (k.includes('/')) skipPaths.add(k); else skipNames.add(k);
  }
  const keepNames = new Set(), keepPaths = new Set();
  for (const entry of normalizeEntries(keep)) {
    const k = normName(entry);
    if (k.includes('/')) keepPaths.add(k); else keepNames.add(k);
  }

  const names = dir => {
    const hit = listCache.get(dir);
    if (hit && Date.now() - hit.t < TTL) return hit.names;
    let set; try { set = new Set(fs.readdirSync(dir).map(normName)); } catch { set = new Set(); }
    listCache.set(dir, { t: Date.now(), names: set });
    return set;
  };

  /** True when a .gitignore on the way from the workspace root ignores this workspace-relative path (a trailing / marks a folder). */
  function gitignored(relative) {
    const parts = relative.split('/');
    let current = root;
    for (let i = 0; i < parts.length; i++) {
      const file = path.join(current, '.gitignore');
      if (!ignoreCache.has(file)) { try { ignoreCache.set(file, ignore().add(fs.readFileSync(file, 'utf8'))); } catch { ignoreCache.set(file, null); } }
      const rules = ignoreCache.get(file), sub = parts.slice(i).join('/');
      if (rules && sub && rules.ignores(sub)) return true;
      current = path.join(current, parts[i]);
    }
    return false;
  }

  function isKept(relDir) {
    const clean = relDir.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
    if (!clean) return false;
    const name = normName(path.posix.basename(clean));
    if (NEVER_KEEP_MATCH.has(name)) return false;
    return keepNames.has(name) || keepPaths.has(normName(clean));
  }

  function pathKept(relative) {
    const parts = relative.split(/[\\/]/).filter(Boolean);
    let acc = '';
    for (const part of parts) {
      acc = acc ? acc + '/' + part : part;
      if (isKept(acc)) return true;
    }
    return false;
  }

  /** Reason a folder is skipped ('always', 'gitignore', 'marker:<file>', 'user'), or null if not skipped. */
  function dirReason(relDir) {
    const clean = relDir.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
    if (!clean) return null;
    const abs = path.join(root, clean);
    const key = normName(abs);
    const hit = decided.get(key);
    if (hit && Date.now() - hit.t < TTL) return hit.reason;
    const name = normName(path.posix.basename(clean)), relNorm = normName(clean), parent = path.dirname(abs);
    let reason = null;
    if (NEVER_KEEP_MATCH.has(name)) reason = 'always';
    else if (keepNames.has(name) || keepPaths.has(relNorm)) reason = null;
    else if (skipNames.has(name) || skipPaths.has(relNorm)) reason = 'user';
    else if (name === 'venv') reason = fs.existsSync(path.join(abs, 'pyvenv.cfg')) ? 'marker:pyvenv.cfg' : null;
    else if (name === 'deps') reason = names(parent).has(normName('mix.exs')) ? 'marker:mix.exs' : null;
    else if (ALWAYS_MATCH.has(name)) reason = 'always';
    else if (AMBIGUOUS_MATCH.has(name)) {
      if (gitignored(clean + '/')) reason = 'gitignore';
      else {
        const marker = MARKERS[name] && MARKERS[name](names(parent));
        if (marker) reason = 'marker:' + marker;
      }
    }
    decided.set(key, { t: Date.now(), reason });
    return reason;
  }

  /** Decision for one folder given its workspace-relative path (posix). */
  function dirSkipped(relDir) {
    return dirReason(relDir) !== null;
  }

  /** True when any folder on a workspace-relative path (posix or native separators) is skipped. */
  function skipPath(relative) {
    const parts = relative.split(/[\\/]/).filter(Boolean);
    let acc = '';
    for (const part of parts) {
      acc = acc ? acc + '/' + part : part;
      const name = normName(part);
      // Only the cheap name test first: most segments are neither always-skipped nor ambiguous nor user-skipped.
      if (ALWAYS_MATCH.has(name) || AMBIGUOUS_MATCH.has(name) || name === 'venv' || name === 'deps' || skipNames.has(name) || skipPaths.has(normName(acc))) {
        if (dirSkipped(acc)) return true;
      }
    }
    return false;
  }

  function clear() { ignoreCache.clear(); listCache.clear(); decided.clear(); }

  return { skipPath, dirSkipped, dirReason, isKept, pathKept, gitignored, clear };
}

/** Returns the top 3 levels of folders currently skipped in this workspace as [{ path, reason }]. */
async function explain(root, opts = {}) {
  if (!root) return [];
  const skipper = createSkipper(root, opts);
  const results = [];
  const queue = [{ rel: '', depth: 0 }];
  while (queue.length && results.length < 300) {
    const { rel, depth } = queue.shift();
    let entries;
    try {
      entries = await fs.promises.readdir(path.join(root, rel), { withFileTypes: true });
    } catch {
      continue;
    }
    entries.sort((a, b) => a.name.localeCompare(b.name));
    for (const e of entries) {
      if (!e.isDirectory()) continue;
      const childRel = rel ? rel + '/' + e.name : e.name;
      const reason = skipper.dirReason(childRel);
      if (reason) {
        results.push({ path: childRel, reason });
        if (results.length >= 300) break;
      } else if (depth + 1 < 3) {
        queue.push({ rel: childRel, depth: depth + 1 });
      }
    }
  }
  return results;
}

const MARKER_FILES = new Set([
  'package.json', 'cargo.toml', 'pom.xml', 'build.gradle', 'build.gradle.kts',
  'cmakelists.txt', 'setup.py', 'pubspec.yaml', 'go.mod', 'composer.json', 'mix.exs', 'pyvenv.cfg',
]);
const MARKER_EXTS = ['.csproj', '.fsproj', '.vbproj'];
function isMarkerFile(name) {
  const l = String(name).toLowerCase();
  return MARKER_FILES.has(l) || MARKER_EXTS.some(e => l.endsWith(e));
}

module.exports = { createSkipper, explain, normalizeIndexing, ALWAYS, AMBIGUOUS, NEVER_KEEP, isMarkerFile };
