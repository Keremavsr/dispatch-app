// getDisplayMedia: Dispatch's own page (the music visualizer) gets the system sound silently; tool pages and their
// pop-outs ask the user which screen or window to share, in a small modal over the window they are working in.
const path = require('path');
const { BrowserWindow, BaseWindow, desktopCapturer, ipcMain, webContents } = require('electron');

let open = null; // one picker at a time

// What getDisplayMedia gets for the chosen source. System sound ("loopback") goes with a window too, on Windows only.
function streamsFor(source, audioRequested, platform = process.platform) {
  const audio = audioRequested && (source.id.startsWith('screen:') || platform === 'win32');
  return audio ? { video: source, audio: 'loopback' } : { video: source };
}

// Refusing throws in the main process after it has rejected the page's promise; a page that closed meanwhile throws too.
const answer = (callback, streams) => { try { callback(streams); } catch {} };

async function pick(request, callback, { parent, show }) {
  if (open) { if (show) try { open.focus(); } catch {} return answer(callback, {}); }
  let done = false, picker = null;
  const finish = source => {
    if (done) return;
    done = true; open = null;
    ipcMain.removeHandler('share-picker:sources');
    ipcMain.removeListener('share-picker:choose', onChoose);
    answer(callback, source ? streamsFor(source, request.audioRequested) : {});
    if (picker && !picker.isDestroyed()) picker.destroy();
  };
  let sources = [];
  const onChoose = (e, id) => { if (picker && e.sender === picker.webContents) finish(sources.find(s => s.id === id)); };
  try {
    picker = open = new BrowserWindow({
      width: 720, height: 540, show: false, frame: false, resizable: false, minimizable: false, maximizable: false, fullscreenable: false,
      skipTaskbar: true, backgroundColor: '#111113', title: 'Share your screen',
      ...(parent && !parent.isDestroyed() ? { parent, modal: true } : {}),
      webPreferences: { preload: path.join(__dirname, 'share-picker-preload.cjs'), contextIsolation: true, nodeIntegration: false, sandbox: true },
    });
    picker.on('closed', () => finish(null));
    // Listed before the picker is visible, so it is never offered itself.
    const listing = desktopCapturer.getSources({ types: ['screen', 'window'], thumbnailSize: { width: 320, height: 180 }, fetchWindowIcon: true });
    ipcMain.handle('share-picker:sources', async e => {
      if (e.sender !== picker.webContents) return [];
      const own = picker.getMediaSourceId();
      sources = (await listing).filter(s => s.id !== own);
      return sources.map(s => ({
        id: s.id, name: s.name, screen: s.id.startsWith('screen:'),
        thumbnail: s.thumbnail && !s.thumbnail.isEmpty() ? s.thumbnail.toDataURL() : '',
        icon: s.appIcon && !s.appIcon.isEmpty() ? s.appIcon.toDataURL() : '',
      }));
    });
    ipcMain.on('share-picker:choose', onChoose);
    await picker.loadFile(path.join(__dirname, 'share-picker.html'));
    if (!done && show) { if (parent?.isAlwaysOnTop?.()) picker.setAlwaysOnTop(true); picker.show(); picker.focus(); }
  } catch (e) { if (!done) console.error('Screen share picker:', e); finish(null); }
}

/** isOwn: is this one of Dispatch's own pages; mainWindow: where the picker goes when no window has focus. */
function install(session, { isOwn, mainWindow, show = true }) {
  session.setDisplayMediaRequestHandler((request, callback) => {
    const frame = request.frame;
    const contents = frame ? webContents.fromFrame(frame) : null;
    // A tool page is an iframe inside Dispatch's page, so only the top frame counts as Dispatch itself.
    if (contents && !frame.parent && isOwn(contents)) {
      desktopCapturer.getSources({ types: ['screen'], thumbnailSize: { width: 0, height: 0 } })
        .then(list => answer(callback, list[0] ? { video: list[0], audio: 'loopback' } : {}))
        .catch(() => answer(callback, {}));
      return;
    }
    // A tool can call from its page while the click was in its pop-out: the focused window is where the user is.
    const parent = BaseWindow.getFocusedWindow() || (contents && BrowserWindow.fromWebContents(contents)) || mainWindow();
    void pick(request, callback, { parent, show });
  });
}

module.exports = { install, streamsFor };
