# Lumiflow firmware

Firmware for the boards that drive the LEDs. This folder is a self-contained project: its own
version ([CHANGELOG](CHANGELOG.md)), its own build, and no dependency on the desktop app's code.
The only link between the two is the wire protocol, described in [`protocol.md`](../protocol.md).

| Role | Board | Status |
| --- | --- | --- |
| **Lamp** over USB or authenticated MQTT: one strip | LOLIN S2 Mini (ESP32-S2) | 0.4.0 |
| **Radio lamp**, paired with a bridge (same firmware file) | S2 Mini, ESP32-C3 SuperMini | 0.4.0, not yet tried on hardware |
| **Bridge**: Ethernet in, radio out, works without the PC | WT32-ETH01, Olimex ESP32-POE | 0.4.0, not yet tried on hardware |

## Bridge and radio lamps

1. Flash `lumiflow-bridge-wt32eth01.bin` (or `-olimexpoe`) on the bridge, plug it into the box
   with a network cable, find its address in the box's device list and open `http://<address>/`
   within 10 minutes of powering it. Choose the page's password (user `admin`), then enter the
   MQTT server (focus-server's address), user `lumiflow` and its password, and save. From then on
   the page asks for that password; without one set, it stays closed after the first 10 minutes.
2. Flash `lumiflow-lamp-c3mini.bin` (or the S2 Mini file) on each lamp.
3. Start pairing on the bridge (MQTT `lumiflow/bridge/<id>/cmd` `{"pair":120}`, from Home Assistant
   or any MQTT client),
   then hold the lamp's BOOT button 3 s: it breathes blue while it looks for the bridge and
   flashes green when it is paired. Each lamp then appears in Home Assistant as its own light.
4. In Lumiflow, enter the bridge's address in *Light strip > Lumiflow bridge*: the lamps of the
   active entertainment area follow the screen with the USB strip.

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

## Local MQTT control of a Wi-Fi strip

A strip that is not paired with a bridge (the desk strip, for instance) can join Wi-Fi and appear
in Home Assistant by itself through MQTT discovery. Radio lamps do not use this: they go through
their bridge (see above). Set Wi-Fi and broker credentials over USB with `tools/lampctl.py`; password values are
prompted interactively and are not echoed. Each string setting reboots the board, so the utility
reopens the port before applying the next one.

Example: `python3 tools/lampctl.py /dev/ttyACM0 --wifi-ssid Maison --wifi-pass --mqtt-host 192.168.1.175 --mqtt-user lumiflow --mqtt-pass`

This firmware uses unencrypted MQTT over the private LAN. Use a unique broker password, keep
1883 off the Internet, and do not send credentials across a public or guest network. Wi-Fi and
MQTT settings are stored in the ESP32's non-volatile memory.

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
