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
            [c[0] + k * (t[0] - c[0]), c[1] + k * (t[1] - c[1]), c[2] + k * (t[2] - c[2])]
        })
        .collect()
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
    fn hex_and_clamp() {
        assert_eq!(to_hex(to_u8([300.0, -5.0, 127.6])), "#ff0080");
    }
}
