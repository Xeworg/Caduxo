//! Caduxo — Product expiry tracker library.

mod commands;
mod db;
mod domain;
mod dto;
mod error;
mod lifecycle;
mod logging;
mod pdf;
mod services;
mod state;

use std::sync::Arc;
use tauri::Manager;
use tokio::sync::Mutex;

use crate::db::repositories::settings as settings_repo;
use crate::db::{open_pool, run_migrations};
use crate::dto::stores::CloseBehavior;
use crate::logging::resolve_log_dir;
use crate::state::AppState;

/// Database file name within the app data directory.
const DB_FILE_NAME: &str = "caduxo.db";

/// Runs the Tauri application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_os::init())
        // Backend-only updater plugin with default state. No updater
        // capability is granted to the webview; our typed commands validate
        // compile-time key/feed configuration before touching the plugin API.
        .plugin(tauri_plugin_updater::Builder::new().build());

    // Optional user-session login startup uses the official Tauri v2 autostart
    // plugin. It is initialized on Windows and Linux and never enables
    // registration on its own; ConfigurationPage reads the OS status and
    // toggles it on user request.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let builder = builder.plugin(
        tauri_plugin_autostart::Builder::new()
            .app_name("Caduxo")
            .build(),
    );

    builder
        .setup(|app| {
            tauri::async_runtime::block_on(async_init(app)).map_err(|e| {
                tracing::error!(error = %e, "Setup failed");
                e
            })
        })
        .invoke_handler(tauri::generate_handler![
            commands::health::health_check,
            commands::stores::is_first_run,
            commands::stores::list_stores,
            commands::stores::create_store,
            commands::stores::update_store,
            commands::stores::list_store_locations,
            commands::stores::create_store_location,
            commands::stores::update_store_location,
            commands::stores::get_settings,
            commands::stores::update_settings,
            commands::stores::has_store,
            // Optional OS login startup (T4 / S1)
            commands::autostart::get_windows_startup_status,
            commands::autostart::set_windows_startup_enabled,
            // In-app GitHub updater (T7 / S6 + S7)
            commands::updater::check_for_update,
            commands::updater::install_update,
            commands::products::list_categories,
            commands::products::list_categories_search,
            commands::products::create_category,
            commands::products::update_category,
            commands::products::create_product,
            commands::products::update_product,
            commands::products::archive_product,
            commands::products::unarchive_product,
            commands::products::retire_product,
            commands::products::list_product_lifecycle_events,
            commands::products::get_product,
            commands::products::search_products,
            commands::products::suggested_product_alert_days,
            commands::products::find_product_by_scan,
            // Scanner operations (scanner-quick-operations PR 1).
            commands::scanner::resolve_scanner_code,
            commands::products::add_product_barcode,
            commands::products::list_product_barcodes,
            commands::products::remove_product_barcode,
            // Expiry lots (Slice 5a)
            commands::expiry_lots::list_expiry_lots,
            commands::expiry_lots::list_expiry_lots_by_store,
            commands::expiry_lots::list_expiry_lots_by_product,
            commands::expiry_lots::get_expiry_lot,
            commands::expiry_lots::create_expiry_lot,
            commands::expiry_lots::create_expiry_lot_distributed,
            commands::expiry_lots::update_expiry_lot,
            commands::expiry_lots::archive_expiry_lot,
            commands::expiry_lots::resolve_expiry_lot,
            commands::expiry_lots::list_lot_resolution_events,
            // Lot movements
            commands::lot_movements::create_lot_movement,
            commands::lot_movements::list_lot_movements,
            commands::lot_movements::get_lot_location_balances,
            // Dashboard (Slice 6a)
            commands::dashboard::list_dashboard_lots,
            // Local notifications (Slice 7 — backend only)
            commands::notifications::list_due_notifications,
            commands::notifications::mark_notification_shown,
            // CSV import/export (Slice 10a: preview + exports; Slice 10b: import commit)
            commands::csv_io::read_csv_text,
            commands::csv_io::preview_product_csv,
            commands::csv_io::import_product_csv,
            commands::csv_io::export_products_csv,
            commands::csv_io::export_report_csv,
            // Reports (Slice 11a — backend report data + custom filters;
            // Slice 11b — preview UI + PDF export)
            commands::reports::preview_report,
            commands::reports::export_report_pdf,
            // Backup and restore (Slice 12)
            commands::backup_restore::export_backup,
            commands::backup_restore::validate_backup,
            commands::backup_restore::restore_backup,
            // Unit definitions catalog (caduxo-measurement-unit-options)
            commands::unit_definitions::list_unit_definitions,
            commands::unit_definitions::create_unit_definition,
            commands::unit_definitions::rename_unit_definition,
            commands::unit_definitions::archive_unit_definition,
            commands::unit_definitions::list_archived_unit_definitions,
            commands::unit_definitions::unarchive_unit_definition,
            commands::unit_definitions::list_unrecognized_units,
            commands::unit_definitions::unit_audit_banner_state,
            commands::unit_definitions::dismiss_unit_audit_banner,
            commands::unit_definitions::apply_unit_review_action,
            // Stock-out reasons catalog (2.7b)
            commands::stock_out_reasons::list_stock_out_reasons,
            commands::stock_out_reasons::list_all_stock_out_reasons,
            commands::stock_out_reasons::get_stock_out_reason,
            commands::stock_out_reasons::create_stock_out_reason,
            commands::stock_out_reasons::rename_stock_out_reason,
            commands::stock_out_reasons::archive_stock_out_reason,
            commands::stock_out_reasons::unarchive_stock_out_reason,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Initializes all application-level dependencies.
async fn async_init(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let is_dev = cfg!(debug_assertions);

    // 1. Resolve app-local data directory.
    let app_data = app
        .path()
        .app_data_dir()
        .expect("failed to resolve app data directory");
    std::fs::create_dir_all(&app_data).expect("failed to create app data directory");

    // 2. Initialize structured logging.
    let log_dir = resolve_log_dir(&app_data);
    let version = env!("CARGO_PKG_VERSION");
    logging::init(log_dir.as_deref(), version, is_dev);
    tracing::info!(data_dir = %app_data.display(), "App data directory resolved");

    // 3. Initialize the database pool.
    let db_path = app_data.join(DB_FILE_NAME);
    tracing::info!(db_path = %db_path.display(), "Opening database");
    let pool = open_pool(&db_path).await?;
    tracing::info!("Database pool initialized");

    // 4. Run migrations.
    run_migrations(&pool).await?;
    tracing::info!("Migrations applied");

    // 5. Register application state with Tauri.
    // The pool is wrapped in Arc<Mutex<>> so it can be replaced atomically on restore.
    // The close_behavior cache is seeded from the persisted settings so the
    // very first close attempt honours the configured behaviour (PR 3 of
    // `scanner-quick-operations`).
    let initial_close_behavior = settings_repo::get_close_behavior_setting(&pool)
        .await
        .map(|raw| CloseBehavior::parse(raw.as_deref()))
        .unwrap_or_else(|e| {
            tracing::warn!(
                error = %e,
                "Failed to read initial close_behavior; falling back to MinimizeToTray"
            );
            CloseBehavior::MinimizeToTray
        });
    app.manage(AppState::new(
        Arc::new(Mutex::new(pool)),
        app_data.clone(),
        db_path,
        initial_close_behavior,
    ));

    // 5b. Register backend updater orchestration. Missing/blank compile-time
    // public key or invalid feed leaves configuration as None so every check
    // fails closed before any network/download/backup/install call.
    let updater_config = match services::updater::trusted_updater_config_from_env() {
        Ok(config) => Some(config),
        Err(error) => {
            tracing::warn!(
                error = %error,
                "In-app updater unavailable; update checks will fail closed"
            );
            None
        }
    };
    app.manage(services::updater::UpdaterService::new(
        services::updater::OfficialUpdateEngine::new(app.handle().clone()),
        services::updater::SqlitePreUpdateBackup,
        updater_config,
    ));

    // 6. Install the desktop lifecycle (tray icon + close-window handler).
    // PR 3 of `scanner-quick-operations`. Best-effort: tray setup failure
    // logs a warning and the close handler falls back to a normal exit; the
    // persisted `close_behavior` setting is NOT rewritten.
    if let Err(e) = lifecycle::install(app) {
        tracing::error!(error = %e, "Failed to install desktop lifecycle; app will continue without tray");
    }

    tracing::info!("Caduxo application started successfully");
    Ok(())
}
