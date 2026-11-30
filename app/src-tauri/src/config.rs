//! Settings <-> JSON, and the settings file on disk. The format is the same as the Python version's.

use std::path::Path;

use lumiflow_core::Settings;
use serde_json::{json, Value};

pub fn to_json(s: &Settings) -> Value {
    json!({
        "driver": s.driver, "ip": s.ip, "bridge": s.bridge, "leds": s.leds, "layout": s.layout, "layout_manual": s.layout_manual,
        "corner": s.corner, "depth": s.depth,
        "reverse": s.reverse, "rotate": s.rotate, "fps": s.fps, "smooth": s.smooth,
        "attack": s.attack, "saturation": s.saturation, "gain": s.gain, "brightness": s.brightness,
        "black": s.black, "gamma": s.gamma, "warmth": s.warmth,
        "single": s.single, "off_on_exit": s.off_on_exit, "autostart": s.autostart, "login": s.login,
        "preset": s.preset, "lang": s.lang, "close_action": s.close_action,
    })
}

fn string(v: &Value, key: &str, out: &mut String) {
    if let Some(x) = v.get(key).and_then(Value::as_str) {
        *out = x.to_string();
    }
}
fn boolean(v: &Value, key: &str, out: &mut bool) {
    if let Some(x) = v.get(key).and_then(Value::as_bool) {
        *out = x;
    }
}
fn float(v: &Value, key: &str, out: &mut f32) {
    if let Some(x) = v.get(key).and_then(Value::as_f64) {
        *out = x as f32;
    }
}
fn uint(v: &Value, key: &str, out: &mut u32) {
    if let Some(x) = v.get(key).and_then(Value::as_f64) {
        *out = x.max(0.0) as u32;
    }
}

/// Copy every known key present in `v` into `s`, then clamp to sane ranges.
pub fn apply_json(s: &mut Settings, v: &Value) {
    string(v, "driver", &mut s.driver);
    string(v, "ip", &mut s.ip);
    string(v, "bridge", &mut s.bridge);
    string(v, "preset", &mut s.preset);
    string(v, "lang", &mut s.lang);
    string(v, "close_action", &mut s.close_action);
    boolean(v, "reverse", &mut s.reverse);
    boolean(v, "layout_manual", &mut s.layout_manual);
    boolean(v, "single", &mut s.single);
    boolean(v, "off_on_exit", &mut s.off_on_exit);
    boolean(v, "autostart", &mut s.autostart);
    boolean(v, "login", &mut s.login);
    for (key, field) in [
        ("fps", &mut s.fps),
        ("smooth", &mut s.smooth),
        ("attack", &mut s.attack),
        ("saturation", &mut s.saturation),
        ("gain", &mut s.gain),
        ("brightness", &mut s.brightness),
        ("depth", &mut s.depth),
        ("black", &mut s.black),
        ("gamma", &mut s.gamma),
        ("warmth", &mut s.warmth),
    ] {
        float(v, key, field);
    }
    uint(v, "leds", &mut s.leds);
    uint(v, "rotate", &mut s.rotate);
    uint(v, "corner", &mut s.corner);
    if let Some(a) = v.get("layout").and_then(Value::as_array) {
        if a.len() == 4 {
            for (i, x) in a.iter().enumerate() {
                s.layout[i] = x.as_f64().unwrap_or(0.0).max(0.0) as u32;
            }
        }
    }
    s.clamp();
}

pub fn load(path: &Path) -> Settings {
    let mut s = Settings::default();
    if let Ok(text) = std::fs::read_to_string(path) {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            apply_json(&mut s, &v);
        }
    }
    s
}

pub fn save(path: &Path, s: &Settings) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(
        &tmp,
        serde_json::to_string_pretty(&to_json(s)).unwrap_or_default(),
    )
    .is_ok()
    {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_clamp() {
        let mut s = Settings::default();
        apply_json(
            &mut s,
            &json!({"ip": "1.2.3.4", "fps": 9999, "layout": [1, 2, 3, 4], "reverse": true, "bogus": 1}),
        );
        assert_eq!(
            (s.ip.as_str(), s.fps, s.layout, s.reverse),
            ("1.2.3.4", lumiflow_core::settings::FPS, [1, 2, 3, 4], true)
        );
        let mut t = Settings::default();
        apply_json(&mut t, &to_json(&s));
        assert_eq!(s, t);
    }
}
