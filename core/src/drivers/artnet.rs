//! Art-Net (unicast ArtDmx), 170 RGB LEDs per universe.

use std::io;
use std::net::UdpSocket;

use super::{socket, Driver, DriverInfo, Led};

const PORT: u16 = 6454;
const LEDS_PER_UNIVERSE: usize = 170;

pub struct ArtNetDriver {
    sock: Option<UdpSocket>,
    target: String,
    seq: u8,
    first_universe: u16,
}

impl ArtNetDriver {
    pub const INFO: DriverInfo = DriverInfo {
        id: "artnet",
        label: "Art-Net",
        default_leds: 60,
        max_leds: 1020,
        fps: 30,
        note: "Starts at universe 0; 170 LEDs per universe.",
    };

    pub fn new(ip: &str) -> Self {
        Self::with_target(format!("{ip}:{PORT}"))
    }

    pub fn with_target(target: String) -> Self {
        ArtNetDriver {
            sock: socket().ok(),
            target,
            seq: 0,
            first_universe: 0,
        }
    }

    pub fn packet(universe: u16, dmx: &[u8], seq: u8) -> Vec<u8> {
        let mut data = dmx.to_vec();
        if data.len() % 2 == 1 {
            data.push(0); // the length must be even
        }
        let mut p = b"Art-Net\0".to_vec();
        p.extend_from_slice(&0x5000u16.to_le_bytes()); // OpDmx
        p.extend_from_slice(&14u16.to_be_bytes()); // protocol version
        p.push(seq);
        p.push(0); // physical port
        p.extend_from_slice(&(universe & 0x7FFF).to_le_bytes());
        p.extend_from_slice(&(data.len() as u16).to_be_bytes());
        p.extend_from_slice(&data);
        p
    }
}

impl Driver for ArtNetDriver {
    fn info(&self) -> DriverInfo {
        Self::INFO
    }

    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        let sock = self
            .sock
            .as_ref()
            .ok_or_else(|| io::Error::other("no network socket"))?;
        self.seq = self.seq % 255 + 1;
        for (i, chunk) in colors.chunks(LEDS_PER_UNIVERSE).enumerate() {
            let dmx: Vec<u8> = chunk.iter().flatten().copied().collect();
            sock.send_to(
                &Self::packet(self.first_universe + i as u16, &dmx, self.seq),
                &self.target,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_layout() {
        let p = ArtNetDriver::packet(2, &[9, 8, 7], 5);
        assert_eq!(&p[..8], b"Art-Net\0");
        assert_eq!(u16::from_le_bytes([p[8], p[9]]), 0x5000);
        assert_eq!(p[12], 5); // sequence
        assert_eq!(u16::from_le_bytes([p[14], p[15]]), 2); // universe
        assert_eq!(u16::from_be_bytes([p[16], p[17]]), 4); // padded to an even length
        assert_eq!(&p[18..21], &[9, 8, 7]);
    }
}
