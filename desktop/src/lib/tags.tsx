// Tags: "@Canva", "@Grab", "@ComfyUI" … in a message name an app, tool or skill. The message box offers them after "@"
// (above the files), draws them with the app's icon in place of the "@", and sent messages show the same chip.
// The activity trail uses the same icons for tool calls: an MCP call shows its app's mark and a readable name.
import { useSyncExternalStore, type ReactNode } from "react";
import {
  CommandLineIcon, DocumentTextIcon, GlobeAltIcon, ListBulletIcon, MagnifyingGlassIcon, PencilSquareIcon, PuzzlePieceIcon,
  QuestionMarkCircleIcon, SparklesIcon, UserGroupIcon, WrenchIcon,
} from "@heroicons/react/16/solid";
import { MCP_ICONS } from "./mcpIcons";

export type TagKind = "app" | "tool" | "skill";
/** icon: a brand key in MCP_ICONS, an image URL, or "" for the kind's own glyph. */
export type TagItem = { name: string; kind: TagKind; icon: string; server?: string };

type Conn = { id: string; catalog: string; label: string; name: string; icon: string };
type Tool = { id: string; name: string; iconData?: string; pageIcon?: string; detectedIcon?: string; hidden?: boolean };
type Skill = { name: string; enabled: boolean };

const BUILT_IN: TagItem[] = [
  { name: "ComfyUI", kind: "tool", icon: "./tools/comfyui.svg" },
  { name: "Blender", kind: "tool", icon: "./tools/blender.svg" },
  { name: "Unreal", kind: "tool", icon: "./tools/unreal.svg" },
  { name: "VoiceStudio", kind: "tool", icon: "./tools/voicestudio.png" },
];
// Dispatch's own MCP servers, for the trail only.
const DISPATCH_SERVERS: Record<string, TagItem> = {
  dispatch_bellyflop: { name: "Bellyflop", kind: "tool", icon: "./tools/bellyflop.svg" },
  dispatch_memory: { name: "Memory", kind: "tool", icon: "./tools/memory.svg" },
  dispatch_rustxng: { name: "Web search", kind: "tool", icon: "./tools/rustxng.svg" },
  dispatch_ddgs: { name: "Web search", kind: "tool", icon: "./tools/ddgs.svg" },
};

let state: { items: TagItem[]; servers: Record<string, TagItem>; re: RegExp | null } = { items: BUILT_IN, servers: { ...DISPATCH_SERVERS }, re: null };
const listeners = new Set<() => void>();
let started = false;

const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
function publish(items: TagItem[], servers: Record<string, TagItem>) {
  const seen = new Set<string>(), unique: TagItem[] = [];
  for (const it of items) { const k = it.name.toLowerCase(); if (it.name && !seen.has(k)) { seen.add(k); unique.push(it); } }
  const names = unique.map(i => i.name).sort((a, b) => b.length - a.length).map(escapeRe);
  state = { items: unique, servers, re: names.length ? new RegExp(`(^|[\\s(\\[])@(${names.join("|")})(?![\\w-])`, "gi") : null };
  listeners.forEach(l => l());
}

async function load() {
  const army = (window as any).army;
  const [conns, tools, skills] = await Promise.all([
    army?.connectors?.list().then((r: any) => (r?.connections || []) as Conn[]).catch(() => []),
    army?.customTools?.list().catch(() => []) as Promise<Tool[]>,
    army?.skills?.list().then((r: any) => (r?.skills || []) as Skill[]).catch(() => []),
  ]);
  const servers: Record<string, TagItem> = { ...DISPATCH_SERVERS };
  const apps: TagItem[] = ((conns || []) as Conn[]).map(c => {
    const item: TagItem = { name: c.label || c.name, kind: "app", icon: c.icon || c.catalog || c.id, server: `mcp_${c.id}` };
    servers[`mcp_${c.id}`] = item;
    return item;
  });
  const own: TagItem[] = ((tools || []) as Tool[]).filter(t => !t.hidden).map(t => ({ name: t.name, kind: "tool", icon: t.iconData || t.pageIcon || t.detectedIcon || "" }));
  const sk: TagItem[] = ((skills || []) as Skill[]).filter(s => s.enabled).map(s => ({ name: s.name, kind: "skill", icon: "" }));
  publish([...apps, ...own, ...BUILT_IN, ...sk], servers);
}

function start() {
  if (started) return; started = true;
  const army = (window as any).army;
  void load();
  for (const ev of ["connectors-changed", "custom-tools-changed", "skills-changed"]) army?.on?.(ev, () => void load());
}

/** The current catalog, for plain render helpers (Markdown) that cannot use a hook. */
export const tagState = () => state;

/** Everything that can be tagged, kept fresh while the app runs. */
export function useTags() {
  start();
  return useSyncExternalStore(cb => { listeners.add(cb); return () => listeners.delete(cb); }, () => state);
}

/** Best tag matches for what was typed after "@" (name starts with it, then contains it). */
export function rankTags(items: TagItem[], query: string, limit = 5): TagItem[] {
  const q = query.toLowerCase();
  if (!q) return items.filter(i => i.kind !== "skill").slice(0, limit);
  const scored: [number, TagItem][] = [];
  for (const it of items) { const n = it.name.toLowerCase().replace(/\s+/g, ""); const s = n.startsWith(q) ? 0 : n.includes(q) ? 1 : -1; if (s >= 0) scored.push([s * 100 + n.length, it]); }
  return scored.sort((a, b) => a[0] - b[0]).slice(0, limit).map(([, i]) => i);
}

/** Text split into plain parts and tags. */
export function splitTags(text: string, re: RegExp | null, items: TagItem[]): (string | { tag: TagItem; raw: string })[] {
  if (!re || !text.includes("@")) return [text];
  const out: (string | { tag: TagItem; raw: string })[] = []; let at = 0;
  for (const m of text.matchAll(re)) {
    const start = m.index! + m[1].length, raw = "@" + m[2];
    const tag = items.find(i => i.name.toLowerCase() === m[2].toLowerCase());
    if (!tag) continue;
    if (start > at) out.push(text.slice(at, start));
    out.push({ tag, raw }); at = start + raw.length;
  }
  if (at < text.length) out.push(text.slice(at));
  return out;
}

const MONO_MARK = /^\.\/tools\/(memory|rustxng|ddgs|blender|unreal|telegram|bellyflop)\.svg$/;
const KIND_GLYPH: Record<TagKind, typeof WrenchIcon> = { app: PuzzlePieceIcon, tool: WrenchIcon, skill: SparklesIcon };

/** The app's or tool's own mark; its kind's glyph when it has none. */
export function TagIcon({ tag, className = "tag-icon" }: { tag: Pick<TagItem, "icon" | "kind" | "name">; className?: string }) {
  const mark = MCP_ICONS[tag.icon];
  if (mark && "svg" in mark) return <span className={className} aria-hidden="true" dangerouslySetInnerHTML={{ __html: mark.svg }} />;
  if (mark && "src" in mark) return <span className={className} aria-hidden="true"><img src={mark.src} alt="" /></span>;
  if (mark) return <span className={className} aria-hidden="true"><svg viewBox="0 0 24 24" style={mark.color ? { color: mark.color } : undefined}><path d={mark.d} fill="currentColor" /></svg></span>;
  // Single-color marks of our own (no fill: they would draw black on the dark theme) take the text color.
  // The address must be absolute: a relative url() in a custom property resolves against the bundled stylesheet
  // (assets/), not the page, so the mask found nothing and the icon disappeared.
  if (MONO_MARK.test(tag.icon)) return <span className={className + " is-glyph"} aria-hidden="true"><i className="tag-mask" style={{ ["--mask" as string]: `url("${new URL(tag.icon, document.baseURI).href}")` }} /></span>;
  if (/^(data:|\.\/|https?:|\/)/.test(tag.icon)) return <span className={className} aria-hidden="true"><img src={tag.icon} alt="" /></span>;
  const Glyph = KIND_GLYPH[tag.kind];
  return <span className={className + " is-glyph"} aria-hidden="true"><Glyph /></span>;
}

/** A tag inside a sent message. */
export function TagChip({ tag }: { tag: TagItem }) {
  return <span className="tag-chip" title={tag.kind === "app" ? `${tag.name} app` : tag.kind === "skill" ? `${tag.name} skill` : `${tag.name} tool`}><TagIcon tag={tag} />{tag.name}</span>;
}

/** Plain text with its tags drawn as chips. */
export function withTags(text: string, re: RegExp | null, items: TagItem[], key = ""): ReactNode[] {
  return splitTags(text, re, items).map((p, i) => typeof p === "string" ? p : <TagChip key={`${key}t${i}`} tag={p.tag} />);
}

// ---------- tool calls in the activity trail ----------
const words = (s: string) => s.replace(/[-_]+/g, " ").replace(/([a-z])([A-Z])/g, "$1 $2").replace(/\s+/g, " ").trim().replace(/\b\w/g, c => c.toUpperCase());
const BUILTIN_GLYPH: [RegExp, typeof WrenchIcon][] = [
  [/^(bash|powershell|shell|exec_command|run_shell_command|run_command|terminal|local_shell|command)$/i, CommandLineIcon],
  [/^(read|view|view_file|read_file|read_many_files|notebookread|open)$/i, DocumentTextIcon],
  [/^(edit|write|multiedit|apply_patch|write_file|replace|create_file|notebookedit|str_replace_editor)$/i, PencilSquareIcon],
  [/^(grep|glob|search|grep_search|find|list_dir|ls|glob_search|codebase_search|toolsearch)$/i, MagnifyingGlassIcon],
  [/^(webfetch|websearch|web_search|web_fetch|google_web_search|fetch)$/i, GlobeAltIcon],
  [/^(agent|task|spawn_agent|sendmessage)$/i, UserGroupIcon],
  [/^(todowrite|update_plan|todo)$/i, ListBulletIcon],
  [/^(skill)$/i, SparklesIcon],
  [/^(askuserquestion)$/i, QuestionMarkCircleIcon],
];

export type ToolCall = { label: string; app?: TagItem; Glyph?: typeof WrenchIcon };
/** "mcp__mcp_canva__create-design" → Canva's mark and "Create Design"; "Bash" → a terminal glyph. */
export function describeTool(name: string, servers: Record<string, TagItem>): ToolCall {
  const m = /^mcp__(.+?)__(.+)$/.exec(name) || /^([a-z0-9_]+?)__(.+)$/i.exec(name);
  if (m) {
    const server = m[1], tool = m[2];
    const app = servers[server] || (/^claude_ai_(.+)$/.exec(server) ? { name: words(server.replace(/^claude_ai_/, "")), kind: "app" as const, icon: server.replace(/^claude_ai_/, "").toLowerCase().replace(/_/g, "") } : { name: words(server.replace(/^(mcp|dispatch)_/, "")), kind: "app" as const, icon: server.replace(/^(mcp|dispatch)_/, "").toLowerCase() });
    return { label: words(tool), app };
  }
  const hit = BUILTIN_GLYPH.find(([re]) => re.test(name));
  return { label: name, Glyph: hit ? hit[1] : WrenchIcon };
}
