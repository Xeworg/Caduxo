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

The tag release workflow below supplies this automatically (and adds the
release-only `createUpdaterArtifacts`/public-key overlay plus signing secrets);
normal branch builds leave it unset so the updater fails closed. For a manual
signed local build with updater artifacts, also use the release overlay and
private-key environment variables described in `docs/releasing.md`. The key is
read through `option_env!("CADUXO_UPDATER_PUBKEY")` (never a private key, never a
frontend-supplied value, and never a manual/fake signature). The feed endpoint
is pinned to:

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
unset, so the feed's announced `version` is not required to be bound to the
signed artifact. The plugin does read a signed version from the minisign
trusted comment field `version:<semver>` when present and rejects a mismatch
against the announced manifest version even with the flag off; it rejects
trusted comments without a version only when `requireSignedVersion` is enabled.
The installed `@tauri-apps/cli` 2.11.4 signer does not record `version:` in the
trusted comment (the bundled config schema also has no `requireSignedVersion`
option), so enabling the flag today would reject every 2.11.4-signed artifact
with `MissingSignedVersion`. Enabling signed-version binding requires upgrading
`@tauri-apps/cli` (and the lockfile) to a CLI release whose signer writes
`version:<semver>` into the trusted comment, verifying a decoded `.sig` trusted
comment contains the exact version, re-signing/re-publishing every release
users can still update from, and then turning on `requireSignedVersion: true`
in a follow-up config/runtime change. This work unit deliberately does not
enable it or mutate `src-tauri/tauri.conf.json` / production runtime code.
`allowDowngrades` remains `false`, dangerous options are not enabled, and the
endpoint stays pinned to HTTPS GitHub.

`src-tauri/tauri.conf.json` contains only a non-secret empty placeholder section
(`plugins.updater = { pubkey: "", endpoints: [] }`) so the official plugin's
config deserializer accepts startup. That placeholder never configures an
endpoint or key; the compile-time environment key and pinned Rust feed remain
the sole authority.

## Signed GitHub Release packaging and updater feed (T8)

The tag workflow in `.github/workflows/build.yml` prepares signed updater
packaging for installed builds. Normal `main` branch pushes continue to run the
unsigned `npm run tauri build` without any signing secrets, generate no updater
artifacts, and keep the committed updater placeholder unchanged. Tag pushes
(`v*`) validate the tag before building and fail fast if any release input is
missing:

1. **Tag/version validation** — `scripts/generate-updater-manifest.mjs
   --check-tag-only --tag "$TAG_NAME" --verify-repo .` requires the tag to be
   `v<semver>` and match `package.json`, `src-tauri/tauri.conf.json`, and the
   `[package] version` in `src-tauri/Cargo.toml`.
2. **Public key (repository variable)** — `vars.CADUXO_UPDATER_PUBKEY` must be
   non-empty and a single base64-encoded minisign public key. It is public, not
   a secret, and is never committed to the repository. The same value is passed
   as the compile-time `CADUXO_UPDATER_PUBKEY` environment variable and into a
   release-only temp overlay config generated by
   `scripts/generate-tauri-release-config.mjs`:
   `{ "bundle": { "createUpdaterArtifacts": true }, "plugins": { "updater":
   { "pubkey": "<CADUXO_UPDATER_PUBKEY>" } } }`. That overlay is passed with
   `tauri build --config <temp path>` only for tag builds; the Tauri CLI checks
   the private key matches it.
3. **Private signing material (secrets only)** —
   `secrets.TAURI_SIGNING_PRIVATE_KEY` and
   `secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD` must both be non-empty. They
   are read only by the signed build step (via Tauri's standard environment
   variables), never printed, and never written into artifacts. The workflow
   requires a non-empty password secret; generate the key with a password.
4. **Expected signed artifacts** — `createUpdaterArtifacts: true` makes Tauri
   sign the built updater bundles:
   - Windows NSIS: `src-tauri/target/release/bundle/nsis/Caduxo_<version>_x64-setup.exe`
     plus its signature file; MSI: `bundle/msi/Caduxo_<version>_x64*.msi` (Tauri
     may add a WiX locale suffix such as `_x64_en-US.msi`) plus its signature
     file. The workflow matches MSI by wildcard and uses the actual basename in
     the manifest URL. The expected signature path is `<artifact>.sig`; the
     workflow also accepts a fallback extension-replaced `<name>.sig` and stages
     it as `<artifact>.sig`.
   - Linux AppImage: `bundle/appimage/Caduxo_<version>_amd64.AppImage` plus
     `.sig`, or the legacy/large updater archive variant
     `Caduxo_<version>_amd64.AppImage.tar.gz` plus `.sig` if the Tauri CLI emits
     that form. The workflow fails closed if no signed AppImage updater artifact
     is produced; deb/rpm packages are not added to the updater feed (installed
     deb/rpm builds therefore find no matching platform key and fail closed
     without an update offer rather than receiving a mismatched installer).
5. **Feed manifest and release assets** — the release job checks out the tag,
   downloads the raw signed artifacts, copies the raw installers and signatures
   into the release asset set alongside the existing tarball/zip, derives
   release notes through `scripts/generate-updater-manifest.mjs --tag-notes`:
   it checks the git tag object type (`git cat-file -t`), uses the tag message
   only for annotated tag objects with non-empty contents, and falls back to
   `Caduxo <tag>` for lightweight tags or empty annotated messages (never the
   pointed commit message). It then runs
   `scripts/generate-updater-manifest.mjs` to write `latest.json` with:
   - `version` (from `v<version>` tag), `notes` (plain text), `pub_date`
     (ISO8601 UTC), and `platforms`:
     - `windows-x86_64-nsis` -> NSIS setup `.exe` URL/signature
     - `windows-x86_64-msi` -> MSI URL/signature
     - `windows-x86_64` -> NSIS setup `.exe` fallback URL/signature (the
       plugin looks up `{os}-{arch}-{installer}` first, then `{os}-{arch}`)
     - `linux-x86_64-appimage` -> signed AppImage (or `.AppImage.tar.gz`)
       URL/signature
   - Each platform object has `signature` (the `.sig` file contents trimmed at
     the edges because plugin 2.12 decodes with strict standard base64, which
     rejects newlines/whitespace) and `url`
     (`https://github.com/<repo>/releases/download/<tag>/<asset>`, always derived
     from validated GitHub repo/tag/asset characters; arbitrary URLs are
     rejected).
   `latest.json` and the raw installers/signatures are uploaded as assets of the
   same GitHub Release, so the pinned
   `https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json`
   endpoint resolves once that release is the repository's latest release.
   See `docs/releasing.md` for maintainer key setup, tagging, and rollback
   guidance.

Limits of this local preparation: no production secrets or repository variable
are configured in this workspace, no signed Tauri build or published GitHub
Release was executed or verified locally, and no native Windows install/relaunch
against a published feed was performed. The workflow and helper scripts are
syntax/test validated with synthetic fixtures only; the first real tag run must
be authorized, inspected (assets and `latest.json`), and followed by an installed
Windows smoke test.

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
T8 prepares the tag workflow and manifest/config scripts but no signed build,
release, or real feed was produced or verified here. The first authorized tag
release and a native Windows installed-build smoke test remain required. No
Rust 1.77.2 full build was verified; release builds need a compatible modern
stable toolchain for the resolved transitive crates. No automatic rollback or
background restore is provided, and no real user database is exercised by these
tests.

Known post-verification advisories (documented scope; no code change): backend
structured errors are localized and install failures include the retained
backup path, but unstructured frontend/IPC errors (for example transport
failures) may display a raw fallback message instead of the localized generic
string. After a post-backup install failure the dialog has no retry action; the
validated snapshot is retained and shown, and a fresh check/retry requires the
next app startup.
