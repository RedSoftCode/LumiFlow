# Lumiflow

Ambient screen lighting for LED strips — light and open source (MIT).
Works on **Linux** (Wayland and X11) and **Windows**.

Supported: Govee (LAN), WLED (DDP), E1.31 / sACN, Art-Net, and **USB** strips driven by an ESP32
running [HyperSerialESP32](https://github.com/awawa-dev/HyperSerialESP32) (lowest latency, 60 fps).

## Install
Download the file for your system from the **Releases** page:
- Windows: `.msi` or `.exe`
- Linux: `.AppImage` (any distro), `.deb` (Debian/Ubuntu), `.rpm` (Fedora/Bazzite)

Open Lumiflow, enter your strip's IP address in *Strip*, then press *Start*.
On Wayland the system asks once which screen to share.

### USB strip (ESP32 + HyperSerialESP32)
Flash HyperSerialESP32 on the board (e.g. a LOLIN S2 Mini) with your LED count, plug it in, choose
*USB (HyperSerial)* and enter its port as the address: `/dev/ttyACM0` (native USB boards) or
`/dev/ttyUSB0` (boards with a USB-serial chip). Your user needs access to the port: group `uucp`
on Arch-based systems, `dialout` on Debian/Ubuntu/Fedora (`sudo usermod -aG uucp $USER`, then log
out and back in). Power the LEDs from their own 5 V supply and only share the ground with the board.

With the Lumiflow firmware on the board, the **Configuration** page shows the board's state and
sets its power supply, LED layout, Wi-Fi and MQTT (Home Assistant) over USB.

## How it stays light
- The compositor is asked for no more frames than are used (30/s for network lights, 60/s for
  USB) instead of the screen's 144-240 Hz.
- On Linux, frames are read in place in the PipeWire buffer, inside the capture callback: the
  4K image is never copied. Only the screen edges are read, about 32 000 pixels per frame at any
  resolution, and colors are averaged in linear light (the way light really mixes).
- The engine never allocates while running; a still screen costs nothing but a keep-alive per
  second; the strip fades at the same speed whatever the frame rate.
- Closing the window to the tray frees the whole web view; it is rebuilt when reopened.

## Build
```
cargo test -p lumiflow-core        # engine tests (no dependencies)
cd app/src-tauri && cargo tauri icon ../icon.svg && cargo tauri build
```
On Linux the direct PipeWire capture needs its headers and clang (Arch: `pipewire clang`;
Debian/Ubuntu: `libpipewire-0.3-dev libspa-0.2-dev clang`). Without them, build with
`cargo tauri build -- --no-default-features` (slower `scap` capture only).
Releases are built by GitHub Actions when a `v*` tag is pushed.

`legacy-python/` contains the earlier Python version.

## Status
The engine (`core/`: drivers, sampling, smoothing) is tested. The desktop shell (`app/`) and the
screen capture backends are new and may need fixes on the first CI runs.
