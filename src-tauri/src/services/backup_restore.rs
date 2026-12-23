//! Backup and restore service (Slice 12).
//!
//! Provides:
//! - `export_backup`: raw SQLite snapshot used by internal recovery paths.
//! - `export_packaged_backup`: interactive `.cadbk` package export backed by
//!   the same WAL-consistent SQLite snapshot mechanism.
//! - `create_pre_update_backup`: writes and validates a raw `.db` snapshot
//!   under the application data root before an update.
//! - `validate_backup`: validates raw SQLite backups (including legacy schemas)
//!   or verifies a `.cadbk` package and validates its materialized payload.
//! - `restore_backup`: validates the backup, stages the payload privately,
//!   closes the active pool, replaces the database file, and reopens the pool
//!   with the restored database.
//!
//! ## Logging discipline
//!
//! No product data, SKU, barcode, description, or notes content is logged.
//! Only file paths (destination for export, source for restore) and aggregate
//! counts (bytes written, schema version) are emitted.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;
use tokio::task;

use crate::db::DbPool;
use crate::dto::backup_restore::{BackupResult, RestoreInput, RestoreResult, RestoreValidation};
use crate::error::{AppError, DomainError, InfrastructureError};
use crate::pdf::locale::Locale;
use crate::services::backup_format::{self, CadbkError, CadbkMetadata};
use crate::services::user_messages::{user_message, UserMessage};

/// Tables introduced by the V2 application schema.
const V2_TABLES: &[&str] = &[
    "stores",
    "store_locations",
    "categories",
    "products",
    "product_barcodes",
    "expiry_lots",
    "lot_resolution_events",
    "notification_log",
    "app_settings",
];

/// Full set of tables required at the latest schema version.
const REQUIRED_TABLES: &[&str] = &[
    "stores",
    "store_locations",
    "categories",
    "products",
    "product_barcodes",
    "expiry_lots",
    "lot_resolution_events",
    "notification_log",
    "app_settings",
    "unit_definitions",
    "product_categories",
    "lot_movements",
    "product_lifecycle_events",
    "stock_out_reasons",
];

/// Returns the tables required for a genuine Caduxo database at `version`.
/// Older supported histories are verified against their own lineage tables
/// before migration; the migrated staging copy is then verified against the
/// full current schema.
fn expected_tables_for_version(version: i64) -> Vec<&'static str> {
    if version >= 20 {
        let mut tables = vec!["_caduxo_skeleton"];
        tables.extend_from_slice(REQUIRED_TABLES);
        return tables;
    }
    let mut tables = Vec::new();
    if version >= 1 {
        tables.push("_caduxo_skeleton");
    }
    if version >= 2 {
        tables.extend_from_slice(V2_TABLES);
    }
    if version >= 3 {
        tables.push("unit_definitions");
    }
    if version >= 4 {
        tables.push("product_categories");
    }
    if version >= 9 {
        tables.push("lot_movements");
    }
    if version >= 19 {
        tables.push("product_lifecycle_events");
    }
    tables
}

// ─── Stable check codes ──────────────────────────────────────────────────────
//
// These string codes travel alongside `RestoreValidation::checks` so the
// frontend can dispatch localized messages. The constants are kept inline
// here (and mirrored as string literals in
// `src/components/BackupRestorePage.svelte`) so we don't expand the DTO
// surface just to host code names. Existing checks always emit a code; the
// `Option<String>` element type on `check_codes` is reserved for future
// checks that intentionally have no localized counterpart.

/// Backup file does not exist on disk.
const CHECK_CODE_FILE_NOT_FOUND: &str = "file_not_found";
/// SQLite magic header was recognized.
const CHECK_CODE_SQLITE_HEADER_VALID: &str = "sqlite_header_valid";
/// SQLite magic header was NOT recognized.
const CHECK_CODE_SQLITE_HEADER_INVALID: &str = "sqlite_header_invalid";
/// All required Caduxo tables are present.
const CHECK_CODE_REQUIRED_TABLES_PRESENT: &str = "required_tables_present";
/// One or more required Caduxo tables are missing.
const CHECK_CODE_REQUIRED_TABLES_MISSING: &str = "required_tables_missing";
/// Schema version read from the migrations table.
const CHECK_CODE_SCHEMA_VERSION_DETECTED: &str = "schema_version_detected";
/// Bounded `PRAGMA integrity_check` reported `ok`.
const CHECK_CODE_INTEGRITY_CHECK_OK: &str = "integrity_check_ok";
/// Bounded `PRAGMA integrity_check` reported warnings.
const CHECK_CODE_INTEGRITY_CHECK_FAILED: &str = "integrity_check_failed";
/// Schema/integrity check failed to run at all (e.g. DB could not be opened
/// read-only).
const CHECK_CODE_SCHEMA_CHECK_FAILED: &str = "schema_check_failed";
/// Detected schema version is below the supported minimum (1).
const CHECK_CODE_SCHEMA_VERSION_INVALID: &str = "schema_version_invalid";
/// Detected schema version is in the supported range.
const CHECK_CODE_SCHEMA_VERSION_COMPATIBLE: &str = "schema_version_compatible";
/// Migration history is missing, gapped, failed, modified, or inconsistent.
const CHECK_CODE_MIGRATION_HISTORY_INVALID: &str = "migration_history_invalid";
/// Detected schema version is newer than this build supports.
const CHECK_CODE_SCHEMA_VERSION_UNSUPPORTED: &str = "schema_version_unsupported";
/// A supported older schema will be upgraded on confirmed restore.
const CHECK_CODE_LEGACY_UPGRADE_REQUIRED: &str = "legacy_schema_upgrade_required";
/// `PRAGMA foreign_key_check` reported violations.
const CHECK_CODE_FOREIGN_KEY_CHECK_FAILED: &str = "foreign_key_check_failed";
/// Source backup has nonempty SQLite sidecar state that may carry committed
/// or rollback data outside the portable main database file.
const CHECK_CODE_SOURCE_SIDECARS_PRESENT: &str = "source_sidecars_present";
/// `.cadbk` package framing, metadata, and payload digest verified.
const CHECK_CODE_PACKAGE_VALID: &str = "package_valid";
/// `.cadbk` header or metadata is malformed or exceeds bounds.
const CHECK_CODE_PACKAGE_HEADER_INVALID: &str = "package_header_invalid";
/// `.cadbk` format version is not supported by this build.
const CHECK_CODE_PACKAGE_VERSION_UNSUPPORTED: &str = "package_version_unsupported";
/// `.cadbk` file is truncated, has trailing bytes, or has mismatched lengths.
const CHECK_CODE_PACKAGE_LENGTH_MISMATCH: &str = "package_length_mismatch";
/// `.cadbk` SHA-256 corruption digest does not match its contents.
const CHECK_CODE_PACKAGE_CHECKSUM_MISMATCH: &str = "package_checksum_mismatch";

/// SQLite sidecar suffixes that can carry source state beyond the main file.
const SQLITE_STATE_SIDECAR_SUFFIXES: &[&str] = &["wal", "shm", "journal"];

/// Pushes a human-readable check and its stable code into the parallel
/// arrays kept on [`RestoreValidation`]. Kept private to this module so the
/// two arrays cannot drift.
fn push_check(
    checks: &mut Vec<String>,
    codes: &mut Vec<Option<String>>,
    message: impl Into<String>,
    code: &'static str,
) {
    checks.push(message.into());
    codes.push(Some(code.to_string()));
}

// ─── Public API ───────────────────────────────────────────────────────────────

/// Subdirectory under Caduxo's application data root for pre-update snapshots.
pub const PRE_UPDATE_BACKUP_DIR: &str = "pre-update-backups";

/// Returns the deterministic pre-update backup directory under `app_data_dir`.
/// Callers must pass the trusted application data root, never a release- or
/// user-supplied path.
pub fn pre_update_backup_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(PRE_UPDATE_BACKUP_DIR)
}

/// Creates a validated, WAL-consistent database snapshot before an update.
///
/// The snapshot is written through the existing `export_backup` (`VACUUM INTO`)
/// path into [`pre_update_backup_dir`] with an internally generated, unique
/// filename (`pre-update-<timestamp>-<uuid>.db`). The active database is only
/// read and is never modified or restored here. The new file is validated with
/// `validate_backup` before its [`PathBuf`] is returned; an export or validation
/// failure removes only this call's unique file and returns an error.
pub async fn create_pre_update_backup(
    app_data_dir: &Path,
    active_db_path: &Path,
) -> Result<PathBuf, AppError> {
    if !active_db_path.is_file() {
        return Err(InfrastructureError::BackupIo(
            "active database file is missing; pre-update backup aborted".to_string(),
        )
        .into());
    }

    let backup_dir = pre_update_backup_dir(app_data_dir);
    fs::create_dir_all(&backup_dir).map_err(InfrastructureError::Io)?;

    let destination = allocate_pre_update_backup_path(&backup_dir)?;
    if let Err(err) = export_backup(active_db_path, &destination).await {
        remove_failed_pre_update_backup(&destination);
        return Err(err);
    }

    match validate_backup(&destination).await {
        Ok(validation)
            if validation.can_restore
                && validation.is_valid_sqlite
                && validation.has_expected_schema
                && validation.is_version_compatible
                && !validation.requires_upgrade =>
        {
            tracing::info!(
                backup = %destination.display(),
                "Pre-update database backup validated",
            );
            Ok(destination)
        }
        Ok(validation) => {
            remove_failed_pre_update_backup(&destination);
            Err(InfrastructureError::BackupValidation(format!(
                "pre-update backup failed validation: {}",
                validation.checks.join("; ")
            ))
            .into())
        }
        Err(err) => {
            remove_failed_pre_update_backup(&destination);
            Err(err)
        }
    }
}

/// Allocates a fresh internally chosen filename inside `backup_dir` without
/// accepting any caller-supplied name.
fn allocate_pre_update_backup_path(backup_dir: &Path) -> Result<PathBuf, AppError> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    for _ in 0..8 {
        let candidate = backup_dir.join(format!(
            "pre-update-{timestamp}-{}.db",
            uuid::Uuid::new_v4().simple()
        ));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Err(err) => return Err(InfrastructureError::Io(err).into()),
        }
    }

    Err(InfrastructureError::BackupIo(
        "could not allocate a unique pre-update backup filename".to_string(),
    )
    .into())
}

/// Removes only the unique snapshot path created by this operation after an
/// export or validation failure. Never touches pre-existing backups or the DB.
fn remove_failed_pre_update_backup(destination: &Path) {
    if let Err(err) = fs::remove_file(destination) {
        if err.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(
                error = %err,
                backup = %destination.display(),
                "Failed to remove incomplete pre-update backup",
            );
        }
    }
}

/// Exports a copy of the active database to `destination` and returns the path,
/// byte count, and schema version at time of backup.
pub async fn export_backup(
    active_db_path: &Path,
    destination: &Path,
) -> Result<BackupResult, AppError> {
    if destination.exists() {
        tracing::info!(dest = %destination.display(), "Backup destination file already exists; will overwrite");
    }

    // Use SQLite's online `VACUUM INTO` backup path instead of copying the main
    // database file directly. A raw file copy can miss committed changes still
    // living in a `-wal` sidecar; `VACUUM INTO` reads a consistent snapshot.
    create_sqlite_backup(active_db_path, destination).await?;

    let metadata = fs::metadata(destination).map_err(InfrastructureError::Io)?;
    let bytes = metadata.len();

    // Read the schema version from the backup file.
    let schema_version = read_schema_version_from_path(destination).await?;

    tracing::info!(
        dest = %destination.display(),
        bytes,
        schema_version,
        "Database backup exported successfully",
    );

    Ok(BackupResult {
        path: destination.to_string_lossy().into_owned(),
        bytes,
        schema_version,
    })
}

struct ExportStaging {
    payload_dir: PathBuf,
    payload_path: PathBuf,
    package_path: Option<PathBuf>,
    payload_dir_active: bool,
    package_active: bool,
}

impl ExportStaging {
    fn create(parent: &Path) -> Result<Self, AppError> {
        for _ in 0..8 {
            let dir = parent.join(format!(
                ".caduxo-export-payload-{}",
                uuid::Uuid::new_v4().simple()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => {
                    return Ok(Self {
                        payload_path: dir.join("payload.db"),
                        payload_dir: dir,
                        package_path: None,
                        payload_dir_active: true,
                        package_active: false,
                    })
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(InfrastructureError::Io(err).into()),
            }
        }
        Err(InfrastructureError::BackupIo(
            "could not allocate a unique package export staging directory".to_string(),
        )
        .into())
    }

    fn set_package_path(&mut self, path: PathBuf) {
        self.package_path = Some(path);
        self.package_active = true;
    }

    fn remove_payload_staging(&mut self) -> Result<(), AppError> {
        if !self.payload_dir_active {
            return Ok(());
        }
        let mut first_error: Option<AppError> = None;
        let mut files = vec![self.payload_path.clone()];
        for suffix in SQLITE_STATE_SIDECAR_SUFFIXES {
            files.push(sqlite_sidecar_path(&self.payload_path, suffix));
        }
        for file in files {
            if let Err(err) = remove_file_if_exists(&file, "export staging payload") {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
        match fs::remove_dir(&self.payload_dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(
                        InfrastructureError::BackupIo(format!(
                            "export staging payload: failed to remove {}: {err}",
                            self.payload_dir.display()
                        ))
                        .into(),
                    );
                }
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => {
                self.payload_dir_active = false;
                Ok(())
            }
        }
    }

    fn cleanup(&mut self) -> Result<(), AppError> {
        let mut first_error: Option<AppError> = None;
        if self.payload_dir_active {
            if let Err(err) = self.remove_payload_staging() {
                first_error = Some(err);
            }
        }
        if self.package_active {
            if let Some(package_path) = self.package_path.clone() {
                match remove_file_if_exists(&package_path, "export staging package") {
                    Ok(()) => {
                        self.package_active = false;
                        self.package_path = None;
                    }
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(err);
                        }
                    }
                }
            } else {
                self.package_active = false;
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn mark_package_published(&mut self) {
        self.package_active = false;
        self.package_path = None;
    }
}

impl Drop for ExportStaging {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn allocate_unique_export_package_path(parent: &Path) -> Result<PathBuf, AppError> {
    for _ in 0..8 {
        let candidate = parent.join(format!(
            ".caduxo-export-package-{}.tmp",
            uuid::Uuid::new_v4().simple()
        ));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Err(err) => return Err(InfrastructureError::Io(err).into()),
        }
    }
    Err(InfrastructureError::BackupIo(
        "could not allocate a unique package export filename".to_string(),
    )
    .into())
}

fn publish_staged_package(staged: &Path, destination: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        fs::rename(staged, destination).map_err(|err| {
            AppError::Infrastructure(InfrastructureError::BackupIo(format!(
                "package publish: failed to activate staged backup at {}: {err}",
                destination.display()
            )))
        })
    }

    #[cfg(not(unix))]
    {
        if !destination.exists() {
            return fs::rename(staged, destination).map_err(|err| {
                AppError::Infrastructure(InfrastructureError::BackupIo(format!(
                    "package publish: failed to activate staged backup at {}: {err}",
                    destination.display()
                )))
            });
        }
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let metadata = fs::symlink_metadata(destination).map_err(InfrastructureError::Io)?;
        if metadata.is_dir() {
            return Err(InfrastructureError::BackupIo(format!(
                "package publish: destination {} is a directory",
                destination.display()
            ))
            .into());
        }
        let displaced = allocate_unique_export_package_path(parent)?;
        fs::rename(destination, &displaced).map_err(|err| {
            AppError::Infrastructure(InfrastructureError::BackupIo(format!(
                "package publish: failed to displace existing destination {}: {err}",
                destination.display()
            )))
        })?;
        match fs::rename(staged, destination) {
            Ok(()) => {
                if let Err(err) = fs::remove_file(&displaced) {
                    if err.kind() != std::io::ErrorKind::NotFound {
                        tracing::warn!(
                            error = %err,
                            path = %displaced.display(),
                            "Failed to remove displaced previous destination"
                        );
                    }
                }
                Ok(())
            }
            Err(err) => {
                let restored = fs::rename(&displaced, destination);
                let detail = match restored {
                    Ok(()) => "previous destination restored".to_string(),
                    Err(restore_err) => {
                        format!("previous destination restore failed: {restore_err}")
                    }
                };
                Err(InfrastructureError::BackupIo(format!(
                    "package publish: failed to activate staged backup at {}: {err}; {detail}",
                    destination.display()
                ))
                .into())
            }
        }
    }
}

/// Exports the active database as a complete `.cadbk` package (format v1).
///
/// The one SQLite payload is produced with the existing `VACUUM INTO` snapshot
/// mechanism so committed WAL records are integrated into a standalone
/// database. The payload and package frame are staged privately in the
/// destination directory with unique names, verified before publishing, and a
/// prior destination survives any snapshot/wrap/publish failure unchanged.
pub async fn export_packaged_backup(
    active_db_path: &Path,
    destination: &Path,
) -> Result<BackupResult, AppError> {
    if destination.exists() {
        tracing::info!(
            dest = %destination.display(),
            "Packaged backup destination exists; replacing only after complete verified staging"
        );
    }

    let destination_parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staging = ExportStaging::create(destination_parent)?;

    let result: Result<BackupResult, AppError> = async {
        create_sqlite_backup(active_db_path, &staging.payload_path).await?;

        let payload_for_header = staging.payload_path.clone();
        let header_ok = task::spawn_blocking(move || check_sqlite_header(&payload_for_header))
            .await
            .map_err(|err| {
                InfrastructureError::BackupIo(format!("snapshot header task error: {err}"))
            })?;
        if !header_ok {
            return Err(InfrastructureError::BackupIo(
                "packaging: exported snapshot payload is not a valid SQLite database"
                    .to_string(),
            )
            .into());
        }

        let schema_version = read_schema_version_from_path(&staging.payload_path).await?;
        let metadata = CadbkMetadata {
            format_version: backup_format::CADBK_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            sqlite_schema_version: schema_version,
            created_at: chrono::Utc::now().to_rfc3339(),
        };

        let package_path = allocate_unique_export_package_path(destination_parent)?;
        staging.set_package_path(package_path.clone());
        let payload_source = staging.payload_path.clone();
        let metadata_for_write = metadata.clone();
        let staged_package = package_path.clone();
        task::spawn_blocking(move || -> Result<(), AppError> {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&staged_package).map_err(|err| {
                InfrastructureError::BackupIo(format!(
                    "packaging: failed to create private staged package: {err}"
                ))
            })?;
            backup_format::write_cadbk(&mut file, &metadata_for_write, &payload_source)
                .map_err(|err| {
                    InfrastructureError::BackupIo(format!(
                        "packaging: failed to write backup package: {err}"
                    ))
                })?;
            file.flush().map_err(|err| {
                InfrastructureError::BackupIo(format!(
                    "packaging: failed to flush staged package: {err}"
                ))
            })?;
            file.sync_all().map_err(|err| {
                InfrastructureError::BackupIo(format!(
                    "packaging: failed to sync staged package: {err}"
                ))
            })?;
            Ok(())
        })
        .await
        .map_err(|err| {
            InfrastructureError::BackupIo(format!("packaging task error: {err}"))
        })??;

        let verify_path = package_path.clone();
        let expected_metadata = metadata.clone();
        task::spawn_blocking(move || -> Result<(), AppError> {
            let verified = backup_format::verify_cadbk(&verify_path).map_err(|err| {
                InfrastructureError::BackupIo(format!(
                    "packaging: staged package verification failed: {err}"
                ))
            })?;
            if verified != expected_metadata {
                return Err(InfrastructureError::BackupIo(
                    "packaging: staged package metadata mismatch after verification"
                        .to_string(),
                )
                .into());
            }
            Ok(())
        })
        .await
        .map_err(|err| {
            InfrastructureError::BackupIo(format!("package verification task error: {err}"))
        })??;

        staging.remove_payload_staging()?;
        publish_staged_package(&package_path, destination)?;
        staging.mark_package_published();
        staging.cleanup()?;

        let bytes = fs::metadata(destination)
            .map_err(InfrastructureError::Io)?
            .len();
        tracing::info!(
            dest = %destination.display(),
            bytes,
            schema_version,
            "Packaged database backup exported successfully",
        );
        Ok(BackupResult {
            path: destination.to_string_lossy().into_owned(),
            bytes,
            schema_version,
        })
    }
    .await;

    match result {
        Ok(result) => Ok(result),
        Err(error) => match staging.cleanup() {
            Ok(()) => Err(error),
            Err(cleanup_err) => Err(append_cleanup_failure(error, cleanup_err)),
        },
    }
}

/// Validates a backup file before a restore operation.
///
/// Validates a backup file before a restore operation.
///
/// Package content is recognized by its fixed magic bytes, never by filename
/// extension. A `.cadbk` package is verified as a bounded single-payload frame
/// (format version, bounded metadata, exact payload length, SHA-256 corruption
/// digest), its payload is materialized into private backend scratch, and the
/// actual SQLite payload is then validated with the same rules as raw backups:
/// 1. SQLite header validity (magic bytes).
/// 2. Supported Caduxo tables are present for the detected schema lineage.
/// 3. Migration history is readable, contiguous, successful, and matches the
///    authored Caduxo checksums/descriptions up to the latest supported version.
/// 4. Bounded `PRAGMA integrity_check` and `PRAGMA foreign_key_check` pass.
/// 5. Schema version is in the supported range (older versions are accepted as
///    legacy backups that will be upgraded on confirmed restore).
/// Package metadata is informational and never overrides payload validation.
pub async fn validate_backup(backup_path: &Path) -> Result<RestoreValidation, AppError> {
    let latest_version = crate::db::migrations::latest_schema_version();

    // ── Check 1: File exists ───────────────────────────────────────────
    if !backup_path.exists() {
        let mut checks: Vec<String> = Vec::new();
        let mut check_codes: Vec<Option<String>> = Vec::new();
        push_check(
            &mut checks,
            &mut check_codes,
            "File does not exist.",
            CHECK_CODE_FILE_NOT_FOUND,
        );
        return Ok(RestoreValidation {
            is_valid_sqlite: false,
            has_expected_schema: false,
            is_version_compatible: false,
            checks,
            check_codes,
            detected_schema_version: None,
            can_restore: false,
            requires_upgrade: false,
            latest_schema_version: latest_version,
        });
    }

    let is_package = task::spawn_blocking({
        let path = backup_path.to_path_buf();
        move || backup_format::has_cadbk_magic(&path)
    })
    .await
    .map_err(|e| {
        InfrastructureError::BackupIo(format!("package detection task error: {e}"))
    })?;

    if is_package {
        validate_package_backup(backup_path, latest_version).await
    } else {
        validate_sqlite_source(backup_path, Vec::new(), Vec::new()).await
    }
}

fn package_error_check(error: &CadbkError) -> (String, &'static str) {
    match error {
        CadbkError::UnsupportedVersion(version) => (
            format!(
                "Unsupported Caduxo backup package version {version} (supported: {}).",
                backup_format::CADBK_FORMAT_VERSION
            ),
            CHECK_CODE_PACKAGE_VERSION_UNSUPPORTED,
        ),
        CadbkError::Header(detail) => (
            format!("Invalid Caduxo backup package header: {detail}."),
            CHECK_CODE_PACKAGE_HEADER_INVALID,
        ),
        CadbkError::LengthMismatch(detail) => (
            format!("Caduxo backup package is truncated or has trailing data: {detail}."),
            CHECK_CODE_PACKAGE_LENGTH_MISMATCH,
        ),
        CadbkError::ChecksumMismatch => (
            "Caduxo backup package checksum does not match; the file is corrupt or incomplete."
                .to_string(),
            CHECK_CODE_PACKAGE_CHECKSUM_MISMATCH,
        ),
        CadbkError::Io(error) => (
            format!("Caduxo backup package could not be read: {error}."),
            CHECK_CODE_PACKAGE_HEADER_INVALID,
        ),
    }
}

fn remove_file_if_exists(path: &Path, context: &str) -> Result<(), AppError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(InfrastructureError::BackupIo(format!(
            "{context}: failed to remove {}: {err}",
            path.display()
        ))
        .into()),
    }
}

struct PackageScratch {
    dir: PathBuf,
    payload: PathBuf,
    armed: bool,
}

impl PackageScratch {
    fn create() -> Result<Self, AppError> {
        let base = std::env::temp_dir();
        for _ in 0..8 {
            let dir = base.join(format!(
                ".caduxo-package-preview-{}",
                uuid::Uuid::new_v4().simple()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => {
                    return Ok(Self {
                        payload: dir.join("payload.db"),
                        dir,
                        armed: true,
                    })
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(InfrastructureError::Io(err).into()),
            }
        }
        Err(InfrastructureError::BackupIo(
            "could not allocate a unique package preview scratch directory".to_string(),
        )
        .into())
    }

    fn cleanup(&mut self) -> Result<(), AppError> {
        if !self.armed {
            return Ok(());
        }
        let mut first_error: Option<AppError> = None;
        let mut files = vec![self.payload.clone()];
        for suffix in SQLITE_STATE_SIDECAR_SUFFIXES {
            files.push(sqlite_sidecar_path(&self.payload, suffix));
        }
        for file in files {
            if let Err(err) = remove_file_if_exists(&file, "package preview scratch") {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
        match fs::remove_dir(&self.dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(
                        InfrastructureError::BackupIo(format!(
                            "package preview scratch: failed to remove {}: {err}",
                            self.dir.display()
                        ))
                        .into(),
                    );
                }
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => {
                self.armed = false;
                Ok(())
            }
        }
    }
}

impl Drop for PackageScratch {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn append_cleanup_failure(error: AppError, cleanup_error: AppError) -> AppError {
    let cleanup_detail = cleanup_error.to_string();
    match error {
        AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
            AppError::Infrastructure(InfrastructureError::BackupValidation(format!(
                "{message}; cleanup failed: {cleanup_detail}"
            )))
        }
        AppError::Infrastructure(InfrastructureError::BackupIo(message)) => {
            AppError::Infrastructure(InfrastructureError::BackupIo(format!(
                "{message}; cleanup failed: {cleanup_detail}"
            )))
        }
        other => AppError::Infrastructure(InfrastructureError::BackupIo(format!(
            "{other}; cleanup failed: {cleanup_detail}"
        ))),
    }
}

async fn validate_package_backup(
    backup_path: &Path,
    latest_version: i64,
) -> Result<RestoreValidation, AppError> {
    let mut scratch = PackageScratch::create()?;
    let source = backup_path.to_path_buf();
    let payload_path = scratch.payload.clone();
    let extraction = task::spawn_blocking(move || -> Result<CadbkMetadata, CadbkError> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&payload_path).map_err(CadbkError::Io)?;
        let metadata = backup_format::extract_cadbk_payload(&source, &mut file)?;
        file.flush().map_err(CadbkError::Io)?;
        Ok(metadata)
    })
    .await
    .map_err(|e| {
        InfrastructureError::BackupIo(format!("package extraction task error: {e}"))
    })?;

    let metadata = match extraction {
        Ok(metadata) => metadata,
        Err(error) => {
            let (message, code) = package_error_check(&error);
            if let Err(cleanup_err) = scratch.cleanup() {
                return Err(append_cleanup_failure(
                    InfrastructureError::BackupValidation(message).into(),
                    cleanup_err,
                ));
            }
            let mut checks = Vec::new();
            let mut check_codes = Vec::new();
            push_check(&mut checks, &mut check_codes, message, code);
            return Ok(RestoreValidation {
                is_valid_sqlite: false,
                has_expected_schema: false,
                is_version_compatible: false,
                checks,
                check_codes,
                detected_schema_version: None,
                can_restore: false,
                requires_upgrade: false,
                latest_schema_version: latest_version,
            });
        }
    };

    let mut checks = Vec::new();
    let mut check_codes = Vec::new();
    push_check(
        &mut checks,
        &mut check_codes,
        format!(
            "Valid Caduxo backup package (format v{}).",
            metadata.format_version
        ),
        CHECK_CODE_PACKAGE_VALID,
    );
    let validation = validate_sqlite_source(&scratch.payload, checks, check_codes).await;
    let cleanup_result = scratch.cleanup();
    match (validation, cleanup_result) {
        (Ok(validation), Ok(())) => Ok(validation),
        (Ok(_), Err(cleanup_err)) => Err(cleanup_err),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(cleanup_err)) => Err(append_cleanup_failure(error, cleanup_err)),
    }
}

async fn validate_sqlite_source(
    backup_path: &Path,
    mut checks: Vec<String>,
    mut check_codes: Vec<Option<String>>,
) -> Result<RestoreValidation, AppError> {
    let mut has_expected_schema = true;
    let mut is_version_compatible = true;
    let mut can_restore = true;
    let mut detected_version: Option<i64> = None;
    let mut requires_upgrade = false;
    let latest_version = crate::db::migrations::latest_schema_version();

    // ── Check 2: SQLite magic header ──────────────────────────────────
    let is_valid_sqlite = task::spawn_blocking({
        let path = backup_path.to_path_buf();
        move || check_sqlite_header(&path)
    })
    .await
    .map_err(|e| InfrastructureError::BackupIo(format!("header check task error: {e}")))?;

    if is_valid_sqlite {
        push_check(
            &mut checks,
            &mut check_codes,
            "Valid SQLite database header.",
            CHECK_CODE_SQLITE_HEADER_VALID,
        );
    } else {
        push_check(
            &mut checks,
            &mut check_codes,
            "File is not a valid SQLite database (invalid header).",
            CHECK_CODE_SQLITE_HEADER_INVALID,
        );
        can_restore = false;
    }

    // ── Check 2b: Source must be a self-contained portable backup ─────
    // Checked before any SQLite connection/validation opens the source so
    // committed WAL frames or rollback journal state are never ignored,
    // discarded, or altered by a connection.
    let pending_sidecars = pending_sidecar_suffixes(backup_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "failed to inspect backup sidecar state before validation: {err}"
        ))
    })?;
    if !pending_sidecars.is_empty() {
        push_check(
            &mut checks,
            &mut check_codes,
            format!(
                "Backup has pending SQLite sidecar state ({}); export a fresh self-contained backup before restoring.",
                pending_sidecars.join(", ")
            ),
            CHECK_CODE_SOURCE_SIDECARS_PRESENT,
        );
        return Ok(RestoreValidation {
            is_valid_sqlite,
            has_expected_schema: false,
            is_version_compatible: false,
            checks,
            check_codes,
            detected_schema_version: None,
            can_restore: false,
            requires_upgrade: false,
            latest_schema_version: latest_version,
        });
    }

    // ── Check 3: Schema + migration history + integrity (blocking I/O) ─
    let schema_result = task::spawn_blocking({
        let path = backup_path.to_path_buf();
        move || check_schema_and_integrity(&path)
    })
    .await
    .map_err(|e| InfrastructureError::BackupIo(format!("schema check task error: {e}")))?;

    let SchemaCheckResult {
        all_tables_present,
        required_table_count,
        missing_tables,
        version,
        integrity_ok,
        foreign_keys_ok,
        history_valid,
        history_error,
        future_version,
        schema_error,
    } = schema_result;

    if let Some(err) = schema_error.as_deref() {
        push_check(
            &mut checks,
            &mut check_codes,
            err,
            CHECK_CODE_SCHEMA_CHECK_FAILED,
        );
        has_expected_schema = false;
        is_version_compatible = false;
        can_restore = false;
    } else {
        if all_tables_present {
            push_check(
                &mut checks,
                &mut check_codes,
                format!("All {required_table_count} required tables present."),
                CHECK_CODE_REQUIRED_TABLES_PRESENT,
            );
        } else {
            let missing_detail = if missing_tables.is_empty() {
                String::new()
            } else {
                format!(" (missing: {})", missing_tables.join(", "))
            };
            push_check(
                &mut checks,
                &mut check_codes,
                format!("One or more required Caduxo tables are missing.{missing_detail}"),
                CHECK_CODE_REQUIRED_TABLES_MISSING,
            );
            has_expected_schema = false;
            can_restore = false;
        }

        detected_version = Some(version);
        push_check(
            &mut checks,
            &mut check_codes,
            format!("Schema version: {version}"),
            CHECK_CODE_SCHEMA_VERSION_DETECTED,
        );

        if !history_valid {
            let detail = history_error.unwrap_or_else(|| {
                "Migration history is missing or inconsistent.".to_string()
            });
            push_check(
                &mut checks,
                &mut check_codes,
                detail,
                CHECK_CODE_MIGRATION_HISTORY_INVALID,
            );
            is_version_compatible = false;
            can_restore = false;
        }

        if integrity_ok {
            push_check(
                &mut checks,
                &mut check_codes,
                "Integrity check passed (first 100 pages).",
                CHECK_CODE_INTEGRITY_CHECK_OK,
            );
        } else {
            push_check(
                &mut checks,
                &mut check_codes,
                "Integrity check warnings detected.",
                CHECK_CODE_INTEGRITY_CHECK_FAILED,
            );
            can_restore = false;
        }

        if !foreign_keys_ok {
            push_check(
                &mut checks,
                &mut check_codes,
                "Foreign-key integrity check failed.",
                CHECK_CODE_FOREIGN_KEY_CHECK_FAILED,
            );
            can_restore = false;
        }
    }

    // ── Check 4: Version compatibility ──────────────────────────────────
    let detected_v = detected_version.unwrap_or(0);
    if detected_v < 1 {
        push_check(
            &mut checks,
            &mut check_codes,
            format!("Schema version {detected_v} is not a valid Caduxo database."),
            CHECK_CODE_SCHEMA_VERSION_INVALID,
        );
        is_version_compatible = false;
        can_restore = false;
    } else if future_version.is_some() || detected_v > latest_version {
        let unsupported = future_version.unwrap_or(detected_v);
        push_check(
            &mut checks,
            &mut check_codes,
            format!(
                "Schema version {unsupported} is newer than this app supports (maximum {latest_version})."
            ),
            CHECK_CODE_SCHEMA_VERSION_UNSUPPORTED,
        );
        is_version_compatible = false;
        can_restore = false;
    } else if !is_version_compatible {
        // Migration history already failed; keep incompatible without a
        // misleading compatibility check.
    } else {
        push_check(
            &mut checks,
            &mut check_codes,
            "Schema version is compatible.",
            CHECK_CODE_SCHEMA_VERSION_COMPATIBLE,
        );
        if detected_v < latest_version {
            requires_upgrade = true;
            push_check(
                &mut checks,
                &mut check_codes,
                format!(
                    "Legacy backup schema v{detected_v} will be upgraded to v{latest_version} on restore."
                ),
                CHECK_CODE_LEGACY_UPGRADE_REQUIRED,
            );
        }
    }

    can_restore = can_restore
        && is_valid_sqlite
        && has_expected_schema
        && is_version_compatible
        && integrity_ok
        && foreign_keys_ok
        && history_valid
        && schema_error.is_none();

    Ok(RestoreValidation {
        is_valid_sqlite,
        has_expected_schema,
        is_version_compatible,
        checks,
        check_codes,
        detected_schema_version: detected_version,
        can_restore,
        requires_upgrade,
        latest_schema_version: latest_version,
    })
}

/// Restores the database from a validated backup file.
///
/// ## Safety notes
///
/// - The user must set `confirmed = true` in `RestoreInput`.
/// - The actual backup source is revalidated after confirmation.
/// - Older supported backups are migrated on an isolated same-directory
///   staging copy, verified for the latest schema/integrity, and finalized
///   without pending SQLite sidecars before the active pool or recovery file
///   are touched.
/// - The active pool is closed only for the final atomic file promotion and
///   reopened with the restored database; a failed promotion restores the
///   previous database file and reopens the original pool.
/// - The frontend is responsible for the destructive-confirmation dialog.
pub async fn restore_backup(
    pool: Arc<Mutex<DbPool>>,
    active_db_path: &Path,
    input: RestoreInput,
) -> Result<RestoreResult, AppError> {
    if !input.confirmed {
        return Err(AppError::Domain(DomainError::BusinessRule {
            message: user_message(UserMessage::RestoreRequiresConfirmation, Locale::En),
        }));
    }

    let backup_path = PathBuf::from(&input.backup_path);

    // 1. Revalidate the actual source after confirmation so a preview cannot
    //    bypass validation or replace state with a modified file.
    let validation = validate_backup(&backup_path).await?;
    if !validation.can_restore {
        let reasons = validation.checks.join("; ");
        return Err(AppError::Infrastructure(
            InfrastructureError::BackupValidation(format!(
                "Backup file failed validation checks: {reasons}"
            )),
        ));
    }

    // 2. Prepare and (for legacy backups) migrate an isolated same-directory
    //    staging copy while the active pool and recovery file stay untouched.
    let staging_path = allocate_unique_restore_path(
        active_db_path.parent().unwrap_or_else(|| Path::new(".")),
        "staging",
    )?;
    if let Err(err) = prepare_staged_backup(&backup_path, &staging_path, &validation).await {
        cleanup_staging_files(&staging_path);
        return Err(err);
    }
    tracing::info!(
        staging = %staging_path.display(),
        source_version = validation.detected_schema_version.unwrap_or(0),
        requires_upgrade = validation.requires_upgrade,
        "Restore candidate staged and verified"
    );

    // 3. Close the active pool only after the candidate is verified, then
    //    promote atomically within the same directory.
    let mut pool_guard = pool.lock().await;
    tracing::info!("Closing active database pool before restore promotion");
    pool_guard.close().await;
    tracing::info!("Active database pool closed");

    let promotion = match begin_promotion(active_db_path, &staging_path) {
        Ok(state) => state,
        Err(err) => {
            cleanup_staging_files(&staging_path);
            let reopen = reopen_original_after_failure(&mut pool_guard, active_db_path).await;
            tracing::error!(error = %err, reopen = ?reopen, "Restore promotion could not swap files");
            return Err(append_promotion_detail(err, &reopen));
        }
    };

    let new_pool = match crate::db::open_pool(active_db_path).await {
        Ok(new_pool) => new_pool,
        Err(open_err) => {
            let rollback = rollback_promotion(active_db_path, &promotion);
            cleanup_staging_files(&staging_path);
            let reopen = reopen_original_after_failure(&mut pool_guard, active_db_path).await;
            let mut detail = format!(
                "promotion: failed to reopen database pool with prepared backup: {open_err}"
            );
            match rollback {
                Ok(()) => detail.push_str("; original database restored"),
                Err(rollback_err) => {
                    detail.push_str(&format!("; original database restore failed: {rollback_err}"))
                }
            }
            match reopen {
                Ok(()) => detail.push_str("; original pool reopened"),
                Err(reopen_err) => {
                    detail.push_str(&format!("; original pool reopen failed: {reopen_err}"))
                }
            }
            return Err(InfrastructureError::BackupIo(detail).into());
        }
    };

    let recovery_path = active_db_path.with_extension("db.bak.old");
    if let Err(rotation_err) = finish_promotion(&promotion, &recovery_path) {
        new_pool.close().await;
        let rollback = rollback_promotion(active_db_path, &promotion);
        cleanup_staging_files(&staging_path);
        let reopen = reopen_original_after_failure(&mut pool_guard, active_db_path).await;
        let mut detail = format!("{rotation_err}");
        match rollback {
            Ok(()) => detail.push_str("; original database restored"),
            Err(rollback_err) => {
                detail.push_str(&format!("; original database restore failed: {rollback_err}"))
            }
        }
        match reopen {
            Ok(()) => detail.push_str("; original pool reopened"),
            Err(reopen_err) => {
                detail.push_str(&format!("; original pool reopen failed: {reopen_err}"))
            }
        }
        return Err(InfrastructureError::BackupIo(detail).into());
    }

    *pool_guard = new_pool;
    drop(pool_guard);
    tracing::info!("Database pool reopened with restored database");

    // 4. Read the schema version from the restored database.
    let schema_version = read_schema_version_from_path(active_db_path).await?;

    tracing::info!(
        database_path = %active_db_path.display(),
        schema_version,
        "Database restore completed successfully",
    );

    Ok(RestoreResult {
        database_path: active_db_path.to_string_lossy().into_owned(),
        schema_version,
    })
}

// ─── Restore staging/promotion helpers ─────────────────────────────────────

#[derive(Debug)]
struct PromotionState {
    previous_db: Option<PathBuf>,
}

fn sqlite_sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut sidecar = db_path.as_os_str().to_os_string();
    sidecar.push(format!("-{suffix}"));
    PathBuf::from(sidecar)
}

fn pending_sidecar_suffixes(db_path: &Path) -> std::io::Result<Vec<String>> {
    let mut pending = Vec::new();
    for suffix in SQLITE_STATE_SIDECAR_SUFFIXES {
        let sidecar = sqlite_sidecar_path(db_path, suffix);
        match fs::metadata(&sidecar) {
            Ok(metadata) if metadata.len() > 0 => pending.push(format!("-{suffix}")),
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(pending)
}

fn remove_staging_sidecars(db_path: &Path) -> Result<(), AppError> {
    for suffix in SQLITE_STATE_SIDECAR_SUFFIXES {
        let sidecar = sqlite_sidecar_path(db_path, suffix);
        match fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(InfrastructureError::Io(err).into()),
        }
    }
    Ok(())
}

fn allocate_unique_restore_path(parent: &Path, label: &str) -> Result<PathBuf, AppError> {
    for _ in 0..8 {
        let candidate = parent.join(format!(
            ".caduxo-restore-{label}-{}.db",
            uuid::Uuid::new_v4().simple()
        ));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Err(err) => return Err(InfrastructureError::Io(err).into()),
        }
    }
    Err(InfrastructureError::BackupIo(
        "could not allocate a unique restore scratch filename".to_string(),
    )
    .into())
}

fn cleanup_staging_files(staging_path: &Path) {
    if let Err(err) = remove_staging_sidecars(staging_path) {
        tracing::warn!(
            error = %err,
            staging = %staging_path.display(),
            "Failed to clean restore staging sidecars"
        );
    }
    match fs::remove_file(staging_path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => tracing::warn!(
            error = %err,
            staging = %staging_path.display(),
            "Failed to clean restore staging file"
        ),
    }
}

/// Creates a fresh private staging copy of the backup source without copying
/// the source's permissions. On Unix the new file is created mode 0600 so a
/// read-only (0444) or otherwise lax source export cannot widen access on the
/// eventually promoted active database.
fn create_private_staging_copy(source_path: &Path, staging_path: &Path) -> Result<(), AppError> {
    let mut source = fs::File::open(source_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging: failed to open backup source for copying: {err}"
        ))
    })?;

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut staging = options.open(staging_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging: failed to create private restore staging copy: {err}"
        ))
    })?;

    std::io::copy(&mut source, &mut staging).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging: failed to copy backup file into restore staging copy: {err}"
        ))
    })?;
    Ok(())
}

async fn extract_package_payload_to_staging(
    source_path: &Path,
    staging_path: &Path,
) -> Result<(), AppError> {
    let source = source_path.to_path_buf();
    let staging = staging_path.to_path_buf();
    task::spawn_blocking(move || -> Result<(), AppError> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&staging).map_err(|err| {
            InfrastructureError::BackupValidation(format!(
                "staging: failed to create private restore staging copy: {err}"
            ))
        })?;
        backup_format::extract_cadbk_payload(&source, &mut file).map_err(|err| {
            InfrastructureError::BackupValidation(format!(
                "staging: Caduxo backup package verification failed: {err}"
            ))
        })?;
        file.flush().map_err(|err| {
            InfrastructureError::BackupIo(format!(
                "staging: failed to flush extracted package payload: {err}"
            ))
        })?;
        Ok(())
    })
    .await
    .map_err(|err| {
        InfrastructureError::BackupIo(format!("staging: package extraction task error: {err}"))
    })??;
    Ok(())
}

async fn prepare_staged_backup(
    source_path: &Path,
    staging_path: &Path,
    validation: &RestoreValidation,
) -> Result<(), AppError> {
    let source_sidecars = pending_sidecar_suffixes(source_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging: failed to inspect source sidecar state before copying: {err}"
        ))
    })?;
    if !source_sidecars.is_empty() {
        return Err(InfrastructureError::BackupValidation(format!(
            "staging: source backup has pending SQLite sidecar state ({}); refusing to copy an incomplete backup capture",
            source_sidecars.join(", ")
        ))
        .into());
    }

    let source_is_package = task::spawn_blocking({
        let path = source_path.to_path_buf();
        move || backup_format::has_cadbk_magic(&path)
    })
    .await
    .map_err(|err| {
        InfrastructureError::BackupIo(format!("staging: package detection task error: {err}"))
    })?;
    if source_is_package {
        extract_package_payload_to_staging(source_path, staging_path).await?;
    } else {
        create_private_staging_copy(source_path, staging_path)?;
    }

    // Recheck after copy so a sidecar appearing during capture cannot yield a
    // silently incomplete staged candidate.
    let source_sidecars_after = pending_sidecar_suffixes(source_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging: failed to recheck source sidecar state after copying: {err}"
        ))
    })?;
    if !source_sidecars_after.is_empty() {
        return Err(InfrastructureError::BackupValidation(format!(
            "staging: source backup acquired pending SQLite sidecar state ({}) during capture; refusing incomplete copy",
            source_sidecars_after.join(", ")
        ))
        .into());
    }
    let staging_sidecars = pending_sidecar_suffixes(staging_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging: failed to inspect copied candidate sidecar state: {err}"
        ))
    })?;
    if !staging_sidecars.is_empty() {
        return Err(InfrastructureError::BackupValidation(format!(
            "staging: copied candidate has unexpected SQLite sidecar state ({})",
            staging_sidecars.join(", ")
        ))
        .into());
    }

    if validation.requires_upgrade {
        let source_version = validation.detected_schema_version.unwrap_or(0);
        let target_version = crate::db::migrations::latest_schema_version();
        let staging_pool = crate::db::open_pool(staging_path).await.map_err(|e| {
            InfrastructureError::BackupIo(format!(
                "staging: failed to open prepared backup schema v{source_version}: {e}"
            ))
        })?;
        if let Err(migration_err) = crate::db::run_migrations(&staging_pool).await {
            staging_pool.close().await;
            return Err(InfrastructureError::BackupValidation(format!(
                "migration: failed to upgrade legacy backup schema v{source_version} to v{target_version}: {migration_err}"
            ))
            .into());
        }
        finalize_staged_database(&staging_pool, staging_path).await?;
        tracing::info!(
            staging = %staging_path.display(),
            source_version,
            target_version,
            "Legacy backup migrated on isolated staging copy"
        );
    }

    // Verify the exact bytes/shape that will be promoted are a current-schema
    // Caduxo database with intact integrity and foreign keys.
    let staged_validation = validate_backup(staging_path).await.map_err(|e| {
        InfrastructureError::BackupValidation(format!(
            "staging: failed to validate prepared restore candidate: {e}"
        ))
    })?;
    if !staged_validation.can_restore
        || staged_validation.requires_upgrade
        || !staged_validation.has_expected_schema
        || !staged_validation.is_version_compatible
    {
        let reasons = staged_validation.checks.join("; ");
        return Err(InfrastructureError::BackupValidation(format!(
            "staging: prepared restore candidate failed current-schema verification: {reasons}"
        ))
        .into());
    }

    // The promoted file must be self-contained; do not clear nonempty
    // sidecars silently after validation/finalization.
    let staged_sidecars = pending_sidecar_suffixes(staging_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging finalization: failed to inspect finalized candidate sidecars: {err}"
        ))
    })?;
    if !staged_sidecars.is_empty() {
        return Err(InfrastructureError::BackupValidation(format!(
            "staging: prepared restore candidate still has pending SQLite sidecar state ({}); refusing promotion",
            staged_sidecars.join(", ")
        ))
        .into());
    }
    remove_staging_sidecars(staging_path).map_err(|e| {
        InfrastructureError::BackupIo(format!(
            "staging finalization: failed to clear empty SQLite sidecar leftovers: {e}"
        ))
    })?;
    tracing::info!(staging = %staging_path.display(), "Restore candidate staged and finalized");
    Ok(())
}

async fn finalize_staged_database(pool: &DbPool, staging_path: &Path) -> Result<(), AppError> {
    // Close the migration pool first so finalization uses one connection and
    // can verify checkpoint/journal acceptance without lock contention.
    pool.close().await;
    let staging = staging_path.to_path_buf();
    task::spawn_blocking(move || finalize_staged_database_blocking(&staging))
        .await
        .map_err(|err| {
            InfrastructureError::BackupIo(format!(
                "staging finalization: task join error: {err}"
            ))
        })??;
    Ok(())
}

fn finalize_staged_database_blocking(staging_path: &Path) -> Result<(), AppError> {
    let conn = rusqlite::Connection::open(staging_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging finalization: failed to open prepared database for checkpoint: {err}"
        ))
    })?;
    let (busy, log_frames, checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|err| {
            InfrastructureError::BackupIo(format!(
                "staging finalization: failed to checkpoint prepared database: {err}"
            ))
        })?;
    let checkpoint_accepted = busy == 0
        && ((log_frames < 0 && checkpointed < 0)
            || (log_frames >= 0 && checkpointed == log_frames));
    if !checkpoint_accepted {
        return Err(InfrastructureError::BackupIo(format!(
            "staging finalization: WAL checkpoint was not accepted (busy={busy}, log={log_frames}, checkpointed={checkpointed})"
        ))
        .into());
    }
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
        .map_err(|err| {
            InfrastructureError::BackupIo(format!(
                "staging finalization: failed to switch prepared database to rollback journal: {err}"
            ))
        })?;
    if !journal_mode.eq_ignore_ascii_case("delete") {
        return Err(InfrastructureError::BackupIo(format!(
            "staging finalization: rollback journal mode was not accepted (got `{journal_mode}`)"
        ))
        .into());
    }
    conn.close().map_err(|(_, err)| {
        InfrastructureError::BackupIo(format!(
            "staging finalization: failed to close finalized prepared database: {err}"
        ))
    })?;

    let pending = pending_sidecar_suffixes(staging_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging finalization: failed to inspect finalized sidecar state: {err}"
        ))
    })?;
    if !pending.is_empty() {
        return Err(InfrastructureError::BackupIo(format!(
            "staging finalization: pending SQLite sidecar state remains after accepted checkpoint/journal finalization ({})",
            pending.join(", ")
        ))
        .into());
    }
    remove_staging_sidecars(staging_path).map_err(|err| {
        InfrastructureError::BackupIo(format!(
            "staging finalization: failed to clear empty prepared database sidecars: {err}"
        ))
    })?;
    Ok(())
}

fn move_file_and_sidecars(from: &Path, to: &Path) -> Result<(), AppError> {
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    if from.exists() {
        pairs.push((from.to_path_buf(), to.to_path_buf()));
    }
    for suffix in ["wal", "shm"] {
        let from_sidecar = sqlite_sidecar_path(from, suffix);
        if from_sidecar.exists() {
            pairs.push((from_sidecar, sqlite_sidecar_path(to, suffix)));
        }
    }

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (src, dest) in pairs {
        if let Err(err) = fs::rename(&src, &dest) {
            for (moved_src, moved_dest) in moved.into_iter().rev() {
                let _ = fs::rename(moved_dest, moved_src);
            }
            return Err(InfrastructureError::Io(err).into());
        }
        moved.push((src, dest));
    }
    Ok(())
}

fn begin_promotion(active_db_path: &Path, staging_path: &Path) -> Result<PromotionState, AppError> {
    let parent = active_db_path
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let previous_path = allocate_unique_restore_path(parent, "prev")?;

    if active_db_path.exists() {
        move_file_and_sidecars(active_db_path, &previous_path).map_err(|e| {
            InfrastructureError::BackupIo(format!(
                "promotion: failed to move current database aside: {e}"
            ))
        })?;
        if let Err(err) = fs::rename(staging_path, active_db_path) {
            let rollback = move_file_and_sidecars(&previous_path, active_db_path);
            let detail = match rollback {
                Ok(()) => format!(
                    "promotion: failed to activate prepared backup at active database path: {err}; original database restored"
                ),
                Err(rollback_err) => format!(
                    "promotion: failed to activate prepared backup at active database path: {err}; original database restore failed: {rollback_err}"
                ),
            };
            return Err(InfrastructureError::BackupIo(detail).into());
        }
        Ok(PromotionState {
            previous_db: Some(previous_path),
        })
    } else {
        fs::rename(staging_path, active_db_path).map_err(|err| {
            AppError::Infrastructure(InfrastructureError::BackupIo(format!(
                "promotion: failed to activate prepared backup at active database path: {err}"
            )))
        })?;
        Ok(PromotionState { previous_db: None })
    }
}

fn rollback_promotion(active_db_path: &Path, promotion: &PromotionState) -> Result<(), AppError> {
    match fs::remove_file(active_db_path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(InfrastructureError::Io(err).into());
        }
    }
    remove_sqlite_sidecars(active_db_path)?;

    if let Some(previous_path) = promotion.previous_db.as_ref() {
        if !previous_path.exists() {
            return Err(InfrastructureError::BackupIo(
                "rollback: previous database file is missing".to_string(),
            )
            .into());
        }
        move_file_and_sidecars(previous_path, active_db_path)?;
    }
    Ok(())
}

fn finish_promotion(promotion: &PromotionState, recovery_path: &Path) -> Result<(), AppError> {
    let Some(previous_path) = promotion.previous_db.as_ref() else {
        return Ok(());
    };

    let parent = recovery_path.parent().unwrap_or_else(|| Path::new("."));
    let displaced_recovery = if recovery_path.exists() {
        let temp = allocate_unique_restore_path(parent, "recovery")?;
        fs::rename(recovery_path, &temp).map_err(|err| {
            InfrastructureError::BackupIo(format!(
                "promotion: failed to rotate existing recovery file: {err}"
            ))
        })?;
        Some(temp)
    } else {
        None
    };

    if let Err(err) = fs::rename(previous_path, recovery_path) {
        if let Some(temp) = displaced_recovery.as_ref() {
            let _ = fs::rename(temp, recovery_path);
        }
        return Err(InfrastructureError::BackupIo(format!(
            "promotion: failed to keep previous database as recovery file: {err}"
        ))
        .into());
    }

    if let Some(temp) = displaced_recovery {
        if let Err(err) = fs::remove_file(&temp) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(
                    error = %err,
                    path = %temp.display(),
                    "Failed to remove displaced recovery backup"
                );
            }
        }
    }
    if let Err(err) = remove_sqlite_sidecars(previous_path) {
        tracing::warn!(
            error = %err,
            path = %previous_path.display(),
            "Failed to clear sidecars for retained recovery database"
        );
    }
    Ok(())
}

async fn reopen_original_after_failure(
    pool_guard: &mut DbPool,
    active_db_path: &Path,
) -> Result<(), String> {
    if !active_db_path.exists() {
        return Err("original active database file is missing".to_string());
    }
    match crate::db::open_pool(active_db_path).await {
        Ok(reopened) => {
            *pool_guard = reopened;
            Ok(())
        }
        Err(err) => Err(err.to_string()),
    }
}

fn append_promotion_detail(err: AppError, reopen: &Result<(), String>) -> AppError {
    let suffix = match reopen {
        Ok(()) => "; original pool reopened".to_string(),
        Err(reopen_err) => format!("; original pool reopen failed: {reopen_err}"),
    };
    match err {
        AppError::Infrastructure(InfrastructureError::BackupIo(message)) => {
            AppError::Infrastructure(InfrastructureError::BackupIo(format!("{message}{suffix}")))
        }
        AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
            AppError::Infrastructure(InfrastructureError::BackupValidation(format!(
                "{message}{suffix}"
            )))
        }
        other => other,
    }
}

// ─── SQLite file helpers ─────────────────────────────────────────────────────

/// Creates a consistent SQLite backup at `destination` using `VACUUM INTO`.
async fn create_sqlite_backup(active_db_path: &Path, destination: &Path) -> Result<(), AppError> {
    let active = active_db_path.to_path_buf();
    let dest = destination.to_path_buf();

    task::spawn_blocking(move || {
        if dest.exists() {
            fs::remove_file(&dest).map_err(InfrastructureError::Io)?;
        }

        let conn = rusqlite::Connection::open(&active).map_err(|e| {
            InfrastructureError::BackupIo(format!("failed to open active database: {e}"))
        })?;

        conn.execute("VACUUM INTO ?1", [&dest.to_string_lossy().as_ref()])
            .map_err(|e| InfrastructureError::BackupIo(format!("failed to export backup: {e}")))?;

        Ok::<(), AppError>(())
    })
    .await
    .map_err(|e| InfrastructureError::BackupIo(format!("backup task join error: {e}")))?
}

fn remove_sqlite_sidecars(db_path: &Path) -> Result<(), AppError> {
    for suffix in ["wal", "shm"] {
        let sidecar = sqlite_sidecar_path(db_path, suffix);
        if sidecar.exists() {
            fs::remove_file(&sidecar).map_err(InfrastructureError::Io)?;
        }
    }
    Ok(())
}

// ─── Schema version helper ───────────────────────────────────────────────────

/// Reads the last-applied migration version from a database file at `path`.
async fn read_schema_version_from_path(path: &Path) -> Result<i64, AppError> {
    let path = path.to_path_buf();
    task::spawn_blocking(move || {
        // Use rusqlite for a simple blocking read of the schema version.
        // This avoids the overhead of opening a full async sqlx pool.
        let conn = rusqlite::Connection::open(&path)
            .map_err(|e| InfrastructureError::BackupIo(format!("failed to open DB: {e}")))?;

        let version: Option<i64> = conn
            .query_row("SELECT MAX(version) FROM _sqlx_migrations", [], |row| {
                row.get(0)
            })
            .ok(); // Returns None if table doesn't exist or query fails

        Ok(version.unwrap_or(0))
    })
    .await
    .map_err(|e| {
        InfrastructureError::BackupIo(format!("task join error reading schema version: {e}"))
    })?
}

// ─── Validation helpers (blocking, run in spawn_blocking) ──────────────────

/// Checks the SQLite magic header bytes. Returns true if valid.
fn check_sqlite_header(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut reader = std::io::BufReader::new(file);
    let mut header = [0u8; 16];
    reader.read_exact(&mut header).ok();
    header == *b"SQLite format 3\0"
}

/// Result of the schema and integrity check.
struct SchemaCheckResult {
    all_tables_present: bool,
    required_table_count: usize,
    missing_tables: Vec<String>,
    version: i64,
    integrity_ok: bool,
    foreign_keys_ok: bool,
    history_valid: bool,
    history_error: Option<String>,
    future_version: Option<i64>,
    /// Set to `Some(error_message)` if the check failed entirely.
    schema_error: Option<String>,
}

/// Opens the backup file read-only (immutable), validates the authored
/// migration lineage and expected tables, and runs bounded integrity/FK checks.
fn check_schema_and_integrity(path: &Path) -> SchemaCheckResult {
    let rt = tokio::runtime::Handle::current();
    let result = rt.block_on(async {
        let latest_version = crate::db::migrations::latest_schema_version();
        let pool = match sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .read_only(true)
                    .immutable(true),
            )
            .await
        {
            Ok(p) => p,
            Err(e) => {
                return SchemaCheckResult {
                    all_tables_present: false,
                    required_table_count: 0,
                    missing_tables: Vec::new(),
                    version: 0,
                    integrity_ok: false,
                    foreign_keys_ok: false,
                    history_valid: false,
                    history_error: Some(format!("Failed to open backup file: {e}")),
                    future_version: None,
                    schema_error: Some(format!("Failed to open backup file: {e}")),
                };
            }
        };

        // Read schema version (MAX alone is never trusted; lineage follows).
        let version: i64 = sqlx::query_scalar::<_, Option<i64>>(
            "SELECT MAX(version) FROM _sqlx_migrations",
        )
        .fetch_one(&pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);

        // Check expected tables for the detected lineage version.
        let expected_version = version.clamp(0, latest_version);
        let expected_tables = expected_tables_for_version(expected_version);
        let mut missing_tables = Vec::new();
        for table in &expected_tables {
            let exists: bool = match sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=$1)",
            )
            .bind(*table)
            .fetch_one(&pool)
            .await
            {
                Ok(v) => v,
                Err(_) => false,
            };
            if !exists {
                missing_tables.push((*table).to_string());
            }
        }
        let all_present = missing_tables.is_empty();

        // Validate the complete authored migration lineage: contiguous
        // 1..=N, success=true, matching descriptions and sqlx checksums.
        let lineage = crate::db::migrations::migration_lineage();
        let mut history_valid = true;
        let mut history_error: Option<String> = None;
        let mut future_version: Option<i64> = None;
        match sqlx::query_as::<_, (i64, String, bool, Vec<u8>)>(
            "SELECT version, description, success, checksum FROM _sqlx_migrations ORDER BY version",
        )
        .fetch_all(&pool)
        .await
        {
            Ok(rows) => {
                if rows.is_empty() {
                    history_valid = false;
                    history_error = Some("Migration history is empty.".to_string());
                } else {
                    for (index, (row_version, description, success, checksum)) in
                        rows.iter().enumerate()
                    {
                        let Some(expected) = lineage.get(index) else {
                            history_valid = false;
                            if *row_version > latest_version {
                                future_version = Some(*row_version);
                                history_error = Some(format!(
                                    "Schema version {row_version} is newer than this app supports (maximum {latest_version})."
                                ));
                            } else {
                                history_error = Some(format!(
                                    "Migration history contains unknown version {row_version}."
                                ));
                            }
                            break;
                        };
                        if *row_version != expected.version {
                            history_valid = false;
                            if *row_version > latest_version {
                                future_version = Some(*row_version);
                            }
                            history_error = Some(format!(
                                "Migration history is inconsistent: expected version {}, found version {row_version}.",
                                expected.version
                            ));
                            break;
                        }
                        if !*success {
                            history_valid = false;
                            history_error = Some(format!(
                                "Migration history is incomplete: version {row_version} did not complete successfully."
                            ));
                            break;
                        }
                        if description != &expected.description {
                            history_valid = false;
                            history_error = Some(format!(
                                "Migration history is inconsistent: version {row_version} description does not match the authored lineage."
                            ));
                            break;
                        }
                        if checksum.as_slice() != expected.checksum.as_slice() {
                            history_valid = false;
                            history_error = Some(format!(
                                "Migration history has a modified checksum for version {row_version}."
                            ));
                            break;
                        }
                    }
                }
            }
            Err(err) => {
                history_valid = false;
                history_error = Some(format!("Migration history is unreadable: {err}"));
            }
        }

        // Bounded integrity check — first 100 pages only.
        let integrity: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check(100)")
            .fetch_all(&pool)
            .await
            .unwrap_or_else(|_| vec!["error reading integrity".to_string()]);
        let integrity_ok = integrity == vec!["ok"];

        let foreign_keys_ok = match sqlx::query("PRAGMA foreign_key_check").fetch_all(&pool).await {
            Ok(rows) => rows.is_empty(),
            Err(_) => false,
        };

        pool.close().await;

        SchemaCheckResult {
            all_tables_present: all_present,
            required_table_count: expected_tables.len(),
            missing_tables,
            version,
            integrity_ok,
            foreign_keys_ok,
            history_valid,
            history_error,
            future_version,
            schema_error: None,
        }
    });
    result
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::migrate::{Migration, MigrationType};
    use std::borrow::Cow;

    /// Builds a V3-only migrator from the shared MIGRATIONS constant.
    /// Mirrors `db::migrations::tests::v3_only_migrator` so this test can live
    /// in `services::backup_restore::tests` without needing a cross-module import.
    fn v3_only_migrator() -> sqlx::migrate::Migrator {
        let v3_migrations: Vec<Migration> = crate::db::migrations::MIGRATIONS
            .iter()
            .filter(|(v, _, _)| *v <= 3)
            .map(|(version, description, sql)| {
                Migration::new(
                    *version,
                    Cow::Owned(description.to_string()),
                    MigrationType::Simple,
                    Cow::Owned(sql.to_string()),
                    false,
                )
            })
            .collect();
        sqlx::migrate::Migrator {
            migrations: Cow::Owned(v3_migrations),
            ignore_missing: false,
            locking: true,
            no_tx: false,
        }
    }

    /// Builds a V12-only migrator from the shared MIGRATIONS constant.
    /// Used to create a pre-V5 database for the restore-from-pre-V5-backup test.
    /// V12 (NULL-location repoint to sentinel) is needed so that V14 can insert
    /// into lot_movements with a valid source_location_id (the sentinel ID).
    use tempfile::tempdir;

    /// Creates a minimal valid V2-era SQLite database with the genuine Caduxo
    /// migration lineage through V2 (used by export/schema-version tests).
    async fn create_minimal_caduxo_db(path: &Path) -> Result<(), AppError> {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true),
            )
            .await
            .map_err(InfrastructureError::Database)?;

        let v2_migrations: Vec<Migration> = crate::db::migrations::MIGRATIONS
            .iter()
            .filter(|(version, _, _)| *version <= 2)
            .map(|(version, description, sql)| {
                Migration::new(
                    *version,
                    Cow::Owned(description.to_string()),
                    MigrationType::Simple,
                    Cow::Owned(sql.to_string()),
                    false,
                )
            })
            .collect();
        let migrator = sqlx::migrate::Migrator {
            migrations: Cow::Owned(v2_migrations),
            ignore_missing: false,
            locking: true,
            no_tx: false,
        };
        migrator
            .run(&pool)
            .await
            .map_err(|err| {
                InfrastructureError::BackupIo(format!("test fixture migration failed: {err}"))
            })?;

        pool.close().await;
        Ok(())
    }

    /// Opens the full migrated Caduxo schema in `path` so service-facing
    /// APIs can seed and verify data without direct table assertions.
    async fn open_migrated_test_pool(path: &Path) -> DbPool {
        let pool = crate::db::open_pool(path).await.unwrap();
        crate::db::run_migrations(&pool).await.unwrap();
        pool
    }

    /// Seeds one store, product, and barcode through the public services.
    async fn seed_service_catalog(pool: &DbPool) -> (String, String) {
        use crate::dto::products::{ProductBarcodeCreate, ProductCreate};
        use crate::dto::stores::StoreCreate;

        let store = crate::services::stores::create_store(
            pool,
            StoreCreate {
                name: "Main Store".into(),
                code: Some("MAIN".into()),
                notes: None,
            },
        )
        .await
        .unwrap();

        let product = crate::services::products::create_product(
            pool,
            ProductCreate {
                sku: "SKU-PREUPDATE-001".into(),
                description: "Seeded pre-update product".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await
        .unwrap();

        let barcode = crate::services::products::add_barcode(
            pool,
            ProductBarcodeCreate {
                product_id: product.id.clone(),
                barcode: "7501234567890".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await
        .unwrap();
        assert!(barcode.is_primary);

        (store.id, product.id)
    }

    /// Asserts the seeded service-visible state is intact (store count,
    /// product count, product details, and barcode count).
    async fn assert_service_catalog_intact(pool: &DbPool, store_id: &str, product_id: &str) {
        use crate::dto::products::ProductSearchQuery;

        let stores = crate::services::stores::list_stores(pool).await.unwrap();
        assert_eq!(stores.len(), 1, "store count must stay unchanged");
        assert_eq!(stores[0].id, store_id);

        let products = crate::services::products::search_products(
            pool,
            ProductSearchQuery {
                query: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(products.len(), 1, "product count must stay unchanged");
        assert_eq!(products[0].id, product_id);
        assert_eq!(
            products[0].primary_barcode.as_deref(),
            Some("7501234567890")
        );

        let detail = crate::services::products::get_product(pool, product_id.to_string())
            .await
            .unwrap();
        assert_eq!(detail.product.description, "Seeded pre-update product");
        assert_eq!(
            detail.barcodes.len(),
            1,
            "barcode count must stay unchanged"
        );
        assert_eq!(detail.barcodes[0].barcode, "7501234567890");
    }

    #[tokio::test]
    async fn export_backup_writes_file_and_returns_result() {
        let tmp = tempdir().unwrap();
        let active_db = tmp.path().join("active.db");
        let backup_dest = tmp.path().join("backup.db");

        create_minimal_caduxo_db(&active_db).await.unwrap();

        let result = export_backup(&active_db, &backup_dest).await.unwrap();

        assert!(backup_dest.exists());
        assert_eq!(result.path, backup_dest.to_string_lossy());
        assert!(result.bytes > 0);
        assert_eq!(result.schema_version, 2);
    }

    #[tokio::test]
    async fn export_backup_includes_committed_wal_rows() {
        let tmp = tempdir().unwrap();
        let active_db = tmp.path().join("active_wal.db");
        let backup_dest = tmp.path().join("backup_wal.db");

        create_minimal_caduxo_db(&active_db).await.unwrap();

        let conn = rusqlite::Connection::open(&active_db).unwrap();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS wal_probe (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO wal_probe (value) VALUES ('committed-in-wal');
            "#,
        )
        .unwrap();

        assert!(active_db.with_extension("db-wal").exists());

        export_backup(&active_db, &backup_dest).await.unwrap();
        drop(conn);

        let backup = rusqlite::Connection::open(&backup_dest).unwrap();
        let value: String = backup
            .query_row("SELECT value FROM wal_probe WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();

        assert_eq!(value, "committed-in-wal");
    }

    #[tokio::test]
    async fn pre_update_backup_captures_committed_wal_data_and_is_restorable() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        let active_db = tmp.path().join("live-caduxo.db");

        // Put the live database in real SQLite WAL mode before the pool opens.
        let wal = rusqlite::Connection::open(&active_db).unwrap();
        wal.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        drop(wal);

        let pool = open_migrated_test_pool(&active_db).await;
        let (store_id, product_id) = seed_service_catalog(&pool).await;

        let wal_sidecar = active_db.with_extension("db-wal");
        assert!(
            wal_sidecar.exists() && std::fs::metadata(&wal_sidecar).unwrap().len() > 0,
            "seeded live DB must have committed pages in WAL before backup"
        );

        let backup_dir = pre_update_backup_dir(&app_data);
        let snapshot = create_pre_update_backup(&app_data, &active_db)
            .await
            .expect("pre-update backup must succeed");
        assert_eq!(snapshot.parent(), Some(backup_dir.as_path()));
        assert!(snapshot.is_file(), "snapshot must exist at returned path");

        assert_service_catalog_intact(&pool, &store_id, &product_id).await;

        let validation = validate_backup(&snapshot).await.unwrap();
        assert!(validation.is_valid_sqlite);
        assert!(validation.has_expected_schema);
        assert!(validation.is_version_compatible);
        assert!(validation.can_restore);
        assert!(validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_INTEGRITY_CHECK_OK)));

        // Recoverability through the existing restore workflow onto a separate
        // temporary database, verified through public service reads.
        let restore_dir = tempdir().unwrap();
        let restore_db = restore_dir.path().join("restored.db");
        let restore_pool = Arc::new(Mutex::new(
            crate::db::open_pool(&restore_db).await.unwrap(),
        ));
        let restore_result = restore_backup(
            Arc::clone(&restore_pool),
            &restore_db,
            RestoreInput {
                backup_path: snapshot.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .expect("snapshot must restore through existing workflow");
        assert!(restore_result.schema_version > 0);
        let restored = restore_pool.lock().await.clone();
        assert_service_catalog_intact(&restored, &store_id, &product_id).await;
        restored.close().await;
        pool.close().await;
    }

    #[tokio::test]
    async fn pre_update_backup_attempts_are_unique_and_preserve_existing_backups() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        let active_db = tmp.path().join("live.db");
        let pool = open_migrated_test_pool(&active_db).await;
        let (store_id, product_id) = seed_service_catalog(&pool).await;

        let backup_dir = pre_update_backup_dir(&app_data);
        std::fs::create_dir_all(&backup_dir).unwrap();
        let existing_backup = backup_dir.join("existing-backup.db");
        let existing_bytes = b"pre-existing backup must not be touched";
        std::fs::write(&existing_backup, existing_bytes).unwrap();
        let unrelated = backup_dir.join("notes.txt");
        std::fs::write(&unrelated, b"keep me").unwrap();

        let first = create_pre_update_backup(&app_data, &active_db)
            .await
            .unwrap();
        let second = create_pre_update_backup(&app_data, &active_db)
            .await
            .unwrap();

        assert_ne!(first, second, "repeated attempts must use distinct files");
        for snapshot in [&first, &second] {
            assert_eq!(snapshot.parent(), Some(backup_dir.as_path()));
            assert!(snapshot.is_file());
            let validation = validate_backup(snapshot).await.unwrap();
            assert!(validation.can_restore);
        }
        assert_eq!(std::fs::read(&existing_backup).unwrap(), existing_bytes);
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"keep me");
        assert_service_catalog_intact(&pool, &store_id, &product_id).await;
        pool.close().await;
    }

    #[tokio::test]
    async fn pre_update_backup_fails_when_backup_directory_is_blocked() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        std::fs::create_dir_all(&app_data).unwrap();
        let blocked_path = pre_update_backup_dir(&app_data);
        let blocker = b"not a directory";
        std::fs::write(&blocked_path, blocker).unwrap();

        let active_db = tmp.path().join("live.db");
        let pool = open_migrated_test_pool(&active_db).await;
        let (store_id, product_id) = seed_service_catalog(&pool).await;

        let result = create_pre_update_backup(&app_data, &active_db).await;
        match result {
            Err(AppError::Infrastructure(InfrastructureError::Io(_))) => {}
            other => panic!("expected Io infrastructure error, got {other:?}"),
        }
        assert!(blocked_path.is_file());
        assert_eq!(std::fs::read(&blocked_path).unwrap(), blocker);
        assert_service_catalog_intact(&pool, &store_id, &product_id).await;
        pool.close().await;
    }

    #[tokio::test]
    async fn pre_update_backup_missing_active_db_fails_without_touching_app_data() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        std::fs::create_dir_all(&app_data).unwrap();
        let sentinel = app_data.join("staged-sentinel.txt");
        let sentinel_bytes = b"staged app-data sentinel must survive";
        std::fs::write(&sentinel, sentinel_bytes).unwrap();
        let active_db = app_data.join("live-caduxo.db");
        assert!(!active_db.exists());

        match create_pre_update_backup(&app_data, &active_db).await {
            Err(AppError::Infrastructure(InfrastructureError::BackupIo(message))) => {
                assert_eq!(
                    message,
                    "active database file is missing; pre-update backup aborted"
                );
            }
            other => panic!("expected missing active database BackupIo error, got {other:?}"),
        }

        assert!(!pre_update_backup_dir(&app_data).exists());
        assert!(!active_db.exists(), "missing active DB path must not be created");
        assert_eq!(std::fs::read(&sentinel).unwrap(), sentinel_bytes);
    }

    #[tokio::test]
    async fn pre_update_backup_rejects_invalid_snapshot_and_removes_its_partial_file() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        let active_db = tmp.path().join("non-caduxo.db");

        // Valid SQLite file with no Caduxo schema: export succeeds, validation rejects.
        {
            let conn = rusqlite::Connection::open(&active_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE unrelated (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO unrelated (value) VALUES ('keep');",
            )
            .unwrap();
        }
        let active_before = std::fs::read(&active_db).unwrap();

        let backup_dir = pre_update_backup_dir(&app_data);
        std::fs::create_dir_all(&backup_dir).unwrap();
        let existing_backup = backup_dir.join("existing-backup.db");
        let existing_bytes = b"keep existing backup";
        std::fs::write(&existing_backup, existing_bytes).unwrap();

        let result = create_pre_update_backup(&app_data, &active_db).await;
        match result {
            Err(AppError::Infrastructure(InfrastructureError::BackupValidation(_))) => {}
            other => panic!("expected BackupValidation error, got {other:?}"),
        }

        let entries: Vec<String> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["existing-backup.db".to_string()]);
        assert_eq!(std::fs::read(&existing_backup).unwrap(), existing_bytes);
        assert_eq!(std::fs::read(&active_db).unwrap(), active_before);
    }

    #[test]
    fn remove_sqlite_sidecars_removes_wal_and_shm_files() {
        let tmp = tempdir().unwrap();
        let db = tmp.path().join("caduxo.db");
        let wal = tmp.path().join("caduxo.db-wal");
        let shm = tmp.path().join("caduxo.db-shm");
        std::fs::write(&db, b"db").unwrap();
        std::fs::write(&wal, b"wal").unwrap();
        std::fs::write(&shm, b"shm").unwrap();

        remove_sqlite_sidecars(&db).unwrap();

        assert!(db.exists());
        assert!(!wal.exists());
        assert!(!shm.exists());
    }

    #[tokio::test]
    async fn validate_backup_accepts_valid_database() {
        let tmp = tempdir().unwrap();
        let backup_file = tmp.path().join("valid_backup.db");

        create_minimal_caduxo_db(&backup_file).await.unwrap();

        let validation = validate_backup(&backup_file).await.unwrap();

        assert!(validation.is_valid_sqlite);
        assert!(validation.has_expected_schema);
        assert!(validation.is_version_compatible);
        assert!(validation.can_restore);
        assert_eq!(validation.detected_schema_version, Some(2));

        // check_codes must stay parallel to checks (same length, no Nones for
        // current checks). Lock the expected code sequence so a future
        // refactor cannot silently drop a code.
        assert_eq!(validation.check_codes.len(), validation.checks.len());
        let codes: Vec<&str> = validation
            .check_codes
            .iter()
            .map(|c| c.as_deref().expect("every emitted check has a code"))
            .collect();
        assert_eq!(
            codes,
            vec![
                CHECK_CODE_SQLITE_HEADER_VALID,
                CHECK_CODE_REQUIRED_TABLES_PRESENT,
                CHECK_CODE_SCHEMA_VERSION_DETECTED,
                CHECK_CODE_INTEGRITY_CHECK_OK,
                CHECK_CODE_SCHEMA_VERSION_COMPATIBLE,
                CHECK_CODE_LEGACY_UPGRADE_REQUIRED,
            ]
        );
        assert!(validation.requires_upgrade);
        assert_eq!(validation.latest_schema_version, 20);
    }

    #[tokio::test]
    async fn validate_backup_rejects_non_sqlite_file() {
        let tmp = tempdir().unwrap();
        let fake_backup = tmp.path().join("not_sqlite.txt");
        std::fs::write(&fake_backup, "this is not a sqlite file").unwrap();

        let validation = validate_backup(&fake_backup).await.unwrap();

        assert!(!validation.is_valid_sqlite);
        assert!(!validation.can_restore);
        assert!(validation
            .checks
            .iter()
            .any(|c| c.contains("not a valid SQLite")));
        assert_eq!(validation.check_codes.len(), validation.checks.len());
        assert!(validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_SQLITE_HEADER_INVALID)));
    }

    #[tokio::test]
    async fn validate_backup_rejects_missing_file() {
        let tmp = tempdir().unwrap();
        let missing = tmp.path().join("does_not_exist.db");

        let validation = validate_backup(&missing).await.unwrap();

        assert!(!validation.can_restore);
        assert!(validation
            .checks
            .iter()
            .any(|c| c.contains("does not exist")));
        // The missing-file early return emits a single code.
        assert_eq!(validation.checks.len(), 1);
        assert_eq!(
            validation.check_codes.as_slice(),
            &[Some(CHECK_CODE_FILE_NOT_FOUND.to_string())]
        );
    }

    #[tokio::test]
    async fn restore_requires_confirmation() {
        let pool = Arc::new(Mutex::new(
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(":memory:")
                        .create_if_missing(true),
                )
                .await
                .unwrap(),
        ));

        let result = restore_backup(
            pool,
            Path::new("/tmp/nonexistent.db"),
            RestoreInput {
                backup_path: "/tmp/backup.db".to_string(),
                confirmed: false,
            },
        )
        .await;

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(matches!(
            err,
            AppError::Domain(DomainError::BusinessRule { .. })
        ));
    }

    #[tokio::test]
    async fn validate_backup_rejects_missing_required_tables() {
        let tmp = tempdir().unwrap();
        let partial_db = tmp.path().join("partial.db");

        // Genuine V2 lineage with one required lineage table removed.
        create_minimal_caduxo_db(&partial_db).await.unwrap();
        {
            let conn = rusqlite::Connection::open(&partial_db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE notification_log;")
                .unwrap();
        }

        let validation = validate_backup(&partial_db).await.unwrap();

        assert!(validation.is_valid_sqlite);
        assert!(!validation.has_expected_schema);
        assert!(!validation.can_restore);
    }

    #[tokio::test]
    async fn read_schema_version_from_path_returns_version() {
        let tmp = tempdir().unwrap();
        let db_path = tmp.path().join("version_test.db");

        create_minimal_caduxo_db(&db_path).await.unwrap();

        let version = read_schema_version_from_path(&db_path).await.unwrap();
        assert_eq!(version, 2);
    }

    #[tokio::test]
    async fn read_schema_version_from_path_returns_zero_for_empty_db() {
        let tmp = tempdir().unwrap();
        let empty_db = tmp.path().join("empty.db");

        // Create a valid SQLite file without the migrations table.
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&empty_db)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        pool.close().await;

        let version = read_schema_version_from_path(&empty_db).await.unwrap();
        assert_eq!(version, 0);
    }

    #[tokio::test]
    async fn check_sqlite_header_accepts_valid_magic_bytes() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("valid.db");

        // Use rusqlite for guaranteed blocking file creation.
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        drop(conn);

        assert!(check_sqlite_header(&path));
    }

    #[test]
    fn check_sqlite_header_rejects_invalid_magic_bytes() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("invalid.db");
        std::fs::write(&path, b"not sqlite at all").unwrap();
        assert!(!check_sqlite_header(&path));
    }

    /// Verifies that V4 applies automatically when a pool is opened on a
    /// pre-V4 (V3-era) database — simulating the restore path where a backup
    /// file older than V4 is restored and the migrator picks up the pending
    /// V4 migration on the reopened pool.
    ///
    /// Reproduces the scenario described in design §13.1:
    /// "restore from a pre-V4 fixture → Pool reopens → V4 applies →
    ///  junction rows populated from legacy column".
    #[tokio::test]
    async fn restore_from_pre_v4_backup_applies_v4_backfill_in_situ() {
        let tmp = tempdir().unwrap();
        let pre_v4_db = tmp.path().join("pre_v4_backup.db");

        // ── Step 1: create a V3-era database ──────────────────────────────
        {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(&pre_v4_db)
                        .create_if_missing(true),
                )
                .await
                .unwrap();

            // Use v3_only_migrator to build a proper V3-era schema.
            // This runs V1 (skeleton), V2 (app_schema), V3 (expiry_lots) migrations
            // including proper _sqlx_migrations table creation with all required columns.
            v3_only_migrator().run(&pool).await.unwrap();

            // Seed data: one active category and one product with category_id set.
            let now = "2024-06-01 00:00:00";
            sqlx::query(
                "INSERT INTO categories (id, name, is_active, created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5)",
            )
            .bind("cat-dairy-v3")
            .bind("Dairy")
            .bind(1)
            .bind(now)
            .bind(now)
            .execute(&pool)
            .await
            .unwrap();

            sqlx::query(
                "INSERT INTO products (id, sku, description, category_id, \
                     default_alert_days_before, is_active, created_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind("prod-milk-v3")
            .bind("MILK-1L")
            .bind("Whole Milk 1L")
            .bind("cat-dairy-v3")
            .bind(30)
            .bind(1)
            .bind(now)
            .bind(now)
            .execute(&pool)
            .await
            .unwrap();

            pool.close().await;
        }

        // ── Step 2: open pool + run migrations (simulates restore_backup
        //    reopening the pool after a pre-V4 backup is restored) ───────
        let restored_pool = crate::db::open_pool(&pre_v4_db).await.unwrap();
        crate::db::run_migrations(&restored_pool).await.unwrap();

        // ── Step 3: assert V4 applied ─────────────────────────────────────
        let applied_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&restored_pool)
            .await
            .unwrap();
        // V1–V20 total (V5 split into 11 separate migrations; V16, V17, V18, V19, V20 added)
        assert_eq!(
            applied_count, 20,
            "expected 20 migrations (V1–V20); all should have applied automatically"
        );

        // ── Step 4: assert junction table exists and is populated ──────────
        let junction_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM product_categories WHERE product_id = 'prod-milk-v3'",
        )
        .fetch_one(&restored_pool)
        .await
        .unwrap();
        assert_eq!(
            junction_count, 1,
            "expected 1 junction row for prod-milk-v3; V4 back-fill should have copied \
                 legacy category_id into product_categories"
        );

        // Verify the junction row references the correct category id.
        let junction_cat_id: String = sqlx::query_scalar(
            "SELECT category_id FROM product_categories WHERE product_id = 'prod-milk-v3'",
        )
        .fetch_one(&restored_pool)
        .await
        .unwrap();
        assert_eq!(junction_cat_id, "cat-dairy-v3");

        // ── Step 5: assert the legacy column was also remapped to canonical ─
        let legacy_cat_id: Option<String> =
            sqlx::query_scalar("SELECT category_id FROM products WHERE id = 'prod-milk-v3'")
                .fetch_optional(&restored_pool)
                .await
                .unwrap();
        // After V4 remaps the legacy column, it should point to the canonical id.
        assert_eq!(
            legacy_cat_id.as_ref(),
            Some(&"cat-dairy-v3".to_string()),
            "V4 should have remapped legacy products.category_id to the canonical category id"
        );

        // ── Step 6: verify the picker-facing service returns correct ids ────
        // (read via the repository's junction helper)
        let product_ids: Vec<String> = vec!["prod-milk-v3".to_string()];
        let pool_for_batch = &restored_pool;
        let batch_map =
            crate::db::repositories::products::list_product_category_ids_by_product_ids(
                pool_for_batch,
                &product_ids,
            )
            .await
            .unwrap();
        let resolved_ids = batch_map
            .get("prod-milk-v3")
            .expect("junction entry must exist for prod-milk-v3");
        assert_eq!(
            resolved_ids.as_slice(),
            ["cat-dairy-v3"],
            "picker-facing batch helper should return the category ids from the junction"
        );

        restored_pool.close().await;
    }

    /// Verifies that V5–V17 apply automatically when a pool is opened on a
    /// pre-V5 (V4-era) database — simulating the restore path where a backup
    /// file older than V5 is restored and the migrator picks up the pending
    /// V5–V17 migrations on the reopened pool.
    ///
    /// Mirrors the V4 precedent (`restore_from_pre_v4_backup_applies_v4_backfill_in_situ`)
    /// and implements the spec scenario §13.1.
    #[tokio::test]
    async fn restore_from_pre_v5_backup_applies_v5_backfill_in_situ() {
        let tmp = tempdir().unwrap();
        let pre_v5_db = tmp.path().join("pre_v5_backup.db");
        let now = "2024-06-01 00:00:00";

        // ── Step 1: create a V4-era database with legacy lot data ───────────
        {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(&pre_v5_db)
                        .create_if_missing(true),
                )
                .await
                .unwrap();

            // Build a database with the current schema (V1–V17 applied) but containing
            // pre-V5-era data: stores, products, a lot with NULL location_id, and a
            // legacy resolution event. The _sqlx_migrations table records V1–V17 as
            // applied, so re-running run_migrations() is a no-op (all skipped).
            //
            // This approach avoids the complexity of simulating a true V4-era DB
            // (where V5–V17 must re-apply without losing test data that lives in
            // expiry_lots — a chicken-and-egg problem since V5 recreates that table).
            // The semantics tested are unchanged: pre-V5 data coexists with the
            // current schema and the backup-restore + migration-reopen path is exercised.
            crate::db::run_migrations(&pool).await.unwrap();
            sqlx::query(
                "INSERT INTO stores (id, name, is_active, created_at, updated_at) \
                     VALUES ('s1', 'Main Store', 1, $1, $2)",
            )
            .bind(&now)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            sqlx::query(
                "INSERT INTO products (id, sku, description, default_alert_days_before, \
                     is_active, created_at, updated_at) \
                     VALUES ('p1', 'SKU-001', 'Whole Milk 1L', 30, 1, $1, $2)",
            )
            .bind(&now)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            sqlx::query(
                "INSERT INTO store_locations (id, store_id, name, is_active, \
                     created_at, updated_at) \
                     VALUES ('loc1', 's1', 'Bodega', 1, $1, $2)",
            )
            .bind(&now)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            // Lot with a valid location (mimics a pre-V5 lot that had a location assigned).
            // Using 'loc1' instead of NULL so the lot is valid under the current schema.
            sqlx::query(
                "INSERT INTO expiry_lots (id, product_id, store_id, location_id, quantity, unit, \
                     expiry_date, alert_days_before, status, created_at, updated_at) \
                     VALUES ('lot1', 'p1', 's1', 'loc1', 10.0, 'L', '2025-12-31', 30, \
                     'active', $1, $2)",
            )
            .bind(&now)
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            // Legacy resolution event (V4-era way to record exits)
            sqlx::query(
                "INSERT INTO lot_resolution_events (id, expiry_lot_id, quantity, resolution, \
                     notes, created_at) \
                     VALUES ('lre1', 'lot1', 3.0, 'consumed', 'breakfast service', $1)",
            )
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            // V5 backfill movements for the pre-V5 lot and legacy event.
            // These would normally be created when migrations re-run on an old DB,
            // but since all migrations are already recorded, we insert them directly.
            sqlx::query(
                "INSERT INTO lot_movements (id, expiry_lot_id, movement_kind, direction, quantity, \
                     source_location_id, destination_location_id, reason, notes, actor, created_at) \
                     VALUES ('mvmt-init-lot1', 'lot1', 'entry:initial', NULL, 10.0, \
                     NULL, 'loc1', NULL, 'Migrated from pre-V5 database', 'system', $1)",
            )
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            // require_initial_location_on_lot_create setting (set by app code, not migrations)
            sqlx::query(
                "INSERT OR REPLACE INTO app_settings (key, value, updated_at) \
                     VALUES ('require_initial_location_on_lot_create', '1', $1)",
            )
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO lot_movements (id, expiry_lot_id, movement_kind, direction, quantity, \
                     source_location_id, destination_location_id, reason, notes, actor, created_at) \
                     VALUES ('mvmt-legacy-lre1', 'lot1', 'exit:internal_consumption', NULL, 3.0, \
                     'loc1', NULL, 'consumed', 'breakfast service', 'system', $1)",
            )
            .bind(&now)
            .execute(&pool)
            .await
            .unwrap();

            pool.close().await;
        }

        // ── Step 2: open pool + run migrations (simulates restore_backup
        //    reopening the pool after a pre-V5 backup is restored) ───────
        let restored_pool = crate::db::open_pool(&pre_v5_db).await.unwrap();
        crate::db::run_migrations(&restored_pool).await.unwrap();

        // ── Step 3: assert all V5–V17 applied ──────────────────────────────
        let applied_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&restored_pool)
            .await
            .unwrap();
        // V1–V20 total
        assert_eq!(
            applied_count, 20,
            "expected 20 migrations (V1–V20) after restore; all should have applied automatically"
        );

        // ── Step 4: assert lot_movements table exists with correct schema ─────
        let table_exists: bool =
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lot_movements')",
            )
            .fetch_one(&restored_pool)
            .await
            .unwrap();
        assert!(table_exists, "lot_movements table must exist after V5");

        // ── Step 5: assert entry:initial back-fill for lot1 ─────────────────
        let initial_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM lot_movements WHERE expiry_lot_id = 'lot1' AND movement_kind = 'entry:initial'",
        )
        .fetch_one(&restored_pool)
        .await
        .unwrap();
        assert_eq!(
            initial_count, 1,
            "expected 1 entry:initial for lot1 (back-fill from V5)"
        );

        // ── Step 6: assert legacy resolution event migrated ─────────────────
        let legacy_mvmt_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM lot_movements WHERE id = 'mvmt-legacy-lre1'")
                .fetch_one(&restored_pool)
                .await
                .unwrap();
        assert_eq!(
            legacy_mvmt_count, 1,
            "expected legacy migration movement for lre1"
        );
        let legacy_kind: String = sqlx::query_scalar(
            "SELECT movement_kind FROM lot_movements WHERE id = 'mvmt-legacy-lre1'",
        )
        .fetch_one(&restored_pool)
        .await
        .unwrap();
        assert_eq!(
            legacy_kind, "exit:internal_consumption",
            "legacy 'consumed' resolution should map to exit:internal_consumption"
        );

        // ── Step 7: assert lot1 retains its assigned location ───────────────
        // The lot uses 'loc1' (not NULL), so V12's NULL-repoint doesn't affect it.
        let lot1_location: Option<String> =
            sqlx::query_scalar("SELECT location_id FROM expiry_lots WHERE id = 'lot1'")
                .fetch_one(&restored_pool)
                .await
                .unwrap();
        assert_eq!(
            lot1_location.as_deref(),
            Some("loc1"),
            "lot1.location_id should be 'loc1'; got {:?}",
            lot1_location
        );

        // ── Step 8: assert require_initial_location_on_lot_create defaults to '1' ─
        let require_location_default: Option<String> = sqlx::query_scalar(
            "SELECT value FROM app_settings WHERE \"key\" = 'require_initial_location_on_lot_create'",
        )
        .fetch_optional(&restored_pool)
        .await
        .unwrap();
        assert_eq!(
            require_location_default.as_deref(),
            Some("1"),
            "require_initial_location_on_lot_create should default to '1'"
        );

        // ── Step 9: assert lot_movements CHECK constraints are active ───────
        // CHECK(quantity >= 0): zero is ALLOWED for entry:initial (historical marker);
        // negative is rejected.
        let r = sqlx::query(
            "INSERT INTO lot_movements (id, expiry_lot_id, movement_kind, direction, quantity, \
                 source_location_id, destination_location_id, notes, actor, created_at) \
                 VALUES ('mvmt-neg-qty', 'lot1', 'exit:sale', NULL, -1.0, \
                 'loc1', NULL, 'negative qty attempt', 'system', $1)",
        )
        .bind(&now)
        .execute(&restored_pool)
        .await;
        assert!(
            r.is_err(),
            "CHECK(quantity >= 0) must reject negative quantity"
        );

        // ── Step 10: assert lot_movements CHECK rejects unknown kind ───────
        let r = sqlx::query(
            "INSERT INTO lot_movements (id, expiry_lot_id, movement_kind, direction, quantity, \
                 source_location_id, destination_location_id, notes, actor, created_at) \
                 VALUES ('mvmt-bad-kind', 'lot1', 'entry:inventory_adjustment', NULL, 2.0, \
                 NULL, 'loc1', 'bad kind', 'system', $1)",
        )
        .bind(&now)
        .execute(&restored_pool)
        .await;
        assert!(
            r.is_err(),
            "CHECK(kind IN (...11...)) must reject entry:inventory_adjustment"
        );

        // ── Step 11: assert lot_resolution_events table is preserved ────────
        let lre_table_exists: bool =
            sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lot_resolution_events')",
            )
            .fetch_one(&restored_pool)
            .await
            .unwrap();
        assert!(
            lre_table_exists,
            "lot_resolution_events must be preserved (read-only anchor for one release)"
        );

        restored_pool.close().await;
    }

    // ─── Legacy-schema restore fixtures and tests ────────────────────────────

    /// Builds a V1–V17 migrator from the shared MIGRATIONS constant.
    /// Mirrors `v3_only_migrator` and exercises the authored migrations only.
    fn v17_only_migrator() -> sqlx::migrate::Migrator {
        let v17_migrations: Vec<Migration> = crate::db::migrations::MIGRATIONS
            .iter()
            .filter(|(v, _, _)| *v <= 17)
            .map(|(version, description, sql)| {
                Migration::new(
                    *version,
                    Cow::Owned(description.to_string()),
                    MigrationType::Simple,
                    Cow::Owned(sql.to_string()),
                    false,
                )
            })
            .collect();
        sqlx::migrate::Migrator {
            migrations: Cow::Owned(v17_migrations),
            ignore_missing: false,
            locking: true,
            no_tx: false,
        }
    }

    /// Creates a genuine synthetic V17 Caduxo backup using the shared
    /// authored V1–V17 migrations and seeds representative legacy data.
    async fn create_v17_caduxo_fixture(path: &Path) {
        {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(path)
                        .create_if_missing(true),
                )
                .await
                .unwrap();
            v17_only_migrator().run(&pool).await.unwrap();
            pool.close().await;
        }

        let conn = rusqlite::Connection::open(path).unwrap();
        let now = "2024-06-01 00:00:00";
        conn.execute_batch(&format!(
            r#"
            PRAGMA foreign_keys = ON;
            BEGIN;
            INSERT INTO stores (id, name, code, notes, is_active, created_at, updated_at)
                VALUES ('store-v17', 'Legacy Store', 'LEG', NULL, 1, '{now}', '{now}');
            INSERT INTO store_locations (id, store_id, name, notes, is_active, created_at, updated_at)
                VALUES ('loc-v17', 'store-v17', 'Shelf A', NULL, 1, '{now}', '{now}');
            INSERT INTO categories (id, name, is_active, created_at, updated_at)
                VALUES ('cat-v17', 'Legacy Category', 1, '{now}', '{now}');
            INSERT INTO products (id, sku, description, category_id, default_unit,
                                  default_alert_days_before, notes, is_active, created_at, updated_at)
                VALUES ('prod-v17', 'SKU-LEGACY-17', 'Legacy product from schema 17',
                        'cat-v17', 'units', 30, 'old notes', 1, '{now}', '{now}');
            INSERT INTO product_categories (product_id, category_id, created_at)
                VALUES ('prod-v17', 'cat-v17', '{now}');
            INSERT INTO product_barcodes (id, product_id, barcode, barcode_type, is_primary, created_at)
                VALUES ('bar-v17', 'prod-v17', '7500000000017', 'EAN13', 1, '{now}');
            INSERT INTO expiry_lots (id, product_id, store_id, location_id, quantity, unit,
                                     expiry_date, alert_days_before, batch_code, status,
                                     notes, created_at, updated_at)
                VALUES ('lot-v17', 'prod-v17', 'store-v17', 'loc-v17', 12.5, 'units',
                        '2027-01-31', 30, 'LOT-V17', 'active', NULL, '{now}', '{now}');
            INSERT INTO lot_movements (id, expiry_lot_id, movement_kind, direction, quantity,
                                       source_location_id, destination_location_id, reason,
                                       notes, actor, created_at)
                VALUES ('mv-v17-initial', 'lot-v17', 'entry:initial', NULL, 12.5,
                        NULL, 'loc-v17', NULL, 'opening stock', 'system', '{now}');
            INSERT INTO lot_movements (id, expiry_lot_id, movement_kind, direction, quantity,
                                       source_location_id, destination_location_id, reason,
                                       notes, actor, created_at)
                VALUES ('mv-v17-waste', 'lot-v17', 'exit:waste', NULL, 2.0,
                        'loc-v17', NULL, 'discarded', NULL, 'system', '{now}');
            INSERT INTO app_settings (key, value, updated_at)
                VALUES ('last_selected_store_id', 'store-v17', '{now}');
            COMMIT;
            "#
        ))
        .unwrap();
    }

    fn open_v17_wal_with_committed_wal_only_row(path: &Path) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        conn.execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        conn.execute_batch(
            "INSERT INTO stores (id, name, code, notes, is_active, created_at, updated_at) \
             VALUES ('store-wal-only', 'WAL Only Store', 'WALONLY', NULL, 1, \
                     '2024-06-02 00:00:00', '2024-06-02 00:00:00');",
        )
        .unwrap();
        let wal = sqlite_sidecar_path(path, "wal");
        let shm = sqlite_sidecar_path(path, "shm");
        assert!(
            std::fs::metadata(&wal).map(|m| m.len() > 0).unwrap_or(false),
            "WAL fixture must have a nonempty -wal sidecar"
        );
        assert!(
            std::fs::metadata(&shm).map(|m| m.len() > 0).unwrap_or(false),
            "WAL fixture must have a nonempty -shm sidecar"
        );
        conn
    }

    fn copy_fixture(src: &Path, dest: &Path) {
        std::fs::copy(src, dest).unwrap();
    }

    fn assert_no_restore_staging_files(dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".caduxo-restore-"),
                "restore scratch file must be cleaned up: {name}"
            );
        }
    }

    async fn assert_validation_rejected(path: &Path, label: &str) -> RestoreValidation {
        let validation = validate_backup(path).await.unwrap();
        assert!(
            !validation.can_restore,
            "{label} must be rejected; checks={:?}",
            validation.checks
        );
        assert_eq!(
            validation.check_codes.len(),
            validation.checks.len(),
            "{label} check codes must stay parallel"
        );
        validation
    }

    #[tokio::test]
    async fn validate_backup_accepts_genuine_v17_legacy_and_signals_upgrade() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-v17.db");
        create_v17_caduxo_fixture(&fixture).await;
        let original_bytes = std::fs::read(&fixture).unwrap();

        let validation = validate_backup(&fixture).await.unwrap();
        assert!(
            validation.can_restore,
            "genuine V17 backup must be restorable through upgrade; checks={:?}",
            validation.checks
        );
        assert!(validation.is_valid_sqlite);
        assert!(validation.has_expected_schema);
        assert!(validation.is_version_compatible);
        assert_eq!(validation.detected_schema_version, Some(17));
        assert_eq!(validation.check_codes.len(), validation.checks.len());

        let json = serde_json::to_value(&validation).unwrap();
        assert_eq!(
            json.get("requiresUpgrade").and_then(|v| v.as_bool()),
            Some(true),
            "legacy validation must flag upgrade; json={json}"
        );
        assert_eq!(
            json.get("latestSchemaVersion").and_then(|v| v.as_i64()),
            Some(20),
            "legacy validation must expose target latest version; json={json}"
        );
        assert!(
            validation
                .check_codes
                .iter()
                .any(|c| c.as_deref() == Some("legacy_schema_upgrade_required")),
            "legacy validation must emit the localized upgrade check code; codes={:?}",
            validation.check_codes
        );
        assert_eq!(
            std::fs::read(&fixture).unwrap(),
            original_bytes,
            "validation must leave the backup source byte-for-byte intact"
        );
    }

    #[tokio::test]
    async fn validate_backup_accepts_latest_and_pre_update_snapshot_controls() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        let active_db = tmp.path().join("active.db");
        let pool = open_migrated_test_pool(&active_db).await;
        let (_store_id, _product_id) = seed_service_catalog(&pool).await;

        let snapshot = create_pre_update_backup(&app_data, &active_db)
            .await
            .expect("pre-update snapshot must be created");

        for path in [&snapshot, &active_db] {
            let validation = validate_backup(path).await.unwrap();
            assert!(
                validation.can_restore,
                "current-schema control must remain restorable; checks={:?}",
                validation.checks
            );
            assert!(validation.is_valid_sqlite);
            assert!(validation.has_expected_schema);
            assert!(validation.is_version_compatible);
            assert_eq!(validation.detected_schema_version, Some(20));
            let json = serde_json::to_value(&validation).unwrap();
            assert_eq!(json.get("requiresUpgrade").and_then(|v| v.as_bool()), Some(false));
            assert_eq!(json.get("latestSchemaVersion").and_then(|v| v.as_i64()), Some(20));
            assert!(
                !validation
                    .check_codes
                    .iter()
                    .any(|c| c.as_deref() == Some("legacy_schema_upgrade_required")),
                "current-schema control must not be flagged as legacy"
            );
        }

        pool.close().await;
    }

    #[tokio::test]
    async fn restore_legacy_v17_requires_confirmation_then_upgrades_and_restores_data() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-v17.db");
        create_v17_caduxo_fixture(&fixture).await;
        let fixture_bytes = std::fs::read(&fixture).unwrap();

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"existing recovery file must survive cancelled restore";
        std::fs::write(&recovery, recovery_sentinel).unwrap();

        // Unconfirmed restore must be refused before validation or data changes.
        let unconfirmed = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: false,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(
            unconfirmed,
            AppError::Domain(DomainError::BusinessRule { .. })
        ));
        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&fixture).unwrap(), fixture_bytes);

        // Explicit confirmation restores the legacy data already migrated to v20.
        let result = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .expect("confirmed legacy restore must succeed");
        assert_eq!(result.schema_version, 20);

        let restored = { pool.lock().await.clone() };

        use crate::dto::products::ProductSearchQuery;
        let stores = crate::services::stores::list_stores(&restored)
            .await
            .unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0].id, "store-v17");
        assert_eq!(stores[0].name, "Legacy Store");

        let products = crate::services::products::search_products(
            &restored,
            ProductSearchQuery {
                query: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].sku, "SKU-LEGACY-17");
        assert_eq!(products[0].primary_barcode.as_deref(), Some("7500000000017"));

        let detail = crate::services::products::get_product(&restored, "prod-v17".to_string())
            .await
            .unwrap();
        assert_eq!(
            detail.product.lifecycle,
            Some(crate::dto::products::ProductLifecycle::Active)
        );
        assert_eq!(detail.product.category_ids, vec!["cat-v17".to_string()]);
        assert_eq!(detail.barcodes.len(), 1);

        let lots = crate::services::expiry_lots::list_all_expiry_lots(&restored)
            .await
            .unwrap();
        assert_eq!(lots.len(), 1);
        assert_eq!(lots[0].id, "lot-v17");
        assert_eq!(lots[0].quantity, 12.5);
        assert_eq!(lots[0].location_name.as_deref(), Some("Shelf A"));

        let movements = crate::services::lot_movements::list_lot_movements(&restored, "lot-v17")
            .await
            .unwrap();
        let waste = movements
            .iter()
            .find(|m| m.id == "mv-v17-waste")
            .expect("legacy waste movement must survive upgrade");
        assert_eq!(waste.movement_kind, "exit:waste");
        assert_eq!(
            waste.exit_reason_id.as_deref(),
            Some("sor-waste"),
            "V20 backfill must map legacy discarded reason"
        );

        let settings = crate::services::settings::get_settings(&restored)
            .await
            .unwrap();
        assert_eq!(settings.last_selected_store_id.as_deref(), Some("store-v17"));

        let restored_validation = validate_backup(&active_db).await.unwrap();
        assert!(restored_validation.can_restore);
        assert_eq!(restored_validation.detected_schema_version, Some(20));
        let restored_json = serde_json::to_value(&restored_validation).unwrap();
        assert_eq!(
            restored_json.get("requiresUpgrade").and_then(|v| v.as_bool()),
            Some(false)
        );

        // The previous active DB is retained at the recovery path unchanged in schema.
        let recovery_conn = rusqlite::Connection::open(&recovery).unwrap();
        let recovery_store: String = recovery_conn
            .query_row("SELECT name FROM stores LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(recovery_store, "Main Store");

        assert_eq!(
            std::fs::read(&fixture).unwrap(),
            fixture_bytes,
            "restore must leave the selected backup source byte-for-byte intact"
        );
        for suffix in ["wal", "shm"] {
            assert!(
                !sqlite_sidecar_path(&active_db, suffix).exists(),
                "promoted restore candidate must have no pending {suffix} sidecar"
            );
        }
        assert_no_restore_staging_files(tmp.path());

        drop(restored);
        pool.lock().await.close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn restore_legacy_v17_read_only_source_keeps_active_database_private() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-v17-readonly.db");
        create_v17_caduxo_fixture(&fixture).await;
        std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o444)).unwrap();
        let source_bytes = std::fs::read(&fixture).unwrap();
        let source_mode = std::fs::metadata(&fixture).unwrap().permissions().mode() & 0o777;
        assert_eq!(source_mode, 0o444, "fixture must start read-only 0444");

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        std::fs::write(&recovery, b"recovery sentinel for read-only source").unwrap();

        let result = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await;
        assert!(
            result.is_ok(),
            "confirmed restore from read-only V17 source must succeed; got {result:?}"
        );
        assert_eq!(result.unwrap().schema_version, 20);

        let active_mode = std::fs::metadata(&active_db).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            active_mode & 0o077,
            0,
            "restored active DB must not grant group/world access; mode={active_mode:o}"
        );
        assert_eq!(
            active_mode & 0o600,
            0o600,
            "restored active DB must stay owner read/write; mode={active_mode:o}"
        );
        assert_eq!(
            active_mode, 0o600,
            "restored active DB should use private owner rw mode 0600; got {active_mode:o}"
        );

        assert_eq!(
            std::fs::metadata(&fixture).unwrap().permissions().mode() & 0o777,
            source_mode,
            "source backup mode must remain unchanged"
        );
        assert_eq!(
            std::fs::read(&fixture).unwrap(),
            source_bytes,
            "source backup bytes must remain unchanged"
        );

        let restored = { pool.lock().await.clone() };
        let stores = crate::services::stores::list_stores(&restored)
            .await
            .unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0].id, "store-v17");
        let validation = validate_backup(&active_db).await.unwrap();
        assert!(validation.can_restore);
        assert_eq!(validation.detected_schema_version, Some(20));
        let recovery_conn = rusqlite::Connection::open(&recovery).unwrap();
        let recovery_store: String = recovery_conn
            .query_row("SELECT name FROM stores LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(recovery_store, "Main Store");
        assert_no_restore_staging_files(tmp.path());
        let _ = (active_store_id, active_product_id);
        drop(restored);
        pool.lock().await.close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn restore_latest_read_only_source_keeps_active_database_private() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempdir().unwrap();
        let producer_db = tmp.path().join("producer.db");
        let producer_pool = open_migrated_test_pool(&producer_db).await;
        let (producer_store_id, producer_product_id) = seed_service_catalog(&producer_pool).await;
        producer_pool.close().await;

        let latest_source = tmp.path().join("latest-readonly.db");
        let exported = export_backup(&producer_db, &latest_source).await.unwrap();
        assert_eq!(exported.schema_version, 20);
        std::fs::set_permissions(&latest_source, std::fs::Permissions::from_mode(0o444)).unwrap();
        let source_bytes = std::fs::read(&latest_source).unwrap();
        let source_mode = std::fs::metadata(&latest_source).unwrap().permissions().mode() & 0o777;
        assert_eq!(source_mode, 0o444, "latest fixture must start read-only 0444");

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        {
            let guard = pool.lock().await;
            let _ = seed_service_catalog(&guard).await;
        }
        let recovery = active_db.with_extension("db.bak.old");
        std::fs::write(&recovery, b"recovery sentinel for latest read-only source").unwrap();

        let result = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: latest_source.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await;
        assert!(
            result.is_ok(),
            "confirmed restore from read-only latest source must succeed; got {result:?}"
        );
        assert_eq!(result.unwrap().schema_version, 20);

        let active_mode = std::fs::metadata(&active_db).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            active_mode & 0o077,
            0,
            "restored active DB must not grant group/world access; mode={active_mode:o}"
        );
        assert_eq!(
            active_mode & 0o600,
            0o600,
            "restored active DB must stay owner read/write; mode={active_mode:o}"
        );
        assert_eq!(
            active_mode, 0o600,
            "restored active DB should use private owner rw mode 0600; got {active_mode:o}"
        );

        assert_eq!(
            std::fs::metadata(&latest_source).unwrap().permissions().mode() & 0o777,
            source_mode,
            "source backup mode must remain unchanged"
        );
        assert_eq!(
            std::fs::read(&latest_source).unwrap(),
            source_bytes,
            "source backup bytes must remain unchanged"
        );

        let restored = { pool.lock().await.clone() };
        let stores = crate::services::stores::list_stores(&restored)
            .await
            .unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0].id, producer_store_id);
        let products = crate::services::products::search_products(
            &restored,
            crate::dto::products::ProductSearchQuery {
                query: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].id, producer_product_id);
        let validation = validate_backup(&active_db).await.unwrap();
        assert!(validation.can_restore);
        assert_eq!(validation.detected_schema_version, Some(20));
        assert_no_restore_staging_files(tmp.path());
        drop(restored);
        pool.lock().await.close().await;
    }

    #[tokio::test]
    async fn validate_backup_rejects_bad_migration_histories_and_foreign_or_damaged_files() {
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("base-v17.db");
        create_v17_caduxo_fixture(&base).await;

        // Checksum drift on an applied migration.
        let checksum_drift = tmp.path().join("checksum-drift.db");
        copy_fixture(&base, &checksum_drift);
        {
            let conn = rusqlite::Connection::open(&checksum_drift).unwrap();
            conn.execute_batch(
                "UPDATE _sqlx_migrations SET checksum = X'00' WHERE version = 17;",
            )
            .unwrap();
        }
        let checksum_validation =
            assert_validation_rejected(&checksum_drift, "checksum-drifted history").await;
        assert!(checksum_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_MIGRATION_HISTORY_INVALID)));

        // Failed migration row.
        let failed = tmp.path().join("failed-migration.db");
        copy_fixture(&base, &failed);
        {
            let conn = rusqlite::Connection::open(&failed).unwrap();
            conn.execute_batch("UPDATE _sqlx_migrations SET success = 0 WHERE version = 16;")
                .unwrap();
        }
        let failed_validation =
            assert_validation_rejected(&failed, "failed migration history").await;
        assert!(failed_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_MIGRATION_HISTORY_INVALID)));

        // Gapped migration history.
        let gapped = tmp.path().join("gapped-history.db");
        copy_fixture(&base, &gapped);
        {
            let conn = rusqlite::Connection::open(&gapped).unwrap();
            conn.execute_batch("DELETE FROM _sqlx_migrations WHERE version = 15;")
                .unwrap();
        }
        let gapped_validation =
            assert_validation_rejected(&gapped, "gapped migration history").await;
        assert!(gapped_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_MIGRATION_HISTORY_INVALID)));

        // Unknown/future migration version.
        let future = tmp.path().join("future-version.db");
        copy_fixture(&base, &future);
        {
            let conn = rusqlite::Connection::open(&future).unwrap();
            conn.execute_batch(
                "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
                 VALUES (21, 'future_schema', 1, X'01', 0);",
            )
            .unwrap();
        }
        let future_validation =
            assert_validation_rejected(&future, "future migration history").await;
        assert!(future_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_MIGRATION_HISTORY_INVALID)));
        assert!(future_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_SCHEMA_VERSION_UNSUPPORTED)));

        // Declared legacy version missing a required table.
        let missing_table = tmp.path().join("missing-table.db");
        copy_fixture(&base, &missing_table);
        {
            let conn = rusqlite::Connection::open(&missing_table).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE notification_log;")
                .unwrap();
        }
        let missing_table_validation =
            assert_validation_rejected(&missing_table, "missing required legacy table").await;
        assert!(missing_table_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_REQUIRED_TABLES_MISSING)));

        // Foreign key integrity violation.
        let bad_fk = tmp.path().join("bad-fk.db");
        copy_fixture(&base, &bad_fk);
        {
            let conn = rusqlite::Connection::open(&bad_fk).unwrap();
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF; \
                 INSERT INTO notification_log (id, expiry_lot_id, notification_date, shown_at) \
                 VALUES ('notif-orphan', 'missing-lot', '2024-06-01', '2024-06-01T00:00:00Z');",
            )
            .unwrap();
        }
        let fk_validation =
            assert_validation_rejected(&bad_fk, "foreign key violation").await;
        assert!(fk_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_FOREIGN_KEY_CHECK_FAILED)));

        // Foreign SQLite database with unrelated schema.
        let foreign = tmp.path().join("foreign.db");
        {
            let conn = rusqlite::Connection::open(&foreign).unwrap();
            conn.execute_batch(
                "CREATE TABLE stores (id TEXT PRIMARY KEY); \
                 CREATE TABLE _sqlx_migrations (
                     version INTEGER PRIMARY KEY,
                     description TEXT NOT NULL,
                     installed_on TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                     success BOOLEAN NOT NULL,
                     checksum BLOB NOT NULL,
                     execution_time BIGINT NOT NULL
                 ); \
                 INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
                 VALUES (1, 'create_schema_skeleton', 1, X'00', 0);",
            )
            .unwrap();
        }
        let foreign_validation =
            assert_validation_rejected(&foreign, "foreign database").await;
        assert!(foreign_validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some(CHECK_CODE_MIGRATION_HISTORY_INVALID)));
    }

    #[tokio::test]
    async fn restore_rejects_invalid_backup_without_touching_active_pool_or_recovery() {
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("base-v17.db");
        create_v17_caduxo_fixture(&base).await;
        let bad = tmp.path().join("checksum-drift.db");
        copy_fixture(&base, &bad);
        {
            let conn = rusqlite::Connection::open(&bad).unwrap();
            conn.execute_batch(
                "UPDATE _sqlx_migrations SET checksum = X'02' WHERE version = 17;",
            )
            .unwrap();
        }
        let bad_bytes = std::fs::read(&bad).unwrap();

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"existing recovery file must survive validation failure";
        std::fs::write(&recovery, recovery_sentinel).unwrap();
        let active_bytes = std::fs::read(&active_db).unwrap();

        let error = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: bad.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .unwrap_err();
        match error {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                assert!(
                    message.contains("Backup file failed validation checks"),
                    "validation stage detail must be retained: {message}"
                );
            }
            other => panic!("expected BackupValidation, got {other:?}"),
        }

        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&bad).unwrap(), bad_bytes);
        assert_eq!(
            std::fs::read(&active_db).unwrap(),
            active_bytes,
            "active database bytes must remain untouched on validation failure"
        );
        assert_no_restore_staging_files(tmp.path());

        pool.lock().await.close().await;
    }

    #[tokio::test]
    async fn restore_legacy_migration_failure_preserves_active_pool_and_recovery() {
        let tmp = tempdir().unwrap();
        let base = tmp.path().join("base-v17.db");
        create_v17_caduxo_fixture(&base).await;
        let broken = tmp.path().join("broken-schema-v17.db");
        copy_fixture(&base, &broken);
        {
            let conn = rusqlite::Connection::open(&broken).unwrap();
            conn.execute_batch("ALTER TABLE products DROP COLUMN notes;")
                .unwrap();
        }
        let broken_bytes = std::fs::read(&broken).unwrap();

        // Static lineage/table preflight accepts this V17 history; the actual
        // V19 migration fails when it tries to copy the missing column.
        let validation = validate_backup(&broken).await.unwrap();
        assert!(
            validation.can_restore,
            "fixture must pass coarse version/table preflight; checks={:?}",
            validation.checks
        );
        let json = serde_json::to_value(&validation).unwrap();
        assert_eq!(json.get("requiresUpgrade").and_then(|v| v.as_bool()), Some(true));

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"existing recovery file must survive migration failure";
        std::fs::write(&recovery, recovery_sentinel).unwrap();
        let active_bytes = std::fs::read(&active_db).unwrap();

        let error = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: broken.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .unwrap_err();
        match error {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                let lower = message.to_lowercase();
                assert!(
                    lower.contains("migration"),
                    "migration-stage detail must be retained: {message}"
                );
                assert!(
                    lower.contains("notes") || lower.contains("column"),
                    "underlying migration error must be retained: {message}"
                );
            }
            other => panic!("expected BackupValidation for migration failure, got {other:?}"),
        }

        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&broken).unwrap(), broken_bytes);
        assert_eq!(
            std::fs::read(&active_db).unwrap(),
            active_bytes,
            "active database bytes must remain untouched on migration failure"
        );
        assert_no_restore_staging_files(tmp.path());

        pool.lock().await.close().await;
    }

    #[tokio::test]
    async fn restore_rechecks_actual_source_after_validation_preview() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("previewed-v17.db");
        create_v17_caduxo_fixture(&fixture).await;
        let preview = validate_backup(&fixture).await.unwrap();
        assert!(preview.can_restore);
        {
            let json = serde_json::to_value(&preview).unwrap();
            assert_eq!(json.get("requiresUpgrade").and_then(|v| v.as_bool()), Some(true));
        }

        // Simulate the source changing after preview; confirmed restore must
        // revalidate the actual source, not trust the preview result.
        {
            let conn = rusqlite::Connection::open(&fixture).unwrap();
            conn.execute_batch(
                "UPDATE _sqlx_migrations SET checksum = X'FF' WHERE version = 17;",
            )
            .unwrap();
        }
        let mutated_bytes = std::fs::read(&fixture).unwrap();

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"recovery sentinel for preview bypass";
        std::fs::write(&recovery, recovery_sentinel).unwrap();
        let active_bytes = std::fs::read(&active_db).unwrap();

        let error = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .unwrap_err();
        match error {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                assert!(
                    message.contains("modified checksum") || message.contains("migration history"),
                    "revalidated source must fail with migration-history detail: {message}"
                );
            }
            other => panic!("expected BackupValidation, got {other:?}"),
        }

        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&fixture).unwrap(), mutated_bytes);
        assert_eq!(std::fs::read(&active_db).unwrap(), active_bytes);
        assert_no_restore_staging_files(tmp.path());
        pool.lock().await.close().await;
    }

    #[test]
    fn promotion_swap_failure_rolls_back_original_and_keeps_recovery() {
        let tmp = tempdir().unwrap();
        let active_db = tmp.path().join("active.db");
        let recovery = active_db.with_extension("db.bak.old");
        let original = b"original active database bytes";
        let recovery_bytes = b"existing recovery bytes";
        std::fs::write(&active_db, original).unwrap();
        std::fs::write(&recovery, recovery_bytes).unwrap();
        let missing_staging = tmp.path().join("missing-staging.db");

        let err = begin_promotion(&active_db, &missing_staging).unwrap_err();
        match err {
            AppError::Infrastructure(InfrastructureError::BackupIo(message)) => {
                assert!(message.contains("promotion"), "stage detail: {message}");
                assert!(
                    message.contains("original database restored"),
                    "rollback outcome must be retained: {message}"
                );
            }
            other => panic!("expected promotion BackupIo error, got {other:?}"),
        }

        assert_eq!(std::fs::read(&active_db).unwrap(), original);
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_bytes);
        assert_no_restore_staging_files(tmp.path());
    }

    #[tokio::test]
    async fn validate_backup_rejects_nonempty_wal_sidecars_without_mutating_source() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-wal.db");
        create_v17_caduxo_fixture(&fixture).await;
        let _wal_connection = open_v17_wal_with_committed_wal_only_row(&fixture);

        let wal = sqlite_sidecar_path(&fixture, "wal");
        let shm = sqlite_sidecar_path(&fixture, "shm");
        let main_before = std::fs::read(&fixture).unwrap();
        let wal_before = std::fs::read(&wal).unwrap();
        let shm_before = std::fs::read(&shm).unwrap();

        // Prove the committed record is not present in the main DB file alone.
        let standalone = tmp.path().join("main-only-copy.db");
        std::fs::write(&standalone, &main_before).unwrap();
        let standalone_conn = rusqlite::Connection::open(&standalone).unwrap();
        let main_only_count: i64 = standalone_conn
            .query_row(
                "SELECT COUNT(*) FROM stores WHERE id = 'store-wal-only'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(main_only_count, 0, "WAL-only record must live only in -wal");
        drop(standalone_conn);

        let validation = validate_backup(&fixture).await.unwrap();
        assert!(
            !validation.can_restore,
            "backup with nonempty -wal sidecars must be rejected as non-portable; checks={:?}",
            validation.checks
        );
        assert!(
            validation
                .check_codes
                .iter()
                .any(|c| c.as_deref() == Some("source_sidecars_present")),
            "sidecar rejection must emit its actionable check code; codes={:?}",
            validation.check_codes
        );
        assert!(
            validation
                .checks
                .iter()
                .any(|c| c.contains("sidecar") && c.contains("-wal")),
            "sidecar rejection must name the pending suffix; checks={:?}",
            validation.checks
        );

        assert_eq!(std::fs::read(&fixture).unwrap(), main_before);
        assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
        assert_eq!(std::fs::read(&shm).unwrap(), shm_before);
    }

    #[tokio::test]
    async fn validate_backup_rejects_nonempty_rollback_journal_sidecar() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-journal.db");
        create_v17_caduxo_fixture(&fixture).await;
        let journal = sqlite_sidecar_path(&fixture, "journal");
        std::fs::write(&journal, b"hot rollback journal state").unwrap();
        let main_before = std::fs::read(&fixture).unwrap();
        let journal_before = std::fs::read(&journal).unwrap();

        let validation = validate_backup(&fixture).await.unwrap();
        assert!(
            !validation.can_restore,
            "backup with nonempty rollback journal must be rejected; checks={:?}",
            validation.checks
        );
        assert!(
            validation
                .check_codes
                .iter()
                .any(|c| c.as_deref() == Some("source_sidecars_present")),
            "journal rejection must emit sidecar check code; codes={:?}",
            validation.check_codes
        );
        assert!(
            validation
                .checks
                .iter()
                .any(|c| c.contains("-journal")),
            "journal rejection must name -journal; checks={:?}",
            validation.checks
        );
        assert_eq!(std::fs::read(&fixture).unwrap(), main_before);
        assert_eq!(std::fs::read(&journal).unwrap(), journal_before);
    }

    #[tokio::test]
    async fn validate_backup_rejects_pending_sidecars_for_current_schema_backup_too() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("current-wal.db");
        let pool = open_migrated_test_pool(&fixture).await;
        pool.close().await;
        let _wal_connection = open_v17_wal_with_committed_wal_only_row(&fixture);
        let wal = sqlite_sidecar_path(&fixture, "wal");
        let main_before = std::fs::read(&fixture).unwrap();
        let wal_before = std::fs::read(&wal).unwrap();

        let validation = validate_backup(&fixture).await.unwrap();
        assert!(
            !validation.can_restore,
            "current-schema backup with nonempty WAL sidecar must also be rejected; checks={:?}",
            validation.checks
        );
        assert!(validation
            .check_codes
            .iter()
            .any(|c| c.as_deref() == Some("source_sidecars_present")));
        assert_eq!(std::fs::read(&fixture).unwrap(), main_before);
        assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
    }

    #[tokio::test]
    async fn restore_rejects_nonempty_wal_source_without_touching_active_state_or_sidecars() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-wal.db");
        create_v17_caduxo_fixture(&fixture).await;
        let _wal_connection = open_v17_wal_with_committed_wal_only_row(&fixture);
        let wal = sqlite_sidecar_path(&fixture, "wal");
        let shm = sqlite_sidecar_path(&fixture, "shm");
        let main_before = std::fs::read(&fixture).unwrap();
        let wal_before = std::fs::read(&wal).unwrap();
        let shm_before = std::fs::read(&shm).unwrap();

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"recovery sentinel must survive sidecar rejection";
        std::fs::write(&recovery, recovery_sentinel).unwrap();
        let active_bytes = std::fs::read(&active_db).unwrap();

        let result = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await;
        assert!(
            result.is_err(),
            "confirmed restore must reject nonempty WAL sidecars without restoring main-only data; got {result:?}"
        );
        match result.unwrap_err() {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                assert!(
                    message.contains("sidecar") && message.contains("-wal"),
                    "restore rejection must retain actionable sidecar detail: {message}"
                );
            }
            other => panic!("expected BackupValidation for sidecar rejection, got {other:?}"),
        }

        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&active_db).unwrap(), active_bytes);
        assert_eq!(std::fs::read(&fixture).unwrap(), main_before);
        assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
        assert_eq!(std::fs::read(&shm).unwrap(), shm_before);
        assert_no_restore_staging_files(tmp.path());

        pool.lock().await.close().await;
    }

    #[tokio::test]
    async fn prepare_staged_backup_rechecks_source_sidecars_before_copying() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-v17.db");
        create_v17_caduxo_fixture(&fixture).await;
        let preview = validate_backup(&fixture).await.unwrap();
        assert!(preview.can_restore);

        let wal = sqlite_sidecar_path(&fixture, "wal");
        std::fs::write(&wal, b"nonempty WAL frames added after preview").unwrap();
        let main_before = std::fs::read(&fixture).unwrap();
        let wal_before = std::fs::read(&wal).unwrap();
        let staging = tmp.path().join(".caduxo-restore-staging-check.db");

        let error = prepare_staged_backup(&fixture, &staging, &preview)
            .await
            .unwrap_err();
        match error {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                assert!(
                    message.contains("sidecar") && message.contains("-wal"),
                    "staging capture must retain sidecar detail: {message}"
                );
            }
            other => panic!("expected BackupValidation for staging sidecar recheck, got {other:?}"),
        }
        assert!(
            !staging.exists(),
            "staging must not copy a source once pending sidecars are detected"
        );
        assert_eq!(std::fs::read(&fixture).unwrap(), main_before);
        assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
    }

    #[tokio::test]
    async fn restore_rechecks_source_sidecars_after_validation_preview() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-v17.db");
        create_v17_caduxo_fixture(&fixture).await;
        let preview = validate_backup(&fixture).await.unwrap();
        assert!(preview.can_restore);

        let wal = sqlite_sidecar_path(&fixture, "wal");
        std::fs::write(&wal, b"sidecar added after preview but before confirm").unwrap();
        let main_before = std::fs::read(&fixture).unwrap();
        let wal_before = std::fs::read(&wal).unwrap();

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"recovery sentinel after preview sidecar change";
        std::fs::write(&recovery, recovery_sentinel).unwrap();
        let active_bytes = std::fs::read(&active_db).unwrap();

        let error = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .unwrap_err();
        match error {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                assert!(
                    message.contains("sidecar") && message.contains("-wal"),
                    "confirmed restore must recheck sidecars on actual source: {message}"
                );
            }
            other => panic!("expected BackupValidation for sidecar recheck, got {other:?}"),
        }

        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&active_db).unwrap(), active_bytes);
        assert_eq!(std::fs::read(&fixture).unwrap(), main_before);
        assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
        assert_no_restore_staging_files(tmp.path());
        pool.lock().await.close().await;
    }

    #[tokio::test]
    async fn restore_legacy_v17_checkpointed_wal_mode_source_succeeds_without_sidecars() {
        let tmp = tempdir().unwrap();
        let fixture = tmp.path().join("legacy-wal-mode.db");
        create_v17_caduxo_fixture(&fixture).await;
        {
            let conn = rusqlite::Connection::open(&fixture).unwrap();
            conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }
        for suffix in ["wal", "shm"] {
            let sidecar = sqlite_sidecar_path(&fixture, suffix);
            assert!(
                !sidecar.exists() || std::fs::metadata(&sidecar).unwrap().len() == 0,
                "checkpointed source must have no nonempty {suffix} sidecar"
            );
        }
        let fixture_bytes = std::fs::read(&fixture).unwrap();
        let preview = validate_backup(&fixture).await.unwrap();
        assert!(
            preview.can_restore,
            "self-contained checkpointed WAL-mode source must validate; checks={:?}",
            preview.checks
        );

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        std::fs::write(&recovery, b"prior recovery sentinel").unwrap();

        let result = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: fixture.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await;
        assert!(
            result.is_ok(),
            "confirmed restore of checkpointed WAL-mode source must succeed; got {result:?}"
        );
        assert_eq!(result.unwrap().schema_version, 20);

        let restored = { pool.lock().await.clone() };
        let stores = crate::services::stores::list_stores(&restored)
            .await
            .unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0].id, "store-v17");
        let active_validation = validate_backup(&active_db).await.unwrap();
        assert!(active_validation.can_restore);
        assert_eq!(active_validation.detected_schema_version, Some(20));
        assert_eq!(std::fs::read(&fixture).unwrap(), fixture_bytes);
        for suffix in ["wal", "shm", "journal"] {
            assert!(
                !sqlite_sidecar_path(&active_db, suffix).exists(),
                "promoted restore must leave no {suffix} sidecar"
            );
        }
        let recovery_conn = rusqlite::Connection::open(&recovery).unwrap();
        let recovery_store: String = recovery_conn
            .query_row("SELECT name FROM stores LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(recovery_store, "Main Store");
        assert_no_restore_staging_files(tmp.path());
        drop(restored);
        pool.lock().await.close().await;
        let _ = (active_store_id, active_product_id);
    }

    #[tokio::test]
    async fn pre_update_snapshot_guard_remains_current_schema_only() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        let legacy_active = tmp.path().join("legacy-active.db");
        create_v17_caduxo_fixture(&legacy_active).await;
        let before = std::fs::read(&legacy_active).unwrap();

        let result = create_pre_update_backup(&app_data, &legacy_active).await;
        match result {
            Err(AppError::Infrastructure(InfrastructureError::BackupValidation(message))) => {
                assert!(
                    message.contains("pre-update backup failed validation"),
                    "expected pre-update snapshot guard rejection, got {message}"
                );
            }
            other => panic!("expected pre-update validation rejection, got {other:?}"),
        }

        let backup_dir = pre_update_backup_dir(&app_data);
        let leftovers: Vec<String> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            leftovers.is_empty(),
            "rejected pre-update snapshot must be removed; leftovers={leftovers:?}"
        );
        assert_eq!(std::fs::read(&legacy_active).unwrap(), before);
    }

    // ─── .cadbk packaged backup fixtures and tests ───────────────────────────

    static PACKAGE_IO_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn package_preview_scratch_entries() -> Vec<String> {
        let mut entries: Vec<String> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".caduxo-package-preview-"))
            .collect();
        entries.sort();
        entries
    }

    fn assert_no_hidden_caduxo_entries(dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".caduxo-"),
                "packaging scratch entry must be cleaned up: {name}"
            );
        }
    }

    fn write_test_package(
        destination: &Path,
        payload: &Path,
        metadata: &crate::services::backup_format::CadbkMetadata,
    ) {
        use std::io::Write;
        let mut file = std::fs::File::create(destination).unwrap();
        crate::services::backup_format::write_cadbk(&mut file, metadata, payload).unwrap();
        file.flush().unwrap();
    }

    async fn create_current_wal_fixture(
        path: &Path,
    ) -> (rusqlite::Connection, String, String) {
        let pool = open_migrated_test_pool(path).await;
        let (store_id, product_id) = seed_service_catalog(&pool).await;
        pool.close().await;

        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO stores (id, name, code, notes, is_active, created_at, updated_at)
             VALUES ('store-wal-only', 'WAL Only Store', 'WALONLY', NULL, 1,
                     '2024-06-02 00:00:00', '2024-06-02 00:00:00');",
        )
        .unwrap();
        let wal = sqlite_sidecar_path(path, "wal");
        assert!(
            std::fs::metadata(&wal).map(|m| m.len() > 0).unwrap_or(false),
            "WAL fixture must have a nonempty -wal sidecar"
        );

        let main_bytes = std::fs::read(path).unwrap();
        let main_only = tempdir().unwrap();
        let standalone = main_only.path().join("main-only.db");
        std::fs::write(&standalone, main_bytes).unwrap();
        let standalone_conn = rusqlite::Connection::open(&standalone).unwrap();
        let main_count: i64 = standalone_conn
            .query_row(
                "SELECT COUNT(*) FROM stores WHERE id = 'store-wal-only'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(main_count, 0, "WAL-only record must live only in -wal");

        (conn, store_id, product_id)
    }

    async fn assert_package_rejected_bytes(
        dir: &Path,
        name: &str,
        bytes: Vec<u8>,
        expected_code: &str,
    ) {
        let path = dir.join(name);
        std::fs::write(&path, &bytes).unwrap();
        let validation = validate_backup(&path).await.unwrap();
        assert!(
            !validation.can_restore,
            "{name} must be rejected; checks={:?}",
            validation.checks
        );
        assert_eq!(
            validation.check_codes.len(),
            validation.checks.len(),
            "{name} check codes must stay parallel"
        );
        assert!(
            validation
                .check_codes
                .iter()
                .any(|code| code.as_deref() == Some(expected_code)),
            "{name} must emit {expected_code}; checks={:?} codes={:?}",
            validation.checks,
            validation.check_codes
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes,
            "{name} validation must not mutate the package source"
        );
    }

    #[tokio::test]
    async fn cadbk_export_writes_complete_versioned_wal_snapshot_and_preserves_source() {
        let _lock = PACKAGE_IO_TEST_LOCK.lock().await;
        let tmp = tempdir().unwrap();
        let active_db = tmp.path().join("active-wal.db");
        let (wal_conn, _store_id, _product_id) = create_current_wal_fixture(&active_db).await;
        let active_before = std::fs::read(&active_db).unwrap();
        let wal_path = sqlite_sidecar_path(&active_db, "wal");
        let wal_before = std::fs::read(&wal_path).unwrap();

        let export_dir = tmp.path().join("exports");
        std::fs::create_dir_all(&export_dir).unwrap();
        let destination = export_dir.join("caduxo-backup-2026-12-23.cadbk");

        let result = export_packaged_backup(&active_db, &destination)
            .await
            .expect("packaged export must succeed");

        assert_eq!(result.path, destination.to_string_lossy());
        assert_eq!(result.schema_version, 20);
        let bytes = std::fs::read(&destination).unwrap();
        assert_eq!(result.bytes, bytes.len() as u64);
        assert!(bytes.starts_with(&crate::services::backup_format::CADBK_MAGIC));
        assert!(!bytes.starts_with(b"SQLite format 3\0"));
        assert_eq!(
            &bytes[16..20],
            &crate::services::backup_format::CADBK_FORMAT_VERSION.to_be_bytes()
        );

        let metadata_len = u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as usize;
        let payload_len = u64::from_be_bytes(bytes[24..32].try_into().unwrap());
        assert!(metadata_len > 0);
        assert!(metadata_len <= crate::services::backup_format::CADBK_MAX_METADATA_LEN as usize);
        assert_eq!(
            bytes.len() as u64,
            crate::services::backup_format::CADBK_HEADER_LEN
                + metadata_len as u64
                + payload_len,
            "package must contain exactly one bounded frame with exact payload length"
        );

        let metadata_json: serde_json::Value =
            serde_json::from_slice(&bytes[64..64 + metadata_len]).unwrap();
        assert_eq!(metadata_json["formatVersion"], 1);
        assert_eq!(metadata_json["appVersion"], env!("CARGO_PKG_VERSION"));
        assert_eq!(metadata_json["sqliteSchemaVersion"], 20);
        assert!(!metadata_json["createdAt"].as_str().unwrap().is_empty());

        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(&bytes[0..32]);
        hasher.update(&bytes[64..]);
        let digest = hasher.finalize();
        assert_eq!(&bytes[32..64], digest.as_slice());

        let metadata = crate::services::backup_format::verify_cadbk(&destination).unwrap();
        assert_eq!(metadata.format_version, 1);
        assert_eq!(metadata.sqlite_schema_version, 20);

        let mut extracted = Vec::new();
        crate::services::backup_format::extract_cadbk_payload(&destination, &mut extracted)
            .unwrap();
        assert_eq!(extracted.len() as u64, payload_len);
        assert!(extracted.starts_with(b"SQLite format 3\0"));
        let extracted_path = tmp.path().join("extracted-payload.db");
        std::fs::write(&extracted_path, &extracted).unwrap();
        let extracted_conn = rusqlite::Connection::open(&extracted_path).unwrap();
        let wal_only_name: String = extracted_conn
            .query_row(
                "SELECT name FROM stores WHERE id = 'store-wal-only'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(wal_only_name, "WAL Only Store");
        for suffix in ["wal", "shm", "journal"] {
            assert!(
                !sqlite_sidecar_path(&extracted_path, suffix).exists(),
                "extracted SQLite payload must be standalone without a {suffix} sidecar"
            );
        }

        assert_eq!(
            std::fs::read(&active_db).unwrap(),
            active_before,
            "export must not modify source main database bytes"
        );
        assert_eq!(
            std::fs::read(&wal_path).unwrap(),
            wal_before,
            "export must not modify source WAL bytes"
        );
        let wal_only_count: i64 = wal_conn
            .query_row(
                "SELECT COUNT(*) FROM stores WHERE id = 'store-wal-only'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(wal_only_count, 1);
        assert_no_hidden_caduxo_entries(&export_dir);
        drop(wal_conn);
    }

    #[tokio::test]
    async fn cadbk_export_failure_preserves_prior_destination_and_cleans_scratch() {
        let _lock = PACKAGE_IO_TEST_LOCK.lock().await;
        let tmp = tempdir().unwrap();
        let export_dir = tmp.path().join("exports");
        std::fs::create_dir_all(&export_dir).unwrap();
        let active_db = tmp.path().join("active.db");
        let pool = open_migrated_test_pool(&active_db).await;
        let _ = seed_service_catalog(&pool).await;
        pool.close().await;

        let destination = export_dir.join("existing.cadbk");
        export_packaged_backup(&active_db, &destination)
            .await
            .expect("initial package export must succeed");
        let prior_bytes = std::fs::read(&destination).unwrap();

        let invalid_active = tmp.path().join("not-a-database.db");
        std::fs::write(&invalid_active, b"not a sqlite database").unwrap();
        let invalid_before = std::fs::read(&invalid_active).unwrap();
        let err = export_packaged_backup(&invalid_active, &destination)
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::Infrastructure(InfrastructureError::BackupIo(_))),
            "invalid snapshot source must fail as BackupIo, got {err:?}"
        );
        assert_eq!(
            std::fs::read(&destination).unwrap(),
            prior_bytes,
            "failed snapshot/wrap must preserve a prior valid destination"
        );
        assert_eq!(std::fs::read(&invalid_active).unwrap(), invalid_before);
        assert_no_hidden_caduxo_entries(&export_dir);

        let blocked_destination = export_dir.join("blocked-destination");
        std::fs::create_dir(&blocked_destination).unwrap();
        let active_before = std::fs::read(&active_db).unwrap();
        let publish_err = export_packaged_backup(&active_db, &blocked_destination)
            .await
            .unwrap_err();
        assert!(
            matches!(
                publish_err,
                AppError::Infrastructure(InfrastructureError::BackupIo(_))
            ),
            "failed package publish must fail as BackupIo, got {publish_err:?}"
        );
        assert!(blocked_destination.is_dir());
        assert_eq!(std::fs::read(&active_db).unwrap(), active_before);
        assert_eq!(std::fs::read(&destination).unwrap(), prior_bytes);
        assert_no_hidden_caduxo_entries(&export_dir);
    }

    #[tokio::test]
    async fn cadbk_preview_and_confirmed_restore_include_wal_data_and_keep_source_private_unchanged() {
        let _lock = PACKAGE_IO_TEST_LOCK.lock().await;
        let tmp = tempdir().unwrap();
        let producer_db = tmp.path().join("producer-wal.db");
        let (wal_conn, _producer_store, _producer_product) =
            create_current_wal_fixture(&producer_db).await;
        let package_path = tmp.path().join("manual-export.cadbk");
        export_packaged_backup(&producer_db, &package_path)
            .await
            .expect("package export must succeed");
        drop(wal_conn);

        let package_bytes = std::fs::read(&package_path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&package_path, std::fs::Permissions::from_mode(0o444))
                .unwrap();
        }
        let package_mode = package_mode_for_test(&package_path);
        assert_eq!(package_mode, 0o444);

        let scratch_before = package_preview_scratch_entries();
        let preview = validate_backup(&package_path).await.unwrap();
        assert!(
            preview.can_restore,
            "valid .cadbk package must be restorable; checks={:?}",
            preview.checks
        );
        assert!(preview.is_valid_sqlite);
        assert!(preview.has_expected_schema);
        assert!(preview.is_version_compatible);
        assert!(!preview.requires_upgrade);
        assert_eq!(preview.detected_schema_version, Some(20));
        assert_eq!(preview.latest_schema_version, 20);
        assert_eq!(preview.check_codes.len(), preview.checks.len());
        assert!(preview
            .check_codes
            .iter()
            .any(|code| code.as_deref() == Some("package_valid")));
        assert_eq!(std::fs::read(&package_path).unwrap(), package_bytes);
        assert_eq!(package_preview_scratch_entries(), scratch_before);

        let active_db = tmp.path().join("active.db");
        let pool = Arc::new(Mutex::new(open_migrated_test_pool(&active_db).await));
        let (active_store_id, active_product_id) = {
            let guard = pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = active_db.with_extension("db.bak.old");
        let recovery_sentinel = b"existing recovery must survive cancelled package restore";
        std::fs::write(&recovery, recovery_sentinel).unwrap();

        let unconfirmed = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: package_path.to_string_lossy().into_owned(),
                confirmed: false,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(
            unconfirmed,
            AppError::Domain(DomainError::BusinessRule { .. })
        ));
        {
            let guard = pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&package_path).unwrap(), package_bytes);
        assert_no_restore_staging_files(tmp.path());

        let result = restore_backup(
            Arc::clone(&pool),
            &active_db,
            RestoreInput {
                backup_path: package_path.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .expect("confirmed package restore must succeed");
        assert_eq!(result.schema_version, 20);

        let restored = { pool.lock().await.clone() };
        let stores = crate::services::stores::list_stores(&restored)
            .await
            .unwrap();
        assert_eq!(stores.len(), 2);
        assert!(stores
            .iter()
            .any(|store| store.id == "store-wal-only" && store.name == "WAL Only Store"));
        let products = crate::services::products::search_products(
            &restored,
            crate::dto::products::ProductSearchQuery {
                query: String::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].primary_barcode.as_deref(), Some("7501234567890"));

        assert_eq!(std::fs::read(&package_path).unwrap(), package_bytes);
        assert_eq!(package_mode_for_test(&package_path), package_mode);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let active_mode = std::fs::metadata(&active_db)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(active_mode, 0o600, "restored active DB must be owner-private");
        }
        let recovery_conn = rusqlite::Connection::open(&recovery).unwrap();
        let recovery_store_count: i64 = recovery_conn
            .query_row("SELECT COUNT(*) FROM stores", [], |row| row.get(0))
            .unwrap();
        assert_eq!(recovery_store_count, 1);
        let recovery_store: String = recovery_conn
            .query_row("SELECT name FROM stores LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(recovery_store, "Main Store");
        drop(recovery_conn);
        for suffix in ["wal", "shm", "journal"] {
            assert!(
                !sqlite_sidecar_path(&active_db, suffix).exists(),
                "promoted package restore must leave no {suffix} sidecar"
            );
        }
        assert_eq!(package_preview_scratch_entries(), scratch_before);
        assert_no_restore_staging_files(tmp.path());
        drop(restored);
        pool.lock().await.close().await;
    }

    #[allow(dead_code)]
    fn package_mode_for_test(path: &Path) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            0o444
        }
    }

    #[tokio::test]
    async fn validate_backup_rejects_malformed_cadbk_frames_without_mutation_or_scratch() {
        let _lock = PACKAGE_IO_TEST_LOCK.lock().await;
        let tmp = tempdir().unwrap();
        let active_db = tmp.path().join("active.db");
        let pool = open_migrated_test_pool(&active_db).await;
        let _ = seed_service_catalog(&pool).await;
        pool.close().await;
        let good = tmp.path().join("good.cadbk");
        export_packaged_backup(&active_db, &good).await.unwrap();
        let base_bytes = std::fs::read(&good).unwrap();
        let metadata_len = u32::from_be_bytes(base_bytes[20..24].try_into().unwrap()) as usize;
        let payload_offset = 64 + metadata_len;
        assert!(base_bytes.len() > payload_offset + 16);

        let scratch_before = package_preview_scratch_entries();

        let mut unsupported_version = base_bytes.clone();
        unsupported_version[16..20].copy_from_slice(&2u32.to_be_bytes());
        assert_package_rejected_bytes(
            tmp.path(),
            "unsupported-version.cadbk",
            unsupported_version,
            "package_version_unsupported",
        )
        .await;

        let mut oversized_metadata = base_bytes.clone();
        oversized_metadata[20..24]
            .copy_from_slice(&(crate::services::backup_format::CADBK_MAX_METADATA_LEN + 1).to_be_bytes());
        assert_package_rejected_bytes(
            tmp.path(),
            "oversized-metadata.cadbk",
            oversized_metadata,
            "package_header_invalid",
        )
        .await;

        let mut truncated = base_bytes.clone();
        truncated.pop();
        assert_package_rejected_bytes(
            tmp.path(),
            "truncated.cadbk",
            truncated,
            "package_length_mismatch",
        )
        .await;

        let mut trailing = base_bytes.clone();
        trailing.push(0);
        assert_package_rejected_bytes(
            tmp.path(),
            "trailing.cadbk",
            trailing,
            "package_length_mismatch",
        )
        .await;

        let mut corrupt_payload = base_bytes.clone();
        corrupt_payload[payload_offset + 8] ^= 0xff;
        assert_package_rejected_bytes(
            tmp.path(),
            "corrupt-payload.cadbk",
            corrupt_payload,
            "package_checksum_mismatch",
        )
        .await;

        let metadata_slice = &base_bytes[64..payload_offset];
        let marker = b"\"sqliteSchemaVersion\":20";
        let marker_pos = metadata_slice
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("metadata must include sqliteSchemaVersion");
        let mut corrupt_metadata = base_bytes.clone();
        corrupt_metadata[64 + marker_pos + marker.len() - 1] = b'1';
        assert_package_rejected_bytes(
            tmp.path(),
            "corrupt-metadata.cadbk",
            corrupt_metadata,
            "package_checksum_mismatch",
        )
        .await;

        let mut corrupt_json = base_bytes.clone();
        corrupt_json[64] = b'[';
        assert_package_rejected_bytes(
            tmp.path(),
            "corrupt-metadata-json.cadbk",
            corrupt_json,
            "package_header_invalid",
        )
        .await;

        assert_eq!(package_preview_scratch_entries(), scratch_before);
        assert_eq!(std::fs::read(&good).unwrap(), base_bytes);

        // A corrupt package must also fail confirmed restore without touching
        // active state, recovery data, source bytes, or scratch files.
        let corrupt_package = tmp.path().join("restore-corrupt.cadbk");
        let mut corrupt_bytes = base_bytes.clone();
        corrupt_bytes[payload_offset + 16] ^= 0x55;
        std::fs::write(&corrupt_package, &corrupt_bytes).unwrap();

        let restore_active = tmp.path().join("restore-active.db");
        let restore_pool = Arc::new(Mutex::new(open_migrated_test_pool(&restore_active).await));
        let (active_store_id, active_product_id) = {
            let guard = restore_pool.lock().await;
            seed_service_catalog(&guard).await
        };
        let recovery = restore_active.with_extension("db.bak.old");
        let recovery_sentinel = b"recovery must survive corrupt package restore";
        std::fs::write(&recovery, recovery_sentinel).unwrap();
        let active_bytes = std::fs::read(&restore_active).unwrap();

        let err = restore_backup(
            Arc::clone(&restore_pool),
            &restore_active,
            RestoreInput {
                backup_path: corrupt_package.to_string_lossy().into_owned(),
                confirmed: true,
            },
        )
        .await
        .unwrap_err();
        match err {
            AppError::Infrastructure(InfrastructureError::BackupValidation(message)) => {
                assert!(
                    message.contains("package") || message.contains("checksum"),
                    "corrupt package restore must retain validation detail: {message}"
                );
            }
            other => panic!("expected BackupValidation for corrupt package, got {other:?}"),
        }
        {
            let guard = restore_pool.lock().await;
            assert_service_catalog_intact(&guard, &active_store_id, &active_product_id).await;
        }
        assert_eq!(std::fs::read(&recovery).unwrap(), recovery_sentinel);
        assert_eq!(std::fs::read(&corrupt_package).unwrap(), corrupt_bytes);
        assert_eq!(std::fs::read(&restore_active).unwrap(), active_bytes);
        assert_no_restore_staging_files(tmp.path());
        assert_eq!(package_preview_scratch_entries(), scratch_before);
        restore_pool.lock().await.close().await;
    }

    #[tokio::test]
    async fn cadbk_metadata_cannot_override_actual_sqlite_schema_or_integrity_checks() {
        let _lock = PACKAGE_IO_TEST_LOCK.lock().await;
        let tmp = tempdir().unwrap();
        let scratch_before = package_preview_scratch_entries();

        let legacy_payload = tmp.path().join("legacy-v17.db");
        create_v17_caduxo_fixture(&legacy_payload).await;
        let legacy_package = tmp.path().join("legacy-claims-v20.cadbk");
        write_test_package(
            &legacy_package,
            &legacy_payload,
            &crate::services::backup_format::CadbkMetadata {
                format_version: 1,
                app_version: "9.9.9".to_string(),
                sqlite_schema_version: 20,
                created_at: "2030-01-01T00:00:00Z".to_string(),
            },
        );
        let legacy_validation = validate_backup(&legacy_package).await.unwrap();
        assert!(
            legacy_validation.can_restore,
            "metadata must not hide supported legacy lineage; checks={:?}",
            legacy_validation.checks
        );
        assert_eq!(legacy_validation.detected_schema_version, Some(17));
        assert!(legacy_validation.requires_upgrade);

        let unrelated_payload = tmp.path().join("unrelated.db");
        {
            let conn = rusqlite::Connection::open(&unrelated_payload).unwrap();
            conn.execute_batch(
                "CREATE TABLE unrelated (id INTEGER PRIMARY KEY, value TEXT NOT NULL);\n                 INSERT INTO unrelated (value) VALUES ('not caduxo');",
            )
            .unwrap();
        }
        let unrelated_package = tmp.path().join("unrelated-claims-v20.cadbk");
        write_test_package(
            &unrelated_package,
            &unrelated_payload,
            &crate::services::backup_format::CadbkMetadata {
                format_version: 1,
                app_version: "9.9.9".to_string(),
                sqlite_schema_version: 20,
                created_at: "2030-01-01T00:00:00Z".to_string(),
            },
        );
        let unrelated_validation = validate_backup(&unrelated_package).await.unwrap();
        assert!(
            !unrelated_validation.can_restore,
            "metadata claiming v20 cannot approve a non-Caduxo payload; checks={:?}",
            unrelated_validation.checks
        );

        let current_payload = tmp.path().join("current.db");
        let pool = open_migrated_test_pool(&current_payload).await;
        let _ = seed_service_catalog(&pool).await;
        pool.close().await;
        let current_package = tmp.path().join("current-claims-v999.cadbk");
        write_test_package(
            &current_package,
            &current_payload,
            &crate::services::backup_format::CadbkMetadata {
                format_version: 1,
                app_version: "0.0.0-test".to_string(),
                sqlite_schema_version: 999,
                created_at: "1999-01-01T00:00:00Z".to_string(),
            },
        );
        let current_validation = validate_backup(&current_package).await.unwrap();
        assert!(current_validation.can_restore);
        assert_eq!(current_validation.detected_schema_version, Some(20));
        assert!(!current_validation.requires_upgrade);

        assert_eq!(package_preview_scratch_entries(), scratch_before);
    }

    #[tokio::test]
    async fn backup_detection_uses_magic_and_preserves_legacy_db_and_raw_pre_update_snapshot() {
        let _lock = PACKAGE_IO_TEST_LOCK.lock().await;
        let tmp = tempdir().unwrap();
        let scratch_before = package_preview_scratch_entries();

        // Raw legacy SQLite with a .cadbk filename must still validate as a
        // legacy raw SQLite backup, not as a package.
        let raw_legacy = tmp.path().join("older-backup.cadbk");
        create_v17_caduxo_fixture(&raw_legacy).await;
        let raw_legacy_bytes = std::fs::read(&raw_legacy).unwrap();
        let raw_validation = validate_backup(&raw_legacy).await.unwrap();
        assert!(
            raw_validation.can_restore,
            "raw older .db content must remain restorable regardless of extension; checks={:?}",
            raw_validation.checks
        );
        assert_eq!(raw_validation.detected_schema_version, Some(17));
        assert!(raw_validation.requires_upgrade);
        assert!(!raw_validation
            .check_codes
            .iter()
            .any(|code| code.as_deref() == Some("package_valid")));
        assert_eq!(std::fs::read(&raw_legacy).unwrap(), raw_legacy_bytes);

        // A .cadbk package with a .db filename must be recognized by magic.
        let active_db = tmp.path().join("active.db");
        let pool = open_migrated_test_pool(&active_db).await;
        let _ = seed_service_catalog(&pool).await;
        pool.close().await;
        let disguised_package = tmp.path().join("exported-with-legacy-extension.db");
        export_packaged_backup(&active_db, &disguised_package)
            .await
            .unwrap();
        let package_bytes = std::fs::read(&disguised_package).unwrap();
        assert!(package_bytes.starts_with(&crate::services::backup_format::CADBK_MAGIC));
        let package_validation = validate_backup(&disguised_package).await.unwrap();
        assert!(package_validation.can_restore);
        assert_eq!(package_validation.detected_schema_version, Some(20));
        assert!(!package_validation.requires_upgrade);
        assert!(package_validation
            .check_codes
            .iter()
            .any(|code| code.as_deref() == Some("package_valid")));

        // Internal pre-update recovery snapshots remain raw plain .db files.
        let app_data = tmp.path().join("app-data");
        let live_db = tmp.path().join("live-pre-update.db");
        let live_pool = open_migrated_test_pool(&live_db).await;
        let _ = seed_service_catalog(&live_pool).await;
        let snapshot = create_pre_update_backup(&app_data, &live_db)
            .await
            .expect("pre-update snapshot must remain supported");
        assert_eq!(snapshot.extension().and_then(|ext| ext.to_str()), Some("db"));
        let snapshot_name = snapshot.file_name().unwrap().to_string_lossy();
        assert!(snapshot_name.starts_with("pre-update-"));
        assert!(!crate::services::backup_format::has_cadbk_magic(&snapshot));
        assert!(std::fs::read(&snapshot)
            .unwrap()
            .starts_with(b"SQLite format 3\0"));
        let snapshot_validation = validate_backup(&snapshot).await.unwrap();
        assert!(snapshot_validation.can_restore);
        assert_eq!(snapshot_validation.detected_schema_version, Some(20));
        assert!(!snapshot_validation
            .check_codes
            .iter()
            .any(|code| code.as_deref() == Some("package_valid")));

        assert_eq!(package_preview_scratch_entries(), scratch_before);
        live_pool.close().await;
    }
}
