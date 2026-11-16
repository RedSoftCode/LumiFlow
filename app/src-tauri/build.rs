use std::{env, fs, path::PathBuf};

fn main() {
    // The lamp firmware installed from the window. CI builds it first and points
    // LUMIFLOW_LAMP_S2MINI at the image; without it the app is built without that feature.
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=LUMIFLOW_LAMP_S2MINI");
    let image = match env::var("LUMIFLOW_LAMP_S2MINI") {
        Ok(path) if !path.is_empty() => {
            println!("cargo:rerun-if-changed={path}");
            fs::read(&path).unwrap_or_else(|e| panic!("cannot read the firmware image {path}: {e}"))
        }
        _ => Vec::new(),
    };
    fs::write(out.join("lamp_s2mini.bin"), image).unwrap();

    // Its version, from the firmware's own sources
    let header = "../../firmware/src/version.h";
    println!("cargo:rerun-if-changed={header}");
    let version = fs::read_to_string(header)
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.contains("LF_FW_VERSION"))
                .and_then(|l| l.split('"').nth(1))
                .map(str::to_string)
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=LUMIFLOW_FW_VERSION={version}");

    tauri_build::build()
}
