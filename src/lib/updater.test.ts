/**
 * Focused behavioural checks for the in-app update controller and transport
 * (T7 / S6 + S7).
 *
 * Run with Node:
 *   node src/lib/updater.test.ts
 *
 * Pure controller + fake adapter tests; no Tauri runtime, network, database,
 * installer, or real signing material is touched.
 */

// @ts-ignore -- Node builtin is available in the test runner; the repo does not ship @types/node.
import { readFileSync } from "node:fs";
import en from "../i18n/en/index.ts";
import es from "../i18n/es/index.ts";
import { extractUpdateError } from "./errors.ts";
import {
  UpdateController,
  createUpdaterAdapter,
  initialUpdateSnapshot,
  type UpdateInstallResult,
  type UpdateOffer,
  type UpdateSnapshot,
  type UpdaterAdapter,
} from "./updater.ts";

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

function makeOffer(overrides: Partial<UpdateOffer> = {}): UpdateOffer {
  return {
    offerId: "offer-1",
    version: "0.3.0",
    notes: "Release notes",
    ...overrides,
  };
}

class FakeUpdaterAdapter implements UpdaterAdapter {
  checkResult: UpdateOffer | null = null;
  checkError: unknown = null;
  installResult: UpdateInstallResult = { backupPath: "/tmp/pre-update-snapshot.db" };
  installError: unknown = null;
  checkCalls = 0;
  installCalls: string[] = [];
  nextCheck: (() => Promise<UpdateOffer | null>) | null = null;
  nextInstall: ((offerId: string) => Promise<UpdateInstallResult>) | null = null;

  async check(): Promise<UpdateOffer | null> {
    this.checkCalls += 1;
    if (this.nextCheck) {
      const handler = this.nextCheck;
      this.nextCheck = null;
      return handler();
    }
    if (this.checkError) throw this.checkError;
    return this.checkResult ? { ...this.checkResult } : null;
  }

  async install(offerId: string): Promise<UpdateInstallResult> {
    this.installCalls.push(offerId);
    if (this.nextInstall) {
      const handler = this.nextInstall;
      this.nextInstall = null;
      return handler(offerId);
    }
    if (this.installError) throw this.installError;
    return { ...this.installResult };
  }
}

function makeHarness(adapter: FakeUpdaterAdapter): {
  controller: UpdateController;
  snapshots: UpdateSnapshot[];
  logs: unknown[];
} {
  const snapshots: UpdateSnapshot[] = [];
  const logs: unknown[] = [];
  const controller = new UpdateController(
    adapter,
    (error) => {
      const spanishFallback = (es as unknown as {
        updater: { errors: { generic: string } };
      }).updater.errors.generic;
      const details = extractUpdateError(error, spanishFallback);
      return { message: details.message, backupPath: details.backupPath };
    },
    (snapshot) => {
      snapshots.push(snapshot);
    },
    (error) => {
      logs.push(error);
    },
  );
  return { controller, snapshots, logs };
}

// ─── Transport / bridge behaviour ────────────────────────────────────────────

test("web transport performs no native check and never installs", async () => {
  const calls: Array<{ command: string; args: unknown }> = [];
  const adapter = createUpdaterAdapter(
    {
      isTauri: () => false,
      invoke: async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
        calls.push({ command, args });
        return null as T;
      },
    },
    () => "es",
  );

  assertEqual(await adapter.check(), null, "web check must report no update");
  let rejected = false;
  try {
    await adapter.install("offer-1");
  } catch {
    rejected = true;
  }
  assertTrue(rejected, "web install must reject unavailable");
  assertEqual(calls.length, 0, "web transport must not invoke native updater commands");
});

test("native transport invokes only typed updater commands without urls, paths, or bytes", async () => {
  const calls: Array<{ command: string; args: Record<string, unknown> | undefined }> = [];
  const adapter = createUpdaterAdapter(
    {
      isTauri: () => true,
      invoke: async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
        calls.push({ command, args });
        if (command === "check_for_update") {
          return makeOffer() as T;
        }
        return { backupPath: "/tmp/backup.db" } as T;
      },
    },
    () => "es",
  );

  const offer = await adapter.check();
  assertEqual(offer?.offerId, "offer-1", "check returns backend offer");
  const result = await adapter.install("offer-1");
  assertEqual(result.backupPath, "/tmp/backup.db", "install returns backend result");

  assertEqual(calls.length, 2, "exactly two native commands");
  assertEqual(calls[0].command, "check_for_update", "check command name");
  assertEqual(calls[0].args?.locale, "es", "check locale forwarded");
  assertEqual(calls[1].command, "install_update", "install command name");
  assertEqual(calls[1].args?.locale, "es", "install locale forwarded");
  const input = calls[1].args?.input as Record<string, unknown>;
  assertEqual(input.offerId, "offer-1", "install forwards only the opaque offer id");
  assertEqual(Object.keys(input).length, 1, "install input carries no extra fields");
  for (const forbidden of ["url", "path", "bytes", "signature", "endpoint", "pubkey"]) {
    assertTrue(!(forbidden in input), `install input must not accept ${forbidden}`);
  }
});

// ─── Startup detection and consent ───────────────────────────────────────────

test("startup offer shows version and plain-text notes without downloading", async () => {
  const adapter = new FakeUpdaterAdapter();
  const hostileNotes = 'Fixes <script>alert(1)</script> & <img src=x onerror="boom()">';
  adapter.checkResult = makeOffer({ notes: hostileNotes });
  const h = makeHarness(adapter);

  await h.controller.checkOnStartup();

  assertEqual(h.controller.snapshot.phase, "offered", "offer is visible");
  assertEqual(h.controller.snapshot.offer?.version, "0.3.0", "offered version");
  assertEqual(h.controller.snapshot.offer?.notes, hostileNotes, "notes stay literal plain text");
  assertEqual(h.controller.snapshot.error, null, "no error while offering");
  assertEqual(adapter.installCalls.length, 0, "startup detection must not download or install");
});

test("repeat startup calls do not poll", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkResult = null;
  const h = makeHarness(adapter);

  await h.controller.checkOnStartup();
  await h.controller.checkOnStartup();

  assertEqual(adapter.checkCalls, 1, "startup check runs once, no periodic polling");
  assertEqual(h.controller.snapshot.phase, "idle", "no update leaves prompt hidden");
});

test("no update keeps prompt hidden without error", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkResult = null;
  const h = makeHarness(adapter);

  await h.controller.checkOnStartup();

  assertEqual(h.controller.snapshot.phase, "idle", "no update stays idle");
  assertEqual(h.controller.snapshot.offer, null, "no offer");
  assertEqual(h.controller.snapshot.error, null, "no error");
  assertEqual(adapter.installCalls.length, 0, "no download");
});

test("startup check failure resolves silently, logs, and does not block", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkError = new Error("network offline");
  const h = makeHarness(adapter);

  let threw = false;
  try {
    await h.controller.checkOnStartup();
  } catch {
    threw = true;
  }

  assertTrue(!threw, "startup check failure must not throw or reject");
  assertEqual(h.controller.snapshot.phase, "idle", "failed startup check shows nothing");
  assertEqual(h.controller.snapshot.offer, null, "no offer after failed check");
  assertEqual(h.controller.snapshot.error, null, "no visible error after startup failure");
  assertEqual(h.logs.length, 1, "startup check failure is logged");
  assertEqual(adapter.installCalls.length, 0, "no download after failed check");
});

test("declining the offer performs no download and no backup", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkResult = makeOffer();
  const h = makeHarness(adapter);

  await h.controller.checkOnStartup();
  h.controller.decline();

  assertEqual(h.controller.snapshot.phase, "idle", "offer closes after decline");
  assertEqual(h.controller.snapshot.offer, null, "offer cleared");
  assertEqual(adapter.installCalls.length, 0, "decline never invokes install");
  assertEqual(h.controller.snapshot.error, null, "decline is not an error");
});

// ─── Install, busy state, and errors ─────────────────────────────────────────

test("accepting installs matching offer, disables double action, and blocks dismissal while busy", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkResult = makeOffer({ offerId: "opaque-offer-7" });
  const h = makeHarness(adapter);
  await h.controller.checkOnStartup();

  const pending = deferred<UpdateInstallResult>();
  adapter.nextInstall = () => pending.promise;

  const first = h.controller.installNow();
  const second = h.controller.installNow();
  h.controller.decline();
  h.controller.dismissError();

  assertEqual(adapter.installCalls.length, 1, "double-click invokes install only once");
  assertEqual(adapter.installCalls[0], "opaque-offer-7", "matching opaque offer id forwarded");
  assertEqual(h.controller.snapshot.phase, "busy", "busy state during download/backup/install");
  assertEqual(h.controller.snapshot.busy, true, "busy flag set");
  assertEqual(h.controller.snapshot.offer?.offerId, "opaque-offer-7", "offer kept during busy");
  assertEqual(h.controller.snapshot.error, null, "no error while busy");

  pending.resolve({ backupPath: "/tmp/snapshot.db" });
  await Promise.all([first, second]);

  assertEqual(h.controller.snapshot.phase, "idle", "successful install clears busy prompt");
  assertEqual(h.controller.snapshot.busy, false, "busy flag cleared after success");
  assertEqual(h.controller.snapshot.error, null, "successful install has no error");
});

test("install failure shows localized readable message and retained backup path", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkResult = makeOffer();
  const h = makeHarness(adapter);
  await h.controller.checkOnStartup();

  const backendError = JSON.stringify({
    kind: "update_failed",
    detail: {
      message: "No se pudo instalar la actualización. Se conservó una copia de seguridad.",
      backup_path: "/home/user/.local/share/com.caduxo.app/pre-update-backups/pre-update-1.db",
    },
  });
  adapter.installError = backendError;

  await h.controller.installNow();

  assertEqual(h.controller.snapshot.phase, "error", "error state shown");
  assertEqual(h.controller.snapshot.busy, false, "busy cleared after failure");
  assertEqual(
    h.controller.snapshot.error?.message,
    "No se pudo instalar la actualización. Se conservó una copia de seguridad.",
    "localized backend message shown",
  );
  assertEqual(
    h.controller.snapshot.error?.backupPath,
    "/home/user/.local/share/com.caduxo.app/pre-update-backups/pre-update-1.db",
    "retained backup path exposed",
  );
  assertEqual(h.controller.snapshot.offer, null, "consumed offer cannot be replayed");

  h.controller.dismissError();
  assertEqual(h.controller.snapshot.phase, "idle", "error can be dismissed to keep app usable");
  assertEqual(h.controller.snapshot.error, null, "error cleared on dismiss");
});

test("install failure without backend message uses localized fallback and no backup path", async () => {
  const adapter = new FakeUpdaterAdapter();
  adapter.checkResult = makeOffer();
  const h = makeHarness(adapter);
  await h.controller.checkOnStartup();
  adapter.installError = new Error("");

  await h.controller.installNow();

  assertEqual(h.controller.snapshot.phase, "error", "error state shown");
  const spanishFallback = (es as unknown as {
    updater: { errors: { generic: string } };
  }).updater.errors.generic;
  assertEqual(h.controller.snapshot.error?.message, spanishFallback, "localized fallback");
  assertEqual(h.controller.snapshot.error?.backupPath, null, "no backup path when none retained");
});

// ─── Error parsing and localization ──────────────────────────────────────────

test("extractUpdateError handles structured JSON strings, objects, and unknown errors", () => {
  const json = extractUpdateError(
    JSON.stringify({
      kind: "update_failed",
      detail: { message: "msg-json", backup_path: "/tmp/from-json.db" },
    }),
    "fallback",
  );
  assertEqual(json.message, "msg-json", "JSON detail message");
  assertEqual(json.backupPath, "/tmp/from-json.db", "JSON backup path");

  const object = extractUpdateError(
    { kind: "update_failed", detail: { message: "msg-obj", backup_path: "/tmp/from-obj.db" } },
    "fallback",
  );
  assertEqual(object.message, "msg-obj", "object detail message");
  assertEqual(object.backupPath, "/tmp/from-obj.db", "object backup path");

  const wrappedError = extractUpdateError(
    new Error(JSON.stringify({ detail: { message: "msg-error", backup_path: "/tmp/err.db" } })),
    "fallback",
  );
  assertEqual(wrappedError.message, "msg-error", "Error-wrapped detail message");
  assertEqual(wrappedError.backupPath, "/tmp/err.db", "Error-wrapped backup path");

  const unknown = extractUpdateError({ nope: true }, "fallback");
  assertEqual(unknown.message, "fallback", "fallback for unknown shape");
  assertEqual(unknown.backupPath, null, "no path for unknown shape");
});

test("English and Spanish updater copy is present and distinct", () => {
  const enCopy = (en as unknown as { updater: Record<string, unknown> }).updater;
  const esCopy = (es as unknown as { updater: Record<string, unknown> }).updater;
  assertTrue(Boolean(enCopy), "English updater dictionary exists");
  assertTrue(Boolean(esCopy), "Spanish updater dictionary exists");
  assertTrue(
    (en as unknown as { updater: { dialogTitle: string } }).updater.dialogTitle !==
      (es as unknown as { updater: { dialogTitle: string } }).updater.dialogTitle,
    "dialog title is localized",
  );
  assertTrue(
    (en as unknown as { updater: { errors: { generic: string } } }).updater.errors.generic !==
      (es as unknown as { updater: { errors: { generic: string } } }).updater.errors.generic,
    "error fallback is localized",
  );
  assertIncludes(
    (en as unknown as { updater: { backupPathLabel: string } }).updater.backupPathLabel,
    "{path}",
    "backup path template includes path placeholder",
  );
});

test("UpdatePrompt renders notes as plain text and mounts localized primitives from App", () => {
  const component = readFileSync(
    new URL("../components/UpdatePrompt.svelte", import.meta.url),
    "utf8",
  );
  assertTrue(!component.includes("{@html"), "release notes must never use {@html}");
  assertIncludes(
    component,
    "{snapshot.offer.notes}",
    "release notes rendered as text interpolation",
  );
  assertIncludes(component, "$LL.updater.", "uses localized updater copy");
  assertIncludes(component, "Modal", "uses shared Modal primitive");
  assertIncludes(component, "LoadingState", "shows non-dismissible busy status");
  assertIncludes(component, "snapshot.busy", "busy state disables dismissal/actions");
  assertIncludes(component, "backupPath", "exposes retained backup path on install failure");

  const app = readFileSync(new URL("../App.svelte", import.meta.url), "utf8");
  assertIncludes(app, "<UpdatePrompt />", "UpdatePrompt is mounted from App.svelte");
});

// ─── Runner ──────────────────────────────────────────────────────────────────

const initial = initialUpdateSnapshot();
assertEqual(initial.phase, "idle", "initial snapshot is idle");
assertEqual(initial.busy, false, "initial snapshot is not busy");
assertEqual(initial.offer, null, "initial snapshot has no offer");
assertEqual(initial.error, null, "initial snapshot has no error");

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
  throw new Error(`${failures} updater test(s) failed`);
}
