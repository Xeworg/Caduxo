/**
 * Narrow bridge and state controller for the optional operating-system login
 * startup setting (T4 / S1; Windows and Linux user sessions).
 *
 * The native side owns the operating-system registration and reports the
 * actual plugin status. This module never persists a duplicate setting: the
 * controller treats every read/write response as the single source of truth.
 */

import { invoke, isTauri } from "@tauri-apps/api/core";

/** Wire shape returned by `get_windows_startup_status` /
 *  `set_windows_startup_enabled`. Mirrors `WindowsStartupStatus` in
 *  `src-tauri/src/commands/autostart.rs`. */
export interface WindowsStartupStatus {
  supported: boolean;
  enabled: boolean;
}

export interface WindowsStartupAdapter {
  getStatus(): Promise<WindowsStartupStatus>;
  setEnabled(enabled: boolean): Promise<WindowsStartupStatus>;
}

/** Injectable native boundary so the web build can fail closed without a
 *  Tauri runtime and tests can observe the exact IPC contract. */
export interface WindowsStartupBridge {
  isTauri(): boolean;
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
}

export interface WindowsStartupErrorFormat {
  load: (error: unknown) => string;
  save: (error: unknown) => string;
}

export interface WindowsStartupSnapshot {
  /** OS login startup card visibility. Hidden for web/unsupported platforms. */
  visible: boolean;
  /** Actual OS plugin status, never an optimistic requested value. */
  checked: boolean;
  /** Unavailable while status is unresolved, saving, or in an error state. */
  disabled: boolean;
  saving: boolean;
  error: string | null;
}

export function initialWindowsStartupSnapshot(): WindowsStartupSnapshot {
  return {
    visible: false,
    checked: false,
    disabled: true,
    saving: false,
    error: null,
  };
}

const UNSUPPORTED_STATUS: WindowsStartupStatus = {
  supported: false,
  enabled: false,
};

export function createWindowsStartupAdapter(
  bridge: WindowsStartupBridge,
  getLocale?: () => string,
): WindowsStartupAdapter {
  return {
    async getStatus(): Promise<WindowsStartupStatus> {
      if (!bridge.isTauri()) return { ...UNSUPPORTED_STATUS };
      return bridge.invoke<WindowsStartupStatus>("get_windows_startup_status", {
        locale: getLocale?.(),
      });
    },
    async setEnabled(enabled: boolean): Promise<WindowsStartupStatus> {
      if (!bridge.isTauri()) return { ...UNSUPPORTED_STATUS };
      return bridge.invoke<WindowsStartupStatus>("set_windows_startup_enabled", {
        enabled,
        locale: getLocale?.(),
      });
    },
  };
}

export function createTauriWindowsStartupAdapter(
  getLocale?: () => string,
): WindowsStartupAdapter {
  return createWindowsStartupAdapter(
    {
      isTauri,
      invoke: <T>(command: string, args?: Record<string, unknown>) =>
        invoke<T>(command, args),
    },
    getLocale,
  );
}

type Phase = "loading" | "unsupported" | "ready" | "error";

export class WindowsStartupController {
  private readonly adapter: WindowsStartupAdapter;
  private readonly formatError: WindowsStartupErrorFormat;
  private readonly listener: (snapshot: WindowsStartupSnapshot) => void;
  private phase: Phase = "loading";
  private enabled = false;
  private saving = false;
  private error: string | null = null;

  constructor(
    adapter: WindowsStartupAdapter,
    formatError: WindowsStartupErrorFormat,
    listener: (snapshot: WindowsStartupSnapshot) => void = () => {},
  ) {
    this.adapter = adapter;
    this.formatError = formatError;
    this.listener = listener;
  }

  get snapshot(): WindowsStartupSnapshot {
    const visible = this.phase === "ready" || this.phase === "error";
    const ready = this.phase === "ready";
    return {
      visible,
      checked: ready ? this.enabled : false,
      disabled: !ready || this.saving,
      saving: this.saving,
      error: this.error,
    };
  }

  async load(): Promise<void> {
    this.phase = "loading";
    this.enabled = false;
    this.error = null;
    this.emit();

    try {
      const status = await this.adapter.getStatus();
      this.applyStatus(status);
    } catch (error) {
      this.phase = "error";
      this.enabled = false;
      this.error = this.formatError.load(error);
    }
    this.emit();
  }

  async setEnabled(next: boolean): Promise<void> {
    if (this.phase !== "ready" || this.saving || next === this.enabled) return;

    this.saving = true;
    this.error = null;
    this.emit();

    try {
      const status = await this.adapter.setEnabled(next);
      this.applyStatus(status);
    } catch (error) {
      this.error = this.formatError.save(error);
      // Never claim the requested value after a failure. Re-read the OS
      // status so the toggle either reflects confirmed reality or stays
      // unavailable if that status cannot be resolved.
      try {
        const status = await this.adapter.getStatus();
        this.applyStatus(status);
      } catch {
        this.phase = "error";
        this.enabled = false;
      }
    } finally {
      this.saving = false;
      this.emit();
    }
  }

  private applyStatus(status: WindowsStartupStatus): void {
    if (status.supported) {
      this.phase = "ready";
      this.enabled = status.enabled;
      return;
    }
    this.phase = "unsupported";
    this.enabled = false;
  }

  private emit(): void {
    this.listener(this.snapshot);
  }
}
