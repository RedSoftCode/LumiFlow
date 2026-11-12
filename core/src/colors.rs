//! Color maths: tone adjustment and temporal smoothing.

pub type Rgbf = [f32; 3];

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let v = maxc;
    if minc == maxc {
        return (0.0, 0.0, v);
    }
    let span = maxc - minc;
    let s = span / maxc;
    let (rc, gc, bc) = ((maxc - r) / span, (maxc - g) / span, (maxc - b) / span);
    let h = if r == maxc {
        bc - gc
    } else if g == maxc {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    ((h / 6.0).rem_euclid(1.0), s, v)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    if s == 0.0 {
        return (v, v, v);
    }
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match (i as i32).rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// Apply saturation / image gain / master brightness (1-100) to a 0-255 color.
pub fn adjust(rgb: Rgbf, saturation: f32, gain: f32, brightness: f32) -> Rgbf {
    let (h, s, v) = rgb_to_hsv(rgb[0] / 255.0, rgb[1] / 255.0, rgb[2] / 255.0);
    let (r, g, b) = hsv_to_rgb(h, (s * saturation).min(1.0), (v * gain).min(1.0));
    let k = 255.0 * brightness / 100.0;
    [r * k, g * k, b * k]
}

/// Final "look" of the light, applied to each zone color before saturation/brightness.
/// Defaults are neutral (the color is returned unchanged).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// 0-255 input level below which a channel is switched off (with a soft ramp above it), so
    /// dark scenes and letterbox bars do not glow grey.
    pub black: f32,
    /// 1 = linear; above 1 darkens mid-tones (more contrast), below 1 lightens them.
    pub gamma: f32,
    /// -1 (cooler, less red) .. +1 (warmer, less blue)
    pub warmth: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            black: 0.0,
            gamma: 1.0,
            warmth: 0.0,
        }
    }
}

impl Look {
    pub fn is_neutral(&self) -> bool {
        *self == Look::default()
    }

    pub fn apply(&self, c: Rgbf) -> Rgbf {
        if self.is_neutral() {
            return c;
        }
        let gains = [
            1.0 - 0.25 * (-self.warmth).max(0.0),
            1.0 - 0.10 * self.warmth.abs(),
            1.0 - 0.35 * self.warmth.max(0.0),
        ];
        let mut out = c;
        for i in 0..3 {
            let mut v = c[i];
            if self.black > 0.0 {
                v = ((v - self.black) / (255.0 - self.black)).max(0.0) * 255.0;
            }
            if (self.gamma - 1.0).abs() > f32::EPSILON {
                v = 255.0 * (v / 255.0).clamp(0.0, 1.0).powf(self.gamma);
            }
            out[i] = v * gains[i];
        }
        out
    }
}

pub fn luminance(c: Rgbf) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Adaptive smoothing. Small changes are smoothed with `release`; big changes (scene cuts,
/// flashes) follow almost instantly. When a zone gets brighter the strip follows at least at
/// `attack` speed; when it gets darker it falls at the gentler `release` speed (no flicker).
/// Both are in 0.05..=1 (1 = no smoothing).
pub fn smooth_step(cur: &[Rgbf], targets: &[Rgbf], release: f32, attack: f32) -> Vec<Rgbf> {
    cur.iter()
        .zip(targets)
        .map(|(c, t)| {
            let diff = (0..3).map(|i| (t[i] - c[i]).abs()).fold(0.0, f32::max);
            let mut k = (release + (diff / 128.0) * (1.0 - release)).min(1.0);
            if luminance(*t) > luminance(*c) + 2.0 {
                k = k.max(attack);
            }
            [
                c[0] + k * (t[0] - c[0]),
                c[1] + k * (t[1] - c[1]),
                c[2] + k * (t[2] - c[2]),
            ]
        })
        .collect()
}

/// [`smooth_step`] in place and independent of the frame rate: `steps` is the time elapsed since
/// the previous step, in 1/30 s units (the rate the presets were tuned at). A strip fed at 60
/// frames/s therefore moves as fast as one fed at 30, only more fluidly. Returns true once every
/// LED has reached its target (then nothing needs to be computed until the screen changes).
pub fn smooth_toward(
    cur: &mut [Rgbf],
    targets: &[Rgbf],
    release: f32,
    attack: f32,
    steps: f32,
) -> bool {
    let mut settled = true;
    for (c, t) in cur.iter_mut().zip(targets) {
        let diff = (0..3).map(|i| (t[i] - c[i]).abs()).fold(0.0, f32::max);
        if diff < 0.5 {
            *c = *t;
            continue;
        }
        let mut k = (release + (diff / 128.0) * (1.0 - release)).min(1.0);
        if luminance(*t) > luminance(*c) + 2.0 {
            k = k.max(attack);
        }
        if k < 1.0 {
            k = 1.0 - (1.0 - k).powf(steps.max(0.0));
        }
        for i in 0..3 {
            c[i] += k * (t[i] - c[i]);
        }
        if (0..3).all(|i| (t[i] - c[i]).abs() < 0.5) {
            *c = *t;
        } else {
            settled = false;
        }
    }
    settled
}

pub fn to_u8(c: Rgbf) -> [u8; 3] {
    let f = |v: f32| v.clamp(0.0, 255.0).round() as u8;
    [f(c[0]), f(c[1]), f(c[2])]
}

pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attack_is_faster_than_release() {
        let up = smooth_step(&[[0.0; 3]], &[[60.0; 3]], 0.3, 0.9)[0][0];
        let down = 60.0 - smooth_step(&[[60.0; 3]], &[[0.0; 3]], 0.3, 0.9)[0][0];
        assert!(up > down, "rise {up} should beat fall {down}");
    }

    #[test]
    fn no_smoothing_reaches_target() {
        let out = smooth_step(&[[0.0; 3]], &[[100.0, 50.0, 0.0]], 1.0, 1.0);
        assert_eq!(out[0], [100.0, 50.0, 0.0]);
    }

    #[test]
    fn matches_the_python_reference_values() {
        // Same numbers as the Python tests: rise 0 -> 60 with (0.5, 0.85) gives 51, fall gives 15.9
        let up = smooth_step(&[[0.0; 3]], &[[60.0; 3]], 0.5, 0.85)[0][0];
        let down = smooth_step(&[[60.0; 3]], &[[0.0; 3]], 0.5, 0.85)[0][0];
        assert!((up - 51.0).abs() < 0.01, "{up}");
        assert!((down - 15.9375).abs() < 0.01, "{down}");
    }

    #[test]
    fn smoothing_does_not_depend_on_the_frame_rate() {
        // one step at 30 fps == two half steps at 60 fps (same release, no adaptive boost here)
        let (t, rel) = ([[64.0; 3]], 0.4);
        let mut a = [[60.0; 3]];
        smooth_toward(&mut a, &t, rel, rel, 1.0);
        let mut b = [[60.0; 3]];
        smooth_toward(&mut b, &t, rel, rel, 0.5);
        smooth_toward(&mut b, &t, rel, rel, 0.5);
        assert!(
            (a[0][0] - b[0][0]).abs() < 0.05,
            "{} vs {}",
            a[0][0],
            b[0][0]
        );
        // and one step at 30 fps matches the classic smooth_step
        assert!((a[0][0] - smooth_step(&[[60.0; 3]], &t, rel, rel)[0][0]).abs() < 1e-4);
    }

    #[test]
    fn smoothing_settles_exactly() {
        let mut c = [[0.0; 3]];
        let t = [[200.0, 10.0, 90.0]];
        let mut n = 0;
        while !smooth_toward(&mut c, &t, 0.3, 0.3, 1.0) {
            n += 1;
            assert!(n < 100);
        }
        assert_eq!(c, t);
    }

    #[test]
    fn brightness_halves_white() {
        let c = adjust([255.0; 3], 1.0, 1.0, 50.0);
        assert!((c[0] - 127.5).abs() < 0.01);
    }

    #[test]
    fn saturation_boosts_but_never_exceeds() {
        let c = adjust([200.0, 100.0, 100.0], 5.0, 1.0, 100.0);
        assert!(c[0] >= 199.0 && c[1] < 100.0 && c[1] == c[2]);
    }

    #[test]
    fn neutral_look_changes_nothing() {
        let c = [12.0, 130.0, 255.0];
        assert_eq!(Look::default().apply(c), c);
    }

    #[test]
    fn black_level_kills_dark_and_keeps_white() {
        let l = Look {
            black: 20.0,
            ..Look::default()
        };
        assert_eq!(l.apply([10.0, 20.0, 0.0]), [0.0, 0.0, 0.0]);
        assert!((l.apply([255.0; 3])[0] - 255.0).abs() < 0.01);
    }

    #[test]
    fn gamma_darkens_midtones() {
        let l = Look {
            gamma: 2.0,
            ..Look::default()
        };
        assert!((l.apply([127.5; 3])[0] - 63.75).abs() < 0.1);
    }

    #[test]
    fn warmth_moves_blue_and_red_in_opposite_directions() {
        let warm = Look {
            warmth: 1.0,
            ..Look::default()
        }
        .apply([200.0; 3]);
        let cool = Look {
            warmth: -1.0,
            ..Look::default()
        }
        .apply([200.0; 3]);
        assert!(warm[2] < warm[0] && cool[0] < cool[2]);
    }

    #[test]
    fn hex_and_clamp() {
        assert_eq!(to_hex(to_u8([300.0, -5.0, 127.6])), "#ff0080");
    }
}
