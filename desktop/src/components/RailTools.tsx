import React, { useEffect, useMemo, useState } from "react";
import { FolderIcon } from "@heroicons/react/16/solid";
import type { CustomTool } from "../lib/types";
import { ask } from "./ask";

/** Tool tabs in the rail, in a scroll area of their own. Like Discord servers, drag one tool onto another to put them in
 * a folder; click a folder to open or close it, right-click it to rename or ungroup. Saved per computer (localStorage). */
type Folder = { id: string; name: string; items: string[]; open: boolean };
type Layout = { order: string[]; folders: Folder[] };
const KEY = "dispatch.railFolders";
const DRAG = "application/x-dispatch-rail-tool";

function load(): Layout {
  try { const v = JSON.parse(localStorage.getItem(KEY) || ""); if (v && Array.isArray(v.order) && Array.isArray(v.folders)) return v; } catch {}
  return { order: [], folders: [] };
}
/** Drops tools that are gone, adds new ones at the end, dissolves folders with fewer than two tools. */
function normalize(l: Layout, ids: string[]): Layout {
  const have = new Set(ids);
  let folders = l.folders.map(f => ({ ...f, items: f.items.filter(i => have.has(i)) }));
  const order: string[] = [];
  for (const id of l.order) {
    const f = folders.find(x => "f:" + x.id === id);
    if (f) { if (f.items.length >= 2) order.push(id); else if (f.items.length === 1) order.push(f.items[0]); }
    else if (have.has(id) && !folders.some(x => x.items.includes(id))) order.push(id);
  }
  folders = folders.filter(f => f.items.length >= 2 && order.includes("f:" + f.id));
  const placed = new Set([...order, ...folders.flatMap(f => f.items)]);
  for (const id of ids) if (!placed.has(id)) order.push(id);
  return { order: [...new Set(order)], folders };
}

export function RailTools({ tools, current, go, icon }: { tools: CustomTool[]; current: string; go: (view: string) => void; icon: (t: CustomTool) => React.ReactNode }) {
  const ids = useMemo(() => tools.map(t => t.id), [tools]);
  const [raw, setRaw] = useState<Layout>(load);
  const layout = useMemo(() => normalize(raw, ids), [raw, ids]);
  const [dragging, setDragging] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  useEffect(() => { try { localStorage.setItem(KEY, JSON.stringify(layout)); } catch {} }, [layout]);
  const byId = (id: string) => tools.find(t => t.id === id);
  const update = (fn: (l: Layout) => Layout) => setRaw(r => normalize(fn(normalize(r, ids)), ids));
  // Takes a tool out of wherever it is (top level or a folder).
  const detach = (l: Layout, id: string): Layout => ({ order: l.order.filter(x => x !== id), folders: l.folders.map(f => ({ ...f, items: f.items.filter(x => x !== id) })) });

  const dropOnTool = (target: string, moved: string) => update(l => {
    if (target === moved) return l;
    const inFolder = l.folders.find(f => f.items.includes(target));
    const d = detach(l, moved);
    if (inFolder) return { ...d, folders: d.folders.map(f => f.id === inFolder.id ? { ...f, items: [...f.items.slice(0, f.items.indexOf(target) + 1), moved, ...f.items.slice(f.items.indexOf(target) + 1)] } : f) };
    const id = Math.random().toString(36).slice(2, 8);
    return { order: d.order.map(x => x === target ? "f:" + id : x), folders: [...d.folders, { id, name: "Folder", items: [target, moved], open: true }] };
  });
  const dropOnFolder = (fid: string, moved: string) => update(l => { const d = detach(l, moved); return { ...d, folders: d.folders.map(f => f.id === fid ? { ...f, items: [...f.items, moved], open: true } : f) }; });
  const dropLoose = (moved: string) => update(l => { const d = detach(l, moved); return { ...d, order: [...d.order, moved] }; });

  const dragProps = (id: string) => ({
    draggable: true,
    onDragStart: (e: React.DragEvent) => { e.dataTransfer.setData(DRAG, id); e.dataTransfer.effectAllowed = "move"; setDragging(id); },
    onDragEnd: () => { setDragging(null); setOver(null); },
  });
  const dropProps = (key: string, onDrop: (moved: string) => void) => ({
    onDragOver: (e: React.DragEvent) => { if (!e.dataTransfer.types.includes(DRAG)) return; e.preventDefault(); e.stopPropagation(); if (over !== key) setOver(key); },
    onDragLeave: () => setOver(o => o === key ? null : o),
    onDrop: (e: React.DragEvent) => { const moved = e.dataTransfer.getData(DRAG); e.preventDefault(); e.stopPropagation(); setOver(null); setDragging(null); if (moved) onDrop(moved); },
  });

  const toolButton = (t: CustomTool) => {
    const on = current === "tool:" + t.id;
    return <button type="button" key={t.id} className={"rail-item rail-tool" + (on ? " active" : "") + (over === t.id ? " drop-target" : "") + (dragging === t.id ? " dragging" : "")}
      aria-current={on ? "page" : undefined} aria-label={t.name} title={t.name} onClick={() => go("tool:" + t.id)} {...dragProps(t.id)} {...dropProps(t.id, m => dropOnTool(t.id, m))}>
      {icon(t)}<span>{t.name.length > 9 ? t.name.slice(0, 8) + "…" : t.name}</span>
    </button>;
  };

  const folderMenu = async (f: Folder) => {
    const choice = await ask.choose(f.name, { options: [{ id: "rename", label: "Rename", primary: true }, { id: "ungroup", label: "Ungroup" }] });
    if (choice === "rename") { const name = (await ask.prompt("Rename folder", "Name", f.name))?.trim(); if (name) update(l => ({ ...l, folders: l.folders.map(x => x.id === f.id ? { ...x, name: name.slice(0, 24) } : x) })); }
    if (choice === "ungroup") update(l => ({ order: l.order.flatMap(x => x === "f:" + f.id ? f.items : [x]), folders: l.folders.filter(x => x.id !== f.id) }));
  };

  return <div className={"rail-tools" + (over === "loose" ? " drop-loose" : "")} {...dropProps("loose", dropLoose)}>
    {layout.order.map(key => {
      if (!key.startsWith("f:")) { const t = byId(key); return t ? toolButton(t) : null; }
      const f = layout.folders.find(x => "f:" + x.id === key); if (!f) return null;
      const items = f.items.map(byId).filter(Boolean) as CustomTool[];
      const hasActive = items.some(t => current === "tool:" + t.id);
      return <div key={key} className={"rail-folder" + (f.open ? " open" : "") + (hasActive && !f.open ? " has-active" : "")}>
        <button type="button" className={"rail-item rail-folder-head" + (over === key ? " drop-target" : "")} aria-expanded={f.open} aria-label={`${f.name} folder`} title={`${f.name} (right-click to rename or ungroup)`}
          onClick={() => update(l => ({ ...l, folders: l.folders.map(x => x.id === f.id ? { ...x, open: !x.open } : x) }))}
          onContextMenu={e => { e.preventDefault(); void folderMenu(f); }} {...dropProps(key, m => dropOnFolder(f.id, m))}>
          <span className="rail-folder-icon" aria-hidden="true">
            <FolderIcon className="rail-folder-open-icon" />
            <span className="rail-folder-grid">{items.slice(0, 4).map(t => <span key={t.id}>{icon(t)}</span>)}</span>
          </span>
          <span>{f.name.length > 9 ? f.name.slice(0, 8) + "…" : f.name}</span>
        </button>
        <div className="rail-folder-body"><div className="rail-folder-inner">{items.map(toolButton)}</div></div>
      </div>;
    })}
  </div>;
}
