//! Screen capture.
//!
//! Linux: `scap` crate (Wayland: xdg-desktop-portal ScreenCast + PipeWire).
//! Other systems (Windows for now): not available yet, the engine reports a clear error.
//!
//! This is the only file that depends on `scap`'s exact API.

use lumiflow_core::{FakeSource, FrameSource};

pub fn make_source() -> Box<dyn FrameSource> {
    if std::env::var_os("LUMIFLOW_FAKE_CAPTURE").is_some() {
        return Box::new(FakeSource::new());
    }
    #[cfg(all(target_os = "linux", feature = "pw-direct"))]
    {
        return Box::new(AutoSource::new());
    }
    #[allow(unreachable_code)]
    Box::new(imp::ScapSource::new())
}

/// Direct PipeWire capture first; if it cannot start, fall back to `scap`.
#[cfg(all(target_os = "linux", feature = "pw-direct"))]
struct AutoSource {
    fps: f32,
    active: Box<dyn FrameSource>,
}

#[cfg(all(target_os = "linux", feature = "pw-direct"))]
impl AutoSource {
    fn new() -> Self {
        AutoSource {
            fps: 30.0,
            active: Box::new(crate::capture_pw::PwSource::new()),
        }
    }
}

#[cfg(all(target_os = "linux", feature = "pw-direct"))]
impl FrameSource for AutoSource {
    fn configure(&mut self, fps: f32) {
        self.fps = fps;
        self.active.configure(fps);
    }
    fn start(&mut self) -> Result<(), String> {
        if self.active.start().is_ok() {
            return Ok(());
        }
        self.active = Box::new(imp::ScapSource::new());
        self.active.configure(self.fps);
        self.active.start()
    }
    fn frame(&mut self) -> Result<Option<Vec<u8>>, String> {
        self.active.frame()
    }
    fn stop(&mut self) {
        self.active.stop()
    }
    fn backend(&self) -> &'static str {
        self.active.backend()
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use lumiflow_core::FrameSource;

    pub struct ScapSource;

    impl ScapSource {
        pub fn new() -> Self {
            ScapSource
        }
    }

    impl FrameSource for ScapSource {
        fn start(&mut self) -> Result<(), String> {
            Err("screen capture is not available on this system yet".into())
        }
        fn frame(&mut self) -> Result<Option<Vec<u8>>, String> {
            Err("screen capture is not available on this system yet".into())
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::time::{Duration, Instant};

    use lumiflow_core::zones::{downscale, downscale_at};
    use lumiflow_core::FrameSource;
    use scap::capturer::{Capturer, Options};
    use scap::frame::{Frame, FrameType};

    pub struct ScapSource {
        capturer: Option<Capturer>,
        fps: u32,
        min_gap: Duration,
        last: Option<Instant>,
    }

    impl ScapSource {
        pub fn new() -> Self {
            ScapSource {
                capturer: None,
                fps: 30,
                min_gap: Duration::from_millis(33),
                last: None,
            }
        }
    }

    // The capturer is created in `start()` and only ever used on the engine thread that owns this
    // source; it is never shared between threads.
    unsafe impl Send for ScapSource {}

    impl FrameSource for ScapSource {
        fn configure(&mut self, fps: f32) {
            // ask the portal for no more than we use (and never above 60)
            let fps = fps.clamp(1.0, 60.0);
            self.fps = fps.round() as u32;
            self.min_gap = Duration::from_secs_f32(1.0 / fps);
        }

        fn start(&mut self) -> Result<(), String> {
            if !scap::is_supported() {
                return Err("screen capture is not supported on this system".into());
            }
            // On Wayland the desktop asks which screen to share
            if !scap::has_permission() && !scap::request_permission() {
                return Err("screen capture permission was refused".into());
            }
            let options = Options {
                fps: self.fps,
                show_cursor: false,
                show_highlight: false,
                output_type: FrameType::BGRAFrame,
                ..Default::default()
            };
            let mut capturer = Capturer::build(options).map_err(|e| format!("{e:?}"))?;
            capturer.start_capture();
            self.capturer = Some(capturer);
            Ok(())
        }

        fn frame(&mut self) -> Result<Option<Vec<u8>>, String> {
            let capturer = self.capturer.as_mut().ok_or("capture not started")?;
            let frame = capturer.get_next_frame().map_err(|e| format!("{e:?}"))?;
            // Too early for the next processing slot: drop it without touching its pixels.
            let now = Instant::now();
            if self
                .last
                .map_or(false, |t| now.duration_since(t) < self.min_gap)
            {
                return Ok(None);
            }
            self.last = Some(now);
            // Reduce the full-resolution frame to the small grid the engine analyses.
            let out = match frame {
                Frame::BGRA(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
                Frame::BGR0(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
                Frame::BGRx(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
                Frame::RGBx(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, false),
                Frame::RGB(f) => downscale(&f.data, f.width as usize, f.height as usize, 3, false),
                Frame::XBGR(f) => {
                    downscale_at(&f.data, f.width as usize, f.height as usize, 4, [3, 2, 1])
                }
                _ => return Err("unsupported frame format".into()),
            };
            Ok(out)
        }

        fn backend(&self) -> &'static str {
            "scap"
        }

        fn stop(&mut self) {
            if let Some(mut c) = self.capturer.take() {
                c.stop_capture();
            }
        }
    }
}
