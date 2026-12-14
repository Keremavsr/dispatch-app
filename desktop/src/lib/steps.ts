// What an agent does during a turn, as the chat shows it: thinking, text between tool calls, and tool calls as rows
// ("Edited App.tsx", "Ran npm test") that show they are running, then their result. The steps come from the agent's
// own transcript (electron/activity.cjs); a tool's result arrives later as { id, ok, output } and is merged into its step.

export type ToolAct = "edit" | "write" | "run" | "read" | "list" | "search" | "web" | "agent" | "todo" | "ask" | "other";
export type StepDetail = { path?: string; command?: string; diff?: string; added?: number; removed?: number; query?: string; url?: string; text?: string };
export type StepResult = { id: string; ok: boolean; output?: string };
export type Step = {
  kind: "thinking" | "tool" | "text";
  text: string;
  id?: string;
  tool?: string;
  act?: ToolAct;
  target?: string;
  detail?: StepDetail;
  result?: { ok: boolean; output?: string };
};
export type StepState = "running" | "done" | "error";

/** Results matched to their steps by id; a result for a step no longer kept is dropped. */
export function applyResults(steps: Step[], results?: StepResult[]): Step[] {
  if (!results?.length) return steps;
  const byId = new Map(results.map(r => [r.id, r]));
  return steps.map(s => {
    const r = s.id ? byId.get(s.id) : undefined;
    return r ? { ...s, result: { ok: r.ok, output: r.output } } : s;
  });
}

/**
 * Whether a tool step is still running. A step with a result is over. Without one: once the turn is over, it is too;
 * a step with an id waits for its result (the agent's CLI writes one); a step without an id (Antigravity writes none)
 * is running only while nothing came after it.
 */
export function stepState(steps: Step[], index: number, live: boolean): StepState {
  const s = steps[index];
  if (s.result) return s.result.ok ? "done" : "error";
  if (!live) return "done";
  if (s.id) return "running";
  return index === steps.length - 1 ? "running" : "done";
}

// Reads, listings and searches are small and come in runs: two or more in a row show as one row ("Read 3 files,
// searched 2 patterns") that opens to the single steps.
const LOOKS: ToolAct[] = ["read", "list", "search"];
export type StepItem = { type: "step"; index: number } | { type: "group"; indexes: number[] };
export function groupSteps(steps: Step[]): StepItem[] {
  const out: StepItem[] = [];
  let run: number[] = [];
  const flush = () => {
    if (run.length > 1) out.push({ type: "group", indexes: run });
    else if (run.length === 1) out.push({ type: "step", index: run[0] });
    run = [];
  };
  steps.forEach((s, i) => {
    if (s.kind === "tool" && s.act && LOOKS.includes(s.act)) { run.push(i); return; }
    flush();
    out.push({ type: "step", index: i });
  });
  flush();
  return out;
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
/** "Read 3 files, searched 2 patterns" for a group of look-up steps (Turkish: "3 dosya okudu, 2 desen aradı"). */
export function groupLabel(steps: Step[], lang: "en" | "tr" = "en"): string {
  const count = (act: ToolAct) => steps.filter(s => s.act === act).length;
  const parts: string[] = [];
  const read = count("read"), search = count("search"), list = count("list");
  if (lang === "tr") {
    if (read) parts.push(`${read} dosya okudu`);
    if (search) parts.push(`${search} desen aradı`);
    if (list) parts.push(`${list} klasör listeledi`);
    return parts.join(", ");
  }
  if (read) parts.push(`read ${plural(read, "file", "files")}`);
  if (search) parts.push(`searched ${plural(search, "pattern", "patterns")}`);
  if (list) parts.push(`listed ${plural(list, "folder", "folders")}`);
  const text = parts.join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}
// The row words in Turkish. The page's own translation (lib/i18n) swaps whole strings and "Read" is a button there,
// so the rows translate themselves and opt out of it.
const STEP_TR: Record<string, string> = {
  Edited: "Düzenledi", Wrote: "Yazdı", Ran: "Çalıştırdı", Read: "Okudu", Listed: "Listeledi", Searched: "Aradı", Fetched: "Getirdi",
  "Searched the web": "Web'de aradı", "Started an agent": "Ajan başlattı", "Updated the plan": "Planı güncelledi", "Asked you": "Sana sordu",
  Failed: "Başarısız", Running: "Çalışıyor",
};
export const stepWord = (word: string, lang: "en" | "tr" = "en") => lang === "tr" ? STEP_TR[word] || word : word;

export const baseName = (p: string) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;
const humanTool = (name = "") => {
  const short = name.replace(/^mcp__([^_]+(?:_[^_]+)*)__/, "").replace(/[_-]+/g, " ").trim();
  return short ? short.charAt(0).toUpperCase() + short.slice(1) : "Tool";
};
const webTarget = (u: string) => { try { const x = new URL(u); return x.hostname.replace(/^www\./, "") + (x.pathname.length > 1 ? x.pathname : ""); } catch { return u; } };

/** The row's words: a verb ("Edited", "Ran") and what it touched (a file name, the command), shown in code style. */
export function describeStep(s: Step): { verb: string; target: string; full: string } {
  const target = s.target || "";
  const full = s.detail?.path || s.detail?.command || s.detail?.url || target;
  switch (s.act) {
    case "edit": return { verb: "Edited", target: target.split(", ").map(baseName).join(", "), full };
    case "write": return { verb: "Wrote", target: baseName(target), full };
    case "run": return { verb: "Ran", target: target.split(/\r?\n/)[0], full };
    case "read": return { verb: "Read", target: baseName(target), full };
    case "list": return { verb: "Listed", target: baseName(target) || ".", full };
    case "search": return { verb: "Searched", target, full: s.detail?.path ? `${target} in ${s.detail.path}` : target };
    case "web": return s.detail?.url ? { verb: "Fetched", target: webTarget(s.detail.url), full } : { verb: "Searched the web", target, full };
    case "agent": return { verb: "Started an agent", target, full: target };
    case "todo": return { verb: "Updated the plan", target: "", full: "" };
    case "ask": return { verb: "Asked you", target, full: target };
    case "other": return { verb: humanTool(s.tool), target, full };
  }
  // Steps from an older engine: "Bash · npm test".
  const cut = s.text.indexOf(" · ");
  return cut > 0 ? { verb: s.text.slice(0, cut), target: s.text.slice(cut + 3), full: s.text.slice(cut + 3) } : { verb: s.text, target: "", full: "" };
}

/** Is there anything to open under the row? */
export const hasDetail = (s: Step) => !!(s.detail?.diff || s.detail?.command || s.detail?.text || s.result?.output);

/** Diff text as lines with their kind, for colouring: "+" added, "-" removed, "@@" a gap between hunks. */
export function diffLines(diff: string): { kind: "add" | "del" | "gap" | "same"; text: string }[] {
  return diff.split("\n").map(line =>
    line.startsWith("@@") ? { kind: "gap" as const, text: line.length > 2 ? line : "⋯" }
      : line.startsWith("+") ? { kind: "add" as const, text: line.slice(1) }
        : line.startsWith("-") ? { kind: "del" as const, text: line.slice(1) }
          : { kind: "same" as const, text: line.startsWith(" ") ? line.slice(1) : line });
}
