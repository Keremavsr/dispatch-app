import { useEffect, useRef } from "react";

/**
 * Colourful pixel-art light along the bottom edge of the message box (Dispatch Studio voice.md, VoiceBeam in its
 * colourful Dither / Mosaic look). Shown only while the mic listens: the columns rise with the real mic level.
 * Idle: nothing is drawn and the loop sleeps. (Agent work shows the RGB snake, PixelBeam.)
 */
export type BeamState = "idle" | "listening" | "working";

const PALETTE = ["#ffc915", "#ffb07a", "#eb64a0", "#b428e6", "#9aa0ff", "#7ec4ff", "#7fd9ee"].map(hex => [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16)));
const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5].map(v => (v + 0.5) / 16);
const CELL = 5, GAP = 1;
// The light reaches at most this high: a long message makes the box tall, and the wave grew with it to fill it.
const MAX_HEIGHT = 60;

const mix = (a: number[], b: number[], t: number) => a.map((v, i) => Math.round(v + (b[i] - v) * t));
function colourAt(x: number, drift: number) {
  const p = ((x + drift) % 1 + 1) % 1 * PALETTE.length, i = Math.floor(p), t = p - i;
  return mix(PALETTE[i % PALETTE.length], PALETTE[(i + 1) % PALETTE.length], t);
}

export function PixelWave({ state, analyser }: { state: BeamState; analyser?: AnalyserNode | null }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const live = useRef({ state, analyser }); live.current = { state, analyser };
  useEffect(() => {
    const c = canvas.current; if (!c) return;
    const g = c.getContext("2d"); if (!g) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
    let raf = 0, level = 0, shown = 0, phase = 0, w = 0, h = 0;
    const buf = new Uint8Array(256);
    const fit = () => { const dpr = Math.min(window.devicePixelRatio || 1, 2); w = c.clientWidth; h = c.clientHeight; c.width = Math.round(w * dpr); c.height = Math.round(h * dpr); g.setTransform(dpr, 0, 0, dpr, 0, 0); };
    fit(); const ro = new ResizeObserver(fit); ro.observe(c);
    const read = () => {
      const a = live.current.analyser; if (!a) return 0;
      const n = Math.min(buf.length, a.fftSize); a.getByteTimeDomainData(buf.subarray(0, n));
      let sum = 0; for (let i = 0; i < n; i++) { const v = (buf[i] - 128) / 128; sum += v * v; }
      return Math.min(1, Math.sqrt(sum / n) * 4.5);
    };
    const frame = () => {
      raf = 0;
      const st = live.current.state;
      const target = st === "listening" ? read() : st === "working" ? 0.5 : 0;
      // Fast attack, soft release (voice.md envelope).
      level += (target - level) * (target > level ? 0.3 : 0.08);
      shown += ((st === "idle" ? 0 : 1) - shown) * 0.08;
      phase += st === "working" ? 0.03 : 0.012;
      g.clearRect(0, 0, w, h);
      if (shown > 0.01 && !document.hidden) {
        const cols = Math.ceil(w / (CELL + GAP)), rows = Math.ceil(Math.min(h, MAX_HEIGHT) / (CELL + GAP));
        const centre = st === "working" ? 0.5 + 0.4 * Math.sin(phase) : 0.5;
        for (let cx = 0; cx < cols; cx++) {
          const x = cx / cols;
          // Height of the column: a broad lobe (sweeping when working) plus a few moving ripples.
          const lobe = st === "working" ? Math.exp(-((x - centre) ** 2) / 0.02) : 0.55 + 0.45 * Math.exp(-((x - 0.5) ** 2) / 0.12);
          const ripple = 0.55 + 0.25 * Math.sin(x * 19 + phase * 7) + 0.2 * Math.sin(x * 47 - phase * 11);
          const reach = Math.min(1, (0.22 + level * 1.7) * lobe * ripple) * shown;
          const col = colourAt(x, phase * 0.25);
          for (let cy = 0; cy < rows; cy++) {
            const fromBottom = cy / rows;                         // 0 at the bottom edge
            const strength = reach - fromBottom * 1.05;            // fades upward
            if (strength <= 0) break;
            if (strength < BAYER[(cy % 4) * 4 + (cx % 4)] * 0.9) continue; // ordered dither: the pixel-art falloff
            g.fillStyle = `rgba(${col[0]},${col[1]},${col[2]},${Math.min(0.95, 0.4 + strength)})`;
            g.fillRect(cx * (CELL + GAP), h - (cy + 1) * (CELL + GAP), CELL, CELL);
          }
        }
      }
      if (live.current.state !== "idle" || shown > 0.01) raf = requestAnimationFrame(frame);
    };
    const kick = () => { if (!raf && !reduced.matches) raf = requestAnimationFrame(frame); };
    kick();
    const id = window.setInterval(kick, 250); // wakes the loop when the state leaves idle
    return () => { cancelAnimationFrame(raf); clearInterval(id); ro.disconnect(); };
  }, []);
  return <canvas ref={canvas} className="pixel-beam" aria-hidden="true" />;
}
