//! Direct PipeWire screen capture (Linux, feature `pw-direct`).
//!
//! UNTESTED: written without being able to compile against the `pipewire` / `ashpd` crates.
//! Enabled only with `--features pw-direct`; the default build keeps using `scap`.
//!
//! Design (why it is lighter than the generic capture):
//! * the PipeWire loop runs in its own thread, which is the only one touching frames;
//! * a frame is only read when it is due (`min_gap`), straight from the mapped buffer: we sample
//!   the few pixels the zones need, the full image is never copied;
//! * stopping goes through a PipeWire channel, so it works even when the screen is static.

use std::io::Cursor;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lumiflow_core::zones::downscale_at;
use lumiflow_core::FrameSource;
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};

#[derive(Default)]
struct Slot {
    frame: Option<Vec<u8>>,
    error: Option<String>,
}

type Shared = Arc<(Mutex<Slot>, Condvar)>;

pub struct PwSource {
    min_gap: Duration,
    slot: Shared,
    quit: Option<pw::channel::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl PwSource {
    pub fn new() -> Self {
        PwSource {
            min_gap: Duration::from_millis(33),
            slot: Arc::new((Mutex::new(Slot::default()), Condvar::new())),
            quit: None,
            thread: None,
        }
    }
}

/// Ask the desktop portal which screen to share; returns the PipeWire node and connection.
fn portal() -> Result<(u32, std::os::fd::OwnedFd), String> {
    use ashpd::desktop::screencast::{CursorMode, PersistMode, Screencast, SourceType};
    pollster::block_on(async {
        let proxy = Screencast::new().await.map_err(|e| e.to_string())?;
        let session = proxy.create_session().await.map_err(|e| e.to_string())?;
        proxy
            .select_sources(
                &session,
                CursorMode::Hidden,
                SourceType::Monitor.into(),
                false,
                None,
                PersistMode::DoNot,
            )
            .await
            .map_err(|e| e.to_string())?;
        let streams = proxy
            .start(&session, None)
            .await
            .map_err(|e| e.to_string())?
            .response()
            .map_err(|e| e.to_string())?;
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
    min_gap: Duration,
    last: Option<Instant>,
    slot: Shared,
}

fn run_loop(
    node: u32,
    fd: std::os::fd::OwnedFd,
    min_gap: Duration,
    slot: Shared,
    quit_rx: pw::channel::Receiver<()>,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    let slot_err = slot.clone();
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
            min_gap,
            last: None,
            slot,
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
                // Not due yet: give the buffer back untouched.
                let now = Instant::now();
                if ud
                    .last
                    .map_or(false, |t| now.duration_since(t) < ud.min_gap)
                {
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
                let stride = d.chunk().stride() as usize;
                // Padded rows are not handled by `downscale_at`: skip such frames rather than lie.
                if stride != w * 4 {
                    return;
                }
                let Some(bytes) = d.data() else { return };
                if let Some(small) = downscale_at(bytes, w, h, 4, off) {
                    ud.last = Some(now);
                    let (lock, cv) = &*ud.slot;
                    lock.lock().unwrap().frame = Some(small);
                    cv.notify_one();
                }
            })
            .register()
            .map_err(|e| e.to_string())?;

        // Accept the common 32-bit formats at any size and rate.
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
        let _ = ready.send(Err(e.clone()));
        let (lock, cv) = &*slot_err;
        lock.lock().unwrap().error = Some(e);
        cv.notify_one();
    }
}

impl FrameSource for PwSource {
    fn configure(&mut self, fps: f32) {
        self.min_gap = Duration::from_secs_f32(1.0 / fps.clamp(1.0, 60.0));
    }

    fn start(&mut self) -> Result<(), String> {
        let (node, fd) = portal()?;
        let (quit_tx, quit_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (slot, gap) = (self.slot.clone(), self.min_gap);
        self.thread = Some(thread::spawn(move || {
            run_loop(node, fd, gap, slot, quit_rx, ready_tx)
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

    fn frame(&mut self) -> Result<Option<Vec<u8>>, String> {
        let (lock, cv) = &*self.slot;
        let mut g = lock.lock().unwrap();
        if g.frame.is_none() && g.error.is_none() {
            g = cv.wait_timeout(g, Duration::from_millis(500)).unwrap().0;
        }
        if let Some(e) = g.error.take() {
            return Err(e);
        }
        Ok(g.frame.take())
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
