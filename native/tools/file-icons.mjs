// Copies the file icons (Material Icon Theme, MIT) the old interface uses into assets/files, with the table of names.
import fs from "node:fs";
const dir = new URL("../../desktop/src/components/", import.meta.url), out = new URL("../assets/files/", import.meta.url); fs.mkdirSync(out, { recursive: true });
const data = fs.readFileSync(new URL("fileIconData.ts", dir), "utf8"), tsx = fs.readFileSync(new URL("FileIcon.tsx", dir), "utf8");
const sprite = JSON.parse(data.match(/ICON_SPRITE\s*(?::[^=]+)?=\s*("(?:[^"\\]|\\.)*")/)[1]); let n = 0;
for (const m of sprite.matchAll(/<symbol id="mi-([^"]+)"([^>]*)>([\s\S]*?)<\/symbol>/g)) { fs.writeFileSync(new URL(m[1] + ".svg", out), `<svg xmlns="http://www.w3.org/2000/svg"${m[2]}>${m[3]}</svg>\n`); n++; }
const table = name => Object.fromEntries([...tsx.match(new RegExp(`const ${name}[^=]*= \\{([\\s\\S]*?)\\n\\};`))[1].matchAll(/^\s*"?([^":\s]+)"?:\s*"([^"]+)"/gm)].map(m => [m[1], m[2]]));
fs.writeFileSync(new URL("icons.json", out), JSON.stringify({ names: table("FILE_NAMES"), ext: table("EXT_ICONS"), dirs: table("DIR_ICONS") }));
fs.writeFileSync(new URL("LICENSE", out), data.split("\n").filter(l => l.startsWith("//")).map(l => l.slice(3)).join("\n") + "\n"); console.log(n, "icons");
