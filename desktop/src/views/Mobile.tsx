import { useEffect, useState } from "react";
import { Button } from "../components/common";
import { ask } from "../components/ask";
import type { MobileStatus } from "../lib/types";

const errText = (e: unknown) => String((e as any)?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, "");

/** Settings > Mobile: connect your own Supabase project, then pair phones with a QR code. */
export function MobileSettings() {
  const m = window.army.mobile;
  const [st, setSt] = useState<MobileStatus | null>(null);
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);
  useEffect(() => { if (!m) return; void m.status().then(setSt).catch(() => {}); return m.onStatus(setSt); }, [m]);
  if (!m || !st) return null;
  const run = async (fn: () => Promise<MobileStatus>) => { setBusy(true); setError(""); try { setSt(await fn()); } catch (e) { setError(errText(e)); } finally { setBusy(false); } };
  const copySql = async () => { await navigator.clipboard.writeText(await m.setupSql()); setCopied(true); setTimeout(() => setCopied(false), 1500); };
  const online = st.state === "online";

  return <section className="settings-group">
    <h2 className="label">Mobile</h2>
    {!st.configured || st.state === "off" ? <>
      <div className="setting-row"><div><b>Your Supabase project</b><p>Dispatch Mobile reaches this computer through a Supabase project of your own; nothing goes through Dispatch's servers, and messages are end-to-end encrypted. Once: create a free project on supabase.com, run the setup SQL in its SQL editor, and turn on Authentication &gt; Sign In / Providers &gt; Allow anonymous sign-ins.</p>
        <p><b>Push notifications (optional):</b> create an APNs key in your Apple Developer account, deploy the function in Dispatch's source (<code>desktop/electron/mobile/supabase/functions/dispatch-push</code>) with <code>supabase functions deploy dispatch-push --workdir desktop/electron/mobile</code>, and set the secrets <code>APNS_KEY</code>, <code>APNS_KEY_ID</code>, <code>APNS_TEAM_ID</code>, <code>APNS_BUNDLE_ID</code> (<code>supabase secrets set ...</code>). Without them the app works the same, only without notifications.</p></div>
        <Button className="secondary" onClick={() => void copySql()}>{copied ? "Copied" : "Copy setup SQL"}</Button></div>
      <form className="setting-row mobile-setup" onSubmit={e => { e.preventDefault(); void run(() => m.setup(url, key)); }}>
        <div><b>Project URL and key</b><p>Project Settings &gt; API: the URL and the anon (or publishable) key. Never the secret key.</p></div>
        <div className="mobile-fields">
          <input aria-label="Project URL" placeholder="https://abcd.supabase.co" value={url} onChange={e => setUrl(e.target.value)} />
          <input aria-label="Anon key" placeholder="anon or publishable key" value={key} onChange={e => setKey(e.target.value)} />
          <Button className="primary" type="submit" disabled={busy || !url.trim() || !key.trim()}>{busy ? "Connecting…" : "Connect Supabase"}</Button>
        </div>
      </form>
    </> : <>
      <div className="setting-row"><div><b>{online ? "Connected" : st.state === "connecting" ? "Connecting…" : st.state === "needs-setup" ? "Setup SQL needed" : "Not connected"}</b>
        <p>{st.url}{st.error ? ` · ${st.error}` : ""}</p></div>
        <div className="remote-actions">
          {st.state === "needs-setup" && <Button className="secondary" onClick={() => void copySql()}>{copied ? "Copied" : "Copy setup SQL"}</Button>}
          {!online && <Button className="secondary" disabled={busy} onClick={() => void run(() => m.connect())}>Try again</Button>}
          <Button className="ghost" disabled={busy} onClick={async () => { if (await ask.confirm("Disconnect from Supabase?", { description: "Paired phones stop working until you connect and pair them again." })) void run(() => m.forget()); }}>Disconnect</Button>
        </div></div>
      {online && <>
        <div className="setting-row"><div><b>Pair a phone</b><p>{st.pairing ? "Scan this with Dispatch Mobile (or the iPhone camera). The code works once and expires in 10 minutes." : "Shows a QR code for Dispatch Mobile. Each phone gets its own key and can be removed on its own."}</p>
          {st.pairing?.qr && <img className="mobile-qr" src={st.pairing.qr} alt="Pairing QR code" width={200} height={200} />}</div>
          {st.pairing ? <Button className="ghost" disabled={busy} onClick={() => void run(() => m.cancelPair())}>Cancel</Button>
            : <Button className="primary" disabled={busy} onClick={() => void run(() => m.pair())}>Pair a phone</Button>}</div>
        {st.devices.map(d => <div className="setting-row" key={d.id}>
          <div><b><span className={`mobile-dot${d.online ? " on" : ""}`} aria-hidden="true" />{d.name}</b><p>{d.pairedAt ? `Paired ${new Date(d.pairedAt).toLocaleDateString()}` : "Paired"}</p></div>
          <Button className="ghost" disabled={busy} onClick={async () => { if (await ask.confirm(`Remove ${d.name}?`, { description: "It can no longer reach this computer." })) void run(() => m.revoke(d.id)); }}>Remove</Button>
        </div>)}
      </>}
    </>}
    {error && <p className="setting-note error" role="alert">{error}</p>}
  </section>;
}
