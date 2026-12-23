//! Data Transfer Objects for the in-app updater (T7 / S6 + S7).
//!
//! The webview receives only offer metadata and an opaque backend-held offer
//! id. URLs, signatures, downloaded bytes, filesystem paths, and update
//! endpoints never cross the IPC boundary as inputs.

use serde::{Deserialize, Serialize};

/// Available update offer returned by the backend after a successful check.
/// The `offer_id` is opaque and only valid while the backend holds the pending
/// official update it identifies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOffer {
    pub offer_id: String,
    pub version: String,
    pub notes: Option<String>,
}

/// Input for installing a previously offered update.
///
/// `deny_unknown_fields` rejects any caller-supplied URL, path, bytes, or
/// signature fields at deserialization time.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateInstallInput {
    pub offer_id: String,
}

/// Result of a successful install orchestration step. On non-Windows the app
/// restarts immediately after this outcome; the retained snapshot path is
/// still useful for diagnostics and mocked frontend flows.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstallResult {
    pub backup_path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_offer_serializes_only_version_notes_and_opaque_id() {
        let offer = UpdateOffer {
            offer_id: "offer-123".to_string(),
            version: "0.3.0".to_string(),
            notes: Some("Release notes".to_string()),
        };
        let json = serde_json::to_value(&offer).unwrap();
        let map = json.as_object().unwrap();
        assert_eq!(map.len(), 3);
        assert_eq!(map["offerId"], "offer-123");
        assert_eq!(map["version"], "0.3.0");
        assert_eq!(map["notes"], "Release notes");
        for forbidden in ["url", "signature", "path", "bytes", "endpoint", "pubkey"] {
            assert!(!map.contains_key(forbidden), "must not expose {forbidden}");
        }
    }

    #[test]
    fn install_input_accepts_only_offer_id_and_rejects_url_path_bytes_signature() {
        let input: UpdateInstallInput = serde_json::from_str(r#"{"offerId":"offer-123"}"#).unwrap();
        assert_eq!(input.offer_id, "offer-123");

        for extra in [
            r#"{"offerId":"offer-123","url":"https://evil.example/app.exe"}"#,
            r#"{"offerId":"offer-123","path":"/tmp/evil.exe"}"#,
            r#"{"offerId":"offer-123","bytes":[1,2,3]}"#,
            r#"{"offerId":"offer-123","signature":"fake"}"#,
        ] {
            assert!(
                serde_json::from_str::<UpdateInstallInput>(extra).is_err(),
                "install input must reject frontend-supplied extra field: {extra}"
            );
        }
        assert!(serde_json::from_str::<UpdateInstallInput>(r#"{}"#).is_err());
    }

    #[test]
    fn install_result_serializes_backup_path() {
        let result = UpdateInstallResult {
            backup_path: "/tmp/pre-update-backups/pre-update-1.db".to_string(),
        };
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "backupPath": "/tmp/pre-update-backups/pre-update-1.db" })
        );
    }
}
