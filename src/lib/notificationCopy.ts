/**
 * Expiry-notification copy selection shared by the OS toast formatter
 * (`src/lib/notifications.ts`) and the in-app notice
 * (`src/components/ExpiryNotificationNotice.svelte`).
 *
 * Rules:
 *   - A lot is notified as expired when `expiry_date` is strictly before the
 *     notification date (the local calendar day the check runs for).
 *   - Lots expiring today or later keep the upcoming "expires on" wording.
 *   - The location segment is `store / location` when the lot has a location,
 *     otherwise just the store.
 *
 * The module is pure: no Tauri, Svelte, or i18n runtime imports, so both
 * surfaces share one wording decision and it can be exercised under Node.
 */

export interface NotificationCopyLot {
  sku: string;
  quantity: number;
  unit: string;
  expiry_date: string;
  store_name: string;
  location_name: string | null;
}

export interface NotificationCopyTemplates {
  titlePrefix: string;
  bodyTemplate: (args: { qty: string; expiry_date: string; location: string }) => string;
  expiredTitlePrefix: string;
  expiredBodyTemplate: (args: { qty: string; expiry_date: string; location: string }) => string;
}

export interface NotificationCopy {
  title: string;
  body: string;
}

/** True when the lot was already expired on the notification date. */
export function isExpiredLot(expiryDate: string, notificationDate: string): boolean {
  return expiryDate < notificationDate;
}

/** Builds the localized title and body for one due lot. */
export function formatNotificationCopy(
  lot: NotificationCopyLot,
  notificationDate: string,
  templates: NotificationCopyTemplates,
): NotificationCopy {
  const expired = isExpiredLot(lot.expiry_date, notificationDate);
  const location = lot.location_name
    ? `${lot.store_name} / ${lot.location_name}`
    : lot.store_name;
  const args = {
    qty: `${lot.quantity} ${lot.unit}`,
    expiry_date: lot.expiry_date,
    location,
  };
  const prefix = expired ? templates.expiredTitlePrefix : templates.titlePrefix;
  const body = expired ? templates.expiredBodyTemplate(args) : templates.bodyTemplate(args);
  return { title: `${prefix}${lot.sku}`, body };
}
