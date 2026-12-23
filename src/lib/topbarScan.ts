/**
 * Pure planner for the shell topbar scan field.
 *
 * The topbar sends the scanned value through the same backend resolver the
 * Scanner uses (`resolve_scanner_code`, active-store aware) and maps the
 * resolved outcome onto the existing in-memory Scanner navigation channel:
 *
 * - Lot match / product match with active lots → open that lot in Scanner's
 *   pinned lot context (the backend already orders `lots` in FEFO order).
 * - Product match without active lots → surface the honest "no active lots"
 *   notice instead of routing into a misleading creation flow.
 * - Unknown → open Scanner's product quick-create flow seeded with the
 *   scanned value, mirroring the existing Dashboard scan hand-off.
 */

import type { ScannerResolveResult } from "./scanner.js";
import type { ScannerNavigationRequest } from "./navigation.js";

export type TopbarScanPlan =
  | { kind: "navigate"; request: ScannerNavigationRequest }
  | { kind: "no-lots"; sku: string };

/** Normalises the raw topbar input without altering internal characters. */
export function normalizeTopbarScanValue(raw: string): string {
  return raw.trim();
}

/** Maps a backend resolver result to the shell's next action. */
export function planTopbarScan(result: ScannerResolveResult): TopbarScanPlan {
  switch (result.match_type) {
    case "lot_match":
      return {
        kind: "navigate",
        request: {
          lotId: result.lot.id,
          productId: result.product.id,
          unitType: result.lot.unit_type ?? result.product.unit_type ?? null,
        },
      };
    case "product_match": {
      const lot = result.lots[0];
      if (lot) {
        return {
          kind: "navigate",
          request: {
            lotId: lot.id,
            productId: result.product.id,
            unitType: lot.unit_type ?? result.product.unit_type ?? null,
          },
        };
      }
      return { kind: "no-lots", sku: result.product.sku };
    }
    case "unknown":
      return {
        kind: "navigate",
        request: {
          lotId: "",
          productId: "",
          unitType: null,
          scannedValue: result.scanned_value,
        },
      };
  }
}
