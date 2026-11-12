//! Screen capture.
//!
//! Linux: direct PipeWire capture (`capture_pw.rs`, feature `pw-direct`, on by default), with
//! the `scap` crate as a fallback (Wayland: xdg-desktop-portal ScreenCast + PipeWire).
//! Other systems (Windows for now): not available yet, the engine reports a clear error.
//!
//! This is the only file that depends on `scap`'s exact API.

#[cfg(all(target_os = "linux", feature = "pw-direct"))]
use std::time::Duration;

#[cfg(all(target_os = "linux", feature = "pw-direct"))]
use lumiflow_core::{colors::Rgbf, Sampler};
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
    sampler: Option<Sampler>,
    active: Box<dyn FrameSource>,
}

#[cfg(all(target_os = "linux", feature = "pw-direct"))]
impl AutoSource {
    fn new() -> Self {
        AutoSource {
            fps: 30.0,
            sampler: None,
            active: Box::new(crate::capture_pw::PwSource::new()),
        }
    }
}

#[cfg(all(target_os = "linux", feature = "pw-direct"))]
impl FrameSource for AutoSource {
    fn configure(&mut self, fps: f32, sampler: Sampler) {
        self.fps = fps;
        self.sampler = Some(sampler.clone());
        self.active.configure(fps, sampler);
    }
    fn start(&mut self) -> Result<(), String> {
        let first = match self.active.start() {
            Ok(()) => return Ok(()),
            // the user closed the screen choice: do not open a second dialog
            Err(e) if e == crate::capture_pw::CANCELLED => return Err(e),
            Err(e) => e,
        };
        eprintln!("lumiflow: direct PipeWire capture failed ({first}), trying scap");
        let sampler = self.sampler.clone().ok_or("capture not configured")?;
        self.active = Box::new(imp::ScapSource::new());
        self.active.configure(self.fps, sampler);
        self.active.start()
    }
    fn frame(&mut self, out: &mut Vec<Rgbf>, timeout: Duration) -> Result<bool, String> {
        self.active.frame(out, timeout)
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
    use std::time::Duration;

    use lumiflow_core::colors::Rgbf;
    use lumiflow_core::{FrameSource, Sampler};

    pub struct ScapSource;

    impl ScapSource {
        pub fn new() -> Self {
            ScapSource
        }
    }

    impl FrameSource for ScapSource {
        fn configure(&mut self, _fps: f32, _sampler: Sampler) {}
        fn start(&mut self) -> Result<(), String> {
            Err("screen capture is not available on this system yet".into())
        }
        fn frame(&mut self, _out: &mut Vec<Rgbf>, _timeout: Duration) -> Result<bool, String> {
            Err("screen capture is not available on this system yet".into())
        }
    }
}

/// Fallback capture through `scap`. It is heavier than the direct path (scap copies every full
/// frame before we see it), so frames are thinned out before anything else is done with them.
#[cfg(target_os = "linux")]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use lumiflow_core::colors::Rgbf;
    use lumiflow_core::{FrameSource, FrameView, Mailbox, Pacer, Sampler};
    use scap::capturer::{Capturer, Options};
    use scap::frame::{Frame, FrameType};

    pub struct ScapSource {
        fps: f32,
        sampler: Option<Sampler>,
        mailbox: Mailbox,
        quit: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl ScapSource {
        pub fn new() -> Self {
            ScapSource {
                fps: 30.0,
                sampler: None,
                mailbox: Mailbox::new(),
                quit: Arc::new(AtomicBool::new(false)),
                thread: None,
            }
        }
    }

    /// A scap frame read in place: byte layout and R/G/B positions of each pixel format.
    fn view(frame: &Frame) -> Option<FrameView<'_>> {
        Some(match frame {
            Frame::BGRA(f) => {
                FrameView::packed(&f.data, f.width as usize, f.height as usize, 4, [2, 1, 0])
            }
            Frame::BGR0(f) => {
                FrameView::packed(&f.data, f.width as usize, f.height as usize, 4, [2, 1, 0])
            }
            Frame::BGRx(f) => {
                FrameView::packed(&f.data, f.width as usize, f.height as usize, 4, [2, 1, 0])
            }
            Frame::RGBx(f) => {
                FrameView::packed(&f.data, f.width as usize, f.height as usize, 4, [0, 1, 2])
            }
            Frame::XBGR(f) => {
                FrameView::packed(&f.data, f.width as usize, f.height as usize, 4, [3, 2, 1])
            }
            Frame::RGB(f) => {
                FrameView::packed(&f.data, f.width as usize, f.height as usize, 3, [0, 1, 2])
            }
            _ => return None,
        })
    }

    /// The capture thread: owns the capturer (never shared), reads due frames, posts colors.
    fn run(
        fps: f32,
        mut sampler: Sampler,
        mailbox: Mailbox,
        quit: Arc<AtomicBool>,
        ready: mpsc::Sender<Result<(), String>>,
    ) {
        if !scap::is_supported() {
            let _ = ready.send(Err("screen capture is not supported on this system".into()));
            return;
        }
        // On Wayland the desktop asks which screen to share
        if !scap::has_permission() && !scap::request_permission() {
            let _ = ready.send(Err("screen capture permission was refused".into()));
            return;
        }
        let options = Options {
            fps: fps.round() as u32,
            show_cursor: false,
            show_highlight: false,
            output_type: FrameType::BGRAFrame,
            ..Default::default()
        };
        let mut capturer = match Capturer::build(options) {
            Ok(c) => c,
            Err(e) => {
                let _ = ready.send(Err(format!("{e:?}")));
                return;
            }
        };
        capturer.start_capture();
        let _ = ready.send(Ok(()));

        let mut pacer = Pacer::new(fps);
        let mut colors = Vec::new();
        while !quit.load(Ordering::SeqCst) {
            // blocks until the compositor sends a frame (it sends none while the screen is still)
            let frame = match capturer.get_next_frame() {
                Ok(f) => f,
                Err(e) => {
                    mailbox.fail(format!("{e:?}"));
                    break;
                }
            };
            if quit.load(Ordering::SeqCst) || !pacer.due(Instant::now()) {
                continue;
            }
            let Some(v) = view(&frame) else {
                mailbox.fail("unsupported frame format");
                break;
            };
            if sampler.sample(&v, &mut colors) {
                mailbox.post(&mut colors);
            }
        }
        capturer.stop_capture();
    }

    impl FrameSource for ScapSource {
        fn configure(&mut self, fps: f32, sampler: Sampler) {
            // ask the portal for no more than we use (and never above 60)
            self.fps = fps.clamp(1.0, 60.0);
            self.sampler = Some(sampler);
        }

        fn start(&mut self) -> Result<(), String> {
            let sampler = self.sampler.clone().ok_or("capture not configured")?;
            let (ready_tx, ready_rx) = mpsc::channel();
            let (fps, mailbox, quit) = (self.fps, self.mailbox.clone(), self.quit.clone());
            self.thread = Some(thread::spawn(move || {
                run(fps, sampler, mailbox, quit, ready_tx)
            }));
            // waits for the screen choice in the portal dialog, however long it takes
            match ready_rx.recv() {
                Ok(r) => r,
                Err(_) => Err("the capture thread stopped unexpectedly".into()),
            }
        }

        fn frame(&mut self, out: &mut Vec<Rgbf>, timeout: Duration) -> Result<bool, String> {
            self.mailbox.take(out, timeout)
        }

        fn backend(&self) -> &'static str {
            "scap"
        }

        fn stop(&mut self) {
            self.quit.store(true, Ordering::SeqCst);
            if let Some(t) = self.thread.take() {
                // The thread may be blocked waiting for a frame that a still screen never sends.
                // Give it a moment; otherwise let it go: it ends the capture at the next frame.
                let t0 = Instant::now();
                while !t.is_finished() && t0.elapsed() < Duration::from_millis(300) {
                    thread::sleep(Duration::from_millis(10));
                }
                if t.is_finished() {
                    let _ = t.join();
                }
            }
        }
    }
}
