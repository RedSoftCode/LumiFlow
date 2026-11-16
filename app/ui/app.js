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
                       serial: ["#5be38a", "#3fb8d0"]};
const RESTART_KEYS = new Set(["driver", "ip", "leds", "layout", "depth", "reverse", "rotate", "fps", "smooth",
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
// A board with the Lumiflow firmware is found, installed, updated and set up from here.
let lamp = null, lampBusy = false, installing = false, installPct = 0;
const PSU_AMPS = [2, 3, 4, 5, 8, 10, 15, 20]; // the board gets 80 % of the supply as its budget
function renderLamp() {
  const show = !!TAURI && loaded && drv().id === "serial";
  $("lamp").hidden = !show;
  if (!show) return;
  const isLamp = lamp && lamp.kind === "lamp";
  let msg = t("lamp_none"), action = "";
  if (installing) msg = t("lamp_installing", {p: installPct});
  else if (lampBusy) msg = (isLamp ? t("lamp_ok", {fw: lamp.fw, leds: lamp.leds}) + " " : "") + t("lamp_busy");
  else if (isLamp) { msg = t("lamp_ok", {fw: lamp.fw, leds: lamp.leds}); if (lamp.update) action = t("lamp_update", {v: lamp.bundled}); }
  else if (lamp && lamp.kind === "new") { msg = t("lamp_new"); if (lamp.bundled) action = t("lamp_install"); }
  else if (lamp) msg = t("lamp_other");
  $("lamp-status").textContent = msg;
  $("lamp-actions").hidden = !action || installing;
  $("lamp-install").textContent = action;
  const psu = isLamp && !lampBusy && !installing;
  $("lamp-psu-field").hidden = !psu;
  const sel = $("lamp-psu");
  if (psu && document.activeElement !== sel) {
    if (!sel.options.length) for (const a of PSU_AMPS) sel.add(new Option("5 V " + a + " A", a * 800));
    if (![...sel.options].some((o) => +o.value === lamp.max_ma)) sel.add(new Option(lamp.max_ma + " mA", lamp.max_ma));
    sel.value = lamp.max_ma;
  }
}
async function lampScan() {
  if (!TAURI || !loaded || installing || document.hidden || drv().id !== "serial" || showPage.cur !== "strip") return;
  try {
    const r = await TAURI("lamp_scan");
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
  } catch (e) { toast(String(e)); }
  $("lamp-psu").blur();
  renderLamp();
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
  el("feGaussianBlur", {stdDeviation: "34"}, f);
  const clip = el("clipPath", {id: id + "-clip"}, defs);
  el("rect", {x: 70, y: 70, width: 860, height: 480, rx: 16}, clip);
  const glowWrap = el("g", {"clip-path": `url(#${id}-clip)`}, svg);
  const glow = el("g", {filter: `url(#${id}-blur)`, opacity: ".7"}, glowWrap);
  el("rect", {x: 70, y: 70, width: 860, height: 480, rx: 16, class: "screen", "fill-opacity": ".35"}, svg);
  const label = el("text", {x: 500, y: 330, class: "scr-label"}, svg);
  label.textContent = "LUMIFLOW";
  const rects = segRects(counts), leds = [], glows = [];
  for (const r of rects) {
    const x = r.side === 2 ? r.x - 130 : r.x, y = r.side === 3 ? r.y - 130 : r.y;
    const w = r.side === 0 || r.side === 2 ? r.w + 130 : r.w, h = r.side === 1 || r.side === 3 ? r.h + 130 : r.h;
    glows.push(el("rect", {x, y, width: w, height: h, class: "led idle"}, glow));
  }
  for (const r of rects) leds.push(el("rect", {x: r.x, y: r.y, width: r.w, height: r.h, rx: Math.min(8, r.w / 2, r.h / 2), class: "led idle"}, svg));
  return (previews[id] = {key, leds, glows});
}
function paintPreview(id, counts, colors) {
  const p = ensurePreview(id, counts);
  const live = colors.length === p.leds.length;
  p.leds.forEach((n, i) => {
    if (live) { n.classList.remove("idle"); n.style.fill = colors[i]; p.glows[i].classList.remove("idle"); p.glows[i].style.fill = colors[i]; }
    else { n.classList.add("idle"); n.style.fill = ""; p.glows[i].classList.add("idle"); p.glows[i].style.fill = ""; p.glows[i].style.opacity = "0"; }
    if (live) p.glows[i].style.opacity = "1";
  });
}
function hexAvg(list) {
  if (!list.length) return null;
  let r = 0, g = 0, b = 0;
  for (const h of list) { r += parseInt(h.slice(1, 3), 16); g += parseInt(h.slice(3, 5), 16); b += parseInt(h.slice(5, 7), 16); }
  const n = list.length;
  return `rgb(${Math.round(r / n)},${Math.round(g / n)},${Math.round(b / n)})`;
}
function paintBackground(counts, colors) {
  const root = document.documentElement.style;
  const live = colors.length === counts.reduce((a, b) => a + b, 0) && colors.length > 0;
  document.body.classList.toggle("idle", !live);
  if (!live) { ["l", "t", "r", "b"].forEach((k) => root.removeProperty("--c" + k)); return; }
  let i = 0;
  ["l", "t", "r", "b"].forEach((k, side) => {
    const part = colors.slice(i, i + counts[side]); i += counts[side];
    const c = hexAvg(part);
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
  for (const id of ["reverse", "autostart", "off_on_exit", "single"]) {
    $(id).classList.toggle("on", !!S[id]);
    $(id).setAttribute("aria-checked", !!S[id]);
  }
  if (document.activeElement !== $("ip")) $("ip").value = S.ip;
  document.querySelectorAll("#lang button").forEach((b) => b.classList.toggle("on", b.dataset.v === L));
  document.querySelectorAll("#close_action button").forEach((b) => b.classList.toggle("on", b.dataset.v === S.close_action));
  $("close-field").hidden = !snap.tray;
  document.querySelectorAll("#presets .tile").forEach((b) => b.classList.toggle("sel", b.dataset.p === S.preset));
  document.querySelectorAll("#drivers .tile").forEach((b) => b.classList.toggle("sel", b.dataset.d === S.driver));
  const d = drv(), n = effLeds();
  document.querySelector('[data-for="leds"] output').textContent = n;
  document.querySelector('[data-for="rotate"] output').textContent = S.rotate;
  document.querySelectorAll("[data-layout]").forEach((s) => (s.querySelector("output").textContent = S.layout[+s.dataset.layout]));
  $("driver-note").textContent = t("note_" + d.id);
  // a wired strip is addressed by its serial port, network ones by IP
  $("ip").placeholder = d.id === "serial" ? "/dev/ttyACM0" : "192.168.1.50";
  $("ip").inputMode = d.id === "serial" ? "text" : "decimal";
  document.querySelector('[data-i="ip"]').textContent = t(d.id === "serial" ? "port" : "ip");
  $("leds-hint").textContent = t("max_leds", {n: d.max_leds});
  renderLamp();
  $("calib-hint").textContent = t("calib_hint");
  renderPreviews();
}
function counts() { return scaleLayout(S.layout, effLeds()); }
let painted = "";
function renderPreviews() {
  if (!loaded) return;
  const c = counts(), colors = snap.colors || [];
  // the blurred previews are costly to repaint: skip it while nothing changed (still screen)
  const key = c.join(",") + "|" + colors.join("");
  if (key === painted) return;
  painted = key;
  paintPreview("pv-main", c, colors);
  paintPreview("pv-strip", c, colors);
  paintBackground(c, colors);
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
    b.className = "glass tile";
    b.dataset.p = p;
    b.style.setProperty("--g1", PRESET_COLORS[p][0]);
    b.style.setProperty("--g2", PRESET_COLORS[p][1]);
    b.innerHTML = `<span class="ic">${ICONS[p]}</span><b>${t("p_" + p)}</b><small>${t("p_" + p + "_d")}</small>`;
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
    b.onclick = () => { set("driver", d.id); set("leds", 0); };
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
  document.querySelectorAll("#nav button").forEach((b) => b.classList.toggle("on", b.dataset.page === id));
  if (!keep) { try { localStorage.setItem("lumiflow.page", id); } catch (e) {} }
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
  $("test-rainbow").onclick = () => toggleMode("rainbow");
  $("test-edges").onclick = () => toggleMode("edges");
  for (const id of ["brightness", "saturation", "depth"]) $(id).oninput = (e) => set(id, parseFloat(e.target.value));
  for (const id of ["reverse", "autostart", "off_on_exit", "single"]) $(id).onclick = () => set(id, !S[id]);
  $("ip").oninput = (e) => set("ip", e.target.value.trim());
  $("lamp-install").onclick = lampInstall;
  $("lamp-psu").onchange = (e) => lampPower(+e.target.value);
  document.querySelectorAll("#lang button").forEach((b) => (b.onclick = () => { L = b.dataset.v; set("lang", L); renderStatic(); }));
  document.querySelectorAll(".stepper").forEach((s) => s.querySelectorAll("button").forEach((b) => (b.onclick = () => {
    const d = +b.dataset.d;
    if (s.dataset.for === "leds") set("leds", Math.max(1, Math.min(drv().max_leds, effLeds() + d)));
    else if (s.dataset.for === "rotate") set("rotate", Math.max(0, Math.min(effLeds() - 1, S.rotate + d)));
    else {
      const lay = S.layout.slice(), i = +s.dataset.layout;
      lay[i] = Math.max(0, Math.min(40, lay[i] + d));
      if (lay.reduce((a, b) => a + b, 0) > 0) set("layout", lay);
    }
  })));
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
      showPage.cur = ["sync", "strip", "settings"].includes(page) ? page : "sync";
      renderStatic();
      if (data.state.v === "error" && data.state.code === "no_ip") showPage("strip");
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
document.addEventListener("visibilitychange", () => { if (!document.hidden) poll(); });
