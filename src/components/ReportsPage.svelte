<!--
  ReportsPage.svelte — reports configurator + preview.

  Visual slice for the unified Caduxo artboard (design/caduxo-next/04):
  page header rhythm, numbered surface-card sections, responsive four-card
  report picker, three-column filter grid, metadata card, tinted result
  table and soft semantic urgency pills. Every production data source,
  filter binding, date picker, category picker, preview/export IPC call,
  error/success/empty/loading state and localized string is preserved.

  Existing shared primitives used:
    - Listbox.svelte for store / location / urgency closed-choice filters.
    - DatePicker.svelte for the From/To ISO date inputs.
    - CategoryPicker.svelte for multi-select categories (incl. uncategorized).
    - Button.svelte for preview / edit-filters / export-PDF actions.
    - Alert.svelte for error + export-success banners.
    - Table.svelte for the post-filter preview rows; numeric cells use `num`.
    - EmptyState.svelte when no lots match the active filters.
    - Badge.svelte for the urgency pills (semantic soft/solid tones).
-->
<script lang="ts">
  import { onMount } from "svelte";
  import DatePicker from "./DatePicker.svelte";
  import Listbox from "./ui/Listbox.svelte";
  import Button from "./ui/Button.svelte";
  import Alert from "./ui/Alert.svelte";
  import Table from "./ui/Table.svelte";
  import EmptyState from "./ui/EmptyState.svelte";
  import Icon from "./ui/Icon.svelte";
  import Badge from "./ui/Badge.svelte";
  import {
    previewReport,
    exportReportPdfWithDialog,
    type ReportData,
    type ReportFilters,
    type ReportMetadata,
    type ReportRequest,
    type ReportType,
  } from "../lib/reports.js";
  import {
    listUnitDefinitions,
    type UnitDefinitionResponse,
  } from "../lib/unit_definitions.js";
  import {
    listCategories,
    type CategoryResponse,
  } from "../lib/products.js";
  import { UNCATEGORIZED_SENTINEL } from "../lib/categories.js";
  import CategoryPicker from "./inputs/CategoryPicker.svelte";
  import {
    listStores,
    listStoreLocations,
    type StoreResponse,
    type StoreLocationResponse,
  } from "../lib/stores.js";
  import { locale } from "../i18n/locale.svelte.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";

  // ─── View state ──────────────────────────────────────────────────────────

  type View = "configure" | "preview";
  let view: View = "configure";

  let selectedReportType: ReportType = "expired";
  // Backing state for the Listbox primitive. The first option in each
  // option list is the "All …" entry with value="" so a `null` store /
  // location / urgency is represented as an empty string. We translate
  // back to `null` at the submit boundary.
  let storeId: string = "";
  let locationId: string = "";
  let categoryIds: string[] = [];
  let urgency: string = "";
  function todayIso(): string {
    const d = new Date();
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  }

  let dateFrom: string = "";
  let dateTo: string = "";

  let stores: StoreResponse[] = [];
  let locations: StoreLocationResponse[] = [];
  let categories: CategoryResponse[] = [];

  let preview: ReportData | null = null;
  let loading = false;
  let exporting = false;
  let errorMsg = "";
  let successMsg = "";

  /** Unit catalog for display-name resolution. */
  let unitCatalog: UnitDefinitionResponse[] = [];

  // ─── Report type options ─────────────────────────────────────────────────

  $: REPORT_TYPES = [
    {
      value: "in_alert_window" as ReportType,
      label: $LL.reports.reportTypes.inAlertWindow(),
      description: $LL.reports.reportTypes.inAlertWindowDesc(),
    },
    {
      value: "expired" as ReportType,
      label: $LL.reports.reportTypes.expired(),
      description: $LL.reports.reportTypes.expiredDesc(),
    },
    {
      value: "next_30_days" as ReportType,
      label: $LL.reports.reportTypes.next30Days(),
      description: $LL.reports.reportTypes.next30DaysDesc(),
    },
    {
      value: "custom" as ReportType,
      label: $LL.reports.reportTypes.custom(),
      description: $LL.reports.reportTypes.customDesc(),
    },
  ];

  $: URGENCY_OPTIONS = [
    { value: "", label: $LL.reports.urgencyOptions.all() },
    { value: "expired", label: $LL.reports.urgencyOptions.expired() },
    { value: "today", label: $LL.reports.urgencyOptions.today() },
    { value: "alert_window", label: $LL.reports.urgencyOptions.alertWindow() },
    { value: "next_30_days", label: $LL.reports.urgencyOptions.next30Days() },
    { value: "future", label: $LL.reports.urgencyOptions.future() },
  ];

  // ─── Derived select option lists ─────────────────────────────────────────

  $: storeOptions = [
    { value: "", label: $LL.dashboard.allStores() },
    ...stores.map((s) => ({ value: s.id, label: s.name })),
  ];

  $: locationOptions = [
    { value: "", label: $LL.dashboard.allLocations() },
    ...locations.map((loc) => ({ value: loc.id, label: loc.name })),
  ];

  // ─── Lifecycle ───────────────────────────────────────────────────────────

  onMount(async () => {
    try {
      const [storeList, categoryList] = await Promise.all([
        listStores().catch(() => []),
        listCategories().catch(() => []),
      ]);
      stores = storeList;
      categories = categoryList;
      unitCatalog = await listUnitDefinitions().catch(() => []);
    } catch (e: unknown) {
      errorMsg = humanizeError(e);
    }
  });

  function getUnitDisplayName(lot: ReportData["lots"][number]): string {
    if (lot.default_unit_id && lot.default_unit_id !== "") {
      const match = unitCatalog.find((u) => u.id === lot.default_unit_id);
      if (match) return match.display_name;
    }
    return lot.unit;
  }

  // When the store selection changes, refresh the location list. Empty
  // store id means "all stores" so we drop the location filter.
  $: if (storeId) {
    loadLocations(storeId);
  } else {
    locations = [];
    locationId = "";
  }

  async function loadLocations(forStoreId: string) {
    try {
      locations = await listStoreLocations(forStoreId);
      // Drop the previous location id if it belonged to a different store.
      if (locationId && !locations.find((l) => l.id === locationId)) {
        locationId = "";
      }
    } catch {
      locations = [];
      locationId = "";
    }
  }

  // ─── Preview ─────────────────────────────────────────────────────────────

  function buildFilters(): ReportFilters | null {
    const filters: ReportFilters = {
      store_id: storeId || null,
      location_id: locationId || null,
      category_ids: categoryIds.length > 0 ? categoryIds : null,
      urgency: selectedReportType === "custom" ? (urgency || null) : null,
      date_from: dateFrom.trim() || null,
      date_to: dateTo.trim() || null,
    };
    const allEmpty =
      !filters.store_id &&
      !filters.location_id &&
      !(filters.category_ids && filters.category_ids.length > 0) &&
      !filters.urgency &&
      !filters.date_from &&
      !filters.date_to;
    return allEmpty ? null : filters;
  }

  async function runPreview() {
    errorMsg = "";
    successMsg = "";
    loading = true;
    preview = null;
    try {
      const request: ReportRequest = {
        kind: selectedReportType,
        filters: buildFilters(),
      };
      preview = await previewReport(request, locale.current);
      view = "preview";
    } catch (e: unknown) {
      errorMsg = humanizeError(e);
    } finally {
      loading = false;
    }
  }

  async function exportPdf() {
    if (!preview) return;
    errorMsg = "";
    successMsg = "";
    exporting = true;
    try {
      const request: ReportRequest = {
        kind: selectedReportType,
        filters: buildFilters(),
      };
      const result = await exportReportPdfWithDialog(request, locale.current);
      if (result) {
        // Pluralization is handled by typesafe-i18n's inline plural
        // parts inside `reports.exportSuccess`, so we just hand over the
        // numeric counts — no caller-composed singular/plural words.
        successMsg = $LL.reports.exportSuccess({
          rows: result.rows_written,
          pages: result.page_count,
        });
        setTimeout(() => (successMsg = ""), 5000);
      }
    } catch (e: unknown) {
      errorMsg = humanizeError(e);
    } finally {
      exporting = false;
    }
  }

  function backToConfigure() {
    view = "configure";
    errorMsg = "";
    successMsg = "";
  }

  // ─── Helpers ─────────────────────────────────────────────────────────────

  function formatDate(dateStr: string): string {
    // Delegate to the locale-aware typesafe-i18n `shortDate` formatter
    // exposed via `$LL.reports.table.shortDate`. Pass-through for empty
    // input so the table can render an empty cell without an error.
    if (!dateStr) return "";
    return $LL.reports.table.shortDate({ date: dateStr });
  }

  function formatQty(qty: number): string {
    if (qty === null || qty === undefined) return "";
    return $LL.reports.table.qtyFormatted({ qty });
  }

  function formatDays(days: number): string {
    if (days < 0) {
      return $LL.pdf.daysAgo({ n: Math.abs(days) });
    }
    return days.toString();
  }

  function urgencyLabel(u: string): string {
    switch (u) {
      case "expired": return $LL.dashboard.urgency.expired();
      case "today": return $LL.dashboard.urgency.today();
      case "alert_window": return $LL.dashboard.urgency.alertWindow();
      case "next_30_days": return $LL.dashboard.urgency.next30Days();
      default: return $LL.dashboard.urgency.future();
    }
  }

  function urgencyClass(u: string): string {
    switch (u) {
      case "expired": return "row-expired";
      case "today": return "row-today";
      case "alert_window": return "row-alert";
      case "next_30_days": return "row-soon";
      default: return "row-normal";
    }
  }

  function urgencySemantic(u: string): "error" | "warning" | "success" | "neutral" {
    switch (u) {
      case "expired":
      case "today":
        return "error";
      case "alert_window":
      case "next_30_days":
        return "warning";
      default:
        return "neutral";
    }
  }

  function formatGeneratedAt(rfc3339: string): string {
    if (!rfc3339) return "";
    if (rfc3339.length >= 16 && rfc3339[10] === "T") {
      const date = rfc3339.substring(0, 10);
      const time = rfc3339.substring(11, 19);
      return `${date} ${time}`;
    }
    return rfc3339;
  }

      function filterSummary(meta: ReportMetadata | null): string {
        if (!meta) return "";
        const f = meta.filters_used;
        const parts: string[] = [];
        const storePrefix = $LL.reports.filterSummary.store().replace("=", "");
        const locPrefix = $LL.reports.filterSummary.location().replace("=", "");
        const urgencyPrefix = $LL.reports.filterSummary.urgency().replace("=", "");
        const fromPrefix = $LL.reports.filterSummary.from().replace("=", "");
        const toPrefix = $LL.reports.filterSummary.to().replace("=", "");
        if (f.store_id) parts.push(`${storePrefix}=${f.store_id.slice(0, 8)}…`);
        if (f.location_id) parts.push(`${locPrefix}=${f.location_id.slice(0, 8)}…`);
        if (f.category_ids && f.category_ids.length > 0) {
          const n = f.category_ids.length;
          if (f.category_ids.includes(UNCATEGORIZED_SENTINEL)) {
            parts.push($LL.reports.filterSummary.categoriesUnc({ n }));
          } else {
            parts.push($LL.reports.filterSummary.categories({ n }));
          }
        }
        if (f.urgency) parts.push(`${urgencyPrefix}=${f.urgency}`);
        if (f.date_from) parts.push(`${fromPrefix}=${f.date_from}`);
        if (f.date_to) parts.push(`${toPrefix}=${f.date_to}`);
        return parts.length === 0 ? $LL.reports.table.noFilters() : parts.join(" · ");
      }

  function reportTypeLabel(t: ReportType): string {
    return REPORT_TYPES.find((r) => r.value === t)?.label ?? t;
  }
</script>

<div class="page page-shell reports-page">
  <header class="page-header page-shell-header">
    <div class="heading-copy">
      <p class="page-shell-eyebrow">{$LL.shell.navGroups.data()}</p>
      <h1 class="page-shell-title">{$LL.reports.pageTitle()}</h1>
    </div>
    {#if view === "preview" && preview}
      <div class="page-header-actions page-shell-actions">
        <Button variant="ghost" size="sm" onclick={backToConfigure}>
          {$LL.reports.actions.editFilters()}
        </Button>
        <Button
          variant="primary"
          size="sm"
          onclick={exportPdf}
          disabled={exporting || preview.lots.length === 0}
          loading={exporting}
        >
          {#snippet iconStart()}
            <Icon name="document-arrow-down" size="sm" />
          {/snippet}
          {exporting ? $LL.reports.actions.exporting() : $LL.reports.actions.exportPdf()}
        </Button>
      </div>
    {/if}
  </header>

  {#if errorMsg || successMsg}
    <div class="messages">
      {#if errorMsg}
        <Alert variant="error">{errorMsg}</Alert>
      {/if}
      {#if successMsg}
        <Alert variant="success" role="status">{successMsg}</Alert>
      {/if}
    </div>
  {/if}

  {#if view === "configure"}
    <!-- ── Configure view ─────────────────────────────────────────── -->
    <div class="reports-config">
      <section class="surface-card config-card" aria-labelledby="report-type-title">
        <h2 id="report-type-title" class="config-card-title">{$LL.reports.chooseReport()}</h2>
        <div class="report-types" role="group" aria-label={$LL.reports.chooseReport()}>
          {#each REPORT_TYPES as opt}
            <button
              type="button"
              class="report-type"
              class:selected={selectedReportType === opt.value}
              aria-pressed={selectedReportType === opt.value}
              on:click={() => (selectedReportType = opt.value)}
            >
              <span class="report-type-label">{opt.label}</span>
              <span class="report-type-desc">{opt.description}</span>
            </button>
          {/each}
        </div>
      </section>

      <section class="surface-card config-card" aria-labelledby="report-filters-title">
        <h2 id="report-filters-title" class="config-card-title">{$LL.reports.configureFilters()}</h2>
        <div class="report-filters-grid">
          <div class="report-filter-field">
            <label class="report-filter-label" for="reports-store">{$LL.dashboard.store()}</label>
            <Listbox
              bind:value={storeId}
              options={storeOptions}
              size="md"
              id="reports-store"
            />
          </div>

          <div
            class="report-filter-field"
            class:is-disabled={!storeId || locations.length === 0}
          >
            <label class="report-filter-label" for="reports-location">{$LL.dashboard.location()}</label>
            <Listbox
              bind:value={locationId}
              options={locationOptions}
              size="md"
              id="reports-location"
              disabled={!storeId || locations.length === 0}
            />
          </div>

          <div class="report-filter-field">
            <span class="report-filter-label">{$LL.dashboard.category()}</span>
            <CategoryPicker
              bind:value={categoryIds}
              {categories}
              includeUncategorized={true}
            />
          </div>

          <div
            class="report-filter-field"
            class:is-disabled={selectedReportType !== "custom"}
          >
            <label class="report-filter-label" for="reports-urgency">{$LL.reports.fields.urgency()}</label>
            <Listbox
              bind:value={urgency}
              options={URGENCY_OPTIONS}
              size="md"
              id="reports-urgency"
              disabled={selectedReportType !== "custom"}
            />
          </div>

          <div class="report-filter-field">
            <label class="report-filter-label" for="reports-date-from">{$LL.reports.fields.dateFrom()}</label>
            <DatePicker
              bind:value={dateFrom}
              id="reports-date-from"
              ariaLabel={$LL.reports.fields.dateFrom()}
              placeholder={$LL.reports.fields.datePlaceholder()}
              clearable={true}
              todayDate={todayIso()}
            />
          </div>

          <div class="report-filter-field">
            <label class="report-filter-label" for="reports-date-to">{$LL.reports.fields.dateTo()}</label>
            <DatePicker
              bind:value={dateTo}
              id="reports-date-to"
              ariaLabel={$LL.reports.fields.dateTo()}
              placeholder={$LL.reports.fields.datePlaceholder()}
              clearable={true}
              todayDate={todayIso()}
            />
          </div>
        </div>

        <div class="report-actions-row">
          <Button
            variant="primary"
            size="md"
            onclick={runPreview}
            disabled={loading}
            loading={loading}
          >
            {#snippet iconStart()}
              <Icon name="eye" size="sm" />
            {/snippet}
            {loading ? $LL.reports.actions.generating() : $LL.reports.actions.preview()}
          </Button>
        </div>
      </section>
    </div>
  {:else if preview}
    <!-- ── Preview view ────────────────────────────────────────────── -->
    <div class="reports-preview">
      <section class="surface-card report-meta-card" aria-labelledby="report-preview-title">
        <h2 id="report-preview-title">
          <span class="report-title-label">{reportTypeLabel(preview.metadata.report_type)}</span>
          <span class="report-title-desc">— {preview.metadata.description}</span>
        </h2>
        <dl class="report-meta-grid">
          <dt>{$LL.reports.table.generatedAt()}</dt>
          <dd>{formatGeneratedAt(preview.metadata.generated_at)}</dd>
          <dt>{$LL.reports.table.rows()}</dt>
          <dd><strong>{preview.metadata.row_count}</strong></dd>
          <dt>{$LL.reports.table.filters()}</dt>
          <dd class="report-meta-filters">{filterSummary(preview.metadata)}</dd>
        </dl>
      </section>

      {#if preview.lots.length === 0}
        <div class="surface-card report-empty-card">
          <EmptyState
            title={$LL.reports.emptyState.noRowsMatch()}
            body={$LL.reports.emptyState.adjustFilters()}
            icon="search"
          />
        </div>
      {:else}
        <section
          class="surface-card report-table-card"
          aria-label={$LL.reports.table.reportRows()}
        >
          <Table stickyHeader scrollable aria-label={$LL.reports.table.reportRows()}>
            {#snippet head()}
              <tr>
                <th>{$LL.reports.table.sku()}</th>
                <th>{$LL.reports.table.description()}</th>
                <th>{$LL.reports.table.storeLocation()}</th>
                <th class="num">{$LL.reports.table.qty()}</th>
                <th>{$LL.reports.table.expiry()}</th>
                <th class="num">{$LL.reports.table.days()}</th>
                <th>{$LL.reports.table.urgency()}</th>
                <th>{$LL.reports.table.batch()}</th>
              </tr>
            {/snippet}
            {#snippet body()}
              {#each preview!.lots as lot (lot.lot_id)}
                <tr class={urgencyClass(lot.urgency)} data-urgency={lot.urgency}>
                  <td class="cell-sku">{lot.sku}</td>
                  <td class="cell-desc">{lot.description}</td>
                  <td class="cell-store">
                    {lot.store_name}
                    {#if lot.location_name}
                      <span class="loc-name">/ {lot.location_name}</span>
                    {/if}
                  </td>
                  <td class="cell-qty num">{formatQty(lot.quantity)} {getUnitDisplayName(lot)}</td>
                  <td class="cell-date num">{formatDate(lot.expiry_date)}</td>
                  <td class="cell-days num">{formatDays(lot.days_remaining)}</td>
                  <td>
                    <Badge semantic={urgencySemantic(lot.urgency)} size="sm" dot>
                      {urgencyLabel(lot.urgency)}
                    </Badge>
                  </td>
                  <td class="cell-batch">{lot.batch_code ?? "—"}</td>
                </tr>
              {/each}
            {/snippet}
          </Table>
        </section>
      {/if}
    </div>
  {/if}
</div>

<style>
  .page {
    animation: page-in var(--duration-base) var(--ease-out-soft);
  }

  @keyframes page-in {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .page {
      animation: none;
    }
  }

  .heading-copy {
    min-width: 0;
  }

  .messages {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-bottom: 14px;
  }

  .reports-config,
  .reports-preview {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .config-card,
  .report-meta-card {
    padding: 16px;
  }

  .config-card-title {
    margin: 0;
    font-size: 0.9375rem;
    line-height: 1.35;
    font-weight: 700;
    color: var(--color-base-content);
  }

  /* ── Report type cards ─────────────────────────────────────────── */
  .report-types {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 10px;
    margin-top: 12px;
  }

  .report-type {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    min-width: 0;
    padding: 12px 14px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft);
  }

  .report-type:hover {
    background: var(--color-base-200);
  }

  .report-type:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: 2px;
  }

  .report-type.selected {
    border-color: var(--color-primary);
    background: var(--app-soft-primary);
    box-shadow: inset 0 0 0 1px var(--color-primary);
  }

  .report-type-label {
    font-size: 0.875rem;
    font-weight: 600;
    color: var(--color-base-content);
  }

  .report-type-desc {
    font-size: 0.75rem;
    line-height: 1.4;
    color: var(--app-muted);
  }

  /* ── Filters ───────────────────────────────────────────────────── */
  .report-filters-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px 14px;
    margin-top: 12px;
  }

  .report-filter-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .report-filter-label {
    font-size: 0.75rem;
    font-weight: 600;
    color: var(--color-base-content);
  }

  .report-filter-field.is-disabled .report-filter-label {
    color: var(--app-muted-65);
  }

  .report-filter-field :global(.lb-trigger:disabled) {
    opacity: 0.6;
    cursor: not-allowed;
    background: var(--color-base-200);
  }

  .report-filter-field :global(.dp-root),
  .report-filter-field :global(.cp-root) {
    width: 100%;
    min-width: 0;
  }

  .report-filter-field :global(.dp-trigger input[type="text"]) {
    width: 100%;
    min-height: 38px;
    border-color: var(--app-field-line);
    background: var(--color-base-100);
    color: var(--color-base-content);
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .report-filter-field :global(.dp-trigger input[type="text"]::placeholder) {
    color: var(--app-muted-65);
    opacity: 1;
  }

  .report-filter-field :global(.dp-trigger input[type="text"]:focus:not(.dp-invalid)) {
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  .report-filter-field :global(.cp-trigger) {
    min-height: 38px;
    border-color: var(--app-field-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .report-actions-row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
  }

  /* ── Meta panel ───────────────────────────────────────────────────── */
  .report-meta-card h2 {
    margin: 0;
    font-size: 1.0625rem;
    line-height: 1.35;
    color: var(--color-base-content);
  }

  .report-title-label {
    font-weight: 700;
  }

  .report-title-desc {
    color: var(--app-muted);
    font-weight: 500;
  }

  .report-meta-grid {
    display: grid;
    grid-template-columns: 100px minmax(0, 1fr);
    gap: 6px 12px;
    margin: 10px 0 0;
    font-size: 0.8125rem;
  }

  .report-meta-grid dt {
    color: var(--app-muted);
    font-size: 0.75rem;
  }

  .report-meta-grid dd {
    margin: 0;
    min-width: 0;
  }

  .report-meta-filters {
    font-family: var(--font-mono);
    font-size: 0.6875rem;
    overflow-wrap: anywhere;
  }

  /* ── Result table ──────────────────────────────────────────────── */
  .report-table-card {
    padding: 0;
    overflow: hidden;
  }

  .report-table-card :global(.cx-table) {
    width: 100%;
    font-size: 0.75rem;
  }

  .report-table-card :global(.cx-table th),
  .report-table-card :global(.cx-table td) {
    padding: 8px 9px;
    border-bottom: 1px solid var(--app-line);
    text-align: left;
    vertical-align: middle;
  }

  .report-table-card :global(.cx-table thead th) {
    background: var(--color-base-200);
    color: var(--app-muted);
    font-size: 0.625rem;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    white-space: nowrap;
  }

  .report-table-card :global(.cx-table tbody tr:last-child td) {
    border-bottom: 0;
  }

  .report-table-card :global(.cx-table .num) {
    text-align: right;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .cell-sku {
    font-weight: 600;
    white-space: nowrap;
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
    font-variant-numeric: tabular-nums;
  }

  .cell-days {
    font-variant-numeric: tabular-nums;
  }

  .cell-batch {
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: 0.6875rem;
  }

  /* ── Urgency row tints ─────────────────────────────────────────── */
  .row-expired td {
    background: color-mix(in srgb, var(--color-error) 12%, var(--color-base-100));
  }

  .row-expired:hover td {
    background: color-mix(in srgb, var(--color-error) 18%, var(--color-base-100));
  }

  .row-today td {
    background: color-mix(in srgb, var(--color-warning) 18%, var(--color-base-100));
  }

  .row-today:hover td {
    background: color-mix(in srgb, var(--color-warning) 24%, var(--color-base-100));
  }

  .row-alert td {
    background: color-mix(in srgb, var(--color-info) 16%, var(--color-base-100));
  }

  .row-alert:hover td {
    background: color-mix(in srgb, var(--color-info) 22%, var(--color-base-100));
  }

  .row-soon td {
    background: color-mix(in srgb, var(--color-primary) 10%, var(--color-base-100));
  }

  .row-soon:hover td {
    background: color-mix(in srgb, var(--color-primary) 14%, var(--color-base-100));
  }

  .row-normal td {
    background: var(--color-base-100);
  }

  .row-normal:hover td {
    background: var(--color-base-200);
  }

  .report-empty-card {
    border: 1px dashed var(--app-field-line);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
  }

  @media (max-width: 1180px) {
    .report-types {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .report-filters-grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }

  @media (max-width: 760px) {
    .report-types,
    .report-filters-grid {
      grid-template-columns: minmax(0, 1fr);
    }

    .report-meta-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
