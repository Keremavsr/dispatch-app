import React, { useEffect, useRef } from "react";
import { MAC } from "../lib/platform";
import localIcons from "../../electron/local-icons.json";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { labels } from "../lib/data";

export function Button({ children, className = "", ...props }: React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className={"button " + className} {...props}>{children}</button>;
}
export const models: Record<string, string> = {
  claude: "Opus 5.5",
  codex: "GPT-6.1 Terra",
  antigravity: "Default model",
  opencode: "Default model",
  qoder: "Default model",
  copilot: "Default model",
};
// A custom (Local AI) provider shows the icon of its own entry: the model picks the entry, so two custom providers
// (or one with several models) never borrow each other's icon.
export function ProviderIcon({ provider, model, ...props }: { provider: string; model?: string } & React.ImgHTMLAttributes<HTMLImageElement>) {
  const [icon, setIcon] = React.useState("default");
  React.useEffect(() => {
    if (provider !== "local" && !provider.startsWith("local:")) return;
    const api = (window as any).army.localAI;
    const wanted = provider.startsWith("local:") ? decodeURIComponent(provider.slice(6)) : model && model !== "default" ? model : "";
    const refresh = () => { if (wanted && api?.list) api.list().then((items: any[]) => setIcon(items.find(item => item.model === wanted)?.icon || items[0]?.icon || "default")).catch(() => {}); else if (api?.get) api.get().then((config: any) => setIcon(config?.icon || "default")).catch(() => {}); };
    refresh(); return window.army.on("local-ai-changed", refresh);
  }, [provider, model]);
  const src = provider !== "local" && !provider.startsWith("local:") ? `./providers/${provider}.svg` : icon.startsWith("data:image/png;") ? icon : localIcons.find(item => item.id === icon)?.src || "./providers/local.svg";
  return <img {...props} src={src} />;
}
export function Mark({ provider }: { provider: string; model?: string }) {
  return <span className="mark" title={labels[provider]}><ProviderIcon className="provider-icon" provider={provider} alt={labels[provider]} /></span>;
}
export type Tone = "working" | "waiting" | "needs" | "idle" | "error";
export function StatusDot({ tone, label }: { tone: Tone; label?: string }) {
  return <span className={"status status-" + tone}><i aria-hidden="true" />{label && <span>{label}</span>}</span>;
}
const ptySize = new Map<string, string>();
// Full agent views open per agent. While one is open, a small Overview tile does not resize the shared PTY: it used to
// shrink it, and a full-screen TUI (Codex) then drew for the tile's size and the big view stayed mostly blank.
const fullViews = new Map<string, number>();
const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
export function Console({ name, mini = false, focusNonce }: { name: string; mini?: boolean; focusNonce?: number }) {
  const el = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  useEffect(() => {
    if (!el.current) return;
    const term = new Terminal({
      fontFamily: '"Geist Mono", "Cascadia Mono", Consolas, monospace',
      fontSize: mini ? 11 : 13,
      lineHeight: 1.25,
      cursorBlink: false,
      theme: { background: token("--term-bg"), foreground: token("--term-fg"), cursor: token("--term-cursor"), selectionBackground: token("--term-selection") },
      convertEol: true,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el.current);
    termRef.current = term;

    // One fit per frame at most: a panel sliding open fires the observer on every frame.
    let frame = 0, cols = 0, rows = 0, needRemeasure = false, disposed = false;
    const size = mini ? 11 : 13;
    const refit = (remeasure = false) => {
      if (remeasure) needRemeasure = true;
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        if (disposed) return;
        try {
          if (needRemeasure) {
            needRemeasure = false;
            term.options.fontSize = size + 0.01;
            term.options.fontSize = size;
            term.clearTextureAtlas();
          }
          fit.fit();
          // The Overview tile and the agent page share one PTY: whichever view fits last sets its size, so compare with
          // the size the PTY really has, not this view's own last size.
          if (mini && (fullViews.get(name) || 0) > 0) return;
          if (term.cols > 1 && term.rows > 1 && ptySize.get(name) !== `${term.cols}x${term.rows}`) {
            cols = term.cols;
            rows = term.rows;
            ptySize.set(name, `${cols}x${rows}`);
            window.army.resize(name, cols, rows);
          }
        } catch {}
      });
    };
    const observer = new ResizeObserver(() => refit(false));
    observer.observe(el.current);
    const onWinResize = () => refit(true);
    window.addEventListener("resize", onWinResize);
    const offZoom = window.army.on("zoom", () => refit(true));
    let dprMql: MediaQueryList | null = null;
    const watchDpr = () => {
      dprMql?.removeEventListener("change", onDprChange);
      dprMql = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
      dprMql.addEventListener("change", onDprChange);
    };
    const onDprChange = () => { watchDpr(); refit(true); };
    watchDpr();
    refit(false);
    // A full view that opens on a running agent: make the TUI redraw for this size (one column wider and back, like a
    // window resize), so it does not show a screen drawn for another view's size.
    let redraw = 0;
    if (!mini) {
      fullViews.set(name, (fullViews.get(name) || 0) + 1);
      redraw = window.setTimeout(() => { if (disposed || term.cols < 2 || term.rows < 2) return; window.army.resize(name, term.cols + 1, term.rows); window.setTimeout(() => { if (!disposed) { window.army.resize(name, term.cols, term.rows); ptySize.set(name, `${term.cols}x${term.rows}`); } }, 150); }, 400);
    }
    // xterm measures the cell and draws glyphs when it opens. If Geist Mono was not loaded yet, letters came out in a
    // proportional fallback font inside monospace cells: big gaps after i, t, r. Redo both once the font is in.
    // DOM renderer on purpose: the WebGL one drew letters in a proportional font inside monospace cells (big gaps
    // after i, t, r), even with Geist Mono loaded. Once the font is in, measure the cells again.
    void document.fonts.load(`${size}px "Geist Mono"`).then(() => document.fonts.ready).then(() => { if (!disposed) { term.options.fontFamily = `${term.options.fontFamily}`.replace(/^"Geist Mono"/, "'Geist Mono'"); refit(true); } }).catch(() => {});
    window.army.output(name).then(data => term.write(data));
    const off = window.army.on("terminal", e => { if (e.name === name) term.write(e.data); });
    if (!mini) term.onData(data => window.army.input(name, data));
    // Copy and paste like Windows Terminal: Ctrl+C copies when text is selected (otherwise it is the usual interrupt),
    // Ctrl+Shift+C copies, Ctrl+V / Ctrl+Shift+V paste, right-click copies a selection or pastes.
    const copy = () => { const s = term.getSelection(); if (!s) return false; void navigator.clipboard.writeText(s); term.clearSelection(); return true; };
    const paste = () => { if (!mini) void navigator.clipboard.readText().then(t => { if (t) term.paste(t); }); };
    term.attachCustomKeyEventHandler(e => {
      if (e.type !== "keydown" || e.altKey) return true;
      const k = e.key.toLowerCase();
      // macOS: Cmd+C / Cmd+V; Ctrl stays the terminal's own key there (Ctrl+C interrupts).
      if (MAC) { if (!e.metaKey) return true; if (k === "c") { e.preventDefault(); copy(); return false; } if (k === "v") { e.preventDefault(); paste(); return false; } return true; }
      if (!e.ctrlKey) return true;
      if (k === "c" && (e.shiftKey || term.hasSelection())) { e.preventDefault(); copy(); return false; }
      if (k === "v") { e.preventDefault(); paste(); return false; }
      return true;
    });
    const onMenu = (e: MouseEvent) => { e.preventDefault(); if (!copy()) paste(); };
    el.current.addEventListener("contextmenu", onMenu);
    const host = el.current;
    return () => { disposed = true; termRef.current = null; cancelAnimationFrame(frame); window.clearTimeout(redraw); if (!mini) { const n = (fullViews.get(name) || 1) - 1; if (n > 0) fullViews.set(name, n); else fullViews.delete(name); } host.removeEventListener("contextmenu", onMenu); window.removeEventListener("resize", onWinResize); offZoom(); dprMql?.removeEventListener("change", onDprChange); off(); observer.disconnect(); term.dispose(); };
  }, [name, mini]);
  useEffect(() => {
    if (!focusNonce) return;
    const frame = requestAnimationFrame(() => termRef.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, [focusNonce, name]);
  return <div className="terminal" ref={el} />;
}
