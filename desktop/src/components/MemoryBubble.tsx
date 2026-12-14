import { useCallback, useEffect, useRef, useState } from "react";

// A memory write the boss proposed. It is applied only when the user presses Save here or on the Memory page.
export type Candidate = { id: string; t: string; by: string; tool: string; scope: "project" | "global"; note: string; args: any; status: string };
type Line = { name: string; text: string; gone?: boolean };

const army = () => (window as any).army;
const FORGET = new Set(["delete_observations", "delete_entities", "delete_relations"]);

/** What the change does, line by line, for the expanded bubble and the Memory page. */
export function candidateLines(c: Candidate): Line[] {
  const a = c.args || {};
  switch (c.tool) {
    case "create_entities": return (a.entities || []).flatMap((e: any) => [{ name: e.name, text: e.summary || "" }, ...(e.observations || []).map((o: string) => ({ name: "", text: o }))]);
    case "add_observations": return (a.observations || []).flatMap((o: any) => (o.contents || []).map((t: string, i: number) => ({ name: i ? "" : o.entityName, text: t })));
    case "update_entity": return [{ name: a.name, text: [a.summary, a.entityType && `type: ${a.entityType}`, a.pinned !== undefined && (a.pinned ? "pinned" : "not pinned")].filter(Boolean).join(" · ") }];
    case "delete_observations": return (a.deletions || []).flatMap((d: any) => (d.observations || []).map((t: string, i: number) => ({ name: i ? "" : d.entityName, text: t, gone: true })));
    case "delete_entities": return (a.entityNames || []).map((n: string) => ({ name: n, text: "whole entry", gone: true }));
    case "create_relations": case "delete_relations": return (a.relations || []).map((r: any) => ({ name: r.from, text: `${r.relationType} ${r.to}`, gone: c.tool === "delete_relations" }));
    // vault mode
    case "memory_note_create": return [{ name: a.path, text: String(a.content ?? a.body ?? "").slice(0, 400) }];
    case "memory_note_edit": return a.edits?.length ? a.edits.flatMap((e: any, i: number) => [{ name: i ? "" : a.path, text: e.old, gone: true }, { name: "", text: e.new }]) : [{ name: a.path, text: String(a.content ?? "").slice(0, 400) }];
    case "memory_session_card": return [{ name: a.label, text: a.body }];
    case "memory_receipt": return [{ name: a.project || "", text: a.summary }];
    case "memory_task": return [{ name: a.title || a.id, text: a.action === "update" ? Object.entries(a.changes || {}).map(([k, v]) => `${k}: ${v}`).join(" · ") : a.body || a.status || "" }];
    case "memory_learn": return [{ name: a.title, text: a.summary || a.body }];
    case "memory_observation": return [{ name: a.type || "", text: a.text }, ...(a.quote ? [{ name: "", text: `"${a.quote}"` }] : [])];
    case "memory_compact": return [{ name: a.file, text: "old cards move to the archive, word for word" }];
    default: return [];
  }
}

// Stored facts start with dates and internal entry names; people read them without that noise.
// A suggestion can miss a field (an agent left it out, or an older file): show an empty line, never throw.
export const tidy = (t: unknown) => String(t ?? "").replace(/^\(?\d{4}-\d{2}-\d{2}[^:)]*\)?\s*[:,-]?\s*/, "").replace(/^\(?(?:said|added|later)[^)]*\)\s*:?\s*/i, "");
const entry = (name: string) => name === "user" ? "About you" : name;
export function CandidateLines({ c }: { c: Candidate }) {
  return <ul className="mb-lines">{candidateLines(c).map((l, i) => <li key={i} className={l.gone ? "gone" : ""}>{l.name && <b>{entry(l.name)}</b>}<span>{tidy(l.text)}</span></li>)}</ul>;
}

/** Bottom-right thought bubble: one memory suggestion at a time, Save or Not now. Shrinks to a pill when left alone. */
export function MemoryBubble() {
  const [items, setItems] = useState<Candidate[]>([]);
  const [shown, setShown] = useState<Candidate | null>(null);
  const [phase, setPhase] = useState<"in" | "saved" | "out">("in");
  const [peek, setPeek] = useState(true);
  const [approved, setApproved] = useState(false);
  const [error, setError] = useState("");
  const [exact, setExact] = useState(false);
  const hover = useRef(false);
  const busy = useRef(false);
  const closer = useRef(0);
  // Closed while suggestions wait; the mouse opens it, leaving folds it back (a short grace so the pointer can reach the buttons).
  const open = () => { window.clearTimeout(closer.current); hover.current = true; setPeek(false); };
  const leave = () => { hover.current = false; window.clearTimeout(closer.current); closer.current = window.setTimeout(() => { if (!busy.current && !hover.current) setPeek(true); }, 450); };
  useEffect(() => () => window.clearTimeout(closer.current), []);

  const load = useCallback(() => army()?.memory?.candidates?.().then((list: Candidate[]) => setItems(list || [])).catch(() => {}), []);
  useEffect(() => { void load(); const off1 = army()?.on("memory-candidates", load); const off2 = army()?.on("memory-changed", load); return () => { off1?.(); off2?.(); }; }, [load]);

  // Show the oldest pending one; keep the current one while it animates out.
  useEffect(() => {
    if (busy.current) return;
    if (shown && items.some(c => c.id === shown.id)) return;
    setShown(items[0] || null); setPhase("in"); setError(""); setExact(false);
  }, [items, shown]);

  const decide = async (approve: boolean) => {
    if (!shown || busy.current) return;
    busy.current = true; setError(""); setApproved(approve);
    try {
      await army().memory.resolve(shown.id, approve);
      if (approve) { setPhase("saved"); await new Promise(r => setTimeout(r, 650)); }
      setPhase("out"); await new Promise(r => setTimeout(r, 320));
      busy.current = false;
      const rest = items.filter(c => c.id !== shown.id);
      setItems(rest); setShown(rest[0] || null); setPhase("in"); setApproved(false);
      if (!hover.current) setPeek(true);
      void load();
    } catch (e) {
      busy.current = false;
      setError(String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, ""));
    }
  };

  if (!shown) return null;
  const forget = FORGET.has(shown.tool);
  const index = Math.max(1, items.findIndex(c => c.id === shown.id) + 1);

  if (peek) return (
    <button type="button" className="mb-pill" onClick={open} onFocus={open} onMouseEnter={open} aria-label="Show memory suggestion">
      <img src="./rail/brain.png" width={56} height={56} alt="" aria-hidden="true" draggable={false} />
      <em aria-label={`${items.length} waiting`}>{items.length}</em>
    </button>
  );

  // A scroll from the Brain: unrolls from the right edge, Save stamps a seal on it, then it rolls back up.
  return (
    <div className={`mb-wrap mb-${phase}${forget ? " mb-forget" : ""}${approved ? " mb-approved" : ""}`} key={shown.id} role="dialog" aria-label="Memory suggestion"
      onMouseEnter={open} onMouseLeave={leave}>
      <div className="mb-sheet">
        <div className="mb-head">
          <span className="mb-ask">{forget ? "Forget this?" : "Remember this?"}</span>
          <span className="mb-where">{shown.scope === "global" ? "All workspaces" : "This workspace"}{items.length > 1 ? ` · ${index}/${items.length}` : ""}</span>
        </div>
        <p className="mb-note">{shown.note || "The boss wants to change memory."}</p>
        <button type="button" className={"mb-exact" + (exact ? " open" : "")} aria-expanded={exact} onClick={() => setExact(v => !v)}>{exact ? "Hide exact wording" : "Exact wording"}</button>
        <div className={"mb-more" + (exact ? " open" : "")}><div><CandidateLines c={shown} /></div></div>
        {error && <p className="mb-error">{error}</p>}
        <div className="mb-actions">
          <button type="button" className="mb-btn ghost" disabled={phase !== "in"} onClick={() => void decide(false)}>Not now</button>
          <button type="button" className="mb-btn primary" disabled={phase !== "in"} onClick={() => void decide(true)}>{forget ? "Forget" : "Save"}</button>
        </div>
        <span className="mb-seal" aria-hidden="true">{forget ? "消" : "記"}</span>
      </div>
      <img className="mb-roll" src="./rail/brain.png" width={76} height={76} alt="" aria-hidden="true" draggable={false} />
    </div>
  );
}
