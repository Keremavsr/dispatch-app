import React, { useEffect, useState } from "react";
import { ChevronDownIcon, MagnifyingGlassIcon, PlusIcon } from "@heroicons/react/16/solid";
import { ModelPicker } from "./ModelPicker";
import { AGENT_TOOLS, AppsAccess } from "./AgentExtras";
import { Button, ProviderIcon, StatusDot } from "./common";
import { Dialog } from "./Dialog";
import { labels } from "../lib/data";

type Template = { file: string; name: string; provider: string; model: string; description: string; body: string; scope?: string; effort?: string; permission?: string; extra?: Record<string, string> };
const SCOPE: Record<string, string> = { project: "Project", global: "Global", claude: "Claude Code", "built-in": "Built-in" };
// "New agent" needs no template: pick a provider and model, start right away.
const QUICK_PROVIDERS = ["claude", "codex", "antigravity", "opencode", "qoder", "copilot"];
const QUICK_FILE = "";
const quickTemplate = (provider: string, model: string): Template => ({ file: QUICK_FILE, name: "agent", provider, model, description: "", body: "" });
// A new agent gets an identity, not only a first job: who it is and how it works stays in its role prompt for every task.
const IDENTITY_HINT = "Who is this agent? e.g. A careful reviewer who reads diffs for bugs, security holes and missing tests, and reports findings ranked by severity.";
const REPORT = "Report back with dispatch send when you finish.";

export function EnlistDialog({ agents, close, enlist, openProviders }: { agents: string[]; close(): void; enlist(name: string, template: Template, task: string): void; openProviders?(): void }) {
  const [health, setHealth] = useState<Record<string, { installed: boolean; auth: string; name: string } | "checking">>({});
  const [items, setItems] = useState<Template[]>([]);
  const [choice, setChoice] = useState<Template>();
  const [name, setName] = useState("");
  const [task, setTask] = useState("");
  const [query, setQuery] = useState("");
  const [models, setModels] = useState<Record<string, string[]>>({});
  const [efforts, setEfforts] = useState<Record<string, string[]>>({});
  const [permissions, setPermissions] = useState<Record<string, string[]>>({});
  const [locals, setLocals] = useState<{ id: string; name: string; group?: string }[]>([]);
  const [identity, setIdentity] = useState("");
  const [more, setMore] = useState(false);
  const quick = choice?.file === QUICK_FILE;
  const setExtra = (extra: Record<string, string>) => setChoice(c => c && ({ ...c, extra }));
  const tools = (choice?.extra?.dispatch_mcp || "").split(",").filter(Boolean);

  function checkHealth(provider: string) {
    setHealth(h => {
      if (h[provider]) return h;
      (window as any).army.providers.check(provider).then((s: any) => setHealth(x => ({ ...x, [provider]: s })));
      return { ...h, [provider]: "checking" };
    });
  }
  function pick(t: Template) {
    setChoice(t); checkHealth(t.provider);
    let i = 1; while (agents.includes(`${t.name}-${i}`)) i++;
    setName(n => (t.file === QUICK_FILE && /^agent-\d+$/.test(n) ? n : `${t.name}-${i}`));
  }
  useEffect(() => {
    (window as any).army.templates.list().then((r: any) => { setItems(r.items); setModels(r.models || {}); setEfforts(r.efforts || {}); setPermissions(r.permissions || {}); setLocals((r.localProviders || []).map((p: any) => ({ id: p.id, name: p.name, group: p.group }))); pick(quickTemplate("claude", (r.models?.claude || [""])[0])); });
  }, []);

  const shown = items.filter(t => (t.name + " " + t.description + " " + t.provider).toLowerCase().includes(query.toLowerCase()));
  const submit = () => {
    if (!choice || !name.trim()) return;
    const body = quick ? `${identity.trim() || "You are a focused specialist."}\n\n${REPORT}` : choice.body;
    enlist(name.trim(), { ...choice, body, ...(quick ? { name: name.trim(), description: identity.trim().split(/(?<=[.!?])\s/)[0] || "" } : {}) }, task);
  };
  const h = choice ? health[choice.provider] : undefined;
  const blocked = !choice || !name.trim() || (typeof h === "object" && !h.installed);
  const pickerProviders = [...QUICK_PROVIDERS.map(p => ({ id: p, name: labels[p] || p })), ...locals];

  return (
    <Dialog title="New agent" onClose={close} size="lg" className="enlist-dialog">
      <div className="enlist-body">
        <div className="enlist-pick">
          <label className="field-search"><MagnifyingGlassIcon aria-hidden="true" /><input aria-label="Filter templates" placeholder="Filter templates" value={query} onChange={e => setQuery(e.target.value)} /></label>
          <div className="enlist-list">
            <Button className={"list-row " + (quick ? "selected" : "")} onClick={() => pick(quickTemplate(choice && quick ? choice.provider : "claude", (models[choice && quick ? choice.provider : "claude"] || [""])[0]))}>
              <span className="row-icon enlist-new-icon" aria-hidden="true"><PlusIcon /></span>
              <span className="row-text"><b>New agent</b><small>Choose a provider and model</small></span>
            </Button>
            {shown.map(t => (
              <Button key={t.file} className={"list-row " + (choice?.file === t.file ? "selected" : "")} onClick={() => pick(t)} title={t.description}>
                <ProviderIcon className="row-icon" provider={t.provider} model={t.model} alt="" />
                <span className="row-text"><b>{t.name}</b><small>{t.description || "No description"}</small></span>
              </Button>
            ))}
            {shown.length === 0 && <p className="empty-line">No templates match.</p>}
          </div>
        </div>
        <div className="enlist-side">
        <div className="enlist-form">
          {choice && quick ? (
            <>
              <label className="field enlist-name">Name<input value={name} onChange={e => setName(e.target.value)} onKeyDown={e => { if (e.key === "Enter") submit(); }} /></label>
                <div className="field enlist-model">Model<ModelPicker value={choice} providers={pickerProviders} models={models} efforts={efforts} permissions={permissions} onChange={v => { setChoice({ ...choice, ...v }); checkHealth(v.provider); }} /></div>
              <label className="field">Identity<textarea className="enlist-identity" value={identity} onChange={e => setIdentity(e.target.value)} placeholder={IDENTITY_HINT} /></label>
            </>
          ) : null}
          {choice ? (
            <>
              {!quick && <div className="enlist-summary">
                <ProviderIcon className="row-icon lg" provider={choice.provider} model={choice.model} alt="" />
                <div><b>{choice.name}</b><small>{labels[choice.provider] || choice.provider} · {choice.model || "default"}{choice.scope ? ` · ${SCOPE[choice.scope] || choice.scope}` : ""}</small></div>
              </div>}
              {!quick && choice.description && <p className="enlist-desc">{choice.description}</p>}
              <div className="enlist-health">
                {!h || h === "checking" ? <StatusDot tone="idle" label={`Checking ${labels[choice.provider] || choice.provider}…`} />
                  : !h.installed ? <><StatusDot tone="error" label={`${h.name} is not installed on this computer.`} />{openProviders && <Button className="secondary" onClick={openProviders}>Install</Button>}</>
                  : h.auth === "signed-out" ? <><StatusDot tone="waiting" label={`${h.name} is not signed in. The agent will stop at the sign-in screen.`} />{openProviders && <Button className="secondary" onClick={openProviders}>Sign in</Button>}</>
                  : h.auth === "unknown" ? <StatusDot tone="idle" label={`${h.name} is installed. If it asks you to sign in, open its Terminal.`} />
                  : <StatusDot tone="working" label={`${h.name} is ready`} />}
              </div>
              {!quick && <label className="field enlist-name">Agent name<input value={name} onChange={e => setName(e.target.value)} onKeyDown={e => { if (e.key === "Enter") submit(); }} /></label>}
              <label className="field">First task <span className="field-hint">optional</span><textarea value={task} onChange={e => setTask(e.target.value)} placeholder="What should this agent start with?" /></label>
              <button type="button" className={"enlist-more" + (more ? " open" : "")} aria-expanded={more} onClick={e => { const el = e.currentTarget, box = el.closest(".enlist-form") as HTMLElement | null; setMore(v => { if (!v && box) window.setTimeout(() => box.scrollTo({ top: el.offsetTop - box.offsetTop - 8, behavior: "smooth" }), 300); return !v; }); }}><span>All settings</span><small>Tools, approvals, connected apps</small><ChevronDownIcon aria-hidden="true" /></button>
              <div className={"enlist-more-body" + (more ? " open" : "")} inert={!more}><div>
                <div className="enlist-more-group"><h3>Tools</h3>
                  <div className="option-list" aria-label="Agent tools">{AGENT_TOOLS.map(tool => <label className="option-row" key={tool.id}><input type="checkbox" checked={tools.includes(tool.id)} onChange={e => { const next = e.target.checked ? [...tools, tool.id] : tools.filter(x => x !== tool.id); const extra = { ...(choice.extra || {}) }; if (next.length) extra.dispatch_mcp = next.join(","); else delete extra.dispatch_mcp; setExtra(extra); }} /><span className="tool-copy"><b>{tool.name}</b><small>{tool.description}</small></span></label>)}</div>
                </div>
                <div className="enlist-more-group"><h3>Approvals</h3>
                  <div className="option-list"><label className="option-row"><input type="checkbox" checked={choice.extra?.dispatch_approve === "auto"} onChange={e => { const extra = { ...(choice.extra || {}) }; if (e.target.checked) extra.dispatch_approve = "auto"; else delete extra.dispatch_approve; setExtra(extra); }} /><span className="tool-copy"><b>Auto-approve commands</b><small>Runs commands and edits files without stopping for a yes/no in its terminal.</small></span></label></div>
                </div>
                <div className="enlist-more-group"><h3>Connected apps</h3><AppsAccess extra={choice.extra} onChange={setExtra} /></div>
              </div></div>
            </>
          ) : <p className="empty-line">Pick a template.</p>}
        </div>
        <div className="enlist-actions">
          <Button className="ghost" onClick={close}>Cancel</Button>
          <Button className="primary" disabled={blocked} onClick={submit}>Enlist</Button>
        </div>
        </div>
      </div>
    </Dialog>
  );
}
