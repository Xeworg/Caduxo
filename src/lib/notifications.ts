/**
 * TypeScript API wrapper for local notification commands (Slice 7b / T5).
 *
 * - `listDueNotifications` / `markNotificationShown` — thin wrappers around
 *   the Rust Tauri commands from Slice 7 (backend).
 * - `createNotificationDeliveryController` — wires the Tauri backend and OS
 *   notification plugin into the pure delivery controller from
 *   `notificationDelivery.ts`.
 * - `checkAndShowDueNotifications` / `startPeriodicNotificationCheck` — legacy
 *   compatibility entry points backed by a shared controller.
 *
 * No sensitive product/SKU/barcode/description/notes content is logged.
 */

import { invoke } from "@tauri-apps/api/core";
import {
  isPermissionGranted as pluginIsPermissionGranted,
  requestPermission as pluginRequestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";
import { platform as osPlatform } from "@tauri-apps/plugin-os";
import {
  DEFAULT_LOCALE,
  locale as activeLocale,
  type SupportedLocale,
} from "../i18n/locale.svelte.js";
import { LL as i18nLL } from "../i18n/i18n-svelte.js";
import { get } from "svelte/store";
import {
  NOTIFICATION_CHECK_INTERVAL_MS,
  NotificationDeliveryController,
  localCalendarDate,
  type DueNotificationLot,
  type MarkNotificationShownInput,
  type NotificationMessage,
  type NotificationSnapshot,
} from "./notificationDelivery.js";
import { formatNotificationCopy } from "./notificationCopy.js";

export {
  NOTIFICATION_CHECK_INTERVAL_MS,
  type DueNotificationLot,
  type MarkNotificationShownInput,
};

// Runtime LL is a Svelte store proxy; `get(i18nLL)` returns the concrete
// TranslationFunctions object for the active locale. Accessing
// `i18nLL.notification` directly returns `undefined` and previously made every
// dispatch throw before `sendNotification` was called.
type NotificationTranslations = {
  notification: {
    titlePrefix: () => string;
    expiredTitlePrefix: () => string;
    bodyTemplate: (args: {
      qty: string;
      expiry_date: string;
      location: string;
    }) => string;
    expiredBodyTemplate: (args: {
      qty: string;
      expiry_date: string;
      location: string;
    }) => string;
  };
};

function currentTranslations(): NotificationTranslations {
  return get(i18nLL) as unknown as NotificationTranslations;
}

// ─── Locale plumbing ─────────────────────────────────────────────────────────

/**
 * Returns the active UI locale, used as the implicit default for the
 * `locale` parameter accepted by the backend-mutating wrappers in this
 * file. Callers that already hold a `SupportedLocale` can pass it
 * explicitly; otherwise the wrapper reads `activeLocale.current` and falls
 * back to `DEFAULT_LOCALE` while the rune is still uninitialised.
 */
function resolveLocale(locale?: SupportedLocale): SupportedLocale {
  if (locale) return locale;
  const current = activeLocale?.current;
  return (current ?? DEFAULT_LOCALE) as SupportedLocale;
}

// ─── Backend command wrappers ──────────────────────────────────────────────────

/**
 * Returns active lots whose alert window contains `today`, including lots
 * already logged for `today` (`notified_today` flags them so the delivery
 * controller does not dispatch a second OS notification). Defaults to today's
 * local calendar date when `today` is omitted.
 *
 * `locale` is forwarded to the Rust command so the strict `YYYY-MM-DD`
 * `notification_date` validation reaches the UI in the active locale. When
 * omitted, the wrapper reads the active UI locale.
 */
export async function listDueNotifications(
  today?: string | null,
  locale?: SupportedLocale,
): Promise<DueNotificationLot[]> {
  return invoke<DueNotificationLot[]>("list_due_notifications", {
    today,
    locale: resolveLocale(locale),
  });
}

/**
 * Records that a notification was shown for (lot_id, date). Idempotent.
 * Returns NotFound for unknown lot ids.
 *
 * `locale` is forwarded to the Rust command so the strict `YYYY-MM-DD`
 * `notification_date` validation and the unknown-lot-id boundary reach the
 * UI in the active locale. When omitted, the wrapper reads the active UI
 * locale.
 */
export async function markNotificationShown(
  input: MarkNotificationShownInput,
  locale?: SupportedLocale,
): Promise<void> {
  // The Rust command returns NotificationLogResponse but the frontend does not
  // need to read it; `void` in TypeScript matches the caller's intent.
  await invoke("mark_notification_shown", {
    input,
    locale: resolveLocale(locale),
  });
}

// ─── OS notification permission ──────────────────────────────────────────────

/**
 * Checks whether OS notifications are currently permitted.
 * Returns true only when the OS has granted permission explicitly.
 */
export async function isNotificationPermissionGranted(): Promise<boolean> {
  try {
    return await pluginIsPermissionGranted();
  } catch {
    return false;
  }
}

/**
 * Requests OS notification permission from the user.
 * Returns the granted permission string (e.g. "granted", "denied").
 * Safe to call even when permission is already granted.
 */
export async function requestNotificationPermission(): Promise<string> {
  try {
    return await pluginRequestPermission();
  } catch {
    return "denied";
  }
}

// ─── Notification formatting and adapters ─────────────────────────────────────

function formatNotificationMessage(lot: DueNotificationLot): NotificationMessage {
  const translations = currentTranslations();
  const notificationDate = lot.notification_date || localCalendarDate(new Date());
  return formatNotificationCopy(lot, notificationDate, {
    titlePrefix: translations.notification.titlePrefix(),
    expiredTitlePrefix: translations.notification.expiredTitlePrefix(),
    bodyTemplate: (args) => translations.notification.bodyTemplate(args),
    expiredBodyTemplate: (args) => translations.notification.expiredBodyTemplate(args),
  });
}

/**
 * The notification plugin's `send()` resolves after calling the platform API
 * without proving a toast was displayed. Windows toast delivery is known to be
 * silently suppressed for portable/unregistered EXEs or OS notification
 * settings, so Windows relies on the in-app mirror in addition to the attempt.
 */
function detectNativeDeliveryObservable(): boolean {
  try {
    return osPlatform() !== "windows";
  } catch {
    return false;
  }
}

export function createNotificationDeliveryController(
  listener: (snapshot: NotificationSnapshot) => void = () => {},
): NotificationDeliveryController {
  return new NotificationDeliveryController(
    {
      os: {
        isPermissionGranted: () => pluginIsPermissionGranted(),
        requestPermission: () => pluginRequestPermission(),
        send: (message) => {
          sendNotification({ title: message.title, body: message.body });
        },
        nativeDeliveryObservable: detectNativeDeliveryObservable(),
      },
      backend: {
        listDue: (today) => listDueNotifications(today),
        markShown: (input) => markNotificationShown(input),
      },
      formatMessage: formatNotificationMessage,
    },
    listener,
  );
}

// ─── Legacy entry points (safe for existing callers) ──────────────────────────

let sharedController: NotificationDeliveryController | null = null;

function getSharedController(): NotificationDeliveryController {
  if (!sharedController) {
    sharedController = createNotificationDeliveryController();
  }
  return sharedController;
}

/**
 * Runs a single check-and-deliver pass. Preserved for existing callers; the
 * controller surfaces failures in its snapshot instead of throwing.
 */
export async function checkAndShowDueNotifications(): Promise<void> {
  await getSharedController().checkNow();
}

/**
 * Starts a sequential periodic notification check. Calls
 * `checkAndShowDueNotifications` once immediately, then again after each
 * completed check every `intervalMs` milliseconds. Returns a cleanup function
 * that cancels the pending timer and suppresses stale updates.
 */
export function startPeriodicNotificationCheck(
  intervalMs: number = NOTIFICATION_CHECK_INTERVAL_MS,
): () => void {
  return getSharedController().start(intervalMs);
}
