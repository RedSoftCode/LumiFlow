//! Direct PipeWire screen capture (Linux, feature `pw-direct`).
//!
//! Built by default on Linux (feature `pw-direct`); if it cannot start, `scap` takes over.
//!
//! Design (why it is much lighter than the generic capture):
//! * the PipeWire loop runs in its own thread, which is the only one touching frames;
//! * the compositor is asked for no more frames per second than we use (`VideoMaxFramerate`):
//!   on a 240 Hz screen it would otherwise render and copy every frame for nothing;
//! * a due frame is read in place, inside the PipeWire callback, straight from the buffer the
//!   compositor filled: the sampler reads ~32 000 edge pixels and the 4K image is never copied
//!   (the generic capture copies all 33 MB of every frame into a new buffer first);
//! * the zone colors reach the engine through a [`Mailbox`] (buffers swapped, no allocation);
//! * stopping goes through a PipeWire channel, so it works even when the screen is static.

use std::io::Cursor;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lumiflow_core::colors::Rgbf;
use lumiflow_core::{FrameSource, FrameView, Mailbox, Pacer, Sampler};
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};

/// Where the portal's restore token is kept: with it, the screen chosen once is shared again
/// without asking (until the user picks another one or the desktop forgets it).
static TOKEN_FILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_token_file(path: std::path::PathBuf) {
    let _ = TOKEN_FILE.set(path);
}

pub fn token_file() -> Option<&'static std::path::PathBuf> {
    TOKEN_FILE.get()
}

/// Error returned when the user closes the portal's screen choice.
pub const CANCELLED: &str = "screen sharing was cancelled";

pub struct PwSource {
    fps: f32,
    sampler: Option<Sampler>,
    mailbox: Mailbox,
    quit: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl PwSource {
    pub fn new() -> Self {
        PwSource {
            fps: 30.0,
            sampler: None,
            mailbox: Mailbox::new(),
            quit: None,
            thread: None,
        }
    }
}

/// Ask the desktop portal which screen to share; returns the PipeWire node and connection.
fn portal() -> Result<(u32, std::os::fd::OwnedFd), String> {
    use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
    use ashpd::desktop::PersistMode;
    use ashpd::WindowIdentifier;
    pollster::block_on(async {
        let proxy = Screencast::new().await.map_err(|e| e.to_string())?;
        let session = proxy.create_session().await.map_err(|e| e.to_string())?;
        // the screen chosen last time, if the desktop gave us a token for it
        let saved = TOKEN_FILE
            .get()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        proxy
            .select_sources(
                &session,
                CursorMode::Hidden,
                SourceType::Monitor.into(),
                false,
                saved.as_deref(),
                PersistMode::ExplicitlyRevoked,
            )
            .await
            .map_err(|e| e.to_string())?;
        let streams = proxy
            .start(&session, &WindowIdentifier::default())
            .await
            .map_err(|e| e.to_string())?
            .response()
            .map_err(|e| {
                let msg = e.to_string();
                if msg.to_lowercase().contains("cancel") {
                    CANCELLED.to_string()
                } else {
                    msg
                }
            })?;
        // a token is single-use: keep the new one for next time
        if let (Some(path), Some(token)) = (TOKEN_FILE.get(), streams.restore_token()) {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, token);
        }
        let node = streams
            .streams()
            .first()
            .ok_or("no screen was shared")?
            .pipe_wire_node_id();
        let fd = proxy
            .open_pipe_wire_remote(&session)
            .await
            .map_err(|e| e.to_string())?;
        // the session must stay alive while we capture: leak it on purpose (one per run)
        std::mem::forget(session);
        Ok((node, fd))
    })
}

struct Ud {
    info: VideoInfoRaw,
    pacer: Pacer,
    sampler: Sampler,
    /// colors being filled; swapped with the mailbox's buffer when posted
    scratch: Vec<Rgbf>,
    mailbox: Mailbox,
    /// set once we reported buffers we cannot read (GPU-only), to report it only once
    unreadable: bool,
}

fn run_loop(
    node: u32,
    fd: std::os::fd::OwnedFd,
    fps: f32,
    sampler: Sampler,
    mailbox: Mailbox,
    quit_rx: pw::channel::Receiver<()>,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    let mailbox_err = mailbox.clone();
    let ready_err = ready.clone();
    let pacer = Pacer::new(fps);
    let fps = fps.round().clamp(1.0, 60.0) as u32;
    let go = move || -> Result<(), String> {
        pw::init();
        let mainloop = pw::main_loop::MainLoop::new(None).map_err(|e| e.to_string())?;
        let context = pw::context::Context::new(&mainloop).map_err(|e| e.to_string())?;
        let core = context.connect_fd(fd, None).map_err(|e| e.to_string())?;
        let stream = pw::stream::Stream::new(
            &core,
            "lumiflow",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )
        .map_err(|e| e.to_string())?;

        let ml = mainloop.clone();
        let _quit = quit_rx.attach(mainloop.loop_(), move |_| ml.quit());

        let ud = Ud {
            info: Default::default(),
            pacer,
            sampler,
            scratch: Vec::new(),
            mailbox,
            unreadable: false,
        };
        let _listener = stream
            .add_local_listener_with_user_data(ud)
            .param_changed(|_, ud, id, param| {
                let Some(param) = param else { return };
                if id != spa::param::ParamType::Format.as_raw() {
                    return;
                }
                let _ = ud.info.parse(param);
            })
            .process(|stream, ud| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                // Not due: give the buffer back untouched.
                if !ud.pacer.due(Instant::now()) {
                    return;
                }
                let (w, h) = (
                    ud.info.size().width as usize,
                    ud.info.size().height as usize,
                );
                let off = match ud.info.format() {
                    VideoFormat::BGRx | VideoFormat::BGRA => [2, 1, 0],
                    VideoFormat::RGBx | VideoFormat::RGBA => [0, 1, 2],
                    VideoFormat::xBGR | VideoFormat::ABGR => [3, 2, 1],
                    VideoFormat::xRGB | VideoFormat::ARGB => [1, 2, 3],
                    _ => return,
                };
                let datas = buffer.datas_mut();
                let Some(d) = datas.first_mut() else { return };
                let (stride, offset) = (d.chunk().stride(), d.chunk().offset() as usize);
                if stride <= 0 {
                    return; // bottom-up images: not produced by desktop compositors
                }
                let Some(bytes) = d.data() else {
                    // GPU-only buffer (DMA-BUF) that PipeWire could not map: say it instead of
                    // silently showing nothing.
                    if !ud.unreadable {
                        ud.unreadable = true;
                        ud.mailbox
                            .fail("the compositor sent GPU-only frames (DMA-BUF)");
                    }
                    return;
                };
                let Some(bytes) = bytes.get(offset..) else {
                    return;
                };
                let view = FrameView {
                    data: bytes,
                    width: w,
                    height: h,
                    stride: stride as usize,
                    bpp: 4,
                    rgb: off,
                };
                if ud.sampler.sample(&view, &mut ud.scratch) {
                    ud.mailbox.post(&mut ud.scratch);
                }
            })
            .register()
            .map_err(|e| e.to_string())?;

        // Accept the common 32-bit formats.
        let obj = spa::pod::object!(
            spa::utils::SpaTypes::ObjectParamFormat,
            spa::param::ParamType::EnumFormat,
            spa::pod::property!(
                spa::param::format::FormatProperties::MediaType,
                Id,
                spa::param::format::MediaType::Video
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::MediaSubtype,
                Id,
                spa::param::format::MediaSubtype::Raw
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoFormat,
                Choice,
                Enum,
                Id,
                VideoFormat::BGRx,
                VideoFormat::BGRx,
                VideoFormat::BGRA,
                VideoFormat::RGBx,
                VideoFormat::RGBA,
                VideoFormat::xBGR,
                VideoFormat::xRGB
            ),
            // Any size, but no more frames than we process: the compositor then renders and
            // copies 30-60 frames/s instead of the screen's 144-240.
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoFramerate,
                Choice,
                Range,
                Fraction,
                spa::utils::Fraction { num: fps, denom: 1 },
                spa::utils::Fraction { num: 0, denom: 1 },
                spa::utils::Fraction { num: fps, denom: 1 }
            ),
            spa::pod::property!(
                spa::param::format::FormatProperties::VideoMaxFramerate,
                Choice,
                Range,
                Fraction,
                spa::utils::Fraction { num: fps, denom: 1 },
                spa::utils::Fraction { num: 1, denom: 1 },
                spa::utils::Fraction { num: fps, denom: 1 }
            ),
        );
        let bytes: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
            Cursor::new(Vec::new()),
            &spa::pod::Value::Object(obj),
        )
        .map_err(|e| format!("{e:?}"))?
        .0
        .into_inner();
        let mut params = [spa::pod::Pod::from_bytes(&bytes).ok_or("bad format pod")?];
        stream
            .connect(
                spa::utils::Direction::Input,
                Some(node),
                pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
                &mut params,
            )
            .map_err(|e| e.to_string())?;

        let _ = ready.send(Ok(()));
        mainloop.run();
        Ok(())
    };
    if let Err(e) = go() {
        let _ = ready_err.send(Err(e.clone()));
        mailbox_err.fail(e);
    }
}

impl FrameSource for PwSource {
    fn configure(&mut self, fps: f32, sampler: Sampler) {
        self.fps = fps.clamp(1.0, 60.0);
        self.sampler = Some(sampler);
    }

    fn start(&mut self) -> Result<(), String> {
        let sampler = self.sampler.clone().ok_or("capture not configured")?;
        let (node, fd) = portal()?;
        let (quit_tx, quit_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (mailbox, fps) = (self.mailbox.clone(), self.fps);
        self.thread = Some(thread::spawn(move || {
            run_loop(node, fd, fps, sampler, mailbox, quit_rx, ready_tx)
        }));
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {
                self.quit = Some(quit_tx);
                Ok(())
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err("PipeWire did not answer".into()),
        }
    }

    fn frame(&mut self, out: &mut Vec<Rgbf>, timeout: Duration) -> Result<bool, String> {
        self.mailbox.take(out, timeout)
    }

    fn backend(&self) -> &'static str {
        "pipewire"
    }

    fn stop(&mut self) {
        if let Some(q) = self.quit.take() {
            let _ = q.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
