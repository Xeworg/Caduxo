//! Operating-system login startup commands (T4 / S1).
//!
//! Thin IPC boundary over the official Tauri v2 autostart plugin. The plugin is
//! only asked to read or change registration on Windows and Linux user
//! sessions; every other platform reports `supported: false` and never touches
//! the OS adapter. On Windows the plugin writes the per-user `Run` entry; on
//! Linux it writes `~/.config/autostart/Caduxo.desktop`. The status is read
//! back from the plugin after every mutation so the OS registration is the
//! single source of truth.

use serde::Serialize;
use tauri_plugin_autostart::ManagerExt;

use crate::error::CommandError;
use crate::pdf::locale::Locale;
use crate::services::user_messages::{user_message, UserMessage};

/// Only Windows and Linux user sessions expose the login-startup setting. On
/// other targets the plugin remains inert and both commands fail closed with
/// `supported: false`.
const STARTUP_SUPPORTED: bool = cfg!(any(target_os = "windows", target_os = "linux"));

/// Wire shape for the optional OS login-startup toggle. The historical
/// `WindowsStartupStatus` name and command names are kept for wire
/// compatibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct WindowsStartupStatus {
    pub supported: bool,
    pub enabled: bool,
}

impl WindowsStartupStatus {
    fn unsupported() -> Self {
        Self {
            supported: false,
            enabled: false,
        }
    }
}

trait StartupBackend {
    fn is_enabled(&self) -> Result<bool, String>;
    fn enable(&self) -> Result<(), String>;
    fn disable(&self) -> Result<(), String>;
}

struct StartupOps<B> {
    supported: bool,
    backend: B,
}

impl<B: StartupBackend> StartupOps<B> {
    fn new(supported: bool, backend: B) -> Self {
        Self {
            supported,
            backend,
        }
    }

    fn status(&self) -> Result<WindowsStartupStatus, String> {
        if !self.supported {
            return Ok(WindowsStartupStatus::unsupported());
        }
        let enabled = self.backend.is_enabled()?;
        Ok(WindowsStartupStatus {
            supported: true,
            enabled,
        })
    }

    fn set_enabled(&self, enabled: bool) -> Result<WindowsStartupStatus, String> {
        if !self.supported {
            return Ok(WindowsStartupStatus::unsupported());
        }

        // Treat the current plugin status as the source of truth and avoid
        // rewriting an entry that already matches the requested state.
        let current = self.backend.is_enabled()?;
        if current == enabled {
            return Ok(WindowsStartupStatus {
                supported: true,
                enabled: current,
            });
        }
        if enabled {
            self.backend.enable()?;
        } else {
            self.backend.disable()?;
        }

        let actual = self.backend.is_enabled()?;
        if actual != enabled {
            return Err(format!(
                "autostart state remained {actual} after requesting {enabled}"
            ));
        }
        Ok(WindowsStartupStatus {
            supported: true,
            enabled: actual,
        })
    }
}

struct PluginBackend<'a>(tauri::State<'a, tauri_plugin_autostart::AutoLaunchManager>);

impl StartupBackend for PluginBackend<'_> {
    fn is_enabled(&self) -> Result<bool, String> {
        self.0.is_enabled().map_err(|e| e.to_string())
    }

    fn enable(&self) -> Result<(), String> {
        self.0.enable().map_err(|e| e.to_string())
    }

    fn disable(&self) -> Result<(), String> {
        self.0.disable().map_err(|e| e.to_string())
    }
}

fn resolve_locale(locale: Option<String>) -> Locale {
    locale.as_deref().map(Locale::parse).unwrap_or(Locale::En)
}

fn startup_error(error: String, locale: Locale) -> CommandError {
    tracing::warn!(error = %error, "OS startup autostart operation failed");
    CommandError::Internal {
        message: user_message(UserMessage::InternalError, locale),
    }
}

/// Returns the actual OS login-startup status reported by the autostart plugin.
/// Supported on Windows and Linux user sessions; unsupported platforms always
/// report `{ supported: false, enabled: false }` without touching the OS
/// adapter.
#[tauri::command]
pub fn get_windows_startup_status(
    app: tauri::AppHandle,
    locale: Option<String>,
) -> Result<WindowsStartupStatus, CommandError> {
    let loc = resolve_locale(locale);
    if !STARTUP_SUPPORTED {
        return Ok(WindowsStartupStatus::unsupported());
    }
    let manager = app.autolaunch();
    let ops = StartupOps::new(true, PluginBackend(manager));
    ops.status().map_err(|error| startup_error(error, loc))
}

/// Optional enable/disable for OS login startup. The plugin registers the
/// current installed executable in the per-user startup entry (interactive
/// user sign-in, not a Windows service or systemd unit; Windows registry `Run`
/// or Linux `~/.config/autostart/Caduxo.desktop`). The returned state is read
/// back from the plugin, and an unchanged status is treated as a failure
/// instead of claiming the requested value took effect.
#[tauri::command]
pub fn set_windows_startup_enabled(
    app: tauri::AppHandle,
    enabled: bool,
    locale: Option<String>,
) -> Result<WindowsStartupStatus, CommandError> {
    let loc = resolve_locale(locale);
    if !STARTUP_SUPPORTED {
        return Ok(WindowsStartupStatus::unsupported());
    }
    let manager = app.autolaunch();
    let ops = StartupOps::new(true, PluginBackend(manager));
    ops.set_enabled(enabled)
        .map_err(|error| startup_error(error, loc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::stores::CloseBehavior;
    use std::cell::Cell;

    #[derive(Default)]
    struct FakeBackend {
        enabled: Cell<bool>,
        fail_read: Cell<bool>,
        fail_enable: Cell<bool>,
        fail_disable: Cell<bool>,
        ignore_enable: Cell<bool>,
        ignore_disable: Cell<bool>,
        read_calls: Cell<usize>,
        enable_calls: Cell<usize>,
        disable_calls: Cell<usize>,
    }

    impl FakeBackend {
        fn with_enabled(enabled: bool) -> Self {
            let backend = Self::default();
            backend.enabled.set(enabled);
            backend
        }

        fn read_calls(&self) -> usize {
            self.read_calls.get()
        }

        fn enable_calls(&self) -> usize {
            self.enable_calls.get()
        }

        fn disable_calls(&self) -> usize {
            self.disable_calls.get()
        }
    }

    impl StartupBackend for FakeBackend {
        fn is_enabled(&self) -> Result<bool, String> {
            self.read_calls.set(self.read_calls.get() + 1);
            if self.fail_read.get() {
                return Err("read failed".to_string());
            }
            Ok(self.enabled.get())
        }

        fn enable(&self) -> Result<(), String> {
            self.enable_calls.set(self.enable_calls.get() + 1);
            if self.fail_enable.get() {
                return Err("enable failed".to_string());
            }
            if !self.ignore_enable.get() {
                self.enabled.set(true);
            }
            Ok(())
        }

        fn disable(&self) -> Result<(), String> {
            self.disable_calls.set(self.disable_calls.get() + 1);
            if self.fail_disable.get() {
                return Err("disable failed".to_string());
            }
            if !self.ignore_disable.get() {
                self.enabled.set(false);
            }
            Ok(())
        }
    }

    #[test]
    fn unsupported_status_is_not_supported_and_never_reads_os() {
        let backend = FakeBackend::with_enabled(true);
        let ops = StartupOps::new(false, backend);
        let status = ops.status().expect("unsupported status must be Ok");
        assert!(!status.supported);
        assert!(!status.enabled);
        assert_eq!(ops.backend.read_calls(), 0);
    }

    #[test]
    fn unsupported_set_enabled_never_touches_os() {
        let backend = FakeBackend::with_enabled(false);
        let ops = StartupOps::new(false, backend);

        let turned_on = ops.set_enabled(true).expect("unsupported must be Ok");
        assert!(!turned_on.supported);
        assert!(!turned_on.enabled);
        assert_eq!(ops.backend.enable_calls(), 0);
        assert_eq!(ops.backend.disable_calls(), 0);
        assert_eq!(ops.backend.read_calls(), 0);
        assert!(!ops.backend.enabled.get());

        let turned_off = ops.set_enabled(false).expect("unsupported must be Ok");
        assert!(!turned_off.supported);
        assert!(!turned_off.enabled);
        assert_eq!(ops.backend.enable_calls(), 0);
        assert_eq!(ops.backend.disable_calls(), 0);
        assert_eq!(ops.backend.read_calls(), 0);
    }

    #[test]
    fn status_returns_actual_os_state() {
        let backend = FakeBackend::with_enabled(true);
        let ops = StartupOps::new(true, backend);
        let status = ops.status().expect("status must succeed");
        assert!(status.supported);
        assert!(status.enabled);
        assert_eq!(ops.backend.read_calls(), 1);
    }

    #[test]
    fn status_reports_off_when_os_has_no_registration() {
        let backend = FakeBackend::with_enabled(false);
        let ops = StartupOps::new(true, backend);
        let status = ops.status().expect("status must succeed");
        assert!(status.supported);
        assert!(!status.enabled);
        assert_eq!(ops.backend.read_calls(), 1);
    }

    #[test]
    fn status_read_failure_is_propagated() {
        let backend = FakeBackend::with_enabled(false);
        backend.fail_read.set(true);
        let ops = StartupOps::new(true, backend);
        let error = ops.status().expect_err("read failure must surface");
        assert_eq!(error, "read failed");
        assert_eq!(ops.backend.read_calls(), 1);
    }

    #[test]
    fn set_enabled_true_when_already_enabled_does_not_register_again() {
        let backend = FakeBackend::with_enabled(true);
        let ops = StartupOps::new(true, backend);
        let status = ops.set_enabled(true).expect("no-op must succeed");
        assert!(status.enabled);
        assert_eq!(ops.backend.enable_calls(), 0);
        assert_eq!(ops.backend.disable_calls(), 0);
        assert_eq!(ops.backend.read_calls(), 1);
    }

    #[test]
    fn set_enabled_false_when_already_disabled_does_not_unregister_again() {
        let backend = FakeBackend::with_enabled(false);
        let ops = StartupOps::new(true, backend);
        let status = ops.set_enabled(false).expect("no-op must succeed");
        assert!(!status.enabled);
        assert_eq!(ops.backend.enable_calls(), 0);
        assert_eq!(ops.backend.disable_calls(), 0);
        assert_eq!(ops.backend.read_calls(), 1);
    }

    #[test]
    fn set_enabled_true_registers_and_returns_actual_state() {
        let backend = FakeBackend::with_enabled(false);
        let ops = StartupOps::new(true, backend);
        let status = ops.set_enabled(true).expect("enable must succeed");
        assert!(status.supported);
        assert!(status.enabled);
        assert_eq!(ops.backend.enable_calls(), 1);
        assert_eq!(ops.backend.disable_calls(), 0);
        assert_eq!(ops.backend.read_calls(), 2);
    }

    #[test]
    fn set_enabled_false_unregisters_and_returns_actual_state() {
        let backend = FakeBackend::with_enabled(true);
        let ops = StartupOps::new(true, backend);
        let status = ops.set_enabled(false).expect("disable must succeed");
        assert!(status.supported);
        assert!(!status.enabled);
        assert_eq!(ops.backend.enable_calls(), 0);
        assert_eq!(ops.backend.disable_calls(), 1);
        assert_eq!(ops.backend.read_calls(), 2);
    }

    #[test]
    fn set_enabled_enable_failure_is_propagated_without_claiming_change() {
        let backend = FakeBackend::with_enabled(false);
        backend.fail_enable.set(true);
        let ops = StartupOps::new(true, backend);
        let error = ops.set_enabled(true).expect_err("enable failure must surface");
        assert_eq!(error, "enable failed");
        assert_eq!(ops.backend.enable_calls(), 1);
        assert_eq!(ops.backend.disable_calls(), 0);
        assert_eq!(ops.backend.read_calls(), 1);
        assert!(!ops.backend.enabled.get());
    }

    #[test]
    fn set_enabled_disable_failure_is_propagated_without_claiming_change() {
        let backend = FakeBackend::with_enabled(true);
        backend.fail_disable.set(true);
        let ops = StartupOps::new(true, backend);
        let error = ops.set_enabled(false).expect_err("disable failure must surface");
        assert_eq!(error, "disable failed");
        assert_eq!(ops.backend.enable_calls(), 0);
        assert_eq!(ops.backend.disable_calls(), 1);
        assert_eq!(ops.backend.read_calls(), 1);
        assert!(ops.backend.enabled.get());
    }

    #[test]
    fn set_enabled_mismatched_enable_readback_is_failure() {
        let backend = FakeBackend::with_enabled(false);
        backend.ignore_enable.set(true);
        let ops = StartupOps::new(true, backend);
        let error = ops.set_enabled(true).expect_err("unchanged OS state must fail");
        assert!(error.contains("remained false"));
        assert_eq!(ops.backend.enable_calls(), 1);
        assert_eq!(ops.backend.read_calls(), 2);
        assert!(!ops.backend.enabled.get());
    }

    #[test]
    fn set_enabled_mismatched_disable_readback_is_failure() {
        let backend = FakeBackend::with_enabled(true);
        backend.ignore_disable.set(true);
        let ops = StartupOps::new(true, backend);
        let error = ops.set_enabled(false).expect_err("unchanged OS state must fail");
        assert!(error.contains("remained true"));
        assert_eq!(ops.backend.disable_calls(), 1);
        assert_eq!(ops.backend.read_calls(), 2);
        assert!(ops.backend.enabled.get());
    }

    #[test]
    fn status_wire_shape_is_supported_and_enabled_only() {
        let json = serde_json::to_value(WindowsStartupStatus {
            supported: true,
            enabled: false,
        })
        .expect("status must serialize");
        assert_eq!(
            json,
            serde_json::json!({ "supported": true, "enabled": false })
        );
    }

    #[test]
    fn startup_error_uses_existing_localized_internal_message() {
        match startup_error("registry failed".to_string(), Locale::En) {
            CommandError::Internal { message } => {
                assert_eq!(message, "An internal error occurred. Please try again.");
            }
            other => panic!("expected internal error, got {other:?}"),
        }
        match startup_error("registro falló".to_string(), Locale::Es) {
            CommandError::Internal { message } => {
                assert_eq!(
                    message,
                    "Ocurrió un error interno. Por favor, inténtalo de nuevo."
                );
            }
            other => panic!("expected internal error, got {other:?}"),
        }
    }

    #[test]
    fn startup_is_supported_on_windows_and_linux_only() {
        assert_eq!(
            STARTUP_SUPPORTED,
            cfg!(any(target_os = "windows", target_os = "linux"))
        );
        #[cfg(target_os = "linux")]
        assert!(
            STARTUP_SUPPORTED,
            "Linux user-session startup must be supported"
        );
        #[cfg(target_os = "windows")]
        assert!(
            STARTUP_SUPPORTED,
            "Windows login startup must be supported"
        );
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        assert!(
            !STARTUP_SUPPORTED,
            "other targets must remain unsupported"
        );
    }

    // Preserve the existing settings DTO shape compile-time guard: the
    // autostart seam must not add persisted settings or alter close behavior.
    #[test]
    fn close_behavior_remains_unchanged_by_startup_status_serialization() {
        let close = CloseBehavior::parse(Some("exit_application"));
        assert_eq!(close, CloseBehavior::ExitApplication);
        let json = serde_json::to_value(WindowsStartupStatus {
            supported: false,
            enabled: false,
        })
        .expect("status must serialize");
        assert!(json.get("close_behavior").is_none());
    }
}
