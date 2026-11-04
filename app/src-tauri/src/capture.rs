//! Screen capture, through the `scap` crate (0.0.8): Wayland (xdg-desktop-portal ScreenCast +
//! PipeWire) on Linux, Windows Graphics Capture on Windows.
//!
//! This is the only file that depends on `scap`'s exact API. If a build fails here, only this file
//! needs adjusting.

use lumiflow_core::zones::downscale;
use lumiflow_core::{FakeSource, FrameSource};
use scap::capturer::{Capturer, Options};
use scap::frame::{Frame, FrameType};

pub fn make_source() -> Box<dyn FrameSource> {
    if std::env::var_os("LUMIFLOW_FAKE_CAPTURE").is_some() {
        return Box::new(FakeSource::new());
    }
    Box::new(ScapSource { capturer: None })
}

struct ScapSource {
    capturer: Option<Capturer>,
}

// The capturer is created in `start()` and only ever used on the engine thread that owns this
// source; it is never shared between threads.
unsafe impl Send for ScapSource {}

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
        // Reduce the full-resolution frame to the small grid the engine analyses.
        let out = match frame {
            Frame::BGRA(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
            Frame::BGR0(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
            Frame::BGRx(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, true),
            Frame::RGBx(f) => downscale(&f.data, f.width as usize, f.height as usize, 4, false),
            Frame::RGB(f) => downscale(&f.data, f.width as usize, f.height as usize, 3, false),
            Frame::XBGR(f) => {
                // memory order is x,B,G,R: rotate to B,G,R,x
                let mut v = Vec::with_capacity(f.data.len());
                for p in f.data.chunks_exact(4) {
                    v.extend_from_slice(&[p[1], p[2], p[3], p[0]]);
                }
                downscale(&v, f.width as usize, f.height as usize, 4, true)
            }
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
