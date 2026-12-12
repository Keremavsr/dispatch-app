import { useCallback, useEffect, useMemo, useState } from "react";
import { FolderArrowDownIcon, MagnifyingGlassIcon, PlusIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { Button } from "../components/common";
import { ask } from "../components/ask";
import { CandidateLines, type Candidate } from "../components/MemoryBubble";

type Entity = { name: string; entityType: string; observations: string[]; summary: string; pinned: boolean; updatedAt: string };
type Relation = { from: string; to: string; relationType: string };
type Scope = "project" | "global";
type Snapshot = {
  settings: { projectEnabled: boolean; globalEnabled: boolean; includeGlobal: boolean; autoInject: boolean; bossCanWrite: boolean; askBeforeSave: boolean; budgetTokens: number; disableProviderMemory: boolean; vaultEnabled: boolean; vaultPath: string; vaultProject: string; vaultBudgetTokens: number; sharedBudgetTokens: number; secretFilter: boolean; instructionBlock: boolean; vaultLastManifest: string };
  vault: { root: string; project: string; companionDir: string; store: string; projects: string[]; notes: number } | null;
  scopes: Record<Scope, { file: string; enabled: boolean; entities: Entity[]; relations: Relation[]; tokens: number }>;
  overview: { text: string; shown: number; total: number; tokens: number };
  activity: { t: string; by: string; tool: string; scope: string; detail?: string; ok: boolean; tokens?: number; results?: number; error?: string }[];
};
type Draft = { name: string; entityType: string; summary: string; pinned: boolean; observations: string; isNew: boolean };

const army = () => (window as any).army;
const clean = (e: unknown) => String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, "");
const TOOL_LABEL: Record<string, string> = { memory_search: "Searched", memory_open: "Opened", memory_overview: "Read index", create_entities: "Created", add_observations: "Added facts", update_entity: "Updated", create_relations: "Linked", delete_observations: "Removed facts", delete_entities: "Deleted", delete_relations: "Unlinked", proposed: "Suggested", rejected: "Skipped", memory_note_create: "Created note", memory_note_edit: "Edited note", memory_session_card: "Session card", memory_receipt: "Recorded outcome", memory_recap: "Recap", memory_task: "Task", memory_learn: "Lesson", memory_observation: "Observation", memory_triage: "Triage", memory_audit: "Audit", memory_compact: "Compacted" };

function useMemory() {
  const [data, setData] = useState<Snapshot | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(() => army().memory.get().then(setData).catch((e: unknown) => setError(clean(e))), []);
  const [pending, setPending] = useState<Candidate[]>([]);
  const loadPending = useCallback(() => army().memory.candidates().then(setPending).catch(() => {}), []);
  useEffect(() => { void load(); void loadPending(); const a = army().on("memory-changed", () => void load()); const b = army().on("memory-candidates", () => void loadPending()); return () => { a(); b(); }; }, [load, loadPending]);
  return { data, setData, error, setError, load, pending, loadPending };
}

/** Settings > Memory: switches and what the boss receives. */
export function MemorySettings({ open }: { open: () => void }) {
  const { data, setData, error, setError, load } = useMemory();
  if (!data) return null;
  const s = data.settings;
  const set = (patch: Partial<Snapshot["settings"]>) => { setData({ ...data, settings: { ...data.settings, ...patch } }); return army().memory.settings(patch).then(load).catch((e: unknown) => setError(clean(e))); };
  const rows: [keyof Snapshot["settings"], string, string][] = [
    ["projectEnabled", "Project memory", "Facts about this workspace, stored in .dispatch/memory/project.jsonl"],
    ["globalEnabled", "Global memory", "Facts true in every workspace, such as your preferences"],
    ["includeGlobal", "Use global memory in this workspace", "Turn off to keep this workspace separate"],
    ["autoInject", "Give the boss the index at start", "Names and one-line summaries; the boss searches for the rest"],
    ["bossCanWrite", "Boss can write", "Off makes memory read-only for the boss"],
    ["askBeforeSave", "Ask before saving", "The boss suggests each change in a popup; nothing is saved until you press Save"],
    ["disableProviderMemory", "Turn off Claude's own memory for the boss", "So facts are kept in one place you can see"],
  ];
  return (
    <>
    <section className="settings-group">
      <h2 className="label">Memory</h2>
      <p className="setting-note">Only the boss uses memory. Other agents get the facts they need inside their task.</p>
      {rows.map(([key, label, hint]) => (
        <label className="setting-row" key={key}>
          <div><b>{label}</b><p>{hint}</p></div>
          <input type="checkbox" aria-label={label} checked={!!s[key]} disabled={key === "includeGlobal" && !s.globalEnabled} onChange={e => void set({ [key]: e.target.checked })} />
        </label>
      ))}
      <label className="setting-row">
        <div><b>Index budget</b><p>Most tokens the start index may use. Pinned entries come first.</p></div>
        <span className="mem-budget"><input type="number" min={0} max={20000} step={100} aria-label="Index budget in tokens" defaultValue={s.budgetTokens} onBlur={e => void set({ budgetTokens: Number(e.target.value) })} /> tokens</span>
      </label>
      <div className="setting-row">
        <div><b>Now</b><p>{data.overview.total ? `${data.scopes.project.entities.length} project and ${data.scopes.global.entities.length} global entries. The boss starts with ${data.overview.shown} of ${data.overview.total} entries, about ${data.overview.tokens} tokens.` : "Memory is empty. The boss fills it while it works, or add entries yourself."}</p></div>
        <Button className="secondary" onClick={open}>Open memory</Button>
      </div>
      {error && <p className="tpl-error">{error}</p>}
    </section>
    <VaultSettings data={data} set={set} load={load} setError={setError} />
    </>
  );
}

/** Settings > Memory > Vault: one Markdown folder for every project, the project this workspace maps to, budgets and the move of existing memory. */
function VaultSettings({ data, set, load, setError }: { data: Snapshot; set: (patch: Partial<Snapshot["settings"]>) => Promise<unknown>; load: () => Promise<unknown>; setError: (e: string) => void }) {
  const s = data.settings;
  const [plan, setPlan] = useState<{ text: string; warnings: string[] } | null>(null);
  const [done, setDone] = useState("");
  const [path, setPath] = useState(s.vaultPath);
  const fail = (e: unknown) => setError(clean(e));
  const preview = () => { setDone(""); return army().memory.vaultPlan(path).then(setPlan).catch(fail); };
  const apply = async () => {
    if (!await ask.confirm("Move your memory into the vault?", { description: "Everything is copied to a backup folder first. Old folders keep working through links, and Undo puts everything back.", action: "Move" })) return;
    await army().memory.vaultApply(path).then((r: { manifest: string }) => { setPlan(null); setDone(`Done. Backup and undo list: ${r.manifest}`); return load(); }).catch(fail);
  };
  const undo = async () => {
    if (!await ask.confirm("Undo the move into the vault?", { description: "Folders go back where they were, with every change made since. Notes the move created and you edited later are kept in the vault's Arsiv folder.", action: "Undo", danger: true })) return;
    await army().memory.vaultRollback().then(() => { setDone("Undone."); return load(); }).catch(fail);
  };
  return (
    <section className="settings-group">
      <h2 className="label">Vault</h2>
      <p className="setting-note">One folder of Markdown notes holds the memory of every project, and you can open it in Obsidian. Off keeps memory as it is.</p>
      <label className="setting-row">
        <div><b>Use one vault for every project</b><p>{data.vault ? `${data.vault.notes} notes, ${data.vault.projects.length} projects. ${data.vault.project ? `This workspace is "${data.vault.project}".` : "This workspace is not mapped to a vault project yet."}` : "The boss reads and writes the vault instead of this workspace's memory file."}</p></div>
        <input type="checkbox" aria-label="Use one vault for every project" checked={!!s.vaultEnabled} disabled={!s.vaultPath} onChange={e => void set({ vaultEnabled: e.target.checked })} />
      </label>
      <label className="setting-row">
        <div><b>Vault folder</b><p>A folder outside your projects, for example Beyin in your home folder.</p></div>
        <input className="mem-path" aria-label="Vault folder" value={path} placeholder="C:\\Users\\you\\Beyin" onChange={e => setPath(e.target.value)} onBlur={() => void set({ vaultPath: path })} />
      </label>
      <label className="setting-row">
        <div><b>This workspace in the vault</b><p>Folder name under projeler/. Empty leaves the workspace unmapped: the boss sees only the main notes and other projects.</p></div>
        <input aria-label="Vault project" defaultValue={s.vaultProject} placeholder="not mapped" onBlur={e => void set({ vaultProject: e.target.value })} />
      </label>
      <label className="setting-row">
        <div><b>Opening budget</b><p>Most tokens of main and project notes the boss starts with. A cut part names its file.</p></div>
        <span className="mem-budget"><input type="number" min={0} max={20000} step={500} aria-label="Vault opening budget in tokens" defaultValue={s.vaultBudgetTokens} onBlur={e => void set({ vaultBudgetTokens: Number(e.target.value) })} /> tokens</span>
      </label>
      <label className="setting-row">
        <div><b>Lessons from other projects</b><p>Most tokens for lessons and patterns other projects saved. 0 leaves them out.</p></div>
        <span className="mem-budget"><input type="number" min={0} max={20000} step={100} aria-label="Lessons budget in tokens" defaultValue={s.sharedBudgetTokens} onBlur={e => void set({ sharedBudgetTokens: Number(e.target.value) })} /> tokens</span>
      </label>
      <label className="setting-row">
        <div><b>Refuse secrets</b><p>A note, outcome or task that looks like a password, token or key is not written.</p></div>
        <input type="checkbox" aria-label="Refuse secrets" checked={s.secretFilter !== false} onChange={e => void set({ secretFilter: e.target.checked })} />
      </label>
      <label className="setting-row">
        <div><b>Point CLAUDE.md and AGENTS.md at the vault</b><p>Adds a marked block with the vault paths to this workspace's files, for sessions outside Dispatch. Your own lines stay as they are.</p></div>
        <input type="checkbox" aria-label="Point CLAUDE.md and AGENTS.md at the vault" checked={!!s.instructionBlock} disabled={!data.vault} onChange={e => void set({ instructionBlock: e.target.checked })} />
      </label>
      <div className="setting-row">
        <div><b>Move existing memory in</b><p>Brain folders, Claude's global brain and Dispatch memory of your recent workspaces. See the plan first; nothing changes until you press Move.</p></div>
        <span className="mem-actions-inline">
          {s.vaultLastManifest && <Button className="ghost" onClick={() => void undo()}>Undo move</Button>}
          <Button className="secondary" disabled={!path.trim()} onClick={() => void preview()}>Show plan</Button>
        </span>
      </div>
      {plan && <div className="setting-row mem-plan">
        <pre className="mem-index">{plan.text}</pre>
        <span className="mem-actions-inline"><Button className="ghost" onClick={() => setPlan(null)}>Close</Button><Button className="primary" onClick={() => void apply()}>Move</Button></span>
      </div>}
      {done && <p className="setting-note">{done}</p>}
    </section>
  );
}

/** Memory view: browse and edit both graphs, see what the boss did and what it receives. */
export function Memory() {
  const { data, error, setError, load, pending, loadPending } = useMemory();
  const [scope, setScope] = useState<Scope>("project");
  const [tab, setTab] = useState<"entries" | "pending" | "activity" | "index">("entries");
  const [query, setQuery] = useState("");
  const [draft, setDraft] = useState<Draft | null>(null);
  const [link, setLink] = useState({ to: "", relationType: "" });

  const current = data?.scopes[scope];
  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = [...(current?.entities || [])].sort((a, b) => Number(b.pinned) - Number(a.pinned) || String(b.updatedAt).localeCompare(String(a.updatedAt)));
    return q ? list.filter(e => [e.name, e.entityType, e.summary, ...e.observations].join(" ").toLowerCase().includes(q)) : list;
  }, [current, query]);

  const pick = (e: Entity) => setDraft({ name: e.name, entityType: e.entityType, summary: e.summary, pinned: e.pinned, observations: e.observations.join("\n"), isNew: false });
  const run = (fn: () => Promise<unknown>) => { setError(""); return fn().then(load).catch((e: unknown) => setError(clean(e))); };
  const save = () => draft && run(async () => {
    await army().memory.save(scope, { ...draft, observations: draft.observations.split("\n") }, draft.isNew);
    setDraft(d => d && { ...d, isNew: false });
  });
  const remove = async () => { if (draft && await ask.confirm(`Delete "${draft.name}"?`, { description: "Its facts and relations are removed from memory.", action: "Delete", danger: true })) { await run(() => army().memory.remove(scope, draft.name)); setDraft(null); } };

  if (!data || !current) return <div className="page prov-page"><div className="view-heading"><h1>Memory</h1></div></div>;
  const relations = draft && !draft.isNew ? current.relations.filter(r => r.from === draft.name || r.to === draft.name) : [];
  const others = current.entities.filter(e => e.name !== draft?.name);

  return (
    <div className="page prov-page mem-page">
      <div className="view-heading">
        <h1>Memory</h1>
        <span className="mem-spacer" />
        <button type="button" className="icon-button lg" title={`Show ${current.file}`} aria-label="Show memory file in folder" onClick={() => army().memory.reveal(scope)}><FolderArrowDownIcon /></button>
      </div>
      <p className="page-lead mem-lead">
        {data.vault ? `Vault ${data.vault.root}: ${scope === "project" ? `entries of projeler/${data.vault.project}/hafiza` : `entries of ${data.vault.companionDir}/hafiza`}, ${data.scopes[scope].entities.length} of them. The boss starts with about ${data.overview.tokens} tokens of notes and searches the rest of the vault.` : !current.enabled ? `${scope === "project" ? "Project" : "Global"} memory is off, so the boss cannot see these entries. Turn it on in Settings.` : `Only the boss reads and writes this. ${data.scopes[scope].entities.length} entries, about ${current.tokens} tokens in full; the boss starts with about ${data.overview.tokens} tokens and searches for the rest.`}
      </p>
      <div className="mem-toolbar">
        <div className="mem-seg" role="tablist" aria-label="Memory scope">
          {(["project", "global"] as Scope[]).map(s => <button key={s} role="tab" aria-selected={scope === s} onClick={() => { setScope(s); setDraft(null); }}>{s === "project" ? "Project" : "Global"} <span>{data.scopes[s].entities.length}</span></button>)}
        </div>
        <div className="mem-seg" role="tablist" aria-label="Memory section">
          {([["entries", "Entries"], ["pending", "Suggestions"], ["activity", "Activity"], ["index", "Boss index"]] as const).map(([id, label]) => <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}>{label}{id === "pending" && pending.length > 0 && <span>{pending.length}</span>}</button>)}
        </div>
      </div>
      {error && <p className="tpl-error mem-lead">{error}</p>}

      {tab === "entries" && <div className="mem-body">
        <div className="mem-list">
          <div className="mem-list-head">
            <div className="field-search"><MagnifyingGlassIcon aria-hidden="true" /><input aria-label="Filter entries" placeholder="Filter" value={query} onChange={e => setQuery(e.target.value)} /></div>
            <button type="button" className="icon-button lg" title="New entry" aria-label="New entry" onClick={() => setDraft({ name: "", entityType: "note", summary: "", pinned: false, observations: "", isNew: true })}><PlusIcon /></button>
          </div>
          {rows.map(e => (
            <button key={e.name} className={"list-row mem-row" + (draft && !draft.isNew && draft.name === e.name ? " selected" : "")} onClick={() => pick(e)}>
              <span className="row-text"><b>{e.name}{e.pinned && <em className="mem-pin">Pinned</em>}</b><small>{e.summary || e.observations[0] || "No facts yet"}</small></span>
              <span className="mem-meta">{e.entityType} · {e.observations.length}</span>
            </button>
          ))}
          {!rows.length && <p className="mem-empty">{query ? "No entries match." : "No entries yet. The boss adds them while it works."}</p>}
        </div>

        {draft ? <div className="mem-editor" key={draft.isNew ? "new" : draft.name}>
          <div className="mem-grid">
            <label className="field">Name<input value={draft.name} disabled={!draft.isNew} onChange={e => setDraft({ ...draft, name: e.target.value })} placeholder="build-system" /></label>
            <label className="field">Type<input value={draft.entityType} onChange={e => setDraft({ ...draft, entityType: e.target.value })} placeholder="decision, preference, gotcha…" /></label>
          </div>
          <label className="field">Summary <span className="field-hint">One line. This is what the boss sees at start.</span><input value={draft.summary} maxLength={200} onChange={e => setDraft({ ...draft, summary: e.target.value })} /></label>
          <label className="field">Facts <span className="field-hint">One per line. The boss gets matching lines when it searches.</span><textarea className="mem-facts" value={draft.observations} onChange={e => setDraft({ ...draft, observations: e.target.value })} /></label>
          <label className="option-row mem-pinrow"><input type="checkbox" checked={draft.pinned} onChange={e => setDraft({ ...draft, pinned: e.target.checked })} />Pin: give the boss every fact of this entry at start</label>
          {!draft.isNew && <div className="field">Relations
            <div className="mem-rel-list">
              {relations.map(r => <div className="mem-rel" key={`${r.from}|${r.relationType}|${r.to}`}><span><b>{r.from}</b> {r.relationType} <b>{r.to}</b></span><button type="button" className="icon-button" aria-label="Remove relation" onClick={() => void run(() => army().memory.relation(scope, r, true))}><XMarkIcon /></button></div>)}
              {!relations.length && <span className="field-hint">None</span>}
            </div>
            {others.length > 0 && <div className="mem-rel-add">
              <input aria-label="Relation" placeholder="depends on" value={link.relationType} onChange={e => setLink({ ...link, relationType: e.target.value })} />
              <select aria-label="Related entry" value={link.to} onChange={e => setLink({ ...link, to: e.target.value })}><option value="">Choose entry</option>{others.map(o => <option key={o.name}>{o.name}</option>)}</select>
              <Button className="secondary" disabled={!link.to || !link.relationType.trim()} onClick={() => void run(() => army().memory.relation(scope, { from: draft.name, to: link.to, relationType: link.relationType })).then(() => setLink({ to: "", relationType: "" }))}>Link</Button>
            </div>}
          </div>}
          <div className="mem-actions">
            {!draft.isNew && <Button className="danger-ghost" onClick={() => void remove()}>Delete</Button>}
            <span className="mem-spacer" />
            <Button className="ghost" onClick={() => setDraft(null)}>Close</Button>
            <Button className="primary" disabled={!draft.name.trim()} onClick={() => void save()}>{draft.isNew ? "Create" : "Save"}</Button>
          </div>
        </div> : <div className="mem-editor mem-empty">Choose an entry to see and edit its facts.</div>}
      </div>}

      {tab === "pending" && <div className="mem-activity mem-pending">
        <p className="field-hint">{data.settings.askBeforeSave ? "What the boss wants to remember or forget. Nothing here is saved until you press Save." : "Ask before saving is off, so the boss writes to memory directly."}</p>
        {pending.map(c => <div className="mem-cand" key={c.id}>
          <div className="mem-cand-head"><p>{c.note}</p><small>{c.scope === "global" ? "All workspaces" : "This workspace"} · {new Date(c.t).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}</small></div>
          <CandidateLines c={c} />
          <div className="mem-cand-actions">
            <Button className="ghost" onClick={() => void run(() => army().memory.resolve(c.id, false)).then(loadPending)}>Not now</Button>
            <Button className="primary" onClick={() => void run(() => army().memory.resolve(c.id, true)).then(loadPending)}>Save</Button>
          </div>
        </div>)}
        {!pending.length && <p className="mem-empty">No suggestions waiting.</p>}
      </div>}

      {tab === "activity" && <div className="mem-activity">
        <div className="mem-list-head"><span className="field-hint">What the boss and you did with memory in this workspace, newest first. "Gave" is the size of what memory returned to the boss.</span><span className="mem-spacer" />{data.activity.length > 0 && <Button className="ghost" onClick={() => void run(() => army().memory.clearActivity())}>Clear</Button>}</div>
        <table className="mem-table">
          <thead><tr><th>Time</th><th>Who</th><th>Action</th><th>Scope</th><th>Details</th><th>Gave</th></tr></thead>
          <tbody>{data.activity.map((a, i) => <tr key={i} className={a.ok ? "" : "mem-failed"}>
            <td>{new Date(a.t).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}</td>
            <td>{a.by}</td><td>{TOOL_LABEL[a.tool] || a.tool}</td><td>{a.scope}</td>
            <td className="mem-detail">{a.ok ? a.detail : `Failed: ${a.error}`}{a.results !== undefined && a.ok ? ` · ${a.results} results` : ""}</td>
            <td>{a.tokens ? `~${a.tokens} tokens` : ""}</td>
          </tr>)}</tbody>
        </table>
        {!data.activity.length && <p className="mem-empty">Nothing yet.</p>}
      </div>}

      {tab === "index" && <div className="mem-activity">
        <p className="field-hint">Exactly what is added to the boss prompt when it starts: {data.overview.shown} of {data.overview.total} entries, about {data.overview.tokens} tokens.{data.settings.autoInject ? "" : " Giving the index at start is off, so the boss gets none of this."}</p>
        <pre className="mem-index">{data.overview.text.trim() || "Memory is empty."}</pre>
      </div>}
    </div>
  );
}
