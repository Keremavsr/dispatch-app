// Dispatch Mobile wire format (protocol.json "wire": 1). Every message between the desktop and a phone is a JSON
// envelope, sealed with AES-256-GCM under the key both got at pairing (the QR code), with the channel topic as
// associated data, so the Supabase project in between (or anyone holding its keys) sees only ciphertext.
// Big envelopes are split into parts that are sealed one by one: Realtime caps a single message.
// The mobile app has the same codec in TypeScript; test-vectors.json keeps the two byte-compatible.
const crypto = require('crypto');

const WIRE = 1;
const PART = 48 * 1024;       // plaintext bytes per part, well under Realtime's message cap after base64
const MAX_PARTS = 256;        // 12 MB per envelope
const SKEW_MS = 10 * 60 * 1000;
const PART_TTL_MS = 60 * 1000;

const b64u = buf => Buffer.from(buf).toString('base64').replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const unb64u = s => Buffer.from(String(s).replace(/-/g, '+').replace(/_/g, '/'), 'base64');

function seal(key, topic, text, nonce = crypto.randomBytes(12)) {
  const c = crypto.createCipheriv('aes-256-gcm', key, nonce);
  c.setAAD(Buffer.from(topic, 'utf8'));
  const body = Buffer.concat([c.update(Buffer.from(text, 'utf8')), c.final()]);
  return b64u(Buffer.concat([nonce, body, c.getAuthTag()]));
}

function open(key, topic, sealed) {
  const raw = unb64u(sealed);
  if (raw.length < 28) throw new Error('short frame');
  const d = crypto.createDecipheriv('aes-256-gcm', key, raw.subarray(0, 12));
  d.setAAD(Buffer.from(topic, 'utf8'));
  d.setAuthTag(raw.subarray(raw.length - 16));
  return Buffer.concat([d.update(raw.subarray(12, raw.length - 16)), d.final()]).toString('utf8');
}

/** Envelope -> broadcast payloads ({ c } or { c, p: { id, i, n } }). */
function encode(key, topic, msg) {
  const text = JSON.stringify({ ...msg, w: WIRE, ts: msg.ts ?? Date.now() });
  const bytes = Buffer.from(text, 'utf8');
  if (bytes.length <= PART) return [{ c: seal(key, topic, text) }];
  const n = Math.ceil(bytes.length / PART);
  if (n > MAX_PARTS) throw new Error('message too large');
  const id = crypto.randomUUID();
  // Split on bytes, then seal each slice as base64 so a multi-byte character cut in two survives.
  return Array.from({ length: n }, (_, i) => ({ c: seal(key, topic, bytes.subarray(i * PART, (i + 1) * PART).toString('base64')), p: { id, i, n } }));
}

/** Broadcast payloads -> envelopes. feed() returns the envelope once it is whole, else null; throws on a bad frame. */
function decoder(key, topic, now = () => Date.now()) {
  const pending = new Map();
  return {
    feed(payload) {
      if (!payload || typeof payload.c !== 'string') throw new Error('bad frame');
      let text;
      if (payload.p) {
        const { id, i, n } = payload.p;
        if (typeof id !== 'string' || !Number.isInteger(i) || !Number.isInteger(n) || n < 1 || n > MAX_PARTS || i < 0 || i >= n) throw new Error('bad part');
        for (const [k, v] of pending) if (now() - v.at > PART_TTL_MS) pending.delete(k);
        const entry = pending.get(id) || { at: now(), n, parts: new Array(n), got: 0 };
        if (entry.n !== n) throw new Error('bad part');
        if (!entry.parts[i]) { entry.parts[i] = Buffer.from(open(key, topic, payload.c), 'base64'); entry.got++; }
        pending.set(id, entry);
        if (entry.got < n) return null;
        pending.delete(id);
        text = Buffer.concat(entry.parts).toString('utf8');
      } else text = open(key, topic, payload.c);
      const msg = JSON.parse(text);
      if (!msg || typeof msg !== 'object' || msg.w !== WIRE) throw new Error('unsupported wire version');
      if (!Number.isFinite(msg.ts) || Math.abs(now() - msg.ts) > SKEW_MS) throw new Error('stale message');
      return msg;
    },
  };
}

module.exports = { WIRE, PART, seal, open, encode, decoder, b64u, unb64u };
