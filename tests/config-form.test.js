// Run: node --test tests/config-form.test.js
const test = require("node:test");
const assert = require("node:assert");
const { kinds, intOrUndef, Invalid } = require("../ui/config-form.js");

const read = (kind, value) => kinds[kind][1]({ value, checked: value });
const roundtrip = (kind, v) => read(kind, kinds[kind][0](v));

test("peer lists: one per line, bad lines rejected", () => {
  assert.deepStrictEqual(read("uris", " tls://a:1 \n\n tcp://b:2?key=x "), ["tls://a:1", "tcp://b:2?key=x"]);
  assert.throws(() => read("uris", "tls://a:1\nnot a peer"), Invalid);
});

test("interface peers survive a load/save round trip and merge repeated interfaces", () => {
  const v = { eth0: ["tls://a:1", "tcp://b:2"], wlan0: ["tls://c:3"] };
  assert.deepStrictEqual(roundtrip("ifpeers", v), v);
  assert.deepStrictEqual(read("ifpeers", "eth0 tls://a:1\neth0 tls://b:2"), { eth0: ["tls://a:1", "tls://b:2"] });
  assert.throws(() => read("ifpeers", "eth0"), Invalid);
  assert.throws(() => read("ifpeers", "eth0 nope"), Invalid);
});

test("MTU bounds and empty means default", () => {
  assert.strictEqual(read("mtu", "1280"), 1280);
  assert.strictEqual(read("mtu", "65535"), 65535);
  assert.strictEqual(read("mtu", ""), undefined);
  for (const bad of ["1279", "65536", "1500.5", "abc"]) assert.throws(() => read("mtu", bad), Invalid);
});

test("node info: object or null only", () => {
  assert.deepStrictEqual(roundtrip("json", { name: "x" }), { name: "x" });
  assert.strictEqual(read("json", "  "), null);
  for (const bad of ["[1]", '"s"', "{bad"]) assert.throws(() => read("json", bad), Invalid);
});

test("keys, private key and admin socket", () => {
  assert.deepStrictEqual(read("keys", "a".repeat(64)), ["a".repeat(64)]);
  assert.throws(() => read("keys", "a".repeat(63)), Invalid);
  assert.strictEqual(read("key", ""), undefined);
  assert.throws(() => read("key", "z".repeat(128)), Invalid);
  assert.strictEqual(read("admin", "tcp://localhost:9001"), "tcp://localhost:9001");
  assert.throws(() => read("admin", "none"), Invalid);
  assert.strictEqual(read("admin", "tcp://[::1]:9001"), "tcp://[::1]:9001");
  assert.strictEqual(read("admin", "unix:///tmp/y.sock"), "unix:///tmp/y.sock");
  for (const open of ["tcp://0.0.0.0:9001", "tcp://[::]:9001", "tcp://192.168.1.2:9001"]) assert.throws(() => read("admin", open), Invalid);
});

test("discovery port and priority", () => {
  assert.strictEqual(intOrUndef({ value: "" }, 255, "Priority"), undefined);
  assert.strictEqual(intOrUndef({ value: "255" }, 255, "Priority"), 255);
  assert.throws(() => intOrUndef({ value: "-1" }, 65535, "Port"), Invalid);
});
