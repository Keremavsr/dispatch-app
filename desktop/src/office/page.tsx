// The office as a page of its own inside the native window (native/src/ui/web.rs). The window makes this page only when a
// scene is wanted and throws the whole page away when another scene is picked or the office is closed.
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource/geist/400.css";
import "@fontsource/geist/500.css";
import "@fontsource/geist/600.css";
import "@fontsource/geist-mono/400.css";
import "@fontsource/barlow-condensed/600.css";
import "@fontsource/barlow-condensed/700.css";
import "../theme/tokens.css";
import "../style.css";
import "../theme/courier.css";
import { applyTheme } from "../theme/theme";
import type { Message } from "../lib/types";
import { Office } from "./Office";

type Data = { agents: { name: string; role?: string }[]; messages: Message[]; working: Record<string, boolean> };
const w = window as any;
const asked = new URLSearchParams(location.search);
const post = (m: object) => w.ipc.postMessage(JSON.stringify(m));
const waiting = new Map<number, (v: unknown) => void>();
let count = 0;
const invoke = (channel: string, ...args: unknown[]) => new Promise<unknown>(ok => { waiting.set(++count, ok); post({ id: count, channel, args }); });
const listeners = new Map<string, Set<(v: unknown) => void>>();
w.army = {
  ui: {
    get: async () => ({ scene: asked.get("scene"), hintSeen: asked.get("hint") !== "1" }),
    set: async (p: { scene?: string; hintSeen?: boolean }) => { if (p.scene) post({ scene: p.scene }); else if (p.hintSeen) post({ hintSeen: true }); },
  },
  media: { watch: (on: boolean) => invoke("media:watch", !!on), control: (cmd: string) => invoke("media:control", cmd) },
  on: (name: string, f: (v: unknown) => void) => { if (!listeners.has(name)) listeners.set(name, new Set()); listeners.get(name)!.add(f); return () => listeners.get(name)!.delete(f); },
};
// The window says whether it is in front; a click into the chat is not "going elsewhere".
let front = true;
document.hasFocus = () => front;
Object.defineProperty(document, "hidden", { get: () => false });
let data: Data | null = null;
let changed: (() => void) | null = null;
// The music bars ask the browser for the system sound, which would open a "what do you want to share" window. The native
// side listens to the speakers itself and hands over the same 128 bands.
let bands = new Uint8Array(128);
const track = { stop() {} };
navigator.mediaDevices.getDisplayMedia = async () => { post({ sound: true }); return { getTracks: () => [track], getVideoTracks: () => [], getAudioTracks: () => [track] } as never; };
w.MediaStream = class {};
w.AudioContext = class { createAnalyser() { return { getByteFrequencyData: (d: Uint8Array) => d.set(bands) }; } createMediaStreamSource() { return { connect() {} }; } async close() {} };
w.office = {
  bands: (b: number[]) => { bands = Uint8Array.from(b); },
  answer: (id: number, v: unknown) => { waiting.get(id)?.(v); waiting.delete(id); },
  event: (name: string, v: unknown) => listeners.get(name)?.forEach(f => f(v)),
  front: (on: boolean) => { front = on; },
  data: (d: Data) => { data = d; changed?.(); },
};
applyTheme({ theme: "courier", colors: {} } as never);
if (asked.get("bg")) document.documentElement.style.setProperty("--bg", "#" + asked.get("bg"));
window.addEventListener("keydown", e => { if (e.ctrlKey && e.key.toLowerCase() === "j") { e.preventDefault(); post({ close: true }); } });

function Page() {
  const [, again] = useState(0);
  useEffect(() => { changed = () => again(n => n + 1); post({ ready: true }); return () => { changed = null; }; }, []);
  return data && <Office agents={data.agents} messages={data.messages} working={data.working} load />;
}
createRoot(document.getElementById("root")!).render(<Page />);
