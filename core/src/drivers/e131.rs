//! E1.31 / sACN (unicast), 170 RGB LEDs per universe.

use std::io;
use std::net::UdpSocket;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{socket, Driver, DriverInfo, Led};

const PORT: u16 = 5568;
const LEDS_PER_UNIVERSE: usize = 170;
const ACN_ID: &[u8; 12] = b"ASC-E1.17\0\0\0";

pub struct E131Driver {
    sock: Option<UdpSocket>,
    target: String,
    cid: [u8; 16],
    seq: u8,
    first_universe: u16,
}

impl E131Driver {
    pub const INFO: DriverInfo = DriverInfo {
        id: "e131",
        label: "E1.31 / sACN",
        default_leds: 60,
        max_leds: 1020,
        fps: 30,
        note: "Starts at universe 1; 170 LEDs per universe.",
    };

    pub fn new(ip: &str) -> Self {
        Self::with_target(format!("{ip}:{PORT}"))
    }

    pub fn with_target(target: String) -> Self {
        // A per-run sender id: mixes the clock and the process id (no random-number crate needed)
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut cid = [0u8; 16];
        cid[..8].copy_from_slice(&(t as u64).to_be_bytes());
        cid[8..12].copy_from_slice(&std::process::id().to_be_bytes());
        cid[12..].copy_from_slice(b"LUMI");
        E131Driver {
            sock: socket().ok(),
            target,
            cid,
            seq: 0,
            first_universe: 1,
        }
    }

    /// One E1.31 data packet (lengths as in the spec: 512 channels -> 0x726E / 0x7258 / 0x720B).
    pub fn packet(&self, universe: u16, dmx: &[u8], seq: u8) -> Vec<u8> {
        let n = dmx.len() + 1; // property values: start code + data
        let dmp = 10 + n;
        let framing = 77 + dmp;
        let root = 22 + framing;
        let mut p = Vec::with_capacity(16 + root);
        p.extend_from_slice(&0x0010u16.to_be_bytes());
        p.extend_from_slice(&0u16.to_be_bytes());
        p.extend_from_slice(ACN_ID);
        p.extend_from_slice(&(0x7000 | root as u16).to_be_bytes());
        p.extend_from_slice(&4u32.to_be_bytes());
        p.extend_from_slice(&self.cid);
        p.extend_from_slice(&(0x7000 | framing as u16).to_be_bytes());
        p.extend_from_slice(&2u32.to_be_bytes());
        let mut name = [0u8; 64];
        name[..8].copy_from_slice(b"Lumiflow");
        p.extend_from_slice(&name);
        p.push(100); // priority
        p.extend_from_slice(&0u16.to_be_bytes()); // sync address
        p.push(seq);
        p.push(0); // options
        p.extend_from_slice(&universe.to_be_bytes());
        p.extend_from_slice(&(0x7000 | dmp as u16).to_be_bytes());
        p.extend_from_slice(&[0x02, 0xA1]);
        p.extend_from_slice(&0u16.to_be_bytes());
        p.extend_from_slice(&1u16.to_be_bytes());
        p.extend_from_slice(&(n as u16).to_be_bytes());
        p.push(0); // DMX start code
        p.extend_from_slice(dmx);
        p
    }
}

impl Driver for E131Driver {
    fn info(&self) -> DriverInfo {
        Self::INFO
    }

    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        let sock = self
            .sock
            .as_ref()
            .ok_or_else(|| io::Error::other("no network socket"))?;
        self.seq = self.seq.wrapping_add(1);
        for (i, chunk) in colors.chunks(LEDS_PER_UNIVERSE).enumerate() {
            let dmx: Vec<u8> = chunk.iter().flatten().copied().collect();
            let pkt = self.packet(self.first_universe + i as u16, &dmx, self.seq);
            sock.send_to(&pkt, &self.target)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_universe_matches_the_spec() {
        let d = E131Driver::with_target("127.0.0.1:9".into());
        let p = d.packet(1, &[0u8; 512], 7);
        assert_eq!(p.len(), 638);
        assert_eq!(&p[4..16], ACN_ID);
        assert_eq!(u16::from_be_bytes([p[16], p[17]]), 0x726E);
        assert_eq!(u16::from_be_bytes([p[38], p[39]]), 0x7258);
        assert_eq!(u16::from_be_bytes([p[113], p[114]]), 1); // universe
        assert_eq!(u16::from_be_bytes([p[115], p[116]]), 0x720B);
        assert_eq!(p[111], 7); // sequence number
    }
}
