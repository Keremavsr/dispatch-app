import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ChevronDownIcon } from "@heroicons/react/20/solid";

export type RecipientOption = { name: string; detail?: string; working?: boolean; color: string };

/**
 * "To <agent>" picker for the message box. The list grows out of the button that opened it and folds back into it
 * (Dispatch Studio R26b: menus come from their trigger, 180 ms open / 140 ms close), never the OS dropdown.
 * Keyboard: Enter/Space/Arrow opens, arrows and Home/End move, typing jumps to a name, Enter picks, Esc closes.
 */
export function RecipientPicker({ value, options, onChange, disabled }: { value: string; options: RecipientOption[]; onChange: (v: string) => void; disabled?: boolean }) {
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [active, setActive] = useState(0);
  const wrap = useRef<HTMLDivElement>(null), button = useRef<HTMLButtonElement>(null), list = useRef<HTMLUListElement>(null);
  const typed = useRef({ text: "", at: 0 });
  const current = options.find(o => o.name === value) ?? options[0];

  const show = () => { if (disabled || !options.length) return; setActive(Math.max(0, options.findIndex(o => o.name === value))); setClosing(false); setOpen(true); };
  const hide = (refocus = true) => {
    if (!open) return;
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (still) setOpen(false); else { setClosing(true); window.setTimeout(() => { setOpen(false); setClosing(false); }, 140); }
    if (refocus) button.current?.focus();
  };
  const pick = (i: number) => { const o = options[i]; if (o) onChange(o.name); hide(); };

  useLayoutEffect(() => { if (open && !closing) list.current?.focus(); }, [open, closing]);
  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => { if (!wrap.current?.contains(e.target as Node)) hide(false); };
    addEventListener("pointerdown", away, true);
    return () => removeEventListener("pointerdown", away, true);
  });
  useEffect(() => { list.current?.querySelector<HTMLElement>(`[data-i="${active}"]`)?.scrollIntoView({ block: "nearest" }); }, [active, open]);

  const onListKey = (e: React.KeyboardEvent) => {
    const n = options.length;
    if (e.key === "ArrowDown") { e.preventDefault(); setActive(a => (a + 1) % n); }
    else if (e.key === "ArrowUp") { e.preventDefault(); setActive(a => (a - 1 + n) % n); }
    else if (e.key === "Home") { e.preventDefault(); setActive(0); }
    else if (e.key === "End") { e.preventDefault(); setActive(n - 1); }
    else if (e.key === "Enter" || e.key === " ") { e.preventDefault(); pick(active); }
    else if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); hide(); }
    else if (e.key.length === 1 && /\S/.test(e.key)) {
      const now = Date.now(), t = typed.current; t.text = (now - t.at > 700 ? "" : t.text) + e.key.toLowerCase(); t.at = now;
      const i = options.findIndex(o => o.name.toLowerCase().startsWith(t.text)); if (i >= 0) setActive(i);
    }
  };

  return <div className="recipient-picker" ref={wrap}>
    <button ref={button} type="button" className="recipient" aria-haspopup="listbox" aria-expanded={open && !closing} aria-label={`Recipient: ${value}`} disabled={disabled}
      onClick={() => open ? hide() : show()}
      onKeyDown={e => { if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp")) { e.preventDefault(); show(); } }}>
      <span>To</span><b className={`recipient-name c-${current?.color ?? "0"}`}>{value}</b><ChevronDownIcon aria-hidden="true" />
    </button>
    {open && <ul ref={list} className="recipient-menu" role="listbox" aria-label="Send to" tabIndex={-1} data-state={closing ? "closing" : "open"}
      aria-activedescendant={`recipient-opt-${active}`} onKeyDown={onListKey}>
      {options.map((o, i) => (
        <li key={o.name} id={`recipient-opt-${i}`} data-i={i} role="option" aria-selected={o.name === value} data-active={i === active || undefined}
          style={{ ["--i" as string]: i }} onPointerMove={() => setActive(i)} onClick={() => pick(i)}>
          <span className={`recipient-dot c-${o.color}`} data-working={o.working || undefined} aria-hidden="true" />
          <span className="recipient-opt-name">{o.name}</span>
          {o.detail && <small>{o.detail}</small>}
          {o.name === value && <svg className="recipient-check" viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" /></svg>}
        </li>
      ))}
    </ul>}
  </div>;
}
