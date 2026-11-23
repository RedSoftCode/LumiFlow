// Bridge protocol (see protocol.md, "Bridge protocol"). Plain C++, no Arduino: unit-tested on a PC.
//
//  * the screen ring Lumiflow sends to the bridge over UDP ('L' 'F' 'B' ...)
//  * the ESP-NOW packets between the bridge and its lamps ('L' 'F' version type ...)
//  * the maths shared by both: ring -> segment colors, segments -> LEDs
#pragma once

#include <stddef.h>
#include <stdint.h>
#include <string.h>

namespace lf {
namespace radio {

const uint8_t VERSION = 1;
const uint16_t UDP_PORT = 4210;
const uint16_t MAX_RING = 256;
const size_t MAX_PACKET = 250; // ESP-NOW v1 payload limit
const uint8_t MAX_SEGMENTS = 32;
const uint8_t MAX_LAMPS = 32;

// ESP-NOW packet types
const uint8_t T_HELLO = 0x01;
const uint8_t T_WELCOME = 0x02;
const uint8_t T_STATE = 0x03;
const uint8_t T_STREAM = 0x10;
const uint8_t T_SET = 0x20;
const uint8_t T_IDENTIFY = 0x21;
const uint8_t T_FORGET = 0x22;

// UDP ring frame types
const uint8_t R_RING = 1;
const uint8_t R_STOP = 2;

struct Rgb {
  uint8_t r, g, b;
};

// ------------------------------------------------------------------ UDP ring (Lumiflow -> bridge)

struct Ring {
  uint8_t type = 0;
  uint8_t seq = 0;
  uint16_t sides[4] = {0, 0, 0, 0};
  uint16_t count = 0;
  const uint8_t *rgb = nullptr; // points into the received buffer
};

inline uint16_t rd16(const uint8_t *p) { return uint16_t(p[0] | (p[1] << 8)); }
inline void wr16(uint8_t *p, uint16_t v) {
  p[0] = uint8_t(v);
  p[1] = uint8_t(v >> 8);
}

// Reads a UDP datagram. False if it is not a valid ring / stop frame.
inline bool parseRing(const uint8_t *buf, size_t len, Ring &out) {
  if (len < 6 || buf[0] != 'L' || buf[1] != 'F' || buf[2] != 'B' || buf[3] != VERSION) return false;
  out.type = buf[4];
  out.seq = buf[5];
  if (out.type == R_STOP) {
    out.count = 0;
    return true;
  }
  if (out.type != R_RING || len < 14) return false;
  uint32_t n = 0;
  for (int i = 0; i < 4; i++) {
    out.sides[i] = rd16(buf + 6 + i * 2);
    n += out.sides[i];
  }
  if (n == 0 || n > MAX_RING || len < 14 + n * 3) return false;
  out.count = uint16_t(n);
  out.rgb = buf + 14;
  return true;
}

// Builds a ring frame (used by tests; Lumiflow has its own encoder in Rust).
inline size_t buildRing(uint8_t *out, uint8_t seq, const uint16_t sides[4], const uint8_t *rgb) {
  out[0] = 'L';
  out[1] = 'F';
  out[2] = 'B';
  out[3] = VERSION;
  out[4] = R_RING;
  out[5] = seq;
  size_t n = 0;
  for (int i = 0; i < 4; i++) {
    wr16(out + 6 + i * 2, sides[i]);
    n += sides[i];
  }
  memcpy(out + 14, rgb, n * 3);
  return 14 + n * 3;
}

// ------------------------------------------------------------------ ring -> segment

// Average color of the part of the ring from `from` to `to` (fractions 0-1, clockwise from the
// bottom-left corner; `to` < `from` wraps past the end). Always reads at least one color.
inline Rgb ringAverage(const uint8_t *rgb, uint16_t n, float from, float to) {
  Rgb out = {0, 0, 0};
  if (n == 0) return out;
  auto wrap = [](float f) {
    while (f < 0) f += 1;
    while (f >= 1) f -= 1;
    return f;
  };
  from = wrap(from);
  float span = to - from;
  while (span <= 0) span += 1;
  if (span > 1) span = 1;
  uint32_t first = uint32_t(from * n);
  uint32_t count = uint32_t(span * n + 0.5f);
  if (count == 0) count = 1;
  if (count > n) count = n;
  uint32_t sr = 0, sg = 0, sb = 0;
  for (uint32_t i = 0; i < count; i++) {
    const uint8_t *p = rgb + ((first + i) % n) * 3;
    sr += p[0];
    sg += p[1];
    sb += p[2];
  }
  out.r = uint8_t(sr / count);
  out.g = uint8_t(sg / count);
  out.b = uint8_t(sb / count);
  return out;
}

// Per-lamp filter: intensity (0-1) and smoothing (0 = none, 1 = very soft). `cur` keeps the state.
inline Rgb shape(Rgb target, Rgb &cur, float intensity, float smooth) {
  if (intensity < 0) intensity = 0;
  if (intensity > 1) intensity = 1;
  if (smooth < 0) smooth = 0;
  if (smooth > 0.95f) smooth = 0.95f;
  float k = 1.0f - smooth;
  auto step = [&](uint8_t c, uint8_t t) {
    float v = c + (t * intensity - c) * k;
    if (v < 0) v = 0;
    if (v > 255) v = 255;
    return uint8_t(v + 0.5f);
  };
  cur.r = step(cur.r, target.r);
  cur.g = step(cur.g, target.g);
  cur.b = step(cur.b, target.b);
  return cur;
}

// ------------------------------------------------------------------ segments -> LEDs (lamp side)

// Spreads `nseg` colors over `leds` LEDs, with linear blends in between.
inline void interpolate(const uint8_t *seg, uint8_t nseg, uint8_t *out, uint16_t leds) {
  if (nseg == 0 || leds == 0) return;
  if (nseg == 1 || leds == 1) {
    for (uint16_t i = 0; i < leds; i++) memcpy(out + i * 3, seg, 3);
    return;
  }
  for (uint16_t i = 0; i < leds; i++) {
    // position of LED i in segment space: centers of the first and last segments map to the ends
    float x = float(i) * float(nseg - 1) / float(leds - 1);
    uint8_t a = uint8_t(x);
    if (a >= nseg - 1) a = nseg - 2;
    float f = x - a;
    for (int c = 0; c < 3; c++) {
      float v = seg[a * 3 + c] * (1 - f) + seg[(a + 1) * 3 + c] * f;
      out[i * 3 + c] = uint8_t(v + 0.5f);
    }
  }
}

// ------------------------------------------------------------------ ESP-NOW packets

inline size_t header(uint8_t *out, uint8_t type) {
  out[0] = 'L';
  out[1] = 'F';
  out[2] = VERSION;
  out[3] = type;
  return 4;
}

// Type of a received packet, 0 if it is not ours.
inline uint8_t packetType(const uint8_t *buf, size_t len) {
  if (len < 4 || buf[0] != 'L' || buf[1] != 'F' || buf[2] != VERSION) return 0;
  return buf[3];
}

struct Hello {
  uint16_t leds;
  uint8_t segments;
  char fw[9];
  char board[9];
};

inline size_t buildHello(uint8_t *out, const Hello &h) {
  size_t n = header(out, T_HELLO);
  wr16(out + n, h.leds);
  out[n + 2] = h.segments;
  memset(out + n + 3, 0, 16);
  memcpy(out + n + 3, h.fw, strnlen(h.fw, 8));
  memcpy(out + n + 11, h.board, strnlen(h.board, 8));
  return n + 19;
}

inline bool parseHello(const uint8_t *buf, size_t len, Hello &h) {
  if (packetType(buf, len) != T_HELLO || len < 23) return false;
  h.leds = rd16(buf + 4);
  h.segments = buf[6];
  memcpy(h.fw, buf + 7, 8);
  h.fw[8] = 0;
  memcpy(h.board, buf + 15, 8);
  h.board[8] = 0;
  return true;
}

struct Welcome {
  uint8_t lampId;
  uint8_t channel;
  uint32_t bridgeId;
};

inline size_t buildWelcome(uint8_t *out, const Welcome &w) {
  size_t n = header(out, T_WELCOME);
  out[n] = w.lampId;
  out[n + 1] = w.channel;
  for (int i = 0; i < 4; i++) out[n + 2 + i] = uint8_t(w.bridgeId >> (8 * i));
  return n + 6;
}

inline bool parseWelcome(const uint8_t *buf, size_t len, Welcome &w) {
  if (packetType(buf, len) != T_WELCOME || len < 10) return false;
  w.lampId = buf[4];
  w.channel = buf[5];
  w.bridgeId = uint32_t(buf[6]) | uint32_t(buf[7]) << 8 | uint32_t(buf[8]) << 16 | uint32_t(buf[9]) << 24;
  return w.lampId != 0 && w.channel >= 1 && w.channel <= 13;
}

struct State {
  uint8_t on;
  Rgb color;
  uint8_t bri;
  int8_t rssi;
  uint8_t streaming;
};

inline size_t buildState(uint8_t *out, const State &s) {
  size_t n = header(out, T_STATE);
  out[n] = s.on;
  out[n + 1] = s.color.r;
  out[n + 2] = s.color.g;
  out[n + 3] = s.color.b;
  out[n + 4] = s.bri;
  out[n + 5] = uint8_t(s.rssi);
  out[n + 6] = s.streaming;
  return n + 7;
}

inline bool parseState(const uint8_t *buf, size_t len, State &s) {
  if (packetType(buf, len) != T_STATE || len < 11) return false;
  s.on = buf[4];
  s.color = {buf[5], buf[6], buf[7]};
  s.bri = buf[8];
  s.rssi = int8_t(buf[9]);
  s.streaming = buf[10];
  return true;
}

struct Set {
  uint8_t on;
  Rgb color;
  uint8_t bri;
  uint16_t transitionMs;
};

inline size_t buildSet(uint8_t *out, const Set &s) {
  size_t n = header(out, T_SET);
  out[n] = s.on;
  out[n + 1] = s.color.r;
  out[n + 2] = s.color.g;
  out[n + 3] = s.color.b;
  out[n + 4] = s.bri;
  wr16(out + n + 5, s.transitionMs);
  return n + 7;
}

inline bool parseSet(const uint8_t *buf, size_t len, Set &s) {
  if (packetType(buf, len) != T_SET || len < 11) return false;
  s.on = buf[4];
  s.color = {buf[5], buf[6], buf[7]};
  s.bri = buf[8];
  s.transitionMs = rd16(buf + 9);
  return true;
}

// STREAM: built incrementally. begin(), then add() each lamp; when add() returns false the packet
// is full: send it, begin() again and add the same lamp.
class StreamWriter {
public:
  void begin(uint8_t seq) {
    len_ = header(buf_, T_STREAM);
    buf_[len_++] = seq;
    countAt_ = len_;
    buf_[len_++] = 0;
  }
  bool add(uint8_t lampId, const Rgb *colors, uint8_t n) {
    if (n > MAX_SEGMENTS) n = MAX_SEGMENTS;
    size_t need = 2 + size_t(n) * 3;
    if (len_ + need > MAX_PACKET) return false;
    buf_[len_++] = lampId;
    buf_[len_++] = n;
    for (uint8_t i = 0; i < n; i++) {
      buf_[len_++] = colors[i].r;
      buf_[len_++] = colors[i].g;
      buf_[len_++] = colors[i].b;
    }
    buf_[countAt_]++;
    return true;
  }
  bool empty() const { return buf_[countAt_] == 0; }
  const uint8_t *data() const { return buf_; }
  size_t size() const { return len_; }

private:
  uint8_t buf_[MAX_PACKET];
  size_t len_ = 0, countAt_ = 0;
};

// Lamp side: finds this lamp's colors in a STREAM packet. Returns the number of colors (0 if the
// packet has nothing for this lamp) and points `colors` at them.
inline uint8_t findInStream(const uint8_t *buf, size_t len, uint8_t lampId, const uint8_t *&colors,
                            uint8_t *seq = nullptr) {
  if (packetType(buf, len) != T_STREAM || len < 6) return 0;
  if (seq) *seq = buf[4];
  uint8_t count = buf[5];
  size_t p = 6;
  for (uint8_t i = 0; i < count; i++) {
    if (p + 2 > len) return 0;
    uint8_t id = buf[p], n = buf[p + 1];
    if (p + 2 + size_t(n) * 3 > len) return 0;
    if (id == lampId) {
      colors = buf + p + 2;
      return n;
    }
    p += 2 + size_t(n) * 3;
  }
  return 0;
}

} // namespace radio
} // namespace lf
