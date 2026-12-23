/**
 * Focused behavioural checks for the optional operating-system login startup
 * setting (Windows and Linux user sessions).
 *
 * Run with the Node runtime bundled in the development environment:
 *   node src/lib/autostart.test.ts
 *
 * No JavaScript test runner dependency is added to the project; this file uses
 * a tiny in-file harness backed by real controller/adapter implementations and
 * a fake OS adapter. It never touches the host operating system's autostart
 * registration.
 */

import {
    WindowsStartupController,
    createWindowsStartupAdapter,
    type WindowsStartupAdapter,
    type WindowsStartupSnapshot,
    type WindowsStartupStatus,
} from "./autostart.ts";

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

class FakeStartupAdapter implements WindowsStartupAdapter {
    status: WindowsStartupStatus;
    getCalls = 0;
    setCalls: boolean[] = [];
    nextGet: (() => Promise<WindowsStartupStatus>) | null = null;
    nextSet: ((enabled: boolean) => Promise<WindowsStartupStatus>) | null = null;

    constructor(status: WindowsStartupStatus) {
        this.status = status;
    }

    async getStatus(): Promise<WindowsStartupStatus> {
        this.getCalls += 1;
        if (this.nextGet) {
            const handler = this.nextGet;
            this.nextGet = null;
            return handler();
        }
        return { ...this.status };
    }

    async setEnabled(enabled: boolean): Promise<WindowsStartupStatus> {
        this.setCalls.push(enabled);
        if (this.nextSet) {
            const handler = this.nextSet;
            this.nextSet = null;
            return handler(enabled);
        }
        this.status = { supported: true, enabled };
        return { ...this.status };
    }
}

const formatError = {
    load: (error: unknown) => `load: ${String(error)}`,
    save: (error: unknown) => `save: ${String(error)}`,
};

function controllerWith(
    adapter: WindowsStartupAdapter,
): {
    controller: WindowsStartupController;
    snapshots: WindowsStartupSnapshot[];
} {
    const snapshots: WindowsStartupSnapshot[] = [];
    const controller = new WindowsStartupController(adapter, formatError, (snapshot) => {
        snapshots.push(snapshot);
    });
    return { controller, snapshots };
}

// ─── Explicit bridge behaviour ───────────────────────────────────────────────

test("web adapter reports unsupported without invoking native commands", async () => {
    const calls: Array<{ command: string; args: unknown }> = [];
    const adapter = createWindowsStartupAdapter(
        {
            isTauri: () => false,
            invoke: async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
                calls.push({ command, args });
                return { supported: true, enabled: true } as T;
            },
        },
        () => "es",
    );

    const status = await adapter.getStatus();
    assertEqual(status.supported, false, "web status must be unsupported");
    assertEqual(status.enabled, false, "web status must be off");
    const afterSet = await adapter.setEnabled(true);
    assertEqual(afterSet.supported, false, "web set must stay unsupported");
    assertEqual(calls.length, 0, "web adapter must never invoke a native command");
});

test("tauri adapter invokes the narrowly typed startup commands with locale", async () => {
    const calls: Array<{ command: string; args: Record<string, unknown> | undefined }> = [];
    const adapter = createWindowsStartupAdapter(
        {
            isTauri: () => true,
            invoke: async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
                calls.push({ command, args });
                return (command === "get_windows_startup_status"
                    ? { supported: true, enabled: false }
                    : { supported: true, enabled: true }) as T;
            },
        },
        () => "es",
    );

    const status = await adapter.getStatus();
    assertEqual(status.supported, true, "native status must be supported");
    assertEqual(status.enabled, false, "native initial status must be off");
    const updated = await adapter.setEnabled(true);
    assertEqual(updated.enabled, true, "native set result must report actual state");
    assertEqual(calls.length, 2, "adapter must invoke exactly two commands");
    assertEqual(calls[0].command, "get_windows_startup_status", "status command name");
    assertEqual(calls[1].command, "set_windows_startup_enabled", "set command name");
    assertEqual(calls[0].args?.locale, "es", "status locale forwarded");
    assertEqual(calls[1].args?.locale, "es", "set locale forwarded");
    assertEqual(calls[1].args?.enabled, true, "desired value forwarded");
});

// ─── Controller / visible state behaviour ────────────────────────────────────

test("unsupported platform hides the toggle and never updates the OS", async () => {
    const adapter = new FakeStartupAdapter({ supported: false, enabled: false });
    const { controller } = controllerWith(adapter);

    await controller.load();
    assertEqual(controller.snapshot.visible, false, "unsupported toggle must be hidden");
    assertEqual(controller.snapshot.checked, false, "unsupported toggle must be off");
    assertEqual(controller.snapshot.disabled, true, "unsupported toggle must be unavailable");
    assertEqual(controller.snapshot.error, null, "unsupported platform must not show an error");

    await controller.setEnabled(true);
    assertEqual(adapter.setCalls.length, 0, "unsupported platform must never update registration");
});

test("supported platform status off by default renders a visible unchecked toggle", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const { controller } = controllerWith(adapter);

    await controller.load();
    assertEqual(controller.snapshot.visible, true, "startup toggle must be visible");
    assertEqual(controller.snapshot.checked, false, "unregistered OS state must be off");
    assertEqual(controller.snapshot.disabled, false, "resolved toggle must be available");
    assertEqual(controller.snapshot.error, null, "successful load has no error");
});

test("supported platform status already registered renders checked from OS state", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: true });
    const { controller } = controllerWith(adapter);

    await controller.load();
    assertEqual(controller.snapshot.visible, true, "startup toggle must be visible");
    assertEqual(controller.snapshot.checked, true, "registered OS state must be on");
    assertEqual(controller.snapshot.disabled, false, "resolved toggle must be available");
});

test("toggle stays unavailable while initial OS status is unresolved", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const pending = deferred<WindowsStartupStatus>();
    adapter.nextGet = () => pending.promise;
    const { controller } = controllerWith(adapter);

    const loading = controller.load();
    assertEqual(controller.snapshot.disabled, true, "pending status must keep toggle unavailable");
    assertEqual(controller.snapshot.visible, false, "unresolved platform must not expose toggle");

    pending.resolve({ supported: true, enabled: false });
    await loading;
    assertEqual(controller.snapshot.visible, true, "resolved startup toggle becomes visible");
    assertEqual(controller.snapshot.disabled, false, "resolved toggle becomes available");
});

test("load failure shows localized error and keeps toggle unavailable", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    adapter.nextGet = async () => {
        throw new Error("registry unreadable");
    };
    const { controller } = controllerWith(adapter);

    await controller.load();
    assertEqual(controller.snapshot.visible, true, "error path remains visible");
    assertEqual(controller.snapshot.checked, false, "unknown value must not be claimed on");
    assertEqual(controller.snapshot.disabled, true, "unresolved toggle must stay unavailable");
    assertEqual(
        controller.snapshot.error,
        "load: Error: registry unreadable",
        "load failure must use localized error path formatter",
    );

    await controller.setEnabled(true);
    assertEqual(adapter.setCalls.length, 0, "unresolved status must block updates");
});

test("explicit enable registers and uses the OS read-back value", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const { controller } = controllerWith(adapter);

    await controller.load();
    await controller.setEnabled(true);
    assertEqual(adapter.setCalls.length, 1, "enable must issue one update");
    assertEqual(adapter.setCalls[0], true, "enable must request true");
    assertEqual(controller.snapshot.checked, true, "toggle reflects actual enabled state");
    assertEqual(controller.snapshot.disabled, false, "toggle available after success");
    assertEqual(controller.snapshot.saving, false, "saving clears after success");
    assertEqual(controller.snapshot.error, null, "success clears error");
});

test("explicit disable unregisters and reflects actual off state", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: true });
    const { controller } = controllerWith(adapter);

    await controller.load();
    await controller.setEnabled(false);
    assertEqual(adapter.setCalls.length, 1, "disable must issue one update");
    assertEqual(adapter.setCalls[0], false, "disable must request false");
    assertEqual(controller.snapshot.checked, false, "toggle reflects actual disabled state");
    assertEqual(controller.snapshot.error, null, "success clears error");
});

test("toggle is disabled while an update is in flight", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const { controller } = controllerWith(adapter);
    await controller.load();

    const pending = deferred<WindowsStartupStatus>();
    adapter.nextSet = () => pending.promise;
    const saving = controller.setEnabled(true);
    assertEqual(controller.snapshot.disabled, true, "in-flight update keeps toggle unavailable");
    assertEqual(controller.snapshot.saving, true, "in-flight update shows saving");

    pending.resolve({ supported: true, enabled: true });
    await saving;
    assertEqual(controller.snapshot.disabled, false, "toggle available after update resolves");
});

test("enable failure does not claim change and reconciles with actual OS status", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const { controller } = controllerWith(adapter);
    await controller.load();

    adapter.nextSet = async () => {
        throw new Error("registry write denied");
    };
    await controller.setEnabled(true);
    assertEqual(adapter.setCalls.length, 1, "enable attempted once");
    assertEqual(adapter.getCalls, 2, "failure re-reads OS status");
    assertEqual(controller.snapshot.checked, false, "failure must not claim toggle changed");
    assertEqual(controller.snapshot.disabled, false, "resolved OS status makes toggle available");
    assertEqual(
        controller.snapshot.error,
        "save: Error: registry write denied",
        "save failure must use localized error formatter",
    );
});

test("update failure with unresolved OS status keeps toggle unavailable", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const { controller } = controllerWith(adapter);
    await controller.load();

    adapter.nextSet = async () => {
        throw new Error("registry write denied");
    };
    adapter.nextGet = async () => {
        throw new Error("registry read failed");
    };
    await controller.setEnabled(true);
    assertEqual(controller.snapshot.checked, false, "unresolved failure must not claim changed");
    assertEqual(controller.snapshot.disabled, true, "unresolved failure keeps toggle unavailable");
    assertEqual(controller.snapshot.visible, true, "unresolved failure stays visible");
    assertEqual(controller.snapshot.saving, false, "saving clears after failure");
    assertIncludes(controller.snapshot.error ?? "", "save:", "failure error remains visible");
});

test("same-value update is a no-op", async () => {
    const adapter = new FakeStartupAdapter({ supported: true, enabled: false });
    const { controller } = controllerWith(adapter);
    await controller.load();

    await controller.setEnabled(false);
    assertEqual(adapter.setCalls.length, 0, "same value must not rewrite OS registration");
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
    throw new Error(`${failures} autostart test(s) failed`);
}
