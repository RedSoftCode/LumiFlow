#!/usr/bin/env python3
"""Read or change the settings of a Lumiflow lamp over USB (Linux, macOS; no dependency).

  lampctl.py /dev/ttyACM0                  show the lamp's version and settings
  lampctl.py /dev/ttyACM0 --max-ma 8000    power supply budget (here 5 V 10 A, with a margin)
  lampctl.py /dev/ttyACM0 --order RGB      color order of the strip
  lampctl.py /dev/ttyACM0 --pin 16         data pin
  lampctl.py /dev/ttyACM0 --idle-ms 5000   fade to black after 5 s without a picture (0 = never)
  lampctl.py /dev/ttyACM0 --reset          back to the default settings

Stop the sync in Lumiflow first: only one program can use the port at a time.
"""
import argparse
import os
import select
import sys
import termios
import time
import tty

HELLO, SET, RESET = 1, 2, 3
PIN, ORDER, MAX_MA, IDLE_MS = 1, 2, 3, 4
ORDERS = ["GRB", "RGB", "BRG", "RBG", "GBR", "BGR"]


def frame(cmd, payload=b""):
    """A control frame: 'L' 'F' 'c' cmd len payload sum (see protocol.md)."""
    total = 0x55 ^ cmd ^ len(payload)
    for b in payload:
        total ^= b
    return b"LFc" + bytes([cmd, len(payload)]) + payload + bytes([total])


def setting(key, value):
    return frame(SET, bytes([key, value & 0xFF, value >> 8]))


def ask(fd, request, timeout=2.0):
    """Send one frame and return the lamp's answer (the text after 'LF ')."""
    termios.tcflush(fd, termios.TCIFLUSH)
    os.write(fd, request)
    data, end = b"", time.monotonic() + timeout
    while time.monotonic() < end:
        if select.select([fd], [], [], 0.1)[0]:
            data += os.read(fd, 512)
            for line in data.split(b"\n")[:-1]:
                if line.startswith(b"LF "):
                    return line[3:].decode(errors="replace").strip()
    return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("port", help="serial port of the lamp, e.g. /dev/ttyACM0")
    ap.add_argument("--max-ma", type=int, help="power budget in mA, 0 = no limit")
    ap.add_argument("--order", choices=ORDERS, help="color order of the strip")
    ap.add_argument("--pin", type=int, help="GPIO of the data line")
    ap.add_argument("--idle-ms", type=int, help="fade to black after this many ms without a frame")
    ap.add_argument("--reset", action="store_true", help="restore the default settings")
    args = ap.parse_args()

    for name in ("max_ma", "idle_ms", "pin"):
        value = getattr(args, name)
        if value is not None and not 0 <= value <= 65535:
            sys.exit(f"--{name.replace('_', '-')} must be between 0 and 65535")

    requests = []
    if args.reset:
        requests.append(frame(RESET))
    if args.max_ma is not None:
        requests.append(setting(MAX_MA, args.max_ma))
    if args.idle_ms is not None:
        requests.append(setting(IDLE_MS, args.idle_ms))
    if args.order is not None:
        requests.append(setting(ORDER, ORDERS.index(args.order)))
    if args.pin is not None:
        requests.append(setting(PIN, args.pin))
    if not requests:
        requests.append(frame(HELLO))

    try:
        fd = os.open(args.port, os.O_RDWR | os.O_NOCTTY)
    except OSError as e:
        sys.exit(f"Cannot open {args.port}: {e.strerror}. Is the lamp plugged in, the sync stopped, "
                 "and are you in the uucp / dialout group?")
    try:
        tty.setraw(fd)
        for i, request in enumerate(requests):
            if i:
                time.sleep(1.5)  # the lamp restarts after some settings
            answer = ask(fd, request)
            if answer is None:
                sys.exit("No answer. Is this a Lumiflow lamp, with firmware 0.1.0 or later?")
            print(answer)
    finally:
        os.close(fd)


if __name__ == "__main__":
    main()
