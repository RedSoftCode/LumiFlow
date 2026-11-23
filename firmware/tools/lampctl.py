#!/usr/bin/env python3
"""Read or change a LumiFlow lamp over USB (Linux/macOS; standard library only).

Examples:
  python3 lampctl.py /dev/ttyACM0
  python3 lampctl.py /dev/ttyACM0 --wifi-ssid Maison --wifi-pass
  python3 lampctl.py /dev/ttyACM0 --mqtt-host 192.168.1.175 --mqtt-user lumiflow --mqtt-pass
  python3 lampctl.py /dev/ttyACM0 --max-ma 8000 --order RGB

Password flags prompt without echo. String settings reboot the board; this utility reconnects.
Stop screen synchronization first so this program can use the USB port.
"""
import argparse
import getpass
import os
import select
import sys
import termios
import time
import tty

HELLO, SET, RESET, SET_STR, PAIR, UNPAIR = 1, 2, 3, 5, 6, 7
PIN, ORDER, MAX_MA, IDLE_MS, MQTT_PORT, SEGMENTS = 1, 2, 3, 4, 5, 6
WIFI_SSID, WIFI_PASS, MQTT_HOST, MQTT_USER, MQTT_PASS = 10, 11, 12, 13, 14
ORDERS = ["GRB", "RGB", "BRG", "RBG", "GBR", "BGR"]

def frame(cmd, payload=b""):
    total = 0x55 ^ cmd ^ len(payload)
    for b in payload:
        total ^= b
    return b"LFc" + bytes([cmd, len(payload)]) + payload + bytes([total])

def setting(key, value):
    return frame(SET, bytes([key, value & 0xFF, value >> 8]))

def string_setting(key, value):
    encoded = value.encode("utf-8")
    if not encoded or len(encoded) > 127:
        raise ValueError("La valeur doit contenir de 1 à 127 octets UTF-8.")
    return frame(SET_STR, bytes([key]) + encoded)

def ask(fd, request, timeout=3.0):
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

def transact(port, request):
    deadline = time.monotonic() + 15
    last_error = None
    while time.monotonic() < deadline:
        try:
            fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            os.set_blocking(fd, True)
            tty.setraw(fd)
            try:
                answer = ask(fd, request)
            finally:
                os.close(fd)
            if answer is not None:
                return answer
            last_error = "aucune réponse LF"
        except OSError as exc:
            last_error = exc.strerror or str(exc)
        time.sleep(0.5)
    raise RuntimeError(f"Impossible de lire la carte sur {port} : {last_error}")

def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("port", help="port USB de la lampe, par exemple /dev/ttyACM0")
    ap.add_argument("--max-ma", type=int, help="budget 5 V en mA, 0 = aucune limite")
    ap.add_argument("--order", choices=ORDERS, help="ordre des couleurs de la bande")
    ap.add_argument("--pin", type=int, help="GPIO utilisé pour les données LED")
    ap.add_argument("--idle-ms", type=int, help="fondu après ce nombre de ms sans image; 0 = jamais")
    ap.add_argument("--mqtt-port", type=int, help="port du broker MQTT, par défaut 1883")
    ap.add_argument("--wifi-ssid", help="nom du réseau Wi-Fi local")
    ap.add_argument("--wifi-pass", action="store_true", help="demander le mot de passe Wi-Fi sans l'afficher")
    ap.add_argument("--mqtt-host", help="adresse locale du broker MQTT")
    ap.add_argument("--mqtt-user", help="nom du compte MQTT")
    ap.add_argument("--mqtt-pass", action="store_true", help="demander le mot de passe MQTT sans l'afficher")
    ap.add_argument("--segments", type=int, help="zones de couleur annoncées au pont (1 pour une ampoule, 3-15 pour une bande)")
    ap.add_argument("--pair", action="store_true", help="chercher un pont en mode appairage pendant 2 minutes")
    ap.add_argument("--unpair", action="store_true", help="oublier le pont et revenir au mode USB / Wi-Fi")
    ap.add_argument("--reset", action="store_true", help="réinitialiser les paramètres de la carte")
    args = ap.parse_args()

    for name in ("max_ma", "idle_ms", "pin", "mqtt_port"):
        value = getattr(args, name)
        if value is not None and not 0 <= value <= 65535:
            ap.error(f"--{name.replace('_', '-')} doit être compris entre 0 et 65535")
    requests = []
    if args.reset:
        requests.append((frame(RESET), True))
    for key, value in ((MAX_MA, args.max_ma), (IDLE_MS, args.idle_ms), (MQTT_PORT, args.mqtt_port)):
        if value is not None:
            requests.append((setting(key, value), key == MQTT_PORT))
    if args.segments is not None:
        if not 1 <= args.segments <= 32:
            ap.error("--segments doit être compris entre 1 et 32")
        requests.append((setting(SEGMENTS, args.segments), False))
    if args.order is not None:
        requests.append((setting(ORDER, ORDERS.index(args.order)), True))
    if args.pin is not None:
        requests.append((setting(PIN, args.pin), True))
    strings = []
    if args.wifi_ssid is not None: strings.append((WIFI_SSID, args.wifi_ssid))
    if args.wifi_pass:
        value = getpass.getpass("Mot de passe Wi-Fi : ")
        if not value: ap.error("Le mot de passe Wi-Fi ne peut pas être vide.")
        strings.append((WIFI_PASS, value))
    if args.mqtt_host is not None: strings.append((MQTT_HOST, args.mqtt_host))
    if args.mqtt_user is not None: strings.append((MQTT_USER, args.mqtt_user))
    if args.mqtt_pass:
        value = getpass.getpass("Mot de passe MQTT : ")
        if not value: ap.error("Le mot de passe MQTT ne peut pas être vide.")
        strings.append((MQTT_PASS, value))
    for key, value in strings:
        try: requests.append((string_setting(key, value), True))
        except ValueError as exc: ap.error(str(exc))
    if args.unpair:
        requests.append((frame(UNPAIR), True))
    if args.pair:
        requests.append((frame(PAIR), False))
    if not requests:
        requests.append((frame(HELLO), False))

    try:
        for index, (request, restarts) in enumerate(requests):
            answer = transact(args.port, request)
            print(answer)
            if restarts and index + 1 < len(requests):
                time.sleep(2.0)
    except (OSError, RuntimeError) as exc:
        sys.exit(f"{exc}. Vérifie que la synchro est arrêtée, que la carte est branchée et que ton compte a accès au port USB.")

if __name__ == "__main__":
    main()
