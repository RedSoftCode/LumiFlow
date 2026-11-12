//! DDP (Distributed Display Protocol), used by WLED and many pixel controllers.
//! WLED listens on UDP port 4048 with nothing to enable and goes back to its normal effect a few
//! seconds after the last packet.

use std::io;
use std::net::UdpSocket;

use super::{socket, Driver, DriverInfo, Led};

const PORT: u16 = 4048;
const MAX_BYTES: usize = 1440; // per packet, as recommended by the DDP spec

pub struct DdpDriver {
    sock: Option<UdpSocket>,
    target: String,
    seq: u8,
}

impl DdpDriver {
    pub const INFO: DriverInfo = DriverInfo {
        id: "wled",
        label: "WLED / DDP",
        default_leds: 60,
        max_leds: 1000,
        fps: 30,
        note: "Works with WLED out of the box (UDP port 4048).",
    };

    pub fn new(ip: &str) -> Self {
        Self::with_target(format!("{ip}:{PORT}"))
    }

    pub fn with_target(target: String) -> Self {
        DdpDriver {
            sock: socket().ok(),
            target,
            seq: 0,
        }
    }

    /// Split the pixel data in DDP packets (10-byte header: flags, sequence, type, id, offset, length).
    pub fn packets(colors: &[Led], seq: u8) -> Vec<Vec<u8>> {
        let payload: Vec<u8> = colors.iter().flatten().copied().collect();
        let mut out = Vec::new();
        let mut offset = 0usize;
        while offset < payload.len() {
            let end = (offset + MAX_BYTES).min(payload.len());
            let flags = 0x40 | u8::from(end == payload.len()); // version 1, PUSH on the last packet
            let mut pkt = vec![flags, seq & 0x0F, 0x01, 0x01];
            pkt.extend_from_slice(&(offset as u32).to_be_bytes());
            pkt.extend_from_slice(&((end - offset) as u16).to_be_bytes());
            pkt.extend_from_slice(&payload[offset..end]);
            out.push(pkt);
            offset = end;
        }
        out
    }
}

impl Driver for DdpDriver {
    fn info(&self) -> DriverInfo {
        Self::INFO
    }

    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        let sock = self
            .sock
            .as_ref()
            .ok_or_else(|| io::Error::other("no network socket"))?;
        self.seq = self.seq % 15 + 1;
        for pkt in Self::packets(colors, self.seq) {
            sock.send_to(&pkt, &self.target)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_matches_the_python_version() {
        let pkts = DdpDriver::packets(&[[1, 2, 3]; 10], 3);
        assert_eq!(pkts.len(), 1);
        assert_eq!(&pkts[0][..10], &[0x41, 3, 0x01, 0x01, 0, 0, 0, 0, 0, 30]);
        assert_eq!(&pkts[0][10..13], &[1, 2, 3]);
    }

    #[test]
    fn big_frames_are_split_and_only_the_last_pushes() {
        let pkts = DdpDriver::packets(&vec![[1, 1, 1]; 600], 1); // 1800 bytes
        assert_eq!(pkts.len(), 2);
        assert_eq!(pkts[0][0] & 1, 0);
        assert_eq!(pkts[1][0] & 1, 1);
        assert_eq!(
            u32::from_be_bytes([pkts[1][4], pkts[1][5], pkts[1][6], pkts[1][7]]),
            1440
        );
        assert_eq!(pkts[0].len() - 10, 1440);
        assert_eq!(pkts[1].len() - 10, 360);
    }
}
