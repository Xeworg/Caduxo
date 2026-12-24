/**
 * Notification delivery controller (T5 / S2).
 *
 * Pure orchestration over injectable OS notification, backend, clock, and timer
 * adapters. It is intentionally free of Tauri/Svelte imports so the delivery
 * rules can be exercised deterministically under Node with fake adapters.
 *
 * Rules:
 *   - One local calendar date is computed per check and sent to `listDue`.
 *   - The returned lot's `notification_date` is reused for `markShown`, so a
 *     check crossing local midnight cannot split list/mark dates.
 *   - Every due lot is surfaced as an in-app notice until acknowledged for
 *     this session, whether or not an OS toast was delivered. OS-delivered
 *     notices keep `reason: null`; fallback paths attach a safe reason code.
 *   - Native OS dispatch is attempted where permission is available, except
 *     for lots already logged today (`notified_today` skips send/markShown).
 *   - Permission denial/error, send failure, and unconfirmable platforms
 *     (Windows toast APIs resolve without proving display) attach a fallback
 *     reason. Failures are surfaced as safe codes, never raw errors with
 *     product/SKU/description data.
 *   - A lot is marked shown only after a meaningful dispatch or in-app display.
 *     Mark failures are surfaced and retried without resending duplicate
 *     notices.
 *   - Checks coalesce while in flight and polling waits for completion before
 *     scheduling the next tick, so intervals cannot overlap.
 */

export interface DueNotificationLot {
  lot_id: string;
  product_id: string;
  sku: string;
  description: string;
  store_id: string;
  store_name: string;
  location_id: string | null;
  location_name: string | null;
  quantity: number;
  unit: string;
  expiry_date: string;
  alert_days_before: number;
  /** The date this notification was computed for (local calendar day). */
  notification_date: string;
  /** True when `notification_log` already records today's OS dispatch. */
  notified_today: boolean;
}

export interface MarkNotificationShownInput {
  expiry_lot_id: string;
  /** ISO date string (YYYY-MM-DD). Defaults to the local calendar day when omitted. */
  notification_date?: string | null;
}

export interface NotificationMessage {
  title: string;
  body: string;
}

export interface NotificationOsAdapter {
  isPermissionGranted(): Promise<boolean>;
  requestPermission(): Promise<string>;
  send(message: NotificationMessage): Promise<void> | void;
  /**
   * Whether a resolved `send()` is sufficient evidence that the OS displayed
   * the notification. Windows toast delivery can be silently suppressed for a
   * portable EXE, an unregistered app, or OS notification settings, so Windows
   * uses `false` and the controller mirrors the alert in-app.
   */
  nativeDeliveryObservable: boolean;
}

export interface NotificationBackendAdapter {
  listDue(today: string): Promise<DueNotificationLot[]>;
  markShown(input: {
    expiry_lot_id: string;
    notification_date: string;
  }): Promise<void>;
}

export interface NotificationTimerApi {
  setTimeout(handler: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

export interface NotificationDeliveryAdapters {
  os: NotificationOsAdapter;
  backend: NotificationBackendAdapter;
  formatMessage(lot: DueNotificationLot): NotificationMessage;
  now?: () => Date;
  timers?: NotificationTimerApi;
}

export type NotificationFailureCode =
  | "permission-denied"
  | "permission-error"
  | "poll-failed"
  | "dispatch-failed"
  | "mark-failed";

export type NotificationFallbackReason =
  | "permission-denied"
  | "native-send-failed"
  | "native-unconfirmed";

export interface InAppNotification {
  key: string;
  lot: DueNotificationLot;
  notificationDate: string;
  reason: NotificationFallbackReason | null;
}

export interface NotificationSnapshot {
  checking: boolean;
  failures: NotificationFailureCode[];
  notices: InAppNotification[];
}

export function initialNotificationSnapshot(): NotificationSnapshot {
  return { checking: false, failures: [], notices: [] };
}

export const NOTIFICATION_CHECK_INTERVAL_MS = 15 * 60 * 1000;

export function localCalendarDate(date: Date): string {
  const year = String(date.getFullYear()).padStart(4, "0");
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

const DEFAULT_TIMERS: NotificationTimerApi = {
  setTimeout: (handler, ms) => globalThis.setTimeout(handler, ms),
  clearTimeout: (handle) =>
    globalThis.clearTimeout(handle as ReturnType<typeof globalThis.setTimeout>),
};

type StoredNotification = {
  lot: DueNotificationLot;
  notificationDate: string;
  delivered: boolean;
  recorded: boolean;
  reason: NotificationFallbackReason | null;
  acknowledged: boolean;
};

type PermissionOutcome = "granted" | "denied" | "error";

export class NotificationDeliveryController {
  private readonly adapters: NotificationDeliveryAdapters;
  private readonly listener: (snapshot: NotificationSnapshot) => void;
  private readonly now: () => Date;
  private readonly timers: NotificationTimerApi;
  private readonly stateByKey = new Map<string, StoredNotification>();
  private readonly failureSet = new Set<NotificationFailureCode>();
  private checking = false;
  private inFlight: Promise<void> | null = null;
  private muted = false;
  private stopPolling: (() => void) | null = null;

  constructor(
    adapters: NotificationDeliveryAdapters,
    listener: (snapshot: NotificationSnapshot) => void = () => {},
  ) {
    this.adapters = adapters;
    this.listener = listener;
    this.now = adapters.now ?? (() => new Date());
    this.timers = adapters.timers ?? DEFAULT_TIMERS;
  }

  get snapshot(): NotificationSnapshot {
    const notices: InAppNotification[] = [];
    for (const [key, state] of this.stateByKey) {
      if (!state.acknowledged) {
        notices.push({
          key,
          lot: state.lot,
          notificationDate: state.notificationDate,
          reason: state.reason,
        });
      }
    }
    return {
      checking: this.checking,
      failures: Array.from(this.failureSet),
      notices,
    };
  }

  /**
   * Runs one check-and-deliver pass. Concurrent calls coalesce onto the
   * in-flight run so overlapping timers/retries cannot duplicate notices.
   */
  async checkNow(): Promise<void> {
    if (this.inFlight) return this.inFlight;

    this.checking = true;
    this.failureSet.clear();
    this.emit();

    const run = this.runCheck().catch(() => {
      this.recordFailure("poll-failed");
    });
    this.inFlight = run.finally(() => {
      this.checking = false;
      this.inFlight = null;
      this.emit();
    });
    return this.inFlight;
  }

  acknowledge(key: string): void {
    const state = this.stateByKey.get(key);
    if (!state || state.acknowledged) return;
    state.acknowledged = true;
    this.emit();
  }

  /**
   * Starts the initial check and then schedules each following check only
   * after the previous one settles. Returns an idempotent cleanup function
   * that clears the pending timer and suppresses stale snapshot updates.
   */
  start(intervalMs: number = NOTIFICATION_CHECK_INTERVAL_MS): () => void {
    if (this.stopPolling) return this.stopPolling;

    this.muted = false;
    let stopped = false;
    let timerHandle: unknown = null;

    const scheduleNext = () => {
      if (stopped) return;
      timerHandle = this.timers.setTimeout(() => {
        timerHandle = null;
        void this.checkNow().finally(() => {
          if (!stopped) scheduleNext();
        });
      }, intervalMs);
    };

    const stop = () => {
      if (stopped) return;
      stopped = true;
      if (timerHandle !== null) {
        this.timers.clearTimeout(timerHandle);
        timerHandle = null;
      }
      this.muted = true;
      if (this.stopPolling === stop) this.stopPolling = null;
    };

    this.stopPolling = stop;
    void this.checkNow().finally(() => {
      if (!stopped) scheduleNext();
    });
    return stop;
  }

  private emit(): void {
    if (this.muted) return;
    this.listener(this.snapshot);
  }

  private recordFailure(code: NotificationFailureCode): void {
    this.failureSet.add(code);
  }

  private async runCheck(): Promise<void> {
    const today = localCalendarDate(this.now());
    let dueLots: DueNotificationLot[];

    try {
      dueLots = await this.adapters.backend.listDue(today);
    } catch {
      this.recordFailure("poll-failed");
      return;
    }

    let permission: PermissionOutcome | null = null;

    for (const lot of dueLots) {
      const notificationDate = lot.notification_date || today;
      const key = `${lot.lot_id}|${notificationDate}`;
      const existing = this.stateByKey.get(key);

      if (existing) {
        if (!existing.recorded && existing.delivered) {
          await this.markShown(existing);
          this.emit();
        }
        continue;
      }

      const state: StoredNotification = {
        lot,
        notificationDate,
        delivered: false,
        recorded: false,
        reason: null,
        acknowledged: false,
      };
      this.stateByKey.set(key, state);

      if (lot.notified_today) {
        // Today's OS toast already fired; keep the lot visible in-app without
        // sending again or writing a duplicate log row.
        state.delivered = true;
        state.recorded = true;
        this.emit();
        continue;
      }

      permission = await this.ensurePermission(permission);

      if (permission !== "granted") {
        state.delivered = true;
        state.reason = "permission-denied";
        this.emit();
      } else {
        let message: NotificationMessage | null = null;
        try {
          message = this.adapters.formatMessage(lot);
          await this.adapters.os.send(message);
          state.delivered = true;
          if (!this.adapters.os.nativeDeliveryObservable) {
            state.reason = "native-unconfirmed";
            this.emit();
          }
        } catch {
          this.recordFailure("dispatch-failed");
          state.delivered = true;
          state.reason = "native-send-failed";
          this.emit();
        }
      }

      if (state.delivered) {
        await this.markShown(state);
        this.emit();
      }
    }
  }

  private async ensurePermission(
    current: PermissionOutcome | null,
  ): Promise<PermissionOutcome> {
    if (current !== null) return current;

    let outcome: PermissionOutcome;
    try {
      if (await this.adapters.os.isPermissionGranted()) {
        outcome = "granted";
      } else {
        const requested = await this.adapters.os.requestPermission();
        outcome = requested === "granted" ? "granted" : "denied";
      }
    } catch {
      outcome = "error";
    }

    if (outcome === "denied") {
      this.recordFailure("permission-denied");
    } else if (outcome === "error") {
      this.recordFailure("permission-error");
    }
    return outcome;
  }

  private async markShown(state: StoredNotification): Promise<void> {
    if (state.recorded) return;
    try {
      await this.adapters.backend.markShown({
        expiry_lot_id: state.lot.lot_id,
        notification_date: state.notificationDate,
      });
      state.recorded = true;
    } catch {
      this.recordFailure("mark-failed");
    }
  }
}
