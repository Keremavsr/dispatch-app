// Supabase Edge Function: sends APNs push notifications for Dispatch Desktop.
// Deploy in your own Supabase project: `supabase functions deploy dispatch-push`
// Required secrets (set with `supabase secrets set ...`):
//   APNS_KEY        - contents of your Apple .p8 key file
//   APNS_KEY_ID     - 10-character Key ID from Apple Developer
//   APNS_TEAM_ID    - 10-character Team ID from Apple Developer
//   APNS_BUNDLE_ID  - iOS app bundle identifier
import { createClient } from "npm:@supabase/supabase-js@2";

const MAX_PUSHES = 20;
const JWT_TTL_SEC = 50 * 60;
const TOKEN_RE = /^[0-9a-fA-F]{32,256}$/;

interface PushItem {
  token?: unknown;
  env?: unknown;
  title?: unknown;
  body?: unknown;
  data?: unknown;
  badge?: unknown;
}

let cachedJwt = "";
let cachedCacheKey = "";
let cachedAt = 0;

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function b64url(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function b64urlJson(obj: unknown): string {
  return b64url(new TextEncoder().encode(JSON.stringify(obj)));
}

async function getApnsJwt(rawKey: string, keyId: string, teamId: string): Promise<string> {
  const now = Math.floor(Date.now() / 1000);
  const cacheKey = `${teamId}:${keyId}:${rawKey.length}`;
  if (cachedJwt && cachedCacheKey === cacheKey && now - cachedAt < JWT_TTL_SEC) {
    return cachedJwt;
  }

  const pem = rawKey
    .replace(/\\n/g, "\n")
    .replace(/-----BEGIN PRIVATE KEY-----/g, "")
    .replace(/-----END PRIVATE KEY-----/g, "")
    .replace(/\s+/g, "");
  const der = Uint8Array.from(atob(pem), (c) => c.charCodeAt(0));

  const cryptoKey = await crypto.subtle.importKey(
    "pkcs8",
    der,
    { name: "ECDSA", namedCurve: "P-256" },
    false,
    ["sign"],
  );

  const signingInput = `${b64urlJson({ alg: "ES256", kid: keyId })}.${b64urlJson({ iss: teamId, iat: now })}`;
  const sig = await crypto.subtle.sign(
    { name: "ECDSA", hash: "SHA-256" },
    cryptoKey,
    new TextEncoder().encode(signingInput),
  );

  cachedJwt = `${signingInput}.${b64url(new Uint8Array(sig))}`;
  cachedCacheKey = cacheKey;
  cachedAt = now;
  return cachedJwt;
}

async function sendOne(
  item: PushItem,
  jwt: string,
  bundleId: string,
): Promise<{ ok: boolean; status: number; reason?: string; drop?: boolean }> {
  const token = typeof item.token === "string" ? item.token.trim() : "";
  if (!TOKEN_RE.test(token)) {
    return { ok: false, status: 400, reason: "BadDeviceToken", drop: true };
  }

  const host = item.env === "sandbox" ? "https://api.sandbox.push.apple.com" : "https://api.push.apple.com";
  const aps: Record<string, unknown> = {
    alert: {
      title: String(item.title ?? "").slice(0, 60),
      body: String(item.body ?? "").slice(0, 140),
    },
    sound: "default",
    "content-available": 1,
  };
  if (typeof item.badge === "number" && Number.isFinite(item.badge)) {
    aps.badge = Math.max(0, Math.floor(item.badge));
  }

  const extra = item.data && typeof item.data === "object" && !Array.isArray(item.data)
    ? (item.data as Record<string, unknown>)
    : {};
  const payload = { ...extra, aps };

  const res = await fetch(`${host}/3/device/${token}`, {
    method: "POST",
    headers: {
      authorization: `bearer ${jwt}`,
      "apns-topic": bundleId,
      "apns-push-type": "alert",
      "apns-priority": "10",
      "content-type": "application/json",
    },
    body: JSON.stringify(payload),
  });

  if (res.status === 200) return { ok: true, status: 200 };

  const body = await res.json().catch(() => null) as { reason?: string } | null;
  const reason = typeof body?.reason === "string" ? body.reason : undefined;
  const drop = res.status === 410 || reason === "BadDeviceToken" || reason === "Unregistered";
  return { ok: false, status: res.status, ...(reason ? { reason } : {}), ...(drop ? { drop: true } : {}) };
}

Deno.serve(async (req: Request) => {
  if (req.method !== "POST") return json({ error: "method not allowed" }, 405);

  const authHeader = req.headers.get("Authorization") ?? "";
  if (!authHeader.startsWith("Bearer ")) return json({ error: "unauthorized" }, 401);

  const supabase = createClient(
    Deno.env.get("SUPABASE_URL") ?? "",
    Deno.env.get("SUPABASE_ANON_KEY") ?? "",
    { global: { headers: { Authorization: authHeader } }, auth: { persistSession: false } },
  );

  const { data: { user }, error: userErr } = await supabase.auth.getUser();
  if (userErr || !user) return json({ error: "unauthorized" }, 401);

  // Only a desktop that owns a row in dispatch_machines may send pushes (paired phones cannot).
  const { data: machines, error: machineErr } = await supabase
    .from("dispatch_machines")
    .select("id")
    .eq("owner", user.id)
    .limit(1);
  if (machineErr || !machines?.length) return json({ error: "forbidden" }, 403);

  const apnsKey = (Deno.env.get("APNS_KEY") ?? "").trim();
  const apnsKeyId = (Deno.env.get("APNS_KEY_ID") ?? "").trim();
  const apnsTeamId = (Deno.env.get("APNS_TEAM_ID") ?? "").trim();
  const apnsBundleId = (Deno.env.get("APNS_BUNDLE_ID") ?? "").trim();
  if (!apnsKey || !apnsKeyId || !apnsTeamId || !apnsBundleId) {
    return json({ error: "push not configured" }, 501);
  }

  const body = await req.json().catch(() => null) as { pushes?: unknown } | null;
  const pushes = Array.isArray(body?.pushes) ? (body.pushes as PushItem[]) : null;
  if (!pushes) return json({ error: "invalid body" }, 400);
  if (pushes.length > MAX_PUSHES) return json({ error: `max ${MAX_PUSHES} pushes per call` }, 400);
  if (!pushes.length) return json({ results: [] }, 200);

  const jwt = await getApnsJwt(apnsKey, apnsKeyId, apnsTeamId);
  const results = await Promise.all(pushes.map((item) => sendOne(item, jwt, apnsBundleId)));
  return json({ results }, 200);
});
