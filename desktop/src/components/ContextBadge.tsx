import React, { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import "./context-badge.css";

/**
 * A warning next to a model name when its context window is too small for agent work.
 * The Dispatch prompt, tools and app names alone take about 25K tokens and long agent chats grow fast, so below 128K
 * a model compacts after a few steps (red). Up to ~256K it works but compacts on long chats and as the boss (yellow).
 * Only custom models (Providers, Custom AI) are checked: Claude, Codex and Antigravity models all have large windows.
 */
type Info = { context: number; local: boolean };
const RED = 128 * 1024, YELLOW = 300 * 1000;
let cache: Record<string, Info> | null = null;
let loading: Promise<void> | null = null;
const listeners = new Set<() => void>();
const army = () => (window as any).army;

function load() {
  loading = army()?.templates?.list?.().then((r: any) => {
    cache = Object.fromEntries((r?.localProviders || []).map((p: any) => [p.model, { context: Number(p.context) || 0, local: !!p.local }]));
    listeners.forEach(fn => fn());
  }).catch(() => {}) || Promise.resolve();
  return loading;
}
let subscribed = false;
function subscribe(fn: () => void) {
  listeners.add(fn);
  if (!subscribed && army()?.on) { subscribed = true; army().on("templates-changed", () => void load()); }
  if (!cache && !loading) void load();
  return () => { listeners.delete(fn); };
}

const k = (n: number) => n >= 1024 * 1024 ? `${Math.round(n / (1024 * 1024))}M` : `${Math.round(n / 1024)}K`;

/** The warning for one model, or null when its window is fine. provider: "local:<model>", "local" or any other id. */
export function contextWarning(provider: string, model: string, table: Record<string, Info> | null = cache): { level: "red" | "yellow"; text: string } | null {
  const custom = provider === "local" || provider.startsWith("local:");
  if (!custom || !table) return null;
  const id = provider.startsWith("local:") ? decodeURIComponent(provider.slice(6)) : model;
  const info = table[id]; if (!info) return null;
  // A server on this computer that never answered: Dispatch gives the agent 16K, the safe guess.
  return warningFor(info.context || (info.local ? 16 * 1024 : 0), !info.context);
}
/** The warning for a known window size (guessed: Dispatch could not read it and uses this size). */
export function warningFor(size: number, guessed = false): { level: "red" | "yellow"; text: string } | null {
  if (!size) return null;
  const lead = guessed ? `Context window not read yet (the server was off); agents get ${k(size)}.` : `${k(size)} context window.`;
  if (size < RED) return { level: "red", text: `${lead} Too small for agents: the Dispatch prompt and tools alone take about 25K, so it compacts after a few steps. Fine for Ask aside and short questions.` };
  if (size < YELLOW) return { level: "yellow", text: `${lead} Fine for most tasks, but long chats and the boss compact now and then, losing older detail. 500K or more is comfortable.` };
  return null;
}

/** provider + model look the window up; context gives it directly (a model not saved yet). */
export function ContextBadge({ provider = "", model = "", context, className = "" }: { provider?: string; model?: string; context?: number; className?: string }) {
  const [, tick] = useState(0);
  const [tip, setTip] = useState<{ x: number; y: number; up: boolean } | null>(null);
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => subscribe(() => tick(x => x + 1)), []);
  // The model name next to it shows the note too, not only the mark itself.
  useEffect(() => {
    const host = ref.current?.parentElement; if (!host) return;
    const on = () => show(), off = () => setTip(null);
    host.addEventListener("mouseenter", on); host.addEventListener("mouseleave", off);
    return () => { host.removeEventListener("mouseenter", on); host.removeEventListener("mouseleave", off); };
  });
  const warn = context !== undefined ? warningFor(context) : contextWarning(provider, model);
  if (!warn) return null;
  // The note floats over everything (fixed, in a portal): lists and pickers that scroll would clip it otherwise.
  const show = () => { const r = ref.current?.getBoundingClientRect(); if (r) setTip({ x: Math.min(Math.max(r.left + r.width / 2, 150), window.innerWidth - 150), y: r.top > 120 ? r.top - 8 : r.bottom + 8, up: r.top > 120 }); };
  return <>
    <span ref={ref} className={`ctx-badge ${warn.level} ${className}`} role="img" aria-label={warn.text} tabIndex={0}
      onFocus={show} onBlur={() => setTip(null)} onClick={e => e.stopPropagation()}>
      {/* Drawn, not a font glyph: a "!" sits off centre differently in every font. */}
      <svg className="ctx-mark" width="8" height="8" viewBox="0 0 10 10" aria-hidden="true"><rect x="4.1" y="1.9" width="1.8" height="4.1" rx=".9" /><circle cx="5" cy="7.7" r=".95" /></svg>
    </span>
    {tip && createPortal(<div className={`ctx-tip ${warn.level}` + (tip.up ? " up" : "")} role="tooltip" style={{ left: tip.x, top: tip.y }}>{warn.text}</div>, document.body)}
  </>;
}
