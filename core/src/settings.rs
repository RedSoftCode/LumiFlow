//! User settings. Field names match the Python version's `config.json`, so both read the same file.

/// Processing rate is imposed: 30 images/s looks the same as 60 for ambient light and costs far
/// less while gaming.
pub const FPS: f32 = 30.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub driver: String,
    pub ip: String,
    /// IP address of a Lumiflow bridge that also gets the screen (radio lamps); "" = none
    pub bridge: String,
    /// 0 = the driver's default LED count
    pub leds: u32,
    /// left, top, right, bottom: relative proportions, or exact LED counts when `layout_manual`
    pub layout: [u32; 4],
    pub layout_manual: bool,
    /// where the strip starts, seen from the front: 0 bottom-left, 1 top-left, 2 top-right,
    /// 3 bottom-right. It then runs clockwise, or counterclockwise if `reverse`.
    pub corner: u32,
    /// thickness of the screen border that is analysed (0.05-0.5)
    pub depth: f32,
    pub reverse: bool,
    pub rotate: u32,
    /// kept for the config file; always forced to [`FPS`]
    pub fps: f32,
    /// release smoothing: 1 = none, lower = softer
    pub smooth: f32,
    /// speed when a zone gets brighter
    pub attack: f32,
    pub saturation: f32,
    pub gain: f32,
    pub brightness: f32,
    /// black level 0-60 (0 = off): dark scenes stay dark
    pub black: f32,
    /// 0.5-3, 1 = neutral
    pub gamma: f32,
    /// -1 cool .. +1 warm, 0 = neutral
    pub warmth: f32,
    /// one color for the whole strip
    pub single: bool,
    pub off_on_exit: bool,
    /// start syncing when the app opens
    pub autostart: bool,
    /// open the app (in the tray) when the session starts
    pub login: bool,
    pub preset: String,
    /// "" = follow the system
    pub lang: String,
    /// what the window's close button does: ask | hide | quit
    pub close_action: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            driver: "govee".into(),
            ip: String::new(),
            bridge: String::new(),
            leds: 0,
            layout: [3, 5, 3, 4],
            layout_manual: false,
            corner: 0,
            depth: 0.15,
            reverse: false,
            rotate: 0,
            fps: FPS,
            smooth: 1.0,
            attack: 0.85,
            saturation: 1.3,
            gain: 1.0,
            brightness: 100.0,
            black: 0.0,
            gamma: 1.0,
            warmth: 0.0,
            single: false,
            off_on_exit: false,
            autostart: false,
            login: false,
            preset: "responsive".into(),
            lang: String::new(),
            close_action: "ask".into(),
        }
    }
}

/// (name, smooth, attack, fps)
pub const PRESETS: [(&str, f32, f32, f32); 3] = [
    ("responsive", 1.0, 1.0, FPS),
    ("balanced", 0.7, 0.9, FPS),
    ("soft", 0.35, 0.6, FPS),
];

impl Settings {
    /// Force every value into its sane range (after loading a file or receiving UI input).
    pub fn clamp(&mut self) {
        self.fps = FPS;
        self.smooth = self.smooth.clamp(0.05, 1.0);
        self.attack = self.attack.clamp(0.05, 1.0);
        self.saturation = self.saturation.clamp(0.0, 3.0);
        self.gain = self.gain.clamp(0.1, 3.0);
        self.brightness = self.brightness.clamp(1.0, 100.0);
        self.black = self.black.clamp(0.0, 60.0);
        self.gamma = self.gamma.clamp(0.5, 3.0);
        self.warmth = self.warmth.clamp(-1.0, 1.0);
        self.depth = self.depth.clamp(0.05, 0.5);
        self.leds = self.leds.min(1000);
        self.rotate = self.rotate.min(1000);
        self.corner %= 4;
        for v in &mut self.layout {
            *v = (*v).min(1000);
        }
        if self.layout.iter().sum::<u32>() == 0 {
            self.layout = [3, 5, 3, 4];
        }
        if !matches!(self.close_action.as_str(), "ask" | "hide" | "quit") {
            self.close_action = "ask".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_fixes_bad_values() {
        let mut s = Settings {
            fps: 9999.0,
            brightness: 0.0,
            layout: [0; 4],
            close_action: "x".into(),
            ..Default::default()
        };
        s.clamp();
        assert_eq!((s.fps, s.brightness), (FPS, 1.0));
        assert_eq!(s.layout, [3, 5, 3, 4]);
        assert_eq!(s.close_action, "ask");
    }
}
