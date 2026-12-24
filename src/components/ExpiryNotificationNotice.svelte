<!--
  ExpiryNotificationNotice.svelte — in-app expiry alert surface (T5 / S2).

  Starts the sequential notification poller on mount and stops it on destroy.
  Due alerts that could not be delivered/confirmed through the OS toast stay
  visible here until acknowledged; poll/permission/send/mark failures render a
  localized, actionable message with a Retry action. No raw backend error text
  or inventory data is exposed in failure surfaces.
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
  import { LL } from "../i18n/i18n-svelte.js";
  import Alert from "./ui/Alert.svelte";
  import Button from "./ui/Button.svelte";

  let snapshot = $state<NotificationSnapshot>(initialNotificationSnapshot());

  const controller = createNotificationDeliveryController((next) => {
    snapshot = next;
  });

  onMount(() => {
    const stop = controller.start();
    return () => stop();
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

{#if snapshot.notices.length > 0 || snapshot.failures.length > 0}
  <section
    class="expiry-notifications"
    aria-label={$LL.notification.inAppTitle()}
    aria-live="polite"
  >
    <div class="expiry-panel">
      <header class="expiry-head">
        <div class="expiry-heading">
          <span
            class="expiry-dot"
            data-tone={snapshot.failures.length > 0 ? "error" : "warning"}
            aria-hidden="true"
          ></span>
          <span class="expiry-title">{$LL.notification.inAppTitle()}</span>
        </div>
        <span class="expiry-count" aria-hidden="true">
          {snapshot.notices.length + (snapshot.failures.length > 0 ? 1 : 0)}
        </span>
      </header>

      <div class="expiry-list">
        {#if snapshot.failures.length > 0}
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
        {/if}

        {#each snapshot.notices as notice (notice.key)}
          {@const copy = noticeCopy(notice.lot, notice.notificationDate)}
          <Alert variant="warning" title={copy.title}>
            <p>{copy.body}</p>
            <p class="notice-fallback">{fallbackMessage(notice.reason)}</p>
            {#snippet actions()}
              <Button
                variant="ghost"
                size="sm"
                onclick={() => controller.acknowledge(notice.key)}
              >
                {$LL.common.dismiss()}
              </Button>
            {/snippet}
          </Alert>
        {/each}
      </div>
    </div>
  </section>
{/if}

<style>
  /* Unified artboard alert panel: compact header (soft base-200 band), count
     pill and soft-tinted alert rows. All fallback/retry/dismiss behavior and
     the underlying Alert/Button primitives remain unchanged. */
  .expiry-notifications {
    width: 100%;
    max-width: 1200px;
    margin: 0 auto;
    padding: 12px 20px 0;
  }

  .expiry-panel {
    overflow: hidden;
    border: 1px solid var(--color-base-300);
    border-radius: var(--radius-box);
    background: var(--color-base-100);
    box-shadow: var(--app-shadow-card);
  }

  .expiry-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--color-base-300);
    background: var(--color-base-200);
  }

  .expiry-heading {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .expiry-dot {
    width: 7px;
    height: 7px;
    flex: none;
    border-radius: 9999px;
    background: var(--color-warning);
  }

  .expiry-dot[data-tone="error"] {
    background: var(--color-error);
  }

  .expiry-title {
    font-size: 0.8125rem;
    font-weight: 700;
    line-height: 1.35;
    color: var(--color-base-content);
  }

  .expiry-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 20px;
    height: 18px;
    padding: 0 6px;
    border: 1px solid var(--color-base-300);
    border-radius: 9999px;
    background: var(--color-base-100);
    color: var(--color-base-content);
    font-size: 0.625rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }

  .expiry-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
  }

  .expiry-list :global(.alert-warning) {
    border-color: color-mix(in oklch, var(--color-warning) 28%, transparent);
    border-left: 3px solid var(--color-warning);
    background: var(--app-soft-warning);
    color: var(--color-base-content);
  }

  .expiry-list :global(.alert-error) {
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

  .notice-fallback {
    margin-top: 4px;
    font-size: 0.75rem;
    line-height: 1.5;
    color: var(--app-muted);
  }

  @media (max-width: 1024px) {
    .expiry-notifications {
      padding: 12px 14px 0;
    }
  }
</style>
