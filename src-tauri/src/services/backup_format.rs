//! Bounded version-1 `.cadbk` backup package frame.
//!
//! The package is a single framed SQLite payload, never an archive:
//!
//! | Offset | Size | Field |
//! |--------|------|-------|
//! | 0      | 16   | fixed magic `CADUXO-CADBK\r\n\x1a\x00` |
//! | 16     | 4    | big-endian format version (exactly 1) |
//! | 20     | 4    | big-endian metadata length (bounded) |
//! | 24     | 8    | big-endian SQLite payload length |
//! | 32     | 32   | SHA-256 digest of prefix + metadata + payload |
//! | 64     | N    | UTF-8 JSON metadata |
//! | 64+N   | M    | standalone SQLite database payload |
//!
//! The digest detects accidental corruption and truncation; it is not an
//! authentication mechanism. Package metadata is informational only and never
//! replaces validation of the actual SQLite payload.

use std::fmt;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Fixed unmistakable package magic.
pub(crate) const CADBK_MAGIC: [u8; 16] = *b"CADUXO-CADBK\r\n\x1a\x00";
/// Exact package format version supported by this build.
pub(crate) const CADBK_FORMAT_VERSION: u32 = 1;
/// Maximum bounded metadata JSON length accepted or emitted.
pub(crate) const CADBK_MAX_METADATA_LEN: u32 = 4096;
/// Fixed header size before metadata and payload.
pub(crate) const CADBK_HEADER_LEN: u64 = 64;

const PREFIX_LEN: usize = 32;
const DIGEST_LEN: usize = 32;
const PAYLOAD_CHUNK_LEN: usize = 64 * 1024;

/// Informational package metadata. These values are never trusted to approve a
/// restore; actual SQLite validation reads the materialized payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CadbkMetadata {
    pub(crate) format_version: u32,
    pub(crate) app_version: String,
    pub(crate) sqlite_schema_version: i64,
    pub(crate) created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CadbkHeader {
    pub(crate) format_version: u32,
    pub(crate) metadata_len: u32,
    pub(crate) payload_len: u64,
    pub(crate) digest: [u8; DIGEST_LEN],
}

#[derive(Debug)]
pub(crate) enum CadbkError {
    Io(std::io::Error),
    Header(String),
    UnsupportedVersion(u32),
    LengthMismatch(String),
    ChecksumMismatch,
}

impl From<std::io::Error> for CadbkError {
    fn from(error: std::io::Error) -> Self {
        CadbkError::Io(error)
    }
}

impl fmt::Display for CadbkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CadbkError::Io(error) => write!(formatter, "I/O error: {error}"),
            CadbkError::Header(detail) => write!(formatter, "{detail}"),
            CadbkError::UnsupportedVersion(version) => {
                write!(formatter, "unsupported backup format version {version}")
            }
            CadbkError::LengthMismatch(detail) => write!(formatter, "{detail}"),
            CadbkError::ChecksumMismatch => {
                write!(formatter, "backup package checksum does not match")
            }
        }
    }
}

/// Returns true when the file starts with the fixed `.cadbk` magic. This
/// detects package content by bytes, never by filename extension.
pub(crate) fn has_cadbk_magic(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 16];
    matches!(file.read_exact(&mut magic), Ok(())) && magic == CADBK_MAGIC
}

fn read_exact_classified(
    file: &mut File,
    buffer: &mut [u8],
    truncated_message: &'static str,
) -> Result<(), CadbkError> {
    match file.read_exact(buffer) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
            Err(CadbkError::LengthMismatch(truncated_message.to_string()))
        }
        Err(error) => Err(CadbkError::Io(error)),
    }
}

fn read_header_and_metadata(
    file: &mut File,
    file_len: u64,
) -> Result<(CadbkHeader, [u8; PREFIX_LEN], Vec<u8>, CadbkMetadata), CadbkError> {
    let mut magic = [0u8; 16];
    read_exact_classified(file, &mut magic, "backup package header is truncated")?;
    if magic != CADBK_MAGIC {
        return Err(CadbkError::Header(
            "file does not start with the Caduxo backup package magic".to_string(),
        ));
    }

    let mut header_rest = [0u8; 16];
    read_exact_classified(file, &mut header_rest, "backup package header is truncated")?;

    let format_version = u32::from_be_bytes(header_rest[0..4].try_into().unwrap());
    if format_version != CADBK_FORMAT_VERSION {
        return Err(CadbkError::UnsupportedVersion(format_version));
    }

    let metadata_len = u32::from_be_bytes(header_rest[4..8].try_into().unwrap());
    if metadata_len > CADBK_MAX_METADATA_LEN {
        return Err(CadbkError::Header(format!(
            "metadata length {metadata_len} exceeds maximum {CADBK_MAX_METADATA_LEN}"
        )));
    }

    let payload_len = u64::from_be_bytes(header_rest[8..16].try_into().unwrap());
    let mut digest = [0u8; DIGEST_LEN];
    read_exact_classified(file, &mut digest, "backup package header is truncated")?;

    let expected_len = CADBK_HEADER_LEN
        .checked_add(u64::from(metadata_len))
        .and_then(|len| len.checked_add(payload_len))
        .ok_or_else(|| CadbkError::Header("backup package length overflows".to_string()))?;
    if file_len != expected_len {
        return Err(CadbkError::LengthMismatch(format!(
            "declared package length {expected_len} does not match file length {file_len}"
        )));
    }

    let mut metadata_bytes = vec![0u8; metadata_len as usize];
    read_exact_classified(
        file,
        &mut metadata_bytes,
        "backup package metadata is truncated",
    )?;

    let metadata: CadbkMetadata = serde_json::from_slice(&metadata_bytes).map_err(|error| {
        CadbkError::Header(format!("backup package metadata is not valid: {error}"))
    })?;
    if metadata.format_version != CADBK_FORMAT_VERSION {
        return Err(CadbkError::Header(format!(
            "metadata format version {} does not match supported version {}",
            metadata.format_version, CADBK_FORMAT_VERSION
        )));
    }

    let mut prefix = [0u8; PREFIX_LEN];
    prefix[0..16].copy_from_slice(&magic);
    prefix[16..PREFIX_LEN].copy_from_slice(&header_rest);

    let header = CadbkHeader {
        format_version,
        metadata_len,
        payload_len,
        digest,
    };
    Ok((header, prefix, metadata_bytes, metadata))
}

fn stream_and_verify_payload(
    file: &mut File,
    header: &CadbkHeader,
    prefix: &[u8; PREFIX_LEN],
    metadata_bytes: &[u8],
    mut sink: Option<&mut dyn Write>,
) -> Result<(), CadbkError> {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(metadata_bytes);

    let mut remaining = header.payload_len;
    let mut buffer = vec![0u8; PAYLOAD_CHUNK_LEN];
    while remaining > 0 {
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let read = match file.read(&mut buffer[..wanted]) {
            Ok(0) => {
                return Err(CadbkError::LengthMismatch(
                    "backup package payload is truncated".to_string(),
                ))
            }
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(CadbkError::Io(error)),
        };
        remaining -= read as u64;
        hasher.update(&buffer[..read]);
        if let Some(writer) = sink.as_deref_mut() {
            writer.write_all(&buffer[..read]).map_err(CadbkError::Io)?;
        }
    }

    let mut trailing = [0u8; 1];
    loop {
        match file.read(&mut trailing) {
            Ok(0) => break,
            Ok(_) => {
                return Err(CadbkError::LengthMismatch(
                    "backup package has trailing bytes after the payload".to_string(),
                ))
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(CadbkError::Io(error)),
        }
    }

    let computed = hasher.finalize();
    if computed.as_slice() != header.digest.as_slice() {
        return Err(CadbkError::ChecksumMismatch);
    }
    Ok(())
}

/// Verifies the complete package frame, exact length, and SHA-256 digest
/// without materializing the payload and returns its informational metadata.
pub(crate) fn verify_cadbk(path: &Path) -> Result<CadbkMetadata, CadbkError> {
    let mut file = File::open(path).map_err(CadbkError::Io)?;
    let file_len = file.metadata().map_err(CadbkError::Io)?.len();
    let (header, prefix, metadata_bytes, metadata) = read_header_and_metadata(&mut file, file_len)?;
    stream_and_verify_payload(&mut file, &header, &prefix, &metadata_bytes, None)?;
    Ok(metadata)
}

/// Streams a verified package payload byte-for-byte into `writer`. The writer
/// may contain partial bytes if a checksum failure occurs after streaming; the
/// caller owns that destination and must remove it on error.
pub(crate) fn extract_cadbk_payload<W: Write>(
    path: &Path,
    writer: &mut W,
) -> Result<CadbkMetadata, CadbkError> {
    let mut file = File::open(path).map_err(CadbkError::Io)?;
    let file_len = file.metadata().map_err(CadbkError::Io)?.len();
    let (header, prefix, metadata_bytes, metadata) = read_header_and_metadata(&mut file, file_len)?;
    stream_and_verify_payload(
        &mut file,
        &header,
        &prefix,
        &metadata_bytes,
        Some(writer),
    )?;
    Ok(metadata)
}

/// Writes one complete version-1 package frame from `metadata` and the
/// standalone SQLite payload at `payload_path` into a caller-owned writer.
pub(crate) fn write_cadbk<W: Write + Seek>(
    writer: &mut W,
    metadata: &CadbkMetadata,
    payload_path: &Path,
) -> Result<(), CadbkError> {
    if metadata.format_version != CADBK_FORMAT_VERSION {
        return Err(CadbkError::Header(format!(
            "metadata format version {} does not match supported version {}",
            metadata.format_version, CADBK_FORMAT_VERSION
        )));
    }

    let metadata_bytes = serde_json::to_vec(metadata)
        .map_err(|error| CadbkError::Header(format!("metadata serialization failed: {error}")))?;
    let metadata_len = u32::try_from(metadata_bytes.len())
        .map_err(|_| CadbkError::Header("metadata length overflows".to_string()))?;
    if metadata_len > CADBK_MAX_METADATA_LEN {
        return Err(CadbkError::Header(format!(
            "metadata length {metadata_len} exceeds maximum {CADBK_MAX_METADATA_LEN}"
        )));
    }

    let mut payload = File::open(payload_path).map_err(CadbkError::Io)?;
    let payload_len = payload.metadata().map_err(CadbkError::Io)?.len();
    if CADBK_HEADER_LEN
        .checked_add(u64::from(metadata_len))
        .and_then(|len| len.checked_add(payload_len))
        .is_none()
    {
        return Err(CadbkError::Header(
            "backup package length overflows".to_string(),
        ));
    }

    let mut prefix = [0u8; PREFIX_LEN];
    prefix[0..16].copy_from_slice(&CADBK_MAGIC);
    prefix[16..20].copy_from_slice(&CADBK_FORMAT_VERSION.to_be_bytes());
    prefix[20..24].copy_from_slice(&metadata_len.to_be_bytes());
    prefix[24..32].copy_from_slice(&payload_len.to_be_bytes());

    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(&metadata_bytes);

    writer.write_all(&prefix).map_err(CadbkError::Io)?;
    writer
        .write_all(&[0u8; DIGEST_LEN])
        .map_err(CadbkError::Io)?;
    writer.write_all(&metadata_bytes).map_err(CadbkError::Io)?;

    let mut remaining = payload_len;
    let mut buffer = vec![0u8; PAYLOAD_CHUNK_LEN];
    while remaining > 0 {
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let read = match payload.read(&mut buffer[..wanted]) {
            Ok(0) => {
                return Err(CadbkError::LengthMismatch(
                    "payload file shrank while packaging".to_string(),
                ))
            }
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(CadbkError::Io(error)),
        };
        remaining -= read as u64;
        hasher.update(&buffer[..read]);
        writer.write_all(&buffer[..read]).map_err(CadbkError::Io)?;
    }

    let mut trailing = [0u8; 1];
    loop {
        match payload.read(&mut trailing) {
            Ok(0) => break,
            Ok(_) => {
                return Err(CadbkError::LengthMismatch(
                    "payload file grew while packaging".to_string(),
                ))
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(CadbkError::Io(error)),
        }
    }

    let digest: [u8; DIGEST_LEN] = hasher.finalize().into();
    writer
        .seek(SeekFrom::Start(32))
        .map_err(CadbkError::Io)?;
    writer.write_all(&digest).map_err(CadbkError::Io)?;
    writer.seek(SeekFrom::End(0)).map_err(CadbkError::Io)?;
    writer.flush().map_err(CadbkError::Io)?;
    Ok(())
}
