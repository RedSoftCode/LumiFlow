//! One driver per kind of network light. To add one: create a file here, implement [`Driver`],
//! and register it in [`make_driver`] and [`driver_infos`].

use std::io;

mod artnet;
mod ddp;
mod e131;
mod govee;
mod serial;

pub use artnet::ArtNetDriver;
pub use ddp::DdpDriver;
pub use e131::E131Driver;
pub use govee::GoveeDriver;
pub use serial::SerialDriver;

pub type Led = [u8; 3];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub default_leds: u32,
    pub max_leds: u32,
    /// Processing rate used with this light. Network lights get 30/s (more only loads Wi-Fi);
    /// a wired strip gets 60/s, which halves the worst-case sampling delay.
    pub fps: u32,
    pub note: &'static str,
}

/// Sends colors to a light strip. `start`/`stop` are hooks to wake the strip, enter a realtime
/// mode and restore the normal mode.
pub trait Driver: Send {
    fn info(&self) -> DriverInfo;
    fn start(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn send(&mut self, colors: &[Led]) -> io::Result<()>;
    /// One color for the whole strip, if the light has a faster way to do it.
    fn send_single(&mut self, _color: Led) -> Option<io::Result<()>> {
        None
    }
    fn stop(&mut self, _turn_off: bool) {}
}

pub fn driver_infos() -> Vec<DriverInfo> {
    vec![
        GoveeDriver::INFO,
        DdpDriver::INFO,
        E131Driver::INFO,
        ArtNetDriver::INFO,
        SerialDriver::INFO,
    ]
}

pub fn make_driver(id: &str, ip: &str) -> Result<Box<dyn Driver>, String> {
    match id {
        "govee" => Ok(Box::new(GoveeDriver::new(ip))),
        "wled" => Ok(Box::new(DdpDriver::new(ip))),
        "e131" => Ok(Box::new(E131Driver::new(ip))),
        "artnet" => Ok(Box::new(ArtNetDriver::new(ip))),
        "serial" => Ok(Box::new(SerialDriver::new(ip))),
        other => Err(format!("unknown light type '{other}'")),
    }
}

pub(crate) fn socket() -> io::Result<std::net::UdpSocket> {
    std::net::UdpSocket::bind("0.0.0.0:0")
}
