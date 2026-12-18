// The Rust core against the JavaScript one: the same questions, the same answers, the same files. node --test tests/parity/
const test = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), os = require('node:os'), path = require('node:path'), { spawn } = require('node:child_process');
const exe = process.env.DISPATCH_EXE || path.join(os.homedir(), '.cache/dispatch-native-target/debug/dispatch-native.exe');
// Both sides get a home of their own; nothing here reads or writes the user's settings.
const temp = () => fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'parity ğ-')));
const HOME = temp();
Object.assign(process.env, { USERPROFILE: HOME, HOME, DISPATCH_HOME: HOME });
const old = f => require(path.join(__dirname, '../../../desktop/old-core', f));

let p, waiting = [], rest = '';
function rust(fn, ...args) {
  if (!p) {
    p = spawn(exe, ['--core']); p.stdout.setEncoding('utf8');
    p.stdout.on('data', d => { rest += d; const l = rest.split('\n'); rest = l.pop(); for (const x of l) waiting.shift().ok(JSON.parse(x)); });
    p.on('exit', c => { for (const w of waiting) w.no(new Error('the Rust side stopped, code ' + c)); waiting = []; });
  }
  return new Promise((ok, no) => { waiting.push({ ok, no }); p.stdin.write(JSON.stringify({ fn, args }) + '\n'); });
}
test.after(() => { p?.stdin.end(); fs.rmSync(HOME, { recursive: true, force: true }); });

const js = async fn => { try { return { value: JSON.parse(JSON.stringify((await fn()) ?? null)) }; } catch (e) { return { error: e.message }; } };
const same = async (name, args, fn, tidy = x => x) => assert.deepEqual(tidy(await rust(name, ...args)), tidy(await js(fn)), `${name} ${JSON.stringify(args).slice(0, 200)}`);
/** Every file under a folder with its text. */
const files = d => Object.fromEntries((fs.existsSync(d) ? fs.readdirSync(d, { recursive: true }) : []).filter(f => fs.statSync(path.join(d, f)).isFile()).sort().map(f => [f, fs.readFileSync(path.join(d, f), 'utf8')]));
const put = (d, f, t = '') => { const to = path.join(d, f); fs.mkdirSync(path.dirname(to), { recursive: true }); fs.writeFileSync(to, t); return to; };
/** Two folders, one for each side: the answers (with the folder's name taken out) and the files they leave are the same. */
function pair(kept = () => true) {
  const A = temp(), B = temp(), esc = s => JSON.stringify(s).slice(1, -1);
  const tidy = v => { let t = JSON.stringify(v); for (const d of [path.join(__dirname, '../../assets/builtin-agents'), path.join(__dirname, '../../../desktop/old-core/builtin-agents')]) t = t.replaceAll(esc(d), '<builtin>'); for (const d of [A, B]) t = t.replaceAll(esc(d), '@').replaceAll(d.replaceAll('\\', '/'), '@'); return JSON.parse(t); };
  const both = async (fn, args, call) => { const only = d => Object.fromEntries(Object.entries(files(d)).filter(([f]) => kept(f))), b = await rust(fn, ...args(B)), a = await js(() => call(A)); assert.deepEqual(tidy(b), tidy(a), `${fn} ${JSON.stringify(args('@')).slice(0, 200)}`); assert.deepEqual(only(B), only(A), 'files after ' + fn); return a; };
  return { A, B, tidy, both };
}
module.exports = { exe, test, assert, fs, os, path, old, rust, js, same, temp, files, put, pair, HOME };
