<!--
  StoresPage.svelte — store + location management.

  Visual slice for the unified Caduxo artboard (design/caduxo-next/04):
  page header rhythm, split list/editor cards, table chrome, soft tints
  and form fields from the shared tokens. All production data, backend
  commands, first-run handling, active/inactive states and location CRUD
  behavior are preserved.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import {
    isFirstRun,
    listStores,
    createStore,
    updateStore,
    listStoreLocations,
    createStoreLocation,
    updateStoreLocation,
    getSettings,
    updateSettings,
    type StoreResponse,
    type StoreLocationResponse,
    type SettingsResponse,
  } from "../lib/stores.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";
  import Table from "./ui/Table.svelte";
  import Badge from "./ui/Badge.svelte";
  import EmptyState from "./ui/EmptyState.svelte";
  import Alert from "./ui/Alert.svelte";
  import Button from "./ui/Button.svelte";
  import Icon from "./ui/Icon.svelte";
  import LoadingState from "./ui/LoadingState.svelte";
  import Toggle from "./ui/Toggle.svelte";

  // ── State ──────────────────────────────────────────────────────────────────

  let loading = true;
  let firstRun = false;
  let settings: SettingsResponse | null = null;
  let stores: StoreResponse[] = [];
  let selectedStoreId: string | null = null;
  let locations: StoreLocationResponse[] = [];

  let editingStore: StoreResponse | null = null;
  let editingLocation: StoreLocationResponse | null = null;

  let errorMsg = "";
  let successMsg = "";

  // Form fields
  let storeName = "";
  let storeCode = "";
  let storeNotes = "";
  let storeActive = true;
  let storeFormOpen = false;

  let locationName = "";
  let locationNotes = "";
  let locationActive = true;
  let locationFormOpen = false;

  // ── Derived ─────────────────────────────────────────────────────────────────

  $: selectedStore = stores.find((s) => s.id === selectedStoreId) ?? null;
  $: if (selectedStoreId) loadLocations(selectedStoreId);

  // ── Init ───────────────────────────────────────────────────────────────────

  onMount(async () => {
    try {
      firstRun = await isFirstRun();
      const s = await getSettings();
      settings = s;
      if (s.last_selected_store_id) {
        selectedStoreId = s.last_selected_store_id;
      }
      await refreshStores();
    } catch (e: unknown) {
      errorMsg = humanizeError(e);
    } finally {
      loading = false;
    }
  });

  // ── Helpers ────────────────────────────────────────────────────────────────

  function flash(msg: string, kind: "success" | "error") {
    if (kind === "success") {
      successMsg = msg;
      setTimeout(() => (successMsg = ""), 3000);
    } else {
      errorMsg = msg;
      setTimeout(() => (errorMsg = ""), 5000);
    }
  }

  async function refreshStores() {
    stores = await listStores();
    // Auto-select first store if none selected. Persist via
    // `updateSettings` so the backend scanner lookup (which reads
    // `last_selected_store_id` directly) has a store to use — the
    // previous behaviour left the persisted id empty and the Scanner
    // tab failed with "No active store selected" on the first scan.
    if (!selectedStoreId && stores.length > 0) {
      selectedStoreId = stores[0].id;
      await saveLastSelected(stores[0].id);
    }
  }

  async function loadLocations(storeId: string) {
    try {
      locations = await listStoreLocations(storeId);
    } catch {
      locations = [];
    }
  }

  function selectStore(id: string) {
    selectedStoreId = id;
    saveLastSelected(id);
  }

  async function saveLastSelected(id: string) {
    try {
      await updateSettings({ last_selected_store_id: id });
    } catch {
      // Non-critical — ignore
    }
  }

  function startCreateStore() {
    editingStore = null;
    storeName = "";
    storeCode = "";
    storeNotes = "";
    storeActive = true;
    storeFormOpen = true;
  }

  function startEditStore(store: StoreResponse) {
    editingStore = store;
    storeName = store.name;
    storeCode = store.code ?? "";
    storeNotes = store.notes ?? "";
    storeActive = store.is_active;
    storeFormOpen = true;
  }

  async function submitStore() {
    if (!storeName.trim()) {
      flash($LL.stores.storeNameRequired(), "error");
      return;
    }
    try {
      if (editingStore) {
        const updated = await updateStore({
          id: editingStore.id,
          name: storeName.trim(),
          code: storeCode.trim() || null,
          notes: storeNotes.trim() || null,
          is_active: storeActive,
        });
        stores = stores.map((s) => (s.id === updated.id ? updated : s));
        flash($LL.stores.storeUpdated(), "success");
      } else {
        const created = await createStore({
          name: storeName.trim(),
          code: storeCode.trim() || null,
          notes: storeNotes.trim() || null,
        });
        stores = [...stores, created];
        selectedStoreId = created.id;
        // Persist the freshly created store as the active one so the
        // backend scanner lookup has a store to resolve against
        // (regression: previously the new store stayed visible in the
        // sidebar but `last_selected_store_id` stayed empty and the
        // Scanner tab kept failing with "No active store selected").
        await saveLastSelected(created.id);
        if (firstRun) firstRun = false;
        flash($LL.stores.storeCreated(), "success");
      }
      editingStore = null;
      storeFormOpen = false;
    } catch (e: unknown) {
      flash(humanizeError(e), "error");
    }
  }

  function cancelStoreForm() {
    editingStore = null;
    storeName = "";
    storeCode = "";
    storeNotes = "";
    storeActive = true;
    storeFormOpen = false;
  }

  function startCreateLocation() {
    editingLocation = null;
    locationName = "";
    locationNotes = "";
    locationActive = true;
    locationFormOpen = true;
  }

  function startEditLocation(loc: StoreLocationResponse) {
    editingLocation = loc;
    locationName = loc.name;
    locationNotes = loc.notes ?? "";
    locationActive = loc.is_active;
    locationFormOpen = true;
  }

  async function submitLocation() {
    if (!locationName.trim() || !selectedStoreId) return;
    try {
      if (editingLocation) {
        const updated = await updateStoreLocation({
          id: editingLocation.id,
          store_id: selectedStoreId,
          name: locationName.trim(),
          notes: locationNotes.trim() || null,
          is_active: locationActive,
        });
        locations = locations.map((l) => (l.id === updated.id ? updated : l));
        flash($LL.stores.locationUpdated(), "success");
      } else {
        const created = await createStoreLocation({
          store_id: selectedStoreId,
          name: locationName.trim(),
          notes: locationNotes.trim() || null,
        });
        locations = [...locations, created];
        flash($LL.stores.locationCreated(), "success");
      }
      editingLocation = null;
      locationFormOpen = false;
    } catch (e: unknown) {
      flash(humanizeError(e), "error");
    }
  }

  function cancelLocationForm() {
    editingLocation = null;
    locationName = "";
    locationNotes = "";
    locationActive = true;
    locationFormOpen = false;
  }
</script>

<!-- ── Layout ──────────────────────────────────────────────────────────────── -->

<div class="page page-shell">
  <header class="page-header page-shell-header">
    <div class="heading-copy">
      <p class="page-shell-eyebrow">
        {$LL.shell.navGroups.data()}{#if selectedStore}{' · '}{selectedStore.name}{/if}
      </p>
      <h1 class="page-shell-title">{$LL.stores.internalLocations()}</h1>
      {#if !selectedStore && !firstRun}
        <p class="page-shell-subtitle">{$LL.stores.selectToManage()}</p>
      {/if}
    </div>
    <div class="page-shell-actions">
      {#if !editingStore && !storeFormOpen}
        <Button variant="outline" size="sm" onclick={startCreateStore}>
          + {$LL.stores.createStore()}
        </Button>
      {/if}
      {#if !loading && !firstRun && selectedStore && !editingStore && !storeFormOpen && !editingLocation && !locationFormOpen}
        <Button variant="primary" size="sm" onclick={startCreateLocation}>
          + {$LL.stores.createLocation()}
        </Button>
      {/if}
    </div>
  </header>

  {#if errorMsg || successMsg}
    <div class="messages">
      {#if errorMsg}
        <Alert variant="error">{errorMsg}</Alert>
      {/if}
      {#if successMsg}
        <Alert variant="success">{successMsg}</Alert>
      {/if}
    </div>
  {/if}

  {#if loading}
    <div class="surface-card loading-card">
      <LoadingState variant="spinner" label={$LL.stores.loading()} />
    </div>
  {:else if firstRun}
    <!-- ── First-run card ───────────────────────────────────────────────── -->
    <section class="surface-card first-run-card" aria-labelledby="first-run-title">
      <div class="first-run-copy">
        <p class="page-shell-eyebrow">{$LL.shell.store.caption()}</p>
        <h2 id="first-run-title">{$LL.stores.welcomeTitle()}</h2>
        <p class="first-run-lead">{$LL.stores.firstRun.title()}</p>
      </div>

      {#if storeFormOpen}
        <form class="entity-form" on:submit|preventDefault={submitStore}>
          <h3 class="form-title">{$LL.stores.firstRun.subtitle()}</h3>
          <label class="field">
            <span class="field-label">{$LL.stores.storeName()} *</span>
            <input
              class="text-input"
              type="text"
              bind:value={storeName}
              placeholder={$LL.stores.placeholders.storeName()}
              required
            />
          </label>
          <label class="field">
            <span class="field-label">{$LL.stores.storeCode()} {$LL.common.optional()}</span>
            <input
              class="text-input"
              type="text"
              bind:value={storeCode}
              placeholder={$LL.stores.placeholders.storeCode()}
            />
          </label>
          <label class="field">
            <span class="field-label">{$LL.stores.storeNotes()} {$LL.common.optional()}</span>
            <textarea
              class="text-input"
              bind:value={storeNotes}
              placeholder={$LL.stores.placeholders.storeNotes()}
              rows="2"
            ></textarea>
          </label>
          <div class="form-actions">
            <Button type="submit" variant="primary" size="md">
              {editingStore ? $LL.stores.saveChanges() : $LL.stores.createStore()}
            </Button>
            {#if editingStore}
              <Button variant="outline" size="md" onclick={cancelStoreForm}>
                {$LL.common.cancel()}
              </Button>
            {/if}
          </div>
        </form>
      {:else}
        <div class="first-run-actions">
          <Button variant="primary" size="md" onclick={startCreateStore}>
            + {$LL.stores.createStore()}
          </Button>
        </div>
      {/if}
    </section>
  {:else}
    <!-- ── Store list + detail / editor ─────────────────────────────────── -->
    <div class="stores-layout">
      <section class="surface-card store-list-card" aria-labelledby="store-list-title">
        <header class="surface-card-header">
          <div class="card-heading">
            <h2 id="store-list-title" class="surface-card-title">{$LL.stores.pageTitle()}</h2>
          </div>
          <span class="count-pill" aria-hidden="true">{stores.length}</span>
        </header>
        <div class="store-list">
          <Table size="dense" aria-label={$LL.stores.pageTitle()}>
            {#snippet head()}
              <tr>
                <th>{$LL.stores.storeName()}</th>
                <th class="code-col">{$LL.stores.storeCode()}</th>
                <th>{$LL.dashboard.status()}</th>
              </tr>
            {/snippet}
            {#snippet body()}
              {#if stores.length === 0}
                <tr>
                  <td colspan="3">
                    <EmptyState title={$LL.stores.noStores()} icon="inbox" />
                  </td>
                </tr>
              {:else}
                {#each stores as store (store.id)}
                  <tr
                    class="store-row"
                    class:active={store.id === selectedStoreId}
                    tabindex="0"
                    aria-current={store.id === selectedStoreId ? "true" : undefined}
                    on:click={() => selectStore(store.id)}
                    on:keydown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        selectStore(store.id);
                      }
                    }}
                  >
                    <td>
                      <button
                        type="button"
                        class="store-link"
                        on:click|stopPropagation={() => selectStore(store.id)}
                      >
                        {store.name}
                      </button>
                    </td>
                    <td class="store-code">{store.code ?? "—"}</td>
                    <td>
                      {#if store.is_active}
                        <Badge semantic="success" size="sm" dot>{$LL.stores.active()}</Badge>
                      {:else}
                        <Badge semantic="neutral" size="sm">{$LL.stores.inactive()}</Badge>
                      {/if}
                    </td>
                  </tr>
                {/each}
              {/if}
            {/snippet}
          </Table>
        </div>
      </section>

      <div class="store-pane">
        {#if editingStore}
          <!-- Edit store card -->
          <section class="surface-card editor-card store-editor-card" aria-labelledby="store-editor-title">
            <form class="entity-form store-form" on:submit|preventDefault={submitStore}>
              <header class="editor-head">
                <p class="page-shell-eyebrow">{$LL.shell.store.caption()}</p>
                <h2 id="store-editor-title">{$LL.stores.editStore()}</h2>
              </header>
              <label class="field">
                <span class="field-label">{$LL.stores.storeName()} *</span>
                <input class="text-input" type="text" bind:value={storeName} required />
              </label>
              <label class="field">
                <span class="field-label">{$LL.stores.storeCode()}</span>
                <input class="text-input" type="text" bind:value={storeCode} />
              </label>
              <label class="field">
                <span class="field-label">{$LL.stores.storeNotes()}</span>
                <textarea class="text-input" bind:value={storeNotes} rows="2"></textarea>
              </label>
              <div class="toggle-row">
                <Toggle
                  checked={storeActive}
                  label={$LL.stores.active()}
                  onchange={(checked) => (storeActive = checked)}
                />
              </div>
              <div class="form-actions">
                <Button type="submit" variant="primary" size="md">{$LL.stores.saveChanges()}</Button>
                <Button variant="outline" size="md" onclick={cancelStoreForm}>
                  {$LL.common.cancel()}
                </Button>
              </div>
            </form>
          </section>
        {:else if storeFormOpen}
          <!-- Create store card -->
          <section class="surface-card editor-card store-editor-card" aria-labelledby="store-editor-title">
            <form class="entity-form store-form" on:submit|preventDefault={submitStore}>
              <header class="editor-head">
                <p class="page-shell-eyebrow">{$LL.shell.store.caption()}</p>
                <h2 id="store-editor-title">{$LL.stores.createStore()}</h2>
              </header>
              <label class="field">
                <span class="field-label">{$LL.stores.storeName()} *</span>
                <input class="text-input" type="text" bind:value={storeName} required />
              </label>
              <label class="field">
                <span class="field-label">{$LL.stores.storeCode()}</span>
                <input class="text-input" type="text" bind:value={storeCode} />
              </label>
              <label class="field">
                <span class="field-label">{$LL.stores.storeNotes()}</span>
                <textarea class="text-input" bind:value={storeNotes} rows="2"></textarea>
              </label>
              <div class="form-actions">
                <Button type="submit" variant="primary" size="md">{$LL.stores.createStore()}</Button>
                <Button variant="outline" size="md" onclick={cancelStoreForm}>
                  {$LL.common.cancel()}
                </Button>
              </div>
            </form>
          </section>
        {:else if selectedStore}
          <!-- Selected store summary -->
          <section class="surface-card store-summary" aria-labelledby="store-summary-title">
            <div class="store-summary-copy">
              <p class="page-shell-eyebrow">{$LL.shell.store.caption()}</p>
              <div class="store-summary-title-row">
                <h2 id="store-summary-title">{selectedStore.name}</h2>
                {#if selectedStore.code}
                  <span class="code-chip">{selectedStore.code}</span>
                {/if}
                {#if !selectedStore.is_active}
                  <Badge semantic="neutral" size="sm">{$LL.stores.inactive()}</Badge>
                {/if}
              </div>
              {#if selectedStore.notes}
                <p class="detail-notes">{selectedStore.notes}</p>
              {/if}
            </div>
            <Button variant="outline" size="sm" onclick={() => startEditStore(selectedStore!)}>
              {$LL.stores.edit()}
            </Button>
          </section>

          <!-- Locations list + location editor -->
          <div class="locations-grid" class:has-editor={locationFormOpen}>
            <section class="surface-card locations-card" aria-labelledby="locations-list-title">
              <header class="surface-card-header locations-head">
                <div class="card-heading">
                  <h3 id="locations-list-title" class="surface-card-title">
                    {$LL.stores.internalLocations()}
                  </h3>
                  <p class="card-meta">{selectedStore.name}</p>
                </div>
                <span class="count-pill" aria-hidden="true">{locations.length}</span>
              </header>

              <Table size="dense" aria-label={$LL.stores.internalLocations()}>
                {#snippet head()}
                  <tr>
                    <th>{$LL.stores.locationName()}</th>
                    <th>{$LL.stores.locationNotes()}</th>
                    <th>{$LL.dashboard.status()}</th>
                    <th class="actions-col">{$LL.common.actions()}</th>
                  </tr>
                {/snippet}
                {#snippet body()}
                  {#if locations.length === 0}
                    <tr>
                      <td colspan="4">
                        <EmptyState
                          title={$LL.stores.noLocations()}
                          body={$LL.stores.noLocationsHint()}
                          icon="tag"
                        />
                      </td>
                    </tr>
                  {:else}
                    {#each locations as loc (loc.id)}
                      <tr class="location-row">
                        <td class="location-name-cell">{loc.name}</td>
                        <td class="notes">{loc.notes ?? "—"}</td>
                        <td>
                          {#if loc.is_active}
                            <Badge semantic="success" size="sm" dot>{$LL.stores.active()}</Badge>
                          {:else}
                            <Badge semantic="neutral" size="sm">{$LL.stores.inactive()}</Badge>
                          {/if}
                        </td>
                        <td class="location-actions-cell">
                          <Button
                            variant="icon"
                            size="sm"
                            aria-label={$LL.stores.edit()}
                            onclick={() => startEditLocation(loc)}
                          >
                            {#snippet iconStart()}
                              <Icon name="pencil" size="sm" />
                            {/snippet}
                          </Button>
                        </td>
                      </tr>
                    {/each}
                  {/if}
                {/snippet}
              </Table>
            </section>

            {#if locationFormOpen}
              <section class="surface-card editor-card" aria-labelledby="location-editor-title">
                <form class="entity-form location-form" on:submit|preventDefault={submitLocation}>
                  <header class="editor-head">
                    <p class="page-shell-eyebrow">{selectedStore.name}</p>
                    <h2 id="location-editor-title">
                      {editingLocation ? $LL.stores.editLocation() : $LL.stores.createLocation()}
                    </h2>
                  </header>
                  <label class="field">
                    <span class="field-label">{$LL.stores.locationName()} *</span>
                    <input
                      class="text-input"
                      type="text"
                      bind:value={locationName}
                      placeholder={$LL.stores.placeholders.locationName()}
                      required
                    />
                  </label>
                  <label class="field">
                    <span class="field-label">{$LL.stores.locationNotes()}</span>
                    <textarea
                      class="text-input"
                      bind:value={locationNotes}
                      rows="1"
                      placeholder={$LL.stores.placeholders.locationNotes()}
                    ></textarea>
                  </label>
                  <div class="toggle-row">
                    <Toggle
                      checked={locationActive}
                      label={$LL.stores.active()}
                      onchange={(checked) => (locationActive = checked)}
                    />
                  </div>
                  <div class="form-actions">
                    <Button type="submit" variant="primary" size="sm">
                      {editingLocation ? $LL.stores.saveChanges() : $LL.stores.createLocation()}
                    </Button>
                    <Button variant="outline" size="sm" onclick={cancelLocationForm}>
                      {$LL.common.cancel()}
                    </Button>
                  </div>
                </form>
              </section>
            {/if}
          </div>
        {:else}
          <div class="surface-card empty-detail-card">
            <EmptyState title={$LL.stores.selectToManage()} icon="inbox" />
          </div>
        {/if}
      </div>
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

  .loading-card {
    padding: 28px;
    color: var(--app-muted);
  }

  /* ── First run ─────────────────────────────────────────────────────────── */

  .first-run-card {
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-width: 640px;
    padding: 22px;
    background: color-mix(in oklch, var(--color-primary) 5%, var(--color-base-100));
    border-color: color-mix(in oklch, var(--color-primary) 28%, var(--color-base-300));
  }

  .first-run-card h2 {
    margin-top: 2px;
    font-size: 1.25rem;
    line-height: 1.3;
    font-weight: 700;
  }

  .first-run-lead {
    margin-top: 4px;
    color: var(--app-muted);
    font-size: 0.875rem;
    line-height: 1.5;
  }

  .form-title {
    margin: 0;
    font-size: 0.9375rem;
    font-weight: 700;
  }

  /* ── Forms ─────────────────────────────────────────────────────────────── */

  .entity-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .field-label {
    font-size: 0.75rem;
    font-weight: 600;
    color: var(--color-base-content);
  }

  .text-input {
    width: 100%;
    min-height: 38px;
    padding: 8px 10px;
    border: 1px solid var(--app-field-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    font: inherit;
    font-size: 0.8125rem;
    line-height: 1.4;
    box-sizing: border-box;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .text-input::placeholder {
    color: var(--app-muted-65);
    opacity: 1;
  }

  .text-input:focus,
  .text-input:focus-visible {
    outline: none;
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  textarea.text-input {
    min-height: 38px;
    resize: vertical;
  }

  .toggle-row {
    padding: 2px 0;
  }

  .form-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding-top: 2px;
  }

  .editor-head {
    padding-bottom: 12px;
    margin-bottom: 2px;
    border-bottom: 1px solid var(--app-line);
  }

  .editor-head h2 {
    margin-top: 2px;
    font-size: 1rem;
    line-height: 1.3;
    font-weight: 700;
  }

  /* ── Store list ────────────────────────────────────────────────────────── */

  .stores-layout {
    display: grid;
    grid-template-columns: 320px minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }

  .store-list-card,
  .locations-card {
    overflow: hidden;
  }

  .card-heading {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .card-meta {
    margin: 0;
    color: var(--app-muted);
    font-size: 0.75rem;
    line-height: 1.4;
  }

  .count-pill {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 24px;
    height: 22px;
    padding: 0 8px;
    border-radius: 9999px;
    background: color-mix(in oklch, var(--color-base-content) 8%, transparent);
    color: var(--color-base-content);
    font-size: 0.6875rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .store-list-card :global(table) {
    width: 100%;
    table-layout: fixed;
    font-size: 0.8125rem;
  }

  .store-list-card :global(th),
  .store-list-card :global(td) {
    padding: 8px 10px;
  }

  .store-list-card :global(th) {
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .store-list-card :global(table th:nth-child(1)),
  .store-list-card :global(table td:nth-child(1)) {
    width: 48%;
    overflow-wrap: anywhere;
  }

  .store-list-card :global(table th:nth-child(2)),
  .store-list-card :global(table td:nth-child(2)) {
    width: 24%;
    white-space: nowrap;
    text-align: end;
  }

  .store-list-card :global(table th:nth-child(3)),
  .store-list-card :global(table td:nth-child(3)) {
    width: 28%;
    white-space: nowrap;
  }

  .store-row {
    cursor: pointer;
    transition: background-color var(--duration-fast) var(--ease-out-soft);
  }

  .store-row:hover {
    background: var(--color-base-200);
  }

  .store-row.active {
    background: var(--app-soft-primary);
  }

  .store-row.active td:first-child {
    box-shadow: inset 4px 0 0 var(--color-primary);
  }

  .store-row:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: -2px;
  }

  .store-link {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    cursor: pointer;
    font: inherit;
    font-weight: 600;
    text-align: left;
  }

  .store-link:hover {
    color: var(--color-primary);
    text-decoration: underline;
  }

  .store-code {
    color: var(--app-muted);
    font-family: var(--font-mono);
    font-size: 0.75rem;
  }

  /* ── Store detail / locations ─────────────────────────────────────────── */

  .store-pane {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .store-summary {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 18px;
  }

  .store-summary-copy {
    min-width: 0;
  }

  .store-summary-title-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 2px;
  }

  .store-summary-title-row h2 {
    margin: 0;
    font-size: 1.125rem;
    line-height: 1.3;
    font-weight: 700;
  }

  .code-chip {
    padding: 2px 7px;
    border: 1px solid var(--color-base-300);
    border-radius: 9999px;
    background: var(--color-base-200);
    color: var(--app-muted);
    font-family: var(--font-mono);
    font-size: 0.6875rem;
    line-height: 1.4;
  }

  .detail-notes {
    margin-top: 4px;
    color: var(--app-muted);
    font-size: 0.8125rem;
    line-height: 1.5;
    overflow-wrap: anywhere;
  }

  .locations-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }

  .locations-grid.has-editor {
    grid-template-columns: minmax(0, 1fr) 320px;
  }

  .locations-head {
    align-items: center;
  }

  .locations-card :global(table) {
    width: 100%;
    table-layout: fixed;
    font-size: 0.8125rem;
  }

  .locations-card :global(th),
  .locations-card :global(td) {
    padding: 8px 10px;
  }

  .locations-card :global(th) {
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .locations-card :global(table th:nth-child(1)),
  .locations-card :global(table td:nth-child(1)) {
    width: 28%;
    overflow-wrap: anywhere;
  }

  .locations-card :global(table th:nth-child(2)),
  .locations-card :global(table td:nth-child(2)) {
    width: 28%;
    overflow-wrap: anywhere;
  }

  .locations-card :global(table th:nth-child(3)),
  .locations-card :global(table td:nth-child(3)) {
    width: 24%;
    white-space: nowrap;
  }

  .locations-card :global(table th:nth-child(4)),
  .locations-card :global(table td:nth-child(4)) {
    width: 20%;
    text-align: end;
    white-space: nowrap;
  }

  .location-name-cell {
    font-weight: 600;
  }

  .location-row .notes {
    color: var(--app-muted);
    font-size: 0.75rem;
  }

  .editor-card {
    padding: 16px;
    min-width: 0;
  }

  .store-editor-card {
    max-width: 520px;
  }

  .empty-detail-card {
    padding: 8px;
  }

  @media (max-width: 1360px) {
    .locations-grid.has-editor {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (max-width: 860px) {
    .stores-layout {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .store-row,
    .text-input {
      transition: none;
    }
  }
</style>
