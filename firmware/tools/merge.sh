#!/bin/sh
# Joins what PlatformIO built into one image to flash at address 0 (needs esptool 4.x).
set -e
cd "$(dirname "$0")/.."
build=.pio/build/lamp_s2mini
boot_app0="${PLATFORMIO_CORE_DIR:-$HOME/.platformio}/packages/framework-arduinoespressif32/tools/partitions/boot_app0.bin"
esptool.py --chip esp32s2 merge_bin -o .pio/build/lumiflow-lamp-s2mini.bin \
  0x1000 "$build/bootloader.bin" \
  0x8000 "$build/partitions.bin" \
  0xe000 "$boot_app0" \
  0x10000 "$build/firmware.bin"
ls -l .pio/build/lumiflow-lamp-s2mini.bin
