//! Desktop integration: Lumiflow in the applications menu (AppImage), opening it when the
//! session starts (`login` setting), and the `--hidden` start straight into the tray.

use std::path::{Path, PathBuf};

use tauri::AppHandle;
#[cfg(target_os = "linux")]
use tauri::Manager;

/// Started by the session (`--hidden`): no window, only the tray icon.
pub fn hidden_start() -> bool {
    std::env::args().any(|a| a == "--hidden")
}

/// The program to start: the AppImage file when running from one (the running executable lives
/// in a temporary mount), otherwise this executable.
fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("APPIMAGE") {
        return Some(PathBuf::from(p));
    }
    std::env::current_exe().ok()
}

/// Write `text` to `path` only when it differs, so nothing is rewritten at every start.
#[allow(dead_code)]
fn write_if_changed(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() == Some(text) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// A path quoted for the `Exec` key of a desktop entry.
#[cfg(target_os = "linux")]
fn quote(p: &Path) -> String {
    let s = p
        .to_string_lossy()
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"")
        .replace('`', "\\\\`")
        .replace('$', "\\\\$");
    format!("\"{s}\"")
}

#[cfg(target_os = "linux")]
fn entry(exe: &Path, args: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Lumiflow\nGenericName=Ambilight\n\
         Comment=Ambient screen lighting for LED strips\nExec={}{args}\nIcon=lumiflow\n\
         Terminal=false\nCategories=Utility;\nKeywords=ambilight;led;screen;sync;\n",
        quote(exe)
    )
}

/// Menu entry and icon, for the AppImage only (.deb and .rpm installs bring their own). Called at
/// every start: if the AppImage file was moved, the entry follows it.
#[cfg(target_os = "linux")]
pub fn install_menu_entry(app: &AppHandle) {
    let Some(img) = std::env::var_os("APPIMAGE").map(PathBuf::from) else {
        return;
    };
    let Ok(data) = app.path().data_dir() else {
        return;
    };
    let icon = data.join("icons/hicolor/scalable/apps/lumiflow.svg");
    let _ = write_if_changed(&icon, include_str!("../../icon.svg"));
    let _ = write_if_changed(
        &data.join("applications/lumiflow.desktop"),
        &entry(&img, ""),
    );
}
#[cfg(not(target_os = "linux"))]
pub fn install_menu_entry(_app: &AppHandle) {}

/// Open Lumiflow (in the tray) when the session starts, or stop doing so.
#[cfg(target_os = "linux")]
pub fn set_login(app: &AppHandle, on: bool) {
    let Ok(config) = app.path().config_dir() else {
        return;
    };
    let path = config.join("autostart/lumiflow.desktop");
    if on {
        if let Some(exe) = program() {
            let _ = write_if_changed(&path, &entry(&exe, " --hidden"));
        }
    } else {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(windows)]
pub fn set_login(_app: &AppHandle, on: bool) {
    use std::os::windows::process::CommandExt;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut cmd = std::process::Command::new("reg");
    if on {
        let Some(exe) = program() else {
            return;
        };
        let value = format!("\"{}\" --hidden", exe.display());
        cmd.args([
            "add", KEY, "/v", "Lumiflow", "/t", "REG_SZ", "/d", &value, "/f",
        ]);
    } else {
        cmd.args(["delete", KEY, "/v", "Lumiflow", "/f"]);
    }
    let _ = cmd.creation_flags(0x0800_0000).output(); // CREATE_NO_WINDOW
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn set_login(_app: &AppHandle, _on: bool) {
    let _ = program();
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn exec_is_quoted() {
        let e = entry(Path::new("/home/a b/Lumiflow.AppImage"), " --hidden");
        assert!(e.contains("Exec=\"/home/a b/Lumiflow.AppImage\" --hidden\n"));
        assert!(quote(Path::new("/x/$y")).contains("\\\\$y"));
    }
}
