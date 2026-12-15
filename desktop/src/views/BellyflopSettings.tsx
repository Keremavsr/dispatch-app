import { useEffect, useState } from "react";
import { Button } from "../components/common";
import type { CustomTool } from "../lib/types";
import bellyflopSvg from "../../public/tools/bellyflop.svg?raw";

type Settings = { pointer: "own" | "real"; speed: "slow" | "normal" | "fast"; typing: "careful" | "normal" | "fast"; vision: string; visionProvider: string; pictures: "vision" | "agent"; driver: "self" | "helper"; helper: string };
type Model = { model: string; name: string; group: string; local: boolean };
type Test = { busy?: boolean; text?: string; error?: string; ms?: number; name?: string };
const army = () => (window as any).army;
// Tested on Evren (2026-12): reads pictures and gives accurate click spots in about 3 seconds.
const SUGGESTED = "qwen3.8-flash-next";

/**
 * Bellyflop's screen under Tools. Settings are saved to ~/.dispatch/bellyflop.json; bellyflop.exe rereads that file
 * before every step, so each change reaches agents that are already working.
 */
export function BellyflopSettings() {
  const [s, setS] = useState<Settings | null>(null);
  const [models, setModels] = useState<Model[]>([]);
  const [test, setTest] = useState<Test | null>(null);
  const [error, setError] = useState("");
  useEffect(() => { army().bellyflop?.get().then((r: { settings: Settings; models: Model[] }) => {
    const p = r.settings.visionProvider || r.models.find(m => m.model === r.settings.vision)?.group || "";
    setS({ ...r.settings, visionProvider: p }); setModels(r.models);
  }).catch((e: Error) => setError(e.message)); }, []);
  const provider = s?.visionProvider || "";
  const save = (patch: Partial<Settings>) => { setError(""); army().bellyflop.set(patch).then(setS).catch((e: Error) => setError(e.message)); };
  const runTest = async () => {
    if (!s?.vision) return;
    setTest({ busy: true });
    try { const r = await army().bellyflop.test(s.vision, s.visionProvider); setTest({ text: r.text, ms: r.ms, name: r.name }); }
    catch (e) { setTest({ error: String((e as Error).message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, "") }); }
  };
  if (!s) return <p className="page-lead">{error || "Loading…"}</p>;
  const groups = Array.from(new Set(models.map(m => m.group)));
  const mine = models.filter(m => m.group === provider);
  return (
    <div className="bf-settings">
      <p className="page-lead">Bellyflop lets an agent use this computer. It reads windows as a short text list, so the agent rarely needs a picture. Changes here reach agents at their next step, even mid-task.</p>
      <section className="settings-group">
        <h2 className="label">Who drives</h2>
        <div className="setting-row">
          <div><b>Who does the steps</b><p>A computer job takes many small steps (read, click, type), and each one is a call to the model. Hand them to a cheaper helper and an expensive agent like Opus only sends the job once and reads the one-line report.</p></div>
          <select aria-label="Who does the steps" value={s.driver} onChange={e => save({ driver: e.target.value as Settings["driver"] })}>
            <option value="self">The agent itself</option>
            <option value="helper">A helper agent (cheaper)</option>
          </select>
        </div>
        {s.driver === "helper" && <div className="setting-row">
          <div><b>Helper model</b><p>Runs on Claude Code with only Bellyflop's tools. Haiku did a whole Notepad job for under a cent in our tests.</p></div>
          <select aria-label="Helper model" value={s.helper} onChange={e => save({ helper: e.target.value })}>
            <option value="claude-haiku-5-5">Claude Haiku 5.5</option>
            <option value="claude-sonnet-5-5">Claude Sonnet 5.5</option>
          </select>
        </div>}
      </section>
      <section className="settings-group">
        <h2 className="label">Pictures</h2>
        <div className="setting-row bf-vision">
          <div><b>Image model</b><p>When the list is not enough (a video, a game, an icon without a name), this model looks at the picture and the agent only gets its short text answer, so your main agent never pays for pictures. Choose one that reads pictures{models.some(m => m.model === SUGGESTED) ? <>; on Evren, <b>{SUGGESTED}</b> is quick and accurate</> : null}. If it cannot, Dispatch tells you while Bellyflop works.</p></div>
          <div className="bf-model">
            <label className="field">Provider<select aria-label="Image provider" value={provider} onChange={e => { setTest(null); const p = e.target.value; save({ visionProvider: p, vision: models.find(m => m.group === p)?.model || "" }); }}>
              <option value="">None: the agent looks itself</option>
              {groups.map(g => <option key={g} value={g}>{g}</option>)}
            </select></label>
            {provider && <label className="field">Model<select aria-label="Image model" value={s.vision} onChange={e => { setTest(null); save({ vision: e.target.value, visionProvider: provider }); }}>
              {mine.map(m => <option key={m.model} value={m.model}>{m.model}{m.model === SUGGESTED ? " (suggested)" : ""}</option>)}
            </select></label>}
          </div>
        </div>
        {s.vision && <div className="setting-row">
          <div><b>Try the image model</b><p>{test?.busy ? "Sending a picture of this window…" : test?.error ? test.error : test?.text ? `${test.name || s.vision}, ${((test.ms || 0) / 1000).toFixed(1)} s: “${test.text}”` : "Sends a picture of this window and asks what it shows."}</p></div>
          <Button className="secondary" disabled={!!test?.busy} onClick={runTest}>{test?.busy ? "Testing…" : "Test"}</Button>
        </div>}
        {models.length === 0 && <div className="setting-row"><div><b>No custom AI providers yet</b><p>Add one under Providers (Evren, OpenRouter, a local server). Until then the agent looks at pictures itself.</p></div></div>}
        <div className="setting-row">
          <div><b>Pictures</b><p>Who sees a picture when the agent asks for one.</p></div>
          <select aria-label="Pictures" value={s.vision ? s.pictures : "agent"} disabled={!s.vision} onChange={e => save({ pictures: e.target.value as Settings["pictures"] })}>
            <option value="vision">Only the image model</option>
            <option value="agent">The agent too</option>
          </select>
        </div>
      </section>
      <section className="settings-group">
        <h2 className="label">Pointer</h2>
        <div className="setting-row">
          <div><b>Whose pointer</b><p>Bellyflop's own orange pointer glides to each target and your pointer stays where you left it; the real one only visits for the instant of a click. Or let it move your pointer.</p></div>
          <select aria-label="Pointer" value={s.pointer} onChange={e => save({ pointer: e.target.value as Settings["pointer"] })}>
            <option value="own">Its own pointer</option>
            <option value="real">Move my pointer</option>
          </select>
        </div>
        <div className="setting-row">
          <div><b>Pointer speed</b><p>How fast the pointer travels to each target.</p></div>
          <select aria-label="Pointer speed" value={s.speed} onChange={e => save({ speed: e.target.value as Settings["speed"] })}>
            <option value="slow">Slow, easy to follow</option>
            <option value="normal">Normal</option>
            <option value="fast">Fast</option>
          </select>
        </div>
        <div className="setting-row">
          <div><b>Typing</b><p>Some apps drop letters when typing is too fast. Bellyflop checks every field after typing and fixes it when it can.</p></div>
          <select aria-label="Typing" value={s.typing} onChange={e => save({ typing: e.target.value as Settings["typing"] })}>
            <option value="careful">Careful</option>
            <option value="normal">Normal</option>
            <option value="fast">Fast</option>
          </select>
        </div>
        <div className="setting-row"><div><b>Taking over</b><p>Move your mouse, press a key or press Esc while Bellyflop works and it stops at once. The agent is told you took over and waits for you.</p></div></div>
      </section>
      {error && <p className="tpl-error">{error}</p>}
    </div>
  );
}

/** Bellyflop's rail icon: its mark in the accent color (the plain svg has no fill, so it would draw black). */
export const BELLYFLOP_RAIL_ICON = "data:image/svg+xml;utf8," + encodeURIComponent(bellyflopSvg.replace("<svg ", '<svg fill="#FF5A1F" '));
const WINDOWS = typeof navigator !== "undefined" && /Win/i.test(navigator.platform);

/** On Windows builds that carry bellyflop.exe, Bellyflop sits on the left rail with the tool pages (it can be dragged into folders like them). */
export function useBellyflopRail(): CustomTool | null {
  const [built, setBuilt] = useState(false);
  useEffect(() => { if (WINDOWS) army()?.mcpStatus?.().then((s: Record<string, boolean>) => setBuilt(!!s?.bellyflop)).catch(() => {}); }, []);
  return built ? { id: "bellyflop", name: "Bellyflop", page: "builtin", pageUrl: "builtin:bellyflop", command: "", cwd: "", note: "", autostart: false, agents: false, terminal: "", log: "", running: true, exitCode: null, startedAt: null } : null;
}

export function BellyflopPage() {
  return (
    <div className="page prov-page tools-page">
      <div className="view-heading"><h1>Bellyflop</h1><span className="grow" /></div>
      <div className="prov-list bf-list"><BellyflopSettings /></div>
    </div>
  );
}
