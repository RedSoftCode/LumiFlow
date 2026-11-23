//! The sync engine: runs in its own thread, reads frames, sends colors, reports its state.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::colors::{adjust, smooth_toward, to_u8, Look, Rgbf};
use crate::drivers::{Driver, Led};
use crate::sampler::{FrameView, Sampler};
use crate::settings::{Settings, FPS};
use crate::zones::{arrange, fit_layout, scale_layout, zone_rects};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// follow the screen
    Sync,
    /// rainbow test: the first LED is white, then red to violet
    Rainbow,
    /// sides test: left red, top green, right blue, bottom yellow, dark to bright
    Edges,
}

impl Mode {
    pub fn parse(s: &str) -> Mode {
        match s {
            "rainbow" => Mode::Rainbow,
            "edges" => Mode::Edges,
            _ => Mode::Sync,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Sync => "sync",
            Mode::Rainbow => "rainbow",
            Mode::Edges => "edges",
        }
    }
}

/// Where frames come from (Wayland portal, Windows capture...). A source turns each frame into
/// zone colors itself, with the [`Sampler`] it is given: the frame can then be read in place, in
/// the capture callback, and never has to be copied.
pub trait FrameSource: Send {
    /// Called once before `start`: the processing rate, and the sampler that turns a frame into
    /// one color per zone. A source should not deliver more than `fps` frames per second (ideally
    /// it asks the compositor for no more) and drop extra frames before reading them.
    fn configure(&mut self, fps: f32, sampler: Sampler);
    fn start(&mut self) -> Result<(), String>;
    /// Wait at most `timeout` for a new frame and write its zone colors (0-255 sRGB, one per zone
    /// of the sampler) into `out`, reusing its memory. `Ok(false)`: nothing new yet.
    fn frame(&mut self, out: &mut Vec<Rgbf>, timeout: Duration) -> Result<bool, String>;
    fn stop(&mut self) {}
    /// Short name of the capture method actually in use (shown next to the version).
    fn backend(&self) -> &'static str {
        ""
    }
}

/// State shared with the window.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    /// stopped | starting | running | error
    pub state: String,
    /// machine-readable reason: capture, running, no_ip, capture_failed, runtime, net_warning...
    pub code: String,
    pub msg: String,
    pub mode: String,
    pub leds: u32,
    /// What the LEDs show right now (refreshed ~10 times per second).
    pub colors: Vec<Led>,
    pub fps: f32,
    pub backend: String,
}

pub struct Engine {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    handle: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(
        settings: Settings,
        mode: Mode,
        driver: Box<dyn Driver>,
        source: Option<Box<dyn FrameSource>>,
    ) -> Engine {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared {
            state: "starting".into(),
            code: "starting".into(),
            mode: mode.as_str().into(),
            ..Default::default()
        }));
        let (s2, sh2) = (stop.clone(), shared.clone());
        let handle = thread::spawn(move || run(settings, mode, driver, source, &s2, &sh2));
        Engine {
            stop,
            shared,
            handle: Some(handle),
        }
    }

    pub fn snapshot(&self) -> Shared {
        self.shared.lock().unwrap().clone()
    }

    pub fn is_running(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Stop and wait (the strip is returned to its normal mode first).
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set(shared: &Mutex<Shared>, f: impl FnOnce(&mut Shared)) {
    f(&mut shared.lock().unwrap());
}

fn fail(shared: &Mutex<Shared>, code: &str, msg: String) {
    set(shared, |s| {
        s.state = "error".into();
        s.code = code.into();
        s.msg = msg;
        s.colors.clear();
    });
}

fn rainbow(n: usize) -> Vec<Led> {
    let mut out = vec![[255, 255, 255]];
    for i in 1..n {
        let h = 0.85 * i as f32 / (n - 1).max(1) as f32;
        let (r, g, b) = hsv(h);
        out.push([(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]);
    }
    out.truncate(n);
    out
}

fn hsv(h: f32) -> (f32, f32, f32) {
    // full saturation and value
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (q, t) = (1.0 - f, f);
    match (i as i32).rem_euclid(6) {
        0 => (1.0, t, 0.0),
        1 => (q, 1.0, 0.0),
        2 => (0.0, 1.0, t),
        3 => (0.0, q, 1.0),
        4 => (t, 0.0, 1.0),
        _ => (1.0, 0.0, q),
    }
}

fn edges(layout: [usize; 4], s: &Settings) -> Vec<Led> {
    let base: [[f32; 3]; 4] = [
        [255.0, 0.0, 0.0],
        [0.0, 255.0, 0.0],
        [0.0, 80.0, 255.0],
        [255.0, 200.0, 0.0],
    ];
    let mut colors = Vec::new();
    for (b, n) in base.iter().zip(layout) {
        for j in 0..n {
            let k = 0.2 + 0.8 * (j as f32 / (n.max(2) - 1) as f32);
            colors.push([(b[0] * k) as u8, (b[1] * k) as u8, (b[2] * k) as u8]);
        }
    }
    arrange(&colors, layout, s.corner, s.reverse, s.rotate as usize)
}

fn send(driver: &mut dyn Driver, frame: &[Led], warned: &mut bool, shared: &Mutex<Shared>) {
    if let Err(e) = driver.send(frame) {
        warn_once(e.to_string(), warned, shared);
    }
}

fn warn_once(msg: String, warned: &mut bool, shared: &Mutex<Shared>) {
    if !*warned {
        *warned = true;
        set(shared, |s| {
            s.code = "net_warning".into();
            s.msg = msg;
        });
    }
}

fn run(
    settings: Settings,
    mode: Mode,
    mut driver: Box<dyn Driver>,
    mut source: Option<Box<dyn FrameSource>>,
    stop: &AtomicBool,
    shared: &Mutex<Shared>,
) {
    let info = driver.info();
    // The processing rate depends on the light (wired strips can follow faster than Wi-Fi ones).
    let mut settings = settings;
    settings.fps = info.fps as f32;
    let declared = if settings.leds == 0 {
        info.default_leds
    } else {
        settings.leds
    }
    .clamp(1, info.max_leds) as usize;
    let manual = fit_layout(settings.layout.map(|v| v as usize), declared);
    // Manual layout: exactly the LEDs given per side; those left over stay off (not sent).
    let (layout, leds) = if settings.layout_manual && manual.iter().sum::<usize>() > 0 {
        (manual, manual.iter().sum())
    } else {
        (
            scale_layout(settings.layout.map(|v| v as usize), declared),
            declared,
        )
    };
    set(shared, |s| s.leds = leds as u32);
    // tell the light where each LED sits around the screen (used by the bridge)
    let ids: Vec<usize> = (0..leds).collect();
    driver.set_layout(
        &arrange(&ids, layout, settings.corner, settings.reverse, settings.rotate as usize),
        layout,
    );

    let mut captured = false;
    if mode == Mode::Sync {
        let Some(src) = source.as_mut() else {
            return fail(
                shared,
                "capture_failed",
                "no screen capture available".into(),
            );
        };
        set(shared, |s| s.code = "capture".into());
        let rects = if settings.single {
            vec![[0.0, 0.0, 1.0, 1.0]]
        } else {
            arrange(
                &zone_rects(layout, settings.depth),
                layout,
                settings.corner,
                settings.reverse,
                settings.rotate as usize,
            )
        };
        src.configure(settings.fps, Sampler::new(rects));
        if let Err(e) = src.start() {
            return fail(shared, "capture_failed", e);
        }
        captured = true;
        let name = src.backend().to_string();
        set(shared, |s| s.backend = name);
    }
    if let Err(e) = driver.start() {
        if captured {
            source.as_mut().unwrap().stop();
        }
        return fail(shared, "runtime", e.to_string());
    }
    set(shared, |s| {
        s.state = "running".into();
        s.code = "running".into();
    });

    match mode {
        Mode::Rainbow => static_loop(driver.as_mut(), &rainbow(leds), stop, shared),
        Mode::Edges => static_loop(
            driver.as_mut(),
            &edges(layout, &settings),
            stop,
            shared,
        ),
        Mode::Sync => sync_loop(
            driver.as_mut(),
            source.as_mut().unwrap().as_mut(),
            &settings,
            leds,
            stop,
            shared,
        ),
    }

    if captured {
        source.as_mut().unwrap().stop();
    }
    driver.stop(settings.off_on_exit);
    set(shared, |s| {
        if s.state != "error" {
            s.state = "stopped".into();
            s.code = "stopped".into();
        }
        s.colors.clear();
    });
}

fn static_loop(driver: &mut dyn Driver, colors: &[Led], stop: &AtomicBool, shared: &Mutex<Shared>) {
    let mut warned = false;
    set(shared, |s| {
        s.colors = colors.to_vec();
        s.fps = 0.0;
    });
    while !stop.load(Ordering::SeqCst) {
        send(driver, colors, &mut warned, shared);
        for _ in 0..5 {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn sync_loop(
    driver: &mut dyn Driver,
    source: &mut dyn FrameSource,
    cfg: &Settings,
    leds: usize,
    stop: &AtomicBool,
    shared: &Mutex<Shared>,
) {
    let interval = Duration::from_secs_f32(1.0 / cfg.fps.max(1.0));
    let look = Look {
        black: cfg.black,
        gamma: cfg.gamma,
        warmth: cfg.warmth,
    };
    // Every buffer is allocated once: the loop itself never allocates.
    let mut fresh: Vec<Rgbf> = Vec::new(); // zone colors of the latest frame
    let mut targets: Vec<Rgbf> = Vec::new(); // the same after the user's color settings
    let mut cur: Vec<Rgbf> = Vec::new(); // what the LEDs show (smoothed toward `targets`)
    let mut frame: Vec<Led> = vec![[0; 3]; leds];
    let mut sent: Vec<Led> = Vec::with_capacity(leds);
    let mut settled = true;
    let mut warned = false;
    let (mut last_step, mut last_send, mut last_emit) =
        (Instant::now(), Instant::now(), Instant::now());
    let (mut frames, mut fps, mut fps_t) = (0u32, 0.0f32, Instant::now());

    while !stop.load(Ordering::SeqCst) {
        // Waiting for a frame is the idle state. While the LEDs are still fading toward their
        // target, wake up in time for the next step anyway: a still screen sends no frames.
        let wait = if settled {
            Duration::from_millis(250)
        } else {
            interval.mul_f32(1.5)
        };
        let got = match source.frame(&mut fresh, wait) {
            Ok(got) => got,
            Err(e) => return fail(shared, "runtime", e),
        };
        let now = Instant::now();
        if got {
            frames += 1;
            targets.clear();
            targets.extend(
                fresh
                    .iter()
                    .map(|&c| adjust(look.apply(c), cfg.saturation, cfg.gain, cfg.brightness)),
            );
            if cur.len() != targets.len() {
                cur.clone_from(&targets); // first frame: show it at once
            }
            if settled {
                // after a pause, the next step is one frame long (not the whole pause)
                last_step = now.checked_sub(interval).unwrap_or(now);
            }
            settled = false;
        }
        if cur.is_empty() {
            continue; // no frame yet
        }
        if !settled {
            let steps = now.duration_since(last_step).as_secs_f32().min(0.25) * FPS;
            last_step = now;
            settled = smooth_toward(&mut cur, &targets, cfg.smooth, cfg.attack, steps);
            if cfg.single {
                frame.fill(to_u8(cur[0]));
            } else {
                for (f, c) in frame.iter_mut().zip(&cur) {
                    *f = to_u8(*c);
                }
            }
        }

        // Send only when something changed visibly, plus a keep-alive every second (network
        // lights go back to their own effect when the stream stops).
        let changed = sent.len() != frame.len()
            || frame
                .iter()
                .zip(&sent)
                .any(|(f, s)| (0..3).any(|i| f[i].abs_diff(s[i]) >= 2));
        if changed || now.duration_since(last_send) >= Duration::from_secs(1) {
            if cfg.single {
                match driver.send_single(frame[0]) {
                    Some(Err(e)) => warn_once(e.to_string(), &mut warned, shared),
                    Some(Ok(())) => {}
                    None => send(driver, &frame, &mut warned, shared),
                }
            } else {
                send(driver, &frame, &mut warned, shared);
            }
            sent.clone_from(&frame);
            last_send = now;
        }

        if now.duration_since(last_emit) >= Duration::from_millis(100) {
            if now.duration_since(fps_t) >= Duration::from_millis(500) {
                fps = frames as f32 / now.duration_since(fps_t).as_secs_f32();
                frames = 0;
                fps_t = now;
            }
            set(shared, |s| {
                s.colors.clone_from(&frame);
                s.fps = (fps * 10.0).round() / 10.0;
            });
            last_emit = now;
        }
    }
}

/// A synthetic moving rainbow on a small fake screen, for tests and demos.
pub struct FakeSource {
    t0: Instant,
    next: Instant,
    gap: Duration,
    sampler: Option<Sampler>,
    img: Vec<u8>,
}

const FAKE_W: usize = 192;
const FAKE_H: usize = 108;

impl FakeSource {
    pub fn new() -> Self {
        FakeSource {
            t0: Instant::now(),
            next: Instant::now(),
            gap: Duration::from_millis(16),
            sampler: None,
            img: Vec::new(),
        }
    }
}

impl Default for FakeSource {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameSource for FakeSource {
    fn backend(&self) -> &'static str {
        "demo"
    }

    fn configure(&mut self, fps: f32, sampler: Sampler) {
        self.gap = Duration::from_secs_f32(1.0 / fps.clamp(1.0, 240.0));
        self.sampler = Some(sampler);
    }

    fn start(&mut self) -> Result<(), String> {
        self.t0 = Instant::now();
        self.next = self.t0;
        self.img = vec![0u8; FAKE_W * FAKE_H * 3];
        Ok(())
    }

    fn frame(&mut self, out: &mut Vec<Rgbf>, timeout: Duration) -> Result<bool, String> {
        // behaves like a screen refreshing `fps` times per second
        let now = Instant::now();
        if now < self.next {
            let wait = self.next - now;
            if wait > timeout {
                thread::sleep(timeout);
                return Ok(false);
            }
            thread::sleep(wait);
        }
        self.next = (self.next + self.gap).max(Instant::now());
        let t = self.t0.elapsed().as_secs_f32();
        for x in 0..FAKE_W {
            let (r, g, b) = hsv((x as f32 / FAKE_W as f32 + t * 0.15).rem_euclid(1.0));
            let px = [(r * 200.0) as u8, (g * 200.0) as u8, (b * 200.0) as u8];
            for y in 0..FAKE_H {
                let i = (y * FAKE_W + x) * 3;
                self.img[i..i + 3].copy_from_slice(&px);
            }
        }
        let sampler = self.sampler.as_mut().ok_or("capture not configured")?;
        Ok(sampler.sample(
            &FrameView::packed(&self.img, FAKE_W, FAKE_H, 3, [0, 1, 2]),
            out,
        ))
    }
}
