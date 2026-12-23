/**
 * Focused behavioural checks for the shell topbar scan planner.
 *
 * Run with Node:
 *   node src/lib/topbarScan.test.ts
 *
 * Pure functions only; no Tauri runtime, network, or database is touched.
 */

import {
  normalizeTopbarScanValue,
  planTopbarScan,
  type TopbarScanPlan,
} from "./topbarScan.ts";
import type { ScannerResolveResult } from "./scanner.ts";
import type { ExpiryLotResponse } from "./expiry_lots.ts";
import type { ProductResponse } from "./products.ts";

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
  if (a !== b) fail(`${message}: expected ${b}, got ${a}`);
}

function makeProduct(overrides: Partial<ProductResponse> = {}): ProductResponse {
  return {
    id: "prod-1",
    sku: "SKU-1",
    description: "Product",
    category_ids: [],
    default_unit: "u",
    default_unit_id: null,
    unit_type: "integer",
    default_alert_days_before: 30,
    notes: null,
    is_active: true,
    lifecycle: "active",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    ...overrides,
  };
}

function makeLot(overrides: Partial<ExpiryLotResponse> = {}): ExpiryLotResponse {
  return {
    id: "lot-1",
    product_id: "prod-1",
    store_id: "store-1",
    location_id: null,
    location_name: null,
    quantity: 1,
    unit: "u",
    expiry_date: "2026-02-01",
    alert_days_before: 30,
    batch_code: "B-1",
    status: "active",
    resolution: null,
    resolved_at: null,
    notes: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    unit_type: "integer",
    ...overrides,
  };
}

test("normalizeTopbarScanValue trims edges only", () => {
  assertEqual(normalizeTopbarScanValue("  AbC-123  "), "AbC-123", "trims whitespace");
  assertEqual(normalizeTopbarScanValue("  a b  "), "a b", "preserves inner spacing");
  assertEqual(normalizeTopbarScanValue("   "), "", "blank becomes empty");
});

test("lot match navigates to the scanned lot context", () => {
  const result: ScannerResolveResult = {
    match_type: "lot_match",
    lot: makeLot({ id: "lot-9", unit_type: "decimal" }),
    product: makeProduct({ id: "prod-9" }),
  };
  const plan = planTopbarScan(result);
  assertDeepEqual(
    plan,
    {
      kind: "navigate",
      request: {
        lotId: "lot-9",
        productId: "prod-9",
        unitType: "decimal",
      },
    },
    "lot match request",
  );
});

test("lot match falls back to product unit type when lot unit type is absent", () => {
  const result: ScannerResolveResult = {
    match_type: "lot_match",
    lot: makeLot({ id: "lot-2", unit_type: null }),
    product: makeProduct({ id: "prod-2", unit_type: "integer" }),
  };
  const plan: TopbarScanPlan = planTopbarScan(result);
  assertEqual(plan.kind, "navigate", "navigate plan");
  if (plan.kind !== "navigate") return;
  assertEqual(plan.request.lotId, "lot-2", "lot id");
  assertEqual(plan.request.unitType, "integer", "falls back to product unit type");
});

test("product match with lots selects the first FEFO lot", () => {
  const result: ScannerResolveResult = {
    match_type: "product_match",
    product: makeProduct({ id: "prod-3" }),
    lots: [
      makeLot({ id: "lot-first", unit_type: "integer" }),
      makeLot({ id: "lot-second", unit_type: "decimal" }),
    ],
  };
  const plan = planTopbarScan(result);
  assertDeepEqual(
    plan,
    {
      kind: "navigate",
      request: {
        lotId: "lot-first",
        productId: "prod-3",
        unitType: "integer",
      },
    },
    "first lot is used",
  );
});

test("product match without lots reports a no-lots outcome", () => {
  const result: ScannerResolveResult = {
    match_type: "product_match",
    product: makeProduct({ id: "prod-4", sku: "SKU-4" }),
    lots: [],
  };
  assertDeepEqual(
    planTopbarScan(result),
    { kind: "no-lots", sku: "SKU-4" },
    "no lots outcome",
  );
});

test("unknown result opens quick-create with the preserved scanned value", () => {
  const result: ScannerResolveResult = {
    match_type: "unknown",
    scanned_value: "7501055300012",
  };
  assertDeepEqual(
    planTopbarScan(result),
    {
      kind: "navigate",
      request: {
        lotId: "",
        productId: "",
        unitType: null,
        scannedValue: "7501055300012",
      },
    },
    "unknown request",
  );
});

// ─── Runner ──────────────────────────────────────────────────────────────────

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
  throw new Error(`${failures} topbarScan test(s) failed`);
}
