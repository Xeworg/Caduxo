<!--
  UpdatePrompt.svelte — startup in-app update offer and consent dialog
  (T7 / S6 + S7).

  Mounted once from App.svelte. The controller checks the pinned backend feed
  once on startup and renders nothing unless an offer or an explicit install
  error exists. Release notes are rendered as plain text (never HTML). While
  download/backup/install is in flight the dialog is busy and non-dismissible;
  buttons are disabled to prevent duplicate actions. Errors stay readable and
  localize via i18n; an install failure after backup exposes the retained
  snapshot path for manual recovery. No auto-update setting is persisted.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { locale } from "../i18n/locale.svelte.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import { extractUpdateError } from "../lib/errors.js";
  import {
    UpdateController,
    createTauriUpdaterAdapter,
    initialUpdateSnapshot,
    type UpdateSnapshot,
  } from "../lib/updater.js";
  import Alert from "./ui/Alert.svelte";
  import Button from "./ui/Button.svelte";
  import Icon from "./ui/Icon.svelte";
  import LoadingState from "./ui/LoadingState.svelte";
  import Modal from "./ui/Modal.svelte";

  let snapshot = $state<UpdateSnapshot>(initialUpdateSnapshot());
  let modalOpen = $state(false);

  const controller = new UpdateController(
    createTauriUpdaterAdapter(() => locale.current),
    (error) => {
      const details = extractUpdateError(error, $LL.updater.errors.generic());
      return { message: details.message, backupPath: details.backupPath };
    },
    (next) => {
      snapshot = next;
      modalOpen = next.phase !== "idle";
    },
    (error) => {
      console.warn("Caduxo update check failed", error);
    },
  );

  onMount(() => {
    void controller.checkOnStartup();
  });

  function dismissIfAllowed() {
    if (snapshot.busy) return;
    if (snapshot.phase === "offered") {
      controller.decline();
    } else if (snapshot.phase === "error") {
      controller.dismissError();
    }
  }

  function handleCancel(event: Event) {
    if (snapshot.busy) {
      event.preventDefault();
      return;
    }
    dismissIfAllowed();
  }

  function handleClose() {
    dismissIfAllowed();
    if (!snapshot.busy) modalOpen = false;
  }
</script>

<Modal
  id="update-prompt-dialog"
  bind:open={modalOpen}
  size="md"
  closeOnBackdrop={!snapshot.busy}
  closeOnEscape={!snapshot.busy}
  showClose={!snapshot.busy && snapshot.phase === "offered"}
  closeLabel={$LL.updater.later()}
  titleId="update-prompt-title"
  oncancel={handleCancel}
  onclose={handleClose}
>
  <div class="update-content">
    <header class="update-head">
      <span
        class="update-icon"
        data-tone={snapshot.phase === "error" ? "error" : "primary"}
        aria-hidden="true"
      >
        <Icon
          name={snapshot.phase === "error" ? "exclamation-triangle" : "arrow-path"}
          size="md"
        />
      </span>
      <h2 id="update-prompt-title" class="update-title">
        {snapshot.phase === "error"
          ? $LL.updater.errorTitle()
          : $LL.updater.dialogTitle()}
      </h2>
    </header>

    {#if snapshot.phase === "offered" && snapshot.offer}
      <p class="update-version">
        {$LL.updater.availableMessage({ version: snapshot.offer.version })}
      </p>
      <div class="update-notes-block">
        <h3 class="update-notes-label">{$LL.updater.notesLabel()}</h3>
        {#if snapshot.offer.notes}
          <p class="update-notes">{snapshot.offer.notes}</p>
        {:else}
          <p class="update-notes update-notes-empty">{$LL.updater.noNotes()}</p>
        {/if}
      </div>
    {:else if snapshot.phase === "busy"}
      {#if snapshot.offer}
        <p class="update-version">
          {$LL.updater.availableMessage({ version: snapshot.offer.version })}
        </p>
      {/if}
      <div class="update-busy" aria-live="polite">
        <LoadingState variant="spinner" label={$LL.updater.installingLabel()} />
      </div>
    {:else if snapshot.phase === "error" && snapshot.error}
      <div class="update-error">
        <Alert variant="error" role="alert">
          <p>{snapshot.error.message || $LL.updater.errors.generic()}</p>
          {#if snapshot.error.backupPath}
            <p class="update-backup-path">
              {$LL.updater.backupPathLabel({ path: snapshot.error.backupPath })}
            </p>
          {/if}
        </Alert>
      </div>
    {/if}
  </div>

  {#snippet footer()}
    {#if snapshot.phase === "offered" && snapshot.offer}
      <Button variant="ghost" disabled={snapshot.busy} onclick={dismissIfAllowed}>
        {$LL.updater.later()}
      </Button>
      <Button
        variant="primary"
        disabled={snapshot.busy}
        loading={snapshot.busy}
        onclick={() => {
          void controller.installNow();
        }}
      >
        {$LL.updater.updateNow()}
      </Button>
    {:else if snapshot.phase === "busy"}
      <Button variant="primary" disabled={true} loading={true}>
        {$LL.updater.updateNow()}
      </Button>
    {:else if snapshot.phase === "error"}
      <Button variant="primary" onclick={dismissIfAllowed}>
        {$LL.updater.close()}
      </Button>
    {/if}
  {/snippet}
</Modal>

<style>
  :global(#update-prompt-dialog .modal-box) {
    position: relative;
    padding: 16px 18px;
  }

  :global(#update-prompt-dialog .modal-action) {
    margin-top: 14px;
    gap: 8px;
    flex-wrap: wrap;
  }

  .update-content {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .update-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding-right: 28px;
  }

  .update-icon {
    width: 36px;
    height: 36px;
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid color-mix(in oklch, var(--color-primary) 28%, transparent);
    border-radius: var(--radius-field);
    background: var(--app-soft-primary);
    color: var(--color-primary);
  }

  .update-icon[data-tone="error"] {
    border-color: color-mix(in oklch, var(--color-error) 35%, transparent);
    background: var(--app-soft-error);
    color: color-mix(in oklch, var(--color-error) 65%, var(--color-base-content));
  }

  .update-title {
    margin: 0;
    font-size: 1.0625rem;
    font-weight: 700;
    line-height: 1.3;
    color: var(--color-base-content);
    overflow-wrap: anywhere;
  }

  .update-version {
    margin: 12px 0 0;
    padding: 10px 12px;
    border: 1px solid color-mix(in oklch, var(--color-primary) 24%, var(--color-base-300));
    border-left: 4px solid var(--color-primary);
    border-radius: var(--radius-field);
    background: var(--app-soft-primary);
    color: var(--color-base-content);
    font-size: 0.8125rem;
    font-weight: 600;
    line-height: 1.5;
  }

  .update-notes-block {
    margin-top: 12px;
    padding: 10px 12px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-200);
  }

  .update-notes-label {
    margin: 0 0 6px;
    font-size: 0.6875rem;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--app-muted);
  }

  .update-notes {
    margin: 0;
    max-height: 14rem;
    overflow: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 0.8125rem;
    line-height: 1.55;
    color: var(--color-base-content);
  }

  .update-notes-empty {
    color: var(--app-muted);
  }

  .update-busy {
    margin-top: 12px;
    padding: 12px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-200);
    color: var(--color-base-content);
  }

  .update-error {
    margin-top: 12px;
  }

  .update-backup-path {
    margin: 8px 0 0;
    padding: 8px 10px;
    border: 1px solid var(--app-line);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    font-family: var(--font-mono);
    font-size: 0.75rem;
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
</style>
