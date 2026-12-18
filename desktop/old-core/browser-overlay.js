// Dispatch overlay for pages an agent drives with agent-browser (registered as an init script per agent).
// Shows the user who is at work: a faint black-and-white smoke along the page edges, Dispatch's own cursor gliding to where the
// agent points with the agent's provider icon and name under it, a ring where it clicks, and a "Dispatch · <agent>" pill. Only in a visible window: headless
// pages (screenshots, references for Studio) stay clean. The agent's name, logo and provider icon are filled in by engine.cjs (browserEnv).
(() => {
  if (window.top !== window || window.__dispatchOverlay) return;
  window.__dispatchOverlay = true;
  const AGENT = __AGENT__, LOGO = __LOGO__, ICON = __ICON__;
  // Dispatch's default theme: dark surfaces, warm off-white accent (tokens.css --surface, --line-strong, --primary).
  const INK = '#ebe7dc', SURFACE = '#131417', LINE = '#30333a', TEXT = '#ebecee';
  // agent-browser's headless Chrome says so in its user agent (window sizes look the same as a real window).
  const visible = () => !/Headless/i.test(navigator.userAgent);
  const css = `
    :host { all: initial; }
    /* Soft black-and-white smoke drifting along the page edges; the middle stays clear. */
    .glow { position: fixed; inset: 0; pointer-events: none; z-index: 2147483646; opacity: 0; transition: opacity .8s ease;
      box-shadow: inset 0 0 0 1px rgba(235,231,220,.3);
      -webkit-mask: radial-gradient(ellipse 72% 68% at 50% 50%, transparent 40%, #000 100%);
              mask: radial-gradient(ellipse 72% 68% at 50% 50%, transparent 40%, #000 100%); }
    .glow.on { opacity: 1; }
    .smoke { position: absolute; inset: -20%; background-repeat: no-repeat; }
    .smoke.light { opacity: .34; animation: drift 22s ease-in-out infinite alternate;
      background-image: radial-gradient(38% 30% at 12% 18%, #f2efe8, transparent 70%), radial-gradient(30% 36% at 88% 30%, #ffffff, transparent 70%),
        radial-gradient(42% 28% at 70% 92%, #e6e2d8, transparent 70%), radial-gradient(26% 34% at 8% 78%, #ffffff, transparent 70%); }
    .smoke.dark { opacity: .42; animation: drift 28s ease-in-out infinite alternate-reverse;
      background-image: radial-gradient(34% 30% at 40% 6%, #0d0e10, transparent 70%), radial-gradient(30% 40% at 96% 70%, #131417, transparent 70%),
        radial-gradient(36% 26% at 24% 96%, #0d0e10, transparent 70%), radial-gradient(24% 30% at 2% 44%, #131417, transparent 70%); }
    @keyframes drift { 0% { transform: translate3d(-3%, -2%, 0) rotate(0deg) scale(1); } 50% { transform: translate3d(2%, 3%, 0) rotate(4deg) scale(1.06); }
      100% { transform: translate3d(4%, -3%, 0) rotate(-3deg) scale(1.02); } }
    .cursor { position: fixed; left: 0; top: 0; pointer-events: none; z-index: 2147483647; opacity: 0;
      transform: translate3d(var(--x, 50vw), var(--y, 50vh), 0); will-change: transform;
      transition: transform .55s cubic-bezier(.22,1,.36,1), opacity .3s ease; filter: drop-shadow(0 2px 5px rgba(0,0,0,.5)); }
    .cursor.on { opacity: 1; }
    .cursor > svg { display: block; transition: transform .12s ease; transform-origin: 4px 4px; }
    .cursor.press > svg { transform: scale(.86); }
    .tag { position: absolute; left: 12px; top: 26px; display: flex; align-items: center; gap: 6px; padding: 4px 10px 4px 6px;
      border-radius: 8px; background: ${SURFACE}; border: 1px solid ${LINE}; color: ${TEXT};
      font: 600 12px/16px system-ui, -apple-system, "Segoe UI", sans-serif; white-space: nowrap; }
    .icon { width: 16px; height: 16px; display: flex; }
    .icon svg { width: 16px; height: 16px; }
    .pill img { width: 16px; height: 16px; border-radius: 4px; display: block; }
    .ring { position: fixed; width: 30px; height: 30px; margin: -15px 0 0 -15px; border-radius: 50%; border: 1.5px solid ${INK};
      pointer-events: none; z-index: 2147483646; animation: ring .5s ease-out forwards; }
    @keyframes ring { from { transform: scale(.3); opacity: 1; } to { transform: scale(1.4); opacity: 0; } }
    .pill { position: fixed; left: 50%; bottom: 18px; transform: translate(-50%, 12px); display: flex; align-items: center; gap: 8px;
      padding: 7px 14px 7px 8px; border-radius: 10px; background: ${SURFACE}; border: 1px solid ${LINE}; color: ${TEXT};
      font: 500 13px/18px system-ui, -apple-system, "Segoe UI", sans-serif; pointer-events: none; z-index: 2147483647;
      opacity: 0; transition: opacity .4s ease, transform .4s cubic-bezier(.22,1,.36,1); }
    .pill.on { opacity: 1; transform: translate(-50%, 0); }
    .pill b { font-weight: 650; color: ${INK}; }
    .dot { width: 6px; height: 6px; border-radius: 50%; background: ${INK}; animation: blink 1.2s ease-in-out infinite; }
    @keyframes blink { 50% { opacity: .3; } }
    @media (prefers-reduced-motion: reduce) { .smoke, .dot { animation: none; } .cursor, .pill { transition: opacity .2s; } }
  `;
  // Dispatch's own pointer (not the system arrow): a rounded dart with a black-to-white sheen.
  const arrow = `<svg width="24" height="24" viewBox="0 0 24 24"><defs><linearGradient id="dg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ffffff"/><stop offset=".55" stop-color="${INK}"/><stop offset="1" stop-color="#8d8a83"/></linearGradient></defs><path d="M4.2 3.1 L20.2 9.4 Q21.6 10 20.2 10.7 L13.6 13.6 L10.7 20.2 Q10 21.6 9.4 20.2 L3.1 4.2 Q2.7 2.7 4.2 3.1 Z" fill="url(#dg)" stroke="${SURFACE}" stroke-width="1.4" stroke-linejoin="round"/></svg>`;
  const logo = LOGO ? `<img src="${LOGO}" alt="">` : '';
  const icon = ICON ? `<span class="icon">${ICON}</span>` : '';
  function mount() {
    if (!document.documentElement || !visible()) return false;
    const host = document.createElement('dispatch-overlay');
    const root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = `<style>${css}</style><div class="glow"><div class="smoke light"></div><div class="smoke dark"></div></div>
      <div class="cursor">${arrow}<div class="tag">${icon}<span>${AGENT}</span></div></div>
      <div class="pill">${logo}<span><b>Dispatch</b> · ${AGENT} is using this page</span><span class="dot"></span></div>`;
    document.documentElement.appendChild(host);
    const [glow, cursor, pill] = ['.glow', '.cursor', '.pill'].map(s => root.querySelector(s));
    // Sites with a strict Content-Security-Policy block the inline logo: drop it instead of showing a broken image.
    root.querySelectorAll('img').forEach(img => img.addEventListener('error', () => img.remove()));
    requestAnimationFrame(() => { glow.classList.add('on'); pill.classList.add('on'); });
    let shown = false;
    const moveTo = (x, y) => {
      cursor.style.setProperty('--x', `${Math.round(x)}px`); cursor.style.setProperty('--y', `${Math.round(y)}px`);
      if (!shown) { shown = true; requestAnimationFrame(() => cursor.classList.add('on')); }
    };
    // Follow the agent, not the user's own mouse. agent-browser moves the pointer in one jump that reports no
    // movement (movementX/Y 0); a real mouse reports movement, and its rare 0/0 events land where it already was.
    let user = null, agent = null;
    const near = (p, e, d) => p && Math.abs(p.x - e.clientX) <= d && Math.abs(p.y - e.clientY) <= d;
    addEventListener('mousemove', e => {
      if (e.movementX || e.movementY) { user = { x: e.clientX, y: e.clientY }; return; }
      if (near(user, e, 6)) return;
      agent = { x: e.clientX, y: e.clientY }; moveTo(e.clientX, e.clientY);
    }, { capture: true, passive: true });
    addEventListener('mousedown', e => {
      // The agent always moves to a spot before pressing there; a press anywhere else is the user's.
      if (!near(agent, e, 3) || near(user, e, 1)) return;
      moveTo(e.clientX, e.clientY); cursor.classList.add('press');
      const ring = document.createElement('div'); ring.className = 'ring'; ring.style.left = `${e.clientX}px`; ring.style.top = `${e.clientY}px`;
      root.appendChild(ring); setTimeout(() => ring.remove(), 600);
    }, { capture: true, passive: true });
    addEventListener('mouseup', () => cursor.classList.remove('press'), { capture: true, passive: true });
    // fill/type focus a field without moving the mouse: glide to it anyway so the user sees where it types.
    addEventListener('focusin', e => {
      const el = e.target; if (!(el instanceof Element) || el === document.body) return;
      const r = el.getBoundingClientRect(); if (r.width || r.height) moveTo(r.left + Math.min(24, r.width / 2), r.top + r.height / 2);
    }, { capture: true, passive: true });
    // Keep it on top if the page rewrites <html> children.
    new MutationObserver(() => { if (!host.isConnected) document.documentElement.appendChild(host); }).observe(document.documentElement, { childList: true });
    return true;
  }
  if (!mount()) {
    const retry = () => { if (mount()) { removeEventListener('DOMContentLoaded', retry); removeEventListener('resize', retry); } };
    addEventListener('DOMContentLoaded', retry); addEventListener('resize', retry);
  }
})();
