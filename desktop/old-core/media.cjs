// Now playing. Windows: reads the system media session (Spotify app, YouTube or YouTube Music in a browser, any player
// that shows in the Windows media flyout) through a PowerShell WinRT loop. Runs only while the Music scene is open.
// macOS: the system now-playing session (browsers with YouTube / YouTube Music, Spotify, Apple Music...) through
// mediaremote-adapter, which reaches the MediaRemote framework via /usr/bin/perl (Apple closed it to apps in 15.4).
// If the adapter is missing or stops working, Spotify and Apple Music are read over AppleScript instead.
const { spawn } = require('node:child_process');

const PRELUDE = String.raw`
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | ? { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation` + '`' + String.raw`1' })[0]
function Await($op, $t) { $task = $asTask.MakeGenericMethod($t).Invoke($null, @($op)); $task.Wait(5000) | Out-Null; $task.Result }
[void][Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
[void][Windows.Storage.Streams.IRandomAccessStream, Windows.Storage.Streams, ContentType = WindowsRuntime]
[void][Windows.Storage.Streams.IRandomAccessStreamWithContentType, Windows.Storage.Streams, ContentType = WindowsRuntime]
$asStream = [System.IO.WindowsRuntimeStreamExtensions].GetMethods() | ? { $_.Name -eq 'AsStream' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IRandomAccessStream' }
$mgr = Await ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
`;

const WATCH = PRELUDE + String.raw`
$lastKey = ''
while ($true) {
  try {
    $s = $mgr.GetCurrentSession()
    if (-not $s) { $o = @{ none = $true } }
    else {
      $p = Await ($s.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties])
      $info = $s.GetPlaybackInfo(); $tl = $s.GetTimelineProperties()
      $o = @{ app = $s.SourceAppUserModelId; title = $p.Title; artist = $p.Artist; album = $p.AlbumTitle; status = [string]$info.PlaybackStatus;
        position = $tl.Position.TotalSeconds; duration = ($tl.EndTime - $tl.StartTime).TotalSeconds; updated = $tl.LastUpdatedTime.ToUnixTimeMilliseconds();
        canNext = $info.Controls.IsNextEnabled; canPrev = $info.Controls.IsPreviousEnabled }
      $key = "$($o.app)|$($o.title)|$($o.artist)"
      if ($key -ne $lastKey -and $p.Thumbnail) {
        try {
          $st = Await ($p.Thumbnail.OpenReadAsync()) ([Windows.Storage.Streams.IRandomAccessStreamWithContentType])
          $ns = $asStream.Invoke($null, @($st)); $ms = New-Object System.IO.MemoryStream; $ns.CopyTo($ms); $b = $ms.ToArray(); $ns.Dispose()
          if ($b.Length -gt 0 -and $b.Length -lt 4000000) { $o.cover = 'data:' + $(if ($st.ContentType) { $st.ContentType } else { 'image/png' }) + ';base64,' + [Convert]::ToBase64String($b) }
        } catch {}
      }
      if ($key -ne $lastKey) { $o.track = $true; $lastKey = $key }
    }
    [Console]::Out.WriteLine(($o | ConvertTo-Json -Compress)); [Console]::Out.Flush()
  } catch { [Console]::Out.WriteLine((@{ error = $_.Exception.Message } | ConvertTo-Json -Compress)); [Console]::Out.Flush() }
  Start-Sleep -Milliseconds 1000
}
`;

const COMMANDS = { toggle: 'TryTogglePlayPauseAsync', next: 'TrySkipNextAsync', prev: 'TrySkipPreviousAsync' };
const control = cmd => PRELUDE + `$s = $mgr.GetCurrentSession(); if ($s) { Await ($s.${COMMANDS[cmd]}()) ([bool]) | Out-Null }`;
const encoded = script => Buffer.from(script, 'utf16le').toString('base64');
const ps = script => spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', encoded(script)], { windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] });

// One PowerShell loop for the whole app: every project tab with the Music scene open subscribes to it, and it stops
// when the last one leaves. The last track (with its cover) is replayed to a tab that joins later.
const subscribers = new Set();
let child = null, last = null, restart = null;
function publish(u) {
  if (u.track) last = { ...u };
  else if (last && !u.none && !u.error && `${u.app}|${u.title}|${u.artist}` === `${last.app}|${last.title}|${last.artist}`) last = { ...last, ...u, track: true };
  else if (u.none) last = null;
  for (const fn of subscribers) try { fn(u); } catch {}
}
function startLoop() {
  if (child || !subscribers.size) return;
  let buf = '';
  const me = child = ps(WATCH);
  me.stdout.setEncoding('utf8'); // titles like "Gül" or "Şarkı" must not turn into "?"
  me.stdout.on('data', d => {
    if (child !== me) return;
    buf += d; let i;
    while ((i = buf.indexOf('\n')) >= 0) { const line = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (!line) continue; try { publish(JSON.parse(line)); } catch {} }
  });
  // A loop killed by the last tab leaving is already replaced (or not wanted); only a crash restarts.
  me.on('exit', () => { if (child !== me) return; child = null; last = null; if (subscribers.size) restart = setTimeout(() => { restart = null; startLoop(); }, 3000); });
  me.on('error', () => {});
}
// ── macOS ──
const { execFile } = require('node:child_process');
const fsp = require('node:fs/promises');
const os = require('node:os');
const pathMod = require('node:path');
const MAC_APPS = [{ proc: 'Spotify', app: 'Spotify', ms: true }, { proc: 'Music', app: 'Apple Music', ms: false }];
const run = (file, args) => new Promise(resolve => execFile(file, args, { timeout: 4000 }, (err, out) => resolve(err ? null : String(out))));
const osa = script => run('/usr/bin/osascript', ['-e', script]);
const num = v => Number(String(v || '').trim().replace(',', '.')) || 0; // Turkish and other locales print 1,5
// The app must already run: telling a closed app would launch it. pgrep also proves it is installed.
async function macApp() {
  for (const a of MAC_APPS) if (await run('/usr/bin/pgrep', ['-x', a.proc]) !== null) {
    const out = await osa(`tell application "${a.proc}"
if player state is stopped then return ""
set t to current track
return (player state as text) & tab & (name of t) & tab & (artist of t) & tab & (album of t) & tab & (player position as text) & tab & (duration of t as text)${a.ms ? ' & tab & (artwork url of t)' : ''}
end tell`);
    const f = (out || '').replace(/\n$/, '').split('\t');
    if (f.length < 6 || !f[1]) continue;
    return { a, status: f[0] === 'playing' ? 'Playing' : 'Paused', title: f[1], artist: f[2], album: f[3], position: num(f[4]), duration: a.ms ? num(f[5]) / 1000 : num(f[5]), art: f[6] || '' };
  }
  return null;
}
async function macCover(t) {
  try {
    if (t.art) { const r = await fetch(t.art, { signal: AbortSignal.timeout(5000) }); if (!r.ok) return ''; const b = Buffer.from(await r.arrayBuffer()); return `data:${r.headers.get('content-type') || 'image/jpeg'};base64,${b.toString('base64')}`; }
    if (t.a.proc !== 'Music') return '';
    const file = pathMod.join(os.tmpdir(), `dispatch-cover-${process.pid}`);
    const ok = await osa(`tell application "Music" to set d to raw data of artwork 1 of current track
set fp to open for access (POSIX file "${file}") with write permission
set eof fp to 0
write d to fp
close access fp`);
    if (ok === null) return '';
    const b = await fsp.readFile(file); await fsp.rm(file, { force: true });
    return b.length && b.length < 4e6 ? `data:${b[0] === 0x89 ? 'image/png' : 'image/jpeg'};base64,${b.toString('base64')}` : '';
  } catch { return ''; }
}
// ── macOS: mediaremote-adapter ──
const MR_DIR = () => [process.resourcesPath && pathMod.join(process.resourcesPath, 'mediaremote'), pathMod.join(__dirname, '..', 'resources', 'mediaremote')].filter(Boolean).find(d => require('node:fs').existsSync(pathMod.join(d, 'MediaRemoteAdapter.framework')));
const mrArgs = (...rest) => { const d = MR_DIR(); return d ? [pathMod.join(d, 'mediaremote-adapter.pl'), pathMod.join(d, 'MediaRemoteAdapter.framework'), ...rest] : null; };
const BUNDLES = { 'com.apple.Music': 'Apple Music', 'com.spotify.client': 'Spotify', 'com.google.Chrome': 'Chrome', 'com.microsoft.edgemac': 'Edge', 'com.apple.Safari': 'Safari', 'company.thebrowser.Browser': 'Arc', 'com.brave.Browser': 'Brave', 'org.mozilla.firefox': 'Firefox', 'com.operasoftware.Opera': 'Opera', 'com.vivaldi.Vivaldi': 'Vivaldi' };
const bundleName = id => BUNDLES[id] || String(id || '').split('.').pop() || '';
let mrChild = null, mrBroken = false, mrRestart = null, mrKey = '';
function mrUpdate(p) {
  if (!p || !p.title) { mrKey = ''; return { none: true }; }
  const cmd = name => (p.supportedCommands || []).find(c => c.name === name);
  const u = { app: bundleName(p.parentApplicationBundleIdentifier || p.bundleIdentifier), title: p.title, artist: p.artist || '', album: p.album || '', status: p.playing ? 'Playing' : 'Paused',
    position: Number(p.elapsedTime) || 0, duration: Number(p.duration) || 0, updated: p.timestamp ? Date.parse(p.timestamp) : Date.now(),
    canNext: cmd('NextTrack') ? cmd('NextTrack').enabled !== false : false, canPrev: cmd('PreviousTrack') ? cmd('PreviousTrack').enabled !== false : false };
  const key = `${u.app}|${u.title}|${u.artist}`;
  if (key !== mrKey) { mrKey = key; u.track = true; if (p.artworkData) u.cover = `data:${p.artworkMimeType || 'image/jpeg'};base64,${p.artworkData}`; }
  else if (p.artworkData && last && !last.cover) u.cover = `data:${p.artworkMimeType || 'image/jpeg'};base64,${p.artworkData}`;
  return u;
}
function mrLoop() {
  const args = mrArgs('stream', '--no-diff', '--debounce=150');
  if (!args || mrBroken) return false;
  if (mrChild || !subscribers.size) return true;
  let buf = '', got = false;
  const me = mrChild = spawn('/usr/bin/perl', args, { stdio: ['ignore', 'pipe', 'ignore'] });
  me.stdout.setEncoding('utf8');
  me.stdout.on('data', d => {
    if (mrChild !== me) return;
    buf += d; let i;
    while ((i = buf.indexOf('\n')) >= 0) { const line = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (!line) continue; try { const m = JSON.parse(line); if (m.type === 'data') { got = true; publish(mrUpdate(m.payload)); } } catch {} }
  });
  me.on('exit', () => {
    if (mrChild !== me) return; mrChild = null;
    // Died before sending anything: the adapter does not work on this macOS; use AppleScript from now on.
    if (!got) { mrBroken = true; if (subscribers.size) macLoop(); return; }
    if (subscribers.size) mrRestart = setTimeout(() => { mrRestart = null; mrLoop(); }, 3000);
  });
  me.on('error', () => {});
  return true;
}
function mrStop() { clearTimeout(mrRestart); mrRestart = null; mrKey = ''; const c = mrChild; mrChild = null; try { c?.kill(); } catch {} }
// MRCommand ids: 2 TogglePlayPause, 4 NextTrack, 5 PreviousTrack.
const MR_COMMANDS = { toggle: '2', next: '4', prev: '5' };
let macTimer = null, macKey = '';
function macLoop() {
  if (macTimer || !subscribers.size) return;
  let stopped = false;
  const tick = async () => {
    const t = await macApp();
    if (stopped) return;
    let u;
    if (!t) { u = { none: true }; macKey = ''; }
    else {
      u = { app: t.a.app, title: t.title, artist: t.artist, album: t.album, status: t.status, position: t.position, duration: t.duration, updated: Date.now(), canNext: true, canPrev: true };
      const key = `${u.app}|${u.title}|${u.artist}`;
      if (key !== macKey) { macKey = key; u.track = true; const c = await macCover(t); if (stopped) return; if (c) u.cover = c; }
    }
    publish(u);
    macTimer = setTimeout(tick, 1000);
  };
  macTimer = setTimeout(tick, 0);
  macTimer.stop = () => { stopped = true; };
}
function macStop() { if (macTimer) { clearTimeout(macTimer); macTimer.stop?.(); } macTimer = null; macKey = ''; }
const MAC_COMMANDS = { toggle: 'playpause', next: 'next track', prev: 'previous track' };
async function macSend(cmd) {
  const args = !mrBroken && mrArgs('send', MR_COMMANDS[cmd]);
  if (args) return new Promise(resolve => execFile('/usr/bin/perl', args, { timeout: 5000 }, err => resolve(!err)));
  for (const a of MAC_APPS) if (await run('/usr/bin/pgrep', ['-x', a.proc]) !== null) {
    const state = await osa(`tell application "${a.proc}" to return player state as text`);
    if (!state || state.trim() === 'stopped') continue;
    return (await osa(`tell application "${a.proc}" to ${MAC_COMMANDS[cmd]}`)) !== null;
  }
  return false;
}

/** watch(onUpdate) -> stop(). Each update is the current track (cover only when the track changes), { none } or { error }. */
function watch(onUpdate) {
  const mac = process.platform === 'darwin';
  if (process.platform !== 'win32' && !mac) { onUpdate({ unsupported: true }); return () => {}; }
  subscribers.add(onUpdate);
  if (last) try { onUpdate(last); } catch {}
  if (mac) { if (!mrLoop()) macLoop(); } else startLoop();
  return () => {
    if (!subscribers.delete(onUpdate) || subscribers.size) return;
    if (mac) { mrStop(); macStop(); last = null; return; }
    clearTimeout(restart); restart = null; last = null;
    const c = child; child = null; try { c?.kill(); } catch {}
  };
}
function send(cmd) {
  if (process.platform === 'darwin' && COMMANDS[cmd]) return macSend(cmd);
  if (process.platform !== 'win32' || !COMMANDS[cmd]) return Promise.resolve(false);
  return new Promise(resolve => { const c = ps(control(cmd)); c.on('exit', code => resolve(code === 0)); c.on('error', () => resolve(false)); });
}
module.exports = { watch, send, COMMANDS };
