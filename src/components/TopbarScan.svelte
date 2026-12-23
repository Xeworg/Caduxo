<script lang="ts">
  import { LL } from "../i18n/i18n-svelte.js";
  import { locale } from "../i18n/locale.svelte.js";
  import { humanizeError } from "../lib/errors.js";
  import { scannerNavigation } from "../lib/navigation.js";
  import { resolveScannerCode } from "../lib/scanner.js";
  import {
    normalizeTopbarScanValue,
    planTopbarScan,
  } from "../lib/topbarScan.js";
  import Button from "./ui/Button.svelte";

  let query = $state("");
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");
  let inputEl: HTMLInputElement | undefined = $state();

  function clearFeedback() {
    if (error) error = "";
    if (notice) notice = "";
  }

  async function handleSubmit() {
    const value = normalizeTopbarScanValue(query);
    if (!value) {
      notice = "";
      error = $LL.shell.scan.empty();
      queueMicrotask(() => inputEl?.focus());
      return;
    }
    busy = true;
    error = "";
    notice = "";
    try {
      const result = await resolveScannerCode(
        { scanned_value: value },
        locale.current,
      );
      const plan = planTopbarScan(result);
      if (plan.kind === "no-lots") {
        notice = $LL.shell.scan.noLots({ sku: plan.sku });
        return;
      }
      scannerNavigation.set(plan.request);
      query = "";
    } catch (e) {
      error = $LL.shell.scan.error({
        msg: humanizeError(e) || $LL.errors.generic(),
      });
    } finally {
      busy = false;
    }
  }
</script>

<div class="topbar-scan">
  <form
    class="scan-form"
    role="search"
    aria-label={$LL.shell.scan.formAria()}
    onsubmit={(event) => {
      event.preventDefault();
      void handleSubmit();
    }}
  >
    <svg
      class="scan-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.75"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path
        d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"
      ></path>
      <path d="M7 8v8M10 8v8M13 8v8M17 8v8"></path>
    </svg>
    <input
      bind:this={inputEl}
      bind:value={query}
      class="scan-input"
      type="search"
      autocomplete="off"
      autocorrect="off"
      autocapitalize="off"
      spellcheck="false"
      placeholder={$LL.shell.scan.placeholder()}
      aria-label={$LL.shell.scan.inputAria()}
      disabled={busy}
      oninput={clearFeedback}
    />
    <Button
      variant="primary"
      size="sm"
      type="submit"
      disabled={busy}
      loading={busy}
    >
      {busy ? $LL.shell.scan.searching() : $LL.shell.scan.submit()}
    </Button>
  </form>

  {#if error}
    <p class="scan-feedback scan-feedback-error" role="alert">{error}</p>
  {:else if notice}
    <p class="scan-feedback" role="status">{notice}</p>
  {/if}
</div>

<style>
  .topbar-scan {
    position: relative;
    flex: 1 1 420px;
    max-width: 560px;
    min-width: 0;
  }

  .scan-form {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 4px 4px 10px;
    border: 1px solid var(--app-field-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      box-shadow var(--duration-fast) var(--ease-out-soft);
  }

  .scan-form:focus-within {
    border-color: var(--color-primary);
    box-shadow: var(--app-shadow-focus);
  }

  .scan-icon {
    width: 18px;
    height: 18px;
    flex: none;
    color: var(--app-muted);
  }

  .scan-input {
    flex: 1;
    min-width: 0;
    padding: 5px 0;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--color-base-content);
    font-size: 0.875rem;
  }

  .scan-input:focus-visible {
    outline: none;
  }

  .scan-input::placeholder {
    color: var(--app-muted-65);
    opacity: 1;
  }

  .scan-feedback {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 60;
    margin: 0;
    max-width: 100%;
    padding: 6px 9px;
    border: 1px solid var(--color-base-300);
    border-left: 3px solid var(--color-info);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    box-shadow: var(--app-shadow-pop);
    font-size: 0.75rem;
    line-height: 1.4;
  }

  .scan-feedback-error {
    border-left-color: var(--color-error);
    color: var(--app-error-text);
  }

  @media (max-width: 1024px) {
    .topbar-scan {
      flex-basis: 100%;
      max-width: none;
    }
  }
</style>
