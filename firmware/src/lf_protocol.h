// Wire protocol parser (see protocol.md). Plain C++, no Arduino: it is unit-tested on a PC.
//
// Two kinds of frames arrive on the same byte stream:
//  * color frames, AWA format (same as HyperSerialESP32, so existing software works unchanged):
//      'A' 'w' 'a' hi lo crc  R G B ...  f1 f2 ext
//  * control frames (settings, identification):
//      'L' 'F' 'c' cmd len payload... sum
// A frame with a bad checksum is dropped, never shown.
#pragma once

#include <stddef.h>
#include <stdint.h>

namespace lf {

const uint16_t MAX_LEDS = 1000;
const uint8_t MAX_CONTROL = 128;

const uint8_t CMD_HELLO = 1;      // no payload; the lamp answers with its info line
const uint8_t CMD_SET = 2;        // payload: key, value (u16, little endian)
const uint8_t CMD_RESET = 3;      // no payload; back to default settings
const uint8_t CMD_BOOTLOADER = 4; // no payload; restart into the chip's loader
const uint8_t CMD_SET_STR = 5;    // payload: key, utf-8 bytes (Wi-Fi / MQTT)
const uint8_t CMD_PAIR = 6;       // no payload; look for a bridge in pairing mode (2 minutes)
const uint8_t CMD_UNPAIR = 7;     // no payload; forget the bridge (back to USB / Wi-Fi mode)

const uint8_t KEY_PIN = 1;        // GPIO of the strip's data line
const uint8_t KEY_ORDER = 2;      // color order, index in "GRB RGB BRG RBG GBR BGR"
const uint8_t KEY_MAX_MA = 3;     // power supply budget in mA (0 = no limit)
const uint8_t KEY_IDLE_MS = 4;    // fade to black after this long without a frame (0 = never)
const uint8_t KEY_MQTT_PORT = 5;  // MQTT broker port (u16, default 1883)
const uint8_t KEY_SEGMENTS = 6;   // color zones announced to a bridge (1 for a bulb, 3-15 for a strip)
const uint8_t KEY_MQTT_USER = 13; // MQTT username (UTF-8)
const uint8_t KEY_MQTT_PASS = 14; // MQTT password (UTF-8)

const uint8_t KEY_WIFI_SSID = 10; // Wi-Fi SSID (string)
const uint8_t KEY_WIFI_PASS = 11; // Wi-Fi password (string)
const uint8_t KEY_MQTT_HOST = 12; // MQTT broker IP/host (string)

enum class Event : uint8_t { None, Frame, Control };

class Parser {
public:
  // Feed one received byte. Returns Frame / Control when a complete, valid frame just ended.
  Event feed(uint8_t b) {
    switch (state_) {
    case kIdle:
      restart(b);
      break;
    case kA1:
      if (b == 'w') state_ = kA2; else restart(b);
      break;
    case kA2:
      if (b == 'a') state_ = kHi; else restart(b);
      break;
    case kHi:
      hi_ = b;
      state_ = kLo;
      break;
    case kLo:
      lo_ = b;
      state_ = kCrc;
      break;
    case kCrc: {
      uint32_t n = ((uint32_t(hi_) << 8) | lo_) + 1;
      if (b != uint8_t(hi_ ^ lo_ ^ 0x55) || n > MAX_LEDS) {
        dropped_++;
        restart(b);
        break;
      }
      want_ = n * 3;
      got_ = 0;
      f1_ = f2_ = ext_ = 0;
      pos_ = 0;
      state_ = kData;
      break;
    }
    case kData:
      data_[got_++] = b;
      f1_ = (f1_ + b) % 255;
      f2_ = (f2_ + f1_) % 255;
      ext_ = (ext_ + uint8_t(b ^ pos_)) % 255;
      pos_++; // 8 bits: wraps every 256 bytes, like the sender
      if (got_ == want_) state_ = kF1;
      break;
    case kF1:
      ok_ = (b == f1_);
      state_ = kF2;
      break;
    case kF2:
      ok_ = ok_ && (b == f2_);
      state_ = kExt;
      break;
    case kExt:
      state_ = kIdle;
      if (ok_ && b == (ext_ == 0x41 ? 0xaa : ext_)) {
        leds_ = uint16_t(want_ / 3);
        return Event::Frame;
      }
      dropped_++;
      break;
    case kL1:
      if (b == 'F') state_ = kL2; else restart(b);
      break;
    case kL2:
      if (b == 'c') state_ = kCmd; else restart(b);
      break;
    case kCmd:
      cmd_ = b;
      state_ = kLen;
      break;
    case kLen:
      if (b > MAX_CONTROL) {
        dropped_++;
        restart(b);
        break;
      }
      clen_ = b;
      cgot_ = 0;
      sum_ = uint8_t(0x55 ^ cmd_ ^ clen_);
      state_ = clen_ ? kPayload : kSum;
      break;
    case kPayload:
      ctrl_[cgot_++] = b;
      sum_ ^= b;
      if (cgot_ == clen_) state_ = kSum;
      break;
    case kSum:
      state_ = kIdle;
      if (b == sum_) return Event::Control;
      dropped_++;
      break;
    }
    return Event::None;
  }

  // Valid after Event::Frame, until the next call to feed().
  const uint8_t *rgb() const { return data_; }
  uint16_t leds() const { return leds_; }

  // Valid after Event::Control, until the next call to feed().
  uint8_t cmd() const { return cmd_; }
  const uint8_t *payload() const { return ctrl_; }
  uint8_t payloadLen() const { return clen_; }

  // Frames refused so far (bad header or checksum).
  uint32_t dropped() const { return dropped_; }

private:
  // (prefixed: Arduino already defines A1, A2... as pin names)
  enum State : uint8_t {
    kIdle, kA1, kA2, kHi, kLo, kCrc, kData, kF1, kF2, kExt, kL1, kL2, kCmd, kLen, kPayload, kSum
  };

  // Not inside a frame: does this byte start one?
  void restart(uint8_t b) { state_ = b == 'A' ? kA1 : b == 'L' ? kL1 : kIdle; }

  State state_ = kIdle;
  uint8_t hi_ = 0, lo_ = 0, pos_ = 0;
  uint16_t f1_ = 0, f2_ = 0, ext_ = 0;
  bool ok_ = false;
  uint32_t want_ = 0, got_ = 0;
  uint16_t leds_ = 0;
  uint8_t cmd_ = 0, clen_ = 0, cgot_ = 0, sum_ = 0;
  uint32_t dropped_ = 0;
  uint8_t ctrl_[MAX_CONTROL] = {};
  uint8_t data_[MAX_LEDS * 3] = {};
};

} // namespace lf
