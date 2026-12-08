import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChatBubbleLeftIcon, FolderIcon, PlusIcon, XMarkIcon, PaperAirplaneIcon } from "@heroicons/react/16/solid";
import { ask } from "../components/ask";

type Tab = { id: number; name: string; path: string; active: boolean; running?: number; needs?: number; working?: number };
type State = { max: number; from: number | null; telegram: number | null; tabs: Tab[] };
const api = () => (window as any).army.tabs;
const NEEDS_HOLD = 1500;

/** Project tabs in the top bar. Every tab is a project whose agents keep working while another tab is in front. */
// remoteWorkspace: connected to another computer, the folder open there (the tab list itself is this computer's)
export function ProjectTabs({ recent, onError, remoteWorkspace = "" }: { recent: string[]; onError: (e: string) => void; remoteWorkspace?: string }) {
  const remoteName = remoteWorkspace.split(/[\\/]/).filter(Boolean).pop() || "";
  const [state, setState] = useState<State | null>(null);
  const [menu, setMenu] = useState(false);
  const strip = useRef<HTMLDivElement>(null);
  const glider = useRef<HTMLSpanElement>(null);
  const wrap = useRef<HTMLDivElement>(null);
  // "Needs you" shows only once it has lasted a moment: a menu the CLI answers itself (a trusted folder, an auto-approved
  // command) or an agent restarting flashed the dot yellow between two spinner turns.
  const needsSince = useRef(new Map<number, number>());
  const [, recheck] = useState(0);
  useEffect(() => {
    const now = Date.now(), seen = needsSince.current;
    for (const t of state?.tabs || []) { if (t.needs) { if (!seen.has(t.id)) seen.set(t.id, now); } else seen.delete(t.id); }
    for (const id of [...seen.keys()]) if (!state?.tabs.some(t => t.id === id)) seen.delete(id);
    const wait = Math.min(...[...seen.values()].map(at => at + NEEDS_HOLD - now).filter(ms => ms > 0));
    if (!Number.isFinite(wait)) return;
    const timer = setTimeout(() => recheck(n => n + 1), wait + 20);
    return () => clearTimeout(timer);
  }, [state]);
  useEffect(() => {
    if (!api()) return;
    api().list().then(setState).catch(() => {});
    return (window as any).army.on("tabs", (s: State) => setState(s));
  }, []);
  // Ctrl+Tab / Ctrl+Shift+Tab, like a browser.
  useEffect(() => {
    const key = (e: KeyboardEvent) => { if (e.ctrlKey && e.key === "Tab") { e.preventDefault(); void api()?.step(e.shiftKey ? -1 : 1); } };
    window.addEventListener("keydown", key); return () => window.removeEventListener("keydown", key);
  }, []);
  useEffect(() => {
    if (!menu) return;
    const away = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) setMenu(false); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") setMenu(false); };
    document.addEventListener("mousedown", away); document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", away); document.removeEventListener("keydown", esc); };
  }, [menu]);
  // The pill behind the active tab glides to it. Arriving from another tab, it starts where that tab was.
  useLayoutEffect(() => {
    const g = glider.current, s = strip.current; if (!g || !s || !state) return;
    const items = s.querySelectorAll<HTMLElement>(".ptab");
    const i = state.tabs.findIndex(t => t.active), el = items[i]; if (!el) return;
    const place = (x: HTMLElement) => { g.style.transform = `translateX(${x.offsetLeft}px)`; g.style.width = `${x.offsetWidth}px`; };
    const from = state.from != null ? items[state.from] : null;
    if (from && from !== el) { g.style.transition = "none"; place(from); void g.offsetWidth; g.style.transition = ""; }
    place(el);
    // On start the tabs still change size (the display font loads, the strip settles): keep the pill on the active
    // tab without a glide until then, so it never sits between two tabs.
    const settle = () => { const cur = s.querySelectorAll<HTMLElement>(".ptab")[state.tabs.findIndex(t => t.active)]; if (!cur) return; g.style.transition = "none"; place(cur); void g.offsetWidth; g.style.transition = ""; };
    let first = true; // the observer's first call is just its start: let a tab switch glide
    const ro = new ResizeObserver(() => { if (first) { first = false; return; } settle(); });
    ro.observe(s); items.forEach(x => ro.observe(x));
    if (document.fonts && document.fonts.status !== "loaded") void document.fonts.ready.then(settle);
    return () => ro.disconnect();
  }, [state]);
  if (!state) return null;
  const open = state.tabs;
  const full = open.length >= state.max;
  const closeTab = async (t: Tab) => {
    if ((t.running || 0) > 0 && !(await ask.confirm(`Close ${t.name}?`, { description: `Its ${t.running} ${t.running === 1 ? "agent stops" : "agents stop"}. Chats stay; open the folder again to continue where it left off.`, action: "Close tab", danger: true }))) return;
    try { await api().close(t.id); } catch (e) { onError(String(e)); }
  };
  const openFolder = async (folder?: string) => { setMenu(false); try { await api().open(folder); } catch (e) { onError(String(e)); } };
  const openBlank = async () => { setMenu(false); try { await api().openBlank(); } catch (e) { onError(String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, "")); } };
  const others = recent.filter(w => !open.some(t => t.path && t.path.toLowerCase() === w.toLowerCase())).slice(0, 8);
  return (
    <div className="ptabs" ref={wrap}>
      <div className="ptab-strip" ref={strip} role="tablist" aria-label="Projects">
        <span className="ptab-glider" ref={glider} aria-hidden="true" />
        {open.map(t => {
          const needs = !!t.needs && Date.now() - (needsSince.current.get(t.id) ?? Date.now()) >= NEEDS_HOLD;
          const tone = needs ? "needs" : t.working ? "working" : t.running ? "running" : "idle";
          const label = needs ? `${t.needs} need you` : t.working ? `${t.working} working` : t.running ? `${t.running} running` : "No agents running";
          return (
            <div key={t.id} className={"ptab" + (t.active ? " active" : "")} title={`${(t.active && remoteName ? remoteWorkspace : t.path) || t.name} · ${label}`}
              onMouseDown={e => { if (e.button === 1 && open.length > 1) { e.preventDefault(); void closeTab(t); } }}>
              <button type="button" role="tab" aria-selected={t.active} className="ptab-main" onClick={() => void api().switch(t.id)}>
                <span className={"ptab-dot " + tone} aria-label={label} />
                <span className="ptab-name">{t.active && remoteName ? remoteName : t.name}</span>
                {state.telegram === t.id && open.length > 1 && <PaperAirplaneIcon className="ptab-tg" aria-label="Telegram messages without @name come here" />}
              </button>
              {open.length > 1 && <button type="button" className="ptab-close" aria-label={`Close ${t.name}`} onClick={() => void closeTab(t)}><XMarkIcon aria-hidden="true" /></button>}
            </div>
          );
        })}
      </div>
      <button type="button" className="ptab-add" aria-label="Open a project in a new tab" aria-expanded={menu} disabled={full} title={full ? `Up to ${state.max} projects can be open` : "New tab (Ctrl+Tab switches)"} onClick={() => setMenu(v => !v)}><PlusIcon aria-hidden="true" /></button>
      {menu && <div className="popover ptab-menu" role="menu">
        <button type="button" className="button menu-item" role="menuitem" title="Starts right away in a folder of its own under Dispatch Chats in your home folder" onClick={() => void openBlank()}><ChatBubbleLeftIcon aria-hidden="true" />New tab without a folder</button>
        <button type="button" className="button menu-item" role="menuitem" onClick={() => void openFolder()}><FolderIcon aria-hidden="true" />Open folder…</button>
        {others.length > 0 && <div className="menu-sep" />}
        {others.map(w => <button type="button" key={w} className="button menu-item" role="menuitem" onClick={() => void openFolder(w)} title={w}><span className="menu-main">{w.split(/[\\/]/).pop()}</span><small>{w}</small></button>)}
      </div>}
    </div>
  );
}
