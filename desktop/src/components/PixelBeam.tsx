import { useEffect, useRef } from "react";

/**
 * 1px RGB snake running continuously around the rounded-rect border of the composer box
 * while an agent is working (the mic has its own pixel wave, PixelWave). Idle: nothing is drawn and the loop sleeps.
 */
export type BeamState = "idle" | "listening" | "working";

const PAD = 0.5; // keeps the 1px stroke crisp inside the clipped box

function rgbAt(t: number, shift: number): [number, number, number] {
  const a = (t * 2 + shift) * Math.PI * 2;
  return [
    Math.round(135 + 120 * Math.sin(a)),
    Math.round(135 + 120 * Math.sin(a + (Math.PI * 2) / 3)),
    Math.round(135 + 120 * Math.sin(a + (Math.PI * 4) / 3)),
  ];
}

function pointOnRoundedRect(s: number, w: number, h: number, r: number): [number, number] {
  const iw = Math.max(0, w - 2 * PAD);
  const ih = Math.max(0, h - 2 * PAD);
  const cr = Math.max(0, Math.min(r - PAD, iw / 2, ih / 2));
  const top = Math.max(0, iw - 2 * cr);
  const side = Math.max(0, ih - 2 * cr);
  const arc = (Math.PI / 2) * cr;
  const perim = 2 * (top + side) + 4 * arc;
  if (perim <= 0) return [PAD, PAD];

  let d = ((s % perim) + perim) % perim;
  const x0 = PAD, y0 = PAD, x1 = w - PAD, y1 = h - PAD;

  if (d < top) return [x0 + cr + d, y0];
  d -= top;
  if (d < arc) {
    const ang = -Math.PI / 2 + (d / arc) * (Math.PI / 2);
    return [x1 - cr + Math.cos(ang) * cr, y0 + cr + Math.sin(ang) * cr];
  }
  d -= arc;
  if (d < side) return [x1, y0 + cr + d];
  d -= side;
  if (d < arc) {
    const ang = (d / arc) * (Math.PI / 2);
    return [x1 - cr + Math.cos(ang) * cr, y1 - cr + Math.sin(ang) * cr];
  }
  d -= arc;
  if (d < top) return [x1 - cr - d, y1];
  d -= top;
  if (d < arc) {
    const ang = Math.PI / 2 + (d / arc) * (Math.PI / 2);
    return [x0 + cr + Math.cos(ang) * cr, y1 - cr + Math.sin(ang) * cr];
  }
  d -= arc;
  if (d < side) return [x0, y1 - cr - d];
  d -= side;
  const ang = Math.PI + (arc > 0 ? (d / arc) * (Math.PI / 2) : 0);
  return [x0 + cr + Math.cos(ang) * cr, y0 + cr + Math.sin(ang) * cr];
}

export function PixelBeam({ state, analyser }: { state: BeamState; analyser?: AnalyserNode | null }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const live = useRef({ state, analyser });
  live.current = { state, analyser };

  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    const g = c.getContext("2d");
    if (!g) return;

    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
    let raf = 0;
    let level = 0;
    let shown = 0;
    let head = 0;
    let hueShift = 0;
    let w = 0;
    let h = 0;
    let radius = 22;
    const buf = new Uint8Array(256);

    const fit = () => {
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      w = c.clientWidth;
      h = c.clientHeight;
      c.width = Math.round(w * dpr);
      c.height = Math.round(h * dpr);
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      const host = c.parentElement?.parentElement || c.parentElement || c;
      const parsed = parseFloat(getComputedStyle(host).borderTopLeftRadius || "22");
      radius = Number.isFinite(parsed) ? parsed : 22;
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(c);

    const read = () => {
      const a = live.current.analyser;
      if (!a) return 0;
      const n = Math.min(buf.length, a.fftSize);
      a.getByteTimeDomainData(buf.subarray(0, n));
      let sum = 0;
      for (let i = 0; i < n; i++) {
        const v = (buf[i] - 128) / 128;
        sum += v * v;
      }
      return Math.min(1, Math.sqrt(sum / n) * 4.5);
    };

    const drawSnake = (alphaScale: number) => {
      g.clearRect(0, 0, w, h);
      if (alphaScale <= 0.01 || w <= 2 || h <= 2) return;
      const iw = Math.max(0, w - 2 * PAD);
      const ih = Math.max(0, h - 2 * PAD);
      const cr = Math.max(0, Math.min(radius - PAD, iw / 2, ih / 2));
      const perim = 2 * (Math.max(0, iw - 2 * cr) + Math.max(0, ih - 2 * cr)) + 2 * Math.PI * cr;
      if (perim <= 0) return;

      const snakeLen = Math.min(perim * 0.42, Math.max(140, perim * 0.32));
      const steps = Math.max(48, Math.ceil(snakeLen / 3));
      const seg = snakeLen / steps;

      g.lineWidth = 1;
      g.lineCap = "round";

      let [px, py] = pointOnRoundedRect(head - snakeLen, w, h, radius);
      for (let i = 1; i <= steps; i++) {
        const u = i / steps; // 0 at tail, 1 at head
        const [nx, ny] = pointOnRoundedRect(head - snakeLen + i * seg, w, h, radius);
        const [r, gr, b] = rgbAt(u, hueShift);
        const a = Math.min(1, Math.pow(u, 0.75) * 0.95 * alphaScale);
        g.strokeStyle = `rgba(${r},${gr},${b},${a.toFixed(3)})`;
        g.beginPath();
        g.moveTo(px, py);
        g.lineTo(nx, ny);
        g.stroke();
        px = nx;
        py = ny;
      }
    };

    const frame = () => {
      raf = 0;
      const st = live.current.state;
      if (reduced.matches) {
        g.clearRect(0, 0, w, h);
        if (st !== "idle" && !document.hidden) drawSnake(0.85);
        return;
      }

      const target = st === "listening" ? read() : st === "working" ? 0.5 : 0;
      level += (target - level) * (target > level ? 0.3 : 0.08);
      shown += ((st === "idle" ? 0 : 1) - shown) * 0.12;

      const speed = st === "listening" ? 2.4 + level * 4.2 : 2.8;
      head += speed;
      hueShift = (hueShift + 0.008) % 1;

      if (shown > 0.01 && !document.hidden) {
        drawSnake(shown);
      } else {
        g.clearRect(0, 0, w, h);
      }

      if (live.current.state !== "idle" || shown > 0.01) {
        raf = requestAnimationFrame(frame);
      }
    };

    const kick = () => {
      if (reduced.matches) {
        if (!raf) raf = requestAnimationFrame(frame);
        return;
      }
      if (!raf && (live.current.state !== "idle" || shown > 0.01)) {
        raf = requestAnimationFrame(frame);
      }
    };
    kick();
    const id = window.setInterval(kick, 250);
    const onReduced = () => kick();
    reduced.addEventListener("change", onReduced);
    return () => {
      cancelAnimationFrame(raf);
      clearInterval(id);
      reduced.removeEventListener("change", onReduced);
      ro.disconnect();
    };
  }, []);

  return <canvas ref={canvas} className="pixel-beam" aria-hidden="true" />;
}
