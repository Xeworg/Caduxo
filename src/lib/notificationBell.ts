/**
 * Pure summary for the topbar notification bell (T17 / S13).
 *
 * The bell mirrors pending in-app expiry notices:
 *   - badge count = number of pending notices (`snapshot.notices.length`);
 *   - the badge is hidden when the count is zero;
 *   - the button's localized aria-label always includes the pending count.
 *
 * The module is pure: no Tauri, Svelte, or i18n runtime imports, so the
 * summary rules can be exercised deterministically under Node.
 */

export interface NotificationBellSnapshot {
  readonly notices: ReadonlyArray<unknown>;
}

export interface NotificationBellState {
  /** Number of pending notices. */
  count: number;
  /** True when the count badge should be shown. */
  showBadge: boolean;
  /** Badge contents when visible; empty string when hidden. */
  badgeText: string;
  /** Localized accessible label for the bell button. */
  ariaLabel: string;
}

/** Returns the number of pending notices for the bell badge. */
export function countPendingNotifications(snapshot: NotificationBellSnapshot): number {
  const count = snapshot?.notices?.length ?? 0;
  return Number.isFinite(count) && count > 0 ? Math.floor(count) : 0;
}

/**
 * Fills the `{count}` placeholder of a localized bell aria-label template.
 * Uses split/join so any literal `$` in the template stays untouched.
 */
export function formatNotificationBellAriaLabel(template: string, count: number): string {
  return template.split("{count}").join(String(count));
}

/**
 * Computes the bell summary from the pending notices and a localized label
 * formatter (typically `(count) => $LL.notification.bellAria({ count })`).
 */
export function notificationBellState(
  snapshot: NotificationBellSnapshot,
  formatAriaLabel: (count: number) => string,
): NotificationBellState {
  const count = countPendingNotifications(snapshot);
  return {
    count,
    showBadge: count > 0,
    badgeText: count > 0 ? String(count) : "",
    ariaLabel: formatAriaLabel(count),
  };
}
