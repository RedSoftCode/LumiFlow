//! Govee strips over the local network (LAN control must be enabled in the Govee app).
//!
//! Uses the "razer" segment protocol: a binary packet `BB 00 <len> <cmd> <data> <xor>` wrapped
//! in base64 inside a JSON message, sent by UDP to port 4003. The strip falls back to its normal
//! mode after about a minute without data and sleeps its Wi-Fi chip when idle, so `start`
//! wakes it with several packets. Tested on a Govee Gaming Light Strip G1 (28 colors max).

use std::io;
use std::net::UdpSocket;
use std::thread::sleep;
use std::time::Duration;

use super::{socket, Driver, DriverInfo, Led};
use crate::b64;

const PORT: u16 = 4003;
const PACKET_MAX: usize = 84; // 2 + 3*N must fit in one byte

pub struct GoveeDriver {
    sock: Option<UdpSocket>,
    target: String,
}

impl GoveeDriver {
    pub const INFO: DriverInfo = DriverInfo {
        id: "govee",
        label: "Govee (LAN)",
        default_leds: 28,
        max_leds: 28, // observed on a G1: 29+ colors switch the strip off
        fps: 30,
        note: "Enable LAN Control in the Govee Home app first.",
    };

    pub fn new(ip: &str) -> Self {
        Self::with_target(format!("{ip}:{PORT}"))
    }

    pub fn with_target(target: String) -> Self {
        GoveeDriver {
            sock: socket().ok(),
            target,
        }
    }

    pub fn packet(command: u8, data: &[u8]) -> Vec<u8> {
        let mut pkt = vec![0xBB, 0x00, data.len() as u8, command];
        pkt.extend_from_slice(data);
        let checksum = pkt.iter().fold(0u8, |a, b| a ^ b);
        pkt.push(checksum);
        pkt
    }

    fn send_raw(&self, text: &str) -> io::Result<()> {
        let sock = self
            .sock
            .as_ref()
            .ok_or_else(|| io::Error::other("no network socket"))?;
        sock.send_to(text.as_bytes(), &self.target).map(|_| ())
    }

    fn json(cmd: &str, data: &str) -> String {
        format!("{{\"msg\":{{\"cmd\":\"{cmd}\",\"data\":{data}}}}}")
    }

    fn razer(&self, command: u8, data: &[u8]) -> io::Result<()> {
        let pt = b64::encode(&Self::packet(command, data));
        self.send_raw(&Self::json("razer", &format!("{{\"pt\":\"{pt}\"}}")))
    }

    fn enable(&self, on: bool) -> io::Result<()> {
        self.razer(0xB1, &[u8::from(on)])
    }

    pub fn segments_packet(colors: &[Led]) -> Vec<u8> {
        let mut data = vec![0u8, colors.len() as u8]; // 0 = distinct segments (no gradient)
        for c in colors {
            data.extend_from_slice(c);
        }
        Self::packet(0xB0, &data)
    }
}

impl Driver for GoveeDriver {
    fn info(&self) -> DriverInfo {
        Self::INFO
    }

    fn start(&mut self) -> io::Result<()> {
        for _ in 0..3 {
            self.send_raw(&Self::json("turn", "{\"value\":1}"))?;
            sleep(Duration::from_millis(300));
        }
        self.send_raw(&Self::json("brightness", "{\"value\":100}"))?;
        sleep(Duration::from_millis(200));
        self.enable(true)?;
        sleep(Duration::from_millis(300));
        Ok(())
    }

    fn send(&mut self, colors: &[Led]) -> io::Result<()> {
        if colors.len() > PACKET_MAX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many colors for one Govee packet",
            ));
        }
        let pt = b64::encode(&Self::segments_packet(colors));
        self.send_raw(&Self::json("razer", &format!("{{\"pt\":\"{pt}\"}}")))
    }

    fn send_single(&mut self, c: Led) -> Option<io::Result<()>> {
        let data = format!(
            "{{\"color\":{{\"r\":{},\"g\":{},\"b\":{}}},\"colorTemInKelvin\":0}}",
            c[0], c[1], c[2]
        );
        Some(self.send_raw(&Self::json("colorwc", &data)))
    }

    fn stop(&mut self, turn_off: bool) {
        let _ = self.enable(false);
        if turn_off {
            for _ in 0..2 {
                let _ = self.send_raw(&Self::json("turn", "{\"value\":0}"));
                sleep(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_packet_matches_the_python_version() {
        // Python: GoveeDriver.packet(0xB1, [1]) -> bb 00 01 b1 01 0a ; base64 "uwABsQEK"
        let pkt = GoveeDriver::packet(0xB1, &[1]);
        assert_eq!(pkt, vec![0xBB, 0x00, 0x01, 0xB1, 0x01, 0x0A]);
        assert_eq!(b64::encode(&pkt), "uwABsQEK");
    }

    #[test]
    fn segment_packet_layout() {
        let pkt = GoveeDriver::segments_packet(&[[1, 2, 3], [4, 5, 6]]);
        assert_eq!(&pkt[..4], &[0xBB, 0x00, 8, 0xB0]); // len = 2 header bytes + 6 color bytes
        assert_eq!(&pkt[4..6], &[0, 2]); // no gradient, 2 colors
        assert_eq!(&pkt[6..12], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(
            *pkt.last().unwrap(),
            pkt[..pkt.len() - 1].iter().fold(0, |a, b| a ^ b)
        );
    }

    #[test]
    fn json_shape() {
        assert_eq!(
            GoveeDriver::json("turn", "{\"value\":1}"),
            "{\"msg\":{\"cmd\":\"turn\",\"data\":{\"value\":1}}}"
        );
    }

    #[test]
    fn refuses_oversized_frames() {
        let mut d = GoveeDriver::with_target("127.0.0.1:9".into());
        assert!(d.send(&vec![[0, 0, 0]; 85]).is_err());
    }
}
