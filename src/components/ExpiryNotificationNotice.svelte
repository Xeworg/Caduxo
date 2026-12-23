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

  function formatBody(lot: DueNotificationLot): string {
    const location = lot.location_name
      ? `${lot.store_name} / ${lot.location_name}`
      : lot.store_name;
    return $LL.notification.bodyTemplate({
      qty: `${lot.quantity} ${lot.unit}`,
      expiry_date: lot.expiry_date,
      location,
    });
  }
</script>

{#if snapshot.notices.length > 0 || snapshot.failures.length > 0}
  <section
    class="expiry-notifications"
    aria-label={$LL.notification.inAppTitle()}
    aria-live="polite"
  >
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
      <Alert
        variant="warning"
        title={`${$LL.notification.titlePrefix()}${notice.lot.sku}`}
      >
        <p>{formatBody(notice.lot)}</p>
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
  </section>
{/if}

<style>
  .expiry-notifications {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 20px 0;
  }

  .failure-list {
    margin: 0;
    padding-left: 1.1rem;
  }

  .notice-fallback {
    margin-top: 4px;
    font-size: 0.82rem;
    opacity: 0.85;
  }
</style>
