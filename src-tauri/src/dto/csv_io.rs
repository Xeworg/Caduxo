//! Data Transfer Objects for CSV import/export (Slice 10a).
//!
//! These types define the Tauri IPC boundary for the Slice 10a backend:
//! - `preview_product_csv` — backend preview/classification only (no commit).
//! - `export_products_csv` — canonical products CSV export.
//! - `export_report_csv` — dashboard report CSV export.
//!
//! Mapping modal, import commit, and conflict strategies are deferred to Slice 10b.

use serde::{Deserialize, Deserializer, Serialize};

// ============================================================
// Column mapping
// ============================================================

/// Deserializes a present mapping column as `Some(index)` or explicit `null`
/// as `Some(None)`. An omitted key bypasses this function and defaults to the
/// outer `None`, preserving legacy partial-mapping auto-detection.
fn deserialize_explicit_column<'de, D>(
    deserializer: D,
) -> Result<Option<Option<usize>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<usize>::deserialize(deserializer).map(Some)
}

/// Optional column mapping override. When `None`, the backend detects the
/// mapping from the CSV header row using canonical aliases.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
pub struct CsvColumnMapping {
    /// Column index (0-based) of the SKU column. Required.
    pub sku: Option<usize>,
    /// Column index (0-based) of the description column. Required.
    pub description: Option<usize>,
    /// Column index (0-based) of the barcode/UPC column. Optional.
    pub barcode: Option<usize>,
    /// Column index (0-based) of the escaped semicolon-separated additional
    /// barcode column. Outer `None` (key omitted) auto-detects; `Some(None)`
    /// (explicit `null`, UI "Not mapped") disables auto-detection; `Some(Some(i))`
    /// selects column `i`. Serializes as a number or `null` for the UI.
    #[serde(default, deserialize_with = "deserialize_explicit_column")]
    pub additional_barcodes: Option<Option<usize>>,
    /// Column index (0-based) of the category name column. Optional.
    pub category: Option<usize>,
    /// Column index (0-based) of the default unit column. Optional.
    pub default_unit: Option<usize>,
    /// Column index (0-based) of the default alert-days column. Optional.
    pub default_alert_days_before: Option<usize>,
    /// Column index (0-based) of the notes column. Optional.
    pub notes: Option<usize>,
}

// ============================================================
// Preview
// ============================================================

/// Input for `preview_product_csv`.
#[derive(Debug, Deserialize)]
pub struct CsvPreviewInput {
    /// Raw CSV text including the header row.
    pub content: String,
    /// Optional explicit column mapping. When omitted or partial, missing
    /// fields are auto-detected from the header row.
    pub mapping: Option<CsvColumnMapping>,
}

/// Per-row classification produced by `preview_product_csv`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CsvPreviewRowStatus {
    /// Row is structurally valid and does not collide with existing data.
    Ok,
    /// SKU already exists in the database. `existing_product_id` is the row's
    /// internal id so the UI can show a link / resolve strategy later.
    DuplicateSku {
        existing_product_id: String,
        existing_sku: String,
    },
    /// Compatible repeated-SKU group row that will attach its barcode to a
    /// product. `existing_product_id` is `Some` when attaching to an existing
    /// active product and `None` when the product is created by another row of
    /// the same group in this import.
    AttachBarcode {
        existing_product_id: Option<String>,
        existing_sku: String,
    },
    /// Compatible repeated-SKU group row whose barcode is already attached to
    /// the target product (existing active product or an earlier row of the
    /// same new-product group). Non-blocking and idempotent: confirming makes
    /// no change for this row (`reason_code = barcode_already_attached`).
    BarcodeAlreadyAttached {
        existing_product_id: Option<String>,
        existing_sku: String,
    },
    /// Barcode already exists in the database.
    DuplicateBarcode {
        existing_product_id: String,
        existing_barcode: String,
    },
    /// SKU matches a row whose `lifecycle` is `retired`. The identifier was
    /// released by the retired product; the import passes through with a
    /// non-blocking per-row advisory notice (`csv.releasedSkuNotice` /
    /// `csv.releasedBarcodeNotice`). `existing_product_id` is the retired
    /// row's id so the UI can render a "previously associated with product
    /// X" tooltip. Counts as `valid_rows` so the import commits the new
    /// product (design §6.6).
    ReleasedSku {
        existing_product_id: String,
        existing_sku: String,
    },
    /// Barcode matches a row whose `lifecycle` is `retired`. Same
    /// pass-through semantics as `ReleasedSku`. The retired row's barcode
    /// is excluded from the partial unique index by `lifecycle != 'retired'`
    /// so the new attach succeeds (design §2.1 + §6.6).
    ReleasedBarcode {
        existing_product_id: String,
        existing_barcode: String,
    },
    /// A required field is missing or empty.
    MissingRequired { field: String },
    /// A value failed validation (e.g. negative alert days, malformed barcode).
    ///
    /// `reason` keeps the existing English canonical text as a fallback for
    /// older frontends and tooling. `reason_code` is the stable identifier the
    /// frontend dispatches on for localized rendering; `None` means the row
    /// is reported without a typed code (legacy or domain-validation errors
    /// that bubble up from `domain::validation` use `None` and let the
    /// frontend fall back to `reason`).
    Invalid {
        reason: String,
        reason_code: Option<String>,
    },
    /// The `default_unit` value in the CSV row does not match any catalog unit.
    /// This is non-blocking (warn-and-continue); the row can still be imported.
    /// The frontend renders a per-row badge with up to 3 suggested keys.
    UnknownUnit {
        raw_value: String,
        suggested_keys: Vec<String>,
    },
}

/// A single preview row. `raw` mirrors the original cell text per header so
/// the UI can show a faithful preview without re-parsing the CSV.
#[derive(Debug, Clone, Serialize)]
pub struct CsvPreviewRow {
    /// 1-based row index in the source CSV (excluding the header row).
    pub row_index: usize,
    /// Original cell text per header name.
    pub raw: Vec<String>,
    /// Parsed SKU.
    pub sku: Option<String>,
    /// Parsed description.
    pub description: Option<String>,
    /// Parsed primary barcode (literal value; never split on `;`).
    pub barcode: Option<String>,
    /// Parsed (decoded) additional barcodes from the escaped
    /// semicolon-separated cell, trimmed, deduplicated, and excluding any
    /// value equal to `barcode`.
    pub additional_barcodes: Vec<String>,
    /// Parsed category name (not resolved to a category id yet).
    pub category: Option<String>,
    /// Parsed default unit.
    pub default_unit: Option<String>,
    /// Parsed default alert-days value.
    pub default_alert_days_before: Option<i32>,
    /// Parsed notes.
    pub notes: Option<String>,
    /// Classification status.
    pub status: CsvPreviewRowStatus,
}

/// Full preview summary returned by `preview_product_csv`.
#[derive(Debug, Serialize)]
pub struct CsvPreviewResponse {
    /// Detected header names from the source CSV.
    pub headers: Vec<String>,
    /// Mapping used to extract fields (post auto-detection).
    pub mapping_used: CsvColumnMapping,
    /// Total data rows (excluding the header row).
    pub total_rows: usize,
    /// Rows with `Ok` status.
    pub valid_rows: usize,
    /// Rows with any non-Ok status.
    pub invalid_rows: usize,
    /// Rows whose SKU collides with an existing product.
    pub duplicate_sku_count: usize,
    /// Rows whose barcode collides with an existing barcode.
    pub duplicate_barcode_count: usize,
    /// Rows whose SKU matches a `retired` row. Counts as `valid_rows`
    /// because the import commits the new product with `lifecycle = active`.
    /// See `CsvPreviewRowStatus::ReleasedSku`.
    pub released_sku_count: usize,
    /// Rows whose barcode matches a `retired` row. Counts as
    /// `valid_rows` for the same reason as `released_sku_count`. See
    /// `CsvPreviewRowStatus::ReleasedBarcode`.
    pub released_barcode_count: usize,
    /// Rows that are missing a required field (SKU or description).
    pub missing_required_count: usize,
    /// Distinct new products confirming will create (one per new SKU/group).
    pub create_product_count: usize,
    /// Compatible repeated-SKU rows whose barcodes confirming will attach.
    pub attach_barcode_count: usize,
    /// Compatible repeated-SKU rows whose barcodes are already attached and
    /// will be skipped idempotently.
    pub already_attached_count: usize,
    /// Detailed per-row classification.
    pub rows: Vec<CsvPreviewRow>,
}

// ============================================================
// Exports
// ============================================================

/// Input for `export_report_csv`: same shape as `DashboardFilters` plus the
/// destination path. Re-uses the dashboard query so the export reflects the
/// current dashboard report.
#[derive(Debug, Deserialize)]
pub struct ReportExportInput {
    /// Optional store filter.
    pub store_id: Option<String>,
    /// Optional location filter.
    pub location_id: Option<String>,
    /// Optional urgency preset filter.
    pub preset: Option<crate::dto::dashboard::DashboardPreset>,
    /// Optional urgency string filter (snake_case).
    pub urgency: Option<String>,
    /// Destination file path. Must be writable.
    pub path: String,
}

/// Generic export outcome. Returned by both `export_products_csv` and
/// `export_report_csv`.
#[derive(Debug, Serialize)]
pub struct CsvExportResult {
    /// Absolute path the file was written to.
    pub path: String,
    /// Number of data rows written (excluding the header).
    pub rows_written: usize,
    /// Number of bytes written to disk.
    pub bytes_written: u64,
}

// ============================================================
// Import
// ============================================================

/// How to handle rows whose SKU or barcode already exists in the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStrategy {
    /// Skip all rows that collide with an existing SKU or barcode.
    Skip,
    /// Update existing products and add barcodes to existing products.
    Update,
    /// Return the list of conflicting rows for manual review without
    /// modifying any data.
    Review,
}

/// Input for `import_product_csv`.
#[derive(Debug, Deserialize)]
pub struct CsvImportInput {
    /// Raw CSV text including the header row.
    pub content: String,
    /// Column mapping (already validated in preview).
    pub mapping: CsvColumnMapping,
    /// How to handle SKU/barcode conflicts.
    pub strategy: ConflictStrategy,
}

/// Outcome of a single imported row.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum CsvImportRowOutcome {
    /// Row was successfully created as a new product.
    Created { product_id: String, sku: String },
    /// Row was skipped because the SKU or barcode already exists.
    ///
    /// `reason` keeps the existing English canonical text as a fallback;
    /// `reason_code` is the stable identifier the frontend dispatches on.
    Skipped {
        reason: String,
        reason_code: Option<String>,
    },
    /// Row was updated (product fields changed, barcodes added).
    Updated { product_id: String, sku: String },
    /// Row attached its barcode to an existing active product or to a product
    /// created by another row of the same compatible repeated-SKU group,
    /// without editing product metadata or replacing the primary barcode.
    Attached { product_id: String, sku: String },
    /// Row was skipped because it was invalid.
    ///
    /// `reason` keeps the existing English canonical text as a fallback;
    /// `reason_code` is the stable identifier the frontend dispatches on.
    Invalid {
        reason: String,
        reason_code: Option<String>,
    },
}

/// Summary of a single imported row (minimal, for the result table).
#[derive(Debug, Clone, Serialize)]
pub struct CsvImportRowResult {
    /// 1-based row index in the source CSV (excluding the header row).
    pub row_index: usize,
    /// Parsed SKU (or empty when missing).
    pub sku: String,
    /// Parsed description (or empty when missing).
    pub description: String,
    /// Parsed barcode (or empty when missing).
    pub barcode: String,
    /// Outcome.
    pub outcome: CsvImportRowOutcome,
}

/// Result returned by `import_product_csv`.
#[derive(Debug, Serialize)]
pub struct CsvImportResult {
    /// Total data rows processed.
    pub total_rows: usize,
    /// Rows successfully created.
    pub created: usize,
    /// Rows skipped (duplicate or invalid).
    pub skipped: usize,
    /// Rows updated.
    pub updated: usize,
    /// Rows whose barcode was attached to an existing or newly-created product.
    pub attached: usize,
    /// Rows that could not be committed (validation errors).
    pub invalid: usize,
    /// Detailed per-row outcomes (all rows, ordered by row_index).
    pub rows: Vec<CsvImportRowResult>,
}
