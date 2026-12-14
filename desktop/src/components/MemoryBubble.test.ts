import { describe, expect, it } from "vitest";
import { candidateLines, tidy, type Candidate } from "./MemoryBubble";

const suggestion = (tool: string, args: any): Candidate => ({ id: "x", t: "", by: "boss", tool, scope: "project", note: "", args, status: "pending" });

describe("memory suggestion lines", () => {
  it("shows the body of a lesson that came without a summary", () => {
    expect(candidateLines(suggestion("memory_learn", { title: "Ders", kind: "lesson", body: "Uzun ayrıntı." }))).toEqual([{ name: "Ders", text: "Uzun ayrıntı." }]);
  });
  it("never throws on a missing field (a crash here blanked the whole window)", () => {
    for (const tool of ["memory_learn", "memory_receipt", "memory_session_card", "memory_observation", "memory_note_edit"])
      for (const l of candidateLines(suggestion(tool, {}))) expect(() => tidy(l.text)).not.toThrow();
    expect(tidy(undefined)).toBe("");
    expect(tidy("2026-12-13: Uydurma olgu")).toBe("Uydurma olgu");
  });
});
