import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from lumiflow import config  # noqa: E402
from lumiflow.colors import adjust, smooth_step  # noqa: E402
from lumiflow.drivers import DRIVERS  # noqa: E402
from lumiflow.drivers.artnet import ArtNetDriver  # noqa: E402
from lumiflow.drivers.ddp import DDPDriver  # noqa: E402
from lumiflow.drivers.e131 import E131Driver  # noqa: E402
from lumiflow.drivers.govee import GoveeDriver  # noqa: E402
from lumiflow.zones import build_zones, reorder, scale_layout  # noqa: E402


class Zones(unittest.TestCase):
    def test_scale_layout_totals(self):
        for n in range(1, 120):
            self.assertEqual(sum(scale_layout((3, 5, 3, 4), n)), n)
        self.assertEqual(scale_layout((3, 5, 3, 4), 15), (3, 5, 3, 4))

    def test_zone_count_and_order(self):
        zones = build_zones((3, 5, 3, 4))
        self.assertEqual(len(zones), 15)
        self.assertEqual(zones[0][0], 0)          # starts on the left edge...
        self.assertGreater(zones[0][2], 36)       # ...in the lower half
        self.assertEqual(zones[3][2], 0)          # then the top row

    def test_reorder(self):
        self.assertEqual(reorder([1, 2, 3, 4], False, 1), [2, 3, 4, 1])
        self.assertEqual(reorder([1, 2, 3], True, 0), [3, 2, 1])


class Colors(unittest.TestCase):
    def test_attack_is_faster_than_release(self):
        up = smooth_step([(0, 0, 0)], [(60, 60, 60)], 0.3, 0.9)[0][0]
        down = smooth_step([(60, 60, 60)], [(0, 0, 0)], 0.3, 0.9)[0][0]
        self.assertGreater(up, 60 - down)

    def test_no_smoothing(self):
        self.assertEqual(smooth_step([(0, 0, 0)], [(100, 50, 0)], 1.0, 1.0)[0], (100, 50, 0))

    def test_adjust_brightness(self):
        self.assertAlmostEqual(adjust((255, 255, 255), 1, 1, 50)[0], 127.5, places=1)


class Drivers(unittest.TestCase):
    def test_govee_packet_checksum(self):
        pkt = GoveeDriver.packet(0xB1, [1])
        self.assertEqual(pkt[:4], bytes([0xBB, 0x00, 0x01, 0xB1]))
        x = 0
        for b in pkt[:-1]:
            x ^= b
        self.assertEqual(pkt[-1], x)

    def test_govee_limits(self):
        self.assertEqual(GoveeDriver.max_leds, 28)

    def test_ddp_header(self):
        pkts = DDPDriver.packets([(1, 2, 3)] * 10, seq=3)
        self.assertEqual(len(pkts), 1)
        flags, seq, _t, _i, off, ln = struct.unpack(">BBBBIH", pkts[0][:10])
        self.assertEqual((flags, seq, off, ln), (0x41, 3, 0, 30))
        self.assertEqual(pkts[0][10:13], bytes((1, 2, 3)))

    def test_ddp_splits_big_frames(self):
        pkts = DDPDriver.packets([(1, 1, 1)] * 600)  # 1800 bytes
        self.assertEqual(len(pkts), 2)
        self.assertEqual(pkts[0][0] & 1, 0)   # no push on the first
        self.assertEqual(pkts[1][0] & 1, 1)   # push on the last
        self.assertEqual(struct.unpack(">I", pkts[1][4:8])[0], 1440)

    def test_e131_matches_spec_lengths(self):
        d = E131Driver("127.0.0.1")
        pkt = d.packet(1, bytes(512), 7)
        self.assertEqual(len(pkt), 638)
        self.assertEqual(struct.unpack(">H", pkt[16:18])[0], 0x726E)
        self.assertEqual(struct.unpack(">H", pkt[38:40])[0], 0x7258)
        self.assertEqual(struct.unpack(">H", pkt[115:117])[0], 0x720B)
        self.assertEqual(pkt[4:16], b"ASC-E1.17\x00\x00\x00")
        self.assertEqual(struct.unpack(">H", pkt[113:115])[0], 1)  # universe

    def test_artnet(self):
        pkt = ArtNetDriver.packet(2, bytes((9, 8, 7)), 5)
        self.assertEqual(pkt[:8], b"Art-Net\x00")
        self.assertEqual(struct.unpack("<H", pkt[8:10])[0], 0x5000)
        self.assertEqual(struct.unpack(">H", pkt[16:18])[0], 4)  # padded to even length
        self.assertEqual(pkt[18:21], bytes((9, 8, 7)))

    def test_registry(self):
        self.assertEqual(set(DRIVERS), {"govee", "wled", "e131", "artnet"})


class Config(unittest.TestCase):
    def test_clean_rejects_bad_values(self):
        c = config.clean({"fps": 9999, "smooth": "abc", "layout": [0, 0, 0, 0],
                          "unknown": 1, "brightness": 0})
        self.assertEqual(c["fps"], 240)
        self.assertNotIn("smooth", c)
        self.assertNotIn("layout", c)
        self.assertNotIn("unknown", c)
        self.assertEqual(c["brightness"], 1)


class EngineIntegration(unittest.TestCase):
    def test_engine_streams_ddp_and_stops_cleanly(self):
        listener = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            listener.bind(("127.0.0.1", 4048))
        except OSError:
            self.skipTest("port 4048 busy")
        listener.settimeout(5)
        with tempfile.TemporaryDirectory() as tmp:
            env = dict(os.environ, LUMIFLOW_CONFIG_DIR=tmp, LUMIFLOW_FAKE_CAPTURE="1")
            with open(os.path.join(tmp, "config.json"), "w") as f:
                json.dump({"driver": "wled", "ip": "127.0.0.1", "leds": 20, "fps": 60}, f)
            p = subprocess.Popen([sys.executable, "-m", "lumiflow", "engine"], env=env,
                                 stdout=subprocess.PIPE, text=True,
                                 cwd=os.path.join(os.path.dirname(__file__), ".."))
            data, _ = listener.recvfrom(4096)
            self.assertEqual(len(data), 10 + 20 * 3)
            import time
            time.sleep(0.6)  # let it emit a few preview frames
            p.send_signal(2)
            out, _ = p.communicate(timeout=10)
        events = [json.loads(line) for line in out.splitlines()]
        states = [e["v"] for e in events if e["e"] == "state"]
        self.assertIn("running", states)
        self.assertEqual(states[-1], "stopped")
        colors = [e for e in events if e["e"] == "colors"]
        self.assertTrue(colors and len(colors[0]["c"]) == 20)
        listener.close()


if __name__ == "__main__":
    unittest.main()
