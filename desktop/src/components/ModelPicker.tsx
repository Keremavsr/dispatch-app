import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ContextBadge } from "./ContextBadge";
import { CheckIcon, ChevronDownIcon, MagnifyingGlassIcon } from "@heroicons/react/16/solid";
import { ProviderIcon } from "./common";
import { labels } from "../lib/data";
import "./model-picker.css";

export type Choice = { provider: string; model: string; effort?: string; permission?: string; extra?: Record<string, string> };
type Props = {
  value: Choice;
  onChange: (next: Choice) => void;
  /** A custom provider is saved once per model (local:<model>); entries sharing a group show as one provider with its models. */
  providers: { id: string; name: string; group?: string }[];
  models: Record<string, string[]>;
  efforts?: Record<string, string[]>;
  /** Permission modes per provider: given, the panel shows each provider's own modes (and Codex's Fast). */
  permissions?: Record<string, string[]>;
  /** Health per provider id ("Ready", "Signed out"...), shown under its name. */
  health?: Record<string, string>;
  label?: string;
  /** Laid out in the page, always open (the Agents editor); otherwise a one-line trigger with a floating panel. */
  inline?: boolean;
};

const EFFORT_LABEL: Record<string, string> = { minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max" };
/** Each CLI's own words for its modes. Antigravity calls skipping every prompt YOLO. */
const PERMISSION_LABEL: Record<string, Record<string, string>> = {
  claude: { acceptEdits: "Accept edits", auto: "Auto", plan: "Plan", bypassPermissions: "Bypass" },
  codex: { "read-only": "Read only", "workspace-write": "Workspace", "danger-full-access": "Full access", never: "Never ask", bypass: "Full access" },
  antigravity: { "accept-edits": "Accept edits", auto: "Auto", plan: "Plan", bypass: "YOLO" },
  copilot: { plan: "Plan", autopilot: "Autopilot", bypass: "Allow all" },
};
/** The modes offered per provider, like each app's own short list (Codex: Read only, Auto, Full access). Older saved values still show. */
const SHOWN: Record<string, string[]> = { codex: ["read-only", "bypass"] };
const DEFAULT_LABEL: Record<string, string> = { codex: "Auto" };
/** Modes that drop the safety prompts: shown in warning colour. */
const RISKY = new Set(["bypassPermissions", "bypass", "danger-full-access", "never"]);
/** The levels a model really takes: small models stop at high, Haiku has no effort setting. */
export function effortsFor(provider: string, model: string, list: string[]) {
  const m = (model || "").toLowerCase();
  if (provider === "claude") {
    if (m.includes("haiku")) return [];
    if (m.includes("sonnet")) return list.filter(x => x !== "xhigh" && x !== "max");
  }
  if (provider === "codex" && /mini|nano|luna|auto-review/.test(m)) return list.filter(x => x !== "xhigh");
  if (provider === "antigravity") {
    // Antigravity puts the level in the model id (…-high, …-low); a separate effort would fight it.
    return [];
  }
  return list;
}
const modelsOfId = (models: Record<string, string[]>, provider: string) =>
  provider.startsWith("local:") ? [decodeURIComponent(provider.slice(6))] : models[provider] || [];

/**
 * Provider, model and effort in one control. Closed it reads as one line; open, the providers sit on the left,
 * the chosen provider's models slide in on the right and the effort rides a glider along the bottom.
 */
export function ModelPicker({ value, onChange, providers: entries, models, efforts = {}, permissions, health = {}, label = "Model", inline = false }: Props) {
  // One row per custom provider (Evren), not one per saved model: the row's id is the chosen entry when the current
  // choice is in that group, otherwise the group's first entry; its models are every entry of the group.
  const groupOf = (p: { id: string; name: string; group?: string }) => p.id.startsWith("local:") ? p.group || p.name.split(" · ")[0] : "";
  const groupById = useMemo(() => Object.fromEntries(entries.map(p => [p.id, groupOf(p)])), [entries]);
  const providers = useMemo(() => {
    const seen = new Set<string>(); const out: { id: string; name: string }[] = [];
    for (const p of entries) {
      const g = groupOf(p); if (!g) { out.push(p); continue; }
      if (seen.has(g)) continue; seen.add(g);
      const current = entries.find(x => groupOf(x) === g && x.id === value.provider);
      out.push({ id: current?.id || p.id, name: g });
    }
    return out;
  }, [entries, value.provider]);
  const sameGroup = (a: string, b: string) => a === b || (!!groupById[a] && groupById[a] === groupById[b]);
  const modelsOf = (models: Record<string, string[]>, provider: string) => {
    const g = groupById[provider];
    return g ? entries.filter(p => groupOf(p) === g).map(p => decodeURIComponent(p.id.slice(6))) : modelsOfId(models, provider);
  };
  const [openState, setOpen] = useState(false);
  const open = inline || openState;
  const [closing, setClosing] = useState(false);
  const [browse, setBrowse] = useState(value.provider);
  const [query, setQuery] = useState("");
  const [dir, setDir] = useState(1);
  const wrap = useRef<HTMLDivElement>(null);
  // The panel floats above everything (fixed to the window), so a scrolling form or a dialog footer never clips it.
  const [place, setPlace] = useState<React.CSSProperties>({});
  useLayoutEffect(() => {
    if (!open || inline) return;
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

  const close = () => { if (inline || !open || closing) return; setClosing(true); window.setTimeout(() => { setOpen(false); setClosing(false); }, 170); };
  const toggle = () => { if (open) close(); else { setBrowse(value.provider); setQuery(""); setOpen(true); } };
  useEffect(() => {
    if (!open || inline) return;
    const away = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) close(); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); close(); } };
    document.addEventListener("mousedown", away); window.addEventListener("keydown", esc, true);
    return () => { document.removeEventListener("mousedown", away); window.removeEventListener("keydown", esc, true); };
  });

  const list = useMemo(() => {
    const q = query.trim().toLowerCase();
    return modelsOf(models, browse).filter(m => !q || m.toLowerCase().includes(q));
  }, [models, browse, query, groupById]);
  const effortList = effortsFor(value.provider, value.model, efforts[value.provider] || []);
  const effortIndex = value.effort ? effortList.indexOf(value.effort) + 1 : 0;
  const shownEffort = value.effort && effortList.length > 0 ? value.effort : "";
  const allPerms = permissions?.[value.provider] || [];
  const permList = SHOWN[value.provider] ? allPerms.filter(x => SHOWN[value.provider].includes(x) || x === value.permission) : allPerms;
  const permLabel = (x: string) => PERMISSION_LABEL[value.provider]?.[x] || x;
  const speed = value.extra?.codex_fast === "on" ? "fast" : value.extra?.codex_fast === "ultra" ? "ultra" : "";
  const fast = !!speed;
  const setSpeed = (next: "" | "fast" | "ultra") => { const extra = { ...(value.extra || {}) }; if (next) extra.codex_fast = next === "fast" ? "on" : "ultra"; else delete extra.codex_fast; onChange({ ...value, extra }); };
  const name = (id: string) => groupById[id] || providers.find(p => p.id === id)?.name || labels[id] || id;
  const pickProvider = (id: string) => {
    if (sameGroup(id, browse)) return;
    const from = providers.findIndex(p => sameGroup(p.id, browse)), to = providers.findIndex(p => p.id === id);
    setDir(to >= from ? 1 : -1); setBrowse(id); setQuery("");
  };
  const pickModel = (picked: string) => {
    // In a custom provider group each model is its own entry: choosing one moves the choice to that entry.
    const model = picked, target = groupById[browse] ? "local:" + encodeURIComponent(picked) : browse;
    if (target !== browse) setBrowse(target);
    const levels = effortsFor(target, model, efforts[target] || []);
    const keep = levels.includes(value.effort || "") ? value.effort : "";
    const sameProvider = target === value.provider;
    const permission = sameProvider && (permissions?.[target] || []).includes(value.permission || "") ? value.permission : "";
    const extra = { ...(value.extra || {}) }; if (target !== "codex") delete extra.codex_fast;
    onChange({ ...value, provider: target, model, effort: keep, permission, extra });
    // Nothing more to set for this model: the choice is complete.
    if (!levels.length && !(permissions?.[target] || []).length && target !== "codex") close();
  };

  return (
    <div className={"mp" + (inline ? " inline" : "")} ref={wrap}>
      {!inline && <button type="button" className={"mp-trigger" + (open && !closing ? " open" : "")} aria-haspopup="dialog" aria-expanded={open} aria-label={`${label}: ${name(value.provider)}, ${value.model || "default"}${shownEffort ? `, effort ${shownEffort}` : ""}`} onClick={toggle}>
        <ProviderIcon className="mp-icon" provider={value.provider} model={value.model} alt="" />
        <span className="mp-text"><b>{name(value.provider)}</b><small>{value.model || "default"}<ContextBadge provider={value.provider} model={value.model} /></small></span>
        {fast && value.provider === "codex" && <span className="mp-tag fast">{speed === "ultra" ? "Ultrafast" : "Fast"}</span>}
        {value.permission && <span className={"mp-tag" + (RISKY.has(value.permission) ? " risky" : "")}>{permLabel(value.permission)}</span>}
        {shownEffort && <span className="mp-tag">{EFFORT_LABEL[shownEffort] || shownEffort}</span>}
        <ChevronDownIcon className="mp-chev" aria-hidden="true" />
      </button>}
      {open && <div className={"mp-pop" + (closing ? " out" : "")} style={inline ? undefined : place} role={inline ? "group" : "dialog"} aria-label={`Choose ${label.toLowerCase()}`}>
        <div className="mp-grid">
          <div className="mp-provs" role="listbox" aria-label="Provider">
            {providers.map(p => (
              <button type="button" role="option" aria-selected={sameGroup(browse, p.id)} key={p.id} className={"mp-prov" + (sameGroup(browse, p.id) ? " on" : "") + (sameGroup(value.provider, p.id) ? " current" : "")} title={health[p.id] || undefined} onClick={() => pickProvider(p.id)}>
                <ProviderIcon className="mp-icon" provider={p.id} alt="" />
                <span><b>{p.name}</b>{health[p.id] && <small>{health[p.id]}</small>}</span>
              </button>
            ))}
          </div>
          <div className="mp-right">
            {modelsOf(models, browse).length > 1 && <label className="mp-search"><MagnifyingGlassIcon aria-hidden="true" /><input autoFocus={!inline} aria-label="Search models" placeholder={`Search ${name(browse)} models`} value={query} onChange={e => setQuery(e.target.value)} /></label>}
            <div className="mp-models" role="listbox" aria-label={`${name(browse)} models`} key={groupById[browse] || browse} style={{ "--dir": dir } as React.CSSProperties}>
              {list.map((m, i) => {
                const on = sameGroup(value.provider, browse) && value.model === m;
                return <button type="button" role="option" aria-selected={on} key={m} className={"mp-model" + (on ? " on" : "")} style={{ "--i": Math.min(i, 10) } as React.CSSProperties} onClick={() => pickModel(m)}>
                  <span className="mp-model-id">{m}</span><ContextBadge provider={groupById[browse] ? "local:" + encodeURIComponent(m) : browse} model={m} />{on && <CheckIcon aria-hidden="true" />}
                </button>;
              })}
              {!list.length && <p className="mp-empty">{query ? "No model matches." : "No models listed. Refresh models in Providers."}</p>}
            </div>
          </div>
        </div>
        {!sameGroup(browse, value.provider) && <p className="mp-foot-hint">Pick a {name(browse)} model to set its effort and mode.</p>}
        {sameGroup(browse, value.provider) && (effortList.length > 0 || permList.length > 0 || (permissions && value.provider === "codex")) && <div className="mp-foot">
          {effortList.length > 0 && <div className="mp-row">
            <span className="mp-row-label">Effort</span>
            <div className="mp-slider-wrap">
              <div className="mp-slider" style={{ "--n": effortList.length, "--at": effortIndex } as React.CSSProperties}>
                <input type="range" min={0} max={effortList.length} step={1} value={effortIndex} aria-label="Effort"
                  aria-valuetext={effortIndex ? EFFORT_LABEL[effortList[effortIndex - 1]] : "Auto"}
                  onChange={e => { const i = Number(e.target.value); onChange({ ...value, effort: i ? effortList[i - 1] : "" }); }} />
              </div>
              <span className="mp-slider-value">{effortIndex ? EFFORT_LABEL[effortList[effortIndex - 1]] || effortList[effortIndex - 1] : "Auto"}</span>
            </div>
          </div>}
          {permissions && permList.length > 0 && <div className="mp-row">
            <span className="mp-row-label">Access</span>
            <div className="mp-modes" role="radiogroup" aria-label="Permission mode">
              <button type="button" role="radio" aria-checked={!value.permission} className={"mp-mode" + (!value.permission ? " on" : "")} onClick={() => onChange({ ...value, permission: "" })}>{DEFAULT_LABEL[value.provider] || "Default"}</button>
              {permList.map(x => <button type="button" role="radio" aria-checked={value.permission === x} key={x} className={"mp-mode" + (value.permission === x ? " on" : "") + (RISKY.has(x) ? " risky" : "")} onClick={() => onChange({ ...value, permission: x })}>{permLabel(x)}</button>)}
            </div>
          </div>}
          {permissions && value.provider === "codex" && <div className="mp-row">
            <span className="mp-row-label">Speed</span>
            <div className="mp-modes" role="radiogroup" aria-label="Codex speed">
              <button type="button" role="radio" aria-checked={!speed} className={"mp-mode" + (!speed ? " on" : "")} onClick={() => setSpeed("")}>Normal</button>
              <button type="button" role="radio" aria-checked={speed === "fast"} className={"mp-mode fast" + (speed === "fast" ? " on" : "")} title="Faster answers; uses more of your plan's limit" onClick={() => setSpeed("fast")}>Fast</button>
              <button type="button" role="radio" aria-checked={speed === "ultra"} className={"mp-mode fast" + (speed === "ultra" ? " on" : "")} title="The fastest tier, on models that offer it" onClick={() => setSpeed("ultra")}>Ultra</button>
            </div>
          </div>}
        </div>}
      </div>}
    </div>
  );
}
