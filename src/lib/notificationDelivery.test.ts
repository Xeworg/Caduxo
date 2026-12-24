/**
 * Focused behavioural checks for the notification delivery controller (T5 / S2).
 *
 * Run with the Node runtime bundled in the development environment:
 *   node src/lib/notificationDelivery.test.ts
 *
 * No JavaScript test runner dependency is added to the project; this file uses
 * a tiny in-file harness with a fake OS notification adapter, a fake backend
 * adapter, a fake clock, and fake timers. It never touches the host OS
 * notification center, Tauri runtime, or a user database.
 */

import {
  NotificationDeliveryController,
  initialNotificationSnapshot,
  localCalendarDate,
  type DueNotificationLot,
  type NotificationBackendAdapter,
  type NotificationMessage,
  type NotificationOsAdapter,
  type NotificationSnapshot,
  type NotificationTimerApi,
} from "./notificationDelivery.ts";

type TestCase = {
  name: string;
  run: () => void | Promise<void>;
};

const tests: TestCase[] = [];

function test(name: string, run: () => void | Promise<void>): void {
  tests.push({ name, run });
}

function fail(message: string): never {
  throw new Error(message);
}

function assertEqual<T>(actual: T, expected: T, message: string): void {
  if (actual !== expected) {
    fail(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
  }
}

function assertTrue(value: boolean, message: string): void {
  if (!value) fail(message);
}

function assertIncludes(haystack: string, needle: string, message: string): void {
  if (!haystack.includes(needle)) {
    fail(`${message}: expected ${JSON.stringify(haystack)} to include ${JSON.stringify(needle)}`);
  }
}

type Deferred<T> = {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
};

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flush(): Promise<void> {
  for (let i = 0; i < 20; i += 1) {
    await Promise.resolve();
  }
}

function fakeClockDate(
  local: { year: number; month: number; day: number },
  utcIso: string,
): Date {
  return {
    getFullYear: () => local.year,
    getMonth: () => local.month - 1,
    getDate: () => local.day,
    getUTCFullYear: () => Number(utcIso.slice(0, 4)),
    getUTCMonth: () => Number(utcIso.slice(5, 7)) - 1,
    getUTCDate: () => Number(utcIso.slice(8, 10)),
    toISOString: () => utcIso,
  } as unknown as Date;
}

function makeLot(overrides: Partial<DueNotificationLot> = {}): DueNotificationLot {
  return {
    lot_id: "lot-1",
    product_id: "product-1",
    sku: "SKU-SECRET-001",
    description: "Sensitive product description",
    store_id: "store-1",
    store_name: "Main store",
    location_id: "location-1",
    location_name: "Fridge",
    quantity: 3,
    unit: "pcs",
    expiry_date: "2026-07-02",
    alert_days_before: 7,
    notification_date: "2026-07-01",
    notified_today: false,
    ...overrides,
  };
}

class FakeOsAdapter implements NotificationOsAdapter {
  permissionGranted = true;
  requestResult = "granted";
  nativeDeliveryObservable = true;
  permissionChecks = 0;
  permissionRequests = 0;
  sendCalls: NotificationMessage[] = [];
  isPermissionError: unknown = null;
  requestPermissionError: unknown = null;
  sendError: unknown = null;

  async isPermissionGranted(): Promise<boolean> {
    this.permissionChecks += 1;
    if (this.isPermissionError) throw this.isPermissionError;
    return this.permissionGranted;
  }

  async requestPermission(): Promise<string> {
    this.permissionRequests += 1;
    if (this.requestPermissionError) throw this.requestPermissionError;
    return this.requestResult;
  }

  async send(message: NotificationMessage): Promise<void> {
    this.sendCalls.push(message);
    if (this.sendError) throw this.sendError;
  }
}

class FakeBackendAdapter implements NotificationBackendAdapter {
  due: DueNotificationLot[] = [];
  listCalls: string[] = [];
  markCalls: Array<{ expiry_lot_id: string; notification_date: string }> = [];
  listError: unknown = null;
  markError: unknown = null;
  dedupeOnMark = true;
  nextList: Promise<DueNotificationLot[]> | null = null;
  afterList: (() => void) | null = null;

  async listDue(today: string): Promise<DueNotificationLot[]> {
    this.listCalls.push(today);
    if (this.nextList) {
      const pending = this.nextList;
      this.nextList = null;
      const rows = await pending;
      this.afterList?.();
      return rows;
    }
    const rows = this.due.map((lot) => ({ ...lot }));
    this.afterList?.();
    if (this.listError) throw this.listError;
    return rows;
  }

  async markShown(input: { expiry_lot_id: string; notification_date: string }): Promise<void> {
    this.markCalls.push({ ...input });
    if (this.markError) throw this.markError;
    if (this.dedupeOnMark) {
      this.due = this.due.filter(
        (lot) =>
          !(
            lot.lot_id === input.expiry_lot_id &&
            lot.notification_date === input.notification_date
          ),
      );
    }
  }
}

class FakeTimers implements NotificationTimerApi {
  tasks = new Map<number, { handler: () => void; ms: number }>();
  setCalls: Array<{ handle: number; ms: number }> = [];
  clearCalls: unknown[] = [];
  private nextHandle = 1;

  setTimeout(handler: () => void, ms: number): unknown {
    const handle = this.nextHandle;
    this.nextHandle += 1;
    this.tasks.set(handle, { handler, ms });
    this.setCalls.push({ handle, ms });
    return handle;
  }

  clearTimeout(handle: unknown): void {
    this.clearCalls.push(handle);
    this.tasks.delete(handle as number);
  }

  runNext(): void {
    const next = this.tasks.entries().next().value as
      | [number, { handler: () => void; ms: number }]
      | undefined;
    if (!next) fail("expected a scheduled timer");
    const [handle, task] = next;
    this.tasks.delete(handle);
    task.handler();
  }
}

type Harness = {
  os: FakeOsAdapter;
  backend: FakeBackendAdapter;
  timers: FakeTimers;
  snapshots: NotificationSnapshot[];
  controller: NotificationDeliveryController;
  setNow: (date: Date) => void;
};

function makeHarness(options: {
  due?: DueNotificationLot[];
  now?: Date;
  timers?: FakeTimers;
} = {}): Harness {
  const os = new FakeOsAdapter();
  const backend = new FakeBackendAdapter();
  backend.due = (options.due ?? []).map((lot) => ({ ...lot }));
  const timers = options.timers ?? new FakeTimers();
  const snapshots: NotificationSnapshot[] = [];
  let now = options.now ?? fakeClockDate(
    { year: 2026, month: 6, day: 30 },
    "2026-07-01T02:00:00.000Z",
  );
  const controller = new NotificationDeliveryController(
    {
      os,
      backend,
      formatMessage: (lot) => ({
        title: `Alert ${lot.sku}`,
        body: `${lot.quantity} ${lot.unit} expires ${lot.expiry_date} · ${
          lot.location_name ? `${lot.store_name} / ${lot.location_name}` : lot.store_name
        }`,
      }),
      now: () => now,
      timers,
    },
    (snapshot) => {
      snapshots.push(snapshot);
    },
  );
  return {
    os,
    backend,
    timers,
    snapshots,
    controller,
    setNow: (date: Date) => {
      now = date;
    },
  };
}

// ─── Local calendar date ─────────────────────────────────────────────────────

test("local calendar date uses local getters instead of UTC ISO", () => {
  const instant = fakeClockDate(
    { year: 2026, month: 6, day: 30 },
    "2026-07-01T02:00:00.000Z",
  );
  assertEqual(localCalendarDate(instant), "2026-06-30", "local date must win over UTC date");
});

test("check uses one local date and marks with returned lot date across midnight", async () => {
  const h = makeHarness({ due: [makeLot({ notification_date: "2026-06-30" })] });
  h.backend.afterList = () => {
    h.setNow(fakeClockDate({ year: 2026, month: 7, day: 1 }, "2026-07-01T06:00:00.000Z"));
  };

  await h.controller.checkNow();

  assertEqual(h.backend.listCalls.length, 1, "one due-list query");
  assertEqual(h.backend.listCalls[0], "2026-06-30", "due list uses local calendar date");
  assertEqual(h.backend.markCalls.length, 1, "one mark call");
  assertEqual(
    h.backend.markCalls[0].notification_date,
    "2026-06-30",
    "mark uses the returned lot date instead of recomputing after midnight",
  );
  assertEqual(h.os.sendCalls.length, 1, "native notification dispatched once");
});

// ─── Failure surfacing and in-app fallback ───────────────────────────────────

test("permission denied surfaces failure, shows in-app notice, and marks shown", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.os.permissionGranted = false;
  h.os.requestResult = "denied";

  await h.controller.checkNow();

  assertEqual(h.os.permissionRequests, 1, "permission is requested once");
  assertEqual(h.os.sendCalls.length, 0, "denied permission must not call OS send");
  assertEqual(h.controller.snapshot.notices.length, 1, "due alert must be visible in app");
  assertEqual(h.controller.snapshot.notices[0].reason, "permission-denied", "fallback reason");
  assertTrue(
    h.controller.snapshot.failures.includes("permission-denied"),
    "permission denial must be surfaced",
  );
  assertEqual(h.backend.markCalls.length, 1, "in-app display counts as meaningful shown state");
  assertEqual(
    h.backend.markCalls[0].notification_date,
    "2026-07-01",
    "mark uses the lot notification date",
  );

  await h.controller.checkNow();
  assertEqual(h.controller.snapshot.notices.length, 1, "notice is not duplicated across checks");
});

test("send failure surfaces failure and falls back to in-app without leaking lot data", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.os.sendError = new Error("OS failed for SKU-SECRET-001 and Sensitive product description");

  await h.controller.checkNow();

  assertEqual(h.os.sendCalls.length, 1, "send attempted once");
  assertEqual(h.controller.snapshot.notices.length, 1, "failed OS send falls back to in-app");
  assertEqual(h.controller.snapshot.notices[0].reason, "native-send-failed", "fallback reason");
  assertTrue(
    h.controller.snapshot.failures.includes("dispatch-failed"),
    "send failure must be surfaced",
  );
  assertEqual(h.backend.markCalls.length, 1, "in-app display is recorded only after fallback");
  const failuresText = JSON.stringify({
    failures: h.controller.snapshot.failures,
  });
  assertTrue(
    !failuresText.includes("SKU-SECRET-001") &&
      !failuresText.includes("Sensitive product description"),
    "failure surface must not expose inventory data",
  );
});

test("Windows unconfirmed dispatch success mirrors the due alert in app", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.os.nativeDeliveryObservable = false;

  await h.controller.checkNow();

  assertEqual(h.os.sendCalls.length, 1, "native toast delivery is still attempted");
  assertEqual(h.controller.snapshot.notices.length, 1, "unconfirmed toast is shown in app");
  assertEqual(h.controller.snapshot.notices[0].reason, "native-unconfirmed", "fallback reason");
  assertEqual(h.controller.snapshot.failures.length, 0, "unconfirmed is not a failed call");
  assertEqual(h.backend.markCalls.length, 1, "in-app display is marked shown");

  await h.controller.checkNow();
  assertEqual(h.os.sendCalls.length, 1, "no duplicate OS notification on later poll");
  assertEqual(h.controller.snapshot.notices.length, 1, "no duplicate in-app notice");
});

test("confirmable successful native dispatch is listed in-app with null reason", async () => {
  const h = makeHarness({ due: [makeLot()] });

  await h.controller.checkNow();

  assertEqual(h.os.sendCalls.length, 1, "native notification dispatched");
  assertIncludes(h.os.sendCalls[0].title, "SKU-SECRET-001", "native title");
  assertIncludes(h.os.sendCalls[0].body, "Main store / Fridge", "native body includes location");
  assertEqual(h.controller.snapshot.notices.length, 1, "delivered native notice is listed in-app");
  assertEqual(
    h.controller.snapshot.notices[0].reason,
    null,
    "delivered native notice has no fallback reason",
  );
  assertEqual(h.controller.snapshot.failures.length, 0, "successful dispatch has no failure");
  assertEqual(h.backend.markCalls.length, 1, "successful dispatch is marked shown");
});

test("delivered native notice remains one in-app notice across repeated polls", async () => {
  const h = makeHarness({ due: [makeLot()] });

  await h.controller.checkNow();
  assertEqual(h.controller.snapshot.notices.length, 1, "delivered notice visible in app");
  assertEqual(h.controller.snapshot.notices[0].reason, null, "OS delivery has null reason");

  h.backend.due = [makeLot()];
  await h.controller.checkNow();
  assertEqual(h.os.sendCalls.length, 1, "repeated poll does not resend the OS toast");
  assertEqual(h.controller.snapshot.notices.length, 1, "repeated poll does not duplicate notice");
});

test("notified_today lot creates an in-app notice without OS send or markShown", async () => {
  const h = makeHarness({ due: [makeLot({ notified_today: true })] });

  await h.controller.checkNow();

  assertEqual(h.os.sendCalls.length, 0, "already-notified lot must not send an OS toast");
  assertEqual(h.backend.markCalls.length, 0, "already-notified lot must not call markShown");
  assertEqual(h.controller.snapshot.notices.length, 1, "already-notified lot is listed in app");
  assertEqual(
    h.controller.snapshot.notices[0].reason,
    null,
    "already-notified lot has no fallback reason",
  );
  assertEqual(h.controller.snapshot.failures.length, 0, "already-notified lot is not a failure");

  await h.controller.checkNow();
  assertEqual(h.os.sendCalls.length, 0, "repeated poll still does not send an OS toast");
  assertEqual(h.backend.markCalls.length, 0, "repeated poll still does not mark shown");
  assertEqual(h.controller.snapshot.notices.length, 1, "repeated poll does not duplicate notice");
});

test("acknowledging a delivered notice removes it and later polls do not re-add it", async () => {
  const h = makeHarness({ due: [makeLot()] });

  await h.controller.checkNow();
  assertEqual(h.controller.snapshot.notices.length, 1, "delivered notice listed before dismiss");
  const key = h.controller.snapshot.notices[0].key;
  h.controller.acknowledge(key);
  assertEqual(h.controller.snapshot.notices.length, 0, "acknowledge removes the notice");

  h.backend.due = [makeLot()];
  await h.controller.checkNow();
  assertEqual(
    h.controller.snapshot.notices.length,
    0,
    "later poll does not re-add the acknowledged notice",
  );
  assertEqual(h.os.sendCalls.length, 1, "later poll does not resend the OS toast");
});

test("acknowledged lot reappears in a new session while still due", async () => {
  const first = makeHarness({ due: [makeLot()] });
  await first.controller.checkNow();
  assertEqual(first.controller.snapshot.notices.length, 1, "notice listed in first session");
  first.controller.acknowledge(first.controller.snapshot.notices[0].key);
  assertEqual(first.controller.snapshot.notices.length, 0, "dismissed in first session");

  const restarted = makeHarness({ due: [makeLot({ notified_today: true })] });
  await restarted.controller.checkNow();
  assertEqual(restarted.controller.snapshot.notices.length, 1, "new session lists still-due lot");
  assertEqual(restarted.controller.snapshot.notices[0].reason, null, "no fallback reason");
  assertEqual(restarted.os.sendCalls.length, 0, "new session does not resend today's OS toast");
  assertEqual(restarted.backend.markCalls.length, 0, "new session does not re-mark today");
});

test("fallback notices keep their reason", async () => {
  const denied = makeHarness({ due: [makeLot()] });
  denied.os.permissionGranted = false;
  denied.os.requestResult = "denied";
  await denied.controller.checkNow();
  assertEqual(denied.controller.snapshot.notices.length, 1, "permission-denied notice visible");
  assertEqual(
    denied.controller.snapshot.notices[0].reason,
    "permission-denied",
    "permission-denied reason",
  );

  const failed = makeHarness({ due: [makeLot()] });
  failed.os.sendError = new Error("send failed");
  await failed.controller.checkNow();
  assertEqual(failed.controller.snapshot.notices.length, 1, "dispatch-failed notice visible");
  assertEqual(
    failed.controller.snapshot.notices[0].reason,
    "native-send-failed",
    "native-send-failed reason",
  );
  assertTrue(
    failed.controller.snapshot.failures.includes("dispatch-failed"),
    "dispatch-failed failure code surfaced",
  );

  const unconfirmed = makeHarness({ due: [makeLot()] });
  unconfirmed.os.nativeDeliveryObservable = false;
  await unconfirmed.controller.checkNow();
  assertEqual(unconfirmed.controller.snapshot.notices.length, 1, "native-unconfirmed notice visible");
  assertEqual(
    unconfirmed.controller.snapshot.notices[0].reason,
    "native-unconfirmed",
    "native-unconfirmed reason",
  );
});

test("permission request granted enables normal native delivery", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.os.permissionGranted = false;
  h.os.requestResult = "granted";

  await h.controller.checkNow();

  assertEqual(h.os.permissionRequests, 1, "permission requested once");
  assertEqual(h.os.sendCalls.length, 1, "native send runs after permission grant");
  assertEqual(h.controller.snapshot.notices.length, 1, "delivered notice is listed in-app");
  assertEqual(h.controller.snapshot.notices[0].reason, null, "delivered notice has null reason");
  assertEqual(h.controller.snapshot.failures.length, 0, "no failure after grant");
});

test("permission check error falls back to in-app instead of crashing", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.os.isPermissionError = new Error("Notification API unavailable");

  await h.controller.checkNow();

  assertTrue(
    h.controller.snapshot.failures.includes("permission-error"),
    "permission API error must be surfaced",
  );
  assertEqual(h.os.sendCalls.length, 0, "no OS send after permission error");
  assertEqual(h.controller.snapshot.notices.length, 1, "due alert still visible in app");
  assertEqual(h.controller.snapshot.notices[0].reason, "permission-denied", "fallback reason");
  assertEqual(h.backend.markCalls.length, 1, "in-app display is marked shown");
});

test("mark failure is surfaced and retried without resending the notice", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.backend.markError = new Error("database locked");

  await h.controller.checkNow();

  assertTrue(
    h.controller.snapshot.failures.includes("mark-failed"),
    "mark failure must not be swallowed",
  );
  assertEqual(h.os.sendCalls.length, 1, "OS dispatch happened once");
  assertEqual(h.backend.markCalls.length, 1, "first mark attempted");

  h.backend.markError = null;
  await h.controller.checkNow();

  assertEqual(h.os.sendCalls.length, 1, "retry must not resend duplicate OS notification");
  assertEqual(h.backend.markCalls.length, 2, "mark is retried on the next check");
  assertEqual(h.controller.snapshot.failures.length, 0, "successful retry clears failure");
});

test("poll failure surfaces retryable error and later success clears it", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.backend.listError = new Error("database locked for SKU-SECRET-001");

  await h.controller.checkNow();

  assertTrue(
    h.controller.snapshot.failures.includes("poll-failed"),
    "poll failure must be surfaced",
  );
  assertEqual(h.controller.snapshot.notices.length, 0, "no candidates known after poll failure");
  assertEqual(h.os.sendCalls.length, 0, "no dispatch after poll failure");

  h.backend.listError = null;
  await h.controller.checkNow();

  assertEqual(h.controller.snapshot.failures.length, 0, "successful retry clears poll failure");
  assertEqual(h.os.sendCalls.length, 1, "later check dispatches due alert");
  assertEqual(h.backend.markCalls.length, 1, "later check marks shown");
});

// ─── Dedup, acknowledgement, overlap, and lifecycle ──────────────────────────

test("acknowledging a notice removes it and later checks do not duplicate it", async () => {
  const h = makeHarness({ due: [makeLot()] });
  h.os.permissionGranted = false;
  h.os.requestResult = "denied";

  await h.controller.checkNow();
  assertEqual(h.controller.snapshot.notices.length, 1, "notice visible before acknowledge");
  const key = h.controller.snapshot.notices[0].key;
  h.controller.acknowledge(key);
  assertEqual(h.controller.snapshot.notices.length, 0, "acknowledge hides the notice");

  // Even if a backend repeats the same lot+date row, same-day state is not re-notified.
  h.backend.due = [makeLot()];
  await h.controller.checkNow();
  assertEqual(h.controller.snapshot.notices.length, 0, "acknowledged notice is not duplicated");
  assertEqual(h.os.sendCalls.length, 0, "no OS send for already handled row");
});

test("same lot on a different notification date is notified per date", async () => {
  const h = makeHarness({ due: [makeLot({ notification_date: "2026-07-01" })] });

  await h.controller.checkNow();
  h.backend.due = [makeLot({ notification_date: "2026-07-02" })];
  await h.controller.checkNow();

  assertEqual(h.os.sendCalls.length, 2, "a new local date is notified again");
  assertEqual(h.backend.markCalls.length, 2, "each date is marked separately");
  assertEqual(
    h.backend.markCalls[0].notification_date,
    "2026-07-01",
    "first date mark",
  );
  assertEqual(
    h.backend.markCalls[1].notification_date,
    "2026-07-02",
    "second date mark",
  );
});

test("concurrent checks coalesce so polling cannot overlap", async () => {
  const h = makeHarness();
  const pending = deferred<DueNotificationLot[]>();
  h.backend.nextList = pending.promise;

  const first = h.controller.checkNow();
  const second = h.controller.checkNow();

  assertEqual(h.backend.listCalls.length, 1, "overlapping check must reuse the in-flight run");
  pending.resolve([makeLot()]);
  await Promise.all([first, second]);

  assertEqual(h.os.sendCalls.length, 1, "one notification dispatch for the coalesced run");
  assertEqual(h.backend.markCalls.length, 1, "one mark for the coalesced run");
});

test("polling schedules after completion and cleanup stops future checks", async () => {
  const timers = new FakeTimers();
  const h = makeHarness({ timers });

  const stop = h.controller.start(1000);
  await flush();

  assertEqual(h.backend.listCalls.length, 1, "start runs one immediate check");
  assertEqual(timers.setCalls.length, 1, "next check is scheduled after completion");
  assertEqual(timers.setCalls[0].ms, 1000, "configured interval is used");

  timers.runNext();
  await flush();
  assertEqual(h.backend.listCalls.length, 2, "scheduled timer runs the next check");
  assertEqual(timers.setCalls.length, 2, "next check is scheduled after the second run");

  const pendingHandle = timers.setCalls[1].handle;
  stop();
  assertTrue(timers.clearCalls.includes(pendingHandle), "cleanup clears the pending timer");
  assertEqual(timers.tasks.size, 0, "no timer remains after cleanup");
});

test("cleanup during an in-flight check prevents further polling and stale updates", async () => {
  const timers = new FakeTimers();
  const h = makeHarness({ timers });
  const pending = deferred<DueNotificationLot[]>();
  h.backend.nextList = pending.promise;

  const stop = h.controller.start(1000);
  await flush();
  assertEqual(h.backend.listCalls.length, 1, "startup check in flight");
  const snapshotsBeforeStop = h.snapshots.length;
  stop();

  pending.resolve([makeLot()]);
  await h.controller.checkNow();
  await flush();

  assertEqual(timers.setCalls.length, 0, "stopped poller schedules no timer after in-flight run");
  assertEqual(timers.tasks.size, 0, "no timer remains after stopped in-flight run");
  assertEqual(
    h.snapshots.length,
    snapshotsBeforeStop,
    "stopped controller emits no stale snapshots after cleanup",
  );
});

// ─── Runner ──────────────────────────────────────────────────────────────────

const initial = initialNotificationSnapshot();
assertEqual(initial.checking, false, "initial snapshot is idle");
assertEqual(initial.failures.length, 0, "initial snapshot has no failures");
assertEqual(initial.notices.length, 0, "initial snapshot has no notices");

let failures = 0;
for (const current of tests) {
  try {
    await current.run();
    console.log(`ok - ${current.name}`);
  } catch (error) {
    failures += 1;
    console.error(`not ok - ${current.name}`);
    console.error(error instanceof Error ? error.message : String(error));
  }
}

console.log(`${tests.length - failures}/${tests.length} tests passed`);
if (failures > 0) {
  throw new Error(`${failures} notification delivery test(s) failed`);
}
