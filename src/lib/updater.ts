/**
 * Frontend transport and state controller for the in-app updater (T7 / S6 + S7).
 *
 * The webview never receives or supplies URLs, endpoints, signatures, paths,
 * or downloaded bytes. It only asks the backend to check the pinned GitHub
 * feed once at startup and, after explicit user consent, asks it to install
 * the backend-held opaque offer id. All Rust-side validation, download
 * signature verification, backup, and install orchestration stay behind the
 * typed commands.
 */

import { invoke, isTauri } from "@tauri-apps/api/core";

/** Offer metadata returned by `check_for_update`; mirrors `UpdateOffer` in
 * `src-tauri/src/dto/updater.rs`. */
export interface UpdateOffer {
  offerId: string;
  version: string;
  notes: string | null;
}

/** Result returned by `install_update`; mirrors `UpdateInstallResult`. */
export interface UpdateInstallResult {
  backupPath: string;
}

export interface UpdaterAdapter {
  check(): Promise<UpdateOffer | null>;
  install(offerId: string): Promise<UpdateInstallResult>;
}

/** Injectable native boundary so web builds fail closed and tests can observe
 * the exact IPC contract without a Tauri runtime. */
export interface UpdaterBridge {
  isTauri(): boolean;
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
}

export interface UpdateErrorView {
  message: string;
  backupPath: string | null;
}

export type UpdaterErrorFormatter = (error: unknown) => UpdateErrorView;

export type UpdatePhase = "idle" | "offered" | "busy" | "error";

export interface UpdateSnapshot {
  phase: UpdatePhase;
  offer: UpdateOffer | null;
  busy: boolean;
  error: UpdateErrorView | null;
}

export function initialUpdateSnapshot(): UpdateSnapshot {
  return {
    phase: "idle",
    offer: null,
    busy: false,
    error: null,
  };
}

export function createUpdaterAdapter(
  bridge: UpdaterBridge,
  getLocale?: () => string,
): UpdaterAdapter {
  return {
    async check(): Promise<UpdateOffer | null> {
      if (!bridge.isTauri()) return null;
      return bridge.invoke<UpdateOffer | null>("check_for_update", {
        locale: getLocale?.(),
      });
    },
    async install(offerId: string): Promise<UpdateInstallResult> {
      if (!bridge.isTauri()) {
        throw new Error("");
      }
      return bridge.invoke<UpdateInstallResult>("install_update", {
        input: { offerId },
        locale: getLocale?.(),
      });
    },
  };
}

export function createTauriUpdaterAdapter(
  getLocale?: () => string,
): UpdaterAdapter {
  return createUpdaterAdapter(
    {
      isTauri,
      invoke: <T>(command: string, args?: Record<string, unknown>) =>
        invoke<T>(command, args),
    },
    getLocale,
  );
}

export class UpdateController {
  private readonly adapter: UpdaterAdapter;
  private readonly formatError: UpdaterErrorFormatter;
  private readonly listener: (snapshot: UpdateSnapshot) => void;
  private readonly logError: (error: unknown) => void;
  private phase: UpdatePhase = "idle";
  private offer: UpdateOffer | null = null;
  private error: UpdateErrorView | null = null;
  private installing = false;
  private startupChecked = false;

  constructor(
    adapter: UpdaterAdapter,
    formatError: UpdaterErrorFormatter,
    listener: (snapshot: UpdateSnapshot) => void = () => {},
    logError: (error: unknown) => void = () => {},
  ) {
    this.adapter = adapter;
    this.formatError = formatError;
    this.listener = listener;
    this.logError = logError;
  }

  get snapshot(): UpdateSnapshot {
    return {
      phase: this.phase,
      offer: this.offer ? { ...this.offer } : null,
      busy: this.phase === "busy" || this.installing,
      error: this.error ? { ...this.error } : null,
    };
  }

  /**
   * One-shot startup check. Never polls, never downloads, never throws:
   * network/feed failures are logged and leave the prompt hidden so startup is
   * never blocked by update availability.
   */
  async checkOnStartup(): Promise<void> {
    if (this.startupChecked) return;
    this.startupChecked = true;

    try {
      const offer = await this.adapter.check();
      if (offer) {
        this.offer = { ...offer };
        this.phase = "offered";
      } else {
        this.offer = null;
        this.phase = "idle";
      }
      this.error = null;
    } catch (error) {
      this.logError(error);
      this.offer = null;
      this.error = null;
      this.phase = "idle";
    }
    this.emit();
  }

  /**
   * Explicit user consent. Only the backend-held matching offer id is sent;
   * duplicate clicks and dismissal are ignored while the install is in flight.
   */
  async installNow(): Promise<void> {
    if (this.phase !== "offered" || !this.offer || this.installing) return;
    const offerId = this.offer.offerId;
    this.installing = true;
    this.phase = "busy";
    this.error = null;
    this.emit();

    try {
      await this.adapter.install(offerId);
      this.phase = "idle";
      this.offer = null;
      this.error = null;
    } catch (error) {
      let formatted: UpdateErrorView;
      try {
        formatted = this.formatError(error);
      } catch {
        formatted = { message: "", backupPath: null };
      }
      this.error = formatted;
      this.offer = null;
      this.phase = "error";
    } finally {
      this.installing = false;
      this.emit();
    }
  }

  /** User declines the offer. Performs no download, backup, or install. */
  decline(): void {
    if (this.phase !== "offered" || this.installing) return;
    this.offer = null;
    this.error = null;
    this.phase = "idle";
    this.emit();
  }

  /** Dismiss a surfaced error so the app remains usable. */
  dismissError(): void {
    if (this.phase !== "error" || this.installing) return;
    this.offer = null;
    this.error = null;
    this.phase = "idle";
    this.emit();
  }

  private emit(): void {
    this.listener(this.snapshot);
  }
}
