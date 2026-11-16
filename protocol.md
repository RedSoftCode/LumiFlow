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
| `len` | payload length, 0-32 |
| payload | `len` bytes |
| `sum` | `0x55 ^ cmd ^ len ^` every payload byte |

| `cmd` | Name | Payload | Effect |
| --- | --- | --- | --- |
| 1 | HELLO | none | the lamp answers with its info line |
| 2 | SET | `key`, value (16 bits, little endian) | changes one setting, saves it, answers with the info line |
| 3 | RESET | none | default settings, answers, then restarts |
| 4 | BOOTLOADER | none | answers, then restarts into the chip's built-in loader for a firmware install (firmware 0.2.0+) |

| `key` | Setting | Values | Default |
| --- | --- | --- | --- |
| 1 | `pin`: GPIO of the data line | board dependent | 16 on the S2 Mini |
| 2 | `order`: color order of the strip | 0 GRB, 1 RGB, 2 BRG, 3 RBG, 4 GBR, 5 BGR | 0 |
| 3 | `max_ma`: power budget in mA | 0 = no limit | 2000 |
| 4 | `idle_ms`: fade to black after this long without a frame | 0 = never | 5000 |

Changing `pin` or `order` restarts the lamp (the USB port disappears for about a second).

## Answers (lamp → host)

One line of text per answer: `LF `, a JSON object, a line feed. The lamp never writes anything
else, and only writes when asked.

```
LF {"role":"lamp","fw":"0.1.0","proto":1,"board":"s2mini","leds":184,"pin":16,"order":"GRB","max_ma":8000,"idle_ms":5000,"dropped":0}
LF {"error":"unknown setting"}
```

`proto` is this document's version, `fw` the firmware's own version, `dropped` the number of
frames refused since power-up. Hosts must ignore fields they do not know.

## Compatibility rules

- `proto` only grows. A change that an older peer would misread gets a new number.
- New commands, settings and JSON fields can be added within a version; unknown commands and
  settings are answered with an error and otherwise ignored.
- A host must keep working with lamps of an older `proto` (colors always work); it may offer a
  firmware update, never force one.
