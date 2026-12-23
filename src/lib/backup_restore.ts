/**
 * TypeScript API wrapper for backup and restore commands (Slice 12).
 *
 * Manual interactive export writes the final `.cadbk` package format (format
 * v1). Restore accepts `.cadbk` packages by backend magic detection and keeps
 * legacy raw SQLite backups (`.db` / `.sqlite` / `.sqlite3`) selectable.
 */

import { invoke } from "@tauri-apps/api/core";
import {
  save,
  open,
  type DialogFilter,
  type OpenDialogOptions,
  type SaveDialogOptions,
} from "@tauri-apps/plugin-dialog";

// ─── DTOs (mirror Rust DTOs in src-tauri/src/dto/backup_restore.rs) ────────────

/** Result of a successful backup export. */
export interface BackupResult {
  path: string;
  bytes: number;
  schemaVersion: number;
}

/** Input for the restore command. */
export interface RestoreInput {
  backupPath: string;
  confirmed: boolean;
}

/** Validation result for a backup file before restoring. */
export interface RestoreValidation {
  isValidSqlite: boolean;
  hasExpectedSchema: boolean;
  isVersionCompatible: boolean;
  /** Human-readable English fallback text for each check. */
  checks: string[];
  /**
   * Stable check codes aligned by index with `checks`. Each entry is `Some`
   * (a string) when the service emits a typed code for that check, or `null`
   * when the row has no localized counterpart. The frontend dispatches by
   * code and falls back to the matching `checks[i]` string when the code is
   * `null` / `undefined` or unrecognized.
   */
  checkCodes: (string | null)[];
  detectedSchemaVersion: number | null;
  canRestore: boolean;
  /** Whether the backup uses an older supported schema that will be upgraded on restore. */
  requiresUpgrade: boolean;
  /** Latest schema version supported by the current build (restore target). */
  latestSchemaVersion: number;
}

/** Result of a successful restore operation. */
export interface RestoreResult {
  databasePath: string;
  schemaVersion: number;
}

// ─── Dialog filters and injectable adapter seam ───────────────────────────────

/** Final extension for Caduxo manual backups (`.caduxo-backup` was never shipped). */
export const CADBK_EXTENSION = "cadbk";
/** Legacy raw SQLite backup extensions that remain restorable. */
export const LEGACY_SQLITE_EXTENSIONS = ["db", "sqlite", "sqlite3"] as const;

export const BACKUP_EXPORT_FILTERS: DialogFilter[] = [
  { name: "Caduxo Backup", extensions: [CADBK_EXTENSION] },
];

export const BACKUP_RESTORE_FILTERS: DialogFilter[] = [
  { name: "Caduxo Backup", extensions: [CADBK_EXTENSION] },
  {
    name: "SQLite Database (legacy)",
    extensions: [...LEGACY_SQLITE_EXTENSIONS],
  },
];

/** Default interactive export filename: `caduxo-backup-YYYY-MM-DD.cadbk`. */
export function backupDefaultFilename(now: Date = new Date()): string {
  return `caduxo-backup-${now.toISOString().slice(0, 10)}.${CADBK_EXTENSION}`;
}

/** Injectable native boundary so tests observe the exact dialog/IPC contract. */
export interface BackupRestoreBridge {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
}

export interface BackupRestoreDialogs {
  save(options?: SaveDialogOptions): Promise<string | null>;
  open(options?: OpenDialogOptions): Promise<string | string[] | null>;
}

export interface BackupRestoreAdapter {
  exportWithDialog(): Promise<BackupResult | null>;
  validateWithDialog(): Promise<{
    path: string;
    validation: RestoreValidation;
  } | null>;
  restore(input: RestoreInput): Promise<RestoreResult>;
}

export function createBackupRestoreAdapter(
  bridge: BackupRestoreBridge,
  dialogs: BackupRestoreDialogs,
  now: () => Date = () => new Date(),
): BackupRestoreAdapter {
  return {
    async exportWithDialog(): Promise<BackupResult | null> {
      const path = await dialogs.save({
        defaultPath: backupDefaultFilename(now()),
        filters: BACKUP_EXPORT_FILTERS,
        title: "Export database backup",
      });

      if (!path) {
        return null; // User cancelled
      }

      return bridge.invoke<BackupResult>("export_backup", {
        destination: path,
      });
    },

    async validateWithDialog(): Promise<{
      path: string;
      validation: RestoreValidation;
    } | null> {
      const path = await dialogs.open({
        multiple: false,
        filters: BACKUP_RESTORE_FILTERS,
        title: "Select backup file to validate",
      });

      if (!path || typeof path !== "string") {
        return null; // User cancelled or multiple files returned
      }

      const validation = await bridge.invoke<RestoreValidation>(
        "validate_backup",
        {
          backupPath: path,
        },
      );

      return { path, validation };
    },

    async restore(input: RestoreInput): Promise<RestoreResult> {
      return bridge.invoke<RestoreResult>("restore_backup", { input });
    },
  };
}

let defaultAdapter: BackupRestoreAdapter | undefined;

function getDefaultAdapter(): BackupRestoreAdapter {
  if (!defaultAdapter) {
    defaultAdapter = createBackupRestoreAdapter(
      {
        invoke: <T>(command: string, args?: Record<string, unknown>) =>
          invoke<T>(command, args),
      },
      { save, open },
    );
  }
  return defaultAdapter;
}

// ─── Command wrappers ─────────────────────────────────────────────────────────

/**
 * Exports a complete `.cadbk` package to a user-chosen destination.
 * Uses a native save dialog defaulting to `caduxo-backup-YYYY-MM-DD.cadbk`.
 */
export async function exportBackupWithDialog(): Promise<BackupResult | null> {
  return getDefaultAdapter().exportWithDialog();
}

/**
 * Validates a backup file before restoring.
 * Opens a native file picker accepting `.cadbk` and legacy SQLite files.
 */
export async function validateBackupWithDialog(): Promise<{
  path: string;
  validation: RestoreValidation;
} | null> {
  return getDefaultAdapter().validateWithDialog();
}

/**
 * Restores the database from a validated backup file.
 * Requires explicit user confirmation (the frontend is responsible for
 * displaying a confirmation dialog).
 */
export async function restoreBackup(
  input: RestoreInput,
): Promise<RestoreResult> {
  return getDefaultAdapter().restore(input);
}
