"""DDP (Distributed Display Protocol) - used by WLED and many pixel controllers.

In WLED nothing needs to be enabled: it listens for DDP on UDP port 4048 and returns to
its normal effect a few seconds after the last packet."""
import struct

from .base import Driver

PORT = 4048
MAX_BYTES = 1440  # per packet, as recommended by the DDP spec


class DDPDriver(Driver):
    id = "wled"
    label = "WLED / DDP"
    default_leds = 60
    max_leds = 1000
    note = "Works with WLED out of the box (UDP port 4048)."

    def __init__(self, ip, **options):
        super().__init__(ip, **options)
        self.seq = 0

    @staticmethod
    def packets(colors, seq=1):
        """Split the pixel data in DDP packets (header: 10 bytes)."""
        payload = b"".join(bytes((int(r) & 255, int(g) & 255, int(b) & 255)) for r, g, b in colors)
        out = []
        for off in range(0, len(payload), MAX_BYTES):
            chunk = payload[off:off + MAX_BYTES]
            last = off + MAX_BYTES >= len(payload)
            flags = 0x40 | (0x01 if last else 0)  # version 1, PUSH on the last packet
            header = struct.pack(">BBBBIH", flags, seq & 0x0F, 0x01, 0x01, off, len(chunk))
            out.append(header + chunk)
        return out

    def send(self, colors):
        self.seq = (self.seq % 15) + 1
        for pkt in self.packets(colors, self.seq):
            self.sock.sendto(pkt, (self.ip, PORT))
