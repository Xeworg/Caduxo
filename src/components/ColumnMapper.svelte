<!--
  ColumnMapper.svelte — CSV column-to-field mapper.

  Visual slice for the unified Caduxo artboard (design/caduxo-next/04):
  the shared Modal + Listbox primitives stay in place; the inner mapping
  table adopts the artboard table/soft-tint chrome. All mapping fields,
  required markers, preview hints, keyboard handlers and callbacks are
  preserved.
-->
<script lang="ts">
  import { LL } from "../i18n/i18n-svelte.js";
  import { type CsvColumnMapping } from "../lib/csv.js";
  import Modal from "./ui/Modal.svelte";
  import Listbox from "./ui/Listbox.svelte";
  import Button from "./ui/Button.svelte";

  // ── Props ──────────────────────────────────────────────────────────────────

  /** Detected CSV headers. */
  export let headers: string[] = [];
  /** Current mapping (from auto-detect or previous edits). */
  export let initialMapping: CsvColumnMapping = {};
  /** Called when the user confirms the mapping. */
  export let onApply: (mapping: CsvColumnMapping) => void;
  /** Called when the user cancels. */
  export let onCancel: () => void;
  /** Controls modal open state. Two-way bindable for parent-driven close. */
  export let open: boolean = true;

  // ── Local state ────────────────────────────────────────────────────────────

  // Listbox contract: `value: string`. We keep strings here and convert
  // to number in `handleApply` (the backend contract is `number | null`).
  let selectedSku: string = initialMapping.sku != null ? String(initialMapping.sku) : "";
  let selectedDescription: string = initialMapping.description != null ? String(initialMapping.description) : "";
  let selectedBarcode: string = initialMapping.barcode != null ? String(initialMapping.barcode) : "";
  let selectedAdditional: string = initialMapping.additional_barcodes != null ? String(initialMapping.additional_barcodes) : "";
  let selectedCategory: string = initialMapping.category != null ? String(initialMapping.category) : "";
  let selectedUnit: string = initialMapping.default_unit != null ? String(initialMapping.default_unit) : "";
  let selectedAlertDays: string = initialMapping.default_alert_days_before != null ? String(initialMapping.default_alert_days_before) : "";
  let selectedNotes: string = initialMapping.notes != null ? String(initialMapping.notes) : "";

  // ── Derived ─────────────────────────────────────────────────────────────────

  /** True when both required fields are mapped. */
  $: isValid = selectedSku !== "" && selectedDescription !== "";

  /** Maps a header index to the field currently assigned to it (empty string = unassigned). */
  function assignedField(colIdx: number): string {
    const idx = String(colIdx);
    if (selectedSku === idx) return "sku";
    if (selectedDescription === idx) return "description";
    if (selectedBarcode === idx) return "barcode";
    if (selectedAdditional === idx) return "additional_barcodes";
    if (selectedCategory === idx) return "category";
    if (selectedUnit === idx) return "default_unit";
    if (selectedAlertDays === idx) return "default_alert_days_before";
    if (selectedNotes === idx) return "notes";
    return "";
  }

  /**
   * Options for a column dropdown. Each option shows the column index + header name
   * plus a suffix indicating which field is already using that column (if any).
   */
  function colOptions(): Array<{ value: string; label: string; disabled?: boolean }> {
    const opts: Array<{ value: string; label: string; disabled?: boolean }> = [
      { value: "", label: $LL.csvImport.notMapped() },
    ];
    for (let i = 0; i < headers.length; i++) {
      const current = assignedField(i);
      const suffix = current ? ` (→ ${current})` : "";
      opts.push({ value: String(i), label: `${i + 1}. ${headers[i]}${suffix}` });
    }
    return opts;
  }

  // ── Apply ─────────────────────────────────────────────────────────────────

  function handleApply() {
    if (!isValid) return;
    const numOrNull = (s: string): number | null => (s === "" ? null : Number(s));
    onApply({
      sku: numOrNull(selectedSku),
      description: numOrNull(selectedDescription),
      barcode: numOrNull(selectedBarcode),
      additional_barcodes: numOrNull(selectedAdditional),
      category: numOrNull(selectedCategory),
      default_unit: numOrNull(selectedUnit),
      default_alert_days_before: numOrNull(selectedAlertDays),
      notes: numOrNull(selectedNotes),
    });
  }

  function handleClose() {
    onCancel();
  }

  // Build options once per render to avoid re-creating on each access.
  $: skuOptions = colOptions();
  $: descOptions = colOptions();
  $: barcodeOptions = colOptions();
  $: additionalOptions = colOptions();
  $: categoryOptions = colOptions();
  $: unitOptions = colOptions();
  $: alertOptions = colOptions();
  $: notesOptions = colOptions();
</script>

<Modal
  bind:open
  id="column-mapper-dialog"
  size="wide"
  showClose
  closeLabel={$LL.lotMovements.modal.close()}
  titleId="column-mapper-title"
  aria-label={$LL.csvImport.mapColumns()}
  oncancel={handleClose}
  onclose={handleClose}
>
  {#snippet children()}
    <header class="mapper-header">
      <p class="mapper-eyebrow">{$LL.csvImport.pageTitle()}</p>
      <h2 id="column-mapper-title">{$LL.csvImport.mapColumns()}</h2>
      <p class="mapper-subtitle">
        {$LL.csvImport.mapColumnsSubtitle()}
      </p>
    </header>

    <div class="table-wrap">
      <table class="map-table">
        <thead>
          <tr>
            <th>{$LL.csvImport.field()}</th>
            <th>{$LL.csvImport.column()}</th>
            <th>{$LL.csvImport.preview()}</th>
          </tr>
        </thead>
        <tbody>
          <!-- SKU -->
          <tr class={selectedSku === "" ? "req-row" : ""}>
            <td>
              <span class="field-label">{$LL.csvImport.sku()}</span>
              <span class="req-badge">{$LL.csvImport.required()}</span>
            </td>
            <td>
              <Listbox
                bind:value={selectedSku}
                options={skuOptions}
                size="sm"
                aria-label={$LL.csvImport.sku()}
                aria-describedby="map-col-sku-hint"
                invalid={selectedSku === ""}
              />
            </td>
            <td class="preview" id="map-col-sku-hint">
              {selectedSku !== "" && headers[Number(selectedSku)] ? headers[Number(selectedSku)] : "—"}
            </td>
          </tr>

          <!-- Description -->
          <tr class={selectedDescription === "" ? "req-row" : ""}>
            <td>
              <span class="field-label">{$LL.csvImport.description()}</span>
              <span class="req-badge">{$LL.csvImport.required()}</span>
            </td>
            <td>
              <Listbox
                bind:value={selectedDescription}
                options={descOptions}
                size="sm"
                aria-label={$LL.csvImport.description()}
                aria-describedby="map-col-desc-hint"
                invalid={selectedDescription === ""}
              />
            </td>
            <td class="preview" id="map-col-desc-hint">
              {selectedDescription !== "" && headers[Number(selectedDescription)]
                ? headers[Number(selectedDescription)]
                : "—"}
            </td>
          </tr>

          <!-- UPC/Barcode -->
          <tr>
            <td><span class="field-label">{$LL.csvImport.upcBarcode()}</span></td>
            <td>
              <Listbox
                bind:value={selectedBarcode}
                options={barcodeOptions}
                size="sm"
                aria-label={$LL.csvImport.upcBarcode()}
                aria-describedby="map-col-bc-hint"
              />
            </td>
            <td class="preview" id="map-col-bc-hint">
              {selectedBarcode !== "" && headers[Number(selectedBarcode)]
                ? headers[Number(selectedBarcode)]
                : "—"}
            </td>
          </tr>

          <!-- Additional Barcodes -->
          <tr>
            <td>
              <span class="field-label">{$LL.csvImport.barcode()}</span>
              <span class="field-note"><code>additional_barcodes</code> (<code>\;</code>, <code>\\</code>)</span>
            </td>
            <td>
              <Listbox
                bind:value={selectedAdditional}
                options={additionalOptions}
                size="sm"
                aria-label={`${$LL.csvImport.barcode()} additional_barcodes`}
                aria-describedby="map-col-additional-hint"
              />
            </td>
            <td class="preview" id="map-col-additional-hint">
              {selectedAdditional !== "" && headers[Number(selectedAdditional)]
                ? headers[Number(selectedAdditional)]
                : "—"}
            </td>
          </tr>

          <!-- Category -->
          <tr>
            <td><span class="field-label">{$LL.csvImport.categoryName()}</span></td>
            <td>
              <Listbox
                bind:value={selectedCategory}
                options={categoryOptions}
                size="sm"
                aria-label={$LL.csvImport.categoryName()}
                aria-describedby="map-col-cat-hint"
              />
            </td>
            <td class="preview" id="map-col-cat-hint">
              {selectedCategory !== "" && headers[Number(selectedCategory)]
                ? headers[Number(selectedCategory)]
                : "—"}
            </td>
          </tr>

          <!-- Unit -->
          <tr>
            <td><span class="field-label">{$LL.csvImport.unit()}</span></td>
            <td>
              <Listbox
                bind:value={selectedUnit}
                options={unitOptions}
                size="sm"
                aria-label={$LL.csvImport.unit()}
                aria-describedby="map-col-unit-hint"
              />
            </td>
            <td class="preview" id="map-col-unit-hint">
              {selectedUnit !== "" && headers[Number(selectedUnit)] ? headers[Number(selectedUnit)] : "—"}
            </td>
          </tr>

          <!-- Alert Days -->
          <tr>
            <td><span class="field-label">{$LL.csvImport.alertDays()}</span></td>
            <td>
              <Listbox
                bind:value={selectedAlertDays}
                options={alertOptions}
                size="sm"
                aria-label={$LL.csvImport.alertDays()}
                aria-describedby="map-col-alert-hint"
              />
            </td>
            <td class="preview" id="map-col-alert-hint">
              {selectedAlertDays !== "" && headers[Number(selectedAlertDays)]
                ? headers[Number(selectedAlertDays)]
                : "—"}
            </td>
          </tr>

          <!-- Notes -->
          <tr>
            <td><span class="field-label">{$LL.csvImport.notes()}</span></td>
            <td>
              <Listbox
                bind:value={selectedNotes}
                options={notesOptions}
                size="sm"
                aria-label={$LL.csvImport.notes()}
                aria-describedby="map-col-notes-hint"
              />
            </td>
            <td class="preview" id="map-col-notes-hint">
              {selectedNotes !== "" && headers[Number(selectedNotes)] ? headers[Number(selectedNotes)] : "—"}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  {/snippet}

  {#snippet footer()}
    <Button variant="ghost" onclick={handleClose}>
      {$LL.common.cancel()}
    </Button>
    <Button
      variant="primary"
      onclick={handleApply}
      disabled={!isValid}
    >
      {$LL.csvImport.previewImport()}
    </Button>
  {/snippet}
</Modal>

<style>
  .mapper-header {
    padding-right: 32px;
    padding-bottom: 12px;
    margin-bottom: 14px;
    border-bottom: 1px solid var(--app-line);
  }

  .mapper-eyebrow {
    margin: 0 0 2px;
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--app-muted);
  }

  .mapper-header h2 {
    margin: 0 0 3px;
    font-size: 1.0625rem;
    font-weight: 700;
    line-height: 1.3;
    color: var(--color-base-content);
  }

  .mapper-subtitle {
    margin: 0;
    font-size: 0.8125rem;
    line-height: 1.5;
    color: var(--app-muted);
  }

  /* ── Table ─────────────────────────────────────────────────────────────── */

  .table-wrap {
    max-height: 60vh;
    overflow: auto;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
  }

  .map-table {
    width: 100%;
    border-collapse: separate;
    border-spacing: 0;
    table-layout: fixed;
    font-size: 0.8125rem;
  }

  .map-table th {
    position: sticky;
    top: 0;
    z-index: 1;
    padding: 8px 10px;
    text-align: left;
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--app-muted);
    background: var(--color-base-200);
    border-bottom: 1px solid var(--color-base-300);
  }

  .map-table th:nth-child(1),
  .map-table td:nth-child(1) {
    width: 30%;
  }

  .map-table th:nth-child(2),
  .map-table td:nth-child(2) {
    width: 46%;
  }

  .map-table th:nth-child(3),
  .map-table td:nth-child(3) {
    width: 24%;
  }

  .map-table td {
    padding: 9px 10px;
    vertical-align: middle;
    border-bottom: 1px solid var(--app-line);
    overflow-wrap: anywhere;
  }

  .map-table tbody tr:last-child td {
    border-bottom: 0;
  }

  .req-row td {
    background: color-mix(in oklch, var(--color-error) 6%, var(--color-base-100));
  }

  .field-label {
    display: block;
    font-weight: 600;
    line-height: 1.35;
    color: var(--color-base-content);
  }

  .req-badge {
    display: inline-flex;
    align-items: center;
    margin-top: 3px;
    padding: 1px 7px;
    border: 1px solid color-mix(in oklch, var(--color-error) 38%, transparent);
    border-radius: 9999px;
    background: var(--app-soft-error);
    color: var(--color-base-content);
    font-size: 0.625rem;
    font-weight: 700;
    line-height: 1.4;
  }

  .field-note {
    display: block;
    margin-top: 3px;
    font-size: 0.6875rem;
    line-height: 1.4;
    color: var(--app-muted);
    overflow-wrap: anywhere;
  }

  .field-note code {
    font-family: var(--font-mono);
  }

  .preview {
    color: var(--app-muted);
    font-family: var(--font-mono);
    font-size: 0.75rem;
    overflow-wrap: anywhere;
  }

  /* Keep the shared modal primitive's close button anchored to the
     dialog box for this mapper dialog without changing the primitive. */
  :global(#column-mapper-dialog .modal-box) {
    position: relative;
  }
</style>
