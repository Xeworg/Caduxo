<!--
  ExpiryNotificationNotice.svelte — topbar notification bell + popover
  (T17 / S13, building on T5 / S2).

  Always mounted from AppTopbar. Owns the sequential notification delivery
  controller: starts it on mount and stops it on destroy, so due alerts are
  polled even while the popover is closed. The bell badge shows the pending
  in-app notice count and hides at zero. Opening the popover reveals the same
  failure/retry and expiry notice content as the previous inline panel:
  localized title/body/fallback copy, Retry (`controller.checkNow`) and
  Dismiss (`controller.acknowledge`). No raw backend error text or inventory
  data is exposed in failure surfaces.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { createNotificationDeliveryController } from "../lib/notifications.js";
  import {
    initialNotificationSnapshot,
    type DueNotificationLot,
    type NotificationFailureCode,
    type NotificationFallbackReason,
    type NotificationSnapshot,
  } from "../lib/notificationDelivery.js";
  import { formatNotificationCopy } from "../lib/notificationCopy.js";
  import { notificationBellState } from "../lib/notificationBell.js";
  import { LL } from "../i18n/i18n-svelte.js";
  import Alert from "./ui/Alert.svelte";
  import Button from "./ui/Button.svelte";

  const POPOVER_ID = "expiry-notifications-popover";

  let snapshot = $state<NotificationSnapshot>(initialNotificationSnapshot());
  let open = $state(false);
  let bellButton: HTMLButtonElement | undefined = $state();
  let rootEl: HTMLDivElement | undefined = $state();

  const controller = createNotificationDeliveryController((next) => {
    snapshot = next;
  });

  const bell = $derived(
    notificationBellState(snapshot, (count) =>
      $LL.notification.bellAria({ count }),
    ),
  );

  onMount(() => {
    const stop = controller.start();

    function handleDocumentMouseDown(event: MouseEvent) {
      if (!open) return;
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (rootEl && !rootEl.contains(target)) {
        open = false;
      }
    }

    function handleDocumentKeyDown(event: KeyboardEvent) {
      if (!open || event.key !== "Escape") return;
      open = false;
      bellButton?.focus();
    }

    document.addEventListener("mousedown", handleDocumentMouseDown, true);
    document.addEventListener("keydown", handleDocumentKeyDown, true);

    return () => {
      stop();
      document.removeEventListener("mousedown", handleDocumentMouseDown, true);
      document.removeEventListener("keydown", handleDocumentKeyDown, true);
    };
  });

  function fallbackMessage(reason: NotificationFallbackReason): string {
    switch (reason) {
      case "permission-denied":
        return $LL.notification.fallback.permissionDenied();
      case "native-send-failed":
        return $LL.notification.fallback.nativeSendFailed();
      case "native-unconfirmed":
        return $LL.notification.fallback.nativeUnconfirmed();
    }
  }

  function failureMessage(code: NotificationFailureCode): string {
    switch (code) {
      case "permission-denied":
        return $LL.notification.failure.permissionDenied();
      case "permission-error":
        return $LL.notification.failure.permissionError();
      case "poll-failed":
        return $LL.notification.failure.pollFailed();
      case "dispatch-failed":
        return $LL.notification.failure.dispatchFailed();
      case "mark-failed":
        return $LL.notification.failure.markFailed();
    }
  }

  function noticeCopy(lot: DueNotificationLot, notificationDate: string) {
    return formatNotificationCopy(lot, notificationDate, {
      titlePrefix: $LL.notification.titlePrefix(),
      expiredTitlePrefix: $LL.notification.expiredTitlePrefix(),
      bodyTemplate: (args) => $LL.notification.bodyTemplate(args),
      expiredBodyTemplate: (args) => $LL.notification.expiredBodyTemplate(args),
    });
  }
</script>

<div class="notif-wrap" bind:this={rootEl}>
  <button
    bind:this={bellButton}
    type="button"
    class="notif-bell"
    aria-label={bell.ariaLabel}
    aria-haspopup="dialog"
    aria-expanded={open ? "true" : "false"}
    aria-controls={POPOVER_ID}
    onclick={() => (open = !open)}
  >
    <svg
      class="bell-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.75"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M18 9a6 6 0 0 0-12 0c0 6-2 7-2 7h16s-2-1-2-7Z"></path>
      <path d="M10 20a2 2 0 0 0 4 0"></path>
    </svg>
    {#if bell.showBadge}
      <span class="count-badge" aria-hidden="true">{bell.badgeText}</span>
    {/if}
  </button>

  <div
    id={POPOVER_ID}
    class="notif-popover"
    role="dialog"
    aria-label={$LL.notification.inAppTitle()}
    hidden={!open}
  >
    <header class="popover-head">
      <h3>{$LL.notification.popoverTitle()}</h3>
    </header>

    <ul class="notif-list" aria-live="polite">
      {#if snapshot.failures.length > 0}
        <li class="notif-failure">
          <Alert variant="error" role="alert">
            <ul class="failure-list">
              {#each snapshot.failures as failure (failure)}
                <li>{failureMessage(failure)}</li>
              {/each}
            </ul>
            {#snippet actions()}
              <Button
                variant="ghost"
                size="sm"
                disabled={snapshot.checking}
                loading={snapshot.checking}
                onclick={() => controller.checkNow()}
              >
                {$LL.common.retry()}
              </Button>
            {/snippet}
          </Alert>
        </li>
      {/if}

      {#each snapshot.notices as notice (notice.key)}
        {@const copy = noticeCopy(notice.lot, notice.notificationDate)}
        <li class="notif-item">
          <span class="notif-dot" aria-hidden="true"></span>
          <div class="notif-body" role="alert">
            <p class="notif-text">{copy.title}</p>
            <p class="notif-detail">{copy.body}</p>
            {#if notice.reason !== null}
              <p class="notif-meta">{fallbackMessage(notice.reason)}</p>
            {/if}
            <div class="notif-action">
              <Button
                variant="ghost"
                size="sm"
                onclick={() => controller.acknowledge(notice.key)}
              >
                {$LL.common.dismiss()}
              </Button>
            </div>
          </div>
        </li>
      {/each}

      {#if snapshot.notices.length === 0 && snapshot.failures.length === 0}
        <li class="notif-empty">{$LL.notification.empty()}</li>
      {/if}
    </ul>
  </div>
</div>

<style>
  /* Unified artboard popover chrome: 320px popover under the 36px bell,
     compact header band, dot + text + meta rows and compact actions. All
     fallback/retry/dismiss behavior and tokens are preserved. */
  .notif-wrap {
    position: relative;
    flex: none;
  }

  .notif-bell {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 36px;
    height: 36px;
    flex: none;
    padding: 0;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-field);
    background: var(--color-base-100);
    color: var(--color-base-content);
    cursor: pointer;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      border-color var(--duration-fast) var(--ease-out-soft);
  }

  .notif-bell:hover {
    background: var(--color-base-200);
    border-color: var(--app-field-line);
  }

  .bell-icon {
    width: 18px;
    height: 18px;
    flex: none;
  }

  .count-badge {
    position: absolute;
    top: -5px;
    right: -5px;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 2px solid var(--color-base-100);
    border-radius: 9999px;
    background: var(--color-error);
    color: var(--color-error-content);
    font-size: 0.625rem;
    font-weight: 700;
    line-height: 1;
    font-variant-numeric: tabular-nums;
    pointer-events: none;
  }

  .notif-popover {
    position: absolute;
    right: 0;
    top: calc(100% + 8px);
    z-index: 70;
    width: 320px;
    max-width: calc(100vw - 32px);
    max-height: min(480px, calc(100vh - 96px));
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-pop);
  }

  .notif-popover[hidden] {
    display: none;
  }

  .popover-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex: none;
    padding: 10px 12px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-200);
  }

  .popover-head h3 {
    margin: 0;
    font-size: 0.8125rem;
    font-weight: 700;
    line-height: 1.35;
    color: var(--color-base-content);
  }

  .notif-list {
    flex: 1;
    min-height: 0;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .notif-failure {
    padding: 10px 12px;
    border-bottom: 1px solid var(--app-line);
  }

  .notif-item {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--app-line);
  }

  .notif-item:last-child,
  .notif-failure:last-child {
    border-bottom: 0;
  }

  .notif-dot {
    width: 7px;
    height: 7px;
    margin-top: 6px;
    flex: none;
    border-radius: 9999px;
    background: var(--color-warning);
  }

  .notif-body {
    flex: 1;
    min-width: 0;
  }

  .notif-text {
    margin: 0;
    font-size: 0.75rem;
    font-weight: 600;
    line-height: 1.45;
    color: var(--color-base-content);
  }

  .notif-detail {
    margin: 4px 0 0;
    font-size: 0.75rem;
    line-height: 1.45;
    color: var(--color-base-content);
  }

  .notif-meta {
    margin: 2px 0 0;
    font-size: 0.6875rem;
    line-height: 1.5;
    color: var(--app-muted);
  }

  .notif-action {
    margin-top: 6px;
  }

  .notif-action :global(.btn) {
    height: 28px;
    min-height: 0;
    padding: 0 10px;
    font-size: 0.6875rem;
  }

  .notif-empty {
    padding: 14px 12px;
    font-size: 0.75rem;
    line-height: 1.5;
    text-align: center;
    color: var(--app-muted);
  }

  .notif-failure :global(.alert) {
    padding: 10px 12px;
    gap: 10px;
    font-size: 0.75rem;
    box-shadow: none;
  }

  .notif-failure :global(.alert-error) {
    border-color: color-mix(in oklch, var(--color-error) 28%, transparent);
    border-left: 3px solid var(--color-error);
    background: var(--app-soft-error);
    color: var(--color-base-content);
  }

  .failure-list {
    margin: 0;
    padding-left: 1.1rem;
    list-style: disc;
  }

  .failure-list li + li {
    margin-top: 2px;
  }
</style>
