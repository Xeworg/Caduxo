<!--
  CsvImportPage.svelte — CSV import stage machine (select → mapping → preview → result).

  Visual slice for the unified Caduxo artboard (design/caduxo-next/04):
  page header rhythm, split panel cards, summary lists, table/banner chrome
  and soft semantic tints from the shared tokens. All production CSV
  stages, conflict strategies, mapping fields, backend calls and error
  handling are preserved.
-->
<script lang="ts">
  import {
    type CsvColumnMapping,
    type CsvPreviewResponse,
    type CsvPreviewRow,
    type CsvPreviewRowStatus,
    type CsvImportResult,
    type CsvImportRowOutcome,
    type CsvImportRowResult,
    type ConflictStrategy,
    previewProductCsv,
    importProductCsv,
    readCsvText,
    pickCsvFile,
  } from "../lib/csv.js";
  import ColumnMapper from "./ColumnMapper.svelte";
  import Button from "./ui/Button.svelte";
  import Alert from "./ui/Alert.svelte";
  import Table from "./ui/Table.svelte";
  import Icon from "./ui/Icon.svelte";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";

  // ── Stage machine ────────────────────────────────────────────────────────

  type Stage =
    | { name: "select" }
    | { name: "mapping"; headers: string[]; mapping: CsvColumnMapping; filePath: string }
    | { name: "preview"; preview: CsvPreviewResponse; mapping: CsvColumnMapping; filePath: string }
    | { name: "result"; result: CsvImportResult; strategy: ConflictStrategy };

  let stage: Stage = { name: "select" };
  let errorMsg = "";
  let selectedStrategy: ConflictStrategy = "skip";
  let importingCommit = false;

  // ── File selection ─────────────────────────────────────────────────────

  async function selectAndPreview() {
    errorMsg = "";
    const path = await pickCsvFile();
    if (!path) return;

    try {
      const content = await readCsvText(path);
      const preview = await previewProductCsv({ content });

      stage = {
        name: "mapping",
        headers: preview.headers,
        mapping: preview.mapping_used,
        filePath: path,
      };
    } catch (err) {
      errorMsg = humanizeError(err);
    }
  }

  // ── Column mapping → preview ─────────────────────────────────────────────

  async function handleMappingConfirm(mapping: CsvColumnMapping) {
    errorMsg = "";
    if (stage.name !== "mapping") return;
    const path = stage.filePath;

    try {
      const content = await readCsvText(path);
      const preview = await previewProductCsv({ content, mapping });
      stage = {
        name: "preview",
        preview,
        mapping,
        filePath: path,
      };
    } catch (err) {
      errorMsg = humanizeError(err);
    }
  }

  // ── Import commit ───────────────────────────────────────────────────────

  async function handleImport() {
    if (stage.name !== "preview") return;
    importingCommit = true;
    errorMsg = "";

    try {
      const content = await readCsvText(stage.filePath);
      const result: CsvImportResult = await importProductCsv({
        content,
        mapping: stage.mapping,
        strategy: selectedStrategy,
      });
      stage = { name: "result", result, strategy: selectedStrategy };
    } catch (err) {
      errorMsg = humanizeError(err);
    } finally {
      importingCommit = false;
    }
  }

  // ── Helpers ─────────────────────────────────────────────────────────────

  /**
   * Stable reason codes emitted by the backend for CSV row reasons. Must
   * stay in lock-step with the `REASON_CODE_*` constants in
   * `src-tauri/src/services/csv_io.rs`. See the matching `csvImport.reasonCodes`
   * i18n namespace for the localized strings.
   */
  const REASON_CODES = {
    requiredFieldSku: "required_field_sku",
    requiredFieldDescription: "required_field_description",
    skuAlreadyExists: "sku_already_exists",
    barcodeAlreadyAttached: "barcode_already_attached",
    skuConflictManual: "sku_conflict_manual",
    barcodeBelongsToOtherProduct: "barcode_belongs_to_other_product",
    barcodeConflictManual: "barcode_conflict_manual",
    alertDaysNegative: "alert_days_negative",
    alertDaysTooLarge: "alert_days_too_large",
    alertDaysRangeInvalid: "alert_days_range_invalid",
    dbError: "db_error",
    genericValidation: "generic_validation",
  } as const;

  /**
   * Resolves a backend reason code to a localized string, falling back to
   * the raw `fallback` text when the code is missing or unknown. Context
   * fields (`sku`, `barcode`) are interpolated into the matching
   * parameterized keys when present.
   */
  function localizeReason(
    code: string | null | undefined,
    fallback: string,
    ctx: { sku?: string; barcode?: string },
  ): string {
    switch (code) {
      case REASON_CODES.requiredFieldSku:
        return $LL.csvImport.reasonCodes.requiredFieldSku();
      case REASON_CODES.requiredFieldDescription:
        return $LL.csvImport.reasonCodes.requiredFieldDescription();
      case REASON_CODES.skuAlreadyExists:
        return $LL.csvImport.reasonCodes.skuAlreadyExists({
          sku: ctx.sku ?? "",
        });
      case REASON_CODES.barcodeAlreadyAttached:
        return $LL.csvImport.reasonCodes.barcodeAlreadyAttached({
          sku: ctx.sku ?? "",
        });
      case REASON_CODES.skuConflictManual:
        return $LL.csvImport.reasonCodes.skuConflictManual();
      case REASON_CODES.barcodeBelongsToOtherProduct:
        return $LL.csvImport.reasonCodes.barcodeBelongsToOtherProduct({
          barcode: ctx.barcode ?? "",
        });
      case REASON_CODES.barcodeConflictManual:
        return $LL.csvImport.reasonCodes.barcodeConflictManual();
      case REASON_CODES.alertDaysNegative:
        return $LL.csvImport.reasonCodes.alertDaysNegative();
      case REASON_CODES.alertDaysTooLarge:
        return $LL.csvImport.reasonCodes.alertDaysTooLarge();
      case REASON_CODES.alertDaysRangeInvalid:
        return $LL.csvImport.reasonCodes.alertDaysRangeInvalid();
      case REASON_CODES.dbError:
        return $LL.csvImport.reasonCodes.dbError();
      case REASON_CODES.genericValidation:
        return $LL.csvImport.reasonCodes.genericValidation();
      default:
        return fallback;
    }
  }

  function rowBadge(status: CsvPreviewRowStatus): { label: string; cls: string } {
    if (status.kind === "ok") return { label: $LL.csvImport.badge.ok(), cls: "badge-ok" };
    if (status.kind === "duplicate_sku") return { label: $LL.csvImport.badge.dupSku(), cls: "badge-warn" };
    if (status.kind === "duplicate_barcode") return { label: $LL.csvImport.badge.dupBarcode(), cls: "badge-warn" };
    if (status.kind === "attach_barcode") return { label: $LL.csvImport.badge.attach(), cls: "badge-info" };
    if (status.kind === "barcode_already_attached") return { label: $LL.csvImport.badge.alreadyAttached(), cls: "badge-ok" };
    if (status.kind === "missing_required") return { label: $LL.csvImport.badge.missing(), cls: "badge-error" };
    if (status.kind === "invalid") return { label: $LL.csvImport.badge.invalid(), cls: "badge-error" };
    if (status.kind === "unknown_unit") return { label: $LL.csvImport.badge.unknownUnit(), cls: "badge-warn" };
    if (status.kind === "released_sku") return { label: ($LL.csvImport.badge.releasedSku?.() ?? "Released SKU"), cls: "badge-ok" };
    if (status.kind === "released_barcode") return { label: ($LL.csvImport.badge.releasedBarcode?.() ?? "Released BC"), cls: "badge-ok" };
    return { label: "?", cls: "badge-error" };
  }

  function outcomeBadge(outcome: CsvImportRowOutcome): { label: string; cls: string } {
    if (outcome.action === "created") return { label: $LL.csvImport.actions.created(), cls: "badge-ok" };
    if (outcome.action === "updated") return { label: $LL.csvImport.actions.updated(), cls: "badge-info" };
    if (outcome.action === "attached") return { label: $LL.csvImport.actions.attached(), cls: "badge-info" };
    if (outcome.action === "skipped") return { label: $LL.csvImport.actions.skipped(), cls: "badge-warn" };
    if (outcome.action === "invalid") return { label: $LL.csvImport.actions.invalid(), cls: "badge-error" };
    return { label: "?", cls: "badge-error" };
  }

  function outcomeReason(row: CsvImportRowResult): string {
    const outcome = row.outcome;
    if (outcome.action === "skipped") {
      return localizeReason(outcome.reason_code, outcome.reason, {
        sku: row.sku ?? "",
        barcode: row.barcode ?? "",
      });
    }
    if (outcome.action === "invalid") {
      return localizeReason(outcome.reason_code, outcome.reason, {
        sku: row.sku ?? "",
        barcode: row.barcode ?? "",
      });
    }
    if (outcome.action === "created") return $LL.csvImport.actions.skuCreated({ sku: outcome.sku });
    if (outcome.action === "updated") return $LL.csvImport.actions.skuUpdated({ sku: outcome.sku });
    if (outcome.action === "attached") return $LL.csvImport.actions.skuAttached({ sku: outcome.sku });
    return "";
  }

  function rowDetailMessage(row: CsvPreviewRow): string {
    const status = row.status;
    if (status.kind === "duplicate_sku") {
      return $LL.csvImport.detailRow.alreadyHasSku({ sku: status.existing_sku });
    }
    if (status.kind === "duplicate_barcode") {
      return $LL.csvImport.detailRow.barcodeBelongsToOther({ bc: status.existing_barcode });
    }
    if (status.kind === "attach_barcode") {
      return status.existing_product_id
        ? $LL.csvImport.detailRow.attachToExisting({ sku: status.existing_sku })
        : $LL.csvImport.detailRow.attachToNew({ sku: status.existing_sku });
    }
    if (status.kind === "barcode_already_attached") {
      return $LL.csvImport.detailRow.barcodeAlreadyAttached({ sku: status.existing_sku });
    }
    if (status.kind === "missing_required") {
      return $LL.csvImport.detailRow.missingField({ field: status.field });
    }
    if (status.kind === "invalid") {
      return localizeReason(status.reason_code, status.reason, {
        sku: row.sku ?? "",
        barcode: row.barcode ?? "",
      });
    }
    if (status.kind === "unknown_unit") {
      const suggested = status.suggested_keys.join(", ");
      return $LL.csvImport.detailRow.unknownUnitSuggest({ suggested: suggested || $LL.csvImport.badge.unknownUnit() });
    }
    if (status.kind === "released_sku") {
      return $LL.csvImport.detailRow.releasedSkuNotice?.() ?? "This SKU was released from a retired product — it will be reused.";
    }
    if (status.kind === "released_barcode") {
      return $LL.csvImport.detailRow.releasedBarcodeNotice?.() ?? "This barcode was released from a retired product — it will be reused.";
    }
    return $LL.csvImport.detailRow.readyToImport();
  }

  const strategies: Array<{ value: ConflictStrategy; label: string; desc: string }> = [
    {
      value: "skip",
      label: $LL.csvImport.conflictOptions.skipDuplicates(),
      desc: $LL.csvImport.conflictOptions.skipDuplicatesDesc(),
    },
    {
      value: "update",
      label: $LL.csvImport.conflictOptions.updateExisting(),
      desc: $LL.csvImport.conflictOptions.updateExistingDesc(),
    },
    {
      value: "review",
      label: $LL.csvImport.conflictOptions.reviewConflicts(),
      desc: $LL.csvImport.conflictOptions.reviewConflictsDesc(),
    },
  ];

  // ── Derived preview counts ───────────────────────────────────────────────

  $: previewCounts =
    stage.name === "preview"
      ? {
          total: stage.preview.total_rows,
          valid: stage.preview.valid_rows,
          dupSku: stage.preview.duplicate_sku_count,
          dupBc: stage.preview.duplicate_barcode_count,
          missing: stage.preview.missing_required_count,
          create: stage.preview.create_product_count ?? 0,
          attach: stage.preview.attach_barcode_count ?? 0,
          already: stage.preview.already_attached_count ?? 0,
          releasedSku: (stage.preview as { released_sku_count?: number }).released_sku_count ?? 0,
          releasedBc: (stage.preview as { released_barcode_count?: number }).released_barcode_count ?? 0,
        }
      : {
          total: 0,
          valid: 0,
          dupSku: 0,
          dupBc: 0,
          missing: 0,
          create: 0,
          attach: 0,
          already: 0,
          releasedSku: 0,
          releasedBc: 0,
        };

  function importButtonLabel(counts: { create: number; attach: number }): string {
    if (counts.create > 0 && counts.attach > 0) {
      return $LL.csvImport.importButtonMixed({
        create: counts.create,
        attach: counts.attach,
      });
    }
    if (counts.attach > 0) {
      return counts.attach === 1
        ? $LL.csvImport.importButtonAttach({ n: counts.attach })
        : $LL.csvImport.importButtonAttach_plural({ n: counts.attach });
    }
    return counts.create === 1
      ? $LL.csvImport.importButtonCreate({ n: counts.create })
      : $LL.csvImport.importButtonCreate_plural({ n: counts.create });
  }
</script>

<!-- ── Stage: Select file (also visible behind the mapping dialog) ───────── -->
{#if stage.name === "select" || stage.name === "mapping"}
  <div class="page page-shell">
    <header class="page-header page-shell-header">
      <div class="heading-copy">
        <p class="page-shell-eyebrow">{$LL.nav.import()}</p>
        <h1 class="page-shell-title">{$LL.csvImport.pageTitle()}</h1>
        <p class="page-shell-subtitle">{$LL.csvImport.selectFileDesc()}</p>
      </div>
    </header>

    {#if errorMsg}
      <div class="messages">
        <Alert variant="error">{errorMsg}</Alert>
      </div>
    {/if}

    <div class="action-cards">
      <button
        type="button"
        class="action-card action-card-primary surface-card"
        onclick={selectAndPreview}
      >
        <span class="card-icon" aria-hidden="true">
          <Icon name="document-arrow-up" size="lg" />
        </span>
        <span class="card-copy">
          <span class="card-title">{$LL.csvImport.selectFile()}</span>
          <span class="card-desc">{$LL.csvImport.selectFileAction()}</span>
        </span>
      </button>

      <div class="action-card action-card-info surface-card">
        <span class="card-icon" aria-hidden="true">
          <Icon name="information-circle" size="lg" />
        </span>
        <span class="card-copy">
          <span class="card-title">{$LL.csvImport.expectedColumns()}</span>
          <span class="card-desc">
            {$LL.csvImport.required()}: <code>sku</code>, <code>description</code><br />
            {$LL.csvImport.optional()}: <code>primary_barcode</code> / <code>barcode</code>,
            <code>additional_barcodes</code>
            (<code>a;b</code> &rarr; <code>[a,b]</code>,
            <code>a\;b</code> &rarr; <code>[a;b]</code>,
            <code>a\\b</code> &rarr; <code>[a\b]</code>),
            <code>category</code>, <code>unit</code>, <code>alert_days_before</code>, <code>notes</code>
            <br />
            {$LL.csvImport.repeatSkuHint()}
          </span>
        </span>
      </div>
    </div>

    <div class="banner-stack">
      <Alert variant="info" role="status">
        <strong>{$LL.csvImport.tip()}</strong> {$LL.csvImport.tipText()}
      </Alert>
    </div>
  </div>

<!-- ── Stage: Preview ────────────────────────────────────────────────────── -->
{:else if stage.name === "preview"}
  {@const counts = previewCounts}
  {@const preview = stage.preview}
  <div class="page page-shell">
    <header class="page-header page-shell-header">
      <div class="heading-copy">
        <p class="page-shell-eyebrow">{$LL.nav.import()}</p>
        <h1 class="page-shell-title">{$LL.csvImport.importPreview()}</h1>
      </div>
      <div class="page-shell-actions">
        <Button variant="outline" size="sm" onclick={() => selectAndPreview()}>
          {$LL.csvImport.chooseDifferentFile()}
        </Button>
      </div>
    </header>

    {#if errorMsg}
      <div class="messages">
        <Alert variant="error">{errorMsg}</Alert>
      </div>
    {/if}

    <div class="import-grid">
      <div class="import-main">
        <!-- Conflict strategy -->
        <section class="surface-card panel-card" aria-labelledby="strategy-title">
          <header class="panel-head">
            <h2 id="strategy-title">{$LL.csvImport.conflictStrategy()}</h2>
          </header>
          <div class="strategy-cards">
            {#each strategies as s}
              <label class="strategy-card" class:selected={selectedStrategy === s.value}>
                <input
                  type="radio"
                  class="radio radio-primary radio-sm"
                  name="strategy"
                  value={s.value}
                  bind:group={selectedStrategy}
                />
                <span class="strategy-copy">
                  <span class="strategy-label">{s.label}</span>
                  <span class="strategy-desc">{s.desc}</span>
                </span>
              </label>
            {/each}
          </div>
        </section>

        <!-- Row detail table -->
        {#if preview.rows.length > 0}
          <section class="surface-card panel-card table-card" aria-labelledby="preview-rows-title">
            <header class="panel-head">
              <h2 id="preview-rows-title">{$LL.csvImport.rowDetails()}</h2>
            </header>
            <Table zebra scrollable size="dense" aria-label={$LL.csvImport.rowDetails()}>
              {#snippet head()}
                <tr>
                  <th>#</th>
                  <th>{$LL.csvImport.sku()}</th>
                  <th>{$LL.csvImport.description()}</th>
                  <th>{$LL.csvImport.barcode()}</th>
                  <th>{$LL.csvImport.status()}</th>
                  <th>{$LL.csvImport.detail()}</th>
                </tr>
              {/snippet}
              {#snippet body()}
                {#each preview.rows as row}
                  {@const badge = rowBadge(row.status)}
                  {@const detailMsg = rowDetailMessage(row)}
                  <tr class={badge.cls}>
                    <td class="row-num num">{row.row_index}</td>
                    <td class="cell-mono">{row.sku ?? "—"}</td>
                    <td>{row.description ?? "—"}</td>
                    <td class="cell-mono cell-muted">
                      {#if row.barcode || (row.additional_barcodes ?? []).length > 0}
                        {#if row.barcode}<div>{row.barcode}</div>{/if}
                        {#each (row.additional_barcodes ?? []) as extra}
                          <div>{extra}</div>
                        {/each}
                      {:else}
                        —
                      {/if}
                    </td>
                    <td><span class="badge {badge.cls}">{badge.label}</span></td>
                    <td class="detail-cell">{@html detailMsg}</td>
                  </tr>
                {/each}
              {/snippet}
            </Table>
          </section>
        {/if}
      </div>

      <!-- Summary + import action -->
      <aside class="import-side">
        <section class="surface-card panel-card summary-card" aria-labelledby="summary-title">
          <header class="panel-head">
            <h2 id="summary-title">{$LL.csvImport.importPreview()}</h2>
          </header>
          <ul class="summary-list">
            <li>
              <span>{$LL.csvImport.totalRows()}</span>
              <strong>{counts.total}</strong>
            </li>
            <li class="summary-ok">
              <span>{$LL.csvImport.valid()}</span>
              <strong>{counts.valid}</strong>
            </li>
            <li class="summary-info">
              <span>{$LL.csvImport.productsToCreate()}</span>
              <strong>{counts.create}</strong>
            </li>
            <li class="summary-info">
              <span>{$LL.csvImport.barcodesToAttach()}</span>
              <strong>{counts.attach}</strong>
            </li>
            {#if counts.already > 0}
              <li class="summary-ok">
                <span>{$LL.csvImport.alreadyAttached()}</span>
                <strong>{counts.already}</strong>
              </li>
            {/if}
            {#if counts.dupSku > 0}
              <li class="summary-warn">
                <span>{$LL.csvImport.duplicates.sku()}</span>
                <strong>{counts.dupSku}</strong>
              </li>
            {/if}
            {#if counts.dupBc > 0}
              <li class="summary-warn">
                <span>{$LL.csvImport.duplicates.barcode()}</span>
                <strong>{counts.dupBc}</strong>
              </li>
            {/if}
            {#if counts.missing > 0}
              <li class="summary-error">
                <span>{$LL.csvImport.missing()}</span>
                <strong>{counts.missing}</strong>
              </li>
            {/if}
            {#if counts.releasedSku > 0}
              <li class="summary-ok">
                <span>{$LL.csvImport.releasedSku?.() ?? "Released SKU"}</span>
                <strong>{counts.releasedSku}</strong>
              </li>
            {/if}
            {#if counts.releasedBc > 0}
              <li class="summary-ok">
                <span>{$LL.csvImport.releasedBarcode?.() ?? "Released BC"}</span>
                <strong>{counts.releasedBc}</strong>
              </li>
            {/if}
          </ul>
          <div class="summary-actions">
            <Button
              variant="primary"
              size="md"
              disabled={importingCommit || counts.create + counts.attach === 0}
              loading={importingCommit}
              onclick={handleImport}
            >
              {importingCommit ? $LL.csvImport.importing() : importButtonLabel(counts)}
            </Button>
          </div>
        </section>
      </aside>
    </div>
  </div>

<!-- ── Stage: Result ────────────────────────────────────────────────────── -->
{:else if stage.name === "result"}
  {@const result = stage.result}
  <div class="page page-shell">
    <header class="page-header page-shell-header">
      <div class="heading-copy">
        <p class="page-shell-eyebrow">{$LL.nav.import()}</p>
        <h1 class="page-shell-title">{$LL.csvImport.importComplete()}</h1>
      </div>
    </header>

    {#if errorMsg}
      <div class="messages">
        <Alert variant="error">{errorMsg}</Alert>
      </div>
    {/if}

    <div class="import-grid">
      <div class="import-main">
        {#if result.rows.length > 0}
          <section class="surface-card panel-card table-card" aria-labelledby="import-log-title">
            <header class="panel-head">
              <h2 id="import-log-title">{$LL.csvImport.importLog()}</h2>
            </header>
            <Table zebra scrollable size="dense" aria-label={$LL.csvImport.importLog()}>
              {#snippet head()}
                <tr>
                  <th>#</th>
                  <th>{$LL.csvImport.sku()}</th>
                  <th>{$LL.csvImport.description()}</th>
                  <th>{$LL.csvImport.barcode()}</th>
                  <th>{$LL.csvImport.status()}</th>
                  <th>{$LL.csvImport.detail()}</th>
                </tr>
              {/snippet}
              {#snippet body()}
                {#each result.rows as row}
                  {@const badge = outcomeBadge(row.outcome)}
                  <tr class={badge.cls}>
                    <td class="row-num num">{row.row_index}</td>
                    <td class="cell-mono">{row.sku || "—"}</td>
                    <td>{row.description || "—"}</td>
                    <td class="cell-mono cell-muted">{row.barcode || "—"}</td>
                    <td><span class="badge {badge.cls}">{badge.label}</span></td>
                    <td class="detail-cell">{outcomeReason(row)}</td>
                  </tr>
                {/each}
              {/snippet}
            </Table>
          </section>
        {/if}
      </div>

      <aside class="import-side">
        <section class="surface-card panel-card summary-card" aria-labelledby="result-summary-title">
          <header class="panel-head">
            <h2 id="result-summary-title">{$LL.csvImport.importComplete()}</h2>
          </header>
          <ul class="summary-list">
            <li class="summary-ok">
              <span>{$LL.csvImport.created()}</span>
              <strong>{result.created}</strong>
            </li>
            {#if result.attached > 0}
              <li class="summary-info">
                <span>{$LL.csvImport.attached()}</span>
                <strong>{result.attached}</strong>
              </li>
            {/if}
            {#if stage.strategy === "update" && result.updated > 0}
              <li class="summary-info">
                <span>{$LL.csvImport.updated()}</span>
                <strong>{result.updated}</strong>
              </li>
            {/if}
            {#if result.skipped > 0}
              <li class="summary-warn">
                <span>{$LL.csvImport.skipped()}</span>
                <strong>{result.skipped}</strong>
              </li>
            {/if}
            {#if result.invalid > 0}
              <li class="summary-error">
                <span>{$LL.csvImport.invalid()}</span>
                <strong>{result.invalid}</strong>
              </li>
            {/if}
          </ul>
          <div class="summary-actions">
            <Button variant="outline" size="md" onclick={() => (stage = { name: "select" })}>
              {$LL.csvImport.importAnotherFile()}
            </Button>
          </div>
        </section>
      </aside>
    </div>
  </div>
{/if}

{#if stage.name === "mapping"}
  <ColumnMapper
    headers={stage.headers}
    initialMapping={stage.mapping}
    onApply={handleMappingConfirm}
    onCancel={() => (stage = { name: "select" })}
  />
{/if}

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
    margin-bottom: 14px;
  }

  /* ── Select stage ──────────────────────────────────────────────────────── */

  .action-cards {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.1fr);
    gap: 16px;
    margin-bottom: 16px;
  }

  .action-card {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 18px 20px;
    min-width: 0;
    color: var(--color-base-content);
    font: inherit;
    text-align: left;
  }

  button.action-card {
    appearance: none;
    cursor: pointer;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .action-card-primary {
    background: var(--app-soft-primary);
    border-color: color-mix(in oklch, var(--color-primary) 38%, var(--color-base-300));
  }

  .action-card-primary:hover {
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  .action-card-primary:focus-visible {
    outline: 2px solid var(--color-primary);
    outline-offset: 2px;
  }

  .action-card-info {
    background: var(--color-base-100);
  }

  .card-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    flex: none;
    border-radius: var(--radius-field);
    background: var(--color-base-200);
    color: var(--color-primary);
  }

  .action-card-primary .card-icon {
    background: var(--color-base-100);
  }

  .card-copy {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .card-title {
    font-size: 0.9375rem;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .card-desc {
    font-size: 0.8125rem;
    line-height: 1.55;
    color: var(--app-muted);
  }

  .card-desc code {
    font-family: var(--font-mono);
    font-size: 0.85em;
  }

  .banner-stack {
    margin-bottom: 16px;
  }

  /* ── Preview / result panels ──────────────────────────────────────────── */

  .import-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(280px, 340px);
    gap: 16px;
    align-items: start;
  }

  .import-main {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .import-side {
    min-width: 0;
  }

  .panel-card {
    overflow: hidden;
    min-width: 0;
  }

  .panel-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-200);
  }

  .panel-head h2 {
    margin: 0;
    font-size: 0.9375rem;
    font-weight: 700;
  }

  /* ── Strategy cards ───────────────────────────────────────────────────── */

  .strategy-cards {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
    padding: 14px;
  }

  .strategy-card {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 12px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    cursor: pointer;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft);
  }

  .strategy-card:hover {
    border-color: var(--app-field-line);
  }

  .strategy-card.selected {
    border-color: var(--color-primary);
    background: var(--app-soft-primary);
    box-shadow: inset 0 0 0 1px var(--color-primary);
  }

  .strategy-card input {
    flex: none;
    margin-top: 2px;
    accent-color: var(--color-primary);
  }

  .strategy-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .strategy-label {
    font-size: 0.8125rem;
    font-weight: 600;
    line-height: 1.35;
  }

  .strategy-desc {
    font-size: 0.75rem;
    line-height: 1.45;
    color: var(--app-muted);
  }

  /* ── Summary card ─────────────────────────────────────────────────────── */

  .summary-list {
    list-style: none;
    margin: 0;
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .summary-list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 10px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    font-size: 0.8125rem;
  }

  .summary-list li strong {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }

  .summary-list li.summary-ok {
    background: var(--app-soft-success);
    border-color: color-mix(in oklch, var(--color-success) 40%, transparent);
  }

  .summary-list li.summary-warn {
    background: var(--app-soft-warning);
    border-color: color-mix(in oklch, var(--color-warning) 45%, transparent);
  }

  .summary-list li.summary-error {
    background: var(--app-soft-error);
    border-color: color-mix(in oklch, var(--color-error) 40%, transparent);
  }

  .summary-list li.summary-info {
    background: var(--app-soft-info);
    border-color: color-mix(in oklch, var(--color-info) 40%, transparent);
  }

  .summary-actions {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 0 12px 12px;
  }

  .summary-actions :global(.btn) {
    width: 100%;
  }

  /* ── Tables ───────────────────────────────────────────────────────────── */

  .table-card :global(table) {
    font-size: 0.8125rem;
  }

  .row-num {
    width: 44px;
    color: var(--app-muted);
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }

  .cell-mono {
    font-family: var(--font-mono);
    font-size: 0.75rem;
    color: var(--color-base-content);
  }

  .cell-muted {
    color: var(--app-muted);
  }

  .detail-cell {
    max-width: 280px;
    font-size: 0.75rem;
    line-height: 1.45;
    color: var(--app-muted);
    overflow-wrap: anywhere;
  }

  .detail-cell :global(code) {
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--color-base-200);
    color: var(--color-base-content);
    font-family: var(--font-mono);
    font-size: 0.9em;
  }

  .badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 2px 8px;
    border: 1px solid var(--color-base-300);
    border-radius: 9999px;
    background: var(--color-base-100);
    color: var(--color-base-content);
    font-size: 0.6875rem;
    font-weight: 600;
    line-height: 1.4;
    white-space: nowrap;
  }

  /* Row tints share the same class names as the badge modifiers. Only
     the background/foreground apply to <tr>; the .badge selector adds
     the pill chrome to <span>. */
  .badge-ok {
    background: var(--app-soft-success);
    color: var(--color-base-content);
  }

  .badge-warn {
    background: var(--app-soft-warning);
    color: var(--color-base-content);
  }

  .badge-error {
    background: var(--app-soft-error);
    color: var(--color-base-content);
  }

  .badge-info {
    background: var(--app-soft-info);
    color: var(--color-base-content);
  }

  .badge.badge-ok {
    border-color: color-mix(in oklch, var(--color-success) 45%, transparent);
  }

  .badge.badge-warn {
    border-color: color-mix(in oklch, var(--color-warning) 50%, transparent);
  }

  .badge.badge-error {
    border-color: color-mix(in oklch, var(--color-error) 45%, transparent);
  }

  .badge.badge-info {
    border-color: color-mix(in oklch, var(--color-info) 45%, transparent);
  }

  code {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--color-base-200);
    color: var(--color-base-content);
    font-family: var(--font-mono);
    font-size: 0.85em;
    overflow-wrap: anywhere;
  }

  @media (max-width: 1180px) {
    .import-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (max-width: 860px) {
    .action-cards,
    .strategy-cards {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .action-card,
    .strategy-card {
      transition: none;
    }
  }
</style>
