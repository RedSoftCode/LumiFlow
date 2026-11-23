// Lumiflow bridge firmware: Ethernet in, ESP-NOW out. See protocol.md, "Bridge protocol".
//
//  * screen sync: Lumiflow sends the screen ring over UDP 4210; the bridge maps it onto the lamps
//    of the active entertainment area and broadcasts one STREAM packet per frame
//  * everything else: each lamp is a Home Assistant light (MQTT discovery); the bridge relays
//    commands to the lamp and its state back
//  * it works without the PC and without Home Assistant: lamps keep their last state
//  * setup page on http://<bridge ip>/ (MQTT broker, radio channel)
#include <Arduino.h>
#include <ETH.h>
#include <WiFi.h>
#include <WiFiUdp.h>
#include <WebServer.h>
#include <ESPmDNS.h>
#include <Preferences.h>
#include <PubSubClient.h>
#include <ArduinoJson.h>
#include <esp_now.h>
#include <esp_wifi.h>

#include "lf_radio.h"
#include "version.h"

namespace R = lf::radio;

#ifndef LF_BOARD
#define LF_BOARD "bridge"
#endif
// Ethernet PHY wiring, per board (see platformio.ini)
#ifndef LF_ETH_ADDR
#define LF_ETH_ADDR 1
#endif
#ifndef LF_ETH_POWER
#define LF_ETH_POWER 16
#endif
#ifndef LF_ETH_MDC
#define LF_ETH_MDC 23
#endif
#ifndef LF_ETH_MDIO
#define LF_ETH_MDIO 18
#endif
#ifndef LF_ETH_CLOCK
#define LF_ETH_CLOCK ETH_CLOCK_GPIO0_IN
#endif

static const uint32_t STREAM_TIMEOUT_MS = 2000;
static const uint32_t LAMP_OFFLINE_MS = 35000;
static const uint32_t MIN_FRAME_GAP_MS = 14; // at most ~70 frames/s on the radio
static const uint8_t BROADCAST[6] = {0xff, 0xff, 0xff, 0xff, 0xff, 0xff};

// ------------------------------------------------------------------ state

struct Lamp {
  bool used = false;
  uint8_t mac[6] = {};
  char name[24] = {};
  uint16_t leds = 0;
  uint8_t segments = 1;
  char fw[9] = {};
  char board[9] = {};
  // runtime (not saved)
  bool online = false;
  uint32_t lastSeen = 0;
  bool on = false;
  R::Rgb color = {255, 180, 80};
  uint8_t bri = 180;
  bool streaming = false;
  bool overridden = false; // changed from Home Assistant during a sync
  bool announced = false;
};

struct Saved { // what goes to flash for each lamp
  uint8_t used, mac[6];
  char name[24];
  uint16_t leds;
  uint8_t segments;
  char fw[9], board[9];
};

struct AreaLamp {
  uint8_t id;
  float intensity, smooth;
  uint8_t nseg;
  float from[R::MAX_SEGMENTS], to[R::MAX_SEGMENTS];
  R::Rgb cur[R::MAX_SEGMENTS];
};

static Lamp lamps[R::MAX_LAMPS + 1]; // index = lamp id, 0 unused
static AreaLamp area[R::MAX_LAMPS];
static uint8_t areaCount = 0;
static String activeArea;

static Preferences prefs;
static WiFiUDP udp;
static WiFiClient netClient;
static PubSubClient mqtt(netClient);
static WebServer web(80);

static String bridgeId;
static String mqttHost, mqttUser, mqttPass;
static String adminPass; // protects the setup page (HTTP basic auth, user "admin")
static const uint32_t SETUP_WINDOW_MS = 10 * 60 * 1000;
static uint16_t mqttPort = 1883;
static uint8_t channel = 1;
static bool ethUp = false;
static uint32_t pairingUntil = 0;
static bool streaming = false;
static uint32_t lastRing = 0, lastSent = 0, lastMqttTry = 0, lastStatus = 0;
static uint8_t seq = 0;
static uint32_t frames = 0, fpsT = 0;
static float fps = 0;
static bool statusDirty = true;

static uint8_t ringBuf[14 + R::MAX_RING * 3 + 16];

// ESP-NOW receive callback runs in the Wi-Fi task: packets are queued and handled in loop().
struct RxPacket {
  uint8_t mac[6];
  uint8_t len;
  uint8_t data[R::MAX_PACKET];
};
static QueueHandle_t rxQueue;

static String topic(const String &rest) { return "focushome/bridge/" + bridgeId + "/" + rest; }
static String macStr(const uint8_t *m) {
  char b[18];
  snprintf(b, sizeof b, "%02x:%02x:%02x:%02x:%02x:%02x", m[0], m[1], m[2], m[3], m[4], m[5]);
  return b;
}

// ------------------------------------------------------------------ flash

static void saveLamps() {
  Saved s[R::MAX_LAMPS + 1];
  memset(s, 0, sizeof s);
  for (int i = 1; i <= R::MAX_LAMPS; i++) {
    const Lamp &l = lamps[i];
    s[i].used = l.used;
    memcpy(s[i].mac, l.mac, 6);
    memcpy(s[i].name, l.name, sizeof s[i].name);
    s[i].leds = l.leds;
    s[i].segments = l.segments;
    memcpy(s[i].fw, l.fw, 9);
    memcpy(s[i].board, l.board, 9);
  }
  prefs.putBytes("lamps", s, sizeof s);
}

static void loadLamps() {
  Saved s[R::MAX_LAMPS + 1];
  if (prefs.getBytes("lamps", s, sizeof s) != sizeof s) return;
  for (int i = 1; i <= R::MAX_LAMPS; i++) {
    if (!s[i].used) continue;
    Lamp &l = lamps[i];
    l.used = true;
    memcpy(l.mac, s[i].mac, 6);
    memcpy(l.name, s[i].name, sizeof l.name);
    l.name[sizeof l.name - 1] = 0;
    l.leds = s[i].leds;
    l.segments = s[i].segments;
    memcpy(l.fw, s[i].fw, 9);
    memcpy(l.board, s[i].board, 9);
  }
}

static void loadConfig() {
  prefs.begin("lfbridge", false);
  mqttHost = prefs.getString("mqtt_host", "");
  mqttUser = prefs.getString("mqtt_user", "");
  mqttPass = prefs.getString("mqtt_pass", "");
  adminPass = prefs.getString("admin_pass", "");
  mqttPort = prefs.getUShort("mqtt_port", 1883);
  channel = prefs.getUChar("channel", 1);
  if (channel < 1 || channel > 13) channel = 1;
  loadLamps();
}

// ------------------------------------------------------------------ radio

static void addPeer(const uint8_t *mac) {
  if (esp_now_is_peer_exist(mac)) return;
  esp_now_peer_info_t p = {};
  memcpy(p.peer_addr, mac, 6);
  p.channel = 0; // current channel
  p.ifidx = WIFI_IF_STA;
  p.encrypt = false;
  esp_now_add_peer(&p);
}

static void onRecv(const uint8_t *mac, const uint8_t *data, int len) {
  if (len <= 0 || len > int(R::MAX_PACKET)) return;
  RxPacket p;
  memcpy(p.mac, mac, 6);
  p.len = uint8_t(len);
  memcpy(p.data, data, len);
  xQueueSend(rxQueue, &p, 0);
}

static void startRadio() {
  WiFi.mode(WIFI_STA);
  WiFi.disconnect();
  esp_wifi_set_ps(WIFI_PS_NONE);
  esp_wifi_set_channel(channel, WIFI_SECOND_CHAN_NONE);
  if (esp_now_init() != ESP_OK) {
    Serial.println("ESP-NOW init failed");
    return;
  }
  esp_now_register_recv_cb(onRecv);
  addPeer(BROADCAST);
  for (int i = 1; i <= R::MAX_LAMPS; i++)
    if (lamps[i].used) addPeer(lamps[i].mac);
}

static int lampByMac(const uint8_t *mac) {
  for (int i = 1; i <= R::MAX_LAMPS; i++)
    if (lamps[i].used && memcmp(lamps[i].mac, mac, 6) == 0) return i;
  return 0;
}

static void sendSet(uint8_t id, uint16_t transitionMs) {
  Lamp &l = lamps[id];
  uint8_t buf[R::MAX_PACKET];
  R::Set s = {uint8_t(l.on), l.color, l.bri, transitionMs};
  size_t n = R::buildSet(buf, s);
  esp_now_send(l.mac, buf, n);
}

static void sendSimple(uint8_t id, uint8_t type) {
  uint8_t buf[8];
  size_t n = R::header(buf, type);
  esp_now_send(lamps[id].mac, buf, n);
}

static void sendWelcome(uint8_t id, uint8_t ch) {
  uint8_t buf[16];
  uint32_t bid = strtoul(bridgeId.c_str(), nullptr, 16);
  size_t n = R::buildWelcome(buf, {id, ch, bid});
  esp_now_send(lamps[id].mac, buf, n);
}

// ------------------------------------------------------------------ MQTT / Home Assistant

static void publishLampState(uint8_t id) {
  if (!mqtt.connected()) return;
  Lamp &l = lamps[id];
  JsonDocument d;
  d["state"] = l.on ? "ON" : "OFF";
  d["brightness"] = l.bri;
  d["color_mode"] = "rgb";
  d["color"]["r"] = l.color.r;
  d["color"]["g"] = l.color.g;
  d["color"]["b"] = l.color.b;
  String s;
  serializeJson(d, s);
  mqtt.publish(topic("lamp/" + String(id) + "/state").c_str(), s.c_str(), true);
  mqtt.publish(topic("lamp/" + String(id) + "/availability").c_str(), l.online ? "online" : "offline", true);
}

static void announceLamp(uint8_t id) {
  if (!mqtt.connected()) return;
  Lamp &l = lamps[id];
  String uid = "lfb_" + bridgeId + "_" + String(id);
  JsonDocument d;
  d["name"] = nullptr; // the device name is the entity name
  d["unique_id"] = uid;
  d["object_id"] = uid;
  d["schema"] = "json";
  d["state_topic"] = topic("lamp/" + String(id) + "/state");
  d["command_topic"] = topic("lamp/" + String(id) + "/set");
  d["brightness"] = true;
  d["supported_color_modes"][0] = "rgb";
  d["availability_mode"] = "all";
  d["availability"][0]["topic"] = topic("availability");
  d["availability"][1]["topic"] = topic("lamp/" + String(id) + "/availability");
  JsonObject dev = d["device"].to<JsonObject>();
  dev["identifiers"][0] = uid;
  String devName = l.name[0] ? String(l.name) : "Lampe " + String(id);
  dev["name"] = devName;
  dev["manufacturer"] = "LumiFlow";
  dev["model"] = String("Lampe radio (") + l.board + ")";
  dev["sw_version"] = l.fw;
  dev["via_device"] = "lfb_" + bridgeId;
  String s;
  serializeJson(d, s);
  mqtt.publish(("homeassistant/light/" + uid + "/config").c_str(), s.c_str(), true);
  mqtt.subscribe(topic("lamp/" + String(id) + "/set").c_str());
  l.announced = true;
  publishLampState(id);
}

static void forgetInHa(uint8_t id) {
  if (!mqtt.connected()) return;
  String uid = "lfb_" + bridgeId + "_" + String(id);
  mqtt.publish(("homeassistant/light/" + uid + "/config").c_str(), "", true);
  mqtt.publish(topic("lamp/" + String(id) + "/state").c_str(), "", true);
}

static void publishStatus() {
  if (!mqtt.connected()) return;
  JsonDocument d;
  d["online"] = true;
  d["fw"] = LF_FW_VERSION;
  d["board"] = LF_BOARD;
  d["ip"] = ETH.localIP().toString();
  d["channel"] = channel;
  d["pairing"] = pairingUntil && millis() < pairingUntil;
  d["streaming"] = streaming;
  d["fps"] = round(fps * 10) / 10;
  d["active"] = activeArea;
  JsonArray arr = d["lamps"].to<JsonArray>();
  for (int i = 1; i <= R::MAX_LAMPS; i++) {
    const Lamp &l = lamps[i];
    if (!l.used) continue;
    JsonObject o = arr.add<JsonObject>();
    o["id"] = i;
    o["name"] = l.name;
    o["mac"] = macStr(l.mac);
    o["leds"] = l.leds;
    o["segments"] = l.segments;
    o["fw"] = l.fw;
    o["board"] = l.board;
    o["online"] = l.online;
    o["streaming"] = l.streaming;
    o["entity"] = "light.lfb_" + bridgeId + "_" + String(i);
  }
  String s;
  serializeJson(d, s);
  mqtt.publish(topic("status").c_str(), s.c_str(), true);
  lastStatus = millis();
  statusDirty = false;
}

// Entertainment areas (protocol.md). Only the active one is kept in memory.
static void loadArea(const char *json, size_t len) {
  JsonDocument d;
  areaCount = 0;
  activeArea = "";
  if (len == 0 || deserializeJson(d, json, len)) return;
  activeArea = d["active"] | "";
  JsonArray list = d["areas"][activeArea]["lamps"];
  for (JsonVariant ov : list) {
    JsonObject o = ov.as<JsonObject>();
    if (areaCount >= R::MAX_LAMPS) break;
    uint8_t id = o["lamp"] | 0;
    if (id < 1 || id > R::MAX_LAMPS) continue;
    AreaLamp &a = area[areaCount];
    a.id = id;
    a.intensity = o["intensity"] | 1.0f;
    a.smooth = o["smooth"] | 0.0f;
    a.nseg = 0;
    for (JsonVariant sv : o["segments"].as<JsonArray>()) {
      JsonArray seg = sv.as<JsonArray>();
      if (a.nseg >= R::MAX_SEGMENTS) break;
      a.from[a.nseg] = seg[0] | 0.0f;
      a.to[a.nseg] = seg[1] | 1.0f;
      a.cur[a.nseg] = {0, 0, 0};
      a.nseg++;
    }
    if (a.nseg) areaCount++;
  }
}

static void endStream() {
  if (!streaming) return;
  streaming = false;
  for (int i = 1; i <= R::MAX_LAMPS; i++) {
    Lamp &l = lamps[i];
    if (!l.used) continue;
    bool was = l.streaming;
    l.streaming = false;
    l.overridden = false;
    if (was) sendSet(i, 600); // back to the Home Assistant state, gently
  }
  statusDirty = true;
}

static void handleCommand(JsonDocument &d) {
  if (d["pair"].is<int>()) {
    int s = d["pair"];
    if (s > 600) s = 600;
    pairingUntil = s > 0 ? millis() + uint32_t(s) * 1000 : 0;
  }
  if (d["identify"].is<int>()) {
    int id = d["identify"];
    if (id >= 1 && id <= R::MAX_LAMPS && lamps[id].used) sendSimple(id, R::T_IDENTIFY);
  }
  if (d["forget"].is<int>()) {
    int id = d["forget"];
    if (id >= 1 && id <= R::MAX_LAMPS && lamps[id].used) {
      sendSimple(id, R::T_FORGET);
      forgetInHa(id);
      esp_now_del_peer(lamps[id].mac);
      lamps[id] = Lamp();
      saveLamps();
    }
  }
  if (d["rename"].is<JsonArray>()) {
    int id = d["rename"][0];
    const char *name = d["rename"][1] | "";
    if (id >= 1 && id <= R::MAX_LAMPS && lamps[id].used) {
      strlcpy(lamps[id].name, name, sizeof lamps[id].name);
      saveLamps();
      announceLamp(id);
    }
  }
  if (d["channel"].is<int>()) {
    int ch = d["channel"];
    if (ch >= 1 && ch <= 13 && ch != channel) {
      // tell every lamp first (on the old channel), then move
      for (int i = 1; i <= R::MAX_LAMPS; i++)
        if (lamps[i].used) sendWelcome(i, ch);
      delay(50);
      channel = ch;
      prefs.putUChar("channel", channel);
      esp_wifi_set_channel(channel, WIFI_SECOND_CHAN_NONE);
    }
  }
  if (d["stop"] | false) endStream();
  statusDirty = true;
}

static void onMqtt(char *t, byte *payload, unsigned int len) {
  String tp = t;
  String base = topic("");
  if (!tp.startsWith(base)) return;
  String rest = tp.substring(base.length());

  if (rest == "entertainment") {
    size_t keep = len < 3800 ? len : 3800;
    prefs.putBytes("ent", payload, keep);
    prefs.putUShort("ent_len", keep);
    loadArea((const char *)payload, len);
    statusDirty = true;
    return;
  }
  JsonDocument d;
  if (deserializeJson(d, payload, len)) return;
  if (rest == "cmd") return handleCommand(d);

  // lamp/<id>/set
  if (rest.startsWith("lamp/") && rest.endsWith("/set")) {
    int id = rest.substring(5, rest.length() - 4).toInt();
    if (id < 1 || id > R::MAX_LAMPS || !lamps[id].used) return;
    Lamp &l = lamps[id];
    if (d["state"].is<const char *>()) l.on = strcmp(d["state"], "ON") == 0;
    if (d["brightness"].is<int>()) l.bri = d["brightness"];
    if (d["color"].is<JsonObject>()) {
      l.color.r = d["color"]["r"] | l.color.r;
      l.color.g = d["color"]["g"] | l.color.g;
      l.color.b = d["color"]["b"] | l.color.b;
    }
    float tr = d["transition"] | 0.4f;
    if (l.streaming) {
      l.overridden = true; // as Hue: touching a lamp takes it out of the sync
      l.streaming = false;
    }
    sendSet(id, uint16_t(constrain(tr, 0.0f, 60.0f) * 1000));
    publishLampState(id);
    statusDirty = true;
  }
}

static void mqttTick() {
  if (!ethUp || mqttHost.isEmpty()) return;
  if (mqtt.connected()) {
    mqtt.loop();
    return;
  }
  if (millis() - lastMqttTry < 5000) return;
  lastMqttTry = millis();
  String cid = "lumiflow-bridge-" + bridgeId;
  String will = topic("availability");
  bool ok = mqttUser.isEmpty()
                ? mqtt.connect(cid.c_str(), nullptr, nullptr, will.c_str(), 0, true, "offline")
                : mqtt.connect(cid.c_str(), mqttUser.c_str(), mqttPass.c_str(), will.c_str(), 0, true, "offline");
  if (!ok) return;
  mqtt.publish(will.c_str(), "online", true);
  mqtt.subscribe(topic("cmd").c_str());
  mqtt.subscribe(topic("entertainment").c_str());
  for (int i = 1; i <= R::MAX_LAMPS; i++)
    if (lamps[i].used) announceLamp(i);
  publishStatus();
}

// ------------------------------------------------------------------ radio packets from lamps

static void handleRadio(const RxPacket &p) {
  uint8_t type = R::packetType(p.data, p.len);
  int id = lampByMac(p.mac);

  if (type == R::T_HELLO) {
    R::Hello h;
    if (!R::parseHello(p.data, p.len, h)) return;
    if (!id) {
      if (!(pairingUntil && millis() < pairingUntil)) return; // strangers only while pairing
      for (int i = 1; i <= R::MAX_LAMPS; i++)
        if (!lamps[i].used) {
          id = i;
          break;
        }
      if (!id) return; // full
      lamps[id] = Lamp();
      lamps[id].used = true;
      memcpy(lamps[id].mac, p.mac, 6);
      snprintf(lamps[id].name, sizeof lamps[id].name, "Lampe %d", id);
    }
    Lamp &l = lamps[id];
    l.leds = h.leds;
    l.segments = h.segments ? h.segments : 1;
    strlcpy(l.fw, h.fw, sizeof l.fw);
    strlcpy(l.board, h.board, sizeof l.board);
    l.online = true;
    l.lastSeen = millis();
    saveLamps();
    addPeer(l.mac);
    sendWelcome(id, channel);
    announceLamp(id);
    statusDirty = true;
    return;
  }
  if (!id) return;
  Lamp &l = lamps[id];
  bool wasOnline = l.online;
  l.online = true;
  l.lastSeen = millis();
  if (type == R::T_STATE) {
    R::State s;
    if (!R::parseState(p.data, p.len, s)) return;
    bool changed = !wasOnline || s.on != l.on || s.bri != l.bri || s.color.r != l.color.r ||
                   s.color.g != l.color.g || s.color.b != l.color.b;
    if (!l.streaming) { // during a sync the lamp reports the stream, not its own state
      l.on = s.on;
      l.color = s.color;
      l.bri = s.bri;
    }
    if (changed) publishLampState(id);
    if (!wasOnline) statusDirty = true;
  }
}

// ------------------------------------------------------------------ screen sync

static void handleRing(const R::Ring &ring) {
  uint32_t now = millis();
  lastRing = now;
  if (ring.type == R::R_STOP) {
    endStream();
    return;
  }
  if (!streaming) {
    streaming = true;
    statusDirty = true;
  }
  if (now - lastSent < MIN_FRAME_GAP_MS) return; // radio frame rate cap
  lastSent = now;
  frames++;

  R::StreamWriter sw;
  sw.begin(seq);
  R::Rgb cols[R::MAX_SEGMENTS];
  for (uint8_t i = 0; i < areaCount; i++) {
    AreaLamp &a = area[i];
    Lamp &l = lamps[a.id];
    if (!l.used || !l.online || l.overridden) continue;
    if (!l.streaming) {
      l.streaming = true;
      statusDirty = true;
    }
    for (uint8_t s = 0; s < a.nseg; s++) {
      R::Rgb target = R::ringAverage(ring.rgb, ring.count, a.from[s], a.to[s]);
      cols[s] = R::shape(target, a.cur[s], a.intensity, a.smooth);
    }
    if (!sw.add(a.id, cols, a.nseg)) {
      esp_now_send(BROADCAST, sw.data(), sw.size());
      sw.begin(seq);
      sw.add(a.id, cols, a.nseg);
    }
  }
  if (!sw.empty()) esp_now_send(BROADCAST, sw.data(), sw.size());
  seq++;
}

// ------------------------------------------------------------------ setup page

static String esc(const String &s) {
  String o;
  for (char c : s) {
    if (c == '<') o += "&lt;";
    else if (c == '>') o += "&gt;";
    else if (c == '"') o += "&quot;";
    else if (c == '&') o += "&amp;";
    else o += c;
  }
  return o;
}

// The setup page changes the MQTT server and the radio: it needs a password. Before one is set,
// the page only opens during the first 10 minutes after power-up (unplug / replug to set it).
static bool authorized() {
  if (adminPass.isEmpty()) {
    if (millis() < SETUP_WINDOW_MS) return true;
    web.send(403, "text/plain; charset=utf-8",
             "Page fermee : aucun mot de passe n'est defini. Debranche puis rebranche le pont, "
             "et configure-le dans les 10 minutes.");
    return false;
  }
  if (!web.authenticate("admin", adminPass.c_str())) {
    web.requestAuthentication(BASIC_AUTH, "Pont LumiFlow");
    return false;
  }
  return true;
}

static void pageRoot() {
  if (!authorized()) return;
  int count = 0, online = 0;
  for (int i = 1; i <= R::MAX_LAMPS; i++)
    if (lamps[i].used) {
      count++;
      online += lamps[i].online;
    }
  String h =
      "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'>"
      "<title>Pont LumiFlow</title><style>body{font-family:system-ui;background:#101218;color:#eee;"
      "max-width:520px;margin:30px auto;padding:0 16px}input{width:100%;padding:10px;margin:4px 0 12px;"
      "border-radius:10px;border:1px solid #333;background:#1b1e27;color:#eee;box-sizing:border-box}"
      "button{padding:12px 20px;border:0;border-radius:12px;background:#6c7bff;color:#fff;font-size:16px}"
      ".card{background:#1a1d26;border-radius:16px;padding:16px;margin:16px 0}</style>"
      "<h1>Pont LumiFlow</h1><div class=card>Identifiant : <b>" + bridgeId + "</b><br>Firmware : " LF_FW_VERSION
      "<br>Adresse : " + ETH.localIP().toString() + "<br>MQTT : " +
      (mqtt.connected() ? "connecté" : "non connecté") + "<br>Lampes : " + String(online) + " en ligne / " +
      String(count) + "<br>Synchro : " + (streaming ? "en cours (" + String(fps, 1) + " img/s)" : "arrêtée") +
      "</div><form method=post action=/save class=card>"
      "<label>Serveur MQTT (IP de focus-server)<input name=host value=\"" + esc(mqttHost) + "\"></label>"
      "<label>Port<input name=port type=number value=" + String(mqttPort) + "></label>"
      "<label>Utilisateur<input name=user value=\"" + esc(mqttUser) + "\"></label>"
      "<label>Mot de passe<input name=pass type=password placeholder='(inchangé)'></label>"
      "<label>Mot de passe de cette page (utilisateur admin, 8 caracteres min)<input name=admin "
      "type=password autocomplete=new-password placeholder='" + String(adminPass.isEmpty() ? "obligatoire" : "(inchangé)") + "'></label>"
      "<label>Canal radio (1-13)<input name=channel type=number min=1 max=13 value=" + String(channel) + "></label>"
      "<button>Enregistrer et redémarrer</button></form>";
  web.send(200, "text/html; charset=utf-8", h);
}

static void pageSave() {
  if (!authorized()) return;
  String admin = web.arg("admin");
  if ((adminPass.isEmpty() || admin.length()) && admin.length() < 8) {
    web.send(400, "text/plain; charset=utf-8", "Choisis un mot de passe de page d'au moins 8 caracteres.");
    return;
  }
  if (admin.length()) prefs.putString("admin_pass", admin);
  prefs.putString("mqtt_host", web.arg("host"));
  prefs.putUShort("mqtt_port", web.arg("port").toInt() ? web.arg("port").toInt() : 1883);
  prefs.putString("mqtt_user", web.arg("user"));
  if (web.arg("pass").length()) prefs.putString("mqtt_pass", web.arg("pass"));
  int ch = web.arg("channel").toInt();
  if (ch >= 1 && ch <= 13) prefs.putUChar("channel", ch);
  web.send(200, "text/html; charset=utf-8",
           "<meta charset=utf-8><meta http-equiv=refresh content='6;url=/'>Enregistré, redémarrage…");
  delay(300);
  ESP.restart();
}

// ------------------------------------------------------------------ main

static void onNet(WiFiEvent_t e) {
  switch (e) {
  case ARDUINO_EVENT_ETH_START:
    ETH.setHostname(("lumiflow-bridge-" + bridgeId).c_str());
    break;
  case ARDUINO_EVENT_ETH_GOT_IP:
    ethUp = true;
    Serial.printf("Ethernet: %s\n", ETH.localIP().toString().c_str());
    break;
  case ARDUINO_EVENT_ETH_DISCONNECTED:
  case ARDUINO_EVENT_ETH_STOP:
    ethUp = false;
    break;
  default:
    break;
  }
}

void setup() {
  Serial.begin(115200);
  rxQueue = xQueueCreate(16, sizeof(RxPacket));
  uint8_t mac[6];
  esp_read_mac(mac, ESP_MAC_WIFI_STA);
  char id[7];
  snprintf(id, sizeof id, "%02x%02x%02x", mac[3], mac[4], mac[5]);
  bridgeId = id;
  loadConfig();

  WiFi.onEvent(onNet);
  ETH.begin(LF_ETH_ADDR, LF_ETH_POWER, LF_ETH_MDC, LF_ETH_MDIO, ETH_PHY_LAN8720, LF_ETH_CLOCK);
  startRadio();

  size_t elen = prefs.getUShort("ent_len", 0);
  if (elen) {
    static char ent[3800];
    prefs.getBytes("ent", ent, elen);
    loadArea(ent, elen);
  }

  udp.begin(R::UDP_PORT);
  mqtt.setBufferSize(8192);
  mqtt.setSocketTimeout(2);
  mqtt.setCallback(onMqtt);
  if (!mqttHost.isEmpty()) mqtt.setServer(mqttHost.c_str(), mqttPort);

  web.on("/", HTTP_GET, pageRoot);
  web.on("/save", HTTP_POST, pageSave);
  web.begin();
  if (MDNS.begin(("lumiflow-bridge-" + bridgeId).c_str())) {
    MDNS.addService("lumiflow-bridge", "udp", R::UDP_PORT);
    MDNS.addService("http", "tcp", 80);
  }
  Serial.printf("Lumiflow bridge %s, id %s, channel %u\n", LF_FW_VERSION, bridgeId.c_str(), channel);
}

void loop() {
  // screen frames first: they are the latency-critical path
  int size;
  while ((size = udp.parsePacket()) > 0) {
    int n = udp.read(ringBuf, sizeof ringBuf);
    R::Ring ring;
    if (n > 0 && R::parseRing(ringBuf, size_t(n), ring)) handleRing(ring);
  }

  RxPacket p;
  while (xQueueReceive(rxQueue, &p, 0) == pdTRUE) handleRadio(p);

  uint32_t now = millis();
  if (streaming && now - lastRing > STREAM_TIMEOUT_MS) endStream();
  if (now - fpsT >= 1000) {
    fps = frames * 1000.0f / (now - fpsT);
    frames = 0;
    fpsT = now;
  }
  if (pairingUntil && now > pairingUntil) {
    pairingUntil = 0;
    statusDirty = true;
  }
  for (int i = 1; i <= R::MAX_LAMPS; i++) {
    Lamp &l = lamps[i];
    if (l.used && l.online && now - l.lastSeen > LAMP_OFFLINE_MS) {
      l.online = false;
      publishLampState(i);
      statusDirty = true;
    }
  }

  mqttTick();
  if (statusDirty || now - lastStatus > (streaming ? 2000 : 15000)) publishStatus();
  web.handleClient();
  delay(streaming ? 0 : 1);
}
