//! Talking to a board running the Lumiflow firmware: who is it, what are its settings, change
//! them. The wire format is described in `protocol.md` at the root of the repository.

use std::time::{Duration, Instant};

use crate::tty::{list_ports, Port, PortInfo, Tty};

pub const CMD_HELLO: u8 = 1;
pub const CMD_SET: u8 = 2;
pub const CMD_RESET: u8 = 3;
/// Restart into the chip's built-in loader, to install a new firmware (firmware 0.2.0+).
pub const CMD_BOOTLOADER: u8 = 4;
/// Saves one text setting, then restarts the board (firmware 0.3.0+).
pub const CMD_SET_STR: u8 = 5;

pub const KEY_PIN: u8 = 1;
pub const KEY_ORDER: u8 = 2;
pub const KEY_MAX_MA: u8 = 3;
pub const KEY_IDLE_MS: u8 = 4;
pub const KEY_MQTT_PORT: u8 = 5;
// Text settings (CMD_SET_STR), firmware 0.3.0+
pub const KEY_WIFI_SSID: u8 = 10;
pub const KEY_WIFI_PASS: u8 = 11;
pub const KEY_MQTT_HOST: u8 = 12;
pub const KEY_MQTT_USER: u8 = 13;
pub const KEY_MQTT_PASS: u8 = 14;
/// Longest text value a board accepts, in UTF-8 bytes.
pub const MAX_STR_LEN: usize = 127;

/// Espressif's USB vendor id, and the product id of the ESP32-S2's built-in loader.
pub const USB_ESPRESSIF: u16 = 0x303a;
pub const USB_S2_LOADER: u16 = 0x0002;

/// What a lamp says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LampInfo {
    pub role: String,
    pub fw: String,
    pub proto: u32,
    pub board: String,
    pub leds: u32,
    pub pin: u32,
    pub order: String,
    pub max_ma: u32,
    pub idle_ms: u32,
    /// Connected to the Wi-Fi network (firmware 0.3.0+; false on older ones).
    pub wifi: bool,
    /// Connected to the MQTT broker (Home Assistant / Focus Home).
    pub mqtt: bool,
    /// Its address on the Wi-Fi network, empty when not connected.
    pub ip: String,
    /// Paired with a Lumiflow bridge: it then leaves Wi-Fi and listens to the bridge by radio.
    pub paired: bool,
    /// The USB screen sync is running (firmware 0.4.1+).
    pub sync: bool,
    /// Which network settings are stored in the board (firmware 0.4.1+; `None` on older ones).
    pub stored: Option<StoredNet>,
}

/// Which Wi-Fi / MQTT settings a board has stored. The values themselves never leave the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StoredNet {
    pub ssid: bool,
    pub wifi_pass: bool,
    pub mqtt_host: bool,
    pub mqtt_user: bool,
    pub mqtt_pass: bool,
}

impl StoredNet {
    /// Everything the board needs before it even tries the MQTT broker.
    pub fn mqtt_ready(&self) -> bool {
        self.ssid && self.mqtt_host && self.mqtt_user && self.mqtt_pass
    }
}

/// `'L' 'F' 'c' cmd len payload sum`
pub fn control_frame(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![b'L', b'F', b'c', cmd, payload.len() as u8];
    out.extend_from_slice(payload);
    out.push(
        payload
            .iter()
            .fold(0x55 ^ cmd ^ payload.len() as u8, |s, b| s ^ b),
    );
    out
}

/// The fields of a flat JSON object (`{"a":"text","b":12}`), which is all a lamp ever sends.
fn flat_json(s: &str) -> Option<Vec<(String, String)>> {
    let s = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let (key, after) = rest.strip_prefix('"')?.split_once('"')?;
        let after = after.trim_start().strip_prefix(':')?.trim_start();
        let (value, after) = match after.strip_prefix('"') {
            Some(text) => text.split_once('"')?,
            None => {
                let end = after.find(',').unwrap_or(after.len());
                (after[..end].trim(), &after[end..])
            }
        };
        out.push((key.to_string(), value.to_string()));
        rest = after.trim_start();
        rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
    }
    Some(out)
}

/// Reads an answer (the text after `LF `). A lamp's own error message becomes an `Err`.
pub fn parse_info(answer: &str) -> Result<LampInfo, String> {
    let fields = flat_json(answer).ok_or("the board sent an answer that cannot be read")?;
    let get = |k: &str| {
        fields
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    if let Some(e) = get("error") {
        return Err(e.to_string());
    }
    let num = |k: &str| get(k).and_then(|v| v.parse().ok()).unwrap_or(0);
    let text = |k: &str| get(k).unwrap_or("").to_string();
    let flag = |k: &str| get(k) == Some("true");
    let info = LampInfo {
        role: text("role"),
        fw: text("fw"),
        proto: num("proto"),
        board: text("board"),
        leds: num("leds"),
        pin: num("pin"),
        order: text("order"),
        max_ma: num("max_ma"),
        idle_ms: num("idle_ms"),
        wifi: flag("wifi"),
        mqtt: flag("mqtt"),
        ip: text("ip"),
        paired: flag("paired"),
        sync: flag("sync"),
        stored: get("has_ssid").map(|_| StoredNet {
            ssid: flag("has_ssid"),
            wifi_pass: flag("has_wifi_pass"),
            mqtt_host: flag("has_mqtt_host"),
            mqtt_user: flag("has_mqtt_user"),
            mqtt_pass: flag("has_mqtt_pass"),
        }),
    };
    if info.fw.is_empty() {
        return Err("the board did not say which firmware it runs".into());
    }
    Ok(info)
}

/// Sends one control frame and waits for the lamp's answer line.
pub fn ask(port: &mut dyn Port, frame: &[u8], timeout: Duration) -> Result<String, String> {
    // forget anything left from before (an old answer, noise at power-up)
    let mut buf = [0u8; 256];
    while port
        .read(&mut buf, Duration::ZERO)
        .map_err(|e| e.to_string())?
        > 0
    {}
    port.write_all(frame).map_err(|e| e.to_string())?;
    let end = Instant::now() + timeout;
    let mut data: Vec<u8> = Vec::new();
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("the board did not answer".into());
        }
        let n = port
            .read(&mut buf, left.min(Duration::from_millis(100)))
            .map_err(|e| e.to_string())?;
        data.extend_from_slice(&buf[..n]);
        while let Some(nl) = data.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = data.drain(..=nl).collect();
            if let Some(answer) = line.strip_prefix(b"LF ") {
                return Ok(String::from_utf8_lossy(answer).trim().to_string());
            }
        }
        if data.len() > 4096 {
            return Err("the board is sending something else than answers".into());
        }
    }
}

pub fn hello(port: &mut dyn Port) -> Result<LampInfo, String> {
    parse_info(&ask(
        port,
        &control_frame(CMD_HELLO, &[]),
        Duration::from_millis(600),
    )?)
}

/// Changes one setting; the lamp saves it and answers with its new state.
pub fn set(port: &mut dyn Port, key: u8, value: u16) -> Result<LampInfo, String> {
    let frame = control_frame(CMD_SET, &[key, value as u8, (value >> 8) as u8]);
    parse_info(&ask(port, &frame, Duration::from_secs(2))?)
}

/// The control frame that saves one text setting (Wi-Fi network, broker...).
pub fn set_str_frame(key: u8, value: &str) -> Result<Vec<u8>, String> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_STR_LEN {
        return Err(format!("the value must be 1 to {MAX_STR_LEN} bytes long"));
    }
    let mut payload = Vec::with_capacity(bytes.len() + 1);
    payload.push(key);
    payload.extend_from_slice(bytes);
    Ok(control_frame(CMD_SET_STR, &payload))
}

/// Saves one text setting. The board answers with its state, then restarts: its USB port
/// disappears for a moment (use [`wait_for`] before talking to it again).
pub fn set_str(port: &mut dyn Port, key: u8, value: &str) -> Result<LampInfo, String> {
    let frame = set_str_frame(key, value)?;
    parse_info(&ask(port, &frame, Duration::from_secs(2))?)
}

/// Is version `a` (like "0.2.0") more recent than `b`? Unreadable parts count as 0.
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u32> {
        v.split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// What is plugged into a USB port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Board {
    /// Runs the Lumiflow firmware.
    Lamp(LampInfo),
    /// An ESP32-S2 waiting in its built-in loader: ready for a first install.
    Loader,
    /// An Espressif board that runs something else (another firmware, or nothing that answers).
    Other,
}

/// Looks at one port. Only Espressif boards are ever written to: other serial devices (modems,
/// printers...) are left alone.
pub fn identify(port: &PortInfo) -> Option<Board> {
    match port.usb {
        Some((USB_ESPRESSIF, USB_S2_LOADER)) => Some(Board::Loader),
        Some((USB_ESPRESSIF, _)) => {
            let Ok(mut tty) = Tty::open(&port.path) else {
                return Some(Board::Other);
            };
            Some(hello(&mut tty).map(Board::Lamp).unwrap_or(Board::Other))
        }
        _ => None,
    }
}

/// Every Espressif board plugged in, with what it is.
pub fn scan() -> Vec<(PortInfo, Board)> {
    list_ports()
        .into_iter()
        .filter_map(|p| identify(&p).map(|b| (p, b)))
        .collect()
}

/// Waits until a board of the wanted kind shows up (boards disappear for a moment when they
/// restart). Returns its port.
pub fn wait_for(want_loader: bool, timeout: Duration) -> Option<(PortInfo, Board)> {
    let end = Instant::now() + timeout;
    loop {
        let found = scan().into_iter().find(|(_, b)| match b {
            Board::Loader => want_loader,
            Board::Lamp(_) => !want_loader,
            Board::Other => false,
        });
        if found.is_some() || Instant::now() >= end {
            return found;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;
    use std::io;

    use super::*;

    /// A lamp as the firmware behaves: answers control frames, ignores the rest.
    #[derive(Default)]
    pub struct FakeLamp {
        pub max_ma: u16,
        pub strings: Vec<(u8, String)>,
        pub noise: Vec<u8>,
        out: VecDeque<u8>,
        inbox: Vec<u8>,
    }

    impl Port for FakeLamp {
        fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
            self.inbox.extend_from_slice(data);
            while self.inbox.len() >= 6 {
                if &self.inbox[..3] != b"LFc" {
                    self.inbox.remove(0);
                    continue;
                }
                let len = self.inbox[4] as usize;
                if self.inbox.len() < 6 + len {
                    break;
                }
                let frame: Vec<u8> = self.inbox.drain(..6 + len).collect();
                assert_eq!(
                    frame,
                    control_frame(frame[3], &frame[5..5 + len]),
                    "bad checksum"
                );
                let answer = match (frame[3], len) {
                    (CMD_HELLO, 0) => self.info(),
                    (CMD_SET, 3) if frame[5] == KEY_MAX_MA => {
                        self.max_ma = u16::from(frame[6]) | (u16::from(frame[7]) << 8);
                        self.info()
                    }
                    (CMD_SET, _) => "LF {\"error\":\"unknown setting\"}\n".to_string(),
                    (CMD_SET_STR, n) if n >= 1 && (KEY_WIFI_SSID..=KEY_MQTT_PASS).contains(&frame[5]) => {
                        let text = String::from_utf8(frame[6..5 + len].to_vec()).unwrap();
                        self.strings.push((frame[5], text));
                        self.info()
                    }
                    (CMD_SET_STR, _) => "LF {\"error\":\"unknown string setting\"}\n".to_string(),
                    _ => "LF {\"error\":\"unknown command\"}\n".to_string(),
                };
                self.out.extend(self.noise.iter().copied());
                self.out.extend(answer.bytes());
            }
            Ok(())
        }
        fn read(&mut self, buf: &mut [u8], _timeout: Duration) -> io::Result<usize> {
            let n = buf.len().min(self.out.len()).min(7); // answers arrive in pieces
            for b in buf.iter_mut().take(n) {
                *b = self.out.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    impl FakeLamp {
        fn info(&self) -> String {
            format!(
                "LF {{\"role\":\"lamp\",\"fw\":\"0.2.0\",\"proto\":1,\"board\":\"s2mini\",\"leds\":184,\
                 \"pin\":16,\"order\":\"GRB\",\"max_ma\":{},\"idle_ms\":5000,\"dropped\":0,\
                 \"wifi\":true,\"mqtt\":false,\"ip\":\"192.168.1.42\",\"paired\":false}}\n",
                self.max_ma
            )
        }
    }

    #[test]
    fn frames_match_the_firmware_tests() {
        // same bytes as control() in firmware/host_test/test_core.cpp
        assert_eq!(
            control_frame(CMD_HELLO, &[]),
            [b'L', b'F', b'c', 1, 0, 0x54]
        );
        let set = control_frame(CMD_SET, &[KEY_MAX_MA, 0x40, 0x1f]);
        assert_eq!(
            set,
            [
                b'L',
                b'F',
                b'c',
                2,
                3,
                3,
                0x40,
                0x1f,
                0x55 ^ 2 ^ 3 ^ 3 ^ 0x40 ^ 0x1f
            ]
        );
    }

    #[test]
    fn hello_and_settings_round_trip() {
        let mut lamp = FakeLamp {
            max_ma: 2000,
            noise: b"boot noise\nLFx\n".to_vec(),
            ..Default::default()
        };
        let info = hello(&mut lamp).unwrap();
        assert_eq!(
            (info.fw.as_str(), info.proto, info.leds, info.max_ma),
            ("0.2.0", 1, 184, 2000)
        );
        assert_eq!(
            (info.role.as_str(), info.board.as_str(), info.order.as_str()),
            ("lamp", "s2mini", "GRB")
        );
        assert_eq!((info.pin, info.idle_ms), (16, 5000));
        let info = set(&mut lamp, KEY_MAX_MA, 8000).unwrap();
        assert_eq!(info.max_ma, 8000);
        assert_eq!(lamp.max_ma, 8000);
        assert_eq!(set(&mut lamp, KEY_PIN, 99).unwrap_err(), "unknown setting");
    }

    #[test]
    fn text_settings_reach_the_board() {
        let mut lamp = FakeLamp::default();
        let info = set_str(&mut lamp, KEY_WIFI_SSID, "Maison Wi-Fi é").unwrap();
        assert!(info.wifi && !info.mqtt && !info.paired);
        assert_eq!(info.ip, "192.168.1.42");
        set_str(&mut lamp, KEY_MQTT_USER, "FocusHomeAdmin").unwrap();
        assert_eq!(
            lamp.strings,
            vec![
                (KEY_WIFI_SSID, "Maison Wi-Fi é".to_string()),
                (KEY_MQTT_USER, "FocusHomeAdmin".to_string())
            ]
        );
        // same bytes as the firmware expects: key first, then the UTF-8 text
        assert_eq!(
            set_str_frame(KEY_MQTT_HOST, "h").unwrap(),
            control_frame(CMD_SET_STR, &[KEY_MQTT_HOST, b'h'])
        );
        assert!(set_str_frame(KEY_WIFI_PASS, "").is_err());
        assert!(set_str_frame(KEY_WIFI_PASS, &"x".repeat(MAX_STR_LEN)).is_ok());
        assert!(set_str_frame(KEY_WIFI_PASS, &"x".repeat(MAX_STR_LEN + 1)).is_err());
        assert_eq!(set_str(&mut lamp, 99, "x").unwrap_err(), "unknown string setting");
    }

    #[test]
    fn stored_settings_are_flags_only() {
        let info = parse_info(
            r#"{"fw":"0.4.1","leds":200,"wifi":true,"mqtt":false,"sync":true,"has_ssid":true,"has_wifi_pass":true,"has_mqtt_host":false,"has_mqtt_user":true,"has_mqtt_pass":true}"#,
        )
        .unwrap();
        let st = info.stored.unwrap();
        assert!(info.sync && st.ssid && st.wifi_pass && !st.mqtt_host && st.mqtt_user && st.mqtt_pass);
        assert!(!st.mqtt_ready());
        // older firmware: unknown, not "missing"
        assert_eq!(parse_info(r#"{"fw":"0.4.0","leds":60}"#).unwrap().stored, None);
    }

    #[test]
    fn older_boards_report_no_network() {
        let info = parse_info(r#"{"fw":"0.2.1","leds":60}"#).unwrap();
        assert!(!info.wifi && !info.mqtt && !info.paired && info.ip.is_empty());
    }

    #[test]
    fn a_silent_board_is_an_error_not_a_hang() {
        struct Mute;
        impl Port for Mute {
            fn write_all(&mut self, _d: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn read(&mut self, _b: &mut [u8], t: Duration) -> io::Result<usize> {
                std::thread::sleep(t);
                Ok(0)
            }
        }
        let t0 = Instant::now();
        assert!(hello(&mut Mute).is_err());
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn answers_are_read_leniently() {
        let info = parse_info(r#"{"fw":"1.4.2", "proto": 3 ,"new_field":"x","leds":60}"#).unwrap();
        assert_eq!((info.fw.as_str(), info.proto, info.leds), ("1.4.2", 3, 60));
        assert!(parse_info("garbage").is_err());
        assert!(parse_info(r#"{"role":"lamp"}"#).is_err());
        assert_eq!(
            parse_info(r#"{"error":"pin not usable on this board"}"#).unwrap_err(),
            "pin not usable on this board"
        );
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.2", "0.2.0"));
        assert!(!newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn only_espressif_boards_are_probed() {
        let port = |usb| PortInfo {
            path: "/dev/does-not-exist".into(),
            usb,
        };
        assert_eq!(identify(&port(None)), None);
        assert_eq!(identify(&port(Some((0x2341, 0x0043)))), None); // an Arduino: left alone
        assert_eq!(
            identify(&port(Some((USB_ESPRESSIF, USB_S2_LOADER)))),
            Some(Board::Loader)
        );
        assert_eq!(
            identify(&port(Some((USB_ESPRESSIF, 0x80c2)))),
            Some(Board::Other)
        ); // cannot open
    }
}
