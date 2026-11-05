"""Color maths: tone adjustment and temporal smoothing."""
import colorsys


def adjust(rgb, saturation, gain, brightness):
    """Apply saturation / image gain / master brightness (1-100) to an (r, g, b) tuple."""
    h, s, v = colorsys.rgb_to_hsv(rgb[0] / 255, rgb[1] / 255, rgb[2] / 255)
    s = min(1.0, s * saturation)
    v = min(1.0, v * gain)
    r, g, b = colorsys.hsv_to_rgb(h, s, v)
    k = 255 * brightness / 100
    return r * k, g * k, b * k


def luminance(c3):
    return 0.299 * c3[0] + 0.587 * c3[1] + 0.114 * c3[2]


def smooth_step(cur, targets, release, attack=0.85):
    """Adaptive smoothing.

    Small changes are smoothed with ``release``; big changes (scene cuts, flashes) follow
    almost instantly. When a zone gets *brighter* the strip follows at least at ``attack``
    speed, when it gets darker it falls at the (gentler) ``release`` speed, which avoids
    flicker. ``release`` and ``attack`` are in 0.05..1 (1 = no smoothing)."""
    out = []
    for c3, t3 in zip(cur, targets):
        diff = max(abs(t - c) for c, t in zip(c3, t3))
        k = min(1.0, release + (diff / 128.0) * (1.0 - release))
        if luminance(t3) > luminance(c3) + 2:
            k = max(k, attack)
        out.append(tuple(c + k * (t - c) for c, t in zip(c3, t3)))
    return out


def to_bytes(color):
    return tuple(int(round(max(0, min(255, c)))) for c in color)


def to_hex(color):
    return "#%02x%02x%02x" % to_bytes(color)
