import { useEffect, useState } from "react";
import { Button } from "./common";

type SkippedItem = { path: string; reason: string };
type IndexingState = { skip: string[]; keep: string[]; skipped: SkippedItem[] };

const NEVER_KEEP = new Set([".git", ".dispatch"]);
const isNeverKeep = (p: string) => {
  const base = p.split("/").pop() || "";
  return NEVER_KEEP.has(base.toLowerCase());
};

function ReasonLabel({ reason }: { reason: string }) {
  if (reason === "always") return <>always skipped</>;
  if (reason === "gitignore") return <>in .gitignore</>;
  if (reason === "user") return <>your rule</>;
  if (reason.startsWith("marker:")) {
    const file = reason.slice("marker:".length);
    return <><span>build output</span> ({file})</>;
  }
  return <>{reason}</>;
}

export function IndexingSettings({ workspace }: { workspace: string }) {
  const [data, setData] = useState<IndexingState>({ skip: [], keep: [], skipped: [] });
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    window.army.indexing?.get().then(res => { if (alive && res) setData(res); }).catch(() => {});
    return () => { alive = false; };
  }, [workspace]);

  async function save(next: { skip: string[]; keep: string[] }) {
    if (!window.army.indexing) return;
    setBusy(true);
    try {
      const res = await window.army.indexing.set(next);
      if (res) setData(res);
    } finally {
      setBusy(false);
    }
  }

  function addKeep(p: string) {
    const clean = p.trim();
    if (!clean || isNeverKeep(clean)) return;
    void save({ skip: data.skip, keep: [...data.keep, clean] });
  }

  function removeKeep(entry: string) {
    void save({ skip: data.skip, keep: data.keep.filter(x => x !== entry) });
  }

  function addSkip() {
    const clean = draft.trim();
    if (!clean) return;
    setDraft("");
    void save({ skip: [...data.skip, clean], keep: data.keep });
  }

  function removeSkip(entry: string) {
    void save({ skip: data.skip.filter(x => x !== entry), keep: data.keep });
  }

  return (
    <section className="settings-group">
      <h2 className="label">Indexing</h2>
      <div className="setting-row">
        <div>
          <p>Dispatch watches and indexes your project&apos;s code so agents find things fast. Generated folders are skipped to keep the app smooth; the Files panel still shows them.</p>
        </div>
      </div>

      <div className="setting-row indexing-block">
        <div className="indexing-col">
          <b>Skipped in this project</b>
          {data.skipped.length === 0 ? (
            <p>No folders are skipped in this project.</p>
          ) : (
            <div className="indexing-list">
              {data.skipped.map(item => (
                <div className="setting-row compact indexing-item" key={item.path}>
                  <div className="indexing-meta">
                    <span className="indexing-path" data-no-i18n>{item.path}</span>
                    <span className="indexing-reason"><ReasonLabel reason={item.reason} /></span>
                  </div>
                  {!isNeverKeep(item.path) && (
                    <Button className="ghost" disabled={busy} onClick={() => addKeep(item.path)}>Watch it</Button>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

      {data.keep.length > 0 && (
        <div className="setting-row indexing-block">
          <div className="indexing-col">
            <b>Always watched</b>
            <div className="indexing-list">
              {data.keep.map(entry => (
                <div className="setting-row compact indexing-item" key={entry}>
                  <span className="indexing-path" data-no-i18n>{entry}</span>
                  <Button className="ghost" disabled={busy} onClick={() => removeKeep(entry)}>Remove</Button>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      <div className="setting-row indexing-block">
        <div className="indexing-col">
          <b>Also skip</b>
          <div className="indexing-add">
            <input
              type="text"
              aria-label="Also skip"
              placeholder="Folder name or path (e.g. build, apps/web/dist)"
              value={draft}
              onChange={e => setDraft(e.target.value)}
              onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); addSkip(); } }}
            />
            <Button className="secondary" disabled={busy || !draft.trim()} onClick={addSkip}>Add</Button>
          </div>
          {data.skip.length > 0 && (
            <div className="indexing-list">
              {data.skip.map(entry => (
                <div className="setting-row compact indexing-item" key={entry}>
                  <span className="indexing-path" data-no-i18n>{entry}</span>
                  <Button className="ghost" disabled={busy} onClick={() => removeSkip(entry)}>Remove</Button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
