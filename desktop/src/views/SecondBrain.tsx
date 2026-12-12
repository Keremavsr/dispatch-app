import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AcademicCapIcon, ArchiveBoxArrowDownIcon, ArrowPathIcon, ArrowUturnLeftIcon, ArrowsPointingInIcon, BookmarkIcon, BookmarkSlashIcon,
  EyeIcon, FolderArrowDownIcon, PencilSquareIcon, LockClosedIcon, MagnifyingGlassIcon, MinusIcon, PlusIcon, TrashIcon, XMarkIcon,
} from "@heroicons/react/16/solid";
import { Button } from "../components/common";
import { ask } from "../components/ask";
import { Markdown, WikiLinks } from "../components/Markdown";
import {
  bounds, buildGraph, emptyFilter, filterNotes, groupColor, groupOf, isLesson, kindsOf, layout, nodeAt, tick,
  resolveLink, type BrainEdge, type BrainList, type BrainNote, type Filter, type Graph,
} from "../lib/brainGraph";
import { InboxTab, SyncTab, useSyncLine } from "./SecondBrainExtras";
import "./second-brain.css";

const api = () => (window as any).army.vaultUi;
const on = (channel: string, fn: () => void): (() => void) => (window as any).army.on(channel, fn);
const clean = (e: unknown) => String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, "");
const reduced = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
type Action = "pin" | "unpin" | "archive" | "restore" | "lesson" | "private" | "internal";
type Result = { done: { path: string; from?: string; status: string }[]; failed: { path: string; error: string }[] };
type Tab = "notes" | "map" | "inbox" | "start" | "audit" | "sync";

/** Brain > Second brain: everything the vault holds, a map of it, what a session starts with, and keep / retire decisions. */
export function SecondBrain({ openSettings }: { openSettings: () => void }) {
  const [data, setData] = useState<BrainList | null>(null);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<Tab>("notes");
  const [open, setOpen] = useState<string | null>(null);
  const [capture, setCapture] = useState(0);
  const sync = useSyncLine();
  const load = useCallback(() => api().list().then((d: BrainList) => { setData(d); setError(""); }).catch((e: unknown) => setError(clean(e))), []);
  useEffect(() => {
    void load();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = on("memory-changed", () => { clearTimeout(timer); timer = setTimeout(() => void load(), 250); });
    return () => { clearTimeout(timer); off(); };
  }, [load]);
  const openNote = (path: string) => { setOpen(path); setTab("notes"); };

  if (!data) return <div className="page prov-page"><div className="view-heading"><h1>Second brain</h1></div>{error && <p className="tpl-error mem-lead">{error}</p>}</div>;
  if (!data.enabled) return (
    <div className="page prov-page">
      <div className="view-heading"><h1>Second brain</h1></div>
      <p className="page-lead mem-lead brn-off"><span>Vault mode is off. The second brain shows the notes of one Markdown vault.</span> <Button className="secondary" onClick={openSettings}>Open Settings › Vault</Button></p>
    </div>
  );
  const notes = data.notes || [];
  const counts = { projects: (data.projects || []).length, archived: notes.filter(n => n.archived).length, hidden: notes.filter(n => n.hidden).length };
  return (
    <div className="page prov-page mem-page brn-page">
      <div className="view-heading">
        <h1>Second brain</h1>
        <div className="mem-seg" role="tablist" aria-label="Second brain section">
          {([["notes", "Notes"], ["map", "Map"], ["inbox", "Inbox"], ["start", "Session start"], ["audit", "Audit"], ["sync", "Sync"]] as const).map(([id, label]) =>
            <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}>{label}</button>)}
        </div>
        <span className="mem-spacer" />
        <Button className="secondary" onClick={() => { setTab("inbox"); setCapture(n => n + 1); }}><PencilSquareIcon aria-hidden="true" />Quick note</Button>
        <button type="button" className="icon-button lg" title="Reload" aria-label="Reload" onClick={() => void load()}><ArrowPathIcon /></button>
      </div>
      <p className="page-lead mem-lead brn-lead">
        <span className="brn-num">{notes.length}</span> <span>notes</span> · <span className="brn-num">{counts.projects}</span> <span>projects</span> · <span className="brn-num">{counts.archived}</span> <span>archived</span> · <span className="brn-num">{counts.hidden}</span> <span>private</span> · <code className="brn-root">{data.root}</code>
        {sync?.enabled && <> · <span>{sync.running ? "Syncing…" : sync.last?.at ? (sync.last.ok ? "Synced" : "Sync stopped") : "Sync on"}</span>{!sync.running && sync.last?.at && <> <span>{new Date(sync.last.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</span></>}</>}
        {data.missing && <> · <span className="brn-warn">The vault folder is missing.</span></>}
      </p>
      {error && <p className="tpl-error mem-lead">{error}</p>}
      {tab === "notes" && <NotesTab data={data} open={open} setOpen={setOpen} reload={load} />}
      {tab === "map" && <MapTab data={data} reload={load} />}
      {tab === "start" && <StartTab data={data} openNote={openNote} />}
      {tab === "audit" && <AuditTab openNote={openNote} reload={load} />}
      {tab === "inbox" && <InboxTab project={data.project || ""} projects={data.projects || []} openNote={openNote} focus={capture} />}
      {tab === "sync" && <SyncTab openNote={openNote} />}
    </div>
  );
}

// ── Notes: tree, filters, list with bulk actions, note view ─────────────────
function useActions(reload: () => Promise<unknown> | void) {
  const [result, setResult] = useState<{ text: string; failed: Result["failed"] } | null>(null);
  const run = async (action: Action | "trash", paths: string[], sha?: Record<string, string>): Promise<Result | null> => {
    if (!paths.length) return null;
    if (action === "trash" && !await ask.confirm("Move to the trash?", { description: "The notes go to the system trash, not deleted for good. You can put them back from there.", action: "Move to trash", danger: true })) return null;
    try {
      const r: Result = action === "trash" ? await api().trash({ paths, sha }).then((x: { done: string[]; failed: Result["failed"] }) => ({ done: x.done.map(p => ({ path: p, status: "trashed" })), failed: x.failed })) : await api().bulk({ action, paths, sha });
      setResult({ text: DONE[action], failed: r.failed });
      await reload();
      return r;
    } catch (e) { setResult({ text: clean(e), failed: [] }); return null; }
  };
  return { result, setResult, run };
}
const DONE: Record<Action | "trash", string> = { pin: "Pinned.", unpin: "Unpinned.", archive: "Moved to Arsiv.", restore: "Restored.", lesson: "Shared as a lesson: other projects see it at start.", private: "Made private: no session sees it.", internal: "Visible to sessions again.", trash: "Moved to the trash." };

function ResultLine({ result, onClose }: { result: { text: string; failed: Result["failed"] } | null; onClose: () => void }) {
  if (!result) return null;
  return (
    <div className="brn-result" role="status">
      <span>{result.text}</span>
      {result.failed.map(f => <span key={f.path} className="brn-fail"><code>{f.path}</code> {f.error}</span>)}
      <button type="button" className="icon-button" aria-label="Dismiss" onClick={onClose}><XMarkIcon /></button>
    </div>
  );
}

function NotesTab({ data, open, setOpen, reload }: { data: BrainList; open: string | null; setOpen: (p: string | null) => void; reload: () => Promise<unknown> }) {
  const notes = data.notes || [];
  const [f, setF] = useState<Filter>(emptyFilter);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const { result, setResult, run } = useActions(reload);
  // Full-text search (the vault's own index) ranks; the plain filter still finds private and archived notes by name.
  useEffect(() => {
    const q = f.query.trim();
    if (q.length < 2) { setF(x => x.ranked ? { ...x, ranked: null } : x); return; }
    const t = setTimeout(() => api().search(q).then((r: { path: string }[]) => setF(x => x.query.trim() === q ? { ...x, ranked: [...new Set(r.map(h => h.path))] } : x)).catch(() => {}), 160);
    return () => clearTimeout(t);
  }, [f.query]);
  const rows = useMemo(() => filterNotes(notes, f), [notes, f]);
  const kinds = useMemo(() => kindsOf(notes), [notes]);
  useEffect(() => { setSelected(s => { const live = new Set(notes.map(n => n.path)); const next = new Set([...s].filter(p => live.has(p))); return next.size === s.size ? s : next; }); }, [notes]);
  const toggle = (p: string) => setSelected(s => { const n = new Set(s); if (n.has(p)) n.delete(p); else n.add(p); return n; });
  const all = rows.length > 0 && rows.every(r => selected.has(r.path));
  const bulk = async (action: Action | "trash") => { const r = await run(action, [...selected], Object.fromEntries(notes.filter(n => selected.has(n.path) && n.sha256).map(n => [n.path, n.sha256 as string]))); if (r) { setSelected(new Set(r.failed.map(x => x.path))); if (open && r.done.some(d => d.from === open || (action === "trash" && d.path === open))) setOpen(r.done.find(d => d.from === open)?.path || null); } };
  const sel = notes.filter(n => selected.has(n.path));

  return (
    <div className="brn-notes">
      <nav className="brn-tree" aria-label="Vault folders">
        <TreeButton label="All notes" count={notes.filter(n => !n.archived).length} active={!f.folder} onClick={() => setF({ ...f, folder: "" })} />
        {(data.tree || []).filter(t => !t.dir.includes("/") || /^projeler\/[^/]+$/i.test(t.dir) || /^knowledge\/[^/]+$/i.test(t.dir)).map(t =>
          <TreeButton key={t.dir} label={t.dir.includes("/") ? t.dir.split("/").pop()! : t.dir} depth={t.dir.split("/").length - 1} count={t.count} active={f.folder === t.dir} onClick={() => setF({ ...f, folder: t.dir })} />)}
        <div className="brn-filters">
          <label className="field">Kind<select aria-label="Kind" value={f.kind} onChange={e => setF({ ...f, kind: e.target.value })}><option value="">Any kind</option>{kinds.map(([k, n]) => <option key={k} value={k}>{k === "-" ? "no kind" : k} ({n})</option>)}</select></label>
          <label className="field">Project<select aria-label="Project" value={f.project} onChange={e => setF({ ...f, project: e.target.value })}><option value="">Any project</option>{(data.projects || []).map(p => <option key={p} value={p}>{p}</option>)}</select></label>
          <label className="option-row"><input type="checkbox" checked={f.archived} onChange={e => setF({ ...f, archived: e.target.checked })} />Show archived</label>
          <label className="option-row"><input type="checkbox" checked={f.hidden} onChange={e => setF({ ...f, hidden: e.target.checked })} />Show private</label>
        </div>
      </nav>

      <div className="mem-list brn-list">
        <div className="mem-list-head">
          <input type="checkbox" className="brn-check" aria-label="Select all shown notes" checked={all} onChange={() => setSelected(all ? new Set() : new Set(rows.map(r => r.path)))} />
          <div className="field-search"><MagnifyingGlassIcon aria-hidden="true" /><input aria-label="Search notes" placeholder="Search notes" value={f.query} onChange={e => setF({ ...f, query: e.target.value })} /></div>
        </div>
        {selected.size > 0 && <div className="brn-bulk" role="toolbar" aria-label="Selected notes">
          <span className="brn-bulk-count"><span className="brn-num">{selected.size}</span> <span>selected</span></span>
          <button type="button" className="icon-button" aria-label="Clear selection" title="Clear selection" onClick={() => setSelected(new Set())}><XMarkIcon /></button>
          <Button className="ghost" onClick={() => void bulk(sel.every(n => n.pinned) ? "unpin" : "pin")}>{sel.every(n => n.pinned) ? "Unpin" : "Pin"}</Button>
          {sel.some(n => n.archived) ? <Button className="ghost" onClick={() => void bulk("restore")}>Restore</Button> : <Button className="ghost" onClick={() => void bulk("archive")}>Archive</Button>}
          <Button className="ghost" onClick={() => void bulk("lesson")}>Share as lesson</Button>
          {sel.every(n => n.visibility === "private") ? <Button className="ghost" onClick={() => void bulk("internal")}>Make visible</Button> : <Button className="ghost" onClick={() => void bulk("private")}>Make private</Button>}
          <Button className="danger-ghost" onClick={() => void bulk("trash")}>Trash</Button>
        </div>}
        <ResultLine result={result} onClose={() => setResult(null)} />
        <ul className="brn-rows" aria-label="Notes">
          {rows.slice(0, 600).map(n => (
            <li key={n.path} className={"list-row brn-row" + (open === n.path ? " selected" : "")}>
              <input type="checkbox" className="brn-check" aria-label={`Select ${n.title}`} checked={selected.has(n.path)} onChange={() => toggle(n.path)} />
              <button type="button" className="brn-row-main" onClick={() => setOpen(n.path)} aria-current={open === n.path ? "true" : undefined}>
                <span className="row-text"><b>{n.title}<Flags n={n} /></b><small>{n.summary || n.path}</small></span>
                <span className="mem-meta">{n.kind || "note"} · {n.updated}</span>
              </button>
            </li>
          ))}
        </ul>
        {rows.length > 600 && <p className="mem-empty"><span className="brn-num">{rows.length - 600}</span> <span>more; narrow the search to see them.</span></p>}
        {!rows.length && <p className="mem-empty">{f.query ? "No notes match." : "No notes here."}</p>}
      </div>

      {open ? <NoteView key={open} path={open} kinds={kinds.map(k => k[0]).filter(k => k !== "-")} notes={notes} onClose={() => setOpen(null)} onMoved={p => setOpen(p)} reload={reload} />
        : <div className="mem-editor mem-empty">Choose a note to read it, change its properties or decide whether it stays.</div>}
    </div>
  );
}

function TreeButton({ label, count, active, depth = 0, onClick }: { label: string; count: number; active: boolean; depth?: number; onClick: () => void }) {
  return <button type="button" className={"brn-tree-row" + (active ? " active" : "")} style={{ paddingLeft: `calc(var(--space-2) + ${depth} * var(--space-3))` }} aria-current={active ? "true" : undefined} onClick={onClick}><span>{label}</span><span className="brn-count">{count}</span></button>;
}

export function Flags({ n }: { n: Pick<BrainNote, "pinned" | "archived" | "hidden" | "visibility" | "kind" | "path"> }) {
  return <>
    {n.pinned && <em className="mem-pin">Pinned</em>}
    {isLesson(n) && <em className="mem-pin">Lesson</em>}
    {n.visibility === "private" && <em className="mem-pin">Private</em>}
    {n.hidden && n.visibility !== "private" && <em className="mem-pin">Hidden</em>}
    {n.archived && <em className="mem-pin">Archived</em>}
  </>;
}

type Read = { path: string; sha256: string; content: string; meta: Record<string, unknown>; body: string; scopes: string[]; archived: boolean; hidden: boolean };
type Draft = { kind: string; summary: string; pinned: boolean; visibility: string; validity: string; review_at: string; body: string };
const draftOf = (r: Read): Draft => ({ kind: String(r.meta.kind ?? ""), summary: String(r.meta.summary ?? ""), pinned: r.meta.pinned === true || r.meta.pinned === "true", visibility: String(r.meta.visibility ?? ""), validity: String(r.meta.validity ?? ""), review_at: (String(r.meta.review_at ?? "").match(/\d{4}-\d{2}-\d{2}/) || [""])[0], body: r.body });

/** One note: preview or edit, its properties as a form (saved against the sha256 it was read with), keep / retire actions. */
function NoteView({ path, kinds, notes = [], onClose, onMoved, reload }: { path: string; kinds: string[]; notes?: BrainNote[]; onClose: () => void; onMoved: (p: string | null) => void; reload: () => Promise<unknown> }) {
  const [note, setNote] = useState<Read | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [mode, setMode] = useState<"preview" | "edit">("preview");
  const [error, setError] = useState("");
  const [conflict, setConflict] = useState(false);
  const [saving, setSaving] = useState(false);
  const { result, setResult, run } = useActions(reload);
  const fetchNote = useCallback(() => api().read(path).then((r: Read) => { setNote(r); setDraft(draftOf(r)); setError(""); setConflict(false); }).catch((e: unknown) => setError(clean(e))), [path]);
  useEffect(() => { void fetchNote(); }, [fetchNote]);
  if (error && !note) return <div className="mem-editor"><p className="tpl-error">{error}</p><div className="mem-actions"><Button className="ghost" onClick={onClose}>Close</Button></div></div>;
  if (!note || !draft) return <div className="mem-editor mem-empty">Loading…</div>;

  const base = draftOf(note);
  const patch: Record<string, unknown> = {};
  for (const k of ["kind", "summary", "visibility", "validity", "review_at"] as const) if (draft[k] !== base[k]) patch[k] = draft[k] || null;
  if (draft.pinned !== base.pinned) patch.pinned = draft.pinned ? true : null;
  const bodyChanged = draft.body !== base.body, dirty = bodyChanged || Object.keys(patch).length > 0;
  const save = async () => {
    setSaving(true); setError("");
    try { await api().save({ path, sha256: note.sha256, patch, ...(bodyChanged ? { body: draft.body } : {}) }); await fetchNote(); await reload(); setResult({ text: "Saved.", failed: [] }); }
    catch (e) { const msg = clean(e); setError(msg); setConflict(/Conflict/.test(msg)); }
    finally { setSaving(false); }
  };
  const act = async (a: Action | "trash") => {
    if (dirty && !await ask.confirm("Leave without saving?", { description: "Your changes to this note are not saved yet.", action: "Leave" })) return;
    const r = await run(a, [path], { [path]: note.sha256 });
    if (!r || r.failed.length) return;
    if (a === "trash") onMoved(null); else if (r.done[0]?.path && r.done[0].path !== path) onMoved(r.done[0].path); else void fetchNote();
  };
  const lesson = isLesson({ kind: draft.kind, path });
  // [[wikilinks]] in the preview open the note they name; one that names no note says so instead of doing nothing.
  const openLink = (target: string) => { const to = resolveLink(notes, target, path); if (to) onMoved(to); else setResult({ text: `No note in the vault is called "${target}".`, failed: [] }); };
  return (
    <section className="mem-editor brn-note" aria-label={`Note ${note.path}`}>
      <header className="brn-note-head">
        <div className="brn-note-title"><h2>{String(note.meta.name || note.meta.title || (note.body.match(/^#\s+(.+)$/m) || [])[1] || note.path.split("/").pop())}</h2><code>{note.path}</code></div>
        <button type="button" className="icon-button" aria-label="Close note" title="Close" onClick={onClose}><XMarkIcon /></button>
      </header>
      <div className="brn-note-actions" role="toolbar" aria-label="Note actions">
        <Button className="ghost" onClick={() => void act(base.pinned ? "unpin" : "pin")}>{base.pinned ? <BookmarkSlashIcon aria-hidden="true" /> : <BookmarkIcon aria-hidden="true" />}{base.pinned ? "Unpin" : "Pin"}</Button>
        {note.archived ? <Button className="ghost" onClick={() => void act("restore")}><ArrowUturnLeftIcon aria-hidden="true" />Restore</Button> : <Button className="ghost" onClick={() => void act("archive")}><ArchiveBoxArrowDownIcon aria-hidden="true" />Archive</Button>}
        <Button className="ghost" disabled={lesson || note.archived} title="Other projects' sessions see it at start" onClick={() => void act("lesson")}><AcademicCapIcon aria-hidden="true" />Share as lesson</Button>
        {base.visibility === "private" ? <Button className="ghost" onClick={() => void act("internal")}><EyeIcon aria-hidden="true" />Make visible</Button> : <Button className="ghost" onClick={() => void act("private")}><LockClosedIcon aria-hidden="true" />Make private</Button>}
        <span className="mem-spacer" />
        <button type="button" className="icon-button" title="Show in folder" aria-label="Show in folder" onClick={() => void api().reveal(path)}><FolderArrowDownIcon /></button>
        <button type="button" className="icon-button brn-danger" title="Move to trash" aria-label="Move to trash" onClick={() => void act("trash")}><TrashIcon /></button>
      </div>
      <ResultLine result={result} onClose={() => setResult(null)} />

      <div className="brn-props">
        <label className="field">Kind<input list="brn-kinds" value={draft.kind} placeholder="decision, rule, lesson…" onChange={e => setDraft({ ...draft, kind: e.target.value })} /></label>
        <datalist id="brn-kinds">{["lesson", "pattern", ...kinds].filter((k, i, a) => a.indexOf(k) === i).map(k => <option key={k} value={k} />)}</datalist>
        <label className="field">Visibility<select value={draft.visibility} onChange={e => setDraft({ ...draft, visibility: e.target.value })}>
          <option value="">Default</option><option value="internal">internal</option><option value="private">private: no session sees it</option>
          {draft.visibility && !["internal", "private"].includes(draft.visibility) && <option value={draft.visibility}>{draft.visibility}</option>}
        </select></label>
        <label className="field">Validity<select value={draft.validity} onChange={e => setDraft({ ...draft, validity: e.target.value })}>
          <option value="">Not set</option><option value="current">current</option><option value="tentative">tentative</option><option value="rejected">rejected: hidden</option>
          {draft.validity && !["current", "tentative", "rejected"].includes(draft.validity) && <option value={draft.validity}>{draft.validity}</option>}
        </select></label>
        <label className="field">Review on<input type="date" value={draft.review_at} onChange={e => setDraft({ ...draft, review_at: e.target.value })} /></label>
        <label className="field brn-wide">Summary <span className="field-hint">One line. Lessons show it to other projects at start.</span><input value={draft.summary} maxLength={200} onChange={e => setDraft({ ...draft, summary: e.target.value })} /></label>
        <label className="option-row brn-wide"><input type="checkbox" checked={draft.pinned} onChange={e => setDraft({ ...draft, pinned: e.target.checked })} />Pinned: comes first among lessons and in the list</label>
        {note.scopes.length > 0 && <p className="field-hint brn-wide"><span>Rules here tagged [kapsam: …] load only in:</span> <span className="brn-mono">{note.scopes.join(", ")}</span></p>}
      </div>

      <div className="brn-body-head">
        <div className="mem-seg" role="tablist" aria-label="Show the note as">
          <button role="tab" aria-selected={mode === "preview"} onClick={() => setMode("preview")}>Preview</button>
          <button role="tab" aria-selected={mode === "edit"} onClick={() => setMode("edit")}>Edit</button>
        </div>
      </div>
      {mode === "preview" ? <div className="brn-preview"><WikiLinks.Provider value={openLink}><Markdown text={(draft.body || "").replace(/^[ \t]*<!--[\s\S]*?-->[ \t]*\r?\n?/gm, "")} /></WikiLinks.Provider></div>
        : <textarea className="mem-facts brn-text" aria-label="Note text" value={draft.body} onChange={e => setDraft({ ...draft, body: e.target.value })} spellCheck={false} />}

      {error && <div className="brn-conflict" role="alert"><p>{error}</p>{conflict && <Button className="secondary" onClick={() => void fetchNote()}>Reload the note</Button>}</div>}
      <div className="mem-actions">
        <span className="field-hint">{dirty ? "Not saved yet." : "Saved on disk."}</span>
        <span className="mem-spacer" />
        <Button className="ghost" disabled={!dirty} onClick={() => setDraft(base)}>Discard</Button>
        <Button className="primary" disabled={!dirty || saving} onClick={() => void save()}>{saving ? "Saving…" : "Save"}</Button>
      </div>
    </section>
  );
}

// ── Map ─────────────────────────────────────────────────────────────────────
function MapTab({ data, reload }: { data: BrainList; reload: () => Promise<unknown> }) {
  const notes = data.notes || [];
  const [group, setGroup] = useState("");
  const [archived, setArchived] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const allGroups = useMemo(() => [...new Set(notes.map(groupOf))].sort((a, b) => a.localeCompare(b)), [notes]);
  const counts = useMemo(() => { const m = new Map<string, number>(); for (const n of notes) if (archived || !n.archived) m.set(groupOf(n), (m.get(groupOf(n)) || 0) + 1); return m; }, [notes, archived]);
  return (
    <div className={"brn-map-wrap" + (open ? " with-note" : "")}>
      <div className="brn-map-col">
        <div className="brn-chips" role="group" aria-label="Show one group">
          <button type="button" className="brn-chip" aria-pressed={!group} onClick={() => setGroup("")}>All</button>
          {allGroups.filter(g => counts.get(g)).map(g => <button key={g} type="button" className="brn-chip" aria-pressed={group === g} onClick={() => setGroup(group === g ? "" : g)}>
            <span className="brn-dot" style={{ background: `var(${groupColor(allGroups, g)})` }} aria-hidden="true" />{g}<span className="brn-count">{counts.get(g)}</span></button>)}
          <label className="option-row brn-chip-opt"><input type="checkbox" checked={archived} onChange={e => setArchived(e.target.checked)} />Archived</label>
        </div>
        <BrainMap notes={notes} edges={data.edges || []} group={group} archived={archived} allGroups={allGroups} selected={open} onOpen={setOpen} onGroup={g => setGroup(g)} />
        <p className="field-hint brn-map-hint">Drag to move, scroll to zoom, click a note to open it, click a group's ring to show only that group. Keys: + and - zoom, arrows move, 0 fits. Bigger dots are pinned, diamonds are lessons.</p>
      </div>
      {open && <NoteView key={open} path={open} kinds={[]} notes={notes} onClose={() => setOpen(null)} onMoved={p => setOpen(p)} reload={reload} />}
    </div>
  );
}

function BrainMap({ notes, edges, group, archived, allGroups, selected, onOpen, onGroup }: { notes: BrainNote[]; edges: BrainEdge[]; group: string; archived: boolean; allGroups: string[]; selected: string | null; onOpen: (p: string) => void; onGroup: (g: string) => void }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const graph = useMemo<Graph>(() => layout(buildGraph(notes, edges, { group, archived })), [notes, edges, group, archived]);
  // moved: the user zoomed or panned, so a resize keeps their view instead of fitting again
  const view = useRef({ x: 0, y: 0, k: 1, w: 0, h: 0, moved: false });
  const [hover, setHover] = useState<{ i: number; x: number; y: number } | null>(null);
  const hoverRef = useRef(-1);
  const frame = useRef(0);
  const neighbours = useMemo(() => { const m = new Map<number, Set<number>>(); for (const l of graph.links) { if (l.type === "hub") continue; (m.get(l.a) || m.set(l.a, new Set()).get(l.a)!).add(l.b); (m.get(l.b) || m.set(l.b, new Set()).get(l.b)!).add(l.a); } return m; }, [graph]);

  const draw = useCallback(() => {
    const c = canvas.current; if (!c) return;
    const ctx = c.getContext("2d"); if (!ctx) return;
    const css = getComputedStyle(c), v = view.current, dpr = window.devicePixelRatio || 1;
    const col = (name: string) => css.getPropertyValue(name).trim() || "#888";
    ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.clearRect(0, 0, c.width, c.height);
    ctx.setTransform(dpr * v.k, 0, 0, dpr * v.k, dpr * v.x, dpr * v.y);
    const { nodes, links } = graph, hv = hoverRef.current, sel = selected ? nodes.findIndex(n => n.id === selected) : -1;
    const near = hv >= 0 ? neighbours.get(hv) : undefined;
    const line = col("--line-strong"), link = col("--text-3"), strong = col("--text-2");
    for (const l of links) {
      const a = nodes[l.a], b = nodes[l.b], lit = hv >= 0 && (l.a === hv || l.b === hv);
      ctx.strokeStyle = l.type === "hub" ? line : lit ? strong : link;
      ctx.globalAlpha = l.type === "hub" ? 0.7 : lit ? 1 : 0.8;
      ctx.lineWidth = (l.type === "hub" ? 1 : 1.4) / v.k;
      ctx.beginPath(); ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y); ctx.stroke();
    }
    ctx.globalAlpha = 1;
    const font = css.getPropertyValue("--font-ui").trim() || "sans-serif", text = col("--text"), text2 = col("--text-2"), bg = col("--bg"), raised = col("--raised"), focus = col("--focus"), muted = col("--text-3");
    nodes.forEach((n, i) => {
      const color = col(groupColor(allGroups, n.group)), dim = hv >= 0 && i !== hv && !near?.has(i) && !n.hub;
      ctx.globalAlpha = dim ? 0.35 : 1;
      ctx.beginPath();
      if (n.lesson && !n.hub) { const s = n.r * 1.25; ctx.moveTo(n.x, n.y - s); ctx.lineTo(n.x + s, n.y); ctx.lineTo(n.x, n.y + s); ctx.lineTo(n.x - s, n.y); ctx.closePath(); }
      else ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2);
      if (n.hub) { ctx.fillStyle = raised; ctx.fill(); ctx.strokeStyle = color; ctx.lineWidth = 2.5 / v.k; ctx.stroke(); }
      else if (n.archived) { ctx.fillStyle = bg; ctx.fill(); ctx.strokeStyle = muted; ctx.lineWidth = 1.2 / v.k; ctx.stroke(); }
      else { ctx.fillStyle = n.hidden ? muted : color; ctx.fill(); }
      if (n.pinned) { ctx.beginPath(); ctx.arc(n.x, n.y, n.r + 2.5, 0, Math.PI * 2); ctx.strokeStyle = text; ctx.lineWidth = 1.5 / v.k; ctx.stroke(); }
      if (i === sel || i === hv) { ctx.beginPath(); ctx.arc(n.x, n.y, n.r + 5, 0, Math.PI * 2); ctx.strokeStyle = focus; ctx.lineWidth = 2 / v.k; ctx.stroke(); }
      const label = n.hub || i === hv || i === sel || v.k >= 1.7 || (n.pinned && v.k >= 1);
      if (label) {
        const size = (n.hub ? 12 : 11) / v.k; // the same size on screen at every zoom
        ctx.font = `${n.hub ? 600 : 400} ${size}px ${font}`; ctx.fillStyle = n.hub ? text : text2; ctx.textAlign = "center"; ctx.textBaseline = "top";
        const t = n.label.length > 42 ? n.label.slice(0, 40) + "…" : n.label;
        ctx.fillText(t, n.x, n.y + n.r + 4 / v.k);
      }
    });
    ctx.globalAlpha = 1;
  }, [graph, allGroups, selected, neighbours]);
  const redraw = useCallback(() => { cancelAnimationFrame(frame.current); frame.current = requestAnimationFrame(draw); }, [draw]);

  const fit = useCallback(() => {
    const v = view.current, b = bounds(graph.nodes); if (!v.w || !v.h) return;
    v.k = Math.max(0.15, Math.min(2.2, Math.min(v.w / (b.w + 120), v.h / (b.h + 120))));
    v.x = v.w / 2 - (b.x + b.w / 2) * v.k; v.y = v.h / 2 - (b.y + b.h / 2) * v.k; v.moved = false; redraw();
  }, [graph, redraw]);
  useEffect(() => { fit(); }, [graph, fit]);
  useEffect(() => { redraw(); }, [redraw]);
  useEffect(() => {
    const c = canvas.current; if (!c) return;
    const ro = new ResizeObserver(() => {
      const r = c.getBoundingClientRect(), dpr = window.devicePixelRatio || 1, v = view.current;
      v.w = r.width; v.h = r.height; c.width = Math.round(r.width * dpr); c.height = Math.round(r.height * dpr);
      if (!v.moved) fit(); else redraw();
    });
    ro.observe(c); return () => ro.disconnect();
  }, [fit, redraw]);
  // Theme changes (data-theme on <html>) redraw with the new colours.
  useEffect(() => { const mo = new MutationObserver(redraw); mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "style"] }); return () => mo.disconnect(); }, [redraw]);

  const toGraph = (e: { clientX: number; clientY: number }) => { const r = canvas.current!.getBoundingClientRect(), v = view.current; return { x: (e.clientX - r.left - v.x) / v.k, y: (e.clientY - r.top - v.y) / v.k, sx: e.clientX - r.left, sy: e.clientY - r.top }; };
  const drag = useRef<{ i: number; sx: number; sy: number; vx: number; vy: number; moved: boolean } | null>(null);
  const settle = useCallback(() => {
    if (reduced()) { redraw(); return; }
    let left = 40;
    const step = () => { tick(graph, 0.12); draw(); if (--left > 0 && !drag.current) frame.current = requestAnimationFrame(step); };
    cancelAnimationFrame(frame.current); frame.current = requestAnimationFrame(step);
  }, [graph, draw, redraw]);
  const zoom = (factor: number, sx = view.current.w / 2, sy = view.current.h / 2) => {
    const v = view.current, k = Math.max(0.1, Math.min(6, v.k * factor));
    v.x = sx - (sx - v.x) * (k / v.k); v.y = sy - (sy - v.y) * (k / v.k); v.k = k; v.moved = true; redraw();
  };
  useEffect(() => {
    const c = canvas.current; if (!c) return;
    const wheel = (e: WheelEvent) => { e.preventDefault(); const p = toGraph(e); zoom(Math.exp(-e.deltaY * 0.0015), p.sx, p.sy); };
    c.addEventListener("wheel", wheel, { passive: false }); return () => c.removeEventListener("wheel", wheel);
  });

  return (
    <div className="brn-map">
      <canvas ref={canvas} className="brn-canvas" tabIndex={0} role="img"
        aria-label={`Map of ${graph.nodes.length - graph.groups.length} notes in ${graph.groups.length} groups`}
        onPointerDown={e => {
          const p = toGraph(e), i = nodeAt(graph.nodes, p.x, p.y, 4 / view.current.k);
          (e.target as HTMLCanvasElement).setPointerCapture(e.pointerId);
          drag.current = { i, sx: p.sx, sy: p.sy, vx: view.current.x, vy: view.current.y, moved: false };
          if (i >= 0) graph.nodes[i].fixed = true;
        }}
        onPointerMove={e => {
          const p = toGraph(e), d = drag.current;
          if (d) {
            if (Math.hypot(p.sx - d.sx, p.sy - d.sy) > 3) d.moved = true;
            if (d.i >= 0) { const n = graph.nodes[d.i]; n.x = p.x; n.y = p.y; if (!reduced()) tick(graph, 0.05); redraw(); }
            else { view.current.x = d.vx + p.sx - d.sx; view.current.y = d.vy + p.sy - d.sy; view.current.moved = true; redraw(); }
            return;
          }
          const i = nodeAt(graph.nodes, p.x, p.y, 4 / view.current.k);
          if (i !== hoverRef.current) { hoverRef.current = i; setHover(i >= 0 ? { i, x: p.sx, y: p.sy } : null); redraw(); }
          canvas.current!.style.cursor = i >= 0 ? "pointer" : "grab";
        }}
        onPointerUp={() => {
          const d = drag.current; drag.current = null; if (!d) return;
          if (d.i >= 0) {
            const n = graph.nodes[d.i]; n.fixed = false;
            if (!d.moved) { if (n.hub) onGroup(n.group); else onOpen(n.id); }
            else settle();
          }
        }}
        onPointerLeave={() => { if (hoverRef.current >= 0) { hoverRef.current = -1; setHover(null); redraw(); } }}
        onKeyDown={e => {
          const v = view.current, step = 60;
          const pan: Record<string, [number, number]> = { ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] };
          if (e.key === "+" || e.key === "=") zoom(1.25);
          else if (e.key === "-") zoom(0.8);
          else if (e.key === "0") fit();
          else if (pan[e.key]) { v.x += pan[e.key][0]; v.y += pan[e.key][1]; v.moved = true; redraw(); }
          else return;
          e.preventDefault();
        }} />
      {hover && graph.nodes[hover.i] && <div className="brn-tip" style={{ left: hover.x + 14, top: hover.y + 10 }} aria-hidden="true">
        <b>{graph.nodes[hover.i].label}</b>{!graph.nodes[hover.i].hub && <small>{graph.nodes[hover.i].id}</small>}
      </div>}
      <div className="brn-zoom" role="toolbar" aria-label="Zoom">
        <button type="button" className="icon-button" aria-label="Zoom in" title="Zoom in" onClick={() => zoom(1.25)}><PlusIcon /></button>
        <button type="button" className="icon-button" aria-label="Zoom out" title="Zoom out" onClick={() => zoom(0.8)}><MinusIcon /></button>
        <button type="button" className="icon-button" aria-label="Fit to view" title="Fit to view" onClick={fit}><ArrowsPointingInIcon /></button>
      </div>
    </div>
  );
}

// ── Session start ───────────────────────────────────────────────────────────
export type StartFile = { path: string; part: string; status: "full" | "clipped" | "left-out" | "claude" | "private" | "missing" | "empty"; chars: number; size?: number; cut?: number };
type StartData = { project: string; text: string; tokens: number; budgetTokens: number; sharedBudgetTokens: number; files: StartFile[]; lessons: { path: string; title: string; project: string; pinned: boolean; shown: boolean; own: boolean }[]; shared: { shown: number; total: number }; autoInject: boolean };
export const STATUS: Record<StartFile["status"], [string, string]> = {
  full: ["In full", "Fits its share of the budget."],
  clipped: ["Clipped", "Longer than its share; the cut names the file so the boss can read the rest."],
  "left-out": ["Left out", "No room left in the budget."],
  claude: ["Loaded by CLAUDE.md", "Claude Code already loads it through CLAUDE.md, so it is not repeated."],
  private: ["Private", "visibility: private keeps it out of every session."],
  missing: ["Not in the vault", "The file does not exist."],
  empty: ["Nothing to load", "The part that loads (newest card, active threads) is empty."],
};

export function StartFiles({ files, openNote }: { files: StartFile[]; openNote: (p: string) => void }) {
  return (
    <table className="mem-table brn-table">
      <thead><tr><th>File</th><th>Part</th><th>Status</th><th>Characters</th><th>Why</th></tr></thead>
      <tbody>{files.map(f => <tr key={f.path} className={f.status === "missing" ? "brn-faint" : ""}>
        <td>{f.status === "missing" ? <code>{f.path}</code> : <button type="button" className="brn-link" onClick={() => openNote(f.path)}>{f.path}</button>}</td>
        <td>{f.part}</td>
        <td>{STATUS[f.status][0]}</td>
        <td className="brn-num">{f.status === "full" || f.status === "clipped" ? <>{f.chars}{f.size ? <span className="brn-of"> / {f.size}</span> : null}</> : "–"}</td>
        <td className="mem-detail">{STATUS[f.status][1]}</td>
      </tr>)}</tbody>
    </table>
  );
}

function StartTab({ data, openNote }: { data: BrainList; openNote: (p: string) => void }) {
  const [project, setProject] = useState(data.project || "");
  const [ctx, setCtx] = useState<StartData | null>(null);
  const [error, setError] = useState("");
  useEffect(() => { setCtx(null); api().context({ project }).then(setCtx).catch((e: unknown) => setError(clean(e))); }, [project, data]);
  const inPrompt = ctx ? ctx.files.filter(f => f.status === "full" || f.status === "clipped").length : 0;
  return (
    <div className="mem-activity brn-start">
      <div className="brn-start-head">
        <label className="field brn-inline">Project<select aria-label="Project" value={project} onChange={e => setProject(e.target.value)}>
          <option value="">No project (unmapped workspace)</option>
          {(data.projects || []).map(p => <option key={p} value={p}>{p}{p === data.project ? " · this workspace" : ""}</option>)}
        </select></label>
      </div>
      {error && <p className="tpl-error">{error}</p>}
      {ctx && <>
        <p className="brn-sum">
          <span>About</span> <b className="brn-num">{ctx.tokens}</b> <span>of</span> <span className="brn-num">{ctx.budgetTokens + ctx.sharedBudgetTokens}</span> <span>tokens</span> · <span className="brn-num">{inPrompt}</span> <span>files in the prompt</span> · <span className="brn-num">{ctx.files.filter(f => f.status === "clipped").length}</span> <span>clipped</span> · <span className="brn-num">{ctx.shared.shown}</span> <span>of</span> <span className="brn-num">{ctx.shared.total}</span> <span>lessons</span>
        </p>
        {!ctx.autoInject && <p className="field-hint">Giving the index at start is off in Settings, so the boss gets none of this.</p>}
        <h2 className="label brn-h">Main and project notes</h2>
        <StartFiles files={ctx.files} openNote={openNote} />
        <h2 className="label brn-h">Lessons from other projects</h2>
        {ctx.lessons.length ? <table className="mem-table brn-table">
          <thead><tr><th>Lesson</th><th>Project</th><th>At start</th></tr></thead>
          <tbody>{ctx.lessons.map(l => <tr key={l.path}>
            <td><button type="button" className="brn-link" onClick={() => openNote(l.path)}>{l.title}</button>{l.pinned && <em className="mem-pin">Pinned</em>}</td>
            <td>{l.project || "global"}</td>
            <td className="mem-detail">{l.own ? "Not shown: it belongs to this project." : l.shown ? "Shown" : "Not shown: over the lessons budget; memory_search finds it."}</td>
          </tr>)}</tbody>
        </table> : <p className="mem-empty">No lessons yet. Share a note as a lesson to show it to other projects.</p>}
        <p className="field-hint">Every other note stays out of the prompt; the boss finds it with memory_search when the work needs it.</p>
        <details className="brn-details"><summary>The exact text the boss receives</summary><pre className="mem-index">{ctx.text.trim() || "Nothing: no vault notes load for this project."}</pre></details>
      </>}
      {!ctx && !error && <p className="mem-empty">Loading…</p>}
    </div>
  );
}

// ── Audit ───────────────────────────────────────────────────────────────────
type AuditData = {
  duplicates: { a: string; b: string; overlap: number; shared: number; key: string }[];
  review: { path: string; review_at: string; key: string }[];
  staleTasks: { path: string; status: string; last: string; key: string }[];
  staleThreads: { path: string; topic: string; last: string | null; key: string }[];
  oversize: { path: string; chars: number; limit: number }[];
  staleDays: number;
};
function AuditTab({ openNote, reload }: { openNote: (p: string) => void; reload: () => Promise<unknown> }) {
  const [a, setA] = useState<AuditData | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const { result, setResult, run } = useActions(reload);
  const load = useCallback(() => { setBusy(true); return api().audit().then((x: AuditData) => { setA(x); setError(""); }).catch((e: unknown) => setError(clean(e))).finally(() => setBusy(false)); }, []);
  useEffect(() => { void load(); }, [load]);
  const keep = (key: string) => api().dismiss({ key }).then(load).catch((e: unknown) => setError(clean(e)));
  const archive = async (path: string) => { await run("archive", [path]); await load(); };
  const merge = async (keepPath: string, drop: string) => {
    if (!await ask.confirm("Merge these notes?", { description: "The second note's text is added to the first under its own heading, then the second note moves to Arsiv.", action: "Merge" })) return;
    try { await api().merge({ keep: keepPath, drop }); setResult({ text: "Merged; the second note is in Arsiv.", failed: [] }); await reload(); await load(); } catch (e) { setError(clean(e)); }
  };
  const Link = ({ p }: { p: string }) => <button type="button" className="brn-link" onClick={() => openNote(p)}>{p}</button>;
  return (
    <div className="mem-activity brn-audit">
      <div className="mem-list-head"><span className="field-hint">Read-only checks of the vault. Nothing changes until you press an action; "Keep" hides an item from later audits.</span><span className="mem-spacer" /><Button className="secondary" disabled={busy} onClick={() => void load()}>{busy ? "Checking…" : "Check again"}</Button></div>
      {error && <p className="tpl-error">{error}</p>}
      <ResultLine result={result} onClose={() => setResult(null)} />
      {a && <>
        <h2 className="label brn-h">Near duplicates</h2>
        {a.duplicates.length ? <table className="mem-table brn-table"><thead><tr><th>Note</th><th>Similar note</th><th>Overlap</th><th /></tr></thead>
          <tbody>{a.duplicates.map(d => <tr key={d.key}>
            <td className="brn-cell"><Link p={d.a} /></td><td className="brn-cell"><Link p={d.b} /></td><td className="brn-num">{Math.round(d.overlap * 100)}%</td>
            <td className="brn-acts"><Button className="ghost" onClick={() => void merge(d.a, d.b)}>Merge into first</Button><Button className="ghost" onClick={() => void archive(d.b)}>Archive second</Button><Button className="ghost" onClick={() => void keep(d.key)}>Keep both</Button></td>
          </tr>)}</tbody></table> : <p className="mem-empty">No notes say the same thing.</p>}

        <h2 className="label brn-h">Review date passed</h2>
        {a.review.length ? <table className="mem-table brn-table"><thead><tr><th>Note</th><th>Review on</th><th /></tr></thead>
          <tbody>{a.review.map(r => <tr key={r.key}><td className="brn-cell"><Link p={r.path} /></td><td>{r.review_at}</td>
            <td className="brn-acts"><Button className="ghost" onClick={() => void archive(r.path)}>Archive</Button><Button className="ghost" onClick={() => void keep(r.key)}>Keep</Button></td></tr>)}</tbody></table> : <p className="mem-empty">Nothing is due for review.</p>}

        <h2 className="label brn-h">Stale tasks</h2>
        {a.staleTasks.length ? <table className="mem-table brn-table"><thead><tr><th>Task</th><th>Status</th><th>Last change</th><th /></tr></thead>
          <tbody>{a.staleTasks.map(r => <tr key={r.key}><td className="brn-cell"><Link p={r.path} /></td><td>{r.status}</td><td>{r.last || "–"}</td>
            <td className="brn-acts"><Button className="ghost" onClick={() => void archive(r.path)}>Archive</Button><Button className="ghost" onClick={() => void keep(r.key)}>Keep</Button></td></tr>)}</tbody></table> : <p className="mem-empty">No open task has gone quiet.</p>}

        <h2 className="label brn-h">Quiet threads</h2>
        {a.staleThreads.length ? <table className="mem-table brn-table"><thead><tr><th>File</th><th>Topic</th><th>Last date</th><th /></tr></thead>
          <tbody>{a.staleThreads.map(r => <tr key={r.key}><td className="brn-cell"><Link p={r.path} /></td><td className="mem-detail">{r.topic}</td><td>{r.last || "–"}</td>
            <td className="brn-acts"><Button className="ghost" onClick={() => void keep(r.key)}>Keep</Button></td></tr>)}</tbody></table> : <p className="mem-empty">Every active thread moved recently.</p>}

        <h2 className="label brn-h">Over the size limit</h2>
        {a.oversize.length ? <table className="mem-table brn-table"><thead><tr><th>File</th><th>Characters</th><th>Limit</th></tr></thead>
          <tbody>{a.oversize.map(r => <tr key={r.path}><td className="brn-cell"><Link p={r.path} /></td><td className="brn-num">{r.chars}</td><td className="brn-num">{r.limit}</td></tr>)}</tbody></table> : <p className="mem-empty">Every file is within its limit.</p>}
      </>}
    </div>
  );
}
