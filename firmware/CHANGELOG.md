# Firmware changelog

The firmware has its own version, independent from the desktop app's. Tags: `firmware-vX.Y.Z`.

## 0.4.1

- Home Assistant: a second entity on the same device, **Synchro Ambilight** (binary sensor,
  `lumiflow/<device>/sync`, retained), on while the USB screen sync is running. Dashboards can
  show which lights follow the screen.
- The info line tells whether the screen sync is running (`sync`) and which network settings are
  stored (`has_ssid`, `has_wifi_pass`, `has_mqtt_host`, `has_mqtt_user`, `has_mqtt_pass`), never
  their values. Lumiflow uses it to say exactly what is missing.

## 0.4.0

- New role: **radio lamp**. Paired with a Lumiflow bridge (hold the BOOT button 3 s, or command
  PAIR), the lamp leaves Wi-Fi and listens to the bridge over ESP-NOW: screen sync frames, and
  Home Assistant commands with smooth transitions. It goes back to its normal state 2 s after the
  sync stops. USB still has priority when a PC is plugged in.
- New firmware: **bridge** (WT32-ETH01, Olimex ESP32-POE). Ethernet in, ESP-NOW out; one Home
  Assistant light per lamp (MQTT discovery), entertainment areas, setup page on its IP address
  protected by a password (open only for 10 minutes after power-up until one is set).
- New board: ESP32-C3 SuperMini (`lamp_c3`).
- Commands PAIR (6) and UNPAIR (7), setting `segments` (6). Bridge protocol in `protocol.md`.
- MQTT topics now start with `lumiflow/` (`lumiflow/<device>/…`, `lumiflow/bridge/<id>/…`).

## 0.3.1

- Require username and password for MQTT broker connections; keep them in the board's NVS and never publish them.
- Give each board a MAC-based MQTT client ID and Home Assistant discovery identity; publish retained online/offline availability.
- Extend the USB setup utility with hidden password prompts and reconnects after configuration restarts.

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
