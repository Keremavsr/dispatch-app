# Dispatch desktop

The Electron app. See the [main README](../README.md) for what it does.

```
npm install
npm run build:core   # builds the bundled dispatch CLI (needs Go)
npm run dev          # starts the app; npm run dev -- --demo uses fake agents
```

- `npm test` runs the unit tests, `npm run e2e` the Playwright tests (they start Electron in demo mode).
- `npm run dist` builds the installer into `release/`.
- In `npm run dev`, the beaker button at the bottom of the rail loads a mock workspace with agents, messages, memory, skills and schedules, so you can work on any screen without real providers.
- README screenshots: start `npx vite --port 5199`, then `node e2e/readme-shots.cjs ../docs/images "Operation:chat,Agent templates:teams,Tools:tools,Boss memory:memory,Skills:skills"`.

Code map: `electron/` is the main process (one module per feature, e.g. `telegram.cjs`, `schedules.cjs`, `memory.cjs`, `skills.cjs`), `src/views/` the screens, `src/office/` the 3D office scenes.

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
