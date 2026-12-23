<script lang="ts">
    import { onMount } from "svelte";
    import {
        getProduct,
        addProductBarcode,
        removeProductBarcode,
        archiveProduct,
        unarchiveProduct,
        retireProduct,
        listProductLifecycleEvents,
        lifecycleOf,
        type ProductDetailResponse,
        type ProductResponse,
        type ProductBarcodeResponse,
        type ProductLifecycleEventResponse,
    } from "../lib/products.js";
    import {
        listExpiryLotsByProduct,
        type ExpiryLotResponse,
    } from "../lib/expiry_lots.js";
    import { scannerNavigation } from "../lib/navigation.js";
    import {
        resolveBatchCodeDisplay,
        resolveLotLocationDisplay,
    } from "../lib/lotDisplay.js";
    import { type UnitKind } from "../lib/products.js";
    import { LL } from "../i18n/i18n-svelte.js";
    import { humanizeError } from "../lib/errors.js";
    import Modal from "./ui/Modal.svelte";
    import Button from "./ui/Button.svelte";
    import Alert from "./ui/Alert.svelte";
    import Badge from "./ui/Badge.svelte";
    import Icon from "./ui/Icon.svelte";
    import Combobox from "./ui/Combobox.svelte";
    import LoadingState from "./ui/LoadingState.svelte";
    import LotForm from "./LotForm.svelte";
    import ResolveQuantityDialog from "./ResolveQuantityDialog.svelte";
    import ArchiveLotDialog from "./ArchiveLotDialog.svelte";

    /** Static barcode-type suggestion list shared by the ProductForm
     *  Combobox (PR 8a.1) and this ProductDetailPage Combobox (PR
     *  8a.2). Centralised here so a future migration can lift it
     *  into i18n catalogues / domain constants in one place. */
    const BARCODE_TYPE_OPTIONS = [
        "EAN13",
        "EAN8",
        "UPC",
        "CODE128",
        "CODE39",
        "QR",
    ];

    // ── Props ──────────────────────────────────────────────────────────────────

    export let productId: string;
    export let onBack: () => void;
    export let onEdit: (product: ProductResponse) => void;
    export let onLifecycleChanged: (action: "archived" | "unarchived" | "retired") => void;
    export let onBarcodeChanged: () => void;

    // ── State ──────────────────────────────────────────────────────────────────

    let detail: ProductDetailResponse | null = null;
    let lots: ExpiryLotResponse[] = [];
    let loading = true;
    let errorMsg = "";

    // Barcode add form
    let barcodeValue = "";
    let barcodeType = "";
    let isPrimary = false;
    let addingBarcode = false;
    let barcodeError = "";

    // Archive confirmation
    let confirmingArchive = false;

    // Unarchive confirmation
    let confirmingUnarchive = false;

    // Retire two-step confirmation
    let confirmingRetire = false;   // first step: reason input
    let retireReason = "";          // reason text
    let retireSecondConfirm = false; // second step: irreversible ack

    // Lifecycle events (audit trail)
    let lifecycleEvents: ProductLifecycleEventResponse[] = [];

    // Lot sub-views
    let showLotForm = false;
    let editingLot: ExpiryLotResponse | null = null;
    let resolvingLot: ExpiryLotResponse | null = null;
    let archivingLot: ExpiryLotResponse | null = null;
    let lotError = "";

    // ── Load ───────────────────────────────────────────────────────────────────

    async function load() {
        loading = true;
        errorMsg = "";
        try {
            detail = await getProduct(productId);
            lots = await listExpiryLotsByProduct(productId);
            if (detail) {
                lifecycleEvents = await listProductLifecycleEvents(detail.product.id);
            }
        } catch (e: unknown) {
            errorMsg = humanizeError(e);
        } finally {
            loading = false;
        }
    }

    onMount(load);

    // Reload when productId changes (e.g. parent switches products).
    $: if (productId) {
        load();
    }

    // ── Helpers ────────────────────────────────────────────────────────────────

    function resetBarcodeForm() {
        barcodeValue = "";
        barcodeType = "";
        isPrimary = false;
        barcodeError = "";
    }

    async function submitBarcode() {
        if (!detail) return;
        const value = barcodeValue.trim();
        if (!value) {
            barcodeError = $LL.products.detail.barcode.valueRequired();
            return;
        }
        addingBarcode = true;
        barcodeError = "";
        try {
            await addProductBarcode({
                product_id: detail.product.id,
                barcode: value,
                barcode_type: barcodeType.trim() || null,
                is_primary: isPrimary,
            });
            await load();
            resetBarcodeForm();
            onBarcodeChanged();
        } catch (e: unknown) {
            barcodeError = humanizeError(e);
        } finally {
            addingBarcode = false;
        }
    }

    async function removeBarcode(b: ProductBarcodeResponse) {
        try {
            await removeProductBarcode({ id: b.id });
            await load();
            onBarcodeChanged();
        } catch (e: unknown) {
            errorMsg = humanizeError(e);
        }
    }

    async function confirmArchive() {
        if (!detail) return;
        try {
            await archiveProduct(detail.product.id);
            confirmingArchive = false;
            await load();
            onLifecycleChanged("archived");
        } catch (e: unknown) {
            errorMsg = humanizeError(e);
        }
    }

    async function confirmUnarchive() {
        if (!detail) return;
        try {
            await unarchiveProduct(detail.product.id);
            confirmingUnarchive = false;
            await load();
            onLifecycleChanged("unarchived");
        } catch (e: unknown) {
            errorMsg = humanizeError(e);
        }
    }

    async function submitRetire() {
        if (!detail) return;
        const reason = retireReason.trim();
        if (!reason) return; // disabled button prevents this, but guard anyway
        try {
            await retireProduct({ id: detail.product.id, reason, actor: null });
            confirmingRetire = false;
            retireReason = "";
            retireSecondConfirm = false;
            await load();
            onLifecycleChanged("retired");
        } catch (e: unknown) {
            errorMsg = humanizeError(e);
        }
    }

    function cancelRetire() {
        confirmingRetire = false;
        retireReason = "";
        retireSecondConfirm = false;
    }

    // ── Lot handlers ───────────────────────────────────────────────────────────

    async function onLotSaved(_lot: ExpiryLotResponse) {
        showLotForm = false;
        editingLot = null;
        lotError = "";
        await load();
    }

    async function onLotResolved(_result: unknown) {
        resolvingLot = null;
        lotError = "";
        await load();
    }

    async function onLotArchived() {
        archivingLot = null;
        lotError = "";
        await load();
    }

    function formatDate(dateStr: string): string {
        try {
            return new Date(dateStr + "T00:00:00").toLocaleDateString();
        } catch {
            return dateStr;
        }
    }

    function lotQtyUnit(lot: ExpiryLotResponse): string {
        return lot.unit
            ? $LL.products.detail.lot.qtyUnit({ qty: lot.quantity, unit: lot.unit })
            : $LL.products.detail.lot.qtyUnitFallback({ qty: lot.quantity });
    }

    function lotExpLabel(lot: ExpiryLotResponse): string {
        return $LL.products.detail.lot.exp({ date: formatDate(lot.expiry_date) });
    }

    function daysUntilExpiry(expiryDate: string): number {
        const today = new Date();
        today.setHours(0, 0, 0, 0);
        const exp = new Date(expiryDate + "T00:00:00");
        return Math.round((exp.getTime() - today.getTime()) / 86_400_000);
    }

    function urgencyClass(expiryDate: string): string {
        const days = daysUntilExpiry(expiryDate);
        if (days < 0) return "urgency-expired";
        if (days <= 7) return "urgency-critical";
        if (days <= 30) return "urgency-warning";
        return "urgency-normal";
    }

    function urgencyVariant(
        expiryDate: string,
    ): "expired" | "today" | "alert" | "soon" | "normal" {
        const days = daysUntilExpiry(expiryDate);
        if (days < 0) return "expired";
        if (days <= 1) return "today";
        if (days <= 7) return "alert";
        if (days <= 30) return "soon";
        return "normal";
    }

    function urgencyLabel(expiryDate: string): string {
        const days = daysUntilExpiry(expiryDate);
        if (days < 0) return $LL.products.detail.lot.urgencyExpired();
        if (days === 0) return $LL.products.detail.lot.urgencyToday();
        if (days === 1) return $LL.products.detail.lot.urgencyTomorrow();
        return $LL.products.detail.lot.urgencyDays({ days });
    }

    /**
     * Display label for a lot's location in the product-detail lot list.
     * Sentinel ids (`loc-sentinel-*`) and missing `location_id` render the
     * localized "No location" placeholder; real locations prefer the
     * backend-projected `location_name` over the raw UUID (per
     * `odd/tasks/lot-location-name.md`). Falls back to the UUID only if the
     * lot has a real location but the projection is empty (legacy row).
     */
    function lotLocationLabel(lot: ExpiryLotResponse): string {
        return resolveLotLocationDisplay(
            lot.location_id,
            lot.location_name,
            $LL.common.noLocation(),
        );
    }

    /**
     * Display label for a lot's batch code. Missing batch codes render
     * the localized "No batch code" placeholder rather than falling back
     * to the location id.
     */
    function lotBatchCodeLabel(lot: ExpiryLotResponse): string {
        return resolveBatchCodeDisplay(lot.batch_code, $LL.lotsDetail.noBatchCode());
    }

    /**
     * Opens the selected lot in the Scanner view, preserving the
     * product context so the Scanner can display the product header.
     */
    function openSelectedLotInScanner(lot: ExpiryLotResponse): void {
        scannerNavigation.set({
            lotId: lot.id,
            productId: productId,
            unitType: (lot.unit_type ?? null) as UnitKind | null,
        });
    }
</script>

<div class="detail-page">
<div class="detail-toolbar">
<Button variant="outline" size="sm" onclick={onBack}>
{$LL.products.detail.backToList()}
</Button>
</div>

{#if loading && !detail}
<div class="detail-state loading">
<LoadingState variant="text" label={$LL.products.detail.loading()} />
</div>
{:else if errorMsg && !detail}
<div class="detail-state">
<Alert variant="error">{errorMsg}</Alert>
<Button variant="outline" onclick={load}>{$LL.products.detail.retry()}</Button>
</div>
{:else if detail}
{@const product = detail.product}
<header class="detail-header surface-card">
<div class="detail-head-main">
<div class="title-row">
<h2>{product.description}</h2>
{#if lifecycleOf(product) === "retired"}
<span class="badge-retired"><Badge semantic="retired" size="sm" dot>{$LL.products.lifecycleRetired()}</Badge></span>
{:else if !product.is_active}
<span class="badge-inactive"><Badge semantic="neutral" size="sm" dot>{$LL.products.lifecycleArchived()}</Badge></span>
{/if}
</div>
<div class="meta-row">
<span class="sku">{$LL.products.productSku()}: {product.sku}</span>
{#if detail.categories.length === 0}
<span class="category-badge category-badge--uncat">{$LL.categoryPicker.uncategorized()}</span>
{/if}
{#each detail.categories as cat (cat.id)}
<span class="category-badge">{cat.name}</span>
{/each}
{#if product.default_unit}
<span class="meta">{$LL.products.detail.unit()}: {product.default_unit}</span>
{/if}
<span class="meta">{$LL.products.detail.alertDaysBefore({ days: product.default_alert_days_before })}</span>
</div>
{#if product.notes}
<p class="notes">{product.notes}</p>
{/if}
</div>

<div class="detail-actions">
{#if lifecycleOf(product) !== "retired"}
<Button
variant="outline"
size="sm"
onclick={() => onEdit(product)}
>
{$LL.products.detail.edit()}
</Button>
{/if}

{#if lifecycleOf(product) === "active"}
  {#if !confirmingArchive}
  <button
  type="button"
  class="btn-danger btn-small"
  on:click={() => (confirmingArchive = true)}
  >
  {$LL.products.detail.archive()}
  </button>
  {:else}
  <span class="archive-confirm">
  {$LL.products.detail.archiveThisProduct()}
  <button
  type="button"
  class="btn-danger btn-small"
  on:click={confirmArchive}
  >
  {$LL.products.detail.yesArchive()}
  </button>
  <Button
  variant="outline"
  size="sm"
  onclick={() => (confirmingArchive = false)}
  >
  {$LL.common.cancel()}
  </Button>
  </span>
  {/if}
  <button
  type="button"
  class="btn-danger btn-small"
  on:click={() => (confirmingRetire = true)}
  >
  {$LL.products.retire()}
  </button>

{:else if lifecycleOf(product) === "archived"}
  {#if !confirmingUnarchive}
  <Button
  variant="outline"
  size="sm"
  onclick={() => (confirmingUnarchive = true)}
  >
  {$LL.products.unarchive()}
  </Button>
  {:else}
  <span class="archive-confirm">
  {$LL.products.detail.unarchiveConfirm()}
  <Button
  variant="primary"
  size="sm"
  onclick={confirmUnarchive}
  >
  {$LL.common.confirm()}
  </Button>
  <Button
  variant="outline"
  size="sm"
  onclick={() => (confirmingUnarchive = false)}
  >
  {$LL.common.cancel()}
  </Button>
  </span>
  {/if}
  <button
  type="button"
  class="btn-danger btn-small"
  on:click={() => (confirmingRetire = true)}
  >
  {$LL.products.retire()}
  </button>
{/if}
</div>
</header>

        {#if errorMsg}
            <Alert variant="error">{errorMsg}</Alert>
        {/if}

        <!-- ── Lifecycle banner ──────────────────────────────────────────────── -->
        {#if lifecycleOf(product) === "archived"}
            <div class="lifecycle-banner banner-archived" role="alert">
                {$LL.products.detail.bannerArchived()}
            </div>
        {:else if lifecycleOf(product) === "retired"}
            <div class="lifecycle-banner banner-retired" role="alert">
                {$LL.products.detail.bannerRetired()}
            </div>
        {/if}

        <!-- ── Barcodes ──────────────────────────────────────────────────────── -->
        <section class="section surface-card">
            <div class="section-header surface-card-header">
                <h3 class="surface-card-title">{$LL.products.detail.barcode.title()}</h3>
            </div>
            <div class="section-body">
            {#if detail.barcodes.length === 0}
                <p class="empty-hint">{$LL.products.detail.noBarcodeYet()}</p>
            {:else}
                <ul class="barcode-list">
                    {#each detail.barcodes as b (b.id)}
                        <li class="barcode-item">
                            <div class="barcode-info">
                                <span class="barcode-value">{b.barcode}</span>
                                {#if b.barcode_type}
                                    <span class="barcode-type">{b.barcode_type}</span>
                                {/if}
                                {#if b.is_primary}
                                    <span class="badge-primary"><Badge semantic="success" size="sm">{$LL.products.detail.primary()}</Badge></span>
                                {/if}
                            </div>
                            {#if lifecycleOf(product) === "active"}
                                <Button
                                    variant="icon"
                                    size="sm"
                                    aria-label={$LL.products.detail.removeBarcode()}
                                    onclick={() => removeBarcode(b)}
                                >
                                    {#snippet iconStart()}
                                        <Icon name="x-mark" size="sm" />
                                    {/snippet}
                                </Button>
                            {/if}
                        </li>
                    {/each}
                </ul>
            {/if}

            {#if lifecycleOf(product) === "active"}
                <form class="barcode-form" on:submit|preventDefault={submitBarcode}>
                    <div class="grid-2">
                        <label class="field-label">
                            <span>{$LL.products.detail.barcode.valueLabel()}</span>
                            <input
                                class="field-input"
                                type="text"
                                bind:value={barcodeValue}
                                placeholder={$LL.products.placeholders.barcode()}
                                required
                                autocomplete="off"
                            />
                        </label>
                        <Combobox
                            bind:value={barcodeType}
                            label={$LL.products.detail.barcode.typeLabel()}
                            placeholder={$LL.products.detail.barcode.typePlaceholder()}
                            options={BARCODE_TYPE_OPTIONS}
                        />
                    </div>
                    <label class="checkbox-label">
                        <input
                            type="checkbox"
                            class="checkbox checkbox-sm checkbox-primary"
                            bind:checked={isPrimary}
                        />
                        <span>{$LL.products.detail.barcode.setAsPrimary()}</span>
                    </label>
                    {#if barcodeError}
                        <div class="inline-error">
                            <Alert variant="error">{barcodeError}</Alert>
                        </div>
                    {/if}
                    <div class="form-actions">
                        <Button
                            type="submit"
                            variant="primary"
                            size="sm"
                            disabled={addingBarcode}
                        >
                            {addingBarcode ? $LL.products.detail.barcode.adding() : $LL.products.detail.barcode.addBarcode()}
                        </Button>
                    </div>
                </form>
            {:else}
                <p class="hint-muted">{$LL.products.archivedProducts()}</p>
            {/if}
            </div>
        </section>

        <!-- ── Lifecycle history (read-only) ───────────────────────────────────── -->
        {#if lifecycleEvents.length > 0}
            <section class="section surface-card">
                <div class="section-header surface-card-header">
                    <h3 class="surface-card-title">{$LL.products.lifecycleEvents()}</h3>
                </div>
                <div class="section-body">
                <ul class="lifecycle-events">
                    {#each lifecycleEvents as event (event.id)}
                        <li class="lifecycle-event">
                            <div class="event-icon">
                                {#if event.event_type === "archived"}
                                    <span class="event-icon-archived" aria-hidden="true">▾</span>
                                {:else if event.event_type === "unarchived"}
                                    <span class="event-icon-unarchived" aria-hidden="true">▴</span>
                                {:else}
                                    <span class="event-icon-retired" aria-hidden="true">✕</span>
                                {/if}
                            </div>
                            <div class="event-body">
                                <span class="event-type">
                                    {#if event.event_type === "archived"}
                                        {$LL.products.lifecycleEventArchived()}
                                    {:else if event.event_type === "unarchived"}
                                        {$LL.products.lifecycleEventUnarchived()}
                                    {:else}
                                        {$LL.products.lifecycleEventRetired()}
                                    {/if}
                                </span>
                                <span class="event-arrow">←</span>
                                <span class="event-to">
                                    {#if event.to_state === "active"}
                                        {$LL.products.lifecycleActive()}
                                    {:else if event.to_state === "archived"}
                                        {$LL.products.lifecycleArchived()}
                                    {:else}
                                        {$LL.products.lifecycleRetired()}
                                    {/if}
                                </span>
                                {#if event.reason}
                                    <span class="event-reason">— {event.reason}</span>
                                {/if}
                                {#if event.actor}
                                    <span class="event-actor">by {event.actor}</span>
                                {/if}
                                <span class="event-date">{formatDate(event.created_at.split("T")[0] ?? event.created_at)}</span>
                            </div>
                        </li>
                    {/each}
                </ul>
                </div>
            </section>
        {/if}

        <!-- ── Expiry lots ──────────────────────────────────────────────────── -->
        <section class="section surface-card">
            <div class="section-header surface-card-header">
                <h3 class="surface-card-title">{$LL.products.detail.expiryLots()}</h3>
                {#if lifecycleOf(product) === "active"}
                    <Button
                        variant="primary"
                        size="sm"
                        onclick={() => {
                            editingLot = null;
                            showLotForm = true;
                        }}
                    >
                        {$LL.products.detail.newLot()}
                    </Button>
                {/if}
            </div>
            <div class="section-body">
            {#if lotError}
                <Alert variant="error">{lotError}</Alert>
            {/if}

            {#if showLotForm}
                <div class="sub-form">
                    <LotForm
                        mode={editingLot ? "edit" : "create"}
                        lot={editingLot}
                        productId={product.id}
                        defaultUnit={product.default_unit ?? ""}
                        defaultAlertDays={product.default_alert_days_before}
                        productUnitKind={product.unit_type ?? "decimal"}
                        onSaved={onLotSaved}
                        onCancel={() => {
                            showLotForm = false;
                            editingLot = null;
                        }}
                    />
                </div>
            {:else if lots.length === 0}
                <p class="empty-hint">{$LL.products.detail.noExpiryLotsYet()}</p>
            {:else}
                <ul class="lot-list">
                    {#each lots as lot (lot.id)}
                        <li class="lot-item">
                            <div class="lot-urgency {urgencyClass(lot.expiry_date)}">
                                <Badge urgency={urgencyVariant(lot.expiry_date)} size="sm" dot>
                                    {urgencyLabel(lot.expiry_date)}
                                </Badge>
                            </div>
                            <div class="lot-info">
                                <span class="lot-qty">
                                    {lotQtyUnit(lot)}
                                </span>
                                <span class="lot-date">{lotExpLabel(lot)}</span>
                                <span class="lot-batch">{lotBatchCodeLabel(lot)}</span>
                                {#if lot.location_id}
                                    <span class="lot-location">{lotLocationLabel(lot)}</span>
                                {/if}
                                {#if lot.status === "archived"}
                                    <span class="badge-archived"><Badge semantic="neutral" size="sm">{$LL.products.detail.lot.archived()}</Badge></span>
                                {:else if lot.status === "resolved"}
                                    <span class="badge-resolved"><Badge semantic="success" size="sm">{$LL.products.detail.lot.resolved()}</Badge></span>
                                {/if}
                            </div>
                            <div class="lot-actions">
                                {#if lot.status === "active"}
                                    {#if lifecycleOf(product) === "active"}
                                        <Button
                                            variant="icon"
                                            size="sm"
                                            aria-label={$LL.products.detail.lot.resolveQty()}
                                            onclick={() => (resolvingLot = lot)}
                                        >
                                            {#snippet iconStart()}
                                                <Icon name="arrow-down-on-square-stack" size="sm" />
                                            {/snippet}
                                        </Button>
                                        <Button
                                            variant="icon"
                                            size="sm"
                                            aria-label={$LL.products.detail.lot.editLot()}
                                            onclick={() => {
                                                editingLot = lot;
                                                showLotForm = true;
                                            }}
                                        >
                                            {#snippet iconStart()}
                                                <Icon name="pencil" size="sm" />
                                            {/snippet}
                                        </Button>
                                    {/if}
                                    <Button
                                        variant="icon"
                                        size="sm"
                                        aria-label={$LL.products.detail.lot.movementHistory()}
                                        onclick={() => openSelectedLotInScanner(lot)}
                                    >
                                        {#snippet iconStart()}
                                            <Icon name="clipboard-document-list" size="sm" />
                                        {/snippet}
                                    </Button>
                                    {#if lifecycleOf(product) === "active"}
                                        <Button
                                            variant="icon"
                                            size="sm"
                                            aria-label={$LL.products.detail.lot.archiveLot()}
                                            onclick={() => (archivingLot = lot)}
                                        >
                                            {#snippet iconStart()}
                                                <Icon name="archive-box-arrow-down" size="sm" />
                                            {/snippet}
                                        </Button>
                                    {/if}
                                {/if}
                            </div>
                        </li>
                    {/each}
                </ul>
            {/if}
            </div>
        </section>
    {/if}
</div>

<!-- ── Retire two-step confirm modal ──────────────────────────────────────── -->
{#if confirmingRetire}
    <Modal
        bind:open={confirmingRetire}
        size="md"
        showClose
        closeLabel={$LL.common.close()}
        aria-label={$LL.products.retireConfirm()}
        oncancel={cancelRetire}
        onclose={cancelRetire}
    >
        {#snippet children()}
            {#if !retireSecondConfirm}
                <!-- Step 1: reason input -->
                <header class="dialog-header">
                    <h3>{$LL.products.retireConfirm()}</h3>
                </header>
                <p class="dialog-body-text">{$LL.products.retireConfirmBody()}</p>
                <p class="dialog-body-text dialog-warning">{$LL.products.retireIrreversible()}</p>
                <form class="retire-reason-form" on:submit|preventDefault={() => { if (retireReason.trim()) retireSecondConfirm = true; }}>
                    <label class="retire-reason-label">
                        {$LL.products.retireReasonLabel()}
                        <textarea
                            bind:value={retireReason}
                            placeholder={$LL.products.retireReason()}
                            rows="3"
                            class="textarea textarea-md"
                        ></textarea>
                    </label>
                    <div class="modal-actions">
                        <Button
                            type="submit"
                            variant="primary"
                            disabled={!retireReason.trim()}
                        >
                            Next →
                        </Button>
                        <Button type="button" variant="outline" onclick={cancelRetire}>
                            {$LL.common.cancel()}
                        </Button>
                    </div>
                </form>
            {:else}
                <!-- Step 2: irreversible acknowledgement -->
                <header class="dialog-header">
                    <h3>{$LL.products.retireConfirm()}</h3>
                </header>
                <p class="dialog-body-text">
                    {$LL.products.retireConfirmBody()}
                </p>
                <div class="retire-final-check">
                    <label class="checkbox-wrapper">
                        <input
                            type="checkbox"
                            class="checkbox checkbox-sm checkbox-primary"
                            bind:checked={retireSecondConfirm}
                        />
                        {$LL.products.retireConfirm()}
                    </label>
                </div>
                <div class="modal-actions">
                    <button
                        type="button"
                        class="btn-danger"
                        disabled={!retireSecondConfirm}
                        on:click={submitRetire}
                    >
                        {$LL.products.retire()} {$LL.products.retired()}
                    </button>
                    <Button type="button" variant="outline" onclick={cancelRetire}>
                        {$LL.common.cancel()}
                    </Button>
                </div>
            {/if}
        {/snippet}
    </Modal>
{/if}

<!-- ── Resolve dialog ─────────────────────────────────────────────────────── -->
{#if resolvingLot}
    <ResolveQuantityDialog
        lot={resolvingLot}
        unitType={resolvingLot.unit_type ?? null}
        onResolved={onLotResolved}
        onClose={() => (resolvingLot = null)}
    />
{/if}

<!-- ── Archive dialog ─────────────────────────────────────────────────────── -->
{#if archivingLot}
    <ArchiveLotDialog
        lot={archivingLot}
        onArchived={onLotArchived}
        onClose={() => (archivingLot = null)}
    />
{/if}

<style>
    /* ── Page chrome ─────────────────────────────────────────────────────────── */
    .detail-page {
        display: flex;
        flex-direction: column;
        gap: 16px;
        width: 100%;
        max-width: 1080px;
        min-width: 0;
    }

    .detail-toolbar {
        display: flex;
        align-items: center;
        gap: 8px;
        flex-wrap: wrap;
    }

    .detail-state {
        display: flex;
        flex-direction: column;
        align-items: flex-start;
        gap: 12px;
        max-width: 640px;
    }

    .detail-state.loading {
        flex-direction: row;
        align-items: center;
        justify-content: center;
        padding: 24px;
        border: 1px solid var(--color-base-300);
        border-radius: var(--radius-box);
        background: var(--color-base-100);
        box-shadow: var(--app-shadow-card);
        color: var(--app-muted);
        font-size: 0.8125rem;
    }

    /* ── Header ─────────────────────────────────────────────────────────────── */
    .detail-header {
        display: flex;
        align-items: flex-start;
        justify-content: space-between;
        gap: 16px;
        flex-wrap: wrap;
        padding: 18px 20px;
    }

    .detail-head-main {
        flex: 1 1 320px;
        min-width: 0;
    }

    .title-row {
        display: flex;
        align-items: center;
        gap: 10px;
        flex-wrap: wrap;
    }

    .detail-header h2 {
        margin: 0;
        font-size: 1.25rem;
        line-height: 1.3;
        font-weight: 700;
        color: var(--color-base-content);
    }

    .badge-retired,
    .badge-inactive,
    .badge-primary,
    .badge-archived,
    .badge-resolved {
        display: inline-flex;
        align-items: center;
    }

    .meta-row {
        display: flex;
        flex-wrap: wrap;
        gap: 8px;
        margin-top: 8px;
        align-items: center;
    }

    .sku {
        font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
        font-size: 0.75rem;
        font-weight: 600;
        background: var(--color-base-200);
        border: 1px solid var(--app-line);
        color: var(--color-base-content);
        padding: 2px 8px;
        border-radius: var(--radius-selector);
    }

    .category-badge {
        display: inline-flex;
        align-items: center;
        padding: 2px 8px;
        border: 1px solid color-mix(in oklch, var(--color-primary) 28%, transparent);
        border-radius: 9999px;
        background: var(--app-soft-primary);
        color: var(--color-base-content);
        font-size: 0.75rem;
        font-weight: 500;
        line-height: 1.4;
    }

    .category-badge--uncat {
        background: var(--color-base-200);
        border-color: var(--color-base-300);
        color: var(--app-muted);
    }

    .meta {
        font-size: 0.8125rem;
        color: var(--app-muted);
    }

    .notes {
        margin: 10px 0 0;
        font-size: 0.875rem;
        line-height: 1.5;
        color: var(--app-muted);
        white-space: pre-wrap;
    }

    .detail-actions {
        display: flex;
        align-items: center;
        gap: 8px;
        flex-wrap: wrap;
        flex-shrink: 0;
    }

    .archive-confirm {
        display: inline-flex;
        align-items: center;
        flex-wrap: wrap;
        gap: 6px;
        padding: 2px 6px 2px 10px;
        border: 1px solid color-mix(in oklch, var(--color-error) 35%, transparent);
        border-radius: var(--radius-field);
        background: var(--app-soft-error);
        color: var(--color-base-content);
        font-size: 0.8125rem;
    }

    /* ── Soft destructive buttons (artboard btn-soft-error, AA text) ───────── */
    .btn-danger {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        gap: 6px;
        height: 40px;
        padding: 0 16px;
        border: 1px solid var(--color-error);
        border-radius: var(--radius-field);
        background: var(--app-soft-error);
        color: var(--color-base-content);
        font: inherit;
        font-size: 0.875rem;
        font-weight: 600;
        white-space: nowrap;
        cursor: pointer;
        transition:
            background-color var(--duration-fast) var(--ease-out-soft),
            border-color var(--duration-fast) var(--ease-out-soft);
    }

    .btn-danger:hover:not(:disabled) {
        background: color-mix(in oklch, var(--color-error) 24%, var(--color-base-100));
    }

    .btn-danger:disabled {
        opacity: 0.55;
        cursor: not-allowed;
    }

    .btn-danger.btn-small {
        height: 32px;
        padding: 0 10px;
        font-size: 0.75rem;
    }

    /* ── Sections ──────────────────────────────────────────────────────────── */
    .section {
        overflow: hidden;
    }

    .section-header {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 12px;
        flex-wrap: wrap;
    }

    .section-header h3 {
        margin: 0;
        font-size: 0.9375rem;
        line-height: 1.3;
        font-weight: 700;
        color: var(--color-base-content);
    }

    .section-body {
        display: flex;
        flex-direction: column;
        gap: 12px;
        padding: 16px 18px;
    }

    /* ── Barcodes ──────────────────────────────────────────────────────────── */
    .barcode-list {
        list-style: none;
        margin: 0;
        padding: 0;
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .barcode-item {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 10px;
        padding: 8px 10px;
        background: var(--color-base-200);
        border: 1px solid var(--app-line);
        border-radius: var(--radius-field);
    }

    .barcode-info {
        display: flex;
        align-items: center;
        gap: 8px;
        flex-wrap: wrap;
        min-width: 0;
    }

    .barcode-value {
        font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
        font-size: 0.8125rem;
        font-weight: 600;
        color: var(--color-base-content);
        overflow-wrap: anywhere;
    }

    .barcode-type {
        font-size: 0.6875rem;
        color: var(--app-muted);
        background: var(--color-base-100);
        border: 1px solid var(--color-base-300);
        padding: 1px 6px;
        border-radius: 4px;
        white-space: nowrap;
    }

    /* ── Barcode add form ──────────────────────────────────────────────────── */
    .barcode-form {
        display: flex;
        flex-direction: column;
        gap: 12px;
        border-top: 1px solid var(--app-line);
        padding-top: 14px;
    }

    .grid-2 {
        display: grid;
        grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
        gap: 12px;
        align-items: start;
    }

    .field-label {
        display: flex;
        flex-direction: column;
        gap: 4px;
        font-size: 0.8125rem;
        font-weight: 600;
        color: var(--color-base-content);
    }

    .field-input {
        width: 100%;
        height: 38px;
        padding: 0 10px;
        border: 1px solid var(--app-field-line);
        border-radius: var(--radius-field);
        background: var(--color-base-100);
        color: var(--color-base-content);
        font: inherit;
        font-size: 0.8125rem;
        transition:
            border-color var(--duration-fast) var(--ease-out-soft),
            box-shadow var(--duration-fast) var(--ease-out-soft);
    }

    .field-input::placeholder {
        color: var(--app-muted-65);
        opacity: 1;
    }

    .field-input:focus-visible {
        outline: none;
        border-color: var(--color-primary);
        box-shadow: var(--app-shadow-focus);
    }

    .checkbox-label {
        display: flex;
        align-items: center;
        gap: 8px;
        cursor: pointer;
        font-size: 0.8125rem;
        line-height: 1.4;
        color: var(--color-base-content);
    }

    .checkbox-label input[type="checkbox"] {
        flex: none;
    }

    .inline-error {
        max-width: 100%;
    }

    .form-actions {
        display: flex;
        gap: 8px;
        flex-wrap: wrap;
    }

    .empty-hint,
    .hint-muted {
        color: var(--app-muted);
        font-size: 0.8125rem;
        line-height: 1.5;
        margin: 0;
    }

    /* ── Sub-form wrapper ──────────────────────────────────────────────────── */
    .sub-form {
        background: var(--color-base-200);
        border: 1px dashed var(--app-field-line);
        border-radius: var(--radius-field);
        padding: 14px;
    }

    /* ── Expiry lots list ──────────────────────────────────────────────────── */
    .lot-list {
        list-style: none;
        margin: 0;
        padding: 0;
        display: flex;
        flex-direction: column;
        gap: 8px;
    }

    .lot-item {
        display: flex;
        align-items: center;
        gap: 12px;
        padding: 10px 12px;
        background: var(--color-base-200);
        border: 1px solid var(--app-line);
        border-radius: var(--radius-field);
    }

    .lot-urgency {
        flex: none;
        display: inline-flex;
    }

    .lot-info {
        flex: 1;
        min-width: 0;
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: 8px;
        font-size: 0.8125rem;
        color: var(--color-base-content);
    }

    .lot-qty {
        font-weight: 600;
        font-variant-numeric: tabular-nums;
    }

    .lot-date {
        color: var(--app-muted);
        font-variant-numeric: tabular-nums;
    }

    .lot-batch {
        font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
        font-size: 0.6875rem;
        padding: 1px 6px;
        border: 1px solid var(--app-line);
        border-radius: 4px;
        background: var(--color-base-100);
        color: var(--color-base-content);
    }

    .lot-location {
        font-size: 0.6875rem;
        padding: 1px 6px;
        border: 1px solid var(--app-line);
        border-radius: 4px;
        background: var(--color-base-100);
        color: var(--app-muted);
    }

    .lot-actions {
        display: flex;
        align-items: center;
        justify-content: flex-end;
        gap: 4px;
        flex: none;
        flex-wrap: wrap;
    }

    /* Icon buttons inside the detail surface match artboard .icon-btn */
    .detail-page :global(.btn.btn-square) {
        border: 1px solid var(--color-base-300);
        background: var(--color-base-100);
        color: var(--color-base-content);
        transition:
            background-color var(--duration-fast) var(--ease-out-soft),
            border-color var(--duration-fast) var(--ease-out-soft);
    }

    .detail-page :global(.btn.btn-square:hover) {
        background: var(--color-base-200);
        border-color: var(--app-field-line);
    }

    .detail-page :global(.btn-outline) {
        border-color: var(--app-field-line);
        background: var(--color-base-100);
        color: var(--color-base-content);
    }

    .detail-page :global(.btn-outline:hover) {
        background: var(--color-base-200);
        border-color: var(--app-field-line);
    }

    /* ── Lifecycle banners ─────────────────────────────────────────────────── */
    .lifecycle-banner {
        padding: 10px 12px;
        border: 1px solid var(--color-base-300);
        border-left: 4px solid var(--color-primary);
        border-radius: var(--radius-field);
        background: var(--color-base-100);
        color: var(--color-base-content);
        font-size: 0.8125rem;
        line-height: 1.5;
    }

    .banner-archived {
        background: var(--color-base-200);
        border-left-color: color-mix(in oklch, var(--color-base-content) 45%, transparent);
    }

    .banner-retired {
        background: var(--app-soft-warning);
        border-left-color: var(--color-warning);
    }

    /* ── Lifecycle history section (timeline) ──────────────────────────────── */
    .lifecycle-events {
        list-style: none;
        margin: 0;
        padding: 0;
        display: flex;
        flex-direction: column;
    }

    .lifecycle-event {
        position: relative;
        display: flex;
        align-items: flex-start;
        gap: 10px;
        padding: 0 0 14px;
    }

    .lifecycle-event:last-child {
        padding-bottom: 0;
    }

    .lifecycle-event:not(:last-child)::after {
        content: "";
        position: absolute;
        left: 10px;
        top: 22px;
        bottom: 0;
        width: 1px;
        background: var(--color-base-300);
    }

    .event-icon {
        position: relative;
        z-index: 1;
        flex: none;
        width: 22px;
        height: 22px;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        border: 1px solid var(--color-base-300);
        border-radius: 9999px;
        background: var(--color-base-200);
        color: var(--app-muted);
        font-size: 0.6875rem;
        line-height: 1;
    }

    .event-icon-archived {
        color: var(--app-muted);
    }

    .event-icon-unarchived,
    .event-icon-retired {
        color: var(--color-base-content);
    }

    .event-body {
        display: flex;
        align-items: baseline;
        flex-wrap: wrap;
        gap: 4px 8px;
        min-width: 0;
        padding-top: 2px;
        font-size: 0.8125rem;
        color: var(--color-base-content);
    }

    .event-type {
        font-weight: 600;
    }

    .event-arrow {
        color: var(--app-muted);
    }

    .event-to {
        font-weight: 500;
    }

    .event-reason {
        font-style: italic;
        color: var(--app-muted);
    }

    .event-actor {
        font-size: 0.75rem;
        color: var(--app-muted);
    }

    .event-date {
        margin-left: auto;
        font-size: 0.75rem;
        color: var(--app-muted);
        font-variant-numeric: tabular-nums;
        white-space: nowrap;
    }

    /* ── Retire two-step modal ───────────────────────────────────────────── */
    .dialog-header {
        margin-bottom: 8px;
    }

    .dialog-header h3 {
        margin: 0;
        font-size: 1.0625rem;
        line-height: 1.3;
        font-weight: 700;
        color: var(--color-base-content);
    }

    .dialog-body-text {
        margin: 0 0 10px;
        font-size: 0.8125rem;
        line-height: 1.55;
        color: var(--color-base-content);
    }

    .dialog-warning {
        padding: 8px 10px;
        border-left: 3px solid var(--color-warning);
        border-radius: var(--radius-field);
        background: var(--app-soft-warning);
        font-weight: 600;
    }

    .retire-reason-form {
        display: flex;
        flex-direction: column;
        gap: 12px;
    }

    .retire-reason-label {
        display: flex;
        flex-direction: column;
        gap: 4px;
        font-size: 0.8125rem;
        font-weight: 600;
        color: var(--color-base-content);
    }

    .retire-reason-label textarea {
        width: 100%;
        padding: 8px 10px;
        border: 1px solid var(--app-field-line);
        border-radius: var(--radius-field);
        background: var(--color-base-100);
        color: var(--color-base-content);
        font-family: inherit;
        font-size: 0.875rem;
        line-height: 1.45;
        resize: vertical;
        transition:
            border-color var(--duration-fast) var(--ease-out-soft),
            box-shadow var(--duration-fast) var(--ease-out-soft);
    }

    .retire-reason-label textarea::placeholder {
        color: var(--app-muted-65);
        opacity: 1;
    }

    .retire-reason-label textarea:focus-visible {
        outline: none;
        border-color: var(--color-primary);
        box-shadow: var(--app-shadow-focus);
    }

    .retire-final-check {
        margin-bottom: 10px;
    }

    .retire-final-check .checkbox-wrapper {
        display: flex;
        align-items: center;
        gap: 8px;
        cursor: pointer;
        font-size: 0.875rem;
        line-height: 1.4;
        color: var(--color-base-content);
    }

    .modal-actions {
        display: flex;
        flex-wrap: wrap;
        justify-content: flex-end;
        gap: 8px;
        margin-top: 4px;
    }

    @media (max-width: 760px) {
        .grid-2 {
            grid-template-columns: 1fr;
        }

        .detail-header {
            padding: 16px;
        }

        .section-body {
            padding: 14px;
        }

        .lot-item {
            flex-wrap: wrap;
        }
    }
</style>
