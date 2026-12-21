// Dispatch overlay for pages an agent drives with agent-browser (registered as an init script per agent).
// It looks exactly like Bellyflop at work (tools/bellyflop/src/cursor.rs and overlay.rs), so the user never notices when an
// agent moves from the desktop to the browser: the orange Bellyflop pointer with its name tag glides to where the agent
// points, an orange ring spreads where it clicks, an orange frame marks the field it types into, and the dark pill at the
// top says what it is doing. Only in a visible window: headless pages (screenshots, references for Studio) stay clean.
// AGENT and ICON are filled in by engine_browser.rs and kept for compatibility; LOGO is Bellyflop's own icon.
(() => {
  if (window.top !== window || window.__dispatchOverlay) return;
  window.__dispatchOverlay = true;
  const AGENT = __AGENT__, LOGO = __LOGO__, ICON = __ICON__;
  void AGENT; void ICON;
  // Bellyflop's colours: overlay.rs ACCENT #FF6A2B, GLASS rgb(16,16,20); cursor.rs ORANGE #FF5A1F, tag PILL #111214.
  const ACCENT = '#FF6A2B', ORANGE = '#FF5A1F', GLASS = 'rgba(16,16,20,.92)', TAG = '#111214';
  const FONT = '"Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
  // agent-browser's headless Chrome says so in its user agent (window sizes look the same as a real window).
  const visible = () => !/Headless/i.test(navigator.userAgent);
  const css = `
    :host { all: initial; }
    .cursor { position: fixed; left: 0; top: 0; pointer-events: none; z-index: 2147483647; opacity: 0;
      transform: translate3d(var(--x, 50vw), var(--y, 50vh), 0); will-change: transform;
      transition: transform .55s cubic-bezier(.22,1,.36,1), opacity .25s ease; }
    .cursor.on { opacity: 1; }
    .cursor > svg { display: block; overflow: visible; filter: drop-shadow(1.2px 1.8px 1.6px rgba(0,0,0,.32)); transition: transform .12s ease; transform-origin: 0 0; }
    .cursor.press > svg { transform: scale(.86); }
    .tag { position: absolute; left: 13px; top: 22px; padding: 3px 7px; border-radius: 999px; background: ${TAG}; color: #fff;
      font: 600 12px/16px ${FONT}; white-space: nowrap; }
    .chip { position: fixed; left: 50%; top: 10px; transform: translate(-50%, -10px); height: 38px; box-sizing: border-box;
      display: flex; align-items: center; gap: 10px; padding: 0 12px 0 7px; border-radius: 19px; background: ${GLASS};
      box-shadow: inset 0 0 0 1px rgba(255,255,255,.10), 0 2px 8px rgba(0,0,0,.45); color: rgba(255,255,255,.94);
      font: 400 13.5px/18px ${FONT}; white-space: nowrap; pointer-events: none; z-index: 2147483647; opacity: 0;
      transition: opacity .25s ease, transform .3s cubic-bezier(.22,1,.36,1); }
    .chip.on { opacity: 1; transform: translate(-50%, 0); }
    .chip img { width: 24px; height: 24px; display: block; }
    .chip .text { max-width: 60vw; overflow: hidden; text-overflow: ellipsis; }
    .chip.think .text { color: rgba(255,255,255,.62); background: linear-gradient(90deg, rgba(255,255,255,.62) 0%, #fff 50%, rgba(255,255,255,.62) 100%);
      background-size: 200% 100%; -webkit-background-clip: text; background-clip: text; -webkit-text-fill-color: transparent; animation: sweep 1.8s linear infinite; }
    @keyframes sweep { from { background-position: 150% 0; } to { background-position: -50% 0; } }
    .ind { width: 14px; height: 14px; border-radius: 50%; box-sizing: border-box; border: 1px solid rgba(255,255,255,.12); position: relative; flex: none; margin-left: 2px; }
    .ind::after { content: ''; position: absolute; inset: -1px; border-radius: 50%; border: 1.8px solid transparent; border-top-color: ${ACCENT}; border-right-color: ${ACCENT};
      animation: spin 1.05s linear infinite; }
    .chip.think .ind::after { border-width: 1.4px; border-top-color: rgba(255,255,255,.55); border-right-color: transparent; animation-duration: 2.4s; }
    @keyframes spin { to { transform: rotate(360deg); } }
    .ring { position: fixed; left: 0; top: 0; pointer-events: none; z-index: 2147483646; }
    .ring i { position: absolute; left: 0; top: 0; border-radius: 50%; transform: translate(-50%, -50%); }
    .ring .o { width: 14px; height: 14px; border: 2.6px solid ${ACCENT}; animation: grow .52s cubic-bezier(.33,1,.68,1) forwards; }
    .ring .w { width: 10px; height: 10px; border: 1px solid rgba(255,255,255,.5); animation: grow2 .52s ease-out forwards; }
    @keyframes grow { to { width: 70px; height: 70px; border-width: .8px; opacity: 0; } }
    @keyframes grow2 { 0%, 15% { opacity: .5; } to { width: 46px; height: 46px; opacity: 0; } }
    .frame { position: fixed; left: 0; top: 0; pointer-events: none; z-index: 2147483646; border-radius: 9px; opacity: 0;
      background: rgba(255,106,43,.05); box-shadow: 0 0 0 1.3px rgba(255,106,43,.55), 0 0 10px rgba(255,106,43,.30);
      transition: opacity .25s ease, left .3s ease, top .3s ease, width .3s ease, height .3s ease; }
    .frame.on { opacity: 1; }
    .frame b { position: absolute; width: 14px; height: 14px; border: 0 solid ${ACCENT}; }
    .frame .tl { left: -3px; top: -3px; border-left-width: 2.4px; border-top-width: 2.4px; border-top-left-radius: 3px; }
    .frame .tr { right: -3px; top: -3px; border-right-width: 2.4px; border-top-width: 2.4px; border-top-right-radius: 3px; }
    .frame .bl { left: -3px; bottom: -3px; border-left-width: 2.4px; border-bottom-width: 2.4px; border-bottom-left-radius: 3px; }
    .frame .br { right: -3px; bottom: -3px; border-right-width: 2.4px; border-bottom-width: 2.4px; border-bottom-right-radius: 3px; }
    @media (prefers-reduced-motion: reduce) { .cursor, .chip, .frame { transition: opacity .2s; } .chip.think .text { animation: none; } }
  `;
  // Bellyflop's pointer outline (cursor.rs, scale 1.45): orange body, white border.
  const pts = [[0, 0], [0, 17.5], [4.3, 13.6], [7.2, 20], [10, 18.8], [7.2, 12.6], [12.8, 12.6]].map(([x, y]) => `${(x * 1.45).toFixed(2)},${(y * 1.45).toFixed(2)}`).join(' ');
  const arrow = `<svg width="20" height="30" viewBox="0 0 20 30"><polygon points="${pts}" fill="${ORANGE}" stroke="#fff" stroke-width="1.6" stroke-linejoin="round" paint-order="stroke"/></svg>`;
  const logo = LOGO ? `<img src="${LOGO}" alt="">` : '';
  const label = el => {
    if (!(el instanceof Element)) return '';
    const t = el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('title') || (el.labels && el.labels[0] && el.labels[0].innerText) || el.innerText || el.value || '';
    const one = String(t).replace(/\s+/g, ' ').trim();
    return one.length > 40 ? one.slice(0, 39) + '…' : one;
  };
  function mount() {
    if (!document.documentElement || !visible()) return false;
    const host = document.createElement('dispatch-overlay');
    const root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = `<style>${css}</style><div class="frame"><b class="tl"></b><b class="tr"></b><b class="bl"></b><b class="br"></b></div>
      <div class="cursor">${arrow}<div class="tag">Bellyflop</div></div>
      <div class="chip">${logo}<span class="text"></span><span class="ind"></span></div>`;
    document.documentElement.appendChild(host);
    const [cursor, chip, frame] = ['.cursor', '.chip', '.frame'].map(s => root.querySelector(s));
    const text = chip.querySelector('.text');
    // Sites with a strict Content-Security-Policy block the inline icon: drop it instead of showing a broken image.
    root.querySelectorAll('img').forEach(img => img.addEventListener('error', () => img.remove()));
    // The pill says what the agent is doing, turns to "Thinking…" between steps and leaves after a quiet spell (overlay.rs).
    let thinkTimer = 0, hideTimer = 0, pointerTimer = 0;
    const say = t => {
      text.textContent = t; chip.classList.remove('think'); chip.classList.add('on');
      clearTimeout(thinkTimer); clearTimeout(hideTimer);
      thinkTimer = setTimeout(() => { text.textContent = 'Thinking…'; chip.classList.add('think'); }, 900);
      hideTimer = setTimeout(() => { chip.classList.remove('on'); frame.classList.remove('on'); }, 45000);
    };
    let shown = false;
    const moveTo = (x, y) => {
      cursor.style.setProperty('--x', `${Math.round(x)}px`); cursor.style.setProperty('--y', `${Math.round(y)}px`);
      if (!shown) { shown = true; requestAnimationFrame(() => cursor.classList.add('on')); }
      // the pointer leaves a few seconds after the last step
      clearTimeout(pointerTimer); pointerTimer = setTimeout(() => { cursor.classList.remove('on'); shown = false; }, 3500);
    };
    const mark = el => {
      const r = el.getBoundingClientRect(); if (!r.width && !r.height) return;
      Object.assign(frame.style, { left: `${r.left - 4}px`, top: `${r.top - 4}px`, width: `${r.width + 8}px`, height: `${r.height + 8}px` });
      frame.classList.add('on');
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
      const name = label(e.target); say(name ? `Clicking “${name}”` : 'Clicking');
      const ring = document.createElement('div'); ring.className = 'ring'; ring.style.left = `${e.clientX}px`; ring.style.top = `${e.clientY}px`;
      ring.innerHTML = '<i class="o"></i><i class="w"></i>';
      root.appendChild(ring); setTimeout(() => ring.remove(), 600);
    }, { capture: true, passive: true });
    addEventListener('mouseup', () => cursor.classList.remove('press'), { capture: true, passive: true });
    // fill/type focus a field without moving the mouse: glide to it anyway and frame it so the user sees where it types.
    addEventListener('focusin', e => {
      const el = e.target; if (!(el instanceof Element) || el === document.body) return;
      const r = el.getBoundingClientRect(); if (!r.width && !r.height) return;
      moveTo(r.left + Math.min(24, r.width / 2), r.top + r.height / 2);
      if (el.matches('input, textarea, [contenteditable=""], [contenteditable="true"]')) { mark(el); const name = label(el); say(name ? `Typing into “${name}”` : 'Typing'); }
    }, { capture: true, passive: true });
    addEventListener('focusout', () => frame.classList.remove('on'), { capture: true, passive: true });
    // A page the agent opens: say so once it is there.
    say(`Opening ${location.hostname.replace(/^www\./, '') || 'the page'}`);
    // Keep it on top if the page rewrites <html> children.
    new MutationObserver(() => { if (!host.isConnected) document.documentElement.appendChild(host); }).observe(document.documentElement, { childList: true });
    return true;
  }
  if (!mount()) {
    const retry = () => { if (mount()) { removeEventListener('DOMContentLoaded', retry); removeEventListener('resize', retry); } };
    addEventListener('DOMContentLoaded', retry); addEventListener('resize', retry);
  }
})();
