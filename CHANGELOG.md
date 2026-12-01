# Changelog (desktop app)

The desktop app and the board firmware have their own versions. Firmware history:
[`firmware/CHANGELOG.md`](firmware/CHANGELOG.md).

## 1.1.3

- *Sync* preview: the halo is drawn with soft gradients instead of blurred shapes, which left
  square-edged patches on Linux; the grey disc and the sparkles around it are much quieter.

## 1.1.2

- Narrow windows: *Sync* keeps the preview and the controls side by side, the menu shrinks to its
  icons, instead of stacking the cards over the preview.
- The soft light and the sparkles around the preview stay centred on the screen and keep its size
  while the window is resized (they drifted off it).

## 1.1.1

- *Sync* preview: the halo is no longer cut off in straight lines (the drawing now leaves room
  around the screen for the light).
- Dark parts of the screen no longer put dark blots in the halo: their light fades out instead.

## 1.1.0

- **New look, after Google's Gemini illustration system** (light as directional gradients, the
  circle as the base shape, tonal cards):
  - Dark blue-night background with a soft wash of the screen's colours from the top and the
    bottom, and very light four-pointed sparkles along the top edge for depth.
  - The live preview: the screen (deep violet to navy) glows all the way round in the colours
    of each side, with no gap in the corners, a wide soft light and a faint sparkle texture.
  - The power button is a blue orb with a thin rainbow rim while syncing, and pulses while the
    sync starts.
  - Cards without borders; chosen options are filled blue pills; sliders go from blue to
    lavender.
  - The bar at the bottom of *Sync*: light rising from a sharp lit line on its lower edge.
- The "Live preview" label sits in the corner of its card instead of over the LEDs.
- Pages start right after the menu: no more empty band on wide windows.

## 1.0.2

- *Sync* laid out as in the 1.0 design: the live preview on the left, the power button and the
  controls (brightness, colour intensity, mode as pills) in a column on the right, and the bar
  pinned at the bottom of the window with a *Layout* button.
- The glow of the window takes the hue of each side of the screen at full brightness: the plain
  averages of the screen were too dark and grey to show.
- Pages use the width of the window instead of a narrow centred column.

## 1.0.1

- **Lumiflow in the applications menu.** Run from the AppImage, Lumiflow adds itself to the menu
  (Utilities) with its icon at the first start, and fixes the entry if the file was moved.
- **Open Lumiflow when the computer starts** (*Settings*): it opens straight into the tray, with
  no window. With *Start syncing when Lumiflow opens* on too, the Ambilight lights up on its own
  at login. Linux: an entry in `~/.config/autostart`; Windows: the usual *Run* registry key.
- **The screen to share is remembered** (Linux, Wayland): the desktop asks once, then the sync
  starts without asking. *Sync* shows "Screen remembered · Change screen" to pick another one.

## 1.0.0

- **New look, inspired by Google's Luminous / Material 3 Expressive design.**
  - A dark background with a faint dot grid and a few stars. At the top, a soft glow in the
    colours of your screen with a fine sparkle texture: Lumiflow itself becomes a small Ambilight.
  - Solid panels whose thin edge lights up along the bottom; the menu floats on the left.
  - Violet accent; choices are outlined pills; the power button becomes a glowing disc when the
    sync runs.
  - A sparkle halo in the screen's colours behind the live preview.
  - New bar at the bottom of *Sync*, in the style of Gemini's input bar: light rising from its
    lower edge, the sync state and the layout in short, and a round button to start or stop.
- Still light: the background is fixed, only its colours follow the screen (a few times a
  second), with no live blur.
- Uses the Google Sans Flex font when it is installed on the computer, otherwise Inter / the
  system font.

## 0.6.2

- **Updates from inside Lumiflow.** At start and every 6 hours Lumiflow asks GitHub whether a
  newer version is published. A message and a dot on *Settings* say so; *Settings → Lumiflow
  updates* shows what's new and installs it in one click: the AppImage replaces itself and
  Lumiflow restarts on its own (Windows: the installer runs in passive mode). Copies installed
  from a .deb or an .rpm are pointed to the release page instead.
- Releases publish themselves: a new version number merged on `main` creates the release, its
  notes (from this file) and its installers.

## 0.6.1

- Wi-Fi and home automation: the examples in empty fields (`e.g. 192.168.1.10`, `1883 by
  default`) are now clearly examples, faint and in italics, so they are not mistaken for a value.
- With firmware 0.4.1 the board tells which settings it has stored (never their values): the page
  says exactly what is missing ("the board still lacks: MQTT server, MQTT password"), and saving
  is refused while the board would still lack something to connect.
- After saving, Lumiflow waits up to 25 s for the board to join Wi-Fi and the MQTT server before
  showing the result, instead of 4 s.
- Clicking the light type that is already selected no longer resets the number of LEDs.
- Ships firmware 0.4.1: the board tells Home Assistant when the screen sync is running
  (*Synchro Ambilight* entity), for the Ambilight badge in Focus Home.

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
