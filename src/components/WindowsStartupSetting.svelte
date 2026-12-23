<!--
  WindowsStartupSetting.svelte — optional "Start with the operating system"
  toggle (T4 / S1; Windows and Linux user sessions). The component filename and
  exports stay for compatibility. The native command reports `supported: true`
  on Windows and Linux, and `supported: false` on macOS/web where the card
  stays hidden. The toggle always mirrors the OS plugin's actual status, never
  an optimistic local preference. Failures reuse the existing Configuration
  error alert path and leave the toggle unavailable until the status is
  resolved.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { locale } from "../i18n/locale.svelte.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import { humanizeError } from "../lib/errors.js";
  import {
    WindowsStartupController,
    createTauriWindowsStartupAdapter,
    initialWindowsStartupSnapshot,
    type WindowsStartupSnapshot,
  } from "../lib/autostart.js";
  import Alert from "./ui/Alert.svelte";
  import Card from "./ui/Card.svelte";
  import LoadingState from "./ui/LoadingState.svelte";
  import Toggle from "./ui/Toggle.svelte";

  let snapshot = $state<WindowsStartupSnapshot>(initialWindowsStartupSnapshot());
  let controlEl = $state<HTMLDivElement | undefined>(undefined);
  const isEs = $derived(locale.current === "es");

  // Keep the native checkbox visually in lockstep with the confirmed OS
  // status after cancelled/failed writes (the controller deliberately never
  // emits an optimistic checked value).
  $effect(() => {
    const checked = snapshot.checked;
    const input = controlEl?.querySelector<HTMLInputElement>('input[type="checkbox"]');
    if (input && input.checked !== checked) input.checked = checked;
  });

  const adapter = createTauriWindowsStartupAdapter(() => locale.current);
  const controller = new WindowsStartupController(
    adapter,
    {
      load: (error) =>
        $LL.configuration.language.loadErrorPrefix() + humanizeError(error),
      save: (error) =>
        $LL.configuration.language.saveErrorPrefix() + humanizeError(error),
    },
    (next) => {
      snapshot = next;
    },
  );

  onMount(() => {
    controller.load();
  });
</script>

{#if snapshot.visible}
  <Card tone="default">
    <h2 class="section-title">
      {$LL.configuration.windowsStartup.sectionTitle()}
    </h2>

    <div class="setting-row">
      <div class="setting-info">
        <span class="setting-label">
          {$LL.configuration.windowsStartup.label()}
        </span>
        <span class="setting-desc">
          {$LL.configuration.windowsStartup.description()}
        </span>
        {#if !(snapshot.error && snapshot.disabled)}
          <span class="launch-state" data-state={snapshot.checked ? "enabled" : "disabled"}>
            {isEs
              ? snapshot.checked
                ? "Estado actual: Activado"
                : "Estado actual: Desactivado"
              : snapshot.checked
                ? "Current status: Enabled"
                : "Current status: Disabled"}
          </span>
        {/if}
      </div>

      <div class="setting-control" bind:this={controlEl}>
        <Toggle
          checked={snapshot.checked}
          aria-label={$LL.configuration.windowsStartup.label()}
          size="md"
          disabled={snapshot.disabled}
          onchange={(checked) => controller.setEnabled(checked)}
        />
      </div>
    </div>

    {#if snapshot.saving}
      <div class="section-status">
        <LoadingState
          variant="spinner"
          label={$LL.configuration.language.saving()}
        />
      </div>
    {/if}
    {#if snapshot.error}
      <div class="section-status">
        <Alert variant="error">{snapshot.error}</Alert>
      </div>
    {/if}
  </Card>
{/if}

<style>
  /* Mirrors the Configuration settings card rhythm from the unified artboard
     (design/caduxo-next/04) while keeping the OS status card's own markup. */
  .section-title {
    font-size: 0.9375rem;
    font-weight: 700;
    line-height: 1.35;
    color: var(--color-base-content);
    margin: 0;
  }

  .setting-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    margin-top: 8px;
  }

  .setting-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .setting-label {
    font-size: 0.875rem;
    font-weight: 600;
    line-height: 1.4;
    color: var(--color-base-content);
  }

  .setting-desc {
    font-size: 0.75rem;
    color: var(--app-muted);
    line-height: 1.5;
  }

  .launch-state {
    align-self: flex-start;
    margin-top: 2px;
    padding: 3px 8px;
    border: 1px solid var(--color-base-300);
    border-radius: 9999px;
    background: var(--color-base-200);
    color: var(--color-base-content);
    font-size: 0.6875rem;
    font-weight: 600;
    line-height: 1.4;
    white-space: nowrap;
  }

  .setting-control {
    flex: none;
    width: 260px;
    max-width: 100%;
    display: flex;
    justify-content: flex-end;
  }

  .section-status {
    margin-top: 10px;
  }

  @media (max-width: 760px) {
    .setting-row {
      flex-direction: column;
    }

    .setting-control {
      width: 100%;
      justify-content: flex-start;
    }
  }
</style>
