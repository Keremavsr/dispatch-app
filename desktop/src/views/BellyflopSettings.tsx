import { useEffect, useState } from "react";
import { TALK_KEYS } from "../lib/talkKeys";
import { Button } from "../components/common";
import { ModelPicker } from "../components/ModelPicker";
import { labels } from "../lib/data";
import type { CustomTool } from "../lib/types";

type Settings = { pointer: "own" | "real"; speed: "slow" | "normal" | "fast"; typing: "careful" | "normal" | "fast"; vision: string; visionProvider: string; pictures: "vision" | "agent"; driver: "self" | "helper"; live: "off" | "on"; mic: "always" | "hold"; talkKey?: string; speak?: "off" | "on"; touch?: "pause" | "keep" | "stop"; goggles?: "off" | "auto" | "gpu" | "cpu"; helper: string; helperProvider: string };
type Goggles = { ready: boolean; busy: boolean; done: number; total: number; error: string };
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
  const [test, setTest] = useState<Test | null>(null);
  const [error, setError] = useState("");
  // The same provider and model lists as agent templates: Claude, Codex and every custom provider (one entry per model).
  const [models, setModels] = useState<Record<string, string[]>>({});
  const [locals, setLocals] = useState<{ id: string; name: string; model: string; group?: string }[]>([]);
  useEffect(() => {
    army().bellyflop?.get().then((r: { settings: Settings }) => setS(r.settings)).catch((e: Error) => setError(e.message));
    army().templates.list().then((r: any) => { setModels(r.models || {}); setLocals(r.localProviders || []); }).catch(() => {});
  }, []);
  const [goggles, setGoggles] = useState<Goggles | null>(null);
  const askGoggles = (action: "status" | "download" | "remove") => army().bellyflop.goggles(action)
    // the download switches it on when it ends and removing switches it off, so read the settings again too
    .then(async (g: Goggles) => { setGoggles(g); if (!g.busy) setS((await army().bellyflop.get()).settings); })
    .catch((e: Error) => setError(String(e.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, "")));
  useEffect(() => { askGoggles("status"); }, []);
  useEffect(() => {
    if (!goggles?.busy) return;
    const t = setTimeout(() => askGoggles("status"), 500);
    return () => clearTimeout(t);
  }, [goggles]);
  const save = (patch: Partial<Settings>) => { setError(""); army().bellyflop.set(patch).then(setS).catch((e: Error) => setError(String(e.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, ""))); };
  const runTest = async () => {
    if (!s?.vision) return;
    setTest({ busy: true });
    try { const r = await army().bellyflop.test(s.vision, s.visionProvider); setTest({ text: r.text, ms: r.ms, name: r.name }); }
    catch (e) { setTest({ error: String((e as Error).message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, "") }); }
  };
  if (!s) return <p className="page-lead">{error || "Loading…"}</p>;
  const providers = [{ id: "claude", name: labels.claude }, { id: "codex", name: labels.codex }, ...locals.map(p => ({ id: p.id, name: p.name, group: p.group }))];
  // Saved as 'claude' / 'codex' or the custom provider's name; the picker names a custom model local:<model>.
  const toChoice = (provider: string, model: string) => provider === "claude" || provider === "codex" ? { provider, model } : { provider: "local:" + encodeURIComponent(model), model };
  const fromChoice = (v: { provider: string; model: string }) => v.provider.startsWith("local:")
    ? { provider: locals.find(l => l.id === v.provider)?.group || locals.find(l => l.id === v.provider)?.name || "", model: v.model }
    : { provider: v.provider, model: v.model || (models[v.provider] || [""])[0] };
  const suggested = locals.find(l => l.model === SUGGESTED);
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
        {(s.driver === "helper" || s.live === "on") && <div className="setting-row">
          <div><b>Helper</b><p>Any of your providers, with only Bellyflop's tools. Claude Haiku did a whole Notepad job for under a cent in our tests; slow providers make every step slow.</p></div>
          <div className="bf-picker"><ModelPicker label="Helper model" value={toChoice(s.helperProvider, s.helper)} providers={providers} models={models} onChange={v => { const c = fromChoice(v); if (c.model) save({ helperProvider: c.provider, helper: c.model }); }} /></div>
        </div>}
      </section>
      <section className="settings-group">
        <h2 className="label">Live mode</h2>
        <div className="setting-row">
          <div><b>Live mode</b><p>Press Ctrl+Alt+B anywhere and a strip opens at the top of the screen and keeps listening. Say a job and the helper agent above starts it; say more while it works ("and also…") and it takes that in at its next step, without stopping. Say "dur" or "stop" to stop. Esc and moving your mouse still stop it too.</p></div>
          <select aria-label="Live mode" value={s.live || "off"} onChange={e => save({ live: e.target.value as Settings["live"] })}>
            <option value="off">Off</option>
            <option value="on">On (Ctrl+Alt+B)</option>
          </select>
        </div>
        {s.live === "on" && <div className="setting-row">
          <div><b>Microphone</b><p>Always on: it listens the whole time the strip is open and sends a sentence when you pause. Hold to talk: it listens only while you hold the talk key and sends when you let go.</p></div>
          <select aria-label="Microphone" value={s.mic || "always"} onChange={e => save({ mic: e.target.value as Settings["mic"] })}>
            <option value="always">Always on</option>
            <option value="hold">Hold a key to talk</option>
          </select>
        </div>}
        {s.live === "on" && <div className="setting-row">
          <div><b>Speak answers</b><p>Reads the short answers aloud with the computer's own voice (free, nothing is sent anywhere). They are always written on the strip too.</p></div>
          <select aria-label="Speak answers" value={s.speak || "off"} onChange={e => save({ speak: e.target.value as "off" | "on" })}>
            <option value="off">Off</option>
            <option value="on">On</option>
          </select>
        </div>}
        {s.live === "on" && s.mic === "hold" && <div className="setting-row">
          <div><b>Talk key</b><p>The key you hold to talk. Holding it never stops what Bellyflop is doing.</p></div>
          <select aria-label="Talk key" value={s.talkKey || "0xA3"} onChange={e => save({ talkKey: e.target.value })}>
            {Object.entries(TALK_KEYS).map(([v, n]) => <option key={v} value={v}>{n}</option>)}
          </select>
        </div>}
      </section>
      <section className="settings-group">
        <h2 className="label">goggles</h2>
        <div className="setting-row">
          <div><b>Our own model</b><p>Image editors, game engines and games show Windows almost none of their buttons. goggles finds them in the window's picture, so the agent can click them by number. We trained this small model ourselves. It runs on this computer and sends nothing anywhere.</p>
            <p role="status">{goggles?.busy ? `Downloading: ${Math.round(goggles.done / 1e6)} of ${Math.round(goggles.total / 1e6)} MB.` : goggles?.error ? goggles.error : goggles?.ready ? "Downloaded, 154 MB on disk." : "Not downloaded. The download is 140 MB."}</p></div>
          <Button className="secondary" disabled={!goggles || goggles.busy} onClick={() => askGoggles(goggles?.ready ? "remove" : "download")}>{goggles?.busy ? `${Math.floor(goggles.done / goggles.total * 100)}%` : goggles?.ready ? "Remove" : goggles?.error ? "Try again" : "Download"}</Button>
        </div>
        <div className="setting-row">
          <div><b>Run it on</b><p>{goggles?.ready ? "" : "Download the model first. "}Graphics card: any card with DirectX 12 (NVIDIA, AMD or Intel), uses about 300 MB of its memory and reads a screen in about 0.15 seconds (measured on an RTX 3070 Ti). Processor: needs no graphics card, about 1.3 seconds. Automatic uses the graphics card when it can.</p></div>
          <select aria-label="Run goggles on" value={s.goggles || "off"} disabled={!goggles?.ready} onChange={e => save({ goggles: e.target.value as Settings["goggles"] })}>
            <option value="off">Off</option>
            <option value="auto">Automatic</option>
            <option value="gpu">Graphics card</option>
            <option value="cpu">Processor</option>
          </select>
        </div>
      </section>
      <section className="settings-group">
        <h2 className="label">Pictures</h2>
        <div className="setting-row">
          <div><b>Image model</b><p>When the list is not enough (a video, a game, an icon without a name), this model looks at the picture and the agent only gets its short text answer, so your main agent never pays for pictures. Choose one that reads pictures{suggested ? <>; on {suggested.group || suggested.name}, <b>{SUGGESTED}</b> is quick and accurate</> : null}. If it cannot, Dispatch tells you while Bellyflop works.</p></div>
          <select aria-label="Image model on" value={s.vision ? "on" : ""} onChange={e => { setTest(null); save(e.target.value ? (suggested ? { visionProvider: suggested.group || suggested.name, vision: suggested.model } : { visionProvider: "claude", vision: "claude-haiku-5-5" }) : { vision: "", visionProvider: "" }); }}>
            <option value="">None: the agent looks itself</option>
            <option value="on">An image model</option>
          </select>
        </div>
        {s.vision && <div className="setting-row">
          <div><b>Which model</b><p>Claude and Codex look through their apps on your sign-in; custom providers use the key you saved under Providers.</p></div>
          <div className="bf-picker"><ModelPicker label="Image model" value={toChoice(s.visionProvider, s.vision)} providers={providers} models={models} onChange={v => { const c = fromChoice(v); if (c.model) { setTest(null); save({ visionProvider: c.provider, vision: c.model }); } }} /></div>
        </div>}
        {s.vision && <div className="setting-row">
          <div><b>Try the image model</b><p>{test?.busy ? "Sending a picture of this window…" : test?.error ? test.error : test?.text ? `${test.name || s.vision}, ${((test.ms || 0) / 1000).toFixed(1)} s: “${test.text}”` : "Sends a picture of this window and asks what it shows."}</p></div>
          <Button className="secondary" disabled={!!test?.busy} onClick={runTest}>{test?.busy ? "Testing…" : "Test"}</Button>
        </div>}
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
        <div className="setting-row">
          <div><b>When you touch the mouse or keyboard</b><p>Esc always stops the job. Holding a push-to-talk key or a mouse side button in a voice chat never counts.</p></div>
          <select aria-label="When you touch the mouse or keyboard" value={s.touch || "pause"} onChange={e => save({ touch: e.target.value as Settings["touch"] })}>
            <option value="pause">Pause, then carry on</option>
            <option value="keep">Keep going</option>
            <option value="stop">Stop the job</option>
          </select>
        </div>
      </section>
      {error && <p className="tpl-error">{error}</p>}
    </div>
  );
}

/** Bellyflop's rail icon: the diver belly-flopping into water (same as the bellyflop repo). */
export const BELLYFLOP_RAIL_ICON = "./tools/bellyflop.png";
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
