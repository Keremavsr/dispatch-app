import React, { useEffect, useState } from "react";
import { BoltIcon, PauseIcon, PencilIcon, PlayIcon, PlusIcon, TrashIcon } from "@heroicons/react/16/solid";
import { Dialog } from "./Dialog";
import { Button } from "./common";
import { ask } from "./ask";

export type Schedule = { id: string; title: string; why: string; task: string; to: string; by: string; when: string; next: number; last: number; lastNote: string; status: "active" | "paused" | "pending" | "done"; runs: number; every?: number; time?: string; once?: number; history?: { t: number; text: string }[] };
type Draft = { title: string; why: string; task: string; to: string; repeat: "every" | "once"; every: string; time: string; date: string };

const army = () => (window as any).army;
const clean = (e: unknown) => String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, "");
const EVERY = [["30m", "30 min"], ["1h", "Hourly"], ["6h", "6 hours"], ["1d", "Daily"], ["1w", "Weekly"]] as const;
// Starting points for the common cases; every field stays editable.
const PRESETS: { name: string; draft: Partial<Draft> }[] = [
  { name: "Morning summary", draft: { title: "Morning summary", task: "Summarise what changed in this project since yesterday: commits, open problems, and what you suggest doing next. Keep it short.", every: "1d", time: "09:00" } },
  { name: "Nightly tests", draft: { title: "Nightly tests", task: "Run the test suite. If anything fails, find the cause and report it with the failing output. Do not change code.", every: "1d", time: "02:00" } },
  { name: "Weekly dependencies", draft: { title: "Weekly dependency check", task: "Check the project's dependencies for updates and known security advisories. Report what to update and the risk of each.", every: "1w", time: "10:00" } },
];
const ms2every = (ms?: number) => { if (!ms) return "1d"; for (const [u, n] of [["w", 604800e3], ["d", 86400e3], ["h", 3600e3], ["m", 60e3]] as const) if (ms % n === 0) return `${ms / n}${u}`; return "1d"; };
const until = (t: number) => {
  if (!t) return "";
  const s = Math.round((t - Date.now()) / 1000);
  if (s <= 60) return "in a minute";
  if (s < 3600) return `in ${Math.round(s / 60)} min`;
  if (s < 86400) return `in ${Math.round(s / 3600)} h`;
  return new Date(t).toLocaleString([], { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
};
/** Short "next run": in 11 h, tomorrow 12:00, Fri 09:00. */
export const nextLabel = (t: number) => {
  if (!t) return "";
  const s = Math.round((t - Date.now()) / 1000);
  if (s < 86400) return until(t);
  const d = new Date(t), tm = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const days = Math.round((new Date(d).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 86400e3);
  if (days === 1) return `tomorrow ${tm}`;
  if (days < 7) return `${d.toLocaleDateString([], { weekday: "short" })} ${tm}`;
  return d.toLocaleDateString([], { day: "numeric", month: "short" }) + ` ${tm}`;
};
const STATUS: Record<string, string> = { active: "On", pending: "Waits for approval", paused: "Paused", done: "Done" };
const blank = (to: string): Draft => ({ title: "", why: "", task: "", to, repeat: "every", every: "1d", time: "09:00", date: "" });
const toDraft = (s: Schedule): Draft => ({ title: s.title, why: s.why, task: s.task, to: s.to, repeat: s.once ? "once" : "every", every: ms2every(s.every), time: s.time || "", date: s.once ? new Date(s.once - new Date(s.once).getTimezoneOffset() * 60000).toISOString().slice(0, 16) : "" });

/** Automations: tasks Dispatch sends to an agent on a timer. The boss can make them; so can you, here. */
export function Automations({ items, agents, onClose, onChange }: { items: Schedule[]; agents: string[]; onClose: () => void; onChange: (list: Schedule[]) => void }) {
  const [sel, setSel] = useState<string | "new">(items[0]?.id || "new");
  const current = items.find(s => s.id === sel);
  const [d, setD] = useState<Draft>(() => current ? toDraft(current) : blank(agents[0] || "boss"));
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(!current);
  useEffect(() => { setD(current ? toDraft(current) : blank(agents.includes("boss") ? "boss" : agents[0] || "boss")); setError(""); setEditing(sel === "new"); }, [sel]);
  const cancel = () => { if (current) setD(toDraft(current)); setError(""); setEditing(false); };
  const set = (patch: Partial<Draft>) => { setD(v => ({ ...v, ...patch })); setError(""); };
  const act = async (fn: () => Promise<Schedule[]>, then?: (l: Schedule[]) => void) => { setBusy(true); setError(""); try { const l = await fn(); onChange(l); then?.(l); } catch (e) { setError(clean(e)); } finally { setBusy(false); } };
  const input = () => ({ title: d.title, why: d.why, task: d.task, to: d.to, every: d.repeat === "every" ? d.every : "", at: d.repeat === "once" ? d.date.replace("T", " ") : d.time });
  const save = () => sel === "new"
    ? act(() => army().schedules.add(input()), l => setSel(l[l.length - 1]?.id || "new"))
    : act(() => army().schedules.edit(sel, input()), () => setEditing(false));
  const targets = [...new Set([...agents, d.to].filter(Boolean))];

  return (
    <Dialog title="Automations" size="lg" className="auto-dialog" onClose={onClose}>
      <div className="auto">
        <nav className="auto-list" aria-label="Automations">
          <button type="button" className={"auto-new" + (sel === "new" ? " on" : "")} onClick={() => setSel("new")}><PlusIcon aria-hidden="true" />New automation</button>
          {items.map((s, i) => (
            <button type="button" key={s.id} className={"auto-item" + (sel === s.id ? " on" : "") + (s.status !== "active" ? " idle" : "")} style={{ "--i": i } as React.CSSProperties} onClick={() => setSel(s.id)}>
              <b>{s.title}</b>
              <small>{s.status === "active" && s.next ? `Next ${nextLabel(s.next)}` : STATUS[s.status]}</small>
              <small className="auto-item-when">{s.when} · {s.to}</small>
            </button>
          ))}
          {!items.length && <p className="auto-empty">Nothing runs on a timer yet. Start from a preset, or ask the boss: "every morning, summarise yesterday".</p>}
        </nav>
        <section className="auto-edit" key={sel}>
          {editing || !current ? <>
            {sel === "new" && <div className="auto-presets"><span>Start from</span>{PRESETS.map(p => <button type="button" key={p.name} onClick={() => set({ ...p.draft })}>{p.name}</button>)}</div>}
            <label className="field">Name<input value={d.title} placeholder="Morning summary" onChange={e => set({ title: e.target.value })} /></label>
            <label className="field">Task<textarea rows={4} value={d.task} placeholder="What the agent gets each time, as you would write it in chat." onChange={e => set({ task: e.target.value })} /></label>
            <div className="auto-row">
              <label className="field">Send to<select value={d.to} onChange={e => set({ to: e.target.value })}>{targets.map(a => <option key={a} value={a}>{a}</option>)}</select></label>
              <div className="field">Repeat
                <div className="auto-seg" role="radiogroup" aria-label="Repeat" data-on={d.repeat}>
                  <span className="auto-seg-glider" aria-hidden="true" />
                  <button type="button" role="radio" aria-checked={d.repeat === "every"} onClick={() => set({ repeat: "every" })}>Repeats</button>
                  <button type="button" role="radio" aria-checked={d.repeat === "once"} onClick={() => set({ repeat: "once" })}>Once</button>
                </div>
              </div>
            </div>
            <div className="auto-when" key={d.repeat}>
              {d.repeat === "every" ? <>
                <div className="auto-chips" role="radiogroup" aria-label="How often">{EVERY.map(([v, l]) => <button type="button" role="radio" key={v} aria-checked={d.every === v} className={d.every === v ? "on" : ""} onClick={() => set({ every: v })}>{l}</button>)}</div>
                {["1d", "1w"].includes(d.every) && <label className="field auto-time">At<input type="time" value={d.time} onChange={e => set({ time: e.target.value })} /></label>}
              </> : <label className="field auto-time">On<input type="datetime-local" value={d.date} onChange={e => set({ date: e.target.value })} /></label>}
            </div>
            {error && <p className="auto-error" role="alert">{error}</p>}
          <div className="auto-actions">
            <Button className="primary" disabled={busy || !d.task.trim()} onClick={() => void save()}>{sel === "new" ? "Create" : "Save"}</Button>
            {current && <Button className="ghost" disabled={busy} onClick={cancel}>Cancel</Button>}
          </div>
          </> : <>
          <header className="auto-view-head">
            <h2>{current.title}</h2>
            <span className={"auto-state " + current.status}>{STATUS[current.status]}</span>
          </header>
          <dl className="auto-facts">
            <div><dt>When</dt><dd>{current.when}</dd></div>
            <div><dt>Next run</dt><dd>{current.status === "active" && current.next ? nextLabel(current.next) : "-"}</dd></div>
            <div><dt>Send to</dt><dd>{current.to}</dd></div>
            <div><dt>Set by</dt><dd>{current.by}</dd></div>
          </dl>
          <div className="auto-task"><h3>Task</h3><p>{current.task}</p></div>
          <div className="auto-actions">
            <Button className="secondary" onClick={() => setEditing(true)}><PencilIcon aria-hidden="true" />Edit</Button>
            {current && <>
              {current.status === "pending" && <Button className="secondary" onClick={() => void act(() => army().schedules.status(current.id, "active"))}>Approve</Button>}
              {current.status === "active" && <Button className="ghost" onClick={() => void act(() => army().schedules.status(current.id, "paused"))}><PauseIcon aria-hidden="true" />Pause</Button>}
              {current.status === "paused" && <Button className="ghost" onClick={() => void act(() => army().schedules.status(current.id, "active"))}><PlayIcon aria-hidden="true" />Resume</Button>}
              {current.status !== "pending" && current.status !== "done" && <Button className="ghost" onClick={() => void act(() => army().schedules.runNow(current.id))}><BoltIcon aria-hidden="true" />Run now</Button>}
              <span className="grow" />
              <button type="button" className="icon-button danger" aria-label={`Delete ${current.title}`} title="Delete" onClick={async () => { if (await ask.confirm(`Delete "${current.title}"?`, { description: "It will not run again.", action: "Delete", danger: true })) void act(() => army().schedules.remove(current.id), () => setSel("new")); }}><TrashIcon /></button>
            </>}
          </div>
          </>}
          {current && <div className="auto-history">
            <h3>Runs <small>{current.runs || 0}</small></h3>
            {current.by !== "you" && <p className="auto-by">Set by {current.by}{current.why ? `: ${current.why}` : ""}</p>}
            {(current.history?.length ? current.history : current.lastNote ? [{ t: current.last, text: current.lastNote }] : []).map((h, i) => <p key={i} className="auto-run"><time>{h.t ? new Date(h.t).toLocaleString([], { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }) : ""}</time><span>{h.text}</span></p>)}
            {!current.runs && !current.lastNote && <p className="auto-by">Has not run yet.</p>}
          </div>}
        </section>
      </div>
      <p className="auto-note">Automations send the task to an agent of the open team, with nobody at the keyboard. Check your providers' terms: unattended runs may expect an API key rather than a personal subscription.</p>
    </Dialog>
  );
}
