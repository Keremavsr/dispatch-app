import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { TALK_KEYS } from "../lib/talkKeys";
import { Dictation, joinSpoken } from "../voice/dictation";
import { Visualizer } from "../voice/Visualizer";
import "./bellyflop-live.css";

type Live = { listen?: boolean; mic?: "always" | "hold"; key?: string; speak?: boolean; talk?: boolean; job?: string; doing?: string; queued?: string; done?: string; error?: string; note?: string };
type Bubble = { id: number; text: string; tone: "done" | "error" | "info" | "think" };
const army = () => (window as any).army;
/** Quiet this long after speaking = the sentence is over and goes to the job. */
const SENTENCE_MS = 1300;
/** The pill never gets wider than this; longer text wraps and the pill grows down. */
const MAX_W = () => Math.min(560, window.innerWidth - 24);

/**
 * Bellyflop's live mode at the top of the screen: a pill only as wide as what it says (listening, what you say,
 * what it does), and answers in a bubble just below it that leaves on its own.
 */
export function BellyflopLive() {
  const [heard, setHeard] = useState("");
  const [line, setLine] = useState("Listening");
  const [busy, setBusy] = useState(false);
  const [queued, setQueued] = useState(0);
  const [analyser, setAnalyser] = useState<AnalyserNode | null>(null);
  const [bubble, setBubble] = useState<Bubble | null>(null);
  const [leaving, setLeaving] = useState(false);
  const [size, setSize] = useState<{ w: number; h: number; wrap: boolean } | null>(null);
  const dict = useRef<Dictation | null>(null);
  const said = useRef("");
  const tick = useRef(0);
  const hold = useRef(false);
  const keyName = useRef("Right Ctrl");
  const speakOn = useRef(false);
  // the computer's own voice (Windows and macOS have one built in): free and offline
  const aloud = (text: string) => {
    if (!speakOn.current || !("speechSynthesis" in window)) return;
    const u = new SpeechSynthesisUtterance(text.slice(0, 300));
    u.lang = /[çğışöüÇĞİŞÖÜ]/.test(text) ? "tr-TR" : document.documentElement.lang || "tr-TR";
    speechSynthesis.cancel(); speechSynthesis.speak(u);
  };
  const timers = useRef<number[]>([]);
  const measure = useRef<HTMLDivElement>(null);
  const measureWrap = useRef<HTMLDivElement>(null);
  const bubbleRef = useRef<HTMLDivElement>(null);

  // ms 0: stays until the next bubble replaces it (the "thinking" one, while a job runs).
  const say = (text: string, tone: Bubble["tone"], ms: number) => {
    timers.current.forEach(clearTimeout);
    setLeaving(false);
    setBubble({ id: Date.now(), text, tone });
    timers.current = ms ? [window.setTimeout(() => setLeaving(true), ms), window.setTimeout(() => setBubble(null), ms + 420)] : [];
  };

  const quiet = () => { window.clearInterval(tick.current); dict.current?.cancel(); dict.current = null; setAnalyser(null); setHeard(""); said.current = ""; };
  const listen = async (pushToTalk = false) => {
    quiet();
    const mic = await army().voice.status().then((s: { mic: string }) => s.mic).catch(() => "");
    const d = new Dictation({
      partial: t => setHeard(said.current + joinSpoken(said.current, t)),
      commit: t => { said.current += joinSpoken(said.current, t); setHeard(said.current); },
      error: m => say(/not installed/i.test(m) ? "Voice typing is not installed (Settings, Voice)." : "The voice engine stopped: " + m, "error", 6000),
    }, mic);
    dict.current = d;
    try { await d.start(); setAnalyser(d.analyser); }
    catch (e) { say("Microphone: " + String(e), "error", 6000); return; }
    if (pushToTalk) return; // push to talk: what was said goes out when the key is let go
    // A sentence goes out once the user has been quiet a moment, not at every short pause.
    tick.current = window.setInterval(() => {
      const text = said.current.trim();
      if (!text || dict.current !== d || d.quiet().ms < SENTENCE_MS) return;
      said.current = ""; setHeard("");
      army().bellyflop.said(text);
    }, 200);
  };
  const release = async () => {
    const d = dict.current; if (!d) return;
    await d.stop();
    const text = said.current.trim();
    quiet();
    if (text) army().bellyflop.said(text);
  };

  useEffect(() => {
    for (const el of [document.documentElement, document.body]) el.style.background = "transparent";
    const off = army().on("bellyflop-live", (p: Live) => {
      if (p.listen === true) { hold.current = p.mic === "hold"; keyName.current = TALK_KEYS[p.key || "0xA3"] || "Right Ctrl"; speakOn.current = !!p.speak; quiet(); setLine(hold.current ? `Hold ${keyName.current} to talk` : "Listening"); if (!hold.current) void listen(); }
      if (p.listen === false) quiet();
      if (p.talk === true && hold.current) void listen(true);
      if (p.talk === false && hold.current) void release();
      if (p.job) { setBusy(true); setQueued(0); setLine(p.job); say("Thinking…", "think", 0); }
      if (p.doing) setLine(p.doing);
      if (p.queued) { setQueued(q => q + 1); say("Got it, adding: " + p.queued, "think", 0); }
      if (p.done) { setBusy(false); setQueued(0); setLine(hold.current ? `Hold ${keyName.current} to talk` : "Listening"); say(p.done, "done", 7000); aloud(p.done); }
      if (p.error) { setBusy(false); setLine(hold.current ? `Hold ${keyName.current} to talk` : "Listening"); say(p.error, "error", 7000); }
      if (p.note) say(p.note, "info", 3500);
    });
    let over = false;
    const move = (e: MouseEvent) => {
      const now = !!(document.elementFromPoint(e.clientX, e.clientY) as HTMLElement | null)?.closest(".bf-live, .bf-live-bubble");
      if (now !== over) { over = now; army().bellyflop.liveMouse?.(now); }
    };
    const leave = () => { if (over) { over = false; army().bellyflop.liveMouse?.(false); } };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseleave", leave);
    army().bellyflop.liveReady();
    return () => { off(); quiet(); timers.current.forEach(clearTimeout); document.removeEventListener("mousemove", move); document.removeEventListener("mouseleave", leave); };
  }, []);

  const text = heard || line;
  // The pill is as wide as its text; it glides to a new width instead of jumping.
  // (measured on every size change of a hidden copy, so a late web font or a new word never cuts the text)
  // Text longer than one line does not get cut: the pill grows down to fit it (up to six lines, newest words shown).
  useLayoutEffect(() => {
    const one = measure.current, many = measureWrap.current; if (!one || !many) return;
    const fit = () => {
      const w = Math.ceil(one.getBoundingClientRect().width) + 2;
      const wrap = w > MAX_W();
      setSize({ w: Math.min(w, MAX_W()), h: wrap ? Math.ceil(many.getBoundingClientRect().height) : 40, wrap });
    };
    fit();
    const ro = new ResizeObserver(fit); ro.observe(one); ro.observe(many);
    return () => ro.disconnect();
  }, []);
  useLayoutEffect(() => {
    const one = measure.current, many = measureWrap.current; if (!one || !many) return;
    const w = Math.ceil(one.getBoundingClientRect().width) + 2, wrap = w > MAX_W();
    setSize({ w: Math.min(w, MAX_W()), h: wrap ? Math.ceil(many.getBoundingClientRect().height) : 40, wrap });
  }, [text, queued, analyser]);
  // A wrapped bubble would keep the empty space at the end of its lines: shrink it to its longest line.
  useLayoutEffect(() => {
    const el = bubbleRef.current; if (!el) return;
    el.style.width = "";
    const range = document.createRange(); range.selectNodeContents(el);
    const lines = Array.from(range.getClientRects());
    if (lines.length < 2) return;
    const left = Math.min(...lines.map(r => r.left)), right = Math.max(...lines.map(r => r.right));
    const pad = parseFloat(getComputedStyle(el).paddingLeft) + parseFloat(getComputedStyle(el).paddingRight) + 2;
    el.style.width = Math.ceil(right - left + pad) + "px";
  }, [bubble?.id]);

  const inner = <>
    <img className="bf-live-icon" src="./tools/bellyflop.png" alt="" />
    {analyser && <span className="bf-live-wave"><Visualizer analyser={analyser} width={40} height={16} /></span>}
    <span className={"bf-live-text" + (heard ? " heard" : "")}><span>{text}</span></span>
    {queued > 0 && <span className="bf-live-queue" title="Said while it works; it takes these in without stopping">+{queued}</span>}
    <button className="bf-live-close" onClick={() => army().bellyflop.liveClose()} aria-label="Hide live mode (Ctrl+Alt+B)" title="Hide (Ctrl+Alt+B)">
      <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round"><path d="M6 6l12 12M18 6L6 18" /></svg>
    </button>
  </>;

  return <div className="bf-live-stage">
    <div className="bf-live-measure" ref={measure} aria-hidden="true">{inner}</div>
    <div className="bf-live-measure wrap" ref={measureWrap} aria-hidden="true">{inner}</div>
    <div className={"bf-live" + (busy ? " busy" : "") + (size?.wrap ? " wrap" : "")} style={size ? { width: size.w, height: size.h } : undefined}>{inner}</div>
    {/* the slot opens and closes its height smoothly, so the bubble slides in and out instead of popping */}
    <div className={"bf-live-slot" + (bubble && !leaving ? " open" : "")}>
      <div className="bf-live-slot-in">
        {bubble && <div key={bubble.id} ref={bubbleRef} className={`bf-live-bubble ${bubble.tone}`}>{bubble.tone === "think" && <span className="bf-live-spin" aria-hidden="true" />}{bubble.text}</div>}
      </div>
    </div>
  </div>;
}
