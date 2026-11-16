//! Installs a firmware image through the ESP32's built-in serial loader (the "ROM loader",
//! the same one esptool talks to). The loader lives in the chip itself and cannot be erased:
//! an install that fails or is interrupted can always be started again.
//!
//! Protocol: <https://docs.espressif.com/projects/esptool/en/latest/esp32s2/advanced-topics/serial-protocol.html>
//! Only what an install needs is implemented, for the ESP32-S2 over its native USB port.

use std::time::{Duration, Instant};

use crate::tty::Port;

const FLASH_BEGIN: u8 = 0x02;
const FLASH_DATA: u8 = 0x03;
const SYNC: u8 = 0x08;
const WRITE_REG: u8 = 0x09;
const SPI_SET_PARAMS: u8 = 0x0b;
const SPI_ATTACH: u8 = 0x0d;

/// Bytes per write, as the loader expects.
const BLOCK: usize = 0x400;
/// ESP32-S2: the register bit that keeps the chip in its loader after a restart.
const S2_OPTION1_REG: u32 = 0x3f40_8128;
const S2_FORCE_DOWNLOAD_BOOT: u32 = 1;

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// SLIP framing: packets start and end with 0xC0, which is escaped inside.
fn slip(packet: &[u8]) -> Vec<u8> {
    let mut out = vec![0xc0];
    for &b in packet {
        match b {
            0xc0 => out.extend_from_slice(&[0xdb, 0xdc]),
            0xdb => out.extend_from_slice(&[0xdb, 0xdd]),
            _ => out.push(b),
        }
    }
    out.push(0xc0);
    out
}

struct Loader<'a> {
    port: &'a mut dyn Port,
    rx: Vec<u8>,
}

impl Loader<'_> {
    /// The next packet the board sent, without its framing.
    fn packet(&mut self, timeout: Duration) -> Result<Vec<u8>, String> {
        let end = Instant::now() + timeout;
        loop {
            // drop anything before the first frame start
            match self.rx.iter().position(|&b| b == 0xc0) {
                Some(start) => {
                    self.rx.drain(..start);
                }
                None => self.rx.clear(),
            }
            if let Some(len) = self.rx.iter().skip(1).position(|&b| b == 0xc0) {
                let raw: Vec<u8> = self.rx.drain(..len + 1).skip(1).collect();
                if raw.is_empty() {
                    continue; // that was the end mark of the previous packet
                }
                let mut out = Vec::with_capacity(raw.len());
                let mut bytes = raw.into_iter();
                while let Some(b) = bytes.next() {
                    out.push(match (b, b == 0xdb) {
                        (_, true) => match bytes.next() {
                            Some(0xdc) => 0xc0,
                            Some(0xdd) => 0xdb,
                            _ => return Err("the board sent a damaged answer".into()),
                        },
                        (b, false) => b,
                    });
                }
                return Ok(out);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the board's loader does not answer".into());
            }
            let mut buf = [0u8; 512];
            let n = self.port.read(&mut buf, left).map_err(|e| e.to_string())?;
            self.rx.extend_from_slice(&buf[..n]);
        }
    }

    /// Sends a command and returns the answer's data once the board has accepted it.
    fn command(
        &mut self,
        op: u8,
        data: &[u8],
        checksum: u32,
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        let mut packet = vec![0x00, op];
        packet.extend_from_slice(&(data.len() as u16).to_le_bytes());
        packet.extend_from_slice(&checksum.to_le_bytes());
        packet.extend_from_slice(data);
        self.port
            .write_all(&slip(&packet))
            .map_err(|e| e.to_string())?;
        for _ in 0..100 {
            let p = self.packet(timeout)?;
            if p.len() < 8 || p[0] != 0x01 || p[1] != op {
                continue; // an answer to something older
            }
            let body = &p[8..];
            // the loader ends its answers with: status, error, 0, 0 (two bytes on older chips)
            let status = match body.len() {
                n if n >= 4 => &body[n - 4..n - 2],
                2 | 3 => &body[..2],
                _ => &[0, 0],
            };
            if status[0] != 0 {
                return Err(format!(
                    "the board refused step 0x{op:02x} (error 0x{:02x})",
                    status[1]
                ));
            }
            return Ok(body.to_vec());
        }
        Err("the board's loader does not answer".into())
    }

    fn sync(&mut self) -> Result<(), String> {
        let mut data = vec![0x07, 0x07, 0x12, 0x20];
        data.extend_from_slice(&[0x55; 32]);
        for _ in 0..10 {
            if self
                .command(SYNC, &data, 0, Duration::from_millis(300))
                .is_ok()
            {
                // the loader answers a sync several times: let the echoes pass
                while self.packet(Duration::from_millis(150)).is_ok() {}
                self.rx.clear();
                return Ok(());
            }
        }
        Err(
            "the board's loader does not answer. Put the board in install mode: hold button 0, \
             press and release RST, then release 0"
                .into(),
        )
    }
}

/// Writes `image` at `offset` in the board's flash memory. `progress` gets a value from 0 to 1.
pub fn install(
    port: &mut dyn Port,
    image: &[u8],
    offset: u32,
    progress: &mut dyn FnMut(f32),
) -> Result<(), String> {
    if image.is_empty() {
        return Err("no firmware to install".into());
    }
    let mut l = Loader {
        port,
        rx: Vec::new(),
    };
    l.sync()?;
    l.command(SPI_ATTACH, &words(&[0, 0]), 0, Duration::from_secs(3))?;
    // 4 MB flash, 64 kB blocks, 4 kB sectors, 256 B pages
    let params = words(&[0, 4 * 1024 * 1024, 0x10000, 0x1000, 0x100, 0xffff]);
    l.command(SPI_SET_PARAMS, &params, 0, Duration::from_secs(3))?;

    let blocks = image.len().div_ceil(BLOCK);
    // erasing happens here and takes a few seconds
    let begin = words(&[image.len() as u32, blocks as u32, BLOCK as u32, offset, 0]);
    l.command(FLASH_BEGIN, &begin, 0, Duration::from_secs(30))?;
    for (seq, chunk) in image.chunks(BLOCK).enumerate() {
        let mut block = chunk.to_vec();
        block.resize(BLOCK, 0xff);
        let checksum = block.iter().fold(0xefu8, |s, b| s ^ b);
        let mut data = words(&[BLOCK as u32, seq as u32, 0, 0]);
        data.extend_from_slice(&block);
        l.command(
            FLASH_DATA,
            &data,
            u32::from(checksum),
            Duration::from_secs(5),
        )?;
        progress((seq + 1) as f32 / blocks as f32);
    }
    Ok(())
}

/// Leaves the loader and starts the installed firmware. Works when the loader was entered by
/// software (an update); after the buttons were used (a first install) the board needs a press
/// on RST instead, and this does nothing.
pub fn restart(port: &mut dyn Port) {
    let mut l = Loader {
        port,
        rx: Vec::new(),
    };
    // do not come back to the loader after the restart
    let clear = words(&[S2_OPTION1_REG, 0, S2_FORCE_DOWNLOAD_BOOT, 0]);
    let _ = l.command(WRITE_REG, &clear, 0, Duration::from_secs(1));
    let _ = l.port.set_rts(true);
    std::thread::sleep(Duration::from_millis(200));
    let _ = l.port.set_rts(false);
    std::thread::sleep(Duration::from_millis(200));
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io;

    use super::*;

    /// The chip's loader, as documented by Espressif: checks every packet and keeps the flash.
    struct FakeRom {
        flash: Vec<u8>,
        offset: usize,
        blocks: u32,
        next_seq: u32,
        attached: bool,
        fail_at: Option<u32>,
        deaf_syncs: u32,
        regs: Vec<(u32, u32, u32)>,
        rts: Vec<bool>,
        out: VecDeque<u8>,
        inbox: Vec<u8>,
    }

    impl FakeRom {
        fn new() -> FakeRom {
            FakeRom {
                flash: vec![0x11; 0x40000],
                offset: 0,
                blocks: 0,
                next_seq: 0,
                attached: false,
                fail_at: None,
                deaf_syncs: 0,
                regs: Vec::new(),
                rts: Vec::new(),
                out: VecDeque::new(),
                inbox: Vec::new(),
            }
        }

        fn answer(&mut self, op: u8, status: u8) {
            let mut p = vec![0x01, op, 4, 0, 0, 0, 0, 0];
            p.extend_from_slice(&[status, if status == 0 { 0 } else { 0x07 }, 0, 0]);
            self.out.extend(slip(&p));
        }

        fn handle(&mut self, p: &[u8]) {
            assert_eq!(p[0], 0x00, "a request");
            let (op, size) = (p[1], u16::from_le_bytes([p[2], p[3]]) as usize);
            let checksum = u32::from_le_bytes([p[4], p[5], p[6], p[7]]);
            let data = &p[8..];
            assert_eq!(data.len(), size, "declared size");
            let w = |i: usize| u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap());
            match op {
                SYNC => {
                    assert_eq!(data[..4], [0x07, 0x07, 0x12, 0x20]);
                    assert!(data[4..].iter().all(|&b| b == 0x55) && data.len() == 36);
                    if self.deaf_syncs > 0 {
                        self.deaf_syncs -= 1;
                        return;
                    }
                    for _ in 0..8 {
                        self.answer(SYNC, 0);
                    }
                }
                SPI_ATTACH => {
                    assert_eq!(data.len(), 8);
                    self.attached = true;
                    self.answer(op, 0);
                }
                SPI_SET_PARAMS => {
                    assert_eq!((data.len(), w(1)), (24, 4 * 1024 * 1024));
                    self.answer(op, 0);
                }
                FLASH_BEGIN => {
                    assert!(self.attached, "flash attached first");
                    assert_eq!(data.len(), 20, "S2 loader: five words");
                    assert_eq!(w(2) as usize, BLOCK);
                    assert_eq!(w(1), w(0).div_ceil(BLOCK as u32));
                    self.offset = w(3) as usize;
                    self.blocks = w(1);
                    self.next_seq = 0;
                    let end = self.offset + w(0) as usize;
                    self.flash[self.offset..end].fill(0xff); // erase
                    self.answer(op, 0);
                }
                FLASH_DATA => {
                    let block = &data[16..];
                    assert_eq!((w(0) as usize, block.len()), (BLOCK, BLOCK));
                    assert_eq!(w(1), self.next_seq, "blocks in order");
                    assert!(w(1) < self.blocks);
                    assert_eq!(checksum, u32::from(block.iter().fold(0xefu8, |s, b| s ^ b)));
                    if self.fail_at == Some(w(1)) {
                        return self.answer(op, 1);
                    }
                    let at = self.offset + w(1) as usize * BLOCK;
                    self.flash[at..at + BLOCK].copy_from_slice(block);
                    self.next_seq += 1;
                    self.answer(op, 0);
                }
                WRITE_REG => {
                    self.regs.push((w(0), w(1), w(2)));
                    self.answer(op, 0);
                }
                other => panic!("unexpected command 0x{other:02x}"),
            }
        }
    }

    impl Port for FakeRom {
        fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
            self.inbox.extend_from_slice(data);
            while let Some(end) = self.inbox.iter().skip(1).position(|&b| b == 0xc0) {
                assert_eq!(self.inbox[0], 0xc0);
                let raw: Vec<u8> = self.inbox.drain(..end + 2).collect();
                let mut p = Vec::new();
                let mut it = raw[1..raw.len() - 1].iter();
                while let Some(&b) = it.next() {
                    p.push(match b {
                        0xdb => match it.next() {
                            Some(0xdc) => 0xc0,
                            Some(0xdd) => 0xdb,
                            _ => panic!("bad escape"),
                        },
                        0xc0 => panic!("unescaped frame mark"),
                        b => b,
                    });
                }
                self.handle(&p);
            }
            Ok(())
        }
        fn read(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
            let n = buf.len().min(self.out.len()).min(13);
            for b in buf.iter_mut().take(n) {
                *b = self.out.pop_front().unwrap();
            }
            if n == 0 {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
            }
            Ok(n)
        }
        fn set_rts(&mut self, on: bool) -> io::Result<()> {
            self.rts.push(on);
            Ok(())
        }
    }

    /// An image full of the bytes that need escaping, not a multiple of the block size.
    fn image(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| [0xc0, 0xdb, 0xdc, 0xdd, 0x00, 0xff][i % 6] ^ (i / 6 % 3) as u8)
            .collect()
    }

    #[test]
    fn installs_an_image_byte_for_byte() {
        let (mut rom, img) = (FakeRom::new(), image(70_000));
        let mut steps = Vec::new();
        install(&mut rom, &img, 0x1000, &mut |p| steps.push(p)).unwrap();
        assert_eq!(rom.flash[0x1000..0x1000 + img.len()], img[..]);
        let blocks = img.len().div_ceil(BLOCK);
        // the last block is padded with 0xff, and nothing outside the image is touched
        assert!(rom.flash[0x1000 + img.len()..0x1000 + blocks * BLOCK]
            .iter()
            .all(|&b| b == 0xff));
        assert!(rom.flash[..0x1000].iter().all(|&b| b == 0x11));
        assert!(rom.flash[0x1000 + blocks * BLOCK..]
            .iter()
            .all(|&b| b == 0x11));
        assert_eq!(steps.len(), blocks);
        assert!(steps.windows(2).all(|w| w[0] < w[1]) && (steps[blocks - 1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_loader_that_is_slow_to_wake_up_is_fine() {
        let mut rom = FakeRom::new();
        rom.deaf_syncs = 3;
        install(&mut rom, &image(3000), 0, &mut |_| {}).unwrap();
        assert_eq!(rom.flash[..3000], image(3000)[..]);
    }

    #[test]
    fn errors_are_reported_not_ignored() {
        let mut rom = FakeRom::new();
        rom.fail_at = Some(2);
        let e = install(&mut rom, &image(5000), 0, &mut |_| {}).unwrap_err();
        assert!(e.contains("0x03"), "{e}");

        let mut rom = FakeRom::new();
        rom.deaf_syncs = 1000;
        let e = install(&mut rom, &image(5000), 0, &mut |_| {}).unwrap_err();
        assert!(e.contains("install mode"), "{e}");
        assert!(install(&mut FakeRom::new(), &[], 0, &mut |_| {}).is_err());
    }

    #[test]
    fn restart_clears_the_loader_flag_then_pulses_rts() {
        let mut rom = FakeRom::new();
        restart(&mut rom);
        assert_eq!(rom.regs, vec![(S2_OPTION1_REG, 0, S2_FORCE_DOWNLOAD_BOOT)]);
        assert_eq!(rom.rts, vec![true, false]);
    }
}
