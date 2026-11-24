# Lumiflow lamp protocol

Version **1**. This is the contract between the desktop app (or any other software) and a lamp
running the firmware in [`firmware/`](firmware/). Both sides only rely on what is written here.

A lamp is a byte stream: today USB serial (native USB CDC; on boards with a USB-serial chip,
2 000 000 baud, 8N1). Two kinds of frames travel on it. A frame with a wrong checksum is ignored.

## Color frames (host → lamp)

The AWA format of HyperSerialESP32, so software written for it works unchanged.

| Bytes | Content |
| --- | --- |
| `'A' 'w' 'a'` | start |
| `hi lo` | number of LEDs **minus one**, big endian (at most 1000 LEDs) |
| `crc` | `hi ^ lo ^ 0x55` |
| `R G B` × LEDs | colors, 0-255, in strip order |
| `f1 f2 ext` | checksums of the color bytes |

Checksums, starting from `f1 = f2 = ext = 0` and an 8-bit counter `pos = 0`, for each color byte `b`:
`f1 = (f1 + b) % 255`, `f2 = (f2 + f1) % 255`, `ext = (ext + (b ^ pos)) % 255`, `pos = pos + 1`
(wrapping at 256). If `ext` ends at `0x41` it is sent as `0xaa`.

The lamp shows a frame as soon as it is complete. It adapts to the number of LEDs in the frame.
Colors are final: the lamp only dims them, all by the same factor, when the frame would exceed
its power budget (`max_ma`). When no frame arrives for `idle_ms`, the lamp fades to black; send a
frame at least once per second to keep a still picture.

## Control frames (host → lamp)

| Bytes | Content |
| --- | --- |
| `'L' 'F' 'c'` | start |
| `cmd` | command |
| `len` | payload length, 0-128 |
| payload | `len` bytes |
| `sum` | `0x55 ^ cmd ^ len ^` every payload byte |

| `cmd` | Name | Payload | Effect |
| --- | --- | --- | --- |
| 1 | HELLO | none | the lamp answers with its info line |
| 2 | SET | `key`, value (16 bits, little endian) | changes one setting, saves it, answers with the info line |
| 3 | RESET | none | default settings, answers, then restarts |
| 4 | BOOTLOADER | none | answers, then restarts into the chip's built-in loader for a firmware install (firmware 0.2.0+) |
| 5 | SET_STR | `key`, UTF-8 bytes | saves one string setting, answers, then restarts (firmware 0.3.0+) |
| 6 | PAIR | none | looks for a bridge in pairing mode for 2 minutes (firmware 0.4.0+, see "Bridge protocol") |
| 7 | UNPAIR | none | forgets its bridge and restarts in USB / Wi-Fi mode (firmware 0.4.0+) |

| `key` | Setting | Values | Default |
| --- | --- | --- | --- |
| 1 | `pin`: GPIO of the data line | board dependent | 16 on the S2 Mini |
| 2 | `order`: color order of the strip | 0 GRB, 1 RGB, 2 BRG, 3 RBG, 4 GBR, 5 BGR | 0 |
| 3 | `max_ma`: power budget in mA | 0 = no limit | 2000 |
| 4 | `idle_ms`: fade to black after this long without a frame | 0 = never | 5000 |
| 5 | `mqtt_port`: local MQTT broker port | 1-65535 | 1883 |
| 6 | `segments`: color zones announced to a bridge | 1-32 | 1 |
| 10 | `wifi_ssid`: Wi-Fi network name | 1-127 UTF-8 bytes | unset |
| 11 | `wifi_pass`: Wi-Fi password | 1-127 UTF-8 bytes | unset |
| 12 | `mqtt_host`: MQTT broker host/IP | 1-127 UTF-8 bytes | unset |
| 13 | `mqtt_user`: MQTT account name | 1-127 UTF-8 bytes | unset |
| 14 | `mqtt_pass`: MQTT password | 1-127 UTF-8 bytes | unset |

Changing `pin` or `order` restarts the lamp (the USB port disappears for about a second).

For `SET_STR`, payload byte 0 is the key and the remaining 0-127 bytes are its UTF-8 value.
The 128-byte parser limit includes the key byte. Firmware 0.3.1 requires
both MQTT username and password before connecting; credentials are kept in ESP32 NVS and are
never included in status or discovery messages. MQTT is plain TCP in this version: use it only
on the trusted home LAN, never forward port 1883 to the Internet.

## Answers (lamp → host)

One line of text per answer: `LF `, a JSON object, a line feed. The lamp never writes anything
else, and only writes when asked.

```
LF {"role":"lamp","fw":"0.1.0","proto":1,"board":"s2mini","leds":184,"pin":16,"order":"GRB","max_ma":8000,"idle_ms":5000,"dropped":0}
LF {"error":"unknown setting"}
```

`proto` is this document's version, `fw` the firmware's own version, `dropped` the number of
frames refused since power-up. Hosts must ignore fields they do not know.

Since firmware 0.3.1 the line also carries the network state (`wifi`, `mqtt`, `ip`) and, since
0.4.1, `sync` (the USB screen sync is running) and which network settings are stored:
`has_ssid`, `has_wifi_pass`, `has_mqtt_host`, `has_mqtt_user`, `has_mqtt_pass`. The values
themselves are never sent back.

## Compatibility rules

- `proto` only grows. A change that an older peer would misread gets a new number.
- New commands, settings and JSON fields can be added within a version; unknown commands and
  settings are answered with an error and otherwise ignored.
- A host must keep working with lamps of an older `proto` (colors always work); it may offer a
  firmware update, never force one.

---

# Bridge protocol

Version **1**. A *bridge* is an ESP32 wired to the network (Ethernet) that drives *radio lamps*
over ESP-NOW, like a Hue Bridge drives its bulbs. It works on its own: Lumiflow is only needed for
screen sync, Home Assistant (through MQTT) for everything else. A lamp still speaks the USB
protocol above when it is plugged into a PC.

```
Lumiflow (PC) ──UDP 4210──► bridge ──ESP-NOW broadcast──► lamps
Home Assistant ◄──MQTT──► bridge ──ESP-NOW unicast──────► lamp
```

## Screen sync stream (Lumiflow → bridge, UDP port 4210)

Lumiflow sends the colors of the whole screen edge, the *ring*, at most 60 times per second, and at
least once per second while syncing. The ring always runs clockwise as seen from the front,
starting at the bottom-left corner: left side (bottom → top), top (left → right), right side
(top → bottom), bottom (right → left), whatever the way the USB strip is wired.

| Bytes | Content |
| --- | --- |
| `'L' 'F' 'B'` | start |
| `1` | version |
| `type` | 1 = ring, 2 = stop (lamps go back to their normal state at once) |
| `seq` | frame counter, wraps at 256 |
| `l t r b` | number of ring colors on each side, 4 × u16 little endian (ring only) |
| `R G B` × (l+t+r+b) | the ring colors, at most 256 (ring only) |

The bridge maps the ring onto the lamps of the active *entertainment area* (see MQTT). A lamp
that receives nothing for 2 s, or a `stop`, goes back to the state Home Assistant gave it.

## Entertainment areas

An area places lamps around the screen. Each lamp has one or more *segments* (a bulb has one, a
strip or gradient lamp several); each segment takes the average color of a part of the ring,
given as fractions of the ring, `from` → `to` (0-1, clockwise from bottom-left, may wrap past 1).
The right side of the screen is roughly `0.5-0.75` with the default proportions [3, 5, 3, 4]
(left 0-0.2, top 0.2-0.53, right 0.53-0.73, bottom 0.73-1). `intensity` (0-1) dims a lamp,
`smooth` (0-1) softens it (far lamps look better calmer).

```json
{"active": "bureau",
 "areas": {"bureau": {"name": "Bureau", "lamps": [
   {"lamp": 2, "intensity": 0.8, "smooth": 0.3, "segments": [[0.53, 0.73]]},
   {"lamp": 3, "intensity": 1.0, "smooth": 0.0, "segments": [[0.2, 0.3], [0.3, 0.4], [0.4, 0.53]]}]}}}
```

## Radio (bridge ↔ lamps, ESP-NOW)

Every packet starts with `'L' 'F'`, a version (`1`) and a type. The bridge and its lamps use one
fixed Wi-Fi channel (default 1, a setting of the bridge). Payloads stay within 250 bytes.

| Type | Name | Direction | Payload |
| --- | --- | --- | --- |
| `0x01` | HELLO | lamp → broadcast | `leds` u16, `segments` u8, `fw` (8 bytes, zero padded), `board` (8 bytes) |
| `0x02` | WELCOME | bridge → lamp | `lamp id` u8, `channel` u8, `bridge id` u32 |
| `0x03` | STATE | lamp → bridge | `on` u8, `r g b`, `bri` u8, `rssi` i8, `streaming` u8 |
| `0x10` | STREAM | bridge → broadcast | `seq` u8, `count` u8, then `count` × (`lamp id` u8, `n` u8, `R G B` × n) |
| `0x20` | SET | bridge → lamp | `on` u8, `r g b`, `bri` u8, `transition` u16 (ms) |
| `0x21` | IDENTIFY | bridge → lamp | none: the lamp blinks 3 times |
| `0x22` | FORGET | bridge → lamp | none: the lamp forgets its bridge and waits for a new one |

Pairing: a lamp that has no bridge sends HELLO on every channel in turn. A bridge in pairing mode
(2 minutes, started from MQTT) answers with WELCOME; the lamp saves the bridge's MAC, its id and
the channel, then sends STATE. A paired lamp sends STATE when its state changes and every 10 s;
the bridge marks it offline after 35 s of silence. STREAM is broadcast once per frame (several
packets if it does not fit in one); a lamp only reads its own entry. A lamp interpolates its
`n` colors over all its LEDs.

## MQTT (bridge ↔ Home Assistant)

Prefix `lumiflow/bridge/<bridge id>/` (the id is the last 3 bytes of the MAC, in hex).

| Topic | Direction | Content |
| --- | --- | --- |
| `status` | bridge → (retained) | `{"online":true,"fw":"…","ip":"…","channel":1,"pairing":false,"streaming":false,"fps":0,"active":"bureau","lamps":[{"id":2,"mac":"…","leds":60,"segments":3,"online":true,"rssi":-60}]}` |
| `cmd` | → bridge | `{"pair":120}`, `{"identify":2}`, `{"forget":2}`, `{"rename":[2,"Lampe droite"]}`, `{"channel":6}`, `{"stop":true}` |
| `entertainment` | → bridge (retained) | the areas, as above; the bridge keeps a copy |
| `lamp/<id>/set`, `lamp/<id>/state` | HA ↔ bridge | Home Assistant JSON light schema |
| `availability` | bridge → (retained, last will) | `online` / `offline` |

Each lamp is announced to Home Assistant with MQTT discovery
(`homeassistant/light/lfb_<bridge>_<id>/config`). Changing a lamp from Home Assistant while it is
syncing takes it out of the sync until the stream stops (as Hue does).
