//! Tauri commands for the in-app updater (T7 / S6 + S7).
//!
//! Thin IPC boundary over `services::updater`. The webview only receives offer
//! metadata and sends back the opaque offer id; no URL, path, signature, or
//! bytes are accepted or returned as inputs. All failures are mapped to
//! localized, detail-free `CommandError` messages; an install failure after a
//! validated backup also returns the retained snapshot path for recovery.

use std::sync::Arc;

use tauri::State;

use crate::dto::updater::{UpdateInstallInput, UpdateInstallResult, UpdateOffer};
use crate::error::CommandError;
use crate::pdf::locale::Locale;
use crate::services::updater::{
    OfficialUpdaterService, UpdateInstallContext, UpdaterError,
};
use crate::services::user_messages::{user_message, UserMessage};
use crate::state::AppState;

fn resolve_locale(locale: Option<String>) -> Locale {
    locale.as_deref().map(Locale::parse).unwrap_or(Locale::En)
}

/// Maps service failures to localized user-safe command errors.
pub(crate) fn updater_command_error(error: UpdaterError, locale: Locale) -> CommandError {
    match error {
        UpdaterError::Unavailable => CommandError::UpdateUnavailable {
            message: user_message(UserMessage::UpdateUnavailable, locale),
        },
        UpdaterError::CheckFailed(detail) => {
            tracing::warn!(error = %detail, "Update check failed");
            CommandError::UpdateFailed {
                message: user_message(UserMessage::UpdateCheckFailed, locale),
                backup_path: None,
            }
        }
        UpdaterError::InvalidOffer => CommandError::UpdateFailed {
            message: user_message(UserMessage::UpdateOfferInvalid, locale),
            backup_path: None,
        },
        UpdaterError::Busy => CommandError::UpdateFailed {
            message: user_message(UserMessage::UpdateBusy, locale),
            backup_path: None,
        },
        UpdaterError::DownloadFailed(detail) => {
            tracing::warn!(error = %detail, "Update download or verification failed");
            CommandError::UpdateFailed {
                message: user_message(UserMessage::UpdateDownloadFailed, locale),
                backup_path: None,
            }
        }
        UpdaterError::BackupFailed(detail) => {
            tracing::warn!(error = %detail, "Pre-update backup failed");
            CommandError::UpdateFailed {
                message: user_message(UserMessage::UpdateBackupFailed, locale),
                backup_path: None,
            }
        }
        UpdaterError::InstallFailed {
            backup_path,
            detail,
        } => {
            tracing::warn!(error = %detail, "Update installation failed");
            CommandError::UpdateFailed {
                message: user_message(UserMessage::UpdateInstallFailed, locale),
                backup_path: Some(backup_path.to_string_lossy().into_owned()),
            }
        }
    }
}

/// Checks the pinned GitHub release feed once at startup. Returns offer
/// metadata or none; never downloads, backs up, or installs. Failures are
/// surfaced as a structured error so the startup UI can hide them silently.
#[tauri::command]
pub async fn check_for_update(
    updater: State<'_, OfficialUpdaterService>,
    locale: Option<String>,
) -> Result<Option<UpdateOffer>, CommandError> {
    let loc = resolve_locale(locale);
    updater
        .check_for_update()
        .await
        .map_err(|error| updater_command_error(error, loc))
}

/// Installs the matching backend-held offer after explicit user consent.
#[tauri::command]
pub async fn install_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    updater: State<'_, OfficialUpdaterService>,
    input: UpdateInstallInput,
    locale: Option<String>,
) -> Result<UpdateInstallResult, CommandError> {
    let loc = resolve_locale(locale);
    let ctx = UpdateInstallContext {
        pool: Arc::clone(&state.pool),
        app_data_dir: state.app_data_dir(),
        db_path: state.pool_path(),
    };
    let outcome = updater
        .install_update(&input.offer_id, ctx)
        .await
        .map_err(|error| updater_command_error(error, loc))?;
    let backup_path = outcome.backup_path.to_string_lossy().into_owned();

    #[cfg(not(target_os = "windows"))]
    {
        tracing::info!(
            backup = %backup_path,
            "Update installed; restarting application"
        );
        app.restart()
    }
    #[cfg(target_os = "windows")]
    {
        let _ = &app;
        tracing::info!(
            backup = %backup_path,
            "Update install returned; Windows installer normally exits/relaunches the app"
        );
        Ok(UpdateInstallResult { backup_path })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CommandError;
    use crate::pdf::locale::Locale;
    use crate::services::updater::UpdaterError;
    use crate::services::user_messages::{user_message, UserMessage};
    use std::path::PathBuf;

    #[test]
    fn install_failure_maps_to_localized_message_with_retained_backup_path() {
        let backup = "/data/pre-update-backups/pre-update-1.db";
        let error = UpdaterError::InstallFailed {
            backup_path: PathBuf::from(backup),
            detail: "installer internal detail".to_string(),
        };

        for locale in [Locale::En, Locale::Es] {
            match updater_command_error(error.clone(), locale) {
                CommandError::UpdateFailed {
                    message,
                    backup_path,
                } => {
                    assert_eq!(message, user_message(UserMessage::UpdateInstallFailed, locale));
                    assert_eq!(backup_path.as_deref(), Some(backup));
                    assert!(!message.contains("installer internal detail"));
                }
                other => panic!("expected UpdateFailed, got {other:?}"),
            }
        }
    }

    #[test]
    fn other_update_errors_map_to_localized_messages_without_path_or_detail() {
        let cases = [
            (UpdaterError::CheckFailed("secret detail".to_string()), UserMessage::UpdateCheckFailed),
            (UpdaterError::InvalidOffer, UserMessage::UpdateOfferInvalid),
            (UpdaterError::Busy, UserMessage::UpdateBusy),
            (UpdaterError::DownloadFailed("secret signature detail".to_string()), UserMessage::UpdateDownloadFailed),
            (UpdaterError::BackupFailed("secret disk detail".to_string()), UserMessage::UpdateBackupFailed),
        ];

        for (error, expected_kind) in cases {
            for locale in [Locale::En, Locale::Es] {
                match updater_command_error(error.clone(), locale) {
                    CommandError::UpdateFailed {
                        message,
                        backup_path,
                    } => {
                        assert_eq!(message, user_message(expected_kind.clone(), locale));
                        assert_eq!(backup_path, None);
                        assert!(!message.contains("secret"));
                    }
                    other => panic!("expected UpdateFailed, got {other:?}"),
                }
            }
        }

        match updater_command_error(UpdaterError::Unavailable, Locale::En) {
            CommandError::UpdateUnavailable { message } => {
                assert_eq!(message, user_message(UserMessage::UpdateUnavailable, Locale::En));
            }
            other => panic!("expected UpdateUnavailable, got {other:?}"),
        }
    }

    #[test]
    fn update_failed_error_serializes_structured_backup_path() {
        let cmd = CommandError::UpdateFailed {
            message: "localized message".to_string(),
            backup_path: Some("/tmp/pre-update-1.db".to_string()),
        };
        let json = serde_json::to_value(&cmd).unwrap();
        assert_eq!(json["kind"], "update_failed");
        assert_eq!(json["detail"]["message"], "localized message");
        assert_eq!(json["detail"]["backup_path"], "/tmp/pre-update-1.db");
    }
}
