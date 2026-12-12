import { useCallback, useEffect, useRef, useState } from "react";
import { XMarkIcon } from "@heroicons/react/16/solid";
import { Button } from "../components/common";

// Brain > Second brain: the quick-note inbox and the sync / hooks settings, on top of vault-ext.cjs (vaultExt in preload).
const ext = () => (window as any).army.vaultExt;
const on = (channel: string, fn: () => void): (() => void) => (window as any).army.on(channel, fn);
const clean = (e: unknown) => String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, "");
const when = (iso?: string) => iso ? new Date(iso).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : "";

type Capture = { path: string; line: number; day: string; time: string; project: string; text: string; id: string };
type Refused = { file: string; kind: string; text: string; project: string; error: string; at: string };

/** Quick note box, the unticked notes of the last days, and requests the CLI or a hook left that were refused. */
export function InboxTab({ project, projects, openNote, focus }: { project: string; projects: string[]; openNote: (p: string) => void; focus: number }) {
  const [text, setText] = useState("");
  const [target, setTarget] = useState(project);
  const [items, setItems] = useState<Capture[] | null>(null);
  const [inbox, setInbox] = useState<{ waiting: number; rejected: Refused[] }>({ waiting: 0, rejected: [] });
  const [error, setError] = useState("");
  const [saved, setSaved] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  const load = useCallback(() => Promise.all([
    ext().captureList({ days: 30 }).then(setItems),
    ext().captureInbox().then(setInbox),
  ]).then(() => setError("")).catch((e: unknown) => setError(clean(e))), []);
  useEffect(() => { void load(); const a = on("vault-ext", () => void load()); const b = on("memory-changed", () => void load()); return () => { a(); b(); }; }, [load]);
  useEffect(() => { if (focus) box.current?.focus(); }, [focus]);
  const add = async () => {
    if (!text.trim()) return;
    try { await ext().captureAdd({ text, project: target }); setText(""); setSaved("Added to today's inbox."); await load(); box.current?.focus(); }
    catch (e) { setError(clean(e)); }
  };
  const done = (c: Capture) => ext().captureDone({ path: c.path, id: c.id, done: true }).then(load).catch((e: unknown) => setError(clean(e)));
  const dismiss = (f: string) => ext().captureDismiss(f).then(load).catch((e: unknown) => setError(clean(e)));
  return (
    <div className="mem-activity brn-inbox">
      <form className="brn-capture" onSubmit={e => { e.preventDefault(); void add(); }}>
        <label className="field">Quick note <span className="field-hint">It lands in today's daily note under Gelen kutusu. Ctrl+Enter adds it.</span>
          <textarea ref={box} aria-label="Quick note" rows={3} value={text} placeholder="A thought, a link, something to look at later" onChange={e => { setText(e.target.value); setSaved(""); }}
            onKeyDown={e => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void add(); } }} />
        </label>
        <div className="brn-capture-row">
          <label className="field brn-inline">Project<select aria-label="Quick note project" value={target} onChange={e => setTarget(e.target.value)}>
            <option value="">No project</option>{projects.map(p => <option key={p} value={p}>{p}</option>)}
          </select></label>
          <span className="mem-spacer" />
          {saved && <span className="field-hint" role="status">{saved}</span>}
          <Button className="primary" type="submit" disabled={!text.trim()}>Add</Button>
        </div>
      </form>
      {error && <p className="tpl-error">{error}</p>}
      <h2 className="label brn-h">Inbox</h2>
      {items && items.length > 0 ? <table className="mem-table brn-table">
        <thead><tr><th>Day</th><th>Time</th><th>Project</th><th>Note</th><th /></tr></thead>
        <tbody>{items.map(c => <tr key={`${c.path}#${c.id}`}>
          <td><button type="button" className="brn-link" onClick={() => openNote(c.path)}>{c.day}</button></td><td>{c.time}</td><td>{c.project || "–"}</td>
          <td className="mem-detail">{c.text}</td>
          <td className="brn-acts"><Button className="ghost" onClick={() => void done(c)}>Done</Button></td>
        </tr>)}</tbody>
      </table> : <p className="mem-empty">{items ? "The inbox is empty." : "Loading…"}</p>}
      {(inbox.waiting > 0 || inbox.rejected.length > 0) && <>
        <h2 className="label brn-h">From the command line and hooks</h2>
        {inbox.waiting > 0 && <p className="field-hint"><span className="brn-num">{inbox.waiting}</span> <span>requests waiting to be written.</span></p>}
        {inbox.rejected.length > 0 && <table className="mem-table brn-table">
          <thead><tr><th>When</th><th>Kind</th><th>Text</th><th>Why it was refused</th><th /></tr></thead>
          <tbody>{inbox.rejected.map(r => <tr key={r.file}>
            <td>{when(r.at)}</td><td>{r.kind}</td><td className="mem-detail">{r.text}</td><td className="mem-detail">{r.error}</td>
            <td className="brn-acts"><button type="button" className="icon-button" aria-label="Remove refused request" title="Remove" onClick={() => void dismiss(r.file)}><XMarkIcon /></button></td>
          </tr>)}</tbody>
        </table>}
      </>}
    </div>
  );
}

type SyncStatus = {
  enabled: boolean; remote: string; branch: string; auto: boolean; intervalMinutes: number; vault: string; repo: boolean; running: boolean;
  last: { ok?: boolean; state?: string; message?: string; committed?: number; pulled?: number; pushed?: boolean; at?: string; conflicts?: { path?: string; copy: string }[]; secretHits?: { path: string; line: number; kind: string; hash: string }[]; excluded?: string[] };
};
type HookClient = { file: string; installed: boolean; events?: string[]; hooksFeature?: boolean; config?: string };
type Hooks = { claude: HookClient; codex: HookClient };

/** One line for the panel's lead: off, running, or the last run. */
export function useSyncLine() {
  const [s, setS] = useState<SyncStatus | null>(null);
  const load = useCallback(() => ext()?.syncStatus().then(setS).catch(() => setS(null)), []);
  useEffect(() => { void load(); const off = on("vault-ext", () => void load()); return off; }, [load]);
  return s;
}

/** Sync between computers (the user's own git remote) and the Claude Code / Codex session hooks. */
export function SyncTab({ openNote }: { openNote: (p: string) => void }) {
  const [s, setS] = useState<SyncStatus | null>(null);
  const [hooks, setHooks] = useState<Hooks | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [allow, setAllow] = useState<Set<string>>(new Set());
  const [form, setForm] = useState({ remote: "", branch: "main", intervalMinutes: 15 });
  const load = useCallback(() => Promise.all([ext().syncStatus().then((x: SyncStatus) => { setS(x); setForm({ remote: x.remote, branch: x.branch, intervalMinutes: x.intervalMinutes }); }), ext().hooksStatus().then(setHooks)]).catch((e: unknown) => setError(clean(e))), []);
  useEffect(() => { void load(); const off = on("vault-ext", () => void load()); return off; }, [load]);
  const set = (patch: Partial<SyncStatus>) => ext().syncSettings(patch).then(setS).then(() => setError("")).catch((e: unknown) => setError(clean(e)));
  const run = async () => { setBusy(true); setError(""); try { await ext().syncRun(); } catch (e) { setError(clean(e)); } finally { setBusy(false); await load(); } };
  const hook = async (client: "claude" | "codex", install: boolean) => { try { await (install ? ext().hooksInstall([client]) : ext().hooksUninstall([client])); await load(); } catch (e) { setError(clean(e)); } };
  if (!s) return <div className="mem-activity">{error ? <p className="tpl-error">{error}</p> : <p className="mem-empty">Loading…</p>}</div>;
  const last = s.last || {}, hits = last.secretHits || [], conflicts = last.conflicts || [];
  return (
    <div className="mem-activity brn-sync">
      {error && <p className="tpl-error">{error}</p>}
      <section className="settings-group">
        <h2 className="label">Sync between computers</h2>
        <p className="setting-note">The vault folder is a git repository; each run commits, pulls and pushes to your own remote. A conflict keeps both versions, and nothing that looks like a password, token or key is sent.</p>
        <label className="setting-row"><div><b>Sync this vault</b><p>Off by default. Nothing leaves this computer while it is off.</p></div>
          <input type="checkbox" aria-label="Sync this vault" checked={s.enabled} onChange={e => void set({ enabled: e.target.checked })} /></label>
        <label className="setting-row"><div><b>Remote</b><p>Your own private repository, for example git@github.com:you/vault.git.</p></div>
          <input className="mem-path" aria-label="Remote" value={form.remote} placeholder="git@github.com:you/vault.git" onChange={e => setForm({ ...form, remote: e.target.value })} onBlur={() => form.remote !== s.remote && void set({ remote: form.remote })} /></label>
        <label className="setting-row"><div><b>Branch</b></div>
          <input className="brn-short" aria-label="Branch" value={form.branch} onChange={e => setForm({ ...form, branch: e.target.value })} onBlur={() => form.branch !== s.branch && void set({ branch: form.branch })} /></label>
        <label className="setting-row"><div><b>Sync on its own</b><p>A run every few minutes while Dispatch is open.</p></div>
          <input type="checkbox" aria-label="Sync on its own" checked={s.auto} disabled={!s.enabled} onChange={e => void set({ auto: e.target.checked })} /></label>
        <label className="setting-row"><div><b>Every</b></div>
          <span className="mem-budget"><input type="number" min={1} max={1440} aria-label="Minutes between runs" value={form.intervalMinutes} disabled={!s.auto} onChange={e => setForm({ ...form, intervalMinutes: Number(e.target.value) })} onBlur={() => form.intervalMinutes !== s.intervalMinutes && void set({ intervalMinutes: form.intervalMinutes })} /> minutes</span></label>
        <div className="setting-row">
          <div><b>Last run</b>
            <p>{last.at ? <>
              <span>{when(last.at)}</span> · <span>{last.ok ? "Done" : "Stopped"}</span>
              {last.ok && <> · <span className="brn-num">{last.committed || 0}</span> <span>committed</span> · <span className="brn-num">{last.pulled || 0}</span> <span>pulled</span> · <span>{last.pushed ? "pushed" : "nothing to push"}</span></>}
              {last.message && <><br /><span>{last.message}</span></>}
            </> : s.running ? "Running…" : "Not run yet."}</p>
          </div>
          <Button className="secondary" disabled={!s.enabled || !s.remote || busy || s.running} onClick={() => void run()}>{busy || s.running ? "Syncing…" : "Sync now"}</Button>
        </div>
        {hits.length > 0 && <div className="setting-row mem-plan">
          <p className="setting-note">These added lines look like a secret, so nothing was sent. The value is not shown here: open the file, remove the line, or allow it if you checked it is not a secret.</p>
          <table className="mem-table brn-table">
            <thead><tr><th /><th>File</th><th>Line</th><th>Looks like</th></tr></thead>
            <tbody>{hits.map(h => <tr key={h.hash}>
              <td><input type="checkbox" className="brn-check" aria-label={`Allow line ${h.line} of ${h.path}`} checked={allow.has(h.hash)} onChange={() => setAllow(a => { const n = new Set(a); if (n.has(h.hash)) n.delete(h.hash); else n.add(h.hash); return n; })} /></td>
              <td className="brn-cell"><button type="button" className="brn-link" onClick={() => openNote(h.path)}>{h.path}</button></td><td className="brn-num">{h.line}</td><td>{h.kind}</td>
            </tr>)}</tbody>
          </table>
          <span className="mem-actions-inline"><Button className="secondary" disabled={!allow.size} onClick={() => void ext().syncAllow([...allow]).then(() => { setAllow(new Set()); return load(); }).catch((e: unknown) => setError(clean(e)))}>Allow the checked lines</Button></span>
        </div>}
        {conflicts.length > 0 && <div className="setting-row mem-plan">
          <p className="setting-note">Both versions were kept. The other computer's version sits next to the file; merge it by hand, then remove the copy.</p>
          <ul className="brn-plain">{conflicts.map(c => <li key={c.copy}>{c.path && <><button type="button" className="brn-link" onClick={() => openNote(c.path!)}>{c.path}</button> · </>}<button type="button" className="brn-link" onClick={() => openNote(c.copy)}>{c.copy}</button></li>)}</ul>
        </div>}
      </section>
      <section className="settings-group">
        <h2 className="label">Session hooks</h2>
        <p className="setting-note">Claude Code and Codex sessions outside Dispatch get the vault's paths at start and leave a short trace in the daily note at the end. A backup of the settings file is made first; your other hooks stay.</p>
        {hooks && (["claude", "codex"] as const).map(c => { const h = hooks[c]; return (
          <div className="setting-row" key={c}>
            <div><b>{c === "claude" ? "Claude Code" : "Codex"}</b>
              <p><span>{h.installed ? "Installed" : "Not installed"}</span>{h.installed && h.events?.length ? <> · <span className="brn-mono">{h.events.join(", ")}</span></> : null} · <code className="brn-root">{h.file}</code>
                {c === "codex" && h.installed && h.hooksFeature === false && <><br /><span>Codex runs hooks only with [features] hooks = true in config.toml.</span></>}</p>
            </div>
            {h.installed ? <Button className="ghost" onClick={() => void hook(c, false)}>Remove</Button> : <Button className="secondary" onClick={() => void hook(c, true)}>Install</Button>}
          </div>); })}
      </section>
    </div>
  );
}
