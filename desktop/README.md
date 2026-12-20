# Dispatch desktop

Since 0.2.1 the app is the Rust program in [`native/`](../native) with the core inside it; there is no Electron and no Node.js in it.
This folder keeps what it is built with:

```
npm install
npm run build:core     # the bundled dispatch CLI and helpers (needs Go)
npm run build:office   # the 3D office scenes the window shows (office.html -> dist-office/)
npm run dist:native    # the Windows installer (release-native/)
```

- `public/`, `resources/` and `build/` hold the pictures, the helper programs and the installer's icons.

Code map: the core is `native/src/back/` (one module per feature, e.g. `telegram.rs`, `schedules.rs`, `memory.rs`, `vault_ui.rs`), the window `native/src/ui/`.

## Custom tools: their own screen in the rail

A custom tool (Tools, Add a tool) that serves a local web screen gets a button in the left rail by itself, no setup:

- Serve `GET /dispatch.json` on the tool's local port: `{"name": "My Tool", "page": "/", "icon": "cube"}`.
  - `page`: a path or a local URL (`http://127.0.0.1:PORT/...`). Optional, defaults to `/`.
  - `icon`: optional. A short word (`tool`, `cube`, `code`, `beaker`, `phone`, `link`, `folder`, `search`, `globe`, `grid`) or a local URL / path to an svg or png. Without it Dispatch uses the page's `/favicon.svg|png|ico`, then a globe.
  - The icon does not depend on the tool running: the first time it loads, Dispatch saves a copy (`iconData` in `custom-tools.json`), and before that it uses `favicon.svg|png|ico` from the tool's folder (`public/` first, then the folder itself). So put the tool's favicon in `public/` and the rail shows it even when the tool is stopped or never started.
- No manifest: if `GET /` answers `text/html`, that is the page.
- Dispatch finds the port from the Page field, else the tool's command, else its note (`http://127.0.0.1:PORT`, `localhost`, or `[::1]`). Mention the address in the note.
- Detection runs when the tool (re)starts and when Dispatch starts (short timeout, async, retried while the tool boots). The result is cached as `detectedPage` in `~/.dispatch/custom-tools.json`; a manual Page always wins. Only local addresses are accepted.
- Hide the button with "Show in the rail" in the tool's edit form.
- Dispatch closes a tool's page when you go elsewhere, and loads it again when you come back. A page that should stay as it was left (an open item, half-written text, a live connection) asks for it when it loads:

  ```js
  if (parent !== window) parent.postMessage({ type: 'dispatch:tool-status', status: { keep: true } }, '*')
  ```

  It is then only hidden, from the first visit until Dispatch closes. `document.hidden` is true meanwhile: pause polling, and refresh on `visibilitychange`. It costs the memory of an open browser tab, so ask only if something would be lost. Each status replaces the one before, so a page that sends other statuses puts `keep: true` in all of them.
