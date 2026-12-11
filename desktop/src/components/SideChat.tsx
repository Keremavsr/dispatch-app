import React, { useEffect, useRef, useState } from "react";
import { ArrowUpIcon, PlusIcon, StopIcon, XMarkIcon } from "@heroicons/react/16/solid";
import { Markdown } from "./Markdown";
import { ModelPicker } from "./ModelPicker";
import { labels } from "../lib/data";
import "./side-chat.css";

type Msg = { id: string; role: "you" | "ai"; text: string; pending?: boolean; error?: string; provider?: string; model?: string };
type State = { provider: string; model: string; effort: string; session: string; messages: Msg[] };
const army = () => (window as any).army;
const clean = (e: unknown) => String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, "");

/**
 * A quick question next to the work: answers come from a CLI run in a folder of its own with its tools off,
 * so nothing in the project changes and the team never sees it. Slides over the right edge; Cmd/Ctrl+I toggles it.
 */
export function SideChat({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [state, setState] = useState<State | null>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState("");
  const [models, setModels] = useState<Record<string, string[]>>({});
  const [efforts, setEfforts] = useState<Record<string, string[]>>({});
  const [locals, setLocals] = useState<{ id: string; name: string; model: string }[]>([]);
  const list = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const busy = !!state?.messages.some(m => m.pending);

  const load = () => army().side.state().then(setState).catch((e: unknown) => setError(clean(e)));
  useEffect(() => {
    if (!open) return;
    void load();
    army().templates.list().then((r: any) => { setModels(r.models || {}); setEfforts(r.efforts || {}); setLocals(r.localProviders || []); }).catch(() => {});
    requestAnimationFrame(() => input.current?.focus());
  }, [open]);
  useEffect(() => army().on("side-chat", (e: { id: string; delta?: string; done?: boolean; text?: string; error?: string }) => {
    setState(s => s && ({ ...s, messages: s.messages.map(m => m.id !== e.id ? m : e.done ? { ...m, pending: false, text: e.text || m.text, error: e.error || undefined } : { ...m, text: m.text + (e.delta || "") }) }));
  }), []);
  useEffect(() => { const el = list.current; if (el) el.scrollTo({ top: el.scrollHeight, behavior: "smooth" }); }, [state?.messages.length, state?.messages[state.messages.length - 1]?.text]);

  const send = async () => {
    const q = text.trim(); if (!q || busy) return;
    setText(""); setError("");
    try { await army().side.ask(q); await load(); } catch (e) { setError(clean(e)); setText(q); }
  };
  // Custom AIs are one provider per model here ("local" + model), so the picker lists each saved one.
  const value = state ? (state.provider === "local" ? { provider: "local:" + encodeURIComponent(state.model), model: state.model, effort: "" } : { provider: state.provider, model: state.model || (models[state.provider] || [""])[0], effort: state.effort }) : { provider: "claude", model: "", effort: "" };
  const choose = async (v: { provider: string; model: string; effort?: string }) => {
    const local = v.provider.startsWith("local:");
    try { setState(await army().side.choose({ provider: local ? "local" : v.provider, model: v.model, effort: local ? "" : v.effort || "" })); } catch (e) { setError(clean(e)); }
  };

  return (
    <aside className={"side-chat" + (open ? " open" : "")} aria-label="Side chat" aria-hidden={!open} inert={!open}>
      <header className="sc-head">
        <div className="sc-title"><h2>Ask aside</h2><small>Starts with no project context. Reads files only when a question needs it; changes nothing.</small></div>
        <button type="button" className="icon-button" title="New conversation" aria-label="New conversation" disabled={busy} onClick={async () => setState(await army().side.reset())}><PlusIcon /></button>
        <button type="button" className="icon-button" aria-label="Close side chat" onClick={onClose}><XMarkIcon /></button>
      </header>
      <div className="sc-model">
        <ModelPicker label="Side chat model" value={value} onChange={v => void choose(v)} models={models} efforts={efforts}
          providers={[{ id: "claude", name: labels.claude }, { id: "codex", name: labels.codex }, { id: "antigravity", name: labels.antigravity }, ...locals.map((p: any) => ({ id: p.id, name: p.name, group: p.group }))]} />
      </div>
      <div className="sc-list" ref={list}>
        {!state?.messages.length && <div className="sc-empty"><b>Ask anything.</b><p>A command you forgot, what an error means, a word for a commit message. The answer stays here.</p></div>}
        {state?.messages.map(m => m.role === "you"
          ? <div key={m.id} className="sc-msg you"><p>{m.text}</p></div>
          : <div key={m.id} className={"sc-msg ai" + (m.pending ? " pending" : "")}>
              {m.text ? <Markdown text={m.text} /> : m.pending ? <span className="sc-typing" aria-label="Answering"><i /><i /><i /></span> : null}
              {m.error && <p className="sc-error">{m.error}</p>}
            </div>)}
      </div>
      {error && <p className="sc-error sc-bottom-error">{error}</p>}
      <form className="sc-input" onSubmit={e => { e.preventDefault(); void send(); }}>
        <textarea ref={input} rows={1} value={text} placeholder="Ask a quick question…" aria-label="Side chat message"
          onChange={e => { setText(e.target.value); e.target.style.height = "auto"; e.target.style.height = Math.min(e.target.scrollHeight, 160) + "px"; }}
          onKeyDown={e => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); } if (e.key === "Escape") { e.stopPropagation(); onClose(); } }} />
        {busy
          ? <button type="button" className="sc-send" aria-label="Stop" onClick={() => void army().side.stop()}><StopIcon /></button>
          : <button type="submit" className="sc-send" aria-label="Send" disabled={!text.trim()}><ArrowUpIcon /></button>}
      </form>
    </aside>
  );
}
