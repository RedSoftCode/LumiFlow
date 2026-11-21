// Lumiflow lamp firmware v0.3.0: USB Ambilight (AWA) + Home Assistant MQTT
#include <Arduino.h>
#include <Adafruit_NeoPixel.h>
#include <Preferences.h>
#include <WiFi.h>
#include <PubSubClient.h>
#include <ArduinoJson.h>

#include "lf_power.h"
#include "lf_protocol.h"
#include "version.h"

#if CONFIG_TINYUSB_ENABLED
#include "esp32-hal-tinyusb.h" // usb_persist_restart()
#endif

#ifndef LF_BOARD
#define LF_BOARD "unknown"
#endif
#ifndef LF_DEFAULT_PIN
#define LF_DEFAULT_PIN 16
#endif
#ifndef LF_STATUS_LED
#define LF_STATUS_LED -1
#endif

struct Order {
  const char *name;
  neoPixelType type;
};
static const Order ORDERS[] = {
  {"GRB", NEO_GRB}, {"RGB", NEO_RGB}, {"BRG", NEO_BRG},
  {"RBG", NEO_RBG}, {"GBR", NEO_GBR}, {"BGR", NEO_BGR},
};
static const uint8_t ORDER_COUNT = sizeof(ORDERS) / sizeof(ORDERS[0]);

struct Config {
  uint16_t leds;
  uint8_t pin;
  uint8_t order;
  uint16_t maxMa;
  uint16_t idleMs;
  uint16_t mqttPort;
};
static const Config DEFAULTS = {60, LF_DEFAULT_PIN, 0, 2000, 5000, 1883};

static Config cfg = DEFAULTS;
static String wifiSsid, wifiPass, mqttHost;

static Preferences prefs;
static Adafruit_NeoPixel *strip = nullptr;
static lf::Parser parser;
static WiFiClient espClient;
static PubSubClient mqtt(espClient);

static uint8_t shown[lf::MAX_LEDS * 3];
static bool lit = false;
static uint32_t lastFrame = 0, lastFade = 0, lastMqttTry = 0;
static bool ledsDirty = false;
static uint32_t ledsDirtySince = 0;
static bool statusLed = false;

// État Home Assistant / Focus Home (utilisé quand l'Ambilight USB est inactif)
static bool haState = false;
static uint8_t haBrightness = 180;
static uint8_t haR = 255, haG = 180, haB = 80;

static const char *TOPIC_CONFIG = "homeassistant/light/lumiflow_s2mini/config";
static const char *TOPIC_STATE  = "focushome/lumiflow_s2mini/state";
static const char *TOPIC_SET    = "focushome/lumiflow_s2mini/set";

static bool isUsbActive() {
  if (lastFrame == 0) return false;
  uint32_t timeout = cfg.idleMs ? cfg.idleMs : 3000;
  return (millis() - lastFrame) < timeout;
}

static void statusTick() {
  if (!statusLed) return;
  digitalWrite(LF_STATUS_LED, millis() % 2000 < 60 ? HIGH : LOW);
}

static bool pinUsable(uint16_t pin) {
  #if CONFIG_IDF_TARGET_ESP32S2
  return (pin >= 1 && pin <= 18) || pin == 21 || (pin >= 33 && pin <= 40);
  #else
  return pin <= 48;
  #endif
}

static void loadConfig() {
  prefs.begin("lumiflow", false);
  cfg.leds = prefs.getUShort("leds", DEFAULTS.leds);
  cfg.pin = prefs.getUChar("pin", DEFAULTS.pin);
  cfg.order = prefs.getUChar("order", DEFAULTS.order);
  cfg.maxMa = prefs.getUShort("max_ma", DEFAULTS.maxMa);
  cfg.idleMs = prefs.getUShort("idle_ms", DEFAULTS.idleMs);
  cfg.mqttPort = prefs.getUShort("mqtt_port", DEFAULTS.mqttPort);
  wifiSsid = prefs.getString("wifi_ssid", "");
  wifiPass = prefs.getString("wifi_pass", "");
  mqttHost = prefs.getString("mqtt_host", "");
  if (cfg.leds < 1 || cfg.leds > lf::MAX_LEDS) cfg.leds = DEFAULTS.leds;
  if (!pinUsable(cfg.pin)) cfg.pin = DEFAULTS.pin;
  if (cfg.order >= ORDER_COUNT) cfg.order = DEFAULTS.order;
  if (cfg.mqttPort == 0) cfg.mqttPort = DEFAULTS.mqttPort;
}

static void sendInfo() {
  String ip = WiFi.status() == WL_CONNECTED ? WiFi.localIP().toString() : "";
  Serial.printf(
    "LF {\"role\":\"lamp\",\"fw\":\"%s\",\"proto\":%d,\"board\":\"%s\",\"leds\":%u,"
    "\"pin\":%u,\"order\":\"%s\",\"max_ma\":%u,\"idle_ms\":%u,\"dropped\":%lu,"
    "\"wifi\":%s,\"mqtt\":%s,\"ip\":\"%s\"}\n",
    LF_FW_VERSION, LF_PROTO_VERSION, LF_BOARD, (unsigned)cfg.leds, (unsigned)cfg.pin,
                ORDERS[cfg.order].name, (unsigned)cfg.maxMa, (unsigned)cfg.idleMs,
                (unsigned long)parser.dropped(), WiFi.status() == WL_CONNECTED ? "true" : "false",
                mqtt.connected() ? "true" : "false", ip.c_str());
}

static void sendError(const char *what) { Serial.printf("LF {\"error\":\"%s\"}\n", what); }

static void restartSoon() {
  Serial.flush();
  delay(200);
  ESP.restart();
}

static void push(uint16_t n) {
  for (uint16_t i = 0; i < n; i++) {
    const uint8_t *p = shown + i * 3;
    strip->setPixelColor(i, p[0], p[1], p[2]);
  }
  strip->show();
}

static void applyHaLight() {
  uint16_t n = strip->numPixels();
  if (!haState) {
    memset(shown, 0, size_t(n) * 3);
    push(n);
    lit = false;
    return;
  }
  uint8_t r = uint16_t(haR) * haBrightness / 255;
  uint8_t g = uint16_t(haG) * haBrightness / 255;
  uint8_t b = uint16_t(haB) * haBrightness / 255;
  for (uint16_t i = 0; i < n; i++) {
    shown[i * 3] = r;
    shown[i * 3 + 1] = g;
    shown[i * 3 + 2] = b;
  }
  lf::limitCurrent(shown, n, cfg.maxMa);
  push(n);
  lit = true;
}

static void publishHaState() {
  if (!mqtt.connected()) return;
  JsonDocument doc;
  doc["state"] = haState ? "ON" : "OFF";
  doc["brightness"] = haBrightness;
  doc["color_mode"] = "rgb";
  JsonObject color = doc["color"].to<JsonObject>();
  color["r"] = haR;
  color["g"] = haG;
  color["b"] = haB;

  char buf[256];
  serializeJson(doc, buf);
  mqtt.publish(TOPIC_STATE, buf, true);
}

static void publishHaDiscovery() {
  JsonDocument doc;
  doc["name"] = "Bande LED Bureau";
  doc["unique_id"] = "lumiflow_s2mini";
  doc["schema"] = "json";
  doc["state_topic"] = TOPIC_STATE;
  doc["command_topic"] = TOPIC_SET;
  doc["brightness"] = true;
  JsonArray modes = doc["supported_color_modes"].to<JsonArray>();
  modes.add("rgb");

  JsonObject dev = doc["device"].to<JsonObject>();
  dev["identifiers"][0] = "lumiflow_s2mini";
  dev["name"] = "LumiFlow S2 Mini";
  dev["manufacturer"] = "LumiFlow";
  dev["model"] = LF_BOARD;
  dev["sw_version"] = LF_FW_VERSION;

  char buf[512];
  serializeJson(doc, buf);
  mqtt.publish(TOPIC_CONFIG, buf, true);
}

static void mqttCallback(char *topic, byte *payload, unsigned int length) {
  JsonDocument doc;
  if (deserializeJson(doc, payload, length)) return;

  if (doc["state"].is<const char *>()) {
    haState = (strcmp(doc["state"], "ON") == 0);
  }
  if (doc["brightness"].is<int>()) {
    haBrightness = doc["brightness"];
  }
  if (doc["color"].is<JsonObject>()) {
    haR = doc["color"]["r"] | haR;
    haG = doc["color"]["g"] | haG;
    haB = doc["color"]["b"] | haB;
  }

  if (!isUsbActive()) applyHaLight();
  publishHaState();
}

static void startNetwork() {
  if (wifiSsid.isEmpty()) return;
  WiFi.mode(WIFI_STA);
  WiFi.begin(wifiSsid.c_str(), wifiPass.c_str());
  if (!mqttHost.isEmpty()) {
    mqtt.setServer(mqttHost.c_str(), cfg.mqttPort);
    mqtt.setBufferSize(1024);
    mqtt.setSocketTimeout(1);
    mqtt.setCallback(mqttCallback);
  }
}

static void networkTick() {
  if (wifiSsid.isEmpty() || mqttHost.isEmpty()) return;
  if (WiFi.status() != WL_CONNECTED) return;

  if (!mqtt.connected()) {
    // Ne tente jamais de reconnexion bloquante pendant que l'Ambilight USB tourne
    if (!isUsbActive() && millis() - lastMqttTry > 5000) {
      lastMqttTry = millis();
      if (mqtt.connect("LumiFlow-S2-Mini")) {
        mqtt.subscribe(TOPIC_SET);
        publishHaDiscovery();
        publishHaState();
      }
    }
  } else {
    mqtt.loop();
  }
}

static void showFrame() {
  uint16_t n = parser.leds();
  if (n != strip->numPixels()) {
    strip->clear();
    strip->show();
    strip->updateLength(n);
    cfg.leds = n;
    ledsDirty = true;
    ledsDirtySince = millis();
  }
  memcpy(shown, parser.rgb(), size_t(n) * 3);
  lf::limitCurrent(shown, n, cfg.maxMa);
  push(n);
  lastFrame = millis();
  lit = true;
}

static void handleControl() {
  const uint8_t *p = parser.payload();
  switch (parser.cmd()) {
    case lf::CMD_HELLO:
      sendInfo();
      break;
    case lf::CMD_SET: {
      if (parser.payloadLen() != 3) return sendError("bad length");
      uint16_t value = uint16_t(p[1]) | (uint16_t(p[2]) << 8);
      bool restart = false;
      switch (p[0]) {
        case lf::KEY_PIN:
          if (!pinUsable(value)) return sendError("pin not usable on this board");
          restart = value != cfg.pin;
        cfg.pin = uint8_t(value);
        prefs.putUChar("pin", cfg.pin);
        break;
        case lf::KEY_ORDER:
          if (value >= ORDER_COUNT) return sendError("unknown color order");
          restart = value != cfg.order;
        cfg.order = uint8_t(value);
        prefs.putUChar("order", cfg.order);
        break;
        case lf::KEY_MAX_MA:
          cfg.maxMa = value;
          prefs.putUShort("max_ma", cfg.maxMa);
          if (!isUsbActive() && haState) applyHaLight();
          break;
        case lf::KEY_IDLE_MS:
          cfg.idleMs = value;
          prefs.putUShort("idle_ms", cfg.idleMs);
          break;
        case lf::KEY_MQTT_PORT:
          cfg.mqttPort = value ? value : 1883;
          prefs.putUShort("mqtt_port", cfg.mqttPort);
          restart = true;
          break;
        default:
          return sendError("unknown setting");
      }
      sendInfo();
      if (restart) restartSoon();
      break;
    }
        case lf::CMD_SET_STR: {
          if (parser.payloadLen() < 1) return sendError("bad length");
          String val;
          for (uint8_t i = 1; i < parser.payloadLen(); i++) val += char(p[i]);
          switch (p[0]) {
            case lf::KEY_WIFI_SSID:
              wifiSsid = val;
              prefs.putString("wifi_ssid", wifiSsid);
              break;
            case lf::KEY_WIFI_PASS:
              wifiPass = val;
              prefs.putString("wifi_pass", wifiPass);
              break;
            case lf::KEY_MQTT_HOST:
              mqttHost = val;
              prefs.putString("mqtt_host", mqttHost);
              break;
            default:
              return sendError("unknown string setting");
          }
          sendInfo();
          restartSoon();
          break;
        }
            case lf::CMD_RESET:
              prefs.clear();
              cfg = DEFAULTS;
              sendInfo();
              restartSoon();
              break;
            case lf::CMD_BOOTLOADER:
              #if CONFIG_TINYUSB_ENABLED
              sendInfo();
              strip->clear();
              strip->show();
              Serial.flush();
              delay(200);
              usb_persist_restart(RESTART_BOOTLOADER);
              #else
              sendError("not supported on this board");
              #endif
              break;
            default:
              sendError("unknown command");
  }
}

static void idleTick() {
  if (!lit || cfg.idleMs == 0 || haState) return;
  uint32_t now = millis();
  if (now - lastFrame < cfg.idleMs || now - lastFade < 20) return;
  lastFade = now;
  uint16_t n = strip->numPixels();
  bool any = false;
  for (size_t i = 0; i < size_t(n) * 3; i++) {
    shown[i] = uint8_t(shown[i] * 7 / 8);
    any = any || shown[i];
  }
  push(n);
  lit = any;
}

void setup() {
  Serial.setRxBufferSize(4096);
  Serial.begin(2000000);
  loadConfig();
  strip = new Adafruit_NeoPixel(cfg.leds, cfg.pin, ORDERS[cfg.order].type + NEO_KHZ800);
  strip->begin();
  strip->clear();
  strip->show();
  statusLed = LF_STATUS_LED >= 0 && LF_STATUS_LED != cfg.pin;
  if (statusLed) {
    pinMode(LF_STATUS_LED, OUTPUT);
    for (int i = 0; i < 3; i++) {
      digitalWrite(LF_STATUS_LED, HIGH);
      delay(120);
      digitalWrite(LF_STATUS_LED, LOW);
      delay(120);
    }
  }
  startNetwork();
}

void loop() {
  bool busy = false;
  while (Serial.available() > 0) {
    int b = Serial.read();
    if (b < 0) break;
    busy = true;
    switch (parser.feed(uint8_t(b))) {
      case lf::Event::Frame:
        showFrame();
        break;
      case lf::Event::Control:
        handleControl();
        break;
      default:
        break;
    }
  }

  static bool wasUsbActive = false;
  bool usbNow = isUsbActive();
  if (wasUsbActive && !usbNow && haState) {
    applyHaLight(); // Restaure l'état Focus Home quand l'Ambilight s'arrête
  }
  wasUsbActive = usbNow;

  idleTick();
  networkTick();
  statusTick();

  if (ledsDirty && millis() - ledsDirtySince > 3000) {
    prefs.putUShort("leds", cfg.leds);
    ledsDirty = false;
  }
  if (!busy) delay(1);
}
