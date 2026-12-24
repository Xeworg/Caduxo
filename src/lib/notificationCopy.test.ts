/**
 * Focused behavioural checks for expiry-notification copy selection.
 *
 * Run with the Node runtime bundled in the development environment:
 *   node src/lib/notificationCopy.test.ts
 *
 * The module under test is pure (no Tauri, Svelte, or i18n runtime imports),
 * so the harness uses literal templates mirroring the shipped en/es strings.
 */

import {
  formatNotificationCopy,
  isExpiredLot,
  type NotificationCopyTemplates,
} from "./notificationCopy.ts";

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

const templates: NotificationCopyTemplates = {
  titlePrefix: "⚠️ Expiry alert: ",
  bodyTemplate: ({ qty, expiry_date, location }) =>
    `${qty} expires on ${expiry_date} · ${location}`,
  expiredTitlePrefix: "⚠️ Expired product: ",
  expiredBodyTemplate: ({ qty, expiry_date, location }) =>
    `${qty} expired on ${expiry_date} · ${location}`,
};

const baseLot = {
  sku: "SKU-001",
  quantity: 3,
  unit: "pcs",
  expiry_date: "2026-12-20",
  store_name: "Main",
  location_name: "Fridge" as string | null,
};

// --- isExpiredLot -----------------------------------------------------------

test("isExpiredLot is true only when expiry_date is before the notification date", () => {
  assertEqual(isExpiredLot("2026-12-20", "2026-12-23"), true, "past expiry is expired");
  assertEqual(isExpiredLot("2026-12-23", "2026-12-23"), false, "expiry today is not expired");
  assertEqual(isExpiredLot("2026-12-24", "2026-12-23"), false, "future expiry is not expired");
});

// --- formatNotificationCopy -------------------------------------------------

test("formatNotificationCopy uses the expired copy for an expired lot", () => {
  const copy = formatNotificationCopy(baseLot, "2026-12-23", templates);
  assertEqual(copy.title, "⚠️ Expired product: SKU-001", "expired title");
  assertEqual(
    copy.body,
    "3 pcs expired on 2026-12-20 · Main / Fridge",
    "expired body with store/location",
  );
});

test("formatNotificationCopy keeps the upcoming copy for a lot expiring today", () => {
  const copy = formatNotificationCopy(
    { ...baseLot, expiry_date: "2026-12-23" },
    "2026-12-23",
    templates,
  );
  assertEqual(copy.title, "⚠️ Expiry alert: SKU-001", "upcoming title");
  assertEqual(
    copy.body,
    "3 pcs expires on 2026-12-23 · Main / Fridge",
    "upcoming body with store/location",
  );
});

test("formatNotificationCopy omits the location segment when the lot has none", () => {
  const copy = formatNotificationCopy(
    { ...baseLot, location_name: null },
    "2026-12-23",
    templates,
  );
  assertEqual(
    copy.body,
    "3 pcs expired on 2026-12-20 · Main",
    "expired body without location",
  );
});

// --- runner -----------------------------------------------------------------

let failures = 0;
for (const { name, run } of tests) {
  try {
    await run();
    console.log(`ok   ${name}`);
  } catch (error) {
    failures += 1;
    console.error(`FAIL ${name}`);
    console.error(error instanceof Error ? error.message : String(error));
  }
}

if (failures > 0) {
  throw new Error(`${failures} notification copy test(s) failed`);
}
console.log(`${tests.length} notification copy tests passed`);
