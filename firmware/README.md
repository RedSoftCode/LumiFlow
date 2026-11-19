# Lumiflow firmware

Firmware for the boards that drive the LEDs. This folder is a self-contained project: its own
version ([CHANGELOG](CHANGELOG.md)), its own build, and no dependency on the desktop app's code.
The only link between the two is the wire protocol, described in [`protocol.md`](../protocol.md).

| Role | Board | Status |
| --- | --- | --- |
| **Lamp** over USB: one strip plugged into the PC | LOLIN S2 Mini (ESP32-S2) | 0.2.1 |
| Lamp over radio, paired with a bridge | LOLIN S2 Mini | planned, same firmware file |
| **Bridge**: Ethernet in, radio out, works without the PC | ESP32 with Ethernet | planned |

## What the lamp does

- Shows the colors sent by Lumiflow (or any HyperSerialESP32-compatible software).
- **Protects the power supply**: when a picture would draw more current than the budget, all
  colors are dimmed by the same factor. The default budget is 2 A, safe for small supplies.
- **Turns itself off**: fades to black when nothing has been received for 5 seconds.
- **Shows it is alive**: the board's own LED blinks three times at power-up, then flashes every
  two seconds, even with no PC.
- **Nothing to recompile**: data pin, color order, power budget and idle delay are settings kept
  in the board. The number of LEDs is learned from the pictures it receives.

## Wiring (S2 Mini)

- Data: GPIO **16** to the strip's `DI` (through a level shifter or a "sacrificial" first LED).
- The LEDs are powered by their own 5 V supply, **never through the board**. Board and supply
  share the ground. If the supply also feeds the board's `VBUS`, put a Schottky diode in between
  so that USB and the supply never feed each other.
- A WS2812B LED can draw 60 mA at full white: 200 LEDs is 12 A. Size the supply and the wires
  accordingly, add a fuse, and set the power budget to about 80 % of the supply's rating.

## Install

**From Lumiflow (Linux):** plug the board in, choose *USB* as the type of light and open the
*Light strip* page. Lumiflow finds the board and offers to install or update it. A board that
never ran Lumiflow must first be put in install mode: hold **0**, press and release **RST**,
release **0**; after the install, press **RST** once.

**By hand:**

1. Download `lumiflow-lamp-s2mini.bin` from the latest *Firmware* run (GitHub → Actions →
   Firmware → Artifacts).
2. Put the board in install mode: hold **0**, press and release **RST**, release **0**.
3. Flash it at address 0 with [esptool](https://docs.espressif.com/projects/esptool/) (or its
   browser version, [esptool-js](https://espressif.github.io/esptool-js/)):

   ```
   esptool.py --chip esp32s2 write_flash 0x0 lumiflow-lamp-s2mini.bin
   ```
4. Press **RST**. In Lumiflow choose *USB* and the port (`/dev/ttyACM0`).

## Settings

The power supply is chosen in Lumiflow (*Light strip* page). The other settings do not have a
place in the window yet: use the small script in `tools/` (stop the sync first):

```
python3 tools/lampctl.py /dev/ttyACM0                 # version and settings
python3 tools/lampctl.py /dev/ttyACM0 --max-ma 8000   # e.g. for a 5 V 10 A supply
python3 tools/lampctl.py /dev/ttyACM0 --order RGB     # if red and green are swapped
```

## Build and test

```
pip install platformio
pio run                      # builds .pio/build/lamp_s2mini/firmware.bin
pio run -t upload            # flashes a board in download mode
g++ -std=c++17 -Isrc host_test/test_core.cpp -o /tmp/lf_test && /tmp/lf_test
```

The protocol parser (`src/lf_protocol.h`) and the power limiter (`src/lf_power.h`) are plain C++
and are tested on the PC, against frames produced by the desktop app's encoder. `src/main.cpp`
is the only file that touches the hardware.
