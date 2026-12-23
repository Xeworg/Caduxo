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
      </div>

      <div class="setting-control">
        <Toggle
          checked={snapshot.checked}
          label={$LL.configuration.windowsStartup.label()}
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
  /* Mirrors the Configuration section chrome so the OS startup card matches
     the existing settings cards without duplicating their markup. */
  :global(.card-body) .section-title {
    font-size: 0.95rem;
    font-weight: 600;
    color: var(--color-secondary);
    text-transform: uppercase;
    letter-spacing: 0.06em;
    margin: 0 0 16px 0;
  }

  .setting-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 20px;
  }

  .setting-info {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .setting-label {
    font-size: 0.95rem;
    font-weight: 500;
    color: var(--color-base-content);
  }

  .setting-desc {
    font-size: 0.82rem;
    color: var(--color-secondary);
    line-height: 1.5;
  }

  .setting-control {
    flex-shrink: 0;
    min-width: 12rem;
    display: flex;
    justify-content: flex-end;
  }

  .section-status {
    margin-top: 12px;
  }
</style>
