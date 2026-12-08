// Sliding selection for every segmented control (tabs, segments, filters): one pill glides to the chosen item instead
// of the highlight jumping. Works without touching each view: a single observer finds the groups, adds a glider and
// moves it. When a view rebuilds its tab bar (Templates: Agents / Teams / Workflows render different pages), the new
// glider starts where the old one stood, so the move still reads as one slide.

const GROUPS = ".seg, .tabs, .side-tabs, .mem-seg, .sb-filters, .ide-seg";
const CHOSEN = '[aria-selected="true"], [aria-checked="true"], [aria-pressed="true"], .on, .active';
const last = new Map<string, { x: number; y: number; w: number; h: number }>();
const keyOf = (g: HTMLElement) => g.getAttribute("aria-label") || g.className;

function place(group: HTMLElement) {
  let glider = group.querySelector<HTMLElement>(":scope > .glider");
  const chosen = Array.from(group.children).find(c => c instanceof HTMLElement && !c.classList.contains("glider") && c.matches(CHOSEN)) as HTMLElement | undefined;
  if (!chosen) { if (glider) glider.style.opacity = "0"; return; }
  const box = { x: chosen.offsetLeft, y: chosen.offsetTop, w: chosen.offsetWidth, h: chosen.offsetHeight };
  if (!box.w) return;
  const key = keyOf(group);
  if (!glider) {
    glider = document.createElement("span"); glider.className = "glider"; glider.setAttribute("aria-hidden", "true");
    group.prepend(glider); group.classList.add("has-glider");
    // A rebuilt bar: start from where the previous one left off, then slide.
    const from = last.get(key) || box;
    glider.style.transition = "none";
    set(glider, from); void glider.offsetWidth; glider.style.transition = "";
  }
  glider.style.opacity = "1";
  set(glider, box);
  last.set(key, box);
}
function set(el: HTMLElement, b: { x: number; y: number; w: number; h: number }) {
  el.style.transform = `translate(${b.x}px, ${b.y}px)`; el.style.width = `${b.w}px`; el.style.height = `${b.h}px`;
}

let queued = 0;
function scan() {
  queued = 0;
  if (document.documentElement.dataset.theme !== "courier") return;
  document.querySelectorAll<HTMLElement>(GROUPS).forEach(place);
}
const soon = () => { if (!queued) queued = requestAnimationFrame(scan); };

export function startGlider() {
  // Only selection changes and new nodes matter; text updates (chat, terminals) are ignored by the filter.
  new MutationObserver(list => { for (const m of list) if (m.type === "childList" ? m.addedNodes.length : true) { soon(); return; } })
    .observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["aria-selected", "aria-checked", "aria-pressed", "class"] });
  window.addEventListener("resize", soon);
  window.addEventListener("dispatch-theme", soon);
  soon();
}
