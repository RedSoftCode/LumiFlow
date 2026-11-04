"""Screen capture for Wayland."""
import os

from .zones import H, W


class Capture:
    """Wayland screen capture through xdg-desktop-portal (ScreenCast) + PipeWire + GStreamer.
    GLib/GStreamer are imported lazily so the rest of the app works without them."""
    DEST = "org.freedesktop.portal.Desktop"
    PATH = "/org/freedesktop/portal/desktop"
    SC = "org.freedesktop.portal.ScreenCast"

    def __init__(self, restore_token=None):
        import gi
        gi.require_version("Gst", "1.0")
        from gi.repository import Gio, GLib, Gst
        try:  # exposes appsink methods such as try_pull_sample
            gi.require_version("GstApp", "1.0")
            from gi.repository import GstApp  # noqa: F401
        except Exception:
            pass
        self.Gio, self.GLib, self.Gst = Gio, GLib, Gst
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        self.sender = self.bus.get_unique_name()[1:].replace(".", "_")
        self.counter = 0
        self.restore_token = restore_token
        self.new_token = None
        self.session = None
        self.pipeline = None

    def _request(self, method, make_params, timeout=180):
        Gio, GLib = self.Gio, self.GLib
        self.counter += 1
        token = f"lumiflow_{os.getpid()}_{self.counter}"
        req_path = f"/org/freedesktop/portal/desktop/request/{self.sender}/{token}"
        loop = GLib.MainLoop()
        out = {}

        def on_resp(_c, _s, _o, _i, _sig, params):
            out["code"], out["res"] = params.unpack()
            loop.quit()

        sub = self.bus.signal_subscribe(
            self.DEST, "org.freedesktop.portal.Request", "Response", req_path,
            None, Gio.DBusSignalFlags.NONE, on_resp)
        try:
            self.bus.call_sync(self.DEST, self.PATH, self.SC, method, make_params(token),
                               None, Gio.DBusCallFlags.NONE, -1, None)
            GLib.timeout_add_seconds(timeout, loop.quit)
            loop.run()
        finally:
            self.bus.signal_unsubscribe(sub)
        if "code" not in out:
            raise RuntimeError("No answer from the screen-capture portal (timeout).")
        if out["code"] != 0:
            raise RuntimeError("Screen capture was refused or cancelled.")
        return out["res"]

    def start(self):
        Gio, GLib, Gst = self.Gio, self.GLib, self.Gst
        S = lambda v: GLib.Variant("s", v)
        U = lambda v: GLib.Variant("u", v)
        B = lambda v: GLib.Variant("b", v)

        res = self._request("CreateSession", lambda t: GLib.Variant(
            "(a{sv})", ({"handle_token": S(t), "session_handle_token": S(t + "_s")},)))
        self.session = res["session_handle"]

        def select(t):
            opts = {"handle_token": S(t), "types": U(1), "multiple": B(False),
                    "cursor_mode": U(1), "persist_mode": U(2)}
            if self.restore_token:
                opts["restore_token"] = S(self.restore_token)
            return GLib.Variant("(oa{sv})", (self.session, opts))

        self._request("SelectSources", select)
        res = self._request("Start", lambda t: GLib.Variant(
            "(osa{sv})", (self.session, "", {"handle_token": S(t)})))
        streams = res.get("streams", [])
        if not streams:
            raise RuntimeError("The portal did not provide any video stream.")
        node = streams[0][0]
        self.new_token = res.get("restore_token")

        reply, fdlist = self.bus.call_with_unix_fd_list_sync(
            self.DEST, self.PATH, self.SC, "OpenPipeWireRemote",
            GLib.Variant("(oa{sv})", (self.session, {})), GLib.VariantType("(h)"),
            Gio.DBusCallFlags.NONE, -1, None, None)
        fd = fdlist.get(reply.unpack()[0])

        Gst.init(None)
        self.pipeline = Gst.parse_launch(
            f"pipewiresrc fd={fd} path={node} do-timestamp=true ! videoconvert ! "
            f"videoscale ! video/x-raw,format=RGB,width={W},height={H} ! "
            "appsink name=sink max-buffers=1 drop=true sync=false")
        self.sink = self.pipeline.get_by_name("sink")
        self.gbus = self.pipeline.get_bus()
        self.pipeline.set_state(Gst.State.PLAYING)

    def frame(self, timeout_s=0.5):
        """Return the RGB bytes of the latest frame, or None. Raises RuntimeError on error."""
        Gst = self.Gst
        timeout_ns = int(timeout_s * Gst.SECOND)
        if hasattr(self.sink, "try_pull_sample"):
            sample = self.sink.try_pull_sample(timeout_ns)
        else:
            sample = self.sink.emit("try-pull-sample", timeout_ns)
        msg = self.gbus.pop_filtered(Gst.MessageType.ERROR)
        if msg:
            err, _dbg = msg.parse_error()
            raise RuntimeError("GStreamer error: " + err.message)
        if sample is None:
            return None
        buf = sample.get_buffer()
        ok, info = buf.map(Gst.MapFlags.READ)
        if not ok:
            return None
        try:
            data = bytes(info.data)
        finally:
            buf.unmap(info)
        return data if len(data) >= W * H * 3 else None

    def stop(self):
        try:
            if self.pipeline:
                self.pipeline.set_state(self.Gst.State.NULL)
            if self.session:
                self.bus.call_sync(self.DEST, self.session, "org.freedesktop.portal.Session",
                                   "Close", None, None, self.Gio.DBusCallFlags.NONE, 1000, None)
        except Exception:
            pass



class FakeCapture:
    """Synthetic moving image, for tests and demos (LUMIFLOW_FAKE_CAPTURE=1)."""
    new_token = None

    def __init__(self, *_a, **_k):
        self.t0 = None

    def start(self):
        import time
        self.t0 = time.time()

    def frame(self, timeout_s=0.5):
        import colorsys
        import time
        time.sleep(1 / 60)
        t = time.time() - self.t0
        out = bytearray(W * H * 3)
        for x in range(W):
            hue = (x / W + t * 0.15) % 1.0
            r, g, b = (int(c * 255) for c in colorsys.hsv_to_rgb(hue, 0.9, 0.55 + 0.45 * ((t * 0.5) % 1)))
            for y in range(H):
                i = (y * W + x) * 3
                out[i:i + 3] = bytes((r, g, b))
        return bytes(out)

    def stop(self):
        pass
