// Parsers between yggdrasil.conf values and the settings form. Plain script: app.js uses these
// globals; tests/config-form.test.js loads it in Node.
const lines = (v) => v.split("\n").map((l) => l.trim()).filter(Boolean);
const isUri = (u) => /^[a-z][a-z0-9+.-]*:\/\/\S+$/i.test(u);

class Invalid extends Error {
  constructor(el, msg) { super(msg); this.el = el; }
}

// kind -> [to field, from field (throws Invalid)]
const kinds = {
  text: [(v) => v ?? "", (el) => el.value.trim() || undefined],
  bool: [(v) => !!v, (el) => el.checked],
  uris: [(v) => (v || []).join("\n"), (el) => {
    const l = lines(el.value);
    const bad = l.find((u) => !isUri(u));
    if (bad) throw new Invalid(el, `"${bad}" is not a valid address like tls://host:port`);
    return l;
  }],
  keys: [(v) => (v || []).join("\n"), (el) => {
    const l = lines(el.value);
    const bad = l.find((k) => !/^[0-9a-f]{64}$/i.test(k));
    if (bad) throw new Invalid(el, `"${bad.slice(0, 20)}…" is not a 64-character hex public key`);
    return l;
  }],
  ifpeers: [(v) => Object.entries(v || {}).map(([i, u]) => [i, ...u].join(" ")).join("\n"), (el) => {
    const out = {};
    for (const l of lines(el.value)) {
      const [iface, ...uris] = l.split(/\s+/);
      const bad = uris.find((u) => !isUri(u));
      if (!uris.length || bad) throw new Invalid(el, `Write an interface name followed by peers, e.g. "eth0 tls://host:port"`);
      out[iface] = (out[iface] || []).concat(uris);
    }
    return out;
  }],
  mtu: [(v) => v ?? "", (el) => {
    if (!el.value.trim()) return undefined;
    const n = Number(el.value);
    if (!Number.isInteger(n) || n < 1280 || n > 65535) throw new Invalid(el, "MTU must be a whole number from 1280 to 65535");
    return n;
  }],
  json: [(v) => (v && Object.keys(v).length ? JSON.stringify(v, null, 2) : ""), (el) => {
    if (!el.value.trim()) return null;
    let v;
    try { v = JSON.parse(el.value); } catch { throw new Invalid(el, "Node info must be valid JSON"); }
    if (!v || typeof v !== "object" || Array.isArray(v)) throw new Invalid(el, 'Node info must be an object like { "name": "my-node" }');
    return v;
  }],
  key: [(v) => v ?? "", (el) => {
    const k = el.value.trim();
    if (k && !/^[0-9a-f]{128}$/i.test(k)) throw new Invalid(el, "The private key must be 128 hex characters");
    return k || undefined;
  }],
  admin: [(v) => v ?? "", (el) => {
    const a = el.value.trim();
    // the admin API has no password: tcp only on this machine
    if (a && !/^(unix:\/\/\S+|tcp:\/\/(localhost|127\.0\.0\.1|\[::1\]):\d+)$/.test(a))
      throw new Invalid(el, "The admin socket must be unix://path or tcp://localhost:port (it has no password, so never open it to the network)");
    return a || undefined;
  }],
};

function intOrUndef(el, max, what) {
  if (!el.value.trim()) return undefined;
  const n = Number(el.value);
  if (!Number.isInteger(n) || n < 0 || n > max) throw new Invalid(el, `${what} must be a whole number from 0 to ${max}`);
  return n;
}

if (typeof module !== "undefined") module.exports = { kinds, intOrUndef, Invalid };
