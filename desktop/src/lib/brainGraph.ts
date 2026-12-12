// Second brain: the note data the panel gets from vault-ui.cjs, the filters of the note list, and the 2D force
// layout of the map. Kept free of React and the DOM so it can be tested and reused.

export type BrainNote = {
  path: string; title: string; kind: string; summary: string; project: string; folder: string;
  pinned: boolean; visibility: string; validity: string; review_at: string; updated: string; mtime: number; size: number;
  archived: boolean; hidden: boolean; scopes: string[]; sha256?: string; id?: string; name?: string;
};
export type BrainEdge = { from: string; to: string; type: "link" | "mention" | "supersedes" };
export type BrainList = {
  enabled: boolean; missing?: boolean; error?: string; vaultPath?: string; root?: string; companionDir?: string; store?: string; project?: string;
  projects?: string[]; folders?: string[]; notes?: BrainNote[]; edges?: BrainEdge[]; tree?: { dir: string; count: number }[];
};

const LESSON_KIND = /^(lesson|pattern|ders|kalip|kalıp)$/i;
export const isLesson = (n: Pick<BrainNote, "kind" | "path">) => LESSON_KIND.test(n.kind) || /^knowledge\/(dersler|kaliplar)\//i.test(n.path);
const FOLD: Record<string, string> = { "ı": "i", "İ": "i", "ş": "s", "Ş": "s", "ğ": "g", "Ğ": "g", "ü": "u", "Ü": "u", "ö": "o", "Ö": "o", "ç": "c", "Ç": "c" };
export const fold = (s: string) => String(s || "").replace(/[ıİşŞğĞüÜöÖçÇ]/g, c => FOLD[c]).toLowerCase();

/** The note a [[wikilink]] or vault path written in `from` points to, by the same rules as the map's links
 *  (vault-ui.cjs edgesFor): exact path, path relative to the note, a unique path ending, file name, id, name or title. */
export function resolveLink(notes: Pick<BrainNote, "path" | "title" | "id" | "name">[], raw: string, from = ""): string | null {
  const t = String(raw).replace(/^\[\[|\]\]$/g, "").split("|")[0].split("#")[0].trim().replace(/\\/g, "/").replace(/^\.?\//, "");
  if (!t) return null;
  const low = (x: string) => x.toLowerCase();
  const byPath = new Map(notes.map(n => [low(n.path), n.path]));
  const direct = byPath.get(low(t)) || byPath.get(low(`${t}.md`));
  if (direct) return direct;
  if (t.includes("/")) {
    const parts = [...from.split("/").slice(0, -1), ...t.split("/")], rel: string[] = [];
    for (const s of parts) { if (s === "..") rel.pop(); else if (s && s !== ".") rel.push(s); }
    const r = rel.join("/"), hit = byPath.get(low(r)) || byPath.get(low(`${r}.md`));
    if (hit) return hit;
    const tail = notes.filter(n => low(n.path).endsWith("/" + low(t)) || low(n.path).endsWith("/" + low(t) + ".md"));
    if (tail.length === 1) return tail[0].path;
  }
  const base = fold(t.split("/").pop()!.replace(/\.md$/i, ""));
  const one = (list: string[]) => (list.length === 1 ? list[0] : null);
  return one(notes.filter(n => fold(n.path.split("/").pop()!.replace(/\.md$/i, "")) === base).map(n => n.path))
    || one([...new Set(notes.filter(n => [n.id, n.name, n.title].some(v => v && fold(v) === fold(t))).map(n => n.path))]);
}

/** The group a note is drawn and filtered in: its project, or its top folder (Ana, knowledge, daily…). */
export function groupOf(n: Pick<BrainNote, "path" | "project" | "archived">): string {
  if (n.archived) return "Arsiv";
  const m = n.path.match(/^projeler\/([^/]+)\//i);
  if (m) return m[1];
  const top = n.path.includes("/") ? n.path.split("/")[0] : "";
  return top || "/";
}

export type Filter = { folder: string; kind: string; project: string; query: string; archived: boolean; hidden: boolean; ranked?: string[] | null };
export const emptyFilter: Filter = { folder: "", kind: "", project: "", query: "", archived: false, hidden: true, ranked: null };

/** Notes that pass the filter, pinned first, then newest. With search results (ranked), their order wins. */
export function filterNotes(notes: BrainNote[], f: Filter): BrainNote[] {
  const q = fold(f.query.trim());
  const rank = new Map((f.ranked || []).map((p, i) => [p, i]));
  const list = notes.filter(n => {
    if (f.folder && !(n.path === f.folder || n.path.startsWith(f.folder.replace(/\/$/, "") + "/"))) return false;
    if (!f.archived && n.archived && !f.folder.toLowerCase().startsWith("arsiv")) return false;
    if (!f.hidden && n.hidden) return false;
    if (f.kind && fold(f.kind === "-" ? "" : f.kind) !== fold(n.kind)) return false;
    if (f.project && fold(f.project) !== fold(n.project)) return false;
    if (q && !rank.has(n.path) && !fold([n.title, n.path, n.summary, n.kind].join(" ")).includes(q)) return false;
    return true;
  });
  return list.sort((a, b) => {
    if (rank.size) { const ra = rank.has(a.path) ? rank.get(a.path)! : 1e9, rb = rank.has(b.path) ? rank.get(b.path)! : 1e9; if (ra !== rb) return ra - rb; }
    return Number(b.pinned) - Number(a.pinned) || b.updated.localeCompare(a.updated) || a.path.localeCompare(b.path);
  });
}

/** Kinds in use, most common first. */
export function kindsOf(notes: BrainNote[]): [string, number][] {
  const m = new Map<string, number>();
  for (const n of notes) m.set(n.kind || "-", (m.get(n.kind || "-") || 0) + 1);
  return [...m].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}

// ── Map ─────────────────────────────────────────────────────────────────────
export type GNode = { id: string; label: string; group: string; hub: boolean; x: number; y: number; vx: number; vy: number; r: number; pinned: boolean; lesson: boolean; archived: boolean; hidden: boolean; fixed?: boolean };
export type GLink = { a: number; b: number; type: "hub" | BrainEdge["type"] };
export type Graph = { nodes: GNode[]; links: GLink[]; groups: string[] };

// Small stable hash, so the same vault lays out the same way every time.
const hash = (s: string) => { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return ((h >>> 0) % 100000) / 100000; };

/** Notes as nodes around one hub per group (project or folder); links, mentions and supersedes as edges. */
export function buildGraph(notes: BrainNote[], edges: BrainEdge[], { group = "", archived = false }: { group?: string; archived?: boolean } = {}): Graph {
  const shown = notes.filter(n => (archived || !n.archived) && (!group || groupOf(n) === group));
  const groups = [...new Set(shown.map(groupOf))].sort((a, b) => a.localeCompare(b));
  const nodes: GNode[] = [], index = new Map<string, number>();
  groups.forEach((g, i) => {
    const angle = (i / Math.max(1, groups.length)) * Math.PI * 2, R = groups.length > 1 ? 260 + groups.length * 8 : 0;
    index.set("hub:" + g, nodes.length);
    nodes.push({ id: "hub:" + g, label: g, group: g, hub: true, x: Math.cos(angle) * R, y: Math.sin(angle) * R, vx: 0, vy: 0, r: 9, pinned: false, lesson: false, archived: g === "Arsiv", hidden: false });
  });
  for (const n of shown) {
    const g = groupOf(n), hub = nodes[index.get("hub:" + g)!], a = hash(n.path) * Math.PI * 2, d = 30 + hash(n.path + "#") * 70;
    index.set(n.path, nodes.length);
    nodes.push({ id: n.path, label: n.title, group: g, hub: false, x: hub.x + Math.cos(a) * d, y: hub.y + Math.sin(a) * d, vx: 0, vy: 0, r: n.pinned ? 6 : isLesson(n) ? 5.5 : 4, pinned: n.pinned, lesson: isLesson(n), archived: n.archived, hidden: n.hidden });
  }
  const links: GLink[] = [];
  for (const n of shown) links.push({ a: index.get("hub:" + groupOf(n))!, b: index.get(n.path)!, type: "hub" });
  for (const e of edges) { const a = index.get(e.from), b = index.get(e.to); if (a != null && b != null && a !== b) links.push({ a, b, type: e.type }); }
  return { nodes, links, groups };
}

/** One step of the force layout: grid-based repulsion (near neighbours only), springs, a pull to the centre. */
export function tick(g: Graph, alpha: number) {
  const { nodes, links } = g, cell = 80, grid = new Map<string, number[]>();
  nodes.forEach((n, i) => { const k = `${Math.floor(n.x / cell)},${Math.floor(n.y / cell)}`; (grid.get(k) || grid.set(k, []).get(k)!).push(i); });
  for (let i = 0; i < nodes.length; i++) {
    const n = nodes[i], cx = Math.floor(n.x / cell), cy = Math.floor(n.y / cell);
    for (let dx = -1; dx <= 1; dx++) for (let dy = -1; dy <= 1; dy++) {
      for (const j of grid.get(`${cx + dx},${cy + dy}`) || []) {
        if (j <= i) continue;
        const m = nodes[j]; let x = n.x - m.x, y = n.y - m.y, d2 = x * x + y * y;
        if (d2 > cell * cell) continue;
        if (d2 < 0.01) { x = hash(n.id + m.id) - 0.5; y = hash(m.id + n.id) - 0.5; d2 = x * x + y * y + 0.01; }
        const strength = (n.hub || m.hub ? 2400 : 900) * alpha / d2;
        n.vx += x * strength; n.vy += y * strength; m.vx -= x * strength; m.vy -= y * strength;
      }
    }
  }
  for (const l of links) {
    const a = nodes[l.a], b = nodes[l.b], x = b.x - a.x, y = b.y - a.y, d = Math.sqrt(x * x + y * y) || 1;
    const want = l.type === "hub" ? 46 + Math.min(80, Math.sqrt(nodes.length) * 2) : 90, k = (l.type === "hub" ? 0.06 : 0.03) * alpha;
    const f = (d - want) * k / d;
    if (!a.fixed) { a.vx += x * f * (a.hub ? 0.2 : 1); a.vy += y * f * (a.hub ? 0.2 : 1); }
    if (!b.fixed) { b.vx -= x * f * (b.hub ? 0.2 : 1); b.vy -= y * f * (b.hub ? 0.2 : 1); }
  }
  for (const n of nodes) {
    if (n.fixed) { n.vx = n.vy = 0; continue; }
    n.vx -= n.x * 0.004 * alpha; n.vy -= n.y * 0.004 * alpha;
    n.vx *= 0.6; n.vy *= 0.6;
    const v = Math.sqrt(n.vx * n.vx + n.vy * n.vy), max = 40;
    if (v > max) { n.vx *= max / v; n.vy *= max / v; }
    n.x += n.vx; n.y += n.vy;
  }
}
/** Runs the layout to rest. 300 steps take a few milliseconds for a few hundred notes. */
export function layout(g: Graph, steps = 300): Graph {
  for (let i = 0; i < steps; i++) tick(g, 1 - i / steps * 0.9);
  return g;
}
export function bounds(nodes: GNode[]) {
  if (!nodes.length) return { x: -100, y: -100, w: 200, h: 200 };
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const n of nodes) { x0 = Math.min(x0, n.x); y0 = Math.min(y0, n.y); x1 = Math.max(x1, n.x); y1 = Math.max(y1, n.y); }
  return { x: x0, y: y0, w: Math.max(1, x1 - x0), h: Math.max(1, y1 - y0) };
}
/** The node under a point (in graph units), hubs and bigger nodes first. */
export function nodeAt(nodes: GNode[], x: number, y: number, slack = 4): number {
  let best = -1, bestD = Infinity;
  for (let i = 0; i < nodes.length; i++) { const n = nodes[i], d = Math.hypot(n.x - x, n.y - y); if (d <= n.r + slack && d < bestD) { best = i; bestD = d; } }
  return best;
}
/** Colour token of a group: one of the app's eight agent colours, the same group always the same one. */
export function groupColor(groups: string[], group: string): string {
  if (group === "Arsiv") return "--text-3";
  const i = groups.filter(g => g !== "Arsiv").indexOf(group);
  return `--agent-${(i < 0 ? 0 : i) % 8}`;
}
