import React, { useEffect, useState } from "react";
import { CheckIcon } from "@heroicons/react/16/solid";

export const AGENT_TOOLS = [
  { id: "bellyflop", name: "Bellyflop", description: "Use this computer: open apps, click, type and read any window (Windows)" },
  { id: "rustxng", name: "RustXNG", description: "Web search and page reading" },
  { id: "ddgs", name: "DDGS", description: "Images, videos and news" },
  { id: "comfyui", name: "ComfyUI", description: "Generate images, video, audio, music and 3D with local workflows" },
  { id: "voicestudio", name: "VoiceStudio", description: "Clone voices, generate speech, transcribe audio" },
  { id: "blender", name: "Blender", description: "Clean up, texture and export 3D models in Blender" },
  { id: "unreal", name: "Unreal Engine", description: "Work in the open Unreal editor: Blueprints, actors, levels, C++ and tests" },
];

type Extra = Record<string, string>;
type Conn = { id: string; name: string; label?: string; status?: string; icon?: string };
const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_|_$/g, "").slice(0, 40) || "mcp";
const MODES = [["all", "All apps"], ["pick", "Only these"], ["none", "None"]] as const;

/**
 * Which connected apps (Extensions > Connectors) the agent gets. All by default, so nobody has to approve each one;
 * "Only these" shows the connected apps to tick. Stored as extra.dispatch_apps: unset, "none" or a comma list of ids.
 */
export function AppsAccess({ extra, onChange }: { extra?: Extra; onChange: (extra: Extra) => void }) {
  const [conns, setConns] = useState<Conn[] | null>(null);
  useEffect(() => { (window as any).army.connectors?.list?.().then((l: Conn[]) => setConns(l.filter(c => c.status !== "expired"))).catch(() => setConns([])); }, []);
  const rule = (extra?.dispatch_apps || "").trim();
  // "Only these" with nothing ticked is stored as "none" but stays on "Only these" while the list is open.
  const [picking, setPicking] = useState(false);
  const mode = !rule || rule === "all" ? "all" : rule === "none" && !picking ? "none" : "pick";
  const picked = mode === "pick" ? rule.split(",").map(s => slug(s.trim())).filter(Boolean) : [];
  const write = (value: string) => { const next = { ...(extra || {}) }; if (value) next.dispatch_apps = value; else delete next.dispatch_apps; onChange(next); };
  const setMode = (m: string) => { setPicking(m === "pick"); write(m === "all" ? "" : m === "none" ? "none" : (conns || []).map(c => c.id).join(",") || "none"); };
  const toggle = (c: Conn) => { const on = picked.includes(slug(c.id)); const ids = (conns || []).filter(x => x.id === c.id ? !on : picked.includes(slug(x.id))).map(x => x.id); write(ids.length ? ids.join(",") : "none"); };
  const at = MODES.findIndex(([id]) => id === mode);
  return (
    <div className="apps-access">
      <div className="apps-seg" role="radiogroup" aria-label="Connected apps" style={{ "--at": at } as React.CSSProperties}>
        <span className="apps-seg-glider" aria-hidden="true" />
        {MODES.map(([id, text]) => <button type="button" role="radio" key={id} aria-checked={mode === id} onClick={() => setMode(id)}>{text}</button>)}
      </div>
      <div className={"apps-reveal" + (mode === "pick" ? " open" : "")} inert={mode !== "pick"}><div>
        {conns && conns.length === 0 && <p className="apps-empty">No apps are connected yet. Connect them under Extensions, Connectors.</p>}
        <div className="apps-list">
          {(conns || []).map(c => { const on = picked.includes(slug(c.id)); return (
            <button type="button" key={c.id} role="checkbox" aria-checked={on} className={"apps-item" + (on ? " on" : "")} onClick={() => toggle(c)}>
              <span className="apps-check" aria-hidden="true"><CheckIcon /></span>
              {c.icon && <img src={c.icon} alt="" />}
              <span>{c.name}{c.label ? <small> · {c.label}</small> : null}</span>
            </button>
          ); })}
        </div>
      </div></div>
    </div>
  );
}
