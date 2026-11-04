"""E1.31 / sACN (unicast), 170 RGB LEDs per universe. Used by many LED controllers."""
import struct
import uuid

from .base import Driver

PORT = 5568
LEDS_PER_UNIVERSE = 170
_ACN_ID = b"ASC-E1.17\x00\x00\x00"


class E131Driver(Driver):
    id = "e131"
    label = "E1.31 / sACN"
    default_leds = 60
    max_leds = 1020
    note = "Starts at universe 1; 170 LEDs per universe."

    def __init__(self, ip, **options):
        super().__init__(ip, **options)
        self.cid = uuid.uuid4().bytes
        self.seq = 0
        self.first_universe = int(options.get("universe", 1))

    def packet(self, universe, dmx, seq):
        """Build one E1.31 data packet (lengths as in the spec: 512 channels -> 0x726E/0x7258/0x720B)."""
        n = len(dmx) + 1                 # property values: start code + data
        dmp = 10 + n                     # DMP layer
        framing = 77 + dmp               # framing layer + DMP
        root = 22 + framing              # root layer (after preamble) + framing
        pkt = struct.pack(">HH12s", 0x0010, 0x0000, _ACN_ID)
        pkt += struct.pack(">H", 0x7000 | root) + struct.pack(">I", 0x00000004) + self.cid
        pkt += struct.pack(">H", 0x7000 | framing) + struct.pack(">I", 0x00000002)
        pkt += b"Lumiflow".ljust(64, b"\x00")
        pkt += struct.pack(">BHBBH", 100, 0, seq & 0xFF, 0, universe)
        pkt += struct.pack(">H", 0x7000 | dmp) + struct.pack(">BBHHH", 0x02, 0xA1, 0x0000, 0x0001, n)
        pkt += b"\x00" + bytes(dmx)
        return pkt

    def send(self, colors):
        self.seq = (self.seq + 1) & 0xFF
        flat = [int(c) & 255 for rgb in colors for c in rgb]
        step = LEDS_PER_UNIVERSE * 3
        for i in range(0, len(flat), step):
            universe = self.first_universe + i // step
            self.sock.sendto(self.packet(universe, flat[i:i + step], self.seq), (self.ip, PORT))
