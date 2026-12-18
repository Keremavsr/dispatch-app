// Bellyflop updates on its own, apart from Dispatch releases. Its releases on GitHub are tagged bellyflop-vX.Y.Z (marked
// as pre-releases so they never count as Dispatch's latest) and carry bellyflop.exe. Dispatch ships one bundled copy
// (resources/bin, with bellyflop.version next to it); a newer release is downloaded to ~/.dispatch/tools/bellyflop as
// bellyflop-X.Y.Z.exe and used from the next start (the running exe is locked on Windows), so a tool fix needs no app release.
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');

const REPO = 'fatihacan1/dispatch-app';
const dir = () => path.join(process.env.DISPATCH_HOME || os.homedir(), '.dispatch', 'tools', 'bellyflop');
const stamp = () => path.join(dir(), 'current.json');
const parse = v => String(v || '').replace(/^bellyflop-v|^v/, '').split('.').map(n => Number(n) || 0);
const newer = (a, b) => { const x = parse(a), y = parse(b); for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0); return false; };

function bundledVersion(binDir) { try { return fs.readFileSync(path.join(binDir, 'bellyflop.version'), 'utf8').trim(); } catch { return '0.0.0'; } }
function installed() { try { const s = JSON.parse(fs.readFileSync(stamp(), 'utf8')); const file = path.join(dir(), s.file); return fs.existsSync(file) ? { version: s.version, file } : null; } catch { return null; } }

/** The exe to run: the downloaded one when it is newer than the bundled copy, else the bundled one (binDir/name), else ''. */
function pick(binDir, name) {
  const bundled = binDir && fs.existsSync(path.join(binDir, name)) ? path.join(binDir, name) : '';
  const got = installed();
  if (got && (!bundled || newer(got.version, bundledVersion(binDir)))) return got.file;
  return bundled;
}

/** Looks for a newer release and downloads it. Returns the new version, or '' when there is nothing new. */
async function check(binDir, fetchImpl = fetch) {
  if (process.platform !== 'win32') return '';
  const r = await fetchImpl(`https://api.github.com/repos/${REPO}/releases?per_page=30`, { headers: { accept: 'application/vnd.github+json' }, signal: AbortSignal.timeout(15000) });
  if (!r.ok) throw new Error(`Bellyflop update check failed (${r.status}).`);
  let best = null;
  for (const rel of await r.json()) {
    if (!/^bellyflop-v\d+\.\d+\.\d+$/.test(rel.tag_name || '') || rel.draft) continue;
    const asset = (rel.assets || []).find(a => a.name === 'bellyflop.exe');
    if (asset && (!best || newer(rel.tag_name, best.tag))) best = { tag: rel.tag_name, url: asset.browser_download_url };
  }
  if (!best) return '';
  const version = parse(best.tag).join('.');
  const have = installed();
  if (!newer(version, have?.version || bundledVersion(binDir)) ) return '';
  const d = await fetchImpl(best.url, { signal: AbortSignal.timeout(120000) });
  if (!d.ok) throw new Error(`Bellyflop download failed (${d.status}).`);
  const buf = Buffer.from(await d.arrayBuffer());
  if (buf.length < 100000 || buf.subarray(0, 2).toString() !== 'MZ') throw new Error('The downloaded Bellyflop is not a program.');
  fs.mkdirSync(dir(), { recursive: true });
  const name = `bellyflop-${version}.exe`;
  fs.writeFileSync(path.join(dir(), name + '.part'), buf);
  fs.renameSync(path.join(dir(), name + '.part'), path.join(dir(), name));
  fs.writeFileSync(stamp(), JSON.stringify({ version, file: name }));
  for (const f of fs.readdirSync(dir())) if (/^bellyflop-.*\.exe$/.test(f) && f !== name) { try { fs.rmSync(path.join(dir(), f)); } catch {} } // old ones may still be running
  return version;
}

module.exports = { pick, check, bundledVersion, installed, newer };
