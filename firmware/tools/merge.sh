#!/bin/sh
# Joins what PlatformIO built into one image per board, to flash at address 0 (needs esptool 4.x).
set -e
cd "$(dirname "$0")/.."
boot_app0="${PLATFORMIO_CORE_DIR:-$HOME/.platformio}/packages/framework-arduinoespressif32/tools/partitions/boot_app0.bin"

merge() { # env chip bootloader-offset output-name
  build=.pio/build/$1
  [ -f "$build/firmware.bin" ] || return 0
  esptool.py --chip "$2" merge_bin -o ".pio/build/$4.bin" \
    "$3" "$build/bootloader.bin" \
    0x8000 "$build/partitions.bin" \
    0xe000 "$boot_app0" \
    0x10000 "$build/firmware.bin"
  ls -l ".pio/build/$4.bin"
}

merge lamp_s2mini esp32s2 0x1000 lumiflow-lamp-s2mini
merge lamp_c3 esp32c3 0x0 lumiflow-lamp-c3mini
merge bridge_wt32 esp32 0x1000 lumiflow-bridge-wt32eth01
merge bridge_olimex_poe esp32 0x1000 lumiflow-bridge-olimexpoe
