//! Screen capture, through the `scap` crate: Wayland (xdg-desktop-portal ScreenCast + PipeWire)
//! on Linux, Windows Graphics Capture on Windows.
//!
//! This is the one file that depends on `scap`'s exact API. If the first build fails here after a
//! `scap` update, only the names in this file need adjusting (the rest of the app is unaffected).

use lumiflow_core::zones::downscale;
use lumiflow_core::{FakeSource, FrameSource};
use scap::capturer::{Capturer, Options};
use scap::frame::{Frame, VideoFrame};

pub fn make_source() -> Box<dyn FrameSource> {
    if std::env::var_os("LUMIFLOW_FAKE_CAPTURE").is_some() {
        return Box::new(FakeSource::new());
    }
    Box::new(ScapSource { capturer: None })
}

struct ScapSource {
    capturer: Option<Capturer>,
}

impl FrameSource for ScapSource {
    fn start(&mut self) -> Result<(), String> {
        if !scap::is_supported() {
            return Err("screen capture is not supported on this system".into());
        }
        // On Wayland the desktop asks which screen to share; on Windows this is a no-op.
        if !scap::has_permission() && !scap::request_permission() {
            return Err("screen capture permission was refused".into());
        }
        let options = Options {
            fps: 60,
            show_cursor: false,
            show_highlight: false,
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
        let Frame::Video(video) = frame else { return Ok(None) };
        // Reduce the full-resolution frame to the small grid the engine analyses.
        let out = match video {
            VideoFrame::BGRA(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
            VideoFrame::BGR0(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
            VideoFrame::BGRx(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
            VideoFrame::RGBx(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, false),
            VideoFrame::RGB(f) => downscale(&f.data, f.width as usize, f.height as usize, 3, false),
            _ => return Err("unsupported frame format".into()),
        };
        Ok(out)
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.capturer.take() {
            c.stop_capture();
        }
    }
}
