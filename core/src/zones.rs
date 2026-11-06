//! Screen geometry: which part of the image feeds which LED.
//!
//! LED order (clockwise as seen from the front, starting bottom-left): left side
//! (bottom -> top), top (left -> right), right (top -> bottom), bottom (right -> left).

use crate::colors::Rgbf;

/// Size of the downscaled analysis image.
pub const W: usize = 128;
pub const H: usize = 72;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    pub x0: usize,
    pub x1: usize,
    pub y0: usize,
    pub y1: usize,
}

/// Python's round(): halves go to the even number, so results match the Python version exactly.
fn py_round(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && (r as i64) % 2 != 0 {
        r as i64 - x.signum() as i64
    } else {
        r as i64
    }
}

pub fn build_zones(layout: [usize; 4], depth: f64) -> Vec<Zone> {
    let (w, h) = (W as i64, H as i64);
    let [nl, nt, nr, nb] = layout.map(|n| n as i64);
    let dx = py_round(w as f64 * depth).max(1);
    let dy = py_round(h as f64 * depth).max(1);
    let frac = |num: i64, den: i64, total: i64| py_round((num * total) as f64 / den as f64);
    let mk = |x0: i64, x1: i64, y0: i64, y1: i64| Zone {
        x0: x0 as usize,
        x1: x1.max(x0 + 1) as usize,
        y0: y0 as usize,
        y1: y1.max(y0 + 1) as usize,
    };
    let mut zones = Vec::new();
    for j in 0..nl {
        let y1 = h - frac(j, nl, h);
        let y0 = h - frac(j + 1, nl, h);
        zones.push(mk(0, dx, y0, y1));
    }
    for j in 0..nt {
        zones.push(mk(frac(j, nt, w), frac(j + 1, nt, w), 0, dy));
    }
    for j in 0..nr {
        zones.push(mk(w - dx, w, frac(j, nr, h), frac(j + 1, nr, h)));
    }
    for j in 0..nb {
        let x1 = w - frac(j, nb, w);
        let x0 = w - frac(j + 1, nb, w);
        zones.push(mk(x0, x1, h - dy, h));
    }
    zones
}

/// Average RGB of a zone in a `W`x`H` RGB buffer.
pub fn zone_average(data: &[u8], z: &Zone) -> Rgbf {
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for y in z.y0..z.y1 {
        let row = &data[(y * W + z.x0) * 3..(y * W + z.x1) * 3];
        for px in row.chunks_exact(3) {
            r += u64::from(px[0]);
            g += u64::from(px[1]);
            b += u64::from(px[2]);
        }
        n += (z.x1 - z.x0) as u64;
    }
    if n == 0 {
        return [0.0; 3];
    }
    [
        r as f32 / n as f32,
        g as f32 / n as f32,
        b as f32 / n as f32,
    ]
}

pub fn reorder<T: Clone>(items: &[T], reverse: bool, rotate: usize) -> Vec<T> {
    let mut v = items.to_vec();
    if reverse {
        v.reverse();
    }
    if !v.is_empty() && rotate > 0 {
        let r = rotate % v.len();
        v.rotate_left(r);
    }
    v
}

/// Spread `n` LEDs over the 4 sides proportionally to `layout`.
pub fn scale_layout(layout: [usize; 4], n: usize) -> [usize; 4] {
    let total: usize = layout.iter().sum();
    if total == 0 {
        return [0, n, 0, 0];
    }
    let exact: Vec<f64> = layout
        .iter()
        .map(|&v| v as f64 * n as f64 / total as f64)
        .collect();
    let mut counts: Vec<usize> = exact.iter().map(|e| e.floor() as usize).collect();
    let mut order: Vec<usize> = (0..4).collect();
    // stable sort, largest remainder first (same tie-break as the Python version)
    order.sort_by(|&a, &b| {
        let ra = exact[a] - counts[a] as f64;
        let rb = exact[b] - counts[b] as f64;
        rb.partial_cmp(&ra).unwrap()
    });
    let missing = n - counts.iter().sum::<usize>();
    for &i in order.iter().take(missing) {
        counts[i] += 1;
    }
    [counts[0], counts[1], counts[2], counts[3]]
}

/// Shrink a captured frame (any size) to the `W`x`H` RGB grid by averaging the pixels of each
/// cell. `channels` is 3 or 4; `bgr` selects blue-first byte order (BGRA / BGRx).
pub fn downscale(
    data: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    bgr: bool,
) -> Option<Vec<u8>> {
    let (ri, bi) = if bgr { (2, 0) } else { (0, 2) };
    downscale_at(data, width, height, channels, [ri, 1, bi])
}

/// Same as [`downscale`] but with explicit byte offsets of R, G, B inside a pixel (e.g. XBGR
/// = `[3, 2, 1]`), so no format conversion copy is needed.
pub fn downscale_at(
    data: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    off: [usize; 3],
) -> Option<Vec<u8>> {
    if width == 0
        || height == 0
        || !(3..=4).contains(&channels)
        || data.len() < width * height * channels
    {
        return None;
    }
    let [ri, gi, bi] = off;
    let mut out = vec![0u8; W * H * 3];
    for cy in 0..H {
        let (y0, y1) = (
            cy * height / H,
            ((cy + 1) * height / H).max(cy * height / H + 1),
        );
        for cx in 0..W {
            let (x0, x1) = (
                cx * width / W,
                ((cx + 1) * width / W).max(cx * width / W + 1),
            );
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            // sample at most ~4x4 pixels per cell: plenty for ambient lighting, and fast on 4K
            let (sy, sx) = (((y1 - y0) / 4).max(1), ((x1 - x0) / 4).max(1));
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    let i = (y * width + x) * channels;
                    r += u32::from(data[i + ri]);
                    g += u32::from(data[i + gi]);
                    b += u32::from(data[i + bi]);
                    n += 1;
                    x += sx;
                }
                y += sy;
            }
            let o = (cy * W + cx) * 3;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(x0: usize, x1: usize, y0: usize, y1: usize) -> Zone {
        Zone { x0, x1, y0, y1 }
    }

    #[test]
    fn zones_match_the_python_version() {
        // Reference values printed by the Python build_zones((3, 5, 3, 4)) with depth 0.15.
        let zones = build_zones([3, 5, 3, 4], 0.15);
        assert_eq!(zones.len(), 15);
        let expected = [
            z(0, 19, 48, 72),
            z(0, 19, 24, 48),
            z(0, 19, 0, 24),
            z(0, 26, 0, 11),
            z(26, 51, 0, 11),
            z(51, 77, 0, 11),
            z(77, 102, 0, 11),
            z(102, 128, 0, 11),
            z(109, 128, 0, 24),
            z(109, 128, 24, 48),
            z(109, 128, 48, 72),
            z(96, 128, 61, 72),
            z(64, 96, 61, 72),
            z(32, 64, 61, 72),
            z(0, 32, 61, 72),
        ];
        assert_eq!(zones, expected);
    }

    #[test]
    fn scale_layout_always_sums_to_n() {
        for n in 1..200 {
            assert_eq!(scale_layout([3, 5, 3, 4], n).iter().sum::<usize>(), n);
        }
        assert_eq!(scale_layout([3, 5, 3, 4], 15), [3, 5, 3, 4]);
        assert_eq!(scale_layout([3, 5, 3, 4], 28), [6, 9, 6, 7]);
    }

    #[test]
    fn reorder_works() {
        assert_eq!(reorder(&[1, 2, 3, 4], false, 1), vec![2, 3, 4, 1]);
        assert_eq!(reorder(&[1, 2, 3], true, 0), vec![3, 2, 1]);
        assert_eq!(reorder::<i32>(&[], true, 5), Vec::<i32>::new());
    }

    #[test]
    fn zone_average_of_flat_image() {
        let data = vec![10u8; W * H * 3];
        assert_eq!(zone_average(&data, &z(0, 10, 0, 10)), [10.0, 10.0, 10.0]);
    }

    #[test]
    fn downscale_keeps_colors_and_handles_bgra() {
        // 256x144 BGRA image: left half red, right half blue (in BGRA byte order)
        let (w, h) = (256, 144);
        let mut img = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if x < w / 2 {
                    img[i + 2] = 255
                } else {
                    img[i] = 255
                }
                img[i + 3] = 255;
            }
        }
        let out = downscale(&img, w, h, 4, true).unwrap();
        assert_eq!(&out[0..3], &[255, 0, 0]); // top-left = red
        assert_eq!(&out[(W - 1) * 3..W * 3], &[0, 0, 255]); // top-right = blue
        assert!(downscale(&img[..10], w, h, 4, true).is_none());
        // XBGR (x,B,G,R) read in place gives the same result as BGRA
        let xbgr: Vec<u8> = img
            .chunks_exact(4)
            .flat_map(|p| [p[3], p[0], p[1], p[2]])
            .collect();
        assert_eq!(downscale_at(&xbgr, w, h, 4, [3, 2, 1]).unwrap(), out);
    }

    #[test]
    fn python_round_is_banker_rounding() {
        assert_eq!(py_round(0.5), 0);
        assert_eq!(py_round(1.5), 2);
        assert_eq!(py_round(2.5), 2);
        assert_eq!(py_round(3.5), 4);
        assert_eq!(py_round(2.4), 2);
    }
}
