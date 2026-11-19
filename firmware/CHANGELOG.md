# Firmware changelog

The firmware has its own version, independent from the desktop app's. Tags: `firmware-vX.Y.Z`.

## 0.2.1

- The board's own LED (GPIO 15 on the S2 Mini) blinks three times at power-up, then flashes
  briefly every two seconds. It shows the board has power, even with no PC: a safe way to check
  a power supply and its polarity through the board's protection diode.

## 0.2.0

- New command BOOTLOADER: the lamp restarts into the chip's built-in loader, so that Lumiflow
  can update it without touching the board's buttons.
- The build now also produces one file to flash at address 0, `lumiflow-lamp-s2mini.bin`.

## 0.1.0

First version. Role: lamp over USB, on the LOLIN S2 Mini.

- Shows AWA color frames (HyperSerialESP32 compatible), up to 1000 LEDs; adapts to the number
  of LEDs it receives.
- Power budget: dims the picture when it would draw more than `max_ma` (default 2000 mA).
- Fades to black after 5 s without a frame (PC asleep, app closed, cable unplugged).
- Settings kept in flash and changed with control frames: data pin, color order, power budget,
  idle delay. Protocol version 1.
