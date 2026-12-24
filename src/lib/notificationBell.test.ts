/**
 * Focused behavioural checks for the topbar notification bell summary.
 *
 * Run with the Node runtime bundled in the development environment:
 *   node src/lib/notificationBell.test.ts
 *
 * The module under test is pure (no Tauri, Svelte, or i18n runtime imports),
 * so the harness uses literal templates mirroring the shipped en/es strings.
 */

import {
  countPendingNotifications,
  formatNotificationBellAriaLabel,
  notificationBellState,
} from "./notificationBell.ts";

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

function assertDeepEqual(actual: unknown, expected: unknown, message: string): void {
  const a = JSON.stringify(actual);
  const b = JSON.stringify(expected);
  if (a !== b) {
    fail(`${message}: expected ${b}, got ${a}`);
  }
}

const esBellAriaTemplate = "Notificaciones pendientes: {count}";
const enBellAriaTemplate = "Pending notifications: {count}";

const notice = (key: string) => ({ key });

// --- countPendingNotifications ---------------------------------------------

test("countPendingNotifications returns zero when there are no notices", () => {
  assertEqual(countPendingNotifications({ notices: [] }), 0, "empty notices count");
});

test("countPendingNotifications returns the number of pending notices", () => {
  assertEqual(
    countPendingNotifications({ notices: [notice("a"), notice("b"), notice("c")] }),
    3,
    "nonzero notices count",
  );
});

// --- formatNotificationBellAriaLabel ---------------------------------------

test("formatNotificationBellAriaLabel fills the localized count template", () => {
  assertEqual(
    formatNotificationBellAriaLabel(esBellAriaTemplate, 0),
    "Notificaciones pendientes: 0",
    "spanish zero-count label",
  );
  assertEqual(
    formatNotificationBellAriaLabel(esBellAriaTemplate, 2),
    "Notificaciones pendientes: 2",
    "spanish pending label",
  );
  assertEqual(
    formatNotificationBellAriaLabel(enBellAriaTemplate, 1),
    "Pending notifications: 1",
    "english pending label",
  );
});

// --- notificationBellState --------------------------------------------------

test("notificationBellState hides the badge and labels zero pending notices", () => {
  const state = notificationBellState({ notices: [] }, (count) =>
    formatNotificationBellAriaLabel(esBellAriaTemplate, count),
  );
  assertDeepEqual(
    state,
    {
      count: 0,
      showBadge: false,
      badgeText: "",
      ariaLabel: "Notificaciones pendientes: 0",
    },
    "zero pending state",
  );
});

test("notificationBellState shows the badge with the pending count and localized label", () => {
  const state = notificationBellState(
    { notices: [notice("a"), notice("b")] },
    (count) => formatNotificationBellAriaLabel(enBellAriaTemplate, count),
  );
  assertDeepEqual(
    state,
    {
      count: 2,
      showBadge: true,
      badgeText: "2",
      ariaLabel: "Pending notifications: 2",
    },
    "nonzero pending state",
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
  throw new Error(`${failures} notification bell test(s) failed`);
}
console.log(`${tests.length} notification bell tests passed`);
