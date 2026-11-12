"""Command line entry point: ``python -m lumiflow [gui|engine|doctor]``."""
import sys


def doctor():
    """Check that everything Lumiflow needs is available on this system."""
    ok = True

    def check(label, fn):
        nonlocal ok
        try:
            fn()
            print(f"  OK       {label}")
        except Exception as e:  # report any failure, whatever its type
            print(f"  MISSING  {label}  ({type(e).__name__}: {e})")
            ok = False

    def gst():
        import gi
        gi.require_version("Gst", "1.0")
        from gi.repository import Gst
        Gst.init(None)
        for plugin in ("pipewiresrc", "videoconvert", "videoscale", "appsink"):
            if Gst.ElementFactory.find(plugin) is None:
                raise RuntimeError(f"GStreamer element '{plugin}' not found")

    def window():
        import webview  # noqa: F401
        from qtpy import QtWebEngineWidgets  # noqa: F401  (the Qt web engine)

    print("Lumiflow checks:")
    check("Python GObject + GStreamer + PipeWire (screen capture)", gst)
    print("  (optional)")
    try:
        window()
        print("  OK       pywebview (own window)")
    except Exception:
        print("  MISSING  pywebview - Lumiflow will use a browser window instead")
    return 0 if ok else 1


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    cmd = argv.pop(0) if argv and not argv[0].startswith("-") else "gui"
    if cmd == "engine":
        from .engine import run
        mode = argv[0] if argv else "sync"
        if mode not in ("sync", "rainbow", "edges"):
            sys.exit("usage: python -m lumiflow engine [sync|rainbow|edges]")
        return run(mode)
    if cmd == "doctor":
        return doctor()
    if cmd == "gui":
        from .app import main as gui_main
        return gui_main(argv)
    sys.exit("usage: python -m lumiflow [gui|engine|doctor]")


if __name__ == "__main__":
    sys.exit(main())
