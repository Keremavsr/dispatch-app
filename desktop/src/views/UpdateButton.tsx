import { useEffect, useState } from "react";
import { ArrowPathIcon } from "@heroicons/react/16/solid";
import { Button } from "../components/common";
import { Dialog } from "../components/Dialog";
import { Markdown } from "../components/Markdown";

type Update = { current: string; available: string; ready: boolean; progress: number; checking: boolean; checked: number; error: string; enabled: boolean; notes?: string };
const army = () => (window as any).army;

/**
 * Far right of the bottom bar: the app version as plain text. While a new version downloads it shows the
 * progress; once it is ready the text turns into a pulsing blue Update button.
 */
export function VersionBadge() {
  const [u, setU] = useState<Update | null>(null);
  const [note, setNote] = useState("");
  useEffect(() => {
    army().update?.status().then(setU).catch(() => {});
    return army().on("update", (v: Update) => setU(v));
  }, []);
  const [asking, setAsking] = useState(false);
  if (!u) return null;
  if (u.ready) return <><button type="button" className="version-update" title={`Dispatch ${u.available} is ready (you have ${u.current})`} onClick={() => setAsking(true)}><ArrowPathIcon aria-hidden="true" />Update to {u.available}</button>
    {asking && <Dialog title={`Update to Dispatch ${u.available}`} onClose={() => setAsking(false)} description="Dispatch restarts to install it. Running agents stop and resume afterwards; your chats, templates and settings stay." footer={<>
      <Button className="ghost" onClick={() => setAsking(false)}>Cancel</Button>
      <Button className="primary" autoFocus onClick={() => { setAsking(false); void army().update.install(); }}>Update</Button>
    </>}>{u.notes ? <><h3>What changed</h3><Markdown text={u.notes} /></> : null}</Dialog>}</>;
  const busy = u.available && !u.ready ? `downloading ${u.available} · ${u.progress}%` : u.checking ? "checking…" : note;
  return <button type="button" className="version-text" disabled={!u.enabled || u.checking} title={u.error ? `Update check failed: ${u.error}` : u.enabled ? "Check for updates" : "Updates work in the installed app"} onClick={async () => {
    const s: Update = await army().update.check();
    if (!s.available && !s.error) { setNote("up to date"); setTimeout(() => setNote(""), 4000); }
  }}>v{u.current}{busy ? ` · ${busy}` : ""}</button>;
}
