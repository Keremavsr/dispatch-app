import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { CheckIcon, ChevronDownIcon, MagnifyingGlassIcon } from "@heroicons/react/16/solid";
import { ProviderIcon } from "./common";
import { labels } from "../lib/data";
import "./model-picker.css";

export type Choice = { provider: string; model: string; effort?: string };
type Props = {
  value: Choice;
  onChange: (next: Choice) => void;
  providers: { id: string; name: string }[];
  models: Record<string, string[]>;
  efforts?: Record<string, string[]>;
  /** Health per provider id ("Ready", "Signed out"...), shown under its name. */
  health?: Record<string, string>;
  label?: string;
};

const EFFORT_LABEL: Record<string, string> = { minimal: "Min", low: "Low", medium: "Med", high: "High", xhigh: "XHigh", max: "Max" };
const modelsOf = (models: Record<string, string[]>, provider: string) =>
  provider.startsWith("local:") ? [decodeURIComponent(provider.slice(6))] : models[provider] || [];

/**
 * Provider, model and effort in one control. Closed it reads as one line; open, the providers sit on the left,
 * the chosen provider's models slide in on the right and the effort rides a glider along the bottom.
 */
export function ModelPicker({ value, onChange, providers, models, efforts = {}, health = {}, label = "Model" }: Props) {
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [browse, setBrowse] = useState(value.provider);
  const [query, setQuery] = useState("");
  const [dir, setDir] = useState(1);
  const wrap = useRef<HTMLDivElement>(null);
  // The panel floats above everything (fixed to the window), so a scrolling form or a dialog footer never clips it.
  const [place, setPlace] = useState<React.CSSProperties>({});
  useLayoutEffect(() => {
    if (!open) return;
    const at = () => {
      const r = wrap.current?.getBoundingClientRect(); if (!r) return;
      const width = Math.max(r.width, Math.min(480, window.innerWidth - 24));
      const left = Math.max(12, Math.min(r.left, window.innerWidth - width - 12));
      const below = window.innerHeight - r.bottom - 12, above = r.top - 12;
      const up = below < 340 && above > below;
      const maxHeight = Math.max(200, (up ? above : below) - 6);
      setPlace(up ? { position: "fixed", left, width, bottom: window.innerHeight - r.top + 6, top: "auto", maxHeight, transformOrigin: "50% 100%" }
        : { position: "fixed", left, width, top: r.bottom + 6, maxHeight });
    };
    at();
    window.addEventListener("resize", at); window.addEventListener("scroll", at, true);
    return () => { window.removeEventListener("resize", at); window.removeEventListener("scroll", at, true); };
  }, [open]);

  const close = () => { if (!open || closing) return; setClosing(true); window.setTimeout(() => { setOpen(false); setClosing(false); }, 170); };
  const toggle = () => { if (open) close(); else { setBrowse(value.provider); setQuery(""); setOpen(true); } };
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) close(); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); close(); } };
    document.addEventListener("mousedown", away); window.addEventListener("keydown", esc, true);
    return () => { document.removeEventListener("mousedown", away); window.removeEventListener("keydown", esc, true); };
  });

  const list = useMemo(() => {
    const q = query.trim().toLowerCase();
    return modelsOf(models, browse).filter(m => !q || m.toLowerCase().includes(q));
  }, [models, browse, query]);
  const effortList = efforts[value.provider] || [];
  const effortIndex = Math.max(0, effortList.indexOf(value.effort || ""));
  const name = (id: string) => providers.find(p => p.id === id)?.name || labels[id] || id;
  const pickProvider = (id: string) => {
    const from = providers.findIndex(p => p.id === browse), to = providers.findIndex(p => p.id === id);
    setDir(to >= from ? 1 : -1); setBrowse(id); setQuery("");
  };
  const pickModel = (model: string) => {
    const keep = (efforts[browse] || []).includes(value.effort || "") ? value.effort : "";
    onChange({ provider: browse, model, effort: keep });
    // Without efforts the choice is complete; with them the panel stays a moment so the effort can be set too.
    if (!(efforts[browse] || []).length) close();
  };

  return (
    <div className="mp" ref={wrap}>
      <button type="button" className={"mp-trigger" + (open && !closing ? " open" : "")} aria-haspopup="dialog" aria-expanded={open} aria-label={`${label}: ${name(value.provider)}, ${value.model || "default"}${value.effort ? `, effort ${value.effort}` : ""}`} onClick={toggle}>
        <ProviderIcon className="mp-icon" provider={value.provider} alt="" />
        <span className="mp-text"><b>{name(value.provider)}</b><small>{value.model || "default"}</small></span>
        {value.effort && <span className="mp-effort-tag">{EFFORT_LABEL[value.effort] || value.effort}</span>}
        <ChevronDownIcon className="mp-chev" aria-hidden="true" />
      </button>
      {open && <div className={"mp-pop" + (closing ? " out" : "")} style={place} role="dialog" aria-label={`Choose ${label.toLowerCase()}`}>
        <div className="mp-grid">
          <div className="mp-provs" role="listbox" aria-label="Provider">
            {providers.map(p => (
              <button type="button" role="option" aria-selected={browse === p.id} key={p.id} className={"mp-prov" + (browse === p.id ? " on" : "") + (value.provider === p.id ? " current" : "")} onClick={() => pickProvider(p.id)}>
                <ProviderIcon className="mp-icon" provider={p.id} alt="" />
                <span><b>{p.name}</b>{health[p.id] && <small>{health[p.id]}</small>}</span>
              </button>
            ))}
          </div>
          <div className="mp-right">
            {modelsOf(models, browse).length > 7 && <label className="mp-search"><MagnifyingGlassIcon aria-hidden="true" /><input autoFocus aria-label="Search models" placeholder={`Search ${name(browse)} models`} value={query} onChange={e => setQuery(e.target.value)} /></label>}
            <div className="mp-models" role="listbox" aria-label={`${name(browse)} models`} key={browse} style={{ "--dir": dir } as React.CSSProperties}>
              {list.map((m, i) => {
                const on = value.provider === browse && value.model === m;
                return <button type="button" role="option" aria-selected={on} key={m} className={"mp-model" + (on ? " on" : "")} style={{ "--i": Math.min(i, 10) } as React.CSSProperties} onClick={() => pickModel(m)}>
                  <span className="mp-model-id">{m}</span>{on && <CheckIcon aria-hidden="true" />}
                </button>;
              })}
              {!list.length && <p className="mp-empty">{query ? "No model matches." : "No models listed. Refresh models in Providers."}</p>}
            </div>
          </div>
        </div>
        {effortList.length > 0 && <div className="mp-effort">
          <span className="mp-effort-label">Effort</span>
          <div className="mp-seg" role="radiogroup" aria-label="Effort" style={{ "--n": effortList.length + 1, "--at": value.effort ? effortIndex + 1 : 0 } as React.CSSProperties}>
            <span className="mp-seg-glider" aria-hidden="true" />
            <button type="button" role="radio" aria-checked={!value.effort} onClick={() => onChange({ ...value, effort: "" })}>Auto</button>
            {effortList.map(x => <button type="button" role="radio" aria-checked={value.effort === x} key={x} onClick={() => onChange({ ...value, effort: x })}>{EFFORT_LABEL[x] || x}</button>)}
          </div>
        </div>}
      </div>}
    </div>
  );
}
