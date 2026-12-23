//! Locale-aware user-visible message lookup.
//!
//! This module owns the English and Spanish strings for the small set of
//! user-visible backend errors that are surfaced verbatim by the UI over IPC.
//!
//! ## Design
//!
//! All strings are returned via [`user_message`], which takes a [`UserMessage`]
//! variant and a [`Locale`]. The function is the **single source of truth** for
//! the message text — services pass a typed variant, never a raw string, so
//! that the locale lookup happens exactly once at the call site.
//!
//! Unknown message kinds return `None` from [`parse_user_message_kind`] so the
//! caller can fall back to the original English string. Developer-only errors
//! (`DomainError::Internal`, tracing logs) are NEVER routed through this module.
//!
//! ## Scope
//!
//! The following strings are in scope; all other backend messages stay English:
//!
//! | Message | English | Spanish |
//! |---------|---------|---------|
//! | `InvalidDateFormat` | `Invalid {label} format: \`{value}\` (expected YYYY-MM-DD)` | `Formato de {label} no válido: \`{value}\` (se esperaba YYYY-MM-DD)` |
//! | `InvertedDateRange` | `date_from \`{from}\` must be on or before date_to \`{to}\`` | `date_from \`{from}\` debe ser igual o anterior a date_to \`{to}\`` |
//! | `QuantityNonNegative` | `Quantity must be non-negative, got {value}` | `La cantidad debe ser no negativa, se recibió {value}` |
//! | `QuantityPositive` | `Quantity must be positive, got {value}` | `La cantidad debe ser positiva, se recibió {value}` |
//! | `AlertDaysNegative` | `Default alert days before cannot be negative` | `Los días de alerta predeterminados no pueden ser negativos` |
//! | `AlertDaysExceedsMax` | `Default alert days exceeds maximum of {max}` | `Los días de alerta predeterminados exceden el máximo de {max}` |
//! | `SkuColumnNotDetected` | `SKU column not detected. Ensure the CSV has a "sku" or "SKU" header.` | `No se detectó la columna SKU. Asegúrate de que el CSV tenga una cabecera "sku" o "SKU".` |
//! | `DescriptionColumnNotDetected` | `Description column not detected. Ensure the CSV has a "description" or "Descripción" header.` | `No se detectó la columna Descripción. Asegúrate de que el CSV tenga una cabecera "description" o "Descripción".` |
//! | `LocationRequired` | `Please select a location` | `Selecciona una ubicación` |
//! | `SkuEmpty` | `SKU cannot be empty` | `El SKU no puede estar vacío` |
//! | `SkuTooLong { max }` | `SKU exceeds maximum length of {max} characters` | `El SKU excede la longitud máxima de {max} caracteres` |
//! | `DescriptionEmpty` | `Description cannot be empty` | `La descripción no puede estar vacía` |
//! | `DescriptionTooLong { max }` | `Description exceeds maximum length of {max} characters` | `La descripción excede la longitud máxima de {max} caracteres` |
//! | `BarcodeEmpty` | `Barcode cannot be empty` | `El código de barras no puede estar vacío` |
//! | `BarcodeTooLong { max }` | `Barcode exceeds maximum length of {max} characters` | `El código de barras excede la longitud máxima de {max} caracteres` |
//! | `BarcodeInvalidChars` | `Barcode contains invalid characters` | `El código de barras contiene caracteres no válidos` |
//! | `NameEmpty` | `Name cannot be empty` | `El nombre no puede estar vacío` |
//! | `NameTooLong { max }` | `Name exceeds maximum length of {max} characters` | `El nombre excede la longitud máxima de {max} caracteres` |
//! | `ScanValueEmpty` | `Scan value cannot be empty` | `El valor escaneado no puede estar vacío` |
//! | `LanguageNotAllowed { value }` | `language must be one of {en, es}, got \`{value}\`` | `el idioma debe ser uno de {en, es}, se recibió \`{value}\`` |
//! | `ProductArchivedForBarcode` | `Cannot add barcode to an archived product` | `No se puede agregar un código de barras a un producto archivado` |
//! | `InactiveStoreLocation` | `Cannot add location to an inactive store` | `No se puede agregar una ubicación a una tienda inactiva` |
//! | `RestoreRequiresConfirmation` | `Restore requires explicit user confirmation.` | `La restauración requiere confirmación explícita del usuario.` |
//! | `UnitStillReferenced` | `Unit is still referenced by product(s) and cannot be archived` | `La unidad todavía está referenciada por producto(s) y no se puede archivar` |
//! | `CannotUpdateLotStatus { status }` | `Cannot update lot: status is \`{status}\`` | `No se puede actualizar el lote: el estado es \`{status}\`` |
//! | `CannotChangeQuantityDirect { quantity, unit }` | `Cannot change quantity of expiry lot directly: quantity must remain {quantity:.2} {unit}. Use movement / adjustment / resolve actions to change it.` | `No se puede cambiar la cantidad del lote de caducidad directamente: la cantidad debe permanecer en {quantity:.2} {unit}. Use las acciones de movimiento / ajuste / resolución para cambiarla.` |
//! | `CannotArchiveLotStatus { status }` | `Cannot archive lot: status is already \`{status}\`` | `No se puede archivar el lote: el estado ya es \`{status}\`` |
//! | `LotNoLongerActive` | `Lot is no longer active and cannot be archived` | `El lote ya no está activo y no se puede archivar` |
//! | `CannotResolveLotStatus { status }` | `Cannot resolve lot: lot is already \`{status}\`` | `No se puede resolver el lote: el lote ya está \`{status}\`` |
//! | `ResolveQuantityExceedsRemaining { requested, unit, available }` | `Cannot resolve {requested:.2} {unit}: only {available:.2} {unit} remain` | `No se pueden resolver {requested:.2} {unit}: solo quedan {available:.2} {unit}` |
//! | `InsufficientBalance { available, requested }` | `Insufficient balance at source location: available={available}, requested={requested}` | `Saldo insuficiente en la ubicación de origen: disponible={available}, solicitado={requested}` |
//! | `LocationInactive` | `Location is inactive` | `La ubicación está inactiva` |
//! | `ResourceNotFound { resource, id }` | `<resource> \`<id>\` not found` | `<resource> \`<id>\` no encontrado` |
//! | `DuplicateField { field, value }` | `uniqueness violation: <field> = \`<value>\` already exists` | `violación de unicidad: <field> = \`<value>\` ya existe` |
//! | `InternalError` | `An internal error occurred. Please try again.` | `Ocurrió un error interno. Por favor, inténtalo de nuevo.` |

use crate::error::AppError;
use crate::pdf::locale::Locale;

/// Curated DaisyUI theme set shipped at v1 GA. The display order mirrors
/// the order the frontend uses in `AVAILABLE_THEMES` so the rejection
/// message is stable. The same constant is consumed by the IPC validator
/// in `commands::stores::validate_theme_value` so the message and the
/// whitelist can never drift apart.
pub const ALLOWED_THEMES: &[&str] = &[
    "caduxo-light",
    "dark",
    "dracula",
    "valentine",
    "luxury",
    "sunset",
    "nord",
];

/// Canonical English list-form used inside the rejection message and its
/// parser prefix. Built from `ALLOWED_THEMES` so the message text and the
/// parser stay in sync with the whitelist. Exposed as `pub` so the IPC
/// validator tests in `commands::stores::tests` can assert the literal
/// rejection text without duplicating the list.
pub const ALLOWED_THEMES_DISPLAY: &str =
    "caduxo-light, dark, dracula, valentine, luxury, sunset, nord";

/// A typed description of a user-visible message.
#[derive(Debug, Clone, PartialEq)]
pub enum UserMessage {
    InvalidDateFormat {
        label: String,
        value: String,
    },
    InvertedDateRange {
        from: String,
        to: String,
    },
    QuantityNonNegative {
        value: f64,
    },
    QuantityPositive {
        value: f64,
    },
    AlertDaysNegative,
    AlertDaysExceedsMax {
        max: i32,
    },
    SkuColumnNotDetected,
    DescriptionColumnNotDetected,
    /// Emitted when the create-lot flow requires a location but the input
    /// has none. The English canonical used to live as a hardcoded Spanish
    /// string in `services::expiry_lots::create_expiry_lot`; aligning it
    /// lets `localize_validation` translate it at the IPC boundary while
    /// preserving a stable persisted database sentinel (`Sin ubicacion`)
    /// elsewhere.
    LocationRequired,
    /// Product catalog validation: SKU is blank.
    SkuEmpty,
    /// Product catalog validation: SKU exceeds the maximum allowed length.
    SkuTooLong {
        max: usize,
    },
    /// Product catalog validation: product description is blank.
    DescriptionEmpty,
    /// Product catalog validation: product description exceeds the maximum
    /// allowed length.
    DescriptionTooLong {
        max: usize,
    },
    /// Product catalog validation: barcode is blank.
    BarcodeEmpty,
    /// Product catalog validation: barcode exceeds the maximum allowed length.
    BarcodeTooLong {
        max: usize,
    },
    /// Product catalog validation: barcode contains control characters.
    BarcodeInvalidChars,
    /// Store / location / category validation: name is blank.
    NameEmpty,
    /// Store / location / category validation: name exceeds the maximum
    /// allowed length.
    NameTooLong {
        max: usize,
    },
    /// Scanner workflow: scanned value is blank.
    ScanValueEmpty,
    /// Settings validation: language is not one of the allowed values
    /// (`en`, `es`).
    LanguageNotAllowed {
        value: String,
    },
    /// Settings validation: theme is not one of the allowed values
    /// (`caduxo-light`, `dark`). Mirrors `LanguageNotAllowed` so the
    /// `update_settings` command can localise the rejection at the IPC
    /// boundary and leave the persisted row untouched.
    ThemeNotAllowed {
        value: String,
    },
    /// Settings validation: scanner FEFO policy is not one of the allowed
    /// values (`suggest_fefo`, `require_fefo`, `manual_lot_choice`).
    /// Introduced by `scanner-quick-operations` (PR 1) so the
    /// `update_settings` command can localise the rejection at the IPC
    /// boundary and leave the persisted row untouched.
    ScannerFefoPolicyNotAllowed {
        value: String,
    },
    /// Settings validation: close-window behaviour is not one of the
    /// allowed values (`minimize_to_tray`, `exit_application`).
    /// Introduced by `scanner-quick-operations` (PR 1) so the
    /// `update_settings` command can localise the rejection at the IPC
    /// boundary and leave the persisted row untouched.
    CloseBehaviorNotAllowed {
        value: String,
    },
    /// Scanner validation: scanned value is blank. Mirrors `ScanValueEmpty`
    /// for the new `resolve_scanner_code` command — same canonical English
    /// text so the parser can round-trip and the localised message can
    /// stay in sync.
    ScannerResolveValueEmpty,
    /// Product catalog business rule: a barcode cannot be added to a
    /// product that has been soft-archived.
    ProductArchivedForBarcode,
    /// Product catalog business rule: a retired product cannot be mutated
    /// by any IPC (archive / unarchive / retire / update_product /
    /// add_barcode / remove_barcode). The retired row is terminal —
    /// design constraint 5 + spec scenario `retired product cannot be
    /// reactivated`. Carries no fields; the parser matches the constant
    /// text round-trip.
    ProductRetiredForMutation,
    /// Product catalog validation: the retire IPC requires a non-blank
    /// `reason` (design constraint 5). The frontend disables the submit
    /// button until the trimmed reason is non-empty; this variant is the
    /// backend's defence-in-depth message if the frontend check slips
    /// through.
    RetireReasonRequired,
    /// Product catalog business rule: a barcode cannot be added to a
    /// retired product. Parallel to `ProductArchivedForBarcode` so the
    /// IPC surface can distinguish archived vs retired in the user
    /// message. The scanner / operational paths are also retired-aware via
    /// the same guard (spec scenario `add_barcode rejects attaching a new
    /// barcode to a retired product`).
    ProductRetiredForBarcode,
    /// Store management business rule: an internal location cannot be
    /// added under a store that has been deactivated.
    InactiveStoreLocation,
    /// Backup/restore business rule: explicit user confirmation is
    /// required before a destructive restore proceeds.
    RestoreRequiresConfirmation,
    /// Unit catalog business rule: a unit cannot be archived while at
    /// least one product still references it.
    UnitStillReferenced,
    /// Expiry lot business rule: cannot update a lot whose status is not
    /// `active`. Carries the offending status (e.g. `archived`, `resolved`)
    /// so the parser can round-trip and the localised message can name it.
    CannotUpdateLotStatus {
        status: String,
    },
    /// Expiry lot business rule: metadata-only update does not allow
    /// changing the quantity. The carried `{quantity, unit}` pair names the
    /// value the lot already holds so the parser can round-trip.
    CannotChangeQuantityDirect {
        quantity: f64,
        unit: String,
    },
    /// Expiry lot business rule: cannot archive a lot whose status is not
    /// `active`. Carries the offending status.
    CannotArchiveLotStatus {
        status: String,
    },
    /// Expiry lot business rule: a concurrent writer archived the lot
    /// between our pre-fetch and the transactional UPDATE. Constant text.
    LotNoLongerActive,
    /// Expiry lot business rule: cannot resolve a lot whose status is not
    /// `active`. Carries the offending status.
    CannotResolveLotStatus {
        status: String,
    },
    /// Expiry lot validation: the requested resolution quantity exceeds
    /// the remaining lot quantity. Both requested and available are carried
    /// so the parser can round-trip and the localised message can name
    /// them; the unit is the same on both sides by construction.
    ResolveQuantityExceedsRemaining {
        requested: f64,
        unit: String,
        available: f64,
    },
    /// Lot movement validation: the requested movement kind is not one of
    /// the known values. Carries the raw input string so the parser can
    /// round-trip and the localised message can name it. Used by
    /// `services::lot_movements::validate_kind` at the command boundary.
    UnknownMovementKind {
        kind: String,
    },
    /// Lot movement validation: an `inventory_adjustment` was submitted
    /// without a `direction` (`increase` / `decrease`). Constant text.
    DirectionRequiredForInventoryAdjustment,
    /// Lot movement validation: a non-`inventory_adjustment` kind was
    /// submitted with a `direction`. Carries the offending kind so the
    /// parser can round-trip and the localised message can name it.
    DirectionOnlyForInventoryAdjustment {
        kind: String,
    },
    /// Lot movement validation: `entry:initial` was submitted with a
    /// source location. Constant text.
    EntryInitialNoSource,
    /// Lot movement validation: `entry:initial` was submitted without a
    /// destination location. Constant text.
    EntryInitialRequiresDestination,
    /// Lot movement validation: `transfer` was submitted without a source
    /// location. Constant text.
    TransferRequiresSource,
    /// Lot movement validation: `transfer` was submitted without a
    /// destination location. Constant text.
    TransferRequiresDestination,
    /// Lot movement validation: `transfer` was submitted with the same
    /// source and destination location. Constant text.
    TransferSourceAndDestinationDiffer,
    /// Lot movement validation: `inventory_adjustment` with
    /// `direction=increase` was submitted with a source location. The
    /// increase kind only writes to a destination; a source is rejected
    /// at the command boundary. Constant text.
    InventoryAdjustmentIncreaseNoSource,
    /// Lot movement validation: `inventory_adjustment` with
    /// `direction=increase` was submitted without a destination location.
    /// Constant text.
    InventoryAdjustmentIncreaseRequiresDestination,
    /// Lot movement validation: `inventory_adjustment` with
    /// `direction=decrease` was submitted with a destination location.
    /// The decrease kind only writes from a source; a destination is
    /// rejected at the command boundary. Constant text.
    InventoryAdjustmentDecreaseNoDestination,
    /// Lot movement validation: `inventory_adjustment` with
    /// `direction=decrease` was submitted without a source location.
    /// Constant text.
    InventoryAdjustmentDecreaseRequiresSource,
    /// Lot movement validation: an exit kind (e.g. `exit:sale`) was
    /// submitted without a source location. Carries the offending kind
    /// so the parser can round-trip and the localised message can name it.
    ExitRequiresSource {
        kind: String,
    },
    /// Lot movement validation: an exit kind (e.g. `exit:sale`) was
    /// submitted with a destination location. Carries the offending kind
    /// so the parser can round-trip and the localised message can name it.
    ExitNoDestination {
        kind: String,
    },
    /// Lot movement validation: a kind that requires notes
    /// (`exit:other`, `exit:inventory_adjustment`, `inventory_adjustment`)
    /// was submitted without notes. Carries the offending kind so the
    /// parser can round-trip and the localised message can name it.
    NotesRequiredForMovement {
        kind: String,
    },
    /// Lot movement validation: an integer-unit product received a
    /// fractional quantity. Carries the offending value so the parser
    /// can round-trip and the localised message can name it. Decimal
    /// units and legacy `None` units are not affected.
    QuantityIntegerFractional {
        value: f64,
    },
    /// Lot movement business rule: the requested quantity exceeds the
    /// available balance at the source location. Both available and
    /// requested are carried so the parser can round-trip and the
    /// localised message can name them.
    InsufficientBalance {
        available: f64,
        requested: f64,
    },
    /// Lot movement business rule: the source or destination location is
    /// inactive. Constant text.
    LocationInactive,
    /// Distributed lot creation validation: the caller submitted an empty
    /// distribution (no allocations). Constant text.
    DistributionEmpty,
    /// Distributed lot creation validation: the same `location_id` appears
    /// more than once across the supplied allocations. Carries the offending
    /// location id so the parser can round-trip and the localised message
    /// can name it.
    DistributionDuplicateLocation {
        location_id: String,
    },
    /// Distributed lot creation validation: an allocation's `location_id`
    /// does not belong to the lot's `store_id`. Carries the offending pair
    /// so the parser can round-trip and the localised message can name it.
    DistributionLocationNotInStore {
        location_id: String,
        store_id: String,
    },
    /// Distributed lot creation validation: the sum of allocation quantities
    /// does not match the lot's total quantity. Both `expected` (lot total)
    /// and `actual` (sum of allocations) are carried so the parser can
    /// round-trip and the localised message can name them.
    DistributionTotalMismatch {
        expected: f64,
        actual: f64,
    },
    /// Backend boundary error: a resource lookup failed at the command
    /// boundary. The carried `{resource, id}` pair (snake_case identifier
    /// plus the original lookup id) matches the canonical English string
    /// produced by `From<AppError> for CommandError` so the parser can
    /// round-trip and `localize_not_found` can rewrite the message in the
    /// active locale. The resource label is **not** translated to a
    /// friendly name — the parent slice intentionally leaves identifier
    /// localization as a non-goal.
    ResourceNotFound {
        resource: String,
        id: String,
    },
    /// Backend boundary error: a uniqueness violation surfaced at the
    /// command boundary. The carried `{field, value}` pair matches the
    /// canonical English string produced by
    /// `From<AppError> for CommandError` (the same string the frontend
    /// defensive regex `/^uniqueness violation: barcode/` matches in
    /// `src/lib/products.ts`). `localize_duplicate_field` rewrites the
    /// message while preserving the structured `field` and `value` for
    /// the frontend dispatch.
    DuplicateField {
        field: String,
        value: String,
    },
    /// Backend boundary error: an infrastructure / internal error reached
    /// the command boundary. Constant text — the original
    /// `InfrastructureError` detail stays in tracing/logs at the call
    /// site and is **never** surfaced to the UI.
    InternalError,
    /// In-app updater unavailable in this build or configuration.
    UpdateUnavailable,
    /// Update check failed (network/feed error); startup hides it.
    UpdateCheckFailed,
    /// The supplied update offer id is missing, mismatched, stale, or replayed.
    UpdateOfferInvalid,
    /// Another update install attempt is already in flight.
    UpdateBusy,
    /// Download or signature verification failed before any backup/install.
    UpdateDownloadFailed,
    /// Pre-update safety backup failed; installation was aborted.
    UpdateBackupFailed,
    /// Installation failed after a validated pre-update snapshot was kept.
    UpdateInstallFailed,
    /// Stock-out reason validation: display name is blank.
    StockOutReasonDisplayNameEmpty,
    /// Stock-out reason validation: display name exceeds maximum length.
    StockOutReasonDisplayNameTooLong {
        max: usize,
    },
    /// Stock-out reason validation: movement kind is not one of the seven V20
    /// stock-out kinds.
    UnknownStockOutMovementKind {
        kind: String,
    },
    /// Lot movement validation: an `exit_reason_id` was supplied but the
    /// reason does not exist in the catalog. Missing ID uses `ResourceNotFound`
    /// instead; this variant is reserved for future structured lookup.
    ExitReasonNotFound {
        id: String,
    },
    /// Lot movement validation: the referenced `exit_reason_id` is archived and
    /// cannot be used for new movements.
    ExitReasonArchived {
        id: String,
    },
    /// Lot movement validation: an `exit_reason_id` was supplied for a
    /// non-stock-out movement kind. Reasons only apply to the seven exit kinds
    /// (exit:waste, exit:expired, exit:damaged, etc.). Sale exits do not use
    /// the catalog.
    ExitReasonNotApplicableToKind {
        reason_id: String,
        reason_kind: String,
        movement_kind: String,
    },
}

/// Returns the user-visible message string for the given kind in the given locale.
/// Developer-only errors are NOT routed through this function.
pub fn user_message(kind: UserMessage, locale: Locale) -> String {
    use Locale as L;
    match (kind, locale) {
        (UserMessage::InvalidDateFormat { label, value }, L::En) => {
            format!("Invalid {label} format: `{value}` (expected YYYY-MM-DD)")
        }
        (UserMessage::InvalidDateFormat { label, value }, L::Es) => {
            format!("Formato de {label} no válido: `{value}` (se esperaba YYYY-MM-DD)")
        }
        (UserMessage::InvertedDateRange { from, to }, L::En) => {
            format!("date_from `{from}` must be on or before date_to `{to}`")
        }
        (UserMessage::InvertedDateRange { from, to }, L::Es) => {
            format!("date_from `{from}` debe ser igual o anterior a date_to `{to}`")
        }
        (UserMessage::QuantityNonNegative { value }, L::En) => {
            format!("Quantity must be non-negative, got {value}")
        }
        (UserMessage::QuantityNonNegative { value }, L::Es) => {
            format!("La cantidad debe ser no negativa, se recibió {value}")
        }
        (UserMessage::QuantityPositive { value }, L::En) => {
            format!("Quantity must be positive, got {value}")
        }
        (UserMessage::QuantityPositive { value }, L::Es) => {
            format!("La cantidad debe ser positiva, se recibió {value}")
        }
        (UserMessage::AlertDaysNegative, L::En) => {
            "Default alert days before cannot be negative".to_string()
        }
        (UserMessage::AlertDaysNegative, L::Es) => {
            "Los días de alerta predeterminados no pueden ser negativos".to_string()
        }
        (UserMessage::AlertDaysExceedsMax { max }, L::En) => {
            format!("Default alert days exceeds maximum of {max}")
        }
        (UserMessage::AlertDaysExceedsMax { max }, L::Es) => {
            format!("Los días de alerta predeterminados exceden el máximo de {max}")
        }
        (UserMessage::SkuColumnNotDetected, L::En) => {
            "SKU column not detected. Ensure the CSV has a \"sku\" or \"SKU\" header.".to_string()
        }
        (UserMessage::SkuColumnNotDetected, L::Es) => {
            "No se detectó la columna SKU. Asegúrate de que el CSV tenga una cabecera \"sku\" o \"SKU\".".to_string()
        }
        (UserMessage::DescriptionColumnNotDetected, L::En) => {
            "Description column not detected. Ensure the CSV has a \"description\" or \"Descripción\" header.".to_string()
        }
        (UserMessage::DescriptionColumnNotDetected, L::Es) => {
            "No se detectó la columna Descripción. Asegúrate de que el CSV tenga una cabecera \"description\" o \"Descripción\".".to_string()
        }
        (UserMessage::LocationRequired, L::En) => "Please select a location".to_string(),
        (UserMessage::LocationRequired, L::Es) => "Selecciona una ubicación".to_string(),
        (UserMessage::SkuEmpty, L::En) => "SKU cannot be empty".to_string(),
        (UserMessage::SkuEmpty, L::Es) => "El SKU no puede estar vacío".to_string(),
        (UserMessage::SkuTooLong { max }, L::En) => {
            format!("SKU exceeds maximum length of {max} characters")
        }
        (UserMessage::SkuTooLong { max }, L::Es) => {
            format!("El SKU excede la longitud máxima de {max} caracteres")
        }
        (UserMessage::DescriptionEmpty, L::En) => "Description cannot be empty".to_string(),
        (UserMessage::DescriptionEmpty, L::Es) => {
            "La descripción no puede estar vacía".to_string()
        }
        (UserMessage::DescriptionTooLong { max }, L::En) => {
            format!("Description exceeds maximum length of {max} characters")
        }
        (UserMessage::DescriptionTooLong { max }, L::Es) => {
            format!("La descripción excede la longitud máxima de {max} caracteres")
        }
        (UserMessage::BarcodeEmpty, L::En) => "Barcode cannot be empty".to_string(),
        (UserMessage::BarcodeEmpty, L::Es) => {
            "El código de barras no puede estar vacío".to_string()
        }
        (UserMessage::BarcodeTooLong { max }, L::En) => {
            format!("Barcode exceeds maximum length of {max} characters")
        }
        (UserMessage::BarcodeTooLong { max }, L::Es) => {
            format!("El código de barras excede la longitud máxima de {max} caracteres")
        }
        (UserMessage::BarcodeInvalidChars, L::En) => {
            "Barcode contains invalid characters".to_string()
        }
        (UserMessage::BarcodeInvalidChars, L::Es) => {
            "El código de barras contiene caracteres no válidos".to_string()
        }
        (UserMessage::NameEmpty, L::En) => "Name cannot be empty".to_string(),
        (UserMessage::NameEmpty, L::Es) => "El nombre no puede estar vacío".to_string(),
        (UserMessage::NameTooLong { max }, L::En) => {
            format!("Name exceeds maximum length of {max} characters")
        }
        (UserMessage::NameTooLong { max }, L::Es) => {
            format!("El nombre excede la longitud máxima de {max} caracteres")
        }
        (UserMessage::ScanValueEmpty, L::En) => "Scan value cannot be empty".to_string(),
        (UserMessage::ScanValueEmpty, L::Es) => {
            "El valor escaneado no puede estar vacío".to_string()
        }
        (UserMessage::LanguageNotAllowed { value }, L::En) => {
            format!("language must be one of {{en, es}}, got `{value}`")
        }
        (UserMessage::LanguageNotAllowed { value }, L::Es) => {
            format!("el idioma debe ser uno de {{en, es}}, se recibió `{value}`")
        }
        (UserMessage::ThemeNotAllowed { value }, L::En) => {
            format!(
                "theme must be one of {{{}}}, got `{value}`",
                ALLOWED_THEMES_DISPLAY
            )
        }
        (UserMessage::ThemeNotAllowed { value }, L::Es) => {
            format!(
                "el tema debe ser uno de {{{}}}, se recibió `{value}`",
                ALLOWED_THEMES_DISPLAY
            )
        }
        (UserMessage::ScannerFefoPolicyNotAllowed { value }, L::En) => {
            format!(
                "scanner_fefo_policy must be one of {{suggest_fefo, require_fefo, manual_lot_choice}}, got `{value}`"
            )
        }
        (UserMessage::ScannerFefoPolicyNotAllowed { value }, L::Es) => {
            format!(
                "scanner_fefo_policy debe ser uno de {{suggest_fefo, require_fefo, manual_lot_choice}}, se recibió `{value}`"
            )
        }
        (UserMessage::CloseBehaviorNotAllowed { value }, L::En) => {
            format!(
                "close_behavior must be one of {{minimize_to_tray, exit_application}}, got `{value}`"
            )
        }
        (UserMessage::CloseBehaviorNotAllowed { value }, L::Es) => {
            format!(
                "close_behavior debe ser uno de {{minimize_to_tray, exit_application}}, se recibió `{value}`"
            )
        }
        (UserMessage::ScannerResolveValueEmpty, L::En) => {
            "Scan value cannot be empty".to_string()
        }
        (UserMessage::ScannerResolveValueEmpty, L::Es) => {
            "El valor escaneado no puede estar vacío".to_string()
        }
        (UserMessage::ProductArchivedForBarcode, L::En) => {
            "Cannot add barcode to an archived product".to_string()
        }
        (UserMessage::ProductArchivedForBarcode, L::Es) => {
            "No se puede agregar un código de barras a un producto archivado".to_string()
        }
        (UserMessage::ProductRetiredForMutation, L::En) => {
            "Cannot modify a retired product".to_string()
        }
        (UserMessage::ProductRetiredForMutation, L::Es) => {
            "No se puede modificar un producto retirado".to_string()
        }
        (UserMessage::RetireReasonRequired, L::En) => {
            "Retire requires a non-empty reason".to_string()
        }
        (UserMessage::RetireReasonRequired, L::Es) => {
            "Retirar requiere una razón no vacía".to_string()
        }
        (UserMessage::ProductRetiredForBarcode, L::En) => {
            "Cannot add barcode to a retired product".to_string()
        }
        (UserMessage::ProductRetiredForBarcode, L::Es) => {
            "No se puede agregar un código de barras a un producto retirado".to_string()
        }
        (UserMessage::InactiveStoreLocation, L::En) => {
            "Cannot add location to an inactive store".to_string()
        }
        (UserMessage::InactiveStoreLocation, L::Es) => {
            "No se puede agregar una ubicación a una tienda inactiva".to_string()
        }
        (UserMessage::RestoreRequiresConfirmation, L::En) => {
            "Restore requires explicit user confirmation.".to_string()
        }
        (UserMessage::RestoreRequiresConfirmation, L::Es) => {
            "La restauración requiere confirmación explícita del usuario.".to_string()
        }
        (UserMessage::UnitStillReferenced, L::En) => {
            "Unit is still referenced by product(s) and cannot be archived".to_string()
        }
        (UserMessage::UnitStillReferenced, L::Es) => {
            "La unidad todavía está referenciada por producto(s) y no se puede archivar".to_string()
        }
        (UserMessage::CannotUpdateLotStatus { status }, L::En) => {
            format!("Cannot update lot: status is `{status}`")
        }
        (UserMessage::CannotUpdateLotStatus { status }, L::Es) => {
            format!("No se puede actualizar el lote: el estado es `{status}`")
        }
        (
            UserMessage::CannotChangeQuantityDirect { quantity, unit },
            L::En,
        ) => {
            format!(
                "Cannot change quantity of expiry lot directly: quantity must remain {quantity:.2} {unit}. Use movement / adjustment / resolve actions to change it."
            )
        }
        (
            UserMessage::CannotChangeQuantityDirect { quantity, unit },
            L::Es,
        ) => {
            format!(
                "No se puede cambiar la cantidad del lote de caducidad directamente: la cantidad debe permanecer en {quantity:.2} {unit}. Use las acciones de movimiento / ajuste / resolución para cambiarla."
            )
        }
        (UserMessage::CannotArchiveLotStatus { status }, L::En) => {
            format!("Cannot archive lot: status is already `{status}`")
        }
        (UserMessage::CannotArchiveLotStatus { status }, L::Es) => {
            format!("No se puede archivar el lote: el estado ya es `{status}`")
        }
        (UserMessage::LotNoLongerActive, L::En) => {
            "Lot is no longer active and cannot be archived".to_string()
        }
        (UserMessage::LotNoLongerActive, L::Es) => {
            "El lote ya no está activo y no se puede archivar".to_string()
        }
        (UserMessage::CannotResolveLotStatus { status }, L::En) => {
            format!("Cannot resolve lot: lot is already `{status}`")
        }
        (UserMessage::CannotResolveLotStatus { status }, L::Es) => {
            format!("No se puede resolver el lote: el lote ya está `{status}`")
        }
        (
            UserMessage::ResolveQuantityExceedsRemaining {
                requested,
                unit,
                available,
            },
            L::En,
        ) => {
            format!(
                "Cannot resolve {requested:.2} {unit}: only {available:.2} {unit} remain"
            )
        }
        (
            UserMessage::ResolveQuantityExceedsRemaining {
                requested,
                unit,
                available,
            },
            L::Es,
        ) => {
            format!(
                "No se pueden resolver {requested:.2} {unit}: solo quedan {available:.2} {unit}"
            )
        }
        (UserMessage::UnknownMovementKind { kind }, L::En) => {
            format!("Unknown movement kind: `{kind}`")
        }
        (UserMessage::UnknownMovementKind { kind }, L::Es) => {
            format!("Tipo de movimiento desconocido: `{kind}`")
        }
        (UserMessage::DirectionRequiredForInventoryAdjustment, L::En) => {
            "direction is required for inventory_adjustment".to_string()
        }
        (UserMessage::DirectionRequiredForInventoryAdjustment, L::Es) => {
            "direction es obligatorio para inventory_adjustment".to_string()
        }
        (UserMessage::DirectionOnlyForInventoryAdjustment { kind }, L::En) => {
            format!("direction is only valid for inventory_adjustment, not `{kind}`")
        }
        (UserMessage::DirectionOnlyForInventoryAdjustment { kind }, L::Es) => {
            format!(
                "direction solo es válido para inventory_adjustment, no para `{kind}`"
            )
        }
        (UserMessage::EntryInitialNoSource, L::En) => {
            "entry:initial must not have a source location".to_string()
        }
        (UserMessage::EntryInitialNoSource, L::Es) => {
            "entry:initial no debe tener ubicación de origen".to_string()
        }
        (UserMessage::EntryInitialRequiresDestination, L::En) => {
            "entry:initial requires a destination location".to_string()
        }
        (UserMessage::EntryInitialRequiresDestination, L::Es) => {
            "entry:initial requiere una ubicación de destino".to_string()
        }
        (UserMessage::TransferRequiresSource, L::En) => {
            "transfer requires a source location".to_string()
        }
        (UserMessage::TransferRequiresSource, L::Es) => {
            "transfer requiere una ubicación de origen".to_string()
        }
        (UserMessage::TransferRequiresDestination, L::En) => {
            "transfer requires a destination location".to_string()
        }
        (UserMessage::TransferRequiresDestination, L::Es) => {
            "transfer requiere una ubicación de destino".to_string()
        }
        (UserMessage::TransferSourceAndDestinationDiffer, L::En) => {
            "transfer source and destination must differ".to_string()
        }
        (UserMessage::TransferSourceAndDestinationDiffer, L::Es) => {
            "el origen y el destino de transfer deben ser distintos".to_string()
        }
        (UserMessage::InventoryAdjustmentIncreaseNoSource, L::En) => {
            "inventory_adjustment with direction=increase must not have a source location"
                .to_string()
        }
        (UserMessage::InventoryAdjustmentIncreaseNoSource, L::Es) => {
            "inventory_adjustment con direction=increase no debe tener ubicación de origen"
                .to_string()
        }
        (
            UserMessage::InventoryAdjustmentIncreaseRequiresDestination,
            L::En,
        ) => {
            "inventory_adjustment with direction=increase requires a destination location"
                .to_string()
        }
        (
            UserMessage::InventoryAdjustmentIncreaseRequiresDestination,
            L::Es,
        ) => {
            "inventory_adjustment con direction=increase requiere una ubicación de destino"
                .to_string()
        }
        (UserMessage::InventoryAdjustmentDecreaseNoDestination, L::En) => {
            "inventory_adjustment with direction=decrease must not have a destination location"
                .to_string()
        }
        (UserMessage::InventoryAdjustmentDecreaseNoDestination, L::Es) => {
            "inventory_adjustment con direction=decrease no debe tener ubicación de destino"
                .to_string()
        }
        (UserMessage::InventoryAdjustmentDecreaseRequiresSource, L::En) => {
            "inventory_adjustment with direction=decrease requires a source location".to_string()
        }
        (UserMessage::InventoryAdjustmentDecreaseRequiresSource, L::Es) => {
            "inventory_adjustment con direction=decrease requiere una ubicación de origen"
                .to_string()
        }
        (UserMessage::ExitRequiresSource { kind }, L::En) => {
            format!("`{kind}` requires a source location")
        }
        (UserMessage::ExitRequiresSource { kind }, L::Es) => {
            format!("`{kind}` requiere una ubicación de origen")
        }
        (UserMessage::ExitNoDestination { kind }, L::En) => {
            format!("`{kind}` must not have a destination location")
        }
        (UserMessage::ExitNoDestination { kind }, L::Es) => {
            format!("`{kind}` no debe tener ubicación de destino")
        }
        (UserMessage::NotesRequiredForMovement { kind }, L::En) => {
            format!("Notes are required for movement kind `{kind}`")
        }
        (UserMessage::NotesRequiredForMovement { kind }, L::Es) => {
            format!("Las notas son obligatorias para el tipo de movimiento `{kind}`")
        }
        (UserMessage::QuantityIntegerFractional { value }, L::En) => {
            format!(
                "Quantity must be a whole number for integer-unit products, got {value}"
            )
        }
        (UserMessage::QuantityIntegerFractional { value }, L::Es) => {
            format!(
                "La cantidad debe ser un número entero para productos con unidad entera, se recibió {value}"
            )
        }
        (
            UserMessage::InsufficientBalance {
                available,
                requested,
            },
            L::En,
        ) => {
            format!(
                "Insufficient balance at source location: available={available}, requested={requested}"
            )
        }
        (
            UserMessage::InsufficientBalance {
                available,
                requested,
            },
            L::Es,
        ) => {
            format!(
                "Saldo insuficiente en la ubicación de origen: disponible={available}, solicitado={requested}"
            )
        }
        (UserMessage::LocationInactive, L::En) => "Location is inactive".to_string(),
        (UserMessage::LocationInactive, L::Es) => "La ubicación está inactiva".to_string(),
        (UserMessage::DistributionEmpty, L::En) => {
            "Distribution must contain at least one allocation".to_string()
        }
        (UserMessage::DistributionEmpty, L::Es) => {
            "La distribución debe contener al menos una asignación".to_string()
        }
        (
            UserMessage::DistributionDuplicateLocation { location_id },
            L::En,
        ) => {
            format!("Location `{location_id}` appears more than once in the distribution")
        }
        (
            UserMessage::DistributionDuplicateLocation { location_id },
            L::Es,
        ) => {
            format!(
                "La ubicación `{location_id}` aparece más de una vez en la distribución"
            )
        }
        (
            UserMessage::DistributionLocationNotInStore {
                location_id,
                store_id,
            },
            L::En,
        ) => {
            format!(
                "Location `{location_id}` does not belong to store `{store_id}`"
            )
        }
        (
            UserMessage::DistributionLocationNotInStore {
                location_id,
                store_id,
            },
            L::Es,
        ) => {
            format!(
                "La ubicación `{location_id}` no pertenece a la tienda `{store_id}`"
            )
        }
        (
            UserMessage::DistributionTotalMismatch { expected, actual },
            L::En,
        ) => {
            format!(
                "Distribution total `{actual:.2}` does not match expected total `{expected:.2}`"
            )
        }
        (
            UserMessage::DistributionTotalMismatch { expected, actual },
            L::Es,
        ) => {
            format!(
                "El total de la distribución `{actual:.2}` no coincide con el total esperado `{expected:.2}`"
            )
        }
        (UserMessage::ResourceNotFound { resource, id }, L::En) => {
            format!("{resource} `{id}` not found")
        }
        (UserMessage::ResourceNotFound { resource, id }, L::Es) => {
            format!("{resource} `{id}` no encontrado")
        }
        (UserMessage::DuplicateField { field, value }, L::En) => {
            format!("uniqueness violation: {field} = `{value}` already exists")
        }
        (UserMessage::DuplicateField { field, value }, L::Es) => {
            format!("violación de unicidad: {field} = `{value}` ya existe")
        }
        (UserMessage::InternalError, L::En) => {
            "An internal error occurred. Please try again.".to_string()
        }
        (UserMessage::InternalError, L::Es) => {
            "Ocurrió un error interno. Por favor, inténtalo de nuevo.".to_string()
        }
        (UserMessage::UpdateUnavailable, L::En) => {
            "Automatic updates are not available in this build.".to_string()
        }
        (UserMessage::UpdateUnavailable, L::Es) => {
            "Las actualizaciones automáticas no están disponibles en esta compilación.".to_string()
        }
        (UserMessage::UpdateCheckFailed, L::En) => {
            "Could not check for updates.".to_string()
        }
        (UserMessage::UpdateCheckFailed, L::Es) => {
            "No se pudo comprobar si hay actualizaciones.".to_string()
        }
        (UserMessage::UpdateOfferInvalid, L::En) => {
            "This update offer is no longer valid. Check for updates again.".to_string()
        }
        (UserMessage::UpdateOfferInvalid, L::Es) => {
            "Esta oferta de actualización ya no es válida. Vuelve a comprobar si hay actualizaciones.".to_string()
        }
        (UserMessage::UpdateBusy, L::En) => {
            "An update is already in progress.".to_string()
        }
        (UserMessage::UpdateBusy, L::Es) => {
            "Ya hay una actualización en curso.".to_string()
        }
        (UserMessage::UpdateDownloadFailed, L::En) => {
            "Could not download and verify the update. Your data was not changed.".to_string()
        }
        (UserMessage::UpdateDownloadFailed, L::Es) => {
            "No se pudo descargar y verificar la actualización. Tus datos no cambiaron.".to_string()
        }
        (UserMessage::UpdateBackupFailed, L::En) => {
            "Could not create the safety backup. The update was not installed and your data was not changed.".to_string()
        }
        (UserMessage::UpdateBackupFailed, L::Es) => {
            "No se pudo crear la copia de seguridad. La actualización no se instaló y tus datos no cambiaron.".to_string()
        }
        (UserMessage::UpdateInstallFailed, L::En) => {
            "The update could not be installed. A pre-update database backup was kept.".to_string()
        }
        (UserMessage::UpdateInstallFailed, L::Es) => {
            "No se pudo instalar la actualización. Se conservó una copia de seguridad de la base de datos.".to_string()
        }
        // ─── Stock-out reasons ────────────────────────────────────────────────
        (UserMessage::StockOutReasonDisplayNameEmpty, L::En) => {
            "Display name cannot be empty".to_string()
        }
        (UserMessage::StockOutReasonDisplayNameEmpty, L::Es) => {
            "El nombre no puede estar vacío".to_string()
        }
        (UserMessage::StockOutReasonDisplayNameTooLong { max }, L::En) => {
            format!("Display name exceeds maximum length of {max} characters")
        }
        (UserMessage::StockOutReasonDisplayNameTooLong { max }, L::Es) => {
            format!("El nombre excede la longitud máxima de {max} caracteres")
        }
        (UserMessage::UnknownStockOutMovementKind { kind }, L::En) => {
            format!("Unknown stock-out movement kind: `{kind}`")
        }
        (UserMessage::UnknownStockOutMovementKind { kind }, L::Es) => {
            format!("Tipo de movimiento de salida desconocido: `{kind}`")
        }
        (UserMessage::ExitReasonNotFound { id }, L::En) => {
            format!("Stock-out reason `{id}` not found")
        }
        (UserMessage::ExitReasonNotFound { id }, L::Es) => {
            format!("Razón de salida `{id}` no encontrada")
        }
        (UserMessage::ExitReasonArchived { id }, L::En) => {
            format!("Stock-out reason `{id}` is archived and cannot be used")
        }
        (UserMessage::ExitReasonArchived { id }, L::Es) => {
            format!("La razón de salida `{id}` está archivada y no puede ser usada")
        }
        (UserMessage::ExitReasonNotApplicableToKind { reason_id, reason_kind, movement_kind }, L::En) => {
            format!("exit_reason_id `{reason_id}` (kind `{reason_kind}`) is not valid for movement kind `{movement_kind}`")
        }
        (UserMessage::ExitReasonNotApplicableToKind { reason_id, reason_kind, movement_kind }, L::Es) => {
            format!("exit_reason_id `{reason_id}` (tipo `{reason_kind}`) no es válido para el tipo de movimiento `{movement_kind}`")
        }
    }
}

/// Tries to parse a known English message string back into a [`UserMessage`] variant.
/// Returns `None` for messages we don't own, allowing the caller to fall back to
/// the original string.
pub fn parse_user_message_kind(message: &str) -> Option<UserMessage> {
    // We implement a simple prefix-based parser for the messages we own.
    // This is the inverse of `user_message` for known English variants.

    if message.starts_with("Invalid ")
        && message.contains(" format: `")
        && message.contains("` (expected YYYY-MM-DD)")
    {
        // Format: "Invalid {label} format: `{value}` (expected YYYY-MM-DD)"
        if let Some(rest) = message.strip_prefix("Invalid ") {
            if let Some(format_pos) = rest.find(" format: `") {
                let label = rest[..format_pos].to_string();
                if let Some(value_start) = rest.find("` (expected YYYY-MM-DD)") {
                    let value = rest[format_pos + 10..value_start].to_string();
                    return Some(UserMessage::InvalidDateFormat { label, value });
                }
            }
        }
    }

    if message.starts_with("date_from `") && message.contains("` must be on or before date_to `") {
        if let Some(from_end) = message.find("` must be on or before date_to `") {
            let from = message[10..from_end].to_string();
            let to = message[from_end + 31..message.len() - 1].to_string();
            return Some(UserMessage::InvertedDateRange { from, to });
        }
    }

    if message == "Quantity must be non-negative, got "
        || message.starts_with("Quantity must be non-negative, got ")
    {
        if let Some(val_str) = message.strip_prefix("Quantity must be non-negative, got ") {
            if let Ok(v) = val_str.parse::<f64>() {
                return Some(UserMessage::QuantityNonNegative { value: v });
            }
        }
    }

    if message.starts_with("Quantity must be positive, got ") {
        if let Some(val_str) = message.strip_prefix("Quantity must be positive, got ") {
            if let Ok(v) = val_str.parse::<f64>() {
                return Some(UserMessage::QuantityPositive { value: v });
            }
        }
    }

    if message == "Default alert days before cannot be negative" {
        return Some(UserMessage::AlertDaysNegative);
    }

    if message.starts_with("Default alert days exceeds maximum of ") {
        if let Some(max_str) = message.strip_prefix("Default alert days exceeds maximum of ") {
            if let Ok(max) = max_str.parse::<i32>() {
                return Some(UserMessage::AlertDaysExceedsMax { max });
            }
        }
    }

    if message.starts_with("SKU column not detected") {
        return Some(UserMessage::SkuColumnNotDetected);
    }

    if message.starts_with("Description column not detected") {
        return Some(UserMessage::DescriptionColumnNotDetected);
    }

    if message == "Please select a location" {
        return Some(UserMessage::LocationRequired);
    }

    if message == "SKU cannot be empty" {
        return Some(UserMessage::SkuEmpty);
    }

    if let Some(max) = parse_too_long_suffix(message, "SKU exceeds maximum length of ") {
        return Some(UserMessage::SkuTooLong { max });
    }

    if message == "Description cannot be empty" {
        return Some(UserMessage::DescriptionEmpty);
    }

    if let Some(max) = parse_too_long_suffix(message, "Description exceeds maximum length of ") {
        return Some(UserMessage::DescriptionTooLong { max });
    }

    if message == "Barcode cannot be empty" {
        return Some(UserMessage::BarcodeEmpty);
    }

    if let Some(max) = parse_too_long_suffix(message, "Barcode exceeds maximum length of ") {
        return Some(UserMessage::BarcodeTooLong { max });
    }

    if message == "Barcode contains invalid characters" {
        return Some(UserMessage::BarcodeInvalidChars);
    }

    if message == "Name cannot be empty" {
        return Some(UserMessage::NameEmpty);
    }

    if let Some(max) = parse_too_long_suffix(message, "Name exceeds maximum length of ") {
        return Some(UserMessage::NameTooLong { max });
    }

    if message == "Scan value cannot be empty" {
        return Some(UserMessage::ScanValueEmpty);
    }

    if let Some(value) = parse_language_not_allowed(message) {
        return Some(UserMessage::LanguageNotAllowed { value });
    }

    if let Some(value) = parse_theme_not_allowed(message) {
        return Some(UserMessage::ThemeNotAllowed { value });
    }

    if let Some(value) = parse_simple_backticked(
        message,
        "scanner_fefo_policy must be one of {suggest_fefo, require_fefo, manual_lot_choice}, got `",
    ) {
        return Some(UserMessage::ScannerFefoPolicyNotAllowed { value });
    }

    if let Some(value) = parse_simple_backticked(
        message,
        "close_behavior must be one of {minimize_to_tray, exit_application}, got `",
    ) {
        return Some(UserMessage::CloseBehaviorNotAllowed { value });
    }

    if message == "Scan value cannot be empty" {
        return Some(UserMessage::ScannerResolveValueEmpty);
    }

    if message == "Cannot add barcode to an archived product" {
        return Some(UserMessage::ProductArchivedForBarcode);
    }

    if message == "Cannot modify a retired product" {
        return Some(UserMessage::ProductRetiredForMutation);
    }

    if message == "Retire requires a non-empty reason" {
        return Some(UserMessage::RetireReasonRequired);
    }

    if message == "Cannot add barcode to a retired product" {
        return Some(UserMessage::ProductRetiredForBarcode);
    }

    if message == "Cannot add location to an inactive store" {
        return Some(UserMessage::InactiveStoreLocation);
    }

    if message == "Restore requires explicit user confirmation." {
        return Some(UserMessage::RestoreRequiresConfirmation);
    }

    if message == "Unit is still referenced by product(s) and cannot be archived" {
        return Some(UserMessage::UnitStillReferenced);
    }

    if let Some(status) = parse_backticked_suffix(message, "Cannot update lot: status is `") {
        return Some(UserMessage::CannotUpdateLotStatus { status });
    }

    if let Some((quantity, unit)) = parse_change_quantity_direct(message) {
        return Some(UserMessage::CannotChangeQuantityDirect { quantity, unit });
    }

    if let Some(status) =
        parse_backticked_suffix(message, "Cannot archive lot: status is already `")
    {
        return Some(UserMessage::CannotArchiveLotStatus { status });
    }

    if message == "Lot is no longer active and cannot be archived" {
        return Some(UserMessage::LotNoLongerActive);
    }

    if let Some(status) = parse_backticked_suffix(message, "Cannot resolve lot: lot is already `") {
        return Some(UserMessage::CannotResolveLotStatus { status });
    }

    if let Some((requested, unit, available)) = parse_resolve_quantity_exceeds_remaining(message) {
        return Some(UserMessage::ResolveQuantityExceedsRemaining {
            requested,
            unit,
            available,
        });
    }

    // ─── Lot movement dynamic + constant messages ────────────────────────────
    //
    // Order matters: the longer / more specific prefixes must come before
    // their shorter relatives so the prefix dispatcher does not greedily
    // match a more general shape. The constant-text matches are exact-equality
    // so order is irrelevant for them; the dynamic matches use shared helpers
    // that respect their own boundaries.

    if let Some(kind) = parse_backticked_suffix(message, "Unknown movement kind: `") {
        return Some(UserMessage::UnknownMovementKind { kind });
    }

    if message == "direction is required for inventory_adjustment" {
        return Some(UserMessage::DirectionRequiredForInventoryAdjustment);
    }

    if let Some(kind) = parse_backticked_suffix(
        message,
        "direction is only valid for inventory_adjustment, not `",
    ) {
        return Some(UserMessage::DirectionOnlyForInventoryAdjustment { kind });
    }

    if message == "entry:initial must not have a source location" {
        return Some(UserMessage::EntryInitialNoSource);
    }
    if message == "entry:initial requires a destination location" {
        return Some(UserMessage::EntryInitialRequiresDestination);
    }
    if message == "transfer requires a source location" {
        return Some(UserMessage::TransferRequiresSource);
    }
    if message == "transfer requires a destination location" {
        return Some(UserMessage::TransferRequiresDestination);
    }
    if message == "transfer source and destination must differ" {
        return Some(UserMessage::TransferSourceAndDestinationDiffer);
    }
    if message == "inventory_adjustment with direction=increase must not have a source location" {
        return Some(UserMessage::InventoryAdjustmentIncreaseNoSource);
    }
    if message == "inventory_adjustment with direction=increase requires a destination location" {
        return Some(UserMessage::InventoryAdjustmentIncreaseRequiresDestination);
    }
    if message
        == "inventory_adjustment with direction=decrease must not have a destination location"
    {
        return Some(UserMessage::InventoryAdjustmentDecreaseNoDestination);
    }
    if message == "inventory_adjustment with direction=decrease requires a source location" {
        return Some(UserMessage::InventoryAdjustmentDecreaseRequiresSource);
    }

    // Exit-kind dynamic messages: both shapes share the `parse_exit_kind_message`
    // helper. The kind is captured between backticks and the upstream service
    // uses `MovementKind::Display` strings that never contain backticks, so
    // the helper's guard against inner backticks is sufficient.
    if let Some(kind) = parse_exit_kind_message(message, " requires a source location") {
        return Some(UserMessage::ExitRequiresSource { kind });
    }

    if let Some(kind) = parse_exit_kind_message(message, " must not have a destination location") {
        return Some(UserMessage::ExitNoDestination { kind });
    }

    if let Some(kind) = parse_backticked_suffix(message, "Notes are required for movement kind `") {
        return Some(UserMessage::NotesRequiredForMovement { kind });
    }

    if let Some(value) = parse_integer_fractional(message) {
        return Some(UserMessage::QuantityIntegerFractional { value });
    }

    if let Some((available, requested)) = parse_insufficient_balance(message) {
        return Some(UserMessage::InsufficientBalance {
            available,
            requested,
        });
    }

    if message == "Location is inactive" {
        return Some(UserMessage::LocationInactive);
    }

    // ─── Distributed lot creation ──────────────────────────────────────────
    //
    // Order matters: the constant-text match must come before the dynamic
    // backticked-suffix parsers so the constant match isn't greedily
    // swallowed by a longer prefix.

    if message == "Distribution must contain at least one allocation" {
        return Some(UserMessage::DistributionEmpty);
    }

    if let Some(location_id) = parse_distribution_duplicate_location(message) {
        return Some(UserMessage::DistributionDuplicateLocation { location_id });
    }

    if let Some((location_id, store_id)) = parse_distribution_location_not_in_store(message) {
        return Some(UserMessage::DistributionLocationNotInStore {
            location_id,
            store_id,
        });
    }

    if let Some((expected, actual)) = parse_distribution_total_mismatch(message) {
        return Some(UserMessage::DistributionTotalMismatch { expected, actual });
    }

    // ─── Command-boundary boundary error shapes ─────────────────────────────
    //
    // The three arms below recognise the canonical English strings the
    // `From<AppError> for CommandError` conversion produces for the
    // post-localization `Localized*` variants. They let `parse_user_message_kind`
    // round-trip even when the helper chain is bypassed (e.g. tests that
    // build a `CommandError` directly from an `AppError`), and they let
    // future frontend i18n layers identify the underlying kind.

    if let Some((resource, id)) = parse_resource_not_found(message) {
        return Some(UserMessage::ResourceNotFound { resource, id });
    }

    if let Some((field, value)) = parse_duplicate_field(message) {
        return Some(UserMessage::DuplicateField { field, value });
    }

    if message == "An internal error occurred. Please try again." {
        return Some(UserMessage::InternalError);
    }

    // ─── Stock-out reasons ─────────────────────────────────────────────────
    if message == "Display name cannot be empty" {
        return Some(UserMessage::StockOutReasonDisplayNameEmpty);
    }

    if let Some(max) = parse_too_long_suffix(message, "Display name exceeds maximum length of ") {
        return Some(UserMessage::StockOutReasonDisplayNameTooLong { max });
    }

    if let Some(kind) = parse_backticked_suffix(message, "Unknown stock-out movement kind: `") {
        return Some(UserMessage::UnknownStockOutMovementKind { kind });
    }

    if let Some(id) = parse_backticked_suffix(message, "Stock-out reason `") {
        if message.ends_with(" not found") {
            return Some(UserMessage::ExitReasonNotFound { id });
        }
        if message.ends_with(" is archived and cannot be used") {
            return Some(UserMessage::ExitReasonArchived { id });
        }
    }

    // exit_reason_id `{reason_id}` (kind `{reason_kind}`) is not valid for movement kind `{movement_kind}`
    if message.starts_with("exit_reason_id `") {
        if let Some(rest) = message.strip_prefix("exit_reason_id `") {
            if let Some(backtick_pos) = rest.find("` (kind `") {
                let reason_id = rest[..backtick_pos].to_string();
                if let Some(kind_rest) = rest.strip_prefix(&format!("` (kind `{}`)", reason_id)) {
                    if let Some(not_valid_pos) =
                        kind_rest.find(") is not valid for movement kind `")
                    {
                        let reason_kind = kind_rest[1..not_valid_pos].to_string();
                        if let Some(movement_kind_end) = kind_rest[not_valid_pos..]
                            .strip_prefix(") is not valid for movement kind `")
                        {
                            let movement_kind = movement_kind_end.trim_end_matches('`');
                            return Some(UserMessage::ExitReasonNotApplicableToKind {
                                reason_id,
                                reason_kind,
                                movement_kind: movement_kind.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    None
}

/// Parses the numeric `max` out of a `{prefix}{N} characters` message.
/// Returns `None` if the message doesn't match the prefix or the inner
/// value doesn't parse as `usize`.
fn parse_too_long_suffix(message: &str, prefix: &str) -> Option<usize> {
    if !message.starts_with(prefix) || !message.ends_with(" characters") {
        return None;
    }
    let inner = message.strip_prefix(prefix)?.strip_suffix(" characters")?;
    inner.parse::<usize>().ok()
}

/// Parses the status out of a backticked-suffix message of the form
/// `{prefix}\`{status}\``. Returns `None` when the prefix is missing, the
/// suffix isn't a closing backtick, or the captured status is empty.
///
/// The three expiry-lot dynamic BusinessRule messages (`Cannot update lot`,
/// `Cannot archive lot`, `Cannot resolve lot`) all share this shape, so the
/// helper is shared. Backticks inside the captured status are rejected to
/// keep the format round-trip deterministic — the upstream service uses
/// literal `\`{status}\`` placeholders that never contain another backtick.
fn parse_backticked_suffix(message: &str, prefix: &str) -> Option<String> {
    if !message.starts_with(prefix) || !message.ends_with('`') {
        return None;
    }
    let inner = message.strip_prefix(prefix)?;
    let inner = inner.strip_suffix('`')?;
    if inner.is_empty() || inner.contains('`') {
        return None;
    }
    Some(inner.to_string())
}

/// Parses a `Cannot change quantity of expiry lot directly: ...` message.
/// Returns the `(quantity, unit)` pair on success.
///
/// The format is fixed:
/// `Cannot change quantity of expiry lot directly: quantity must remain {quantity:.2} {unit}. Use movement / adjustment / resolve actions to change it.`
///
/// `{unit}` is everything between `{quantity:.2} ` and the `. Use ...` suffix;
/// in practice the unit names we persist (e.g. `kg`, `L`, `Kilogramo`) contain
/// no spaces, so splitting on the first space after the numeric part is
/// sufficient and unambiguous. A unit with spaces would still parse as the
/// full trailing run before `. Use movement...`, which the upstream service
/// would also produce verbatim.
fn parse_change_quantity_direct(message: &str) -> Option<(f64, String)> {
    const PREFIX: &str = "Cannot change quantity of expiry lot directly: quantity must remain ";
    const SUFFIX: &str = ". Use movement / adjustment / resolve actions to change it.";
    if !message.starts_with(PREFIX) || !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (qty_str, unit) = inner.split_once(' ')?;
    let quantity = qty_str.parse::<f64>().ok()?;
    Some((quantity, unit.to_string()))
}

/// Parses a `Cannot resolve {requested:.2} {unit}: only {available:.2} {unit} remain`
/// message. Returns `(requested, unit, available)` on success.
///
/// The format carries the same unit twice (one per quantity). Both sides
/// must agree for the parse to succeed — the upstream service reuses
/// `lot.unit` so they always do, but a malformed message with mismatched
/// units is rejected to keep the round-trip deterministic.
fn parse_resolve_quantity_exceeds_remaining(message: &str) -> Option<(f64, String, f64)> {
    const PREFIX: &str = "Cannot resolve ";
    const MIDDLE: &str = ": only ";
    const SUFFIX: &str = " remain";
    if !message.starts_with(PREFIX) || !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (first, second) = inner.split_once(MIDDLE)?;
    let (req_str, first_unit) = first.split_once(' ')?;
    let (avail_str, second_unit) = second.split_once(' ')?;
    if first_unit != second_unit {
        return None;
    }
    let requested = req_str.parse::<f64>().ok()?;
    let available = avail_str.parse::<f64>().ok()?;
    Some((requested, first_unit.to_string(), available))
}

/// Parses `language must be one of {en, es}, got \`{value}\`` back into the
/// captured value. Returns `None` for malformed input.
fn parse_language_not_allowed(message: &str) -> Option<String> {
    const PREFIX: &str = "language must be one of {en, es}, got `";
    if !message.starts_with(PREFIX) || !message.ends_with('`') {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix('`')?;
    Some(inner.to_string())
}

/// Parses `theme must be one of {…}, got \`{value}\`` back into the captured
/// value. The inner list is built from `ALLOWED_THEMES` so the parser stays
/// in sync with the formatter. Returns `None` for malformed input.
fn parse_theme_not_allowed(message: &str) -> Option<String> {
    let prefix = format!("theme must be one of {{{}}}, got `", ALLOWED_THEMES_DISPLAY);
    if !message.starts_with(&prefix) || !message.ends_with('`') {
        return None;
    }
    let inner = message.strip_prefix(&prefix)?.strip_suffix('`')?;
    Some(inner.to_string())
}

/// Parses a `<key> must be one of {…}, got \`{value}\`` shaped message into
/// the captured `value`. Reuses the same opening prefix and trailing
/// backtick guard as `parse_theme_not_allowed` but without a dynamic
/// `{ALLOWED_THEMES_DISPLAY}` interpolation so the caller controls the
/// exact prefix text. Returns `None` for malformed input or an empty
/// captured value.
fn parse_simple_backticked(message: &str, prefix: &str) -> Option<String> {
    if !message.starts_with(prefix) || !message.ends_with('`') {
        return None;
    }
    let inner = message.strip_prefix(prefix)?.strip_suffix('`')?;
    if inner.is_empty() || inner.contains('`') {
        return None;
    }
    Some(inner.to_string())
}

/// Parses a lot-movement exit-kind dynamic message that has the shape
/// `` `{kind}` {suffix} ``. Returns the captured `kind` on success.
///
/// Used for both `ExitRequiresSource { kind }` (`` `{kind}` requires a source
/// location``) and `ExitNoDestination { kind }` (`` `{kind}` must not have a
/// destination location``). The kind is the upstream service's
/// `MovementKind::Display` output (e.g. `exit:sale`, `exit:waste`,
/// `exit:expired`, `exit:damaged`, `exit:internal_consumption`,
/// `exit:return_to_supplier`, `exit:inventory_adjustment`, `exit:other`) and
/// never contains backticks, so the inner-backtick guard is sufficient.
///
/// Returns `None` when the message doesn't match the surrounding template,
/// the kind segment is empty, or the kind contains backticks.
fn parse_exit_kind_message(message: &str, suffix: &str) -> Option<String> {
    if !message.ends_with(suffix) {
        return None;
    }
    let stripped = message.strip_suffix(suffix)?;
    // Expected: `` `{kind}` `` at the front (a leading backtick, kind, and
    // closing backtick, no other characters before/after on this side).
    if !stripped.starts_with('`') || !stripped.ends_with('`') {
        return None;
    }
    let inner = stripped.strip_prefix('`')?.strip_suffix('`')?;
    if inner.is_empty() || inner.contains('`') {
        return None;
    }
    Some(inner.to_string())
}

/// Parses a `Quantity must be a whole number for integer-unit products,
/// got {value}` message back into the captured value. Returns `None` for
/// malformed input.
fn parse_integer_fractional(message: &str) -> Option<f64> {
    const PREFIX: &str = "Quantity must be a whole number for integer-unit products, got ";
    let val_str = message.strip_prefix(PREFIX)?;
    val_str.parse::<f64>().ok()
}

/// Parses an `Insufficient balance at source location: available={available},
/// requested={requested}` message back into the captured pair. Returns `None`
/// for malformed input.
fn parse_insufficient_balance(message: &str) -> Option<(f64, f64)> {
    const PREFIX: &str = "Insufficient balance at source location: available=";
    const MIDDLE: &str = ", requested=";
    if !message.starts_with(PREFIX) || !message.contains(MIDDLE) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?;
    let (avail_str, req_str) = inner.split_once(MIDDLE)?;
    let available = avail_str.parse::<f64>().ok()?;
    let requested = req_str.parse::<f64>().ok()?;
    Some((available, requested))
}

/// Parses a `Location \`<id>\` does not belong to store \`<store>\``
/// message back into the captured `(location_id, store_id)` pair. Returns
/// `None` for malformed input. Mirrors [`parse_resource_not_found`] but
/// for the distributed-lot-creation `DistributionLocationNotInStore`
/// variant.
/// Parses a `Location \`<id>\` appears more than once in the distribution`
/// message back into the captured `location_id`. Returns `None` for
/// malformed input. The shared `Location \`` prefix with
/// `DistributionLocationNotInStore` is disambiguated by the constant
/// suffix so neither variant can swallow the other.
fn parse_distribution_duplicate_location(message: &str) -> Option<String> {
    const PREFIX: &str = "Location `";
    const SUFFIX: &str = "` appears more than once in the distribution";
    if !message.starts_with(PREFIX) || !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    if inner.is_empty() || inner.contains('`') {
        return None;
    }
    Some(inner.to_string())
}

fn parse_distribution_location_not_in_store(message: &str) -> Option<(String, String)> {
    const PREFIX: &str = "Location `";
    const MIDDLE: &str = "` does not belong to store `";
    const SUFFIX: &str = "`";
    if !message.starts_with(PREFIX) || !message.contains(MIDDLE) || !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (loc, store) = inner.split_once(MIDDLE)?;
    if loc.is_empty() || store.is_empty() || loc.contains('`') || store.contains('`') {
        return None;
    }
    Some((loc.to_string(), store.to_string()))
}

/// Parses a `Distribution total \`<actual:.2>\` does not match expected
/// total \`<expected:.2>\`` message back into the captured
/// `(expected, actual)` pair. Returns `None` for malformed input.
/// Mirrors [`parse_insufficient_balance`].
fn parse_distribution_total_mismatch(message: &str) -> Option<(f64, f64)> {
    const PREFIX: &str = "Distribution total `";
    const MIDDLE: &str = "` does not match expected total `";
    const SUFFIX: &str = "`";
    if !message.starts_with(PREFIX) || !message.contains(MIDDLE) || !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (actual_str, expected_str) = inner.split_once(MIDDLE)?;
    let actual = actual_str.parse::<f64>().ok()?;
    let expected = expected_str.parse::<f64>().ok()?;
    Some((expected, actual))
}

/// Parses a `<resource> \`<id>\` not found` message back into the captured
/// `(resource, id)` pair. Returns `None` for malformed input.
///
/// The resource label is a snake_case identifier (`store`,
/// `store_location`, `expiry_lot`, `unit_definition`, `product`,
/// `lot`, ...); the id is the original lookup key (typically a UUID).
/// Both segments are rejected when empty or when they contain inner
/// backticks, so the round-trip is deterministic.
fn parse_resource_not_found(message: &str) -> Option<(String, String)> {
    const SUFFIX: &str = " not found";
    if !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_suffix(SUFFIX)?;
    // Expect `<resource> \`<id>\`` — find the last two backticks and split
    // the segment between them. The closing backtick is the last char of
    // `inner` (the original `\`<id>\`` ends right where the suffix begins).
    if !inner.ends_with('`') {
        return None;
    }
    let without_closing = inner.strip_suffix('`')?;
    let open = without_closing.rfind('`')?;
    let id = without_closing[open + 1..].to_string();
    let resource = without_closing[..open].trim().to_string();
    if resource.is_empty() || id.is_empty() || id.contains('`') || resource.contains('`') {
        return None;
    }
    Some((resource, id))
}

/// Parses a `uniqueness violation: <field> = \`<value>\` already exists`
/// message back into the captured `(field, value)` pair. Returns `None`
/// for malformed input.
///
/// The field is a snake_case identifier (`sku`, `barcode`, `name`,
/// `categories.name`, ...); the value is the original lookup value
/// (typically a SKU code, barcode, or display name). Inner backticks in
/// the value are rejected so the round-trip stays deterministic.
fn parse_duplicate_field(message: &str) -> Option<(String, String)> {
    const PREFIX: &str = "uniqueness violation: ";
    const SUFFIX: &str = " already exists";
    if !message.starts_with(PREFIX) || !message.ends_with(SUFFIX) {
        return None;
    }
    let inner = message.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (field, rest) = inner.split_once(" = `")?;
    if !rest.ends_with('`') {
        return None;
    }
    let value = rest.strip_suffix('`')?;
    if field.is_empty() || value.is_empty() || value.contains('`') || field.contains('`') {
        return None;
    }
    Some((field.to_string(), value.to_string()))
}

/// Wraps a validation error with locale-aware text if the message is one of the
/// known user-facing strings. Otherwise returns the original error unchanged.
/// Developer-only errors (`DomainError::Internal`) are returned as-is.
pub fn localize_validation(err: AppError, locale: Locale) -> AppError {
    let crate::error::AppError::Domain(crate::error::DomainError::Validation { message }) = err
    else {
        return err;
    };
    if let Some(kind) = parse_user_message_kind(&message) {
        return crate::error::AppError::Domain(crate::error::DomainError::Validation {
            message: user_message(kind, locale),
        });
    }
    crate::error::AppError::Domain(crate::error::DomainError::Validation { message })
}

/// Wraps a business-rule error with locale-aware text if the message is one of
/// the known user-facing strings. Otherwise returns the original error
/// unchanged. Mirrors [`localize_validation`] but only matches
/// [`DomainError::BusinessRule`]; chained after `localize_validation` at the
/// command boundary so simple constant BusinessRule messages reach the UI in
/// the active locale while dynamic BusinessRule messages (e.g. expiry lots
/// with status/quantity/unit) keep their canonical English form.
pub fn localize_business_rule(err: AppError, locale: Locale) -> AppError {
    let crate::error::AppError::Domain(crate::error::DomainError::BusinessRule { message }) = err
    else {
        return err;
    };
    if let Some(kind) = parse_user_message_kind(&message) {
        return crate::error::AppError::Domain(crate::error::DomainError::BusinessRule {
            message: user_message(kind, locale),
        });
    }
    crate::error::AppError::Domain(crate::error::DomainError::BusinessRule { message })
}

/// Wraps a `DomainError::NotFound` with locale-aware text. Mirrors
/// [`localize_validation`] / [`localize_business_rule`] but rewrites the
/// error into the dedicated `LocalizedNotFound` post-localization shape so
/// `From<AppError> for CommandError` can preserve the wire
/// `kind: "not_found"` while carrying a localized `message`.
///
/// The resource label and id are preserved verbatim — the canonical
/// English `<resource> \`<id>\` not found` shape is always available as
/// the locale-neutral fallback via the un-localized conversion. Chained
/// after `localize_validation` / `localize_business_rule` at the command
/// boundary so a single helper chain covers all four user-visible
/// variants.
pub fn localize_not_found(err: AppError, locale: Locale) -> AppError {
    let crate::error::AppError::Domain(crate::error::DomainError::NotFound { resource, id }) = err
    else {
        return err;
    };
    let message = user_message(
        UserMessage::ResourceNotFound {
            resource: resource.to_string(),
            id: id.clone(),
        },
        locale,
    );
    crate::error::AppError::Domain(crate::error::DomainError::LocalizedNotFound {
        resource,
        id,
        message,
    })
}

/// Wraps a `DomainError::DuplicateField` with locale-aware text while
/// preserving `field` and `value` for the frontend structured-field
/// checks (e.g. `kind === "duplicate_field"` and
/// `detail.field === "barcode"`). Mirrors [`localize_not_found`] in
/// rewriting the error into the dedicated `LocalizedDuplicateField`
/// post-localization shape.
///
/// The canonical English `uniqueness violation: <field> = \`<value>\`
/// already exists` shape stays as the `Display` impl of
/// `DomainError::DuplicateField`, so the frontend defensive regex
/// `/^uniqueness violation: barcode/` in `src/lib/products.ts` continues
/// to match when the helper chain is bypassed.
pub fn localize_duplicate_field(err: AppError, locale: Locale) -> AppError {
    let crate::error::AppError::Domain(crate::error::DomainError::DuplicateField { field, value }) =
        err
    else {
        return err;
    };
    let message = user_message(
        UserMessage::DuplicateField {
            field: field.to_string(),
            value: value.clone(),
        },
        locale,
    );
    crate::error::AppError::Domain(crate::error::DomainError::LocalizedDuplicateField {
        field,
        value,
        message,
    })
}

/// Wraps an `InfrastructureError` with locale-aware text. The original
/// `InfrastructureError` detail stays in tracing/logs at the call site;
/// only the generic UI notice is localized. Mirrors [`localize_not_found`]
/// / [`localize_duplicate_field`] by rewriting the error into the
/// dedicated `LocalizedInternal` post-localization shape so
/// `From<AppError> for CommandError` produces `CommandError::Internal
/// { message }` with a localized message.
///
/// Non-infrastructure errors pass through untouched, matching the
/// behaviour of the validation / business_rule helpers.
pub fn localize_internal(err: AppError, locale: Locale) -> AppError {
    match err {
        crate::error::AppError::Infrastructure(_) => {
            let message = user_message(UserMessage::InternalError, locale);
            crate::error::AppError::Domain(crate::error::DomainError::LocalizedInternal { message })
        }
        other => other,
    }
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn en(msg: UserMessage) -> String {
        user_message(msg, Locale::En)
    }

    fn es(msg: UserMessage) -> String {
        user_message(msg, Locale::Es)
    }

    #[test]
    fn invalid_date_format_en() {
        let got = en(UserMessage::InvalidDateFormat {
            label: "notification_date".into(),
            value: "not-a-date".into(),
        });
        assert!(got.starts_with("Invalid notification_date format: `not-a-date`"));
        assert!(got.contains("expected YYYY-MM-DD"));
    }

    #[test]
    fn invalid_date_format_es() {
        let got = es(UserMessage::InvalidDateFormat {
            label: "notification_date".into(),
            value: "x".into(),
        });
        assert!(got.starts_with("Formato de notification_date no válido"));
        assert!(got.contains("se esperaba YYYY-MM-DD"));
    }

    #[test]
    fn inverted_date_range_en() {
        let got = en(UserMessage::InvertedDateRange {
            from: "2025-12-31".into(),
            to: "2025-01-01".into(),
        });
        assert!(got.contains("date_from `2025-12-31`"));
        assert!(got.contains("must be on or before"));
        assert!(got.contains("date_to `2025-01-01`"));
    }

    #[test]
    fn inverted_date_range_es() {
        let got = es(UserMessage::InvertedDateRange {
            from: "2025-12-31".into(),
            to: "2025-01-01".into(),
        });
        assert!(got.contains("date_from `2025-12-31`"));
        assert!(got.contains("debe ser igual o anterior a"));
        assert!(got.contains("date_to `2025-01-01`"));
    }

    #[test]
    fn quantity_positive_en() {
        let got = en(UserMessage::QuantityPositive { value: -1.0 });
        assert_eq!(got, "Quantity must be positive, got -1");
    }

    #[test]
    fn quantity_positive_es() {
        let got = es(UserMessage::QuantityPositive { value: 0.5 });
        assert_eq!(got, "La cantidad debe ser positiva, se recibió 0.5");
    }

    #[test]
    fn alert_days_negative_en() {
        let got = en(UserMessage::AlertDaysNegative);
        assert_eq!(got, "Default alert days before cannot be negative");
    }

    #[test]
    fn alert_days_negative_es() {
        let got = es(UserMessage::AlertDaysNegative);
        assert_eq!(
            got,
            "Los días de alerta predeterminados no pueden ser negativos"
        );
    }

    #[test]
    fn alert_days_exceeds_max_en() {
        let got = en(UserMessage::AlertDaysExceedsMax { max: 365 });
        assert_eq!(got, "Default alert days exceeds maximum of 365");
    }

    #[test]
    fn alert_days_exceeds_max_es() {
        let got = es(UserMessage::AlertDaysExceedsMax { max: 365 });
        assert_eq!(
            got,
            "Los días de alerta predeterminados exceden el máximo de 365"
        );
    }

    #[test]
    fn sku_column_not_detected_en() {
        let got = en(UserMessage::SkuColumnNotDetected);
        assert!(got.contains("SKU column not detected"));
    }

    #[test]
    fn sku_column_not_detected_es() {
        let got = es(UserMessage::SkuColumnNotDetected);
        assert!(got.contains("No se detectó la columna SKU"));
    }

    #[test]
    fn location_required_en() {
        let got = en(UserMessage::LocationRequired);
        assert_eq!(got, "Please select a location");
    }

    #[test]
    fn location_required_es() {
        let got = es(UserMessage::LocationRequired);
        assert_eq!(got, "Selecciona una ubicación");
    }

    #[test]
    fn parse_location_required_roundtrips() {
        let en_msg = en(UserMessage::LocationRequired);
        let parsed = parse_user_message_kind(&en_msg);
        assert!(matches!(parsed, Some(UserMessage::LocationRequired)));
        assert_eq!(en_msg, en(parsed.unwrap()));
    }

    #[test]
    fn localize_validation_translates_location_required() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Please select a location".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(message, "Selecciona una ubicación");
    }

    #[test]
    fn parse_user_message_kind_roundtrips() {
        let en_msg = en(UserMessage::InvalidDateFormat {
            label: "date_to".into(),
            value: "abc".into(),
        });
        let parsed = parse_user_message_kind(&en_msg);
        assert!(parsed.is_some());
        assert_eq!(en_msg, en(parsed.unwrap()));
    }

    #[test]
    fn parse_user_message_kind_unknown_returns_none() {
        let got = parse_user_message_kind("some developer-only error message");
        assert!(got.is_none());
    }

    #[test]
    fn localize_validation_translates_known_message() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Invalid notification_date format: `bad` (expected YYYY-MM-DD)".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert!(message.starts_with("Formato de"));
    }

    #[test]
    fn localize_validation_preserves_unknown_message() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "some unknown message".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(message, "some unknown message");
    }

    #[test]
    fn localize_validation_ignores_non_validation_error() {
        // `DomainError::Internal` was removed from the error model; we now
        // exercise the pass-through branch with a non-Validation variant
        // (NotFound) to assert that `localize_validation` returns any
        // non-Validation domain error untouched instead of mapping it to a
        // Validation surface.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::NotFound {
            resource: "expiry_lot",
            id: "missing".into(),
        });
        let result = localize_validation(err, Locale::Es);
        match result {
            AppError::Domain(DomainError::NotFound { resource, id }) => {
                assert_eq!(resource, "expiry_lot");
                assert_eq!(id, "missing");
            }
            other => panic!("expected NotFound unchanged, got {other:?}"),
        }
    }

    // ─── Product catalog validation messages ────────────────────────────────

    #[test]
    fn sku_empty_en() {
        let got = en(UserMessage::SkuEmpty);
        assert_eq!(got, "SKU cannot be empty");
    }

    #[test]
    fn sku_empty_es() {
        let got = es(UserMessage::SkuEmpty);
        assert_eq!(got, "El SKU no puede estar vacío");
    }

    #[test]
    fn sku_too_long_en() {
        let got = en(UserMessage::SkuTooLong { max: 64 });
        assert_eq!(got, "SKU exceeds maximum length of 64 characters");
    }

    #[test]
    fn sku_too_long_es() {
        let got = es(UserMessage::SkuTooLong { max: 64 });
        assert_eq!(got, "El SKU excede la longitud máxima de 64 caracteres");
    }

    #[test]
    fn description_empty_en() {
        let got = en(UserMessage::DescriptionEmpty);
        assert_eq!(got, "Description cannot be empty");
    }

    #[test]
    fn description_empty_es() {
        let got = es(UserMessage::DescriptionEmpty);
        assert_eq!(got, "La descripción no puede estar vacía");
    }

    #[test]
    fn description_too_long_en() {
        let got = en(UserMessage::DescriptionTooLong { max: 512 });
        assert_eq!(got, "Description exceeds maximum length of 512 characters");
    }

    #[test]
    fn description_too_long_es() {
        let got = es(UserMessage::DescriptionTooLong { max: 512 });
        assert_eq!(
            got,
            "La descripción excede la longitud máxima de 512 caracteres"
        );
    }

    #[test]
    fn barcode_empty_en() {
        let got = en(UserMessage::BarcodeEmpty);
        assert_eq!(got, "Barcode cannot be empty");
    }

    #[test]
    fn barcode_empty_es() {
        let got = es(UserMessage::BarcodeEmpty);
        assert_eq!(got, "El código de barras no puede estar vacío");
    }

    #[test]
    fn barcode_too_long_en() {
        let got = en(UserMessage::BarcodeTooLong { max: 64 });
        assert_eq!(got, "Barcode exceeds maximum length of 64 characters");
    }

    #[test]
    fn barcode_too_long_es() {
        let got = es(UserMessage::BarcodeTooLong { max: 64 });
        assert_eq!(
            got,
            "El código de barras excede la longitud máxima de 64 caracteres"
        );
    }

    #[test]
    fn barcode_invalid_chars_en() {
        let got = en(UserMessage::BarcodeInvalidChars);
        assert_eq!(got, "Barcode contains invalid characters");
    }

    #[test]
    fn barcode_invalid_chars_es() {
        let got = es(UserMessage::BarcodeInvalidChars);
        assert_eq!(got, "El código de barras contiene caracteres no válidos");
    }

    #[test]
    fn name_empty_en() {
        let got = en(UserMessage::NameEmpty);
        assert_eq!(got, "Name cannot be empty");
    }

    #[test]
    fn name_empty_es() {
        let got = es(UserMessage::NameEmpty);
        assert_eq!(got, "El nombre no puede estar vacío");
    }

    #[test]
    fn name_too_long_en() {
        let got = en(UserMessage::NameTooLong { max: 128 });
        assert_eq!(got, "Name exceeds maximum length of 128 characters");
    }

    #[test]
    fn name_too_long_es() {
        let got = es(UserMessage::NameTooLong { max: 128 });
        assert_eq!(got, "El nombre excede la longitud máxima de 128 caracteres");
    }

    #[test]
    fn scan_value_empty_en() {
        let got = en(UserMessage::ScanValueEmpty);
        assert_eq!(got, "Scan value cannot be empty");
    }

    #[test]
    fn scan_value_empty_es() {
        let got = es(UserMessage::ScanValueEmpty);
        assert_eq!(got, "El valor escaneado no puede estar vacío");
    }

    #[test]
    fn language_not_allowed_en() {
        let got = en(UserMessage::LanguageNotAllowed { value: "fr".into() });
        assert_eq!(got, "language must be one of {en, es}, got `fr`");
    }

    #[test]
    fn language_not_allowed_es() {
        let got = es(UserMessage::LanguageNotAllowed { value: "fr".into() });
        assert_eq!(got, "el idioma debe ser uno de {en, es}, se recibió `fr`");
    }

    // ─── Parser roundtrips for product/store catalog ─────────────────────────

    #[test]
    fn parse_sku_empty_roundtrips() {
        let en_msg = en(UserMessage::SkuEmpty);
        let parsed = parse_user_message_kind(&en_msg);
        assert!(matches!(parsed, Some(UserMessage::SkuEmpty)));
    }

    #[test]
    fn parse_sku_too_long_roundtrips() {
        let en_msg = en(UserMessage::SkuTooLong { max: 64 });
        let parsed = parse_user_message_kind(&en_msg);
        match parsed {
            Some(UserMessage::SkuTooLong { max }) => assert_eq!(max, 64),
            other => panic!("expected SkuTooLong, got {other:?}"),
        }
    }

    #[test]
    fn parse_description_empty_roundtrips() {
        let en_msg = en(UserMessage::DescriptionEmpty);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::DescriptionEmpty)
        ));
    }

    #[test]
    fn parse_description_too_long_roundtrips() {
        let en_msg = en(UserMessage::DescriptionTooLong { max: 512 });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::DescriptionTooLong { max }) => assert_eq!(max, 512),
            other => panic!("expected DescriptionTooLong, got {other:?}"),
        }
    }

    #[test]
    fn parse_barcode_empty_roundtrips() {
        let en_msg = en(UserMessage::BarcodeEmpty);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::BarcodeEmpty)
        ));
    }

    #[test]
    fn parse_barcode_too_long_roundtrips() {
        let en_msg = en(UserMessage::BarcodeTooLong { max: 64 });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::BarcodeTooLong { max }) => assert_eq!(max, 64),
            other => panic!("expected BarcodeTooLong, got {other:?}"),
        }
    }

    #[test]
    fn parse_barcode_invalid_chars_roundtrips() {
        let en_msg = en(UserMessage::BarcodeInvalidChars);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::BarcodeInvalidChars)
        ));
    }

    #[test]
    fn parse_name_empty_roundtrips() {
        let en_msg = en(UserMessage::NameEmpty);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::NameEmpty)
        ));
    }

    #[test]
    fn parse_name_too_long_roundtrips() {
        let en_msg = en(UserMessage::NameTooLong { max: 128 });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::NameTooLong { max }) => assert_eq!(max, 128),
            other => panic!("expected NameTooLong, got {other:?}"),
        }
    }

    #[test]
    fn parse_scan_value_empty_roundtrips() {
        let en_msg = en(UserMessage::ScanValueEmpty);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::ScanValueEmpty)
        ));
    }

    #[test]
    fn parse_language_not_allowed_roundtrips() {
        let en_msg = en(UserMessage::LanguageNotAllowed { value: "fr".into() });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::LanguageNotAllowed { value }) => assert_eq!(value, "fr"),
            other => panic!("expected LanguageNotAllowed, got {other:?}"),
        }
    }

    // ─── Parser: prefix collision guards ────────────────────────────────────

    #[test]
    fn parse_too_long_disambiguates_sku_vs_description() {
        // Same suffix ` characters` but different prefix → different variant.
        let sku_msg = en(UserMessage::SkuTooLong { max: 64 });
        let desc_msg = en(UserMessage::DescriptionTooLong { max: 512 });
        assert!(matches!(
            parse_user_message_kind(&sku_msg),
            Some(UserMessage::SkuTooLong { .. })
        ));
        assert!(matches!(
            parse_user_message_kind(&desc_msg),
            Some(UserMessage::DescriptionTooLong { .. })
        ));
    }

    #[test]
    fn parse_too_long_rejects_unknown_prefix() {
        // A truncated or unrelated string must not parse as any TooLong variant.
        let msg = "Something exceeds maximum length of 10 characters";
        let parsed = parse_user_message_kind(msg);
        assert!(
            !matches!(
                parsed,
                Some(
                    UserMessage::SkuTooLong { .. }
                        | UserMessage::DescriptionTooLong { .. }
                        | UserMessage::BarcodeTooLong { .. }
                        | UserMessage::NameTooLong { .. },
                )
            ),
            "unknown prefix must not match any TooLong variant: {parsed:?}"
        );
    }

    #[test]
    fn parse_too_long_rejects_non_numeric_max() {
        let msg = "SKU exceeds maximum length of many characters";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_language_not_allowed_rejects_wrong_closing() {
        // The ` characters` suffix from TooLong must not be confused with the
        // backtick close on LanguageNotAllowed.
        let msg = "language must be one of {en, es}, got `fr characters";
        assert!(parse_user_message_kind(msg).is_none());
    }

    // ─── localize_validation integration for the new catalog ─────────────────

    #[test]
    fn localize_validation_translates_sku_too_long() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "SKU exceeds maximum length of 64 characters".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(message, "El SKU excede la longitud máxima de 64 caracteres");
    }

    #[test]
    fn localize_validation_translates_language_not_allowed() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "language must be one of {en, es}, got `fr`".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(
            message,
            "el idioma debe ser uno de {en, es}, se recibió `fr`"
        );
    }

    // ─── Simple constant BusinessRule catalog ──────────────────────────────

    #[test]
    fn product_archived_for_barcode_en() {
        let got = en(UserMessage::ProductArchivedForBarcode);
        assert_eq!(got, "Cannot add barcode to an archived product");
    }

    #[test]
    fn product_archived_for_barcode_es() {
        let got = es(UserMessage::ProductArchivedForBarcode);
        assert_eq!(
            got,
            "No se puede agregar un código de barras a un producto archivado"
        );
    }

    // Lifecycle variant parity tests (`product-lifecycle-reusable-identifiers` PR 1).
    #[test]
    fn product_retired_for_mutation_en() {
        let got = en(UserMessage::ProductRetiredForMutation);
        assert_eq!(got, "Cannot modify a retired product");
    }

    #[test]
    fn product_retired_for_mutation_es() {
        let got = es(UserMessage::ProductRetiredForMutation);
        assert_eq!(got, "No se puede modificar un producto retirado");
    }

    #[test]
    fn retire_reason_required_en() {
        let got = en(UserMessage::RetireReasonRequired);
        assert_eq!(got, "Retire requires a non-empty reason");
    }

    #[test]
    fn retire_reason_required_es() {
        let got = es(UserMessage::RetireReasonRequired);
        assert_eq!(got, "Retirar requiere una razón no vacía");
    }

    #[test]
    fn product_retired_for_barcode_en() {
        let got = en(UserMessage::ProductRetiredForBarcode);
        assert_eq!(got, "Cannot add barcode to a retired product");
    }

    #[test]
    fn product_retired_for_barcode_es() {
        let got = es(UserMessage::ProductRetiredForBarcode);
        assert_eq!(
            got,
            "No se puede agregar un código de barras a un producto retirado"
        );
    }

    /// Parser round-trip: each new lifecycle variant must round-trip back
    /// to its originating variant when `parse_user_message_kind` reads
    /// the canonical English string. The helper is the post-localization
    /// round-trip path used by `localize_business_rule` /
    /// `localize_validation`.
    #[test]
    fn parse_user_message_kind_roundtrips_lifecycle_variants() {
        // `UserMessage` is not `Copy` (the enum carries tuple-shaped
        // variants like `ResourceNotFound { resource, id }`), so we
        // clone the variant up-front and reuse it across the format +
        // post-format assertions.
        let cases: &[(UserMessage, &str)] = &[
            (
                UserMessage::ProductRetiredForMutation,
                "Cannot modify a retired product",
            ),
            (
                UserMessage::RetireReasonRequired,
                "Retire requires a non-empty reason",
            ),
            (
                UserMessage::ProductRetiredForBarcode,
                "Cannot add barcode to a retired product",
            ),
        ];
        for (variant, expected) in cases {
            let got = user_message(variant.clone(), Locale::En);
            assert_eq!(got, *expected);
            let parsed = parse_user_message_kind(expected);
            assert_eq!(
                parsed,
                Some(variant.clone()),
                "parser must round-trip `{expected}` back to {variant:?}",
            );
        }
    }

    #[test]
    fn inactive_store_location_en() {
        let got = en(UserMessage::InactiveStoreLocation);
        assert_eq!(got, "Cannot add location to an inactive store");
    }

    #[test]
    fn inactive_store_location_es() {
        let got = es(UserMessage::InactiveStoreLocation);
        assert_eq!(
            got,
            "No se puede agregar una ubicación a una tienda inactiva"
        );
    }

    #[test]
    fn restore_requires_confirmation_en() {
        let got = en(UserMessage::RestoreRequiresConfirmation);
        assert_eq!(got, "Restore requires explicit user confirmation.");
    }

    #[test]
    fn restore_requires_confirmation_es() {
        let got = es(UserMessage::RestoreRequiresConfirmation);
        assert_eq!(
            got,
            "La restauración requiere confirmación explícita del usuario."
        );
    }

    #[test]
    fn unit_still_referenced_en() {
        let got = en(UserMessage::UnitStillReferenced);
        assert_eq!(
            got,
            "Unit is still referenced by product(s) and cannot be archived"
        );
    }

    #[test]
    fn unit_still_referenced_es() {
        let got = es(UserMessage::UnitStillReferenced);
        assert_eq!(
            got,
            "La unidad todavía está referenciada por producto(s) y no se puede archivar"
        );
    }

    // ─── Parser roundtrips for simple BusinessRule ──────────────────────────

    #[test]
    fn parse_product_archived_for_barcode_roundtrips() {
        let en_msg = en(UserMessage::ProductArchivedForBarcode);
        let parsed = parse_user_message_kind(&en_msg);
        assert!(matches!(
            parsed,
            Some(UserMessage::ProductArchivedForBarcode)
        ));
        // Round-trip: re-formatting the parsed variant must yield the same EN string.
        assert_eq!(en_msg, en(parsed.unwrap()));
    }

    #[test]
    fn parse_inactive_store_location_roundtrips() {
        let en_msg = en(UserMessage::InactiveStoreLocation);
        let parsed = parse_user_message_kind(&en_msg);
        assert!(matches!(parsed, Some(UserMessage::InactiveStoreLocation)));
        assert_eq!(en_msg, en(parsed.unwrap()));
    }

    #[test]
    fn parse_restore_requires_confirmation_roundtrips() {
        let en_msg = en(UserMessage::RestoreRequiresConfirmation);
        let parsed = parse_user_message_kind(&en_msg);
        assert!(matches!(
            parsed,
            Some(UserMessage::RestoreRequiresConfirmation)
        ));
        assert_eq!(en_msg, en(parsed.unwrap()));
    }

    #[test]
    fn parse_unit_still_referenced_roundtrips() {
        let en_msg = en(UserMessage::UnitStillReferenced);
        let parsed = parse_user_message_kind(&en_msg);
        assert!(matches!(parsed, Some(UserMessage::UnitStillReferenced)));
        assert_eq!(en_msg, en(parsed.unwrap()));
    }

    // ─── localize_business_rule integration ────────────────────────────────

    #[test]
    fn localize_business_rule_translates_known_message() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot add barcode to an archived product".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "No se puede agregar un código de barras a un producto archivado"
        );
    }

    #[test]
    fn localize_business_rule_translates_restore_confirmation() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Restore requires explicit user confirmation.".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "La restauración requiere confirmación explícita del usuario."
        );
    }

    #[test]
    fn localize_business_rule_preserves_unknown_business_rule_message() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "some dynamic business rule with status=active qty=5".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        // Unknown BusinessRule strings stay English so dynamic messages keep their canonical form.
        assert_eq!(
            message,
            "some dynamic business rule with status=active qty=5"
        );
    }

    #[test]
    fn localize_business_rule_ignores_non_business_rule_error() {
        // Validation errors must NOT be touched by localize_business_rule — that
        // is localize_validation's responsibility. This guards against accidental
        // cross-contamination between the two helpers.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "SKU cannot be empty".into(),
        });
        let result = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = result else {
            panic!("expected Validation untouched");
        };
        assert_eq!(message, "SKU cannot be empty");
    }

    #[test]
    fn localize_business_rule_ignores_infrastructure_error() {
        // Infrastructure errors are not UserMessage-shaped and must pass through.
        // Mirrors `localize_validation_ignores_non_validation_error` by exercising
        // both a non-BusinessRule Domain variant (NotFound) and a non-Domain
        // variant (Infrastructure) to assert that `localize_business_rule` only
        // touches `DomainError::BusinessRule`.
        use crate::error::{AppError, DomainError, InfrastructureError};
        let err = AppError::Domain(DomainError::NotFound {
            resource: "product",
            id: "missing".into(),
        });
        let result = localize_business_rule(err, Locale::Es);
        match result {
            AppError::Domain(DomainError::NotFound { resource, id }) => {
                assert_eq!(resource, "product");
                assert_eq!(id, "missing");
            }
            other => panic!("expected NotFound unchanged, got {other:?}"),
        }
        // Also exercise the non-Domain variant path (Infrastructure error) for completeness.
        let err = AppError::Infrastructure(InfrastructureError::Io(std::io::Error::new(
            std::io::ErrorKind::Other,
            "io",
        )));
        let _ = localize_business_rule(err, Locale::Es);
    }

    #[test]
    fn localize_validation_still_ignores_non_validation_error() {
        // Companion to the BusinessRule guard: confirm that the existing
        // helper continues to ignore non-Validation domain errors after the
        // addition of `localize_business_rule`.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot add barcode to an archived product".into(),
        });
        let result = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = result else {
            panic!("expected BusinessRule untouched by localize_validation");
        };
        // The English BusinessRule string must be preserved untouched — only
        // `localize_business_rule` knows how to translate it.
        assert_eq!(message, "Cannot add barcode to an archived product");
    }

    // ─── Expiry lot dynamic BusinessRule + adjacent Validation ──────────────
    //
    // The five dynamic messages and one constant here mirror the exact EN
    // shapes emitted by `services::expiry_lots`. Parser roundtrips guard
    // byte-for-byte fidelity through `localize_*` at the command boundary.

    #[test]
    fn cannot_update_lot_status_en() {
        let got = en(UserMessage::CannotUpdateLotStatus {
            status: "archived".into(),
        });
        assert_eq!(got, "Cannot update lot: status is `archived`");
    }

    #[test]
    fn cannot_update_lot_status_es() {
        let got = es(UserMessage::CannotUpdateLotStatus {
            status: "archived".into(),
        });
        assert_eq!(
            got,
            "No se puede actualizar el lote: el estado es `archived`"
        );
    }

    #[test]
    fn cannot_update_lot_status_resolved_en() {
        // Use the resolved status too — the parser must keep both paths working.
        let got = en(UserMessage::CannotUpdateLotStatus {
            status: "resolved".into(),
        });
        assert_eq!(got, "Cannot update lot: status is `resolved`");
    }

    #[test]
    fn cannot_change_quantity_direct_en() {
        let got = en(UserMessage::CannotChangeQuantityDirect {
            quantity: 10.0,
            unit: "L".into(),
        });
        assert_eq!(
            got,
            "Cannot change quantity of expiry lot directly: quantity must remain 10.00 L. Use movement / adjustment / resolve actions to change it."
        );
    }

    #[test]
    fn cannot_change_quantity_direct_es() {
        let got = es(UserMessage::CannotChangeQuantityDirect {
            quantity: 3.5,
            unit: "kg".into(),
        });
        assert_eq!(
            got,
            "No se puede cambiar la cantidad del lote de caducidad directamente: la cantidad debe permanecer en 3.50 kg. Use las acciones de movimiento / ajuste / resolución para cambiarla."
        );
    }

    #[test]
    fn cannot_archive_lot_status_en() {
        let got = en(UserMessage::CannotArchiveLotStatus {
            status: "resolved".into(),
        });
        assert_eq!(got, "Cannot archive lot: status is already `resolved`");
    }

    #[test]
    fn cannot_archive_lot_status_es() {
        let got = es(UserMessage::CannotArchiveLotStatus {
            status: "archived".into(),
        });
        assert_eq!(
            got,
            "No se puede archivar el lote: el estado ya es `archived`"
        );
    }

    #[test]
    fn lot_no_longer_active_en() {
        let got = en(UserMessage::LotNoLongerActive);
        assert_eq!(got, "Lot is no longer active and cannot be archived");
    }

    #[test]
    fn lot_no_longer_active_es() {
        let got = es(UserMessage::LotNoLongerActive);
        assert_eq!(got, "El lote ya no está activo y no se puede archivar");
    }

    #[test]
    fn cannot_resolve_lot_status_en() {
        let got = en(UserMessage::CannotResolveLotStatus {
            status: "archived".into(),
        });
        assert_eq!(got, "Cannot resolve lot: lot is already `archived`");
    }

    #[test]
    fn cannot_resolve_lot_status_es() {
        let got = es(UserMessage::CannotResolveLotStatus {
            status: "resolved".into(),
        });
        assert_eq!(
            got,
            "No se puede resolver el lote: el lote ya está `resolved`"
        );
    }

    #[test]
    fn resolve_quantity_exceeds_remaining_en() {
        let got = en(UserMessage::ResolveQuantityExceedsRemaining {
            requested: 3.0,
            unit: "L".into(),
            available: 10.0,
        });
        assert_eq!(got, "Cannot resolve 3.00 L: only 10.00 L remain");
    }

    #[test]
    fn resolve_quantity_exceeds_remaining_es() {
        let got = es(UserMessage::ResolveQuantityExceedsRemaining {
            requested: 2.5,
            unit: "kg".into(),
            available: 5.0,
        });
        assert_eq!(got, "No se pueden resolver 2.50 kg: solo quedan 5.00 kg");
    }

    // ─── Parser roundtrips for expiry-lot dynamic messages ──────────────────

    #[test]
    fn parse_cannot_update_lot_status_roundtrips() {
        let en_msg = en(UserMessage::CannotUpdateLotStatus {
            status: "archived".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::CannotUpdateLotStatus { status }) => {
                assert_eq!(status, "archived")
            }
            other => panic!("expected CannotUpdateLotStatus, got {other:?}"),
        }
        // Full format round-trip must reproduce the canonical English byte-for-byte.
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_cannot_change_quantity_direct_roundtrips() {
        let en_msg = en(UserMessage::CannotChangeQuantityDirect {
            quantity: 10.0,
            unit: "L".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::CannotChangeQuantityDirect { quantity, unit }) => {
                assert_eq!(quantity, 10.0);
                assert_eq!(unit, "L");
            }
            other => panic!("expected CannotChangeQuantityDirect, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_cannot_archive_lot_status_roundtrips() {
        let en_msg = en(UserMessage::CannotArchiveLotStatus {
            status: "resolved".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::CannotArchiveLotStatus { status }) => {
                assert_eq!(status, "resolved")
            }
            other => panic!("expected CannotArchiveLotStatus, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_lot_no_longer_active_roundtrips() {
        let en_msg = en(UserMessage::LotNoLongerActive);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::LotNoLongerActive)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_cannot_resolve_lot_status_roundtrips() {
        let en_msg = en(UserMessage::CannotResolveLotStatus {
            status: "archived".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::CannotResolveLotStatus { status }) => {
                assert_eq!(status, "archived")
            }
            other => panic!("expected CannotResolveLotStatus, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_resolve_quantity_exceeds_remaining_roundtrips() {
        let en_msg = en(UserMessage::ResolveQuantityExceedsRemaining {
            requested: 3.0,
            unit: "L".into(),
            available: 10.0,
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::ResolveQuantityExceedsRemaining {
                requested,
                unit,
                available,
            }) => {
                assert_eq!(requested, 3.0);
                assert_eq!(unit, "L");
                assert_eq!(available, 10.0);
            }
            other => panic!("expected ResolveQuantityExceedsRemaining, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    // ─── Parser guards: prefix disambiguation ────────────────────────────────

    #[test]
    fn parse_backticked_disambiguates_update_vs_archive_lot() {
        // The three expiry-lot dynamic BusinessRule messages share the
        // `\`{status}\`` suffix but differ in their prefixes. The parser must
        // route each one to the correct variant.
        let update_msg = en(UserMessage::CannotUpdateLotStatus {
            status: "archived".into(),
        });
        let archive_msg = en(UserMessage::CannotArchiveLotStatus {
            status: "archived".into(),
        });
        let resolve_msg = en(UserMessage::CannotResolveLotStatus {
            status: "archived".into(),
        });
        assert!(matches!(
            parse_user_message_kind(&update_msg),
            Some(UserMessage::CannotUpdateLotStatus { .. })
        ));
        assert!(matches!(
            parse_user_message_kind(&archive_msg),
            Some(UserMessage::CannotArchiveLotStatus { .. })
        ));
        assert!(matches!(
            parse_user_message_kind(&resolve_msg),
            Some(UserMessage::CannotResolveLotStatus { .. })
        ));
    }

    #[test]
    fn parse_backticked_rejects_empty_status() {
        // A backticked suffix with no captured status (e.g. ``) must not
        // round-trip — the upstream service always emits at least one
        // character between the backticks.
        let msg = "Cannot update lot: status is ``";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_backticked_rejects_inner_backtick() {
        // A status containing a backtick would be ambiguous. The upstream
        // service doesn't emit one, but a malformed input must not round-trip.
        let msg = "Cannot update lot: status is `weird`status`";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_change_quantity_direct_rejects_unknown_suffix() {
        // Missing the `. Use movement / adjustment / resolve actions to change it.`
        // suffix → must not match.
        let msg = "Cannot change quantity of expiry lot directly: quantity must remain 10.00 L";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_change_quantity_direct_rejects_non_numeric_quantity() {
        let msg = "Cannot change quantity of expiry lot directly: quantity must remain many L. Use movement / adjustment / resolve actions to change it.";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_resolve_quantity_exceeds_remaining_rejects_mismatched_units() {
        // A malformed message with different units on the two sides must not
        // parse — the upstream service reuses `lot.unit` so they always agree.
        let msg = "Cannot resolve 3.00 L: only 10.00 kg remain";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_resolve_quantity_exceeds_remaining_rejects_missing_middle() {
        let msg = "Cannot resolve 3.00 L only 10.00 L remain";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_resolve_quantity_exceeds_remaining_rejects_missing_suffix() {
        let msg = "Cannot resolve 3.00 L: only 10.00 L";
        assert!(parse_user_message_kind(msg).is_none());
    }

    // ─── localize_business_rule / localize_validation integration ────────────

    #[test]
    fn localize_business_rule_translates_cannot_update_lot_status() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot update lot: status is `archived`".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "No se puede actualizar el lote: el estado es `archived`"
        );
    }

    #[test]
    fn localize_business_rule_translates_cannot_change_quantity_direct() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot change quantity of expiry lot directly: quantity must remain 10.00 L. Use movement / adjustment / resolve actions to change it.".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "No se puede cambiar la cantidad del lote de caducidad directamente: la cantidad debe permanecer en 10.00 L. Use las acciones de movimiento / ajuste / resolución para cambiarla."
        );
    }

    #[test]
    fn localize_business_rule_translates_cannot_archive_lot_status() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot archive lot: status is already `resolved`".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "No se puede archivar el lote: el estado ya es `resolved`"
        );
    }

    #[test]
    fn localize_business_rule_translates_lot_no_longer_active() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Lot is no longer active and cannot be archived".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(message, "El lote ya no está activo y no se puede archivar");
    }

    #[test]
    fn localize_business_rule_translates_cannot_resolve_lot_status() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot resolve lot: lot is already `archived`".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "No se puede resolver el lote: el lote ya está `archived`"
        );
    }

    #[test]
    fn localize_validation_translates_resolve_quantity_exceeds_remaining() {
        // ResolveQuantityExceedsRemaining is a Validation, not a
        // BusinessRule, so `localize_validation` must own it. Guard against
        // accidentally wiring it through `localize_business_rule`.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Cannot resolve 3.00 L: only 10.00 L remain".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(message, "No se pueden resolver 3.00 L: solo quedan 10.00 L");
    }

    #[test]
    fn localize_business_rule_passes_through_resolve_quantity_validation() {
        // The Validation variant must NOT be touched by `localize_business_rule`
        // — that would mis-categorize a Validation error as a BusinessRule at
        // the IPC boundary. Guard against accidental cross-wiring.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Cannot resolve 3.00 L: only 10.00 L remain".into(),
        });
        let result = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = result else {
            panic!("expected Validation untouched by localize_business_rule");
        };
        assert_eq!(message, "Cannot resolve 3.00 L: only 10.00 L remain");
    }

    #[test]
    fn localize_validation_passes_through_expiry_lot_business_rule() {
        // Symmetric guard: the dynamic BusinessRule variants must NOT be
        // touched by `localize_validation`, only by `localize_business_rule`.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Cannot update lot: status is `archived`".into(),
        });
        let result = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = result else {
            panic!("expected BusinessRule untouched by localize_validation");
        };
        assert_eq!(message, "Cannot update lot: status is `archived`");
    }

    // ─── Lot movement dynamic + constant messages ────────────────────────
    //
    // EN/ES literal assertions per variant, parser roundtrips, prefix
    // disambiguation guards, and `localize_*` integration for the new
    // Validation / BusinessRule surfaces that
    // `services::lot_movements::create_lot_movement` emits through the
    // command boundary.

    #[test]
    fn unknown_movement_kind_en() {
        let got = en(UserMessage::UnknownMovementKind {
            kind: "bogus".into(),
        });
        assert_eq!(got, "Unknown movement kind: `bogus`");
    }

    #[test]
    fn unknown_movement_kind_es() {
        let got = es(UserMessage::UnknownMovementKind {
            kind: "bogus".into(),
        });
        assert_eq!(got, "Tipo de movimiento desconocido: `bogus`");
    }

    #[test]
    fn direction_required_for_inventory_adjustment_en() {
        let got = en(UserMessage::DirectionRequiredForInventoryAdjustment);
        assert_eq!(got, "direction is required for inventory_adjustment");
    }

    #[test]
    fn direction_required_for_inventory_adjustment_es() {
        let got = es(UserMessage::DirectionRequiredForInventoryAdjustment);
        assert_eq!(got, "direction es obligatorio para inventory_adjustment");
    }

    #[test]
    fn direction_only_for_inventory_adjustment_en() {
        let got = en(UserMessage::DirectionOnlyForInventoryAdjustment {
            kind: "exit:sale".into(),
        });
        assert_eq!(
            got,
            "direction is only valid for inventory_adjustment, not `exit:sale`"
        );
    }

    #[test]
    fn direction_only_for_inventory_adjustment_es() {
        let got = es(UserMessage::DirectionOnlyForInventoryAdjustment {
            kind: "transfer".into(),
        });
        assert_eq!(
            got,
            "direction solo es válido para inventory_adjustment, no para `transfer`"
        );
    }

    #[test]
    fn entry_initial_no_source_en() {
        let got = en(UserMessage::EntryInitialNoSource);
        assert_eq!(got, "entry:initial must not have a source location");
    }

    #[test]
    fn entry_initial_no_source_es() {
        let got = es(UserMessage::EntryInitialNoSource);
        assert_eq!(got, "entry:initial no debe tener ubicación de origen");
    }

    #[test]
    fn entry_initial_requires_destination_en() {
        let got = en(UserMessage::EntryInitialRequiresDestination);
        assert_eq!(got, "entry:initial requires a destination location");
    }

    #[test]
    fn entry_initial_requires_destination_es() {
        let got = es(UserMessage::EntryInitialRequiresDestination);
        assert_eq!(got, "entry:initial requiere una ubicación de destino");
    }

    #[test]
    fn transfer_requires_source_en() {
        let got = en(UserMessage::TransferRequiresSource);
        assert_eq!(got, "transfer requires a source location");
    }

    #[test]
    fn transfer_requires_source_es() {
        let got = es(UserMessage::TransferRequiresSource);
        assert_eq!(got, "transfer requiere una ubicación de origen");
    }

    #[test]
    fn transfer_requires_destination_en() {
        let got = en(UserMessage::TransferRequiresDestination);
        assert_eq!(got, "transfer requires a destination location");
    }

    #[test]
    fn transfer_requires_destination_es() {
        let got = es(UserMessage::TransferRequiresDestination);
        assert_eq!(got, "transfer requiere una ubicación de destino");
    }

    #[test]
    fn transfer_source_and_destination_differ_en() {
        let got = en(UserMessage::TransferSourceAndDestinationDiffer);
        assert_eq!(got, "transfer source and destination must differ");
    }

    #[test]
    fn transfer_source_and_destination_differ_es() {
        let got = es(UserMessage::TransferSourceAndDestinationDiffer);
        assert_eq!(
            got,
            "el origen y el destino de transfer deben ser distintos"
        );
    }

    #[test]
    fn inventory_adjustment_increase_no_source_en() {
        let got = en(UserMessage::InventoryAdjustmentIncreaseNoSource);
        assert_eq!(
            got,
            "inventory_adjustment with direction=increase must not have a source location"
        );
    }

    #[test]
    fn inventory_adjustment_increase_no_source_es() {
        let got = es(UserMessage::InventoryAdjustmentIncreaseNoSource);
        assert_eq!(
            got,
            "inventory_adjustment con direction=increase no debe tener ubicación de origen"
        );
    }

    #[test]
    fn inventory_adjustment_increase_requires_destination_en() {
        let got = en(UserMessage::InventoryAdjustmentIncreaseRequiresDestination);
        assert_eq!(
            got,
            "inventory_adjustment with direction=increase requires a destination location"
        );
    }

    #[test]
    fn inventory_adjustment_increase_requires_destination_es() {
        let got = es(UserMessage::InventoryAdjustmentIncreaseRequiresDestination);
        assert_eq!(
            got,
            "inventory_adjustment con direction=increase requiere una ubicación de destino"
        );
    }

    #[test]
    fn inventory_adjustment_decrease_no_destination_en() {
        let got = en(UserMessage::InventoryAdjustmentDecreaseNoDestination);
        assert_eq!(
            got,
            "inventory_adjustment with direction=decrease must not have a destination location"
        );
    }

    #[test]
    fn inventory_adjustment_decrease_no_destination_es() {
        let got = es(UserMessage::InventoryAdjustmentDecreaseNoDestination);
        assert_eq!(
            got,
            "inventory_adjustment con direction=decrease no debe tener ubicación de destino"
        );
    }

    #[test]
    fn inventory_adjustment_decrease_requires_source_en() {
        let got = en(UserMessage::InventoryAdjustmentDecreaseRequiresSource);
        assert_eq!(
            got,
            "inventory_adjustment with direction=decrease requires a source location"
        );
    }

    #[test]
    fn inventory_adjustment_decrease_requires_source_es() {
        let got = es(UserMessage::InventoryAdjustmentDecreaseRequiresSource);
        assert_eq!(
            got,
            "inventory_adjustment con direction=decrease requiere una ubicación de origen"
        );
    }

    #[test]
    fn exit_requires_source_en() {
        let got = en(UserMessage::ExitRequiresSource {
            kind: "exit:sale".into(),
        });
        assert_eq!(got, "`exit:sale` requires a source location");
    }

    #[test]
    fn exit_requires_source_es() {
        let got = es(UserMessage::ExitRequiresSource {
            kind: "exit:waste".into(),
        });
        assert_eq!(got, "`exit:waste` requiere una ubicación de origen");
    }

    #[test]
    fn exit_no_destination_en() {
        let got = en(UserMessage::ExitNoDestination {
            kind: "exit:sale".into(),
        });
        assert_eq!(got, "`exit:sale` must not have a destination location");
    }

    #[test]
    fn exit_no_destination_es() {
        let got = es(UserMessage::ExitNoDestination {
            kind: "exit:damaged".into(),
        });
        assert_eq!(got, "`exit:damaged` no debe tener ubicación de destino");
    }

    #[test]
    fn notes_required_for_movement_en() {
        let got = en(UserMessage::NotesRequiredForMovement {
            kind: "exit:other".into(),
        });
        assert_eq!(got, "Notes are required for movement kind `exit:other`");
    }

    #[test]
    fn notes_required_for_movement_es() {
        let got = es(UserMessage::NotesRequiredForMovement {
            kind: "inventory_adjustment".into(),
        });
        assert_eq!(
            got,
            "Las notas son obligatorias para el tipo de movimiento `inventory_adjustment`"
        );
    }

    #[test]
    fn quantity_integer_fractional_en() {
        let got = en(UserMessage::QuantityIntegerFractional { value: 1.5 });
        assert_eq!(
            got,
            "Quantity must be a whole number for integer-unit products, got 1.5"
        );
    }

    #[test]
    fn quantity_integer_fractional_es() {
        let got = es(UserMessage::QuantityIntegerFractional { value: 0.25 });
        assert_eq!(
            got,
            "La cantidad debe ser un número entero para productos con unidad entera, se recibió 0.25"
        );
    }

    #[test]
    fn insufficient_balance_en() {
        let got = en(UserMessage::InsufficientBalance {
            available: 2.0,
            requested: 5.0,
        });
        assert_eq!(
            got,
            "Insufficient balance at source location: available=2, requested=5"
        );
    }

    #[test]
    fn insufficient_balance_es() {
        let got = es(UserMessage::InsufficientBalance {
            available: 1.5,
            requested: 3.0,
        });
        assert_eq!(
            got,
            "Saldo insuficiente en la ubicación de origen: disponible=1.5, solicitado=3"
        );
    }

    #[test]
    fn location_inactive_en() {
        let got = en(UserMessage::LocationInactive);
        assert_eq!(got, "Location is inactive");
    }

    #[test]
    fn location_inactive_es() {
        let got = es(UserMessage::LocationInactive);
        assert_eq!(got, "La ubicación está inactiva");
    }

    // ─── Parser roundtrips for lot movement messages ────────────────────

    #[test]
    fn parse_unknown_movement_kind_roundtrips() {
        let en_msg = en(UserMessage::UnknownMovementKind {
            kind: "weird".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::UnknownMovementKind { kind }) => assert_eq!(kind, "weird"),
            other => panic!("expected UnknownMovementKind, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_direction_required_roundtrips() {
        let en_msg = en(UserMessage::DirectionRequiredForInventoryAdjustment);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::DirectionRequiredForInventoryAdjustment)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_direction_only_for_inventory_adjustment_roundtrips() {
        let en_msg = en(UserMessage::DirectionOnlyForInventoryAdjustment {
            kind: "exit:sale".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::DirectionOnlyForInventoryAdjustment { kind }) => {
                assert_eq!(kind, "exit:sale")
            }
            other => panic!("expected DirectionOnlyForInventoryAdjustment, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_entry_initial_constant_roundtrips() {
        let en_msg = en(UserMessage::EntryInitialNoSource);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::EntryInitialNoSource)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_entry_initial_requires_destination_roundtrips() {
        let en_msg = en(UserMessage::EntryInitialRequiresDestination);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::EntryInitialRequiresDestination)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_transfer_constant_roundtrips() {
        let en_msg = en(UserMessage::TransferRequiresSource);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::TransferRequiresSource)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_transfer_requires_destination_roundtrips() {
        let en_msg = en(UserMessage::TransferRequiresDestination);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::TransferRequiresDestination)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_transfer_source_and_destination_differ_roundtrips() {
        let en_msg = en(UserMessage::TransferSourceAndDestinationDiffer);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::TransferSourceAndDestinationDiffer)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_inventory_adjustment_increase_no_source_roundtrips() {
        let en_msg = en(UserMessage::InventoryAdjustmentIncreaseNoSource);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::InventoryAdjustmentIncreaseNoSource)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_inventory_adjustment_increase_requires_destination_roundtrips() {
        let en_msg = en(UserMessage::InventoryAdjustmentIncreaseRequiresDestination);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::InventoryAdjustmentIncreaseRequiresDestination)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_inventory_adjustment_decrease_no_destination_roundtrips() {
        let en_msg = en(UserMessage::InventoryAdjustmentDecreaseNoDestination);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::InventoryAdjustmentDecreaseNoDestination)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_inventory_adjustment_decrease_requires_source_roundtrips() {
        let en_msg = en(UserMessage::InventoryAdjustmentDecreaseRequiresSource);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::InventoryAdjustmentDecreaseRequiresSource)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_exit_requires_source_roundtrips() {
        let en_msg = en(UserMessage::ExitRequiresSource {
            kind: "exit:sale".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::ExitRequiresSource { kind }) => assert_eq!(kind, "exit:sale"),
            other => panic!("expected ExitRequiresSource, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_exit_no_destination_roundtrips() {
        let en_msg = en(UserMessage::ExitNoDestination {
            kind: "exit:waste".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::ExitNoDestination { kind }) => assert_eq!(kind, "exit:waste"),
            other => panic!("expected ExitNoDestination, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_notes_required_for_movement_roundtrips() {
        let en_msg = en(UserMessage::NotesRequiredForMovement {
            kind: "exit:other".into(),
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::NotesRequiredForMovement { kind }) => {
                assert_eq!(kind, "exit:other")
            }
            other => panic!("expected NotesRequiredForMovement, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_quantity_integer_fractional_roundtrips() {
        let en_msg = en(UserMessage::QuantityIntegerFractional { value: 1.5 });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::QuantityIntegerFractional { value }) => {
                assert_eq!(value, 1.5)
            }
            other => panic!("expected QuantityIntegerFractional, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_insufficient_balance_roundtrips() {
        let en_msg = en(UserMessage::InsufficientBalance {
            available: 2.0,
            requested: 5.0,
        });
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::InsufficientBalance {
                available,
                requested,
            }) => {
                assert_eq!(available, 2.0);
                assert_eq!(requested, 5.0);
            }
            other => panic!("expected InsufficientBalance, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_location_inactive_roundtrips() {
        let en_msg = en(UserMessage::LocationInactive);
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::LocationInactive)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    // ─── Parser roundtrips for distributed lot creation (Task 2) ─────────

    #[test]
    fn distribution_empty_en_roundtrips() {
        let en_msg = en(UserMessage::DistributionEmpty);
        assert_eq!(
            en_msg, "Distribution must contain at least one allocation",
            "English message must match the canonical DistributionEmpty text",
        );
        assert!(matches!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::DistributionEmpty)
        ));
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn distribution_empty_es_keeps_canonical_translation() {
        // The Spanish variant is also pinned here so a regression in the
        // translator cannot silently drop the empty-distribution message
        // from the localised catalog.
        let es_msg = es(UserMessage::DistributionEmpty);
        assert_eq!(
            es_msg, "La distribución debe contener al menos una asignación",
            "Spanish message must match the canonical DistributionEmpty text",
        );
    }

    #[test]
    fn parse_distribution_duplicate_location_roundtrips() {
        let en_msg = en(UserMessage::DistributionDuplicateLocation {
            location_id: "loc-anchor".into(),
        });
        assert_eq!(
            en_msg, "Location `loc-anchor` appears more than once in the distribution",
            "English message must follow the canonical DistributionDuplicateLocation template",
        );
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::DistributionDuplicateLocation { location_id }) => {
                assert_eq!(location_id, "loc-anchor");
            }
            other => panic!("expected DistributionDuplicateLocation, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_distribution_location_not_in_store_roundtrips() {
        let en_msg = en(UserMessage::DistributionLocationNotInStore {
            location_id: "loc-foreign".into(),
            store_id: "store-main".into(),
        });
        assert_eq!(
            en_msg, "Location `loc-foreign` does not belong to store `store-main`",
            "English message must follow the canonical DistributionLocationNotInStore template",
        );
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::DistributionLocationNotInStore {
                location_id,
                store_id,
            }) => {
                assert_eq!(location_id, "loc-foreign");
                assert_eq!(store_id, "store-main");
            }
            other => panic!("expected DistributionLocationNotInStore, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_distribution_total_mismatch_roundtrips() {
        let en_msg = en(UserMessage::DistributionTotalMismatch {
            expected: 10.0,
            actual: 9.0,
        });
        assert_eq!(
            en_msg, "Distribution total `9.00` does not match expected total `10.00`",
            "English message must follow the canonical DistributionTotalMismatch template",
        );
        match parse_user_message_kind(&en_msg) {
            Some(UserMessage::DistributionTotalMismatch { expected, actual }) => {
                assert_eq!(expected, 10.0);
                assert_eq!(actual, 9.0);
            }
            other => panic!("expected DistributionTotalMismatch, got {other:?}"),
        }
        let parsed = parse_user_message_kind(&en_msg).unwrap();
        assert_eq!(en_msg, en(parsed));
    }

    #[test]
    fn parse_distribution_duplicate_and_not_in_store_do_not_collide() {
        // `DistributionDuplicateLocation` and
        // `DistributionLocationNotInStore` share the `Location \`` prefix;
        // the constant suffixes must keep them apart so neither variant
        // can swallow the other.
        let dup_msg = en(UserMessage::DistributionDuplicateLocation {
            location_id: "loc-anchor".into(),
        });
        let not_in_store_msg = en(UserMessage::DistributionLocationNotInStore {
            location_id: "loc-foreign".into(),
            store_id: "store-main".into(),
        });
        assert!(matches!(
            parse_user_message_kind(&dup_msg),
            Some(UserMessage::DistributionDuplicateLocation { .. })
        ));
        assert!(matches!(
            parse_user_message_kind(&not_in_store_msg),
            Some(UserMessage::DistributionLocationNotInStore { .. })
        ));
    }

    // ─── Parser prefix disambiguation guards ─────────────────────────────

    #[test]
    fn parse_lot_movement_transfer_does_not_collide_with_inventory_adjustment() {
        // The two constant-text TransferRequiresSource and
        // InventoryAdjustmentIncreaseNoSource have different surface shapes.
        // A typo in the parser must not let one match the other.
        let transfer_msg = en(UserMessage::TransferRequiresSource);
        let inc_no_source_msg = en(UserMessage::InventoryAdjustmentIncreaseNoSource);
        assert!(matches!(
            parse_user_message_kind(&transfer_msg),
            Some(UserMessage::TransferRequiresSource)
        ));
        assert!(matches!(
            parse_user_message_kind(&inc_no_source_msg),
            Some(UserMessage::InventoryAdjustmentIncreaseNoSource)
        ));
    }

    #[test]
    fn parse_exit_kind_message_rejects_missing_backticks() {
        // Missing backticks around the captured kind must not parse.
        let msg = "exit:sale requires a source location";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_exit_kind_message_rejects_inner_backtick() {
        // An inner backtick in the kind would be ambiguous; the helper
        // rejects it to keep the round-trip deterministic.
        let msg = "`exit`weird` requires a source location";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_exit_kind_message_rejects_empty_kind() {
        // Empty kind must not parse — the upstream service always emits
        // a non-empty `MovementKind::Display` value.
        let msg = "`` requires a source location";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_quantity_integer_fractional_rejects_non_numeric_value() {
        let msg = "Quantity must be a whole number for integer-unit products, got many";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_insufficient_balance_rejects_missing_middle() {
        let msg = "Insufficient balance at source location: available=2 requested=5";
        assert!(parse_user_message_kind(msg).is_none());
    }

    #[test]
    fn parse_insufficient_balance_rejects_non_numeric_pair() {
        let msg = "Insufficient balance at source location: available=many, requested=5";
        assert!(parse_user_message_kind(msg).is_none());
    }

    // ─── localize_validation / localize_business_rule integration ────────

    #[test]
    fn localize_validation_translates_unknown_movement_kind() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Unknown movement kind: `bogus`".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(message, "Tipo de movimiento desconocido: `bogus`");
    }

    #[test]
    fn localize_validation_translates_entry_initial_no_source() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "entry:initial must not have a source location".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(message, "entry:initial no debe tener ubicación de origen");
    }

    #[test]
    fn localize_validation_transfers_quantity_integer_fractional() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Quantity must be a whole number for integer-unit products, got 1.5".into(),
        });
        let localized = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = localized else {
            panic!("expected Validation");
        };
        assert_eq!(
            message,
            "La cantidad debe ser un número entero para productos con unidad entera, se recibió 1.5"
        );
    }

    #[test]
    fn localize_business_rule_translates_insufficient_balance() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Insufficient balance at source location: available=2, requested=5".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(
            message,
            "Saldo insuficiente en la ubicación de origen: disponible=2, solicitado=5"
        );
    }

    #[test]
    fn localize_business_rule_translates_location_inactive() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::BusinessRule {
            message: "Location is inactive".into(),
        });
        let localized = localize_business_rule(err, Locale::Es);
        let AppError::Domain(DomainError::BusinessRule { message }) = localized else {
            panic!("expected BusinessRule");
        };
        assert_eq!(message, "La ubicación está inactiva");
    }

    #[test]
    fn localize_validation_preserves_unknown_lot_movement_message() {
        // A Validation message the parser does not own must pass through
        // untouched. Guard against accidental over-eager prefix matching in
        // the new dispatcher arms.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Failed to resolve product unit kind: some internal issue".into(),
        });
        let result = localize_validation(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = result else {
            panic!("expected Validation untouched");
        };
        assert_eq!(
            message,
            "Failed to resolve product unit kind: some internal issue"
        );
    }

    // ─── Command-boundary error shapes (Task 1) ──────────────────────────────
    //
    // Coverage for the new `UserMessage` variants
    // (`ResourceNotFound`, `DuplicateField`, `InternalError`), their
    // canonical English round-trip through `parse_user_message_kind`,
    // and the three new boundary helpers (`localize_not_found`,
    // `localize_duplicate_field`, `localize_internal`).

    #[test]
    fn resource_not_found_en_roundtrips() {
        let en_msg = en(UserMessage::ResourceNotFound {
            resource: "store".into(),
            id: "abc-123".into(),
        });
        assert_eq!(en_msg, "store `abc-123` not found");
        let parsed = parse_user_message_kind(&en_msg);
        match parsed {
            Some(UserMessage::ResourceNotFound { resource, id }) => {
                assert_eq!(resource, "store");
                assert_eq!(id, "abc-123");
            }
            other => panic!("expected ResourceNotFound round-trip, got {other:?}"),
        }
        // Round-trip stability: en(en_round_trip) == en_msg.
        let re_en = en(UserMessage::ResourceNotFound {
            resource: "store".into(),
            id: "abc-123".into(),
        });
        assert_eq!(re_en, en_msg);
    }

    #[test]
    fn resource_not_found_es_keeps_resource_label() {
        // The non-goal explicitly keeps the snake_case resource identifier
        // (e.g. `expiry_lot`, `store_location`) in English; only the
        // surrounding phrase is translated.
        let es_msg = es(UserMessage::ResourceNotFound {
            resource: "expiry_lot".into(),
            id: "deadbeef".into(),
        });
        assert_eq!(es_msg, "expiry_lot `deadbeef` no encontrado");
    }

    #[test]
    fn parse_resource_not_found_rejects_malformed() {
        // Missing suffix → None.
        assert_eq!(parse_user_message_kind("store `abc`"), None);
        // Missing id backticks → None.
        assert_eq!(parse_user_message_kind("store abc not found"), None);
        // Inner backtick in id → None (the parser is strict).
        assert_eq!(parse_user_message_kind("store `a`b` not found"), None);
        // Empty resource → None.
        assert_eq!(parse_user_message_kind("`abc` not found"), None);
    }

    #[test]
    fn localize_not_found_translates_canonical_english() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::NotFound {
            resource: "store",
            id: "abc".into(),
        });
        let localized = localize_not_found(err, Locale::Es);
        let AppError::Domain(DomainError::LocalizedNotFound {
            resource,
            id,
            message,
        }) = localized
        else {
            panic!("expected LocalizedNotFound");
        };
        assert_eq!(resource, "store");
        assert_eq!(id, "abc");
        assert_eq!(message, "store `abc` no encontrado");
    }

    #[test]
    fn localize_not_found_passes_through_non_not_found_error() {
        // Pass-through branch: only `DomainError::NotFound` is rewritten.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Some validation".into(),
        });
        let result = localize_not_found(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = result else {
            panic!("expected Validation untouched");
        };
        assert_eq!(message, "Some validation");
    }

    #[test]
    fn localize_not_found_keeps_english_when_locale_en() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::NotFound {
            resource: "unit_definition",
            id: "uid-7".into(),
        });
        let localized = localize_not_found(err, Locale::En);
        let AppError::Domain(DomainError::LocalizedNotFound { message, .. }) = localized else {
            panic!("expected LocalizedNotFound");
        };
        assert_eq!(message, "unit_definition `uid-7` not found");
    }

    #[test]
    fn duplicate_field_en_roundtrips_and_preserves_field() {
        // The canonical English must continue to match the frontend
        // defensive regex `/^uniqueness violation: barcode/` in
        // `src/lib/products.ts`, so the round-trip is a regression guard
        // against accidental string drift.
        let en_msg = en(UserMessage::DuplicateField {
            field: "barcode".into(),
            value: "7501234567890".into(),
        });
        assert_eq!(
            en_msg,
            "uniqueness violation: barcode = `7501234567890` already exists"
        );
        assert!(en_msg.starts_with("uniqueness violation: barcode"));
        let parsed = parse_user_message_kind(&en_msg);
        match parsed {
            Some(UserMessage::DuplicateField { field, value }) => {
                assert_eq!(field, "barcode");
                assert_eq!(value, "7501234567890");
            }
            other => panic!("expected DuplicateField round-trip, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_field_es_does_not_break_english_substring() {
        // The Spanish translation must NOT start with
        // "uniqueness violation: " so the structured CommandError wire
        // shape (`kind === "duplicate_field"`, `detail.field === "barcode"`)
        // remains the primary detection path on the frontend.
        let es_msg = es(UserMessage::DuplicateField {
            field: "barcode".into(),
            value: "7501234567890".into(),
        });
        assert_eq!(
            es_msg,
            "violación de unicidad: barcode = `7501234567890` ya existe"
        );
        assert!(!es_msg.starts_with("uniqueness violation:"));
    }

    #[test]
    fn parse_duplicate_field_rejects_malformed() {
        // Missing value backticks → None.
        assert_eq!(
            parse_user_message_kind("uniqueness violation: barcode = 7501234567890 already exists"),
            None
        );
        // Missing "already exists" suffix → None.
        assert_eq!(
            parse_user_message_kind("uniqueness violation: barcode = `7501234567890`"),
            None
        );
        // Inner backtick in value → None.
        assert_eq!(
            parse_user_message_kind("uniqueness violation: name = `a`b` already exists"),
            None
        );
        // Empty field → None.
        assert_eq!(
            parse_user_message_kind("uniqueness violation:  = `abc` already exists"),
            None
        );
    }

    #[test]
    fn localize_duplicate_field_translates_and_preserves_structured_fields() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::DuplicateField {
            field: "barcode",
            value: "7501234567890".into(),
        });
        let localized = localize_duplicate_field(err, Locale::Es);
        let AppError::Domain(DomainError::LocalizedDuplicateField {
            field,
            value,
            message,
        }) = localized
        else {
            panic!("expected LocalizedDuplicateField");
        };
        // Structured fields preserved verbatim so the frontend
        // `detail.field === "barcode"` check keeps working.
        assert_eq!(field, "barcode");
        assert_eq!(value, "7501234567890");
        assert_eq!(
            message,
            "violación de unicidad: barcode = `7501234567890` ya existe"
        );
    }

    #[test]
    fn localize_duplicate_field_passes_through_non_duplicate_field() {
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::NotFound {
            resource: "store",
            id: "abc".into(),
        });
        let result = localize_duplicate_field(err, Locale::Es);
        let AppError::Domain(DomainError::NotFound { resource, id }) = result else {
            panic!("expected NotFound untouched");
        };
        assert_eq!(resource, "store");
        assert_eq!(id, "abc");
    }

    #[test]
    fn internal_error_en_roundtrips() {
        let en_msg = en(UserMessage::InternalError);
        assert_eq!(en_msg, "An internal error occurred. Please try again.");
        assert_eq!(
            parse_user_message_kind(&en_msg),
            Some(UserMessage::InternalError)
        );
    }

    #[test]
    fn internal_error_es_does_not_match_english_parser() {
        let es_msg = es(UserMessage::InternalError);
        assert_eq!(
            es_msg,
            "Ocurrió un error interno. Por favor, inténtalo de nuevo."
        );
        // The English-only parser must not match the Spanish form — a
        // Spanish UI message that round-tripped back through the
        // English parser would silently lose its localization.
        assert_eq!(parse_user_message_kind(&es_msg), None);
    }

    #[test]
    fn localize_internal_translates_infrastructure_error() {
        use crate::error::{AppError, DomainError, InfrastructureError};
        // Build an Infrastructure error without a live database — the
        // helper rewrites it into the LocalizedInternal shape regardless
        // of which sub-variant it actually carries.
        let err: AppError = AppError::Infrastructure(InfrastructureError::AppDataPath);
        let localized = localize_internal(err, Locale::Es);
        let AppError::Domain(DomainError::LocalizedInternal { message }) = localized else {
            panic!("expected LocalizedInternal");
        };
        assert_eq!(
            message,
            "Ocurrió un error interno. Por favor, inténtalo de nuevo."
        );
    }

    #[test]
    fn localize_internal_passes_through_non_infrastructure_error() {
        // Domain errors must not be rewritten into the Internal surface;
        // that would silently change the wire `kind` for Validation /
        // BusinessRule / NotFound / DuplicateField errors.
        use crate::error::{AppError, DomainError};
        let err = AppError::Domain(DomainError::Validation {
            message: "Some validation".into(),
        });
        let result = localize_internal(err, Locale::Es);
        let AppError::Domain(DomainError::Validation { message }) = result else {
            panic!("expected Validation untouched");
        };
        assert_eq!(message, "Some validation");
    }

    #[test]
    fn localized_not_found_collapses_to_command_error_not_found() {
        // The post-localization variant must round-trip through
        // `From<AppError> for CommandError>` into
        // `CommandError::NotFound { message }` so the wire `kind` is
        // preserved.
        use crate::error::{AppError, CommandError, DomainError};
        let err = AppError::Domain(DomainError::LocalizedNotFound {
            resource: "expiry_lot",
            id: "abc".into(),
            message: "expiry_lot `abc` no encontrado".into(),
        });
        let cmd: CommandError = err.into();
        match cmd {
            CommandError::NotFound { message } => {
                assert_eq!(message, "expiry_lot `abc` no encontrado");
            }
            other => panic!("expected CommandError::NotFound, got {other:?}"),
        }
    }

    #[test]
    fn localized_duplicate_field_collapses_to_command_error_duplicate_field() {
        // The post-localization variant must round-trip through
        // `From<AppError> for CommandError>` into
        // `CommandError::DuplicateField { field, value, message }`,
        // preserving all three fields.
        use crate::error::{AppError, CommandError, DomainError};
        let err = AppError::Domain(DomainError::LocalizedDuplicateField {
            field: "barcode",
            value: "7501234567890".into(),
            message: "violación de unicidad: barcode = `7501234567890` ya existe".into(),
        });
        let cmd: CommandError = err.into();
        match cmd {
            CommandError::DuplicateField {
                field,
                value,
                message,
            } => {
                assert_eq!(field, "barcode");
                assert_eq!(value, "7501234567890");
                assert_eq!(
                    message,
                    "violación de unicidad: barcode = `7501234567890` ya existe"
                );
            }
            other => panic!("expected CommandError::DuplicateField, got {other:?}"),
        }
    }

    #[test]
    fn localized_internal_collapses_to_command_error_internal() {
        use crate::error::{AppError, CommandError, DomainError};
        let err = AppError::Domain(DomainError::LocalizedInternal {
            message: "Ocurrió un error interno. Por favor, inténtalo de nuevo.".into(),
        });
        let cmd: CommandError = err.into();
        match cmd {
            CommandError::Internal { message } => {
                assert_eq!(
                    message,
                    "Ocurrió un error interno. Por favor, inténtalo de nuevo."
                );
            }
            other => panic!("expected CommandError::Internal, got {other:?}"),
        }
    }

    #[test]
    fn command_error_duplicate_field_carries_localized_message_even_without_helper() {
        // Regression guard: `From<AppError> for CommandError>` must keep
        // producing a localized `message` for the canonical English
        // `DuplicateField` path too (the helper is an optimization, not
        // a requirement for the new wire field).
        use crate::error::{AppError, CommandError, DomainError};
        let err = AppError::Domain(DomainError::DuplicateField {
            field: "barcode",
            value: "7501234567890".into(),
        });
        let cmd: CommandError = err.into();
        match cmd {
            CommandError::DuplicateField {
                field,
                value,
                message,
            } => {
                assert_eq!(field, "barcode");
                assert_eq!(value, "7501234567890");
                assert!(message.starts_with("uniqueness violation: barcode"));
            }
            other => panic!("expected CommandError::DuplicateField, got {other:?}"),
        }
    }
}
