const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('sharePicker', {
  sources: () => ipcRenderer.invoke('share-picker:sources'),
  choose: id => ipcRenderer.send('share-picker:choose', id),
});
