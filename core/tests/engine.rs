//! End-to-end: the engine really sends UDP packets and stops cleanly.

use std::net::UdpSocket;
use std::thread::sleep;
use std::time::Duration;

use lumiflow_core::drivers::{DdpDriver, GoveeDriver};
use lumiflow_core::{Engine, FakeSource, FrameSource, Mode, Settings};

fn listener() -> (UdpSocket, String) {
    let l = UdpSocket::bind("127.0.0.1:0").unwrap();
    l.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let addr = l.local_addr().unwrap().to_string();
    (l, addr)
}

#[test]
fn sync_streams_ddp_frames_and_reports_colors() {
    let (l, addr) = listener();
    let settings = Settings {
        leds: 20,
        fps: 30.0,
        ..Default::default()
    };
    let mut e = Engine::start(
        settings,
        Mode::Sync,
        Box::new(DdpDriver::with_target(addr)),
        Some(Box::new(FakeSource::new())),
    );

    let mut buf = [0u8; 2048];
    let n = l.recv(&mut buf).unwrap();
    assert_eq!(n, 10 + 20 * 3, "one DDP packet with 20 RGB LEDs");

    sleep(Duration::from_millis(400));
    let snap = e.snapshot();
    assert_eq!(snap.state, "running");
    assert_eq!(snap.colors.len(), 20);
    assert!(snap.colors[0].starts_with('#'));
    assert!(e.is_running());

    e.stop();
    let snap = e.snapshot();
    assert_eq!(snap.state, "stopped");
    assert!(snap.colors.is_empty());
    assert!(!e.is_running());
}

#[test]
fn rainbow_test_sends_govee_segment_packets() {
    let (l, addr) = listener();
    let mut e = Engine::start(
        Settings::default(),
        Mode::Rainbow,
        Box::new(GoveeDriver::with_target(addr)),
        None,
    );
    // Govee start() sends 3x turn, brightness, then the "enable segments" packet, then colors
    let mut buf = [0u8; 2048];
    let mut seen_razer_colors = false;
    for _ in 0..12 {
        let n = l.recv(&mut buf).unwrap();
        let text = String::from_utf8_lossy(&buf[..n]).to_string();
        if text.contains("\"razer\"") && text.len() > 60 {
            seen_razer_colors = true;
            break;
        }
    }
    assert!(seen_razer_colors, "expected a segment packet");
    let snap = e.snapshot();
    assert_eq!(snap.leds, 28);
    e.stop();
    assert_eq!(e.snapshot().state, "stopped");
}

struct Refusing;
impl FrameSource for Refusing {
    fn start(&mut self) -> Result<(), String> {
        Err("permission denied".into())
    }
    fn frame(&mut self) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
}

#[test]
fn capture_refusal_is_reported_as_an_error() {
    let (_l, addr) = listener();
    let mut e = Engine::start(
        Settings::default(),
        Mode::Sync,
        Box::new(DdpDriver::with_target(addr)),
        Some(Box::new(Refusing)),
    );
    for _ in 0..50 {
        if e.snapshot().state == "error" {
            break;
        }
        sleep(Duration::from_millis(20));
    }
    let snap = e.snapshot();
    assert_eq!(
        (snap.state.as_str(), snap.code.as_str()),
        ("error", "capture_failed")
    );
    assert_eq!(snap.msg, "permission denied");
    e.stop();
    assert_eq!(
        e.snapshot().state,
        "error",
        "the error stays visible after stop"
    );
}

#[test]
fn single_color_mode_uses_the_govee_fast_path() {
    let (l, addr) = listener();
    let settings = Settings {
        single: true,
        fps: 30.0,
        ..Default::default()
    };
    let mut e = Engine::start(
        settings,
        Mode::Sync,
        Box::new(GoveeDriver::with_target(addr)),
        Some(Box::new(FakeSource::new())),
    );
    let mut buf = [0u8; 2048];
    let mut saw = false;
    for _ in 0..20 {
        let n = l.recv(&mut buf).unwrap();
        if String::from_utf8_lossy(&buf[..n]).contains("colorwc") {
            saw = true;
            break;
        }
    }
    e.stop();
    assert!(saw, "expected a colorwc message");
}
