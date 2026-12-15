import { useEffect, useState, type ReactNode } from "react";
import { ArrowPathIcon, ArrowTopRightOnSquareIcon } from "@heroicons/react/16/solid";
import { Button, StatusDot } from "../components/common";
import { ask } from "../components/ask";
import type { MarketTool } from "../lib/types";

const clean = (e: unknown) => String(e).replace(/^Error:\s*(Error invoking remote method '[^']+':\s*)?(Error:\s*)?/, "");

/** The tool market: the hand-picked GitHub tools, then the optional built-ins that are not set up yet. */
export function ToolMarket({ builtIns, onTask, onError }: { builtIns: ReactNode[]; onTask: (t: { name: string; label: string }) => void; onError: (e: string) => void }) {
  const [items, setItems] = useState<MarketTool[] | null>(null);
  const [busy, setBusy] = useState("");
  const load = () => window.army.market.list().then(setItems).catch(e => { setItems([]); onError(clean(e)); });
  useEffect(() => {
    void load();
    const offA = window.army.on("custom-tools-changed", () => void load());
    const offB = window.army.on("tool:done", () => void load());
    return () => { offA(); offB(); };
  }, []);
  const act = async (id: string, fn: () => Promise<unknown>) => { setBusy(id); try { await fn(); } catch (e) { onError(clean(e)); } finally { setBusy(""); void load(); } };
  const install = (t: MarketTool, update = false) => act(t.id, async () => {
    if (!update && !(await ask.confirm(`Install ${t.name}?`, {
      description: `Downloads ${t.repo.replace("https://github.com/", "")} from GitHub, runs npm install and starts it with Dispatch.${t.permissions.length ? ` It ${t.permissions.map(p => p.charAt(0).toLowerCase() + p.slice(1)).join("; ")}.` : ""}`,
      action: "Install",
    }))) return;
    onTask({ label: t.name, name: await window.army.market.install(t.id) });
  });
  const remove = (t: MarketTool) => act(t.id, async () => {
    if (!(await ask.confirm(`Remove ${t.name}?`, { description: "Stops it and deletes the folder Dispatch downloaded it to, including its data.", action: "Remove", danger: true }))) return;
    await window.army.market.remove(t.id);
  });
  return <>
    <p className="page-lead">Tools picked for Dispatch. Each one runs on this computer, shows its own tab in the rail and tells your agents how to use it.</p>
    {items === null && <p className="page-lead">Loading the market…</p>}
    {items?.map(t => (
      <div className="prov-row market-row" key={t.id} data-tool={t.id}>
        {t.icon ? <img className="prov-icon" src={t.icon} alt="" /> : <span className="prov-icon" />}
        <div className="prov-main">
          <div className="prov-title"><b>{t.name}</b><StatusDot tone={t.installed ? "working" : "idle"} label={t.installed ? "Installed" : "Not installed"} /></div>
          <small>{t.description}</small>
          <small>{t.permissions.join(" · ")}{t.installed && !t.managed ? " · Set up from your own folder" : ""}</small>
        </div>
        <div className="prov-actions">
          {!t.installed && <Button className="primary" disabled={busy === t.id} onClick={() => void install(t)}>Install</Button>}
          {t.installed && t.managed && <Button className="secondary" disabled={busy === t.id} onClick={() => void install(t, true)}><ArrowPathIcon aria-hidden="true" />Update</Button>}
          {t.installed && t.managed && <Button className="danger-ghost" disabled={busy === t.id} onClick={() => void remove(t)}>Remove</Button>}
          <button type="button" className="icon-button lg" title="Open on GitHub" aria-label={`Open ${t.name} on GitHub`} onClick={() => window.open(t.repo, "_blank")}><ArrowTopRightOnSquareIcon /></button>
        </div>
      </div>
    ))}
    {builtIns}
  </>;
}
