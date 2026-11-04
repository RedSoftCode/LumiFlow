# Lumiflow

Ambient screen lighting ("ambilight") for **Linux on Wayland** and **LED strips on your network**.
Lumiflow looks at the edges of your screen and sends matching colors to your light strip, in real time.

*Français : [README.fr.md](README.fr.md)*

- Works on **Wayland** (KDE Plasma, GNOME...) through the standard screen-sharing portal. No root, no X11.
- A simple window: pick your light type, enter its IP address, press the power button.
- Live preview of what the strip shows, with a blurred glow that follows your screen.
- Three modes (Responsive, Balanced, Soft), brightness, color intensity, per-side LED layout.
- English and French interface (easy to add more languages).
- Pluggable **drivers**, so new kinds of lights are easy to add.

## Supported lights

| Driver | Protocol | Status |
|---|---|---|
| **Govee** | LAN control, "razer" segment mode (UDP 4003) | Tested on a Govee Gaming Light Strip G1 (28 colors max). Other models may differ. |
| **WLED** | DDP (UDP 4048) | Implemented from the spec, covered by unit tests, **not yet tested on real hardware**. |
| **E1.31 / sACN** | Unicast, 170 LEDs per universe | Same as above. |
| **Art-Net** | Unicast ArtDmx | Same as above. |

Not affiliated with Govee, WLED, or any other brand named here.
If you try a driver on real hardware, please open an issue to tell us how it went.

## Install

Extract the archive, open a terminal in the folder and run:

```bash
bash install.sh
```

The installer is interactive and available in English and French. It checks your system, offers to install
missing components (GStreamer's PipeWire plugin, PyGObject...) for **Fedora/Bazzite/Silverblue, Ubuntu/Debian/Mint,
Arch/Manjaro and openSUSE**, installs Lumiflow in `~/.local` (no root needed for Lumiflow itself), and adds a
**Lumiflow** entry to your applications menu. `bash install.sh --check` only shows what it would do.
`bash uninstall.sh` removes everything. To see what your system is missing: `lumiflow doctor`.

It also downloads `pywebview` (Qt) for a real application window. If that is not possible, Lumiflow uses a Chromium/Brave
window in app mode (native or Flatpak), and otherwise your default browser.

## Use

1. Open **Lumiflow**. Go to **Light strip**, choose your type, type the IP address.
   For Govee, first enable *LAN Control* in the Govee Home app.
2. Check the layout with **Rainbow test** (first LED white, then red to violet) and **Sides test**.
   Adjust the number of LEDs per side, the start offset, and the direction until the preview matches your strip.
3. Back on **Sync**, press the power button. The first time, your desktop asks which screen to share:
   choose your monitor. Lumiflow remembers the choice.

Settings are stored in `~/.config/lumiflow/`.

## Add a driver

Create `lumiflow/drivers/mylight.py` with a `Driver` subclass and register it in
`lumiflow/drivers/__init__.py`:

```python
from .base import Driver

class MyLightDriver(Driver):
    id = "mylight"
    label = "My light"
    default_leds = 30
    max_leds = 100

    def send(self, colors):          # colors = [(r, g, b), ...] 0-255
        ...
```

Then add its name and short description to `web/i18n.js` and a color to `DRIVER_COLORS` in `web/app.js`.
Run the tests with `python3 -m unittest discover -s tests`.

## How it works

`lumiflow engine` runs as a separate process: it captures the screen (portal + PipeWire + GStreamer),
averages the screen border zones, smooths the colors and calls the driver. It reports its state and the
colors it sends as JSON lines. The window is a local web interface served on `127.0.0.1:8765` that
starts and stops the engine. Nothing leaves your computer except the packets to your light.

## Troubleshooting

- **Nothing happens / capture fails**: run `lumiflow doctor`. You need the `pipewiresrc` GStreamer element.
- **The portal never asks**: your desktop must provide `xdg-desktop-portal` with a ScreenCast backend.
- **Govee does not react**: LAN Control must be on, and the strip on the same network. Multicast discovery
  is unreliable on some networks, so Lumiflow asks for the IP address directly.
- **Colors are laggy**: use the *Responsive* mode. A weak Wi-Fi signal at the strip is the usual cause of remaining delay.
- **Game Mode / gamescope**: capture is only tested on the desktop session so far.

## License

MIT, see [LICENSE](LICENSE).
