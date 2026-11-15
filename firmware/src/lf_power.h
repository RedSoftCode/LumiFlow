// Keeps the strip within what the power supply can give. Plain C++, unit-tested on a PC.
//
// Model of a WS2812B / SK6812 pixel at 5 V: about 1 mA when dark, plus 20 mA per color channel at
// full value. When a frame would need more than the budget, every color is dimmed by the same
// factor: hues are kept, the picture only gets a little darker.
#pragma once

#include <stddef.h>
#include <stdint.h>

namespace lf {

const uint32_t MA_IDLE_PER_LED = 1;
const uint32_t MA_PER_CHANNEL = 20;

inline uint32_t estimateMa(const uint8_t *rgb, size_t leds) {
  uint32_t sum = 0;
  for (size_t i = 0; i < leds * 3; i++) sum += rgb[i];
  return uint32_t(leds) * MA_IDLE_PER_LED + sum * MA_PER_CHANNEL / 255;
}

// Dims `rgb` in place so that the estimate stays within `maxMa`. 0 = no limit.
inline void limitCurrent(uint8_t *rgb, size_t leds, uint32_t maxMa) {
  if (maxMa == 0) return;
  uint32_t sum = 0;
  for (size_t i = 0; i < leds * 3; i++) sum += rgb[i];
  uint32_t idle = uint32_t(leds) * MA_IDLE_PER_LED;
  if (sum == 0 || idle + sum * MA_PER_CHANNEL / 255 <= maxMa) return;
  uint32_t budget = maxMa > idle ? maxMa - idle : 0;
  // factor < 1, as 16.16 fixed point
  uint64_t factor = ((uint64_t(budget) * 255) << 16) / (uint64_t(sum) * MA_PER_CHANNEL);
  for (size_t i = 0; i < leds * 3; i++) rgb[i] = uint8_t((rgb[i] * factor) >> 16);
}

} // namespace lf
