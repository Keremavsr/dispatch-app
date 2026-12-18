// Bellyflop live mode: a strip at the top of the screen that keeps listening. What the user says starts a job for the
// helper agent; anything said while it works goes into Bellyflop's inbox and reaches the helper at its next step, so it
// never stops to wait. "Dur" / "stop" stops it. Off unless the user turns it on (Bellyflop page); Ctrl+Alt+B toggles.
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const { ipcMain, screen, BrowserWindow } = require('electron');
const bf = require('./bellyflop.cjs');

const KEY = 'Control+Alt+B';
// A clear stage: the pill and the answer bubble draw inside it; clicks fall through except on them.
const W = 640, H = 340;
const STOP = /^\s*(dur|durdur|iptal|vazge[cç]|bırak|stop|cancel)\b/i;
let strip = null, ready = false, on = false, busy = false, load = null, lastStatus = '', holder = null;
// Push to talk: the mic listens only while the talk key (Right Ctrl by default) is held (Bellyflop watches the key; Electron's shortcuts have no key-up).
// the key held to talk: Right Ctrl unless Settings > Bellyflop names another
const holdVk = () => parseInt(bf.get().talkKey || '0xA3', 16) || 0xA3;
function watchHold(start) {
  if (holder) { try { holder.kill(); } catch {} holder = null; }
  if (!start || bf.get().mic !== 'hold') return;
  try {
    holder = spawn(bf.exe(), ['hold', String(holdVk())], { stdio: ['ignore', 'pipe', 'ignore'], windowsHide: true });
    let buf = '';
    holder.stdout.on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (l === 'down' || l === 'up') send({ talk: l === 'down' }); } });
    holder.on('error', () => { holder = null; });
  } catch { holder = null; }
}

const beside = name => path.join(path.dirname(bf.file()), name);
const inbox = () => beside('bellyflop-inbox.txt');
const statusFile = () => beside('bellyflop-status.txt');
// While the strip runs a job Bellyflop leaves the top of the screen to it (no second pill in the same place).
// The flag is touched every few seconds; Bellyflop ignores one older than 15 s, so a crash never hides its pill for good.
const flagFile = () => beside('bellyflop-live.flag');
let flagTimer = null;
function flag(on) {
  clearInterval(flagTimer); flagTimer = null;
  if (!on) { try { fs.unlinkSync(flagFile()); } catch {} return; }
  const touch = () => { try { fs.writeFileSync(flagFile(), String(Date.now())); } catch {} };
  touch(); flagTimer = setInterval(touch, 5000);
}
try { require('electron').app.on('will-quit', () => flag(false)); } catch {}
function send(patch) { if (strip && !strip.isDestroyed() && ready) strip.webContents.send('bellyflop-live', patch); }

function stripWindow() {
  if (strip && !strip.isDestroyed()) return strip;
  ready = false;
  strip = new BrowserWindow({ width: W, height: H, show: false, frame: false, transparent: true, hasShadow: false, alwaysOnTop: true, focusable: false, skipTaskbar: true, resizable: false, movable: false, minimizable: false, maximizable: false, fullscreenable: false,
    webPreferences: { preload: path.join(__dirname, 'preload.cjs'), contextIsolation: true, nodeIntegration: false, backgroundThrottling: false } });
  void load(strip, 'bellyflop-live');
  strip.on('closed', () => { strip = null; ready = false; on = false; });
  return strip;
}

function watchStatus(start) {
  fs.unwatchFile(statusFile());
  if (!start) return;
  fs.watchFile(statusFile(), { interval: 300 }, () => {
    let t = ''; try { t = fs.readFileSync(statusFile(), 'utf8').trim(); } catch {}
    if (!t || t === lastStatus) return;
    lastStatus = t;
    // taking the controls back shows once, in the bubble; the pill keeps saying what it does
    if (/^Stopped/.test(t)) send({ note: t });
    else if (busy) send({ doing: t });
  });
}

function show() {
  const s = stripWindow();
  const wa = screen.getDisplayNearestPoint(screen.getCursorScreenPoint()).workArea;
  s.setBounds({ x: wa.x + Math.round((wa.width - W) / 2), y: wa.y + 4, width: W, height: H });
  s.setAlwaysOnTop(true, 'screen-saver', 1);
  s.setIgnoreMouseEvents(true, { forward: true });
  s.showInactive();
  on = true;
  watchStatus(true);
  watchHold(true);
  send({ listen: true, mic: bf.get().mic, key: bf.get().talkKey || '0xA3', speak: bf.get().speak === 'on' });
}
function hide() {
  on = false;
  flag(false);
  watchStatus(false);
  watchHold(false);
  send({ listen: false });
  if (strip && !strip.isDestroyed()) strip.hide();
}
const toggle = () => (on ? hide() : show());

function add(line) { try { fs.appendFileSync(inbox(), line + '\n'); } catch {} }
function said(text) {
  text = String(text || '').trim();
  if (!text) return;
  if (STOP.test(text) && text.split(/\s+/).length <= 3) {
    if (busy) { add('[stop]'); setTimeout(() => { if (busy) bf.stopTask(); }, 5000); }
    send({ note: busy ? 'Stopping…' : 'Nothing is running.' });
    return;
  }
  if (busy) { add(text); send({ queued: text }); return; }
  void run(text);
}
async function run(text) {
  // Only a job the strip shows hides Bellyflop's own pill; an agent working on its own keeps its pill on screen.
  busy = true; lastStatus = ''; flag(true);
  try { fs.writeFileSync(inbox(), ''); } catch {}
  send({ job: text });
  try { const r = await bf.runTask(text); send({ done: r.text }); }
  catch (e) { send({ error: String(e.message || e) }); }
  busy = false; flag(false);
  // Said after the helper's last step: it becomes the next job.
  let left = ''; try { left = fs.readFileSync(inbox(), 'utf8').replace(/^\[stop\]$/gm, '').trim(); fs.writeFileSync(inbox(), ''); } catch {}
  if (left && on) void run(left);
}

/** Called each time Dispatch (re)registers its global shortcuts. Returns false when the key is taken. */
function register(globalShortcut, rendererUrl) {
  load = rendererUrl;
  if (process.platform !== 'win32' || bf.get().live !== 'on') { if (on) hide(); return true; }
  if (on) { watchHold(true); send({ listen: true, mic: bf.get().mic, key: bf.get().talkKey || '0xA3', speak: bf.get().speak === 'on' }); } // the mic setting changed while the strip is open
  try { return globalShortcut.register(KEY, toggle); } catch { return false; }
}

ipcMain.on('bellyflop-live:ready', e => { if (!strip || e.sender !== strip.webContents) return; ready = true; if (on) send({ listen: true, mic: bf.get().mic, key: bf.get().talkKey || '0xA3', speak: bf.get().speak === 'on' }); });
ipcMain.on('bellyflop-live:said', (_e, text) => said(text));
ipcMain.on('bellyflop-live:close', () => hide());
ipcMain.on('bellyflop-live:mouse', (e, over) => { if (strip && e.sender === strip.webContents) strip.setIgnoreMouseEvents(!over, { forward: true }); });

module.exports = { register, toggle, said, KEY, STOP, _strip: () => strip };
