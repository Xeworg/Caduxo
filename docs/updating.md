# Update Recovery Backups

Caduxo creates a validated, point-in-time SQLite snapshot before an in-app update installs a new version. Recovery copies are informational safety copies: nothing is restored automatically, no rollback runs when installation or startup fails, and the user chooses whether to restore a snapshot.

## Quick path

1. The user accepts an update offer after the update package has been downloaded and verified.
2. T7 calls the backend backup seam immediately before installation starts.
3. If the backup fails, abort the update and leave the application and database untouched.
4. If installation fails or the new version cannot use the database, keep the snapshot and use the existing Backup & Restore workflow to restore the chosen copy.

## Where snapshots live

Snapshots are written under the application-controlled data root in a fixed subdirectory:

| Platform | App data root | Snapshot directory |
| --- | --- | --- |
| Linux | `~/.local/share/com.caduxo.app/` | `~/.local/share/com.caduxo.app/pre-update-backups/` |
| Windows | `%APPDATA%\com.caduxo.app\` | `%APPDATA%\com.caduxo.app\pre-update-backups\` |

Each attempt creates a new file named `pre-update-<timestamp>-<uuid>.db`. The directory and filename are chosen internally from trusted application data input; release names, user paths, or caller-supplied filenames are never used. Existing backups are not overwritten or pruned, and failed attempts remove only the unique partial file created by that attempt.

## Update installer contract (T7)

The backend seam is in `services::backup_restore`:

```rust
pub const PRE_UPDATE_BACKUP_DIR: &str = "pre-update-backups";
pub fn pre_update_backup_dir(app_data_dir: &Path) -> PathBuf;
pub async fn create_pre_update_backup(
    app_data_dir: &Path,
    active_db_path: &Path,
) -> Result<PathBuf, AppError>;
```

`create_pre_update_backup` reuses the existing `export_backup` (`VACUUM INTO`) path for WAL-consistent snapshots and validates the result with `validate_backup` before returning the actual `PathBuf`. It never modifies the active database, runs migrations, restores automatically, or deletes previous backups.

T7 must:

- Call the seam only after explicit user consent and after the update download and verification succeed.
- Call it immediately before installing. If it returns an error, abort the update and leave the application and database untouched.
- Retain the returned snapshot after a failed installation; do not discard it as part of error handling.
- Confirm that application database writes stay quiescent from backup through installation, and never launch an unverified executable. This quiescence and launch boundary belongs to T7, not this SQLite backup seam.

## Recovering a database

1. Locate the newest `pre-update-*.db` file in the snapshot directory above. It reflects committed data at the moment just before the update, including pages that were still in the SQLite WAL.
2. Close Caduxo and start a Caduxo build whose Backup & Restore screen is usable (normally the previous working version).
3. Open Backup & Restore, choose that snapshot file, review validation, and confirm the restore as the user.
4. Do not copy a snapshot over a live `caduxo.db` while Caduxo is running.

## Scope and limits

This seam covers snapshot creation and validation only. HTTP update checks, download verification, installer replacement/relaunch, UI, and write-quiescence enforcement are T7 responsibilities. No automatic rollback or background restore is provided, and no Windows installation or real user database is exercised by the SQLite-only seam tests.
