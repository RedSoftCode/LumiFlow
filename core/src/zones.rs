//! Screen geometry: which part of the screen feeds which LED.
//!
//! LED order (clockwise as seen from the front, starting bottom-left): left side
//! (bottom -> top), top (left -> right), right (top -> bottom), bottom (right -> left).

/// A screen area in fractions of the image: `[x0, y0, x1, y1]`, 0..=1, origin top-left.
pub type Rect = [f32; 4];

/// One rectangle per LED along the screen edges. `depth` is how far into the picture each zone
/// reaches (a fraction of the width for the side zones, of the height for the top and bottom
/// ones). Exact fractions: zones stay distinct whatever the number of LEDs.
pub fn zone_rects(layout: [usize; 4], depth: f32) -> Vec<Rect> {
    let d = depth.clamp(0.01, 0.5);
    let [nl, nt, nr, nb] = layout;
    let f = |j: usize, n: usize| j as f32 / n as f32;
    let mut out = Vec::with_capacity(nl + nt + nr + nb);
    out.extend((0..nl).map(|j| [0.0, 1.0 - f(j + 1, nl), d, 1.0 - f(j, nl)]));
    out.extend((0..nt).map(|j| [f(j, nt), 0.0, f(j + 1, nt), d]));
    out.extend((0..nr).map(|j| [1.0 - d, f(j, nr), 1.0, f(j + 1, nr)]));
    out.extend((0..nb).map(|j| [1.0 - f(j + 1, nb), 1.0 - d, 1.0 - f(j, nb), 1.0]));
    out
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

/// Put the zones (or test colors), listed clockwise from the bottom-left corner, in the order the
/// strip runs: it starts at `corner` (0 bottom-left, 1 top-left, 2 top-right, 3 bottom-right, as
/// seen from the front), goes clockwise unless `reverse`, then skips `rotate` LEDs.
pub fn arrange<T: Clone>(
    items: &[T],
    layout: [usize; 4],
    corner: u32,
    reverse: bool,
    rotate: usize,
) -> Vec<T> {
    let [l, t, r, b] = layout;
    // where each corner falls in the clockwise list (or in the reversed one)
    let shift = if reverse {
        [0, b + r + t, b + r, b]
    } else {
        [0, l, l + t, l + t + r]
    }[(corner % 4) as usize];
    reorder(items, reverse, shift + rotate)
}

/// Manual layout: exact LED counts per side. They may not add up to more than `total`: the last
/// sides are shortened (bottom first) until they fit.
pub fn fit_layout(layout: [usize; 4], total: usize) -> [usize; 4] {
    let mut out = layout;
    let mut extra = out.iter().sum::<usize>().saturating_sub(total);
    for i in (0..4).rev() {
        let cut = extra.min(out[i]);
        out[i] -= cut;
        extra -= cut;
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_go_round_the_screen_clockwise() {
        let z = zone_rects([2, 3, 2, 1], 0.1);
        assert_eq!(z.len(), 8);
        assert_eq!(z[0], [0.0, 0.5, 0.1, 1.0]); // left, bottom half
        assert_eq!(z[1], [0.0, 0.0, 0.1, 0.5]); // left, top half
        assert_eq!(z[2][..2], [0.0, 0.0]); // top-left
        assert!((z[4][2] - 1.0).abs() < 1e-6); // top-right ends at the right edge
        assert_eq!(z[5], [0.9, 0.0, 1.0, 0.5]); // right, top half
        assert_eq!(z[7], [0.0, 0.9, 1.0, 1.0]); // the only bottom zone spans the width
        for r in &z {
            assert!(r[0] < r[2] && r[1] < r[3]);
            assert!(r.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn many_leds_still_get_distinct_zones() {
        let z = zone_rects([0, 400, 0, 0], 0.15);
        assert!(z
            .windows(2)
            .all(|w| w[0][2] <= w[1][0] + 1e-6 && w[0][0] < w[1][0]));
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
    fn arrange_starts_at_the_chosen_corner() {
        // ids 0..10 listed clockwise from the bottom-left: left 0-1, top 2-4, right 5-6, bottom 7-9
        let ids: Vec<usize> = (0..10).collect();
        let lay = [2, 3, 2, 3];
        assert_eq!(arrange(&ids, lay, 0, false, 0), ids);
        assert_eq!(arrange(&ids, lay, 0, true, 0), reorder(&ids, true, 0)); // the old "reverse"
        assert_eq!(arrange(&ids, lay, 1, false, 0)[0], 2); // top-left, along the top
        assert_eq!(arrange(&ids, lay, 2, false, 0)[0], 5); // top-right, down the right side
        assert_eq!(arrange(&ids, lay, 3, false, 0)[0], 7); // bottom-right, along the bottom
        // bottom-right, up the right side: right bottom-up, then the top right-to-left
        let up = arrange(&ids, lay, 3, true, 0);
        assert_eq!(up[..5], [6, 5, 4, 3, 2]);
        assert_eq!(up[9], 7);
        assert_eq!(arrange(&ids, lay, 1, true, 0)[..2], [1, 0]); // top-left, down the left side
        assert_eq!(arrange(&ids, lay, 2, true, 0)[0], 4); // top-right, along the top
        assert_eq!(arrange(&ids, lay, 0, false, 3)[0], 3); // offset
    }

    #[test]
    fn fit_layout_never_exceeds_the_total() {
        assert_eq!(fit_layout([50, 50, 50, 50], 200), [50, 50, 50, 50]);
        assert_eq!(fit_layout([50, 50, 50, 60], 200), [50, 50, 50, 50]);
        assert_eq!(fit_layout([50, 50, 60, 5], 100), [50, 50, 0, 0]);
        assert_eq!(fit_layout([10, 0, 0, 0], 200), [10, 0, 0, 0]);
    }

    #[test]
    fn reorder_works() {
        assert_eq!(reorder(&[1, 2, 3, 4], false, 1), vec![2, 3, 4, 1]);
        assert_eq!(reorder(&[1, 2, 3], true, 0), vec![3, 2, 1]);
        assert_eq!(reorder::<i32>(&[], true, 5), Vec::<i32>::new());
    }
}
