import React, { useState } from "react";
import {
  ChevronRightIcon, CommandLineIcon, DocumentPlusIcon, DocumentTextIcon, FolderIcon, GlobeAltIcon, ListBulletIcon,
  MagnifyingGlassIcon, PencilSquareIcon, QuestionMarkCircleIcon, UserGroupIcon, WrenchIcon,
} from "@heroicons/react/16/solid";
import { Markdown } from "./Markdown";
import { describeStep, diffLines, groupLabel, groupSteps, hasDetail, stepState, stepWord, type Step, type StepState, type ToolAct } from "../lib/steps";
import { getLang } from "../lib/i18n";
import { describeTool, TagIcon, useTags } from "../lib/tags";
import "./tool-steps.css";

const ICON: Record<ToolAct, React.ComponentType<React.SVGProps<SVGSVGElement>>> = {
  edit: PencilSquareIcon, write: DocumentPlusIcon, run: CommandLineIcon, read: DocumentTextIcon, list: FolderIcon,
  search: MagnifyingGlassIcon, web: GlobeAltIcon, agent: UserGroupIcon, todo: ListBulletIcon, ask: QuestionMarkCircleIcon, other: WrenchIcon,
};

function StateMark({ state }: { state: StepState }) {
  if (state === "running") return <span className="tstep-spin" role="status" aria-label={stepWord("Running", getLang())} />;
  if (state === "error") return <span className="tstep-failed">{stepWord("Failed", getLang())}</span>;
  return null;
}

/** What opens under a row: the diff of an edit, a command with its output, or what the tool was given and returned. */
function StepBody({ step }: { step: Step }) {
  const d = step.detail || {};
  const out = step.result?.output;
  return <div className="tstep-detail">
    {(step.act === "edit" || step.act === "write") && d.path && <div className="tstep-path">{d.path}</div>}
    {d.diff && <pre className="tstep-pre tstep-diff">{diffLines(d.diff).map((l, i) => <span key={i} className={"tstep-line is-" + l.kind}>{l.text || " "}{"\n"}</span>)}</pre>}
    {step.act === "run" && d.text && <div className="tstep-note">{d.text}</div>}
    {d.command && <pre className="tstep-pre tstep-cmd"><span className="tstep-prompt" aria-hidden="true">$ </span>{d.command}</pre>}
    {!d.diff && d.text && step.act !== "run" && (step.act === "agent" ? <div className="tstep-note"><Markdown text={d.text} /></div> : <pre className="tstep-pre">{d.text}</pre>)}
    {out && !(step.act === "edit" || step.act === "write") && <pre className={"tstep-pre tstep-out" + (step.result?.ok === false ? " is-error" : "")}>{out}</pre>}
    {out && (step.act === "edit" || step.act === "write") && step.result?.ok === false && <pre className="tstep-pre tstep-out is-error">{out}</pre>}
  </div>;
}

function Fold({ open, children }: { open: boolean; children: React.ReactNode }) {
  return <div className={"tstep-fold" + (open ? " open" : "")}><div>{open && children}</div></div>;
}

/** One tool call: "Edited App.tsx +12 −3", a spinner while it runs; a click opens the diff or the output. */
export function ToolRow({ step, state }: { step: Step; state: StepState }) {
  const [open, setOpen] = useState(false);
  const { verb, target, full } = describeStep(step);
  const Icon = ICON[step.act || "other"];
  // An MCP call (mcp__mcp_canva__…) shows its app's own mark instead of the wrench.
  const { servers } = useTags();
  const name = step.tool || step.text.split(" · ")[0];
  const app = (!step.act || step.act === "other") && name.includes("__") ? describeTool(name, servers).app : undefined;
  const can = hasDetail(step);
  const d = step.detail;
  return <li className="tstep" data-state={state} data-no-i18n>
    <button type="button" className="tstep-row" aria-expanded={can ? open : undefined} disabled={!can} onClick={() => setOpen(!open)} title={full || undefined}>
      {app ? <TagIcon tag={app} className="tstep-icon tstep-app" /> : <Icon className="tstep-icon" aria-hidden="true" />}
      <span className="tstep-verb" title={app ? app.name : undefined}>{stepWord(verb, getLang())}</span>
      {target && <code className="tstep-target">{target}</code>}
      {(d?.added || d?.removed) ? <span className="tstep-count"><span className="is-add">+{d.added || 0}</span><span className="is-del">−{d.removed || 0}</span></span> : null}
      <StateMark state={state} />
      {can && <ChevronRightIcon className="tstep-chev" aria-hidden="true" />}
    </button>
    <Fold open={open}><StepBody step={step} /></Fold>
  </li>;
}

/** Two or more reads and searches in a row: "Read 3 files, searched 1 pattern"; opens to the single steps. */
function GroupRow({ steps, indexes, all, live }: { steps: Step[]; indexes: number[]; all: Step[]; live: boolean }) {
  const [open, setOpen] = useState(false);
  const states = indexes.map(i => stepState(all, i, live));
  const state: StepState = states.includes("running") ? "running" : states.includes("error") ? "error" : "done";
  const Icon = steps.some(s => s.act === "search") ? MagnifyingGlassIcon : DocumentTextIcon;
  return <li className="tstep tstep-group" data-state={state} data-no-i18n>
    <button type="button" className="tstep-row" aria-expanded={open} onClick={() => setOpen(!open)}>
      <Icon className="tstep-icon" aria-hidden="true" />
      <span className="tstep-verb">{groupLabel(steps, getLang())}</span>
      <StateMark state={state} />
      <ChevronRightIcon className="tstep-chev" aria-hidden="true" />
    </button>
    <Fold open={open}><ol className="tstep-list">{indexes.map((i, k) => <ToolRow key={i} step={all[i]} state={states[k]} />)}</ol></Fold>
  </li>;
}

const LIVE_ROWS = 4;

/**
 * The steps of a turn in the order they came: text the agent wrote between tool calls, thinking, and tool rows.
 * While the turn runs, thinking shows only as the newest step (the head says "Thinking" anyway); opened, all of it.
 */
export function TrailSteps({ steps, live, all }: { steps: Step[]; live: boolean; all?: boolean }) {
  const items = groupSteps(steps);
  // While it runs, like the CLI: only the newest few rows; the head opens the whole list.
  const shown = all ? items : items.filter(it => it.type === "group" || steps[it.index].kind !== "thinking" || it.index === steps.length - 1).slice(-LIVE_ROWS);
  if (!shown.length) return null;
  return <ol className="trail-steps">{shown.map(it => {
    if (it.type === "group") return <GroupRow key={"g" + it.indexes[0]} steps={it.indexes.map(i => steps[i])} indexes={it.indexes} all={steps} live={live} />;
    const s = steps[it.index];
    if (s.kind === "tool") return <ToolRow key={it.index} step={s} state={stepState(steps, it.index, live)} />;
    return <li key={it.index} className={"trail-" + s.kind}>{s.kind === "text" ? <Markdown text={s.text} /> : (s.text || "Thinking")}</li>;
  })}</ol>;
}
