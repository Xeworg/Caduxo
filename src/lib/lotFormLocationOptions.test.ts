/**
 * Focused behavioural checks for the lot form location picker options.
 *
 * Run with the Node runtime bundled in the development environment:
 *   node src/lib/lotFormLocationOptions.test.ts
 *
 * The module under test is pure (no Tauri, Svelte, or i18n runtime imports).
 */

import {
  buildLocationOptions,
  type LocationOption,
} from "./lotFormLocationOptions.ts";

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
    fail(
      `${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`,
    );
  }
}

const labels = {
  noLocation: "— Ninguna —",
  selectLocation: "Seleccionar ubicación",
};

const locations = [
  { id: "loc-1", name: "Camara helados" },
  { id: "loc-2", name: "Estante" },
];

// --- required initial location ---------------------------------------------

test("a required location shows the select-location placeholder while unselected", () => {
  const options = buildLocationOptions(locations, true, labels);
  const placeholder: LocationOption = options[0];
  assertEqual(placeholder.value, "", "placeholder carries the unselected value");
  assertEqual(
    placeholder.label,
    "Seleccionar ubicación",
    "placeholder displays the select-location prompt, not a real location",
  );
  assertEqual(placeholder.disabled, true, "placeholder is not selectable");
});

test("a required location lists the store locations after the placeholder in order", () => {
  const options = buildLocationOptions(locations, true, labels);
  assertEqual(options.length, 3, "placeholder plus two locations");
  assertEqual(options[1].value, "loc-1", "first location id");
  assertEqual(options[1].label, "Camara helados", "first location name");
  assertEqual(options[2].value, "loc-2", "second location id");
  assertEqual(options[2].label, "Estante", "second location name");
  const emptyValues = options.filter((o) => o.value === "").length;
  assertEqual(emptyValues, 1, "exactly one row carries the unselected value");
});

// --- optional initial location (existing behaviour) -------------------------

test("an optional location keeps the selectable no-location row first", () => {
  const options = buildLocationOptions(locations, false, labels);
  assertEqual(options.length, 3, "no-location row plus two locations");
  assertEqual(options[0].value, "", "no-location row carries the empty value");
  assertEqual(options[0].label, "— Ninguna —", "no-location label");
  assertEqual(options[0].disabled ?? false, false, "no-location row stays selectable");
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
  throw new Error(`${failures} lot form location option test(s) failed`);
}
console.log(`${tests.length} lot form location option tests passed`);
