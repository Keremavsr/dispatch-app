import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Flags, StartFiles, STATUS, type StartFile } from "./SecondBrain";
import { bounds, buildGraph, emptyFilter, filterNotes, groupColor, groupOf, kindsOf, layout, nodeAt, resolveLink, type BrainNote } from "../lib/brainGraph";
import { Markdown, WikiLinks } from "../components/Markdown";

const note = (path: string, extra: Partial<BrainNote> = {}): BrainNote => ({
  path, title: path.split("/").pop()!.replace(/\.md$/, ""), kind: "", summary: "", project: (path.match(/^projeler\/([^/]+)\//) || [])[1] || "", folder: path.split("/")[0],
  pinned: false, visibility: "", validity: "", review_at: "", updated: "2026-12-01", mtime: 0, size: 10, archived: /^Arsiv\//.test(path), hidden: false, scopes: [], ...extra,
});
const notes = [
  note("Ana/Core.md", { pinned: true, kind: "core" }),
  note("Ana/Kurallar.md", { updated: "2026-12-10" }),
  note("projeler/demo/Kararlar.md", { kind: "decision", summary: "pnpm, not npm" }),
  note("projeler/öteki/Core.md"),
  note("knowledge/dersler/onbellek.md", { kind: "lesson" }),
  note("kisiler/gizli.md", { visibility: "private", hidden: true }),
  note("Arsiv/projeler/demo/eski.md"),
];

describe("second brain: list filters", () => {
  it("hides archived notes unless asked or inside Arsiv, keeps pinned first then newest", () => {
    expect(filterNotes(notes, emptyFilter).map(n => n.path)).toEqual(["Ana/Core.md", "Ana/Kurallar.md", "kisiler/gizli.md", "knowledge/dersler/onbellek.md", "projeler/demo/Kararlar.md", "projeler/öteki/Core.md"]);
    expect(filterNotes(notes, { ...emptyFilter, archived: true })).toHaveLength(7);
    expect(filterNotes(notes, { ...emptyFilter, folder: "Arsiv" }).map(n => n.path)).toEqual(["Arsiv/projeler/demo/eski.md"]);
    expect(filterNotes(notes, { ...emptyFilter, hidden: false }).some(n => n.hidden)).toBe(false);
  });
  it("filters by folder, kind, project and text (Turkish letters folded); search ranking wins", () => {
    expect(filterNotes(notes, { ...emptyFilter, folder: "projeler/demo" }).map(n => n.path)).toEqual(["projeler/demo/Kararlar.md"]);
    expect(filterNotes(notes, { ...emptyFilter, kind: "lesson" }).map(n => n.path)).toEqual(["knowledge/dersler/onbellek.md"]);
    expect(filterNotes(notes, { ...emptyFilter, project: "OTEKI" }).map(n => n.path)).toEqual(["projeler/öteki/Core.md"]);
    expect(filterNotes(notes, { ...emptyFilter, query: "PNPM" }).map(n => n.path)).toEqual(["projeler/demo/Kararlar.md"]);
    expect(filterNotes(notes, { ...emptyFilter, query: "zzz", ranked: ["Ana/Kurallar.md", "kisiler/gizli.md"] }).map(n => n.path)).toEqual(["Ana/Kurallar.md", "kisiler/gizli.md"]);
    expect(kindsOf(notes)[0]).toEqual(["-", 4]);
  });
});

describe("second brain: map", () => {
  it("one hub per project or folder, every note tied to its hub, links between notes", () => {
    const g = buildGraph(notes, [{ from: "Ana/Core.md", to: "projeler/demo/Kararlar.md", type: "link" }, { from: "Ana/Core.md", to: "nowhere.md", type: "link" }]);
    expect(g.groups).toEqual(["Ana", "demo", "kisiler", "knowledge", "öteki"]);
    expect(g.nodes.filter(n => n.hub)).toHaveLength(5);
    expect(g.nodes.filter(n => !n.hub)).toHaveLength(6);
    expect(g.links.filter(l => l.type === "hub")).toHaveLength(6);
    expect(g.links.filter(l => l.type === "link")).toHaveLength(1);
    expect(g.nodes.find(n => n.id === "knowledge/dersler/onbellek.md")!.lesson).toBe(true);
    expect(buildGraph(notes, [], { group: "demo" }).nodes.map(n => n.id)).toEqual(["hub:demo", "projeler/demo/Kararlar.md"]);
    expect(groupOf(notes[6])).toBe("Arsiv");
  });
  it("lays out a few hundred notes quickly, the same way every time, without stacking them", () => {
    const many = Array.from({ length: 400 }, (_, i) => note(`projeler/p${i % 12}/n${i}.md`));
    const t = performance.now();
    const a = layout(buildGraph(many, []));
    expect(performance.now() - t).toBeLessThan(3000);
    const b = layout(buildGraph(many, []));
    expect(a.nodes.map(n => Math.round(n.x))).toEqual(b.nodes.map(n => Math.round(n.x)));
    const box = bounds(a.nodes);
    expect(box.w).toBeGreaterThan(300); expect(box.h).toBeGreaterThan(300);
    const n = a.nodes[50];
    expect(nodeAt(a.nodes, n.x, n.y)).toBe(50);
    for (const p of a.nodes) expect(Number.isFinite(p.x) && Number.isFinite(p.y)).toBe(true);
  });
  it("colours come from the theme's agent tokens, archive in the muted text token", () => {
    expect(groupColor(["Ana", "Arsiv", "demo"], "demo")).toBe("--agent-1");
    expect(groupColor(["Ana", "Arsiv", "demo"], "Arsiv")).toBe("--text-3");
  });
});

describe("second brain: components", () => {
  it("session start table says why each file is in, clipped or out", () => {
    const files: StartFile[] = [
      { path: "Ana/Core.md", part: "core", status: "full", chars: 120, size: 120 },
      { path: "Ana/Kurallar.md", part: "rules", status: "clipped", chars: 900, size: 4000, cut: 3100 },
      { path: "Ana/Journal.md", part: "newest entry", status: "missing", chars: 0 },
      { path: "kisiler/x.md", part: "core", status: "private", chars: 0, size: 50 },
    ];
    const html = renderToStaticMarkup(createElement(StartFiles, { files, openNote: () => {} }));
    expect(html).toContain(STATUS.clipped[0]);
    expect(html).toContain(STATUS.private[1]);
    expect(html).toMatch(/900<span class="brn-of"> \/ 4000<\/span>/);
    expect(html).toContain("<code>Ana/Journal.md</code>");
    expect(html).toMatch(/<button type="button" class="brn-link">Ana\/Core\.md<\/button>/);
  });
  it("flags name pinned, lesson, private and archived notes, without colour-only meaning", () => {
    const html = renderToStaticMarkup(createElement(Flags, { n: { pinned: true, archived: true, hidden: true, visibility: "private", kind: "lesson", path: "x.md" } }));
    expect(html).toBe('<em class="mem-pin">Pinned</em><em class="mem-pin">Lesson</em><em class="mem-pin">Private</em><em class="mem-pin">Archived</em>');
  });
});

describe("wikilinks in the note preview", () => {
  const vault = [note("projeler/demo/Core.md"), note("projeler/demo/karar-a.md", { id: "k-a", title: "Karar A" }), note("knowledge/dersler/Önbellek.md"), note("projeler/oteki/Core.md")];
  it("resolves a link the way the map does", () => {
    expect(resolveLink(vault, "[[karar-a]]", "projeler/demo/Core.md")).toBe("projeler/demo/karar-a.md");
    expect(resolveLink(vault, "karar-a|the first decision", "x.md")).toBe("projeler/demo/karar-a.md");
    expect(resolveLink(vault, "k-a")).toBe("projeler/demo/karar-a.md");
    expect(resolveLink(vault, "Karar A#Why")).toBe("projeler/demo/karar-a.md");
    expect(resolveLink(vault, "onbellek")).toBe("knowledge/dersler/Önbellek.md");
    expect(resolveLink(vault, "../oteki/Core", "projeler/demo/Core.md")).toBe("projeler/oteki/Core.md");
    expect(resolveLink(vault, "Core")).toBeNull(); // two notes are called Core: no guess
    expect(resolveLink(vault, "missing")).toBeNull();
  });
  it("renders links as buttons only where a provider opens them", () => {
    const text = "See [[karar-a|the decision]] and [[Core]].";
    const plain = renderToStaticMarkup(createElement(Markdown, { text }));
    expect(plain).toContain("[[karar-a|the decision]]");
    expect(plain).not.toContain("<button");
    const linked = renderToStaticMarkup(createElement(WikiLinks.Provider, { value: () => {} }, createElement(Markdown, { text })));
    expect(linked).toContain('<button type="button" class="md-wiki" title="karar-a">the decision</button>');
    expect(linked).toContain('title="Core">Core</button>');
  });
});
