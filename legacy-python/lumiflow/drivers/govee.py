"""Govee strips over the local network (LAN control must be enabled in the Govee app).

Uses the "razer" segment protocol: a binary packet ``BB 00 <len> <cmd> <data> <xor>``
wrapped in base64 inside a JSON message, sent by UDP to port 4003. The strip falls back to
its normal mode after about a minute without data, and powers its Wi-Fi chip down when idle,
so :meth:`start` wakes it up with several packets.
Tested on a Govee Gaming Light Strip G1 (accepts at most 28 colors)."""
import base64
import json
import time

from .base import Driver

PORT = 4003
PACKET_MAX = 84  # 2 + 3*N must fit in one byte


class GoveeDriver(Driver):
    id = "govee"
    label = "Govee (LAN)"
    default_leds = 28
    max_leds = 28  # observed on a G1: 29+ colors switch the strip off
    note = "Enable LAN Control in the Govee Home app first."

    def _send_json(self, cmd, data):
        msg = {"msg": {"cmd": cmd, "data": data}}
        self.sock.sendto(json.dumps(msg).encode(), (self.ip, PORT))

    @staticmethod
    def packet(command, data, len_offset=0):
        pkt = bytes([0xBB, 0x00, (len(data) + len_offset) & 0xFF, command]) + bytes(data)
        checksum = 0
        for b in pkt:
            checksum ^= b
        return pkt + bytes([checksum])

    def _razer(self, command, data):
        pt = base64.b64encode(self.packet(command, data, self.options.get("len_offset", 0)))
        self._send_json("razer", {"pt": pt.decode()})

    def _enable(self, on):
        self._razer(0xB1, [1 if on else 0])

    def start(self):
        for _ in range(3):
            self._send_json("turn", {"value": 1})
            time.sleep(0.3)
        self._send_json("brightness", {"value": 100})
        time.sleep(0.2)
        self._enable(True)
        time.sleep(0.3)

    def send(self, colors):
        if len(colors) > PACKET_MAX:
            raise ValueError("too many colors for one Govee packet")
        data = [0, len(colors)]  # 0 = distinct segments (no gradient)
        for r, g, b in colors:
            data += [int(r), int(g), int(b)]
        self._razer(0xB0, data)

    def send_single(self, color):
        r, g, b = color
        self._send_json("colorwc", {"color": {"r": int(r), "g": int(g), "b": int(b)},
                                    "colorTemInKelvin": 0})

    def stop(self, turn_off=False):
        self._enable(False)
        if turn_off:
            for _ in range(2):
                self._send_json("turn", {"value": 0})
                time.sleep(0.2)
