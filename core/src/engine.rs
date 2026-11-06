//! The sync engine: runs in its own thread, reads frames, sends colors, reports its state.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::colors::{adjust, smooth_step, to_hex, to_u8, Look, Rgbf};
use crate::drivers::{Driver, Led};
use crate::settings::Settings;
use crate::zones::{build_zones, reorder, scale_layout, zone_average, H, W};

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

/// Where frames come from (Wayland portal, Windows capture...). `frame` must return a `W`x`H`
/// RGB buffer (see [`crate::zones::downscale`]), waiting at most ~0.5 s; `Ok(None)` = nothing new yet.
pub trait FrameSource: Send {
    /// Called before `start` with the wanted processing rate, so the source can skip the costly
    /// image reduction for frames that would be dropped anyway.
    fn configure(&mut self, _fps: f32) {}
    fn start(&mut self) -> Result<(), String>;
    fn frame(&mut self) -> Result<Option<Vec<u8>>, String>;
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
    pub colors: Vec<String>,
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

fn edges(layout: [usize; 4], reverse: bool, rotate: usize) -> Vec<Led> {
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
    reorder(&colors, reverse, rotate)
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
    let leds = if settings.leds == 0 {
        info.default_leds
    } else {
        settings.leds
    }
    .clamp(1, info.max_leds) as usize;
    let layout = scale_layout(settings.layout.map(|v| v as usize), leds);
    set(shared, |s| s.leds = leds as u32);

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
        src.configure(settings.fps);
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
            &edges(layout, settings.reverse, settings.rotate as usize),
            stop,
            shared,
        ),
        Mode::Sync => sync_loop(
            driver.as_mut(),
            source.as_mut().unwrap().as_mut(),
            &settings,
            layout,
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
    let hexes: Vec<String> = colors.iter().map(|c| to_hex(*c)).collect();
    while !stop.load(Ordering::SeqCst) {
        send(driver, colors, &mut warned, shared);
        set(shared, |s| {
            s.colors = hexes.clone();
            s.fps = 0.0;
        });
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
    layout: [usize; 4],
    stop: &AtomicBool,
    shared: &Mutex<Shared>,
) {
    let zones = reorder(
        &build_zones(layout, f64::from(cfg.depth)),
        cfg.reverse,
        cfg.rotate as usize,
    );
    let n: usize = layout.iter().sum();
    let interval = Duration::from_secs_f32(1.0 / cfg.fps.max(1.0));
    let look = Look {
        black: cfg.black,
        gamma: cfg.gamma,
        warmth: cfg.warmth,
    };
    let mut cur: Option<Vec<Rgbf>> = None;
    let mut sent: Option<Vec<Led>> = None;
    let mut warned = false;
    let (mut last_proc, mut last_send, mut last_emit) =
        (Instant::now(), Instant::now(), Instant::now());
    let (mut frames, mut fps, mut fps_t) = (0u32, 0.0f32, Instant::now());

    while !stop.load(Ordering::SeqCst) {
        let data = match source.frame() {
            Ok(Some(d)) if d.len() >= W * H * 3 => d,
            Ok(_) => continue,
            Err(e) => return fail(shared, "runtime", e),
        };
        let now = Instant::now();
        if now.duration_since(last_proc) < interval {
            continue;
        }
        last_proc = now;
        frames += 1;

        let targets: Vec<Rgbf> = if cfg.single {
            let px = (W * H) as f32;
            let sum = data.chunks_exact(3).fold([0f32; 3], |a, p| {
                [
                    a[0] + f32::from(p[0]),
                    a[1] + f32::from(p[1]),
                    a[2] + f32::from(p[2]),
                ]
            });
            vec![[sum[0] / px, sum[1] / px, sum[2] / px]]
        } else {
            zones.iter().map(|z| zone_average(&data, z)).collect()
        };
        let targets: Vec<Rgbf> = targets
            .into_iter()
            .map(|t| adjust(look.apply(t), cfg.saturation, cfg.gain, cfg.brightness))
            .collect();
        let next = match &cur {
            None => targets,
            Some(c) => smooth_step(c, &targets, cfg.smooth, cfg.attack),
        };
        let frame: Vec<Led> = next.iter().map(|c| to_u8(*c)).collect();
        cur = Some(next);

        // Send only when something changed visibly, plus a keep-alive every second
        let changed = sent.as_ref().is_none_or(|s| {
            frame
                .iter()
                .zip(s)
                .any(|(f, s)| (0..3).any(|i| f[i].abs_diff(s[i]) >= 2))
        });
        if changed || now.duration_since(last_send) > Duration::from_secs(1) {
            if cfg.single {
                match driver.send_single(frame[0]) {
                    Some(Err(e)) => warn_once(e.to_string(), &mut warned, shared),
                    Some(Ok(())) => {}
                    None => send(driver, &vec![frame[0]; n], &mut warned, shared),
                }
            } else {
                send(driver, &frame, &mut warned, shared);
            }
            sent = Some(frame.clone());
            last_send = now;
        }

        if now.duration_since(last_emit) >= Duration::from_millis(100) {
            if now.duration_since(fps_t) >= Duration::from_secs(1) {
                fps = frames as f32 / now.duration_since(fps_t).as_secs_f32();
                frames = 0;
                fps_t = now;
            }
            let shown: Vec<String> = if cfg.single {
                vec![to_hex(frame[0]); n]
            } else {
                frame.iter().map(|c| to_hex(*c)).collect()
            };
            set(shared, |s| {
                s.colors = shown;
                s.fps = (fps * 10.0).round() / 10.0;
            });
            last_emit = now;
        }
    }
}

/// A synthetic moving rainbow, for tests and demos.
pub struct FakeSource {
    t0: Option<Instant>,
}

impl FakeSource {
    pub fn new() -> Self {
        FakeSource { t0: None }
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

    fn start(&mut self) -> Result<(), String> {
        self.t0 = Some(Instant::now());
        Ok(())
    }

    fn frame(&mut self) -> Result<Option<Vec<u8>>, String> {
        thread::sleep(Duration::from_millis(16));
        let t = self.t0.map_or(0.0, |t| t.elapsed().as_secs_f32());
        let mut out = vec![0u8; W * H * 3];
        for x in 0..W {
            let (r, g, b) = hsv((x as f32 / W as f32 + t * 0.15).rem_euclid(1.0));
            for y in 0..H {
                let i = (y * W + x) * 3;
                out[i] = (r * 200.0) as u8;
                out[i + 1] = (g * 200.0) as u8;
                out[i + 2] = (b * 200.0) as u8;
            }
        }
        Ok(Some(out))
    }
}
