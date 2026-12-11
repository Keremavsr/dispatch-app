import React, { useEffect, useMemo, useRef, useState } from "react";
import { ContextBadge } from "../components/ContextBadge";
import localIcons from "../../electron/local-icons.json";
import { CheckIcon, ChevronDownIcon, FolderIcon, MagnifyingGlassIcon } from "@heroicons/react/16/solid";
import { Button } from "../components/common";

export type CustomItem = { baseURL: string; model: string; icon: string; name: string; api?: "chat" | "responses"; hasKey?: boolean; context?: number };
type Draft = { baseURL: string; name: string; icon: string; api: "chat" | "responses"; apiKey: string; hasKey?: boolean; clearKey?: boolean };

const PAGE = 24;
const api = () => (window as any).army.localAI;
export const customIcon = (icon?: string) => icon?.startsWith("data:image/png;") ? icon : localIcons.find(i => i.id === icon)?.src || "./providers/local.svg";

/**
 * Add or edit a custom AI: where it is and how to reach it, then which of its models to use.
 * A multi-model key (OpenRouter, EVREN...) lists its models; every checked one becomes a provider of its own.
 */
export function CustomAIForm({ edit, onSaved }: { edit: CustomItem | null; onSaved: (items: CustomItem[], count: number) => void }) {
  const [d, setD] = useState<Draft>(() => edit ? { baseURL: edit.baseURL, name: edit.name, icon: edit.icon, api: edit.api || "chat", apiKey: "", hasKey: edit.hasKey } : { baseURL: "", name: "", icon: "default", api: "chat", apiKey: "" });
  const [models, setModels] = useState<string[] | null>(null);
  const [contexts, setContexts] = useState<Record<string, number>>({});
  const [other, setOther] = useState<string[]>([]);
  const [picked, setPicked] = useState<string[]>(edit?.model ? [edit.model] : []);
  const [query, setQuery] = useState("");
  const [shown, setShown] = useState(PAGE);
  const [manual, setManual] = useState(edit?.model || "");
  // Context window in tokens; empty = what the server lists for each model (1M for a hosted one that lists none).
  const [context, setContext] = useState(edit?.context ? String(edit.context) : "");
  const [typing, setTyping] = useState(false);
  const [busy, setBusy] = useState<"" | "connect" | "save">("");
  const [status, setStatus] = useState<{ text: string; tone: "ok" | "bad" } | null>(null);
  const [iconPicker, setIconPicker] = useState(false);
  const [iconSearch, setIconSearch] = useState("");
  const pickerRef = useRef<HTMLDivElement>(null);
  const set = (patch: Partial<Draft>) => { setD(v => ({ ...v, ...patch })); setStatus(null); };

  useEffect(() => {
    if (!iconPicker) return;
    const dismiss = (event: MouseEvent) => { if (!pickerRef.current?.contains(event.target as Node)) setIconPicker(false); };
    const escape = (event: KeyboardEvent) => { if (event.key === "Escape") setIconPicker(false); };
    document.addEventListener("mousedown", dismiss); document.addEventListener("keydown", escape);
    return () => { document.removeEventListener("mousedown", dismiss); document.removeEventListener("keydown", escape); };
  }, [iconPicker]);

  // Editing a saved one: its list is fetched right away, with its model already ticked.
  useEffect(() => { if (edit) void connect(); }, []);
  const remote = /^https:/i.test(d.baseURL.trim());
  const chooseIcon = async () => {
    try { const icon = await api().chooseIcon(); if (icon) { set({ icon }); setIconPicker(false); } } catch (e) { setStatus({ text: String(e), tone: "bad" }); }
  };
  const connect = async () => {
    setBusy("connect"); setStatus(null);
    try {
      const r = await api().check({ ...d, model: picked[0] || manual || "" });
      if (!r.ok) { setModels(null); setStatus({ text: r.error || "Could not connect.", tone: "bad" }); return; }
      setModels(r.models); setOther(r.other || []); setContexts(r.contexts || {});
      // A remote multi-model key (OpenRouter, EVREN...): every chat model comes in checked; untick what you do not want.
      // A server on this computer keeps the old way: you pick the one you run.
      if (!edit && !/^https?:\/\/(localhost|127\.|0\.0\.0\.0|\[::1\]|192\.168\.|10\.)/i.test(d.baseURL.trim())) setPicked(r.models.filter((m: string) => !(r.other || []).includes(m))); setShown(PAGE); setTyping(!r.models.length);
      setStatus({ text: r.models.length ? `Connected · ${r.models.length - (r.other || []).length} chat models` : "Connected, but the server lists no models. Type the model ID.", tone: "ok" });
    } catch (e) { setStatus({ text: String(e), tone: "bad" }); } finally { setBusy(""); }
  };
  const save = async () => {
    const list = typing ? [manual.trim()].filter(Boolean) : picked;
    if (!list.length) { setStatus({ text: "Choose at least one model.", tone: "bad" }); return; }
    setBusy("save");
    try {
      const saved = await api().save({ ...d, name: d.name.trim() || list[0], model: list[0], models: list, ...(Number(context) > 0 ? { context: Math.round(Number(context)) } : {}) });
      const items: CustomItem[] = await api().list();
      setD(v => ({ ...v, apiKey: "", clearKey: false, hasKey: saved.hasKey }));
      onSaved(items, saved.count || list.length);
    } catch (e) { setStatus({ text: String(e).replace(/^Error: Error invoking remote method '[^']+': (Error: )?/, ""), tone: "bad" }); } finally { setBusy(""); }
  };

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (models || []).filter(m => !q || m.toLowerCase().includes(q));
  }, [models, query]);
  const toggle = (m: string) => setPicked(p => p.includes(m) ? p.filter(x => x !== m) : [...p, m]);
  const selectedIcon = localIcons.find(icon => icon.id === d.icon);
  const step2 = models !== null;

  return (
    <section className="cai" aria-label="Custom AI">
      <div className="cai-step">
        <span className="cai-num" aria-hidden="true">1</span>
        <div className="cai-body">
          <h2>Connect a server</h2>
          <p className="cai-lede">Any OpenAI-compatible server through OpenCode: one on this computer, or a hosted one with an API key. Saved for every workspace.</p>
          <div className="cai-identity">
            <div className="icon-picker-wrap" ref={pickerRef}>
              <button type="button" className="icon-picker-trigger cai-icon" aria-label={`Icon: ${selectedIcon?.label || "Custom"}`} aria-expanded={iconPicker} onClick={() => { setIconPicker(v => !v); setIconSearch(""); }}><img src={customIcon(d.icon)} alt="" /><ChevronDownIcon aria-hidden="true" /></button>
              {iconPicker && <div className="icon-picker-panel" role="dialog" aria-label="Choose icon"><input autoFocus aria-label="Search icons" placeholder="Search icons…" value={iconSearch} onChange={e => setIconSearch(e.target.value)} /><div className="icon-picker-grid">{localIcons.filter(icon => icon.label.toLowerCase().includes(iconSearch.trim().toLowerCase())).map(icon => <button type="button" key={icon.id} title={icon.label} aria-label={icon.label} aria-pressed={d.icon === icon.id} className="icon-picker-item" onClick={() => { set({ icon: icon.id }); setIconPicker(false); }}><img src={icon.src} alt="" /></button>)}{!localIcons.some(icon => icon.label.toLowerCase().includes(iconSearch.trim().toLowerCase())) && <p>No icons found.</p>}</div><button type="button" className="icon-picker-upload" onClick={() => void chooseIcon()}><FolderIcon aria-hidden="true" />Choose</button></div>}
            </div>
            <label className="cai-field cai-name"><span>Name</span><input aria-label="Provider name" value={d.name} onChange={e => set({ name: e.target.value })} placeholder="EVREN" /></label>
          </div>
          <label className="cai-field"><span>Server URL</span><input aria-label="Server URL" value={d.baseURL} spellCheck={false} onChange={e => set({ baseURL: e.target.value })} placeholder="https://…/v1  or  http://127.0.0.1:8080/v1" /></label>
          <p className="cai-hint">Dispatch checks what the server speaks and runs it with the right engine for you.</p>
          <div className={"cai-reveal" + (remote || d.hasKey ? " open" : "")} inert={!(remote || d.hasKey)}><div>
            <label className="cai-field"><span>API key</span><input aria-label="API key" type="password" autoComplete="off" value={d.apiKey} onChange={e => set({ apiKey: e.target.value, clearKey: false })} placeholder={d.hasKey && !d.clearKey ? "Saved, encrypted on this computer · leave empty to keep" : "Paste the key from the provider's site"} /></label>
          </div></div>
          <div className="cai-row">
            <Button className={step2 ? "secondary" : "primary"} disabled={!d.baseURL.trim() || busy !== ""} onClick={() => void connect()}>{busy === "connect" ? "Connecting…" : step2 ? "Reload models" : "Connect"}</Button>
            {status && <span key={status.text} className={"cai-status " + status.tone} role="status">{status.text}</span>}
          </div>
        </div>
      </div>

      <div className={"cai-reveal" + (step2 ? " open" : "")} inert={!step2}><div>
        <div className="cai-step">
          <span className="cai-num" aria-hidden="true">2</span>
          <div className="cai-body">
            <div className="cai-models-head">
              <h2>Pick models</h2>
              {!typing && <span className="cai-count">{picked.length ? `${picked.length} chosen` : "Each one becomes its own provider"}</span>}
              <span className="grow" />
              {!typing && visible.length > 1 && <button type="button" className="cai-link" onClick={() => setPicked(p => visible.every(m => p.includes(m)) ? p.filter(m => !visible.includes(m)) : [...new Set([...p, ...visible])])}>{visible.every(m => picked.includes(m)) ? "Clear all" : "Select all"}</button>}
              <button type="button" className="cai-link" onClick={() => setTyping(v => !v)}>{typing ? "Choose from the list" : "Type a model ID"}</button>
            </div>
            {typing
              ? <label className="cai-field"><span>Model ID</span><input aria-label="Model ID" value={manual} spellCheck={false} onChange={e => setManual(e.target.value)} placeholder="deepseek-v4.1-flash" /></label>
              : <>
                {(models?.length || 0) > 8 && <label className="cai-search"><MagnifyingGlassIcon aria-hidden="true" /><input aria-label="Search models" placeholder={`Search ${models!.length} models…`} value={query} onChange={e => { setQuery(e.target.value); setShown(PAGE); }} /></label>}
                <ul className="cai-models" role="listbox" aria-multiselectable="true" aria-label="Models">
                  {visible.slice(0, shown).map((m, i) => {
                    const on = picked.includes(m), side = other.includes(m);
                    return <li key={m} style={{ "--i": Math.min(i, 12) } as React.CSSProperties}>
                      <button type="button" role="option" aria-selected={on} className={"cai-model" + (on ? " on" : "") + (side ? " side" : "")} onClick={() => toggle(m)}>
                        <span className="cai-check" aria-hidden="true"><CheckIcon /></span>
                        <span className="cai-model-id">{m}</span>
                        {!side && contexts[m] > 0 && <ContextBadge context={contexts[m]} />}
                        {side && <small>not for chat</small>}
                      </button>
                    </li>;
                  })}
                  {!visible.length && <li className="cai-empty">No model matches “{query}”.</li>}
                </ul>
                {visible.length > shown && <button type="button" className="cai-more" onClick={() => setShown(n => n + PAGE)}>Show {Math.min(PAGE, visible.length - shown)} more <small>{shown} of {visible.length}</small></button>}
              </>}
            <label className="cai-field"><span>Context window (tokens)</span><input aria-label="Context window" inputMode="numeric" value={context} spellCheck={false} onChange={e => setContext(e.target.value.replace(/[^0-9]/g, ""))} placeholder="Auto · what the server lists for each model, else 1000000" /></label>
            <div className="cai-row cai-save">
              <Button className="primary" disabled={busy !== "" || (typing ? !manual.trim() : !picked.length)} onClick={() => void save()}>{busy === "save" ? "Saving…" : typing || picked.length <= 1 ? "Save provider" : `Save ${picked.length} models`}</Button>
              {edit && <small className="cai-note">{edit.model ? `Editing ${edit.model}.` : `Adding to ${edit.name}.`} The address, API and key apply to every model you save here.</small>}
            </div>
          </div>
        </div>
      </div></div>
    </section>
  );
}
