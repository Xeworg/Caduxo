# Backups and Recovery

Caduxo manual exports use the `.cadbk` package format (format version 1). A `.cadbk` file contains one complete, standalone SQLite snapshot, so committed data that was still in SQLite's write-ahead log is included without bundling a raw `-wal` file. Restoration still accepts older plain SQLite `.db`, `.sqlite`, and `.sqlite3` backups. Automatic pre-update recovery snapshots remain raw `.db` files.

## Quick path

1. Open **Backup & Restore** and choose **Export .cadbk backup**. The save dialog defaults to `caduxo-backup-YYYY-MM-DD.cadbk`.
2. Keep the exported file somewhere safe (external drive, cloud folder, or local directory).
3. To restore, choose **Select backup file to restore**, pick a `.cadbk` package or an older `.db` / `.sqlite` / `.sqlite3` file, review validation, and confirm the destructive replacement explicitly.
4. After a successful restore, the previous active database is retained as `caduxo.db.bak.old` next to the active database.

## Backup formats

| File | Created by | How restore treats it |
|------|------------|-----------------------|
| `*.cadbk` | Manual **Export .cadbk backup** | Recognized by package magic (not filename). Frame bounds, format version, exact payload length, and SHA-256 corruption digest are verified; the verified SQLite payload is materialized in private backend scratch and validated before confirmation/restore. |
| `*.db`, `*.sqlite`, `*.sqlite3` | Older Caduxo exports or raw SQLite copies | Accepted through the existing raw SQLite validation path, including supported older schema lineages that upgrade on confirmed restore. Nonempty `-wal`, `-shm`, or `-journal` sidecars next to the file are rejected without mutation. |
| `pre-update-backups/pre-update-*.db` | Automatic pre-update safety snapshot | Remains a raw SQLite `.db` file. To recover, select it in **Backup & Restore** like any other backup. |
| `caduxo-backup-YYYY-MM-DD.db` | Older manual export | Still restorable as an older plain SQLite `.db` backup. |

The superseded `.caduxo-backup` suffix was never shipped and is not an alias requirement. The final manual extension is `.cadbk`.

## `.cadbk` format version 1

A package is one bounded frame with one SQLite payload, not an archive:

| Offset | Size | Field |
|--------|------|-------|
| 0 | 16 | Fixed magic `CADUXO-CADBK\r\n\x1a\x00` |
| 16 | 4 | Big-endian format version; exactly `1` is supported |
| 20 | 4 | Big-endian metadata length; bounded to 4096 bytes |
| 24 | 8 | Big-endian SQLite payload length |
| 32 | 32 | SHA-256 digest over the 32-byte prefix, metadata, and payload |
| 64 | N | UTF-8 JSON metadata (`formatVersion`, `appVersion`, `sqliteSchemaVersion`, `createdAt`) |
| 64 + N | M | Standalone SQLite database payload |

There are no member names, compression, extra payloads, raw WAL frames, or new cryptography. The SHA-256 digest detects accidental corruption, truncation, or trailing bytes; it is corruption detection only, not authentication or a signature. Metadata is informational: actual SQLite tables, migration lineage, schema version, integrity, and foreign keys always come from the payload and cannot be overridden by metadata.

## Export safety

Interactive export uses SQLite `VACUUM INTO` to create one WAL-consistent standalone payload. It stages the payload and package privately in the destination directory using unique names, verifies the complete staged package before publishing, removes its own staging data, and only then replaces the destination. A valid prior destination survives a failed snapshot, wrap, or publish. The active database is only read, and no user database is changed by export.

## Restore safety

- Package content is detected by magic bytes, so a `.cadbk` package with a different filename is still treated as a package, and a raw SQLite file with a `.cadbk` filename is still handled as raw SQLite.
- Malformed, unsupported-version, oversized-metadata, truncated, trailing, or checksum-mismatched packages are rejected without touching the active database, active pool, or recovery file. Preview and confirmed restore clean up backend scratch files on success and failure.
- Confirmed restore still requires explicit confirmation, revalidates the actual source, stages a private copy or verified extracted payload, preserves legacy schema migration and finalization stages, verifies the prepared candidate, and promotes it with recovery-file retention.
- Original backup sources are opened read-only and remain byte-for-byte unchanged; restoring a read-only source keeps the active database owner-private (`0600` on Unix).
- Dry-run/preview validation materializes a package payload only in private backend scratch and cleans it up; it never replaces application data.

## Checklist

- [ ] Manual export produced a `.cadbk` file with the expected date filename.
- [ ] Preview validation shows the package and actual detected schema version.
- [ ] Restore confirmation was explicitly accepted before data replacement.
- [ ] Previous database recovery file exists after a successful restore.
- [ ] Older `.db` backups remain selectable, and `pre-update-backups/` snapshots remain raw `.db` files.

## Limits

- `.cadbk` digest verification does not prove who created a file; treat backups like any other local user file.
- Package exports are written for the current application schema; older raw `.db` backups remain restorable through the legacy upgrade path.
- No release publication, cloud sync, or automatic restore is implied by this update.
