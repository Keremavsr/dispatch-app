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

const has = (names, ...wanted) => wanted.some(w => names.has(normName(w)));
const hasExt = (names, ...exts) => { for (const n of names) { const l = n.toLowerCase(); if (exts.some(e => l.endsWith(e))) return true; } return false; };
const MARKERS = {
  target: n => has(n, 'Cargo.toml', 'pom.xml'),
  build: n => has(n, 'build.gradle', 'build.gradle.kts', 'CMakeLists.txt', 'package.json', 'setup.py', 'pubspec.yaml'),
  bin: n => hasExt(n, '.csproj', '.fsproj', '.vbproj'),
  obj: n => hasExt(n, '.csproj', '.fsproj', '.vbproj'),
  dist: n => has(n, 'package.json'),
  out: n => has(n, 'package.json'),
  release: n => has(n, 'package.json'),
  vendor: n => has(n, 'go.mod', 'composer.json'),
};

const TTL = 15000;

function createSkipper(root) {
  const ignoreCache = new Map();   // .gitignore path -> ignore() | null
  const listCache = new Map();     // dir -> { t, names:Set }
  const decided = new Map();       // absolute dir -> { t, skip }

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

  /** Decision for one folder given its workspace-relative path (posix). */
  function dirSkipped(relDir) {
    const abs = path.join(root, relDir);
    const key = normName(abs);
    const hit = decided.get(key);
    if (hit && Date.now() - hit.t < TTL) return hit.skip;
    const name = normName(path.posix.basename(relDir)), parent = path.dirname(abs);
    let skip = false;
    if (name === 'venv') skip = fs.existsSync(path.join(abs, 'pyvenv.cfg'));
    else if (name === 'deps') skip = names(parent).has(normName('mix.exs'));
    else if (ALWAYS_MATCH.has(name)) skip = true;
    else if (AMBIGUOUS_MATCH.has(name)) skip = gitignored(relDir + '/') || !!(MARKERS[name] && MARKERS[name](names(parent)));
    decided.set(key, { t: Date.now(), skip });
    return skip;
  }

  /** True when any folder on a workspace-relative path (posix or native separators) is skipped. */
  function skipPath(relative) {
    const parts = relative.split(/[\\/]/).filter(Boolean);
    let acc = '';
    for (const part of parts) {
      acc = acc ? acc + '/' + part : part;
      const name = normName(part);
      // Only the cheap name test first: most segments are neither always-skipped nor ambiguous.
      if (ALWAYS_MATCH.has(name) || AMBIGUOUS_MATCH.has(name) || name === 'venv' || name === 'deps') { if (dirSkipped(acc)) return true; }
    }
    return false;
  }

  function clear() { ignoreCache.clear(); listCache.clear(); decided.clear(); }

  return { skipPath, dirSkipped, gitignored, clear };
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

module.exports = { createSkipper, ALWAYS, AMBIGUOUS, isMarkerFile };
