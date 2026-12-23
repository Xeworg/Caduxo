<script lang="ts">
  import { onMount } from "svelte";
  import {
    listDashboardLots,
    type DashboardFilters,
    type DashboardLotRow,
    type DashboardPreset,
    type UrgencyCounts,
    type DashboardResponse,
  } from "../lib/dashboard.js";
  import { scannerNavigation } from "../lib/navigation.js";
  import type { UnitKind } from "../lib/products.js";
  import {
    listStores,
    listStoreLocations,
    type StoreResponse,
    type StoreLocationResponse,
  } from "../lib/stores.js";
  import { loadAllActiveStoreLocations, type EnrichedLocation } from "../lib/locations.js";
  import {
    getProduct,
    listCategories,
    lifecycleOf,
    type ProductDetailResponse,
    type CategoryResponse,
    type ProductResponse,
  } from "../lib/products.js";
  import {
    listExpiryLotsByProduct,
    type ExpiryLotResponse,
  } from "../lib/expiry_lots.js";
  import { exportReportWithDialog } from "../lib/csv.js";
  import CategoryPicker from "./inputs/CategoryPicker.svelte";
  import {
    listUnitDefinitions,
    type UnitDefinitionResponse,
  } from "../lib/unit_definitions.js";
  import ScanSearchBox from "./ScanSearchBox.svelte";
  import ProductForm from "./ProductForm.svelte";
  import UnitReviewBanner from "./UnitReviewBanner.svelte";
  import UnitReviewPage from "./UnitReviewPage.svelte";

  // PR 6 — shared UI primitives from caduxo-daisyui-redesign.

  import Badge, {
    type BadgeUrgency,
    type BadgeSemantic,
  } from "./ui/Badge.svelte";
  import Table from "./ui/Table.svelte";

  import Alert from "./ui/Alert.svelte";
  import Button from "./ui/Button.svelte";
  import Icon from "./ui/Icon.svelte";
  import Listbox from "./ui/Listbox.svelte";
  import Tooltip from "./ui/Tooltip.svelte";
  import EmptyState from "./ui/EmptyState.svelte";
  import LoadingState from "./ui/LoadingState.svelte";
  // PR 7b — inline overlay migration to the shared Modal primitive.
  import Modal from "./ui/Modal.svelte";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";

  // ─── State ──────────────────────────────────────────────────────────────────

  let loading = true;
  let errorMsg = "";

  // Urgency counts
  let counts: UrgencyCounts = {
    expired: 0,
    today: 0,
    alert_window: 0,
    next_30_days: 0,
  };

  // Lot rows
  let lots: DashboardLotRow[] = [];

  // Stores and locations
  let stores: StoreResponse[] = [];
  let locations: StoreLocationResponse[] = [];

  // Filters
  let selectedStoreId: string | null = null;
  let selectedLocationId: string | null = null;
  let activePreset: DashboardPreset = "all";
  let categoryIds: string[] = [];

  /** Unit catalog for display-name resolution. */
  let unitCatalog: UnitDefinitionResponse[] = [];

  // Quick filter presets mapping
  const PRESET_LABELS: Record<DashboardPreset, string> = {
    all: "all",
    expired: "expired",
    today: "today",
    alert_window: "alertWindow",
    next_7_days: "next7Days",
    next_30_days: "next30Days",
  };
  const PRESET_ORDER: DashboardPreset[] = [
    "all",
    "expired",
    "today",
    "alert_window",
    "next_7_days",
    "next_30_days",
  ];

  // ─── Modal states ───────────────────────────────────────────────────────────

  let showProductDetail = false;
  let showUnitReview = false;
  let detailProduct: ProductDetailResponse | null = null;
  let detailLoading = false;

  // Product detail: lots + per-lot movement history
  let detailLots: ExpiryLotResponse[] = [];
  let detailLotsLoading = false;
  let detailSelectedLotId: string | null = null;
  /** Locations across every store that holds at least one of this product's lots. */
  let detailAllLocations: EnrichedLocation[] = [];

  // CSV export state
  let exporting = false;

  // ─── Quick-create modal ─────────────────────────────────────────────────────

  let showQuickCreate = false;
  let quickCreateScannedValue = "";   // pre-fill UPC field in quick-create
  let categories: CategoryResponse[] = [];

  // ─── Lifecycle ──────────────────────────────────────────────────────────────

  onMount(async () => {
    categories = await listCategories().catch(() => []);
    await Promise.all([loadStores(), loadDashboard(), loadUnitCatalog()]);
    loading = false;
  });

  // Reload dashboard when store, location, or quick-filter preset changes.
  $: if (!loading && (selectedStoreId || selectedLocationId || activePreset)) {
    loadDashboard();
  }

  // Reload locations when store changes
  $: if (!loading && selectedStoreId) {
    loadLocationsForStore(selectedStoreId);
  }

  // ─── Data loading ───────────────────────────────────────────────────────────

  async function loadStores() {
    try {
      stores = await listStores();
      // Auto-select the first store if only one exists
      if (stores.length === 1) {
        selectedStoreId = stores[0].id;
        storeFilterValue = stores[0].id;
      }
    } catch (e) {
      errorMsg = humanizeError(e);
    }
  }

  async function loadLocationsForStore(storeId: string) {
    try {
      locations = await listStoreLocations(storeId);
      selectedLocationId = null;
      locationFilterValue = "";
    } catch (e) {
      errorMsg = humanizeError(e);
    }
  }

  async function loadDashboard() {
    const filters: DashboardFilters = {
      store_id: selectedStoreId,
      location_id: selectedLocationId,
      preset: activePreset,
      category_ids: categoryIds.length > 0 ? categoryIds : null,
    };
    try {
      const data: DashboardResponse = await listDashboardLots(filters);
      counts = data.counts;
      lots = data.lots;
      errorMsg = "";
    } catch (e) {
      errorMsg = humanizeError(e);
    }
  }

  async function loadUnitCatalog() {
    try {
      unitCatalog = await listUnitDefinitions();
    } catch {
      // Non-fatal: unit catalog is a convenience display feature.
    }
  }

  /**
   * Returns the effective unit display name for a lot row.
   * When the product has a catalog link (default_unit_id), uses the catalog
   * display_name; otherwise falls back to the raw lot.unit text.
   */
  function getUnitDisplayName(lot: DashboardLotRow): string {
    if (lot.default_unit_id && lot.default_unit_id !== "") {
      const match = unitCatalog.find((u) => u.id === lot.default_unit_id);
      if (match) return match.display_name;
    }
    return lot.unit;
  }

  function clearStoreFilter() {
    selectedStoreId = null;
    selectedLocationId = null;
    locations = [];
    storeFilterValue = "";
    locationFilterValue = "";
  }

  /** Resets every dashboard filter back to the default view. */
  function clearAllFilters() {
    activePreset = "all";
    selectedStoreId = null;
    selectedLocationId = null;
    storeFilterValue = "";
    locationFilterValue = "";
  }

  // ─── CSV export (Slice 10a) ────────────────────────────────────────────────

  async function exportReport() {
    exporting = true;
    try {
      const result = await exportReportWithDialog({
        store_id: selectedStoreId,
        location_id: selectedLocationId,
        preset: activePreset,
        urgency: null,
      });
      if (result) {
        errorMsg = "";
        // eslint-disable-next-line no-console
        console.info(
          `Exported ${result.rows_written} lot row(s) to ${result.path}`,
        );
      }
    } catch (e) {
      errorMsg = humanizeError(e);
    } finally {
      exporting = false;
    }
  }

  // ─── Scan handler ──────────────────────────────────────────────────────────

  function handleScanFound(productId: string, hasLots: boolean) {
    // Approved contract (ODD task 9): Dashboard scan routing is read-only.
    // Known scans with lots open Scanner's canonical lot context;
    // known scans without lots open Scanner's product-creation flow.
    const row = lots.find((l) => l.product_id === productId);
    if (row) {
      if (hasLots) {
        openInScanner(row);
      } else {
        // Open Scanner's product-creation flow seeded with the SKU.
        scannerNavigation.set({
          lotId: "",
          productId: row.product_id,
          unitType: (row.unit_type ?? null) as UnitKind | null,
          scannedValue: row.sku,
        });
      }
    }
  }

  function handleScanNotFound(scannedValue: string) {
    // Approved contract (ODD task 9): unknown scans open Scanner's
    // existing product-creation flow directly.
    scannerNavigation.set({
      lotId: "",
      productId: "",
      unitType: null,
      scannedValue,
    });
  }

  async function onQuickCreateSaved(product: ProductResponse) {
    showQuickCreate = false;
    categories = await listCategories();
    viewProduct({ lot_id: "", product_id: product.id } as DashboardLotRow);
  }

  // ─── Row actions ────────────────────────────────────────────────────────────

  async function viewProduct(lot: DashboardLotRow, preselectLotId: string | null = null) {
    detailLoading = true;
    showProductDetail = true;
    detailProduct = null;
    detailLots = [];
    detailSelectedLotId = preselectLotId;
    detailAllLocations = [];
    try {
      detailProduct = await getProduct(lot.product_id);
      await loadProductDetailLots(lot.product_id);
    } catch (e) {
      errorMsg = humanizeError(e);
      showProductDetail = false;
    } finally {
      detailLoading = false;
    }
  }

  async function loadAllStoreLocations(): Promise<EnrichedLocation[]> {
    try {
      const result = await loadAllActiveStoreLocations();
      return result.allLocations;
    } catch {
      return [];
    }
  }

  async function loadProductDetailLots(productId: string) {
    detailLotsLoading = true;
    try {
      detailLots = await listExpiryLotsByProduct(productId);
      const stillExists = detailSelectedLotId
        && detailLots.some((l) => l.id === detailSelectedLotId);
      if (!stillExists) {
        const firstActive = detailLots.find((l) => l.status === "active");
        detailSelectedLotId = firstActive?.id ?? detailLots[0]?.id ?? null;
      }
      detailAllLocations = await loadAllStoreLocations();
    } catch (e) {
      errorMsg = humanizeError(e);
    } finally {
      detailLotsLoading = false;
    }
  }

  function closeProductDetail() {
    showProductDetail = false;
    detailProduct = null;
    detailLots = [];
    detailSelectedLotId = null;
    detailAllLocations = [];
  }

  /**
   * Opens the currently selected lot in Scanner lot context from the
   * product-detail modal. Routes movement access to the canonical Scanner
   * surface (task 9 design decision).
   */
  function openSelectedLotInScanner(): void {
    if (!detailSelectedLot || !detailProduct) return;
    scannerNavigation.set({
      lotId: detailSelectedLot.id,
      productId: detailProduct.product.id,
      unitType: (detailSelectedLot.unit_type ?? null) as UnitKind | null,
    });
  }



  $: detailSelectedLot =
    detailLots.find((l) => l.id === detailSelectedLotId) ?? null;

  // ─── Filter control bridges (Listbox value contract is `string`) ─────────
  // The dashboard's source of truth remains `selectedStoreId` /
  // `selectedLocationId` (`string | null`). The Listbox primitives need a
  // concrete `string` to bind to, so we use `""` as the "all" sentinel.
  // We deliberately do NOT use `bind:value` here (it would create a
  // reactive cycle because every `selectedStoreId` write would re-derive
  // `storeFilterValue`, which the Listbox would then write back into
  // `selectedStoreId`). Instead, we drive the Listbox with `value` + an
  // `onchange` callback, and seed the bridge once from the current
  // source-of-truth.
  let storeFilterValue: string = selectedStoreId ?? "";
  let locationFilterValue: string = selectedLocationId ?? "";

  $: storeFilterOptions = [
    { value: "", label: $LL.dashboard.allStores() },
    ...stores.map((store) => ({ value: store.id, label: store.name })),
  ];

  $: locationFilterOptions = [
    { value: "", label: $LL.dashboard.allLocations() },
    ...locations.map((loc) => ({ value: loc.id, label: loc.name })),
  ];

  function onStoreFilterChange(value: string) {
    selectedStoreId = value === "" ? null : value;
  }

  function onLocationFilterChange(value: string) {
    selectedLocationId = value === "" ? null : value;
  }



  // ─── Urgency / status helpers ───────────────────────────────────────────────

  function urgencyLabel(urgency: string): string {
    switch (urgency) {
      case "expired": return $LL.dashboard.urgency.expired();
      case "today": return $LL.dashboard.urgency.today();
      case "alert_window": return $LL.dashboard.urgency.alertWindow();
      case "next_30_days": return $LL.dashboard.urgency.next30Days();
      default: return $LL.dashboard.urgency.future();
    }
  }

  /** Maps the backend urgency value to the closed BadgeUrgency union. */
  function toBadgeUrgency(urgency: string): BadgeUrgency {
    switch (urgency) {
      case "expired": return "expired";
      case "today": return "today";
      case "alert_window": return "alert";
      case "next_30_days": return "soon";
      default: return "normal";
    }
  }

  /** Maps the backend lot-status value to a Badge semantic colour. */
  function toLotStatusSemantic(status: string): BadgeSemantic {
    switch (status) {
      case "active": return "success";
      case "resolved": return "info";
      case "archived": return "neutral";
      default: return "neutral";
    }
  }

  // ── Dashboard → Scanner navigation (ODD task 7) ─────────────────────────
  // Writes an in-memory request to the shared navigation channel.
  // App.svelte reacts by switching the shell to Scanner; ScannerPage
  // consumes the request, resolves the lot and product, populates the
  // canonical lot-context mode (`Contexto de lote` tab), then clears
  // the request.
  function openInScanner(lot: DashboardLotRow): void {
    scannerNavigation.set({
      lotId: lot.lot_id,
      productId: lot.product_id,
      unitType: (lot.unit_type ?? null) as UnitKind | null,
    });
  }

  function lotStatusLabel(status: string): string {
    switch (status) {
      case "active": return $LL.dashboard.active();
      case "resolved": return $LL.dashboard.resolved();
      case "archived": return $LL.dashboard.archived();
      default: return status;
    }
  }

  function formatDate(dateStr: string): string {
    if (!dateStr || dateStr.length !== 10) return dateStr;
    const [y, m, d] = dateStr.split("-");
    return `${d}/${m}/${y}`;
  }
</script>

<!--
  Reusable snippet: the canonical `<tr>` row that becomes the table header
  for the dashboard lot table. Hoisted to the component scope so every
  conditional `<Table>` render can reference the same row without
  duplication.
-->
{#snippet lotTableHead()}
  <tr>
    <th>{$LL.dashboard.sku()}</th>
    <th>{$LL.dashboard.description()}</th>
    <th>{$LL.dashboard.store()} / {$LL.dashboard.location()}</th>
    <th>{$LL.dashboard.qty()}</th>
    <th>{$LL.dashboard.expiryDate()}</th>
    <th>{$LL.dashboard.daysLeft()}</th>
    <th>{$LL.dashboard.urgencyLabel()}</th>
    <th>{$LL.dashboard.batch()}</th>
    <th>{$LL.common.actions()}</th>
  </tr>
{/snippet}

<!--
  Tabs panel snippets for the lot-detail modal. Hoisted to the component
  scope so the `items={[…]}` array can reference them by name; Svelte 5
  hoists `{#snippet}` declarations to the top of the component, which
  makes this forward-reference safe.

<!-- Dashboard layout -->
<div class="dashboard page-shell">

  <!-- ── Header ─────────────────────────────────────────────────────────── -->
  <header class="dash-header">
    <div class="dash-title-row page-shell-header">
      <div class="dash-heading">
        <p class="page-shell-eyebrow">
          {$LL.dashboard.pageTitle()} · {selectedStoreId ? (stores.find((s) => s.id === selectedStoreId)?.name ?? $LL.dashboard.store()) : $LL.dashboard.allStores()}
        </p>
        <h2 class="page-shell-title">{$LL.dashboard.pageTitle()}</h2>
        <p class="page-shell-subtitle dash-subtitle">
          {$LL.dashboard.urgencyCard.expired()}: {counts.expired} · {$LL.dashboard.urgencyCard.today()}: {counts.today} · {$LL.dashboard.urgencyCard.alertWindow()}: {counts.alert_window} · {$LL.dashboard.urgencyCard.next30Days()}: {counts.next_30_days}
        </p>
      </div>
      <div class="dash-title-actions page-shell-actions">
        <Tooltip text={$LL.dashboard.actions.exportCsvTitle()} position="bottom">
          <Button
            variant="secondary"
            size="sm"
            onclick={exportReport}
            disabled={exporting}
            loading={exporting}
          >
            {exporting ? $LL.dashboard.actions.exporting() : $LL.dashboard.actions.exportCsv()}
          </Button>
        </Tooltip>

        {#if selectedStoreId}
          <span class="store-chip">
            {stores.find((s) => s.id === selectedStoreId)?.name ?? $LL.dashboard.store()}
            <Tooltip text={$LL.dashboard.clearStoreFilter()} position="left">
              <Button
                variant="ghost"
                size="xs"
                onclick={clearStoreFilter}
                aria-label={$LL.dashboard.clearStoreFilter()}
              >
                {#snippet iconStart()}
                  <Icon name="x-mark" size="xs" />
                {/snippet}
              </Button>
            </Tooltip>
          </span>
        {:else}
          <span class="store-chip store-chip-all">{$LL.dashboard.allStores()}</span>
        {/if}
      </div>
    </div>
  </header>

  <!-- Unit audit banner (appears when unrecognized units exist) -->
  {#if !showUnitReview}
    <UnitReviewBanner
      onReview={() => {
        showUnitReview = true;
      }}
    />
  {:else}
    <UnitReviewPage onDone={() => {
      showUnitReview = false;
      loadDashboard();
    }} />
  {/if}

  <!-- Always-visible scan/search input + store / location / category filters -->
  <div class="dash-toolbar">
    <div class="scan-row">
      <ScanSearchBox
        placeholder={$LL.scan.placeholder()}
        onFound={handleScanFound}
        onNotFound={handleScanNotFound}
      />
    </div>

    <div class="filter-row">
      <label class="filter-row-label">
        <span class="filter-label-text">{$LL.dashboard.store()}:</span>
        <Listbox
          value={storeFilterValue}
          options={storeFilterOptions}
          size="sm"
          aria-label={$LL.dashboard.store()}
          onchange={onStoreFilterChange}
        />
      </label>

      {#if selectedStoreId && locations.length > 0}
        <label class="filter-row-label">
          <span class="filter-label-text">{$LL.dashboard.location()}:</span>
          <Listbox
            value={locationFilterValue}
            options={locationFilterOptions}
            size="sm"
            aria-label={$LL.dashboard.location()}
            onchange={onLocationFilterChange}
          />
        </label>
      {/if}

      <div class="filter-row-label filter-category">
        <span class="filter-label-text">{$LL.dashboard.category()}:</span>
        <CategoryPicker
          bind:value={categoryIds}
          {categories}
          includeUncategorized={true}
        />
      </div>
    </div>
  </div>

  <!-- ── Urgency cards ────────────────────────────────────────────────────── -->
  <section
    class="stats dash-urgency"
    aria-label={$LL.dashboard.aria.urgencySummary()}
  >
    <div class="stat urgency-expired">
      <div class="stat-figure" aria-hidden="true">
        <span class="urgency-dot"></span>
      </div>
      <div class="stat-title">{$LL.dashboard.urgencyCard.expired()}</div>
      <div class="stat-value">{counts.expired}</div>
    </div>
    <div class="stat urgency-today">
      <div class="stat-figure" aria-hidden="true">
        <span class="urgency-dot"></span>
      </div>
      <div class="stat-title">{$LL.dashboard.urgencyCard.today()}</div>
      <div class="stat-value">{counts.today}</div>
    </div>
    <div class="stat urgency-alert">
      <div class="stat-figure" aria-hidden="true">
        <span class="urgency-dot"></span>
      </div>
      <div class="stat-title">{$LL.dashboard.urgencyCard.alertWindow()}</div>
      <div class="stat-value">{counts.alert_window}</div>
    </div>
    <div class="stat urgency-next">
      <div class="stat-figure" aria-hidden="true">
        <span class="urgency-dot"></span>
      </div>
      <div class="stat-title">{$LL.dashboard.urgencyCard.next30Days()}</div>
      <div class="stat-value">{counts.next_30_days}</div>
    </div>
  </section>

  <!-- ── Quick filters ───────────────────────────────────────────────────── -->
  <div class="quick-filters" role="group" aria-label={$LL.dashboard.aria.quickFilters()}>
    {#each PRESET_ORDER as preset}
      {@const isActive = activePreset === preset}
      <button
        type="button"
        class="btn btn-ghost btn-sm preset-chip motion-reduce:transition-none"
        class:btn-active={isActive}
        class:preset-active={isActive}
        aria-pressed={isActive}
        onclick={() => (activePreset = preset)}
      >
        {$LL.dashboard.presets[PRESET_LABELS[preset] as keyof typeof $LL.dashboard.presets]()}
      </button>
    {/each}
  </div>

  <!-- ── Error alert ────────────────────────────────────────────────────── -->
  {#if errorMsg}
    <Alert
      variant="error"
      dismissible
      dismissLabel={$LL.common.dismiss()}
      ondismiss={() => (errorMsg = "")}
    >
      {errorMsg}
    </Alert>
  {/if}

  <!-- ── Lot queue ──────────────────────────────────────────────────────── -->
  {#if loading}
    <div
      class="queue-card surface-card"
      role="region"
      aria-label={$LL.dashboard.aria.lotTable()}
      aria-busy="true"
    >
      <Table zebra stickyHeader scrollable aria-label={$LL.dashboard.aria.lotTable()}>
        {#snippet head()}
          {@render lotTableHead()}
        {/snippet}
        {#snippet loading()}
          <tr>
            <td colspan="9" class="p-4 text-center">
              <LoadingState variant="text" label={$LL.common.loading()} />
            </td>
          </tr>
        {/snippet}
      </Table>
    </div>
  {:else if lots.length === 0}
    <div class="queue-card surface-card queue-empty">
      <EmptyState
        title={$LL.dashboard.emptyState.title()}
        body={$LL.dashboard.emptyState.subtitle()}
        icon="inbox"
      >
        {#snippet actions()}
          <Button variant="link" onclick={clearAllFilters}>
            {$LL.dashboard.actions.clearFilters()}
          </Button>
        {/snippet}
      </EmptyState>
    </div>
  {:else}
    <div class="queue-card surface-card">
      <Table zebra stickyHeader scrollable aria-label={$LL.dashboard.aria.lotTable()}>
        {#snippet head()}
          {@render lotTableHead()}
        {/snippet}
        {#snippet body()}
          {#each lots as lot (lot.lot_id)}
            <tr class:row-expired={lot.urgency === "expired"} class:row-today={lot.urgency === "today"}>
              <td class="cell-sku">{lot.sku}</td>
              <td class="cell-desc">{lot.description}</td>
              <td class="cell-store">
                {lot.store_name}
                {#if lot.location_name}
                  <span class="loc-name">/ {lot.location_name}</span>
                {/if}
              </td>
              <td class="cell-qty num">{lot.quantity} {getUnitDisplayName(lot)}</td>
              <td class="cell-date num">{formatDate(lot.expiry_date)}</td>
              <td class="cell-days num" class:days-negative={lot.days_remaining < 0}>
                {lot.days_remaining >= 0 ? lot.days_remaining : $LL.pdf.daysAgo({ n: Math.abs(lot.days_remaining) })}
              </td>
              <td>
                <Badge urgency={toBadgeUrgency(lot.urgency)} size="sm" dot>
                  {urgencyLabel(lot.urgency)}
                </Badge>
              </td>
              <td class="cell-batch">{lot.batch_code ?? "—"}</td>
              <td class="cell-actions">
                <div class="cell-actions-wrap">
                  <Tooltip text={$LL.dashboard.viewProductAndMovements()} position="left">
                    <Button
                      variant="primary"
                      size="sm"
                      onclick={() => viewProduct(lot, lot.lot_id)}
                      aria-label={$LL.dashboard.viewProductAndMovements()}
                    >
                      {#snippet iconStart()}
                        <Icon name="arrow-down-tray" size="sm" />
                      {/snippet}
                    </Button>
                  </Tooltip>
                  <Tooltip text={$LL.dashboard.openInScanner()} position="left">
                    <Button
                      variant="secondary"
                      size="sm"
                      onclick={() => openInScanner(lot)}
                      aria-label={$LL.dashboard.openInScanner()}
                    >
                      {#snippet iconStart()}
                        <Icon name="arrow-right-on-rectangle" size="sm" />
                      {/snippet}
                    </Button>
                  </Tooltip>
                </div>
              </td>
            </tr>
          {/each}
        {/snippet}
      </Table>
    </div>
  {/if}
</div>

<!-- ── Product detail modal ──────────────────────────────────────────────── -->
<Modal
  bind:open={showProductDetail}
  size="wide"
  showClose
  closeLabel={$LL.lotMovements.modal.close()}
  aria-label={$LL.dashboard.aria.productDetail()}
  oncancel={closeProductDetail}
  onclose={closeProductDetail}
>
  {#snippet children()}
    <header class="dialog-header">
      <div class="dialog-heading">
        <p class="dialog-eyebrow">{$LL.dashboard.detail()}</p>
        <h3>{$LL.products.pageTitle()}</h3>
      </div>
    </header>

    <div class="dialog-body">
      {#if detailLoading}
        <p class="dialog-loading">{$LL.common.loadingWithDots()}</p>
      {:else if detailProduct}
        <dl class="detail-grid">
          <dt>{$LL.dashboard.sku()}</dt><dd>{detailProduct.product.sku}</dd>
          <dt>{$LL.dashboard.description()}</dt><dd>{detailProduct.product.description}</dd>
          <dt>{$LL.dashboard.category()}</dt><dd>{detailProduct.categories.length > 0 ? detailProduct.categories.map(c => c.name).join(", ") : "—"}</dd>
          <dt>{$LL.dashboard.unit()}</dt><dd>{detailProduct.product.default_unit ?? "—"}</dd>
          <dt>{$LL.dashboard.alertDaysBefore()}</dt><dd>{detailProduct.product.default_alert_days_before}</dd>
          <dt>{$LL.dashboard.status()}</dt>
          <dd>
            {#if lifecycleOf(detailProduct.product) === "retired"}
              <span class="lifecycle-badge-retired">{$LL.products.lifecycleRetired()}</span>
            {:else if lifecycleOf(detailProduct.product) === "archived"}
              <span class="lifecycle-badge-archived">{$LL.products.lifecycleArchived()}</span>
            {:else}
              <span class="lifecycle-badge-active">{$LL.products.lifecycleActive()}</span>
            {/if}
          </dd>
          {#if detailProduct.barcodes.length > 0}
            <dt>{$LL.dashboard.barcode()}</dt>
            <dd>
              {#each detailProduct.barcodes as bc}
                <span class="barcode-chip" class:primary={bc.is_primary}>
                  {bc.barcode}{bc.is_primary ? " ★" : ""}
                </span>
              {/each}
            </dd>
          {/if}
        </dl>

        <!-- ── Expiry lots + per-lot movement history ───────────────────── -->
        <section class="lots-section surface-card" aria-label={$LL.dashboard.aria.expiryLots()}>
          <div class="lots-section-header">
            <h4>{$LL.dashboard.expiryLots()}</h4>
            {#if detailLotsLoading}
              <span class="lots-loading-hint">{$LL.dashboard.loading()}</span>
            {:else}
              <span class="lots-count">
                {$LL.dashboard.emptyState.lots({ n: detailLots.length })}
              </span>
            {/if}
          </div>

          {#if !detailLotsLoading && detailLots.length === 0}
            <p class="empty-hint">
              {$LL.dashboard.emptyState.noExpiryLots()}
            </p>
          {:else if detailLots.length > 0}
            <ul class="lot-picker" role="listbox" aria-label={$LL.dashboard.aria.productExpiryLots()}>
              {#each detailLots as lot (lot.id)}
                <li>
                  <button
                    type="button"
                    class="lot-picker-item"
                    class:active={detailSelectedLotId === lot.id}
                    class:lot-status-inactive={lot.status !== "active"}
                    onclick={() => (detailSelectedLotId = lot.id)}
                    aria-pressed={detailSelectedLotId === lot.id}
                  >
                    <span class="lot-picker-qty">
                      {lot.quantity} {lot.unit}
                    </span>
                    <span class="lot-picker-date">
                      Exp {formatDate(lot.expiry_date)}
                    </span>
                    {#if lot.batch_code}
                      <span class="lot-picker-batch">{lot.batch_code}</span>
                    {/if}
                    <Badge
                      semantic={toLotStatusSemantic(lot.status)}
                      size="sm"
                      dot
                    >
                      {lotStatusLabel(lot.status)}
                    </Badge>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}

          {#if detailSelectedLot}
            <div class="lot-panel-wrap">
              <Button
                variant="secondary"
                size="sm"
                onclick={openSelectedLotInScanner}
              >
                {#snippet iconStart()}
                  <Icon name="arrow-right-on-rectangle" size="sm" />
                {/snippet}
                {$LL.dashboard.openInScanner()}
              </Button>
            </div>
          {/if}
        </section>
      {/if}
    </div>
  {/snippet}
</Modal>



<!-- ── Quick-create product modal ────────────────────────────────────────── -->
<Modal
  bind:open={showQuickCreate}
  size="wide"
  showClose
  closeLabel={$LL.lotMovements.modal.close()}
  aria-label={$LL.dashboard.aria.quickProductCreate()}
  oncancel={() => (showQuickCreate = false)}
  onclose={() => (showQuickCreate = false)}
>
  {#snippet children()}
    <header class="dialog-header">
      <div class="dialog-heading">
        <p class="dialog-eyebrow">{$LL.dashboard.pageTitle()}</p>
        <h3>{$LL.products.createProduct()}</h3>
      </div>
    </header>

    <div class="dialog-body">
      <p class="scan-hint">
        {$LL.scan.noMatch()}
      </p>
      {#await listCategories() then cats}
        <ProductForm
          mode="create"
          initial={null}
          categories={cats}
          prefillUpc={quickCreateScannedValue}
          onSaved={onQuickCreateSaved}
          onCancel={() => (showQuickCreate = false)}
          onCategoryCreated={(c) => { categories = [...categories, c]; }}
        />
      {/await}
    </div>
  {/snippet}
</Modal>

<style>
  /* ── Layout ────────────────────────────────────────────────────────────── */
  .dashboard {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
  }

  /* ── Header ────────────────────────────────────────────────────────────── */
  .dash-header {
    display: flex;
    flex-direction: column;
  }

  .dash-title-row {
    margin-bottom: 0;
    align-items: flex-end;
  }

  .dash-heading {
    min-width: 0;
  }

  .dash-subtitle {
    font-variant-numeric: tabular-nums;
  }

  .dash-title-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  .store-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-height: 32px;
    padding: 2px 5px 2px 10px;
    border: 1px solid color-mix(in oklch, var(--color-primary) 30%, transparent);
    border-radius: 9999px;
    background: var(--app-soft-primary);
    color: var(--color-base-content);
    font-size: 0.75rem;
    font-weight: 600;
    line-height: 1.2;
  }

  .store-chip :global(.btn) {
    width: 22px;
    height: 22px;
    min-height: 22px;
    padding: 0;
  }

  .store-chip-all {
    padding: 2px 10px;
    border-color: var(--color-base-300);
    background: var(--color-base-200);
    color: var(--app-muted-65);
  }

  /* ── Scan + filter toolbar ────────────────────────────────────────────── */
  .dash-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px 14px;
  }

  .scan-row {
    flex: 1 1 300px;
    min-width: 230px;
    max-width: 520px;
  }

  .filter-row {
    display: flex;
    flex: 2 1 480px;
    min-width: 0;
    align-items: flex-end;
    flex-wrap: wrap;
    gap: 10px 12px;
  }

  .filter-row-label {
    display: flex;
    flex: 1 1 170px;
    flex-direction: column;
    gap: 4px;
    min-width: 150px;
    max-width: 230px;
    color: var(--app-muted);
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.05em;
    line-height: 1.2;
    text-transform: uppercase;
  }

  .filter-label-text {
    line-height: 1.2;
  }

  .filter-category {
    flex: 1 1 220px;
    min-width: 190px;
    max-width: 280px;
  }

  .filter-category :global(.cp-root) {
    width: 100%;
    font-size: 0.8125rem;
  }

  .filter-category :global(.cp-trigger) {
    min-height: 38px;
    padding: 8px 10px;
    border-color: var(--app-field-line);
    border-radius: var(--radius-field);
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .filter-category :global(.cp-trigger:focus-within),
  .filter-category :global(.cp-root.cp-open .cp-trigger) {
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  .filter-category :global(.cp-trigger input) {
    font-size: 0.8125rem;
  }

  .filter-category :global(.cp-trigger input::placeholder) {
    color: var(--app-muted-65);
    opacity: 1;
  }

  /* ── Urgency summary ──────────────────────────────────────────────────── */
  .dash-urgency {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 10px;
    width: 100%;
    overflow: visible;
    border-radius: 0;
  }

  .dash-urgency .stat {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    padding: 12px 14px 12px 16px;
    overflow: hidden;
    border: 1px solid var(--color-base-300);
    border-left: 4px solid var(--urgency-color);
    border-radius: var(--radius-box);
    background: linear-gradient(
      135deg,
      var(--urgency-soft),
      var(--color-base-100) 72%
    );
    box-shadow: var(--app-shadow-card);
  }

  .urgency-expired {
    --urgency-color: var(--color-error);
    --urgency-soft: var(--app-soft-error);
  }

  .urgency-today {
    --urgency-color: var(--color-warning);
    --urgency-soft: var(--app-soft-warning);
  }

  .urgency-alert {
    --urgency-color: var(--color-info);
    --urgency-soft: var(--app-soft-info);
  }

  .urgency-next {
    --urgency-color: var(--color-success);
    --urgency-soft: var(--app-soft-success);
  }

  .dash-urgency .stat-figure {
    position: absolute;
    top: 13px;
    right: 13px;
    display: inline-flex;
    place-self: auto;
    grid-row: auto;
    grid-column: auto;
  }

  .urgency-dot {
    width: 10px;
    height: 10px;
    border-radius: 9999px;
    background: var(--urgency-color);
    box-shadow: 0 0 0 4px color-mix(in oklch, var(--urgency-color) 18%, transparent);
  }

  .dash-urgency .stat-title {
    color: var(--app-muted-65);
    font-size: 0.75rem;
    font-weight: 600;
    white-space: normal;
  }

  .dash-urgency .stat-value {
    color: var(--color-base-content);
    font-size: 1.5rem;
    font-weight: 700;
    line-height: 1.15;
    font-variant-numeric: tabular-nums;
  }

  /* ── Quick filters ────────────────────────────────────────────────────── */
  .quick-filters {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    width: fit-content;
    max-width: 100%;
    padding: 3px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-200);
  }

  .quick-filters .preset-chip {
    height: 30px;
    min-height: 30px;
    padding: 0 10px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--app-muted-65);
    font-size: 0.75rem;
    font-weight: 600;
    box-shadow: none;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .quick-filters .preset-chip:hover {
    background: var(--color-base-100);
    color: var(--color-base-content);
  }

  .quick-filters .preset-chip.preset-active,
  .quick-filters .preset-chip.btn-active {
    background: var(--color-base-100);
    border-color: var(--color-base-300);
    color: var(--color-primary);
    box-shadow: var(--app-shadow-card);
  }

  /* ── Queue card + table ───────────────────────────────────────────────── */
  .queue-card {
    min-width: 0;
    overflow: hidden;
  }

  .queue-card :global(.overflow-x-auto) {
    background: var(--color-base-100);
  }

  /* The expiry table needs more width than the shared 1200px page-shell
     cap so every column, the Actions header, and both row controls fit at
     desktop widths. Keep this Dashboard-scoped cap stable across loading,
     empty, and populated states so the layout does not shift; narrower
     windows keep the table's local horizontal scroll. */
  .dashboard.page-shell {
    max-width: 1440px;
  }

  .queue-card :global(.cx-table) {
    width: 100%;
    margin: 0;
  }

  .queue-card :global(thead th) {
    padding: 10px 12px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-200);
    color: var(--app-muted-65);
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    white-space: nowrap;
  }

  .queue-card :global(tbody td) {
    padding: 10px 12px;
    font-size: 0.8125rem;
    vertical-align: middle;
  }

  .queue-card :global(tbody tr:last-child td) {
    border-bottom: 0;
  }

  .queue-card :global(tbody tr:hover td) {
    background: var(--color-base-200);
  }

  .cell-sku {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.78rem;
    color: var(--app-muted-65);
  }

  .cell-desc {
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cell-store {
    white-space: nowrap;
  }

  .loc-name {
    color: var(--app-muted);
    font-size: 0.75rem;
  }

  .cell-qty,
  .cell-date {
    white-space: nowrap;
  }

  .cell-days {
    white-space: nowrap;
    font-weight: 600;
  }

  .days-negative {
    color: var(--app-error-text);
  }

  .cell-batch {
    color: var(--app-muted-65);
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.75rem;
  }

  .cell-actions {
    white-space: nowrap;
  }

  .cell-actions-wrap {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  /* Force the lot table to keep its readable columns on narrow widths.
     The shared Table primitive already wraps the table in
     overflow-x-auto when scrollable, but DaisyUI .table defaults to
     width 100%, which lets the columns compress inside the scroll
     container. A min-width on the table makes the wrapper scroll
     horizontally instead of squeezing urgency/status text. */
  .dashboard :global(table) {
    min-width: 900px;
  }

  .row-expired td {
    background: color-mix(in oklch, var(--color-error) 6%, var(--color-base-100));
  }

  .row-expired td:first-child {
    box-shadow: inset 4px 0 0 var(--color-error);
  }

  .row-expired:hover td {
    background: color-mix(in oklch, var(--color-error) 12%, var(--color-base-100));
  }

  .row-today td {
    background: color-mix(in oklch, var(--color-warning) 10%, var(--color-base-100));
  }

  .row-today td:first-child {
    box-shadow: inset 4px 0 0 var(--color-warning);
  }

  .row-today:hover td {
    background: color-mix(in oklch, var(--color-warning) 16%, var(--color-base-100));
  }

  /* ── Modal content (detail surface feel) ─────────────────────────────── */
  .dialog-header {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    margin-bottom: 14px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--app-line);
  }

  .dialog-heading {
    min-width: 0;
  }

  .dialog-eyebrow {
    margin: 0 0 2px;
    color: var(--app-muted);
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  .dialog-header h3 {
    margin: 0;
    color: var(--color-base-content);
    font-size: 1.125rem;
    font-weight: 700;
    line-height: 1.3;
  }

  .dialog-body {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .scan-hint {
    margin: 0;
    padding: 10px 12px;
    border: 1px solid var(--color-base-300);
    border-left: 4px solid var(--color-info);
    border-radius: var(--radius-field);
    background: var(--app-soft-info);
    color: var(--color-base-content);
    font-size: 0.8125rem;
    line-height: 1.45;
  }

  .dialog-loading {
    margin: 0;
    padding: 14px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-200);
    color: var(--app-muted);
    font-size: 0.8125rem;
  }

  /* ── Detail facts card ─────────────────────────────────────────────────── */
  .detail-grid {
    display: grid;
    grid-template-columns: minmax(130px, auto) minmax(0, 1fr);
    gap: 8px 16px;
    margin: 0;
    padding: 14px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
    align-items: baseline;
  }

  .detail-grid dt {
    color: var(--app-muted);
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .detail-grid dd {
    margin: 0;
    color: var(--color-base-content);
    font-size: 0.8125rem;
    overflow-wrap: anywhere;
  }

  .barcode-chip {
    display: inline-block;
    margin: 2px 4px 2px 0;
    padding: 3px 8px;
    border: 1px solid var(--color-base-300);
    border-radius: 6px;
    background: var(--color-base-200);
    color: var(--color-base-content);
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.6875rem;
  }

  .barcode-chip.primary {
    border-color: color-mix(in oklch, var(--color-primary) 35%, transparent);
    background: var(--app-soft-primary);
    color: var(--color-base-content);
    font-weight: 600;
  }

  /* ── Product detail: expiry lots picker ──────────────────────────────── */
  .lots-section {
    display: flex;
    flex-direction: column;
    gap: 0;
    margin: 0;
    padding: 0;
    overflow: hidden;
  }

  .lots-section-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 14px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-200);
  }

  .lots-section-header h4 {
    margin: 0;
    color: var(--color-base-content);
    font-size: 0.875rem;
    font-weight: 700;
  }

  .lots-loading-hint,
  .lots-count {
    color: var(--app-muted);
    font-size: 0.75rem;
  }

  .empty-hint {
    margin: 0;
    padding: 14px;
    color: var(--app-muted);
    font-size: 0.8125rem;
  }

  .lot-picker {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 220px;
    margin: 0;
    padding: 10px 12px;
    overflow-y: auto;
    list-style: none;
  }

  .lot-picker-item {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--color-base-300);
    border-radius: 6px;
    background: var(--color-base-100);
    color: var(--color-base-content);
    font-family: inherit;
    font-size: 0.8125rem;
    text-align: left;
    cursor: pointer;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .lot-picker-item:hover {
    background: var(--color-base-200);
  }

  .lot-picker-item.active {
    border-color: var(--color-primary);
    background: var(--app-soft-primary);
    box-shadow: inset 4px 0 0 var(--color-primary);
  }

  .lot-picker-item.lot-status-inactive {
    opacity: 0.68;
  }

  .lot-picker-item :global(.cx-badge) {
    margin-left: auto;
  }

  .lot-picker-qty {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.78rem;
    font-weight: 700;
  }

  .lot-picker-date {
    color: var(--app-muted);
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }

  .lot-picker-batch {
    padding: 1px 6px;
    border: 1px solid var(--color-base-300);
    border-radius: 4px;
    background: var(--color-base-200);
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.6875rem;
  }

  .lot-panel-wrap {
    padding: 10px 12px;
    border-top: 1px solid var(--color-base-300);
    background: var(--color-base-100);
  }

  /* ── Lifecycle badges in product modal ────────────────────────────────── */
  .lifecycle-badge-retired,
  .lifecycle-badge-archived,
  .lifecycle-badge-active {
    display: inline-flex;
    align-items: center;
    padding: 3px 8px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-selector);
    font-size: 0.6875rem;
    font-weight: 600;
    line-height: 1;
  }

  .lifecycle-badge-retired {
    border-color: color-mix(in oklch, var(--color-warning) 45%, transparent);
    background: var(--app-soft-warning);
    color: var(--color-base-content);
  }

  .lifecycle-badge-archived {
    background: var(--color-base-200);
    color: var(--app-muted-65);
  }

  .lifecycle-badge-active {
    border-color: color-mix(in oklch, var(--color-success) 45%, transparent);
    background: var(--app-soft-success);
    color: var(--color-base-content);
  }
</style>
