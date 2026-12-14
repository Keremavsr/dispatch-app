import { describe, expect, it } from "vitest";
import { applyResults, describeStep, diffLines, groupLabel, groupSteps, hasDetail, stepState, stepWord, type Step } from "./steps";

const tool = (over: Partial<Step>): Step => ({ kind: "tool", text: "", ...over });

describe("tool steps in the chat", () => {
  it("a result marks its own step only, matched by id", () => {
    const steps = [tool({ id: "a", act: "run", target: "npm test" }), tool({ id: "b", act: "read", target: "x.ts" })];
    const next = applyResults(steps, [{ id: "a", ok: false, output: "1 failing" }, { id: "gone", ok: true }]);
    expect(next[0].result).toEqual({ ok: false, output: "1 failing" });
    expect(next[1].result).toBeUndefined();
    expect(applyResults(steps, undefined)).toBe(steps);
  });

  it("a step runs until its result comes; without ids, until something follows it; nothing runs after the turn", () => {
    const steps = [tool({ id: "a" }), tool({ id: "b", result: { ok: true } }), tool({ id: "c", result: { ok: false } })];
    expect(stepState(steps, 0, true)).toBe("running");
    expect(stepState(steps, 1, true)).toBe("done");
    expect(stepState(steps, 2, true)).toBe("error");
    expect(stepState(steps, 0, false)).toBe("done");
    const agy = [tool({ act: "run" }), { kind: "text" as const, text: "ok" }, tool({ act: "read" })];
    expect(stepState(agy, 0, true)).toBe("done");
    expect(stepState(agy, 2, true)).toBe("running");
  });

  it("reads and searches in a row fold into one row; edits, commands and text stay single", () => {
    const steps: Step[] = [
      tool({ act: "read", target: "a.ts" }), tool({ act: "read", target: "b.ts" }), tool({ act: "search", target: "TODO" }),
      tool({ act: "edit", target: "a.ts" }), { kind: "text", text: "Done." }, tool({ act: "read", target: "c.ts" }),
    ];
    expect(groupSteps(steps)).toEqual([{ type: "group", indexes: [0, 1, 2] }, { type: "step", index: 3 }, { type: "step", index: 4 }, { type: "step", index: 5 }]);
    expect(groupLabel(steps.slice(0, 3))).toBe("Read 2 files, searched 1 pattern");
    expect(groupLabel([tool({ act: "list" })])).toBe("Listed 1 folder");
    expect(groupLabel(steps.slice(0, 3), "tr")).toBe("2 dosya okudu, 1 desen aradı");
    expect(stepWord("Edited", "tr")).toBe("Düzenledi");
    expect(stepWord("Custom tool", "tr")).toBe("Custom tool");
  });

  it("rows say what was done to what, in the words of the desktop apps", () => {
    expect(describeStep(tool({ act: "edit", target: "C:\\app\\src\\App.tsx", detail: { path: "C:\\app\\src\\App.tsx" } }))).toEqual({ verb: "Edited", target: "App.tsx", full: "C:\\app\\src\\App.tsx" });
    expect(describeStep(tool({ act: "edit", target: "src/a.ts, src/b.ts" })).target).toBe("a.ts, b.ts");
    expect(describeStep(tool({ act: "run", target: "npm test\nnpm run lint", detail: { command: "npm test\nnpm run lint" } })).target).toBe("npm test");
    expect(describeStep(tool({ act: "web", target: "https://www.example.com/docs", detail: { url: "https://www.example.com/docs" } }))).toMatchObject({ verb: "Fetched", target: "example.com/docs" });
    expect(describeStep(tool({ act: "other", tool: "mcp__dispatch__send_message", target: "boss" })).verb).toBe("Send message");
    // A step from an older engine has only its one-line text.
    expect(describeStep(tool({ text: "Bash · npm test" }))).toEqual({ verb: "Bash", target: "npm test", full: "npm test" });
  });

  it("a row opens only when it has something to show", () => {
    expect(hasDetail(tool({ act: "read" }))).toBe(false);
    expect(hasDetail(tool({ act: "read", result: { ok: true, output: "file text" } }))).toBe(true);
    expect(hasDetail(tool({ act: "edit", detail: { diff: "-a\n+b" } }))).toBe(true);
  });

  it("diff lines keep their kind for colouring", () => {
    expect(diffLines("-a\n+b\n@@\n c")).toEqual([{ kind: "del", text: "a" }, { kind: "add", text: "b" }, { kind: "gap", text: "⋯" }, { kind: "same", text: "c" }]);
  });
});
