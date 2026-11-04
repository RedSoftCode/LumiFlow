"""Settings storage (~/.config/lumiflow)."""
import json
import os

CONFIG_DIR = os.path.expanduser(os.environ.get("LUMIFLOW_CONFIG_DIR", "~/.config/lumiflow"))
CONFIG_FILE = os.path.join(CONFIG_DIR, "config.json")
STATE_FILE = os.path.join(CONFIG_DIR, "state.json")

DEFAULTS = {
    "driver": "govee",
    "ip": "",
    "leds": 0,                 # 0 = driver default
    "layout": [3, 5, 3, 4],    # left, top, right, bottom (relative proportions)
    "depth": 0.15,             # thickness of the screen border that is analysed (0.05-0.5)
    "reverse": False,
    "rotate": 0,
    "fps": 60,
    "smooth": 1.0,             # release smoothing: 1 = none, lower = softer
    "attack": 0.85,            # speed when a zone gets brighter
    "saturation": 1.3,
    "gain": 1.0,
    "brightness": 100,
    "single": False,           # one color for the whole strip
    "off_on_exit": False,
    "autostart": False,        # start syncing when the app opens
    "preset": "responsive",
    "lang": "",                # "" = follow the system
    "close_action": "ask",     # what the window's close button does: ask | hide | quit
}

PRESETS = {
    "responsive": {"smooth": 1.0, "attack": 1.0, "fps": 60},
    "balanced": {"smooth": 0.7, "attack": 0.9, "fps": 40},
    "soft": {"smooth": 0.35, "attack": 0.6, "fps": 30},
}


def _read(path):
    try:
        with open(path) as f:
            data = json.load(f)
            return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def _write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "w") as f:
        json.dump(data, f, indent=1)
    os.replace(tmp, path)


def clean(values):
    """Keep only known keys, with the right types and sane ranges."""
    out = {}
    for key, default in DEFAULTS.items():
        if key not in values:
            continue
        v = values[key]
        try:
            if key == "layout":
                v = [max(0, int(x)) for x in v]
                if len(v) != 4 or sum(v) == 0:
                    continue
            elif isinstance(default, bool):
                v = bool(v)
            elif isinstance(default, int):
                v = int(v)
            elif isinstance(default, float):
                v = float(v)
            else:
                v = str(v)
        except (TypeError, ValueError):
            continue
        out[key] = v
    if out.get("close_action") not in (None, "ask", "hide", "quit"):
        del out["close_action"]
    for key, lo, hi in (("fps", 1, 240), ("smooth", 0.05, 1.0), ("attack", 0.05, 1.0),
                        ("saturation", 0.0, 3.0), ("gain", 0.1, 3.0), ("brightness", 1, 100),
                        ("depth", 0.05, 0.5), ("leds", 0, 1000), ("rotate", 0, 1000)):
        if key in out:
            out[key] = max(lo, min(hi, out[key]))
    return out


def load():
    cfg = dict(DEFAULTS)
    cfg.update(clean(_read(CONFIG_FILE)))
    return cfg


def save(cfg):
    _write(CONFIG_FILE, {k: cfg[k] for k in DEFAULTS if k in cfg})


def load_state():
    return _read(STATE_FILE)


def save_state(state):
    try:
        _write(STATE_FILE, state)
    except OSError:
        pass
