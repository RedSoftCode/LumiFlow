//! Two-way serial ports, for talking to a board (settings, firmware install). Colors only go
//! one way and use the simpler writer in `drivers/serial.rs`.
//!
//! Linux only for now, without any dependency: a handful of libc calls.

use std::io;
use std::time::Duration;

/// A two-way byte stream with a read timeout. Implemented by [`Tty`]; tests use fake boards.
pub trait Port {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()>;
    /// Reads what has arrived, waiting at most `timeout` for the first byte. 0 = nothing came.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize>;
    /// Drives the RTS line (the ESP32's USB loader restarts the chip on RTS).
    fn set_rts(&mut self, _on: bool) -> io::Result<()> {
        Ok(())
    }
}

/// A serial port found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    /// e.g. `/dev/ttyACM0`
    pub path: String,
    /// USB vendor and product id, when it is a USB device
    pub usb: Option<(u16, u16)>,
}

#[cfg(target_os = "linux")]
pub use linux::{list_ports, Tty};

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::Duration;

    use super::{Port, PortInfo};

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
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    extern "C" {
        fn tcgetattr(fd: i32, t: *mut Termios) -> i32;
        fn tcsetattr(fd: i32, action: i32, t: *const Termios) -> i32;
        fn cfmakeraw(t: *mut Termios);
        fn cfsetspeed(t: *mut Termios, speed: u32) -> i32;
        fn poll(fds: *mut PollFd, nfds: u64, timeout_ms: i32) -> i32;
        fn ioctl(fd: i32, request: u64, ...) -> i32;
    }
    const O_NOCTTY: i32 = 0o400;
    const TCSANOW: i32 = 0;
    const CLOCAL: u32 = 0o4000;
    const CREAD: u32 = 0o200;
    const B115200: u32 = 0o010002;
    const POLLIN: i16 = 1;
    const TIOCMBIS: u64 = 0x5416;
    const TIOCMBIC: u64 = 0x5417;
    const TIOCM_RTS: i32 = 0x004;

    /// An open serial port in raw mode.
    pub struct Tty(File);

    impl Tty {
        pub fn open(path: &str) -> io::Result<Tty> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(O_NOCTTY)
                .open(path)
                .map_err(|e| io::Error::new(e.kind(), format!("cannot open {path}: {e}")))?;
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
                if tcgetattr(fd, &mut t) == 0 {
                    cfmakeraw(&mut t);
                    t.c_cflag |= CLOCAL | CREAD;
                    cfsetspeed(&mut t, B115200); // ignored by native USB boards
                    if tcsetattr(fd, TCSANOW, &t) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            Ok(Tty(file))
        }
    }

    impl Port for Tty {
        fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
            self.0.write_all(data)?;
            self.0.flush()
        }

        fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
            let mut p = PollFd {
                fd: self.0.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            };
            let ms = timeout.as_millis().min(60_000) as i32;
            // SAFETY: one valid pollfd.
            let ready = unsafe { poll(&mut p, 1, ms) };
            if ready < 0 {
                return Err(io::Error::last_os_error());
            }
            if ready == 0 {
                return Ok(0);
            }
            match self.0.read(buf) {
                Ok(0) => Err(io::Error::other("the board was unplugged")),
                other => other,
            }
        }

        fn set_rts(&mut self, on: bool) -> io::Result<()> {
            let bits = TIOCM_RTS;
            // SAFETY: TIOCMBIS / TIOCMBIC take a pointer to an int.
            let r = unsafe {
                ioctl(
                    self.0.as_raw_fd(),
                    if on { TIOCMBIS } else { TIOCMBIC },
                    &bits as *const i32,
                )
            };
            if r != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    fn hex_file(path: &str) -> Option<u16> {
        u16::from_str_radix(fs::read_to_string(path).ok()?.trim(), 16).ok()
    }

    /// USB serial ports plugged into this computer (`ttyACM*`: native USB, `ttyUSB*`: bridges).
    pub fn list_ports() -> Vec<PortInfo> {
        let mut ports = Vec::new();
        let Ok(dir) = fs::read_dir("/dev") else {
            return ports;
        };
        for entry in dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("ttyACM") || name.starts_with("ttyUSB")) {
                continue;
            }
            // sysfs: the tty hangs under a USB interface (ACM) or one level lower (bridges)
            let usb = ["..", "../.."].iter().find_map(|up| {
                let base = format!("/sys/class/tty/{name}/device/{up}");
                Some((
                    hex_file(&format!("{base}/idVendor"))?,
                    hex_file(&format!("{base}/idProduct"))?,
                ))
            });
            ports.push(PortInfo {
                path: format!("/dev/{name}"),
                usb,
            });
        }
        ports.sort_by(|a, b| a.path.cmp(&b.path));
        ports
    }
}

/// Other systems: no port access yet.
#[cfg(not(target_os = "linux"))]
pub fn list_ports() -> Vec<PortInfo> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub struct Tty;

#[cfg(not(target_os = "linux"))]
impl Tty {
    pub fn open(_path: &str) -> io::Result<Tty> {
        Err(io::Error::other(
            "USB boards are only supported on Linux for now",
        ))
    }
}

#[cfg(not(target_os = "linux"))]
impl Port for Tty {
    fn write_all(&mut self, _data: &[u8]) -> io::Result<()> {
        Err(io::Error::other("not supported"))
    }
    fn read(&mut self, _buf: &mut [u8], _timeout: Duration) -> io::Result<usize> {
        Err(io::Error::other("not supported"))
    }
}
