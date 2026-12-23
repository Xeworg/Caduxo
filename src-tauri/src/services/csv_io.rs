//! CSV import/export service (Slice 10a).
//!
//! Slice 10a delivers backend preview and exports only:
//! - `preview_product_csv` — header detection, mapping validation, row
//!   classification (duplicate SKU/barcode against the database, missing
//!   required fields, validation errors). Does NOT commit any change.
//! - `export_products_csv` — write canonical products CSV with primary
//!   barcode.
//! - `export_report_csv` — reuse `dashboard::get_dashboard` filters and
//!   write the resulting rows to CSV.
//!
//! Mapping modal, import commit, and conflict strategies are deferred to
//! Slice 10b. Logging at this layer avoids logging raw row content (no
//! SKU/barcode/description/notes values).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::db::DbPool;
use crate::domain::validation::{validate_barcode, validate_description, validate_sku};
use crate::dto::csv_io::{
    ConflictStrategy, CsvColumnMapping, CsvExportResult, CsvImportInput, CsvImportResult,
    CsvImportRowOutcome, CsvImportRowResult, CsvPreviewInput, CsvPreviewResponse, CsvPreviewRow,
    CsvPreviewRowStatus, ReportExportInput,
};
use crate::dto::dashboard::DashboardFilters;
use crate::dto::products::{ProductLifecycle, ProductResponse};
use crate::error::{AppError, DomainError, InfrastructureError};
use crate::pdf::locale::Locale;
use crate::services::user_messages::{user_message, UserMessage};

// ============================================================
// Stable reason codes
// ============================================================
//
// These string codes travel alongside the existing `reason: String` fields on
// CSV preview/import DTOs. The frontend dispatches by code through the
// `csvImport.reasonCodes` i18n namespace and falls back to `reason` when a
// code is missing or unrecognized. New codes can be added; existing ones
// must stay stable because they are persisted as part of the IPC contract.
//
// The constants are kept inline here (and mirrored as string literals in
// `src/components/CsvImportPage.svelte`) so we don't expand the public
// surface of the DTO module just to host code names.

/// Required field `sku` is missing on the row.
pub const REASON_CODE_REQUIRED_FIELD_SKU: &str = "required_field_sku";
/// Required field `description` is missing on the row.
pub const REASON_CODE_REQUIRED_FIELD_DESCRIPTION: &str = "required_field_description";
/// SKU already exists in the database (import skip strategy).
pub const REASON_CODE_SKU_ALREADY_EXISTS: &str = "sku_already_exists";
/// Barcode is already attached to the target product (idempotent group row).
pub const REASON_CODE_BARCODE_ALREADY_ATTACHED: &str = "barcode_already_attached";
/// SKU conflict requires manual resolution (import review strategy).
pub const REASON_CODE_SKU_CONFLICT_MANUAL: &str = "sku_conflict_manual";
/// Barcode belongs to another product (import skip/update strategy).
pub const REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT: &str = "barcode_belongs_to_other_product";
/// Barcode conflict requires manual resolution (import review strategy).
pub const REASON_CODE_BARCODE_CONFLICT_MANUAL: &str = "barcode_conflict_manual";
/// `default_alert_days_before` is negative.
pub const REASON_CODE_ALERT_DAYS_NEGATIVE: &str = "alert_days_negative";
/// `default_alert_days_before` exceeds the upper bound.
pub const REASON_CODE_ALERT_DAYS_TOO_LARGE: &str = "alert_days_too_large";
/// `default_alert_days_before` is outside the inclusive `[0, 3650]` range
/// (import commit path).
pub const REASON_CODE_ALERT_DAYS_RANGE_INVALID: &str = "alert_days_range_invalid";
/// Generic database error (SKU/barcode uniqueness lookup failed).
pub const REASON_CODE_DB_ERROR: &str = "db_error";
/// Generic validation failure (catches domain-rule text from
/// `domain::validation` that does not have its own code).
pub const REASON_CODE_GENERIC_VALIDATION: &str = "generic_validation";

// ============================================================
// Header detection
// ============================================================

/// Folds common accented Latin letters (e.g. Spanish `Descripción` /
/// `Código de barras`) to ASCII lowercase and drops punctuation and other
/// non-alphanumeric characters.
fn fold_header_char(c: char) -> Option<char> {
    let lowered = c.to_lowercase().next().unwrap_or(c);
    match lowered {
        'á' | 'à' | 'ä' | 'â' | 'ã' => Some('a'),
        'é' | 'è' | 'ë' | 'ê' => Some('e'),
        'í' | 'ì' | 'ï' | 'î' => Some('i'),
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => Some('o'),
        'ú' | 'ù' | 'ü' | 'û' => Some('u'),
        'ñ' => Some('n'),
        'ç' => Some('c'),
        'ý' | 'ÿ' => Some('y'),
        _ if lowered.is_ascii_alphanumeric() => Some(lowered),
        _ => None,
    }
}

/// Canonical alias -> canonical field name. Lookup is case-insensitive,
/// folds common Spanish accents, and ignores non-alphanumeric characters so
/// `Item SKU`, `item_sku`, `ITEM-SKU`, `Descripción`, and `Código de barras`
/// all map to their canonical fields.
fn canonical_field_name(header: &str) -> Option<&'static str> {
    let normalized: String = header.chars().filter_map(fold_header_char).collect();

    match normalized.as_str() {
        "sku" | "code" | "productcode" | "itemcode" | "itemsku" | "ref" | "reference" => {
            Some("sku")
        }
        "description" | "name" | "productname" | "itemname" | "title" | "label"
        | "descripcion" => Some("description"),
        "barcode" | "upc" | "ean" | "gtin" | "codebar" | "primarybarcode"
        | "codigodebarras" | "codigodebarra" | "codigobarras" | "codbarras" | "coddebarras" => {
            Some("barcode")
        }
        "additionalbarcodes" => Some("additional_barcodes"),
        "category" | "categoriename" | "categoryname" | "type" => Some("category"),
        "unit" | "defaultunit" | "uom" => Some("default_unit"),
        "alertdays"
        | "alertdaysbefore"
        | "defaultalertdays"
        | "defaultalertdaysbefore"
        | "daysbefore" => Some("default_alert_days_before"),
        "notes" | "note" | "remarks" | "comment" | "comments" => Some("notes"),
        _ => None,
    }
}

/// Maps a header row to the column mapping. Each canonical field is reported
/// at most once; later headers matching the same canonical name are ignored.
fn detect_mapping(headers: &csv::StringRecord) -> CsvColumnMapping {
    let mut mapping = CsvColumnMapping::default();
    let mut seen: HashSet<&'static str> = HashSet::new();

    for (idx, header) in headers.iter().enumerate() {
        let Some(field) = canonical_field_name(header) else {
            continue;
        };
        if seen.insert(field) {
            match field {
                "sku" => mapping.sku = Some(idx),
                "description" => mapping.description = Some(idx),
                "barcode" => mapping.barcode = Some(idx),
                "additional_barcodes" => mapping.additional_barcodes = Some(Some(idx)),
                "category" => mapping.category = Some(idx),
                "default_unit" => mapping.default_unit = Some(idx),
                "default_alert_days_before" => mapping.default_alert_days_before = Some(idx),
                "notes" => mapping.notes = Some(idx),
                _ => unreachable!("canonical_field_name returned unknown field"),
            }
        }
    }

    mapping
}

/// Returns the explicit mapping when provided, otherwise auto-detects from the
/// header row. When the explicit mapping is partial, missing fields are filled
/// from auto-detection.
fn resolve_mapping(
    headers: &csv::StringRecord,
    explicit: Option<CsvColumnMapping>,
) -> CsvColumnMapping {
    let detected = detect_mapping(headers);
    let Some(explicit) = explicit else {
        return detected;
    };

    CsvColumnMapping {
        sku: explicit.sku.or(detected.sku),
        description: explicit.description.or(detected.description),
        barcode: explicit.barcode.or(detected.barcode),
        additional_barcodes: match explicit.additional_barcodes {
            Some(value) => Some(value),
            None => detected.additional_barcodes,
        },
        category: explicit.category.or(detected.category),
        default_unit: explicit.default_unit.or(detected.default_unit),
        default_alert_days_before: explicit
            .default_alert_days_before
            .or(detected.default_alert_days_before),
        notes: explicit.notes.or(detected.notes),
    }
}

/// Escapes one canonical additional barcode for the CSV list cell:
/// literal `\` becomes `\\` and literal `;` becomes `\;` so the list
/// separator is unambiguous.
fn escape_additional_barcode(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            ';' => escaped.push_str("\\;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Parses the explicit `additional_barcodes` cell. Tokens are separated by
/// unescaped `;`; `\;` decodes to a literal `;` and `\\` to a literal `\`.
/// Unrecognized or trailing backslashes are preserved literally so normal
/// unescaped external lists keep working. Tokens are trimmed, empties and
/// duplicates removed, and any value matching the literal primary barcode
/// omitted so no phantom/duplicate barcode rows are created. Leading zeros
/// and other text are kept verbatim; the ordinary `barcode` column is never
/// passed through this splitter.
fn parse_additional_barcodes(raw: Option<&str>, primary: Option<&str>) -> Vec<String> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    let mut values: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('\\') => current.push('\\'),
                Some(';') => current.push(';'),
                Some(other) => {
                    current.push('\\');
                    current.push(other);
                }
                None => current.push('\\'),
            },
            ';' => {
                push_additional_barcode_value(&mut values, &current, primary);
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    push_additional_barcode_value(&mut values, &current, primary);
    values
}

fn push_additional_barcode_value(values: &mut Vec<String>, raw_token: &str, primary: Option<&str>) {
    let token = raw_token.trim();
    if token.is_empty() || primary == Some(token) {
        return;
    }
    if !values.iter().any(|existing| existing.as_str() == token) {
        values.push(token.to_string());
    }
}

// ============================================================
// Parsed rows and repeated-SKU grouping
// ============================================================

/// Parsed representation of one CSV data row shared by preview and import so
/// both follow the exact same mapping, trimming and explicit-null semantics.
#[derive(Debug, Clone)]
struct ParsedCsvRow {
    row_index: usize,
    raw: Vec<String>,
    sku: Option<String>,
    description: Option<String>,
    barcode: Option<String>,
    additional_barcodes: Vec<String>,
    category_name: Option<String>,
    default_unit: Option<String>,
    default_alert_days_before: Option<i32>,
    notes: Option<String>,
}

fn parse_csv_row(
    record: &csv::StringRecord,
    row_index: usize,
    mapping: &CsvColumnMapping,
) -> ParsedCsvRow {
    let raw: Vec<String> = record.iter().map(|s| s.to_string()).collect();
    let field = |slot: Option<usize>| -> Option<String> {
        slot.and_then(|i| record.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let barcode = field(mapping.barcode);
    let additional_barcodes = parse_additional_barcodes(
        mapping
            .additional_barcodes
            .flatten()
            .and_then(|i| record.get(i)),
        barcode.as_deref(),
    );
    let default_alert_days_before = mapping
        .default_alert_days_before
        .and_then(|i| record.get(i))
        .and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<i32>().ok()
            }
        });

    ParsedCsvRow {
        row_index,
        raw,
        sku: field(mapping.sku),
        description: field(mapping.description),
        barcode,
        additional_barcodes,
        category_name: field(mapping.category),
        default_unit: field(mapping.default_unit),
        default_alert_days_before,
        notes: field(mapping.notes),
    }
}

/// All literal barcode values carried by one row, primary first, duplicates
/// removed without changing exact textual values (including leading zeros).
fn row_barcode_values(row: &ParsedCsvRow) -> Vec<String> {
    let mut values = Vec::new();
    if let Some(b) = row.barcode.as_deref() {
        values.push(b.to_string());
    }
    for extra in &row.additional_barcodes {
        if !values.iter().any(|existing| existing == extra) {
            values.push(extra.clone());
        }
    }
    values
}

/// Local row validity used to decide which rows may join a repeated group.
/// Mirrors the required-field/domain validation shared by preview and import
/// without touching the database.
fn parsed_row_is_locally_valid(row: &ParsedCsvRow) -> bool {
    let Some(sku) = row.sku.as_deref() else {
        return false;
    };
    let Some(description) = row.description.as_deref() else {
        return false;
    };
    if validate_sku(sku).is_err() || validate_description(description).is_err() {
        return false;
    }
    if row_barcode_values(row)
        .iter()
        .any(|barcode| validate_barcode(barcode).is_err())
    {
        return false;
    }
    if let Some(days) = row.default_alert_days_before {
        if !(0..=3650).contains(&days) {
            return false;
        }
    }
    true
}

/// Product metadata resolved from a CSV row; repeated rows must agree on every
/// executable file-side field before they are merged into one product
/// operation. Presence flags let existing-product compatibility ignore fields
/// the file does not supply (for example, a barcode-only `upc,sku,description`
/// file must not conflict with locally enriched catalog metadata).
#[derive(Debug, Clone)]
struct RowMetadata {
    description: String,
    category_id: Option<String>,
    category_supplied: bool,
    default_unit: Option<String>,
    default_alert_days_before: i32,
    alert_days_supplied: bool,
    notes: Option<String>,
}

impl RowMetadata {
    fn from_row(row: &ParsedCsvRow, category_id: Option<String>) -> Option<Self> {
        Some(Self {
            description: row.description.clone()?,
            category_id,
            category_supplied: row.category_name.is_some(),
            default_unit: row.default_unit.clone(),
            default_alert_days_before: row.default_alert_days_before.unwrap_or(30),
            alert_days_supplied: row.default_alert_days_before.is_some(),
            notes: row.notes.clone(),
        })
    }

    /// In-file compatibility for repeated rows: present values must agree; an
    /// omitted alert-days cell and an explicit 30 share the same executable
    /// default.
    fn file_compatible(&self, other: &Self) -> bool {
        self.description == other.description
            && self.category_id == other.category_id
            && self.default_unit == other.default_unit
            && self.default_alert_days_before == other.default_alert_days_before
            && self.notes == other.notes
    }

    /// Existing-product compatibility: the SKU identifies the active product
    /// in this barcode-only case, so only file-supplied metadata is compared.
    /// Absent optional columns never conflict with locally stored category,
    /// unit, alert-days, or notes metadata (and are never overwritten).
    fn matches_product(&self, product: &ProductResponse) -> bool {
        if self.description != product.description {
            return false;
        }
        if self.category_supplied {
            let categories_match = match self.category_id.as_deref() {
                Some(category_id) => {
                    product.category_ids.len() == 1 && product.category_ids[0] == category_id
                }
                None => product.category_ids.is_empty(),
            };
            if !categories_match {
                return false;
            }
        }
        if let Some(unit) = self.default_unit.as_deref() {
            if product.default_unit.as_deref() != Some(unit) {
                return false;
            }
        }
        if self.alert_days_supplied
            && self.default_alert_days_before != product.default_alert_days_before
        {
            return false;
        }
        if let Some(notes) = self.notes.as_deref() {
            if product.notes.as_deref() != Some(notes) {
                return false;
            }
        }
        true
    }
}

#[derive(Debug)]
enum RepeatedGroupKind {
    /// No non-retired SKU owner: one fresh product is created with every code
    /// in the group.
    CreateProduct,
    /// Existing active product with matching metadata: missing codes are
    /// appended as non-primary barcodes without editing metadata.
    AttachExisting {
        product_id: String,
        existing_codes: HashSet<String>,
    },
    /// A barcode belongs to another active/archived product: the whole group
    /// is blocked without partial writes.
    BlockedBarcode {
        existing_product_id: String,
        existing_barcode: String,
    },
}

#[derive(Debug)]
struct RepeatedGroupPlan {
    sku: String,
    row_indices: Vec<usize>,
    metadata: RowMetadata,
    kind: RepeatedGroupKind,
}

/// Builds narrow repeated-SKU plans for rows that share the same normalized
/// SKU, a compatible file-side product row, and at least two distinct literal
/// values in the regular mapped UPC/barcode column. Optional
/// `additional_barcodes` lists are honored once a group qualifies but do not
/// themselves trigger grouping. Rows with mixed metadata/invalid fields,
/// archived owners, supplied-metadata conflicts, or single-row SKUs are left
/// ungrouped so the existing single-row preview/import contract runs unchanged.
async fn build_repeated_group_plans(
    pool: &DbPool,
    rows: &[ParsedCsvRow],
) -> Result<(Vec<Option<usize>>, Vec<RepeatedGroupPlan>), AppError> {
    use crate::db::repositories::products as products_repo;

    let mut group_for_row: Vec<Option<usize>> = vec![None; rows.len()];
    let mut sku_order: Vec<String> = Vec::new();
    // sku -> (row indices, first metadata, all metadata equal so far)
    let mut sku_buckets: HashMap<String, (Vec<usize>, RowMetadata, bool)> = HashMap::new();

    for (idx, row) in rows.iter().enumerate() {
        if !parsed_row_is_locally_valid(row) {
            continue;
        }
        let Some(sku) = row.sku.clone() else {
            continue;
        };
        let category_id = resolve_category_name(pool, row.category_name.as_deref()).await?;
        let Some(metadata) = RowMetadata::from_row(row, category_id) else {
            continue;
        };
        if let Some((indices, existing_metadata, compatible)) = sku_buckets.get_mut(&sku) {
            indices.push(idx);
            if *compatible && !existing_metadata.file_compatible(&metadata) {
                *compatible = false;
            }
        } else {
            sku_order.push(sku.clone());
            sku_buckets.insert(sku, (vec![idx], metadata, true));
        }
    }

    let mut plans: Vec<RepeatedGroupPlan> = Vec::new();
    for sku in sku_order {
        let Some((indices, metadata, compatible)) = sku_buckets.remove(&sku) else {
            continue;
        };
        if indices.len() < 2 || !compatible {
            continue;
        }

        let mut distinct_regular_upcs: Vec<String> = Vec::new();
        let mut distinct_codes: Vec<String> = Vec::new();
        for &idx in &indices {
            if let Some(primary) = rows[idx].barcode.as_deref() {
                if !distinct_regular_upcs
                    .iter()
                    .any(|existing| existing == primary)
                {
                    distinct_regular_upcs.push(primary.to_string());
                }
            }
            for code in row_barcode_values(&rows[idx]) {
                if !distinct_codes.iter().any(|existing| existing == &code) {
                    distinct_codes.push(code);
                }
            }
        }
        if distinct_regular_upcs.len() < 2 {
            continue;
        }

        let non_retired_owner = find_non_retired_sku_owner(pool, &sku).await?;
        let kind = if let Some((product_id, _)) = non_retired_owner {
            let Some(product) = products_repo::get_product(pool, &product_id).await? else {
                continue;
            };
            let active = match product.lifecycle {
                Some(ProductLifecycle::Active) => true,
                Some(_) => false,
                None => product.is_active,
            };
            if !active || !metadata.matches_product(&product) {
                continue;
            }
            let existing_codes: HashSet<String> =
                products_repo::list_barcodes(pool, &product_id)
                    .await?
                    .into_iter()
                    .map(|barcode| barcode.barcode)
                    .collect();
            let mut conflict: Option<(String, String)> = None;
            for code in &distinct_codes {
                if existing_codes.contains(code) {
                    continue;
                }
                if let Some((owner_id, owner_barcode)) =
                    products_repo::find_non_retired_barcode_owner(pool, code).await?
                {
                    if owner_id != product_id {
                        conflict = Some((owner_id, owner_barcode));
                        break;
                    }
                }
            }
            if let Some((existing_product_id, existing_barcode)) = conflict {
                RepeatedGroupKind::BlockedBarcode {
                    existing_product_id,
                    existing_barcode,
                }
            } else {
                RepeatedGroupKind::AttachExisting {
                    product_id,
                    existing_codes,
                }
            }
        } else {
            let mut conflict: Option<(String, String)> = None;
            for code in &distinct_codes {
                if let Some((owner_id, owner_barcode)) =
                    products_repo::find_non_retired_barcode_owner(pool, code).await?
                {
                    conflict = Some((owner_id, owner_barcode));
                    break;
                }
            }
            if let Some((existing_product_id, existing_barcode)) = conflict {
                RepeatedGroupKind::BlockedBarcode {
                    existing_product_id,
                    existing_barcode,
                }
            } else {
                RepeatedGroupKind::CreateProduct
            }
        };

        let plan_index = plans.len();
        for &idx in &indices {
            group_for_row[idx] = Some(plan_index);
        }
        plans.push(RepeatedGroupPlan {
            sku,
            row_indices: indices,
            metadata,
            kind,
        });
    }

    Ok((group_for_row, plans))
}

async fn classify_rows_for_preview(
    pool: &DbPool,
    rows: &[ParsedCsvRow],
    group_for_row: &[Option<usize>],
    plans: &[RepeatedGroupPlan],
) -> Result<Vec<CsvPreviewRowStatus>, AppError> {
    let mut statuses: Vec<Option<CsvPreviewRowStatus>> = vec![None; rows.len()];

    for plan in plans {
        match &plan.kind {
            RepeatedGroupKind::BlockedBarcode {
                existing_product_id,
                existing_barcode,
            } => {
                for &idx in &plan.row_indices {
                    statuses[idx] = Some(CsvPreviewRowStatus::DuplicateBarcode {
                        existing_product_id: existing_product_id.clone(),
                        existing_barcode: existing_barcode.clone(),
                    });
                }
            }
            RepeatedGroupKind::CreateProduct => {
                let rep_idx = plan.row_indices[0];
                let rep = &rows[rep_idx];
                let (rep_status, _, _, _, _) = classify_row(
                    pool,
                    &rep.sku,
                    &rep.description,
                    &rep.barcode,
                    &rep.additional_barcodes,
                    &rep.default_unit,
                    rep.default_alert_days_before,
                )
                .await;
                let mut seen_codes: HashSet<String> =
                    row_barcode_values(rep).into_iter().collect();
                statuses[rep_idx] = Some(rep_status);
                for &idx in plan.row_indices.iter().skip(1) {
                    let row = &rows[idx];
                    let codes = row_barcode_values(row);
                    let has_new = codes.iter().any(|code| !seen_codes.contains(code));
                    statuses[idx] = Some(if has_new {
                        CsvPreviewRowStatus::AttachBarcode {
                            existing_product_id: None,
                            existing_sku: plan.sku.clone(),
                        }
                    } else {
                        CsvPreviewRowStatus::BarcodeAlreadyAttached {
                            existing_product_id: None,
                            existing_sku: plan.sku.clone(),
                        }
                    });
                    for code in codes {
                        seen_codes.insert(code);
                    }
                }
            }
            RepeatedGroupKind::AttachExisting {
                product_id,
                existing_codes,
            } => {
                let mut seen_codes = existing_codes.clone();
                for &idx in &plan.row_indices {
                    let row = &rows[idx];
                    let codes = row_barcode_values(row);
                    let has_new = codes.iter().any(|code| !seen_codes.contains(code));
                    statuses[idx] = Some(if has_new {
                        CsvPreviewRowStatus::AttachBarcode {
                            existing_product_id: Some(product_id.clone()),
                            existing_sku: plan.sku.clone(),
                        }
                    } else {
                        CsvPreviewRowStatus::BarcodeAlreadyAttached {
                            existing_product_id: Some(product_id.clone()),
                            existing_sku: plan.sku.clone(),
                        }
                    });
                    for code in codes {
                        seen_codes.insert(code);
                    }
                }
            }
        }
    }

    for (idx, row) in rows.iter().enumerate() {
        if group_for_row[idx].is_some() {
            continue;
        }
        let (status, _, _, _, _) = classify_row(
            pool,
            &row.sku,
            &row.description,
            &row.barcode,
            &row.additional_barcodes,
            &row.default_unit,
            row.default_alert_days_before,
        )
        .await;
        statuses[idx] = Some(status);
    }

    Ok(statuses
        .into_iter()
        .map(|status| status.expect("preview status must be set"))
        .collect())
}

// ============================================================
// Preview
// ============================================================

/// Backend preview for a product CSV. Parses headers, resolves the column
/// mapping, validates every data row, and classifies each row against
/// existing products and barcodes. Never modifies the database.
pub async fn preview_product_csv(
    pool: &DbPool,
    input: CsvPreviewInput,
) -> Result<CsvPreviewResponse, AppError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(input.content.as_bytes());

    let headers = reader
        .headers()
        .map_err(|e| {
            AppError::Domain(DomainError::Validation {
                message: format!("Failed to read CSV header row: {e}"),
            })
        })?
        .clone();

    let mapping = resolve_mapping(&headers, input.mapping);

    // Both required fields must resolve; otherwise we cannot classify rows.
    //
    // Both messages are emitted as the canonical English UserMessage text so
    // the command layer can localise them via `localize_validation`. The
    // `starts_with` parser in `user_messages` matches these prefixes, which
    // keeps Spanish UI flows free of English backend validation strings.
    if mapping.sku.is_none() {
        return Err(AppError::Domain(DomainError::Validation {
            message: user_message(UserMessage::SkuColumnNotDetected, Locale::En),
        }));
    }
    if mapping.description.is_none() {
        return Err(AppError::Domain(DomainError::Validation {
            message: user_message(UserMessage::DescriptionColumnNotDetected, Locale::En),
        }));
    }

    let mut parsed_rows: Vec<ParsedCsvRow> = Vec::new();
    for (idx, record_result) in reader.records().enumerate() {
        let record = record_result.map_err(|e| {
            AppError::Domain(DomainError::Validation {
                message: format!("Failed to read CSV row {}: {e}", idx + 2),
            })
        })?;
        parsed_rows.push(parse_csv_row(&record, idx + 1, &mapping));
    }

    let (group_for_row, plans) = build_repeated_group_plans(pool, &parsed_rows).await?;
    let statuses =
        classify_rows_for_preview(pool, &parsed_rows, &group_for_row, &plans).await?;

    let mut rows: Vec<CsvPreviewRow> = Vec::with_capacity(parsed_rows.len());
    let mut valid_rows: usize = 0;
    let mut duplicate_sku_count: usize = 0;
    let mut duplicate_barcode_count: usize = 0;
    let mut released_sku_count: usize = 0;
    let mut released_barcode_count: usize = 0;
    let mut missing_required_count: usize = 0;
    let mut attach_barcode_count: usize = 0;
    let mut already_attached_count: usize = 0;
    let mut created_skus: HashSet<String> = HashSet::new();

    for (row, status) in parsed_rows.into_iter().zip(statuses.into_iter()) {
        match &status {
            CsvPreviewRowStatus::Ok => {
                valid_rows += 1;
                if let Some(sku) = &row.sku {
                    created_skus.insert(sku.clone());
                }
            }
            CsvPreviewRowStatus::DuplicateSku { .. } => duplicate_sku_count += 1,
            CsvPreviewRowStatus::DuplicateBarcode { .. } => duplicate_barcode_count += 1,
            CsvPreviewRowStatus::ReleasedSku { .. } => {
                // Released SKU counts as valid_rows because the import commits
                // the new product with `lifecycle = active`. The partial unique
                // index excludes the retired row, so no UNIQUE collision fires
                // at the SQL layer (design §6.6 + spec `CSV import preview
                // advisory notice for a released SKU`).
                released_sku_count += 1;
                valid_rows += 1;
                if let Some(sku) = &row.sku {
                    created_skus.insert(sku.clone());
                }
            }
            CsvPreviewRowStatus::ReleasedBarcode { .. } => {
                // Same release semantics as `ReleasedSku` (mirror column on
                // `product_barcodes.lifecycle` excludes the retired row from
                // the partial unique index; the new attach succeeds).
                released_barcode_count += 1;
                valid_rows += 1;
                if let Some(sku) = &row.sku {
                    created_skus.insert(sku.clone());
                }
            }
            CsvPreviewRowStatus::MissingRequired { .. } => missing_required_count += 1,
            CsvPreviewRowStatus::Invalid { .. } => {}
            // UnknownUnit is non-blocking (warn-and-continue); still counts as valid.
            CsvPreviewRowStatus::UnknownUnit { .. } => {
                valid_rows += 1;
                if let Some(sku) = &row.sku {
                    created_skus.insert(sku.clone());
                }
            }
            CsvPreviewRowStatus::AttachBarcode { .. } => {
                valid_rows += 1;
                attach_barcode_count += 1;
            }
            CsvPreviewRowStatus::BarcodeAlreadyAttached { .. } => {
                valid_rows += 1;
                already_attached_count += 1;
            }
        }

        rows.push(CsvPreviewRow {
            row_index: row.row_index,
            raw: row.raw,
            sku: row.sku,
            description: row.description,
            barcode: row.barcode,
            additional_barcodes: row.additional_barcodes,
            category: row.category_name,
            default_unit: row.default_unit,
            default_alert_days_before: row.default_alert_days_before,
            notes: row.notes,
            status,
        });
    }

    let total_rows = rows.len();
    let invalid_rows = total_rows - valid_rows;

    Ok(CsvPreviewResponse {
        headers: headers.iter().map(|s| s.to_string()).collect(),
        mapping_used: mapping,
        total_rows,
        valid_rows,
        invalid_rows,
        duplicate_sku_count,
        duplicate_barcode_count,
        released_sku_count,
        released_barcode_count,
        missing_required_count,
        create_product_count: created_skus.len(),
        attach_barcode_count,
        already_attached_count,
        rows,
    })
}

/// Looks up the effective lifecycle class of the product(s) that own `barcode`.
///
/// A released identifier can exist twice after reuse: once on the retired
/// historical product and once on the newly-created active product. A plain
/// `LIMIT 1`/`fetch_optional` lookup is unsafe in that state because SQLite may
/// return the retired row first, causing import commit to misclassify an active
/// duplicate as reusable and then trip the partial UNIQUE index. Prefer any
/// active/archived owner over retired; return `Retired` only when every owner is
/// retired; return `None` when the barcode does not exist.
async fn lookup_barcode_owner_lifecycle(
    pool: &DbPool,
    barcode: &str,
) -> Result<Option<ProductLifecycle>, AppError> {
    let rows: Vec<(Option<String>,)> = sqlx::query_as(
        r#"
        SELECT products.lifecycle
        FROM products
        INNER JOIN product_barcodes pb ON pb.product_id = products.id
        WHERE pb.barcode = $1
        ORDER BY CASE products.lifecycle
            WHEN 'active' THEN 0
            WHEN 'archived' THEN 1
            WHEN 'retired' THEN 2
            ELSE 3
        END
        "#,
    )
    .bind(barcode)
    .fetch_all(pool)
    .await?;

    for (raw,) in rows {
        match raw.as_deref() {
            Some("active") => return Ok(Some(ProductLifecycle::Active)),
            Some("archived") => return Ok(Some(ProductLifecycle::Archived)),
            Some("retired") => continue,
            _ => return Ok(None),
        }
    }

    let retired_exists: Option<(i64,)> = sqlx::query_as(
        r#"
        SELECT 1
        FROM product_barcodes
        WHERE barcode = $1 AND lifecycle = 'retired'
        LIMIT 1
        "#,
    )
    .bind(barcode)
    .fetch_optional(pool)
    .await?;

    Ok(retired_exists.map(|_| ProductLifecycle::Retired))
}

async fn find_non_retired_sku_owner(
    pool: &DbPool,
    sku: &str,
) -> Result<Option<(String, String)>, AppError> {
    let row = sqlx::query_as::<_, (String, String)>(
        r#"
        SELECT id, sku
        FROM products
        WHERE sku = $1 AND lifecycle != 'retired'
        ORDER BY CASE lifecycle
            WHEN 'active' THEN 0
            WHEN 'archived' THEN 1
            ELSE 2
        END
        LIMIT 1
        "#,
    )
    .bind(sku)
    .fetch_optional(pool)
    .await?;

    Ok(row)
}

/// Classifies a single row by validating fields and checking the database for
/// SKU/barcode collisions. Returns the status plus scratch fields kept for
/// symmetry with future per-field error reporting (currently unused by the
/// caller).
async fn classify_row(
    pool: &DbPool,
    sku: &Option<String>,
    description: &Option<String>,
    barcode: &Option<String>,
    additional_barcodes: &[String],
    default_unit: &Option<String>,
    default_alert_days_before: Option<i32>,
) -> (
    CsvPreviewRowStatus,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    // 1. Required-field check.
    if sku.is_none() {
        return (
            CsvPreviewRowStatus::MissingRequired {
                field: "sku".to_string(),
            },
            sku.clone(),
            barcode.clone(),
            Some("sku".to_string()),
            None,
        );
    }
    if description.is_none() {
        return (
            CsvPreviewRowStatus::MissingRequired {
                field: "description".to_string(),
            },
            sku.clone(),
            barcode.clone(),
            Some("description".to_string()),
            None,
        );
    }
    let sku = sku.clone().expect("checked above");
    let description = description.clone().expect("checked above");

    // 2. Domain validation (mirrors create_product rules).
    if let Err(msg) = validate_sku(&sku) {
        return (
            CsvPreviewRowStatus::Invalid {
                reason: msg.clone(),
                reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
            },
            Some(sku),
            barcode.clone(),
            None,
            Some(msg),
        );
    }
    if let Err(msg) = validate_description(&description) {
        return (
            CsvPreviewRowStatus::Invalid {
                reason: msg.clone(),
                reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
            },
            Some(sku),
            barcode.clone(),
            None,
            Some(msg),
        );
    }
    if let Some(b) = barcode.as_deref() {
        if let Err(msg) = validate_barcode(b) {
            return (
                CsvPreviewRowStatus::Invalid {
                    reason: msg.clone(),
                    reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
                },
                Some(sku),
                barcode.clone(),
                None,
                Some(msg),
            );
        }
    }
    for b in additional_barcodes {
        if let Err(msg) = validate_barcode(b) {
            return (
                CsvPreviewRowStatus::Invalid {
                    reason: msg.clone(),
                    reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
                },
                Some(sku),
                barcode.clone(),
                None,
                Some(msg),
            );
        }
    }
    if let Some(days) = default_alert_days_before {
        if days < 0 {
            return (
                CsvPreviewRowStatus::Invalid {
                    reason: "Default alert days before cannot be negative".to_string(),
                    reason_code: Some(REASON_CODE_ALERT_DAYS_NEGATIVE.to_string()),
                },
                Some(sku),
                barcode.clone(),
                None,
                Some("alert days negative".to_string()),
            );
        }
        if days > 3650 {
            return (
                CsvPreviewRowStatus::Invalid {
                    reason: format!("Default alert days exceeds maximum of {days}"),
                    reason_code: Some(REASON_CODE_ALERT_DAYS_TOO_LARGE.to_string()),
                },
                Some(sku),
                barcode.clone(),
                None,
                Some("alert days too large".to_string()),
            );
        }
    }

    // 3. SKU uniqueness check. Three-state classifier:
    //   - `DuplicateSku`       when the matching row is active or archived
    //   - `ReleasedSku`        when the matching row is retired
    //   - `Ok`                 when no row matches
    // The "active-or-archived wins over retired" rule (design §6.6) is
    // enforced by `find_by_sku_exact_with_lifecycle_filter` returning the
    // active/archived match first; the retired-only fallback below emits
    // `ReleasedSku`.
    match crate::db::repositories::products::find_by_sku_exact_including_retired(pool, &sku).await {
        Ok(Some(existing)) => {
            // The lifecycle field rides along on every product row post-V19.
            // Backward-compatibility: when the column is NULL (older
            // backend / pre-V19 fresh database), default to `Active` per
            // design §5.3 dual-read window.
            if existing.lifecycle == Some(ProductLifecycle::Retired) {
                return (
                    CsvPreviewRowStatus::ReleasedSku {
                        existing_product_id: existing.id,
                        existing_sku: existing.sku,
                    },
                    Some(sku),
                    barcode.clone(),
                    None,
                    None,
                );
            }
            return (
                CsvPreviewRowStatus::DuplicateSku {
                    existing_product_id: existing.id,
                    existing_sku: existing.sku,
                },
                Some(sku),
                barcode.clone(),
                None,
                None,
            );
        }
        Ok(None) => {}
        Err(e) => {
            return (
                CsvPreviewRowStatus::Invalid {
                    reason: format!("Database error while checking SKU uniqueness: {e}"),
                    reason_code: Some(REASON_CODE_DB_ERROR.to_string()),
                },
                Some(sku),
                barcode.clone(),
                None,
                Some(e.to_string()),
            );
        }
    }

    // 4. Barcode uniqueness check across the primary value and explicit
    // additional list. Active/archived conflicts win over retired notices;
    // primary is checked first so the existing single-code outcome is exact.
    let mut released_barcode: Option<(String, String)> = None;
    let mut barcodes_to_check: Vec<&str> = Vec::new();
    if let Some(b) = barcode.as_deref() {
        barcodes_to_check.push(b);
    }
    barcodes_to_check.extend(additional_barcodes.iter().map(String::as_str));
    for b in barcodes_to_check {
        match crate::db::repositories::products::find_by_barcode_exact_including_retired(pool, b)
            .await
        {
            Ok(Some(existing)) => {
                let owner_lifecycle = match lookup_barcode_owner_lifecycle(pool, b).await {
                    Ok(lc) => lc,
                    Err(e) => {
                        return (
                            CsvPreviewRowStatus::Invalid {
                                reason: format!(
                                    "Database error while checking barcode uniqueness: {e}"
                                ),
                                reason_code: Some(REASON_CODE_DB_ERROR.to_string()),
                            },
                            Some(sku),
                            barcode.clone(),
                            None,
                            Some(e.to_string()),
                        );
                    }
                };
                let existing_barcode = existing
                    .primary_barcode
                    .unwrap_or_else(|| b.to_string());
                if owner_lifecycle == Some(ProductLifecycle::Retired) {
                    if released_barcode.is_none() {
                        released_barcode = Some((existing.id, existing_barcode));
                    }
                    continue;
                }
                return (
                    CsvPreviewRowStatus::DuplicateBarcode {
                        existing_product_id: existing.id,
                        existing_barcode,
                    },
                    Some(sku),
                    barcode.clone(),
                    None,
                    None,
                );
            }
            Ok(None) => {}
            Err(e) => {
                return (
                    CsvPreviewRowStatus::Invalid {
                        reason: format!("Database error while checking barcode uniqueness: {e}"),
                        reason_code: Some(REASON_CODE_DB_ERROR.to_string()),
                    },
                    Some(sku),
                    barcode.clone(),
                    None,
                    Some(e.to_string()),
                );
            }
        }
    }
    if let Some((existing_product_id, existing_barcode)) = released_barcode {
        return (
            CsvPreviewRowStatus::ReleasedBarcode {
                existing_product_id,
                existing_barcode,
            },
            Some(sku),
            barcode.clone(),
            None,
            None,
        );
    }

    // 5. Unit catalog check — non-blocking warn for unknown units.
    // Only applies when a unit value is present in the CSV row.
    if let Some(raw_unit) = default_unit.as_deref() {
        let unit_key = raw_unit.trim().to_lowercase();
        if crate::db::repositories::unit_definitions::find_by_key(pool, &unit_key)
            .await
            .ok()
            .flatten()
            .is_none()
        {
            // Unit not found in catalog — suggest up to 3 similar keys.
            let suggested: Vec<String> =
                crate::db::repositories::unit_definitions::suggest_similar(pool, &unit_key, 3)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| r.key)
                    .collect();
            return (
                CsvPreviewRowStatus::UnknownUnit {
                    raw_value: raw_unit.to_string(),
                    suggested_keys: suggested,
                },
                Some(sku),
                barcode.clone(),
                None,
                None,
            );
        }
    }

    (
        CsvPreviewRowStatus::Ok,
        Some(sku),
        barcode.clone(),
        None,
        None,
    )
}

// ============================================================
// Exports
// ============================================================

/// Canonical header order for the products CSV export.
const PRODUCTS_HEADERS: &[&str] = &[
    "sku",
    "description",
    "category",
    "default_unit",
    "default_alert_days_before",
    "primary_barcode",
    "additional_barcodes",
    "notes",
    "is_active",
];

/// Writes the canonical products CSV to `path`. Each product appears once with
/// its primary barcode plus a backslash-escaped, semicolon-separated list of
/// additional barcodes (`\` -> `\\`, `;` -> `\;`).
pub async fn export_products_csv(pool: &DbPool, path: &Path) -> Result<CsvExportResult, AppError> {
    use crate::db::repositories::products as products_repo;

    let products = products_repo::list_all_products_for_export(pool)
        .await
        .map_err(AppError::from)?;

    let categories = products_repo::list_all_categories(pool)
        .await
        .map_err(AppError::from)?;

    let category_names: std::collections::HashMap<String, String> =
        categories.into_iter().map(|c| (c.id, c.name)).collect();

    let mut writer = csv::WriterBuilder::new()
        .has_headers(false) // we write the header manually to control ordering
        .from_path(path)
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Csv(e)))?;

    writer
        .write_record(PRODUCTS_HEADERS)
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Csv(e)))?;

    let mut rows_written: usize = 0;
    for product in &products {
        let barcodes = products_repo::list_barcodes(pool, &product.id)
            .await
            .map_err(AppError::from)?;
        let primary_barcode = barcodes
            .iter()
            .find(|b| b.is_primary)
            .map(|b| b.barcode.clone());
        let additional_barcodes: Vec<String> = barcodes
            .iter()
            .filter(|b| !b.is_primary)
            .map(|b| b.barcode.clone())
            .collect();
        let additional_barcodes_joined = additional_barcodes
            .iter()
            .map(|barcode| escape_additional_barcode(barcode))
            .collect::<Vec<String>>()
            .join(";");

        let category_name = product
            .category_ids
            .iter()
            .filter_map(|cid| category_names.get(cid))
            .map(|s| s.as_str())
            .collect::<Vec<&str>>()
            .join(", ");

        writer
            .write_record([
                product.sku.as_str(),
                product.description.as_str(),
                category_name.as_str(),
                product.default_unit.as_deref().unwrap_or(""),
                &product.default_alert_days_before.to_string(),
                primary_barcode.as_deref().unwrap_or(""),
                additional_barcodes_joined.as_str(),
                product.notes.as_deref().unwrap_or(""),
                if product.is_active { "true" } else { "false" },
            ])
            .map_err(|e| AppError::Infrastructure(InfrastructureError::Csv(e)))?;
        rows_written += 1;
    }

    writer
        .flush()
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Io(e)))?;
    drop(writer);

    let bytes_written = fs::metadata(path)
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Io(e)))?
        .len();

    Ok(CsvExportResult {
        path: path.to_string_lossy().into_owned(),
        rows_written,
        bytes_written,
    })
}

/// Canonical header order for the report CSV export.
const REPORT_HEADERS: &[&str] = &[
    "lot_id",
    "sku",
    "description",
    "store_name",
    "location_name",
    "quantity",
    "unit",
    "expiry_date",
    "alert_days_before",
    "urgency",
    "days_remaining",
    "batch_code",
    "status",
];

/// Writes the dashboard report CSV using the provided filters. Reuses the
/// dashboard query path so the export reflects the current dashboard view.
pub async fn export_report_csv(
    pool: &DbPool,
    input: ReportExportInput,
) -> Result<CsvExportResult, AppError> {
    let path = PathBuf::from(&input.path);
    let filters = DashboardFilters {
        store_id: input.store_id,
        location_id: input.location_id,
        preset: input.preset,
        urgency: input.urgency,
        category_ids: None,
    };

    // Reuse the dashboard service so urgency, sorting, and counts stay in sync
    // with the UI. This keeps a single source of truth for report rendering.
    let response = crate::services::dashboard::get_dashboard(pool, filters).await?;
    let lots = response.lots;

    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_path(&path)
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Csv(e)))?;

    writer
        .write_record(REPORT_HEADERS)
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Csv(e)))?;

    let mut rows_written: usize = 0;
    for lot in &lots {
        writer
            .write_record([
                lot.lot_id.as_str(),
                lot.sku.as_str(),
                lot.description.as_str(),
                lot.store_name.as_str(),
                lot.location_name.as_deref().unwrap_or(""),
                &format_quantity(lot.quantity),
                lot.unit.as_str(),
                lot.expiry_date.as_str(),
                &lot.alert_days_before.to_string(),
                lot.urgency.as_str(),
                &lot.days_remaining.to_string(),
                lot.batch_code.as_deref().unwrap_or(""),
                lot.status.as_str(),
            ])
            .map_err(|e| AppError::Infrastructure(InfrastructureError::Csv(e)))?;
        rows_written += 1;
    }

    writer
        .flush()
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Io(e)))?;
    drop(writer);

    let bytes_written = fs::metadata(&path)
        .map_err(|e| AppError::Infrastructure(InfrastructureError::Io(e)))?
        .len();

    Ok(CsvExportResult {
        path: path.to_string_lossy().into_owned(),
        rows_written,
        bytes_written,
    })
}

/// Formats a quantity for CSV output. Trailing zeros are stripped and integers
/// are written without a decimal point so the CSV is easier to read.
fn format_quantity(qty: f64) -> String {
    if qty.fract() == 0.0 {
        format!("{}", qty as i64)
    } else {
        format!("{qty}")
    }
}

// ============================================================
// File reading (used by the frontend to read a user-selected file)
// ============================================================

/// Reads a UTF-8 CSV file and returns its contents. Used by the frontend
/// after a dialog pick to feed the file content into `preview_product_csv`.
pub fn read_csv_text(path: &Path) -> Result<String, AppError> {
    fs::read_to_string(path).map_err(|e| AppError::Infrastructure(InfrastructureError::Io(e)))
}

// ============================================================
// Import commit
// ============================================================

/// Imports products and barcodes from a CSV using the given mapping and
/// conflict strategy. Commits changes to the database.
///
/// - `Skip` — only creates products for rows where SKU and barcode are new.
///   Duplicate-SKU rows and duplicate-barcode rows are recorded as `Skipped`.
/// - `Update` — creates new products for non-conflicting rows; for rows where
///   the SKU exists, updates the product fields; for rows where the barcode
///   exists on a different product, the barcode is skipped (silently).
/// - `Review` — returns all rows with their outcomes but makes no database
///   changes. The caller can inspect the list and re-invoke with a resolved
///   strategy.
pub async fn import_product_csv(
    pool: &DbPool,
    input: CsvImportInput,
) -> Result<CsvImportResult, AppError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(input.content.as_bytes());

    let headers = reader
        .headers()
        .map_err(|e| {
            AppError::Domain(DomainError::Validation {
                message: format!("Failed to read CSV header row: {e}"),
            })
        })?
        .clone();

    let mapping = resolve_mapping(&headers, Some(input.mapping));

    if mapping.sku.is_none() {
        return Err(AppError::Domain(DomainError::Validation {
            // Same canonical text as `preview_product_csv`; lets a single
            // UserMessage variant cover both auto-detect and explicit-mapping
            // failure paths and keeps round-trip coverage with the parser.
            message: user_message(UserMessage::SkuColumnNotDetected, Locale::En),
        }));
    }
    if mapping.description.is_none() {
        return Err(AppError::Domain(DomainError::Validation {
            message: user_message(UserMessage::DescriptionColumnNotDetected, Locale::En),
        }));
    }

    let mut parsed_rows: Vec<ParsedCsvRow> = Vec::new();
    for (idx, record_result) in reader.records().enumerate() {
        let record = record_result.map_err(|e| {
            AppError::Domain(DomainError::Validation {
                message: format!("Failed to read CSV row {}: {e}", idx + 2),
            })
        })?;
        parsed_rows.push(parse_csv_row(&record, idx + 1, &mapping));
    }

    let (group_for_row, plans) = build_repeated_group_plans(pool, &parsed_rows).await?;
    let mut outcomes: Vec<Option<CsvImportRowOutcome>> = vec![None; parsed_rows.len()];

    for idx in 0..parsed_rows.len() {
        if outcomes[idx].is_some() {
            continue;
        }
        if let Some(plan_index) = group_for_row[idx] {
            let plan = &plans[plan_index];
            let plan_outcomes =
                import_repeated_group(pool, &parsed_rows, plan, input.strategy).await?;
            for (&row_idx, outcome) in plan.row_indices.iter().zip(plan_outcomes.into_iter()) {
                outcomes[row_idx] = Some(outcome);
            }
            continue;
        }

        let row = &parsed_rows[idx];
        // Resolve category name to id (no-op on empty/None).
        let category_id = resolve_category_name(pool, row.category_name.as_deref()).await?;
        let outcome = import_row(
            pool,
            &row.sku,
            &row.description,
            row.barcode.as_deref(),
            &row.additional_barcodes,
            category_id.as_deref(),
            row.default_unit.as_deref(),
            row.default_alert_days_before,
            row.notes.as_deref(),
            input.strategy,
        )
        .await?;
        outcomes[idx] = Some(outcome);
    }

    let mut rows: Vec<CsvImportRowResult> = Vec::with_capacity(parsed_rows.len());
    let mut created: usize = 0;
    let mut skipped: usize = 0;
    let mut updated: usize = 0;
    let mut invalid: usize = 0;
    let mut attached: usize = 0;

    for (row, outcome) in parsed_rows.into_iter().zip(outcomes.into_iter()) {
        let outcome = outcome.expect("import outcome must be set");
        match &outcome {
            CsvImportRowOutcome::Created { .. } => created += 1,
            CsvImportRowOutcome::Skipped { .. } => skipped += 1,
            CsvImportRowOutcome::Updated { .. } => updated += 1,
            CsvImportRowOutcome::Invalid { .. } => invalid += 1,
            CsvImportRowOutcome::Attached { .. } => attached += 1,
        }
        rows.push(CsvImportRowResult {
            row_index: row.row_index,
            sku: row.sku.unwrap_or_default(),
            description: row.description.unwrap_or_default(),
            barcode: row.barcode.unwrap_or_default(),
            outcome,
        });
    }

    let total_rows = rows.len();
    Ok(CsvImportResult {
        total_rows,
        created,
        skipped,
        updated,
        invalid,
        attached,
        rows,
    })
}

fn blocked_barcode_outcomes(
    plan: &RepeatedGroupPlan,
    strategy: ConflictStrategy,
    existing_barcode: &str,
) -> Vec<CsvImportRowOutcome> {
    let (reason, code) = match strategy {
        ConflictStrategy::Skip | ConflictStrategy::Update => (
            format!("Barcode '{}' belongs to another product", existing_barcode),
            REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT,
        ),
        ConflictStrategy::Review => (
            "Barcode conflict requires manual resolution".to_string(),
            REASON_CODE_BARCODE_CONFLICT_MANUAL,
        ),
    };
    plan.row_indices
        .iter()
        .map(|_| CsvImportRowOutcome::Skipped {
            reason: reason.clone(),
            reason_code: Some(code.to_string()),
        })
        .collect()
}

/// Commits one compatible repeated-SKU plan atomically per product
/// operation: create one product with all codes, attach missing codes to an
/// existing active product without touching its primary/metadata, or skip the
/// whole group when another product owns a barcode.
async fn import_repeated_group(
    pool: &DbPool,
    rows: &[ParsedCsvRow],
    plan: &RepeatedGroupPlan,
    strategy: ConflictStrategy,
) -> Result<Vec<CsvImportRowOutcome>, AppError> {
    use crate::db::repositories::products as products_repo;
    use crate::dto::products::ProductCreate;

    match &plan.kind {
        RepeatedGroupKind::BlockedBarcode {
            existing_barcode, ..
        } => Ok(blocked_barcode_outcomes(
            plan,
            strategy,
            existing_barcode,
        )),
        RepeatedGroupKind::CreateProduct => {
            // Re-check ownership at commit time so a barcode claimed by an
            // earlier row/group in this same file still blocks this group
            // instead of being silently dropped by the atomic barcode helper.
            for &idx in &plan.row_indices {
                for code in row_barcode_values(&rows[idx]) {
                    if let Some((_owner_id, owner_barcode)) =
                        products_repo::find_non_retired_barcode_owner(pool, &code).await?
                    {
                        return Ok(blocked_barcode_outcomes(plan, strategy, &owner_barcode));
                    }
                }
            }

            let mut barcode_set: Vec<(String, bool)> = Vec::new();
            let mut seen_codes: HashSet<String> = HashSet::new();
            let mut row_new_codes: Vec<Vec<String>> =
                Vec::with_capacity(plan.row_indices.len());
            for (position, &idx) in plan.row_indices.iter().enumerate() {
                let row = &rows[idx];
                let mut new_codes = Vec::new();
                if let Some(barcode) = row.barcode.as_deref() {
                    if !seen_codes.contains(barcode) {
                        let is_primary = position == 0;
                        barcode_set.push((barcode.to_string(), is_primary));
                        seen_codes.insert(barcode.to_string());
                        new_codes.push(barcode.to_string());
                    }
                }
                for barcode in &row.additional_barcodes {
                    if !seen_codes.contains(barcode) {
                        barcode_set.push((barcode.clone(), false));
                        seen_codes.insert(barcode.clone());
                        new_codes.push(barcode.clone());
                    }
                }
                row_new_codes.push(new_codes);
            }

            let create_input = ProductCreate {
                sku: plan.sku.clone(),
                description: plan.metadata.description.clone(),
                category_ids: plan.metadata.category_id.clone().map(|id| vec![id]),
                default_unit: plan.metadata.default_unit.clone(),
                default_unit_id: None,
                default_alert_days_before: plan.metadata.default_alert_days_before,
                notes: plan.metadata.notes.clone(),
            };
            let product = match products_repo::insert_product_with_barcodes(
                pool,
                &create_input,
                None,
                None,
                &barcode_set,
            )
            .await
            {
                Ok(product) => product,
                Err(sqlx::Error::Database(db_err)) if db_err.is_unique_violation() => {
                    let outcome = duplicate_outcome_from_create(&*db_err, &plan.sku, strategy);
                    return Ok(plan
                        .row_indices
                        .iter()
                        .map(|_| outcome.clone())
                        .collect());
                }
                Err(err) => return Err(AppError::from(err)),
            };

            Ok(plan
                .row_indices
                .iter()
                .enumerate()
                .map(|(position, _)| {
                    if position == 0 {
                        CsvImportRowOutcome::Created {
                            product_id: product.id.clone(),
                            sku: plan.sku.clone(),
                        }
                    } else if !row_new_codes[position].is_empty() {
                        CsvImportRowOutcome::Attached {
                            product_id: product.id.clone(),
                            sku: plan.sku.clone(),
                        }
                    } else {
                        CsvImportRowOutcome::Skipped {
                            reason: format!(
                                "Barcode already attached to SKU '{}'",
                                plan.sku
                            ),
                            reason_code: Some(REASON_CODE_BARCODE_ALREADY_ATTACHED.to_string()),
                        }
                    }
                })
                .collect())
        }
        RepeatedGroupKind::AttachExisting {
            product_id,
            existing_codes,
        } => {
            if strategy == ConflictStrategy::Review {
                return Ok(plan
                    .row_indices
                    .iter()
                    .map(|_| CsvImportRowOutcome::Skipped {
                        reason: "SKU conflict requires manual resolution".to_string(),
                        reason_code: Some(REASON_CODE_SKU_CONFLICT_MANUAL.to_string()),
                    })
                    .collect());
            }

            for &idx in &plan.row_indices {
                for code in row_barcode_values(&rows[idx]) {
                    if existing_codes.contains(&code) {
                        continue;
                    }
                    if let Some((owner_id, owner_barcode)) =
                        products_repo::find_non_retired_barcode_owner(pool, &code).await?
                    {
                        if owner_id != *product_id {
                            return Ok(blocked_barcode_outcomes(
                                plan,
                                strategy,
                                &owner_barcode,
                            ));
                        }
                    }
                }
            }

            let mut seen_codes = existing_codes.clone();
            let mut row_has_new: Vec<bool> = Vec::with_capacity(plan.row_indices.len());
            let mut barcodes_to_attach: Vec<(String, bool)> = Vec::new();
            for &idx in &plan.row_indices {
                let row = &rows[idx];
                let mut row_new = false;
                for code in row_barcode_values(row) {
                    if !seen_codes.contains(&code) {
                        barcodes_to_attach.push((code.clone(), false));
                        seen_codes.insert(code);
                        row_new = true;
                    }
                }
                row_has_new.push(row_new);
            }
            if !barcodes_to_attach.is_empty() {
                products_repo::insert_barcodes_for_product(
                    pool,
                    product_id,
                    &barcodes_to_attach,
                )
                .await?;
            }

            Ok(plan
                .row_indices
                .iter()
                .enumerate()
                .map(|(position, _)| {
                    if row_has_new[position] {
                        CsvImportRowOutcome::Attached {
                            product_id: product_id.clone(),
                            sku: plan.sku.clone(),
                        }
                    } else {
                        CsvImportRowOutcome::Skipped {
                            reason: format!(
                                "Barcode already attached to SKU '{}'",
                                plan.sku
                            ),
                            reason_code: Some(REASON_CODE_BARCODE_ALREADY_ATTACHED.to_string()),
                        }
                    }
                })
                .collect())
        }
    }
}

/// Imports a single CSV row. Returns the outcome and count deltas.
async fn import_row(
    pool: &DbPool,
    sku: &Option<String>,
    description: &Option<String>,
    barcode: Option<&str>,
    additional_barcodes: &[String],
    category_name: Option<&str>,
    default_unit: Option<&str>,
    default_alert_days_before: Option<i32>,
    notes: Option<&str>,
    strategy: ConflictStrategy,
) -> Result<CsvImportRowOutcome, AppError> {
    use crate::db::repositories::products as products_repo;
    use crate::domain::validation::{validate_barcode, validate_description, validate_sku};
    use crate::dto::products::{ProductCreate, ProductUpdate};

    // 1. Required field validation.
    let sku = match sku {
        Some(s) if !s.trim().is_empty() => s.clone(),
        _ => {
            return Ok(CsvImportRowOutcome::Invalid {
                reason: "SKU is required".to_string(),
                reason_code: Some(REASON_CODE_REQUIRED_FIELD_SKU.to_string()),
            });
        }
    };
    let description = match description {
        Some(d) if !d.trim().is_empty() => d.clone(),
        _ => {
            return Ok(CsvImportRowOutcome::Invalid {
                reason: "Description is required".to_string(),
                reason_code: Some(REASON_CODE_REQUIRED_FIELD_DESCRIPTION.to_string()),
            });
        }
    };

    // 2. Domain validation.
    if let Err(msg) = validate_sku(&sku) {
        return Ok(CsvImportRowOutcome::Invalid {
            reason: msg,
            reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
        });
    }
    if let Err(msg) = validate_description(&description) {
        return Ok(CsvImportRowOutcome::Invalid {
            reason: msg,
            reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
        });
    }
    if let Some(b) = barcode {
        if let Err(msg) = validate_barcode(b) {
            return Ok(CsvImportRowOutcome::Invalid {
                reason: msg,
                reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
            });
        }
    }
    for b in additional_barcodes {
        if let Err(msg) = validate_barcode(b) {
            return Ok(CsvImportRowOutcome::Invalid {
                reason: msg,
                reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
            });
        }
    }
    if let Some(days) = default_alert_days_before {
        if !(0..=3650).contains(&days) {
            return Ok(CsvImportRowOutcome::Invalid {
                reason: "Alert days must be between 0 and 3650".to_string(),
                reason_code: Some(REASON_CODE_ALERT_DAYS_RANGE_INVALID.to_string()),
            });
        }
    }

    let resolved_alert_days = default_alert_days_before.unwrap_or(30);

    // 3. Resolve category name to id (single-category CSV import).
    let resolved_cat_id = resolve_category_name(pool, category_name).await?;

    // 4. Check if SKU exists. A retired product's SKU was released back to
    // the global pool by `apply_lifecycle_transition` (design §5.1 +
    // partial unique index `uq_products_sku_active WHERE lifecycle !=
    // 'retired'`), so a CSV row that matches *only* retired rows is NOT a
    // conflict. Once the identifier has been reused, however, the database may
    // contain both a retired historical row and a new active row with the same
    // SKU. Look specifically for a non-retired owner instead of using a
    // single-row exact lookup that can return the retired row first.
    let existing_by_sku = find_non_retired_sku_owner(pool, &sku).await?;

    match (existing_by_sku, strategy) {
        // ── Skip strategy ──────────────────────────────────────────
        (Some(_existing), ConflictStrategy::Skip) => Ok(CsvImportRowOutcome::Skipped {
            reason: format!("SKU '{}' already exists", sku),
            reason_code: Some(REASON_CODE_SKU_ALREADY_EXISTS.to_string()),
        }),

        // ── Update strategy ────────────────────────────────────────
        (Some(existing), ConflictStrategy::Update) => {
            let update_input = ProductUpdate {
                id: existing.0.clone(),
                sku: existing.1.clone(),
                description: description.clone(),
                category_ids: resolved_cat_id.map(|id| vec![id]),
                default_unit: default_unit.map(String::from),
                default_unit_id: None,
                default_alert_days_before: resolved_alert_days,
                notes: notes.map(String::from),
                is_active: true,
            };
            products_repo::update_product(pool, &update_input, None, None).await?;

            // Attach the primary (existing one-code behavior: non-primary) and
            // every explicit additional barcode; UNIQUE conflicts are skipped
            // per code without touching the other owner.
            let mut barcodes_to_attach: Vec<(String, bool)> = Vec::new();
            if let Some(b) = barcode {
                barcodes_to_attach.push((b.to_string(), false));
            }
            for b in additional_barcodes {
                barcodes_to_attach.push((b.clone(), false));
            }
            products_repo::insert_barcodes_for_product(pool, &existing.0, &barcodes_to_attach)
                .await?;

            Ok(CsvImportRowOutcome::Updated {
                product_id: existing.0,
                sku,
            })
        }

        // ── Review strategy ────────────────────────────────────────
        (Some(_), ConflictStrategy::Review) => Ok(CsvImportRowOutcome::Skipped {
            reason: "SKU conflict requires manual resolution".to_string(),
            reason_code: Some(REASON_CODE_SKU_CONFLICT_MANUAL.to_string()),
        }),

        // ── SKU does not exist ─────────────────────────────────────
        (None, _) => {
            // Check barcode collision when the SKU is new. A retired
            // product's barcode was released by the lifecycle mirror UPDATE
            // (`sync_product_barcodes_lifecycle`), so a barcode that
            // matches only a retired row is NOT a conflict and the new
            // product may attach the value under every strategy. Active
            // or archived duplicates keep the original conflict semantics.
            //
            // `find_by_barcode_exact` does not project the `lifecycle`
            // column on its joined SELECT (the helper is shared with
            // scanner / search read paths that only need the metadata), so
            // the retired-vs-active/archived distinction uses the dedicated
            // `lookup_barcode_owner_lifecycle` helper. Same join, focused
            // SELECT that pulls only the lifecycle column.
            let mut barcodes_to_check: Vec<&str> = Vec::new();
            if let Some(b) = barcode {
                barcodes_to_check.push(b);
            }
            barcodes_to_check.extend(additional_barcodes.iter().map(String::as_str));
            for b in barcodes_to_check {
                let owner_lifecycle = lookup_barcode_owner_lifecycle(pool, b).await?;
                if owner_lifecycle.is_some() && owner_lifecycle != Some(ProductLifecycle::Retired) {
                    let (reason, code) = match strategy {
                        ConflictStrategy::Skip => (
                            format!("Barcode '{}' belongs to another product", b),
                            REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT,
                        ),
                        ConflictStrategy::Update => (
                            format!("Barcode '{}' belongs to another product", b),
                            REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT,
                        ),
                        ConflictStrategy::Review => (
                            "Barcode conflict requires manual resolution".to_string(),
                            REASON_CODE_BARCODE_CONFLICT_MANUAL,
                        ),
                    };
                    return Ok(CsvImportRowOutcome::Skipped {
                        reason,
                        reason_code: Some(code.to_string()),
                    });
                }
            }

            // Create the product.
            // CSV import preserves `default_unit` text; `default_unit_id` and
            // `unit_type` are not set here so unrecognized units surface in the
            // audit banner.
            let create_input = ProductCreate {
                sku: sku.clone(),
                description,
                category_ids: resolved_cat_id.map(|id| vec![id]),
                default_unit: default_unit.map(String::from),
                default_unit_id: None,
                default_alert_days_before: resolved_alert_days,
                notes: notes.map(String::from),
            };
            let mut barcode_set: Vec<(String, bool)> = Vec::new();
            if let Some(b) = barcode {
                barcode_set.push((b.to_string(), true));
            }
            for b in additional_barcodes {
                barcode_set.push((b.clone(), false));
            }
            let product = match products_repo::insert_product_with_barcodes(
                pool,
                &create_input,
                None,
                None,
                &barcode_set,
            )
            .await
            {
                Ok(p) => p,
                Err(sqlx::Error::Database(db_err)) if db_err.is_unique_violation() => {
                    return Ok(duplicate_outcome_from_create(&*db_err, &sku, strategy));
                }
                Err(sqlx_err) => return Err(AppError::from(sqlx_err)),
            };

            Ok(CsvImportRowOutcome::Created {
                product_id: product.id,
                sku,
            })
        }
    }
}

/// Looks up a category by name and returns its id, or `None` if no such
/// category exists. Category names are matched case-insensitively.
async fn resolve_category_name(
    pool: &DbPool,
    name: Option<&str>,
) -> Result<Option<String>, AppError> {
    use crate::db::repositories::products as products_repo;

    let name = match name {
        Some(n) if !n.trim().is_empty() => n.trim(),
        _ => return Ok(None),
    };

    // Case-insensitive lookup: SQLite LIKE is case-insensitive for ASCII.
    let categories = products_repo::list_all_categories(pool).await?;
    Ok(categories
        .into_iter()
        .find(|c| c.name.to_lowercase() == name.to_lowercase())
        .map(|c| c.id))
}

/// Maps a `UNIQUE constraint failed` raised while creating a new product to a
/// row-level import outcome. The partial unique indexes (`uq_products_sku_active
/// WHERE lifecycle != 'retired'` and `uq_product_barcodes_barcode_active WHERE
/// lifecycle != 'retired'`) only fire for non-retired duplicates, so reaching
/// this path means a *real* duplicate slipped through the pre-check (e.g. a
/// parallel writer committed between `find_non_retired_sku_owner` and the
/// `INSERT`, or the same SKU appears twice in the CSV with one row committing
/// before the second). The CSV must keep its full row outcome so a single
/// transient race never aborts the whole import.
fn duplicate_outcome_from_create(
    db_err: &dyn sqlx::error::DatabaseError,
    sku: &str,
    strategy: ConflictStrategy,
) -> CsvImportRowOutcome {
    let message = db_err.message();
    let field = if message.contains("product_barcodes") {
        "barcode"
    } else {
        "sku"
    };
    let value = if field == "sku" {
        sku.to_string()
    } else {
        // Best-effort value extraction; SQLite message format is `…:
        // …products.<column>` so we fall back to an empty placeholder when the
        // concrete value is not recoverable.
        extract_unique_value(message).unwrap_or_default()
    };

    match (field, strategy) {
        ("sku", ConflictStrategy::Skip) => CsvImportRowOutcome::Skipped {
            reason: format!("SKU '{}' already exists", sku),
            reason_code: Some(REASON_CODE_SKU_ALREADY_EXISTS.to_string()),
        },
        ("sku", ConflictStrategy::Update) | ("sku", ConflictStrategy::Review) => {
            CsvImportRowOutcome::Skipped {
                reason: format!("SKU '{}' already exists", sku),
                reason_code: Some(REASON_CODE_SKU_ALREADY_EXISTS.to_string()),
            }
        }
        ("barcode", _) => CsvImportRowOutcome::Skipped {
            reason: format!("Barcode '{}' belongs to another product", value),
            reason_code: Some(REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT.to_string()),
        },
        _ => CsvImportRowOutcome::Skipped {
            reason: format!("Duplicate field: {}", message),
            reason_code: Some(REASON_CODE_GENERIC_VALIDATION.to_string()),
        },
    }
}

fn extract_unique_value(message: &str) -> Option<String> {
    let (_, tail) = message.split_once('`')?;
    let value = tail.split_once('`')?.0;
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

// ============================================================
// Tests
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    use chrono::Utc;
    use tempfile::tempdir;
    use uuid::Uuid;

    use crate::db::migrations::fresh_test_pool;
    use crate::dto::dashboard::DashboardPreset;
    use crate::dto::products::{
        ProductBarcodeCreate, ProductCreate, ProductLifecycle, ProductSearchQuery,
        RetireProductInput,
    };
    use crate::services::products as products_service;

    // ------------------------------------------------------------
    // Header detection
    // ------------------------------------------------------------

    #[test]
    fn detect_mapping_from_canonical_headers() {
        let headers = csv::StringRecord::from(vec![
            "sku",
            "description",
            "barcode",
            "category",
            "unit",
            "alert_days",
            "notes",
        ]);
        let m = detect_mapping(&headers);
        assert_eq!(m.sku, Some(0));
        assert_eq!(m.description, Some(1));
        assert_eq!(m.barcode, Some(2));
        assert_eq!(m.category, Some(3));
        assert_eq!(m.default_unit, Some(4));
        assert_eq!(m.default_alert_days_before, Some(5));
        assert_eq!(m.notes, Some(6));
    }

    #[test]
    fn detect_mapping_handles_aliases_and_case() {
        let headers = csv::StringRecord::from(vec!["Item SKU", "Name", "UPC", "Type"]);
        let m = detect_mapping(&headers);
        assert_eq!(m.sku, Some(0));
        assert_eq!(m.description, Some(1));
        assert_eq!(m.barcode, Some(2));
        assert_eq!(m.category, Some(3));
    }

    #[test]
    fn detect_mapping_missing_required_fields_returns_none() {
        let headers = csv::StringRecord::from(vec!["foo", "bar", "baz"]);
        let m = detect_mapping(&headers);
        assert!(m.sku.is_none());
        assert!(m.description.is_none());
    }

    #[test]
    fn resolve_mapping_merges_explicit_overrides_with_detected() {
        let headers = csv::StringRecord::from(vec!["sku", "name", "barcode"]);
        let explicit = CsvColumnMapping {
            sku: None,
            description: Some(1),
            barcode: None,
            additional_barcodes: None,
            category: None,
            default_unit: None,
            default_alert_days_before: None,
            notes: None,
        };
        let m = resolve_mapping(&headers, Some(explicit));
        // sku from auto-detection (column 0).
        assert_eq!(m.sku, Some(0));
        // description pinned to column 1 by explicit override.
        assert_eq!(m.description, Some(1));
        // barcode from auto-detection (column 2).
        assert_eq!(m.barcode, Some(2));
    }

    // ------------------------------------------------------------
    // Spanish header aliases and accent-insensitive detection
    // ------------------------------------------------------------

    #[tokio::test]
    async fn preview_detects_supported_spanish_header_variants(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let cases = [
            "SKU,Descripción,Código de barras",
            "SKU,Descripción,Código de Barra",
            "SKU,Descripción,Código barras",
            "SKU,Descripción,Cód. barras",
            "SKU,Descripción,Cód. de barras",
            "sku,descripcion,CÓDIGO DE BARRAS",
        ];

        for (i, header) in cases.iter().enumerate() {
            let sku = format!("ES-VAR-{i}");
            let description = format!("Producto {i}");
            let content = format!("{header}\n{sku},Producto {i},0012345678905\n");
            let resp = preview_product_csv(
                &pool,
                CsvPreviewInput {
                    content,
                    mapping: None,
                },
            )
            .await?;

            assert_eq!(resp.mapping_used.sku, Some(0), "header {header:?}");
            assert_eq!(resp.mapping_used.description, Some(1), "header {header:?}");
            assert_eq!(resp.mapping_used.barcode, Some(2), "header {header:?}");
            assert_eq!(resp.total_rows, 1, "header {header:?}");
            assert_eq!(resp.valid_rows, 1, "header {header:?}");
            assert_eq!(resp.invalid_rows, 0, "header {header:?}");
            assert_eq!(resp.rows[0].sku.as_deref(), Some(sku.as_str()));
            assert_eq!(
                resp.rows[0].description.as_deref(),
                Some(description.as_str())
            );
            assert_eq!(
                resp.rows[0].barcode.as_deref(),
                Some("0012345678905"),
                "leading-zero barcode must survive preview for header {header:?}"
            );
            assert!(matches!(resp.rows[0].status, CsvPreviewRowStatus::Ok));
        }
        Ok(())
    }

    #[tokio::test]
    async fn preview_and_import_spanish_barcode_header_with_english_required_fields(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "SKU,description,Código de barras\nES-BC-001,Leche entera,0012345678905\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(preview.mapping_used.sku, Some(0));
        assert_eq!(preview.mapping_used.description, Some(1));
        assert_eq!(preview.mapping_used.barcode, Some(2));
        assert_eq!(preview.total_rows, 1);
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(preview.invalid_rows, 0);
        assert_eq!(
            preview.rows[0].barcode.as_deref(),
            Some("0012345678905"),
            "Spanish barcode header must populate preview barcode as text"
        );
        assert!(matches!(preview.rows[0].status, CsvPreviewRowStatus::Ok));

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(imported.total_rows, 1);
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 0);
        assert_eq!(imported.updated, 0);
        assert_eq!(imported.invalid, 0);
        assert_eq!(imported.rows[0].barcode, "0012345678905");
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, sku } => {
                assert_eq!(sku, "ES-BC-001");
                product_id.clone()
            }
            other => panic!("expected Created, got {other:?}"),
        };

        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        assert_eq!(barcodes.len(), 1);
        assert_eq!(barcodes[0].barcode, "0012345678905");

        match products_service::find_product_by_scan(&pool, "0012345678905").await? {
            ScanSearchResult::Found { product, .. } => {
                assert_eq!(product.sku, "ES-BC-001");
                assert_eq!(product.description, "Leche entera");
            }
            other => panic!("scanner lookup must find committed barcode, got {other:?}"),
        }
        assert!(
            matches!(
                products_service::find_product_by_scan(&pool, "12345678905").await?,
                ScanSearchResult::NotFound { .. }
            ),
            "leading zeros must be preserved, not trimmed or parsed as a number"
        );
        Ok(())
    }

    #[tokio::test]
    async fn preview_and_import_full_spanish_headers_commits_leading_zero_barcode(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "SKU,Descripción,Código de barras\nES-ARROZ,Arroz 1kg,0012345678905\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(preview.mapping_used.sku, Some(0));
        assert_eq!(preview.mapping_used.description, Some(1));
        assert_eq!(preview.mapping_used.barcode, Some(2));
        assert_eq!(preview.total_rows, 1);
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(preview.invalid_rows, 0);
        assert_eq!(preview.rows[0].sku.as_deref(), Some("ES-ARROZ"));
        assert_eq!(preview.rows[0].description.as_deref(), Some("Arroz 1kg"));
        assert_eq!(
            preview.rows[0].barcode.as_deref(),
            Some("0012345678905")
        );
        assert!(matches!(preview.rows[0].status, CsvPreviewRowStatus::Ok));

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(imported.total_rows, 1);
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 0);
        assert_eq!(imported.updated, 0);
        assert_eq!(imported.invalid, 0);
        assert_eq!(imported.rows[0].barcode, "0012345678905");
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, sku } => {
                assert_eq!(sku, "ES-ARROZ");
                product_id.clone()
            }
            other => panic!("expected Created, got {other:?}"),
        };

        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        assert_eq!(barcodes.len(), 1);
        assert_eq!(barcodes[0].barcode, "0012345678905");
        match products_service::find_product_by_scan(&pool, "0012345678905").await? {
            ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "ES-ARROZ"),
            other => panic!("scanner lookup must find committed barcode, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn preserve_english_alias_header_preview_and_import_contract(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "sku,name,upc,type,unit,alert_days,notes\n\
                       ENG-001,Whole Milk,0001112223334,Dairy,L,14,keep cold\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(
            preview.headers,
            vec!["sku", "name", "upc", "type", "unit", "alert_days", "notes"]
        );
        assert_eq!(preview.mapping_used.sku, Some(0));
        assert_eq!(preview.mapping_used.description, Some(1));
        assert_eq!(preview.mapping_used.barcode, Some(2));
        assert_eq!(preview.mapping_used.category, Some(3));
        assert_eq!(preview.mapping_used.default_unit, Some(4));
        assert_eq!(preview.mapping_used.default_alert_days_before, Some(5));
        assert_eq!(preview.mapping_used.notes, Some(6));
        assert_eq!(preview.total_rows, 1);
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(preview.invalid_rows, 0);
        assert_eq!(preview.duplicate_sku_count, 0);
        assert_eq!(preview.duplicate_barcode_count, 0);
        assert_eq!(preview.released_sku_count, 0);
        assert_eq!(preview.released_barcode_count, 0);
        assert_eq!(preview.missing_required_count, 0);

        let row = &preview.rows[0];
        assert_eq!(row.row_index, 1);
        assert_eq!(
            row.raw,
            vec![
                "ENG-001",
                "Whole Milk",
                "0001112223334",
                "Dairy",
                "L",
                "14",
                "keep cold"
            ]
        );
        assert_eq!(row.sku.as_deref(), Some("ENG-001"));
        assert_eq!(row.description.as_deref(), Some("Whole Milk"));
        assert_eq!(row.barcode.as_deref(), Some("0001112223334"));
        assert_eq!(row.category.as_deref(), Some("Dairy"));
        assert_eq!(row.default_unit.as_deref(), Some("L"));
        assert_eq!(row.default_alert_days_before, Some(14));
        assert_eq!(row.notes.as_deref(), Some("keep cold"));
        assert!(matches!(row.status, CsvPreviewRowStatus::Ok));

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(imported.total_rows, 1);
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 0);
        assert_eq!(imported.updated, 0);
        assert_eq!(imported.invalid, 0);
        assert_eq!(imported.rows.len(), 1);
        assert_eq!(imported.rows[0].row_index, 1);
        assert_eq!(imported.rows[0].sku, "ENG-001");
        assert_eq!(imported.rows[0].description, "Whole Milk");
        assert_eq!(imported.rows[0].barcode, "0001112223334");
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, sku } => {
                assert_eq!(sku, "ENG-001");
                product_id.clone()
            }
            other => panic!("expected Created, got {other:?}"),
        };

        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        assert_eq!(barcodes.len(), 1);
        assert_eq!(barcodes[0].barcode, "0001112223334");
        assert!(barcodes[0].is_primary);
        match products_service::find_product_by_scan(&pool, "0001112223334").await? {
            ScanSearchResult::Found { product, .. } => {
                assert_eq!(product.sku, "ENG-001");
                assert_eq!(product.description, "Whole Milk");
            }
            other => panic!("scanner lookup must find committed barcode, got {other:?}"),
        }
        match products_service::find_product_by_scan(&pool, "ENG-001").await? {
            ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "ENG-001"),
            other => panic!("scanner lookup must find committed SKU, got {other:?}"),
        }

        println!(
            "PRESERVE_ENG created={} skipped={} updated={} invalid={} barcode={}",
            imported.created,
            imported.skipped,
            imported.updated,
            imported.invalid,
            barcodes[0].barcode
        );
        Ok(())
    }

    // ------------------------------------------------------------
    // Preview — happy path
    // ------------------------------------------------------------

    #[tokio::test]
    async fn preview_classifies_valid_rows_as_ok() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "sku,description,barcode\nSKU-A,Milk 1L,1234567890\n\
                           SKU-B,Bread,2345678901\n";

        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 2);
        assert_eq!(resp.valid_rows, 2);
        assert_eq!(resp.invalid_rows, 0);
        assert_eq!(resp.duplicate_sku_count, 0);
        assert_eq!(resp.duplicate_barcode_count, 0);
        assert_eq!(resp.missing_required_count, 0);
        assert_eq!(resp.headers, vec!["sku", "description", "barcode"]);
        for row in &resp.rows {
            assert!(matches!(row.status, CsvPreviewRowStatus::Ok));
        }
        Ok(())
    }

    #[tokio::test]
    async fn preview_detects_duplicate_sku_against_existing_product(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        // Seed an existing product with SKU "EXIST-001".
        products_service::create_product(
            &pool,
            ProductCreate {
                sku: "EXIST-001".into(),
                description: "Existing".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description\nEXIST-001,New description\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 1);
        assert_eq!(resp.valid_rows, 0);
        assert_eq!(resp.duplicate_sku_count, 1);
        let row = &resp.rows[0];
        match &row.status {
            CsvPreviewRowStatus::DuplicateSku {
                existing_sku,
                existing_product_id,
            } => {
                assert_eq!(existing_sku, "EXIST-001");
                assert!(!existing_product_id.is_empty());
            }
            other => panic!("expected DuplicateSku, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn preview_detects_duplicate_barcode_against_existing_product(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let p = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "BC-OWNER".into(),
                description: "Barcode owner".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: p.id.clone(),
                barcode: "7501234567890".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;

        let csv_content = "sku,description,barcode\nNEW-001,New,7501234567890\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.duplicate_barcode_count, 1);
        let row = &resp.rows[0];
        match &row.status {
            CsvPreviewRowStatus::DuplicateBarcode {
                existing_product_id,
                existing_barcode,
            } => {
                assert_eq!(existing_product_id.as_str(), p.id.as_str());
                assert_eq!(existing_barcode, "7501234567890");
            }
            other => panic!("expected DuplicateBarcode, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn preview_flags_missing_required_fields() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "sku,description\n,No SKU\nSKU-OK,Valid\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 2);
        assert_eq!(resp.missing_required_count, 1);
        assert_eq!(resp.valid_rows, 1);
        match &resp.rows[0].status {
            CsvPreviewRowStatus::MissingRequired { field } => assert_eq!(field, "sku"),
            other => panic!("expected MissingRequired(sku), got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn preview_rejects_when_required_columns_missing(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "foo,bar\n1,2\n";
        let err = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await
        .expect_err("missing required columns must fail");
        assert!(matches!(
            err,
            AppError::Domain(crate::error::DomainError::Validation { .. })
        ));
        Ok(())
    }

    #[tokio::test]
    async fn preview_flags_invalid_alert_days() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content =
            "sku,description,alert_days_before\nSKU-NEG,Negative,-5\nSKU-BIG,Too big,9999\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 2);
        assert_eq!(resp.valid_rows, 0);
        assert!(resp
            .rows
            .iter()
            .all(|r| matches!(r.status, CsvPreviewRowStatus::Invalid { .. })));
        Ok(())
    }

    // ------------------------------------------------------------
    // Preview — unit catalog awareness (Section E)
    // ------------------------------------------------------------

    /// RED: preview must flag unknown unit values with suggested keys.
    #[tokio::test]
    async fn preview_flags_unknown_unit_with_suggestions() -> Result<(), Box<dyn std::error::Error>>
    {
        let pool = fresh_test_pool().await?;
        // "litro" is not in the preset catalog but suggests "L" (Litro) via
        // lexicographic prefix match: 'L' comes before 'litro' in ORDER BY key.
        let csv_content = "sku,description,default_unit\nSKU-UKN,Unknown Unit,litro\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 1);
        let row = &resp.rows[0];
        match &row.status {
            CsvPreviewRowStatus::UnknownUnit {
                raw_value,
                suggested_keys,
            } => {
                assert_eq!(raw_value, "litro");
                // "L" is the closest suggestion (lexicographic prefix match).
                assert!(
                    suggested_keys.iter().any(|k| k == "L"),
                    "expected 'L' in suggestions, got {suggested_keys:?}"
                );
                // The row is still classified as valid (non-blocking).
                assert_eq!(resp.valid_rows, 1);
            }
            other => panic!("expected UnknownUnit, got {other:?}"),
        }
        Ok(())
    }

    /// RED: a row with an unknown unit must still count as valid (warn-and-continue).
    #[tokio::test]
    async fn preview_does_not_block_unknown_unit() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content =
            "sku,description,default_unit\nSKU-OK,Good product,kg\nSKU-UKN,Bad unit,nonexistent\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 2);
        // "kg" is a preset — valid row.
        assert_eq!(resp.valid_rows, 2, "unknown_unit is non-blocking");
        assert_eq!(resp.invalid_rows, 0);
        assert_eq!(resp.missing_required_count, 0);
        assert_eq!(resp.duplicate_sku_count, 0);
        Ok(())
    }

    /// RED: import of an unknown-unit row creates a product with text preserved
    /// and no catalog link; the product surfaces in the audit banner.
    #[tokio::test]
    async fn import_unknown_unit_creates_product_with_text_only(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "sku,description,default_unit\nSKU-UKN,Custom unit product,misunit\n";

        let import_resp = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(import_resp.total_rows, 1);
        assert_eq!(import_resp.created, 1);
        assert_eq!(import_resp.invalid, 0);

        // Verify the product was created with text preserved but no catalog link.
        let product_id = match &import_resp.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let product_detail = crate::services::products::get_product(&pool, product_id).await?;
        let product = &product_detail.product;
        assert_eq!(
            product.default_unit.as_deref(),
            Some("misunit"),
            "unknown unit text must be preserved"
        );
        assert!(
            product.default_unit_id.is_none(),
            "unknown unit must not get a catalog FK"
        );
        Ok(())
    }

    // ------------------------------------------------------------
    // Export products
    // ------------------------------------------------------------

    #[tokio::test]
    async fn export_products_writes_canonical_csv_with_header_and_rows(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;

        let cat_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO categories (id, name, is_active, created_at, updated_at)
             VALUES ($1, 'Dairy', 1, $2, $3)",
        )
        .bind(&cat_id)
        .bind(Utc::now().to_rfc3339())
        .bind(Utc::now().to_rfc3339())
        .execute(&pool)
        .await?;

        let p = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "EXP-001".into(),
                description: "Exported Product".into(),
                category_ids: Some(vec![cat_id.clone()]),
                default_unit: Some("L".into()),
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: Some("note text".into()),
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: p.id.clone(),
                barcode: "EXP-BC".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;

        let dir = tempdir()?;
        let out_path = dir.path().join("products.csv");
        let result = export_products_csv(&pool, &out_path).await?;

        assert_eq!(result.rows_written, 1);
        assert!(result.bytes_written > 0);

        let content = std::fs::read_to_string(&out_path)?;
        let first_line = content.lines().next().unwrap();
        assert_eq!(
            first_line,
            "sku,description,category,default_unit,default_alert_days_before,\
             primary_barcode,additional_barcodes,notes,is_active"
        );
        let data_line = content.lines().nth(1).unwrap();
        assert!(data_line.starts_with("EXP-001,Exported Product,Dairy,L,30,EXP-BC,,note text,true"));
        Ok(())
    }

    #[tokio::test]
    async fn export_products_returns_empty_csv_for_no_products(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let dir = tempdir()?;
        let out_path = dir.path().join("products.csv");
        let result = export_products_csv(&pool, &out_path).await?;

        assert_eq!(result.rows_written, 0);
        let content = std::fs::read_to_string(&out_path)?;
        assert_eq!(
            content.trim_end(),
            "sku,description,category,default_unit,default_alert_days_before,\
             primary_barcode,additional_barcodes,notes,is_active"
        );
        Ok(())
    }

    // ------------------------------------------------------------
    // Export report
    // ------------------------------------------------------------

    #[tokio::test]
    async fn export_report_writes_dashboard_rows_with_filters(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;

        // Seed a store + product + lot.
        let now = Utc::now().to_rfc3339();
        let store_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO stores (id, name, is_active, created_at, updated_at)
             VALUES ($1, 'Export Store', 1, $2, $3)",
        )
        .bind(&store_id)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await?;

        let product = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "EXP-LOT".into(),
                description: "Export Lot".into(),
                category_ids: None,
                default_unit: Some("kg".into()),
                default_unit_id: None,
                default_alert_days_before: 7,
                notes: None,
            },
        )
        .await?;

        let lot_id = Uuid::new_v4().to_string();
        let expiry = (Utc::now().date_naive() + chrono::Duration::days(3))
            .format("%Y-%m-%d")
            .to_string();
        sqlx::query(
            "INSERT INTO expiry_lots (id, product_id, store_id, quantity, unit,
                                      expiry_date, alert_days_before, status,
                                      created_at, updated_at)
             VALUES ($1, $2, $3, 4.0, 'kg', $4, 7, 'active', $5, $6)",
        )
        .bind(&lot_id)
        .bind(&product.id)
        .bind(&store_id)
        .bind(&expiry)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await?;

        let dir = tempdir()?;
        let out_path = dir.path().join("report.csv");
        let result = export_report_csv(
            &pool,
            ReportExportInput {
                store_id: Some(store_id.clone()),
                location_id: None,
                preset: Some(DashboardPreset::All),
                urgency: None,
                path: out_path.to_string_lossy().into_owned(),
            },
        )
        .await?;

        assert_eq!(result.rows_written, 1);
        let content = std::fs::read_to_string(&out_path)?;
        let header = content.lines().next().unwrap();
        assert!(header.contains("lot_id"));
        assert!(header.contains("sku"));
        assert!(header.contains("urgency"));
        assert!(content.contains("EXP-LOT"));
        assert!(content.contains("Export Lot"));
        assert!(content.contains("Export Store"));
        Ok(())
    }

    #[tokio::test]
    async fn export_report_respects_preset_filter() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let dir = tempdir()?;
        let out_path = dir.path().join("report.csv");

        // Empty DB + Expired filter should produce zero data rows.
        let result = export_report_csv(
            &pool,
            ReportExportInput {
                store_id: None,
                location_id: None,
                preset: Some(DashboardPreset::Expired),
                urgency: None,
                path: out_path.to_string_lossy().into_owned(),
            },
        )
        .await?;

        assert_eq!(result.rows_written, 0);
        let content = std::fs::read_to_string(&out_path)?;
        assert_eq!(content.lines().count(), 1, "header only, no data");
        Ok(())
    }

    #[tokio::test]
    async fn read_csv_text_returns_file_contents() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempdir()?;
        let p = dir.path().join("input.csv");
        std::fs::write(&p, "sku,description\nSKU-X,Test\n")?;
        let content = read_csv_text(&p)?;
        assert_eq!(content, "sku,description\nSKU-X,Test\n");
        Ok(())
    }

    // ------------------------------------------------------------
    // format_quantity
    // ------------------------------------------------------------

    #[test]
    fn format_quantity_strips_trailing_zero() {
        assert_eq!(format_quantity(4.0), "4");
        assert_eq!(format_quantity(4.5), "4.5");
        assert_eq!(format_quantity(0.125), "0.125");
    }

    // ------------------------------------------------------------
    // Import — skip strategy
    // ------------------------------------------------------------

    #[tokio::test]
    async fn import_skip_creates_new_products() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content =
            "sku,description,barcode\nSKU-NEW-1,New milk,1234567890\nSKU-NEW-2,New bread,\n";

        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 2);
        assert_eq!(result.created, 2);
        assert_eq!(result.skipped, 0);
        assert_eq!(result.updated, 0);
        assert_eq!(result.invalid, 0);

        for row in &result.rows {
            assert!(matches!(
                &row.outcome,
                CsvImportRowOutcome::Created { sku, .. } if !sku.is_empty()
            ));
        }
        Ok(())
    }

    #[tokio::test]
    async fn import_skip_skips_existing_sku() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        products_service::create_product(
            &pool,
            ProductCreate {
                sku: "EXIST-SKU".into(),
                description: "Existing product".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description\nEXIST-SKU,New desc\nSKU-FRESH,Fresh product\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 2);
        assert_eq!(result.created, 1);
        assert_eq!(result.skipped, 1);

        let skipped_row = result.rows.iter().find(|r| r.sku == "EXIST-SKU").unwrap();
        match &skipped_row.outcome {
            CsvImportRowOutcome::Skipped {
                reason,
                reason_code,
            } => {
                assert!(reason.contains("EXIST-SKU"));
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_SKU_ALREADY_EXISTS),
                    "expected sku_already_exists code for skip-strategy duplicate SKU"
                );
            }
            other => panic!("expected Skipped, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn import_skip_skips_barcode_owned_by_another_product(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let p = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "BC-OWNER".into(),
                description: "Barcode owner".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: p.id.clone(),
                barcode: "7500000000001".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;

        let csv_content = "sku,description,barcode\nSKU-FRESH,Fresh product,7500000000001\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 1);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.created, 0);

        let row = &result.rows[0];
        match &row.outcome {
            CsvImportRowOutcome::Skipped {
                reason,
                reason_code,
            } => {
                assert!(reason.contains("another product"));
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT),
                    "expected barcode_belongs_to_other_product code when barcode is owned by another product"
                );
            }
            other => panic!("expected Skipped, got {other:?}"),
        }
        Ok(())
    }

    // ------------------------------------------------------------
    // Import — update strategy
    // ------------------------------------------------------------

    #[tokio::test]
    async fn import_update_updates_existing_product() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "UPDATE-ME".into(),
                description: "Old description".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description\nUPDATE-ME,Updated description\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Update,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 1);
        assert_eq!(result.updated, 1);
        assert_eq!(result.created, 0);

        let row = &result.rows[0];
        match &row.outcome {
            CsvImportRowOutcome::Updated { sku, product_id } => {
                assert_eq!(sku, "UPDATE-ME");
                assert_eq!(product_id, &existing.id);
            }
            other => panic!("expected Updated, got {other:?}"),
        }

        let updated = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(updated.product.description, "Updated description");
        Ok(())
    }

    #[tokio::test]
    async fn import_update_creates_new_products() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "sku,description\nNEW-A,New A\nNEW-B,New B\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Update,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 2);
        assert_eq!(result.created, 2);
        assert_eq!(result.updated, 0);
        Ok(())
    }

    #[tokio::test]
    async fn import_update_adds_barcode_to_existing_product(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "BC-TARGET".into(),
                description: "Barcode target".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description,barcode\nBC-TARGET,Barcode target,9900001234567\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Update,
            },
        )
        .await?;

        assert_eq!(result.updated, 1);
        assert_eq!(result.created, 0);

        let barcodes = products_service::list_barcodes(&pool, existing.id.clone()).await?;
        assert!(barcodes.iter().any(|b| b.barcode == "9900001234567"));
        Ok(())
    }

    // ------------------------------------------------------------
    // Import — review strategy
    // ------------------------------------------------------------

    #[tokio::test]
    async fn import_review_returns_conflicts_without_changes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        products_service::create_product(
            &pool,
            ProductCreate {
                sku: "REVIEW-SKU".into(),
                description: "Existing".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description\nREVIEW-SKU,Conflicting\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Review,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 1);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.created, 0);
        assert_eq!(result.updated, 0);

        let row = &result.rows[0];
        match &row.outcome {
            CsvImportRowOutcome::Skipped {
                reason,
                reason_code,
            } => {
                assert!(reason.contains("manual resolution"));
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_SKU_CONFLICT_MANUAL),
                    "expected sku_conflict_manual code for review-strategy SKU conflict"
                );
            }
            other => panic!("expected Skipped, got {other:?}"),
        }

        let found = products_service::search_products(
            &pool,
            ProductSearchQuery {
                query: "REVIEW-SKU".into(),
            },
        )
        .await?;
        assert!(!found.is_empty(), "product should still exist");
        assert_eq!(found[0].description, "Existing");
        Ok(())
    }

    // ------------------------------------------------------------
    // Import — validation
    // ------------------------------------------------------------

    #[tokio::test]
    async fn import_rejects_missing_sku() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "sku,description\n,No SKU\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 1);
        assert_eq!(result.invalid, 1);

        let row = &result.rows[0];
        match &row.outcome {
            CsvImportRowOutcome::Invalid {
                reason,
                reason_code,
            } => {
                assert!(reason.contains("SKU"));
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_REQUIRED_FIELD_SKU),
                    "expected required_field_sku code for missing SKU"
                );
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn import_rejects_missing_description() -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let csv_content = "sku,description\nSKU-OK,\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 1);
        assert_eq!(result.invalid, 1);

        let row = &result.rows[0];
        match &row.outcome {
            CsvImportRowOutcome::Invalid {
                reason,
                reason_code,
            } => {
                assert!(reason.contains("Description"));
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_REQUIRED_FIELD_DESCRIPTION),
                    "expected required_field_description code for missing description"
                );
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
        Ok(())
    }

    #[tokio::test]
    async fn import_requires_sku_and_description_columns() -> Result<(), Box<dyn std::error::Error>>
    {
        let pool = fresh_test_pool().await?;
        let csv_content = "name\nJust a name\n";
        let err = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await
        .expect_err("missing SKU/description columns must fail");
        assert!(matches!(
            err,
            AppError::Domain(crate::error::DomainError::Validation { .. })
        ));
        Ok(())
    }

    // ------------------------------------------------------------
    // Released SKU / barcode — preview + import regression suite
    //
    // These tests pin the contract from design §6.6: a retired product's
    // SKU and barcode are released back to the global pool, so a CSV row
    // whose identifier matches *only* a retired product must preview as
    // `ReleasedSku` / `ReleasedBarcode` (counted as `valid_rows`) and must
    // commit as `Created` under every conflict strategy. An active or
    // archived duplicate must keep blocking under the original conflict
    // semantics.
    // ------------------------------------------------------------

    /// Helper: creates a product, then retires it. Returns the retired row
    /// so individual tests can assert against `id` / `lifecycle`.
    async fn seed_retired_product(
        pool: &DbPool,
        sku: &str,
        description: &str,
        barcode: Option<&str>,
        retire_reason: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let product = products_service::create_product(
            pool,
            ProductCreate {
                sku: sku.to_string(),
                description: description.to_string(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        if let Some(bc) = barcode {
            products_service::add_barcode(
                pool,
                ProductBarcodeCreate {
                    product_id: product.id.clone(),
                    barcode: bc.to_string(),
                    barcode_type: None,
                    is_primary: true,
                },
            )
            .await?;
        }
        products_service::retire_product(
            pool,
            RetireProductInput {
                id: product.id.clone(),
                reason: retire_reason.to_string(),
                actor: None,
            },
        )
        .await?;
        Ok(product.id)
    }

    /// Preview: a SKU matching only a retired product emits `ReleasedSku`
    /// and counts as `valid_rows` (import will commit the new product).
    #[tokio::test]
    async fn preview_emits_released_sku_for_retired_only_match(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-SKU",
            "Retired predecessor",
            None,
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description\nRETIRED-SKU,Fresh successor\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 1);
        assert_eq!(
            resp.released_sku_count, 1,
            "released SKU counter must increment"
        );
        assert_eq!(
            resp.duplicate_sku_count, 0,
            "released SKU must NOT count as a duplicate"
        );
        assert_eq!(
            resp.valid_rows, 1,
            "released SKU counts as valid so the import commits it"
        );
        assert_eq!(resp.invalid_rows, 0);
        match &resp.rows[0].status {
            CsvPreviewRowStatus::ReleasedSku {
                existing_sku,
                existing_product_id,
            } => {
                assert_eq!(existing_sku, "RETIRED-SKU");
                assert!(!existing_product_id.is_empty());
            }
            other => panic!("expected ReleasedSku, got {other:?}"),
        }
        Ok(())
    }

    /// Preview: a barcode matching only a retired product emits
    /// `ReleasedBarcode` and counts as `valid_rows`.
    #[tokio::test]
    async fn preview_emits_released_barcode_for_retired_only_match(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-BC",
            "Retired barcode owner",
            Some("7509999999999"),
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description,barcode\nFRESH-BC,Fresh product,7509999999999\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.released_barcode_count, 1);
        assert_eq!(resp.duplicate_barcode_count, 0);
        assert_eq!(resp.valid_rows, 1);
        assert_eq!(resp.invalid_rows, 0);
        match &resp.rows[0].status {
            CsvPreviewRowStatus::ReleasedBarcode {
                existing_barcode,
                existing_product_id,
            } => {
                assert_eq!(existing_barcode, "7509999999999");
                assert!(!existing_product_id.is_empty());
            }
            other => panic!("expected ReleasedBarcode, got {other:?}"),
        }
        Ok(())
    }

    /// Preview: an active (non-retired) duplicate SKU must still emit
    /// `DuplicateSku` — the released-vs-duplicate split is gated on
    /// `lifecycle`, not on "is there a row".
    #[tokio::test]
    async fn preview_active_duplicate_sku_still_emits_duplicate_sku(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        products_service::create_product(
            &pool,
            ProductCreate {
                sku: "ACTIVE-DUP".into(),
                description: "Active row".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description\nACTIVE-DUP,Fresh description\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.duplicate_sku_count, 1);
        assert_eq!(resp.released_sku_count, 0);
        assert_eq!(
            resp.valid_rows, 0,
            "active duplicate must NOT count as valid"
        );
        match &resp.rows[0].status {
            CsvPreviewRowStatus::DuplicateSku {
                existing_sku,
                existing_product_id,
            } => {
                assert_eq!(existing_sku, "ACTIVE-DUP");
                assert!(!existing_product_id.is_empty());
            }
            other => panic!("expected DuplicateSku, got {other:?}"),
        }
        Ok(())
    }

    /// Preview: an active (non-retired) duplicate barcode must still emit
    /// `DuplicateBarcode`. Mirror of the SKU case.
    #[tokio::test]
    async fn preview_active_duplicate_barcode_still_emits_duplicate_barcode(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let owner = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "BC-OWNER".into(),
                description: "Barcode owner".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: owner.id.clone(),
                barcode: "7508888888888".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;

        let csv_content = "sku,description,barcode\nFRESH-OWNER,Fresh,7508888888888\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.duplicate_barcode_count, 1);
        assert_eq!(resp.released_barcode_count, 0);
        assert_eq!(resp.valid_rows, 0);
        match &resp.rows[0].status {
            CsvPreviewRowStatus::DuplicateBarcode {
                existing_barcode,
                existing_product_id,
            } => {
                assert_eq!(existing_barcode, "7508888888888");
                assert_eq!(existing_product_id.as_str(), owner.id.as_str());
            }
            other => panic!("expected DuplicateBarcode, got {other:?}"),
        }
        Ok(())
    }

    /// Preview summary: when a single CSV mixes a released SKU, a released
    /// barcode, and an active duplicate SKU, the three counters partition
    /// the rows correctly and `valid_rows` includes both released counts.
    #[tokio::test]
    async fn preview_summary_partitions_released_and_active_duplicates(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        // Released SKU source.
        seed_retired_product(
            &pool,
            "REL-SKU",
            "Retired SKU predecessor",
            None,
            "Discontinued",
        )
        .await?;
        // Released barcode source (different product, distinct SKU).
        seed_retired_product(
            &pool,
            "REL-BC",
            "Retired barcode predecessor",
            Some("7507777777777"),
            "Discontinued",
        )
        .await?;
        // Active duplicate SKU source.
        products_service::create_product(
            &pool,
            ProductCreate {
                sku: "DUP-SKU".into(),
                description: "Active duplicate".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description,barcode\n\
                           REL-SKU,Fresh A,\n\
                           FRESH-SKU,Fresh B,7507777777777\n\
                           DUP-SKU,Fresh C,\n\
                           BRAND-NEW,Brand new,\n";
        let resp = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: csv_content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(resp.total_rows, 4);
        assert_eq!(resp.released_sku_count, 1);
        assert_eq!(resp.released_barcode_count, 1);
        assert_eq!(resp.duplicate_sku_count, 1);
        assert_eq!(resp.duplicate_barcode_count, 0);
        assert_eq!(
            resp.valid_rows, 3,
            "Ok + ReleasedSku + ReleasedBarcode are valid; DuplicateSku is not"
        );
        assert_eq!(resp.invalid_rows, 1);
        Ok(())
    }

    /// Import (`Skip`): a SKU matching only a retired product must commit
    /// as `Created`, not `Skipped`. The retired row's identifier was
    /// released by `apply_lifecycle_transition` so the new product may
    /// reuse the value (partial unique index excludes the retired row).
    #[tokio::test]
    async fn import_skip_creates_when_sku_matches_only_retired(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-SKU",
            "Retired predecessor",
            None,
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description\nRETIRED-SKU,Fresh successor\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 1);
        assert_eq!(result.created, 1);
        assert_eq!(result.skipped, 0);
        match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { sku, .. } => {
                assert_eq!(sku, "RETIRED-SKU");
            }
            other => panic!("expected Created for retired SKU, got {other:?}"),
        }

        // Verify the new product is active and independent of the retired row.
        let new_id = match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            _ => unreachable!(),
        };
        let detail = products_service::get_product(&pool, new_id).await?;
        assert_eq!(detail.product.lifecycle, Some(ProductLifecycle::Active));
        Ok(())
    }

    /// Import (`Update`): a SKU matching only a retired product must commit
    /// as `Created`, not `Updated` against the retired row. Updates against
    /// retired rows are forbidden by `apply_lifecycle_transition` and would
    /// be wrong semantically.
    #[tokio::test]
    async fn import_update_creates_when_sku_matches_only_retired(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-SKU",
            "Retired predecessor",
            None,
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description\nRETIRED-SKU,Fresh successor\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Update,
            },
        )
        .await?;

        assert_eq!(result.created, 1);
        assert_eq!(result.updated, 0);
        match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { .. } => {}
            other => panic!("expected Created for retired SKU, got {other:?}"),
        }
        Ok(())
    }

    /// Import (`Review`): a SKU matching only a retired product must commit
    /// as `Created`, not `Skipped` with a manual-resolution reason. The
    /// retired row is not a conflict for the import commit.
    #[tokio::test]
    async fn import_review_creates_when_sku_matches_only_retired(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-SKU",
            "Retired predecessor",
            None,
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description\nRETIRED-SKU,Fresh successor\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Review,
            },
        )
        .await?;

        assert_eq!(result.created, 1);
        assert_eq!(result.skipped, 0);
        match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { .. } => {}
            other => panic!("expected Created for retired SKU, got {other:?}"),
        }
        Ok(())
    }

    /// Import (`Skip`): a barcode matching only a retired product must
    /// commit as `Created` and attach the barcode to the new product.
    /// Mirrors the SKU release contract.
    #[tokio::test]
    async fn import_skip_creates_and_attaches_when_barcode_matches_only_retired(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-BC",
            "Retired barcode owner",
            Some("7506666666666"),
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description,barcode\nFRESH-BC,Fresh product,7506666666666\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.created, 1);
        assert_eq!(result.skipped, 0);
        match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { sku, .. } => assert_eq!(sku, "FRESH-BC"),
            other => panic!("expected Created for released barcode, got {other:?}"),
        }

        // Verify the barcode was attached to the new product.
        let new_id = match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            _ => unreachable!(),
        };
        let barcodes = products_service::list_barcodes(&pool, new_id).await?;
        assert!(
            barcodes.iter().any(|b| b.barcode == "7506666666666"),
            "released barcode must attach to the newly created product"
        );
        Ok(())
    }

    /// Regression guard: an active duplicate SKU still skips/updates/reviews
    /// under the original conflict semantics. Released vs. duplicate split
    /// is gated on `lifecycle`, not on the existence of any row.
    #[tokio::test]
    async fn import_skip_still_skips_active_duplicate_sku() -> Result<(), Box<dyn std::error::Error>>
    {
        let pool = fresh_test_pool().await?;
        products_service::create_product(
            &pool,
            ProductCreate {
                sku: "ACTIVE-DUP".into(),
                description: "Active duplicate".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;

        let csv_content = "sku,description\nACTIVE-DUP,Fresh description\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.created, 0);
        assert_eq!(result.skipped, 1);
        match &result.rows[0].outcome {
            CsvImportRowOutcome::Skipped { reason_code, .. } => {
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_SKU_ALREADY_EXISTS),
                    "active duplicate SKU must keep the existing skip semantics"
                );
            }
            other => panic!("expected Skipped for active duplicate, got {other:?}"),
        }
        Ok(())
    }

    /// Regression guard for the manual reproduction case
    /// (`/home/xeworg/Documentos/testimportacion.csv`). When a CSV row's SKU
    /// matches both a retired historical row AND a freshly-committed active
    /// row created earlier in the same import, the `INSERT` will trip the
    /// partial UNIQUE index `uq_products_sku_active WHERE lifecycle !=
    /// 'retired'`. The import must convert that infrastructure error into a
    /// row-level `Skipped` outcome (`reason_code = sku_already_exists`) rather
    /// than bubbling it up as a generic "An internal error occurred" command
    /// failure that aborts the whole import and leaves behind partial state.
    ///
    /// Reproduction recipe:
    /// 1. Seed a retired product for SKU `RETIRED-RACE`.
    /// 2. Drive the import with two rows: one reuses `RETIRED-RACE` (becomes
    ///    a fresh `Created` row), one reuses the same SKU a second time.
    /// 3. The second `INSERT` triggers the UNIQUE violation that used to
    ///    become an internal error.
    #[tokio::test]
    async fn import_sku_race_returns_row_skip_not_internal_error(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        seed_retired_product(
            &pool,
            "RETIRED-RACE",
            "Retired predecessor",
            None,
            "Discontinued",
        )
        .await?;

        let csv_content = "sku,description\n\
                           RETIRED-RACE,Fresh successor A\n\
                           RETIRED-RACE,Fresh successor B\n";
        let result = import_product_csv(
            &pool,
            CsvImportInput {
                content: csv_content.to_string(),
                mapping: CsvColumnMapping::default(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        assert_eq!(result.total_rows, 2);
        assert_eq!(
            result.created, 1,
            "first row should commit by reusing the released identifier"
        );
        assert_eq!(
            result.skipped, 1,
            "second row must be Skipped with reason_code=sku_already_exists, not crash"
        );
        assert_eq!(result.invalid, 0);

        match &result.rows[0].outcome {
            CsvImportRowOutcome::Created { sku, .. } => assert_eq!(sku, "RETIRED-RACE"),
            other => panic!("expected Created for first row, got {other:?}"),
        }
        match &result.rows[1].outcome {
            CsvImportRowOutcome::Skipped { reason_code, .. } => {
                assert_eq!(
                    reason_code.as_deref(),
                    Some(REASON_CODE_SKU_ALREADY_EXISTS),
                    "duplicate SKU must surface a row-level Skip instead of an internal error"
                );
            }
            other => panic!("expected Skipped for second row, got {other:?}"),
        }
        Ok(())
    }

    // ------------------------------------------------------------
    // Multi-barcode CSV round trip and explicit additional_barcodes
    // ------------------------------------------------------------

    /// Synthetic RED: export -> preview -> import into an isolated DB must
    /// preserve the primary barcode plus every semicolon-separated secondary
    /// barcode (including leading zeros), visible in preview and scanner
    /// readback.
    #[tokio::test]
    async fn csv_round_trip_preserves_primary_and_additional_barcodes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let source_pool = fresh_test_pool().await?;
        let source = products_service::create_product(
            &source_pool,
            ProductCreate {
                sku: "RT-MULTI".into(),
                description: "Round trip product".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        for (barcode, is_primary) in [
            ("7501111111111", true),
            ("0002222222222", false),
            ("7503333333333", false),
        ] {
            products_service::add_barcode(
                &source_pool,
                ProductBarcodeCreate {
                    product_id: source.id.clone(),
                    barcode: barcode.into(),
                    barcode_type: None,
                    is_primary,
                },
            )
            .await?;
        }

        let dir = tempdir()?;
        let out_path = dir.path().join("products.csv");
        let exported = export_products_csv(&source_pool, &out_path).await?;
        assert_eq!(exported.rows_written, 1);
        let content = std::fs::read_to_string(&out_path)?;
        assert!(content.contains("primary_barcode,additional_barcodes"));

        let target_pool = fresh_test_pool().await?;
        let preview = preview_product_csv(
            &target_pool,
            CsvPreviewInput {
                content: content.clone(),
                mapping: None,
            },
        )
        .await?;

        let mapping_json = serde_json::to_value(&preview.mapping_used)?;
        assert_eq!(
            mapping_json["additional_barcodes"],
            serde_json::json!(6),
            "exported additional_barcodes header must be auto-detected"
        );
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(preview.rows[0].barcode.as_deref(), Some("7501111111111"));
        let row_json = serde_json::to_value(&preview.rows[0])?;
        assert_eq!(
            row_json["additional_barcodes"],
            serde_json::json!(["0002222222222", "7503333333333"]),
            "preview must expose the secondary barcode list"
        );

        let imported = import_product_csv(
            &target_pool,
            CsvImportInput {
                content: content.clone(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 0);
        assert_eq!(imported.invalid, 0);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, sku } => {
                assert_eq!(sku, "RT-MULTI");
                product_id.clone()
            }
            other => panic!("expected Created, got {other:?}"),
        };

        let barcodes = products_service::list_barcodes(&target_pool, product_id).await?;
        assert_eq!(
            barcodes.len(),
            3,
            "primary plus two additional barcodes must be attached"
        );
        for (code, expected_primary) in [
            ("7501111111111", true),
            ("0002222222222", false),
            ("7503333333333", false),
        ] {
            let matched = barcodes
                .iter()
                .find(|b| b.barcode == code)
                .unwrap_or_else(|| panic!("missing barcode {code}"));
            assert_eq!(matched.is_primary, expected_primary, "code {code}");
            match products_service::find_product_by_scan(&target_pool, code).await? {
                ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "RT-MULTI"),
                other => panic!("scanner must find {code}, got {other:?}"),
            }
        }
        assert!(
            matches!(
                products_service::find_product_by_scan(&target_pool, "2222222222").await?,
                ScanSearchResult::NotFound { .. }
            ),
            "leading zeros must survive round trip exactly"
        );
        Ok(())
    }

    /// Explicit mapping (legacy single-column JSON omits the new field, new
    /// mapping adds `additional_barcodes`) must read arbitrary column names.
    #[tokio::test]
    async fn csv_explicit_additional_mapping_and_legacy_single_mapping(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let mapping: CsvColumnMapping = serde_json::from_value(serde_json::json!({
            "sku": 0,
            "description": 1,
            "barcode": 2,
            "additional_barcodes": 3
        }))?;
        let mapping_json = serde_json::to_value(&mapping)?;
        assert_eq!(mapping_json["additional_barcodes"], serde_json::json!(3));

        let content = "ColA,ColB,ColC,ColD\n\
                       MAP-MULTI,Mapped product,7504444444444,0005555555555;7506666666666\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: Some(mapping.clone()),
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 1);
        let row_json = serde_json::to_value(&preview.rows[0])?;
        assert_eq!(
            row_json["additional_barcodes"],
            serde_json::json!(["0005555555555", "7506666666666"])
        );

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        assert_eq!(
            products_service::list_barcodes(&pool, product_id).await?.len(),
            3
        );

        // Old mapping JSON without `additional_barcodes` keeps single-code behavior.
        let old_pool = fresh_test_pool().await?;
        let old_mapping: CsvColumnMapping = serde_json::from_value(serde_json::json!({
            "sku": 0,
            "description": 1,
            "barcode": 2
        }))?;
        let old_content = "OldA,OldB,OldC\nOLD-MAP,Old single mapping,7501515151515\n";
        let old_preview = preview_product_csv(
            &old_pool,
            CsvPreviewInput {
                content: old_content.to_string(),
                mapping: Some(old_mapping.clone()),
            },
        )
        .await?;
        assert_eq!(old_preview.valid_rows, 1);
        assert_eq!(
            old_preview.rows[0].barcode.as_deref(),
            Some("7501515151515")
        );
        let old_import = import_product_csv(
            &old_pool,
            CsvImportInput {
                content: old_content.to_string(),
                mapping: old_mapping,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(old_import.created, 1);
        let old_product_id = match &old_import.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let old_barcodes = products_service::list_barcodes(&old_pool, old_product_id).await?;
        assert_eq!(old_barcodes.len(), 1);
        assert_eq!(old_barcodes[0].barcode, "7501515151515");
        Ok(())
    }

    /// Empty tokens, duplicate tokens, and a secondary repeating the primary
    /// must not create phantom/duplicate barcode rows.
    #[tokio::test]
    async fn csv_additional_blank_and_duplicate_tokens_are_dropped(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let content = "sku,description,primary_barcode,additional_barcodes\n\
                       DBL-1,Blank and duplicate tokens,7500000000001, ; 0000000000002 ;; 0000000000002 ; 7500000000001 ; 7500000000003 ; \n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 1);
        let row_json = serde_json::to_value(&preview.rows[0])?;
        assert_eq!(
            row_json["additional_barcodes"],
            serde_json::json!(["0000000000002", "7500000000003"])
        );

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        assert_eq!(barcodes.len(), 3, "no empty or duplicate barcode rows");
        assert!(barcodes.iter().all(|b| !b.barcode.is_empty()));
        assert!(barcodes.iter().any(|b| b.barcode == "0000000000002"));
        Ok(())
    }

    /// A secondary barcode owned by another non-retired product blocks the
    /// whole new row under the existing strategy outcomes without touching the
    /// owner or creating a partial product/counters.
    #[tokio::test]
    async fn csv_additional_active_conflict_blocks_row_without_partial_state(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        for strategy in [
            ConflictStrategy::Skip,
            ConflictStrategy::Update,
            ConflictStrategy::Review,
        ] {
            let pool = fresh_test_pool().await?;
            let owner = products_service::create_product(
                &pool,
                ProductCreate {
                    sku: "CONF-OWNER".into(),
                    description: "Barcode owner".into(),
                    category_ids: None,
                    default_unit: None,
                    default_unit_id: None,
                    default_alert_days_before: 30,
                    notes: None,
                },
            )
            .await?;
            products_service::add_barcode(
                &pool,
                ProductBarcodeCreate {
                    product_id: owner.id.clone(),
                    barcode: "7509999999999".into(),
                    barcode_type: None,
                    is_primary: true,
                },
            )
            .await?;

            let content = "sku,description,primary_barcode,additional_barcodes\n\
                           CONF-NEW,Conflicting row,7508888888888,7509999999999;7507777777777\n";
            let preview = preview_product_csv(
                &pool,
                CsvPreviewInput {
                    content: content.to_string(),
                    mapping: None,
                },
            )
            .await?;
            assert_eq!(preview.valid_rows, 0, "strategy {strategy:?}");
            assert_eq!(preview.duplicate_barcode_count, 1, "strategy {strategy:?}");
            match &preview.rows[0].status {
                CsvPreviewRowStatus::DuplicateBarcode {
                    existing_barcode,
                    existing_product_id,
                } => {
                    assert_eq!(existing_barcode, "7509999999999");
                    assert_eq!(existing_product_id.as_str(), owner.id.as_str());
                }
                other => panic!("expected DuplicateBarcode, got {other:?}"),
            }

            let imported = import_product_csv(
                &pool,
                CsvImportInput {
                    content: content.to_string(),
                    mapping: preview.mapping_used,
                    strategy,
                },
            )
            .await?;
            assert_eq!(imported.created, 0, "strategy {strategy:?}");
            assert_eq!(imported.updated, 0, "strategy {strategy:?}");
            assert_eq!(imported.invalid, 0, "strategy {strategy:?}");
            assert_eq!(imported.skipped, 1, "strategy {strategy:?}");
            let expected_code = match strategy {
                ConflictStrategy::Review => REASON_CODE_BARCODE_CONFLICT_MANUAL,
                _ => REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT,
            };
            match &imported.rows[0].outcome {
                CsvImportRowOutcome::Skipped { reason_code, .. } => {
                    assert_eq!(reason_code.as_deref(), Some(expected_code));
                }
                other => panic!("expected Skipped for {strategy:?}, got {other:?}"),
            }

            assert!(
                crate::db::repositories::products::find_by_sku_exact(&pool, "CONF-NEW")
                    .await?
                    .is_none(),
                "blocked row must not create a partial product"
            );
            let owner_barcodes = products_service::list_barcodes(&pool, owner.id).await?;
            assert_eq!(owner_barcodes.len(), 1);
            assert_eq!(owner_barcodes[0].barcode, "7509999999999");
            match products_service::find_product_by_scan(&pool, "7509999999999").await? {
                ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "CONF-OWNER"),
                other => panic!("owner barcode must remain, got {other:?}"),
            }
            assert!(matches!(
                products_service::find_product_by_scan(&pool, "7507777777777").await?,
                ScanSearchResult::NotFound { .. }
            ));
        }
        Ok(())
    }

    /// Released secondary barcodes stay reusable/pass-through; preview shows
    /// the advisory and import attaches all codes to the new product.
    #[tokio::test]
    async fn csv_additional_released_barcode_is_reused_and_attached(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let retired_id = seed_retired_product(
            &pool,
            "RET-ADD",
            "Retired additional owner",
            Some("7501212121212"),
            "Discontinued",
        )
        .await?;
        let content = "sku,description,primary_barcode,additional_barcodes\n\
                       NEW-REL,Released additional,7501313131313,7501212121212;0001414141414\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(preview.released_barcode_count, 1);
        match &preview.rows[0].status {
            CsvPreviewRowStatus::ReleasedBarcode {
                existing_barcode, ..
            } => assert_eq!(existing_barcode, "7501212121212"),
            other => panic!("expected ReleasedBarcode, got {other:?}"),
        }

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 0);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        assert_eq!(barcodes.len(), 3);
        assert!(barcodes.iter().any(|b| b.barcode == "7501212121212" && !b.is_primary));
        assert!(barcodes.iter().any(|b| b.barcode == "0001414141414" && !b.is_primary));
        let retired = products_service::list_barcodes(&pool, retired_id).await?;
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0].barcode, "7501212121212");
        Ok(())
    }

    /// Update on an existing SKU updates fields and adds the secondary set
    /// without duplicating or replacing the existing primary designation.
    #[tokio::test]
    async fn csv_update_existing_attaches_additional_without_overwriting_primary(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "UPD-MULTI".into(),
                description: "Old description".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: existing.id.clone(),
                barcode: "7500000000001".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;
        let content = "sku,description,primary_barcode,additional_barcodes\n\
                       UPD-MULTI,Updated multi,7500000000001,0000000000003;7500000000004\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        let row_json = serde_json::to_value(&preview.rows[0])?;
        assert_eq!(
            row_json["additional_barcodes"],
            serde_json::json!(["0000000000003", "7500000000004"])
        );

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used,
                strategy: ConflictStrategy::Update,
            },
        )
        .await?;
        assert_eq!(imported.updated, 1);
        assert_eq!(imported.created, 0);
        let detail = products_service::get_product(&pool, existing.id).await?;
        assert_eq!(detail.product.description, "Updated multi");
        assert_eq!(detail.barcodes.len(), 3);
        let primary: Vec<_> = detail.barcodes.iter().filter(|b| b.is_primary).collect();
        assert_eq!(primary.len(), 1);
        assert_eq!(primary[0].barcode, "7500000000001");
        assert!(detail.barcodes.iter().any(|b| b.barcode == "0000000000003"));
        assert!(detail.barcodes.iter().any(|b| b.barcode == "7500000000004"));
        Ok(())
    }

    /// Invalid secondary token rejects the row before any product/barcode write.
    #[tokio::test]
    async fn csv_invalid_additional_barcode_rejects_without_partial_state(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let too_long = "x".repeat(65);
        let content = format!(
            "sku,description,primary_barcode,additional_barcodes\n\
             BAD-ADD,Bad additional,7500000000001,{too_long}\n"
        );
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.clone(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 0);
        assert_eq!(preview.invalid_rows, 1);
        assert!(matches!(preview.rows[0].status, CsvPreviewRowStatus::Invalid { .. }));

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content,
                mapping: preview.mapping_used,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 0);
        assert_eq!(imported.invalid, 1);
        assert!(
            crate::db::repositories::products::find_by_sku_exact(&pool, "BAD-ADD")
                .await?
                .is_none()
        );
        assert!(
            crate::db::repositories::products::find_by_barcode_exact(&pool, "7500000000001")
                .await?
                .is_none()
        );
        Ok(())
    }

    /// PRESERVE: a semicolon in the ordinary single `barcode` column is a
    /// literal valid barcode and must never be split into extra codes.
    #[tokio::test]
    async fn csv_literal_semicolon_primary_barcode_is_not_split(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "sku,description,barcode\n\
                       SEMI-1,Literal semicolon,ABC;DEF123\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(preview.rows[0].barcode.as_deref(), Some("ABC;DEF123"));

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        assert_eq!(barcodes.len(), 1);
        assert_eq!(barcodes[0].barcode, "ABC;DEF123");
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "ABC;DEF123").await?,
            ScanSearchResult::Found { .. }
        ));
        for split in ["ABC", "DEF123"] {
            assert!(matches!(
                products_service::find_product_by_scan(&pool, split).await?,
                ScanSearchResult::NotFound { .. }
            ));
        }
        Ok(())
    }

    /// PRESERVE/UPDATE: updating an existing SKU skips a conflicting secondary
    /// owned by another product (without reassigning it) and still attaches the
    /// remaining free barcodes from the same set.
    #[tokio::test]
    async fn csv_update_skips_conflicting_additional_and_preserves_owner(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let target = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "UPD-CONFLICT".into(),
                description: "Before update".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        let owner = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "OWNER-CONF".into(),
                description: "Barcode owner".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: owner.id.clone(),
                barcode: "7502222222222".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;

        let content = "sku,description,primary_barcode,additional_barcodes\n\
                       UPD-CONFLICT,Updated conflict,7500000000009,7502222222222;0003333333333\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used,
                strategy: ConflictStrategy::Update,
            },
        )
        .await?;
        assert_eq!(imported.updated, 1);
        assert_eq!(imported.created, 0);
        assert_eq!(imported.skipped, 0);
        assert_eq!(imported.invalid, 0);

        let detail = products_service::get_product(&pool, target.id).await?;
        assert_eq!(detail.product.description, "Updated conflict");
        let codes: Vec<&str> = detail.barcodes.iter().map(|b| b.barcode.as_str()).collect();
        assert!(codes.contains(&"7500000000009"));
        assert!(codes.contains(&"0003333333333"));
        assert!(!codes.contains(&"7502222222222"));

        let owner_barcodes = products_service::list_barcodes(&pool, owner.id).await?;
        assert_eq!(owner_barcodes.len(), 1);
        assert_eq!(owner_barcodes[0].barcode, "7502222222222");
        match products_service::find_product_by_scan(&pool, "7502222222222").await? {
            ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "OWNER-CONF"),
            other => panic!("owner barcode must remain, got {other:?}"),
        }
        match products_service::find_product_by_scan(&pool, "0003333333333").await? {
            ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "UPD-CONFLICT"),
            other => panic!("free leading-zero code must attach, got {other:?}"),
        }
        Ok(())
    }

    /// F1 regression: explicit `additional_barcodes: null` is a real opt-out
    /// ("Not mapped") while a missing key still auto-detects the canonical
    /// header. `mapping_used` stays number|null and round-trips safely.
    #[tokio::test]
    async fn csv_explicit_null_additional_mapping_opts_out_while_missing_autodetects(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let content = "sku,description,primary_barcode,additional_barcodes\n\
                       NULL-MAP,Explicitly unmapped,7501234567890,0001111222333;7509999888777\n";
        let explicit_null: CsvColumnMapping = serde_json::from_value(serde_json::json!({
            "sku": 0,
            "description": 1,
            "barcode": 2,
            "additional_barcodes": null
        }))?;

        let pool = fresh_test_pool().await?;
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: Some(explicit_null.clone()),
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 1);
        assert_eq!(
            serde_json::to_value(&preview.rows[0])?["additional_barcodes"],
            serde_json::json!([]),
            "explicit null additional_barcodes mapping must not auto-detect"
        );
        let used_json = serde_json::to_value(&preview.mapping_used)?;
        assert_eq!(used_json["additional_barcodes"], serde_json::Value::Null);
        let used_roundtrip: CsvColumnMapping = serde_json::from_value(used_json)?;
        let preview_roundtrip = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: Some(used_roundtrip),
            },
        )
        .await?;
        assert_eq!(
            serde_json::to_value(&preview_roundtrip.rows[0])?["additional_barcodes"],
            serde_json::json!([])
        );

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: explicit_null,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let codes: Vec<String> = products_service::list_barcodes(&pool, product_id)
            .await?
            .into_iter()
            .map(|b| b.barcode)
            .collect();
        assert_eq!(
            codes,
            vec!["7501234567890".to_string()],
            "explicit null mapping must not import auto-detected secondary codes"
        );
        for extra in ["0001111222333", "7509999888777"] {
            assert!(matches!(
                products_service::find_product_by_scan(&pool, extra).await?,
                ScanSearchResult::NotFound { .. }
            ));
        }

        // Missing key (legacy partial mapping) must keep auto-detecting.
        let omitted: CsvColumnMapping = serde_json::from_value(serde_json::json!({
            "sku": 0,
            "description": 1,
            "barcode": 2
        }))?;
        let auto_pool = fresh_test_pool().await?;
        let auto_preview = preview_product_csv(
            &auto_pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: Some(omitted),
            },
        )
        .await?;
        assert_eq!(
            serde_json::to_value(&auto_preview.rows[0])?["additional_barcodes"],
            serde_json::json!(["0001111222333", "7509999888777"])
        );
        assert_eq!(
            serde_json::to_value(&auto_preview.mapping_used)?["additional_barcodes"],
            serde_json::json!(3)
        );
        let auto_import = import_product_csv(
            &auto_pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: auto_preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(auto_import.created, 1);
        let auto_id = match &auto_import.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        assert_eq!(products_service::list_barcodes(&auto_pool, auto_id).await?.len(), 3);
        Ok(())
    }

    /// F2 regression: literal semicolon and backslash secondary barcodes must
    /// survive canonical export -> preview -> fresh import -> scan/list via
    /// escaping, while normal semicolon-separated lists still split.
    #[tokio::test]
    async fn csv_additional_literal_semicolon_and_backslash_roundtrip_escaped(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let source = fresh_test_pool().await?;
        let escaped = products_service::create_product(
            &source,
            ProductCreate {
                sku: "ESC-SEC".into(),
                description: "Escaped secondary".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        for (code, is_primary) in [
            ("7500000000001", true),
            ("ABC;DEF123", false),
            ("A\\B", false),
        ] {
            products_service::add_barcode(
                &source,
                ProductBarcodeCreate {
                    product_id: escaped.id.clone(),
                    barcode: code.into(),
                    barcode_type: None,
                    is_primary,
                },
            )
            .await?;
        }
        let plain = products_service::create_product(
            &source,
            ProductCreate {
                sku: "PLAIN-LIST".into(),
                description: "Plain secondary list".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        for (code, is_primary) in [
            ("7500000000002", true),
            ("0001111222333", false),
            ("7509999888777", false),
        ] {
            products_service::add_barcode(
                &source,
                ProductBarcodeCreate {
                    product_id: plain.id.clone(),
                    barcode: code.into(),
                    barcode_type: None,
                    is_primary,
                },
            )
            .await?;
        }

        let dir = tempdir()?;
        let out_path = dir.path().join("products.csv");
        let exported = export_products_csv(&source, &out_path).await?;
        assert_eq!(exported.rows_written, 2);
        let content = std::fs::read_to_string(&out_path)?;
        assert!(
            content.contains(r"ABC\;DEF123"),
            "canonical export must escape a literal semicolon in a secondary barcode"
        );
        assert!(
            content.contains(r"A\\B"),
            "canonical export must escape a literal backslash in a secondary barcode"
        );

        let target = fresh_test_pool().await?;
        let preview = preview_product_csv(
            &target,
            CsvPreviewInput {
                content: content.clone(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 2);
        let escaped_row = preview
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("ESC-SEC"))
            .expect("escaped preview row");
        let mut escaped_preview = escaped_row.additional_barcodes.clone();
        escaped_preview.sort();
        let mut expected_escaped = vec!["ABC;DEF123".to_string(), "A\\B".to_string()];
        expected_escaped.sort();
        assert_eq!(escaped_preview, expected_escaped);
        let plain_row = preview
            .rows
            .iter()
            .find(|r| r.sku.as_deref() == Some("PLAIN-LIST"))
            .expect("plain preview row");
        let mut expected_plain =
            vec!["0001111222333".to_string(), "7509999888777".to_string()];
        expected_plain.sort();
        assert_eq!(plain_row.additional_barcodes, expected_plain);

        let imported = import_product_csv(
            &target,
            CsvImportInput {
                content: content.clone(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 2);
        assert_eq!(imported.skipped, 0);
        assert_eq!(imported.invalid, 0);
        let escaped_id = match &imported
            .rows
            .iter()
            .find(|r| r.sku == "ESC-SEC")
            .expect("escaped import row")
            .outcome
        {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let mut escaped_codes: Vec<String> = products_service::list_barcodes(&target, escaped_id)
            .await?
            .into_iter()
            .map(|b| b.barcode)
            .collect();
        escaped_codes.sort();
        let mut expected_codes = vec![
            "7500000000001".to_string(),
            "ABC;DEF123".to_string(),
            "A\\B".to_string(),
        ];
        expected_codes.sort();
        assert_eq!(escaped_codes, expected_codes);
        match products_service::find_product_by_scan(&target, "ABC;DEF123").await? {
            ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "ESC-SEC"),
            other => panic!("literal semicolon barcode must scan, got {other:?}"),
        }
        match products_service::find_product_by_scan(&target, "A\\B").await? {
            ScanSearchResult::Found { product, .. } => assert_eq!(product.sku, "ESC-SEC"),
            other => panic!("literal backslash barcode must scan, got {other:?}"),
        }
        for split in ["ABC", "DEF123"] {
            assert!(matches!(
                products_service::find_product_by_scan(&target, split).await?,
                ScanSearchResult::NotFound { .. }
            ));
        }
        let plain_id = match &imported
            .rows
            .iter()
            .find(|r| r.sku == "PLAIN-LIST")
            .expect("plain import row")
            .outcome
        {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let mut plain_codes: Vec<String> = products_service::list_barcodes(&target, plain_id)
            .await?
            .into_iter()
            .map(|b| b.barcode)
            .collect();
        plain_codes.sort();
        let mut expected_plain_codes = vec![
            "7500000000002".to_string(),
            "0001111222333".to_string(),
            "7509999888777".to_string(),
        ];
        expected_plain_codes.sort();
        assert_eq!(plain_codes, expected_plain_codes);
        Ok(())
    }

    // ------------------------------------------------------------
    // Repeated SKU rows with distinct UPC values (CSV correction)
    // ------------------------------------------------------------

    /// RED: a `upc,sku,description` file that repeats a new SKU for each UPC
    /// must preview as one create plus one attach and commit one product whose
    /// primary and secondary UPCs both resolve to that SKU.
    #[tokio::test]
    async fn csv_repeated_sku_new_product_creates_once_with_all_upcs(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "upc,sku,description\n\
                       7501111111111,REP-NEW,Repeated product\n\
                       0002222222222,REP-NEW,Repeated product\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;

        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.invalid_rows, 0);
        assert_eq!(preview.duplicate_sku_count, 0);
        assert_eq!(preview.duplicate_barcode_count, 0);
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 1);
        assert_eq!(preview_json["attach_barcode_count"], 1);
        assert_eq!(preview_json["already_attached_count"], 0);
        assert_eq!(
            serde_json::to_value(&preview.rows[0].status)?["kind"],
            "ok"
        );
        let second_status = serde_json::to_value(&preview.rows[1].status)?;
        assert_eq!(second_status["kind"], "attach_barcode");
        assert_eq!(second_status["existing_sku"], "REP-NEW");
        assert!(second_status["existing_product_id"].is_null());

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;

        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 1);
        assert_eq!(import_json["attached"], 1);
        assert_eq!(import_json["skipped"], 0);
        assert_eq!(import_json["updated"], 0);
        assert_eq!(import_json["invalid"], 0);
        let first_outcome = serde_json::to_value(&imported.rows[0].outcome)?;
        let second_outcome = serde_json::to_value(&imported.rows[1].outcome)?;
        assert_eq!(first_outcome["action"], "created");
        assert_eq!(second_outcome["action"], "attached");
        let product_id = first_outcome["product_id"]
            .as_str()
            .expect("created product id")
            .to_string();
        assert_eq!(second_outcome["product_id"], product_id);
        assert_eq!(second_outcome["sku"], "REP-NEW");

        let detail = products_service::get_product(&pool, product_id.clone()).await?;
        assert_eq!(detail.product.sku, "REP-NEW");
        assert_eq!(detail.product.description, "Repeated product");
        assert_eq!(detail.barcodes.len(), 2);
        let primary: Vec<_> = detail.barcodes.iter().filter(|b| b.is_primary).collect();
        assert_eq!(primary.len(), 1);
        assert_eq!(primary[0].barcode, "7501111111111");
        assert!(detail
            .barcodes
            .iter()
            .any(|b| b.barcode == "0002222222222" && !b.is_primary));

        for code in ["7501111111111", "0002222222222", "REP-NEW"] {
            match products_service::find_product_by_scan(&pool, code).await? {
                ScanSearchResult::Found { product, .. } => {
                    assert_eq!(product.id, product_id, "scan {code}");
                    assert_eq!(product.sku, "REP-NEW", "scan {code}");
                }
                other => panic!("expected scan {code} to resolve, got {other:?}"),
            }
        }
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "2222222222").await?,
            ScanSearchResult::NotFound { .. }
        ));

        let dir = tempdir()?;
        let export_path = dir.path().join("products.csv");
        let exported = export_products_csv(&pool, &export_path).await?;
        assert_eq!(exported.rows_written, 1);
        let exported_csv = std::fs::read_to_string(&export_path)?;
        let mut reader = csv::Reader::from_reader(exported_csv.as_bytes());
        let headers = reader.headers()?.clone();
        let records: Vec<csv::StringRecord> =
            reader.records().collect::<Result<_, _>>()?;
        assert_eq!(records.len(), 1);
        let cell = |name: &str| -> &str {
            let idx = headers
                .iter()
                .position(|h| h == name)
                .expect("export header");
            records[0].get(idx).unwrap_or("")
        };
        assert_eq!(cell("sku"), "REP-NEW");
        assert_eq!(cell("primary_barcode"), "7501111111111");
        assert!(cell("additional_barcodes").contains("0002222222222"));
        Ok(())
    }

    /// RED: a repeated SKU whose active product already exists must preview as
    /// actionable attach rows and, under ordinary Skip confirmation, append
    /// the new UPCs without editing metadata or replacing the primary code.
    /// Re-importing the same file is idempotent.
    #[tokio::test]
    async fn csv_repeated_sku_existing_active_appends_upcs_preserving_primary_and_metadata(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "REP-EXIST".into(),
                description: "Repeated existing".into(),
                category_ids: None,
                default_unit: Some("units".into()),
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: Some("keep note".into()),
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: existing.id.clone(),
                barcode: "7503333333333".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;
        let before = products_service::get_product(&pool, existing.id.clone()).await?;
        let content = "upc,sku,description,unit,notes\n\
                       0004444444444,REP-EXIST,Repeated existing,units,keep note\n\
                       7505555555555,REP-EXIST,Repeated existing,units,keep note\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.invalid_rows, 0);
        assert_eq!(preview.duplicate_sku_count, 0);
        assert_eq!(preview.duplicate_barcode_count, 0);
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 0);
        assert_eq!(preview_json["attach_barcode_count"], 2);
        assert_eq!(preview_json["already_attached_count"], 0);
        for row in &preview.rows {
            let status = serde_json::to_value(&row.status)?;
            assert_eq!(status["kind"], "attach_barcode");
            assert_eq!(status["existing_product_id"], existing.id);
            assert_eq!(status["existing_sku"], "REP-EXIST");
        }

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 0);
        assert_eq!(import_json["attached"], 2);
        assert_eq!(import_json["skipped"], 0);
        assert_eq!(import_json["updated"], 0);
        assert_eq!(import_json["invalid"], 0);
        for row in &imported.rows {
            let outcome = serde_json::to_value(&row.outcome)?;
            assert_eq!(outcome["action"], "attached");
            assert_eq!(outcome["product_id"], existing.id);
            assert_eq!(outcome["sku"], "REP-EXIST");
        }

        let after = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(after.product.description, before.product.description);
        assert_eq!(after.product.notes, before.product.notes);
        assert_eq!(after.product.default_unit, before.product.default_unit);
        assert_eq!(after.product.default_unit_id, before.product.default_unit_id);
        assert_eq!(
            after.product.default_alert_days_before,
            before.product.default_alert_days_before
        );
        assert_eq!(after.product.updated_at, before.product.updated_at);
        assert_eq!(after.barcodes.len(), 3);
        let primaries: Vec<_> = after.barcodes.iter().filter(|b| b.is_primary).collect();
        assert_eq!(primaries.len(), 1);
        assert_eq!(primaries[0].barcode, "7503333333333");
        for code in ["7503333333333", "0004444444444", "7505555555555"] {
            match products_service::find_product_by_scan(&pool, code).await? {
                ScanSearchResult::Found { product, .. } => {
                    assert_eq!(product.sku, "REP-EXIST", "scan {code}")
                }
                other => panic!("expected scan {code}, got {other:?}"),
            }
        }
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "4444444444").await?,
            ScanSearchResult::NotFound { .. }
        ));

        // Re-importing the same group is a no-op and reports no new attaches.
        let replay_preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(replay_preview.valid_rows, 2);
        assert_eq!(replay_preview.duplicate_sku_count, 0);
        let replay_json = serde_json::to_value(&replay_preview)?;
        assert_eq!(replay_json["create_product_count"], 0);
        assert_eq!(replay_json["attach_barcode_count"], 0);
        assert_eq!(replay_json["already_attached_count"], 2);
        for row in &replay_preview.rows {
            let status = serde_json::to_value(&row.status)?;
            assert_eq!(status["kind"], "barcode_already_attached");
            assert_eq!(status["existing_product_id"], existing.id);
        }
        let replay_import = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: replay_preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let replay_import_json = serde_json::to_value(&replay_import)?;
        assert_eq!(replay_import_json["created"], 0);
        assert_eq!(replay_import_json["attached"], 0);
        assert_eq!(replay_import_json["skipped"], 2);
        let replayed = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(replayed.barcodes.len(), 3);
        assert_eq!(replayed.product.updated_at, before.product.updated_at);
        Ok(())
    }

    /// Reject counterexample: repeated SKU rows with mixed metadata are not a
    /// compatible group and preserve existing row-by-row outcomes.
    #[tokio::test]
    async fn csv_repeated_sku_mixed_metadata_preserves_single_row_conflict_semantics(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        // New SKU with different descriptions: first creates, second keeps
        // the legacy Skip duplicate-SKU outcome and its UPC is not attached.
        let new_pool = fresh_test_pool().await?;
        let content = "upc,sku,description\n\
                       7500101010101,MIX-NEW,First description\n\
                       0000202020202,MIX-NEW,Second description\n";
        let preview = preview_product_csv(
            &new_pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.valid_rows, 2);
        assert!(preview
            .rows
            .iter()
            .all(|r| matches!(r.status, CsvPreviewRowStatus::Ok)));
        let imported = import_product_csv(
            &new_pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 1);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let detail = products_service::get_product(&new_pool, product_id).await?;
        assert_eq!(detail.product.description, "First description");
        assert_eq!(detail.barcodes.len(), 1);
        assert_eq!(detail.barcodes[0].barcode, "7500101010101");
        assert!(matches!(
            products_service::find_product_by_scan(&new_pool, "0000202020202").await?,
            ScanSearchResult::NotFound { .. }
        ));

        // Existing active SKU whose stored metadata differs from an otherwise
        // compatible repeated group: auto-attach must not bypass the conflict.
        let pool = fresh_test_pool().await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "MIX-EXIST".into(),
                description: "Stored description".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: existing.id.clone(),
                barcode: "7504444444444".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;
        let before = products_service::get_product(&pool, existing.id.clone()).await?;
        let conflict_content = "upc,sku,description\n\
                                7505555555555,MIX-EXIST,Different description\n\
                                0006666666666,MIX-EXIST,Different description\n";
        let conflict_preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: conflict_content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(conflict_preview.valid_rows, 0);
        assert_eq!(conflict_preview.duplicate_sku_count, 2);
        assert!(conflict_preview
            .rows
            .iter()
            .all(|r| matches!(r.status, CsvPreviewRowStatus::DuplicateSku { .. })));
        let conflict_import = import_product_csv(
            &pool,
            CsvImportInput {
                content: conflict_content.to_string(),
                mapping: conflict_preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(conflict_import.created, 0);
        assert_eq!(conflict_import.skipped, 2);
        let after = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(after.product.description, before.product.description);
        assert_eq!(after.product.updated_at, before.product.updated_at);
        assert_eq!(after.barcodes.len(), 1);
        assert_eq!(after.barcodes[0].barcode, "7504444444444");
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "0006666666666").await?,
            ScanSearchResult::NotFound { .. }
        ));
        Ok(())
    }

    /// Reject counterexample: a code owned by another active/archived product
    /// blocks the whole repeated group without creating or mutating either
    /// product, leaving the owner's barcode intact.
    #[tokio::test]
    async fn csv_repeated_sku_other_owner_blocks_group_without_changes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        for existing_target in [false, true] {
            let pool = fresh_test_pool().await?;
            let owner = products_service::create_product(
                &pool,
                ProductCreate {
                    sku: "REP-OWNER".into(),
                    description: "Other owner".into(),
                    category_ids: None,
                    default_unit: None,
                    default_unit_id: None,
                    default_alert_days_before: 30,
                    notes: None,
                },
            )
            .await?;
            products_service::add_barcode(
                &pool,
                ProductBarcodeCreate {
                    product_id: owner.id.clone(),
                    barcode: "7506666666666".into(),
                    barcode_type: None,
                    is_primary: true,
                },
            )
            .await?;

            let (sku, description) = if existing_target {
                let target = products_service::create_product(
                    &pool,
                    ProductCreate {
                        sku: "REP-TARGET".into(),
                        description: "Existing target".into(),
                        category_ids: None,
                        default_unit: None,
                        default_unit_id: None,
                        default_alert_days_before: 30,
                        notes: None,
                    },
                )
                .await?;
                products_service::add_barcode(
                    &pool,
                    ProductBarcodeCreate {
                        product_id: target.id.clone(),
                        barcode: "7508888888888".into(),
                        barcode_type: None,
                        is_primary: true,
                    },
                )
                .await?;
                ("REP-TARGET", "Existing target")
            } else {
                ("REP-CONFLICT", "Conflicting product")
            };
            let content = format!(
                "upc,sku,description\n\
                 7506666666666,{sku},{description}\n\
                 0007777777777,{sku},{description}\n"
            );
            let preview = preview_product_csv(
                &pool,
                CsvPreviewInput {
                    content: content.clone(),
                    mapping: None,
                },
            )
            .await?;
            assert_eq!(preview.valid_rows, 0, "existing_target={existing_target}");
            assert_eq!(
                preview.duplicate_barcode_count, 2,
                "existing_target={existing_target}"
            );
            let preview_json = serde_json::to_value(&preview)?;
            assert_eq!(preview_json["create_product_count"], 0);
            assert_eq!(preview_json["attach_barcode_count"], 0);
            for row in &preview.rows {
                let status = serde_json::to_value(&row.status)?;
                assert_eq!(status["kind"], "duplicate_barcode");
                assert_eq!(status["existing_product_id"], owner.id);
                assert_eq!(status["existing_barcode"], "7506666666666");
            }

            let imported = import_product_csv(
                &pool,
                CsvImportInput {
                    content: content.clone(),
                    mapping: preview.mapping_used.clone(),
                    strategy: ConflictStrategy::Skip,
                },
            )
            .await?;
            assert_eq!(imported.created, 0, "existing_target={existing_target}");
            assert_eq!(imported.skipped, 2, "existing_target={existing_target}");
            let import_json = serde_json::to_value(&imported)?;
            assert_eq!(import_json["attached"], 0);
            for row in &imported.rows {
                let outcome = serde_json::to_value(&row.outcome)?;
                assert_eq!(outcome["action"], "skipped");
                assert_eq!(
                    outcome["reason_code"],
                    REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT
                );
            }

            let owner_codes = products_service::list_barcodes(&pool, owner.id.clone()).await?;
            assert_eq!(owner_codes.len(), 1);
            assert_eq!(owner_codes[0].barcode, "7506666666666");
            match products_service::find_product_by_scan(&pool, "7506666666666").await? {
                ScanSearchResult::Found { product, .. } => {
                    assert_eq!(product.sku, "REP-OWNER")
                }
                other => panic!("owner scan must remain, got {other:?}"),
            }
            assert!(matches!(
                products_service::find_product_by_scan(&pool, "0007777777777").await?,
                ScanSearchResult::NotFound { .. }
            ));
            if existing_target {
                let target = crate::db::repositories::products::find_by_sku_exact(
                    &pool,
                    "REP-TARGET",
                )
                .await?
                .expect("existing target");
                let target_codes = products_service::list_barcodes(&pool, target.id).await?;
                assert_eq!(target_codes.len(), 1);
                assert_eq!(target_codes[0].barcode, "7508888888888");
            } else {
                assert!(matches!(
                    products_service::find_product_by_scan(&pool, "REP-CONFLICT").await?,
                    ScanSearchResult::NotFound { .. }
                ));
            }
        }
        Ok(())
    }

    /// Reject counterexample: an archived SKU owner is not auto-attached or
    /// revived by a compatible repeated group.
    #[tokio::test]
    async fn csv_repeated_sku_archived_owner_is_not_revived(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let archived = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "REP-ARCH".into(),
                description: "Archived product".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: archived.id.clone(),
                barcode: "7508888000001".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;
        products_service::archive_product(&pool, archived.id.clone()).await?;
        let before = products_service::get_product(&pool, archived.id.clone()).await?;
        let content = "upc,sku,description\n\
                       0008888000002,REP-ARCH,Archived product\n\
                       0008888000003,REP-ARCH,Archived product\n";

        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 0);
        assert_eq!(preview.duplicate_sku_count, 2);
        assert!(preview
            .rows
            .iter()
            .all(|r| matches!(r.status, CsvPreviewRowStatus::DuplicateSku { .. })));
        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 0);
        assert_eq!(imported.skipped, 2);
        assert_eq!(serde_json::to_value(&imported)?["attached"], 0);
        let after = products_service::get_product(&pool, archived.id.clone()).await?;
        assert_eq!(after.product.lifecycle, before.product.lifecycle);
        assert_eq!(after.product.is_active, before.product.is_active);
        assert_eq!(after.product.description, before.product.description);
        assert_eq!(after.barcodes.len(), 1);
        assert_eq!(after.barcodes[0].barcode, "7508888000001");
        Ok(())
    }

    /// A compatible repeated group for a retired-only SKU still follows the
    /// released-identifier contract: one fresh active product with all codes,
    /// original retired owner untouched.
    #[tokio::test]
    async fn csv_repeated_sku_retired_owner_creates_one_fresh_product(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let retired_id = seed_retired_product(
            &pool,
            "REP-RET",
            "Retired predecessor",
            Some("7509999999999"),
            "Discontinued",
        )
        .await?;
        let content = "upc,sku,description\n\
                       7501010101010,REP-RET,Fresh successor\n\
                       0002020202020,REP-RET,Fresh successor\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.duplicate_sku_count, 0);
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 1);
        assert_eq!(preview_json["attach_barcode_count"], 1);
        assert_eq!(
            serde_json::to_value(&preview.rows[0].status)?["kind"],
            "released_sku"
        );
        let second_status = serde_json::to_value(&preview.rows[1].status)?;
        assert_eq!(second_status["kind"], "attach_barcode");
        assert!(second_status["existing_product_id"].is_null());

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 1);
        assert_eq!(import_json["attached"], 1);
        assert_eq!(import_json["skipped"], 0);
        let first_outcome = serde_json::to_value(&imported.rows[0].outcome)?;
        assert_eq!(first_outcome["action"], "created");
        let new_id = first_outcome["product_id"]
            .as_str()
            .expect("new product id")
            .to_string();
        assert_eq!(
            serde_json::to_value(&imported.rows[1].outcome)?["product_id"],
            new_id
        );
        let fresh = products_service::get_product(&pool, new_id).await?;
        assert_eq!(fresh.product.lifecycle, Some(ProductLifecycle::Active));
        assert_eq!(fresh.barcodes.len(), 2);
        for code in ["7501010101010", "0002020202020"] {
            match products_service::find_product_by_scan(&pool, code).await? {
                ScanSearchResult::Found { product, .. } => assert_eq!(product.id, fresh.product.id),
                other => panic!("expected fresh scan {code}, got {other:?}"),
            }
        }
        let retired = products_service::get_product(&pool, retired_id).await?;
        assert_eq!(retired.product.lifecycle, Some(ProductLifecycle::Retired));
        assert_eq!(retired.barcodes.len(), 1);
        assert_eq!(retired.barcodes[0].barcode, "7509999999999");
        Ok(())
    }

    /// Explicit `additional_barcodes: null` ("Not mapped") still opts out of
    /// the optional list column while repeated SKU rows attach their mapped
    /// UPC column and already-attached codes are idempotent no-ops.
    #[tokio::test]
    async fn csv_repeated_sku_respects_explicit_null_additional_mapping(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "REP-OPT".into(),
                description: "Optional product".into(),
                category_ids: None,
                default_unit: None,
                default_unit_id: None,
                default_alert_days_before: 30,
                notes: None,
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: existing.id.clone(),
                barcode: "7501212121212".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;
        let content = "upc,sku,description,additional_barcodes\n\
                       7501212121212,REP-OPT,Optional product,9990000000001\n\
                       0002323232323,REP-OPT,Optional product,9990000000002\n";
        let mapping: CsvColumnMapping = serde_json::from_value(serde_json::json!({
            "sku": 1,
            "description": 2,
            "barcode": 0,
            "additional_barcodes": null
        }))?;
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: Some(mapping.clone()),
            },
        )
        .await?;
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.duplicate_sku_count, 0);
        assert_eq!(preview.duplicate_barcode_count, 0);
        assert_eq!(
            serde_json::to_value(&preview.mapping_used)?["additional_barcodes"],
            serde_json::Value::Null
        );
        for row in &preview.rows {
            assert!(row.additional_barcodes.is_empty());
        }
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 0);
        assert_eq!(preview_json["attach_barcode_count"], 1);
        assert_eq!(preview_json["already_attached_count"], 1);
        assert_eq!(
            serde_json::to_value(&preview.rows[0].status)?["kind"],
            "barcode_already_attached"
        );
        assert_eq!(
            serde_json::to_value(&preview.rows[1].status)?["kind"],
            "attach_barcode"
        );

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping,
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 0);
        assert_eq!(import_json["attached"], 1);
        assert_eq!(import_json["skipped"], 1);
        assert_eq!(
            serde_json::to_value(&imported.rows[0].outcome)?["reason_code"],
            "barcode_already_attached"
        );
        assert_eq!(
            serde_json::to_value(&imported.rows[1].outcome)?["action"],
            "attached"
        );
        let detail = products_service::get_product(&pool, existing.id.clone()).await?;
        let codes: Vec<&str> = detail.barcodes.iter().map(|b| b.barcode.as_str()).collect();
        assert!(codes.contains(&"7501212121212"));
        assert!(codes.contains(&"0002323232323"));
        assert!(!codes.contains(&"9990000000001"));
        assert!(!codes.contains(&"9990000000002"));
        for unmapped in ["9990000000001", "9990000000002"] {
            assert!(matches!(
                products_service::find_product_by_scan(&pool, unmapped).await?,
                ScanSearchResult::NotFound { .. }
            ));
        }
        Ok(())
    }

    /// Barcode uniqueness counterexample: two compatible repeated groups in the
    /// same file sharing a UPC cannot both claim it; the later group is blocked
    /// without a partial product or silently dropped barcode.
    #[tokio::test]
    async fn csv_repeated_sku_cross_group_shared_barcode_blocks_later_group(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "upc,sku,description\n\
                       7509090909091,UNIQ-A,First repeated\n\
                       0009090909092,UNIQ-A,First repeated\n\
                       0009090909092,UNIQ-B,Second repeated\n\
                       0009090909093,UNIQ-B,Second repeated\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 1);
        assert_eq!(import_json["attached"], 1);
        assert_eq!(import_json["skipped"], 2);
        for row in &imported.rows {
            let outcome = serde_json::to_value(&row.outcome)?;
            if row.sku == "UNIQ-B" {
                assert_eq!(outcome["action"], "skipped");
                assert_eq!(
                    outcome["reason_code"],
                    REASON_CODE_BARCODE_BELONGS_TO_OTHER_PRODUCT
                );
            }
        }
        let first = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected first group Created, got {other:?}"),
        };
        let first_codes = products_service::list_barcodes(&pool, first).await?;
        assert_eq!(first_codes.len(), 2);
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "UNIQ-B").await?,
            ScanSearchResult::NotFound { .. }
        ));
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "0009090909093").await?,
            ScanSearchResult::NotFound { .. }
        ));
        Ok(())
    }

    /// Invalid repeated-group row stays visible as Invalid and never blocks or
    /// hides the compatible valid rows of the same SKU.
    #[tokio::test]
    async fn csv_repeated_sku_invalid_row_is_not_hidden(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let pool = fresh_test_pool().await?;
        let too_long = "x".repeat(65);
        let content = format!(
            "upc,sku,description\n\
             7507070707071,INVALID-GRP,Repeated valid\n\
             {too_long},INVALID-GRP,Repeated valid\n\
             0007070707072,INVALID-GRP,Repeated valid\n"
        );
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.clone(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.total_rows, 3);
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.invalid_rows, 1);
        assert!(matches!(preview.rows[1].status, CsvPreviewRowStatus::Invalid { .. }));
        assert_eq!(
            serde_json::to_value(&preview.rows[1].status)?["kind"],
            "invalid"
        );
        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content,
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        assert_eq!(imported.attached, 1);
        assert_eq!(imported.invalid, 1);
        assert!(matches!(
            imported.rows[1].outcome,
            CsvImportRowOutcome::Invalid { .. }
        ));
        let product = products_service::get_product(
            &pool,
            match &imported.rows[0].outcome {
                CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
                other => panic!("expected Created, got {other:?}"),
            },
        )
        .await?;
        assert_eq!(product.barcodes.len(), 2);
        Ok(())
    }

    /// RED: the ordinary `upc,sku,description` repeated layout targets an
    /// existing active product by SKU even when that product carries locally
    /// enriched catalog metadata (category, unit, notes, alert days) that the
    /// CSV does not map. Absent file fields must not be compared to defaults or
    /// overwritten; missing distinct primary UPCs attach and re-import is a
    /// no-op.
    #[tokio::test]
    async fn csv_repeated_sku_existing_active_with_local_metadata_attaches_by_sku(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let category = products_service::create_category(
            &pool,
            crate::dto::products::CategoryCreate {
                name: "Local category".into(),
            },
        )
        .await?;
        let existing = products_service::create_product(
            &pool,
            ProductCreate {
                sku: "REP-LOCAL".into(),
                description: "Local metadata product".into(),
                category_ids: Some(vec![category.id.clone()]),
                default_unit: Some("units".into()),
                default_unit_id: None,
                default_alert_days_before: 90,
                notes: Some("Local note".into()),
            },
        )
        .await?;
        products_service::add_barcode(
            &pool,
            ProductBarcodeCreate {
                product_id: existing.id.clone(),
                barcode: "7501111111111".into(),
                barcode_type: None,
                is_primary: true,
            },
        )
        .await?;
        let before = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(before.product.notes.as_deref(), Some("Local note"));
        assert_eq!(before.product.default_alert_days_before, 90);
        assert_eq!(before.product.category_ids, vec![category.id.clone()]);
        assert_eq!(before.product.default_unit.as_deref(), Some("units"));

        let content = "upc,sku,description\n\
                       0002222222222,REP-LOCAL,Local metadata product\n\
                       7503333333333,REP-LOCAL,Local metadata product\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.invalid_rows, 0);
        assert_eq!(preview.duplicate_sku_count, 0);
        assert_eq!(preview.duplicate_barcode_count, 0);
        assert!(preview.mapping_used.notes.is_none());
        assert!(preview.mapping_used.category.is_none());
        assert!(preview.mapping_used.default_unit.is_none());
        assert!(preview.mapping_used.default_alert_days_before.is_none());
        assert!(preview
            .mapping_used
            .additional_barcodes
            .flatten()
            .is_none());
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 0);
        assert_eq!(preview_json["attach_barcode_count"], 2);
        assert_eq!(preview_json["already_attached_count"], 0);
        for row in &preview.rows {
            let status = serde_json::to_value(&row.status)?;
            assert_eq!(status["kind"], "attach_barcode");
            assert_eq!(status["existing_product_id"], existing.id);
            assert_eq!(status["existing_sku"], "REP-LOCAL");
        }

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 0);
        assert_eq!(import_json["attached"], 2);
        assert_eq!(import_json["skipped"], 0);
        assert_eq!(import_json["updated"], 0);
        assert_eq!(import_json["invalid"], 0);
        for row in &imported.rows {
            let outcome = serde_json::to_value(&row.outcome)?;
            assert_eq!(outcome["action"], "attached");
            assert_eq!(outcome["product_id"], existing.id);
            assert_eq!(outcome["sku"], "REP-LOCAL");
        }

        let after = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(after.product.description, before.product.description);
        assert_eq!(after.product.notes, before.product.notes);
        assert_eq!(after.product.default_unit, before.product.default_unit);
        assert_eq!(after.product.default_unit_id, before.product.default_unit_id);
        assert_eq!(after.product.unit_type, before.product.unit_type);
        assert_eq!(
            after.product.default_alert_days_before,
            before.product.default_alert_days_before
        );
        assert_eq!(after.product.category_ids, before.product.category_ids);
        assert_eq!(after.product.updated_at, before.product.updated_at);
        assert_eq!(after.barcodes.len(), 3);
        let primaries: Vec<_> = after.barcodes.iter().filter(|b| b.is_primary).collect();
        assert_eq!(primaries.len(), 1);
        assert_eq!(primaries[0].barcode, "7501111111111");
        for code in ["7501111111111", "0002222222222", "7503333333333"] {
            match products_service::find_product_by_scan(&pool, code).await? {
                ScanSearchResult::Found { product, .. } => {
                    assert_eq!(product.id, existing.id, "scan {code}")
                }
                other => panic!("expected scan {code}, got {other:?}"),
            }
        }
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "2222222222").await?,
            ScanSearchResult::NotFound { .. }
        ));

        // Re-import is idempotent: all codes now already attached, no dupes.
        let replay_preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(replay_preview.valid_rows, 2);
        assert_eq!(replay_preview.duplicate_sku_count, 0);
        let replay_json = serde_json::to_value(&replay_preview)?;
        assert_eq!(replay_json["create_product_count"], 0);
        assert_eq!(replay_json["attach_barcode_count"], 0);
        assert_eq!(replay_json["already_attached_count"], 2);
        for row in &replay_preview.rows {
            assert_eq!(
                serde_json::to_value(&row.status)?["kind"],
                "barcode_already_attached"
            );
        }
        let replay_import = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: replay_preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let replay_import_json = serde_json::to_value(&replay_import)?;
        assert_eq!(replay_import_json["created"], 0);
        assert_eq!(replay_import_json["attached"], 0);
        assert_eq!(replay_import_json["skipped"], 2);
        let replayed = products_service::get_product(&pool, existing.id.clone()).await?;
        assert_eq!(replayed.product.notes, before.product.notes);
        assert_eq!(replayed.product.default_alert_days_before, 90);
        assert_eq!(replayed.product.category_ids, before.product.category_ids);
        assert_eq!(replayed.product.updated_at, before.product.updated_at);
        assert_eq!(replayed.barcodes.len(), 3);
        Ok(())
    }

    /// Narrow compatibility guard: repeated rows with the same regular UPC
    /// column value do not qualify as a repeated-UPC group even when their
    /// optional `additional_barcodes` lists differ; legacy row-by-row strategy
    /// behavior is preserved.
    #[tokio::test]
    async fn csv_repeated_sku_same_primary_with_extra_list_stays_legacy(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "sku,description,upc,additional_barcodes\n\
                       LEGACY-EXTRA,Legacy product,7501111111111,0002222222222\n\
                       LEGACY-EXTRA,Legacy product,7501111111111,0003333333333\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.duplicate_sku_count, 0);
        assert_eq!(preview.duplicate_barcode_count, 0);
        assert!(preview
            .rows
            .iter()
            .all(|r| matches!(r.status, CsvPreviewRowStatus::Ok)));
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 1);
        assert_eq!(preview_json["attach_barcode_count"], 0);

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        assert_eq!(imported.created, 1);
        assert_eq!(imported.skipped, 1);
        assert_eq!(serde_json::to_value(&imported)?["attached"], 0);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let barcodes = products_service::list_barcodes(&pool, product_id).await?;
        let mut codes: Vec<&str> = barcodes.iter().map(|b| b.barcode.as_str()).collect();
        codes.sort();
        assert_eq!(codes, vec!["0002222222222", "7501111111111"]);
        assert!(matches!(
            products_service::find_product_by_scan(&pool, "0003333333333").await?,
            ScanSearchResult::NotFound { .. }
        ));
        Ok(())
    }

    /// A qualifying repeated group (distinct regular mapped UPC values) still
    /// honors auto-detected optional `additional_barcodes` lists for every row.
    #[tokio::test]
    async fn csv_repeated_sku_group_honors_mapped_additional_barcodes(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use crate::dto::scanner::ScanSearchResult;

        let pool = fresh_test_pool().await?;
        let content = "upc,sku,description,additional_barcodes\n\
                       7506000000001,REP-EXTRA,Repeated extras,0007000000001;7507000000002\n\
                       0006000000002,REP-EXTRA,Repeated extras,0007000000003\n";
        let preview = preview_product_csv(
            &pool,
            CsvPreviewInput {
                content: content.to_string(),
                mapping: None,
            },
        )
        .await?;
        assert_eq!(preview.total_rows, 2);
        assert_eq!(preview.valid_rows, 2);
        assert_eq!(preview.duplicate_sku_count, 0);
        let preview_json = serde_json::to_value(&preview)?;
        assert_eq!(preview_json["create_product_count"], 1);
        assert_eq!(preview_json["attach_barcode_count"], 1);
        assert_eq!(
            serde_json::to_value(&preview.rows[0].status)?["kind"],
            "ok"
        );
        assert_eq!(
            serde_json::to_value(&preview.rows[1].status)?["kind"],
            "attach_barcode"
        );

        let imported = import_product_csv(
            &pool,
            CsvImportInput {
                content: content.to_string(),
                mapping: preview.mapping_used.clone(),
                strategy: ConflictStrategy::Skip,
            },
        )
        .await?;
        let import_json = serde_json::to_value(&imported)?;
        assert_eq!(import_json["created"], 1);
        assert_eq!(import_json["attached"], 1);
        assert_eq!(import_json["skipped"], 0);
        let product_id = match &imported.rows[0].outcome {
            CsvImportRowOutcome::Created { product_id, .. } => product_id.clone(),
            other => panic!("expected Created, got {other:?}"),
        };
        let detail = products_service::get_product(&pool, product_id.clone()).await?;
        let mut codes: Vec<&str> = detail.barcodes.iter().map(|b| b.barcode.as_str()).collect();
        codes.sort();
        assert_eq!(
            codes,
            vec![
                "0006000000002",
                "0007000000001",
                "0007000000003",
                "7506000000001",
                "7507000000002",
            ]
        );
        let primaries: Vec<_> = detail.barcodes.iter().filter(|b| b.is_primary).collect();
        assert_eq!(primaries.len(), 1);
        assert_eq!(primaries[0].barcode, "7506000000001");
        for code in [
            "7506000000001",
            "0006000000002",
            "0007000000001",
            "0007000000003",
            "7507000000002",
        ] {
            match products_service::find_product_by_scan(&pool, code).await? {
                ScanSearchResult::Found { product, .. } => {
                    assert_eq!(product.id, product_id, "scan {code}")
                }
                other => panic!("expected scan {code}, got {other:?}"),
            }
        }
        Ok(())
    }
}
