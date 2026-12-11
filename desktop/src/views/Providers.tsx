import React, { useEffect, useState } from "react";
import { ContextBadge } from "../components/ContextBadge";
import { MAC } from "../lib/platform";
import { PlusIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { Button, Console, StatusDot, type Tone } from "../components/common";
import { Dialog } from "../components/Dialog";
import { ask } from "../components/ask";
import { UsageDetails } from "../components/Usage";
import { useUsage } from "../lib/usage";
import type { Account } from "../lib/types";
import { CustomAIForm, customIcon, type CustomItem } from "./CustomAI";
import "./providers.css";

const SUPPORTS_USAGE = ["claude", "codex", "antigravity"];
const MULTI_ACCOUNT_PROVIDERS = ["claude", "codex"];

type Status = { id: string; name: string; installed: boolean; version?: string; path?: string; auth: string; detail?: string; models?: string[]; canLogout?: boolean; canRepair?: boolean; update?: string; latest?: string };
const api = () => (window as any).army.providers;
const CHIP: Record<string, [string, Tone]> = {
  "signed-in": ["Ready", "working"], "signed-out": ["Signed out", "waiting"], error: ["Error", "error"], unknown: ["Installed", "idle"], "n/a": ["Not installed", "idle"],
};
const VERB: Record<string, string> = { update: "Updating", install: "Installing", uninstall: "Uninstalling", login: "Signing in to", logout: "Signing out of" };

export function Providers({ focus = "" }: { focus?: string }) {
  const [rows, setRows] = useState<Status[]>([]);
  const { usage, loading: usageLoading, refresh: refreshUsage, now } = useUsage();
  const [sel, setSel] = useState(focus);
  useEffect(() => { if (!focus) return; setSel(focus); setTimeout(() => document.querySelector(`[data-prov="${focus}"]`)?.scrollIntoView({ block: "nearest" }), 120); }, [focus]);
  // Nothing chosen yet: the first installed provider opens.
  useEffect(() => { if (!sel && rows.length) setSel((rows.find(r => r.installed) || rows[0]).id); }, [rows, sel]);
  const [localFormOpen, setLocalFormOpen] = useState(false);
  const [localItems, setLocalItems] = useState<CustomItem[]>([]);
  const [deletingLocal, setDeletingLocal] = useState<string | null>(null);
  const [editing, setEditing] = useState<CustomItem | null>(null);
  const [formKey, setFormKey] = useState(0);
  const [savedNotice, setSavedNotice] = useState("");
  const localApi = (window as any).army.localAI;
  useEffect(() => { localApi?.list?.().then(setLocalItems).catch(() => {}); }, []);
  const removeLocal = async () => { if (!deletingLocal) return; try { setLocalItems(await localApi.remove(deletingLocal)); } catch {} setDeletingLocal(null); };
  const openForm = (item: CustomItem | null) => { setEditing(item); setFormKey(k => k + 1); setSavedNotice(""); setLocalFormOpen(true); document.querySelector(".prov-list")?.scrollTo({ top: 0, behavior: "smooth" }); };
  const groups = localItems.reduce<Record<string, CustomItem[]>>((all, item) => { const k = item.name + "\u0000" + item.baseURL; (all[k] ||= []).push(item); return all; }, {});
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [task, setTask] = useState<{ id: string; kind: string; name: string; done?: boolean; code?: number } | null>(null);
  const [accounts, setAccounts] = useState<Record<string, Account[]>>({});
  const [accountModal, setAccountModal] = useState<string | null>(null);
  const [newAccountLabel, setNewAccountLabel] = useState("");
  const [addingAccount, setAddingAccount] = useState(false);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [accountError, setAccountError] = useState("");
  const [actionError, setActionError] = useState("");

  const loadAccounts = async (provider?: string) => {
    const accApi = window.army.accounts;
    if (!accApi) return;
    try {
      const list = await accApi.list(provider);
      if (provider) {
        setAccounts(prev => ({ ...prev, [provider]: list }));
      } else {
        const grouped: Record<string, Account[]> = {};
        for (const a of list) (grouped[a.provider] ||= []).push(a);
        setAccounts(grouped);
      }
    } catch {}
  };

  const check = async (id: string) => {
    setBusy(b => ({ ...b, [id]: true }));
    const s: Status = await api().check(id);
    setRows(r => r.map(x => (x.id === id ? s : x)));
    if (s.installed) api().updateInfo(id, s.version).then((u: any) => setRows(r => r.map(x => (x.id === id ? { ...x, ...u } : x))));
    setBusy(b => ({ ...b, [id]: false }));
  };
  useEffect(() => {
    api().list().then((list: { id: string; name: string }[]) => {
      setRows(list.map(p => ({ ...p, installed: false, auth: "checking" })));
      list.forEach(p => check(p.id));
    });
    void loadAccounts();
    const offDone = (window as any).army.on("provider:done", (e: any) => {
      setTask(t => (t && t.name === e.name ? { ...t, done: true, code: e.exitCode } : t));
      if (e.exitCode === 0 && e.kind === "login") api().models(e.id).then(() => check(e.id));
      else check(e.id);
    });
    const offAcc = (window as any).army.on("accounts-changed", (provider?: string) => {
      void loadAccounts(typeof provider === "string" ? provider : undefined);
    });
    return () => { offDone(); offAcc(); };
  }, []);

  const act = async (id: string, kind: string) => {
    setActionError("");
    if (kind === "repair" && !(await ask.confirm("Reset OpenCode data?", { description: "Back up and reset OpenCode's data directory? This includes local sessions and credentials; you may need to sign in again. Close OpenCode first.", action: "Reset", danger: true }))) return;
    if (kind === "uninstall" && !(await ask.confirm("Uninstall this CLI?", { action: "Uninstall", danger: true }))) return;
    try {
      if (task && !task.done) await api().close(task.name);
      const name = await api().action(id, kind);
      setTask({ id, kind, name });
    } catch (e) {
      setActionError(String((e as Error)?.message || e).replace(/^.*?Error invoking remote method '[^']+': (?:Error: )?/, ""));
    }
  };
  const refreshModels = async (id: string) => {
    setBusy(b => ({ ...b, [id]: true }));
    const models = await api().models(id);
    setRows(r => r.map(x => (x.id === id ? { ...x, models } : x)));
    setBusy(b => ({ ...b, [id]: false }));
  };
  const closeTask = async () => { if (task) await api().close(task.name); setTask(null); };
  const taskRow = task && rows.find(r => r.id === task.id);
  const modalRow = accountModal ? rows.find(r => r.id === accountModal) : null;
  const modalAccounts = accountModal ? (accounts[accountModal] || []) : [];

  const openAccountModal = (provider: string) => {
    setAccountModal(provider);
    setNewAccountLabel("");
    setRenamingId(null);
    setRenameValue("");
    setAccountError("");
    void loadAccounts(provider);
  };

  const activateAccount = async (provider: string, id: string) => {
    const accApi = window.army.accounts;
    if (!accApi) return;
    try {
      const list = await accApi.activate(provider, id);
      setAccounts(prev => ({ ...prev, [provider]: list }));
      setAccountError("");
      void check(provider);
    } catch (e) { setAccountError(String((e as Error)?.message || e).replace(/^.*?Error invoking remote method '[^']+': (?:Error: )?/, "")); }
  };

  const addAccount = async () => {
    if (!accountModal || !window.army.accounts) return;
    setAddingAccount(true);
    setAccountError("");
    try {
      if (task && !task.done) await api().close(task.name);
      const res = await window.army.accounts.add(accountModal, newAccountLabel.trim());
      setAccounts(prev => ({ ...prev, [accountModal]: res.list }));
      setNewAccountLabel("");
      setAccountModal(null);
      setTask({ id: accountModal, kind: "login", name: res.terminal });
    } catch (e) {
      setAccountError(String(e));
    } finally {
      setAddingAccount(false);
    }
  };

  const saveRename = async (provider: string, id: string) => {
    if (!window.army.accounts) return;
    try {
      const list = await window.army.accounts.rename(provider, id, renameValue);
      setAccounts(prev => ({ ...prev, [provider]: list }));
      setRenamingId(null);
      setAccountError("");
    } catch (e) { setAccountError(String(e)); }
  };

  const removeAccount = async (provider: string, id: string) => {
    if (!window.army.accounts) return;
    try {
      const list = await window.army.accounts.remove(provider, id);
      setAccounts(prev => ({ ...prev, [provider]: list }));
      setAccountError("");
      void check(provider);
    } catch (e) { setAccountError(String(e)); }
  };

  return (
    <div className={"page prov-page" + (task ? " with-task" : "")}>
      {deletingLocal && <Dialog title="Remove this provider?" onClose={() => setDeletingLocal(null)} description={`${deletingLocal} will be removed from Dispatch.`} footer={<><Button className="ghost" autoFocus onClick={() => setDeletingLocal(null)}>Cancel</Button><Button className="danger" onClick={() => void removeLocal()}>Remove</Button></>} />}
      {accountModal && (
        <Dialog
          title={`${modalRow?.name || accountModal} accounts`}
          size="md"
          onClose={() => setAccountModal(null)}
          description="Click an account to make it active for new agents and usage meters."
          footer={<>
            <input
              aria-label="New account label"
              placeholder="Account label (e.g. Work)"
              value={newAccountLabel}
              disabled={modalAccounts.length >= 10 || addingAccount}
              onChange={e => setNewAccountLabel(e.target.value)}
              onKeyDown={e => { if (e.key === "Enter" && modalAccounts.length < 10 && !addingAccount) void addAccount(); }}
              style={{ flex: 1, minWidth: 0 }}
            />
            <Button className="primary" disabled={modalAccounts.length >= 10 || addingAccount} onClick={() => void addAccount()}>
              {addingAccount ? "Opening…" : "+ Add account"}
            </Button>
          </>}
        >
          <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: 340, overflowY: "auto" }}>
            {modalAccounts.map(acc => (
              <div
                key={acc.id}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  padding: "7px 10px",
                  borderRadius: 8,
                  border: acc.active ? "1px solid var(--accent)" : "1px solid var(--line)",
                  background: acc.active ? "var(--surface-2)" : "transparent",
                }}
              >
                {renamingId === acc.id ? (
                  <div style={{ display: "flex", alignItems: "center", gap: 6, flex: 1 }}>
                    <input
                      autoFocus
                      aria-label="Rename account"
                      value={renameValue}
                      onChange={e => setRenameValue(e.target.value)}
                      onKeyDown={e => {
                        if (e.key === "Enter") void saveRename(accountModal, acc.id);
                        if (e.key === "Escape") setRenamingId(null);
                      }}
                      style={{ flex: 1, minWidth: 0 }}
                    />
                    <Button className="primary" onClick={() => void saveRename(accountModal, acc.id)}>Save</Button>
                    <Button className="ghost" onClick={() => setRenamingId(null)}>Cancel</Button>
                  </div>
                ) : (
                  <>
                    <button
                      type="button"
                      onClick={() => void activateAccount(accountModal, acc.id)}
                      style={{
                        flex: 1,
                        minWidth: 0,
                        textAlign: "left",
                        background: "none",
                        border: "none",
                        padding: 0,
                        color: "inherit",
                        cursor: "pointer",
                        display: "flex",
                        flexDirection: "column",
                        gap: 2,
                      }}
                    >
                      <span style={{ display: "flex", alignItems: "center", gap: 6 }}>
                        <b>{acc.label}</b>
                        {acc.active && <span className="tag">Active</span>}
                      </span>
                      {(acc.email || acc.plan) && (
                        <small style={{ color: "var(--muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {[acc.email, acc.plan].filter(Boolean).join(" · ")}
                        </small>
                      )}
                    </button>
                    <Button className="ghost" onClick={() => { setRenamingId(acc.id); setRenameValue(acc.label); }}>Rename</Button>
                    {acc.id !== "default" && (
                      <Button className="danger-ghost" onClick={() => void removeAccount(accountModal, acc.id)}>Remove</Button>
                    )}
                  </>
                )}
              </div>
            ))}
            {modalAccounts.length >= 10 && <small style={{ color: "var(--muted)" }}>Maximum of 10 accounts reached.</small>}
            {accountError && <small role="alert" style={{ color: "var(--danger, #e5534b)" }}>{accountError}</small>}
          </div>
        </Dialog>
      )}
      <div className="view-heading"><h1>Providers</h1><span className="grow" /><button className="button secondary local-add-toggle" type="button" aria-label={localFormOpen ? "Close custom AI form" : "Add custom AI"} aria-expanded={localFormOpen} onClick={() => localFormOpen ? setLocalFormOpen(false) : openForm(null)}>{localFormOpen ? <XMarkIcon aria-hidden="true" /> : <PlusIcon aria-hidden="true" />}<span>{localFormOpen ? "Close" : "Custom AI"}</span></button></div>
      <div className="prov-list">
        <div className={"local-form-collapse " + (localFormOpen ? "open" : "")} aria-hidden={!localFormOpen} inert={!localFormOpen}><div className="local-form-inner">
        <CustomAIForm key={formKey} edit={editing} onSaved={(items, count) => { setLocalItems(items); setSavedNotice(count > 1 ? `${count} models saved. Each one is now a provider you can give to the boss or any agent.` : "Saved. Pick it as the provider for the boss or any agent."); setEditing(null); setFormKey(k => k + 1); setLocalFormOpen(false); }} />
        </div></div>

        {/* Rack on the left (one pass card per provider), the chosen one opens in the focus panel on the right. */}
        <div className="prov-split">
        <div className="prov-rack" role="tablist" aria-label="Providers">
          {rows.map((p, i) => {
            const [label, tone]: [string, Tone] = p.auth === "checking" || busy[p.id] ? ["Checking…", "idle"] as [string, Tone] : CHIP[p.auth] || ["Unknown", "idle"] as [string, Tone];
            const u = usage[p.id]; const w = u?.windows?.length ? u.windows.reduce((a, b) => (b.usedPercent > a.usedPercent ? b : a)) : null;
            return <button type="button" role="tab" aria-selected={sel === p.id} key={p.id} data-prov={p.id} className={"prov-card" + (sel === p.id ? " on" : "") + (p.installed ? "" : " off")} style={{ animationDelay: `${i * 45}ms` }} onClick={() => setSel(p.id)}>
              <img className="prov-icon" src={`./providers/${p.id}.svg`} alt="" />
              <span className="prov-card-text"><b>{p.name}</b><StatusDot tone={tone} label={label} /></span>
              {w && <span className="prov-card-leds" aria-label={`${Math.round(w.usedPercent)}% used`}>{Array.from({ length: 10 }, (_, k) => <i key={k} className={k < Math.round(w.usedPercent / 10) ? "on" : ""} />)}</span>}
            </button>;
          })}
        </div>
        {(() => {
          const p = rows.find(r => r.id === sel) || rows[0]; if (!p) return null;
          const [label, tone]: [string, Tone] = p.auth === "checking" || busy[p.id] ? ["Checking…", "idle"] as [string, Tone] : CHIP[p.auth] || ["Unknown", "idle"] as [string, Tone];
          const u = usage[p.id]; const w = u?.windows?.length ? u.windows.reduce((a, b) => (b.usedPercent > a.usedPercent ? b : a)) : null;
          return <section className="prov-focus" key={p.id} data-prov-focus={p.id} aria-label={p.name}>
            <header className="prov-focus-head">
              <img className="prov-focus-icon" src={`./providers/${p.id}.svg`} alt="" />
              <div><h2>{p.name}</h2>
                <p><StatusDot tone={tone} label={label} /><span>{p.installed ? [p.version && `v${p.version}`, p.detail].filter(Boolean).join(" · ") || "Installed" : "Not found on this computer"}</span>
                  {p.update === "current" && <span className="prov-upd"> · Up to date</span>}
                  {p.update === "available" && <span className="prov-upd new"> · Update available v{p.latest}</span>}</p></div>
              {w && <div className="prov-flap" aria-label={`${Math.round(w.usedPercent)}% used, ${w.label}`}>
                <span className="prov-flap-digits">{String(Math.round(w.usedPercent)).padStart(2, "0").split("").map((d, k) => <span key={k} className="flap" style={{ animationDelay: `${120 + k * 90}ms` }}><span>{d}</span></span>)}<span className="flap pct"><span>%</span></span></span>
                <small>used · {w.label}</small>
              </div>}
            </header>
            <div className="prov-actions">
              {!p.installed && p.auth !== "checking" && <Button className="primary" onClick={() => act(p.id, "install")}>Install</Button>}
              {p.installed && p.auth === "signed-out" && <Button className="primary" onClick={() => act(p.id, "login")}>Sign in</Button>}
              {p.installed && p.auth === "unknown" && <Button className="secondary" onClick={() => act(p.id, "login")}>Open to sign in</Button>}
              {p.canRepair && <Button className="primary" onClick={() => act(p.id, "repair")}>Repair</Button>}
              {p.update === "available" && <Button className="primary" onClick={() => act(p.id, "update")}>Update</Button>}
              {p.update === "manual" && <Button className="ghost" onClick={() => act(p.id, "update")}>Check for updates</Button>}
              {p.installed && <Button className="secondary" onClick={() => refreshModels(p.id)} disabled={busy[p.id]}>Refresh models</Button>}
              {p.installed && MULTI_ACCOUNT_PROVIDERS.includes(p.id) && <Button className="secondary" onClick={() => openAccountModal(p.id)}>Switch account · {(accounts[p.id]?.find(a => a.active)?.label) || "Default"}</Button>}
              <span className="grow" />
              {p.installed && p.auth === "signed-in" && p.canLogout && <Button className="ghost" onClick={() => act(p.id, "logout")}>Sign out</Button>}
              {p.installed && <Button className="danger-ghost" title="Uninstall" onClick={() => act(p.id, "uninstall")}>Uninstall</Button>}
            </div>
            {actionError && <p className="setting-note error" role="alert">{actionError}</p>}
            {p.installed && SUPPORTS_USAGE.includes(p.id) && <div className="prov-block"><h3>Usage</h3><UsageDetails u={usage[p.id]} now={now} loading={usageLoading[p.id]} refresh={() => void refreshUsage(p.id)} manual={p.id === "antigravity"} /></div>}
            {p.installed && p.models && p.models.length > 0 && <div className="prov-block"><h3>Models <small>{p.models.length}</small></h3><div className="prov-models">{p.models.map((m, k) => <span key={m} style={{ animationDelay: `${180 + k * 25}ms` }}>{m}</span>)}</div></div>}
            {!p.installed && <p className="prov-empty">{p.name} is not on this computer yet. Install it here; Dispatch finds it on the PATH afterwards.</p>}
          </section>;
        })()}
        </div>
        {savedNotice && <div className="local-save-notice" role="status"><span><strong>Saved for every workspace</strong><small>{savedNotice}</small></span><button type="button" className="icon-button" aria-label="Dismiss notification" onClick={() => setSavedNotice("")}><XMarkIcon /></button></div>}
        {Object.values(groups).map(list => <div className="prov-row local-saved-row cai-saved" key={list[0].name + list[0].baseURL}><img className="prov-icon" src={customIcon(list[0].icon)} alt="" /><div className="prov-main"><div className="prov-title"><b>{list[0].name || list[0].model}</b><span className="tag">{/^http:/.test(list[0].baseURL) ? "Local" : "Remote"}</span>{list[0].hasKey && <span className="tag">Key</span>}{list[0].api === "responses" && <span className="tag">Responses</span>}</div><small>{list[0].baseURL}</small><div className="cai-saved-models">{list.map(item => <span key={item.model} className="cai-chip"><button type="button" title="Edit" onClick={() => openForm(item)}>{item.model}<ContextBadge provider={"local:" + encodeURIComponent(item.model)} model={item.model} /></button><button type="button" className="cai-chip-x" aria-label={`Remove ${item.model}`} onClick={() => setDeletingLocal(item.model)}><XMarkIcon aria-hidden="true" /></button></span>)}<button type="button" className="cai-chip add" onClick={() => openForm({ ...list[0], model: "" })}><PlusIcon aria-hidden="true" />Model</button></div></div></div>)}

      </div>
      {task && (
        <div className="prov-task">
          <div className="prov-task-head">
            <span>{task.done ? (task.code === 0 ? "Finished" : `Exited with code ${task.code}`) : `${VERB[task.kind] || "Running"} ${taskRow?.name || task.id}…`}</span>
            <small>Follow the prompts below. Click the terminal and press {MAC ? "⌘V" : "Ctrl+Shift+V"} to paste. Browser sign-in opens your default browser when supported.</small>
            <Button className="ghost" onClick={closeTask}>{task.done ? "Close" : "Cancel"}</Button>
          </div>
          <Console key={task.name} name={task.name} />
        </div>
      )}
    </div>
  );
}
