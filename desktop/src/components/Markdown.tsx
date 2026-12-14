import { Fragment, createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { CopyButton } from "./CopyButton";
import { tagState, withTags } from "../lib/tags";

// Small, safe Markdown for chat: paragraphs, headings, lists, code fences, quotes, **bold**, *em*, `code`, links.
// Never injects HTML. Agents also write "1) foo 2) bar" inline; that becomes a list too.

const LOCAL_LINK = /^(?:file:\/\/|[a-z]:[\\/]|\/|\.{0,2}[\\/])/i;
/** Where a link points on this computer: "file:///D:/a%20b/x.md#L10" → "D:/a b/x.md"; null for web links and the like. */
export function localTarget(dest: string): string | null {
  let d = dest.trim().replace(/^<(.+)>$/, "$1");
  if (/^file:\/\//i.test(d)) { d = d.replace(/^file:\/\/(?:localhost)?/i, "").replace(/^\/(?=[a-z]:)/i, ""); try { d = decodeURIComponent(d); } catch {} }
  else if (/^[a-z][a-z0-9+.-]*:(?![\\/]?[^/]*[\\/])/i.test(d) && !/^[a-z]:/i.test(d)) return null;
  else if (/^[a-z][a-z0-9+.-]+:/i.test(d) || d.startsWith("#")) return null;
  else if (!LOCAL_LINK.test(d) && !/[\\/.]/.test(d)) return null;
  d = d.replace(/#L?\d[\w-]*$/i, "").replace(/:\d+(?::\d+)?$/, "");
  return d || null;
}
function FileLink({ target, children }: { target: string; children: ReactNode }) {
  const [missing, setMissing] = useState(false);
  const open = async () => {
    const r = await (window as any).army?.chatImage?.openPath?.(target).catch(() => null);
    setMissing(!!r?.missing);
    if (r?.rel) window.dispatchEvent(new CustomEvent("dispatch-open-file", { detail: r.rel }));
  };
  return <button type="button" className="md-file" title={missing ? `Not found: ${target}` : target} onClick={() => void open()}>{children}</button>;
}

/** Where [[wikilinks]] lead. Without a provider (chat) they stay plain text; the second brain opens the note. */
export const WikiLinks = createContext<((target: string) => void) | null>(null);
function WikiLink({ raw }: { raw: string }) {
  const open = useContext(WikiLinks);
  const inner = raw.slice(2, -2), target = inner.split("|")[0].split("#")[0].trim(), label = (inner.split("|")[1] || inner.split("|")[0]).trim();
  if (!open || !target) return <>{raw}</>;
  return <button type="button" className="md-wiki" title={target} onClick={() => open(target)}>{label}</button>;
}

// A link's target may hold balanced parentheses ("src/(app)/page.tsx") and, in < >, spaces.
const INLINE = /(`[^`\n]+`)|(\*\*(?:[^*\n]|\*(?!\*))+\*\*)|(\*[^*\n\s](?:[^*\n]*[^*\n\s])?\*(?![\w*]))|\[([^\]\n]+)\]\((<[^>\n]+>|(?:[^()\s]|\([^()\s]*\))+)\)|(https?:\/\/[^\s)\]]+)|(\[\[[^\]\n]+\]\])/g;
function inline(text: string, key = ""): ReactNode[] {
  const out: ReactNode[] = [];
  const tags = tagState();
  // Plain runs of text: "@Canva" and the other tags become chips with the app's icon.
  const plain = (t: string, k: string) => { if (tags.re && t.includes("@")) out.push(...withTags(t, tags.re, tags.items, k)); else out.push(t); };
  let last = 0, m: RegExpExecArray | null, i = 0;
  const re = new RegExp(INLINE.source, "g");
  while ((m = re.exec(text))) {
    const k = `${key}-${i++}`;
    if (m.index > last) plain(text.slice(last, m.index), k + "p");
    if (m[1]) out.push(<code key={k}>{m[1].slice(1, -1)}</code>);
    else if (m[2]) out.push(<strong key={k}>{inline(m[2].slice(2, -2), k)}</strong>);
    else if (m[3]) out.push(<em key={k}>{inline(m[3].slice(1, -1), k)}</em>);
    else if (m[4]) {
      const label = inline(m[4], k), local = localTarget(m[5]);
      if (/^https?:\/\//i.test(m[5])) out.push(<a key={k} href={m[5]} target="_blank" rel="noreferrer">{label}</a>);
      else if (local) out.push(<FileLink key={k} target={local}>{label}</FileLink>);
      else out.push(<Fragment key={k}>{label}</Fragment>);
    }
    else if (m[7]) out.push(<WikiLink key={k} raw={m[7]} />);
    else if (m[6]) { const url = m[6].replace(/[.,;:!?]+$/, ""); out.push(<a key={k} href={url} target="_blank" rel="noreferrer">{url}</a>); if (url.length < m[6].length) out.push(m[6].slice(url.length)); }
    last = m.index + m[0].length;
  }
  if (last < text.length) plain(text.slice(last), `${key}-end`);
  return out;
}

// "Started. 1) did a 2) did b" -> lead + list items, only when there are at least two numbered parts.
function inlineList(p: string): { lead: string; items: string[] } | null {
  const parts = p.split(/\s(?=\d{1,2}\)\s)/);
  if (parts.length < 3) return null;
  const items = parts.slice(1).map(s => s.replace(/^\d{1,2}\)\s/, ""));
  return { lead: parts[0], items };
}

// "![alt](D:\path\shot.png)" or "![alt](<path with spaces.png>)" on its own line: an image an agent shows from its outputs.
// Local paths only; the main process decides which files may be read (electron/chat-image.cjs).
const IMAGE = /^\s*!\[([^\]\n]*)\]\((.+)\)\s*$/;
const LINK = /^\s*\[([^\]\n]*)\]\((.+)\)\s*$/;
const VIDEO_EXT = /\.(mp4|webm|mov|m4v)$/i;
const AUDIO_EXT = /\.(mp3|wav|ogg|m4a|flac)$/i;
const LOCAL_PATH = /^(?:[a-z]:[\\/]|\\\\|\/|\.\.?[\\/])/i;

function mediaExtKind(target: string): "video" | "audio" | null {
  if (VIDEO_EXT.test(target)) return "video";
  if (AUDIO_EXT.test(target)) return "audio";
  return null;
}

export function mediaAt(line: string): { kind: "video" | "audio"; alt: string; src: string; remote: boolean } | null {
  let alt = "", raw = "";
  const m = line.match(IMAGE) || line.match(LINK);
  if (m) {
    alt = m[1].trim();
    raw = m[2].trim().replace(/^<(.+)>$/, "$1").trim();
  } else {
    const t = line.trim();
    if (!t) return null;
    if (t.startsWith("<") && t.endsWith(">")) raw = t.slice(1, -1).trim();
    else if (/^https:\/\//i.test(t) && !/\s/.test(t)) raw = t;
    else if (LOCAL_PATH.test(t) || (!/\s/.test(t) && /[\\/]/.test(t))) raw = t;
    else return null;
  }
  if (!raw) return null;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(raw) || /^data:/i.test(raw)) {
    if (!/^https:\/\//i.test(raw)) return null;
    try {
      const kind = mediaExtKind(new URL(raw).pathname);
      return kind ? { kind, alt, src: raw, remote: true } : null;
    } catch { return null; }
  }
  const kind = mediaExtKind(raw);
  return kind ? { kind, alt, src: raw, remote: false } : null;
}

export function imageAt(line: string): { alt: string; src: string } | null {
  const m = line.match(IMAGE); if (!m) return null;
  const src = m[2].trim().replace(/^<(.+)>$/, "$1").trim();
  if (!src || /^[a-z][a-z0-9+.-]*:\/\//i.test(src) || /^data:/i.test(src) || mediaExtKind(src) || DIAGRAM_EXT.test(src)) return null;
  return { alt: m[1].trim(), src };
}

// "![title](D:\path\flow.html)" on its own line: a diagram (self-contained HTML or SVG) an agent drew into its outputs.
const DIAGRAM_EXT = /\.(html?|svg)$/i;
export function diagramAt(line: string): { alt: string; src: string } | null {
  const m = line.match(IMAGE); if (!m) return null;
  const src = m[2].trim().replace(/^<(.+)>$/, "$1").trim();
  if (!src || /^[a-z][a-z0-9+.-]*:\/\//i.test(src) || !DIAGRAM_EXT.test(src)) return null;
  return { alt: m[1].trim(), src };
}
// In the chat a diagram is a figure inside the message, not a page: no frame, no title or eyebrow (the message says
// what it is), the message's own background (the diagram's paper takes that colour, so node fills still mask lines),
// never wider than it was drawn and never taller than CHAT_H. A big one (shrunk a lot) gets one quiet link to open it.
const CHAT_H = 320;
const fitStyle = (paper: string) => `<style>:root{color-scheme:dark;--color-paper:${paper}!important;--paper:${paper}!important}html,body{min-height:0!important;height:auto!important;overflow:hidden!important;background:transparent!important}body{display:block!important;margin:0!important;padding:0!important}.frame{max-width:none!important;width:100%!important}.eyebrow,h1,h2,.subtitle,.lede,.caption,figcaption,footer,.footer,.notes{display:none!important}.diagram-container{overflow:visible!important}svg{min-width:0!important;max-width:100%!important;width:100%!important;height:auto!important;display:block!important}</style>`;
/** The colour the message is drawn on, so the figure sits on it with no box of its own. */
function paperUnder(el: HTMLElement | null) {
  for (let n = el; n; n = n.parentElement) { const c = getComputedStyle(n).backgroundColor; if (c && c !== "transparent" && !/rgba\(.*,\s*0\)$/.test(c)) return c; }
  return "#111113";
}
function ChatDiagram({ alt, src }: { alt: string; src: string }) {
  const [raw, setRaw] = useState<{ kind: string; text: string } | null | undefined>(undefined);
  const [nat, setNat] = useState<{ w: number; h: number } | null>(null); // the drawing's own size (its viewBox)
  const [box, setBox] = useState(0);
  const [paper, setPaper] = useState("");
  const wrap = useRef<HTMLDivElement>(null), frame = useRef<HTMLIFrameElement>(null);
  useEffect(() => {
    let on = true; const api = (window as any).army?.chatImage;
    if (!api?.diagram) { setRaw(null); return; }
    api.diagram(src).then((d: { kind: string; text: string } | null) => { if (on) setRaw(d || null); }).catch(() => { if (on) setRaw(null); });
    return () => { on = false; };
  }, [src]);
  useEffect(() => {
    const el = wrap.current; if (!el) return;
    setPaper(paperUnder(el.parentElement));
    const ro = new ResizeObserver(() => setBox(el.clientWidth)); ro.observe(el); setBox(el.clientWidth);
    return () => ro.disconnect();
  }, [raw]);
  const doc = useMemo(() => {
    if (!raw || !paper) return "";
    const fit = fitStyle(paper);
    // diagram-design's dark paper is also written straight into SVG fills: give those the message colour too
    const text = raw.text.replace(/#2d3142(?![0-9a-f])/gi, paper);
    return raw.kind === "svg" ? `<!doctype html><html><head><meta charset="utf-8">${fit}</head><body>${text}</body></html>`
      : /<\/head>/i.test(text) ? text.replace(/<\/head>/i, fit + "</head>") : fit + text;
  }, [raw, paper]);
  // The drawing's size, cropped to what is actually drawn: page-style diagrams leave empty bands inside their
  // viewBox (room for a title, centering). Full-size background rects and dot grids do not count as drawing.
  const measure = () => {
    const d = frame.current?.contentDocument; const svg = d?.querySelector("svg") as SVGSVGElement | null; if (!svg) return;
    const vb = svg.viewBox?.baseVal;
    const box0 = svg.getBoundingClientRect();
    if (!box0.width || !box0.height) return;
    const vw = vb && vb.width ? vb.width : box0.width, vh = vb && vb.height ? vb.height : box0.height;
    const k = vw / box0.width; // viewBox units per CSS pixel
    let x1 = Infinity, y1 = Infinity, x2 = -Infinity, y2 = -Infinity;
    for (const el of Array.from(svg.querySelectorAll("rect, path, text, circle, ellipse, line, polyline, polygon, image, use, foreignObject"))) {
      if (el.closest("defs, marker, pattern, clipPath, mask, symbol")) continue;
      const r = el.getBoundingClientRect(); if (!r.width && !r.height) continue;
      if (el.tagName.toLowerCase() === "rect" && r.width * r.height >= box0.width * box0.height * 0.6) continue;
      x1 = Math.min(x1, r.left); y1 = Math.min(y1, r.top); x2 = Math.max(x2, r.right); y2 = Math.max(y2, r.bottom);
    }
    if (x1 < x2 && y1 < y2) {
      const pad = 12 * k;
      const cx = Math.max(0, (x1 - box0.left) * k - pad) + (vb ? vb.x : 0), cy = Math.max(0, (y1 - box0.top) * k - pad) + (vb ? vb.y : 0);
      const cw = Math.min(vw, (x2 - x1) * k + pad * 2), ch = Math.min(vh, (y2 - y1) * k + pad * 2);
      // crop only when it saves something worth it
      if (cw * ch < vw * vh * 0.97) {
        svg.setAttribute("viewBox", `${cx} ${cy} ${cw} ${ch}`);
        setNat(s => s && s.w === cw && s.h === ch ? s : { w: cw, h: ch });
        return;
      }
    }
    setNat(s => s && s.w === vw && s.h === vh ? s : { w: vw, h: vh });
  };
  const name = src.split(/[\\/]/).pop() || src;
  if (raw === null) return <p className="md-image-missing">Diagram not available: {alt || name}</p>;
  // Its own width, at most CHAT_H tall; CSS narrows it further to the message (the SVG scales with it).
  const w = nat ? Math.min(nat.w, nat.w * CHAT_H / nat.h) : 640;
  const big = !!nat && Math.min(w, box || w) < nat.w * 0.7;
  const open = () => void (window as any).army?.chatImage?.openDiagram(src);
  return (
    <div className="md-diagram" ref={wrap} style={{ width: w }}>
      {/* No scripts run in it; same origin only so the chat can read the drawing's size. */}
      {doc && <iframe ref={frame} title={alt || name} sandbox="allow-same-origin" srcDoc={doc} onLoad={measure}
        style={{ aspectRatio: nat ? `${nat.w} / ${nat.h}` : "4 / 1", opacity: nat ? 1 : 0 }} />}
      {big && <button type="button" className="md-diagram-open" onClick={open} title="Opens in your browser">Open full size</button>}
    </div>
  );
}
function ChatMedia({ kind, alt, src, remote }: { kind: "video" | "audio"; alt: string; src: string; remote: boolean }) {
  const [url, setUrl] = useState<string | null | undefined>(remote ? src : undefined);
  useEffect(() => {
    if (remote) { setUrl(src); return; }
    let on = true; const api = (window as any).army?.chatImage;
    if (!api?.media) { setUrl(null); return; }
    api.media(src).then((res: { url?: string } | null) => { if (on) setUrl(res?.url || null); }).catch(() => { if (on) setUrl(null); });
    return () => { on = false; };
  }, [src, remote]);
  const name = src.split(/[\\/]/).pop()?.split("?")[0] || src;
  if (!url) return <p className="md-image-missing">{url === undefined ? `Loading ${kind}` : `${kind === "video" ? "Video" : "Audio"} not available`}: {alt || name}</p>;
  return kind === "video"
    ? <video className="md-video" src={url} controls preload="metadata" title={alt || name} />
    : <audio className="md-audio" src={url} controls title={alt || name} />;
}
function ChatImage({ alt, src }: { alt: string; src: string }) {
  const [url, setUrl] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    let on = true; const api = (window as any).army?.chatImage;
    if (!api) { setUrl(null); return; }
    api.get(src).then((u: string | null) => { if (on) setUrl(u || null); }).catch(() => { if (on) setUrl(null); });
    return () => { on = false; };
  }, [src]);
  const name = src.split(/[\\/]/).pop() || src;
  if (!url) return <p className="md-image-missing">{url === undefined ? "Loading image" : "Image not available"}: {alt || name}</p>;
  return <button type="button" className="md-image" title={`${alt || name} · click to open`} onClick={() => void (window as any).army?.chatImage?.open(src)}><img src={url} alt={alt || name} /></button>;
}

// A table starts with a row of cells followed by a |---|---| line.
const cells = (line: string) => line.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map(c => c.trim());
const tableAt = (lines: string[], i: number) => lines[i].includes("|") && i + 1 < lines.length && /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(lines[i + 1]) && lines[i + 1].includes("|");

// One list item per entry, with the lines that belong under it (nested lists, code, paragraphs), already dedented.
// "1. Title" followed by "- detail" lines keeps the details under their number, also when they are not indented.
const MARK = /^(\s*)([-*•]|\d{1,3}[.)])\s+(.*)$/;
export type ListItem = { text: string; body: string[] };
export function takeList(lines: string[], at: number): { ordered: boolean; start: number; items: ListItem[]; next: number } {
  const head = MARK.exec(lines[at])!, base = head[1].length, ordered = /\d/.test(head[2]);
  const items: ListItem[] = []; let i = at, attached = false;
  const isOrdered = (s: string) => /\d/.test(s);
  while (i < lines.length) {
    const line = lines[i], m = MARK.exec(line);
    if (!line.trim()) {
      let n = i; while (n < lines.length && !lines[n].trim()) n++;
      if (n >= lines.length) { i = n; break; }
      const nm = MARK.exec(lines[n]), indent = /^\s*/.exec(lines[n])![0].length;
      if ((nm && indent < base + 2 && indent >= base - 1 && isOrdered(nm[2]) === ordered) || indent >= base + 2) { items[items.length - 1]?.body.push(""); i = n; continue; }
      break;
    }
    const indent = /^\s*/.exec(line)![0].length;
    if (m && indent < base + 2 && isOrdered(m[2]) === ordered) { if (indent < base - 1) break; items.push({ text: m[3], body: [] }); i++; continue; }
    if (!items.length) break;
    if (indent >= base + 2) { items[items.length - 1].body.push(line); i++; continue; }
    // Bullets at the same depth under a number, with the next number still to come: they belong to this one.
    if (m && ordered && indent >= base) {
      let n = i; while (n < lines.length && (!lines[n].trim() || (MARK.test(lines[n]) && !isOrdered(MARK.exec(lines[n])![2])) || /^\s{2,}\S/.test(lines[n]))) n++;
      const nm = n < lines.length ? MARK.exec(lines[n]) : null;
      if (attached || (nm && isOrdered(nm[2]) && parseInt(nm[2]) === parseInt(head[2]) + items.length)) {
        attached = true; items[items.length - 1].body.push("  " + line); i++; continue; }
    }
    break;
  }
  for (const it of items) {
    while (it.body.length && !it.body[it.body.length - 1].trim()) it.body.pop();
    const cut = Math.min(...it.body.filter(l => l.trim()).map(l => /^\s*/.exec(l)![0].length));
    if (Number.isFinite(cut)) it.body = it.body.map(l => l.slice(Math.min(cut, /^\s*/.exec(l)![0].length)));
  }
  return { ordered, start: ordered ? parseInt(head[2]) : 1, items, next: i };
}
const taskMark = (t: string) => t.replace(/^\[ \]\s+/, "☐ ").replace(/^\[[xX]\]\s+/, "☑ ");
const plainBody = (body: string[]) => body.every(l => l.trim() && !MARK.test(l) && !/^\s*(?:```|>|#{1,6}\s|\|)/.test(l) && !mediaAt(l) && !imageAt(l) && !diagramAt(l));

export function Markdown({ text }: { text: string }) { return <div className="md">{renderBlocks(text.replace(/\r\n/g, "\n").split("\n"))}</div>; }
function renderBlocks(lines: string[]): ReactNode[] {
  const blocks: ReactNode[] = [];
  let i = 0, n = 0;
  const key = () => `b${n++}`;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) { i++; continue; }
    const fence = line.match(/^\s*```\s*([\w#+.-]*)/);
    if (fence) {
      const body: string[] = []; i++;
      while (i < lines.length && !/^\s*```/.test(lines[i])) body.push(lines[i++]);
      i++;
      // Something to paste somewhere: the language on the left, a copy button on the right.
      const code = body.join("\n");
      blocks.push(<div className="md-code" key={key()}><div className="md-code-head"><span>{fence[1] || "code"}</span><CopyButton text={code} label="Copy code" showLabel /></div><pre><code>{code}</code></pre></div>); continue;
    }
    const media = mediaAt(line);
    if (media) { blocks.push(<ChatMedia key={key()} {...media} />); i++; continue; }
    const dia = diagramAt(line);
    if (dia) { blocks.push(<ChatDiagram key={key()} alt={dia.alt} src={dia.src} />); i++; continue; }
    const img = imageAt(line);
    if (img) { blocks.push(<ChatImage key={key()} alt={img.alt} src={img.src} />); i++; continue; }
    if (/^\s*([-*_])\s*(\1\s*){2,}$/.test(line)) { blocks.push(<hr key={key()} />); i++; continue; }
    if (tableAt(lines, i)) {
      const head = cells(lines[i]); i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) rows.push(cells(lines[i++]));
      const k = n;
      blocks.push(<div className="md-table" key={key()}><table>
        <thead><tr>{head.map((c, j) => <th key={j}>{inline(c, `th${k}-${j}`)}</th>)}</tr></thead>
        <tbody>{rows.map((r, y) => <tr key={y}>{head.map((_, j) => <td key={j}>{inline(r[j] || "", `td${k}-${y}-${j}`)}</td>)}</tr>)}</tbody>
      </table></div>);
      continue;
    }
    const h = line.match(/^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/);
    if (h) { blocks.push(<p key={key()} className={`md-h md-h${Math.min(4, h[1].length)}`}>{inline(h[2], `h${n}`)}</p>); i++; continue; }
    if (/^\s*>\s?/.test(line)) {
      const body: string[] = [];
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) body.push(lines[i++].replace(/^\s*>\s?/, ""));
      blocks.push(<blockquote key={key()}>{renderBlocks(body)}</blockquote>); continue;
    }
    if (MARK.test(line)) {
      const list = takeList(lines, i); i = list.next;
      const items = list.items.map((it, j) => <li key={j}>{plainBody(it.body) ? inline(taskMark([it.text, ...it.body.map(l => l.trim())].join(" ")), `l${n}-${j}`) : <>{inline(taskMark(it.text), `l${n}-${j}`)}{renderBlocks(it.body)}</>}</li>);
      blocks.push(list.ordered ? <ol key={key()} start={list.start}>{items}</ol> : <ul key={key()}>{items}</ul>); continue;
    }
    const para: string[] = [];
    while (i < lines.length && lines[i].trim() && !mediaAt(lines[i]) && !imageAt(lines[i]) && !diagramAt(lines[i]) && !/^\s*```/.test(lines[i]) && !/^\s{0,3}#{1,6}\s/.test(lines[i]) && !MARK.test(lines[i]) && !/^\s*>/.test(lines[i]) && !(para.length && tableAt(lines, i))) para.push(lines[i++]);
    const p = para.join("\n");
    const list = inlineList(p.replace(/\n/g, " "));
    if (list) {
      blocks.push(<Fragment key={key()}>{list.lead.trim() && <p>{inline(list.lead, `p${n}`)}</p>}<ol>{list.items.map((t, j) => <li key={j}>{inline(t, `il${n}-${j}`)}</li>)}</ol></Fragment>);
    } else blocks.push(<p key={key()}>{inline(p, `p${n}`)}</p>);
  }
  return blocks;
}

/** First sentence of a message, for collapsed rows. */
export function firstSentence(text: string, max = 180) {
  const flat = text.replace(/```[\s\S]*?```/g, " ").replace(/[#>*`]/g, "").replace(/\s+/g, " ").trim();
  const m = flat.match(/^.{20,}?[.!?:](?=\s|$)/);
  const s = m ? m[0] : flat;
  return s.length > max ? s.slice(0, max - 1).trimEnd() + "…" : s;
}
