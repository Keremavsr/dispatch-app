import React, { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Button } from "../components/common";
import { CopyButton } from "../components/CopyButton";
import { Dialog } from "../components/Dialog";
import type { MoveChecklist, MoveClone, MoveOpened, MoveRepo } from "../lib/types";

const move = () => window.army.move;
const errText = (e: unknown) => String((e as any)?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, "");
// Renderer settings that travel with the file (the rest of the settings live in ~/.dispatch).
const LOCAL_KEYS = ["dispatch.lang", "dispatch-theme", "dispatch-theme-courier", "dispatch.sidePanes", "skills-view"];
const AFTER = "dispatch.afterImport";
const OS: Record<string, string> = { win32: "Windows", darwin: "macOS", linux: "Linux" };
const osName = (o: string) => OS[o] || o;
const plural = (n: number, one: string, many = one + "s") => `${n} ${n === 1 ? one : many}`;

/** Settings > Move to another computer: export everything to one file, import it on the new computer. */
export function MoveSettings({ openFile, clearFile, openProvider, openTools }: { openFile: string | null; clearFile: () => void; openProvider: (id: string) => void; openTools: () => void }) {
  const [exporting, setExporting] = useState(false);
  const [opened, setOpened] = useState<MoveOpened | null>(null);
  const [list, setList] = useState<MoveChecklist | null>(null);
  const [showList, setShowList] = useState(false);
  const [error, setError] = useState("");
  const loadList = () => move().checklist().then(setList).catch(() => {});
  useEffect(() => {
    void loadList();
    if (sessionStorage.getItem(AFTER)) { sessionStorage.removeItem(AFTER); setShowList(true); }
  }, []);
  // A repo cloned or found here may bring its custom tools back: refresh what is left to add.
  useEffect(() => window.army.on("move-clone", (row: MoveClone) => { if (row.status === "done" || row.status === "here") void loadList(); }), []);
  // A settings file opened from the OS or from Share > Import lands here.
  useEffect(() => { if (openFile) { setError(""); move().open(openFile).then(setOpened).catch(e => setError(errText(e))); clearFile(); } }, [openFile, clearFile]);
  const choose = async () => { setError(""); try { const o = await move().choose(); if (o) setOpened(o); } catch (e) { setError(errText(e)); } };
  return <section className="settings-group">
    <h2 className="label">Move to another computer</h2>
    <div className="setting-row"><div><b>Export settings</b><p>Agents, teams, skills, memory, servers, connectors and project settings in one file. Passwords and keys are locked with a password you choose.</p></div>
      <Button className="secondary" onClick={() => { setError(""); setExporting(true); }}>Export settings</Button></div>
    <div className="setting-row"><div><b>Import settings</b><p>Open a settings file from your other computer, on Windows, macOS or Linux.</p></div>
      <Button className="secondary" onClick={() => void choose()}>Import settings</Button></div>
    {list && <div className="setting-row"><div><b>Setup on this computer</b><p>Imported from {list.fromHost || "another computer"}. What is left to install and sign in to.</p></div>
      <div className="remote-actions"><Button className="secondary" onClick={() => { void loadList(); setShowList(true); }}>Open list</Button>
        <Button className="ghost" onClick={() => void move().dismiss().then(() => setList(null))}>Done</Button></div></div>}
    {error && <p className="setting-note error" role="alert">{error}</p>}
    {/* in a portal: the settings groups after this one would otherwise paint over the dialogs */}
    {createPortal(<>
    {exporting && <ExportDialog onClose={() => setExporting(false)} />}
    {opened && <ImportDialog opened={opened} onClose={() => { void move().discard(opened.id); setOpened(null); }} />}
    {showList && <SetupList list={list} onClose={() => setShowList(false)} openProvider={id => { setShowList(false); openProvider(id); }} openTools={() => { setShowList(false); openTools(); }} />}
    </>, document.body)}
  </section>;
}

function ExportDialog({ onClose }: { onClose: () => void }) {
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [done, setDone] = useState<{ file: string; size: number } | null>(null);
  // Projects folder: its git repos are listed in the file (where each sits and where it comes from, no files).
  const [root, setRoot] = useState("");
  const [repos, setRepos] = useState<MoveRepo[] | null>(null);
  useEffect(() => { void move().exportInfo().then(i => setRoot(r => r || i.root)).catch(() => {}); }, []);
  const pickRoot = (r: string) => { setRoot(r); setRepos(null); };
  const problem = pw.length < 4 ? "At least 4 characters." : pw !== pw2 ? "The passwords do not match." : "";
  const behind = (repos || []).filter(r => r.dirty || r.unpushed);
  const run = async () => {
    if (problem) { setError(problem); return; }
    setBusy(true); setError("");
    try {
      let list = repos;
      if (root && !list) {
        list = await move().scan(root); setRepos(list);
        // Changes not on GitHub yet: show them first; the next press exports anyway.
        if (list.some(r => r.dirty || r.unpushed)) return;
      }
      const local: Record<string, string> = {};
      for (const k of LOCAL_KEYS) { const v = localStorage.getItem(k); if (v !== null) local[k] = v; }
      const r = await move().export(pw, local, undefined, root && list ? { root, list } : null);
      if (r) setDone(r);
    } catch (e) { setError(errText(e)); } finally { setBusy(false); }
  };
  if (done) return <Dialog title="Settings exported" size="sm" onClose={onClose} description="Copy the file to the other computer and open Settings > Import settings there." footer={<>
    <Button className="ghost" onClick={() => void window.army.packs.reveal(done.file)}>Show in folder</Button>
    <Button className="primary" onClick={onClose}>Close</Button></>}>
    <code className="remote-link">{done.file}</code>
    <p className="setting-note">You need the password to import it. Without it, saved passwords and keys cannot be opened.</p>
  </Dialog>;
  return <Dialog title="Export settings" size="sm" onClose={onClose} description="Choose a password. It locks the saved passwords, tokens and keys in the file." footer={<>
    <Button className="ghost" onClick={onClose}>Cancel</Button>
    <Button className="primary" disabled={busy || !pw} onClick={() => void run()}>{busy ? (root && !repos ? "Checking projects…" : "Exporting…") : behind.length ? "Export anyway" : "Export"}</Button></>}>
    <label className="field">Password<input type="password" autoFocus autoComplete="new-password" value={pw} onChange={e => setPw(e.target.value)} /></label>
    <label className="field">Password again<input type="password" autoComplete="new-password" value={pw2} onChange={e => setPw2(e.target.value)} onKeyDown={e => { if (e.key === "Enter") void run(); }} /></label>
    <div className="field">Projects folder (optional)
      <div className="server-key"><input readOnly placeholder="No folder" value={root} aria-label="Projects folder" />
        <Button className="secondary" onClick={() => void move().chooseFolder().then(f => { if (f) pickRoot(f); })}>Choose</Button>
        {root && <Button className="ghost" onClick={() => pickRoot("")}>Clear</Button>}</div>
      <span className="field-hint">Git projects in it are listed in the file, so the other computer can clone them. Project files are not copied.</span></div>
    {repos && <p className="setting-note">{repos.length ? `${plural(repos.filter(r => !r.local).length, "project")} to clone${repos.some(r => r.local) ? `, ${repos.filter(r => r.local).length} local only` : ""}.` : "No git projects found in this folder."}</p>}
    {behind.length > 0 && <div className="move-warn" role="alert"><b>These have changes that are not on GitHub yet</b>
      <ul>{behind.map(r => <li key={r.path}><code>{r.path}</code> {[r.dirty && "uncommitted changes", r.local ? "no remote" : r.unpushed && "not pushed"].filter(Boolean).join(", ")}</li>)}</ul>
      <span>Commit and push them first, or export anyway.</span></div>}
    <p className="setting-note">Not in the file: provider sign-ins, custom tools, ComfyUI and Blender paths, open tabs. The setup list on the new computer shows them.</p>
    {error && <p className="setting-note error" role="alert">{error}</p>}
  </Dialog>;
}

function ImportDialog({ opened, onClose }: { opened: MoveOpened; onClose: () => void }) {
  const [pw, setPw] = useState("");
  const [folder, setFolder] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const c = opened.contents;
  const [clone, setClone] = useState(!!c.repos);
  const parts = [c.agents && plural(c.agents, "agent"), c.teams && plural(c.teams, "team"), c.workflows && plural(c.workflows, "workflow"), c.skills && plural(c.skills, "skill"), c.servers && plural(c.servers, "server"), c.vpns && plural(c.vpns, "VPN"), c.connectors && plural(c.connectors, "connector"), c.customAI && plural(c.customAI, "custom AI provider"), c.telegram && "Telegram", c.memory && "boss memory"].filter(Boolean);
  const run = async () => {
    if (!pw) return;
    setBusy(true); setError("");
    try {
      const r = await move().import(opened.id, pw, folder || undefined, clone);
      for (const [k, v] of Object.entries(r.local || {})) { try { localStorage.setItem(k, v); } catch {} }
      sessionStorage.setItem(AFTER, "1");
      window.location.reload();
    } catch (e) { setError(errText(e)); setBusy(false); }
  };
  return <Dialog title="Import settings" size="md" onClose={onClose} description={`From ${opened.fromHost || "another computer"} (${osName(opened.fromOs)}), ${opened.created.slice(0, 10)}.`} footer={<>
    <Button className="ghost" onClick={onClose}>Cancel</Button>
    <Button className="primary" disabled={busy || !pw} onClick={() => void run()}>{busy ? "Importing…" : "Import"}</Button></>}>
    <p>{parts.length ? parts.join(", ") + "." : "General settings."}{c.projects.length > 0 && ` Settings for ${plural(c.projects.length, "project")}.`}</p>
    <label className="field">Password<input type="password" autoFocus autoComplete="off" value={pw} onChange={e => { setPw(e.target.value); setError(""); }} onKeyDown={e => { if (e.key === "Enter") void run(); }} /></label>
    {!!c.repos && <label className="setting-row"><div><b>Clone projects ({c.repos})</b><p>From GitHub into the projects folder, after the import. You choose which ones in the setup list.</p></div>
      <input type="checkbox" aria-label="Clone projects" checked={clone} onChange={e => setClone(e.target.checked)} /></label>}
    {(c.projects.length > 0 || !!c.repos) && <div className="field">Projects folder (optional)
      <div className="server-key"><input readOnly placeholder="For example ~/Kodlar" value={folder} aria-label="Projects folder" />
        <Button className="secondary" onClick={() => void move().chooseFolder().then(f => { if (f) setFolder(f); })}>Choose</Button>
        {folder && <Button className="ghost" onClick={() => setFolder("")}>Clear</Button>}</div>
      <span className="field-hint">Projects with a folder of the same name there get their settings now. The rest wait until you open their folder in Dispatch.</span></div>}
    {!opened.sameOs && <p className="setting-note">Made on {osName(opened.fromOs)}: terminal, microphone and voice shortcut stay as they are on this computer.</p>}
    <p className="setting-note">Items with the same name are replaced. The old file is kept next to it as .bak.</p>
    {error && <p className="setting-note error" role="alert">{error}</p>}
  </Dialog>;
}

// Managed tools Dispatch can install only on Windows and macOS today.
const WINDOWS_ONLY = new Set(["bellyflop", "comfyui", "blender", "voicestudio", "whisper", "rustxng", "ddgs"]);

function SetupList({ list, onClose, openProvider, openTools }: { list: MoveChecklist | null; onClose: () => void; openProvider: (id: string) => void; openTools: () => void }) {
  if (!list) return <Dialog title="Setup on this computer" size="md" onClose={onClose}><p className="empty-line">Checking this computer…</p></Dialog>;
  const missing = list.providers.filter(p => !p.installed);
  const signIn = list.providers.filter(p => p.installed && p.auth !== "signed-in");
  const tools = list.notMoved.tools, custom = list.notMoved.customTools;
  const toAdd = (list.repoTools || []).filter(t => t.status !== "added");
  const waiting = list.pending;
  return <Dialog title="Setup on this computer" size="lg" onClose={onClose} description={`Settings from ${list.fromHost || "another computer"} are in. These need you on this computer.`} footer={<Button className="primary" onClick={onClose}>Close</Button>}>
    <div className="move-list">
      <h3 className="label">Agent CLIs</h3>
      {missing.length === 0 ? <p className="setting-note">Every agent CLI is installed.</p> : missing.map(p => <div className="setting-row" key={p.id}>
        <div><b>{p.name}</b><p>Not installed. <code>{p.install}</code></p></div>
        <div className="remote-actions"><CopyButton text={p.install} /><Button className="primary" onClick={() => openProvider(p.id)}>Install</Button></div></div>)}
      <h3 className="label">Sign in</h3>
      <p className="setting-note">Provider sign-ins are not moved. Sign in once on this computer.</p>
      {signIn.map(p => <div className="setting-row" key={p.id}><div><b>{p.name}</b><p>Not signed in.</p></div><Button className="secondary" onClick={() => openProvider(p.id)}>Sign in</Button></div>)}
      {(tools.length > 0 || custom.length > 0 || toAdd.length > 0) && <h3 className="label">Tools to add again</h3>}
      {tools.map(t => <div className="setting-row" key={t.id}><div><b>{t.name}</b><p>{list.os === "win32" || (list.os === "darwin" && t.id !== "rustxng") || !WINDOWS_ONLY.has(t.id) ? "Set it up again in Tools." : "Not available on this computer yet."}</p></div>
        {(list.os === "win32" || (list.os === "darwin" && t.id !== "rustxng") || !WINDOWS_ONLY.has(t.id)) && <Button className="secondary" onClick={openTools}>Open Tools</Button>}</div>)}
      {custom.map(n => <div className="setting-row" key={n}><div><b>{n}</b><p>Custom tool. Add it again in Tools.</p></div><Button className="secondary" onClick={openTools}>Open Tools</Button></div>)}
      {toAdd.map(t => <div className="setting-row" key={t.id}><div><b>{t.name}</b><p>{t.status === "manual" ? "Runs a program of the old computer. Add it again in Tools." : `Added when ${t.repo} is cloned. Or add it in Tools.`}{t.command && <> Old command: <code>{t.command}</code></>}</p></div><Button className="secondary" onClick={openTools}>Open Tools</Button></div>)}
      {(list.projects.imported.length > 0 || waiting.length > 0) && <h3 className="label">Projects</h3>}
      {list.projects.imported.map(p => <div className="setting-row" key={p.path}><div><b>{p.name}</b><p>Imported to {p.path}</p></div></div>)}
      {waiting.map(n => <div className="setting-row" key={n}><div><b>{n}</b><p>Waiting for its folder. Open a folder named {n} in Dispatch and its settings are applied.</p></div></div>)}
      {list.repos && list.repos.list.length > 0 && <CloneList list={list} />}
      {list.lostSecrets > 0 && <p className="setting-note">{plural(list.lostSecrets, "saved password")} could not be read on the old computer. Enter {list.lostSecrets === 1 ? "it" : "them"} again.</p>}
      <p className="setting-note">Restart Dispatch once so Telegram and open connections pick up the new settings.</p>
    </div>
  </Dialog>;
}

const STATUS: Record<MoveClone["status"], string> = { waiting: "Waiting", cloning: "Cloning…", done: "Done", here: "Already here", exists: "Folder exists, skipped", failed: "Failed" };

/** Setup list > Projects to clone: one row per repo, cloned one by one in the main process. */
function CloneList({ list }: { list: MoveChecklist }) {
  const repos = list.repos!.list;
  const [root, setRoot] = useState(list.repos!.root || "");
  const [rows, setRows] = useState<Record<string, MoveClone>>(list.clones || {});
  const settled = (p: string) => ["done", "here"].includes(rows[p]?.status || "");
  const [picked, setPicked] = useState<Set<string>>(() => new Set(repos.filter(r => !r.local && !["done", "here"].includes(list.clones?.[r.path]?.status || "")).map(r => r.path)));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => window.army.on("move-clone", (row: MoveClone) => {
    setRows(v => ({ ...v, [row.path]: row }));
    if (row.status === "done" || row.status === "here") setPicked(s => { const n = new Set(s); n.delete(row.path); return n; });
  }), []);
  const run = async (paths: string[]) => {
    if (!paths.length) return;
    setBusy(true); setError("");
    try { await move().clone(paths, root || undefined); } catch (e) { setError(errText(e)); } finally { setBusy(false); }
  };
  const text = (r: MoveRepo) => {
    const s = rows[r.path];
    if (r.local) return "Local only: it has no remote. Copy it yourself.";
    if (!s) return r.url;
    if (s.status === "here") return s.at ? `Already at ${s.at}` : "Already here";
    if (s.status === "failed") return s.auth ? "Sign in to GitHub: run gh auth login, then try again." : s.error || "Failed";
    return STATUS[s.status];
  };
  const cloneable = repos.filter(r => !r.local);
  return <>
    <h3 className="label">Projects to clone</h3>
    <div className="setting-row"><div><b>Projects folder</b><p>{root || "Choose where your projects go on this computer."}</p></div>
      <Button className="secondary" disabled={busy} onClick={() => void move().chooseFolder().then(f => { if (f) setRoot(f); })}>Choose</Button></div>
    {cloneable.length > 0 && <div className="move-repos">{repos.map(r => <label className="setting-row" key={r.path}>
      <div><b>{r.path}{r.branch && <small> · {r.branch}</small>}</b><p className={rows[r.path]?.status === "failed" ? "error" : ""}>{text(r)}</p></div>
      <div className="remote-actions">
        {rows[r.path]?.status === "failed" && list.git && <Button className="ghost" disabled={busy || !root} onClick={e => { e.preventDefault(); void run([r.path]); }}>Retry</Button>}
        {!r.local && <input type="checkbox" aria-label={`Clone ${r.path}`} disabled={busy || settled(r.path)} checked={picked.has(r.path)} onChange={e => setPicked(s => { const n = new Set(s); if (e.target.checked) n.add(r.path); else n.delete(r.path); return n; })} />}
      </div></label>)}</div>}
    {!list.git ? <div className="setting-row"><div><b>Install git first</b><p>{list.os === "darwin" ? <>Run <code>xcode-select --install</code> in Terminal, then open this list again.</> : "Install git, then open this list again."}</p></div>
      {list.os === "darwin" && <CopyButton text="xcode-select --install" />}</div>
      : cloneable.length > 0 && <div className="move-actions"><Button className="primary" disabled={busy || !root || picked.size === 0} onClick={() => void run(cloneable.filter(r => picked.has(r.path)).map(r => r.path))}>{busy ? "Cloning…" : `Clone selected (${picked.size})`}</Button>
        <span className="setting-note">Uses your git sign-in on this computer (GitHub CLI, SSH key or credential manager).</span></div>}
    {error && <p className="setting-note error" role="alert">{error}</p>}
  </>;
}
