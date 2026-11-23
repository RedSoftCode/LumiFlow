//! Lumiflow bridge (see "Bridge protocol" in protocol.md): the screen ring goes to the bridge over
//! UDP, the bridge spreads it over the radio lamps placed around the screen.
//!
//! The bridge always wants the ring in the same order (clockwise from the bottom-left corner),
//! whatever the way the USB strip is wired: [`Driver::set_layout`] gives the driver the strip
//! order, and it puts the colors back in ring order before sending.

use std::io;
use std::net::UdpSocket;

use super::{socket, Driver, DriverInfo, Led};

pub const PORT: u16 = 4210;
/// Most colors in one ring frame (the bridge reads at most 256).
pub const MAX_RING: usize = 128;

pub struct BridgeDriver {
    sock: Option<UdpSocket>,
    target: String,
    seq: u8,
    /// strip position -> ring position, from `set_layout`
    order: Vec<usize>,
    /// LED counts per side (left, top, right, bottom)
    sides: [usize; 4],
    ring: Vec<Led>,
    out: Vec<u8>,
}

impl BridgeDriver {
    pub const INFO: DriverInfo = DriverInfo {
        id: "bridge",
        label: "Lumiflow bridge",
        default_leds: 60,
        max_leds: 1000,
        fps: 60,
        note: "Radio lamps around the screen, through a Lumiflow bridge (UDP port 4210).",
    };

    pub fn new(ip: &str) -> Self {
        Self::with_target(format!("{ip}:{PORT}"))
    }

    pub fn with_target(target: String) -> Self {
        BridgeDriver {
            sock: socket().ok(),
            target,
            seq: 0,
            order: Vec::new(),
            sides: [0; 4],
            ring: Vec::new(),
            out: Vec::with_capacity(14 + MAX_RING * 3),
        }
    }

    /// Puts the strip colors back in ring order, then averages them down to at most
    /// [`MAX_RING`] colors, keeping each side's share. Returns the counts per side.
    pub fn to_ring(&mut self, colors: &[Led]) -> [usize; 4] {
        let n = colors.len();
        self.ring.clear();
        if self.order.len() == n {
            self.ring.resize(n, [0; 3]);
            for (k, &pos) in self.order.iter().enumerate() {
                if pos < n {
                    self.ring[pos] = colors[k];
                }
            }
        } else {
            // no layout given (single color, tests): send as is, all on the top
            self.ring.extend_from_slice(colors);
        }
        let sides = if self.sides.iter().sum::<usize>() == n {
            self.sides
        } else {
            [0, n, 0, 0]
        };
        if n <= MAX_RING {
            return sides;
        }
        // average contiguous LEDs, side by side
        let mut out = Vec::with_capacity(MAX_RING);
        let mut new_sides = [0usize; 4];
        let mut start = 0;
        for (i, &count) in sides.iter().enumerate() {
            let keep = ((count * MAX_RING + n / 2) / n).min(count);
            new_sides[i] = keep;
            for j in 0..keep {
                let a = start + j * count / keep;
                let b = (start + (j + 1) * count / keep).max(a + 1);
                let mut sum = [0u32; 3];
                for c in &self.ring[a..b] {
                    for k in 0..3 {
                        sum[k] += u32::from(c[k]);
                    }
                }
                let len = (b - a) as u32;
                out.push([
                    (sum[0] / len) as u8,
                    (sum[1] / len) as u8,
                    (sum[2] / len) as u8,
                ]);
            }
            start += count;
        }
        // rounding may leave one too many
        while out.len() > MAX_RING {
            let i = (0..4).max_by_key(|&i| new_sides[i]).unwrap();
            new_sides[i] -= 1;
            let at = new_sides[..=i].iter().sum::<usize>();
            out.remove(at);
        }
        self.ring = out;
        new_sides
    }

    /// `'L' 'F' 'B' 1 type seq l t r b (u16 le) RGB...`
    pub fn encode_ring(out: &mut Vec<u8>, seq: u8, sides: [usize; 4], ring: &[Led]) {
        out.clear();
        out.extend_from_slice(&[b'L', b'F', b'B', 1, 1, seq]);
        for s in sides {
            out.extend_from_slice(&(s as u16).to_le_bytes());
        }
        for c in ring {
            out.extend_from_slice(c);
        }
    }

    pub fn encode_stop(seq: u8) -> [u8; 6] {
        [b'L', b'F', b'B', 1, 2, seq]
    }
}

impl Driver for BridgeDriver {
    fn info(&self) -> DriverInfo {
        Self::INFO
    }

    fn set_layout(&mut self, order: &[usize], sides: [usize; 4]) {
        self.order = order.to_vec();
        self.sides = sides;
    }

    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        if self.sock.is_none() {
            return Err(io::Error::other("no network socket"));
        }
        let sides = self.to_ring(colors);
        self.seq = self.seq.wrapping_add(1);
        let mut out = std::mem::take(&mut self.out);
        Self::encode_ring(&mut out, self.seq, sides, &self.ring);
        let res = self.sock.as_ref().unwrap().send_to(&out, &self.target);
        self.out = out;
        res.map(|_| ())
    }

    fn send_single(&mut self, color: Led) -> Option<io::Result<()>> {
        // one color everywhere: a one-color ring
        Some(self.send(&[color]))
    }

    fn stop(&mut self, _turn_off: bool) {
        // the lamps go back to their Home Assistant state at once
        if let Some(sock) = &self.sock {
            let _ = sock.send_to(&Self::encode_stop(self.seq), &self.target);
        }
    }
}

/// Sends the same picture to two lights: the main one (the USB strip, usually) and a bridge.
/// Only the main light's errors are reported: a bridge that is unplugged must not stop the strip.
pub struct Tee {
    main: Box<dyn Driver>,
    bridge: BridgeDriver,
}

impl Tee {
    pub fn new(main: Box<dyn Driver>, bridge_ip: &str) -> Self {
        Tee {
            main,
            bridge: BridgeDriver::new(bridge_ip),
        }
    }
}

impl Driver for Tee {
    fn info(&self) -> DriverInfo {
        self.main.info()
    }
    fn start(&mut self) -> io::Result<()> {
        let _ = self.bridge.start();
        self.main.start()
    }
    fn set_layout(&mut self, order: &[usize], sides: [usize; 4]) {
        self.main.set_layout(order, sides);
        self.bridge.set_layout(order, sides);
    }
    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        let _ = self.bridge.send(colors);
        self.main.send(colors)
    }
    fn send_single(&mut self, color: Led) -> Option<io::Result<()>> {
        let _ = self.bridge.send_single(color);
        self.main.send_single(color)
    }
    fn stop(&mut self, turn_off: bool) {
        self.bridge.stop(turn_off);
        self.main.stop(turn_off);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::arrange;

    #[test]
    fn ring_frame_matches_the_firmware_parser() {
        let mut out = Vec::new();
        BridgeDriver::encode_ring(&mut out, 7, [2, 3, 2, 3], &[[1, 2, 3]; 10]);
        assert_eq!(&out[..6], &[b'L', b'F', b'B', 1, 1, 7]);
        assert_eq!(&out[6..14], &[2, 0, 3, 0, 2, 0, 3, 0]);
        assert_eq!(out.len(), 14 + 30);
        assert_eq!(BridgeDriver::encode_stop(3), [b'L', b'F', b'B', 1, 2, 3]);
    }

    #[test]
    fn strip_order_is_put_back_in_ring_order() {
        let layout = [2, 3, 2, 3];
        let ids: Vec<usize> = (0..10).collect();
        // a strip starting top-right, going counterclockwise
        let order = arrange(&ids, layout, 2, true, 0);
        let colors: Vec<Led> = order.iter().map(|&i| [i as u8, 0, 0]).collect();
        let mut d = BridgeDriver::with_target("127.0.0.1:9".into());
        d.set_layout(&order, layout);
        let sides = d.to_ring(&colors);
        assert_eq!(sides, layout);
        let ring: Vec<u8> = d.ring.iter().map(|c| c[0]).collect();
        assert_eq!(ring, (0..10).collect::<Vec<u8>>());
    }

    #[test]
    fn big_rings_are_averaged_down_keeping_each_side() {
        let layout = [60, 100, 60, 80]; // 300 LEDs
        let ids: Vec<usize> = (0..300).collect();
        let order = arrange(&ids, layout, 0, false, 0);
        let colors: Vec<Led> = (0..300)
            .map(|i| if i < 60 { [255, 0, 0] } else { [0, 0, 255] })
            .collect();
        let mut d = BridgeDriver::with_target("127.0.0.1:9".into());
        d.set_layout(&order, layout);
        let sides = d.to_ring(&colors);
        assert_eq!(sides.iter().sum::<usize>(), d.ring.len());
        assert_eq!(d.ring.len(), MAX_RING);
        for (s, l) in sides.iter().zip(layout) {
            let share = l as f32 * MAX_RING as f32 / 300.0;
            assert!((*s as f32 - share).abs() <= 1.5, "{sides:?}");
        }
        assert!(d.ring[..26].iter().all(|c| *c == [255, 0, 0])); // left stays red
        assert!(d.ring[26..].iter().all(|c| *c == [0, 0, 255]));
    }

    #[test]
    fn tee_reaches_the_bridge_and_keeps_the_main_light_errors() {
        let rx = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let port = rx.local_addr().unwrap().port();
        struct Fail;
        impl Driver for Fail {
            fn info(&self) -> DriverInfo {
                BridgeDriver::INFO
            }
            fn send(&mut self, _: &[Led]) -> io::Result<()> {
                Err(io::Error::other("strip unplugged"))
            }
        }
        let mut tee = Tee {
            main: Box::new(Fail),
            bridge: BridgeDriver::with_target(format!("127.0.0.1:{port}")),
        };
        assert!(tee.send(&[[9, 8, 7]; 4]).is_err());
        let mut buf = [0u8; 64];
        let n = rx.recv(&mut buf).unwrap();
        assert_eq!(&buf[..3], b"LFB");
        assert_eq!(n, 14 + 12);
        tee.stop(false);
        let n = rx.recv(&mut buf).unwrap();
        assert_eq!((n, buf[4]), (6, 2));
    }
}
