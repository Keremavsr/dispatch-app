// Writes the old app's app marks (desktop/src/lib/mcpIcons.ts) and tool marks as files the native app can load.
import fs from "node:fs";
const at = p => new URL(p, import.meta.url); const ts = fs.readFileSync(at("../../desktop/src/lib/mcpIcons.ts"), "utf8");
const body = ts.slice(ts.indexOf("= {", ts.indexOf("MCP_ICONS")) + 2).trim().replace(/;\s*$/, ""); const icons = JSON.parse(body.replace(/,(\s*[}\]])/g, "$1"));
fs.mkdirSync(at("../assets/connectors/"), { recursive: true }); let n = 0;
for (const [id, i] of Object.entries(icons)) {
  if (i.src) { const [head, data] = i.src.split(","); const ext = head.includes("svg") ? "svg" : "png"; fs.writeFileSync(at(`../assets/connectors/${id}.${ext}`), head.includes("base64") ? Buffer.from(data, "base64") : decodeURIComponent(data)); }
  else fs.writeFileSync(at(`../assets/connectors/${id}.svg`), (i.svg || `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="${i.color || "#f5f5f7"}" d="${i.d}"/></svg>`).replaceAll("currentColor", "#f5f5f7"));
  n++;
}
fs.mkdirSync(at("../assets/tools/"), { recursive: true });
for (const f of fs.readdirSync(at("../../desktop/public/tools/"))) fs.copyFileSync(at(`../../desktop/public/tools/${f}`), at(`../assets/tools/${f}`));
console.log(n, "app marks");
