"""Screen geometry: which part of the image feeds which LED.

Order of LEDs (clockwise as seen from the front, starting bottom-left):
left side (bottom -> top), top (left -> right), right (top -> bottom), bottom (right -> left).
"""
W, H = 128, 72  # size of the downscaled analysis image (W*3 is a multiple of 4)
DEFAULT_LAYOUT = (3, 5, 3, 4)  # left, top, right, bottom (relative proportions)


def build_zones(layout, w=W, h=H, depth=0.15):
    """Rectangles (x0, x1, y0, y1) of the analysis image, in LED order."""
    nl, nt, nr, nb = layout
    dx = max(1, int(round(w * depth)))
    dy = max(1, int(round(h * depth)))
    zones = []
    for j in range(nl):
        y1 = h - round(j * h / nl)
        y0 = h - round((j + 1) * h / nl)
        zones.append((0, dx, y0, max(y1, y0 + 1)))
    for j in range(nt):
        x0, x1 = round(j * w / nt), round((j + 1) * w / nt)
        zones.append((x0, max(x1, x0 + 1), 0, dy))
    for j in range(nr):
        y0, y1 = round(j * h / nr), round((j + 1) * h / nr)
        zones.append((w - dx, w, y0, max(y1, y0 + 1)))
    for j in range(nb):
        x1 = w - round(j * w / nb)
        x0 = w - round((j + 1) * w / nb)
        zones.append((x0, max(x1, x0 + 1), h - dy, h))
    return zones


def zone_average(data, zone, w=W):
    x0, x1, y0, y1 = zone
    sr = sg = sb = n = 0
    for y in range(y0, y1):
        row = data[(y * w + x0) * 3:(y * w + x1) * 3]
        sr += sum(row[0::3])
        sg += sum(row[1::3])
        sb += sum(row[2::3])
        n += x1 - x0
    if n == 0:
        return (0.0, 0.0, 0.0)
    return (sr / n, sg / n, sb / n)


def reorder(items, reverse=False, rotate=0):
    items = list(items)
    if reverse:
        items.reverse()
    n = len(items)
    if n and rotate:
        rotate %= n
        items = items[rotate:] + items[:rotate]
    return items


def scale_layout(layout, n):
    """Spread ``n`` LEDs over the 4 sides proportionally to ``layout``."""
    total = sum(layout)
    if total <= 0:
        raise ValueError("layout must contain at least one LED")
    exact = [v * n / total for v in layout]
    counts = [int(e) for e in exact]
    order = sorted(range(4), key=lambda i: exact[i] - counts[i], reverse=True)
    for i in order[: n - sum(counts)]:
        counts[i] += 1
    return tuple(counts)
