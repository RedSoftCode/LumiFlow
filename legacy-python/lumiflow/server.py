"""Local web server: serves the interface and controls the engine process."""
import json
import mimetypes
import os
import signal
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from . import __version__, config
from .drivers import DRIVERS

WEB_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "web")


class EngineProcess:
    """Starts/stops the engine subprocess and keeps its latest state."""

    def __init__(self):
        self.proc = None
        self.lock = threading.Lock()
        self._reset()

    def _reset(self):
        self.state = {"v": "stopped", "code": "stopped", "msg": "", "mode": "", "leds": 0}
        self.colors = []
        self.fps = 0.0

    def _reader(self, proc):
        for line in proc.stdout:
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            with self.lock:
                if proc is not self.proc:
                    break
                if ev.get("e") == "state":
                    self.state.update({k: v for k, v in ev.items() if k != "e"})
                    if ev.get("v") in ("stopped", "error"):
                        self.colors = []
                elif ev.get("e") == "colors":
                    self.colors = ev.get("c", [])
                    self.fps = ev.get("fps", 0.0)
        proc.wait()
        with self.lock:
            if proc is self.proc and self.state["v"] not in ("stopped", "error"):
                self.state.update({"v": "stopped", "code": "stopped"})

    def running(self):
        return self.proc is not None and self.proc.poll() is None

    def start(self, mode="sync"):
        self.stop()
        with self.lock:
            self._reset()
            self.state.update({"v": "starting", "code": "starting", "mode": mode})
        self.proc = subprocess.Popen(
            [sys.executable, "-m", "lumiflow", "engine", mode],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1,
            cwd=os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        threading.Thread(target=self._reader, args=(self.proc,), daemon=True).start()

    def stop(self):
        p = self.proc
        if p is not None and p.poll() is None:
            p.send_signal(signal.SIGINT)  # clean stop: the strip returns to its normal mode
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
        with self.lock:
            self.proc = None
            if self.state["v"] != "error":
                self.state.update({"v": "stopped", "code": "stopped"})
            self.colors = []

    def snapshot(self):
        with self.lock:
            return {"state": dict(self.state), "colors": list(self.colors), "fps": self.fps,
                    "running": self.running()}


engine = EngineProcess()
server = None
quit_hook = None  # set by the window launcher (closes the window)
hide_hook = None  # hides the window to the tray
close_requested = False  # the window's close button was pressed: the page asks what to do
tray_available = False


class Handler(BaseHTTPRequestHandler):
    server_version = "Lumiflow"

    def log_message(self, *args):
        pass

    def _allowed_host(self):
        # Blocks DNS-rebinding: only answer requests addressed to localhost
        host = (self.headers.get("Host") or "").split(":")[0]
        return host in ("127.0.0.1", "localhost")

    def _json(self, obj, code=200):
        data = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if not self._allowed_host():
            return self._json({"error": "forbidden"}, 403)
        path = self.path.split("?")[0]
        if path == "/api/state":
            return self._json({**engine.snapshot(), "settings": config.load(),
                               "presets": config.PRESETS, "version": __version__,
                               "ask_close": close_requested, "tray": tray_available,
                               "drivers": [d.describe() for d in DRIVERS.values()]})
        if path == "/":
            path = "/index.html"
        full = os.path.normpath(os.path.join(WEB_DIR, path.lstrip("/")))
        if not full.startswith(WEB_DIR + os.sep) or not os.path.isfile(full):
            self.send_response(404)
            self.end_headers()
            return
        with open(full, "rb") as f:
            data = f.read()
        self.send_response(200)
        self.send_header("Content-Type", (mimetypes.guess_type(full)[0] or "text/plain") + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        # A custom header cannot be sent by other websites without our consent (CORS),
        # so this keeps random pages from controlling the app.
        if not self._allowed_host() or self.headers.get("X-Lumiflow") != "1":
            return self._json({"error": "forbidden"}, 403)
        n = int(self.headers.get("Content-Length") or 0)
        try:
            body = json.loads(self.rfile.read(n) or b"{}")
        except ValueError:
            body = {}
        path = self.path.split("?")[0]
        try:
            if path == "/api/settings":
                cfg = config.load()
                cfg.update(config.clean(body))
                config.save(cfg)
            elif path == "/api/start":
                engine.start(body.get("mode", "sync") if body.get("mode") in ("sync", "rainbow", "edges") else "sync")
            elif path == "/api/window":
                global close_requested
                action = body.get("action")
                close_requested = False
                if action in ("hide", "quit"):
                    if body.get("remember"):
                        cfg = config.load()
                        cfg["close_action"] = action
                        config.save(cfg)
                    hook = hide_hook if action == "hide" else quit_hook
                    if hook:
                        threading.Thread(target=hook, daemon=True).start()
            elif path == "/api/stop":
                engine.stop()
            elif path == "/api/quit":
                self._json({"ok": True})
                engine.stop()
                threading.Thread(target=quit_hook or server.shutdown, daemon=True).start()
                return
            else:
                return self._json({"error": "not found"}, 404)
            self._json({"ok": True})
        except Exception as e:  # report instead of crashing the handler thread
            self._json({"error": str(e)}, 500)


def make_server(port=8765):
    """Return a server bound to localhost, or None if the port is taken."""
    global server
    try:
        server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    except OSError:
        return None
    return server
