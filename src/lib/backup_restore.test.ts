/**
 * Focused behavioural checks for the `.cadbk` backup/restore frontend seam
 * (T12 / S10).
 *
 * Run with Node:
 *   node src/lib/backup_restore.test.ts
 *
 * Uses the injectable dialog/IPC adapter with fake dialogs and a fake bridge.
 * No Tauri runtime, native app, real database, or user files are touched.
 */

// @ts-ignore -- Node builtin is available in the test runner; the repo does not ship @types/node.
import { readFileSync } from "node:fs";
import en from "../i18n/en/index.ts";
import es from "../i18n/es/index.ts";
import {
  BACKUP_EXPORT_FILTERS,
  BACKUP_RESTORE_FILTERS,
  backupDefaultFilename,
  createBackupRestoreAdapter,
  type BackupResult,
  type RestoreInput,
  type RestoreResult,
  type RestoreValidation,
} from "./backup_restore.ts";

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

class FakeDialogs {
  saveCalls: Array<Record<string, unknown> | undefined> = [];
  openCalls: Array<Record<string, unknown> | undefined> = [];
  saveResult: string | null = "/tmp/caduxo-backup-2026-12-23.cadbk";
  openResult: string | string[] | null = "/tmp/legacy-backup.db";

  async save(options?: Record<string, unknown>): Promise<string | null> {
    this.saveCalls.push(options);
    return this.saveResult;
  }

  async open(options?: Record<string, unknown>): Promise<string | string[] | null> {
    this.openCalls.push(options);
    return this.openResult;
  }
}

function makeValidation(overrides: Partial<RestoreValidation> = {}): RestoreValidation {
  return {
    isValidSqlite: true,
    hasExpectedSchema: true,
    isVersionCompatible: true,
    checks: ["Valid Caduxo backup package"],
    checkCodes: ["package_valid"],
    detectedSchemaVersion: 20,
    canRestore: true,
    requiresUpgrade: false,
    latestSchemaVersion: 20,
    ...overrides,
  };
}

function makeBridge(handlers: {
  exportResult?: BackupResult;
  validation?: RestoreValidation;
  restoreResult?: RestoreResult;
} = {}) {
  const calls: Array<{ command: string; args: Record<string, unknown> | undefined }> = [];
  return {
    calls,
    bridge: {
      invoke: async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
        calls.push({ command, args });
        if (command === "export_backup") {
          return (handlers.exportResult ?? {
            path: "/tmp/caduxo-backup-2026-12-23.cadbk",
            bytes: 2048,
            schemaVersion: 20,
          }) as T;
        }
        if (command === "validate_backup") {
          return (handlers.validation ?? makeValidation()) as T;
        }
        if (command === "restore_backup") {
          return (handlers.restoreResult ?? {
            databasePath: "/tmp/active.db",
            schemaVersion: 20,
          }) as T;
        }
        throw new Error(`unexpected command: ${command}`);
      },
    },
  };
}

// ─── Picker/export seam behavior ─────────────────────────────────────────────

test("default backup filename uses the final .cadbk extension and YYYY-MM-DD date", () => {
  const name = backupDefaultFilename(new Date("2026-12-23T23:45:00.000Z"));
  assertEqual(name, "caduxo-backup-2026-12-23.cadbk", "default filename");
  assertTrue(!name.includes(".caduxo-backup"), "superseded proposal is not a suffix");
  assertTrue(!name.endsWith(".db"), "new manual export is not a raw .db filename");
});

test("export dialog defaults to .cadbk only and invokes export_backup with chosen path", async () => {
  const dialogs = new FakeDialogs();
  const { bridge, calls } = makeBridge();
  const adapter = createBackupRestoreAdapter(
    bridge,
    dialogs,
    () => new Date("2026-12-23T10:00:00.000Z"),
  );

  const result = await adapter.exportWithDialog();

  assertEqual(dialogs.saveCalls.length, 1, "save dialog called once");
  const options = dialogs.saveCalls[0] as {
    defaultPath?: string;
    filters?: Array<{ name: string; extensions: string[] }>;
  };
  assertEqual(
    options.defaultPath,
    "caduxo-backup-2026-12-23.cadbk",
    "save dialog default path",
  );
  assertEqual(options.filters?.length, 1, "export filter count");
  assertEqual(options.filters?.[0]?.extensions.join(","), "cadbk", "export filter extension");
  assertEqual(BACKUP_EXPORT_FILTERS[0]?.extensions[0], "cadbk", "exported filter constant");
  assertEqual(calls.length, 1, "one native export call");
  assertEqual(calls[0].command, "export_backup", "export command name");
  assertEqual(
    calls[0].args?.destination,
    "/tmp/caduxo-backup-2026-12-23.cadbk",
    "chosen destination forwarded",
  );
  assertEqual(result?.bytes, 2048, "export result returned");
});

test("cancelled export dialog performs no native export", async () => {
  const dialogs = new FakeDialogs();
  dialogs.saveResult = null;
  const { bridge, calls } = makeBridge();
  const adapter = createBackupRestoreAdapter(bridge, dialogs);

  const result = await adapter.exportWithDialog();

  assertEqual(result, null, "cancel returns null");
  assertEqual(calls.length, 0, "cancel must not invoke export_backup");
});

test("restore picker offers .cadbk first and legacy .db/.sqlite/.sqlite3 filters", async () => {
  const dialogs = new FakeDialogs();
  dialogs.openResult = "/tmp/drive/older-backup.db";
  const { bridge, calls } = makeBridge();
  const adapter = createBackupRestoreAdapter(bridge, dialogs);

  const result = await adapter.validateWithDialog();

  assertEqual(dialogs.openCalls.length, 1, "open dialog called once");
  const options = dialogs.openCalls[0] as {
    multiple?: boolean;
    filters?: Array<{ name: string; extensions: string[] }>;
  };
  assertEqual(options.multiple, false, "single file selection");
  const filters = options.filters ?? [];
  assertEqual(filters[0]?.extensions.join(","), "cadbk", "primary package filter");
  assertEqual(
    filters[1]?.extensions.join(","),
    "db,sqlite,sqlite3",
    "legacy SQLite extensions preserved",
  );
  assertEqual(
    BACKUP_RESTORE_FILTERS.map((filter) => filter.extensions.join(",")).join("|"),
    "cadbk|db,sqlite,sqlite3",
    "restore filter constant",
  );
  assertEqual(calls.length, 1, "one validation call");
  assertEqual(calls[0].command, "validate_backup", "validate command name");
  assertEqual(calls[0].args?.backupPath, "/tmp/drive/older-backup.db", "selected path forwarded");
  assertEqual(result?.path, "/tmp/drive/older-backup.db", "selection path returned");
  assertEqual(result?.validation.canRestore, true, "validation result returned");
});

test("cancelled restore picker performs no validation", async () => {
  const dialogs = new FakeDialogs();
  dialogs.openResult = null;
  const { bridge, calls } = makeBridge();
  const adapter = createBackupRestoreAdapter(bridge, dialogs);

  const result = await adapter.validateWithDialog();

  assertEqual(result, null, "cancel returns null");
  assertEqual(calls.length, 0, "cancel must not invoke validate_backup");
});

// ─── Confirmation and restore seam behavior ──────────────────────────────────

test("preview does not restore and confirmation remains explicit in restore input", async () => {
  const dialogs = new FakeDialogs();
  const { bridge, calls } = makeBridge();
  const adapter = createBackupRestoreAdapter(bridge, dialogs);

  await adapter.validateWithDialog();
  assertEqual(
    calls.some((call) => call.command === "restore_backup"),
    false,
    "preview must not invoke restore",
  );

  const unconfirmed: RestoreInput = {
    backupPath: "/tmp/manual-export.cadbk",
    confirmed: false,
  };
  await adapter.restore(unconfirmed);
  assertEqual(calls[1].command, "restore_backup", "restore command name");
  assertEqual(
    (calls[1].args?.input as RestoreInput).confirmed,
    false,
    "adapter forwards confirmed=false rather than self-confirming",
  );

  const confirmed: RestoreInput = {
    backupPath: "/tmp/manual-export.cadbk",
    confirmed: true,
  };
  const result = await adapter.restore(confirmed);
  assertEqual(calls[2].command, "restore_backup", "confirmed restore command");
  assertEqual(
    (calls[2].args?.input as RestoreInput).confirmed,
    true,
    "explicit confirmation forwarded",
  );
  assertEqual(
    (calls[2].args?.input as RestoreInput).backupPath,
    "/tmp/manual-export.cadbk",
    "selected package path forwarded",
  );
  assertEqual(result.schemaVersion, 20, "restore result returned");
});

// ─── Bilingual copy and component wiring ─────────────────────────────────────

test("English and Spanish backup copy describes .cadbk packages and legacy .db compatibility", () => {
  const enBackup = (en as unknown as {
    backupRestore: Record<string, unknown> & { checks: Record<string, unknown> };
  }).backupRestore;
  const esBackup = (es as unknown as {
    backupRestore: Record<string, unknown> & { checks: Record<string, unknown> };
  }).backupRestore;

  for (const [locale, copy] of [
    ["en", enBackup],
    ["es", esBackup],
  ] as const) {
    const combined = JSON.stringify(copy);
    assertIncludes(combined, ".cadbk", `${locale} copy mentions .cadbk`);
    assertIncludes(combined, ".db", `${locale} copy mentions legacy .db`);
    for (const key of [
      "packageValid",
      "packageHeaderInvalid",
      "packageVersionUnsupported",
      "packageLengthMismatch",
      "packageChecksumMismatch",
      "formatsQ",
      "formatsA",
    ]) {
      assertTrue(
        typeof copy.checks[key] === "string" || typeof copy[key] === "string",
        `${locale} backup copy includes ${key}`,
      );
    }
  }
  assertTrue(
    (enBackup.exportDesc as string) !== (esBackup.exportDesc as string),
    "bilingual export copy is distinct",
  );
});

test("BackupRestorePage wires package checks, format copy, and explicit confirm before restore", () => {
  const component = readFileSync(
    new URL("../components/BackupRestorePage.svelte", import.meta.url),
    "utf8",
  );
  for (const token of [
    "package_valid",
    "package_header_invalid",
    "package_version_unsupported",
    "package_length_mismatch",
    "package_checksum_mismatch",
    "formatsQ",
    "formatsA",
    "openRestoreConfirm",
    "confirmed: true",
  ]) {
    assertIncludes(component, token, `component should wire ${token}`);
  }
});

// ─── Tiny in-file runner (no JS test dependency added) ───────────────────────

let failures = 0;
for (const { name, run } of tests) {
  try {
    await run();
    console.log(`ok - ${name}`);
  } catch (error) {
    failures += 1;
    console.error(`not ok - ${name}`);
    console.error(error);
  }
}

console.log(`\n${tests.length - failures}/${tests.length} passed`);
if (failures > 0) {
  throw new Error(`${failures} backup_restore test(s) failed`);
}
