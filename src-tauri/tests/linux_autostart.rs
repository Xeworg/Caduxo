#![cfg(target_os = "linux")]

//! Real Linux user-session autostart integration test (T4 / S1).
//!
//! Initializes the official `tauri-plugin-autostart` 2.5.0 plugin on Tauri's
//! mock runtime with `HOME` pointed at a fresh temporary directory before the
//! plugin setup runs. It proves the real Linux plugin creates and removes
//! `~/.config/autostart/Caduxo.desktop` and never touches the real user's
//! autostart directory.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri_plugin_autostart::ManagerExt;

struct IsolatedHome {
    previous_home: Option<OsString>,
    previous_appimage: Option<OsString>,
}

impl IsolatedHome {
    fn set(home: &Path) -> Self {
        let guard = Self {
            previous_home: std::env::var_os("HOME"),
            previous_appimage: std::env::var_os("APPIMAGE"),
        };
        std::env::set_var("HOME", home);
        std::env::remove_var("APPIMAGE");
        guard
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        match &self.previous_home {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        match &self.previous_appimage {
            Some(value) => std::env::set_var("APPIMAGE", value),
            None => std::env::remove_var("APPIMAGE"),
        }
    }
}

#[test]
fn linux_user_session_autostart_uses_isolated_xdg_desktop_entry() {
    let temp_home = tempfile::tempdir().expect("create temporary HOME");
    let config_dir = temp_home.path().join(".config");
    fs::create_dir(&config_dir).expect("create temporary ~/.config directory");

    let _home = IsolatedHome::set(temp_home.path());

    let expected_exe = std::env::current_exe().expect("resolve current test executable");
    let desktop_path = config_dir.join("autostart").join("Caduxo.desktop");
    assert!(
        !desktop_path.exists(),
        "isolated HOME must start with no autostart entry"
    );

    let app = mock_builder()
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("Caduxo")
                .build(),
        )
        .build(mock_context(noop_assets()))
        .expect("build mock app with official autostart plugin");
    let manager = app.autolaunch();

    assert!(
        !manager.is_enabled().expect("read initial plugin status"),
        "plugin must report disabled before any enable call"
    );
    assert!(
        !desktop_path.exists(),
        "plugin setup must not create an autostart entry"
    );

    manager.enable().expect("enable Linux autostart");
    assert!(
        desktop_path.is_file(),
        "enable must create ~/.config/autostart/Caduxo.desktop"
    );
    assert!(
        manager.is_enabled().expect("read enabled plugin status"),
        "plugin readback must reflect the created desktop entry"
    );

    let content = fs::read_to_string(&desktop_path).expect("read generated desktop entry");
    println!("isolated HOME: {}", temp_home.path().display());
    println!("generated desktop entry:\n{content}");
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some("[Desktop Entry]"),
        "desktop entry header"
    );
    assert!(
        lines.iter().any(|line| *line == "Type=Application"),
        "Type=Application required"
    );
    assert!(
        lines.iter().any(|line| *line == "Name=Caduxo"),
        "Name=Caduxo required"
    );
    assert!(
        lines.iter().any(|line| *line == "Terminal=false"),
        "user-session startup must not open a terminal"
    );
    let exec_line = lines
        .iter()
        .find(|line| line.starts_with("Exec="))
        .expect("desktop entry must have an Exec line");
    assert_eq!(
        exec_line.trim_end(),
        format!("Exec={}", expected_exe.display()),
        "Exec must point at the current executable"
    );
    assert!(
        !content.contains("[Service]") && !content.contains("ExecStart="),
        "must not create a background service entry"
    );
    assert!(
        desktop_path.starts_with(temp_home.path()),
        "desktop entry must live under the isolated temporary HOME"
    );

    manager.disable().expect("disable Linux autostart");
    assert!(
        !desktop_path.exists(),
        "disable must remove the desktop entry"
    );
    assert!(
        !manager.is_enabled().expect("read disabled plugin status"),
        "plugin readback must report disabled after removal"
    );
}
