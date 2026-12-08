import { useEffect, useRef, useState } from "react";
import { ClockIcon, PauseIcon, PlayIcon, TrashIcon, CheckIcon } from "@heroicons/react/16/solid";
import { ask } from "./ask";
import { Automations, nextLabel, type Schedule as Full } from "./Automations";

type Schedule = { id: string; title: string; why: string; task: string; to: string; by: string; when: string; next: number; last: number; lastNote: string; status: "active" | "paused" | "pending" | "done"; runs: number };

const army = () => (window as any).army;
const STATUS: Record<string, string> = { pending: "Waits for approval", paused: "Paused", done: "Done" };

/** Small clock in the title bar: what the boss and team leads scheduled. Hover or click for the cards. */
export function Schedules({ agents = [] }: { agents?: string[] }) {
  const [items, setItems] = useState<Schedule[]>([]);
  const [page, setPage] = useState(false);
  const [open, setOpen] = useState(false);
  const [, tick] = useState(0);
  const close = useRef<number | undefined>(undefined);
  useEffect(() => {
    const load = () => army().schedules?.list().then(setItems).catch(() => {});
    void load();
    const off = army().on("schedules", (v: Schedule[]) => setItems(v));
    const timer = window.setInterval(() => { tick(n => n + 1); void load(); }, 60000);
    return () => { off(); clearInterval(timer); };
  }, []);
  const live = items.filter(s => s.status !== "done");
  const pending = live.filter(s => s.status === "pending").length;
  const active = live.some(s => s.status === "active");
  const act = async (fn: () => Promise<Schedule[]>) => { try { setItems(await fn()); } catch {} };
  const show = () => { clearTimeout(close.current); setOpen(true); };
  const hide = () => { close.current = window.setTimeout(() => setOpen(false), 250); };
  return <div className="sched" onMouseEnter={show} onMouseLeave={hide}>
    <button type="button" className={"sched-trigger" + (pending ? " needs" : active ? " on" : "")} aria-label={`${live.length} schedules${pending ? `, ${pending} waiting for approval` : ""}`} aria-expanded={open} onClick={() => { setOpen(false); setPage(true); }} onFocus={show} title="Automations">
      <ClockIcon aria-hidden="true" />{live.length > 0 && <span>{live.length}</span>}
    </button>
    {page && <Automations items={items as Full[]} agents={agents} onClose={() => setPage(false)} onChange={l => setItems(l as Schedule[])} />}
    {open && live.length > 0 && <div className="popover sched-pop" role="dialog" aria-label="Schedules">
      <p className="sched-head">Schedules <small>{live.length} · details in Automations</small></p>
      {live.map(s => <article className={"sched-card" + (s.status === "active" ? "" : " idle")} key={s.id}>
        <b className="sched-name">{s.title}</b>
        <small className="sched-meta">{s.status === "active" ? (s.next ? `Next ${nextLabel(s.next)}` : "Active") : <span className={s.status === "pending" ? "sched-pending-text" : ""}>{STATUS[s.status]}</span>}<i aria-hidden="true">·</i>{s.to}</small>
        <div className="sched-actions">
          {s.status === "pending" && <button type="button" className="icon-button" title="Approve" aria-label={`Approve ${s.title}`} onClick={() => void act(() => army().schedules.status(s.id, "active"))}><CheckIcon /></button>}
          {s.status === "active" && <button type="button" className="icon-button" title="Pause" aria-label={`Pause ${s.title}`} onClick={() => void act(() => army().schedules.status(s.id, "paused"))}><PauseIcon /></button>}
          {s.status === "paused" && <button type="button" className="icon-button" title="Resume" aria-label={`Resume ${s.title}`} onClick={() => void act(() => army().schedules.status(s.id, "active"))}><PlayIcon /></button>}
          <button type="button" className="icon-button danger" title="Delete" aria-label={`Delete ${s.title}`} onClick={async () => { if (await ask.confirm(`Delete "${s.title}"?`, { description: "It will not run again.", action: "Delete", danger: true })) void act(() => army().schedules.remove(s.id)); }}><TrashIcon /></button>
        </div>
      </article>)}
      <button type="button" className="sched-open" onClick={() => { setOpen(false); setPage(true); }}>Open automations</button>
      <p className="sched-note">Schedules run CLI agents on their own, with nobody at the keyboard. Check your providers' terms (Anthropic, OpenAI, Google): for unattended runs they may expect an API key rather than a personal subscription sign-in. Which one you use is up to you.</p>
    </div>}
  </div>;
}
