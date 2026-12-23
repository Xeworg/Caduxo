<!--
  BackupRestorePage.svelte — backup export + restore validation flow.

  Visual slice for the unified Caduxo artboard (design/caduxo-next/04):
  page header rhythm, restore/export/about surface cards in the wide
  restore + 360px export grid, warning banner, validation summary,
  check rows with soft semantic marks, destructive confirmation box
  and info-list styling. Every production backend call, native dialog,
  check-code localization, validation/restore state, reload-on-success,
  loading label and localized string is preserved.
-->
<script lang="ts">
  import {
    exportBackupWithDialog,
    validateBackupWithDialog,
    restoreBackup,
    type RestoreValidation,
  } from "../lib/backup_restore.js";
  import Button from "./ui/Button.svelte";
  import Alert from "./ui/Alert.svelte";
  import Table from "./ui/Table.svelte";
  import Icon from "./ui/Icon.svelte";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";

  // ─── State ────────────────────────────────────────────────────────────────

  let exporting = false;
  let exportError = "";
  let exportSuccess = "";

  let validating = false;
  let validation: RestoreValidation | null = null;
  let selectedBackupPath = "";
  let validationError = "";

  let restoring = false;
  let restoreError = "";
  let showRestoreConfirm = false;

  // ─── Handlers ─────────────────────────────────────────────────────────────

  async function handleExport() {
    exporting = true;
    exportError = "";
    exportSuccess = "";

    try {
      const result = await exportBackupWithDialog();
      if (result) {
        const kb = (result.bytes / 1024).toFixed(1);
        exportSuccess = $LL.backupRestore.exportSuccess({
          path: result.path,
          kb,
          schema: result.schemaVersion,
        });
      }
      // null means cancelled
    } catch (e) {
      exportError = humanizeError(e);
    } finally {
      exporting = false;
    }
  }

  async function handleValidate() {
    validating = true;
    validation = null;
    selectedBackupPath = "";
    validationError = "";
    showRestoreConfirm = false;
    restoreError = "";

    try {
      const result = await validateBackupWithDialog();
      if (result) {
        selectedBackupPath = result.path;
        validation = result.validation;
        if (!result.validation.canRestore) {
          showRestoreConfirm = false;
        }
      }
    } catch (e) {
      validationError = humanizeError(e);
    } finally {
      validating = false;
    }
  }

  function openRestoreConfirm() {
    showRestoreConfirm = true;
    restoreError = "";
  }

  async function handleRestore() {
    restoring = true;
    restoreError = "";

    try {
      await restoreBackup({
        backupPath: selectedBackupPath,
        confirmed: true,
      });
      // On success, reload the page to reflect restored data
      window.location.reload();
    } catch (e) {
      restoreError = humanizeError(e);
    } finally {
      restoring = false;
    }
  }

  function formatBytes(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  }

  /**
   * Stable check codes emitted by the backend. Must stay in lock-step with
   * the `CHECK_CODE_*` constants in
   * `src-tauri/src/services/backup_restore.rs`. See the matching
   * `backupRestore.checks` i18n namespace for the localized strings.
   */
  const CHECK_CODES = {
    fileNotFound: "file_not_found",
    sqliteHeaderValid: "sqlite_header_valid",
    sqliteHeaderInvalid: "sqlite_header_invalid",
    requiredTablesPresent: "required_tables_present",
    requiredTablesMissing: "required_tables_missing",
    schemaVersionDetected: "schema_version_detected",
    integrityCheckOk: "integrity_check_ok",
    integrityCheckFailed: "integrity_check_failed",
    schemaCheckFailed: "schema_check_failed",
    schemaVersionInvalid: "schema_version_invalid",
    schemaVersionCompatible: "schema_version_compatible",
    migrationHistoryInvalid: "migration_history_invalid",
    schemaVersionUnsupported: "schema_version_unsupported",
    foreignKeyCheckFailed: "foreign_key_check_failed",
    sourceSidecarsPresent: "source_sidecars_present",
    legacyUpgradeRequired: "legacy_schema_upgrade_required",
    packageValid: "package_valid",
    packageHeaderInvalid: "package_header_invalid",
    packageVersionUnsupported: "package_version_unsupported",
    packageLengthMismatch: "package_length_mismatch",
    packageChecksumMismatch: "package_checksum_mismatch",
  } as const;

  /**
   * Number of tables the backend requires at the latest schema. Mirrors the
   * latest-schema required-table set in `services::backup_restore`; used only
   * as a fallback when the backend check message does not include its count.
   */
  const REQUIRED_TABLES_COUNT = 15;

  /** Stable backend check codes split into passing / failing marks. */
  const PASSING_CHECK_CODES = new Set<string>([
    CHECK_CODES.sqliteHeaderValid,
    CHECK_CODES.requiredTablesPresent,
    CHECK_CODES.schemaVersionDetected,
    CHECK_CODES.integrityCheckOk,
    CHECK_CODES.schemaVersionCompatible,
    CHECK_CODES.legacyUpgradeRequired,
    CHECK_CODES.packageValid,
  ]);

  const FAILING_CHECK_CODES = new Set<string>([
    CHECK_CODES.fileNotFound,
    CHECK_CODES.sqliteHeaderInvalid,
    CHECK_CODES.requiredTablesMissing,
    CHECK_CODES.integrityCheckFailed,
    CHECK_CODES.schemaCheckFailed,
    CHECK_CODES.schemaVersionInvalid,
    CHECK_CODES.migrationHistoryInvalid,
    CHECK_CODES.schemaVersionUnsupported,
    CHECK_CODES.foreignKeyCheckFailed,
    CHECK_CODES.sourceSidecarsPresent,
    CHECK_CODES.packageHeaderInvalid,
    CHECK_CODES.packageVersionUnsupported,
    CHECK_CODES.packageLengthMismatch,
    CHECK_CODES.packageChecksumMismatch,
  ]);

  function checkOk(code: string | null | undefined): boolean | null {
    if (!code) return null;
    if (PASSING_CHECK_CODES.has(code)) return true;
    if (FAILING_CHECK_CODES.has(code)) return false;
    return null;
  }

  /**
   * Resolves a backend check code to a localized string, falling back to
   * the raw `fallback` text when the code is missing or unknown. Schema
   * version placeholders are extracted from the fallback so the localized
   * "Schema version: N" message carries the same N the backend reports.
   */
  function localizeCheck(
    code: string | null | undefined,
    fallback: string,
  ): string {
    switch (code) {
      case CHECK_CODES.fileNotFound:
        return $LL.backupRestore.checks.fileNotFound();
      case CHECK_CODES.sqliteHeaderValid:
        return $LL.backupRestore.checks.sqliteHeaderValid();
      case CHECK_CODES.sqliteHeaderInvalid:
        return $LL.backupRestore.checks.sqliteHeaderInvalid();
      case CHECK_CODES.requiredTablesPresent: {
        const match = fallback.match(/All\s+(\d+)\s+required tables present/);
        return $LL.backupRestore.checks.requiredTablesPresent({
          n: match?.[1] ?? REQUIRED_TABLES_COUNT,
        });
      }
      case CHECK_CODES.requiredTablesMissing:
        return $LL.backupRestore.checks.requiredTablesMissing();
      case CHECK_CODES.schemaVersionDetected: {
        const match = fallback.match(/Schema version:\s*(-?\d+)/);
        return $LL.backupRestore.checks.schemaVersionDetected({
          v: match?.[1] ?? "0",
        });
      }
      case CHECK_CODES.integrityCheckOk:
        return $LL.backupRestore.checks.integrityCheckOk();
      case CHECK_CODES.integrityCheckFailed:
        return $LL.backupRestore.checks.integrityCheckFailed();
      case CHECK_CODES.schemaCheckFailed:
        return $LL.backupRestore.checks.schemaCheckFailed();
      case CHECK_CODES.schemaVersionInvalid: {
        const match = fallback.match(/Schema version\s*(-?\d+)/);
        return $LL.backupRestore.checks.schemaVersionInvalid({
          v: match?.[1] ?? "0",
        });
      }
      case CHECK_CODES.schemaVersionCompatible:
        return $LL.backupRestore.checks.schemaVersionCompatible();
      case CHECK_CODES.migrationHistoryInvalid:
        return $LL.backupRestore.checks.migrationHistoryInvalid();
      case CHECK_CODES.schemaVersionUnsupported: {
        const match = fallback.match(/Schema version\s+(-?\d+)/);
        const maxMatch = fallback.match(/maximum\s+(-?\d+)/);
        return $LL.backupRestore.checks.schemaVersionUnsupported({
          v: match?.[1] ?? "?",
          max: maxMatch?.[1] ?? "?",
        });
      }
      case CHECK_CODES.foreignKeyCheckFailed:
        return $LL.backupRestore.checks.foreignKeyCheckFailed();
      case CHECK_CODES.sourceSidecarsPresent: {
        const match = fallback.match(/sidecar state \(([^)]+)\)/);
        return $LL.backupRestore.checks.sourceSidecarsPresent({
          sidecars: match?.[1] ?? "SQLite",
        });
      }
      case CHECK_CODES.legacyUpgradeRequired: {
        const match = fallback.match(/schema v(-?\d+) will be upgraded to v(-?\d+)/);
        return $LL.backupRestore.checks.legacyUpgradeRequired({
          from: match?.[1] ?? "?",
          to: match?.[2] ?? "?",
        });
      }
      case CHECK_CODES.packageValid:
        return $LL.backupRestore.checks.packageValid();
      case CHECK_CODES.packageHeaderInvalid:
        return $LL.backupRestore.checks.packageHeaderInvalid();
      case CHECK_CODES.packageVersionUnsupported:
        return $LL.backupRestore.checks.packageVersionUnsupported();
      case CHECK_CODES.packageLengthMismatch:
        return $LL.backupRestore.checks.packageLengthMismatch();
      case CHECK_CODES.packageChecksumMismatch:
        return $LL.backupRestore.checks.packageChecksumMismatch();
      default:
        return fallback;
    }
  }
</script>

<div class="page page-shell backup-page">
  <header class="page-header page-shell-header">
    <div class="heading-copy">
      <p class="page-shell-eyebrow">{$LL.shell.navGroups.data()}</p>
      <h1 class="page-shell-title">{$LL.backupRestore.pageTitle()}</h1>
    </div>
  </header>

  <div class="backup-layout">
    <!-- ─── Restore ─────────────────────────────────────────────────────── -->
    <section
      class="surface-card backup-card backup-restore"
      aria-labelledby="backup-restore-title"
    >
      <h2 id="backup-restore-title" class="backup-card-title">
        {$LL.backupRestore.restoreSection()}
      </h2>
      <p class="backup-lead">
        <strong>{$LL.backupRestore.destructiveOp()}</strong>
        {$LL.backupRestore.restoreWarning()}
      </p>

      <div class="backup-banner">
        <Alert variant="warning" role="alert">
          {$LL.backupRestore.restoreDangerBanner()}
        </Alert>
      </div>

      {#if !validation}
        <div class="backup-actions">
          <Button
            variant="outline"
            size="md"
            onclick={handleValidate}
            disabled={validating}
            loading={validating}
          >
            {#snippet iconStart()}
              <Icon name="document-magnifying-glass" size="sm" />
            {/snippet}
            {validating ? $LL.backupRestore.selecting() : $LL.backupRestore.selectBackupFile()}
          </Button>
        </div>

        {#if validationError}
          <div class="backup-alert">
            <Alert variant="error">{validationError}</Alert>
          </div>
        {/if}
      {:else}
        <div class="backup-validation" aria-live="polite">
          <h3 class="validation-title">
            {validation.canRestore
              ? validation.requiresUpgrade
                ? $LL.backupRestore.legacyBackupValidated()
                : $LL.backupRestore.backupValidated()
              : $LL.backupRestore.cannotRestore()}
          </h3>

          <div class="checks-wrap">
            <!--
              Per-check validation summary rendered as a body-only Table
              primitive (no <thead>): each row renders one localized check
              line with a decorative semantic mark. Snippet bodies do not
              inherit the parent `{#if validation}` narrowing for TS flow
              analysis, so re-bind through a local guard below.
            -->
            <Table
              aria-label={validation.canRestore
                ? validation.requiresUpgrade
                  ? $LL.backupRestore.legacyBackupValidated()
                  : $LL.backupRestore.backupValidated()
                : $LL.backupRestore.cannotRestore()}
            >
              {#snippet body()}
                {#if validation}
                  {#each validation.checks as check, i}
                    {@const code = validation.checkCodes[i]}
                    {@const ok = checkOk(code)}
                    <tr>
                      <td class="check-cell">
                        <div
                          class="check-item"
                          data-ok={ok === null ? undefined : String(ok)}
                        >
                          <span class="check-mark" aria-hidden="true">
                            {ok === false ? "✕" : ok === true ? "✓" : "•"}
                          </span>
                          <span class="check-text">{localizeCheck(code, check)}</span>
                        </div>
                      </td>
                    </tr>
                  {/each}
                {/if}
              {/snippet}
            </Table>
          </div>

          {#if validation.canRestore && validation.requiresUpgrade}
            <div class="backup-alert backup-legacy-notice" role="status">
              <Alert variant="warning">
                {$LL.backupRestore.legacyBackupNotice({
                  from: String(validation.detectedSchemaVersion ?? "?"),
                  to: String(validation.latestSchemaVersion ?? "?"),
                })}
              </Alert>
            </div>
          {/if}

          {#if validation.canRestore}
            {#if !showRestoreConfirm}
              <div class="backup-actions soft-danger">
                <Button variant="danger" size="md" onclick={openRestoreConfirm}>
                  {#snippet iconStart()}
                    <Icon name="arrow-uturn-left" size="sm" />
                  {/snippet}
                  {$LL.backupRestore.restoreButton()}
                </Button>
              </div>
            {:else}
              <!-- Explicit destructive confirmation -->
              <div
                class="confirm-box"
                role="group"
                aria-labelledby="backup-confirm-prompt"
              >
                <p id="backup-confirm-prompt">
                  <strong>{$LL.common.confirm()}</strong>
                  {$LL.backupRestore.restoreConfirmPrompt()}
                </p>
                {#if validation.requiresUpgrade}
                  <p class="confirm-legacy">
                    {$LL.backupRestore.legacyRestoreConfirm({
                      from: String(validation.detectedSchemaVersion ?? "?"),
                      to: String(validation.latestSchemaVersion ?? "?"),
                    })}
                  </p>
                {/if}
                <div class="confirm-actions soft-danger">
                  <Button
                    variant="danger"
                    size="md"
                    onclick={handleRestore}
                    disabled={restoring}
                    loading={restoring}
                  >
                    {#snippet iconStart()}
                      <Icon name="exclamation-triangle" size="sm" />
                    {/snippet}
                    {restoring ? $LL.backupRestore.restoring() : $LL.backupRestore.restoreData()}
                  </Button>
                  <Button
                    variant="outline"
                    size="md"
                    onclick={() => { showRestoreConfirm = false; }}
                  >
                    {$LL.common.cancel()}
                  </Button>
                </div>
                {#if restoreError}
                  <div class="backup-alert">
                    <Alert variant="error">{restoreError}</Alert>
                  </div>
                {/if}
              </div>
            {/if}
          {:else}
            <!-- Validation failed -->
            <div class="backup-actions">
              <Button
                variant="outline"
                size="md"
                onclick={() => { validation = null; selectedBackupPath = ""; }}
              >
                {#snippet iconStart()}
                  <Icon name="document-magnifying-glass" size="sm" />
                {/snippet}
                {$LL.backupRestore.chooseDifferentFile()}
              </Button>
            </div>
          {/if}
        </div>
      {/if}
    </section>

    <!-- ─── Export ─────────────────────────────────────────────────────── -->
    <section
      class="surface-card backup-card backup-export"
      aria-labelledby="backup-export-title"
    >
      <h2 id="backup-export-title" class="backup-card-title">
        {$LL.backupRestore.exportSection()}
      </h2>
      <p class="backup-lead">{$LL.backupRestore.exportDesc()}</p>

      <div class="backup-actions">
        <Button
          variant="primary"
          size="md"
          onclick={handleExport}
          disabled={exporting}
          loading={exporting}
        >
          {#snippet iconStart()}
            <Icon name="document-arrow-down" size="sm" />
          {/snippet}
          {exporting ? $LL.backupRestore.exporting() : $LL.backupRestore.exportButton()}
        </Button>
      </div>

      {#if exportSuccess}
        <div class="backup-alert">
          <Alert variant="success" role="status">{exportSuccess}</Alert>
        </div>
      {/if}

      {#if exportError}
        <div class="backup-alert">
          <Alert variant="error">{exportError}</Alert>
        </div>
      {/if}
    </section>

    <!-- ─── Help ───────────────────────────────────────────────────────── -->
    <section
      class="surface-card backup-card backup-about"
      aria-labelledby="backup-about-title"
    >
      <h2 id="backup-about-title" class="backup-card-title">
        {$LL.backupRestore.aboutSection()}
      </h2>
      <dl class="info-list">
        <dt>{$LL.backupRestore.includesQ()}</dt>
        <dd>{$LL.backupRestore.includesA()}</dd>

        <dt>{$LL.backupRestore.formatsQ()}</dt>
        <dd>{$LL.backupRestore.formatsA()}</dd>

        <dt>{$LL.backupRestore.howOftenQ()}</dt>
        <dd>{$LL.backupRestore.howOftenA()}</dd>

        <dt>{$LL.backupRestore.whereQ()}</dt>
        <dd>{$LL.backupRestore.whereA()}</dd>

        <dt>{$LL.backupRestore.locationQ()}</dt>
        <dd>{$LL.backupRestore.locationA()}</dd>
      </dl>
    </section>
  </div>
</div>

<style>
  .backup-page {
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
    .backup-page {
      animation: none;
    }
  }

  .heading-copy {
    min-width: 0;
  }

  .backup-layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 360px;
    grid-template-areas:
      "restore export"
      "about .";
    gap: 16px;
    align-items: start;
  }

  .backup-card {
    min-width: 0;
    padding: 16px;
  }

  .backup-export {
    grid-area: export;
  }

  .backup-restore {
    grid-area: restore;
  }

  .backup-about {
    grid-area: about;
  }

  .backup-card-title {
    margin: 0;
    font-size: 0.9375rem;
    line-height: 1.35;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .backup-lead {
    margin: 4px 0 0;
    font-size: 0.8125rem;
    color: var(--app-muted);
    line-height: 1.5;
  }

  .backup-lead strong {
    color: var(--color-base-content);
    font-weight: 600;
  }

  .backup-banner {
    margin-top: 12px;
  }

  .backup-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 12px;
  }

  .backup-alert {
    margin-top: 12px;
  }

  .backup-validation {
    margin-top: 12px;
    padding: 14px;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-200);
  }

  .validation-title {
    margin: 0;
    font-size: 0.9375rem;
    line-height: 1.35;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .checks-wrap {
    margin-top: 10px;
  }

  .checks-wrap :global(.cx-table) {
    width: 100%;
    border-collapse: separate;
    border-spacing: 0 4px;
    font-size: 0.75rem;
  }

  .check-cell {
    padding: 0;
    border: 0;
    background: transparent;
  }

  .check-item {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    padding: 6px 8px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    font-size: 0.75rem;
    line-height: 1.4;
  }

  .check-mark {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    border: 1px solid var(--app-line);
    border-radius: 9999px;
    font-size: 0.625rem;
    font-weight: 700;
    color: var(--color-base-content);
  }

  .check-item[data-ok="true"] .check-mark {
    background: color-mix(in srgb, var(--color-success) 18%, var(--color-base-100));
    border-color: var(--color-success);
  }

  .check-item[data-ok="false"] .check-mark {
    background: color-mix(in srgb, var(--color-error) 18%, var(--color-base-100));
    border-color: var(--color-error);
  }

  .check-text {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .confirm-box {
    margin-top: 12px;
    padding: 12px;
    border: 1px solid var(--color-error);
    border-radius: var(--radius-field);
    background: color-mix(in srgb, var(--color-error) 18%, var(--color-base-100));
  }

  .confirm-box p {
    margin: 0;
    font-size: 0.8125rem;
    line-height: 1.5;
  }

  .confirm-box .confirm-legacy {
    margin-top: 6px;
    font-weight: 600;
  }

  .confirm-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
  }

  .soft-danger :global(.btn-error:not(:disabled)) {
    background: color-mix(in srgb, var(--color-error) 18%, var(--color-base-100));
    border-color: var(--color-error);
    color: var(--color-base-content);
  }

  .soft-danger :global(.btn-error:not(:disabled):hover) {
    background: color-mix(in srgb, var(--color-error) 24%, var(--color-base-100));
  }

  .info-list {
    display: grid;
    grid-template-columns: minmax(0, auto) minmax(0, 1fr);
    gap: 8px 14px;
    margin: 12px 0 0;
    font-size: 0.75rem;
  }

  .info-list dt {
    font-weight: 600;
    color: var(--color-base-content);
  }

  .info-list dd {
    margin: 0;
    color: var(--app-muted);
    line-height: 1.5;
  }

  @media (max-width: 1180px) {
    .backup-layout {
      grid-template-columns: minmax(0, 1fr);
      grid-template-areas:
        "restore"
        "export"
        "about";
    }
  }

  @media (max-width: 760px) {
    .info-list {
      grid-template-columns: 1fr;
      gap: 2px 0;
    }

    .info-list dd {
      margin-bottom: 8px;
    }
  }
</style>
