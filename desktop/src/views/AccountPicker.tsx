import React, { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowPathIcon, CheckIcon, ChevronUpDownIcon, PencilIcon, PlusIcon, TrashIcon } from "@heroicons/react/16/solid";
import type { Account } from "../lib/types";

/** The account a provider runs on, under its name in Providers. One click opens the app's dropdown (no dialog): pick an
 * account and every running agent of that provider moves to it and resumes its conversation. CLIs that keep one login
 * per computer (Antigravity, OpenCode, Gemini CLI, Copilot) get "Use another account": sign out and in again. */
type Props = {
  provider: string;
  name: string;
  multi: boolean;
  accounts: Account[];
  current: string; // what the CLI reports (email) for single-login providers
  onActivate: (id: string) => Promise<string | void>;
  onAdd: (label: string) => Promise<string | void>;
  onRename: (id: string, label: string) => Promise<string | void>;
  onRemove: (id: string) => Promise<string | void>;
  onSwitchLogin: () => void;
};

export function AccountPicker(p: Props) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<React.CSSProperties>({});
  const [pending, setPending] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [label, setLabel] = useState("");
  const [renaming, setRenaming] = useState<string | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);
  const [error, setError] = useState("");
  const btn = useRef<HTMLButtonElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const active = p.accounts.find(a => a.active) || p.accounts[0];
  const shown = p.multi ? (active ? active.email || active.label : "Default") : p.current || "Signed in";

  const close = () => { setOpen(false); setAdding(false); setRenaming(null); setConfirmRemove(null); setError(""); };
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => { const t = e.target as Node; if (!box.current?.contains(t) && !btn.current?.contains(t)) close(); };
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") close(); };
    document.addEventListener("mousedown", away); document.addEventListener("keydown", key);
    return () => { document.removeEventListener("mousedown", away); document.removeEventListener("keydown", key); };
  }, [open]);
  useEffect(() => { if (!done) return; const t = setTimeout(() => setDone(null), 2600); return () => clearTimeout(t); }, [done]);

  const toggle = () => {
    if (open) return close();
    const r = btn.current!.getBoundingClientRect();
    setPos({ position: "fixed", top: r.bottom + 6, left: r.left, minWidth: Math.max(280, r.width) });
    setOpen(true);
  };
  const run = async (fn: () => Promise<string | void>) => { setError(""); const err = await fn(); if (err) setError(err); return !err; };
  const pick = async (a: Account) => {
    if (a.active || pending) return;
    setPending(a.id);
    const ok = await run(() => p.onActivate(a.id));
    setPending(null);
    if (ok) { setDone(a.id); setTimeout(close, 700); }
  };
  const add = async () => { if (await run(() => p.onAdd(label.trim()))) { setLabel(""); setAdding(false); close(); } };
  const rename = async (id: string) => { if (await run(() => p.onRename(id, renameValue))) setRenaming(null); };
  const remove = async (id: string) => { if (await run(() => p.onRemove(id))) setConfirmRemove(null); };

  return <>
    <button ref={btn} type="button" className={"acct-trigger" + (open ? " open" : "")} aria-haspopup="menu" aria-expanded={open} onClick={toggle} title={`${p.name} account`}>
      <span className="acct-trigger-text">{shown}</span>
      {p.multi && p.accounts.length > 1 && active && active.email && <span className="acct-trigger-label">{active.label}</span>}
      <ChevronUpDownIcon aria-hidden="true" />
    </button>
    {open && createPortal(<div ref={box} className="popover acct-menu" role="menu" style={pos}>
      {p.multi ? <>
        {p.accounts.map(a => renaming === a.id
          ? <form key={a.id} className="acct-edit" onSubmit={e => { e.preventDefault(); void rename(a.id); }}>
              <input autoFocus aria-label="Account name" value={renameValue} maxLength={40} onChange={e => setRenameValue(e.target.value)} onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); setRenaming(null); } }} />
              <button type="submit" className="button primary">Save</button>
            </form>
          : confirmRemove === a.id
            ? <div key={a.id} className="acct-confirm" role="alert">
                <span>Remove {a.label}?</span>
                <button type="button" className="button ghost" onClick={() => setConfirmRemove(null)}>Keep</button>
                <button type="button" className="button danger" onClick={() => void remove(a.id)}>Remove</button>
              </div>
            : <div key={a.id} className={"acct-row" + (a.active ? " on" : "") + (pending === a.id ? " pending" : "") + (done === a.id ? " done" : "")}>
                <button type="button" role="menuitemradio" aria-checked={a.active} className="acct-pick" disabled={!!pending} onClick={() => void pick(a)}>
                  <span className="acct-mark" aria-hidden="true">{pending === a.id ? <ArrowPathIcon className="spin" /> : a.active || done === a.id ? <CheckIcon /> : null}</span>
                  <span className="acct-text"><b>{a.label}</b><small>{pending === a.id ? "Switching, agents follow…" : done === a.id ? "Active. Running agents moved here" : [a.email, a.plan].filter(Boolean).join(" · ") || "Not signed in yet"}</small></span>
                </button>
                <span className="acct-tools">
                  <button type="button" className="icon-button" aria-label={`Rename ${a.label}`} title="Rename" onClick={() => { setRenaming(a.id); setRenameValue(a.label); }}><PencilIcon /></button>
                  {a.id !== "default" && <button type="button" className="icon-button" aria-label={`Remove ${a.label}`} title="Remove" onClick={() => setConfirmRemove(a.id)}><TrashIcon /></button>}
                </span>
              </div>)}
        <div className="menu-sep" />
        {adding
          ? <form className="acct-edit" onSubmit={e => { e.preventDefault(); void add(); }}>
              <input autoFocus aria-label="New account name" placeholder="Name, e.g. Work" value={label} maxLength={40} onChange={e => setLabel(e.target.value)} onKeyDown={e => { if (e.key === "Escape") { e.stopPropagation(); setAdding(false); } }} />
              <button type="submit" className="button primary">Sign in</button>
            </form>
          : <button type="button" className="button menu-item" role="menuitem" disabled={p.accounts.length >= 10} onClick={() => setAdding(true)}><PlusIcon aria-hidden="true" />Add account</button>}
      </> : <>
        <div className="acct-row on"><span className="acct-pick static"><span className="acct-mark" aria-hidden="true"><CheckIcon /></span><span className="acct-text"><b>{p.current || "Signed in"}</b><small>{p.name} keeps one sign-in on this computer</small></span></span></div>
        <div className="menu-sep" />
        <button type="button" className="button menu-item" role="menuitem" onClick={() => { close(); p.onSwitchLogin(); }}><ArrowPathIcon aria-hidden="true" />Use another account</button>
      </>}
      {error && <p className="acct-error" role="alert">{error}</p>}
    </div>, document.body)}
  </>;
}
