"""Driver interface: one driver per type of network light."""
import socket


class Driver:
    """Sends a list of (r, g, b) tuples (0-255) to a light strip.

    Subclasses set ``id``, ``label``, ``default_leds``, ``max_leds`` and implement
    :meth:`send`. ``start``/``stop`` are optional hooks (wake the strip, enter a
    realtime mode, restore the normal mode...)."""

    id = "base"
    label = "Base"
    default_leds = 30
    max_leds = 1000
    note = ""

    def __init__(self, ip, **options):
        self.ip = ip
        self.options = options
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)

    def start(self):
        pass

    def send(self, colors):
        raise NotImplementedError

    def stop(self, turn_off=False):
        pass

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass

    @classmethod
    def describe(cls):
        return {"id": cls.id, "label": cls.label, "default_leds": cls.default_leds,
                "max_leds": cls.max_leds, "note": cls.note}
