//! End-to-end: the engine really sends UDP packets and stops cleanly.

use std::net::UdpSocket;
use std::thread::sleep;
use std::time::Duration;

use lumiflow_core::colors::Rgbf;
use lumiflow_core::drivers::{DdpDriver, GoveeDriver, SerialDriver};
use lumiflow_core::{Engine, FakeSource, FrameSource, Mode, Sampler, Settings};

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
    assert!(
        snap.colors.iter().any(|c| *c != [0, 0, 0]),
        "the rainbow is shown"
    );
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
    fn configure(&mut self, _fps: f32, _sampler: Sampler) {}
    fn start(&mut self) -> Result<(), String> {
        Err("permission denied".into())
    }
    fn frame(&mut self, _out: &mut Vec<Rgbf>, _timeout: Duration) -> Result<bool, String> {
        Ok(false)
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

#[derive(Clone, Default)]
struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn serial_streams_awa_frames_at_60_fps() {
    let sink = Sink::default();
    let settings = Settings {
        leds: 200,
        ..Default::default()
    };
    let mut e = Engine::start(
        settings,
        Mode::Sync,
        Box::new(SerialDriver::with_writer(Box::new(sink.clone()))),
        Some(Box::new(FakeSource::new())),
    );
    sleep(Duration::from_millis(1100));
    let snap = e.snapshot();
    e.stop();
    let bytes = sink.0.lock().unwrap().clone();
    let frame_len = 6 + 200 * 3 + 3;
    assert_eq!(&bytes[..6], &[b'A', b'w', b'a', 0, 199, 199 ^ 0x55]);
    assert_eq!(bytes.len() % frame_len, 0, "only whole frames are written");
    // the fake source makes ~60 frames/s; the moving rainbow changes every frame
    let frames = bytes.len() / frame_len;
    assert!(
        frames > 35,
        "expected a fast stream, got {frames} frames in 1.1 s"
    );
    assert!(snap.fps > 35.0, "engine reported {} fps", snap.fps);
    // the last frame is the black one sent on stop
    assert!(bytes[bytes.len() - 3 - 600..bytes.len() - 3]
        .iter()
        .all(|&b| b == 0));
}

/// A screen that changes once (grey, then slightly red: small changes are smoothed, big ones
/// are not) and then stays still: the compositor sends no more frames.
struct StillScreen {
    zones: usize,
    calls: u32,
}
impl FrameSource for StillScreen {
    fn configure(&mut self, _fps: f32, sampler: Sampler) {
        self.zones = sampler.zones();
    }
    fn start(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn frame(&mut self, out: &mut Vec<Rgbf>, timeout: Duration) -> Result<bool, String> {
        self.calls += 1;
        let color = match self.calls {
            1 => [90.0; 3],
            2 => [120.0, 90.0, 90.0],
            _ => {
                sleep(timeout);
                return Ok(false);
            }
        };
        out.clear();
        out.resize(self.zones, color);
        Ok(true)
    }
}

#[test]
fn a_still_screen_still_finishes_the_fade_and_keeps_the_light_alive() {
    use lumiflow_core::colors::{adjust, to_u8, Look};
    let sink = Sink::default();
    let settings = Settings {
        leds: 10,
        smooth: 0.2,
        attack: 0.2,
        ..Default::default()
    };
    let look = Look {
        black: settings.black,
        gamma: settings.gamma,
        warmth: settings.warmth,
    };
    let red = to_u8(adjust(
        look.apply([120.0, 90.0, 90.0]),
        settings.saturation,
        settings.gain,
        settings.brightness,
    ));
    let mut e = Engine::start(
        settings,
        Mode::Sync,
        Box::new(SerialDriver::with_writer(Box::new(sink.clone()))),
        Some(Box::new(StillScreen { zones: 0, calls: 0 })),
    );
    sleep(Duration::from_millis(2600));
    let snap = e.snapshot();
    e.stop();
    // the fade went all the way although only one frame of the new color ever came
    assert!(
        snap.colors.iter().all(|c| *c == red),
        "{:?} != {red:?}",
        snap.colors
    );
    let bytes = sink.0.lock().unwrap().clone();
    let frame_len = 6 + 10 * 3 + 3;
    let frames: Vec<&[u8]> = bytes.chunks(frame_len).map(|f| &f[6..6 + 30]).collect();
    let fading = frames.len();
    assert!(
        fading > 5,
        "the fade was sent step by step ({fading} frames)"
    );
    // then the same red frame is repeated about once a second (keep-alive), then black on stop
    let n = frames.len();
    assert!(frames[n - 1].iter().all(|&b| b == 0));
    assert_eq!(
        frames[n - 2],
        frames[n - 3],
        "keep-alive repeats the last frame"
    );
    assert_eq!(&frames[n - 2][..3], &red);
    assert!(n < 60, "no flood while the screen is still ({n} frames)");
}
