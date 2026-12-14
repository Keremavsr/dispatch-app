import React, { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { FolderIcon } from "@heroicons/react/16/solid";
import type { CustomTool } from "../lib/types";

/** Tool tabs in the rail, in a scroll area of their own. Like Discord servers, drag one tool onto another to put them in
 * a folder; click a folder to open or close it, right-click it to rename or ungroup. One layout for every tab, kept in
 * ~/.dispatch/ui.json (it used to live in each tab's localStorage, and a tab that started before its tools had loaded
 * wrote an empty layout over it, so folders vanished after a restart or an update). */
type Folder = { id: string; name: string; items: string[]; open: boolean };
type Layout = { order: string[]; folders: Folder[] };
const KEY = "dispatch.railFolders";
const DRAG = "application/x-dispatch-rail-tool";

const valid = (v: any): v is Layout => !!v && Array.isArray(v.order) && Array.isArray(v.folders);
function loadLocal(): Layout {
  try { const v = JSON.parse(localStorage.getItem(KEY) || ""); if (valid(v)) return v; } catch {}
  return { order: [], folders: [] };
}
const uiApi = () => (window as any).army?.ui;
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
  const [raw, setRaw] = useState<Layout>(loadLocal);
  const layout = useMemo(() => normalize(raw, ids), [raw, ids]);
  const [dragging, setDragging] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ id: string; x: number; y: number; renaming?: boolean } | null>(null);
  const [name, setName] = useState("");
  const menuBox = useRef<HTMLDivElement>(null);
  // The shared layout: read at start and whenever this tab comes back to the front (another tab may have changed it).
  useEffect(() => {
    const pull = () => { uiApi()?.get?.().then((ui: any) => {
      if (valid(ui?.railFolders)) setRaw(ui.railFolders);
      else { const local = loadLocal(); if (local.folders.length) uiApi()?.set?.({ railFolders: local }); } // first run: move the old per-tab layout over
    }).catch(() => {}); };
    pull();
    const onVis = () => { if (document.visibilityState === "visible") pull(); };
    document.addEventListener("visibilitychange", onVis); window.addEventListener("focus", pull);
    return () => { document.removeEventListener("visibilitychange", onVis); window.removeEventListener("focus", pull); };
  }, []);
  const byId = (id: string) => tools.find(t => t.id === id);
  // Saved only on a change the user makes, never from a render with a half-loaded tool list.
  const update = (fn: (l: Layout) => Layout) => setRaw(r => {
    const next = normalize(fn(normalize(r, ids)), ids);
    if (ids.length) { uiApi()?.set?.({ railFolders: next }); try { localStorage.setItem(KEY, JSON.stringify(next)); } catch {} }
    return next;
  });
  useEffect(() => {
    if (!menu) return;
    const away = (e: MouseEvent) => { if (!menuBox.current?.contains(e.target as Node)) setMenu(null); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") setMenu(null); };
    const t = setTimeout(() => document.addEventListener("mousedown", away));
    document.addEventListener("keydown", esc); window.addEventListener("blur", () => setMenu(null), { once: true });
    return () => { clearTimeout(t); document.removeEventListener("mousedown", away); document.removeEventListener("keydown", esc); };
  }, [menu]);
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

  // Right-click: the app's own dropdown at the pointer (not a dialog). Rename happens in place inside it.
  const openFolderMenu = (e: React.MouseEvent, f: Folder) => {
    e.preventDefault();
    setName(f.name);
    setMenu({ id: f.id, x: Math.min(e.clientX, window.innerWidth - 220), y: Math.min(e.clientY, window.innerHeight - 110) });
  };
  const rename = (id: string) => { const n = name.trim().slice(0, 24); if (n) update(l => ({ ...l, folders: l.folders.map(x => x.id === id ? { ...x, name: n } : x) })); setMenu(null); };
  const ungroup = (id: string) => { update(l => ({ order: l.order.flatMap(x => x === "f:" + id ? (l.folders.find(f => f.id === id)?.items || []) : [x]), folders: l.folders.filter(x => x.id !== id) })); setMenu(null); };
  const menuFolder = menu && layout.folders.find(f => f.id === menu.id);

  return <div className={"rail-tools" + (over === "loose" ? " drop-loose" : "")} {...dropProps("loose", dropLoose)}>
    {layout.order.map(key => {
      if (!key.startsWith("f:")) { const t = byId(key); return t ? toolButton(t) : null; }
      const f = layout.folders.find(x => "f:" + x.id === key); if (!f) return null;
      const items = f.items.map(byId).filter(Boolean) as CustomTool[];
      const hasActive = items.some(t => current === "tool:" + t.id);
      return <div key={key} className={"rail-folder" + (f.open ? " open" : "") + (hasActive && !f.open ? " has-active" : "")}>
        <button type="button" className={"rail-item rail-folder-head" + (over === key ? " drop-target" : "")} aria-expanded={f.open} aria-label={`${f.name} folder`} title={f.name}
          onClick={() => update(l => ({ ...l, folders: l.folders.map(x => x.id === f.id ? { ...x, open: !x.open } : x) }))}
          onContextMenu={e => openFolderMenu(e, f)} {...dropProps(key, m => dropOnFolder(f.id, m))}>
          <span className="rail-folder-icon" aria-hidden="true">
            <FolderIcon className="rail-folder-open-icon" />
            <span className="rail-folder-grid">{items.slice(0, 4).map(t => <span key={t.id}>{icon(t)}</span>)}</span>
          </span>
          <span>{f.name.length > 9 ? f.name.slice(0, 8) + "…" : f.name}</span>
        </button>
        <div className="rail-folder-body"><div className="rail-folder-inner">{items.map(toolButton)}</div></div>
      </div>;
    })}
    {menu && menuFolder && createPortal(<div ref={menuBox} className="popover rail-folder-menu" role="menu" style={{ position: "fixed", left: menu.x, top: menu.y }} onContextMenu={e => e.preventDefault()}>
      {menu.renaming
        ? <form className="rail-folder-rename" onSubmit={e => { e.preventDefault(); rename(menu.id); }}>
            <input autoFocus aria-label="Folder name" value={name} maxLength={24} onChange={e => setName(e.target.value)} onFocus={e => e.currentTarget.select()} />
          </form>
        : <>
            <button type="button" className="button menu-item" role="menuitem" autoFocus onClick={() => setMenu({ ...menu, renaming: true })}>Rename</button>
            <button type="button" className="button menu-item" role="menuitem" onClick={() => ungroup(menu.id)}>Ungroup</button>
          </>}
    </div>, document.body)}
  </div>;
}
