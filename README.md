# Lumiflow

Ambient screen lighting for network LED strips — light and open source (MIT).
Works on **Linux** (Wayland and X11) and **Windows**.

Supported: Govee (LAN), WLED (DDP), E1.31 / sACN, Art-Net.

## Install
Download the file for your system from the **Releases** page:
- Windows: `.msi` or `.exe`
- Linux: `.AppImage` (any distro), `.deb` (Debian/Ubuntu), `.rpm` (Fedora/Bazzite)

Open Lumiflow, enter your strip's IP address in *Strip*, then press *Start*.
On Wayland the system asks once which screen to share.

## Build
```
cargo test -p lumiflow-core        # engine tests (no dependencies)
cd app/src-tauri && cargo tauri icon ../icon.svg && cargo tauri build
```
Releases are built by GitHub Actions when a `v*` tag is pushed.

`legacy-python/` contains the earlier Python version.

## Status
The engine (`core/`) is tested. The desktop shell (`app/`) and screen capture (`scap`) are new and may need fixes on the first CI runs.
