const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

let wanted = false;   // user asked to be connected
let busy = false;     // a connect/disconnect call is in flight
let error = "";
let shownPeers = []; // live peers from the node, fastest first
let running = false;
let peersSig = "";

function setView(state, title, subtitle) {
  document.body.dataset.state = state;
  $("title").textContent = title;
  $("subtitle").textContent = error || subtitle;
  $("subtitle").classList.toggle("error", !!error);
  $("power").setAttribute("aria-label", state === "off" ? "Connect" : "Disconnect");
}

function bytes(n) {
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n < 10 && i ? n.toFixed(1) : Math.round(n)} ${u[i]}`;
}

function renderPeers(peers) {
  const up = peers.filter((p) => p.up);
  $("s-peers").textContent = up.length;
  const lat = up.filter((p) => p.latency).map((p) => p.latency / 1e6);
  $("s-lat").textContent = lat.length ? `${Math.round(lat.reduce((a, b) => a + b) / lat.length)} ms` : "–";
  $("s-traffic").textContent = bytes(peers.reduce((a, p) => a + (p.bytes_recvd || 0) + (p.bytes_sent || 0), 0));

  // fastest first; peers without a latency yet go after, disconnected ones last
  const ms = (p) => (p.up ? (p.latency ? p.latency : 1e15) : 1e16);
  shownPeers = [...peers].sort((a, b) => ms(a) - ms(b));
  const ul = $("peers");
  ul.replaceChildren(...shownPeers.map((p) => {
    const li = document.createElement("li");
    const uri = p.remote || "";
    const proto = uri.split("://")[0] || (p.inbound ? "in" : "");
    const host = uri.includes("://") ? uri.split("://")[1].split("?")[0] : (p.address || "local peer");
    li.innerHTML = `<span class="dot"></span><span class="host"></span><span class="proto"></span><span class="ms"></span>`;
    li.querySelector(".dot").classList.toggle("down", !p.up);
    li.querySelector(".host").textContent = host;
    li.querySelector(".host").title = uri;
    li.querySelector(".proto").textContent = proto;
    li.querySelector(".ms").textContent = p.up && p.latency ? `${Math.round(p.latency / 1e6)} ms` : p.up ? "" : "connecting";
    return li;
  }));
  if (!peers.length) ul.innerHTML = `<li class="empty">Looking for peers…</li>`;
}

function showDetails(on) {
  for (const id of ["address-card", "vpn-card", "stats", "peers-card"]) $(id).hidden = !on;
}

function renderTun(tun) {
  const on = !!(tun && tun.enabled);
  $("vpn-dot").classList.toggle("down", !on);
  $("vpn-title").textContent = on ? `VPN active on ${tun.name}` : "No VPN interface";
  const code = document.createElement("code");
  code.textContent = "200::/7";
  if (on) $("vpn-sub").replaceChildren("All ", code, ` traffic goes through Yggdrasil · MTU ${tun.mtu}`);
  else $("vpn-sub").textContent = `Interface name is "none" in Settings, so only the node runs`;
}

async function tick() {
  let s;
  try { s = await invoke("status"); } catch { return; }
  if (busy) return;
  running = s.running;

  if (s.error) error = s.error;
  if (s.self) error = ""; // connected, e.g. from the system settings: an old failure no longer applies
  if (!s.running) {
    wanted = false; // also when switched off from the system's network settings
    showDetails(false);
    return setView("off", "Not connected", "Tap to join the mesh network");
  }

  wanted = true;
  if (!s.self) {
    showDetails(false);
    return setView("busy", "Connecting…", s.socket || s.nm ? "Starting your node" : "Waiting for your permission");
  }

  $("addr").textContent = s.self.address;
  $("subnet").textContent = s.self.subnet;
  const peers = (s.peers && s.peers.peers) || [];
  renderPeers(peers);
  renderTun(s.tun);
  showDetails(true);
  const sig = shownPeers.map((p) => p.remote).sort().join();
  if (sig !== peersSig) { peersSig = sig; if (!$("nodes").inert) renderNodes(); } // redraw only on change: keeps focus
  const up = peers.filter((p) => p.up).length;
  if (up) setView("on", "Connected", `Linked to ${up} peer${up > 1 ? "s" : ""} · ${s.self.routing_entries ?? 0} routes`);
  else setView("busy", "Connecting…", "Reaching out to peers");
}

$("power").addEventListener("click", async () => {
  if (busy) return;
  busy = true;
  error = "";
  try {
    if (wanted) {
      setView("busy", "Disconnecting…", "");
      wanted = false;
      await invoke("disconnect");
    } else {
      setView("busy", "Connecting…", "Finding the fastest peers near you");
      await invoke("connect");
      wanted = true;
    }
  } catch (e) {
    wanted = false;
    error = String(e);
  }
  busy = false;
  tick();
});

async function copyText(text, label) {
  try { await navigator.clipboard.writeText(text); }
  catch {
    const t = document.createElement("textarea");
    t.value = text;
    document.body.append(t);
    t.select();
    document.execCommand("copy");
    t.remove();
  }
  label.dataset.text ||= label.textContent;
  label.textContent = "Copied";
  clearTimeout(label._t);
  label._t = setTimeout(() => (label.textContent = label.dataset.text), 1400);
}

$("copy-addr").addEventListener("click", () => copyText($("addr").textContent, $("copy-label")));

// ---- settings: a form over every field of yggdrasil.conf ----
let original = {}; // config as loaded; keys the form doesn't know about are kept as-is
function addRule(rule = { Regex: ".*", Beacon: true, Listen: true }) {
  const row = $("mc-tpl").content.firstElementChild.cloneNode(true);
  row._orig = rule;
  row.querySelector(".mc-regex").value = rule.Regex ?? "";
  row.querySelector(".mc-beacon").checked = !!rule.Beacon;
  row.querySelector(".mc-listen").checked = !!rule.Listen;
  row.querySelector(".mc-port").value = rule.Port ?? "";
  row.querySelector(".mc-prio").value = rule.Priority ?? "";
  row.querySelector(".mc-pass").value = rule.Password ?? "";
  row.querySelector(".mc-del").addEventListener("click", () => row.remove());
  $("mc-list").append(row);
  return row;
}

function readRules() {
  return [...$("mc-list").children].map((row) => {
    const q = (c) => row.querySelector(c);
    const regex = q(".mc-regex").value.trim(); // Go regex syntax, so yggdrasil judges it, not JS
    if (!regex) throw new Invalid(q(".mc-regex"), "Each discovery rule needs an interface regex, e.g. .*");
    const r = { ...row._orig, Regex: regex, Beacon: q(".mc-beacon").checked, Listen: q(".mc-listen").checked, Password: q(".mc-pass").value };
    for (const [k, v] of [["Port", intOrUndef(q(".mc-port"), 65535, "Port")], ["Priority", intOrUndef(q(".mc-prio"), 255, "Priority")]]) {
      if (v === undefined) delete r[k]; else r[k] = v;
    }
    return r;
  });
}

function formError(msg, el) {
  $("form-error").textContent = msg;
  $("form-error").hidden = !msg;
  document.querySelectorAll("[aria-invalid]").forEach((e) => e.removeAttribute("aria-invalid"));
  if (el) {
    el.closest(".field, .mc, .row").after($("form-error")); // show the message where the problem is
    el.setAttribute("aria-invalid", "true");
    el.closest("details").open = true;
    el.focus({ preventScroll: true });
    $("form-error").scrollIntoView({ block: "center" });
  } else if (msg) {
    $("sheet-body").prepend($("form-error"));
    $("sheet-body").scrollTo({ top: 0, behavior: "smooth" });
  }
}

function openSheet(id, open) {
  $(id).classList.toggle("open", open);
  $(id).inert = !open;
  document.body.classList.toggle("sheet-open", !!document.querySelector(".sheet.open"));
}
const openSettings = (open) => openSheet("settings", open);
const closeSheets = () => document.querySelectorAll(".sheet.open").forEach((el) => openSheet(el.id, false));

$("open-settings").addEventListener("click", async () => {
  let r;
  try { r = await invoke("get_config"); } catch (e) { error = String(e); return tick(); }
  original = r.config;
  $("auto").checked = r.auto_peers;
  $("system-vpn").checked = r.system_vpn && r.nm;
  $("system-vpn").disabled = !r.nm;
  $("system-vpn").closest("label").hidden = r.os === "windows"; // NetworkManager only
  $("system-vpn-note").textContent = r.nm
    ? "Lists Yggdrasil as a VPN in your network settings and connects without a password. Set up once with your password."
    : "Needs NetworkManager, which isn't available on this system";
  for (const el of document.querySelectorAll("[data-key]")) {
    const v = kinds[el.dataset.kind][0](original[el.dataset.key]);
    if (el.type === "checkbox") el.checked = v; else el.value = v;
  }
  $("mc-list").replaceChildren();
  (original.MulticastInterfaces || []).forEach((rule) => addRule(rule));
  $("pk").type = "password";
  $("pk-show").textContent = "Show";
  formError("");
  openSettings(true);
  $("sheet-body").scrollTop = 0;
});

$("save").addEventListener("click", async () => {
  const config = structuredClone(original);
  try {
    for (const el of document.querySelectorAll("[data-key]")) {
      const v = kinds[el.dataset.kind][1](el);
      if (v === undefined) delete config[el.dataset.key]; else config[el.dataset.key] = v;
    }
    config.MulticastInterfaces = readRules();
    if (!config.PrivateKey && !config.PrivateKeyPath) throw new Invalid($("pk"), "Set a private key or a private key file");
  } catch (e) {
    if (e instanceof Invalid) return formError(e.message, e.el);
    throw e;
  }
  $("save").disabled = true;
  try {
    await invoke("save_config", { config, autoPeers: $("auto").checked, systemVpn: $("system-vpn").checked || $("system-vpn").disabled });
    openSettings(false);
  } catch (e) {
    formError(String(e));
  }
  $("save").disabled = false;
});

$("mc-add").addEventListener("click", () => addRule().querySelector(".mc-regex").focus());
$("pk-show").addEventListener("click", () => {
  const hidden = $("pk").type === "password";
  $("pk").type = hidden ? "text" : "password";
  $("pk-show").textContent = hidden ? "Hide" : "Show";
});
// two-step confirm: a new key means a new address
$("pk-new").addEventListener("click", async () => {
  const b = $("pk-new");
  if (!b.dataset.armed) {
    b.dataset.armed = "1";
    b.textContent = "Your address will change. Click again to confirm";
    return setTimeout(() => { delete b.dataset.armed; b.textContent = "Generate new identity"; }, 4000);
  }
  delete b.dataset.armed;
  try { $("pk").value = await invoke("new_private_key"); } catch (e) { return formError(String(e)); }
  b.textContent = "New identity ready, save to keep it";
});

$("sheet-body").addEventListener("input", (e) => e.target.removeAttribute("aria-invalid"));
$("cancel").addEventListener("click", () => openSettings(false));
$("backdrop").addEventListener("click", closeSheets);
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeSheets(); });

// ---- public node browser ----
let nodes = null;       // [{uri, region, ms}] reachable now, fastest first
let saved = new Set();  // Peers in yggdrasil.conf
const pending = new Set();
const bare = (u) => u.split("?")[0];
const place = (r) => r.split("/").reverse().map((w) => w.replace(/-/g, " ").replace(/\b\w/g, (c) => c.toUpperCase())).join(" · ");
const linked = (uri) => saved.has(uri) || shownPeers.some((p) => p.remote && bare(p.remote) === bare(uri));

function renderNodes() {
  if (!nodes) return;
  const q = $("nodes-search").value.trim().toLowerCase();
  const list = nodes.filter((n) => !q || n.uri.toLowerCase().includes(q) || place(n.region).toLowerCase().includes(q));
  $("nodes-hint").textContent = running
    ? `${nodes.length} nodes reachable from here, fastest first`
    : `${nodes.length} nodes reachable · not connected yet, the ones you add are used when you connect`;
  $("node-list").replaceChildren(...list.map((n) => {
    const li = document.createElement("li");
    li.className = "node";
    li.innerHTML = `<div class="node-main"><span class="host"></span><small></small></div><span class="proto"></span><span class="ms"></span><button class="chip"></button>`;
    const on = linked(n.uri);
    li.classList.toggle("linked", on);
    li.querySelector(".host").textContent = n.uri.split("://")[1].split("?")[0];
    li.querySelector(".host").title = n.uri;
    li.querySelector("small").textContent = place(n.region);
    li.querySelector(".proto").textContent = n.uri.split("://")[0];
    li.querySelector(".ms").textContent = `${n.ms} ms`;
    const b = li.querySelector(".chip");
    b.textContent = pending.has(n.uri) ? "…" : on ? "Disconnect" : "Connect";
    b.classList.toggle("on", on);
    b.disabled = pending.has(n.uri);
    b.setAttribute("aria-label", `${on ? "Disconnect from" : "Connect to"} ${n.uri}`);
    b.addEventListener("click", () => peerAction(n.uri, !on));
    return li;
  }));
  if (!list.length) $("node-list").innerHTML = `<li class="empty">${q ? "No nodes match your search" : "No public nodes reachable. Check your internet connection."}</li>`;
}

async function peerAction(uri, add) {
  pending.add(uri);
  $("nodes-error").hidden = true;
  renderNodes();
  try {
    await invoke("peer_action", { uri, add });
    if (add) saved.add(uri); else saved.delete(uri);
    if (!add) shownPeers = shownPeers.filter((p) => !p.remote || bare(p.remote) !== bare(uri));
  } catch (e) {
    $("nodes-error").textContent = String(e);
    $("nodes-error").hidden = false;
  }
  pending.delete(uri);
  renderNodes();
  tick();
}

let loading = false; // one probe at a time: each starts ~190 threads that may hang on DNS
async function loadNodes() {
  if (loading) return;
  loading = true;
  nodes = null;
  $("node-list").replaceChildren();
  $("nodes-hint").textContent = "Testing public nodes from your location…";
  try { nodes = await invoke("public_peers"); }
  catch (e) { $("nodes-hint").textContent = String(e); }
  finally { loading = false; }
  renderNodes();
}

async function openNodes() {
  try { saved = new Set((await invoke("get_config")).config.Peers || []); } catch { saved = new Set(); }
  openSheet("nodes", true);
  $("nodes-search").focus();
  if (nodes) renderNodes(); else loadNodes();
}

$("open-nodes").addEventListener("click", openNodes);
$("add-nodes").addEventListener("click", openNodes);
$("nodes-close").addEventListener("click", () => openSheet("nodes", false));
$("nodes-refresh").addEventListener("click", loadNodes);
$("nodes-search").addEventListener("input", renderNodes);

tick();
setInterval(tick, 1500);
