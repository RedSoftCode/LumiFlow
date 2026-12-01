/* Lumiflow interface. Talks to the local server (/api/*). No external dependencies. */
"use strict";
const $ = (id) => document.getElementById(id);
const NS = "http://www.w3.org/2000/svg";
const ICONS = {
  sync: '<svg viewBox="0 0 24 24"><rect x="3" y="4.5" width="18" height="12" rx="2.5"/><path d="M8 20h8M12 16.5V20"/></svg>',
  strip: '<svg viewBox="0 0 24 24"><path d="M3 8h18M3 16h18"/><circle cx="6" cy="8" r="1.2"/><circle cx="12" cy="8" r="1.2"/><circle cx="18" cy="8" r="1.2"/><circle cx="6" cy="16" r="1.2"/><circle cx="12" cy="16" r="1.2"/><circle cx="18" cy="16" r="1.2"/></svg>',
  settings: '<svg viewBox="0 0 24 24"><path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/></svg>',
  responsive: '<svg viewBox="0 0 24 24"><path d="M13 3 5 13.5h6L10 21l8-10.5h-6z"/></svg>',
  balanced: '<svg viewBox="0 0 24 24"><path d="M12 4v16M5 8l7-1 7 1M5 8l-2.5 6a3.5 3 0 0 0 5 0zM19 8l-2.5 6a3.5 3 0 0 0 5 0z"/></svg>',
  soft: '<svg viewBox="0 0 24 24"><path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"/></svg>',
};
const PRESET_COLORS = {responsive: ["#ff9b5e", "#ff5c9d"], balanced: ["#5fa8ff", "#8d7bff"], soft: ["#7a6cff", "#b06bff"]};
const DRIVER_COLORS = {govee: ["#4f8bff", "#7a6cff"], wled: ["#ff9b5e", "#ff5c9d"], e131: ["#3fd0b0", "#4f8bff"], artnet: ["#b06bff", "#ff5c9d"],
                       serial: ["#5be38a", "#3fb8d0"], bridge: ["#ffb35e", "#b06bff"]};
const RESTART_KEYS = new Set(["driver", "ip", "bridge", "leds", "layout", "layout_manual", "corner", "depth", "reverse", "rotate", "fps", "smooth",
                              "attack", "saturation", "gain", "brightness", "single", "preset"]);

let S = {};            // settings
let snap = {state: {v: "stopped"}, colors: [], fps: 0, running: false};
let drivers = [], presets = {};
let L = "en";
let loaded = false, saveTimer = null, restartTimer = null, lastWarn = "";
const t = (k, vars) => {
  let s = (I18N[L] && I18N[L][k]) || I18N.en[k] || k;
  if (vars) for (const [a, b] of Object.entries(vars)) s = s.replace("{" + a + "}", b);
  return s;
};

/* ---------------------------------------------------------------- api */
// Inside the desktop app (Tauri) calls go straight to the Rust side; in a browser they use HTTP.
const TAURI = window.__TAURI__ && window.__TAURI__.core ? window.__TAURI__.core.invoke : null;
async function api(path, body) {
  if (TAURI) {
    switch (path) {
      case "/api/state": return TAURI("get_state");
      case "/api/settings": await TAURI("save_settings", {settings: body}); return {ok: true};
      case "/api/start": await TAURI("start", {mode: body && body.mode}); return {ok: true};
      case "/api/stop": await TAURI("stop"); return {ok: true};
      case "/api/window": await TAURI("window_action", {action: body.action, remember: !!body.remember}); return {ok: true};
      case "/api/quit": await TAURI("quit_app"); return {ok: true};
    }
  }
  const opt = body === undefined ? {} : {method: "POST", headers: {"Content-Type": "application/json", "X-Lumiflow": "1"}, body: JSON.stringify(body)};
  const r = await fetch(path, opt);
  return r.json();
}
function toast(msg) {
  const el = $("toast");
  el.textContent = msg;
  el.classList.add("show");
  clearTimeout(toast.t);
  toast.t = setTimeout(() => el.classList.remove("show"), 3200);
}

/* ---------------------------------------------------------------- USB board */
// A board with the Lumiflow firmware is found, installed, updated and set up from here
// (Configuration page): its state, its power supply and its Wi-Fi / MQTT settings.
let lamp = null, lampBusy = false, installing = false, installPct = 0, lampScanned = false;
const PSU_AMPS = [2, 3, 4, 5, 8, 10, 15, 20]; // the board gets 80 % of the supply as its budget
const MA_PER_LED = 60;                        // a WS2812B LED in full white
const BOARD_NAMES = {s2mini: "LOLIN S2 Mini", c3: "ESP32-C3 SuperMini", lamp_c3: "ESP32-C3 SuperMini"};
const amps = (ma) => (ma / 1000).toLocaleString(L, {maximumFractionDigits: 1}) + " A";
function setState(id, [cls, text]) {
  const e = $(id);
  e.className = "state" + (cls ? " " + cls : "");
  e.textContent = text;
}
const isSerial = () => !!TAURI && loaded && drv().id === "serial";

/* Sections of the Configuration page open and close. What the user chose is remembered;
   until then a section opens by itself only when something in it needs attention. */
const ACC_KEY = "lumiflow.acc", accDone = new Set();
function accSaved() { try { return JSON.parse(localStorage.getItem(ACC_KEY)) || {}; } catch (e) { return {}; } }
function accSet(key, open, remember) {
  const el = document.querySelector(`.acc[data-acc="${key}"]`);
  if (!el) return;
  el.classList.toggle("open", open);
  el.querySelector(".acc-head").setAttribute("aria-expanded", open);
  if (remember) { try { localStorage.setItem(ACC_KEY, JSON.stringify({...accSaved(), [key]: open})); } catch (e) {} }
}
function accDefault(key, open) {
  if (accDone.has(key)) return;
  accDone.add(key);
  const saved = accSaved()[key];
  accSet(key, saved === undefined ? open : saved, false);
}
function accSum(key, pill, text) {
  const e = $("sum-" + key);
  if (!e) return;
  e.textContent = "";
  if (pill) { const sp = document.createElement("span"); sp.className = "state" + (pill[0] ? " " + pill[0] : ""); sp.textContent = pill[1]; e.append(sp); }
  if (text) e.append(text);
}
function renderLamp() {
  const serial = isSerial();
  $("board-sections").hidden = !serial;
  $("net-sections").hidden = !serial;
  renderSummary();
  if (!serial) return;
  const isLamp = lamp && lamp.kind === "lamp";
  let state = ["", t("st_none")], msg = t("lamp_none"), action = "";
  if (installing) { state = ["warn", t("st_installing")]; msg = t("lamp_installing", {p: installPct}); }
  else if (lampBusy) { state = ["warn", t("st_busy")]; msg = t("lamp_busy"); }
  else if (isLamp) {
    state = ["ok", t("st_ok")];
    msg = t("lamp_info", {board: BOARD_NAMES[lamp.board] || lamp.board, fw: lamp.fw, port: lamp.port});
    if (lamp.update) { action = t("lamp_update", {v: lamp.bundled}); msg += " " + t("lamp_update_avail", {v: lamp.bundled}); }
  } else if (lamp && lamp.kind === "new") { state = ["warn", t("st_new")]; msg = t("lamp_new"); if (lamp.bundled) action = t("lamp_install"); }
  else if (lamp) { state = ["bad", t("st_other")]; msg = t("lamp_other"); }
  setState("lamp-state", state);
  accSum("board", [state[0], isLamp ? state[1] + " · " + (lamp.max_ma ? amps(lamp.max_ma) : t("pw_nolimit")) : state[1]]);
  if (lampScanned && !lampBusy) accDefault("board", !isLamp || !!lamp.update);
  $("lamp-status").textContent = msg;
  $("lamp-actions").hidden = !action || installing;
  $("lamp-install").textContent = action;
  renderPower(isLamp);
  renderNet(isLamp);
}
function renderPower(isLamp) {
  const sel = $("lamp-psu"), can = isLamp && !lampBusy && !installing;
  sel.disabled = !can;
  if (isLamp && document.activeElement !== sel) {
    if (!sel.options.length) for (const a of PSU_AMPS) sel.add(new Option("5 V " + a + " A", a * 800));
    if (![...sel.options].some((o) => +o.value === lamp.max_ma)) {
      const label = lamp.max_ma === 2000 ? t("psu_factory") : lamp.max_ma === 0 ? t("pw_nolimit") : amps(lamp.max_ma);
      sel.add(new Option(label, lamp.max_ma));
    }
    sel.value = lamp.max_ma;
  }
  const need = effLeds() * MA_PER_LED, v = $("pw-verdict");
  if (!isLamp) { v.textContent = t("pw_unknown"); return; }
  const limit = lamp.max_ma;
  v.textContent = limit === 0 ? t("pw_v_nolimit", {need: amps(need)})
    : t("pw_line", {limit: amps(limit), need: amps(need)}) + " " +
      (limit >= need ? t("pw_v_ok") : t("pw_v_dim", {limit: amps(limit), pct: Math.round((limit / need) * 100)}));
}
// The line under the "Configure" button of the Light strip page.
function renderSummary() {
  if (!loaded) return;
  const parts = [t("cfg_leds", {n: effLeds()})];
  if (isSerial()) {
    if (lampBusy) parts.push(t("st_busy"));
    else if (!lamp || lamp.kind !== "lamp") parts.push(t("cfg_no_board"));
    else {
      parts.push(t("cfg_fw", {fw: lamp.fw}));
      if (lamp.network && !lamp.paired) parts.push(lamp.mqtt ? t("cfg_net_ok") : lamp.wifi ? t("cfg_mqtt_off") : t("cfg_wifi_off"));
      if (lamp.update) parts.push(t("cfg_update"));
    }
  }
  $("cfg-summary").textContent = parts.join(" · ");
}
async function lampScan() {
  if (!TAURI || !loaded || installing || net.saving || document.hidden || drv().id !== "serial") return;
  if (showPage.cur !== "strip" && showPage.cur !== "config") return;
  try {
    const r = await TAURI("lamp_scan");
    lampScanned = true;
    lampBusy = !!r.busy;
    if (!r.busy) {
      lamp = r.boards.find((b) => b.kind === "lamp") || r.boards.find((b) => b.kind === "new") || r.boards[0] || null;
      if (lamp) lamp.bundled = r.bundled;
      if (lamp && lamp.kind === "lamp" && S.ip !== lamp.port && !snap.running) set("ip", lamp.port);
    }
  } catch (e) { /* not available on this system */ }
  renderLamp();
}
async function lampInstall() {
  if (!lamp || installing) return;
  installing = true; installPct = 0; renderLamp();
  const tick = setInterval(async () => { try { installPct = await TAURI("lamp_progress"); renderLamp(); } catch (e) {} }, 400);
  try {
    const r = await TAURI("lamp_install", {port: lamp.port});
    toast(t(r.press_rst ? "lamp_rst" : "lamp_done"));
  } catch (e) { toast(String(e)); }
  clearInterval(tick);
  installing = false; lamp = null;
  lampScan();
}
async function lampPower(value) {
  try {
    const r = await TAURI("lamp_set", {port: lamp.port, key: "max_ma", value});
    lamp.max_ma = r.max_ma;
    toast(t("saved"));
  } catch (e) { toast(String(e)); }
  $("lamp-psu").blur();
  renderLamp();
}

/* Wi-Fi and MQTT (Home Assistant / Focus Home). The board never tells its passwords, nor even
   its network name: what was last sent is remembered here (passwords excepted). */
const net = {saving: false, done: 0, total: 0, filled: false, open: null};
const NET_KEY = "lumiflow.net";
const NET_FIELDS = {ssid: "net-ssid", host: "net-host", port: "net-port", user: "net-user"};
function netSaved() { try { return JSON.parse(localStorage.getItem(NET_KEY)) || {}; } catch (e) { return {}; } }
// Settings the board still lacks (firmware 0.4.1+ tells which ones it has, never their values).
function netMissing(stored, sending = {}) {
  if (!stored) return [];
  const list = [];
  if (!stored.ssid && !sending.wifiSsid) list.push(t("net_ssid"));
  if (!stored.mqtt_host && !sending.mqttHost) list.push(t("net_host"));
  if (!stored.mqtt_user && !sending.mqttUser) list.push(t("net_user"));
  if (!stored.mqtt_pass && !sending.mqttPass) list.push(t("net_mpass"));
  return list.map((s) => s.charAt(0).toLowerCase() + s.slice(1)); // "MQTT" keeps its capitals
}
function renderNet(isLamp) {
  if (!net.filled) {
    const saved = netSaved();
    for (const [k, id] of Object.entries(NET_FIELDS)) $(id).value = saved[k] || "";
    net.filled = true;
  }
  const ok = isLamp && lamp.network, paired = isLamp && lamp.paired;
  let wifi = ["", "—"], mqtt = ["", "—"], hint;
  if (!isLamp) hint = lampBusy ? t("lamp_busy") : t("net_need_board");
  else if (!ok) { wifi = mqtt = ["warn", t("net_old")]; hint = t("net_need_update"); }
  else if (paired) { wifi = mqtt = ["", t("net_paired")]; hint = t("net_paired_hint"); }
  else {
    wifi = lamp.wifi ? ["ok", lamp.ip ? t("net_on_ip", {ip: lamp.ip}) : t("net_on")] : ["bad", t("net_off")];
    mqtt = lamp.mqtt ? ["ok", t("net_on")] : ["bad", t("net_off")];
    const missing = netMissing(lamp.stored);
    hint = lamp.mqtt ? t("net_all_ok")
      : missing.length ? t("net_missing", {list: missing.join(", ")})
      : lamp.wifi ? t("net_mqtt_hint") : t("net_wifi_hint");
  }
  setState("net-wifi-state", wifi);
  setState("net-mqtt-state", mqtt);
  const sum = !isLamp ? ["", "—"] : !ok ? ["warn", t("net_old")] : paired ? ["", t("net_paired")]
    : lamp.mqtt ? ["ok", t("cfg_net_ok")] : lamp.wifi ? ["bad", t("cfg_mqtt_off")] : ["bad", t("cfg_wifi_off")];
  accSum("net", sum);
  if (isLamp) accDefault("net", !ok || (!paired && !lamp.mqtt));
  $("net-status-hint").textContent = hint;
  // the form stays folded once the board is connected; it opens by itself when something is missing
  if (net.open === null && isLamp && ok && !paired) net.open = !lamp.wifi || !lamp.mqtt;
  const open = !!net.open || net.saving;
  $("net-form").hidden = !open || !ok || paired;
  $("net-edit-row").hidden = open || !ok || paired;
  $("net-edit").textContent = t("net_edit");
  const can = ok && !lampBusy && !installing && !net.saving;
  document.querySelectorAll("#net-form input").forEach((i) => (i.disabled = !can));
  $("net-save").disabled = !can;
  $("net-save").textContent = net.saving ? t("net_saving") : t("net_save");
  $("net-progress").hidden = !net.saving;
  $("net-progress").textContent = t("net_progress", {d: Math.min(net.done + 1, net.total || 1), n: net.total || "…"});
}
async function netSave() {
  if (!lamp || lamp.kind !== "lamp" || net.saving) return;
  const saved = netSaved();
  const val = (id) => $(id).value.trim();
  const now = {ssid: val("net-ssid"), host: val("net-host"), port: val("net-port"), user: val("net-user")};
  // Send what changed since the last time, everything when the board is not connected yet
  const all = !lamp.wifi || !lamp.mqtt;
  const changed = (k) => now[k] && (all || now[k] !== (saved[k] || ""));
  const port = now.port ? Math.round(+now.port) : 0;
  if (now.port && !(port >= 1 && port <= 65535)) { toast(t("net_bad_port")); return; }
  const args = {
    port: lamp.port,
    wifiSsid: changed("ssid") ? now.ssid : null,
    wifiPass: $("net-wpass").value || null,
    mqttHost: changed("host") ? now.host : null,
    mqttPort: port && port !== (+saved.port || 1883) ? port : null,
    mqttUser: changed("user") ? now.user : null,
    mqttPass: $("net-mpass").value || null,
  };
  // Do not leave the board half set up: everything it needs for MQTT must be there after saving
  const still = netMissing(lamp.stored, args);
  if (still.length) { toast(t("net_missing_save", {list: still.join(", ")})); return; }
  if (Object.entries(args).every(([k, v]) => k === "port" || v === null)) { toast(t("net_nothing")); return; }
  net.saving = true; net.done = 0; net.total = 0;
  renderLamp();
  const tick = setInterval(async () => {
    try { const p = await TAURI("lamp_network_progress"); net.done = p.done; net.total = p.total; renderLamp(); } catch (e) {}
  }, 400);
  try {
    const r = await TAURI("lamp_network", args);
    try { localStorage.setItem(NET_KEY, JSON.stringify({...saved, ...Object.fromEntries(Object.entries(now).filter(([, v]) => v))})); } catch (e) {}
    $("net-wpass").value = ""; $("net-mpass").value = "";
    Object.assign(lamp, {port: r.port, wifi: r.wifi, mqtt: r.mqtt, ip: r.ip, stored: r.stored || lamp.stored});
    toast(r.mqtt ? t("net_done_ok") : r.wifi ? t("net_done_wifi") : t("net_done_nowifi"));
    if (r.mqtt) net.open = false;
  } catch (e) { toast(String(e)); }
  clearInterval(tick);
  net.saving = false;
  renderLamp();
  lampScan();
}

/* ---------------------------------------------------------------- settings */
function set(key, value) {
  S[key] = value;
  renderControls();
  clearTimeout(saveTimer);
  saveTimer = setTimeout(async () => {
    await api("/api/settings", S);
    saveTimer = null;
  }, 250);
  if (RESTART_KEYS.has(key) && snap.running) {
    clearTimeout(restartTimer);
    restartTimer = setTimeout(async () => {
      await api("/api/settings", S);
      await api("/api/start", {mode: snap.state.mode || "sync"});
    }, 700);
  }
}
const drv = () => drivers.find((d) => d.id === S.driver) || drivers[0] || {id: "govee", default_leds: 28, max_leds: 28};
const effLeds = () => Math.max(1, Math.min(drv().max_leds, S.leds || drv().default_leds));
// Manual layout: the counts never add up to more than the total (the last sides are shortened).
function fitLayout(layout, total) {
  const out = layout.slice();
  let extra = out.reduce((a, b) => a + b, 0) - total;
  for (let i = 3; i >= 0 && extra > 0; i--) { const c = Math.min(extra, out[i]); out[i] -= c; extra -= c; }
  return out;
}
// Strip position -> index in the clockwise list from the bottom-left corner (same as the engine).
function stripOrder(c) {
  const n = c.reduce((a, b) => a + b, 0), idx = [...Array(n).keys()];
  if (!n) return idx;
  const [l, tp, r, b] = c, rev = !!S.reverse;
  const shift = (rev ? [0, b + r + tp, b + r, b] : [0, l, l + tp, l + tp + r])[(S.corner || 0) % 4];
  if (rev) idx.reverse();
  const k = (shift + (S.rotate || 0)) % n;
  return idx.slice(k).concat(idx.slice(0, k));
}
// For each start corner: the way the strip goes [clockwise, counterclockwise], seen from the front.
const DIRS = [["dir_up", "dir_right"], ["dir_right", "dir_down"], ["dir_down", "dir_left"], ["dir_left", "dir_up"]];
function scaleLayout(layout, n) {
  const total = layout.reduce((a, b) => a + b, 0) || 1;
  const exact = layout.map((v) => (v * n) / total);
  const counts = exact.map(Math.floor);
  const order = [0, 1, 2, 3].sort((a, b) => exact[b] - counts[b] - (exact[a] - counts[a]));
  let rest = n - counts.reduce((a, b) => a + b, 0);
  for (const i of order) { if (rest-- > 0) counts[i]++; }
  return counts;
}

/* ---------------------------------------------------------------- preview */
const previews = {};
function segRects(c) {
  const X0 = 70, Y0 = 70, SW = 860, SH = 480, T = 26, OFF = 16;
  const out = [];
  const gap = (len) => Math.min(6, len * 0.25);
  for (let j = 0; j < c[0]; j++) { const l = SH / c[0], g = gap(l); out.push({x: X0 - OFF - T, y: Y0 + SH - (j + 1) * l + g / 2, w: T, h: l - g, side: 0}); }
  for (let j = 0; j < c[1]; j++) { const l = SW / c[1], g = gap(l); out.push({x: X0 + j * l + g / 2, y: Y0 - OFF - T, w: l - g, h: T, side: 1}); }
  for (let j = 0; j < c[2]; j++) { const l = SH / c[2], g = gap(l); out.push({x: X0 + SW + OFF, y: Y0 + j * l + g / 2, w: T, h: l - g, side: 2}); }
  for (let j = 0; j < c[3]; j++) { const l = SW / c[3], g = gap(l); out.push({x: X0 + SW - (j + 1) * l + g / 2, y: Y0 + SH + OFF, w: l - g, h: T, side: 3}); }
  return out;
}
function el(name, attrs, parent) {
  const e = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
  if (parent) parent.appendChild(e);
  return e;
}
function ensurePreview(id, counts) {
  const svg = $(id), key = counts.join(",");
  if (previews[id] && previews[id].key === key) return previews[id];
  svg.innerHTML = "";
  const defs = el("defs", {}, svg);
  const f = el("filter", {id: id + "-blur", x: "-50%", y: "-50%", width: "200%", height: "200%"}, defs);
  el("feGaussianBlur", {stdDeviation: "52"}, f);
  // the screen itself: deep violet to navy, as in the 1.1 design
  const sg = el("linearGradient", {id: id + "-scr", x1: "0", y1: "0", x2: "1", y2: "1"}, defs);
  el("stop", {offset: "0", "stop-color": "#140e26"}, sg);
  el("stop", {offset: ".55", "stop-color": "#0a101d"}, sg);
  el("stop", {offset: "1", "stop-color": "#0c1528"}, sg);
  // 1.1: the light leaves the screen's edges and spreads outwards, all the way round (the
  // patches of neighbouring sides meet in the corners once blurred)
  const glow = el("g", {filter: `url(#${id}-blur)`, class: "halo"}, svg);
  // In the main preview the halo is made of soft HTML ellipses (radial gradients) behind the
  // drawing instead of blurred SVG shapes: WebKitGTK blurs large SVG shapes unevenly and left
  // square-edged patches. Gradients are soft by construction, and cheap to recolour.
  const wrap = svg.parentElement && svg.parentElement.classList.contains("pv-wrap") ? svg.parentElement : null;
  let soft = null;
  if (wrap) {
    wrap.querySelectorAll(".halo-d").forEach((n) => n.remove());
    soft = document.createElement("div");
    soft.className = "halo-d";
    wrap.insertBefore(soft, svg);
  }
  el("rect", {x: 70, y: 70, width: 860, height: 480, rx: 16, class: "screen", style: `fill:url(#${id}-scr)`}, svg);
  const label = el("text", {x: 500, y: 330, class: "scr-label"}, svg);
  label.textContent = "LUMIFLOW";
  // The glow is made of a few patches per side (each the average of its LEDs): blurring one
  // shape per LED was too slow with hundreds of LEDs.
  const rects = segRects(counts), leds = [], glows = [];
  // Neighbouring patches overlap by half their length and are half transparent, so their colours
  // blend into one another instead of meeting at a line; the corners are covered the same way.
  const OUT = 30, IN = 40, END = 60;
  let first = 0;
  counts.forEach((n, side) => {
    const g = Math.min(n, 8);
    for (let k = 0; k < g; k++) {
      const a = first + Math.floor((k * n) / g), b = first + Math.floor(((k + 1) * n) / g);
      const part = rects.slice(a, b);
      let x = Math.min(...part.map((r) => r.x)), y = Math.min(...part.map((r) => r.y));
      let w = Math.max(...part.map((r) => r.x + r.w)) - x, h = Math.max(...part.map((r) => r.y + r.h)) - y;
      const ov = (side === 0 || side === 2 ? h : w) / 2; // overlap with the neighbours
      const ext = (k === 0 || k === g - 1 ? END : 0) + ov;
      if (side === 0) { x -= OUT; w += OUT + IN; y -= ext; h += 2 * ext; }
      if (side === 2) { x -= IN; w += OUT + IN; y -= ext; h += 2 * ext; }
      if (side === 1) { y -= OUT; h += OUT + IN; x -= ext; w += 2 * ext; }
      if (side === 3) { y -= IN; h += OUT + IN; x -= ext; w += 2 * ext; }
      let node;
      if (soft) {
        // the viewBox is -200 -200 1400 1020; the ellipse reaches a bit further than the patch
        const P = 90;
        node = document.createElement("i");
        node.style.left = ((x - P + 200) / 14) + "%";
        node.style.top = ((y - P + 200) / 10.2) + "%";
        node.style.width = ((w + 2 * P) / 14) + "%";
        node.style.height = ((h + 2 * P) / 10.2) + "%";
        node.style.opacity = "0";
        soft.appendChild(node);
      } else node = el("rect", {x, y, width: w, height: h, rx: 40, class: "led idle"}, glow);
      glows.push({node, a, b});
    }
    first += n;
  });
  for (const r of rects) leds.push(el("rect", {x: r.x, y: r.y, width: r.w, height: r.h, rx: Math.min(8, r.w / 2, r.h / 2), class: "led led-r idle"}, svg));
  return (previews[id] = {key, leds, glows});
}
function paintPreview(id, counts, colors) {
  const p = ensurePreview(id, counts);
  const live = colors.length === p.leds.length && colors.length > 0;
  p.leds.forEach((n, i) => {
    n.classList.toggle("idle", !live);
    n.style.fill = live ? colors[i] : "";
  });
  for (const g of p.glows) {
    g.node.classList.toggle("idle", !live);
    const c = live ? hexAvg(colors.slice(g.a, g.b)) : "";
    if (g.node.tagName === "I") g.node.style.background = c ? `radial-gradient(closest-side,${c},${c} 20%,transparent)` : "";
    else g.node.style.fill = c;
    // a dark part of the screen gives no light: fade its patch out instead of painting a dark
    // blot over the glow of its neighbours
    const m = c && c.match(/\d+/g);
    const lum = m ? Math.max(+m[0], +m[1], +m[2]) / 255 : 0;
    g.node.style.opacity = live ? ((g.node.tagName === "I" ? 0.9 : 0.62) * Math.min(1, lum / 0.6)).toFixed(2) : "0";
  }
}
function hexAvg(list) {
  if (!list.length) return null;
  let r = 0, g = 0, b = 0;
  for (const h of list) { r += parseInt(h.slice(1, 3), 16); g += parseInt(h.slice(3, 5), 16); b += parseInt(h.slice(5, 7), 16); }
  const n = list.length;
  return `rgb(${Math.round(r / n)},${Math.round(g / n)},${Math.round(b / n)})`;
}
/* The window's glow keeps the hue of each side but not its dullness: an average of screen pixels
   is dark and greyish, which made the glow almost invisible. Lift it to full brightness and push
   it away from grey (LEDs are not affected: this is only the page's decoration). */
function vivid(rgb) {
  const m = rgb && rgb.match(/\d+/g);
  if (!m) return rgb;
  let [r, g, b] = m.map(Number);
  const mx = Math.max(r, g, b);
  if (mx < 8) return null; // black: keep the previous glow
  const avg = (r + g + b) / 3;
  [r, g, b] = [r, g, b].map((v) => avg + (v - avg) * 1.6);
  const k = 255 / Math.max(r, g, b, 1);
  [r, g, b] = [r, g, b].map((v) => Math.round(Math.min(255, Math.max(0, v * k))));
  return `rgb(${r},${g},${b})`;
}
function paintBackground(counts, colors) {
  const root = document.documentElement.style;
  const live = colors.length === counts.reduce((a, b) => a + b, 0) && colors.length > 0;
  document.body.classList.toggle("idle", !live);
  if (!live) { ["l", "t", "r", "b"].forEach((k) => root.removeProperty("--c" + k)); return; }
  let i = 0;
  ["l", "t", "r", "b"].forEach((k, side) => {
    const part = colors.slice(i, i + counts[side]); i += counts[side];
    const c = vivid(hexAvg(part));
    if (c) root.setProperty("--c" + k, c);
  });
}

/* ---------------------------------------------------------------- rendering */
function setRange(id, value, fmt) {
  const inp = $(id);
  if (document.activeElement !== inp) inp.value = value;
  const min = +inp.min, max = +inp.max;
  inp.style.setProperty("--p", ((value - min) / (max - min)) * 100 + "%");
  $("o-" + id).textContent = fmt(value);
}
function renderControls() {
  if (!loaded) return;
  setRange("brightness", S.brightness, (v) => Math.round(v) + "%");
  setRange("saturation", S.saturation, (v) => Math.round(v * 100) + "%");
  setRange("depth", S.depth, (v) => Math.round(v * 100) + "%");
  for (const id of ["login", "autostart", "off_on_exit", "single"]) {
    $(id).classList.toggle("on", !!S[id]);
    $(id).setAttribute("aria-checked", !!S[id]);
  }
  if (document.activeElement !== $("ip")) $("ip").value = S.ip;
  if (document.activeElement !== $("bridge")) $("bridge").value = S.bridge || "";
  document.querySelectorAll("#lang button").forEach((b) => b.classList.toggle("on", b.dataset.v === L));
  document.querySelectorAll("#close_action button").forEach((b) => b.classList.toggle("on", b.dataset.v === S.close_action));
  $("close-field").hidden = !snap.tray;
  document.querySelectorAll("#presets button").forEach((b) => b.classList.toggle("sel", b.dataset.p === S.preset));
  document.querySelectorAll("#drivers .tile").forEach((b) => b.classList.toggle("sel", b.dataset.d === S.driver));
  const d = drv(), n = effLeds();
  $("leds").max = d.max_leds;
  if (document.activeElement !== $("leds")) $("leds").value = n;
  $("rotate").max = Math.max(0, n - 1);
  if (document.activeElement !== $("rotate")) $("rotate").value = S.rotate;
  renderLayout(n);
  $("driver-note").textContent = t("note_" + d.id);
  // a wired strip is addressed by its serial port, network ones by IP
  $("ip").placeholder = d.id === "serial" ? "/dev/ttyACM0" : "192.168.1.50";
  $("ip").inputMode = d.id === "serial" ? "text" : "decimal";
  document.querySelector('[data-i="ip"]').textContent = t(d.id === "serial" ? "port" : "ip");
  $("leds-hint").textContent = t("max_leds", {n: d.max_leds});
  renderLamp();
  renderSummary();
  renderUpd();
  $("net-host").placeholder = t("net_host_ph");
  $("net-port").placeholder = t("net_port_ph");
  $("calib-hint").textContent = t("calib_hint");
  renderPreviews();
}
function renderLayout(total) {
  const manual = !!S.layout_manual, c = counts(), sum = c.reduce((a, b) => a + b, 0);
  document.querySelectorAll("#lay-mode button").forEach((b) => b.classList.toggle("on", (b.dataset.v === "manual") === manual));
  document.querySelectorAll("input.side").forEach((inp) => {
    const i = +inp.dataset.side;
    inp.readOnly = !manual;
    if (manual) inp.max = Math.max(0, total - (S.layout.reduce((a, b) => a + b, 0) - S.layout[i]));
    else inp.removeAttribute("max");
    if (document.activeElement !== inp) { inp.value = manual ? S.layout[i] : c[i]; inp.classList.remove("bad"); }
  });
  accSum("layout", null, t("cfg_leds", {n: total}) + " · " + t(manual ? "lay_manual" : "lay_auto"));
  accDefault("layout", false);
  accDefault("test", false);
  // one short line under the sides: the count, and in manual mode how to count them
  $("lay-count").textContent = !manual ? t("lay_auto_count", {n: total})
    : (sum < total ? t("lay_left", {n: sum, total, rest: total - sum}) : t("lay_full", {n: sum, total})) + " " + t("lay_manual_hint");
  const corner = (S.corner || 0) % 4;
  document.querySelectorAll("#corners button").forEach((b) => b.classList.toggle("on", +b.dataset.c === corner));
  document.querySelectorAll("#dir button").forEach((b) => {
    const ccw = b.dataset.v === "ccw";
    b.textContent = t(DIRS[corner][ccw ? 1 : 0]);
    b.classList.toggle("on", ccw === !!S.reverse);
  });
}
function counts() {
  const n = effLeds();
  if (S.layout_manual) {
    const m = fitLayout(S.layout, n);
    if (m.some((v) => v > 0)) return m;
  }
  return scaleLayout(S.layout, n);
}
let painted = "", bgAt = 0;
function renderPreviews() {
  if (!loaded) return;
  const c = counts(), raw = snap.colors || [], n = c.reduce((a, b) => a + b, 0);
  // the engine sends colors in strip order; the previews draw them side by side
  let colors = [];
  if (raw.length === n && n > 0) {
    colors = new Array(n);
    stripOrder(c).forEach((bi, k) => (colors[bi] = raw[k]));
  }
  // only the preview on screen is painted, and only when something changed (still screen)
  const id = showPage.cur === "config" ? "pv-strip" : showPage.cur === "sync" ? "pv-main" : null;
  const key = id + "|" + c.join(",") + "|" + [S.corner, S.reverse, S.rotate].join(",") + "|" + raw.join("");
  if (key !== painted) {
    painted = key;
    if (id) paintPreview(id, c, colors);
  }
  // the background follows the screen a few times a second at most
  const now = Date.now();
  if (now - bgAt > 400) { bgAt = now; paintBackground(c, colors); }
}
function renderStatus() {
  const st = snap.state || {}, mode = st.mode || "sync";
  const pill = $("pill");
  pill.className = "pill";
  let text, label;
  if (st.v === "running") {
    pill.classList.add("run");
    text = mode === "sync" ? `${t("s_sync")}${snap.fps ? " · " + Math.round(snap.fps) + " fps" : ""}` : t("s_test");
    label = mode === "sync" ? t("pw_stop") : t("t_stop");
  } else if (st.v === "starting") {
    pill.classList.add("busy");
    text = st.code === "capture" ? t("s_capture") : t("s_connecting");
    label = st.code === "capture" ? t("pw_capture") : "";
  } else if (st.v === "error") {
    pill.classList.add("err");
    text = t("s_error");
    const base = t("e_" + st.code);
    label = base + (st.msg && st.code !== "no_ip" ? ": " + st.msg : "");
  } else {
    text = S.ip ? t("s_ready") : t("s_off");
    label = t("pw_start");
  }
  $("pill-text").textContent = text;
  $("power-label").textContent = label;
  $("power").classList.toggle("on", st.v === "running" && mode === "sync");
  $("screen-row").hidden = !snap.screen_saved;
  $("power").classList.toggle("busy-pulse", st.v === "starting");
  // the Gemini-style bar at the bottom of the Sync page: same state, plus the layout in short
  $("sbar-btn").classList.toggle("on", st.v === "running" && mode === "sync");
  $("sbar-btn").setAttribute("aria-label", label || text);
  $("sbar-main").textContent = text;
  const lay = $("sum-layout").textContent;
  $("sbar-sub").textContent = lay ? " · " + lay : "";
  const warn = st.code === "net_warning" ? st.msg : "";
  if (warn && warn !== lastWarn) toast(t("e_net") + ": " + warn);
  lastWarn = warn;
  const tm = st.v === "running" ? mode : "";
  $("test-rainbow").textContent = tm === "rainbow" ? t("t_stop") : t("t_rainbow");
  $("test-edges").textContent = tm === "edges" ? t("t_stop") : t("t_edges");
  $("test-rainbow").classList.toggle("on", tm === "rainbow");
  $("test-edges").classList.toggle("on", tm === "edges");
}
function renderStatic() {
  document.documentElement.lang = L;
  document.querySelectorAll("[data-i]").forEach((e) => (e.textContent = t(e.dataset.i)));
  const nav = $("nav");
  nav.innerHTML = "";
  for (const [id, icon] of [["sync", ICONS.sync], ["strip", ICONS.strip], ["settings", ICONS.settings]]) {
    const b = document.createElement("button");
    b.dataset.page = id;
    b.innerHTML = icon + `<span>${t("nav_" + id)}</span>`;
    b.onclick = () => showPage(id);
    nav.appendChild(b);
  }
  showPage(showPage.cur || "sync", true);
  const pt = $("presets");
  pt.innerHTML = "";
  for (const p of ["responsive", "balanced", "soft"]) {
    const b = document.createElement("button");
    b.className = "mode-pill";
    b.dataset.p = p;
    b.title = t("p_" + p + "_d");
    b.textContent = t("p_" + p);
    b.onclick = () => applyPreset(p);
    pt.appendChild(b);
  }
  const dt = $("drivers");
  dt.innerHTML = "";
  for (const d of drivers) {
    const b = document.createElement("button");
    b.className = "glass tile drv";
    b.dataset.d = d.id;
    const g = DRIVER_COLORS[d.id] || DRIVER_COLORS.wled;
    b.style.setProperty("--g1", g[0]);
    b.style.setProperty("--g2", g[1]);
    b.innerHTML = `<span class="ic">${t("d_" + d.id).slice(0, 2)}</span><b>${t("d_" + d.id)}</b><small>${t("d_" + d.id + "_d")}</small>`;
    b.onclick = () => { if (S.driver === d.id) return; set("driver", d.id); set("leds", 0); };
    dt.appendChild(b);
  }
  $("quit").textContent = t("quit");
  $("m-hide").textContent = t("close_hide");
  $("m-quit").textContent = t("close_quit");
  renderControls();
  renderStatus();
}
function showPage(id, keep) {
  showPage.cur = id;
  document.querySelectorAll(".page").forEach((p) => (p.hidden = p.id !== "page-" + id));
  const navId = id === "config" ? "strip" : id; // Configuration belongs to the Light strip page
  document.querySelectorAll("#nav button").forEach((b) => b.classList.toggle("on", b.dataset.page === navId));
  if (id === "config") document.querySelector("main").scrollTop = 0;
  if (!keep) { try { localStorage.setItem("lumiflow.page", id); } catch (e) {} }
  if (id === "strip" || id === "config") lampScan();
}
function applyPreset(p) {
  Object.assign(S, presets[p] || {});
  set("preset", p);
}

/* ---------------------------------------------------------------- actions */
async function toggleMode(mode) {
  if (snap.running && (snap.state.mode || "sync") === mode) { await api("/api/stop", {}); return; }
  if (!S.ip) { toast(t("e_no_ip")); showPage("strip"); $("ip").focus(); return; }
  clearTimeout(saveTimer);
  await api("/api/settings", S);
  await api("/api/start", {mode});
}

function bind() {
  $("power").onclick = () => toggleMode("sync");
  $("sbar-btn").onclick = () => toggleMode("sync");
  $("sbar-lay").onclick = () => $("open-config").click();
  $("test-rainbow").onclick = () => toggleMode("rainbow");
  $("test-edges").onclick = () => toggleMode("edges");
  for (const id of ["brightness", "saturation", "depth"]) $(id).oninput = (e) => set(id, parseFloat(e.target.value));
  for (const id of ["login", "autostart", "off_on_exit", "single"]) $(id).onclick = () => set(id, !S[id]);
  $("forget-screen").onclick = async () => { if (TAURI) await TAURI("forget_screen"); toast(t("screen_forgot")); };
  $("ip").oninput = (e) => set("ip", e.target.value.trim());
  $("bridge").oninput = (e) => set("bridge", e.target.value.trim());
  $("lamp-install").onclick = lampInstall;
  $("lamp-psu").onchange = (e) => lampPower(+e.target.value);
  $("net-save").onclick = netSave;
  $("upd-check").onclick = () => updCheck(true);
  $("upd-install").onclick = updInstall;
  $("upd-notes").onclick = () => { upd.notes = !upd.notes; renderUpd(); };
  $("net-edit").onclick = () => { net.open = true; renderLamp(); $("net-ssid").focus(); };
  document.querySelectorAll(".acc").forEach((a) => {
    a.querySelector(".acc-head").onclick = () => accSet(a.dataset.acc, !a.classList.contains("open"), true);
  });
  $("open-config").onclick = () => showPage("config");
  $("config-back").onclick = () => showPage("strip");
  document.querySelectorAll("#net-form input").forEach((i) => (i.onkeydown = (e) => { if (e.key === "Enter") netSave(); }));
  document.querySelectorAll("#lang button").forEach((b) => (b.onclick = () => { L = b.dataset.v; set("lang", L); renderStatic(); }));
  // Numbers are typed, and applied when the field is left or Enter is pressed (not at each key).
  const onCommit = (inp, fn) => {
    inp.onchange = () => fn(inp);
    inp.onkeydown = (e) => { if (e.key === "Enter") inp.blur(); };
  };
  onCommit($("leds"), (inp) => {
    const v = Math.min(drv().max_leds, Math.round(+inp.value));
    if (!(v >= 1)) { renderControls(); return; }
    if (S.layout_manual) S.layout = fitLayout(S.layout, v);
    set("leds", v);
  });
  onCommit($("rotate"), (inp) => set("rotate", Math.max(0, Math.min(effLeds() - 1, Math.round(+inp.value) || 0))));
  document.querySelectorAll("input.side").forEach((inp) => {
    inp.oninput = () => inp.classList.toggle("bad", inp.max !== "" && +inp.value > +inp.max);
    onCommit(inp, () => {
      if (!S.layout_manual) return;
      const i = +inp.dataset.side, max = +inp.max;
      let v = Math.max(0, Math.round(+inp.value) || 0);
      if (v > max) { v = max; toast(t("lay_capped", {n: max})); }
      const lay = S.layout.slice();
      lay[i] = v;
      set("layout", lay);
    });
  });
  document.querySelectorAll("#lay-mode button").forEach((b) => (b.onclick = () => {
    const manual = b.dataset.v === "manual";
    if (manual === !!S.layout_manual) return;
    // start from what is shown: the automatic counts become the manual ones (and back, the
    // manual counts become the proportions)
    if (manual) S.layout = scaleLayout(S.layout, effLeds());
    set("layout_manual", manual);
  }));
  document.querySelectorAll("#corners button").forEach((b) => (b.onclick = () => set("corner", +b.dataset.c)));
  document.querySelectorAll("#dir button").forEach((b) => (b.onclick = () => set("reverse", b.dataset.v === "ccw")));
  document.querySelectorAll("#close_action button").forEach((b) => (b.onclick = () => set("close_action", b.dataset.v)));
  const answer = async (action) => {
    $("modal").hidden = true;
    try { await api("/api/window", {action, remember: $("m-remember").checked && action !== "cancel"}); } catch (e) {}
    if (action !== "cancel" && $("m-remember").checked) { S.close_action = action; renderControls(); }
    $("m-remember").checked = false;
  };
  $("m-hide").onclick = () => answer("hide");
  $("m-quit").onclick = () => answer("quit");
  $("m-cancel").onclick = () => answer("cancel");
  document.addEventListener("keydown", (e) => { if (e.key === "Escape" && !$("modal").hidden) answer("cancel"); });
  $("quit").onclick = async () => {
    try { await api("/api/quit", {}); } catch (e) {}
    document.body.innerHTML = `<p style="position:fixed;inset:0;display:grid;place-items:center;color:#aaa;font:16px system-ui">${t("quit")} ✓</p>`;
  };
}

/* ---------------------------------------------------------------- app updates */
// Lumiflow checks GitHub at start and every 6 hours; Settings shows the result and installs.
const upd = {info: null, error: "", checking: false, busy: false, pct: 0, notes: false, told: ""};
async function updCheck(manual) {
  if (!TAURI || upd.busy) return;
  upd.checking = true; renderUpd();
  try {
    upd.info = await TAURI("app_update_check");
    upd.error = "";
    if (upd.info.available && upd.told !== upd.info.latest) {
      upd.told = upd.info.latest;
      if (!manual) toast(t("upd_toast", {v: upd.info.latest}));
    }
  } catch (e) { upd.error = String(e); }
  upd.checking = false;
  renderUpd();
}
function renderUpd() {
  if (!loaded) return;
  $("upd-panel").hidden = !TAURI;
  const i = upd.info, st = $("upd-state");
  let pill = ["", ""], text = "";
  if (upd.busy) { pill = ["warn", t("upd_busy")]; text = t("upd_installing", {p: upd.pct}); }
  else if (upd.checking && !i) { pill = ["", t("upd_checking")]; }
  else if (upd.error && !i) { pill = ["bad", t("upd_err")]; text = t("upd_err_text"); }
  else if (i && i.available) {
    pill = ["warn", t("upd_new", {v: i.latest})];
    text = i.can_install ? t("upd_text_new", {v: i.latest, cur: i.current}) : t("upd_text_manual", {v: i.latest, page: i.page});
  } else if (i) { pill = ["ok", t("upd_ok")]; text = t("upd_text_ok", {v: i.current}); }
  setState("upd-state", pill);
  st.hidden = !pill[1];
  $("upd-text").textContent = text;
  $("upd-install").hidden = !(i && i.can_install) || upd.busy;
  $("upd-install").textContent = t("upd_install");
  $("upd-notes").hidden = !(i && i.available && i.notes) || upd.busy;
  $("upd-notes").textContent = upd.notes ? t("upd_hide_notes") : t("upd_notes");
  $("upd-notes-box").hidden = !upd.notes || !(i && i.notes);
  $("upd-notes-box").textContent = (i && i.notes) || "";
  $("upd-check").hidden = upd.busy;
  $("upd-check").disabled = upd.checking;
  $("upd-check").textContent = upd.checking ? t("upd_checking") : t("upd_check");
  // a dot on Settings while a new version waits
  const nav = document.querySelector('#nav button[data-page="settings"]');
  if (nav) {
    let dot = nav.querySelector(".nav-dot");
    const show = !!(i && i.available);
    if (show && !dot) { dot = document.createElement("span"); dot.className = "nav-dot"; nav.append(dot); }
    if (!show && dot) dot.remove();
  }
}
async function updInstall() {
  const i = upd.info;
  if (!i || !i.can_install || upd.busy) return;
  upd.busy = true; upd.pct = 0; renderUpd();
  const tick = setInterval(async () => { try { upd.pct = await TAURI("app_update_progress"); renderUpd(); } catch (e) {} }, 300);
  try {
    // on success Lumiflow quits here and the new version starts by itself
    await TAURI("app_update_install", {url: i.asset.url, size: i.asset.size || 0});
  } catch (e) {
    toast(t("upd_failed", {e: String(e)}));
  }
  clearInterval(tick);
  upd.busy = false; renderUpd();
}

async function poll() {
  try {
    const data = await api("/api/state");
    snap = data;
    if (!loaded) {
      S = data.settings; drivers = data.drivers; presets = data.presets;
      L = S.lang || ((navigator.language || "en").toLowerCase().startsWith("fr") ? "fr" : "en");
      loaded = true;
      let page = "sync";
      try { page = localStorage.getItem("lumiflow.page") || "sync"; } catch (e) {}
      showPage.cur = ["sync", "strip", "config", "settings"].includes(page) ? page : "sync";
      renderStatic();
      if (data.state.v === "error" && data.state.code === "no_ip") showPage("strip");
      setTimeout(() => updCheck(false), 3000); // after start-up, quietly
    }
    const ver = "v" + data.version + (data.backend ? " · " + data.backend : "");
    if ($("version").textContent !== ver) { $("version").textContent = ver; $("about-version").textContent = ver; }
    renderStatus();
    renderPreviews();
    if (data.ask_close && $("modal").hidden) $("modal").hidden = false;
    $("close-field").hidden = !data.tray;
  } catch (e) { /* server gone: window is closing */ }
}

bind();
poll();
setInterval(() => { if (!document.hidden) poll(); }, 250);
setInterval(lampScan, 2500);
setInterval(() => updCheck(false), 6 * 3600 * 1000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) poll(); });
