// Lumiflow lamp firmware: an addressable LED strip driven over USB.
//
// * shows the color frames it receives (AWA format, see protocol.md);
// * dims the picture when it would need more current than the power supply can give;
// * fades to black when frames stop coming (PC asleep, app closed, cable unplugged);
// * keeps its settings in flash; they are changed with control frames, never by recompiling;
// * blinks the board's own LED while it runs, so that one can see it has power without a PC.
#include <Arduino.h>
#include <Adafruit_NeoPixel.h>
#include <Preferences.h>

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
// The board's own LED (-1: none). It shows that the board runs: three quick blinks at power-up,
// then a short flash every two seconds.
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
  uint16_t leds;   // learned from the frames, kept to blank the right length at power-up
  uint8_t pin;     // data GPIO
  uint8_t order;   // index in ORDERS
  uint16_t maxMa;  // power budget; the default is safe for a small 5 V supply
  uint16_t idleMs; // fade to black after this long without a frame
};
static const Config DEFAULTS = {60, LF_DEFAULT_PIN, 0, 2000, 5000};

static Config cfg = DEFAULTS;
static Preferences prefs;
static Adafruit_NeoPixel *strip = nullptr;
static lf::Parser parser;
static uint8_t shown[lf::MAX_LEDS * 3]; // what the LEDs display now (R, G, B)
static bool lit = false;
static uint32_t lastFrame = 0, lastFade = 0;
static bool ledsDirty = false;
static uint32_t ledsDirtySince = 0;
static bool statusLed = false;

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
  if (cfg.leds < 1 || cfg.leds > lf::MAX_LEDS) cfg.leds = DEFAULTS.leds;
  if (!pinUsable(cfg.pin)) cfg.pin = DEFAULTS.pin;
  if (cfg.order >= ORDER_COUNT) cfg.order = DEFAULTS.order;
}

static void sendInfo() {
  Serial.printf("LF {\"role\":\"lamp\",\"fw\":\"%s\",\"proto\":%d,\"board\":\"%s\",\"leds\":%u,"
                "\"pin\":%u,\"order\":\"%s\",\"max_ma\":%u,\"idle_ms\":%u,\"dropped\":%lu}\n",
                LF_FW_VERSION, LF_PROTO_VERSION, LF_BOARD, (unsigned)cfg.leds, (unsigned)cfg.pin,
                ORDERS[cfg.order].name, (unsigned)cfg.maxMa, (unsigned)cfg.idleMs,
                (unsigned long)parser.dropped());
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

static void showFrame() {
  uint16_t n = parser.leds();
  if (n != strip->numPixels()) {
    // A shorter frame must not leave the end of the strip lit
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
      break;
    case lf::KEY_IDLE_MS:
      cfg.idleMs = value;
      prefs.putUShort("idle_ms", cfg.idleMs);
      break;
    default:
      return sendError("unknown setting");
    }
    sendInfo();
    if (restart) restartSoon(); // the strip driver is set up once, at start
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
    usb_persist_restart(RESTART_BOOTLOADER); // comes back as the chip's own USB loader
#else
    sendError("not supported on this board");
#endif
    break;
  default:
    sendError("unknown command");
  }
}

// No frame for a while: the PC sleeps, the app was closed or the cable was pulled. Fade out.
static void idleTick() {
  if (!lit || cfg.idleMs == 0) return;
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
  Serial.begin(2000000); // the speed is ignored on native USB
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
  idleTick();
  statusTick();
  // Remember the strip length once it has been stable for a while (spares the flash)
  if (ledsDirty && millis() - ledsDirtySince > 3000) {
    prefs.putUShort("leds", cfg.leds);
    ledsDirty = false;
  }
  if (!busy) delay(1);
}
