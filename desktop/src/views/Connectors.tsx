import { useEffect, useMemo, useState } from "react";
import { ArrowPathIcon, ArrowTopRightOnSquareIcon, CheckIcon, ChevronDownIcon, MagnifyingGlassIcon, PlusIcon } from "@heroicons/react/16/solid";
import { Button } from "../components/common";
import { Dialog } from "../components/Dialog";
import { ask } from "../components/ask";
import { MCP_ICONS } from "../lib/mcpIcons";
import "../connectors.css";

type Item = { id: string; name: string; group: string; desc: string; url?: string; auth: "oauth" | "none" | "token" | "local"; icon?: string; tokenHelp?: string; tokenUrl?: string; keyEnv?: string; keyLabel?: string };
type Group = { id: string; name: string; desc: string };
type Conn = { id: string; catalog: string; label: string; name: string; url: string; auth: string; icon: string; custom: boolean; status: "connected" | "expired" | "error"; tools: number | null; error: string; addedAt: number };

const army = () => (window as any).army;
const clean = (e: unknown) => String((e as any)?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, "");
const AUTH_NOTE: Record<string, string> = { oauth: "Signs in with your browser", none: "No sign-in", token: "Needs a token", local: "Runs on this computer" };
const needsKey = (x?: Item) => !!x && (x.auth === "token" || !!x.keyEnv);
/** Which app a connection belongs to: extra accounts are stored as <app>__2, <app>__3 … */
const appOf = (c: Conn) => c.catalog || c.id;

/** A brand mark in its own colour, or the initial on a neutral tile when there is no mark. */
function Logo({ id, icon, name }: { id: string; icon?: string; name: string }) {
  const mark = MCP_ICONS[icon || id];
  if (mark && "svg" in mark) return <span className="mcp-logo" aria-hidden="true" dangerouslySetInnerHTML={{ __html: mark.svg }} />;
  if (mark && "src" in mark) return <span className="mcp-logo" aria-hidden="true"><img src={mark.src} width={20} height={20} alt="" /></span>;
  return <span className="mcp-logo" aria-hidden="true">
    {mark ? <svg viewBox="0 0 24 24" style={mark.color ? { color: mark.color } : undefined}><path d={mark.d} fill="currentColor" /></svg> : <b>{name.slice(0, 1).toUpperCase()}</b>}
  </span>;
}

function useConnections() {
  const [state, setState] = useState<{ connections: Conn[]; pending: string[] }>({ connections: [], pending: [] });
  useEffect(() => { const load = () => army().connectors.list().then(setState).catch(() => {}); void load(); return army().on("connectors-changed", load); }, []);
  return state;
}

/** A token or API key; also used for a second account (another) and to replace the key of one (id). */
function TokenDialog({ item, another, id, onClose }: { item: Item; another?: boolean; id?: string; onClose: () => void }) {
  const [token, setToken] = useState("");
  const [label, setLabel] = useState("");
  const what = item.keyEnv ? item.keyLabel || "API key" : "Token";
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const save = async () => { setBusy(true); setError(""); try { await army().connectors.connect({ name: item.name, url: item.url, token, catalog: item.id, another, id, label }); onClose(); } catch (e) { setError(clean(e)); } finally { setBusy(false); } };
  return <Dialog title={another ? `Add another ${item.name} account` : `Connect ${item.name}`} size="sm" onClose={onClose} footer={<>
    <span className="grow" />
    <Button className="ghost" onClick={onClose}>Cancel</Button>
    <Button className="primary" disabled={busy || !token.trim()} onClick={() => void save()}>{busy ? "Checking…" : "Connect"}</Button>
  </>}>
    <div className="server-form">
      {another && <label className="field">Account name<input autoFocus value={label} placeholder="Work, Personal…" onChange={e => setLabel(e.target.value)} /></label>}
      <label className="field">{what}<input autoFocus={!another} type="password" autoComplete="off" value={token} onChange={e => setToken(e.target.value)} onKeyDown={e => { if (e.key === "Enter" && token.trim()) void save(); }} /></label>
      <small className="field-hint">{item.tokenHelp}. {item.keyEnv ? `Dispatch checks it with ${item.name}, stores it encrypted on this computer and gives it only to the ${item.name} server it starts for an agent.` : "It is stored encrypted on this computer and never shown to agents."}</small>
      {item.tokenUrl && <a className="mcp-link" href={item.tokenUrl} target="_blank" rel="noreferrer">{item.keyEnv ? `Open your ${item.name} keys` : "Create a token"}<ArrowTopRightOnSquareIcon aria-hidden="true" /></a>}
      {error && <p className="setting-note error" role="alert">{error}</p>}
    </div>
  </Dialog>;
}

function CustomDialog({ onClose }: { onClose: () => void }) {
  const [v, setV] = useState({ name: "", url: "" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const save = async () => { setBusy(true); setError(""); try { await army().connectors.connect(v); onClose(); } catch (e) { setError(clean(e)); } finally { setBusy(false); } };
  return <Dialog title="Add an MCP server" size="sm" onClose={onClose} footer={<>
    <span className="grow" />
    <Button className="ghost" onClick={() => { if (busy) void army().connectors.cancel("custom"); onClose(); }}>Cancel</Button>
    <Button className="primary" disabled={busy || !v.name.trim() || !v.url.trim()} onClick={() => void save()}>{busy ? "Waiting for the browser…" : "Connect"}</Button>
  </>}>
    <div className="server-form">
      <label className="field">Name<input autoFocus value={v.name} placeholder="My company tools" onChange={e => setV({ ...v, name: e.target.value })} /></label>
      <label className="field">Address<input value={v.url} placeholder="https://example.com/mcp" onChange={e => setV({ ...v, url: e.target.value })} /></label>
      <small className="field-hint">A remote MCP server (Streamable HTTP). If it needs a sign-in, your browser opens.</small>
      {error && <p className="setting-note error" role="alert">{error}</p>}
    </div>
  </Dialog>;
}

/** Plugins page: a catalogue of apps to connect with one click, and the ones already connected. */
export function Connectors() {
  const { connections, pending } = useConnections();
  const [cat, setCat] = useState<{ groups: Group[]; items: Item[] } | null>(null);
  const [tab, setTab] = useState<"browse" | "connected">("browse");
  const [q, setQ] = useState("");
  const [error, setError] = useState<{ id: string; text: string } | null>(null);
  const [tokenFor, setTokenFor] = useState<{ item: Item; another?: boolean; id?: string } | null>(null);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [leaving, setLeaving] = useState<string[]>([]);
  const toggle = (app: string, on?: boolean) => setOpen(s => { const n = new Set(s); (on ?? !n.has(app)) ? n.add(app) : n.delete(app); return n; });
  const [custom, setCustom] = useState(false);
  useEffect(() => { army().connectors.catalog().then(setCat).catch((e: unknown) => setError({ id: "", text: clean(e) })); }, []);
  const byId = useMemo(() => new Map(connections.map(c => [c.id, c])), [connections]);
  // One entry per app, its accounts in the order they were added.
  const apps = useMemo(() => {
    const m = new Map<string, Conn[]>();
    for (const c of [...connections].sort((a, b) => a.addedAt - b.addedAt)) m.set(appOf(c), [...(m.get(appOf(c)) || []), c]);
    return [...m.entries()];
  }, [connections]);
  const waiting = (app: string) => pending.filter(id => id === app || id.startsWith(app + "__"));
  const items = cat?.items || [];
  const query = q.trim().toLowerCase();
  const shown = items.filter(x => !query || `${x.name} ${x.desc}`.toLowerCase().includes(query));

  const add = async (x: Item) => {
    if (needsKey(x)) return setTokenFor({ item: x });
    setError(null);
    try { await army().connectors.connect(x.id); }
    catch (e) { const text = clean(e); if (text !== "cancelled") setError({ id: x.id, text }); }
  };
  const another = async (x: Item) => {
    toggle(x.id, true);
    if (needsKey(x)) return setTokenFor({ item: x, another: true });
    setError(null);
    try { await army().connectors.connect({ catalog: x.id, another: true }); }
    catch (e) { const text = clean(e); if (text !== "cancelled") setError({ id: x.id, text }); }
  };
  const logout = async (c: Conn) => {
    const who = c.label ? `${c.name} (${c.label})` : c.name;
    if (!await ask.confirm(`Log out of ${who}?`, { description: "Dispatch forgets the sign-in. Agents lose these tools the next time they start.", action: "Log out", danger: true })) return;
    setLeaving(l => [...l, c.id]);
    await new Promise(r => setTimeout(r, 170)); // let the row fold away first
    try { await army().connectors.remove(c.id); } finally { setLeaving(l => l.filter(x => x !== c.id)); }
  };
  const rename = (c: Conn, label: string) => { if (label.trim() !== (c.label || "")) void army().connectors.rename(c.id, label); };
  const reconnect = async (c: Conn) => {
    setError(null);
    const item = items.find(x => x.id === appOf(c));
    try { if (needsKey(item)) setTokenFor({ item: item!, id: c.id }); else await army().connectors.connect(item ? { catalog: item.id, id: c.id } : { name: c.name, url: c.url }); }
    catch (e) { const text = clean(e); if (text !== "cancelled") setError({ id: c.id, text }); }
  };

  const action = (x: Item) => {
    const c = byId.get(x.id);
    const count = connections.filter(k => appOf(k) === x.id).length;
    if (waiting(x.id).length) return <span className="mcp-wait">Finish in your browser<Button className="ghost" onClick={() => waiting(x.id).forEach(id => void army().connectors.cancel(id))}>Cancel</Button></span>;
    if (c?.status === "connected") return <span className="mcp-actions">
      <button type="button" className="mcp-state" onClick={() => { toggle(x.id, true); setTab("connected"); }} title="Connected. Manage it under Connected."><CheckIcon aria-hidden="true" />Connected{count > 1 && <em className="mcp-count">{count}</em>}</button>
      {!x.url?.startsWith("http://127.0.0.1") && <button type="button" className="icon-button mcp-more" aria-label={`Add another ${x.name} account`} title="Add another account" onClick={() => void another(x)}><PlusIcon /></button>}
    </span>;
    if (c) return <button type="button" className="mcp-state" onClick={() => void reconnect(c)} title={c.error || "Try the connection again"}>Reconnect</button>;
    return <button type="button" className="icon-button lg" aria-label={`Connect ${x.name}`} title={AUTH_NOTE[x.auth]} onClick={() => void add(x)}><PlusIcon /></button>;
  };

  return <div className="page prov-page mcp-page">
    <div className="view-heading"><h1>Plugins</h1>
      <div className="mem-seg" role="tablist" aria-label="Plugins">
        <button role="tab" aria-selected={tab === "browse"} onClick={() => setTab("browse")}>Browse</button>
        <button role="tab" aria-selected={tab === "connected"} onClick={() => setTab("connected")}>Connected{apps.length > 0 && <span>{apps.length}</span>}</button>
      </div>
      <span className="grow" />
      <Button className="secondary" onClick={() => setCustom(true)}><PlusIcon aria-hidden="true" />Add by address</Button>
    </div>
    <div className="prov-list">
      {tab === "browse" ? <>
        <div className="mcp-top">
          <p className="page-lead">Connect an app once and every agent can use it. Click +, sign in in the browser that opens, done. Claude, Codex, OpenCode and GitHub Copilot agents get the tools when they start.</p>
          <div className="field-search mcp-search"><MagnifyingGlassIcon aria-hidden="true" /><input aria-label="Search apps" placeholder={`Search ${items.length} apps`} value={q} onChange={e => setQ(e.target.value)} /></div>
        </div>
        {error && !error.id && <p className="tpl-error">{error.text}</p>}
        {(cat?.groups || []).map(g => {
          const list = shown.filter(x => x.group === g.id);
          if (!list.length) return null;
          return <section className="mcp-group" key={g.id} aria-label={g.name}>
            <header><h2>{g.name}</h2><p>{g.desc}</p></header>
            <div className="mcp-grid">
              {list.map(x => <div className="mcp-item" key={x.id}>
                <Logo id={x.id} icon={x.icon} name={x.name} />
                <span className="mcp-text"><b>{x.name}</b><small title={error?.id === x.id ? error.text : x.desc}>{error?.id === x.id ? <span className="mcp-error">{error.text}</span> : x.desc}</small></span>
                {action(x)}
              </div>)}
            </div>
          </section>;
        })}
        {cat && shown.length === 0 && <p className="empty-line">Nothing matches "{q}". Add it by address if it has a remote MCP server.</p>}
        <p className="mcp-foot">Gmail, Google Calendar and Google Drive only allow Google's own apps, so they are not listed.</p>
      </> : <>
        {connections.length === 0 ? <div className="mcp-empty"><h2>Nothing connected yet</h2><p>Pick an app under Browse. After you sign in it shows up here, where you can reconnect or log out.</p><Button className="primary" onClick={() => setTab("browse")}>Browse apps</Button></div>
          : <div className="mcp-connected">{apps.map(([app, accts]) => {
            const first = accts[0], item = items.find(x => x.id === app), isOpen = open.has(app);
            const bad = accts.filter(c => c.status !== "connected").length, busy = waiting(app).length > 0;
            const tools = first.tools != null ? `${first.tools} tools` : "";
            const summary = busy ? "Waiting for the browser…"
              : error?.id === app ? <span className="mcp-error">{error.text}</span>
              : accts.length > 1 ? [`${accts.length} accounts`, tools, bad ? `${bad} need${bad === 1 ? "s" : ""} a reconnect` : ""].filter(Boolean).join(" · ")
              : first.status === "connected" ? [tools || "Connected", first.custom ? first.url : "", `added ${new Date(first.addedAt).toLocaleDateString()}`].filter(Boolean).join(" · ")
              : <span className="mcp-error">{first.status === "expired" ? "Sign-in expired. Agents do not get it until you reconnect." : first.error || "Could not reach it"}</span>;
            return <div className={"mcp-app" + (isOpen ? " open" : "")} key={app}>
              <button type="button" className="mcp-row mcp-app-head" aria-expanded={isOpen} onClick={() => toggle(app)}>
                <Logo id={app} icon={first.icon} name={first.name} />
                <span className="mcp-text"><b>{first.name}</b><small>{summary}</small></span>
                {bad > 0 && !isOpen && <span className="mcp-flag">Reconnect</span>}
                <ChevronDownIcon className="mcp-chevron" aria-hidden="true" />
              </button>
              <div className="mcp-fold" inert={!isOpen}><div>
                <ul className="mcp-accounts">
                  {accts.map((c, i) => <li key={c.id} className={leaving.includes(c.id) ? "leaving" : ""}>
                    <input className="mcp-label" aria-label={`Name of ${c.name} account ${i + 1}`} defaultValue={c.label} placeholder={`Account ${i + 1}`} maxLength={40}
                      onBlur={e => rename(c, e.target.value)} onKeyDown={e => { if (e.key === "Enter") (e.target as HTMLInputElement).blur(); }} />
                    <small>{pending.includes(c.id) ? "Waiting for the browser…"
                      : c.status === "connected" ? [c.tools != null ? `${c.tools} tools` : "Connected", `added ${new Date(c.addedAt).toLocaleDateString()}`].join(" · ")
                      : <span className="mcp-error">{c.status === "expired" ? "Sign-in expired" : c.error || "Could not reach it"}</span>}</small>
                    {c.status !== "connected" ? <Button className="secondary" disabled={pending.includes(c.id)} onClick={() => void reconnect(c)}>Reconnect</Button>
                      : <button type="button" className="icon-button" title="Check the connection" aria-label={`Check ${c.label || c.name}`} onClick={() => void army().connectors.check(c.id)}><ArrowPathIcon /></button>}
                    <Button className="ghost" onClick={() => void logout(c)}>Log out</Button>
                  </li>)}
                </ul>
                {item && !first.custom && <div className="mcp-add">
                  {busy ? <span className="mcp-wait">Finish in your browser<Button className="ghost" onClick={() => waiting(app).forEach(id => void army().connectors.cancel(id))}>Cancel</Button></span>
                    : <button type="button" className="mcp-add-btn" onClick={() => void another(item)}><PlusIcon aria-hidden="true" />Add another account</button>}
                  {item.auth === "oauth" && !busy && <small>Your browser opens. Sign in there with the other account; if it picks the current one, sign out of {item.name} in the browser first.</small>}
                </div>}
              </div></div>
            </div>;
          })}</div>}
        {connections.length > 0 && <p className="mcp-foot">Agents that are already running get changes the next time they start. Antigravity, Gemini and Qoder agents do not get Plugins yet.</p>}
      </>}
    </div>
    {tokenFor && <TokenDialog item={tokenFor.item} another={tokenFor.another} id={tokenFor.id} onClose={() => setTokenFor(null)} />}
    {custom && <CustomDialog onClose={() => setCustom(false)} />}
  </div>;
}
