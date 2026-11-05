"""Art-Net (unicast, ArtDmx), 170 RGB LEDs per universe."""
import struct

from .base import Driver

PORT = 6454
LEDS_PER_UNIVERSE = 170


class ArtNetDriver(Driver):
    id = "artnet"
    label = "Art-Net"
    default_leds = 60
    max_leds = 1020
    note = "Starts at universe 0; 170 LEDs per universe."

    def __init__(self, ip, **options):
        super().__init__(ip, **options)
        self.seq = 0
        self.first_universe = int(options.get("universe", 0))

    @staticmethod
    def packet(universe, dmx, seq):
        dmx = bytes(dmx)
        if len(dmx) % 2:
            dmx += b"\x00"  # the length must be even
        return (b"Art-Net\x00" + struct.pack("<H", 0x5000) + struct.pack(">H", 14)
                + bytes((seq & 0xFF, 0)) + struct.pack("<H", universe & 0x7FFF)
                + struct.pack(">H", len(dmx)) + dmx)

    def send(self, colors):
        self.seq = (self.seq % 255) + 1
        flat = [int(c) & 255 for rgb in colors for c in rgb]
        step = LEDS_PER_UNIVERSE * 3
        for i in range(0, len(flat), step):
            universe = self.first_universe + i // step
            self.sock.sendto(self.packet(universe, flat[i:i + step], self.seq), (self.ip, PORT))
