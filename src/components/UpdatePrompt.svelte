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
  <h2 id="update-prompt-title" class="text-lg font-bold">
    {snapshot.phase === "error"
      ? $LL.updater.errorTitle()
      : $LL.updater.dialogTitle()}
  </h2>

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
    <Alert variant="error" role="alert" title={$LL.updater.errorTitle()}>
      <p>{snapshot.error.message || $LL.updater.errors.generic()}</p>
      {#if snapshot.error.backupPath}
        <p class="update-backup-path">
          {$LL.updater.backupPathLabel({ path: snapshot.error.backupPath })}
        </p>
      {/if}
    </Alert>
  {/if}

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
  .update-version {
    margin-top: 8px;
    font-weight: 500;
  }

  .update-notes-block {
    margin-top: 12px;
  }

  .update-notes-label {
    font-size: 0.85rem;
    font-weight: 600;
    color: var(--color-secondary);
    margin-bottom: 4px;
  }

  .update-notes {
    max-height: 14rem;
    overflow: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 0.9rem;
    line-height: 1.45;
  }

  .update-notes-empty {
    opacity: 0.8;
  }

  .update-busy {
    margin-top: 16px;
  }

  .update-backup-path {
    margin-top: 6px;
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }
</style>
