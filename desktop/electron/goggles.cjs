// goggles (github.com/fatihacan1/goggles): the small model Bellyflop uses to find controls in windows that draw their own
// interface. It is not in the installer (about 140 MB to download): its files come when the user asks for them on the Bellyflop page, into
// ~/.dispatch/tools/bellyflop/goggles, where bellyflop.exe looks for them. The runtime is ONNX Runtime with DirectML,
// which runs on any DirectX 12 graphics card and on the processor, so nobody has to install CUDA.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const crypto = require('node:crypto');
const { execFile } = require('node:child_process');

const dir = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch', 'tools', 'bellyflop', 'goggles');
// Fixed versions, checked by their SHA-256 before use.
const SOURCES = [
  { part: 'model.part', size: 114086593, sha256: '77ccaa723f83b8b5376ffc65567b7765f397117108ec7a82cb29041d4823653e', files: ['goggles-r6.onnx'],
    url: 'https://huggingface.co/fatihacan1/goggles/resolve/b6c80499e4aadfb8435eaebe37ade46cc0d7bb83/goggles-r6.onnx' },
  // a Python wheel is a plain zip that holds exactly the two DLLs needed
  { part: 'runtime.part', size: 25112253, sha256: '2f1031cb2281e5b27cca9efe0b9399317c7286e4d226f7a79d4ab79bbd94d19e', files: ['DirectML.dll', 'onnxruntime.dll'],
    zip: ['onnxruntime/capi/DirectML.dll', 'onnxruntime/capi/onnxruntime.dll', 'onnxruntime/LICENSE', 'onnxruntime/ThirdPartyNotices.txt'],
    url: 'https://files.pythonhosted.org/packages/60/53/2bd2696fac19cf8ca55496a0bcfe431f3aff9579eabbb0e231dc238acf6f/onnxruntime_directml-1.24.4-cp313-cp313-win_amd64.whl' },
];

let running = null, done = 0, error = '';
const missing = sources => sources.filter(s => s.files.some(f => !fs.existsSync(path.join(dir(), f))));

function status(sources = SOURCES) {
  const total = sources.reduce((n, s) => n + s.size, 0);
  return { ready: !missing(sources).length, busy: !!running, done, total, error };
}

async function fetchTo(source, fetchImpl) {
  const file = path.join(dir(), source.part);
  const res = await fetchImpl(source.url);
  if (!res.ok || !res.body) throw new Error(`The download answered ${res.status}.`);
  const hash = crypto.createHash('sha256');
  const out = fs.createWriteStream(file);
  const failed = new Promise((_, reject) => out.once('error', reject));
  failed.catch(() => {});
  const reader = res.body.getReader();
  try {
    for (;;) {
      // no data for a minute: the connection is dead
      let timer;
      const stalled = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('The download stopped. Check the connection and try again.')), 60000); });
      const { done: end, value } = await Promise.race([reader.read(), stalled, failed]).finally(() => clearTimeout(timer));
      if (end) break;
      hash.update(value);
      done += value.length;
      if (!out.write(value)) await Promise.race([new Promise(r => out.once('drain', r)), failed]);
    }
    await Promise.race([new Promise(r => out.end(r)), failed]);
  } catch (e) { reader.cancel().catch(() => {}); out.destroy(); throw e; }
  if (hash.digest('hex') !== source.sha256) throw new Error('A downloaded file was not the expected one and was thrown away. Try again.');
  return file;
}

function unzip(file, names, to) {
  // the tar that comes with Windows reads zip files; named in full so a tar from Git is not picked up
  const tar = path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe');
  return new Promise((resolve, reject) => execFile(tar, ['-xf', file, '-C', to, ...names], { windowsHide: true }, (e, _o, err) => e ? reject(new Error(`Could not unpack the runtime: ${err || e.message}`)) : resolve()));
}

/** Downloads what is missing. One download at a time; calling again while it runs waits for the same one. */
function ensure(sources = SOURCES, fetchImpl = fetch) {
  if (running) return running;
  const todo = missing(sources);
  error = '';
  sweep();
  if (!todo.length) return Promise.resolve();
  done = sources.filter(s => !todo.includes(s)).reduce((n, s) => n + s.size, 0);
  running = (async () => {
    fs.mkdirSync(dir(), { recursive: true });
    for (const s of todo) {
      const file = await fetchTo(s, fetchImpl);
      if (!s.zip) { fs.renameSync(file, path.join(dir(), s.files[0])); continue; }
      const tmp = fs.mkdtempSync(path.join(dir(), 'unpack-'));
      try {
        await unzip(file, s.zip, tmp);
        for (const name of s.zip) {
          const to = path.join(dir(), path.basename(name));
          if (!fs.existsSync(to)) fs.renameSync(path.join(tmp, name), to); // one that is there may be in use
        }
      } finally { fs.rmSync(tmp, { recursive: true, force: true }); }
    }
  })().catch(e => {
    error = e.cause?.code ? 'Could not reach the download. Check the connection and try again.' : e.message;
    throw new Error(error);
  }).finally(() => {
    running = null;
    for (const s of sources) try { fs.rmSync(path.join(dir(), s.part), { force: true }); } catch {}
  });
  return running;
}

/** Deletes the model and its runtime. An agent at work may have the runtime loaded: Windows does not delete such a file
 *  but lets it be renamed, so it is put aside and deleted later. */
function remove(sources = SOURCES) {
  if (running) throw new Error('goggles is still downloading.');
  error = ''; done = 0;
  for (const f of new Set(sources.flatMap(s => [...s.files, ...(s.zip || []).map(z => path.basename(z))]))) {
    const file = path.join(dir(), f);
    if (fs.existsSync(file)) fs.renameSync(file, `${file}.${Date.now()}.old`);
  }
  sweep();
}
function sweep() {
  let names = [];
  try { names = fs.readdirSync(dir()); } catch {}
  for (const n of names) if (n.endsWith('.old')) try { fs.rmSync(path.join(dir(), n), { force: true }); } catch {} // still in use: next time
}

module.exports = { dir, status, ensure, remove, SOURCES };
