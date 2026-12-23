# In-App Updates and Recovery Backups

Caduxo checks the pinned official GitHub Releases feed once at startup, offers a
new version only after the user explicitly accepts, downloads and verifies the
update through the official Tauri updater, creates a validated SQLite snapshot
immediately before installation, and holds the app database write lock from
that backup through installation. Recovery copies are informational safety
copies: nothing is restored automatically, no rollback runs when installation
or startup fails, and the user chooses whether to restore a snapshot.

## Configuration and release build

The updater is backend-only Rust orchestration using
`tauri-plugin-updater = "=2.12.0"` (Apache-2.0 OR MIT). No
`@tauri-apps/plugin-updater` JavaScript package is installed and no updater
capability is granted in `src-tauri/capabilities/default.json`. The webview
never supplies a download URL, signature, endpoint, bytes, secret, or path to
the backend, and it never receives a download URL, bytes, or signature. The
check command returns only offer metadata (`version`, plain-text `notes`, and
an opaque `offer_id`); `install_update`'s result shape carries the retained
`backup_path`, and on a post-backup install failure the structured error
returns that path so the prompt can show it for recovery. In practice the
success result does not reach the webview: Windows exits inside the official
installer and non-Windows restarts immediately after install.

MSRV note: the plugin itself declares `rust-version = "1.77.2"`, but the
resolved dependency set includes transitive crates that require newer Rust
(for example `reqwest 0.13.5` and `rustls-platform-verifier 0.7.1` declare
Rust 1.85). A full release build must therefore use a compatible modern stable
toolchain; no Rust 1.77.2 build was verified here.

Release builds must provide the Tauri updater public key at **compile time**:

```sh
CADUXO_UPDATER_PUBKEY="<public key string>" npm run tauri build
```

The key is read through `option_env!("CADUXO_UPDATER_PUBKEY")` (never a private
key, never a frontend-supplied value, and never a manual/fake signature). The
feed endpoint is pinned to:

```text
https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json
```

Only that HTTPS `github.com` host and path are accepted. `dangerous_*` updater
options and downgrade/insecure transport flags are not enabled. If the public
key is absent or blank, or the pinned feed cannot be safely validated, the
updater reports unavailable and every check/install fails closed **before** any
network, download, backup, or install call. The app remains fully usable.

Signature verification comes from the official plugin's `Update::download`.
Signed-version limitation: `tauri-plugin-updater 2.12.0` defaults
`requireSignedVersion` to `false`, and the shipped placeholder config leaves it
unset, so the feed's announced `version` is not cryptographically bound to the
signed artifact in this local configuration. `allowDowngrades` remains `false`,
dangerous options are not enabled, and the endpoint stays pinned to HTTPS
GitHub. T8 production release signing must enable signed-version binding
(`requireSignedVersion: true` or equivalent) and sign artifacts with a CLI that
records the signed version, or explicitly document why that protection is
unavailable/verified another way; this work does not enable signed-version
binding.

`src-tauri/tauri.conf.json` contains only a non-secret empty placeholder section
(`plugins.updater = { pubkey: "", endpoints: [] }`) so the official plugin's
config deserializer accepts startup. That placeholder never configures an
endpoint or key; the compile-time environment key and pinned Rust feed remain
the sole authority.

T8 supplies the real release signing key/secret and publishes the signed
GitHub Release feed/artifacts. Those production secrets and release assets are
not configured by this work unit.

## Startup check and user consent

1. The frontend runs one startup check, with no periodic poll and no automatic
   download.
2. The backend validates configuration, checks the pinned feed, and stores the
   pending official update in managed state. The command returns only offer
   metadata (`version`, plain-text release `notes`, and an opaque backend-held
   `offer_id`) or none.
3. The prompt renders the offered version and release notes as plain text and
   offers **Update now** and **Later**. Declining performs no download, backup,
   or install.
4. If there is no update, the startup check fails, or configuration is
   unavailable, the failure is logged and no prompt is shown (no blocking
   error or unhandled rejection).
5. No auto-update preference is persisted.

## Install flow and ordering

The install command accepts only the opaque `offerId` for the currently
held offer. Missing, mismatched, stale, already-consumed/replayed ids and
concurrent in-flight attempts are rejected. After explicit consent:

1. The backend downloads the update package through the official
   `Update::download` API. The official plugin completes signature
   verification before returning any bytes; unverified bytes are never eligible
   for installation.
2. Only after verified bytes exist, the backend acquires the exclusive
   `AppState.pool` mutex (the same lock every app command uses) and keeps that
   guard continuously held from immediately before the snapshot through the
   completion of `Update::install`.
3. Immediately before installation, it calls the existing T6 seam
   `services::backup_restore::create_pre_update_backup(&app_data_dir, &state.db_path)`.
4. If the backup fails, the update is aborted with no install, the lock is
   released, and the active database and older backups remain untouched.
5. If installation fails, the validated snapshot is retained untouched and its
   path is returned/shown to the user for recovery. The app never deletes or
   overwrites that snapshot and never auto-restores or rolls back.
6. On Windows, a successful official installer exits/relaunches the app and
   installs the update. On non-Windows, the backend drops the database guard
   after `install` completes and restarts the app through Tauri.

All failure states release the database lock and leave the app usable. A
consumed/failed offer id cannot be replayed; a later retry uses a fresh check
and a new opaque offer id (in the current UI this happens on the next app
startup; there is no in-dialog retry after a post-backup install failure). The
webview never supplies URL, signature, endpoint, bytes, path, or secret to the
backend; it receives only offer metadata plus the retained backup path on
install failure (structured error) and in the install result shape. No
unverified executable is launched.

## Where snapshots live

Snapshots are written under the application-controlled data root in a fixed
subdirectory:

| Platform | App data root | Snapshot directory |
| --- | --- | --- |
| Linux | `~/.local/share/com.caduxo.app/` | `~/.local/share/com.caduxo.app/pre-update-backups/` |
| Windows | `%APPDATA%\com.caduxo.app\` | `%APPDATA%\com.caduxo.app\pre-update-backups\` |

Each attempt creates a new file named `pre-update-<timestamp>-<uuid>.db`. The
directory and filename are chosen internally from trusted application data
input; release names, user paths, or caller-supplied filenames are never used.
Existing backups are not overwritten or pruned, and failed attempts remove only
the unique partial file created by that attempt.

## Snapshot seam

The backend seam is in `services::backup_restore`:

```rust
pub const PRE_UPDATE_BACKUP_DIR: &str = "pre-update-backups";
pub fn pre_update_backup_dir(app_data_dir: &Path) -> PathBuf;
pub async fn create_pre_update_backup(
    app_data_dir: &Path,
    active_db_path: &Path,
) -> Result<PathBuf, AppError>;
```

`create_pre_update_backup` reuses the existing `export_backup` (`VACUUM INTO`)
path for WAL-consistent snapshots and validates the result with
`validate_backup` before returning the actual `PathBuf`. It never modifies the
active database, runs migrations, restores automatically, or deletes previous
backups. Caduxo calls it only after explicit consent and successful download
and signature verification, immediately before install, while the app pool
write lock is held.

## Recovering a database

1. Locate the newest `pre-update-*.db` file in the snapshot directory above (an
   install-failure prompt also shows the retained path). It reflects committed
   data at the moment just before the update, including pages that were still
   in the SQLite WAL.
2. Close Caduxo and start a Caduxo build whose Backup & Restore screen is usable
   (normally the previous working version).
3. Open Backup & Restore, choose that snapshot file, review validation, and
   confirm the restore as the user.
4. Do not copy a snapshot over a live `caduxo.db` while Caduxo is running.

## Scope and limits

The backend orchestration is tested with injected updater/installer/backup
seams plus real temporary SQLite snapshot/quiescence integration tests, and the
frontend update controller/transport/UI copy has Node behavior tests. The local
environment does **not** verify a production signing key, a published GitHub
Release feed, signed-version binding, or native Windows installation/relaunch;
those depend on T8's release packaging/signing setup and a native Windows
verification pass. No Rust 1.77.2 full build was verified; release builds need
a compatible modern stable toolchain for the resolved transitive crates. No
automatic rollback or background restore is provided, and no real user database
is exercised by these tests.

Known post-verification advisories (documented scope; no code change): backend
structured errors are localized and install failures include the retained
backup path, but unstructured frontend/IPC errors (for example transport
failures) may display a raw fallback message instead of the localized generic
string. After a post-backup install failure the dialog has no retry action; the
validated snapshot is retained and shown, and a fresh check/retry requires the
next app startup.
