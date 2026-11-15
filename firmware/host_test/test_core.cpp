// Tests of the parts that do not need a board. Run on any PC:
//   g++ -std=c++17 -Wall -Wextra -Isrc host_test/test_core.cpp -o /tmp/lf_test && /tmp/lf_test
#include <cstdio>
#include <cstdlib>
#include <vector>

#include "lf_power.h"
#include "lf_protocol.h"

static int checks = 0;
#define CHECK(cond) \
  do { \
    checks++; \
    if (!(cond)) { \
      std::printf("FAILED line %d: %s\n", __LINE__, #cond); \
      std::exit(1); \
    } \
  } while (0)

using Bytes = std::vector<uint8_t>;

// The same test picture as the one used to get the reference checksums from the desktop app.
static Bytes picture(size_t leds) {
  Bytes c;
  for (size_t i = 0; i < leds; i++) {
    c.push_back(uint8_t(i * 7));
    c.push_back(uint8_t(i * 13 + 5));
    c.push_back(uint8_t(i * 29 + 11));
  }
  return c;
}

// Sender side, as in the desktop app (core/src/drivers/serial.rs).
static Bytes awa(const Bytes &rgb) {
  size_t count = rgb.size() / 3 - 1;
  uint8_t hi = uint8_t(count >> 8), lo = uint8_t(count);
  Bytes out = {'A', 'w', 'a', hi, lo, uint8_t(hi ^ lo ^ 0x55)};
  unsigned f1 = 0, f2 = 0, ext = 0;
  uint8_t pos = 0;
  for (uint8_t b : rgb) {
    out.push_back(b);
    f1 = (f1 + b) % 255;
    f2 = (f2 + f1) % 255;
    ext = (ext + uint8_t(b ^ pos)) % 255;
    pos++;
  }
  out.push_back(uint8_t(f1));
  out.push_back(uint8_t(f2));
  out.push_back(ext == 0x41 ? 0xaa : uint8_t(ext));
  return out;
}

static Bytes control(uint8_t cmd, const Bytes &payload) {
  Bytes out = {'L', 'F', 'c', cmd, uint8_t(payload.size())};
  uint8_t sum = uint8_t(0x55 ^ cmd ^ payload.size());
  for (uint8_t b : payload) {
    out.push_back(b);
    sum ^= b;
  }
  out.push_back(sum);
  return out;
}

// Feeds bytes; returns how many frames / controls ended, the last event in `last`.
static int feed(lf::Parser &p, const Bytes &bytes, lf::Event *last = nullptr) {
  int events = 0;
  for (uint8_t b : bytes) {
    lf::Event e = p.feed(b);
    if (e != lf::Event::None) {
      events++;
      if (last) *last = e;
    }
  }
  return events;
}

static lf::Parser parser; // large: kept out of the stack

int main() {
  // 1. Frames built here match the desktop app's encoder byte for byte (reference checksums
  //    printed by SerialDriver::encode for the same picture), and the parser accepts them.
  struct {
    size_t leds;
    uint8_t tail[3];
  } gold[] = {{1, {16, 21, 13}}, {85, {27, 35, 169}}, {300, {15, 66, 116}}, {1000, {194, 148, 253}}};
  for (auto &g : gold) {
    Bytes rgb = picture(g.leds), frame = awa(rgb);
    size_t n = frame.size();
    CHECK(frame[n - 3] == g.tail[0] && frame[n - 2] == g.tail[1] && frame[n - 1] == g.tail[2]);
    lf::Event e = lf::Event::None;
    CHECK(feed(parser, frame, &e) == 1 && e == lf::Event::Frame);
    CHECK(parser.leds() == g.leds);
    for (size_t i = 0; i < rgb.size(); i++) CHECK(parser.rgb()[i] == rgb[i]);
  }
  CHECK(parser.dropped() == 0);

  // 2. A damaged frame is dropped, and the next good one is shown.
  for (size_t at : {size_t(4), size_t(5), size_t(40), size_t(260)}) {
    Bytes bad = awa(picture(85));
    bad[at] ^= 0x10;
    uint32_t before = parser.dropped();
    lf::Event e = lf::Event::None;
    // a bad length makes the parser wait for more bytes: the good frames that follow resync it
    Bytes stream = bad;
    for (int i = 0; i < 12; i++) {
      Bytes good = awa(picture(85));
      stream.insert(stream.end(), good.begin(), good.end());
    }
    int events = feed(parser, stream, &e);
    CHECK(events >= 1 && e == lf::Event::Frame && parser.leds() == 85);
    CHECK(parser.dropped() > before);
    Bytes rgb = picture(85);
    for (size_t i = 0; i < rgb.size(); i++) CHECK(parser.rgb()[i] == rgb[i]);
  }

  // 3. Garbage and a frame cut short do not block the stream.
  {
    Bytes stream = {0, 'A', 'A', 'w', 'x', 'L', 'F', 'L', 0xff, 'A', 'w'};
    Bytes good = awa(picture(3));
    stream.insert(stream.end(), good.begin(), good.end());
    lf::Event e = lf::Event::None;
    CHECK(feed(parser, stream, &e) == 1 && e == lf::Event::Frame && parser.leds() == 3);
  }

  // 4. More LEDs than supported: refused.
  {
    Bytes hdr = {'A', 'w', 'a', 0x03, 0xe8, uint8_t(0x03 ^ 0xe8 ^ 0x55)}; // 1001 LEDs
    uint32_t before = parser.dropped();
    CHECK(feed(parser, hdr) == 0 && parser.dropped() == before + 1);
  }

  // 5. Control frames, alone and between color frames.
  {
    lf::Event e = lf::Event::None;
    CHECK(feed(parser, control(lf::CMD_HELLO, {}), &e) == 1 && e == lf::Event::Control);
    CHECK(parser.cmd() == lf::CMD_HELLO && parser.payloadLen() == 0);
    Bytes stream = awa(picture(10));
    Bytes set = control(lf::CMD_SET, {lf::KEY_MAX_MA, 0x40, 0x1f}); // 8000 mA
    stream.insert(stream.end(), set.begin(), set.end());
    Bytes more = awa(picture(10));
    stream.insert(stream.end(), more.begin(), more.end());
    int frames = 0, controls = 0;
    for (uint8_t b : stream) {
      lf::Event ev = parser.feed(b);
      if (ev == lf::Event::Frame) frames++;
      if (ev == lf::Event::Control) {
        controls++;
        CHECK(parser.cmd() == lf::CMD_SET && parser.payloadLen() == 3);
        CHECK(parser.payload()[0] == lf::KEY_MAX_MA);
        CHECK((parser.payload()[1] | (parser.payload()[2] << 8)) == 8000);
      }
    }
    CHECK(frames == 2 && controls == 1);
    Bytes bad = control(lf::CMD_HELLO, {});
    bad.back() ^= 1;
    CHECK(feed(parser, bad) == 0);
    Bytes big = {'L', 'F', 'c', lf::CMD_SET, 200};
    CHECK(feed(parser, big) == 0);
  }

  // 6. Power limit: nothing changes under the budget; over it, the estimate lands just under
  //    the budget and hues are kept.
  {
    Bytes dim(200 * 3, 40);
    Bytes copy = dim;
    lf::limitCurrent(dim.data(), 200, 8000);
    CHECK(dim == copy);

    Bytes white(200 * 3, 255);
    CHECK(lf::estimateMa(white.data(), 200) == 200 + 200 * 60); // 12.2 A
    lf::limitCurrent(white.data(), 200, 8000);
    uint32_t ma = lf::estimateMa(white.data(), 200);
    CHECK(ma <= 8000 && ma > 7800);
    CHECK(white[0] == white[1] && white[1] == white[2]);

    Bytes orange;
    for (int i = 0; i < 300; i++) {
      orange.push_back(255);
      orange.push_back(128);
      orange.push_back(0);
    }
    lf::limitCurrent(orange.data(), 300, 2000);
    CHECK(lf::estimateMa(orange.data(), 300) <= 2000);
    CHECK(orange[2] == 0 && orange[0] > orange[1] && orange[0] / 2 >= orange[1] - 1);

    Bytes any(50 * 3, 200);
    copy = any;
    lf::limitCurrent(any.data(), 50, 0); // 0 = no limit
    CHECK(any == copy);
    lf::limitCurrent(any.data(), 50, 10); // budget below the idle current: all dark
    for (uint8_t b : any) CHECK(b == 0);
    lf::limitCurrent(any.data(), 0, 100); // nothing to do
  }

  std::printf("ok, %d checks\n", checks);
  return 0;
}
