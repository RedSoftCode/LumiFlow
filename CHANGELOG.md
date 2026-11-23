# Changelog (desktop app)

The desktop app and the board firmware have their own versions. Firmware history:
[`firmware/CHANGELOG.md`](firmware/CHANGELOG.md).

## 0.6.0

- New **Configuration** page, opened with the *Configure* button of the *Light strip* page (the
  button also sums up the strip: LEDs, firmware, Wi-Fi state). Sections open and close
  (with their state shown on the closed header, and the choice remembered), Wi-Fi first:
  - **Wi-Fi and home automation**: Wi-Fi network and password, MQTT server, port, user and
    password, sent to the board over USB (firmware 0.3.1+), with the live Wi-Fi and MQTT state.
    The form stays folded once the board is connected.
    Passwords are never shown, stored by the app or sent anywhere else.
  - **Board and power supply**: state of the USB board (model, firmware, port), install and
    update; power supply of the LEDs, the limit kept in the board, what the strip draws in full
    white, and what the board does when the supply is too small.
  - **LED layout**: number of LEDs, LEDs on each side, where the strip starts, its direction and
    offset, with the rainbow and sides tests.
- The *Light strip* page keeps the type of light, its address and the bridge.
- Core: text settings (`SET_STR`) and the board's Wi-Fi / MQTT state in `lamp`.

## 0.5.2

Last version before this changelog.
