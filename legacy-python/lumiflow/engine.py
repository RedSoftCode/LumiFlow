"""The sync engine. Runs as its own process; talks to the app with JSON lines on stdout.

Events:  {"e": "state", "v": "starting|running|stopped|error", "code": "...", "msg": "..."}
         {"e": "colors", "c": ["#rrggbb", ...], "fps": 58.0}
Stop it with SIGINT/SIGTERM (it restores the strip's normal mode before exiting)."""
import colorsys
import json
import os
import signal
import sys
import time

from . import config
from .capture import Capture, FakeCapture
from .colors import adjust, smooth_step, to_bytes, to_hex
from .drivers import get_driver
from .zones import build_zones, reorder, scale_layout, zone_average


def emit(**event):
    print(json.dumps(event), flush=True)


class Stop(Exception):
    pass


_stop = False


def _on_signal(_sig, _frm):
    global _stop
    _stop = True


def _rainbow(n):
    colors = [(255, 255, 255)]  # the first one is white: marks the start of the strip
    for i in range(1, n):
        colors.append(tuple(int(c * 255) for c in colorsys.hsv_to_rgb(0.85 * i / max(1, n - 1), 1, 1)))
    return colors


def _edges(layout, reverse, rotate):
    """Each side gets its own color, dark at the start of the side and bright at the end."""
    base = [(255, 0, 0), (0, 255, 0), (0, 80, 255), (255, 200, 0)]
    colors = []
    for color, n in zip(base, layout):
        for j in range(n):
            k = 0.2 + 0.8 * (j / max(1, n - 1))
            colors.append(tuple(int(c * k) for c in color))
    return reorder(colors, reverse, rotate)


def run(mode="sync"):
    global _stop
    signal.signal(signal.SIGINT, _on_signal)
    signal.signal(signal.SIGTERM, _on_signal)

    cfg = config.load()
    try:
        driver_cls = get_driver(cfg["driver"])
    except ValueError as e:
        emit(e="state", v="error", code="bad_driver", msg=str(e))
        return 2
    if not cfg["ip"] and not os.environ.get("LUMIFLOW_DRY_RUN"):
        emit(e="state", v="error", code="no_ip", msg="No IP address set")
        return 2

    leds = cfg["leds"] or driver_cls.default_leds
    leds = max(1, min(driver_cls.max_leds, leds))
    layout = scale_layout(tuple(cfg["layout"]), leds)
    drv = driver_cls(cfg["ip"] or "127.0.0.1")
    dry = bool(os.environ.get("LUMIFLOW_DRY_RUN"))
    cap = None
    started = False

    emit(e="state", v="starting", code="starting")
    try:
        if mode == "sync":
            cap = (FakeCapture if os.environ.get("LUMIFLOW_FAKE_CAPTURE") else Capture)(
                config.load_state().get("restore_token"))
            emit(e="state", v="starting", code="capture")
            try:
                cap.start()
            except Exception as e:  # portal missing, refused, no GStreamer...
                emit(e="state", v="error", code="capture_failed", msg=str(e))
                return 3
            if cap.new_token:
                st = config.load_state()
                st["restore_token"] = cap.new_token
                config.save_state(st)
        if not dry:
            drv.start()
        started = True
        emit(e="state", v="running", code="running", leds=leds, mode=mode)

        if mode == "rainbow":
            _static_loop(drv, _rainbow(leds), dry)
        elif mode == "edges":
            _static_loop(drv, _edges(layout, cfg["reverse"], cfg["rotate"]), dry)
        else:
            _sync_loop(drv, cap, cfg, layout, dry)
    except Exception as e:
        emit(e="state", v="error", code="runtime", msg=f"{type(e).__name__}: {e}")
        return 1
    finally:
        if cap:
            cap.stop()
        if started and not dry:
            try:
                drv.stop(turn_off=cfg["off_on_exit"])
            except OSError:
                pass
        drv.close()
        emit(e="state", v="stopped", code="stopped")
    return 0


def _safe_send(drv, frame, dry, warned):
    if dry:
        return
    try:
        drv.send(frame)
    except OSError as e:
        if not warned[0]:
            warned[0] = True
            emit(e="state", v="running", code="net_warning", msg=str(e))


def _static_loop(drv, colors, dry):
    warned = [False]
    hexes = [to_hex(c) for c in colors]
    while not _stop:
        _safe_send(drv, colors, dry, warned)
        emit(e="colors", c=hexes, fps=0)
        time.sleep(0.25)


def _sync_loop(drv, cap, cfg, layout, dry):
    zones = reorder(build_zones(layout, depth=cfg["depth"]), cfg["reverse"], cfg["rotate"])
    interval = 1.0 / max(1.0, cfg["fps"])
    release, attack = cfg["smooth"], cfg["attack"]
    single = cfg["single"]
    n = sum(layout)
    cur = sent = None
    warned = [False]
    last_proc = last_send = last_emit = time.time()
    frames = 0
    fps = 0.0
    fps_t = time.time()
    while not _stop:
        data = cap.frame()
        if data is None:
            continue
        now = time.time()
        if now - last_proc < interval:
            continue
        last_proc = now
        frames += 1

        if single:
            px = len(data) // 3
            targets = [(sum(data[0::3]) / px, sum(data[1::3]) / px, sum(data[2::3]) / px)]
        else:
            targets = [zone_average(data, z) for z in zones]
        targets = [adjust(t, cfg["saturation"], cfg["gain"], cfg["brightness"]) for t in targets]
        cur = targets if cur is None else smooth_step(cur, targets, release, attack)
        frame = [to_bytes(c) for c in cur]

        # Send only when something changed visibly, plus a keep-alive every second
        changed = sent is None or any(
            max(abs(x - y) for x, y in zip(f, s)) >= 2 for f, s in zip(frame, sent))
        if changed or now - last_send > 1.0:
            if single:
                if hasattr(drv, "send_single"):
                    if not dry:
                        try:
                            drv.send_single(frame[0])
                        except OSError:
                            pass
                else:
                    _safe_send(drv, frame * n, dry, warned)
            else:
                _safe_send(drv, frame, dry, warned)
            sent = frame
            last_send = now

        if now - last_emit >= 0.1:
            if now - fps_t >= 1.0:
                fps = frames / (now - fps_t)
                frames, fps_t = 0, now
            shown = frame * n if single else frame
            emit(e="colors", c=[to_hex(c) for c in shown], fps=round(fps, 1))
            last_emit = now
