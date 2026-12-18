// Multi-account config directory management for Claude Code, Codex, and Antigravity.
const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

// Qoder keeps its login under a config root it takes as a flag (--config-dir). Antigravity, Gemini CLI, Copilot and
// OpenCode keep one login per computer (agy: the OS credential store, whatever its data dir), so they switch by
// signing out and in again instead (providers 'switch' action).
const PROVIDERS = ['claude', 'codex', 'qoder'];
const MAX_ACCOUNTS = 10;

const ENV_VARS = {
  claude: 'CLAUDE_CONFIG_DIR',
  codex: 'CODEX_HOME',
};

function defaultDir(provider, userHome = os.homedir()) {
  if (provider === 'claude') return process.env.CLAUDE_CONFIG_DIR || path.join(userHome, '.claude');
  if (provider === 'codex') return process.env.CODEX_HOME || path.join(userHome, '.codex');
  if (provider === 'qoder') return path.join(userHome, '.qoder');
  return '';
}

function envFor(provider, account) {
  if (!account || account.isDefault || account.id === 'default' || !account.dir) return {};
  const key = ENV_VARS[provider];
  if (!key) return {};
  return { [key]: account.dir };
}

// Command-line flags that point a CLI at an account (for CLIs without an environment variable for it).
function argsFor(provider, account) {
  if (!account || account.isDefault || account.id === 'default' || !account.dir) return [];
  if (provider === 'qoder') return ['--config-dir', account.dir];
  return [];
}

function dirFor(provider, account, userHome = os.homedir()) {
  return account?.dir || defaultDir(provider, userHome);
}

function linkOrCopyDir(src, dst) {
  try {
    if (!fs.existsSync(src) || !fs.statSync(src).isDirectory()) return;
    if (fs.existsSync(dst)) return;
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    try {
      fs.symlinkSync(src, dst, process.platform === 'win32' ? 'junction' : 'dir');
      return;
    } catch {}
    fs.cpSync(src, dst, { recursive: true, force: false });
  } catch {}
}

function copyFileIfExists(src, dst) {
  try {
    if (!fs.existsSync(src) || !fs.statSync(src).isFile()) return;
    if (fs.existsSync(dst)) return;
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    fs.copyFileSync(src, dst);
  } catch {}
}

// Seed a new account directory with settings and skills from the default directory, never credentials or sessions.
function seedAccountDir(provider, srcDir, dstDir) {
  fs.mkdirSync(dstDir, { recursive: true });
  if (!srcDir || path.resolve(srcDir) === path.resolve(dstDir)) return;
  if (provider === 'claude') {
    for (const file of ['settings.json', 'settings.local.json', 'CLAUDE.md']) {
      copyFileIfExists(path.join(srcDir, file), path.join(dstDir, file));
    }
    for (const dir of ['skills', 'agents', 'commands']) {
      linkOrCopyDir(path.join(srcDir, dir), path.join(dstDir, dir));
    }
  } else if (provider === 'codex') {
    for (const file of ['config.toml', 'instructions.md', 'AGENTS.md']) {
      copyFileIfExists(path.join(srcDir, file), path.join(dstDir, file));
    }
    linkOrCopyDir(path.join(srcDir, 'skills'), path.join(dstDir, 'skills'));
  } else if (provider === 'qoder') {
    copyFileIfExists(path.join(srcDir, 'settings.json'), path.join(dstDir, 'settings.json'));
    for (const dir of ['skills', 'plugins']) linkOrCopyDir(path.join(srcDir, dir), path.join(dstDir, dir));
  } else if (provider === 'antigravity') {
    copyFileIfExists(path.join(srcDir, 'settings.json'), path.join(dstDir, 'settings.json'));
    linkOrCopyDir(path.join(srcDir, 'skills'), path.join(dstDir, 'skills'));
  }
}

// Whether an account dir holds a login: true / false, or null when it cannot be told from files (Claude on macOS keeps
// its token in the Keychain). A new account has no login until its login terminal finishes; making it active before
// that left Claude agents and the usage meter on an empty account.
function hasLogin(provider, dir) {
  if (!dir) return false;
  if (provider === 'claude') {
    try { return !!JSON.parse(fs.readFileSync(path.join(dir, '.credentials.json'), 'utf8'))?.claudeAiOauth?.accessToken; }
    catch { return process.platform === 'darwin' ? null : false; }
  }
  if (provider === 'codex') {
    try { const a = JSON.parse(fs.readFileSync(path.join(dir, 'auth.json'), 'utf8')); return !!(a?.tokens?.access_token || a?.tokens?.id_token || a?.OPENAI_API_KEY); }
    catch { return false; }
  }
  return null;
}

// Cheaply read email/plan from local CLI files without spending model quota.
function readAccountMeta(provider, dir) {
  if (!dir) return { email: '', plan: '' };
  if (provider === 'claude') {
    let email = '', plan = '';
    try { email = String(JSON.parse(fs.readFileSync(path.join(dir, '.claude.json'), 'utf8'))?.oauthAccount?.emailAddress || ''); } catch {}
    try { plan = String(JSON.parse(fs.readFileSync(path.join(dir, '.credentials.json'), 'utf8'))?.claudeAiOauth?.subscriptionType || ''); } catch {}
    return { email, plan };
  }
  if (provider === 'codex') {
    try {
      const auth = JSON.parse(fs.readFileSync(path.join(dir, 'auth.json'), 'utf8'));
      const token = auth.tokens?.id_token;
      if (!token) return { email: '', plan: '' };
      const claims = JSON.parse(Buffer.from(token.split('.')[1], 'base64url').toString('utf8'));
      const email = String(claims.email || claims['https://api.openai.com/profile']?.email || '');
      const plan = String(claims['https://api.openai.com/auth']?.chatgpt_plan_type || '');
      return { email, plan };
    } catch { return { email: '', plan: '' }; }
  }
  if (provider === 'antigravity') {
    try {
      const text = fs.readFileSync(path.join(dir, 'cli.log'), 'utf8');
      const all = [...text.matchAll(/authenticated successfully as (\S+@\S+)/g)];
      return { email: all.length ? all[all.length - 1][1] : '', plan: '' };
    } catch { return { email: '', plan: '' }; }
  }
  return { email: '', plan: '' };
}

// The CLIs keep each conversation under their config dir, so an agent moved to another account found no transcript to
// resume and started over ("I don't have the previous conversation"). Before such a start, copy the conversation from
// whichever account has it into the target account. Returns true when the target holds the conversation afterwards.
function findCodexRollout(dir, session) {
  const root = path.join(dir, 'sessions');
  const walk = (d, depth) => {
    let entries = [];
    try { entries = fs.readdirSync(d, { withFileTypes: true }); } catch { return null; }
    for (const e of entries) {
      const p = path.join(d, e.name);
      if (e.isFile() && e.name.endsWith('.jsonl') && e.name.includes(session)) return p;
      if (e.isDirectory() && depth < 4) { const hit = walk(p, depth + 1); if (hit) return hit; }
    }
    return null;
  };
  return walk(root, 0);
}
function carrySession(provider, { session, cwd, targetDir, sourceDirs = [] }) {
  if (!session || !targetDir) return false;
  try {
    if (provider === 'claude') {
      const rel = path.join('projects', path.resolve(cwd).replace(/[^a-zA-Z0-9]/g, '-'));
      const target = path.join(targetDir, rel, `${session}.jsonl`);
      // Newest copy wins: the account the agent ran on last has the latest turns.
      const sources = sourceDirs.filter(d => d && path.resolve(d) !== path.resolve(targetDir)).map(d => path.join(d, rel, `${session}.jsonl`)).filter(f => fs.existsSync(f));
      const newest = sources.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
      if (newest && (!fs.existsSync(target) || fs.statSync(newest).mtimeMs > fs.statSync(target).mtimeMs + 1000)) {
        fs.mkdirSync(path.dirname(target), { recursive: true });
        fs.copyFileSync(newest, target);
        // Subagent transcripts and tool results sit in a folder named after the session.
        const side = newest.slice(0, -'.jsonl'.length);
        if (fs.existsSync(side)) try { fs.cpSync(side, target.slice(0, -'.jsonl'.length), { recursive: true, force: true }); } catch {}
      }
      return fs.existsSync(target);
    }
    if (provider === 'codex') {
      if (findCodexRollout(targetDir, session)) return true;
      for (const d of sourceDirs) {
        if (!d || path.resolve(d) === path.resolve(targetDir)) continue;
        const hit = findCodexRollout(d, session);
        if (!hit) continue;
        const dst = path.join(targetDir, path.relative(d, hit));
        fs.mkdirSync(path.dirname(dst), { recursive: true });
        fs.copyFileSync(hit, dst);
        return true;
      }
      return false;
    }
  } catch {}
  return false;
}

function create(globalDir, { userHome = os.homedir() } = {}) {
  const file = path.join(globalDir, 'accounts.json');

  function readRaw() {
    try {
      const parsed = JSON.parse(fs.readFileSync(file, 'utf8'));
      return Array.isArray(parsed) ? parsed : [];
    } catch { return []; }
  }

  function writeRaw(items) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify(items, null, 2));
  }

  function normalizeAll(raw) {
    const out = [];
    for (const provider of PROVIDERS) {
      const defDir = defaultDir(provider, userHome);
      const mine = raw.filter(a => a && a.provider === provider && typeof a.id === 'string' && a.id);
      let def = mine.find(a => a.id === 'default');
      if (!def) {
        def = { provider, id: 'default', label: 'Default', dir: defDir, active: false, isDefault: true };
      } else {
        def = { ...def, provider, id: 'default', label: String(def.label || 'Default'), dir: defDir, isDefault: true };
      }
      const others = mine
        .filter(a => a.id !== 'default' && typeof a.dir === 'string' && a.dir)
        .slice(0, MAX_ACCOUNTS - 1)
        .map(a => ({
          provider,
          id: a.id,
          label: String(a.label || 'Account').slice(0, 40),
          dir: a.dir,
          active: !!a.active,
          email: typeof a.email === 'string' ? a.email : '',
          plan: typeof a.plan === 'string' ? a.plan : '',
        }));
      const group = [def, ...others];
      // An added account that never finished its login is not usable: fall back to Default.
      for (const a of others) if (a.active && hasLogin(provider, a.dir) === false) a.active = false;
      if (!group.some(a => a.active)) group[0].active = true;
      let seenActive = false;
      for (const a of group) {
        if (a.active && !seenActive) seenActive = true;
        else a.active = false;
      }
      out.push(...group);
    }
    return out;
  }

  function enrich(acc) {
    const meta = readAccountMeta(acc.provider, acc.dir);
    return {
      ...acc,
      email: meta.email || acc.email || '',
      plan: meta.plan || acc.plan || '',
    };
  }

  function list(provider) {
    const all = normalizeAll(readRaw());
    const filtered = provider ? all.filter(a => a.provider === provider) : all;
    return filtered.map(enrich);
  }

  function active(provider) {
    if (!PROVIDERS.includes(provider)) return null;
    const mine = list(provider);
    return mine.find(a => a.active) || mine[0] || null;
  }

  function get(provider, id) {
    if (!PROVIDERS.includes(provider)) return null;
    return list(provider).find(a => a.id === id) || null;
  }

  function add(provider, label) {
    if (!PROVIDERS.includes(provider)) throw new Error(`Provider ${provider} does not support multiple accounts.`);
    const all = normalizeAll(readRaw());
    const mine = all.filter(a => a.provider === provider);
    if (mine.length >= MAX_ACCOUNTS) throw new Error(`Maximum of ${MAX_ACCOUNTS} accounts per provider reached.`);
    const clean = String(label || '').trim().slice(0, 40) || `Account ${mine.length + 1}`;
    const id = 'acc-' + crypto.randomBytes(4).toString('hex');
    const dir = path.join(globalDir, 'accounts', provider, id);
    seedAccountDir(provider, defaultDir(provider, userHome), dir);
    // Stays inactive until its login succeeds (engine activates it when the login terminal ends signed in).
    const created = { provider, id, label: clean, dir, active: false, email: '', plan: '' };
    all.push(created);
    writeRaw(all);
    return enrich(created);
  }

  function activate(provider, id) {
    if (!PROVIDERS.includes(provider)) throw new Error(`Provider ${provider} does not support multiple accounts.`);
    const all = normalizeAll(readRaw());
    const target = all.find(a => a.provider === provider && a.id === id);
    if (!target) throw new Error('Account not found.');
    if (id !== 'default' && hasLogin(provider, target.dir) === false) throw new Error(`${target.label} is not signed in yet. Finish its login first.`);
    for (const a of all) if (a.provider === provider) a.active = a.id === id;
    writeRaw(all);
    return enrich(target);
  }

  function rename(provider, id, label) {
    if (!PROVIDERS.includes(provider)) throw new Error(`Provider ${provider} does not support multiple accounts.`);
    const clean = String(label || '').trim().slice(0, 40);
    if (!clean) throw new Error('Account name cannot be empty.');
    const all = normalizeAll(readRaw());
    const target = all.find(a => a.provider === provider && a.id === id);
    if (!target) throw new Error('Account not found.');
    target.label = clean;
    writeRaw(all);
    return list(provider);
  }

  function remove(provider, id) {
    if (!PROVIDERS.includes(provider)) throw new Error(`Provider ${provider} does not support multiple accounts.`);
    if (id === 'default') throw new Error('Default account cannot be removed.');
    const all = normalizeAll(readRaw());
    const target = all.find(a => a.provider === provider && a.id === id);
    if (!target) throw new Error('Account not found.');
    const next = all.filter(a => !(a.provider === provider && a.id === id));
    if (target.active) {
      const def = next.find(a => a.provider === provider && a.id === 'default');
      if (def) def.active = true;
    }
    writeRaw(next);
    // Only remove directories we created under globalDir/accounts.
    const accountsRoot = path.resolve(path.join(globalDir, 'accounts'));
    const targetDir = path.resolve(target.dir);
    if (targetDir.startsWith(accountsRoot + path.sep)) {
      try { fs.rmSync(targetDir, { recursive: true, force: true }); } catch {}
    }
    return list(provider);
  }

  function updateMeta(provider, id, { email, plan } = {}) {
    if (!PROVIDERS.includes(provider)) return;
    const all = normalizeAll(readRaw());
    const target = all.find(a => a.provider === provider && a.id === id);
    if (!target) return;
    let changed = false;
    if (typeof email === 'string' && email && target.email !== email) { target.email = email; changed = true; }
    if (typeof plan === 'string' && plan && target.plan !== plan) { target.plan = plan; changed = true; }
    if (changed) writeRaw(all);
  }

  return { list, active, get, add, activate, rename, remove, updateMeta };
}

module.exports = { PROVIDERS, MAX_ACCOUNTS, ENV_VARS, defaultDir, envFor, argsFor, dirFor, seedAccountDir, readAccountMeta, hasLogin, carrySession, create };
