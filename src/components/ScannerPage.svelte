<!--
  ScannerPage.svelte — top-level Scanner surface
  (PR 2 of `scanner-quick-operations`).

  Three modes (Sale, Registration, Stock-out) share a single primary
  scan input that submits on Enter and debounces repeated identical
  scans within 400 ms of the previous successful resolution. The
  resolved scan state, chosen lot, quantity, and in-progress form
  survive mode switches — switching modes MUST NOT issue a fresh
  lookup for the previously scanned value (per spec scenario
  `switching modes preserves the in-progress scan`).

  Flow per mode (mirrored from the spec):
  - **Sale** — resolves to a LotMatch (no lot picker; FEFO bypassed)
    or ProductMatch (lot picker honours the active FEFO policy).
    Quantity defaults to 1, editable. Source location is auto-
    selected when the lot has a single balance, otherwise the user
    must choose. Confirm calls `create_lot_movement` with
    `kind = "exit:sale"`. No mutation before confirm.
  - **Registration** — LotMatch/ProductMatch opens the existing-lot
    creation flow (LotForm) with the resolved product, the active
    store, and the scanned value as a candidate `batch_code`.
    Unknown opens a quick product creation flow that preserves the
    scanned value verbatim and lets the user route it to either
    SKU or barcode.
  - **Stock-out** — same resolution rules as Sale. Renders a reason
    picker that lists the seven non-sale exit reasons; `exit:sale`
    is intentionally absent. Notes are required for
    `exit:inventory_adjustment` and `exit:other`.

  FEFO policy is read from `SettingsResponse` on mount. The Scanner
  tab MUST NOT issue a separate IPC call to read the policy — it
  always reflects what the backend last reported.

  Scanner input is disabled when `hasStore()` returns false; the
  page renders a translated "create the first store first" notice
  in that case (per spec scenario `Scanner tab is unavailable until
  first store exists`).

  When stores exist but the persisted `last_selected_store_id` is
  empty or stale, the page renders an inline store picker that
  calls `updateSettings` and refreshes settings without leaving the
  Scanner tab. The backend `resolve_scanner_code` command requires
  `last_selected_store_id` to point at an active store, so this
  branch is the only way to keep scanning in that state.
-->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { LL } from "../i18n/i18n-svelte.js";
  import { locale } from "../i18n/locale.svelte.js";
  import { humanizeError } from "../lib/errors.js";
  import {
    resolveScannerCode,
    type ScannerResolveResult,
    type ScannerProductMatch,
  } from "../lib/scanner.js";
  import {
    getSettings,
    hasStore as hasStoreCommand,
    updateSettings,
    listStores,
    listStoreLocations,
    type FefoPolicy,
    type SettingsResponse,
    type StoreResponse,
  } from "../lib/stores.js";
  import {
    loadAllActiveStoreLocations,
    type EnrichedLocation,
  } from "../lib/locations.js";
  import {
    buildMovementKindLabelRecord,
    getMovementKindLabel,
    notesRequiredByMovementKind,
    isFractionalForIntegerUnit,
    qtyAttrs,
  } from "../lib/movementRules.js";
  import {
    listStockOutReasons,
    listAllStockOutReasons,
    type StockOutReason,
  } from "../lib/stock_out_reasons.js";
  import {
    createLotMovement,
    getLotLocationBalances,
    listLotMovements,
    formatMovementQuantity,
    type LotLocationBalance,
    type MovementKind,
  } from "../lib/lot_movements.js";
  import { getProduct, listCategories, type CategoryResponse, type ProductResponse } from "../lib/products.js";
  import { getExpiryLot, type ExpiryLotResponse } from "../lib/expiry_lots.js";
  import { scannerNavigation, clearScannerNavigation, SCANNER_EXIT_SIGNAL } from "../lib/navigation.js";
  import type { UnitKind } from "../lib/products.js";
  import { resolveLocationDisplay, type LocationRef } from "../lib/lotDisplay.js";
  import Button from "./ui/Button.svelte";
  import Listbox from "./ui/Listbox.svelte";
  import Input from "./ui/Input.svelte";
  import Alert from "./ui/Alert.svelte";
  import LoadingState from "./ui/LoadingState.svelte";
  import EmptyState from "./ui/EmptyState.svelte";
  import LotForm from "./LotForm.svelte";
  import ProductForm from "./ProductForm.svelte";
  import MoveStockModal from "./MoveStockModal.svelte";
  import AdjustCountModal from "./AdjustCountModal.svelte";

  // ── Mode union ────────────────────────────────────────────────────────────
  type Mode = "sale" | "registration" | "stock_out" | "lot_context" | "move_stock" | "adjust_count";



  // ── State ─────────────────────────────────────────────────────────────────

  let mode: Mode = $state("sale");

  // Scanner input + lookup bookkeeping
  let scanInput = $state("");
  let scanBusy = $state(false);
  let scanError = $state("");
  let debounceNotice = $state("");

  // Preserves the trimmed submitted scan string independently of scanInput,
  // which is cleared after each resolution. Used in Registration mode
  // (lot_match / product_match) to render the exact original scan.
  let submittedScan = $state("");

  // 400 ms debounce guard. Per spec scenario `rapid double-scan is debounced`,
  // a repeat of the same trimmed value within 400 ms of the previous
  // successful resolution is ignored.
  let lastResolvedAt = 0;
  let lastResolvedValue = "";

  // Persisted active settings + page-level "no store" gate.
  let settings = $state<SettingsResponse | null>(null);
  let loadingSettings = $state(true);
  let settingsError = $state("");
  let hasStoreValue: boolean | null = $state(null);

  // Stores available to pick as the active store. Loaded only when
  // `hasStoreValue === true` AND the persisted `last_selected_store_id`
  // is empty / stale, so the Scanner lets the user pick without
  // leaving the tab (regression: prior behaviour surfaced a backend
  // "No active store selected" error on the first scan).
  let availableStores = $state<StoreResponse[]>([]);
  let loadingStores = $state(false);
  let storeSelectId = $state("");
  let savingStoreSelection = $state(false);
  let storeSelectError = $state("");

  // Per-store location name lookup for Sale/Stock-out balance labels
  // (per `odd/tasks/lot-location-name.md`). `LotLocationBalance` does
  // not yet project `location_name` on the Rust side, so we hydrate
  // `id → name` from `listStoreLocations` whenever the active store
  // changes and feed it to `resolveLocationDisplay`. Sentinel balances
  // and missing ids still render the localized "No location" label
  // through the helper; `value: location_id` is preserved.
  let locationNameById = $state<Record<string, string>>({});

  // Resolved scan state. Persisted across mode switches so the user can
  // move from Sale to Registration without losing their work.
  let resolved = $state<ScannerResolveResult | null>(null);

  // Per-lot state for Sale and Stock-out modes.
  let selectedLotId = $state("");
  let quantityStr = $state("1");
  let quantity = $derived(
    Number.parseFloat(quantityStr) || 0,
  );
  let locationId = $state("");
  let lotBalances = $state<LotLocationBalance[]>([]);
  let loadingBalances = $state(false);

  // Stock-out specific state.
  let exitReasonId = $state("");
  let notes = $state("");
  let stockOutReasons = $state<StockOutReason[]>([]);
  let loadingStockOutReasons = $state(false);
  let stockOutReasonsError = $state("");

  // Common mutation bookkeeping.
  let submitting = $state(false);
  let mutationError = $state("");
  let successNotice = $state("");

  // Registration-specific state.
  // For Unknown scans: mount the canonical ProductForm (PR
  // `scanner-form-reuse`). The form owns SKU/description/notes/barcode
  // editing; the Scanner only tracks whether the form is open and what
  // scanned value seeded its UPC field via `prefillUpc`.
  let quickCreateOpen = $state(false);
  let quickCreateScannedValue = $state("");
  // Category list fed into ProductForm's CategoryPicker. Fetched once
  // per Unknown scan; mutated by inline category creates so the
  // picker's chip set stays in sync within the same mount.
  let quickCreateCategories = $state<CategoryResponse[]>([]);

  // LotMatch/ProductMatch registration flow: open the existing LotForm.
  let registrationLotFormOpen = $state(false);

  // All active store locations (all stores). Hydrates `allLocations` shared
  // by the lot-context tabs and `MoveStockModal` cross-store destinations
  // so no separate fetch is required. Loaded once on mount.
  let allStoreLocations = $state<EnrichedLocation[]>([]);

  // Pinned lot-context from a resolved sale/stock-out lot. Cleared on
  // active-store change, on resolving an unknown item, or when the user
  // explicitly closes the panel. Survives successful mutations so the user
  // can read back the updated balances after the action.
  type PinnedContext = {
    lot: ExpiryLotResponse;
    product: ProductResponse;
    unitType: UnitKind | null;
  };
  let pinnedContext = $state<PinnedContext | null>(null);

  // Always-visible active-store context. Mirrors the persisted
  // `last_selected_store_id` so the user can see which store Scanner
  // operations apply to and switch it without leaving the tab. PR
  // `scanner-default-store-lock`.
  let activeStoreChangeBusy = $state(false);
  let activeStoreChangeError = $state("");

  // ── Derived ───────────────────────────────────────────────────────────────

  // Effective FEFO policy from settings (falls back to `suggest_fefo` on
  // fresh installs — the backend returns the same default).
  let fefoPolicy: FefoPolicy = $derived(
    (settings?.scanner_fefo_policy ?? "suggest_fefo") as FefoPolicy,
  );

  // The lot the Sale/Stock-out modes are operating on. `LotMatch` always
  // uses the scanned lot (FEFO bypass). `ProductMatch` honours the policy.
  type ResolvedLot = { lot: ExpiryLotResponse; source: "scanned" | "fefo" | "manual" };

  let resolvedLot: ResolvedLot | null = $derived.by((): ResolvedLot | null => {
    if (!resolved) return null;
    if (resolved.match_type === "lot_match") {
      return { lot: resolved.lot, source: "scanned" };
    }
    if (resolved.match_type === "product_match") {
      const lots = resolved.lots;
      if (lots.length === 0) return null;
      if (selectedLotId) {
        const found = lots.find((l) => l.id === selectedLotId);
        if (found) return { lot: found, source: "manual" };
      }
      if (fefoPolicy === "manual_lot_choice") return null;
      // suggest_fefo / require_fefo: preselect the FEFO lot.
      return { lot: lots[0], source: "fefo" };
    }
    return null;
  });

  // Active product from the resolve result. Drives the Registration flow.
  let activeProduct: ProductResponse | null = $derived.by((): ProductResponse | null => {
    if (!resolved) return null;
    if (resolved.match_type === "lot_match") return resolved.product;
    if (resolved.match_type === "product_match") return resolved.product;
    return null;
  });

  // Unit kind from the active product — drives quantity input constraints
  // for Sale and Stock-out modes. Mirrors the same prop used by LotForm
  // and the movement modals so Scanner stays consistent with them.
  let activeProductUnitKind = $derived(
    (activeProduct?.unit_type ?? null) as UnitKind | null,
  );
  let isIntegerUnit = $derived(activeProductUnitKind === "integer");
  let _qtyAttrs = $derived(qtyAttrs(isIntegerUnit));

  // Active catalog reasons for Stock-out. Loaded lazily when the mode is
  // first activated so the Scanner only pays the round-trip once per visit.
  let stockOutReasonOptions = $derived(
    stockOutReasons.map((r) => ({
      value: r.id,
      label: r.display_name,
    })),
  );

  // Set of archived reason IDs, populated from `listAllStockOutReasons`.
  // Used to annotate historical movement rows with an "archived" badge when
  // `movement.exit_reason_id` refers to a reason that has since been archived.
  // Loads non-blocking; a failure leaves the set empty (safe default — no badge).
  let archivedReasonIds = $state<Set<string>>(new Set());

  async function loadArchivedReasonIds(): Promise<void> {
    try {
      const all = await listAllStockOutReasons();
      archivedReasonIds = new Set(
        all.filter((r) => r.archived_at !== null).map((r) => r.id),
      );
    } catch {
      // Failure-safe: leave the set empty so no rows are incorrectly marked.
      archivedReasonIds = new Set();
    }
  }

  // Looks up the movement_kind for the currently selected catalog reason.
  // Used to gate the notes requirement before submission.
  let selectedReasonMovementKind = $derived.by((): string => {
    if (!exitReasonId) return "";
    const reason = stockOutReasons.find((r) => r.id === exitReasonId);
    return reason?.movement_kind ?? "";
  });

  // Lot picker options for ProductMatch (read-only when `require_fefo`).
  let lotPickerOptions = $derived.by((): Array<{ value: string; label: string }> => {
    if (!resolved || resolved.match_type !== "product_match") return [];
    return resolved.lots.map((lot) => {
      const exp = lot.expiry_date;
      const qty = lot.quantity;
      const unit = lot.unit ? ` ${lot.unit}` : "";
      return {
        value: lot.id,
        label: `${exp} · ${qty}${unit}${lot.batch_code ? ` · ${lot.batch_code}` : ""}`,
      };
    });
  });

  // When a resolved lot is in effect, the picker is editable only when the
  // policy is `suggest_fefo` or `manual_lot_choice`.
  let lotPickerDisabled = $derived.by((): boolean => {
    if (!resolved) return false;
    if (resolved.match_type === "lot_match") return true;
    if (resolved.match_type === "product_match") {
      if (fefoPolicy === "require_fefo") return true;
      return false;
    }
    return false;
  });

  // Single-location balance auto-preselection.
  let availableBalances = $derived(
    lotBalances.filter((b) => b.balance > 0),
  );
  let preselectedLocationId = $derived.by((): string => {
    if (availableBalances.length === 1) return availableBalances[0].location_id;
    return "";
  });

  // The lot balance for the currently selected source location.
  let selectedBalance = $derived.by((): number => {
    if (!locationId) return 0;
    return lotBalances.find((b) => b.location_id === locationId)?.balance ?? 0;
  });

  // Lookup array derived from `locationNameById`. Materialised lazily so
  // `resolveLocationDisplay` can match real balances against the in-memory
  // names; rebuilt only when the active store's location list changes.
  let locationLookup = $derived.by((): LocationRef[] => {
    const refs: LocationRef[] = [];
    for (const id of Object.keys(locationNameById)) {
      const name = locationNameById[id];
      if (typeof name === "string") refs.push({ id, name });
    }
    return refs;
  });

  // Location picker options for Sale and Stock-out. Sentinel balances
  // (loc-sentinel-*) render the localized "No location" label but stay
  // selectable so stock at the sentinel can still be sold / stocked out.
  // Real balances now resolve to the store location name (loaded via
  // `listStoreLocations` reactive effect) instead of leaking the raw
  // UUID; `value: location_id` is preserved for the createLotMovement
  // payload.
  let locationOptions = $derived([
    { value: "", label: $LL.scanner.stockOut.reasonPlaceholder() },
    ...availableBalances.map((b) => ({
      value: b.location_id,
      label: `${resolveLocationDisplay(b.location_id, locationLookup, $LL.common.noLocation())} (${b.balance})`,
    })),
  ]);

  // Confirms gated by mode-specific validation.
  let canConfirmSale = $derived.by((): boolean => {
    if (!resolvedLot) return false;
    if (quantity <= 0) return false;
    if (isFractionalForIntegerUnit(quantity, isIntegerUnit)) return false;
    if (!locationId) return false;
    if (quantity > selectedBalance) return false;
    return true;
  });

  let canConfirmStockOut = $derived.by((): boolean => {
    if (!resolvedLot) return false;
    if (!exitReasonId) return false;
    if (quantity <= 0) return false;
    if (isFractionalForIntegerUnit(quantity, isIntegerUnit)) return false;
    if (!locationId) return false;
    if (quantity > selectedBalance) return false;
    if (requiresNotes && !notes.trim()) return false;
    return true;
  });

  let requiresNotes = $derived(
    notesRequiredByMovementKind(selectedReasonMovementKind),
  );

  // Scanner-tab availability: the page is interactive only when settings
  // loaded, an active store exists, and the persisted
  // `last_selected_store_id` still points at one of the available
  // stores. A missing / stale id surfaces the store picker instead of
  // letting scans hit the backend "No active store selected" guard.
  let activeStoreSelected = $derived.by((): boolean => {
    const id = settings?.last_selected_store_id;
    if (!id) return false;
    return availableStores.some((s) => s.id === id);
  });

  let pageReady = $derived(
    !loadingSettings &&
      !settingsError &&
      hasStoreValue === true &&
      activeStoreSelected,
  );

  // Active stores, formatted for the picker. Inactive stores are
  // filtered out because the backend `has_store` guard already only
  // counts active ones, and persisting an inactive id would re-trigger
  // the same "No active store" error on the next scan.
  let pickerStoreOptions = $derived.by((): Array<{ value: string; label: string }> => {
    return availableStores
      .filter((s) => s.is_active)
      .map((s) => ({
        value: s.id,
        label: s.code ? `${s.name} · ${s.code}` : s.name,
      }));
  });

  // Resolved active store (SettingsResponse.last_selected_store_id).
  // Used by the always-visible context panel and by the LotForm lock.
  // Falls back to `null` while settings are loading so consumers can
  // guard against a stale derived.
  let activeStore: StoreResponse | null = $derived.by((): StoreResponse | null => {
    const id = settings?.last_selected_store_id;
    if (!id) return null;
    return availableStores.find((s) => s.id === id) ?? null;
  });

  // Mirror of the active store id for the always-visible Select so the
  // dropdown stays in sync with `settings.last_selected_store_id` on
  // mount, refresh, and post-switch.
  let activeStoreSelectId = $derived(settings?.last_selected_store_id ?? "");

  // ── Lot context ───────────────────────────────────────────────────────────

  // ── Dashboard → Scanner navigation (ODD task 7) ─────────────────────────
  // Consumes in-memory `scannerNavigation` requests written by Dashboard.
  // Resolves the lot + product, populates `pinnedContext` (the canonical
  // lot-context state), then clears the request so it is not re-served
  // on future visits to the Scanner tab. Preserves existing active-store
  // clearing behaviour (the active-store-change effect handles that separately).
  $effect(() => {
    const unsub = scannerNavigation.subscribe(async (req) => {
      if (req === null) return;
      // Must wait for the Scanner to be ready before populating state.
      // pageReady is a derived; reading it inside the subscriber creates
      // a reactive dependency so the effect re-enters correctly after
      // settings finish loading.
      if (!pageReady) return;

      // Sentinel: user left the Scanner tab (ODD task 11). Clear pinned
      // context and the navigation request, then exit.
      if (req === SCANNER_EXIT_SIGNAL) {
        clearPinnedContext();
        clearScannerNavigation();
        return;
      }

      if (req.lotId) {
        // Lot context: fetch lot + product and pin for lot-context panels.
        try {
          const [lot, productDetail] = await Promise.all([
            getExpiryLot(req.lotId),
            getProduct(req.productId),
          ]);
          // Use applyResolveResult as the single source of truth for Scanner
          // state when a concrete lot becomes active — it populates resolved,
          // selectedLotId, locationId, and pinnedContext identically to a manual
          // lot_match scan, so Venta/Salida/Registro can operate on the
          // pinned lot without an extra scan step.
          applyResolveResult({
            match_type: "lot_match",
            lot,
            product: productDetail.product,
          });
          // Land on the lot-context tab so the user sees the panel they
          // came for without an extra click. We do this after applyResolveResult
          // so that if the user later switches to Venta/Salida/Registro, those
          // panels already have valid state.
          mode = "lot_context";
        } catch {
          // Resolution failures are surfaced silently; the pinned context
          // remains null and the user stays on Scanner to retry.
        }
      } else {
        // Product-only or unknown scan: open Scanner's canonical
        // product-creation flow (quick-create) directly.
        // The scanned value seeds the UPC field so the user does not
        // need to re-type it.
        untrack(() => {
          quickCreateOpen = true;
          quickCreateScannedValue = req.scannedValue ?? "";
        });
      }
      clearScannerNavigation();
    });
    return unsub;
  });

  /**
   * Loads locations from every active store so MoveStockModal can offer
   * cross-store transfer destinations without a separate round-trip.
   * Delegates to the shared `loadAllActiveStoreLocations` loader from
   * `locations.ts`. Called once on mount; the list refreshes only if
   * the user navigates away and back (onMount re-runs).
   */
  async function loadAllStoreLocations(): Promise<void> {
    try {
      const result = await loadAllActiveStoreLocations();
      allStoreLocations = result.allLocations;
    } catch {
      allStoreLocations = [];
    }
  }

  /**
   * Clears the pinned lot context. Called from the lot-context panels
   * and from the active-store-change effect.
   */
  function clearPinnedContext(): void {
    pinnedContext = null;
    lotContextMovements = [];
    lotContextBalances = [];
    lotContextLoadError = "";
  }

  // ── Lot-context state (inlined from LotContextPanel) ──────────────────────

  let lotContextMovements = $state<import("../lib/lot_movements.js").LotMovementResponse[]>([]);
  let lotContextBalances = $state<LotLocationBalance[]>([]);
  let lotContextLoading = $state(false);
  let lotContextLoadError = $state("");

  // Load movements + balances whenever pinnedContext changes.
  $effect(() => {
    const lot = pinnedContext?.lot;
    if (!lot) return;
    untrack(async () => {
      lotContextLoading = true;
      lotContextLoadError = "";
      try {
        [lotContextMovements, lotContextBalances] = await Promise.all([
          listLotMovements(lot.id),
          getLotLocationBalances(lot.id),
        ]);
      } catch (e) {
        lotContextLoadError = $LL.scanner.errors.loadBalancesFailed({
          msg: humanizeError(e),
        });
      } finally {
        lotContextLoading = false;
      }
    });
  });

  // Helpers for lot-context panel rendering.
  function formatLotContextDate(dateStr: string): string {
    return $LL.lotMovements.resolution.eventDateTime({ value: dateStr });
  }

  let _lotContextKindLabels = $derived(buildMovementKindLabelRecord($LL));

  /**
   * Renders the movement-kind label for a ledger row.
   *
   * For inventory_adjustment with a direction, returns the direction-specific
   * localized label. For all other kinds, returns the canonical movement_kind
   * label from the i18n record.
   *
   * The immutable reason snapshot (when present) is rendered separately in the
   * template — this function always returns the movement_kind label so the
   * accounting kind remains visible alongside the reason snapshot.
   */
  function lotContextMovementLabel(
    kind: string,
    reason: string | null,
    direction?: string | null,
  ): string {
    if (kind === "inventory_adjustment" && direction) {
      return direction === "increase"
        ? $LL.lotMovements.movementKinds.inventoryAdjustmentIncrease()
        : $LL.lotMovements.movementKinds.inventoryAdjustmentDecrease();
    }

    // Always show the movement_kind label. The reason snapshot (if present)
    // is rendered as a separate element alongside it.
    return getMovementKindLabel(kind, direction, _lotContextKindLabels);
  }

  function lotContextLocationName(id: string | null): string {
    if (!id) return "—";
    return resolveLocationDisplay(id, locationLookup, $LL.common.noLocation());
  }

  let lotContextTotalBalance = $derived(
    lotContextBalances.reduce((sum, b) => sum + b.balance, 0),
  );

  // Reset to "sale" if the user switches to a lot mode while pinnedContext
  // is null (e.g. after a store change that cleared the context).
  $effect(() => {
    const ctx = pinnedContext;
    const m = mode;
    if (
      ctx === null &&
      (m === "lot_context" || m === "move_stock" || m === "adjust_count")
    ) {
      mode = "sale";
    }
  });

  // Modal visibility for lot-context panels
  let showMoveStock = $state(false);
  let showAdjustCount = $state(false);

  function handleLotMovementCreated(): void {
    showMoveStock = false;
    showAdjustCount = false;
    // Reload balances + movements for immediate readback.
    const lotId = pinnedContext?.lot?.id;
    if (!lotId) return;
    untrack(async () => {
      lotContextLoading = true;
      try {
        [lotContextMovements, lotContextBalances] = await Promise.all([
          listLotMovements(lotId),
          getLotLocationBalances(lotId),
        ]);
      } finally {
        lotContextLoading = false;
      }
    });
  }

  // Clear pinned context when the active store changes — a different store
  // means the lot context is no longer meaningful.
  $effect(() => {
    const storeId = settings?.last_selected_store_id;
    if (!storeId) return;
    // untrack so this effect does not re-run on every state change inside
    // the reactive block; only when the store id actually changes.
    untrack(() => {
      if (pinnedContext !== null) {
        clearPinnedContext();
      }
    });
  });

  // ── Init ──────────────────────────────────────────────────────────────────

  onMount(async () => {
    await Promise.all([
      loadSettings(),
      loadHasStore(),
      loadAvailableStores(),
      loadAllStoreLocations(),
      loadArchivedReasonIds(),
    ]);
  });

  async function loadSettings(): Promise<void> {
    loadingSettings = true;
    settingsError = "";
    try {
      settings = await getSettings();
    } catch (e) {
      settingsError = $LL.scanner.errors.loadSettingsFailed({
        msg: humanizeError(e),
      });
      settings = null;
    } finally {
      loadingSettings = false;
    }
  }

  async function loadHasStore(): Promise<void> {
    try {
      hasStoreValue = await hasStoreCommand();
    } catch {
      hasStoreValue = false;
    }
  }

  async function loadAvailableStores(): Promise<void> {
    loadingStores = true;
    try {
      availableStores = await listStores();
      const current = settings?.last_selected_store_id ?? "";
      if (current && availableStores.some((s) => s.id === current)) {
        storeSelectId = current;
      } else {
        storeSelectId = "";
      }
    } catch {
      availableStores = [];
      storeSelectId = "";
    } finally {
      loadingStores = false;
    }
  }

  // Persist the user's pick as `last_selected_store_id`. The Scanner
  // becomes interactive (pageReady flips true) once `settings` is
  // refreshed with the new value.
  async function applyActiveStore(): Promise<void> {
    const next = storeSelectId;
    if (!next) return;
    savingStoreSelection = true;
    storeSelectError = "";
    scanError = "";
    try {
      const updated = await updateSettings({ last_selected_store_id: next });
      settings = updated;
      successNotice = $LL.scanner.selectActiveStore.success({
        name:
          availableStores.find((s) => s.id === next)?.name ?? next,
      });
    } catch (e) {
      storeSelectError = $LL.scanner.selectActiveStore.errors.failed({
        msg: humanizeError(e),
      });
    } finally {
      savingStoreSelection = false;
    }
  }

  // Persist a new `last_selected_store_id` from the always-visible
  // active-store context (different from `applyActiveStore` because
  // the context lives inside the interactive Scanner surface: any
  // in-progress scan / lot must be cleared so the user does not see a
  // resolved value from the previous store context). PR
  // `scanner-default-store-lock`.
  async function changeActiveStore(next: string): Promise<void> {
    const previousId = settings?.last_selected_store_id ?? "";
    if (!next || next === previousId) return;
    activeStoreChangeBusy = true;
    activeStoreChangeError = "";
    scanError = "";
    try {
      const updated = await updateSettings({ last_selected_store_id: next });
      settings = updated;
      // The previously resolved scan no longer matches the active
      // store's context — drop it so the next scan starts fresh.
      resetMutationForm();
      successNotice = $LL.scanner.activeStoreContext.changeNotice({
        name:
          availableStores.find((s) => s.id === next)?.name ?? next,
      });
    } catch (e) {
      activeStoreChangeError = $LL.scanner.activeStoreContext.errors.failed({
        msg: humanizeError(e),
      });
    } finally {
      activeStoreChangeBusy = false;
    }
  }

  // Load active catalog reasons for Stock-out on first entry to the mode.
  // The effect re-arms only when the store id or the mode itself changes
  // (the reactive dep on `mode` is read inside untrack so the debounce
  // guard does not retrigger on every keystroke).
  // Derived gate: reason picker and confirm are disabled when reasons are
  // unavailable (loading or failed-to-load).
  let stockOutPickerDisabled = $derived(
    loadingStockOutReasons || !!stockOutReasonsError || stockOutReasons.length === 0,
  );

  async function loadStockOutReasons(): Promise<void> {
    loadingStockOutReasons = true;
    stockOutReasonsError = "";
    try {
      stockOutReasons = await listStockOutReasons();
    } catch (e) {
      stockOutReasons = [];
      stockOutReasonsError = $LL.lotMovements.errors.loadStockOutReasonsFailed({
        msg: humanizeError(e),
      });
    } finally {
      loadingStockOutReasons = false;
    }
  }

  $effect(() => {
    const m = mode;
    if (m !== "stock_out") return;
    untrack(() => {
      void loadStockOutReasons();
    });
  });

  async function loadLotBalances(lotId: string): Promise<void> {
    loadingBalances = true;
    try {
      lotBalances = await getLotLocationBalances(lotId);
    } catch (e) {
      mutationError = $LL.scanner.errors.loadBalancesFailed({
        msg: humanizeError(e),
      });
      lotBalances = [];
    } finally {
      loadingBalances = false;
    }
  }

  // When the resolved lot changes, refresh balances + auto-pick a location.
  $effect(() => {
    const lot = resolvedLot?.lot;
    if (lot) {
      untrack(() => {
        locationId = "";
        void loadLotBalances(lot.id);
      });
    } else {
      lotBalances = [];
      locationId = "";
    }
  });

  // Refresh the per-store location lookup whenever the active store
  // changes (including the post-switch from `changeActiveStore`).
  // Failures fall back to an empty map; sentinel balances and the
  // missing-id path still render correctly through `resolveLocationDisplay`,
  // and the option `value` is never altered — only the display label.
  $effect(() => {
    const storeId = settings?.last_selected_store_id;
    if (!storeId) {
      locationNameById = {};
      return;
    }
    untrack(async () => {
      try {
        const list = await listStoreLocations(storeId);
        const next: Record<string, string> = {};
        for (const l of list) next[l.id] = l.name;
        locationNameById = next;
      } catch {
        locationNameById = {};
      }
    });
  });

  // Auto-preselect single-balance locations.
  $effect(() => {
    if (preselectedLocationId && !locationId) {
      locationId = preselectedLocationId;
    }
  });

  // ── Debounce / scan ───────────────────────────────────────────────────────

  async function handleScanSubmit(): Promise<void> {
    const trimmed = scanInput.trim();
    if (!trimmed) return;
    if (!hasStoreValue) return;

    const now = Date.now();
    if (
      trimmed === lastResolvedValue &&
      now - lastResolvedAt < 400
    ) {
      debounceNotice = $LL.scanner.debouncedNotice();
      scanInput = "";
      return;
    }

    scanBusy = true;
    scanError = "";
    debounceNotice = "";
    successNotice = "";
    mutationError = "";

    try {
      const result = await resolveScannerCode(
        { scanned_value: trimmed },
        locale.current,
      );
      lastResolvedAt = Date.now();
      lastResolvedValue = trimmed;
      submittedScan = trimmed;
      applyResolveResult(result);
    } catch (e) {
      scanError = $LL.scanner.errors.lookupFailed({
        msg: humanizeError(e),
      });
      submittedScan = "";
    } finally {
      scanBusy = false;
      scanInput = "";
    }
  }

  function applyResolveResult(result: ScannerResolveResult): void {
    resolved = result;
    successNotice = "";
    mutationError = "";

    if (result.match_type === "product_match") {
      // Apply the FEFO policy at the resolution boundary so mode-specific
      // derived gates see the right state. For `suggest_fefo` /
      // `require_fefo` the FEFO lot is at index 0; for `manual_lot_choice`
      // we leave `selectedLotId` empty until the user picks one — EXCEPT
      // when there is exactly one lot, where auto-selecting the only
      // available choice is the least surprising safe behaviour and avoids
      // permanently disabled confirm (no real choice exists to make).
      if (fefoPolicy === "manual_lot_choice" && result.lots.length === 1) {
        selectedLotId = result.lots[0].id;
      } else if (fefoPolicy === "manual_lot_choice") {
        selectedLotId = "";
      } else {
        selectedLotId = result.lots[0]?.id ?? "";
      }
      locationId = "";
    } else if (result.match_type === "lot_match") {
      // FEFO is bypassed for direct lot scans.
      selectedLotId = result.lot.id;
      locationId = "";
      // Pin the lot for the lot-context tabs (Contexto de lote, Mover
      // stock, Ajustar cantidad) using the same shape the Dashboard
      // navigation handoff produces. The resolve result already carries
      // lot and product so no extra fetch is needed; this keeps both
      // entry points (Dashboard handoff and manual lot scan) on the
      // canonical pinnedContext contract.
      pinnedContext = {
        lot: result.lot,
        product: result.product,
        unitType: (result.product.unit_type ?? null) as UnitKind | null,
      };
    } else {
      // Unknown — clear the lot/location for the previous resolve and
      // open the canonical ProductForm for quick-create. The form is
      // keyed by the scanned value so each new Unknown scan remounts a
      // fresh form that picks up the new UPC prefill. Category list
      // is fetched lazily (one round-trip per Unknown resolution).
      selectedLotId = "";
      locationId = "";
      quickCreateOpen = true;
      quickCreateScannedValue = result.scanned_value;
      void loadQuickCreateCategories();
    }
  }

  function handleScanKeydown(e: KeyboardEvent): void {
    if (e.key === "Enter") {
      e.preventDefault();
      void handleScanSubmit();
    }
  }

  // ── Mode switching ───────────────────────────────────────────────────────

  function setMode(next: Mode): void {
    mode = next;
    // Per spec, switching modes MUST NOT discard the resolved scan,
    // chosen lot, or in-progress confirmation form. We intentionally
    // do NOT reset `resolved`, `selectedLotId`, `quantityStr`,
    // `exitReason`, `notes`, or `locationId` here. Per-mode validation
    // and confirm-gating derive from the mode on the fly.
  }

  // ── Sale confirm ─────────────────────────────────────────────────────────

  async function confirmSale(): Promise<void> {
    if (!resolvedLot) return;
    if (!canConfirmSale) {
      mutationError = invalidSaleMessage();
      return;
    }
    if (isFractionalForIntegerUnit(quantity, isIntegerUnit)) {
      mutationError = $LL.lotMovements.modal.integerQuantityError({ quantity });
      return;
    }
    submitting = true;
    mutationError = "";
    try {
      await createLotMovement(
        {
          lot_id: resolvedLot.lot.id,
          kind: "exit:sale" as MovementKind,
          direction: null,
          quantity,
          source_location_id: locationId || null,
          destination_location_id: null,
          notes: null,
        },
        locale.current,
      );
      successNotice = $LL.scanner.sale.success({
        qty: quantity,
        sku: activeProduct?.sku ?? resolvedLot.lot.batch_code ?? "",
      });
      resetMutationFormWithoutContext();
    } catch (e) {
      mutationError = $LL.scanner.errors.saveFailed({
        msg: humanizeError(e),
      });
    } finally {
      submitting = false;
    }
  }

  function invalidSaleMessage(): string {
    if (!resolvedLot) return $LL.scanner.sale.invalid.lot();
    if (quantity <= 0) return $LL.scanner.sale.invalid.quantity();
    if (isFractionalForIntegerUnit(quantity, isIntegerUnit)) {
      return $LL.lotMovements.modal.integerQuantityError({ quantity });
    }
    if (!locationId) return $LL.scanner.sale.invalid.location();
    if (quantity > selectedBalance) {
      return $LL.scanner.sale.invalid.quantityExceeds({
        available: selectedBalance,
      });
    }
    return $LL.scanner.sale.invalid.lot();
  }

  // ── Stock-out confirm ─────────────────────────────────────────────────────

  async function confirmStockOut(): Promise<void> {
    if (!resolvedLot) return;
    if (!canConfirmStockOut) {
      mutationError = invalidStockOutMessage();
      return;
    }
    if (isFractionalForIntegerUnit(quantity, isIntegerUnit)) {
      mutationError = $LL.lotMovements.modal.integerQuantityError({ quantity });
      return;
    }
    submitting = true;
    mutationError = "";
    try {
      await createLotMovement(
        {
          lot_id: resolvedLot.lot.id,
          kind: "" as MovementKind,
          direction: null,
          quantity,
          source_location_id: locationId || null,
          destination_location_id: null,
          notes: notes.trim() || null,
          exit_reason_id: exitReasonId || null,
        },
        locale.current,
      );
      const reason = stockOutReasons.find((r) => r.id === exitReasonId);
      successNotice = $LL.scanner.stockOut.success({
        qty: quantity,
        sku: activeProduct?.sku ?? resolvedLot.lot.batch_code ?? "",
        reason: reason?.display_name ?? selectedReasonMovementKind,
      });
      resetMutationFormWithoutContext();
    } catch (e) {
      mutationError = $LL.scanner.errors.saveFailed({
        msg: humanizeError(e),
      });
    } finally {
      submitting = false;
    }
  }

  function invalidStockOutMessage(): string {
    if (!resolvedLot) return $LL.scanner.stockOut.invalid.lot();
    if (!exitReasonId) return $LL.scanner.stockOut.invalid.reason();
    if (quantity <= 0) return $LL.scanner.stockOut.invalid.quantity();
    if (isFractionalForIntegerUnit(quantity, isIntegerUnit)) {
      return $LL.lotMovements.modal.integerQuantityError({ quantity });
    }
    if (!locationId) return $LL.scanner.stockOut.invalid.location();
    if (quantity > selectedBalance) {
      return $LL.scanner.stockOut.invalid.quantityExceeds({
        available: selectedBalance,
      });
    }
    if (requiresNotes && !notes.trim()) {
      return $LL.scanner.stockOut.invalid.notes();
    }
    return $LL.scanner.stockOut.invalid.lot();
  }

  function resetMutationFormWithoutContext(): void {
    // Clears per-confirm state without touching the pinned lot context.
    // Used after sale/stock-out confirmation so the panel stays open for
    // immediate readback.
    resolved = null;
    selectedLotId = "";
    quantityStr = "1";
    locationId = "";
    exitReasonId = "";
    notes = "";
    lotBalances = [];
    lastResolvedAt = 0;
    lastResolvedValue = "";
    submittedScan = "";
  }

  function resetMutationForm(): void {
    // Per spec `Sale success resets the form for the next scan` and
    // `Stock-out success resets the form`. We clear the full scan state
    // (resolved value, lot selection, quantity, location, reason, notes,
    // and balance cache) so the next scan starts completely fresh. The
    // debounce guard is also reset so an identical scan triggers a new
    // resolution. The pinned lot context is cleared separately — see
    // `clearPinnedContext` and the active-store-change effect.
    resolved = null;
    selectedLotId = "";
    quantityStr = "1";
    locationId = "";
    exitReasonId = "";
    notes = "";
    lotBalances = [];
    lastResolvedAt = 0;
    lastResolvedValue = "";
    submittedScan = "";
  }

  // ── Registration: existing-product lot creation ───────────────────────────

  function openRegistrationLotForm(): void {
    registrationLotFormOpen = true;
  }

  function closeRegistrationLotForm(): void {
    registrationLotFormOpen = false;
  }

  function onRegistrationLotSaved(lot: ExpiryLotResponse): void {
    registrationLotFormOpen = false;
    successNotice = $LL.scanner.registration.successLot({
      batchCode: lot.batch_code ?? "",
    });
    resolved = null;
    selectedLotId = "";
    quantityStr = "1";
    lotBalances = [];
    lastResolvedAt = 0;
    lastResolvedValue = "";
    submittedScan = "";
  }

  // ── Registration: quick product creation (Unknown) ────────────────────────

  // Reuses the canonical ProductForm (PR `scanner-form-reuse`).
  // The Scanner no longer maintains SKU/barcode/description/alert-days
  // state; ProductForm owns that surface plus barcode attach via its
  // own `prefillUpc` + `addProductBarcodeOnCreate` flow.

  /**
   * Fetches the master category list for the ProductForm's
   * CategoryPicker. Triggered lazily on each Unknown resolve so the
   * Scanner only pays the round-trip when it actually needs to show
   * the form. Errors fall back to an empty list — the CategoryPicker
   * already handles that case.
   */
  async function loadQuickCreateCategories(): Promise<void> {
    try {
      quickCreateCategories = await listCategories();
    } catch {
      quickCreateCategories = [];
    }
  }

  /**
   * ProductForm callback after a successful save. Mirrors the
   * success-reset behaviour of the previous inline flow: show the
   * success notice, drop the resolved scan so the next scan starts
   * fresh, and clear the debounce guard.
   */
  function onQuickCreateSaved(product: ProductResponse): void {
    successNotice = $LL.scanner.registration.successProduct({ sku: product.sku });
    quickCreateOpen = false;
    resolved = null;
    selectedLotId = "";
    quantityStr = "1";
    locationId = "";
    lotBalances = [];
    lastResolvedAt = 0;
    lastResolvedValue = "";
    submittedScan = "";
  }

  /**
   * ProductForm cancel callback. Closes the form and drops the
   * resolved scan so the user can scan a different value or switch
   * modes without seeing a stale Unknown result.
   */
  function closeQuickCreate(): void {
    quickCreateOpen = false;
    resolved = null;
    lastResolvedAt = 0;
    lastResolvedValue = "";
    submittedScan = "";
  }

  /**
   * ProductForm callback for inline category creates from inside the
   * CategoryPicker. Merges the new category into our local list so
   * the picker's chip set stays in sync within the same mount.
   */
  function onQuickCreateCategoryCreated(category: CategoryResponse): void {
    if (!quickCreateCategories.find((c) => c.id === category.id)) {
      quickCreateCategories = [...quickCreateCategories, category];
    }
  }
</script>

<div class="scanner-page page-shell">
  <header class="page-header page-shell-header">
    <div>
      <p class="page-eyebrow page-shell-eyebrow">
        {$LL.scanner.pageTitle()}{#if activeStore}{" · "}{activeStore.name}{/if}
      </p>
      <h1 class="page-title page-shell-title">{$LL.scanner.pageTitle()}</h1>
      <p class="page-subtitle page-shell-subtitle">{$LL.scanner.pageSubtitle()}</p>
    </div>
  </header>

  {#if loadingSettings}
    <div class="gate-card surface-card">
      <LoadingState variant="text" label={$LL.scanner.loadingSettings()} />
    </div>
  {:else if settingsError}
    <Alert variant="error">{settingsError}</Alert>
  {:else if hasStoreValue === false}
    <div class="gate-card surface-card">
      <EmptyState
        icon="info"
        title={$LL.scanner.noStore.title()}
        body={$LL.scanner.noStore.body()}
      />
    </div>
  {:else if hasStoreValue === true && !activeStoreSelected}
    <!-- Stores exist but the persisted `last_selected_store_id` is
         empty or stale. Render a picker so the user can pick an
         active store without leaving the Scanner tab. The backend
         scanner command requires `last_selected_store_id` to point
         at an active store, so this branch is the only way to keep
         scanning in this state. -->
    <section
      class="store-picker surface-card"
      aria-labelledby="store-picker-title"
    >
      <h2 id="store-picker-title" class="picker-title">
        {$LL.scanner.selectActiveStore.title()}
      </h2>
      <p class="picker-body">{$LL.scanner.selectActiveStore.body()}</p>

      {#if loadingStores}
        <LoadingState variant="text" label={$LL.common.loading()} />
      {:else if pickerStoreOptions.length === 0}
        <Alert variant="warning">{$LL.scanner.noStore.body()}</Alert>
      {:else}
        <Listbox
          value={storeSelectId}
          options={[
            { value: "", label: $LL.lotForm.selectStorePlaceholder(), disabled: true },
            ...pickerStoreOptions,
          ]}
          aria-label={$LL.scanner.selectActiveStore.label()}
          onchange={(v: string) => (storeSelectId = v)}
        />

        {#if storeSelectError}
          <Alert variant="error">{storeSelectError}</Alert>
        {/if}

        <div class="picker-actions">
          <Button
            variant="primary"
            disabled={!storeSelectId || savingStoreSelection}
            loading={savingStoreSelection}
            onclick={() => void applyActiveStore()}
          >
            {$LL.scanner.selectActiveStore.label()}
          </Button>
        </div>
      {/if}
    </section>
  {:else if pageReady}
    <div class="scan-layout">
      <section class="scan-card surface-card" aria-label={$LL.scanner.pageTitle()}>
        <div class="stage">
    <!-- Mode tabs (Sale / Registration / Stock-out / Lot context / Move stock / Adjust count).
         Inline DaisyUI tabs with manual ARIA wiring because the Tabs
         primitive expects a Snippet per item and our panels depend on
         per-mode derived state. The three lot tabs are disabled when
         no lot is pinned (pinnedContext === null). -->
    <div
      role="tablist"
      class="tabs tabs-border mode-tabs"
      aria-label={$LL.scanner.pageTitle()}
      aria-orientation="horizontal"
    >
      <button
        type="button"
        role="tab"
        id="mode-sale-tab"
        data-mode-tab="sale"
        class="tab"
        class:tab-active={mode === "sale"}
        aria-selected={mode === "sale"}
        aria-controls="mode-sale-panel"
        tabindex={mode === "sale" ? 0 : -1}
        onclick={() => setMode("sale")}
      >
        {$LL.scanner.modes.sale()}
      </button>
      <button
        type="button"
        role="tab"
        id="mode-registration-tab"
        data-mode-tab="registration"
        class="tab"
        class:tab-active={mode === "registration"}
        aria-selected={mode === "registration"}
        aria-controls="mode-registration-panel"
        tabindex={mode === "registration" ? 0 : -1}
        onclick={() => setMode("registration")}
      >
        {$LL.scanner.modes.registration()}
      </button>
      <button
        type="button"
        role="tab"
        id="mode-stock-out-tab"
        data-mode-tab="stock_out"
        class="tab"
        class:tab-active={mode === "stock_out"}
        aria-selected={mode === "stock_out"}
        aria-controls="mode-stock-out-panel"
        tabindex={mode === "stock_out" ? 0 : -1}
        onclick={() => setMode("stock_out")}
      >
        {$LL.scanner.modes.stockOut()}
      </button>
      <button
        type="button"
        role="tab"
        id="mode-lot-context-tab"
        data-mode-tab="lot_context"
        class="tab"
        class:tab-active={mode === "lot_context"}
        aria-selected={mode === "lot_context"}
        aria-controls="mode-lot-context-panel"
        tabindex={mode === "lot_context" ? 0 : -1}
        aria-disabled={pinnedContext === null ? true : undefined}
        aria-describedby={pinnedContext === null ? "lot-context-disabled-explanation" : undefined}
        disabled={pinnedContext === null}
        onclick={() => pinnedContext !== null && setMode("lot_context")}
      >
        {$LL.scanner.modes.lotContext.label()}
      </button>
      <button
        type="button"
        role="tab"
        id="mode-move-stock-tab"
        data-mode-tab="move_stock"
        class="tab"
        class:tab-active={mode === "move_stock"}
        aria-selected={mode === "move_stock"}
        aria-controls="mode-move-stock-panel"
        tabindex={mode === "move_stock" ? 0 : -1}
        aria-disabled={pinnedContext === null ? true : undefined}
        aria-describedby={pinnedContext === null ? "move-stock-disabled-explanation" : undefined}
        disabled={pinnedContext === null}
        onclick={() => pinnedContext !== null && setMode("move_stock")}
      >
        {$LL.scanner.modes.moveStock.label()}
      </button>
      <button
        type="button"
        role="tab"
        id="mode-adjust-count-tab"
        data-mode-tab="adjust_count"
        class="tab"
        class:tab-active={mode === "adjust_count"}
        aria-selected={mode === "adjust_count"}
        aria-controls="mode-adjust-count-panel"
        tabindex={mode === "adjust_count" ? 0 : -1}
        aria-disabled={pinnedContext === null ? true : undefined}
        aria-describedby={pinnedContext === null ? "adjust-count-disabled-explanation" : undefined}
        disabled={pinnedContext === null}
        onclick={() => pinnedContext !== null && setMode("adjust_count")}
      >
        {$LL.scanner.modes.adjustCount.label()}
      </button>
    </div>
    <!-- Screen-reader-only explanations for disabled lot tabs -->
    <p id="lot-context-disabled-explanation" class="sr-only">
      {$LL.scanner.modes.lotContext.disabledExplanation()}
    </p>
    <p id="move-stock-disabled-explanation" class="sr-only">
      {$LL.scanner.modes.moveStock.disabledExplanation()}
    </p>
    <p id="adjust-count-disabled-explanation" class="sr-only">
      {$LL.scanner.modes.adjustCount.disabledExplanation()}
    </p>

    <!-- Scanner input. Single primary input across all modes;
         the active mode decides the post-resolution flow. -->
          <div class="stage-main">
            <div class="stage-copy">
              <h2 class="stage-title">
                {#if resolved?.match_type === "unknown"}
                  {$LL.scanner.unknownTitle()}
                {:else if activeProduct}
                  {activeProduct.description}
                {:else}
                  {$LL.scanner.input.label()}
                {/if}
              </h2>
              {#if resolved?.match_type === "unknown"}
                <p class="stage-text">{resolved.scanned_value}</p>
              {:else if activeProduct}
                <p class="stage-text">{activeProduct.sku}</p>
              {/if}
              <div class="scanner-input-row">
                <div class="scan-input-wrap">
                  <span class="scan-field-icon" aria-hidden="true">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" focusable="false">
                      <path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"></path>
                      <path d="M7 8v8M10 8v8M13 8v8M17 8v8"></path>
                    </svg>
                  </span>
                  <Input
                    bind:value={scanInput}
                    label={$LL.scanner.input.label()}
                    placeholder={$LL.scanner.input.placeholder()}
                    aria-label={$LL.scanner.input.ariaLabel()}
                    disabled={scanBusy}
                  />
                </div>
                <input
                  type="text"
                  aria-hidden="true"
                  tabindex="-1"
                  class="hidden-anchor"
                  onkeydown={handleScanKeydown}
                  bind:value={scanInput}
                />
                <Button
                  variant="primary"
                  disabled={scanBusy || !scanInput.trim()}
                  onclick={() => void handleScanSubmit()}
                >
                  {scanBusy ? $LL.scanner.input.looking() : $LL.scanner.input.lookupLabel()}
                </Button>
              </div>
              <div class="shortcut-row">
                <span class="shortcut-hint">
                  <kbd class="shortcut-key" aria-hidden="true">↵</kbd>
                  {$LL.scanner.input.title()}
                </span>
                {#if pinnedContext}
                  <span
                    class="lot-chip"
                    role="status"
                    aria-live="polite"
                    aria-label={$LL.scanner.scanBar.chipAriaTemplate({
                      batchCode: pinnedContext.lot.batch_code ?? "",
                      expiryDate: pinnedContext.lot.expiry_date,
                    })}
                  >
                    <span class="lot-chip-label">{$LL.scanner.scanBar.lotChipLabel()}</span>
                    <code class="lot-chip-code">{pinnedContext.lot.batch_code ?? "—"}</code>
                    {#if pinnedContext.lot.expiry_date}
                      <span class="lot-chip-expiry">{pinnedContext.lot.expiry_date}</span>
                    {/if}
                  </span>
                {/if}
              </div>
            </div>
            <div class="barcode-art" aria-hidden="true">
              <svg viewBox="0 0 120 44" preserveAspectRatio="none" focusable="false">
                <rect x="0" y="0" width="2" height="44"></rect>
                <rect x="5" y="0" width="4" height="44"></rect>
                <rect x="11" y="0" width="1" height="44"></rect>
                <rect x="15" y="0" width="3" height="44"></rect>
                <rect x="21" y="0" width="2" height="44"></rect>
                <rect x="26" y="0" width="4" height="44"></rect>
                <rect x="33" y="0" width="1" height="44"></rect>
                <rect x="37" y="0" width="2" height="44"></rect>
                <rect x="42" y="0" width="4" height="44"></rect>
                <rect x="49" y="0" width="1" height="44"></rect>
                <rect x="53" y="0" width="3" height="44"></rect>
                <rect x="59" y="0" width="2" height="44"></rect>
                <rect x="64" y="0" width="4" height="44"></rect>
                <rect x="71" y="0" width="1" height="44"></rect>
                <rect x="75" y="0" width="2" height="44"></rect>
                <rect x="80" y="0" width="4" height="44"></rect>
                <rect x="87" y="0" width="1" height="44"></rect>
                <rect x="91" y="0" width="3" height="44"></rect>
                <rect x="97" y="0" width="2" height="44"></rect>
                <rect x="102" y="0" width="4" height="44"></rect>
                <rect x="109" y="0" width="1" height="44"></rect>
                <rect x="113" y="0" width="2" height="44"></rect>
                <rect x="118" y="0" width="2" height="44"></rect>
              </svg>
            </div>
          </div>
        </div>
        <div class="result-wrap" class:has-feedback={scanBusy || !!debounceNotice || !!scanError || !!successNotice || !!mutationError || resolved?.match_type === "lot_match"}>
          {#if scanBusy || debounceNotice || scanError || successNotice || mutationError || resolved?.match_type === "lot_match"}
            <div class="feedback-stack">
              {#if scanBusy}
                <LoadingState variant="text" label={$LL.common.loading()} />
              {/if}
              {#if debounceNotice}
                <Alert variant="info">{debounceNotice}</Alert>
              {/if}
              {#if scanError}
                <Alert variant="error">{scanError}</Alert>
              {/if}
              {#if successNotice}
                <Alert variant="success">{successNotice}</Alert>
              {/if}
              {#if mutationError}
                <Alert variant="error">{mutationError}</Alert>
              {/if}
              {#if resolved?.match_type === "lot_match"}
                <Alert variant="info">{$LL.scanner.sale.selectedLotHint()}</Alert>
              {/if}
            </div>
          {/if}

    <!-- Sale panel -->
    <div
      role="tabpanel"
      id="mode-sale-panel"
      aria-labelledby="mode-sale-tab"
      hidden={mode !== "sale"}
      tabindex={mode === "sale" ? 0 : -1}
    >
      {#if mode === "sale"}
        {#if resolved?.match_type === "unknown"}
          <Alert variant="warning">
            <strong>{$LL.scanner.unknownTitle()}:</strong>
            {resolved.scanned_value}
          </Alert>
        {:else if resolved?.match_type === "lot_match" && activeProduct}
          <!-- Direct lot scan: FEFO bypassed. Render the full operational
               form — lot is already chosen, so no lot picker is needed.
               Per spec `Sale mode flow`, steps 1–6: location picker (when
               multiple balances exist), quantity, and confirm. -->
          <div class="resolved-summary">
            <p class="resolved-line">
              <strong>{$LL.scanner.sale.selectedProduct()}:</strong>
              {activeProduct.description}
              <span class="muted">({activeProduct.sku})</span>
            </p>
            <p class="resolved-line">
              <strong>{$LL.scanner.sale.selectedLot()}:</strong>
              {resolvedLot?.lot.expiry_date ?? "—"}
              {#if resolvedLot?.lot.batch_code}
                · {resolvedLot.lot.batch_code}
              {/if}
            </p>

            {#if loadingBalances}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if availableBalances.length === 0}
              <Alert variant="warning">{$LL.scanner.sale.invalid.quantity()}</Alert>
            {:else}
              <Listbox
                value={locationId}
                options={locationOptions}
                aria-label={$LL.scanner.sale.locationLabel()}
                disabled={availableBalances.length === 1}
                onchange={(v: string) => (locationId = v)}
              />
            {/if}

            <fieldset class="fieldset">
              <legend class="fieldset-legend">
                {$LL.scanner.sale.quantityLabel()}
              </legend>
              <input
                type="number"
                class="input input-md motion-reduce:transition-none w-full"
                min={_qtyAttrs.min}
                max={selectedBalance}
                step={_qtyAttrs.step}
                inputmode={_qtyAttrs.inputmode}
                value={quantityStr}
                oninput={(e: Event) => {
                  const target = e.currentTarget as HTMLInputElement;
                  quantityStr = target.value;
                }}
              />
              {#if selectedBalance > 0}
                <p class="label">
                  {$LL.lotMovements.available({ available: selectedBalance })}
                </p>
              {/if}
            </fieldset>

            <div class="confirm-row">
              <Button
                variant="primary"
                disabled={!canConfirmSale || submitting}
                loading={submitting}
                onclick={() => void confirmSale()}
              >
                {submitting ? $LL.scanner.sale.confirming() : $LL.scanner.sale.confirm()}
              </Button>
            </div>
          </div>
        {:else if resolved?.match_type === "product_match" && activeProduct && resolved.lots.length === 0}
          <!-- Product resolved but no active lots in the active store.
               Sale mode has no action to take; surface the resolved
               product so the user knows what was scanned and explain why
               nothing else is interactive. -->
          <div class="resolved-summary">
            <p class="resolved-line">
              <strong>{$LL.scanner.sale.selectedProduct()}:</strong>
              {activeProduct.description}
              <span class="muted">({activeProduct.sku})</span>
            </p>
            <Alert variant="info">{$LL.scanner.noLotsAvailable()}</Alert>
          </div>
        {:else if resolved && activeProduct && (resolvedLot || (resolved.match_type === "product_match" && resolved.lots.length > 0))}
          <div class="resolved-summary">
            <p class="resolved-line">
              <strong>{$LL.scanner.sale.selectedProduct()}:</strong>
              {activeProduct.description}
              <span class="muted">({activeProduct.sku})</span>
            </p>
            {#if resolved.match_type === "product_match" && resolved.lots.length > 1}
              <Listbox
                value={selectedLotId}
                options={lotPickerOptions}
                aria-label={$LL.scanner.sale.lotPickerLabel()}
                disabled={lotPickerDisabled}
                onchange={(v: string) => (selectedLotId = v)}
              />
              {#if fefoPolicy === "require_fefo"}
                <p class="hint-required">{$LL.scanner.sale.fefoRequiredNotice()}</p>
              {/if}
            {:else if resolvedLot}
              <p class="resolved-line">
                <strong>{$LL.scanner.sale.selectedLot()}:</strong>
                {resolvedLot.lot.expiry_date}
                {#if resolvedLot.lot.batch_code}
                  · {resolvedLot.lot.batch_code}
                {/if}
              </p>
            {/if}

            {#if loadingBalances}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if availableBalances.length === 0}
              <Alert variant="warning">{$LL.scanner.sale.invalid.quantity()}</Alert>
            {:else}
              <Listbox
                value={locationId}
                options={locationOptions}
                aria-label={$LL.scanner.sale.locationLabel()}
                disabled={availableBalances.length === 1}
                onchange={(v: string) => (locationId = v)}
              />
            {/if}

            <fieldset class="fieldset">
              <legend class="fieldset-legend">
                {$LL.scanner.sale.quantityLabel()}
              </legend>
              <input
                type="number"
                class="input input-md motion-reduce:transition-none w-full"
                min={_qtyAttrs.min}
                max={selectedBalance}
                step={_qtyAttrs.step}
                inputmode={_qtyAttrs.inputmode}
                value={quantityStr}
                oninput={(e: Event) => {
                  const target = e.currentTarget as HTMLInputElement;
                  quantityStr = target.value;
                }}
              />
              {#if selectedBalance > 0}
                <p class="label">
                  {$LL.lotMovements.available({ available: selectedBalance })}
                </p>
              {/if}
            </fieldset>

            <div class="confirm-row">
              <Button
                variant="primary"
                disabled={!canConfirmSale || submitting}
                loading={submitting}
                onclick={() => void confirmSale()}
              >
                {submitting ? $LL.scanner.sale.confirming() : $LL.scanner.sale.confirm()}
              </Button>
            </div>
          </div>
        {/if}
      {/if}
    </div>

    <!-- Registration panel -->
    <div
      role="tabpanel"
      id="mode-registration-panel"
      aria-labelledby="mode-registration-tab"
      hidden={mode !== "registration"}
      tabindex={mode === "registration" ? 0 : -1}
    >
      {#if mode === "registration"}
        {#if resolved?.match_type === "unknown"}
          <div class="registration-unknown">
            <h3 class="section-title">{$LL.scanner.registration.unknownHeading()}</h3>
            <p class="section-body">{$LL.scanner.registration.unknownBody()}</p>

            <p class="resolved-line">
              <strong>{$LL.scanner.registration.scannedValueLabel()}:</strong>
              <code class="scanned-code">{resolved.scanned_value || $LL.scanner.registration.scannedValuePlaceholder()}</code>
            </p>

            {#if quickCreateOpen}
              <!-- Reuses the canonical ProductForm (PR
                   `scanner-form-reuse`). Keyed by the scanned value so
                   each new Unknown resolution remounts a fresh form
                   that seeds the barcode field via `prefillUpc`.
                   ProductForm owns the create + barcode-attach flow
                   internally and surfaces its own errors. -->
              {#key quickCreateScannedValue}
                <ProductForm
                  mode="create"
                  initial={null}
                  categories={quickCreateCategories}
                  prefillUpc={quickCreateScannedValue}
                  onSaved={onQuickCreateSaved}
                  onCancel={closeQuickCreate}
                  onCategoryCreated={onQuickCreateCategoryCreated}
                />
              {/key}
            {/if}
          </div>
        {:else if resolved && activeProduct}
          <div class="registration-existing">
            <h3 class="section-title">{$LL.scanner.registration.newLotHeading()}</h3>
            <p class="section-body">{$LL.scanner.registration.newLotBody()}</p>

            <p class="resolved-line">
              <strong>{$LL.scanner.registration.scannedValueLabel()}:</strong>
              <code class="scanned-code">{submittedScan || $LL.scanner.registration.scannedValuePlaceholder()}</code>
            </p>
            <p class="resolved-line">
              <strong>{$LL.scanner.registration.scannedSkuLabel()}:</strong>
              <span class="muted">{activeProduct.sku}</span>
            </p>
            {#if registrationLotFormOpen}
              <LotForm
                mode="create"
                productId={activeProduct.id}
                defaultUnit={activeProduct.default_unit ?? ""}
                defaultAlertDays={activeProduct.default_alert_days_before}
                productUnitKind={activeProduct.unit_type ?? "decimal"}
                lockedStoreId={settings?.last_selected_store_id ?? null}
                lockedStoreName={activeStore?.name ?? ""}
                productDescription={activeProduct.description}
                productSku={activeProduct.sku}
                onSaved={onRegistrationLotSaved}
                onCancel={closeRegistrationLotForm}
              />
            {:else}
              <div class="confirm-row">
                <Button
                  variant="primary"
                  onclick={openRegistrationLotForm}
                >
                  {$LL.scanner.registration.newLotHeading()}
                </Button>
              </div>
            {/if}
          </div>
        {/if}
      {/if}
    </div>

    <!-- Stock-out panel -->
    <div
      role="tabpanel"
      id="mode-stock-out-panel"
      aria-labelledby="mode-stock-out-tab"
      hidden={mode !== "stock_out"}
      tabindex={mode === "stock_out" ? 0 : -1}
    >
      {#if mode === "stock_out"}
        {#if resolved?.match_type === "unknown"}
          <Alert variant="warning">
            <strong>{$LL.scanner.unknownTitle()}:</strong>
            {resolved.scanned_value}
          </Alert>
        {:else if resolved?.match_type === "lot_match" && activeProduct}
          <!-- Direct lot scan: FEFO bypassed. Render the full operational
               form — lot is already chosen, so no lot picker is needed.
               Per spec `Stock-out mode`, steps 1–7: reason picker, location
               picker (when multiple balances exist), quantity, optional notes,
               and confirm. -->
          <div class="resolved-summary">
            <p class="resolved-line">
              <strong>{$LL.scanner.stockOut.selectedProduct()}:</strong>
              {activeProduct.description}
              <span class="muted">({activeProduct.sku})</span>
            </p>
            <p class="resolved-line">
              <strong>{$LL.scanner.stockOut.selectedLot()}:</strong>
              {resolvedLot?.lot.expiry_date ?? "—"}
              {#if resolvedLot?.lot.batch_code}
                · {resolvedLot.lot.batch_code}
              {/if}
            </p>

            {#if loadingStockOutReasons}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if stockOutReasonsError}
              <Alert variant="error">
                <p>{stockOutReasonsError}</p>
                <Button variant="ghost" size="sm" onclick={() => void loadStockOutReasons()}>
                  {$LL.common.retry()}
                </Button>
              </Alert>
            {/if}

            <Listbox
              value={exitReasonId}
              options={[
                { value: "", label: $LL.scanner.stockOut.reasonPlaceholder(), disabled: true },
                ...stockOutReasonOptions,
              ]}
              aria-label={$LL.scanner.stockOut.reasonLabel()}
              required
              disabled={stockOutPickerDisabled}
              onchange={(v: string) => (exitReasonId = v)}
            />

            {#if loadingBalances || stockOutPickerDisabled}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if availableBalances.length === 0}
              <Alert variant="warning">{$LL.scanner.stockOut.invalid.quantity()}</Alert>
            {:else}
              <Listbox
                value={locationId}
                options={locationOptions}
                aria-label={$LL.scanner.stockOut.locationLabel()}
                disabled={availableBalances.length === 1}
                onchange={(v: string) => (locationId = v)}
              />
            {/if}

            <fieldset class="fieldset">
              <legend class="fieldset-legend">
                {$LL.scanner.stockOut.quantityLabel()}
              </legend>
              <input
                type="number"
                class="input input-md motion-reduce:transition-none w-full"
                min={_qtyAttrs.min}
                max={selectedBalance}
                step={_qtyAttrs.step}
                inputmode={_qtyAttrs.inputmode}
                value={quantityStr}
                oninput={(e: Event) => {
                  const target = e.currentTarget as HTMLInputElement;
                  quantityStr = target.value;
                }}
                disabled={stockOutPickerDisabled}
              />
              {#if selectedBalance > 0}
                <p class="label">
                  {$LL.lotMovements.available({ available: selectedBalance })}
                </p>
              {/if}
            </fieldset>

            <fieldset class="fieldset">
              <legend class="fieldset-legend">
                {requiresNotes
                  ? $LL.scanner.stockOut.notesLabel()
                  : $LL.scanner.stockOut.notesOptionalLabel()}
              </legend>
              <textarea
                class="textarea textarea-md w-full motion-reduce:transition-none"
                rows="3"
                bind:value={notes}
                disabled={stockOutPickerDisabled}
                placeholder={requiresNotes
                  ? $LL.scanner.stockOut.notesRequiredHint()
                  : ""}
              ></textarea>
              {#if requiresNotes && !notes.trim()}
                <p class="hint-required">{$LL.scanner.stockOut.notesRequiredHint()}</p>
              {/if}
            </fieldset>

            <div class="confirm-row">
              <Button
                variant="primary"
                disabled={!canConfirmStockOut || submitting || stockOutPickerDisabled}
                loading={submitting}
                onclick={() => void confirmStockOut()}
              >
                {submitting
                  ? $LL.scanner.stockOut.confirming()
                  : $LL.scanner.stockOut.confirm()}
              </Button>
            </div>
          </div>
        {:else if resolved?.match_type === "product_match" && activeProduct && resolved.lots.length === 0}
          <!-- Product resolved but no active lots in the active store.
               Surface what was scanned and explain why the rest of
               the form is not actionable. -->
          <div class="resolved-summary">
            <p class="resolved-line">
              <strong>{$LL.scanner.stockOut.selectedProduct()}:</strong>
              {activeProduct.description}
              <span class="muted">({activeProduct.sku})</span>
            </p>
            <Alert variant="info">{$LL.scanner.noLotsAvailable()}</Alert>
          </div>
        {:else if resolved && activeProduct && (resolvedLot || (resolved.match_type === "product_match" && resolved.lots.length > 0))}
          <div class="resolved-summary">
            <p class="resolved-line">
              <strong>{$LL.scanner.stockOut.selectedProduct()}:</strong>
              {activeProduct.description}
              <span class="muted">({activeProduct.sku})</span>
            </p>
            {#if resolved.match_type === "product_match" && resolved.lots.length > 1}
              <Listbox
                value={selectedLotId}
                options={lotPickerOptions}
                aria-label={$LL.scanner.stockOut.lotPickerLabel()}
                disabled={lotPickerDisabled}
                onchange={(v: string) => (selectedLotId = v)}
              />
              {#if fefoPolicy === "require_fefo"}
                <p class="hint-required">{$LL.scanner.stockOut.fefoRequiredNotice()}</p>
              {/if}
            {:else if resolvedLot}
              <p class="resolved-line">
                <strong>{$LL.scanner.stockOut.selectedLot()}:</strong>
                {resolvedLot.lot.expiry_date}
                {#if resolvedLot.lot.batch_code}
                  · {resolvedLot.lot.batch_code}
                {/if}
              </p>
            {/if}

            {#if loadingStockOutReasons}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if stockOutReasonsError}
              <Alert variant="error">
                <p>{stockOutReasonsError}</p>
                <Button variant="ghost" size="sm" onclick={() => void loadStockOutReasons()}>
                  {$LL.common.retry()}
                </Button>
              </Alert>
            {/if}

            <Listbox
              value={exitReasonId}
              options={[
                { value: "", label: $LL.scanner.stockOut.reasonPlaceholder(), disabled: true },
                ...stockOutReasonOptions,
              ]}
              aria-label={$LL.scanner.stockOut.reasonLabel()}
              required
              disabled={stockOutPickerDisabled}
              onchange={(v: string) => (exitReasonId = v)}
            />

            {#if loadingBalances || stockOutPickerDisabled}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if availableBalances.length === 0}
              <Alert variant="warning">{$LL.scanner.stockOut.invalid.quantity()}</Alert>
            {:else}
              <Listbox
                value={locationId}
                options={locationOptions}
                aria-label={$LL.scanner.stockOut.locationLabel()}
                disabled={availableBalances.length === 1}
                onchange={(v: string) => (locationId = v)}
              />
            {/if}

            <fieldset class="fieldset">
              <legend class="fieldset-legend">
                {$LL.scanner.stockOut.quantityLabel()}
              </legend>
              <input
                type="number"
                class="input input-md motion-reduce:transition-none w-full"
                min={_qtyAttrs.min}
                max={selectedBalance}
                step={_qtyAttrs.step}
                inputmode={_qtyAttrs.inputmode}
                value={quantityStr}
                disabled={stockOutPickerDisabled}
                oninput={(e: Event) => {
                  const target = e.currentTarget as HTMLInputElement;
                  quantityStr = target.value;
                }}
              />
              {#if selectedBalance > 0}
                <p class="label">
                  {$LL.lotMovements.available({ available: selectedBalance })}
                </p>
              {/if}
            </fieldset>

            <fieldset class="fieldset">
              <legend class="fieldset-legend">
                {requiresNotes
                  ? $LL.scanner.stockOut.notesLabel()
                  : $LL.scanner.stockOut.notesOptionalLabel()}
              </legend>
              <textarea
                class="textarea textarea-md w-full motion-reduce:transition-none"
                rows="3"
                bind:value={notes}
                disabled={stockOutPickerDisabled}
                placeholder={requiresNotes
                  ? $LL.scanner.stockOut.notesRequiredHint()
                  : ""}
              ></textarea>
              {#if requiresNotes && !notes.trim()}
                <p class="hint-required">{$LL.scanner.stockOut.notesRequiredHint()}</p>
              {/if}
            </fieldset>

            <div class="confirm-row">
              <Button
                variant="primary"
                disabled={!canConfirmStockOut || submitting || stockOutPickerDisabled}
                loading={submitting}
                onclick={() => void confirmStockOut()}
              >
                {submitting
                  ? $LL.scanner.stockOut.confirming()
                  : $LL.scanner.stockOut.confirm()}
              </Button>
            </div>
          </div>
        {/if}
      {/if}
    </div>

    <!-- Lot-context panel (read-only) -->
    <div
      role="tabpanel"
      id="mode-lot-context-panel"
      aria-labelledby="mode-lot-context-tab"
      hidden={mode !== "lot_context"}
      tabindex={mode === "lot_context" ? 0 : -1}
    >
      {#if mode === "lot_context" && pinnedContext}
        {@const lot = pinnedContext.lot}
        <div class="lot-context-panel">
          <!-- Lot identity -->
          <div class="lot-identity">
            <p class="lot-line">
              <span class="lot-label">{$LL.dashboard.batch()}:</span>
              <span class="lot-value">{lot.batch_code ?? "—"}</span>
            </p>
            <p class="lot-line">
              <span class="lot-label">{$LL.dashboard.expiryDate()}:</span>
              <span class="lot-value">{lot.expiry_date}</span>
            </p>
            {#if lot.status && lot.status !== "active"}
              <p class="lot-line">
                <span class="lot-label">{$LL.dashboard.status()}:</span>
                <span class="lot-value status-badge">{lot.status}</span>
              </p>
            {/if}
            <p class="lot-line">
              <span class="lot-label">{$LL.lotMovements.total()}:</span>
              <span class="lot-value">
                {lotContextTotalBalance}
                {#if lot.unit}
                  <span class="lot-unit">{lot.unit}</span>
                {/if}
              </span>
            </p>
          </div>

          <!-- Balance table -->
          <section aria-labelledby="lot-context-balances-heading">
            <h4 class="section-heading" id="lot-context-balances-heading">
              {$LL.lotMovements.history()}
            </h4>
            {#if lotContextLoading}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if lotContextLoadError}
              <Alert variant="error">{lotContextLoadError}</Alert>
            {:else if lotContextBalances.length === 0}
              <p class="empty-text">{$LL.lotMovements.noMovements()}</p>
            {:else}
              <div class="balance-list" role="list">
                {#each lotContextBalances as balance}
                  {@const name = lotContextLocationName(balance.location_id)}
                  <div class="balance-row" role="listitem">
                    <span class="balance-location">{name}</span>
                    <span class="balance-qty" class:balance-zero={balance.balance === 0}>
                      {balance.balance}
                      {#if lot.unit}
                        <span class="lot-unit">{lot.unit}</span>
                      {/if}
                    </span>
                  </div>
                {/each}
              </div>
            {/if}
          </section>

          <!-- Movement ledger -->
          <section aria-labelledby="lot-context-history-heading">
            <h4 class="section-heading" id="lot-context-history-heading">
              {$LL.lotMovements.history()}
            </h4>
            {#if lotContextLoading}
              <LoadingState variant="text" label={$LL.common.loading()} />
            {:else if lotContextMovements.length === 0}
              <EmptyState
                icon="info"
                title={$LL.lotMovements.noMovements()}
                body=""
              />
            {:else}
              <div class="movement-log" role="list">
                {#each lotContextMovements as movement}
                  {@const qtyStr = formatMovementQuantity(
                    movement.quantity,
                    movement.movement_kind,
                    movement.direction,
                  )}
                  {@const reasonArchived = movement.exit_reason_id
                    ? archivedReasonIds.has(movement.exit_reason_id)
                    : false}
                  <div class="movement-row" role="listitem">
                    <div class="movement-kind">
                      <span class="movement-kind-label">
                        {lotContextMovementLabel(movement.movement_kind, movement.reason, movement.direction)}
                      </span>
                      {#if movement.reason}
                        <span class="movement-reason-snapshot">
                          {movement.reason}
                          {#if reasonArchived}
                            <span
                              class="archived-reason-badge"
                              title={$LL.lotMovements.errors.archived()}
                            >
                              {$LL.lotMovements.errors.archived()}
                            </span>
                          {/if}
                        </span>
                      {/if}
                    </div>
                    <div class="movement-locations">
                      <span class="movement-loc">{lotContextLocationName(movement.source_location_id)}</span>
                      {#if movement.destination_location_id}
                        <span class="movement-arrow">→</span>
                        <span class="movement-loc">{lotContextLocationName(movement.destination_location_id)}</span>
                      {/if}
                    </div>
                    <div class="movement-qty" class:qty-positive={movement.direction === "increase"} class:qty-negative={movement.direction === "decrease"}>
                      {qtyStr}
                    </div>
                    <div class="movement-time">{formatLotContextDate(movement.created_at)}</div>
                  </div>
                {/each}
              </div>
            {/if}
          </section>
        </div>
      {/if}
    </div>

    <!-- Move stock panel -->
    <div
      role="tabpanel"
      id="mode-move-stock-panel"
      aria-labelledby="mode-move-stock-tab"
      hidden={mode !== "move_stock"}
      tabindex={mode === "move_stock" ? 0 : -1}
    >
      {#if mode === "move_stock" && pinnedContext}
        <div class="lot-context-panel">
          <p class="section-body">
            {$LL.lotMovements.moveStock()} — {pinnedContext.lot.batch_code ?? "—"}
          </p>
          <Button
            variant="primary"
            onclick={() => (showMoveStock = true)}
          >
            {$LL.lotMovements.moveStock()}
          </Button>
        </div>
      {/if}
    </div>

    <!-- Adjust count panel -->
    <div
      role="tabpanel"
      id="mode-adjust-count-panel"
      aria-labelledby="mode-adjust-count-tab"
      hidden={mode !== "adjust_count"}
      tabindex={mode === "adjust_count" ? 0 : -1}
    >
      {#if mode === "adjust_count" && pinnedContext}
        <div class="lot-context-panel">
          <p class="section-body">
            {$LL.lotMovements.adjustCount()} — {pinnedContext.lot.batch_code ?? "—"}
          </p>
          <Button
            variant="primary"
            onclick={() => (showAdjustCount = true)}
          >
            {$LL.lotMovements.adjustCount()}
          </Button>
        </div>
      {/if}
    </div>
        </div>
      </section>
      <aside class="context-col" aria-label={$LL.scanner.pageTitle()}>
        <!-- Always-visible active-store context. Renders inside the
             interactive Scanner surface so the user can see which store
             Scanner operations apply to and switch it without leaving
             the tab. Lot creations opened from the Scanner are locked to
             this store via `LotForm.lockedStoreId`. PR
             `scanner-default-store-lock`. -->
        <section
          class="active-store-context"
          class:active-store-context--card={pickerStoreOptions.length > 1}
          aria-labelledby="active-store-context-title"
        >
          <div class="active-store-context-header">
            <h2 id="active-store-context-title" class="picker-title">
              {$LL.scanner.activeStoreContext.title()}
            </h2>
            {#if pickerStoreOptions.length > 1}
              <span
                class="locked-badge"
                aria-label={$LL.scanner.activeStoreContext.lockedBadge()}
                title={$LL.scanner.activeStoreContext.lockedBadge()}
              >
                {$LL.scanner.activeStoreContext.lockedBadge()}
              </span>
            {/if}
          </div>
          <p class="picker-body">{$LL.scanner.activeStoreContext.body()}</p>

          {#if loadingStores}
            <LoadingState variant="text" label={$LL.common.loading()} />
          {:else if pickerStoreOptions.length > 1}
            <!-- Multiple active stores: show the Select so the user can
                 switch the Scanner context in place. We do NOT navigate
                 away — the page just re-resolves the next scan against
                 the new active store, dropping any in-progress scan. -->
            <Listbox
              value={activeStoreSelectId}
              options={pickerStoreOptions}
              aria-label={$LL.scanner.activeStoreContext.label()}
              disabled={activeStoreChangeBusy}
              onchange={(v: string) => void changeActiveStore(v)}
            />
          {:else}
            <!-- Single store: compact read-only display — heading and
                 store name are visible; explanatory body is available
                 to screen readers via the section's aria-labelledby. -->
            <p class="active-store-name" data-testid="active-store-name">
              <strong>{activeStore?.name ?? settings?.last_selected_store_id ?? ""}</strong>
            </p>
          {/if}

          {#if activeStoreChangeError}
            <Alert variant="error">{activeStoreChangeError}</Alert>
          {/if}
        </section>

        {#if pinnedContext}
          <section class="context-card pinned-lot-card" aria-labelledby="pinned-lot-summary-title">
            <p class="context-eyebrow">{$LL.scanner.sale.selectedProduct()}</p>
            <h2 id="pinned-lot-summary-title" class="context-title">{pinnedContext.product.description}</h2>
            <p class="context-sub">{pinnedContext.product.sku}</p>
            <div class="lot-identity">
              <p class="lot-line">
                <span class="lot-label">{$LL.dashboard.batch()}:</span>
                <span class="lot-value">{pinnedContext.lot.batch_code ?? "—"}</span>
              </p>
              <p class="lot-line">
                <span class="lot-label">{$LL.dashboard.expiryDate()}:</span>
                <span class="lot-value">{pinnedContext.lot.expiry_date}</span>
              </p>
              {#if pinnedContext.lot.status && pinnedContext.lot.status !== "active"}
                <p class="lot-line">
                  <span class="lot-label">{$LL.dashboard.status()}:</span>
                  <span class="lot-value status-badge">{pinnedContext.lot.status}</span>
                </p>
              {/if}
              <p class="lot-line">
                <span class="lot-label">{$LL.lotMovements.total()}:</span>
                <span class="lot-value">
                  {pinnedContext.lot.quantity}
                  {#if pinnedContext.lot.unit}
                    <span class="lot-unit">{pinnedContext.lot.unit}</span>
                  {/if}
                </span>
              </p>
            </div>
          </section>
        {/if}
      </aside>
    </div>
  {/if}
</div>

<!-- MoveStockModal and AdjustCountModal for lot-context modes -->
{#if showMoveStock && pinnedContext}
  <MoveStockModal
    lotId={pinnedContext.lot.id}
    locations={allStoreLocations}
    allLocations={allStoreLocations}
    currentBalances={lotContextBalances}
    unitType={pinnedContext.unitType}
    onClose={() => (showMoveStock = false)}
    onCreated={handleLotMovementCreated}
  />
{/if}

{#if showAdjustCount && pinnedContext}
  <AdjustCountModal
    lotId={pinnedContext.lot.id}
    lotQuantity={pinnedContext.lot.quantity}
    lotUnit={pinnedContext.lot.unit ?? ""}
    currentBalances={lotContextBalances}
    unitType={pinnedContext.unitType}
    onClose={() => (showAdjustCount = false)}
    onCreated={handleLotMovementCreated}
  />
{/if}

<style>
  /* Scanner page — production implementation of the artboard "Escáner"
     visual spec (design/caduxo-next/04-caduxo-unificado.html) mapped onto
     the project's semantic tokens and --app-* helpers (src/app.css).
     All state, handlers, backend calls and test-visible selectors/ARIA
     remain owned by the script/template above. */

  .scanner-page {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }

  .page-header {
    margin: 0;
  }

  .page-title {
    margin: 0;
  }

  .page-subtitle {
    margin: 4px 0 0;
    color: var(--app-muted);
  }

  .gate-card {
    padding: 18px;
  }

  /* ── Guided operation stage (dark card) ────────────────────────── */
  .scan-layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    gap: 18px;
    align-items: start;
  }

  .scan-card {
    min-width: 0;
    overflow: hidden;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
  }

  .stage {
    --stage-muted: color-mix(in oklch, var(--color-neutral-content) 78%, var(--color-neutral));
    --stage-line: color-mix(in oklch, var(--color-neutral-content) 22%, transparent);
    --stage-soft: color-mix(in oklch, var(--color-neutral-content) 12%, transparent);
    padding: 14px 18px 16px;
    background: var(--color-neutral);
    color: var(--color-neutral-content);
  }

  .stage :focus-visible {
    outline-color: var(--color-neutral-content);
  }

  .mode-tabs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    height: auto;
    margin: 0 0 12px;
    padding: 0;
    border: 0;
    background: transparent;
  }

  .mode-tabs .tab {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: auto;
    min-height: 28px;
    padding: 4px 10px;
    border: 1px solid var(--stage-line);
    border-radius: 9999px;
    background: transparent;
    color: var(--stage-muted);
    font-size: 0.6875rem;
    font-weight: 600;
    line-height: 1.25;
    white-space: nowrap;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      border-color var(--duration-fast) var(--ease-out-soft),
      color var(--duration-fast) var(--ease-out-soft);
  }

  .mode-tabs .tab::before {
    display: none;
  }

  .mode-tabs .tab:hover:not(:disabled) {
    border-color: var(--stage-line);
    background: var(--stage-soft);
    color: var(--color-neutral-content);
  }

  .mode-tabs .tab.tab-active,
  .mode-tabs .tab[aria-selected="true"] {
    border-color: var(--color-neutral-content);
    background: var(--stage-soft);
    color: var(--color-neutral-content);
  }

  .mode-tabs .tab:focus-visible {
    outline: 2px solid var(--color-neutral-content);
    outline-offset: 2px;
  }

  .mode-tabs .tab:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .stage-main {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 140px;
    gap: 16px;
    align-items: center;
  }

  .stage-copy {
    min-width: 0;
  }

  .stage-title {
    margin: 0;
    font-size: 1.125rem;
    line-height: 1.25;
    font-weight: 700;
    overflow-wrap: anywhere;
  }

  .stage-text {
    margin: 4px 0 0;
    max-width: 520px;
    font-size: 0.8125rem;
    color: var(--stage-muted);
    overflow-wrap: anywhere;
  }

  .scanner-input-row {
    display: flex;
    align-items: flex-end;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 12px;
  }

  .scan-input-wrap {
    position: relative;
    flex: 1 1 280px;
    min-width: 0;
  }

  .scan-field-icon {
    position: absolute;
    left: 10px;
    bottom: 11px;
    width: 18px;
    height: 18px;
    color: var(--app-muted);
    pointer-events: none;
  }

  .scan-input-wrap :global(.fieldset) {
    width: 100%;
    min-width: 0;
    margin: 0;
    padding: 0;
  }

  .scan-input-wrap :global(.fieldset-legend) {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border-width: 0;
  }

  .scan-input-wrap :global(.cx-input) {
    height: 2.5rem;
    padding-left: 2.15rem;
    border-color: var(--color-base-100);
    background: var(--color-base-100);
    color: var(--color-base-content);
  }

  .scanner-input-row :global(.btn) {
    min-height: 2.5rem;
    white-space: nowrap;
  }

  /* The hidden-anchor input forwards Enter keypresses from the visible
     Input.svelte so handheld scanners that emit raw Enter close to the
     primary control still trigger the scan. The element is visually
     hidden but stays in the DOM. */
  .hidden-anchor {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
    pointer-events: none;
  }

  .shortcut-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-top: 10px;
  }

  .shortcut-hint {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 0.6875rem;
    color: var(--stage-muted);
  }

  .shortcut-key {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 20px;
    height: 20px;
    padding: 0 5px;
    border: 1px solid var(--stage-line);
    border-radius: 6px;
    background: var(--stage-soft);
    color: var(--color-neutral-content);
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, 'Liberation Mono', 'Courier New', monospace;
    font-size: 0.6875rem;
    font-weight: 700;
    line-height: 1;
  }

  .barcode-art {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-height: 74px;
    padding: 10px;
    border: 1px dashed var(--stage-line);
    border-radius: var(--radius-field);
    background: color-mix(in oklch, var(--color-neutral-content) 4%, transparent);
  }

  .barcode-art svg {
    display: block;
    width: 100%;
    height: 48px;
    fill: var(--color-neutral-content);
  }

  /* ── Result / form interior (light card) ───────────────────────── */
  .result-wrap {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .result-wrap.has-feedback {
    padding-bottom: 16px;
  }

  .feedback-stack {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 18px 0;
  }

  .resolved-summary {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    padding: 16px 18px;
    border: 0;
    border-radius: 0;
    background: transparent;
  }

  .resolved-line {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 6px;
    font-size: 0.875rem;
    color: var(--color-base-content);
    overflow-wrap: anywhere;
  }

  .resolved-line strong {
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--app-muted);
  }

  .scanned-code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, 'Liberation Mono', 'Courier New', monospace;
    font-size: 0.85rem;
    background: var(--color-base-200);
    border: 1px solid var(--app-line);
    padding: 2px 6px;
    border-radius: 6px;
  }

  .section-title {
    margin: 0;
    font-size: 1rem;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .section-body {
    margin: 0;
    font-size: 0.8125rem;
    color: var(--app-muted);
    line-height: 1.45;
  }

  /* Secondary label inside a resolved line — used for the SKU
     suffix on `description (sku)` rows so the SKU stays glanceable
     without competing with the description text. */
  .muted {
    color: var(--app-muted-60);
    font-size: 0.85rem;
    margin-left: 4px;
  }

  .hint-required {
    margin: -6px 0 0;
    font-size: 0.78rem;
    color: var(--app-error-text);
  }

  .confirm-row {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .registration-unknown,
  .registration-existing {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    padding: 16px 18px;
  }

  .result-wrap > div[role="tabpanel"] > :global(.cx-alert) {
    margin: 16px 18px;
  }

  /* ── Store picker / gate panels ────────────────────────────────── */
  .store-picker {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
  }

  .picker-title {
    margin: 0;
    font-size: 0.9375rem;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .picker-body {
    margin: 0;
    font-size: 0.8125rem;
    color: var(--app-muted);
    line-height: 1.45;
  }

  .picker-actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  /* ── Context column (active store + pinned lot) ────────────────── */
  .context-col {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }

  .context-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 14px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
  }

  .context-eyebrow {
    margin: 0;
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--app-muted);
  }

  .context-title {
    margin: 0;
    font-size: 0.9375rem;
    line-height: 1.3;
    font-weight: 700;
    color: var(--color-base-content);
    overflow-wrap: anywhere;
  }

  .context-sub {
    margin: 0;
    font-size: 0.75rem;
    color: var(--app-muted);
    overflow-wrap: anywhere;
  }

  /* Always-visible active-store context: compact strip for a single
     store and a full card (with selector + body copy) for multiple. */
  .active-store-context {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 10px 12px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
  }

  .active-store-context--card {
    flex-direction: column;
    align-items: stretch;
    gap: 10px;
    padding: 14px;
  }

  .active-store-context-header {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .active-store-context:not(.active-store-context--card) .active-store-context-header {
    display: inline-flex;
  }

  .active-store-context:not(.active-store-context--card) .picker-body {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border-width: 0;
  }

  .active-store-context:not(.active-store-context--card) .active-store-name {
    display: inline;
    margin: 0;
    font-size: 0.875rem;
    color: var(--color-base-content);
  }

  .locked-badge {
    display: inline-flex;
    align-items: center;
    padding: 2px 8px;
    border: 1px solid color-mix(in oklch, var(--color-warning) 35%, transparent);
    border-radius: 9999px;
    background: var(--app-soft-warning);
    color: var(--color-base-content);
    font-size: 0.6875rem;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .active-store-name {
    margin: 0;
    font-size: 0.95rem;
    color: var(--color-base-content);
    overflow-wrap: anywhere;
  }

  /* ── Lot-context panel (inlined from LotContextPanel) ─────────────── */
  .lot-context-panel {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
    margin: 16px 18px;
    padding: 16px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: color-mix(in oklch, var(--color-base-200) 45%, transparent);
  }

  .lot-identity {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-200);
  }

  .lot-line {
    margin: 0;
    font-size: 0.8125rem;
    display: flex;
    gap: 6px;
    align-items: baseline;
    flex-wrap: wrap;
  }

  .lot-label {
    font-weight: 600;
    color: var(--app-muted);
    min-width: 70px;
    flex-shrink: 0;
  }

  .lot-value {
    color: var(--color-base-content);
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .lot-unit {
    font-size: 0.8em;
    color: var(--app-muted);
    margin-left: 2px;
  }

  .status-badge {
    font-size: 0.75rem;
    text-transform: capitalize;
    background: var(--color-base-100);
    border: 1px solid var(--color-base-300);
    padding: 1px 6px;
    border-radius: 6px;
  }

  .balance-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .balance-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 10px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    font-size: 0.8125rem;
  }

  .balance-location {
    color: var(--color-base-content);
  }

  .balance-qty {
    font-weight: 600;
    color: var(--color-base-content);
    font-variant-numeric: tabular-nums;
  }

  .balance-zero {
    color: var(--app-muted);
  }

  .movement-log {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 280px;
    overflow-y: auto;
  }

  .movement-row {
    display: grid;
    grid-template-columns: 1fr 1.4fr auto auto;
    align-items: center;
    gap: 8px;
    padding: 5px 8px;
    border-radius: var(--radius-field);
    font-size: 0.8125rem;
    background: color-mix(in oklch, var(--color-base-200) 35%, transparent);
  }

  .movement-kind {
    display: flex;
    flex-direction: column;
    gap: 1px;
    color: var(--color-base-content);
    font-weight: 500;
    overflow: hidden;
    min-width: 0;
  }

  .movement-kind-label {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .movement-reason-snapshot {
    font-size: 0.72rem;
    font-weight: 400;
    color: var(--app-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .archived-reason-badge {
    font-size: 0.6875rem;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--color-base-content);
    background: var(--app-soft-warning);
    border: 1px solid color-mix(in oklch, var(--color-warning) 35%, transparent);
    border-radius: 9999px;
    padding: 1px 5px;
    white-space: nowrap;
    flex-shrink: 0;
  }

  .movement-locations {
    display: flex;
    align-items: center;
    gap: 4px;
    color: var(--app-muted);
    font-size: 0.78rem;
    overflow: hidden;
    white-space: nowrap;
  }

  .movement-loc {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .movement-arrow {
    flex-shrink: 0;
    color: var(--app-muted);
  }

  .movement-qty {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    text-align: right;
    color: var(--color-base-content);
  }

  .qty-positive {
    color: color-mix(in oklch, var(--color-success) 55%, var(--color-base-content));
  }

  .qty-negative {
    color: var(--app-error-text);
  }

  .movement-time {
    font-size: 0.75rem;
    color: var(--app-muted);
    white-space: nowrap;
    text-align: right;
  }

  .empty-text {
    margin: 0;
    font-size: 0.8125rem;
    color: var(--app-muted);
  }

  /* ── Lot chip in the stage shortcut row ───────────────────────────── */
  .lot-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border: 1px solid var(--stage-line);
    border-radius: 9999px;
    background: var(--stage-soft);
    color: var(--color-neutral-content);
    font-size: 0.75rem;
    white-space: nowrap;
  }

  .lot-chip-label {
    font-weight: 700;
    color: var(--stage-muted);
    font-size: 0.625rem;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }

  .lot-chip-code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, 'Liberation Mono', 'Courier New', monospace;
    font-size: 0.75rem;
    color: var(--color-neutral-content);
    font-weight: 600;
  }

  .lot-chip-expiry {
    color: var(--stage-muted);
    font-size: 0.72rem;
    margin-left: 2px;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border-width: 0;
  }

  @media (max-width: 1180px) {
    .scan-layout {
      grid-template-columns: 1fr;
    }

    .context-col {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
      gap: 14px;
      align-items: start;
    }

    .stage-main {
      grid-template-columns: 1fr;
    }

    .barcode-art {
      display: none;
    }
  }

  @media (max-width: 760px) {
    .context-col {
      grid-template-columns: 1fr;
    }
  }
</style>
