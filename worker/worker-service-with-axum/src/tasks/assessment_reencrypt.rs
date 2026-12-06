//! `assessment_reencrypt` task — encrypt legacy plaintext assessments and
//! rotate envelopes from retired keys onto the active data key (`NW-5`).
//!
//! ```text
//! # dry-run report (default; modifies nothing)
//! cargo run -- task assessment_reencrypt
//! cargo run -- task assessment_reencrypt op:report
//!
//! # apply encryption / key rotation and refresh record integrity digests
//! cargo run -- task assessment_reencrypt op:apply batch:500
//! ```
//!
//! Every row is examined, withdrawn ones included, in batches of `batch:`.
//! The report's `remaining` counts, by key id, the rows still not wholly on
//! the active key, and the task exits non-zero while any remain, so **do not
//! destroy a key until it exits zero** (`tasks.md` AUD-C7). Every instance
//! must already be writing with the active key, or it adds rows on the old one
//! behind the pass.

use std::collections::{BTreeMap, BTreeSet};

use axa::prelude::*;
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::compliance::data_encryption::{
    self, CipherKeySet, is_encrypted_notes, is_encrypted_results, notes_key_id, results_key_id,
};
use crate::db::assessments::{reencrypt_row, rows_after, to_domain_with_keys};
use crate::db::models::worker_assessments as row;

/// Default rows read per batch.
pub const DEFAULT_BATCH: u64 = 500;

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
    /// Rows not wholly on the active key when the run ended, by the key id
    /// they still need (`plaintext` for unencrypted fields). A row on two
    /// such keys counts under both.
    pub remaining: BTreeMap<String, usize>,
}

impl ReencryptReport {
    /// Whether every row is readable and on the active key.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.remaining.is_empty() && self.unreadable == 0
    }
}

/// Count `stored` under each key id, other than the active one, that its
/// protected fields are on.
fn tally(stored: &row::Model, keys: &CipherKeySet, remaining: &mut BTreeMap<String, usize>) {
    let mut needed = BTreeSet::new();
    let mut note = |encrypted: bool, id: Option<&str>| {
        if !encrypted {
            needed.insert("plaintext".to_string());
        } else if id != keys.active_key_id() {
            needed.insert(id.unwrap_or("unknown").to_string());
        }
    };
    note(
        is_encrypted_results(&stored.results),
        results_key_id(&stored.results),
    );
    if stored.notes.is_some() {
        note(
            is_encrypted_notes(stored.notes.as_deref()),
            notes_key_id(stored.notes.as_deref()),
        );
    }
    for id in needed {
        *remaining.entry(id).or_default() += 1;
    }
}

/// Examine every row and, when `apply`, move it onto the active key. A second
/// pass after applying reports what is actually left.
///
/// # Errors
///
/// When there is no active key, or a read, write or re-encryption fails.
pub async fn run_pass(
    db: &PgPool,
    keys: &CipherKeySet,
    apply: bool,
    batch: u64,
) -> crate::Result<ReencryptReport> {
    let Some(active_id) = keys.active_key_id() else {
        return Err(crate::Error::Internal(
            "no active data encryption key configured".to_string(),
        ));
    };
    let batch = i64::try_from(batch.max(1)).unwrap_or(i64::MAX);
    let mut report = ReencryptReport {
        active_key_id: active_id.to_string(),
        applied: apply,
        ..Default::default()
    };

    let mut after: Option<Uuid> = None;
    loop {
        let rows = rows_after(db, after, batch).await?;
        let Some(last) = rows.last() else { break };
        after = Some(last.id);
        for stored in &rows {
            report.examined += 1;
            let disposition = classify_row(stored, keys);
            match disposition {
                RowDisposition::AlreadyCurrent => report.already_current += 1,
                RowDisposition::NeedsInitialEncryption => report.plaintext += 1,
                RowDisposition::NeedsKeyRotation => report.retired_key += 1,
                RowDisposition::Unreadable => report.unreadable += 1,
            }
            if !apply {
                tally(stored, keys, &mut report.remaining);
            } else if matches!(
                disposition,
                RowDisposition::NeedsInitialEncryption | RowDisposition::NeedsKeyRotation
            ) && reencrypt_row(db, stored.id, keys).await?
            {
                report.reencrypted += 1;
            }
        }
    }

    if apply {
        let mut after: Option<Uuid> = None;
        loop {
            let rows = rows_after(db, after, batch).await?;
            let Some(last) = rows.last() else { break };
            after = Some(last.id);
            for stored in &rows {
                tally(stored, keys, &mut report.remaining);
            }
        }
    }
    Ok(report)
}

/// Parse `(apply, batch)` from CLI `op:` / `batch:` arguments.
///
/// # Errors
///
/// On an unknown `op:`, an unparseable or zero `batch:`, or the removed
/// `limit:`, which an operator might still expect to cap what is changed.
pub fn parse_args(
    vars: &std::collections::BTreeMap<String, String>,
) -> std::result::Result<(bool, u64), String> {
    let apply = match vars.get("op").map_or("report", String::as_str) {
        "report" | "dry-run" | "dry_run" | "check" | "plan" => false,
        "apply" | "run" => true,
        other => return Err(format!("unknown op:{other} — expected report or apply")),
    };
    if vars.contains_key("limit") {
        return Err(
            "limit: was removed; every row is examined, and batch: sets the batch size".to_string(),
        );
    }
    let batch = match vars.get("batch") {
        None => DEFAULT_BATCH,
        Some(raw) => raw
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("batch:{raw} is not a positive integer"))?,
    };
    Ok((apply, batch))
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
        let (apply, batch) = parse_args(&vars.cli).map_err(|e| Error::string(&e))?;
        let keys = data_encryption::keys();
        if keys.active_key_id().is_none() {
            return Err(Error::string(
                "no active data encryption key configured; set WORKER_DATA_ENCRYPTION_KEY_FILE first",
            ));
        }
        let report = run_pass(&ctx.db, keys, apply, batch)
            .await
            .map_err(|e| Error::string(&e.to_string()))?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        if !report.is_complete() {
            return Err(Error::string(
                "rows remain off the active key or unreadable; keep every key listed in `remaining`",
            ));
        }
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
        assert_eq!(parse_args(&empty), Ok((false, DEFAULT_BATCH)));

        let mut apply = std::collections::BTreeMap::new();
        apply.insert("op".to_string(), "apply".to_string());
        apply.insert("batch".to_string(), "250".to_string());
        assert_eq!(parse_args(&apply), Ok((true, 250)));

        for (key, value) in [("limit", "10"), ("batch", "0")] {
            let refused = [(key.to_string(), value.to_string())].into_iter().collect();
            assert!(parse_args(&refused).is_err(), "{key}:{value}");
        }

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
