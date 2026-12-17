// Self-update from GitHub Releases (fatihacan1/dispatch-app) with electron-updater. Only in the installed app:
// checks 8 s after start, every 30 minutes and when the window gets focus (at most every 10 minutes), downloads
// in the background; the version label in the bottom bar turns into an Update button when it is ready.
// Installing restarts Dispatch; chats and settings live in ~/.dispatch, untouched.
const { app } = require('electron');

// What changed, when the release carries a note (desktop/release-notes.md). Without one GitHub's own page text arrives as
// HTML, which is not meant for this window.
const noteOf = i => { const n = typeof i?.releaseNotes === 'string' ? i.releaseNotes.trim() : ''; return !n || /^</.test(n) || n === 'No content.' ? '' : n.slice(0, 8000); };

function create({ notify, onBeforeInstall = () => {} }) {
  const state = { current: app.getVersion(), available: '', ready: false, progress: 0, checking: false, checked: 0, error: '', enabled: false, notes: '' };
  // Mutate in place: the mac updater holds this same object, so a replaced copy would leave it reading ready=false forever.
  const set = patch => { Object.assign(state, patch); notify('update', { ...state }); };
  if (!app.isPackaged || process.env.DISPATCH_TEST_HOME) {
    if (process.env.DISPATCH_TEST_UPDATE) Object.assign(state, JSON.parse(process.env.DISPATCH_TEST_UPDATE)); // tests: another version, and an update that is ready
    return { status: () => state, check: async () => state, install: () => { if (!state.ready) return false; set({ current: state.available, available: '', ready: false }); return true; }, focus: () => {} };
  }
  if (process.platform === 'darwin') return macUpdater({ state, set, onBeforeInstall });
  const { autoUpdater } = require('electron-updater');
  state.enabled = true;
  autoUpdater.autoDownload = true;
  autoUpdater.autoInstallOnAppQuit = true;
  autoUpdater.logger = { info: m => console.log('[update]', m), warn: m => console.warn('[update]', m), error: m => console.error('[update]', m), debug: () => {} };
  // A newer release than the one already downloaded: that one is what Install gets once it is in (ready again on download).
  autoUpdater.on('update-available', i => set({ available: i.version, notes: noteOf(i), error: '', ...(state.ready && i.version !== state.available ? { ready: false, progress: 0 } : {}) }));
  autoUpdater.on('update-not-available', () => set({ available: '', error: '' }));
  autoUpdater.on('download-progress', p => set({ progress: Math.round(p.percent || 0) }));
  autoUpdater.on('update-downloaded', i => set({ available: i.version, notes: noteOf(i), ready: true, progress: 100 }));
  autoUpdater.on('error', e => set({ checking: false, error: String(e?.message || e).split('\n')[0] }));
  let busy = false;
  // Keeps checking after an update is downloaded: when several releases come out before the user installs, it moves
  // on to the newest instead of staying on the first one it found. It always goes straight to the latest release.
  const check = async () => {
    if (busy) return state;
    busy = true; set({ checking: true });
    try { await autoUpdater.checkForUpdates(); } catch (e) { set({ error: String(e?.message || e).split('\n')[0] }); }
    busy = false; set({ checking: false, checked: Date.now() });
    return state;
  };
  app.whenReady().then(() => { setTimeout(check, 8000); setInterval(check, 30 * 60e3).unref?.(); });
  return {
    status: () => state,
    check,
    focus: () => { if (Date.now() - state.checked > 10 * 60e3) void check(); },
    install: () => { if (!state.ready) return false; onBeforeInstall(); setImmediate(() => autoUpdater.quitAndInstall(false, true)); return true; },
  };
}
// macOS: the app is not signed with a Developer ID, and Squirrel.Mac refuses an update whose signature does not match.
// So Dispatch updates itself: it downloads the release zip for its CPU, unpacks it next to the cache, and on Install
// a detached shell script waits for Dispatch to quit, swaps the .app bundle and opens it again.
function macUpdater({ state, set, onBeforeInstall }) {
  const fs = require('fs'), path = require('path'), { spawn, execFile } = require('child_process');
  const REPO = 'fatihacan1/dispatch-app';
  const dir = path.join(app.getPath('userData'), 'update');
  const bundle = path.resolve(process.execPath, '..', '..', '..'); // .../Dispatch.app/Contents/MacOS/Dispatch
  const newer = (a, b) => { const x = a.split('.').map(Number), y = b.split('.').map(Number); for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0); return false; };
  let staged = '', busy = false;
  state.enabled = true;
  const fail = e => set({ checking: false, error: String(e?.message || e).split('\n')[0] });
  async function download(url, file) {
    const r = await fetch(url); if (!r.ok || !r.body) throw new Error(`Download failed (${r.status}).`);
    const total = Number(r.headers.get('content-length')) || 0; let got = 0;
    const out = fs.createWriteStream(file);
    for await (const chunk of r.body) { got += chunk.length; if (!out.write(chunk)) await new Promise(res => out.once('drain', res)); if (total) set({ progress: Math.round(got / total * 100) }); }
    await new Promise((res, rej) => { out.on('error', rej); out.end(res); });
  }
  const check = async () => {
    if (busy) return state;
    busy = true; set({ checking: true });
    try {
      const r = await fetch(`https://api.github.com/repos/${REPO}/releases/latest`, { headers: { accept: 'application/vnd.github+json' }, signal: AbortSignal.timeout(15000) });
      if (!r.ok) throw new Error(`Update check failed (${r.status}).`);
      const rel = await r.json(), version = String(rel.tag_name || '').replace(/^v/, '');
      const name = `Dispatch-${version}-${process.arch === 'arm64' ? 'arm64-' : ''}mac.zip`;
      const asset = (rel.assets || []).find(a => a.name === name);
      // Already downloaded and ready: only a still newer release replaces it (the latest, never the ones in between).
      if (state.ready && staged && !(version && asset && newer(version, state.available))) { /* keep the staged one */ }
      else if (!version || !newer(version, state.current) || !asset) set({ available: '', error: '' });
      else {
        // The staged one stays installable while the newer one downloads; each version unpacks in its own folder.
        const keep = state.ready && staged ? path.dirname(path.dirname(staged)) : '';
        if (!keep) set({ available: version, error: '', progress: 0 });
        for (const old of fs.existsSync(dir) ? fs.readdirSync(dir) : []) if (path.join(dir, old) !== keep && old !== 'install.sh') fs.rmSync(path.join(dir, old), { recursive: true, force: true });
        const vdir = path.join(dir, version); fs.mkdirSync(vdir, { recursive: true });
        const zip = path.join(vdir, name); await download(asset.browser_download_url, zip);
        const out = path.join(vdir, 'app');
        await new Promise((res, rej) => execFile('/usr/bin/ditto', ['-x', '-k', zip, out], e => e ? rej(e) : res()));
        const found = path.join(out, 'Dispatch.app');
        if (!fs.existsSync(path.join(found, 'Contents', 'MacOS', 'Dispatch'))) throw new Error('The update zip has no Dispatch.app.');
        fs.rmSync(zip, { force: true }); staged = found;
        if (keep) fs.rmSync(keep, { recursive: true, force: true });
        set({ available: version, ready: true, progress: 100 });
      }
    } catch (e) { fail(e); }
    busy = false; set({ checking: false, checked: Date.now() });
    return state;
  };
  const install = () => {
    if (!state.ready || !staged) return false;
    onBeforeInstall();
    const script = path.join(dir, 'install.sh');
    fs.writeFileSync(script, `#!/bin/bash
while kill -0 ${process.pid} 2>/dev/null; do sleep 0.5; done
xattr -cr "$2" 2>/dev/null
rm -rf "$1.old" && mv "$1" "$1.old" && mv "$2" "$1" && rm -rf "$1.old" || { [ -d "$1" ] || mv "$1.old" "$1"; }
open "$1"
`, { mode: 0o755 });
    // A clean environment: the reopened app must not inherit anything this process was started with (DISPATCH_HOME...).
    const env = { HOME: process.env.HOME || require('os').homedir(), USER: process.env.USER || '', PATH: '/usr/bin:/bin:/usr/sbin:/sbin' };
    spawn('/bin/bash', [script, bundle, staged], { detached: true, stdio: 'ignore', env }).unref();
    setImmediate(() => app.quit());
    return true;
  };
  app.whenReady().then(() => { setTimeout(check, 8000); setInterval(check, 30 * 60e3).unref?.(); });
  return { status: () => state, check, focus: () => { if (Date.now() - state.checked > 10 * 60e3) void check(); }, install };
}
module.exports = { create, noteOf };
