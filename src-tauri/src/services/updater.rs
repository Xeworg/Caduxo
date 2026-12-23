//! In-app GitHub updater orchestration (T7 / S6 + S7).
//!
//! Security and lifecycle boundaries owned by this service:
//! - The trusted update public key comes only from the compile-time
//!   `CADUXO_UPDATER_PUBKEY` environment variable and must be non-empty.
//! - The release feed is pinned to the fixed HTTPS GitHub Releases URL; the
//!   webview never supplies endpoints, URLs, signatures, bytes, or paths.
//! - Configuration is validated before any engine/network/download/backup or
//!   install call. Missing or blank configuration fails closed as unavailable.
//! - `check_for_update` only checks and stores the pending official update; it
//!   never downloads, backs up, or installs.
//! - `install_update` accepts only the matching opaque backend-held offer id,
//!   rejects unknown/stale/replayed ids and concurrent attempts, downloads and
//!   verifies through the official updater API, then holds the exclusive app
//!   database pool lock from immediately before the validated pre-update backup
//!   through the completion of `install`.
//! - Download/signature failure leaves backup/install untouched. Backup failure
//!   aborts before install. Install failure keeps the validated snapshot and
//!   returns its path; nothing is auto-restored or rolled back.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StateMutex};

use thiserror::Error;
use tokio::sync::Mutex as AsyncMutex;
use tauri_plugin_updater::{Update, UpdaterExt};
use uuid::Uuid;

use crate::db::DbPool;
use crate::dto::updater::UpdateOffer;
use crate::services::backup_restore::create_pre_update_backup;

/// Pinned official release feed hosted by the Caduxo GitHub repository.
pub const UPDATE_FEED_URL: &str =
    "https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json";

/// Trusted updater configuration after compile-time validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedUpdaterConfig {
    pub endpoint: tauri::Url,
    pub pubkey: String,
}

/// Service-level updater failures. Detailed diagnostics stay in logs; the
/// command boundary maps these to localized user-safe messages.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum UpdaterError {
    #[error("updater unavailable")]
    Unavailable,
    #[error("update check failed: {0}")]
    CheckFailed(String),
    #[error("update offer is invalid or already used")]
    InvalidOffer,
    #[error("an update is already in progress")]
    Busy,
    #[error("update download failed: {0}")]
    DownloadFailed(String),
    #[error("pre-update backup failed: {0}")]
    BackupFailed(String),
    #[error("update install failed: {detail}")]
    InstallFailed {
        backup_path: PathBuf,
        detail: String,
    },
}

/// Result of a successful install orchestration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub backup_path: PathBuf,
}

/// Authoritative paths and write-quiescence lock used for install.
#[derive(Clone)]
pub struct UpdateInstallContext {
    pub pool: Arc<AsyncMutex<DbPool>>,
    pub app_data_dir: PathBuf,
    pub db_path: PathBuf,
}

/// A checked official release, holding the plugin-native update handle.
pub struct CheckedUpdate<H> {
    pub version: String,
    pub notes: Option<String>,
    pub handle: H,
}

/// Injectable updater engine boundary. Production wraps the official plugin;
/// tests substitute a fake that records ordering/failures without network.
#[allow(async_fn_in_trait)]
pub trait UpdateEngine: Send + Sync + 'static {
    type Handle: Send + Sync + 'static;

    async fn check(
        &self,
        config: &TrustedUpdaterConfig,
    ) -> Result<Option<CheckedUpdate<Self::Handle>>, String>;

    async fn download(&self, handle: &Self::Handle) -> Result<Vec<u8>, String>;

    async fn install(&self, handle: &Self::Handle, bytes: &[u8]) -> Result<(), String>;
}

/// Injectable pre-update backup seam. Production reuses the T6
/// `create_pre_update_backup` path unchanged.
#[allow(async_fn_in_trait)]
pub trait PreUpdateBackup: Send + Sync + 'static {
    async fn create(
        &self,
        app_data_dir: &Path,
        active_db_path: &Path,
    ) -> Result<PathBuf, String>;
}

/// Resolves and validates the compile-time updater configuration.
///
/// Fails closed for a missing/blank public key or any endpoint other than the
/// pinned HTTPS GitHub release feed.
pub fn resolve_trusted_config(
    pubkey: Option<&str>,
    endpoint: &str,
) -> Result<TrustedUpdaterConfig, UpdaterError> {
    let Some(raw_pubkey) = pubkey else {
        return Err(UpdaterError::Unavailable);
    };
    let pubkey = raw_pubkey.trim();
    if pubkey.is_empty() || endpoint != UPDATE_FEED_URL {
        return Err(UpdaterError::Unavailable);
    }

    let parsed = tauri::Url::parse(endpoint).map_err(|_| UpdaterError::Unavailable)?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("github.com")
        || parsed.path() != "/Xeworg/Caduxo/releases/latest/download/latest.json"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(UpdaterError::Unavailable);
    }

    Ok(TrustedUpdaterConfig {
        endpoint: parsed,
        pubkey: pubkey.to_string(),
    })
}

/// Loads the trusted public key from the compile-time environment only.
pub fn trusted_updater_config_from_env() -> Result<TrustedUpdaterConfig, UpdaterError> {
    resolve_trusted_config(option_env!("CADUXO_UPDATER_PUBKEY"), UPDATE_FEED_URL)
}

/// Production engine backed by the official `tauri-plugin-updater` plugin.
pub struct OfficialUpdateEngine {
    app: tauri::AppHandle,
}

impl OfficialUpdateEngine {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }
}

impl UpdateEngine for OfficialUpdateEngine {
    type Handle = Update;

    async fn check(
        &self,
        config: &TrustedUpdaterConfig,
    ) -> Result<Option<CheckedUpdate<Update>>, String> {
        // Defence in depth: even a directly constructed engine rejects a
        // missing/blank key or non-pinned endpoint before touching the network.
        let validated = resolve_trusted_config(Some(&config.pubkey), config.endpoint.as_str())
            .map_err(|_| "updater configuration rejected before network check".to_string())?;
        let updater = self
            .app
            .updater_builder()
            .endpoints(vec![validated.endpoint.clone()])
            .map_err(|error| error.to_string())?
            .pubkey(validated.pubkey.clone())
            .build()
            .map_err(|error| error.to_string())?;

        let found = updater.check().await.map_err(|error| error.to_string())?;
        Ok(found.map(|update| CheckedUpdate {
            version: update.version.clone(),
            notes: update.body.clone(),
            handle: update,
        }))
    }

    async fn download(&self, handle: &Update) -> Result<Vec<u8>, String> {
        // Official API downloads and verifies the signature before returning
        // bytes; the caller never sees or launches unverified data.
        handle
            .download(|_, _| {}, || {})
            .await
            .map_err(|error| error.to_string())
    }

    async fn install(&self, handle: &Update, bytes: &[u8]) -> Result<(), String> {
        handle
            .install(bytes)
            .map_err(|error| error.to_string())
    }
}

/// Production pre-update backup implementation reusing T6's validated SQLite
/// snapshot seam unchanged.
pub struct SqlitePreUpdateBackup;

impl PreUpdateBackup for SqlitePreUpdateBackup {
    async fn create(
        &self,
        app_data_dir: &Path,
        active_db_path: &Path,
    ) -> Result<PathBuf, String> {
        create_pre_update_backup(app_data_dir, active_db_path)
            .await
            .map_err(|error| error.to_string())
    }
}

struct PendingOffer<H> {
    offer: UpdateOffer,
    handle: H,
}

struct PendingState<H> {
    pending: Option<PendingOffer<H>>,
    installing: bool,
}

/// Resets the in-flight flag even if an install future finishes with an error
/// or is dropped by task cancellation.
struct InFlightGuard<'a, H> {
    state: &'a StateMutex<PendingState<H>>,
}

impl<H> Drop for InFlightGuard<'_, H> {
    fn drop(&mut self) {
        match self.state.lock() {
            Ok(mut state) => state.installing = false,
            Err(poisoned) => poisoned.into_inner().installing = false,
        }
    }
}

/// Backend updater service storing the pending official update in managed
/// state between the startup check and explicit install consent.
pub struct UpdaterService<E: UpdateEngine, B: PreUpdateBackup> {
    engine: E,
    backup: B,
    config: Option<TrustedUpdaterConfig>,
    state: StateMutex<PendingState<E::Handle>>,
}

impl<E: UpdateEngine, B: PreUpdateBackup> UpdaterService<E, B> {
    pub fn new(engine: E, backup: B, config: Option<TrustedUpdaterConfig>) -> Self {
        Self {
            engine,
            backup,
            config,
            state: StateMutex::new(PendingState {
                pending: None,
                installing: false,
            }),
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, PendingState<E::Handle>> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Checks the pinned feed and stores the pending official update. Returns
    /// only metadata + an opaque offer id; never downloads or backs up.
    pub async fn check_for_update(&self) -> Result<Option<UpdateOffer>, UpdaterError> {
        {
            let state = self.lock_state();
            if state.installing {
                return Err(UpdaterError::Busy);
            }
        }

        let Some(config) = self.config.as_ref() else {
            tracing::warn!(
                "In-app updater unavailable: missing or blank compile-time public key or invalid feed"
            );
            return Err(UpdaterError::Unavailable);
        };

        let checked = match self.engine.check(config).await {
            Ok(checked) => checked,
            Err(detail) => {
                tracing::warn!(error = %detail, "Update check failed");
                return Err(UpdaterError::CheckFailed(detail));
            }
        };

        let mut state = self.lock_state();
        if state.installing {
            return Err(UpdaterError::Busy);
        }
        let Some(found) = checked else {
            state.pending = None;
            return Ok(None);
        };

        let offer = UpdateOffer {
            offer_id: Uuid::new_v4().to_string(),
            version: found.version,
            notes: found.notes,
        };
        tracing::info!(version = %offer.version, "Update available");
        state.pending = Some(PendingOffer {
            offer: offer.clone(),
            handle: found.handle,
        });
        Ok(Some(offer))
    }

    /// Downloads/verifies and installs only the matching backend-held offer.
    pub async fn install_update(
        &self,
        offer_id: &str,
        ctx: UpdateInstallContext,
    ) -> Result<InstallOutcome, UpdaterError> {
        if self.config.is_none() {
            tracing::warn!("In-app updater unavailable before install");
            return Err(UpdaterError::Unavailable);
        }

        let pending = {
            let mut state = self.lock_state();
            if state.installing {
                return Err(UpdaterError::Busy);
            }
            let matches = !offer_id.trim().is_empty()
                && state
                    .pending
                    .as_ref()
                    .map(|pending| pending.offer.offer_id == offer_id)
                    .unwrap_or(false);
            if !matches {
                return Err(UpdaterError::InvalidOffer);
            }
            let pending = state
                .pending
                .take()
                .expect("pending offer checked above");
            state.installing = true;
            pending
        };
        let _in_flight = InFlightGuard {
            state: &self.state,
        };

        self.install_taken(pending, ctx).await
    }

    async fn install_taken(
        &self,
        pending: PendingOffer<E::Handle>,
        ctx: UpdateInstallContext,
    ) -> Result<InstallOutcome, UpdaterError> {
        // 1. Download and verify before acquiring DB quiescence or backing up.
        let bytes = match self.engine.download(&pending.handle).await {
            Ok(bytes) => bytes,
            Err(detail) => {
                tracing::warn!(error = %detail, "Update download or signature verification failed");
                return Err(UpdaterError::DownloadFailed(detail));
            }
        };
        tracing::info!(bytes = bytes.len(), "Update package downloaded and verified");

        // 2. Acquire the same exclusive pool mutex every app command uses and
        //    hold it continuously from immediately before backup through the
        //    completion of install.
        let guard = ctx.pool.lock().await;

        // 3. Validate and create the pre-update snapshot immediately before
        //    install. Failure aborts with no install and releases the guard.
        let backup_path = match self
            .backup
            .create(&ctx.app_data_dir, &ctx.db_path)
            .await
        {
            Ok(path) => path,
            Err(detail) => {
                tracing::error!(error = %detail, "Pre-update backup failed; aborting update");
                return Err(UpdaterError::BackupFailed(detail));
            }
        };

        // 4. Install only the verified bytes. The lock stays held until install
        //    returns; failures retain the snapshot and never auto-restore.
        match self.engine.install(&pending.handle, &bytes).await {
            Ok(()) => {
                drop(guard);
                tracing::info!(
                    backup = %backup_path.display(),
                    version = %pending.offer.version,
                    "Update installed successfully"
                );
                Ok(InstallOutcome { backup_path })
            }
            Err(detail) => {
                drop(guard);
                tracing::error!(
                    error = %detail,
                    backup = %backup_path.display(),
                    version = %pending.offer.version,
                    "Update installation failed; pre-update backup retained"
                );
                Err(UpdaterError::InstallFailed {
                    backup_path,
                    detail,
                })
            }
        }
    }
}

/// Concrete production service type registered with Tauri managed state.
pub type OfficialUpdaterService = UpdaterService<OfficialUpdateEngine, SqlitePreUpdateBackup>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{open_pool, run_migrations, DbPool};
    use crate::dto::stores::StoreCreate;
    use crate::services::backup_restore::{
        create_pre_update_backup, pre_update_backup_dir, validate_backup,
    };
    use crate::services::stores::{create_store, list_stores};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tempfile::tempdir;
    use tokio::sync::{oneshot, Mutex as AsyncMutex};

    type Events = Arc<Mutex<Vec<&'static str>>>;

    #[derive(Default)]
    struct FakeCounters {
        check: AtomicUsize,
        download: AtomicUsize,
        install: AtomicUsize,
    }

    impl FakeCounters {
        fn check(&self) -> usize {
            self.check.load(Ordering::SeqCst)
        }
        fn download(&self) -> usize {
            self.download.load(Ordering::SeqCst)
        }
        fn install(&self) -> usize {
            self.install.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct FakeGates {
        download: Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>,
        install: Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>,
    }

    type CheckReply = Result<Option<(String, Option<String>)>, String>;

    struct FakeControls {
        check_result: Mutex<CheckReply>,
        download_result: Mutex<Result<Vec<u8>, String>>,
        install_result: Mutex<Result<(), String>>,
        gates: Mutex<FakeGates>,
        seen_pubkeys: Mutex<Vec<String>>,
    }

    impl FakeControls {
        fn new(check_result: CheckReply) -> Self {
            Self {
                check_result: Mutex::new(check_result),
                download_result: Mutex::new(Ok(vec![1, 2, 3, 4])),
                install_result: Mutex::new(Ok(())),
                gates: Mutex::new(FakeGates::default()),
                seen_pubkeys: Mutex::new(Vec::new()),
            }
        }

        fn set_check_result(&self, result: CheckReply) {
            *self.check_result.lock().unwrap() = result;
        }

        fn set_download_error(&self, detail: &str) {
            *self.download_result.lock().unwrap() = Err(detail.to_string());
        }

        fn set_install_result(&self, result: Result<(), String>) {
            *self.install_result.lock().unwrap() = result;
        }

        fn set_install_gate(
            &self,
            started: oneshot::Sender<()>,
            release: oneshot::Receiver<()>,
        ) {
            self.gates.lock().unwrap().install = Some((started, release));
        }

        fn seen_pubkeys(&self) -> Vec<String> {
            self.seen_pubkeys.lock().unwrap().clone()
        }
    }

    struct LockProbe {
        pool: Arc<AsyncMutex<DbPool>>,
        expect_held: bool,
        label: &'static str,
    }

    impl LockProbe {
        fn new(pool: &Arc<AsyncMutex<DbPool>>, expect_held: bool, label: &'static str) -> Self {
            Self {
                pool: Arc::clone(pool),
                expect_held,
                label,
            }
        }

        fn check(&self) {
            let held = match self.pool.try_lock() {
                Ok(guard) => {
                    drop(guard);
                    false
                }
                Err(_) => true,
            };
            assert_eq!(
                held, self.expect_held,
                "{}: expected pool lock held={}, got {}",
                self.label, self.expect_held, held
            );
        }
    }

    struct FakeEngine {
        counters: Arc<FakeCounters>,
        controls: Arc<FakeControls>,
        events: Events,
        download_probe: Option<LockProbe>,
        install_probe: Option<LockProbe>,
    }

    impl FakeEngine {
        fn new(check_result: CheckReply) -> Self {
            Self {
                counters: Arc::new(FakeCounters::default()),
                controls: Arc::new(FakeControls::new(check_result)),
                events: Arc::new(Mutex::new(Vec::new())),
                download_probe: None,
                install_probe: None,
            }
        }

        fn with_offer(version: &str, notes: Option<&str>) -> Self {
            Self::new(Ok(Some((
                version.to_string(),
                notes.map(str::to_string),
            ))))
        }

        fn counters(&self) -> Arc<FakeCounters> {
            Arc::clone(&self.counters)
        }

        fn controls(&self) -> Arc<FakeControls> {
            Arc::clone(&self.controls)
        }

        fn events(&self) -> Events {
            Arc::clone(&self.events)
        }

        fn with_download_probe(mut self, probe: LockProbe) -> Self {
            self.download_probe = Some(probe);
            self
        }

        fn with_install_probe(mut self, probe: LockProbe) -> Self {
            self.install_probe = Some(probe);
            self
        }
    }

    impl UpdateEngine for FakeEngine {
        type Handle = String;

        async fn check(
            &self,
            config: &TrustedUpdaterConfig,
        ) -> Result<Option<CheckedUpdate<String>>, String> {
            self.counters.check.fetch_add(1, Ordering::SeqCst);
            self.controls
                .seen_pubkeys
                .lock()
                .unwrap()
                .push(config.pubkey.clone());
            assert_eq!(
                config.endpoint.as_str(),
                UPDATE_FEED_URL,
                "engine must only receive the fixed HTTPS GitHub feed"
            );
            let reply = self.controls.check_result.lock().unwrap().clone();
            reply.map(|maybe| {
                maybe.map(|(version, notes)| CheckedUpdate {
                    handle: version.clone(),
                    version,
                    notes,
                })
            })
        }

        async fn download(&self, _handle: &String) -> Result<Vec<u8>, String> {
            if let Some(probe) = &self.download_probe {
                probe.check();
            }
            self.counters.download.fetch_add(1, Ordering::SeqCst);
            let gate = self.controls.gates.lock().unwrap().download.take();
            let result = self.controls.download_result.lock().unwrap().clone();
            if let Some((started, release)) = gate {
                let _ = started.send(());
                let _ = release.await;
            }
            match result {
                Ok(bytes) => {
                    self.events.lock().unwrap().push("download");
                    Ok(bytes)
                }
                Err(detail) => Err(detail),
            }
        }

        async fn install(&self, _handle: &String, bytes: &[u8]) -> Result<(), String> {
            if let Some(probe) = &self.install_probe {
                probe.check();
            }
            self.counters.install.fetch_add(1, Ordering::SeqCst);
            let gate = self.controls.gates.lock().unwrap().install.take();
            let result = self.controls.install_result.lock().unwrap().clone();
            self.events.lock().unwrap().push("install");
            if let Some((started, release)) = gate {
                let _ = started.send(());
                let _ = release.await;
            }
            assert!(
                !bytes.is_empty(),
                "install must receive only downloaded verified bytes"
            );
            result
        }
    }

    struct FakeBackup {
        events: Events,
        result: Result<PathBuf, String>,
        calls: Arc<AtomicUsize>,
        probe: Option<LockProbe>,
    }

    impl FakeBackup {
        fn new(events: Events, result: Result<PathBuf, String>) -> Self {
            Self {
                events,
                result,
                calls: Arc::new(AtomicUsize::new(0)),
                probe: None,
            }
        }

        fn calls(&self) -> Arc<AtomicUsize> {
            Arc::clone(&self.calls)
        }
    }

    impl PreUpdateBackup for FakeBackup {
        async fn create(
            &self,
            _app_data_dir: &Path,
            _active_db_path: &Path,
        ) -> Result<PathBuf, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(probe) = &self.probe {
                probe.check();
            }
            self.events.lock().unwrap().push("backup");
            self.result.clone()
        }
    }

    struct RecordingRealBackup {
        events: Events,
        calls: Arc<AtomicUsize>,
        probe: Option<LockProbe>,
    }

    impl RecordingRealBackup {
        fn new(events: Events, probe: Option<LockProbe>) -> Self {
            Self {
                events,
                calls: Arc::new(AtomicUsize::new(0)),
                probe,
            }
        }

        fn calls(&self) -> Arc<AtomicUsize> {
            Arc::clone(&self.calls)
        }
    }

    impl PreUpdateBackup for RecordingRealBackup {
        async fn create(
            &self,
            app_data_dir: &Path,
            active_db_path: &Path,
        ) -> Result<PathBuf, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(probe) = &self.probe {
                probe.check();
            }
            let result = create_pre_update_backup(app_data_dir, active_db_path)
                .await
                .map_err(|error| error.to_string());
            if result.is_ok() {
                self.events.lock().unwrap().push("backup");
            }
            result
        }
    }

    fn valid_config() -> TrustedUpdaterConfig {
        resolve_trusted_config(Some("TEST_ONLY_PUBLIC_KEY"), UPDATE_FEED_URL)
            .expect("fixed feed config must validate")
    }

    fn context(
        pool: Arc<AsyncMutex<DbPool>>,
        app_data_dir: &Path,
        active_db: &Path,
    ) -> UpdateInstallContext {
        UpdateInstallContext {
            pool,
            app_data_dir: app_data_dir.to_path_buf(),
            db_path: active_db.to_path_buf(),
        }
    }

    async fn migrated_db(tmp: &tempfile::TempDir) -> (PathBuf, PathBuf, Arc<AsyncMutex<DbPool>>) {
        let app_data = tmp.path().join("app-data");
        std::fs::create_dir_all(&app_data).unwrap();
        let db_path = tmp.path().join("caduxo.db");
        let pool = open_pool(&db_path).await.unwrap();
        run_migrations(&pool).await.unwrap();
        create_store(
            &pool,
            StoreCreate {
                name: "Update test store".to_string(),
                code: None,
                notes: None,
            },
        )
        .await
        .unwrap();
        (app_data, db_path, Arc::new(AsyncMutex::new(pool)))
    }

    async fn simple_pool(tmp: &Path) -> (PathBuf, Arc<AsyncMutex<DbPool>>) {
        let db_path = tmp.join("simple.db");
        let pool = open_pool(&db_path).await.unwrap();
        (db_path, Arc::new(AsyncMutex::new(pool)))
    }

    fn assert_counts(counters: &FakeCounters, check: usize, download: usize, install: usize) {
        assert_eq!(counters.check(), check, "check call count");
        assert_eq!(counters.download(), download, "download call count");
        assert_eq!(counters.install(), install, "install call count");
    }

    #[tokio::test]
    async fn unconfigured_or_blank_pubkey_blocks_check_and_install_with_zero_calls() {
        for pubkey in [None, Some(""), Some("   \t\n")] {
            assert!(
                resolve_trusted_config(pubkey, UPDATE_FEED_URL).is_err(),
                "blank or missing pubkey must fail closed: {pubkey:?}"
            );
        }

        let tmp = tempdir().unwrap();
        let (db_path, pool) = simple_pool(tmp.path()).await;
        let app_data = tmp.path().join("app-data");
        let ctx = context(pool, &app_data, &db_path);

        let engine = FakeEngine::with_offer("9.9.9", Some("notes"));
        let counters = engine.counters();
        let events = engine.events();
        let backup = FakeBackup::new(events, Ok(tmp.path().join("unused.db")));
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, None);

        assert_eq!(
            service.check_for_update().await.unwrap_err(),
            UpdaterError::Unavailable
        );
        assert_eq!(
            service
                .install_update("unused-offer", ctx.clone())
                .await
                .unwrap_err(),
            UpdaterError::Unavailable
        );
        assert_counts(&counters, 0, 0, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn fixed_endpoint_and_compile_time_pubkey_config_fail_closed() {
        assert_eq!(
            UPDATE_FEED_URL,
            "https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json"
        );

        let parsed = resolve_trusted_config(Some(" TEST_KEY "), UPDATE_FEED_URL).unwrap();
        assert_eq!(parsed.pubkey, "TEST_KEY");
        assert_eq!(parsed.endpoint.scheme(), "https");
        assert_eq!(parsed.endpoint.host_str(), Some("github.com"));
        assert_eq!(
            parsed.endpoint.path(),
            "/Xeworg/Caduxo/releases/latest/download/latest.json"
        );

        for bad in [
            "http://github.com/Xeworg/Caduxo/releases/latest/download/latest.json",
            "https://evil.example/Xeworg/Caduxo/releases/latest/download/latest.json",
            "https://github.com/Xeworg/OtherRepo/releases/latest/download/latest.json",
            "https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json?redirect=1",
            "https://github.com/Xeworg/Caduxo/releases/latest/download/latest.json#frag",
            "https://user@github.com/Xeworg/Caduxo/releases/latest/download/latest.json",
        ] {
            assert!(
                resolve_trusted_config(Some("TEST_KEY"), bad).is_err(),
                "must reject non-canonical endpoint {bad}"
            );
        }

        let env_key = option_env!("CADUXO_UPDATER_PUBKEY");
        let expected_valid = env_key.map(|k| !k.trim().is_empty()).unwrap_or(false);
        assert_eq!(
            trusted_updater_config_from_env().is_ok(),
            expected_valid,
            "compile-time env key alone decides updater configuration availability"
        );
    }

    #[tokio::test]
    async fn check_returns_metadata_only_without_download_backup_install() {
        let tmp = tempdir().unwrap();
        let (db_path, pool) = simple_pool(tmp.path()).await;
        let app_data = tmp.path().join("app-data");
        let _ctx = context(pool, &app_data, &db_path);

        let engine = FakeEngine::with_offer("1.2.3", Some("Fixes <b>bold</b> & notes"));
        let counters = engine.counters();
        let controls = engine.controls();
        let events = engine.events();
        let backup = FakeBackup::new(events, Ok(tmp.path().join("snapshot.db")));
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, Some(valid_config()));

        let offer = service
            .check_for_update()
            .await
            .expect("check must succeed")
            .expect("offer expected");
        assert_eq!(offer.version, "1.2.3");
        assert_eq!(offer.notes.as_deref(), Some("Fixes <b>bold</b> & notes"));
        assert!(!offer.offer_id.trim().is_empty());

        assert_counts(&counters, 1, 0, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);
        assert_eq!(controls.seen_pubkeys(), vec!["TEST_ONLY_PUBLIC_KEY".to_string()]);

        let json = serde_json::to_value(&offer).unwrap();
        let map = json.as_object().unwrap();
        assert_eq!(map.len(), 3, "offer exposes only version, notes, opaque id");
        assert!(map.contains_key("offerId"));
        assert!(map.contains_key("version"));
        assert!(map.contains_key("notes"));
        for forbidden in ["url", "signature", "path", "bytes", "endpoint", "pubkey"] {
            assert!(!map.contains_key(forbidden), "offer must not expose {forbidden}");
        }
    }

    #[tokio::test]
    async fn check_without_update_and_check_failure_perform_no_download() {
        let tmp = tempdir().unwrap();
        let engine = FakeEngine::new(Ok(None));
        let counters = engine.counters();
        let controls = engine.controls();
        let backup = FakeBackup::new(engine.events(), Ok(tmp.path().join("snapshot.db")));
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, Some(valid_config()));

        assert_eq!(service.check_for_update().await.unwrap(), None);
        assert_counts(&counters, 1, 0, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);

        controls.set_check_result(Err("feed unavailable".to_string()));
        match service.check_for_update().await.unwrap_err() {
            UpdaterError::CheckFailed(detail) => assert!(detail.contains("feed unavailable")),
            other => panic!("expected CheckFailed, got {other:?}"),
        }
        assert_counts(&counters, 2, 0, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);

        controls.set_check_result(Ok(Some(("5.0.0".to_string(), None))));
        let offer = service
            .check_for_update()
            .await
            .expect("later check can recover")
            .expect("offer expected");
        assert_eq!(offer.version, "5.0.0");
        assert_counts(&counters, 3, 0, 0);
    }

    #[tokio::test]
    async fn install_rejects_missing_mismatched_and_replayed_offer_ids() {
        let tmp = tempdir().unwrap();
        let (app_data, db_path, pool) = migrated_db(&tmp).await;
        let ctx = context(pool, &app_data, &db_path);

        let engine = FakeEngine::with_offer("1.2.3", None);
        let counters = engine.counters();
        let backup = FakeBackup::new(engine.events(), Ok(tmp.path().join("snapshot.db")));
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, Some(valid_config()));

        assert_eq!(
            service
                .install_update("missing-offer-id", ctx.clone())
                .await
                .unwrap_err(),
            UpdaterError::InvalidOffer
        );
        assert_counts(&counters, 0, 0, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);

        let offer = service.check_for_update().await.unwrap().unwrap();
        assert_eq!(
            service.install_update("wrong-offer-id", ctx.clone()).await.unwrap_err(),
            UpdaterError::InvalidOffer
        );
        assert_eq!(
            service.install_update("   ", ctx.clone()).await.unwrap_err(),
            UpdaterError::InvalidOffer
        );
        assert_counts(&counters, 1, 0, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);

        let outcome = service.install_update(&offer.offer_id, ctx.clone()).await.unwrap();
        assert_eq!(outcome.backup_path, tmp.path().join("snapshot.db"));
        assert_counts(&counters, 1, 1, 1);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 1);

        assert_eq!(
            service
                .install_update(&offer.offer_id, ctx.clone())
                .await
                .unwrap_err(),
            UpdaterError::InvalidOffer
        );
        assert_counts(&counters, 1, 1, 1);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn concurrent_install_attempts_are_rejected_and_fresh_check_allows_retry() {
        let tmp = tempdir().unwrap();
        let (app_data, db_path, pool) = migrated_db(&tmp).await;
        let ctx = context(pool, &app_data, &db_path);

        let engine = FakeEngine::with_offer("2.0.0", Some("notes"));
        let counters = engine.counters();
        let controls = engine.controls();
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        controls.set_install_gate(started_tx, release_rx);
        let backup = FakeBackup::new(engine.events(), Ok(tmp.path().join("snap.db")));
        let backup_calls = backup.calls();
        let service = Arc::new(UpdaterService::new(
            engine,
            backup,
            Some(valid_config()),
        ));

        let offer = service.check_for_update().await.unwrap().unwrap();
        let first = {
            let service = Arc::clone(&service);
            let ctx = ctx.clone();
            let offer_id = offer.offer_id.clone();
            tokio::spawn(async move { service.install_update(&offer_id, ctx).await })
        };
        tokio::time::timeout(Duration::from_secs(2), started_rx)
            .await
            .expect("install should reach installer")
            .expect("installer started");

        assert_eq!(
            service
                .install_update(&offer.offer_id, ctx.clone())
                .await
                .unwrap_err(),
            UpdaterError::Busy
        );
        assert_eq!(
            service.check_for_update().await.unwrap_err(),
            UpdaterError::Busy,
            "check must not replace or race an in-flight install"
        );
        assert_counts(&counters, 1, 1, 1);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 1);

        let _ = release_tx.send(());
        let outcome = tokio::time::timeout(Duration::from_secs(2), first)
            .await
            .expect("install should finish")
            .unwrap()
            .unwrap();
        assert_eq!(outcome.backup_path, tmp.path().join("snap.db"));

        assert_eq!(
            service
                .install_update(&offer.offer_id, ctx.clone())
                .await
                .unwrap_err(),
            UpdaterError::InvalidOffer,
            "consumed offer id cannot be replayed"
        );
        assert_counts(&counters, 1, 1, 1);

        let fresh = service.check_for_update().await.unwrap().unwrap();
        assert_ne!(fresh.offer_id, offer.offer_id, "fresh check creates a new opaque offer id");
        service.install_update(&fresh.offer_id, ctx.clone()).await.unwrap();
        assert_counts(&counters, 2, 2, 2);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn download_or_signature_failure_aborts_before_backup_and_install() {
        let tmp = tempdir().unwrap();
        let (app_data, db_path, pool) = migrated_db(&tmp).await;
        let ctx = context(pool, &app_data, &db_path);

        let engine = FakeEngine::with_offer("2.0.0", None);
        let counters = engine.counters();
        let controls = engine.controls();
        let events = engine.events();
        controls.set_download_error("signature verification failed");
        let backup = FakeBackup::new(Arc::clone(&events), Ok(tmp.path().join("snapshot.db")));
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, Some(valid_config()));

        let offer = service.check_for_update().await.unwrap().unwrap();
        match service.install_update(&offer.offer_id, ctx.clone()).await.unwrap_err() {
            UpdaterError::DownloadFailed(detail) => {
                assert!(detail.contains("signature verification failed"));
            }
            other => panic!("expected DownloadFailed, got {other:?}"),
        }
        assert_counts(&counters, 1, 1, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 0);
        assert!(
            events.lock().unwrap().is_empty(),
            "failed download must not reach backup or install"
        );
        assert!(!app_data.join("pre-update-backups").exists());
    }

    #[tokio::test]
    async fn fake_backup_failure_aborts_without_install_and_preserves_db_and_old_backups() {
        let tmp = tempdir().unwrap();
        let (app_data, db_path, pool) = migrated_db(&tmp).await;
        let ctx = context(Arc::clone(&pool), &app_data, &db_path);

        let backup_dir = pre_update_backup_dir(&app_data);
        std::fs::create_dir_all(&backup_dir).unwrap();
        let old_backup = backup_dir.join("old-backup.db");
        let old_bytes = b"old backup must survive".to_vec();
        std::fs::write(&old_backup, &old_bytes).unwrap();

        let engine = FakeEngine::with_offer("2.0.0", None);
        let counters = engine.counters();
        let events = engine.events();
        let backup = FakeBackup::new(Arc::clone(&events), Err("disk full".to_string()));
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, Some(valid_config()));

        let offer = service.check_for_update().await.unwrap().unwrap();
        match service.install_update(&offer.offer_id, ctx.clone()).await.unwrap_err() {
            UpdaterError::BackupFailed(detail) => assert_eq!(detail, "disk full"),
            other => panic!("expected BackupFailed, got {other:?}"),
        }

        assert_counts(&counters, 1, 1, 0);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 1);
        assert_eq!(*events.lock().unwrap(), vec!["download", "backup"]);
        assert_eq!(std::fs::read(&old_backup).unwrap(), old_bytes);
        assert!(pool.try_lock().is_ok(), "pool lock must be released after backup failure");

        let guard = pool.lock().await;
        let stores = list_stores(&guard).await.unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(stores[0].name, "Update test store");
    }

    #[tokio::test]
    async fn real_sqlite_backup_failure_aborts_before_install_and_preserves_files() {
        let tmp = tempdir().unwrap();
        let app_data = tmp.path().join("app-data");
        std::fs::create_dir_all(&app_data).unwrap();
        let backup_dir = pre_update_backup_dir(&app_data);
        std::fs::create_dir_all(&backup_dir).unwrap();
        let old_backup = backup_dir.join("old-backup.db");
        let old_bytes = b"existing backup bytes".to_vec();
        std::fs::write(&old_backup, &old_bytes).unwrap();

        let active_db = tmp.path().join("non-caduxo.db");
        {
            let conn = rusqlite::Connection::open(&active_db).unwrap();
            conn.execute_batch(
                "CREATE TABLE unrelated (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO unrelated (value) VALUES ('keep');",
            )
            .unwrap();
        }
        let active_before = std::fs::read(&active_db).unwrap();

        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&active_db)
                    .create_if_missing(false),
            )
            .await
            .unwrap();
        let pool = Arc::new(AsyncMutex::new(pool));
        let ctx = context(Arc::clone(&pool), &app_data, &active_db);

        let engine = FakeEngine::with_offer("2.0.0", None);
        let counters = engine.counters();
        let service = UpdaterService::new(engine, SqlitePreUpdateBackup, Some(valid_config()));

        let offer = service.check_for_update().await.unwrap().unwrap();
        match service.install_update(&offer.offer_id, ctx.clone()).await.unwrap_err() {
            UpdaterError::BackupFailed(detail) => {
                assert!(
                    detail.contains("failed validation"),
                    "expected validation failure detail, got {detail}"
                );
            }
            other => panic!("expected BackupFailed, got {other:?}"),
        }

        assert_counts(&counters, 1, 1, 0);
        assert_eq!(std::fs::read(&old_backup).unwrap(), old_bytes);
        assert_eq!(std::fs::read(&active_db).unwrap(), active_before);
        let mut entries: Vec<String> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        assert_eq!(entries, vec!["old-backup.db".to_string()]);
        assert!(pool.try_lock().is_ok(), "pool lock must be released after backup failure");
    }

    #[tokio::test]
    async fn success_downloads_then_backs_up_then_installs_under_quiescence_lock() {
        let tmp = tempdir().unwrap();
        let (app_data, db_path, pool) = migrated_db(&tmp).await;
        let ctx = context(Arc::clone(&pool), &app_data, &db_path);

        let engine = FakeEngine::with_offer("3.0.0", Some("Release notes"))
            .with_download_probe(LockProbe::new(&pool, false, "download"))
            .with_install_probe(LockProbe::new(&pool, true, "install"));
        let counters = engine.counters();
        let events = engine.events();
        let controls = engine.controls();
        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        controls.set_install_gate(started_tx, release_rx);

        let backup = RecordingRealBackup::new(
            Arc::clone(&events),
            Some(LockProbe::new(&pool, true, "backup")),
        );
        let backup_calls = backup.calls();
        let service = Arc::new(UpdaterService::new(
            engine,
            backup,
            Some(valid_config()),
        ));

        let offer = service.check_for_update().await.unwrap().unwrap();
        let install_task = {
            let service = Arc::clone(&service);
            let ctx = ctx.clone();
            let offer_id = offer.offer_id.clone();
            tokio::spawn(async move { service.install_update(&offer_id, ctx).await })
        };

        tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .expect("install should start after backup")
            .expect("installer started");
        assert_eq!(
            *events.lock().unwrap(),
            vec!["download", "backup", "install"],
            "download/verify must precede backup, which must precede install"
        );

        let competitor_acquired = Arc::new(AtomicBool::new(false));
        let competitor = {
            let pool = Arc::clone(&pool);
            let acquired = Arc::clone(&competitor_acquired);
            tokio::spawn(async move {
                let _guard = pool.lock().await;
                acquired.store(true, Ordering::SeqCst);
            })
        };
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert!(
            !competitor_acquired.load(Ordering::SeqCst),
            "competing database work must stay blocked while install runs"
        );

        let _ = release_tx.send(());
        let outcome = tokio::time::timeout(Duration::from_secs(5), install_task)
            .await
            .expect("install should finish")
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), competitor)
            .await
            .expect("competitor should acquire the lock once install completes")
            .unwrap();
        assert!(competitor_acquired.load(Ordering::SeqCst));

        assert_eq!(
            outcome.backup_path.parent(),
            Some(pre_update_backup_dir(&app_data).as_path())
        );
        assert!(outcome.backup_path.is_file());
        let validation = validate_backup(&outcome.backup_path).await.unwrap();
        assert!(validation.can_restore);
        let snapshot = rusqlite::Connection::open(&outcome.backup_path).unwrap();
        let name: String = snapshot
            .query_row("SELECT name FROM stores LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(name, "Update test store");

        assert_counts(&counters, 1, 1, 1);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 1);
        assert!(pool.try_lock().is_ok(), "pool lock must be released after install");

        let guard = pool.lock().await;
        let stores = list_stores(&guard).await.unwrap();
        assert_eq!(stores.len(), 1);
    }

    #[tokio::test]
    async fn install_failure_retains_snapshot_and_allows_fresh_retry() {
        let tmp = tempdir().unwrap();
        let (app_data, db_path, pool) = migrated_db(&tmp).await;
        let ctx = context(Arc::clone(&pool), &app_data, &db_path);

        let backup_dir = pre_update_backup_dir(&app_data);
        std::fs::create_dir_all(&backup_dir).unwrap();
        let old_backup = backup_dir.join("old-backup.db");
        let old_bytes = b"older snapshot".to_vec();
        std::fs::write(&old_backup, &old_bytes).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let engine = FakeEngine::with_offer("4.0.0", None);
        let counters = engine.counters();
        let controls = engine.controls();
        controls.set_install_result(Err("installer failed".to_string()));
        let backup = RecordingRealBackup::new(Arc::clone(&events), None);
        let backup_calls = backup.calls();
        let service = UpdaterService::new(engine, backup, Some(valid_config()));

        let offer = service.check_for_update().await.unwrap().unwrap();
        let failed_snapshot = match service.install_update(&offer.offer_id, ctx.clone()).await.unwrap_err() {
            UpdaterError::InstallFailed { backup_path, detail } => {
                assert_eq!(detail, "installer failed");
                backup_path
            }
            other => panic!("expected InstallFailed, got {other:?}"),
        };

        assert!(failed_snapshot.is_file(), "failed install must retain snapshot");
        assert_eq!(failed_snapshot.parent(), Some(backup_dir.as_path()));
        let validation = validate_backup(&failed_snapshot).await.unwrap();
        assert!(validation.can_restore);
        let snapshot = rusqlite::Connection::open(&failed_snapshot).unwrap();
        let name: String = snapshot
            .query_row("SELECT name FROM stores LIMIT 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(name, "Update test store");
        assert_eq!(std::fs::read(&old_backup).unwrap(), old_bytes);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 1);
        assert_counts(&counters, 1, 1, 1);
        assert!(pool.try_lock().is_ok(), "pool lock must be released after install failure");

        assert_eq!(
            service
                .install_update(&offer.offer_id, ctx.clone())
                .await
                .unwrap_err(),
            UpdaterError::InvalidOffer,
            "failed offer id is consumed and cannot be replayed"
        );
        assert_eq!(counters.install(), 1);

        let guard = pool.lock().await;
        let stores = list_stores(&guard).await.unwrap();
        assert_eq!(stores.len(), 1, "failure must not restore or overwrite the active DB");
        drop(guard);

        controls.set_install_result(Ok(()));
        let fresh = service.check_for_update().await.unwrap().unwrap();
        assert_ne!(fresh.offer_id, offer.offer_id);
        let outcome = service.install_update(&fresh.offer_id, ctx.clone()).await.unwrap();
        assert_ne!(outcome.backup_path, failed_snapshot);
        assert!(outcome.backup_path.is_file());
        assert!(
            failed_snapshot.is_file(),
            "earlier failed-install snapshot must not be deleted by a retry"
        );
        assert_eq!(std::fs::read(&old_backup).unwrap(), old_bytes);
        assert_counts(&counters, 2, 2, 2);
        assert_eq!(backup_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn shipped_tauri_config_deserializes_updater_plugin_config_and_stays_fail_closed() {
        // Tauri passes the `plugins.updater` JSON value (or Null when absent)
        // to tauri-plugin-updater's custom Config deserializer during plugin
        // initialization. Null/missing fails app startup before any window.
        assert!(
            serde_json::from_value::<tauri_plugin_updater::Config>(serde_json::Value::Null)
                .is_err(),
            "Null plugin config must be rejected; shipped config must not rely on it"
        );

        let raw = include_str!("../../tauri.conf.json");
        let config: serde_json::Value =
            serde_json::from_str(raw).expect("tauri.conf.json must be valid JSON");
        let updater = config
            .get("plugins")
            .and_then(|plugins| plugins.get("updater"))
            .expect("tauri.conf.json must include plugins.updater for plugin initialization");

        let parsed: tauri_plugin_updater::Config = serde_json::from_value(updater.clone())
            .expect("shipped plugins.updater must deserialize for tauri-plugin-updater");
        assert_eq!(
            parsed.pubkey, "",
            "shipped config placeholder must not contain real signing material"
        );
        assert!(
            parsed.endpoints.is_empty(),
            "shipped placeholder must not configure an update endpoint"
        );
        assert!(!parsed.dangerous_insecure_transport_protocol);
        assert!(!parsed.dangerous_accept_invalid_certs);
        assert!(!parsed.dangerous_accept_invalid_hostnames);
        assert!(!parsed.allow_downgrades);
        assert!(!parsed.require_signed_version);
        assert!(
            resolve_trusted_config(Some(&parsed.pubkey), UPDATE_FEED_URL).is_err(),
            "empty placeholder pubkey must not make our service treat the updater as configured"
        );
    }
}
