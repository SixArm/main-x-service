//! `assessment_reencrypt` task — encrypt legacy plaintext assessments and
//! rotate envelopes from retired keys onto the active data key (`NW-5`).
//!
//! ```text
//! # dry-run report (default; modifies nothing)
//! cargo run -- task assessment_reencrypt
//! cargo run -- task assessment_reencrypt op:report limit:5000
//!
//! # apply encryption / key rotation and refresh record integrity digests
//! cargo run -- task assessment_reencrypt op:apply limit:5000
//! ```

use axa::prelude::*;
use serde::Serialize;

use crate::compliance::data_encryption::{
    self, CipherKeySet, is_encrypted_notes, is_encrypted_results, notes_key_id, results_key_id,
};
use crate::db::assessments::{self, reencrypt_row, to_domain_with_keys};
use crate::db::models::worker_assessments as row;

/// Default maximum rows examined per invocation.
pub const DEFAULT_LIMIT: u64 = 10_000;

/// Classification of one stored `worker_assessments` row relative to the
/// loaded [`CipherKeySet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowDisposition {
    /// Both `results` and present `notes` already use the active key id.
    AlreadyCurrent,
    /// One or both protected fields are unencrypted plaintext.
    NeedsInitialEncryption,
    /// One or both protected fields are encrypted under a non-active key id.
    NeedsKeyRotation,
    /// An encrypted envelope cannot be decrypted with loaded keys or is invalid.
    Unreadable,
}

/// Classify a stored assessment row against `keys` (unit-testable DB-free).
#[must_use]
pub fn classify_row(row: &row::Model, keys: &CipherKeySet) -> RowDisposition {
    let Some(active_id) = keys.active_key_id() else {
        return RowDisposition::Unreadable;
    };
    if to_domain_with_keys(row, keys).is_err() {
        return RowDisposition::Unreadable;
    }

    let res_enc = is_encrypted_results(&row.results);
    let notes_present = row.notes.is_some();
    let notes_enc = is_encrypted_notes(row.notes.as_deref());

    let res_current = res_enc && results_key_id(&row.results) == Some(active_id);
    let notes_current =
        !notes_present || (notes_enc && notes_key_id(row.notes.as_deref()) == Some(active_id));

    if res_current && notes_current {
        RowDisposition::AlreadyCurrent
    } else if !res_enc || (notes_present && !notes_enc) {
        RowDisposition::NeedsInitialEncryption
    } else {
        RowDisposition::NeedsKeyRotation
    }
}

/// Summary report emitted as JSON on task completion.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ReencryptReport {
    /// Active key id used by this run.
    pub active_key_id: String,
    /// True if `op:apply` was requested; `false` for dry-run `op:report`.
    pub applied: bool,
    /// Total rows examined.
    pub examined: usize,
    /// Rows already encrypted under the active key id.
    pub already_current: usize,
    /// Legacy plaintext rows needing encryption.
    pub plaintext: usize,
    /// Rows encrypted under a retired key id needing rotation.
    pub retired_key: usize,
    /// Rows actually re-encrypted in this run (only under `op:apply`).
    pub reencrypted: usize,
    /// Rows that failed decryption or validation (refused).
    pub unreadable: usize,
}

/// Parse `(apply, limit)` from CLI `op:` / `limit:` arguments.
///
/// # Errors
///
/// On an unknown `op:` or unparseable `limit:`.
pub fn parse_args(
    vars: &std::collections::BTreeMap<String, String>,
) -> std::result::Result<(bool, u64), String> {
    let apply = match vars.get("op").map_or("report", String::as_str) {
        "report" | "dry-run" | "dry_run" | "check" | "plan" => false,
        "apply" | "run" => true,
        other => return Err(format!("unknown op:{other} — expected report or apply")),
    };
    let limit = match vars.get("limit") {
        None => DEFAULT_LIMIT,
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| format!("limit:{raw} is not a positive integer"))?,
    };
    Ok((apply, limit))
}

/// The `assessment_reencrypt` CLI task.
pub struct AssessmentReencrypt;

#[async_trait]
impl Task for AssessmentReencrypt {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "assessment_reencrypt".to_string(),
            detail: "Encrypt legacy plaintext assessments or rotate keys onto active WORKER_DATA_ENCRYPTION_KEY".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let (apply, limit) = parse_args(&vars.cli).map_err(|e| Error::string(&e))?;
        let keys = data_encryption::keys();
        let Some(active_id) = keys.active_key_id() else {
            return Err(Error::string(
                "no active data encryption key configured; set WORKER_DATA_ENCRYPTION_KEY_FILE first",
            ));
        };

        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = assessments::rows_for_verification(&ctx.db, limit_i64)
            .await
            .map_err(|e| Error::string(&e.to_string()))?;

        let mut report = ReencryptReport {
            active_key_id: active_id.to_string(),
            applied: apply,
            examined: rows.len(),
            ..Default::default()
        };

        for stored in rows {
            match classify_row(&stored, keys) {
                RowDisposition::AlreadyCurrent => report.already_current += 1,
                RowDisposition::NeedsInitialEncryption => {
                    report.plaintext += 1;
                    if apply {
                        reencrypt_row(&ctx.db, stored)
                            .await
                            .map_err(|e| Error::string(&e.to_string()))?;
                        report.reencrypted += 1;
                    }
                }
                RowDisposition::NeedsKeyRotation => {
                    report.retired_key += 1;
                    if apply {
                        reencrypt_row(&ctx.db, stored)
                            .await
                            .map_err(|e| Error::string(&e.to_string()))?;
                        report.reencrypted += 1;
                    }
                }
                RowDisposition::Unreadable => report.unreadable += 1,
            }
        }

        println!("{}", serde_json::to_string_pretty(&report)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::assessments::model_from_domain_with_keys;
    use crate::models::assessment::{
        Assessment, AssessmentCategory, AssessmentResult, AssessmentScale, AssessmentStatus,
    };
    use uuid::Uuid;

    const K1: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const K2: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    #[test]
    fn parse_args_defaults_to_dry_run_report_and_rejects_bad_op() {
        let empty = std::collections::BTreeMap::new();
        assert_eq!(parse_args(&empty), Ok((false, DEFAULT_LIMIT)));

        let mut apply = std::collections::BTreeMap::new();
        apply.insert("op".to_string(), "apply".to_string());
        apply.insert("limit".to_string(), "250".to_string());
        assert_eq!(parse_args(&apply), Ok((true, 250)));

        let mut bad = std::collections::BTreeMap::new();
        bad.insert("op".to_string(), "nuke".to_string());
        assert!(parse_args(&bad).is_err());
    }

    #[test]
    fn classify_row_distinguishes_plaintext_retired_current_and_unreadable() {
        let disabled = CipherKeySet::load("worker-service", None, None, None);
        let ks1 = CipherKeySet::load("worker-service", Some(K1), None, Some("k1"));
        let ks2_rot = CipherKeySet::load(
            "worker-service",
            Some(K2),
            Some(&format!("k1:{K1}")),
            Some("k2"),
        );
        let ks2_only = CipherKeySet::load("worker-service", Some(K2), None, Some("k2"));

        let mut a = Assessment::new(Uuid::new_v4(), AssessmentCategory::Aptitude, "SHL Verify");
        a.status = AssessmentStatus::Completed;
        a.notes = Some("note".to_string());
        a.results.push(AssessmentResult::percentile(
            AssessmentScale::LogicalThinking,
            75.0,
        ));

        let plain_row = model_from_domain_with_keys(&a, &disabled).unwrap();
        let k1_row = model_from_domain_with_keys(&a, &ks1).unwrap();
        let k2_row = model_from_domain_with_keys(&a, &ks2_only).unwrap();

        assert_eq!(
            classify_row(&plain_row, &ks1),
            RowDisposition::NeedsInitialEncryption
        );
        assert_eq!(classify_row(&k1_row, &ks1), RowDisposition::AlreadyCurrent);
        assert_eq!(
            classify_row(&k1_row, &ks2_rot),
            RowDisposition::NeedsKeyRotation
        );
        assert_eq!(classify_row(&k1_row, &ks2_only), RowDisposition::Unreadable);
        assert_eq!(
            classify_row(&k2_row, &ks2_rot),
            RowDisposition::AlreadyCurrent
        );
    }
}
