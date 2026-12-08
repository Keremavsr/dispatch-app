// Popup: a window onto the Dispatch window. One pane per agent tab with a live picture of it.
// State comes from the worker over a port (~every 700 ms); pictures arrive separately, about every 1.6 s.
import { BUILD } from './build.js';
const app = document.querySelector('.app');
const $ = s => document.querySelector(s);
const panes = $('.panes'), tpl = $('#pane');
const port = chrome.runtime.connect({ name: 'popup' });
const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
let first = true;

requestAnimationFrame(() => app.classList.add('js-ready'));

// The worker still runs older files (an unpacked install was updated on disk): start the extension again from them.
let checked = false;
port.onMessage.addListener(m => {
  if (m.thumbs) return showThumbs(m.thumbs);
  if (!checked) { checked = true; if (m.build !== BUILD) return chrome.runtime.reload(); }
  render(m);
});
$('.update-copy').addEventListener('click', async e => { await navigator.clipboard.writeText($('.update').dataset.folder || ''); e.target.textContent = 'Copied'; });
const askThumbs = () => port.postMessage({ action: 'thumbs' });
askThumbs(); setInterval(askThumbs, 1600);

document.addEventListener('click', e => {
  const b = e.target.closest('button[data-action]'); if (!b) return;
  const pane = b.closest('.pane'), tabId = pane ? Number(pane.dataset.tab) : undefined;
  port.postMessage({ action: b.dataset.action, tabId });
});
$('[data-action="pause"]').addEventListener('change', e => port.postMessage({ action: 'pause', on: e.target.checked }));

const host = url => { try { const u = new URL(url); return u.protocol.startsWith('http') ? u.host.replace(/^www\./, '') + (u.pathname.length > 1 ? u.pathname : '') : url === 'about:blank' ? 'New tab' : u.protocol.replace(':', ''); } catch { return url || 'New tab'; } };
const safeSvg = s => typeof s === 'string' && /^\s*<svg[\s>]/i.test(s) && !/<script|\son\w+=|javascript:/i.test(s) ? s : '';
// changes in which panes exist reflow the mullion grid; a view transition carries each pane to its new cell
const reflow = fn => (!first && !reduced && document.startViewTransition) ? document.startViewTransition(fn) : fn();

function render(s) {
  const online = s.conn === 'online';
  const tabs = online ? s.tabs : [];
  const ids = tabs.map(t => String(t.tabId)).join(',');
  const apply = () => {
    app.dataset.conn = s.conn;
    app.dataset.paused = String(!!(s.paused && online));
    app.dataset.count = String(tabs.length);
    $('.status-text').textContent = !online ? (s.conn === 'connecting' ? 'Looking for Dispatch' : 'Not connected') : s.paused ? 'Paused' : tabs.length ? `${tabs.length} working` : 'Ready';
    $('[data-action="pause"]').checked = !!s.paused;
    for (const pane of [...panes.children]) if (!tabs.some(t => String(t.tabId) === pane.dataset.tab)) pane.remove();
    tabs.forEach((t, i) => {
      let pane = panes.querySelector(`[data-tab="${t.tabId}"]`);
      if (!pane) {
        pane = tpl.content.firstElementChild.cloneNode(true);
        pane.dataset.tab = t.tabId;
        pane.style.viewTransitionName = `pane-${t.tabId}`;
        if (first) { pane.classList.add('enter'); pane.addEventListener('animationend', () => pane.classList.remove('enter'), { once: true }); }
      }
      if (panes.children[i] !== pane) panes.insertBefore(pane, panes.children[i] || null);
      pane.style.setProperty('--i', i);
    });
  };
  if (panes.dataset.ids !== ids || app.dataset.conn !== s.conn) { panes.dataset.ids = ids; reflow(apply); } else apply();

  for (const t of tabs) {
    const pane = panes.querySelector(`[data-tab="${t.tabId}"]`); if (!pane) continue;
    pane.dataset.attached = String(t.attached);
    pane.querySelector('.name').textContent = t.agent;
    pane.title = `${t.agent} · ${host(t.url)}`;
    const av = pane.querySelector('.avatar'), svg = safeSvg(t.icon);
    if (av.dataset.svg !== svg) { av.innerHTML = svg; av.dataset.svg = svg; pane.querySelector('.big').innerHTML = svg; }
    // four bars follow the agent's real command rate (commands in the last 4 s)
    const rate = t.attached && !s.paused ? t.rate : 0;
    if (rate) pane.dataset.rate = rate; else delete pane.dataset.rate;
    pane.querySelectorAll('.bars i').forEach((bar, k) => {
      const h = rate ? Math.min(12, 3 + rate * (0.5 + ((k * 37 + Date.now() / 90) % 10) / 12)) : 3;
      bar.style.height = `${h.toFixed(1)}px`;
    });
  }
  const up = $('.update'); up.hidden = !s.outdated; if (s.outdated) up.dataset.folder = s.outdated.folder;
  first = false;
}

function showThumbs(thumbs) {
  for (const [tabId, src] of Object.entries(thumbs)) {
    const img = panes.querySelector(`[data-tab="${tabId}"] .shot`);
    if (!img || img.getAttribute('src') === src) continue;
    const next = new Image();
    next.onload = () => { img.src = src; img.classList.add('ready'); };
    next.src = src;
  }
}
