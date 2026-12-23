<!-- ProductCatalogPage.svelte: searchable product catalog. Tailwind scan hints: table table-zebra cell-mono. -->
<script lang="ts">
  import { onMount } from "svelte";
  import {
    listCategories,
    searchProducts,
    lifecycleOf,
    type CategoryResponse,
    type ProductResponse,
    type ProductSearchResult,
  } from "../lib/products.js";
  import { UNCATEGORIZED_SENTINEL } from "../lib/categories.js";
  import CategoryPicker from "./inputs/CategoryPicker.svelte";
  import { exportProductsWithDialog } from "../lib/csv.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";
  import ProductForm from "./ProductForm.svelte";
  import ProductDetailPage from "./ProductDetailPage.svelte";
  import Table from "./ui/Table.svelte";
  import Badge from "./ui/Badge.svelte";
  import Alert from "./ui/Alert.svelte";
  import Button from "./ui/Button.svelte";
  import EmptyState from "./ui/EmptyState.svelte";
  import Icon from "./ui/Icon.svelte";
  import LoadingState from "./ui/LoadingState.svelte";

  // ── View state ─────────────────────────────────────────────────────────────

  type View = "list" | "create" | "edit" | "detail";
  let view: View = "list";

  let searchQuery = "";
  let appliedQuery = "";
  let results: ProductSearchResult[] = [];
  let selectedProduct: ProductResponse | null = null;
  let selectedProductId: string | null = null;

  let categoryIds: string[] = [];
  let categories: CategoryResponse[] = [];

  let loading = true;
  let searching = false;
  let errorMsg = "";
  let successMsg = "";
  let exporting = false;
  let highlightedProductId: string | null = null;
  let highlightTimer: ReturnType<typeof setTimeout> | null = null;

  // Debounce timer for search input
  let searchTimer: ReturnType<typeof setTimeout> | null = null;

  // ── List preferences (PR `product-catalog-list-preferences`) ─────────────
  //
  // Preferences live in browser localStorage so they survive reloads and
  // app restarts. There is intentionally no backend settings scope for
  // these toggles in this PR — see the ODD task doc for scope notes.
  //
  // Description + SKU are always visible (mandatory identifiers for the
  // row). The other four columns are user-toggleable; the defaults match
  // the previous fixed-column layout (Barcode, Unit, Alert days, Status).
  type OptionalColumnKey =
    | "barcode"
    | "unit"
    | "alertDays"
    | "status";

  const STORAGE_KEY_COLUMNS = "caduxo.products.catalog.columns.v1";
  const STORAGE_KEY_HIDE_ARCHIVED = "caduxo.products.catalog.hideArchived.v1";
  const STORAGE_KEY_SHOW_RETIRED = "caduxo.products.catalog.showRetired.v1";

  const DEFAULT_VISIBLE_COLUMNS: OptionalColumnKey[] = [
    "barcode",
    "unit",
    "alertDays",
    "status",
  ];

  /** Optional columns offered in the Columns menu. */
  interface ColumnOption {
    key: OptionalColumnKey;
    label: string;
  }

  let visibleColumns: Set<OptionalColumnKey> = new Set(
    DEFAULT_VISIBLE_COLUMNS,
  );
  let hideArchived = false;
  let showRetired = false;

  // Column menu options are reactive so the localized labels update when the
  // active locale changes.
  $: columnOptions = [
    { key: "barcode" as const, label: $LL.products.productBarcode() },
    { key: "unit" as const, label: $LL.products.catalog.columnUnit() },
    { key: "alertDays" as const, label: $LL.products.catalog.columnAlertDays() },
    { key: "status" as const, label: $LL.dashboard.status() },
  ] satisfies ColumnOption[];

  // Popover open state for the Display and Columns menus. Click-outside /
  // Escape close them.
  let displayMenuOpen = false;
  let displayMenuRoot: HTMLDivElement | null = null;
  let columnsMenuOpen = false;
  let columnsMenuRoot: HTMLDivElement | null = null;

  // Restore preserved window scroll position after returning to the list view.
  // We save the Y position right before any transition out of the list and
  // restore it (after the list re-mounts) when we come back.
  let savedListScrollY = 0;

  // ── Init ───────────────────────────────────────────────────────────────────

  onMount(async () => {
    try {
      loadPreferences();
      categories = await listCategories();
      await runSearch("");
    } catch (e: unknown) {
      errorMsg = humanizeError(e);
    } finally {
      loading = false;
    }
  });

  // Document-level click + Escape to close toolbar menus.
  // Kept as its own onMount so the callback returns a synchronous cleanup
  // function (Svelte 5's onMount rejects Promise-returning callbacks).
  onMount(() => {
    function onDocClick(event: MouseEvent) {
      const target = event.target as Node | null;
      if (
        displayMenuOpen &&
        displayMenuRoot &&
        target &&
        !displayMenuRoot.contains(target)
      ) {
        displayMenuOpen = false;
      }
      if (
        columnsMenuOpen &&
        columnsMenuRoot &&
        target &&
        !columnsMenuRoot.contains(target)
      ) {
        columnsMenuOpen = false;
      }
    }
    function onDocKey(event: KeyboardEvent) {
      if (event.key === "Escape") {
        displayMenuOpen = false;
        columnsMenuOpen = false;
      }
    }
    document.addEventListener("mousedown", onDocClick, true);
    document.addEventListener("keydown", onDocKey, true);
    return () => {
      document.removeEventListener("mousedown", onDocClick, true);
      document.removeEventListener("keydown", onDocKey, true);
    };
  });

  // ── Preferences (localStorage) ─────────────────────────────────────────────

  function loadPreferences() {
    if (typeof localStorage === "undefined") return;
    try {
      const rawCols = localStorage.getItem(STORAGE_KEY_COLUMNS);
      if (rawCols) {
        const parsed = JSON.parse(rawCols);
        if (Array.isArray(parsed)) {
          const next = new Set<OptionalColumnKey>();
          for (const key of parsed) {
            if (
              key === "barcode" ||
              key === "unit" ||
              key === "alertDays" ||
              key === "status"
            ) {
              next.add(key);
            }
          }
          // Fall back to defaults when storage is empty / invalid.
          visibleColumns = next.size > 0 ? next : new Set(DEFAULT_VISIBLE_COLUMNS);
        }
      }
      const rawHide = localStorage.getItem(STORAGE_KEY_HIDE_ARCHIVED);
      if (rawHide === "true") hideArchived = true;
      const rawShowRetired = localStorage.getItem(STORAGE_KEY_SHOW_RETIRED);
      if (rawShowRetired === "true") showRetired = true;
    } catch {
      // Corrupt storage → fall back to defaults silently.
      visibleColumns = new Set(DEFAULT_VISIBLE_COLUMNS);
      hideArchived = false;
    }
  }

  function persistColumns() {
    if (typeof localStorage === "undefined") return;
    try {
      localStorage.setItem(
        STORAGE_KEY_COLUMNS,
        JSON.stringify(Array.from(visibleColumns)),
      );
    } catch {
      // localStorage may be unavailable (private mode, quota) — fail silently.
    }
  }

  function persistHideArchived() {
    if (typeof localStorage === "undefined") return;
    try {
      localStorage.setItem(
        STORAGE_KEY_HIDE_ARCHIVED,
        hideArchived ? "true" : "false",
      );
    } catch {
      // localStorage may be unavailable — fail silently.
    }
  }

  function persistShowRetired() {
    if (typeof localStorage === "undefined") return;
    try {
      localStorage.setItem(
        STORAGE_KEY_SHOW_RETIRED,
        showRetired ? "true" : "false",
      );
    } catch {
      // localStorage may be unavailable — fail silently.
    }
  }

  function toggleColumn(key: OptionalColumnKey, checked: boolean) {
    const next = new Set(visibleColumns);
    if (checked) next.add(key);
    else next.delete(key);
    visibleColumns = next;
    persistColumns();
  }

  // ── Search ─────────────────────────────────────────────────────────────────

  function onSearchInput() {
    if (searchTimer) clearTimeout(searchTimer);
    searchTimer = setTimeout(() => runSearch(searchQuery), 200);
  }

  async function runSearch(query: string) {
    searching = true;
    try {
      appliedQuery = query;
      results = await searchProducts({ query });
    } catch (e: unknown) {
      errorMsg = humanizeError(e);
    } finally {
      searching = false;
    }
  }

  function clearSearch() {
    searchQuery = "";
    if (searchTimer) clearTimeout(searchTimer);
    runSearch("");
  }

  function flash(msg: string, kind: "success" | "error") {
    if (kind === "success") {
      successMsg = msg;
      setTimeout(() => (successMsg = ""), 3000);
    } else {
      errorMsg = msg;
      setTimeout(() => (errorMsg = ""), 5000);
    }
  }

  function highlightProduct(productId: string) {
    if (highlightTimer) clearTimeout(highlightTimer);
    highlightedProductId = productId;
    highlightTimer = setTimeout(() => {
      highlightedProductId = null;
      highlightTimer = null;
    }, 1200);
  }

  // ── View transitions (with scroll preservation) ───────────────────────────

  function captureListScroll() {
    if (view !== "list" || typeof window === "undefined") return;
    savedListScrollY = window.scrollY;
  }

  function restoreListScroll() {
    if (typeof window === "undefined") return;
    // Wait for the list view to actually paint before restoring the Y
    // position, otherwise the browser may clamp to the pre-layout height.
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        window.scrollTo({ top: savedListScrollY, left: 0, behavior: "auto" });
      });
    });
  }

  function startCreate() {
    captureListScroll();
    selectedProduct = null;
    view = "create";
  }

  function openDetail(product: ProductSearchResult) {
    captureListScroll();
    selectedProductId = product.id;
    view = "detail";
  }

  async function cancelForm() {
    selectedProduct = null;
    view = "list";
    await runSearch(appliedQuery);
    restoreListScroll();
  }

  async function handleSaved(product: ProductResponse) {
    const wasEditing = view === "edit";
    if (!wasEditing) {
      flash($LL.products.createProduct() + ` ${product.sku}`, "success");
    }
    selectedProduct = null;
    view = "list";
    await runSearch(appliedQuery);
    restoreListScroll();
    if (wasEditing) {
      highlightProduct(product.id);
    }
  }

  function handleCategoryCreated(category: CategoryResponse) {
    if (!categories.find((c) => c.id === category.id)) {
      categories = [...categories, category].sort((a, b) =>
        a.name.localeCompare(b.name),
      );
    }
  }

  function handleLifecycleChanged(action: "archived" | "unarchived" | "retired") {
    const message =
      action === "archived"
        ? $LL.products.archived()
        : action === "unarchived"
          ? $LL.products.unarchive()
          : $LL.products.lifecycleRetired();
    flash(message, "success");
    selectedProductId = null;
    view = "list";
    runSearch(appliedQuery).finally(restoreListScroll);
  }

  function handleBarcodeChanged() {
    runSearch(appliedQuery);
  }

      function handleEditedFromDetail(product: ProductResponse) {
        selectedProduct = product;
        view = "edit";
      }

      // ── CSV export (Slice 10a) ───────────────────────────────────────────────

      async function exportProducts() {
        exporting = true;
        try {
          const result = await exportProductsWithDialog();
          if (result) {
            const rows = result.rows_written;
            flash(
              `${$LL.products.catalog.exportCsv()} — ${rows} ${rows === 1 ? $LL.products.catalog.productCount({ n: rows }) : $LL.products.catalog.productCount_plural({ n: rows })}`,
              "success",
            );
          }
        } catch (e: unknown) {
          errorMsg = humanizeError(e);
          setTimeout(() => (errorMsg = ""), 5000);
        } finally {
              exporting = false;
            }
          }

      /**
       * Products matching the active search query, filtered client-side by:
       *   1. The active category picker selection (existing behaviour).
       *   2. The hide-archived toggle (new in PR
       *      `product-catalog-list-preferences`).
       */
      $: displayedProducts = (() => {
        let filtered = results;
        if (hideArchived) {
          filtered = filtered.filter((p: ProductSearchResult) => p.is_active);
        }
        if (!showRetired) {
          filtered = filtered.filter((p: ProductSearchResult) => lifecycleOf(p) !== "retired");
        }
        // Sort retired rows to the bottom when `showRetired` is on.
        // Active and archived rows keep their original order; retired rows
        // are appended after all non-retired rows (stable sort preserves
        // the relative order within each group).
        if (showRetired) {
          filtered = filtered.sort((a, b) => {
            const aRetired = lifecycleOf(a) === "retired";
            const bRetired = lifecycleOf(b) === "retired";
            if (aRetired === bRetired) return 0;
            return aRetired ? 1 : -1;
          });
        }
        if (categoryIds.length === 0) return filtered;
        const hasUncat = categoryIds.includes(UNCATEGORIZED_SENTINEL);
        return filtered.filter((p: ProductSearchResult) => {
          if (p.category_ids.length === 0) return hasUncat;
          return p.category_ids.some((cid: string) => categoryIds.includes(cid));
        });
      })();
    </script>

    <div class="page page-shell">
      <header class="page-header page-shell-header">
        <h1 class="page-shell-title">{$LL.products.catalog.pageTitle()}</h1>
        {#if view === "list"}
          <div class="page-header-actions page-shell-actions">
            <span class="export-action" title={$LL.products.catalog.exportCsvTitle()}>
              <Button
                variant="outline"
                size="sm"
                disabled={exporting}
                onclick={exportProducts}
              >
                {exporting ? $LL.products.catalog.exporting() : $LL.products.catalog.exportCsv()}
              </Button>
            </span>
            <Button variant="primary" size="sm" onclick={startCreate}>
              + {$LL.products.createProduct()}
            </Button>
          </div>
        {/if}
      </header>

      {#if errorMsg}
        <div class="catalog-banner">
          <Alert variant="error">{errorMsg}</Alert>
        </div>
      {/if}
      {#if successMsg}
        <div class="catalog-banner">
          <Alert variant="success">{successMsg}</Alert>
        </div>
      {/if}

      {#if view === "list"}
        <!-- ── Search bar ──────────────────────────────────────────────────── -->
        <div class="search-bar">
          <div class="search-field">
            <span class="search-field-icon" aria-hidden="true">
              <Icon name="document-magnifying-glass" size="sm" />
            </span>
            <input
              class="search-input"
              type="text"
              bind:value={searchQuery}
              oninput={onSearchInput}
              placeholder={$LL.products.catalog.searchPlaceholder()}
              autocomplete="off"
            />
          </div>
          {#if searchQuery}
            <Button variant="ghost" size="sm" onclick={clearSearch}>
              {$LL.products.catalog.clear()}
            </Button>
          {/if}
          <div class="category-filter">
            <CategoryPicker
              bind:value={categoryIds}
              {categories}
              includeUncategorized={true}
            />
          </div>

          <!-- Display menu: toggles archived / retired product visibility.
               Preferences persist in localStorage. -->
          <div class="toolbar-menu-wrap" bind:this={displayMenuRoot}>
            <Button
              variant="outline"
              size="sm"
              aria-label={$LL.products.catalog.displayFiltersAria()}
              onclick={() => (displayMenuOpen = !displayMenuOpen)}
            >
              {$LL.products.catalog.displayFilters()}
            </Button>
            {#if displayMenuOpen}
              <div class="toolbar-menu" role="group" aria-label={$LL.products.catalog.displayFiltersAria()}>
                <label class="toolbar-menu-item">
                  <input
                    type="checkbox"
                    class="checkbox checkbox-sm checkbox-primary"
                    checked={!hideArchived}
                    onchange={(e) => {
                      hideArchived = !(e.currentTarget as HTMLInputElement).checked;
                      persistHideArchived();
                    }}
                  />
                  <span>{$LL.products.catalog.showArchived()}</span>
                </label>
                <label class="toolbar-menu-item">
                  <input
                    type="checkbox"
                    class="checkbox checkbox-sm checkbox-primary"
                    checked={showRetired}
                    onchange={(e) => {
                      showRetired = (e.currentTarget as HTMLInputElement).checked;
                      persistShowRetired();
                    }}
                  />
                  <span>{$LL.products.catalog.showRetired()}</span>
                </label>
              </div>
            {/if}
          </div>

          <!-- Columns menu: toggles optional columns (Barcode / Unit /
               Alert days / Status). Description and SKU remain always
               visible. Preferences persist in localStorage. -->
          <div class="columns-menu-wrap" bind:this={columnsMenuRoot}>
            <Button
              variant="outline"
              size="sm"
              aria-label={$LL.products.catalog.toggleColumnsAria()}
              onclick={() => (columnsMenuOpen = !columnsMenuOpen)}
            >
              {$LL.products.catalog.toggleColumns()}
            </Button>
            {#if columnsMenuOpen}
              <div class="columns-menu" role="group" aria-label={$LL.products.catalog.toggleColumnsAria()}>
                {#each columnOptions as opt (opt.key)}
                  <label class="columns-menu-item">
                    <input
                      type="checkbox"
                      class="checkbox checkbox-sm checkbox-primary"
                      checked={visibleColumns.has(opt.key)}
                      onchange={(e) => toggleColumn(opt.key, (e.currentTarget as HTMLInputElement).checked)}
                    />
                    <span>{opt.label}</span>
                  </label>
                {/each}
              </div>
            {/if}
          </div>
        </div>

        {#if loading}
          <div class="catalog-state loading">
            <LoadingState variant="text" label={$LL.products.catalog.loading()} />
          </div>
        {:else if searching && results.length === 0}
          <div class="catalog-state loading">
            <LoadingState variant="text" label={$LL.products.catalog.searching()} />
          </div>
        {:else if results.length === 0}
          <div class="empty-state surface-card">
            {#if appliedQuery}
              <EmptyState
                icon="search"
                title={$LL.products.catalog.noProductsMatch({ query: appliedQuery })}
              />
            {:else}
              <EmptyState
                icon="inbox"
                title={$LL.products.catalog.noProductsYet()}
                body={$LL.products.catalog.noProductsYetHint()}
              />
            {/if}
          </div>
        {:else}
          <div class="results-summary">
            <span>{displayedProducts.length === 1
              ? $LL.products.catalog.productCount({ n: displayedProducts.length })
              : $LL.products.catalog.productCount_plural({ n: displayedProducts.length })}</span>
            {#if appliedQuery}
              <span class="results-filter">{$LL.products.catalog.forQuery({ query: appliedQuery })}</span>
            {/if}
          </div>
          <div class="catalog-card surface-card">
            <Table zebra scrollable aria-label={$LL.products.catalog.pageTitle()}>
              {#snippet head()}
                <tr>
                  <th>{$LL.products.productDescription()}</th>
                  <th>{$LL.products.productSku()}</th>
                  {#if visibleColumns.has("barcode")}
                    <th>{$LL.products.productBarcode()}</th>
                  {/if}
                  {#if visibleColumns.has("unit")}
                    <th>{$LL.products.catalog.columnUnit()}</th>
                  {/if}
                  {#if visibleColumns.has("alertDays")}
                    <th>{$LL.products.catalog.columnAlertDays()}</th>
                  {/if}
                  {#if visibleColumns.has("status")}
                    <th>{$LL.dashboard.status()}</th>
                  {/if}
                </tr>
              {/snippet}
              {#snippet body()}
                {#each displayedProducts as product (product.id)}
                  <tr
                    class="product-row"
                    class:archived={lifecycleOf(product) === "archived"}
                    class:retired={lifecycleOf(product) === "retired"}
                    class:highlighted={highlightedProductId === product.id}
                    tabindex="0"
                    onclick={() => openDetail(product)}
                    onkeydown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        openDetail(product);
                      }
                    }}
                  >
                    <td>
                      <button
                        type="button"
                        class="product-link"
                        onclick={(e) => { e.stopPropagation(); openDetail(product); }}
                      >
                        {product.description}
                      </button>
                    </td>
                    <td class="cell-mono">{product.sku}</td>
                    {#if visibleColumns.has("barcode")}
                      <td class="cell-mono">{product.primary_barcode ?? "—"}</td>
                    {/if}
                    {#if visibleColumns.has("unit")}
                      <td>{product.default_unit ?? "—"}</td>
                    {/if}
                    {#if visibleColumns.has("alertDays")}
                      <td class="cell-mono">{product.default_alert_days_before}</td>
                    {/if}
                    {#if visibleColumns.has("status")}
                      <td>
                        {#if lifecycleOf(product) === "retired"}
                          <Badge semantic="retired" size="sm">{$LL.products.lifecycleRetired()}</Badge>
                        {:else if product.is_active}
                          <Badge semantic="success" size="sm">{$LL.stores.active()}</Badge>
                        {:else}
                          <Badge semantic="neutral" size="sm">{$LL.products.archived()}</Badge>
                        {/if}
                      </td>
                    {/if}
                  </tr>
                {/each}
              {/snippet}
            </Table>
          </div>
        {/if}

      {:else if view === "create"}
        <section class="panel panel-form">
          <ProductForm
            mode="create"
            {categories}
            onSaved={handleSaved}
            onCancel={cancelForm}
            onCategoryCreated={handleCategoryCreated}
          />
        </section>

      {:else if view === "edit" && selectedProduct}
        <section class="panel panel-form">
          <ProductForm
            mode="edit"
            initial={selectedProduct}
            {categories}
            onSaved={handleSaved}
            onCancel={cancelForm}
            onCategoryCreated={handleCategoryCreated}
          />
        </section>

      {:else if view === "detail" && selectedProductId}
        <section class="panel panel-detail">
          <ProductDetailPage
            productId={selectedProductId!}
            onBack={cancelForm}
            onEdit={handleEditedFromDetail}
            onLifecycleChanged={handleLifecycleChanged}
            onBarcodeChanged={handleBarcodeChanged}
          />
        </section>
      {/if}
    </div>

<style>
  .page {
    min-width: 0;
  }

  .page-header h1 {
    margin: 0;
    font-size: 1.375rem;
    line-height: 1.25;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .page-header-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .export-action {
    display: inline-flex;
  }

  .page-header-actions :global(.btn-outline),
  .search-bar :global(.btn-outline) {
    border-color: var(--app-field-line);
    background: var(--color-base-100);
    color: var(--color-base-content);
  }

  .page-header-actions :global(.btn-outline:hover),
  .search-bar :global(.btn-outline:hover) {
    background: var(--color-base-200);
    border-color: var(--app-field-line);
  }

  .catalog-banner {
    margin-bottom: 12px;
  }

  /* Search and filter toolbar */
  .search-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
  }

  .search-field {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1 1 280px;
    min-width: 220px;
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--app-field-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--app-muted);
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .search-field:focus-within {
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  .search-field-icon {
    display: inline-flex;
    flex: none;
    color: var(--app-muted);
  }

  .search-input {
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--color-base-content);
    font: inherit;
    font-size: 0.8125rem;
  }

  .search-input::placeholder {
    color: var(--app-muted-65);
    opacity: 1;
  }

  .search-input:focus-visible {
    outline: none;
  }

  .category-filter {
    flex: 0 1 240px;
    min-width: 190px;
  }

  .category-filter :global(.cp-root) {
    width: 100%;
  }

  .toolbar-menu-wrap,
  .columns-menu-wrap {
    position: relative;
    flex: 0 0 auto;
  }

  .toolbar-menu,
  .columns-menu {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    z-index: 30;
    min-width: 210px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-pop);
  }

  .toolbar-menu-item,
  .columns-menu-item {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 7px 8px;
    border-radius: 6px;
    cursor: pointer;
    font-size: 0.8125rem;
    line-height: 1.3;
    color: var(--color-base-content);
    transition: background-color var(--duration-fast) var(--ease-out-soft);
  }

  .toolbar-menu-item input[type="checkbox"],
  .columns-menu-item input[type="checkbox"] {
    width: 16px;
    height: 16px;
    min-width: 16px;
    margin: 0;
    padding: 0;
    flex: 0 0 auto;
  }

  .toolbar-menu-item:hover,
  .columns-menu-item:hover {
    background: var(--app-soft-primary);
  }

  /* Loading / empty states */
  .catalog-state {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 28px 16px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
    color: var(--app-muted);
    font-size: 0.8125rem;
  }

  .empty-state {
    padding: 4px 0;
  }

  .results-summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: 0 0 10px;
    color: var(--app-muted);
    font-size: 0.8125rem;
    line-height: 1.4;
  }

  .results-summary > span:first-child {
    color: var(--color-base-content);
    font-weight: 600;
  }

  .results-filter {
    color: var(--app-muted);
  }

  .catalog-card {
    overflow: hidden;
    background: var(--color-base-100);
  }

  .product-row {
    cursor: pointer;
    transition: background-color var(--duration-fast) var(--ease-out-soft);
  }

  .product-row:hover {
    background: var(--color-base-200);
  }

  .product-row.archived {
    background: var(--color-base-200);
  }

  .product-row.archived .product-link {
    color: var(--app-muted);
  }

  .product-row.retired {
    background: var(--app-soft-warning);
  }

  .product-row.retired td:first-child {
    box-shadow: inset 4px 0 0 var(--color-warning);
  }

  .product-row.highlighted {
    animation: product-row-highlight calc(var(--duration-slow) * 5)
      var(--ease-out-soft);
  }

  @keyframes product-row-highlight {
    0%,
    100% {
      background-color: inherit;
      box-shadow: none;
    }
    20%,
    65% {
      background-color: color-mix(
        in oklch,
        var(--color-primary) 14%,
        var(--color-base-100)
      );
      box-shadow: inset 4px 0 0 var(--color-primary);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .product-row.highlighted {
      animation: none;
      background-color: color-mix(
        in oklch,
        var(--color-primary) 14%,
        var(--color-base-100)
      );
      box-shadow: inset 4px 0 0 var(--color-primary);
    }
  }

  .product-row:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: -2px;
  }

  .product-link {
    border: 0;
    padding: 0;
    background: none;
    color: var(--color-base-content);
    cursor: pointer;
    font: inherit;
    font-weight: 600;
    text-align: left;
    transition: color var(--duration-fast) var(--ease-out-soft);
  }

  .product-link:hover {
    color: var(--color-primary);
    text-decoration: underline;
  }

  .cell-mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.8125rem;
    font-variant-numeric: tabular-nums;
    color: var(--app-muted);
  }

  /* Panels */
  .panel {
    padding: 20px 22px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
  }

  .panel-form {
    max-width: 680px;
  }

  .panel-detail {
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
  }

  @media (max-width: 760px) {
    .category-filter {
      flex-basis: 100%;
      min-width: 0;
    }

    .panel {
      padding: 16px;
    }

    .panel-detail {
      padding: 0;
    }
  }
</style>
