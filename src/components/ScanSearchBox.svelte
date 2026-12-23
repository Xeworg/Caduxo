<script lang="ts">
  import {
    findProductByScan,
    type ScanSearchResult,
    type ScanFoundResult,
    type ScanNotFoundResult,
  } from "../lib/products.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";

  // ── Props ─────────────────────────────────────────────────────────────────────

  /** Text shown as placeholder in the input field. */
  export let placeholder = "";
  /** Called when a barcode or SKU matches — caller decides the next step. */
  export let onFound: (productId: string, hasLots: boolean) => void;
  /** Called when nothing matched — caller opens quick-create. */
  export let onNotFound: (scannedValue: string) => void;

  // ── State ─────────────────────────────────────────────────────────────────────

  let scanValue = "";
  let scanning = false;
  let errorMsg = "";

  // ── Handler ──────────────────────────────────────────────────────────────────

  /**
   * Triggers on every Enter keypress in the scan input.
   *
   * Flow:
   * 1. Trim and guard empty input.
   * 2. Call `findProductByScan` (barcode-first, then SKU-second exact lookup).
   * 3. On Found → call `onFound(productId, hasLots)`.
   * 4. On NotFound → call `onNotFound(scannedValue)`.
   *
   * No logging of raw SKU / barcode / scan strings per engineering safety rules.
   */
  async function handleScan() {
    const value = scanValue.trim();
    if (!value) return;

    scanning = true;
    errorMsg = "";
    try {
      const result: ScanSearchResult = await findProductByScan(value);
      if (result.match_type === "not_found") {
        onNotFound(value);
      } else {
        const found = result as ScanFoundResult;
        onFound(found.product.id, found.has_lots);
      }
      // Clear the input after a successful scan regardless of outcome.
      scanValue = "";
    } catch (e) {
      errorMsg = $LL.scan.searchError({ msg: humanizeError(e) });
    } finally {
      scanning = false;
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      handleScan();
    }
  }
</script>

<div class="scan-box">
  <span class="scan-icon" aria-hidden="true">
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.75"
      stroke-linecap="round"
      stroke-linejoin="round"
      focusable="false"
    >
      <circle cx="11" cy="11" r="7"></circle>
      <path d="m20 20-3.5-3.5"></path>
    </svg>
  </span>
  <input
    type="text"
    class="scan-input"
    class:scanning
    bind:value={scanValue}
    {placeholder}
    disabled={scanning}
    autocomplete="off"
    autocorrect="off"
    autocapitalize="off"
    spellcheck="false"
    on:keydown={handleKeydown}
    aria-label={$LL.scan.ariaLabel()}
    title={$LL.scan.title()}
  />

  {#if scanning}
    <span class="scan-spinner" aria-hidden="true"></span>
  {/if}

  {#if errorMsg}
    <span class="scan-error" role="alert">{errorMsg}</span>
  {/if}
</div>

<style>
  .scan-box {
    position: relative;
    display: flex;
    align-items: center;
    flex: 1;
    width: 100%;
    min-width: 0;
  }

  .scan-icon {
    position: absolute;
    left: 12px;
    top: 50%;
    display: inline-flex;
    color: var(--app-muted);
    pointer-events: none;
    transform: translateY(-50%);
  }

  .scan-icon svg {
    display: block;
    width: 16px;
    height: 16px;
  }

  .scan-input {
    width: 100%;
    height: 40px;
    padding: 0 40px 0 36px;
    border: 1px solid var(--app-field-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    font-family: inherit;
    font-size: 0.875rem;
    line-height: 1.2;
    outline: none;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft);
  }

  .scan-input::placeholder {
    color: var(--app-muted-65);
    opacity: 1;
  }

  .scan-box:focus-within .scan-input,
  .scan-input:focus {
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  .scan-input.scanning {
    background: var(--color-base-200);
    color: var(--app-muted);
  }

  .scan-input:disabled {
    cursor: default;
  }

  .scan-spinner {
    position: absolute;
    right: 12px;
    width: 16px;
    height: 16px;
    border: 2px solid var(--color-base-300);
    border-top-color: var(--color-primary);
    border-radius: 50%;
    animation: spin calc(var(--duration-slow) + var(--duration-slow)) linear infinite;
    pointer-events: none;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .scan-spinner {
      animation: none;
    }
  }

  .scan-error {
    position: absolute;
    right: 0;
    top: calc(100% + 4px);
    z-index: 10;
    max-width: min(100%, 420px);
    padding: 6px 9px;
    border: 1px solid var(--color-error);
    border-left-width: 3px;
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--app-error-text);
    font-size: 0.75rem;
    line-height: 1.4;
    box-shadow: var(--app-shadow-pop);
  }
</style>
