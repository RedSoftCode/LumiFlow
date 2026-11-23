// Tests of the parts that do not need a board. Run on any PC:
//   g++ -std=c++17 -Wall -Wextra -Isrc host_test/test_core.cpp -o /tmp/lf_test && /tmp/lf_test
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

#include "lf_power.h"
#include "lf_protocol.h"
#include "lf_radio.h"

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

    Bytes mqttPassword = {lf::KEY_MQTT_PASS};
    mqttPassword.insert(mqttPassword.end(), 127, uint8_t('p'));
    lf::Event stringEvent = lf::Event::None;
    CHECK(feed(parser, control(lf::CMD_SET_STR, mqttPassword), &stringEvent) == 1);
    CHECK(stringEvent == lf::Event::Control && parser.cmd() == lf::CMD_SET_STR);
    CHECK(parser.payloadLen() == lf::MAX_CONTROL && parser.payload()[0] == lf::KEY_MQTT_PASS);
    CHECK(parser.payload()[127] == uint8_t('p'));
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

  // 7. Bridge: ring frames from Lumiflow.
  {
    namespace R = lf::radio;
    uint16_t sides[4] = {2, 3, 2, 3};
    Bytes rgb = picture(10);
    uint8_t buf[14 + R::MAX_RING * 3];
    size_t n = R::buildRing(buf, 7, sides, rgb.data());
    CHECK(n == 14 + 30);
    R::Ring ring;
    CHECK(R::parseRing(buf, n, ring) && ring.type == R::R_RING && ring.seq == 7 && ring.count == 10);
    CHECK(ring.sides[1] == 3 && ring.rgb[0] == rgb[0] && ring.rgb[29] == rgb[29]);
    CHECK(!R::parseRing(buf, n - 1, ring)); // cut short
    buf[3] = 9;
    CHECK(!R::parseRing(buf, n, ring)); // unknown version
    uint8_t stop[6] = {'L', 'F', 'B', 1, R::R_STOP, 0};
    CHECK(R::parseRing(stop, 6, ring) && ring.type == R::R_STOP);
    uint16_t big[4] = {100, 100, 100, 100}; // 400 > 256
    Bytes rgb2 = picture(400);
    Bytes b2(14 + 400 * 3);
    n = R::buildRing(b2.data(), 0, big, rgb2.data());
    CHECK(!R::parseRing(b2.data(), n, ring));
  }

  // 8. Ring -> segment averages, wrapping past the end.
  {
    namespace R = lf::radio;
    uint8_t ring[4 * 3] = {0, 0, 0, 100, 0, 0, 200, 0, 0, 40, 80, 120};
    R::Rgb a = R::ringAverage(ring, 4, 0.25f, 0.75f); // colors 1 and 2
    CHECK(a.r == 150 && a.g == 0);
    R::Rgb w = R::ringAverage(ring, 4, 0.75f, 0.25f); // colors 3 and 0
    CHECK(w.r == 20 && w.g == 40 && w.b == 60);
    R::Rgb one = R::ringAverage(ring, 4, 0.5f, 0.5f); // empty span: the whole ring
    CHECK(one.r == 85);
    R::Rgb tiny = R::ringAverage(ring, 4, 0.5f, 0.51f); // at least one color
    CHECK(tiny.r == 200);
    R::Rgb cur = {0, 0, 0};
    R::shape({200, 100, 0}, cur, 0.5f, 0.0f);
    CHECK(cur.r == 100 && cur.g == 50);
    R::shape({0, 0, 0}, cur, 1.0f, 0.5f); // half way down
    CHECK(cur.r == 50);
  }

  // 9. Segments -> LEDs.
  {
    namespace R = lf::radio;
    uint8_t seg[2 * 3] = {0, 0, 0, 200, 100, 50};
    uint8_t out[5 * 3];
    R::interpolate(seg, 2, out, 5);
    CHECK(out[0] == 0 && out[12] == 200 && out[13] == 100 && out[6] == 100 && out[7] == 50);
    uint8_t one[3] = {9, 8, 7};
    R::interpolate(one, 1, out, 5);
    CHECK(out[12] == 9 && out[14] == 7);
    uint8_t three[9] = {0, 0, 0, 90, 0, 0, 180, 0, 0};
    uint8_t big[60 * 3];
    R::interpolate(three, 3, big, 60);
    CHECK(big[0] == 0 && big[59 * 3] == 180);
    for (int i = 1; i < 60; i++) CHECK(big[i * 3] >= big[(i - 1) * 3]); // smooth ramp
  }

  // 10. ESP-NOW packets round-trip, and STREAM splits at 250 bytes.
  {
    namespace R = lf::radio;
    uint8_t buf[R::MAX_PACKET];
    R::Hello h = {60, 3, "0.4.0", "s2mini"}, h2;
    size_t n = R::buildHello(buf, h);
    CHECK(R::parseHello(buf, n, h2) && h2.leds == 60 && h2.segments == 3);
    CHECK(strcmp(h2.fw, "0.4.0") == 0 && strcmp(h2.board, "s2mini") == 0);
    R::Welcome w = {4, 6, 0xabcdef}, w2;
    n = R::buildWelcome(buf, w);
    CHECK(R::parseWelcome(buf, n, w2) && w2.lampId == 4 && w2.channel == 6 && w2.bridgeId == 0xabcdef);
    R::State st = {1, {1, 2, 3}, 200, -61, 1}, st2;
    n = R::buildState(buf, st);
    CHECK(R::parseState(buf, n, st2) && st2.on == 1 && st2.color.b == 3 && st2.rssi == -61 && st2.streaming == 1);
    R::Set se = {1, {255, 128, 0}, 90, 400}, se2;
    n = R::buildSet(buf, se);
    CHECK(R::parseSet(buf, n, se2) && se2.color.g == 128 && se2.transitionMs == 400);
    CHECK(R::packetType(buf, n) == R::T_SET);
    buf[0] = 'X';
    CHECK(R::packetType(buf, n) == 0);

    // 6 lamps with 15 segments: 2 + 45 = 47 bytes each, 5 fit in one packet (6 + 235 = 241)
    R::Rgb cols[15];
    for (int i = 0; i < 15; i++) cols[i] = {uint8_t(i), uint8_t(i * 2), uint8_t(i * 3)};
    R::StreamWriter sw;
    sw.begin(3);
    int packets = 1, inFirst = 0;
    std::vector<Bytes> sent;
    for (uint8_t id = 1; id <= 6; id++) {
      if (!sw.add(id, cols, 15)) {
        sent.push_back(Bytes(sw.data(), sw.data() + sw.size()));
        CHECK(sw.size() <= R::MAX_PACKET);
        sw.begin(3);
        packets++;
        CHECK(sw.add(id, cols, 15));
      }
      if (packets == 1) inFirst++;
    }
    sent.push_back(Bytes(sw.data(), sw.data() + sw.size()));
    CHECK(packets == 2 && inFirst == 5);
    const uint8_t *c = nullptr;
    uint8_t seq = 0;
    CHECK(R::findInStream(sent[0].data(), sent[0].size(), 4, c, &seq) == 15 && seq == 3);
    CHECK(c[3] == 1 && c[44] == 42);
    CHECK(R::findInStream(sent[0].data(), sent[0].size(), 6, c) == 0);
    CHECK(R::findInStream(sent[1].data(), sent[1].size(), 6, c) == 15);
    CHECK(R::findInStream(sent[1].data(), sent[1].size() - 1, 6, c) == 0); // truncated
  }

  std::printf("ok, %d checks\n", checks);
  return 0;
}
