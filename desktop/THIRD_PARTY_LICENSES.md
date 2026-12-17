# Third-party code

## ai-office (src/office/OfficeScene.js)
https://github.com/Gaurav2693/ai-office

```nMIT License

Copyright (c) 2026 Gaurav Mishra

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

```n
## MCP Memory server (electron/memory-graph.cjs)
https://github.com/modelcontextprotocol/servers/tree/main/src/memory

Ported to CommonJS and extended (scopes, summaries, pinning) for Dispatch. Upstream notice:

> The MCP project is undergoing a licensing transition from the MIT License to the Apache License, Version 2.0. All new code contributions are licensed under Apache-2.0. Contributions made by authors who originally licensed their work under the MIT License and who have not yet granted explicit permission to relicense remain licensed under the MIT License.

Copyright (c) 2024 Anthropic, PBC and Model Context Protocol contributors. Licensed under the MIT License and the Apache License, Version 2.0 (https://www.apache.org/licenses/LICENSE-2.0). This file is a modified version of src/memory/index.ts.

## Office scene assets (public/scenes)
All assets below are by Kenney (https://kenney.nl), released under Creative Commons CC0 1.0 (public domain, https://creativecommons.org/publicdomain/zero/1.0/). Attribution is not required; it is given here anyway. The original license files are kept next to the assets.

- Furniture Kit 1.0, https://kenney.nl/assets/furniture-kit (public/scenes/studio/furniture, 3D scene "Studio")
- Mini Characters 2.0, https://kenney.nl/assets/mini-characters (public/scenes/studio/characters, 3D scene "Studio")
- Roguelike Indoors, https://kenney.nl/assets/roguelike-indoors (public/scenes/pixel/indoor.png, 2D scene "Pixel")
- Roguelike Characters, https://kenney.nl/assets/roguelike-characters (public/scenes/pixel/characters.png, 2D scene "Pixel")

Free camera controls follow the interaction model of the Unity Scene View; no Unity code or assets are used.


## Fluent UI System Icons, color set (public/nav-color)
https://github.com/microsoft/fluentui-system-icons
Used for the optional colored menu icons (Settings, Appearance).

```
MIT License

Copyright (c) 2020 Microsoft Corporation

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## agent-browser (resources/bin/agent-browser, downloaded at build time)
https://github.com/vercel-labs/agent-browser

Copyright 2025 Vercel Inc. Licensed under the Apache License, Version 2.0 (https://www.apache.org/licenses/LICENSE-2.0). Shipped unmodified as the release binary; Dispatch only adds its own page script (electron/browser-overlay.js) through agent-browser's init-script option.

## mediaremote-adapter (resources/mediaremote, macOS only, built from source at build time)
https://github.com/ungive/mediaremote-adapter

Copyright (c) 2025, Jonas van den Berg and contributors. Licensed under the BSD 3-Clause License; the full text ships next to it as resources/mediaremote/LICENSE. Used unmodified (tag v0.9.1) for the Music scene's now playing on macOS.

## avenoxbeyin (electron/vault*.cjs: ideas adapted, no code taken)
https://github.com/avenoxai/avenoxbeyin

```
MIT License

Copyright (c) 2026 Avenox

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Dispatch window dependencies (Dispatch.exe, built from native/)
Rust crates compiled into Dispatch.exe, among them gpui and its Windows platform (Apache-2.0, Zed Industries), gpui-component and gpui-kit (Apache-2.0), alacritty_terminal (Apache-2.0), wry (Apache-2.0 OR MIT, Tauri), cpal (Apache-2.0), windows (MIT OR Apache-2.0, Microsoft), image, serde and serde_json (MIT OR Apache-2.0). The full list with versions is in native/Cargo.lock; full texts are on each crate's page on crates.io.

## Bellyflop dependencies (resources/bin/bellyflop.exe, built from tools/bellyflop)
Rust crates compiled into bellyflop.exe, each under a permissive license (the first listed option applies):
- MIT OR Apache-2.0: windows, windows-core and the other windows-* crates (Microsoft), image, png, serde_json, base64, flate2, crc32fast, fdeflate, bitflags, cfg-if, itoa, num-traits, proc-macro2, quote, syn, serde_core
- MIT OR Apache-2.0 OR Zlib: miniz_oxide, bytemuck
- BSD-3-Clause OR Apache-2.0: moxcms, pxfm
- MIT: simd-adler32, zmij; MIT OR Unlicense: memchr, byteorder-lite; 0BSD OR MIT OR Apache-2.0: adler2
- (MIT OR Apache-2.0) AND Unicode-3.0: unicode-ident
Full texts: https://github.com/microsoft/windows-rs, https://github.com/image-rs/image and each crate's page on crates.io.
