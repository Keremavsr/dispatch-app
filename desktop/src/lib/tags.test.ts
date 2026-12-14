import { describe, expect, it } from "vitest";
import { describeTool, rankTags, splitTags, type TagItem } from "./tags";

const items: TagItem[] = [
  { name: "Canva", kind: "app", icon: "canva", server: "mcp_canva" },
  { name: "Visual Agent Bridge", kind: "tool", icon: "" },
  { name: "Grab", kind: "tool", icon: "" },
  { name: "seo-audit", kind: "skill", icon: "" },
];
const re = new RegExp(`(^|[\\s(\\[])@(Visual Agent Bridge|seo-audit|Canva|Grab)(?![\\w-])`, "gi");

describe("tags", () => {
  it("finds tags, also with spaces in the name, and leaves files and mails alone", () => {
    const parts = splitTags("@Canva ile @Visual Agent Bridge, @src/app.ts ve a@grab.com", re, items);
    expect(parts.filter(p => typeof p !== "string").map(p => (p as any).tag.name)).toEqual(["Canva", "Visual Agent Bridge"]);
    expect(parts.map(p => typeof p === "string" ? p : p.raw).join("")).toBe("@Canva ile @Visual Agent Bridge, @src/app.ts ve a@grab.com");
  });
  it("does not take a longer word for a tag", () => {
    expect(splitTags("@Grabber", re, items)).toEqual(["@Grabber"]);
  });
  it("ranks by start of name, skills only when asked", () => {
    expect(rankTags(items, "").map(i => i.name)).not.toContain("seo-audit");
    expect(rankTags(items, "visual").map(i => i.name)).toEqual(["Visual Agent Bridge"]);
    expect(rankTags(items, "seo").map(i => i.name)).toEqual(["seo-audit"]);
  });
  it("reads MCP tool names into the app and a readable name", () => {
    const servers = { mcp_canva: items[0] };
    expect(describeTool("mcp__mcp_canva__create-design", servers)).toMatchObject({ label: "Create Design", app: { name: "Canva" } });
    expect(describeTool("mcp__claude_ai_Gmail__search_threads", servers)).toMatchObject({ label: "Search Threads", app: { name: "Gmail", icon: "gmail" } });
    expect(describeTool("Bash", servers).app).toBeUndefined();
    expect(describeTool("Bash", servers).Glyph).toBeTruthy();
  });
});
