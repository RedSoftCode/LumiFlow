//! USB serial strips driven by an ESP32 running HyperSerialESP32 (AWA protocol).
//!
//! Wired, so no Wi-Fi delay or jitter: a frame of 200 LEDs is ~600 bytes, a few ms on USB.
//! The "address" is the serial device, e.g. `/dev/ttyACM0` (native USB boards such as the
//! LOLIN S2 Mini) or `/dev/ttyUSB0` (boards with a CH340 / CP210x chip).
//!
//! Frame layout (HyperSerialESP32, protocol v1):
//! `'A' 'w' 'a' <hi> <lo> <crc>` then R G B per LED, then `<fletcher1> <fletcher2> <fletcherExt>`.
//! `hi:lo` is the LED count minus one, `crc = hi ^ lo ^ 0x55`, and the three checksums cover the
//! color bytes only. A frame with a bad checksum is dropped by the board, never shown.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::thread::sleep;
use std::time::Duration;

use super::{Driver, DriverInfo, Led};

/// Speed set on the port. Ignored by native USB boards (CDC), needed by CH340-type bridges.
const BAUD: u32 = 2_000_000;

pub struct SerialDriver {
    path: String,
    port: Option<Box<dyn Write + Send>>,
    buf: Vec<u8>,
}

impl SerialDriver {
    pub const INFO: DriverInfo = DriverInfo {
        id: "serial",
        label: "USB (HyperSerial)",
        default_leds: 60,
        max_leds: 1000,
        fps: 60,
        note: "ESP32 running HyperSerialESP32, connected by USB. Address: /dev/ttyACM0.",
    };

    pub fn new(path: &str) -> Self {
        SerialDriver {
            path: path.to_string(),
            port: None,
            buf: Vec::new(),
        }
    }

    /// Write frames to any sink instead of a serial device (tests).
    pub fn with_writer(w: Box<dyn Write + Send>) -> Self {
        SerialDriver {
            path: String::new(),
            port: Some(w),
            buf: Vec::new(),
        }
    }

    /// Build one AWA frame into `out` (reused between frames: no allocation per frame).
    pub fn encode(colors: &[Led], out: &mut Vec<u8>) {
        out.clear();
        if colors.is_empty() {
            return;
        }
        let count = colors.len() - 1;
        let (hi, lo) = ((count >> 8) as u8, (count & 0xff) as u8);
        out.extend_from_slice(&[b'A', b'w', b'a', hi, lo, hi ^ lo ^ 0x55]);
        let (mut f1, mut f2, mut ext) = (0u16, 0u16, 0u16);
        let mut position = 0u8; // 8-bit on the board too: it wraps every 256 bytes
        for c in colors {
            for &b in c {
                out.push(b);
                f1 = (f1 + u16::from(b)) % 255;
                f2 = (f2 + f1) % 255;
                ext = (ext + u16::from(b ^ position)) % 255;
                position = position.wrapping_add(1);
            }
        }
        out.extend_from_slice(&[
            f1 as u8,
            f2 as u8,
            if ext == 0x41 { 0xaa } else { ext as u8 },
        ]);
    }

    fn write_frame(&mut self, colors: &[Led]) -> io::Result<()> {
        Self::encode(colors, &mut self.buf);
        let port = self
            .port
            .as_mut()
            .ok_or_else(|| io::Error::other("serial port not open"))?;
        let res = port.write_all(&self.buf).and_then(|_| port.flush());
        if res.is_err() && !self.path.is_empty() {
            // unplugged? drop the handle so the next frame tries to reopen it
            self.port = None;
        }
        res
    }

    fn open(&mut self) -> io::Result<()> {
        let file = OpenOptions::new()
            .write(true)
            .open(&self.path)
            .map_err(|e| io::Error::new(e.kind(), format!("cannot open {}: {e}", self.path)))?;
        raw_mode(&file)?;
        self.port = Some(Box::new(file));
        Ok(())
    }
}

impl Driver for SerialDriver {
    fn info(&self) -> DriverInfo {
        Self::INFO
    }

    fn start(&mut self) -> io::Result<()> {
        if self.port.is_none() {
            self.open()?;
            // Boards with an auto-reset circuit reboot when the port opens: let them come up.
            sleep(Duration::from_millis(300));
        }
        Ok(())
    }

    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        if self.port.is_none() && !self.path.is_empty() {
            self.open()?;
        }
        self.write_frame(colors)
    }

    fn stop(&mut self, _turn_off: bool) {
        // A wired strip has no "normal mode" to fall back to: always blank it, or it keeps
        // showing the last frame forever.
        if self.port.is_some() {
            let n = self.buf.len().saturating_sub(9) / 3;
            let _ = self.write_frame(&vec![[0, 0, 0]; n.max(1)]);
        }
        self.port = None;
    }
}

/// Put the port in raw 8N1 mode at [`BAUD`]. By default a tty rewrites some bytes (newline to
/// CR+LF...), which would corrupt the binary frames. No-op on things that are not ttys.
#[cfg(target_os = "linux")]
fn raw_mode(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    // glibc / musl layout of `struct termios` on Linux (same on x86_64 and aarch64)
    #[repr(C)]
    struct Termios {
        c_iflag: u32,
        c_oflag: u32,
        c_cflag: u32,
        c_lflag: u32,
        c_line: u8,
        c_cc: [u8; 32],
        c_ispeed: u32,
        c_ospeed: u32,
    }
    extern "C" {
        fn tcgetattr(fd: i32, t: *mut Termios) -> i32;
        fn tcsetattr(fd: i32, action: i32, t: *const Termios) -> i32;
        fn cfmakeraw(t: *mut Termios);
        fn cfsetspeed(t: *mut Termios, speed: u32) -> i32;
    }
    const TCSANOW: i32 = 0;
    const CLOCAL: u32 = 0o4000;
    const CREAD: u32 = 0o200;
    const B2000000: u32 = 0o010013;
    debug_assert_eq!(BAUD, 2_000_000);

    let fd = file.as_raw_fd();
    let mut t = Termios {
        c_iflag: 0,
        c_oflag: 0,
        c_cflag: 0,
        c_lflag: 0,
        c_line: 0,
        c_cc: [0; 32],
        c_ispeed: 0,
        c_ospeed: 0,
    };
    // SAFETY: plain libc calls on a valid open fd with a correctly laid out struct.
    unsafe {
        if tcgetattr(fd, &mut t) != 0 {
            return Ok(()); // not a tty (a file, a pipe...): nothing to configure
        }
        cfmakeraw(&mut t);
        t.c_cflag |= CLOCAL | CREAD;
        cfsetspeed(&mut t, B2000000);
        if tcsetattr(fd, TCSANOW, &t) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn raw_mode(_file: &File) -> io::Result<()> {
    // TODO Windows: COMx ports need SetCommState; until then this driver is Linux only.
    Err(io::Error::other(
        "the USB serial driver only works on Linux for now",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Checksums written the long way, straight from the HyperSerialESP32 frame state.
    fn reference(data: &[u8]) -> [u8; 3] {
        let (mut f1, mut f2, mut ext, mut pos) = (0u32, 0u32, 0u32, 0u32);
        for &b in data {
            f1 = (f1 + b as u32) % 255;
            f2 = (f2 + f1) % 255;
            ext = (ext + (b as u32 ^ (pos % 256))) % 255;
            pos += 1;
        }
        [
            f1 as u8,
            f2 as u8,
            if ext == 0x41 { 0xaa } else { ext as u8 },
        ]
    }

    #[test]
    fn header_and_layout() {
        let mut out = Vec::new();
        SerialDriver::encode(&[[1, 2, 3], [4, 5, 6]], &mut out);
        // 2 LEDs -> count 1 -> hi 0, lo 1, crc 0 ^ 1 ^ 0x55
        assert_eq!(&out[..6], &[b'A', b'w', b'a', 0, 1, 0x54]);
        assert_eq!(&out[6..12], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(out.len(), 6 + 6 + 3);
        assert_eq!(&out[12..], &reference(&[1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn long_frames_wrap_the_position_counter() {
        // 300 LEDs = 900 color bytes: the 8-bit position wraps 3 times
        let colors: Vec<Led> = (0..300u32)
            .map(|i| [(i * 7) as u8, (i * 13) as u8, (i * 31) as u8])
            .collect();
        let mut out = Vec::new();
        SerialDriver::encode(&colors, &mut out);
        assert_eq!(&out[3..6], &[0x01, 0x2b, 0x01 ^ 0x2b ^ 0x55]); // 299 = 0x012b
        let data: Vec<u8> = colors.concat();
        assert_eq!(&out[out.len() - 3..], &reference(&data));
    }

    #[test]
    fn ext_checksum_never_sends_0x41() {
        // find a payload whose extended checksum is 0x41: it must go out as 0xaa
        for v in 0..=255u8 {
            let data = [v, 0, 0];
            let mut ext = 0u16;
            for (p, &b) in data.iter().enumerate() {
                ext = (ext + u16::from(b ^ p as u8)) % 255;
            }
            if ext == 0x41 {
                let mut out = Vec::new();
                SerialDriver::encode(&[[v, 0, 0]], &mut out);
                assert_eq!(*out.last().unwrap(), 0xaa);
                return;
            }
        }
        panic!("no payload with ext checksum 0x41 found");
    }

    #[test]
    fn driver_writes_frames_and_blanks_on_stop() {
        let sink = Sink::default();
        let mut d = SerialDriver::with_writer(Box::new(sink.clone()));
        d.start().unwrap();
        d.send(&[[255, 0, 0]; 3]).unwrap();
        let first = sink.0.lock().unwrap().clone();
        assert_eq!(first.len(), 6 + 9 + 3);
        d.stop(false);
        let all = sink.0.lock().unwrap().clone();
        let blank = &all[first.len()..];
        assert_eq!(&blank[6..15], &[0; 9], "stop sends 3 black LEDs");
    }
}
