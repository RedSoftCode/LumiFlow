"""Opens Lumiflow in its own window (not a browser tab).

Window backends, in order: pywebview (Qt or GTK), a Chromium-family browser in app mode
(native or Flatpak), and finally the default browser."""
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
import webbrowser

from . import config, tray
from . import server as srvmod
from .server import engine, make_server

PORT = 8765
TITLE = "Lumiflow"


def _log(msg):
    """Print to the terminal and keep a copy in ~/.config/lumiflow/lumiflow.log."""
    print(msg, file=sys.stderr)
    try:
        os.makedirs(config.CONFIG_DIR, exist_ok=True)
        with open(os.path.join(config.CONFIG_DIR, "lumiflow.log"), "a") as f:
            f.write(time.strftime("%Y-%m-%d %H:%M:%S ") + msg + "\n")
    except OSError:
        pass


def _replace_default_logo(webview):
    """pywebview paints its own orange "W" on every window. In Lumiflow's private environment
    (never on a system-wide install) swap that picture for the Lumiflow icon."""
    try:
        if sys.prefix == sys.base_prefix or "lumiflow" not in sys.prefix:
            return
        root = os.path.dirname(webview.__file__)
        replaced = []
        for folder, _dirs, files in os.walk(root):
            for name in files:
                low = name.lower()
                if low.endswith((".png", ".ico")) and ("logo" in low or "icon" in low):
                    path = os.path.join(folder, name)
                    if low.endswith(".png"):
                        shutil.copyfile(tray.ICON, path)
                        replaced.append(os.path.relpath(path, root))
        _log(f"pywebview pictures replaced: {replaced or 'none found'}")
    except Exception as e:
        _log(f"Could not replace the default window logo: {type(e).__name__}: {e}")


def _open_webview(url, on_close):
    import webview  # pip install pywebview
    _replace_default_logo(webview)

    # Create the Qt application ourselves, before pywebview, to give it a name and an icon:
    # the desktop uses them for the taskbar icon (instead of pywebview's default "W").
    qapp = qicon = None
    try:
        from qtpy.QtCore import QTimer
        from qtpy.QtGui import QIcon
        from qtpy.QtWidgets import QApplication
        qapp = QApplication.instance() or QApplication(sys.argv[:1])
        qapp.setApplicationName("lumiflow")
        qapp.setApplicationDisplayName("Lumiflow")
        qapp.setDesktopFileName("lumiflow")
        qicon = QIcon(tray.ICON)
        qapp.setWindowIcon(qicon)
        _log(f"Qt platform={qapp.platformName()} app_id={qapp.desktopFileName()} icon_found={not qicon.isNull()}")

        seen = []

        def force_icon():  # pywebview sets its own icon on its windows: override it (GUI thread)
            for w in qapp.topLevelWidgets():
                if w.isWindow():
                    w.setWindowIcon(qicon)
                    handle = w.windowHandle()
                    if handle is not None:
                        handle.setIcon(qicon)
                    if not seen:
                        seen.append(1)
                        _log(f"window icon forced on '{w.windowTitle()}' (handle={'yes' if handle else 'no'})")
        timer = QTimer(qapp)
        timer.timeout.connect(force_icon)
        timer.start(1500)
        qapp._lumiflow_timer = timer
    except Exception as e:
        _log(f"Qt application setup skipped: {type(e).__name__}: {e}")

    win = webview.create_window(TITLE, url, width=1080, height=760, min_size=(860, 600),
                                background_color="#0a0b11")
    quitting = [False]

    def quit_all():
        quitting[0] = True
        def work():
            engine.stop()
            win.destroy()
        threading.Thread(target=work, daemon=True).start()

    srvmod.quit_hook = quit_all
    tray_icon = None
    if qapp is not None:
        try:
            if tray.Tray.available():
                tray_icon = tray.Tray(win, quit_all)
        except Exception as e:
            _log(f"Tray icon unavailable: {type(e).__name__}: {e}")

    if tray_icon is not None:
        def hide():
            threading.Thread(target=win.hide, daemon=True).start()
            tray_icon.hidden_notice()

        srvmod.hide_hook = hide
        srvmod.tray_available = True

        def on_closing():
            # The window's close button: hide to the tray, quit, or ask (like Discord)
            if quitting[0]:
                return True
            action = config.load().get("close_action", "ask")
            if action == "quit":
                quit_all()
            elif action == "hide":
                hide()
            else:
                srvmod.close_requested = True  # the page shows its "Hide or quit?" dialog
            return False
        win.events.closing += on_closing

    webview.start(icon=tray.ICON)
    on_close()
    return True


def _chromium_candidates():
    """Commands for Chromium-family browsers (native or Flatpak), most likely first."""
    cands = []
    for name in ("chromium", "chromium-browser", "google-chrome", "google-chrome-stable",
                 "brave-browser", "microsoft-edge"):
        exe = shutil.which(name)
        if exe:
            cands.append(([exe], os.path.join(config.CONFIG_DIR, "browser-profile")))
    if shutil.which("flatpak"):
        for app_id in ("com.brave.Browser", "org.chromium.Chromium", "com.google.Chrome",
                       "com.microsoft.Edge", "io.github.ungoogled_software.ungoogled_chromium"):
            ok = subprocess.run(["flatpak", "info", app_id], stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL).returncode == 0
            if ok:  # the sandbox may only write inside ~/.var/app/<id>
                cands.append((["flatpak", "run", app_id],
                              os.path.expanduser(f"~/.var/app/{app_id}/lumiflow-profile")))
    return cands


def _open_chromium_app(url, on_close):
    for cmd, profile in _chromium_candidates():
        started = time.time()
        subprocess.run(cmd + [f"--app={url}", "--window-size=1080,760",
                              f"--user-data-dir={profile}", "--no-first-run", "--class=lumiflow"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if time.time() - started < 3:
            return False  # the browser handed over to a running instance: wait for "Quit"
        on_close()
        return True
    return None  # no such browser installed


def _open_default_browser(url, _on_close):
    webbrowser.open(url)
    return False  # nothing tells us when the user is done: keep serving until "Quit"


def main(argv=()):
    if "--help" in argv:
        print("usage: lumiflow [--no-window]   (opens the Lumiflow window)")
        return 0
    srv = make_server(PORT)
    url = f"http://127.0.0.1:{PORT}"
    if srv is None:  # already running: just show the existing instance
        try:
            urllib.request.urlopen(url + "/api/state", timeout=2).read()
            webbrowser.open(url)
            return 0
        except Exception:
            print(f"Port {PORT} is in use by another program.", file=sys.stderr)
            return 1

    serving = threading.Thread(target=srv.serve_forever, daemon=True)
    serving.start()
    if config.load().get("autostart") and config.load().get("ip"):
        engine.start("sync")

    def shutdown():
        engine.stop()
        srv.shutdown()

    if "--no-window" in argv:
        print("Lumiflow:", url, "(Ctrl+C to quit)")
        try:
            threading.Event().wait()
        except KeyboardInterrupt:
            shutdown()
        return 0

    closed = False
    for opener in (_open_webview, _open_chromium_app, _open_default_browser):
        try:
            result = opener(url, shutdown)
        except ImportError:
            continue
        except Exception as e:
            print(f"{opener.__name__} failed: {e}", file=sys.stderr)
            continue
        if result is not None:  # True: window closed; False: opened, can't tell when it closes
            closed = result
            break
    if not closed:  # browser tab: stay alive until the user clicks "Quit"
        try:
            serving.join()
        except KeyboardInterrupt:
            pass
        shutdown()
    return 0

