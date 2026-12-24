//! Controller-configured automated retention and purge (`NW-13`, NWS-A8, NWS-A6).
//!
//! Purges `workers` records matching configured status/age rules using the same
//! irreversible Art. 17 erasure pipeline (`compliance::erasure::erase_with_basis`)
//! and redacts PII/snapshots on aged `audit_log` rows while leaving hash-chain
//! digests (`hash`, `hash_sha3`, `prev_hash`, `prev_hash_sha3`, `mac`) and `seq`
//! intact so `audit_chain::verify` keeps verifying linkage across purged rows.
//!
//! All rules default off (`None`) so unconfigured deployments remain behaviour-neutral.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::compliance::disclosure::AccessContext;
use crate::compliance::erasure;
use crate::db::{audit as audit_repo, erasure as erasure_repo};
use crate::search::{SearchEngine, delete_off_runtime};
use crate::streaming::EventProducer;

/// Purge inactive (non-soft-deleted) workers whose `updated_at` is older than N days.
pub const INACTIVE_DAYS_ENV: &str = "WORKER_RETENTION_INACTIVE_DAYS";
/// Purge soft-deleted workers whose `deleted_at` is older than N days.
pub const DELETED_DAYS_ENV: &str = "WORKER_RETENTION_DELETED_DAYS";
/// Purge deceased workers whose `deceased_datetime` (or `updated_at`) is older than N days.
pub const DECEASED_DAYS_ENV: &str = "WORKER_RETENTION_DECEASED_DAYS";
/// Redact unredacted `audit_log` rows older than N days while preserving chain linkage.
pub const AUDIT_DAYS_ENV: &str = "WORKER_AUDIT_RETENTION_DAYS";
const RULE_INACTIVE: &str = "inactive_days";
const RULE_DELETED: &str = "deleted_days";
const RULE_DECEASED: &str = "deceased_days";

/// Background sweep interval in whole seconds (`3600` by default).
pub const SWEEP_SECS_ENV: &str = "WORKER_RETENTION_SWEEP_SECS";
/// Maximum candidate records purged per sweep rule pass (`100` by default).
pub const BATCH_SIZE_ENV: &str = "WORKER_RETENTION_BATCH_SIZE";

/// Default background sweep cadence (1 hour).
pub const DEFAULT_SWEEP_SECS: u64 = 3600;
/// Default maximum records purged per rule pass.
pub const DEFAULT_BATCH_SIZE: u64 = 100;

/// Validated retention schedule for `worker-service`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Days after which inactive records (`active = false`) are purged.
    pub inactive_days: Option<u32>,
    /// Days after which soft-deleted records are purged.
    pub deleted_days: Option<u32>,
    /// Days after which deceased records are purged.
    pub deceased_days: Option<u32>,
    /// Days after which unredacted `audit_log` rows are chain-safely redacted.
    pub audit_days: Option<u32>,
    /// Background sweep interval.
    pub sweep_interval: Duration,
    /// Maximum candidate records fetched per rule pass.
    pub batch_size: u64,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            inactive_days: None,
            deleted_days: None,
            deceased_days: None,
            audit_days: None,
            sweep_interval: Duration::from_secs(DEFAULT_SWEEP_SECS),
            batch_size: DEFAULT_BATCH_SIZE,
        }
    }
}

impl RetentionPolicy {
    /// True when any record or audit retention rule is configured.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.inactive_days.is_some()
            || self.deleted_days.is_some()
            || self.deceased_days.is_some()
            || self.audit_days.is_some()
    }

    /// Public posture summary reported at `GET /api/compliance`.
    #[must_use]
    pub fn posture(&self) -> RetentionPosture {
        RetentionPosture {
            enabled: self.is_enabled(),
            inactive_days: self.inactive_days,
            deleted_days: self.deleted_days,
            deceased_days: self.deceased_days,
            audit_days: self.audit_days,
        }
    }
}

/// Retention posture surfaced on `GET /api/compliance`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct RetentionPosture {
    /// True when at least one retention rule is active.
    pub enabled: bool,
    /// Configured inactive record retention window in days, if any.
    pub inactive_days: Option<u32>,
    /// Configured soft-deleted record retention window in days, if any.
    pub deleted_days: Option<u32>,
    /// Configured deceased record retention window in days, if any.
    pub deceased_days: Option<u32>,
    /// Configured audit row retention window in days, if any.
    pub audit_days: Option<u32>,
}

/// Summary report emitted by [`sweep`] and `retention_sweep`.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct RetentionSweepReport {
    /// True for a report-only dry run; false when mutations committed.
    pub dry_run: bool,
    /// Inactive records matched by `WORKER_RETENTION_INACTIVE_DAYS`.
    pub inactive_candidates: usize,
    /// Soft-deleted records matched by `WORKER_RETENTION_DELETED_DAYS`.
    pub deleted_candidates: usize,
    /// Deceased records matched by `WORKER_RETENTION_DECEASED_DAYS`.
    pub deceased_candidates: usize,
    /// Unique records purged via `erase_with_basis`.
    pub records_purged: usize,
    /// Candidates left alone because they no longer matched their rule once
    /// locked.
    pub records_requalified: usize,
    /// Purged records whose search document could not be removed. The
    /// record is erased; rebuild the index to clear them.
    pub search_removals_failed: usize,
    /// Audit rows past `WORKER_AUDIT_RETENTION_DAYS` matched or redacted.
    pub audit_rows_redacted: u64,
}

/// Read [`RetentionPolicy`] from the process environment.
///
/// # Errors
///
/// Returns an error if any `WORKER_RETENTION_*` or `WORKER_AUDIT_RETENTION_DAYS`
/// variable is non-empty and not a positive integer.
pub fn policy_from_env() -> Result<RetentionPolicy, String> {
    parse_policy(|name| std::env::var(name).ok())
}

/// Read the current retention posture for `GET /api/compliance`.
#[must_use]
pub fn posture() -> RetentionPosture {
    policy_from_env().unwrap_or_default().posture()
}

/// Parse [`RetentionPolicy`] using an explicit lookup function (unit-testable).
///
/// # Errors
///
/// When any configured integer setting is zero, negative, or non-numeric.
pub fn parse_policy(lookup: impl Fn(&str) -> Option<String>) -> Result<RetentionPolicy, String> {
    let inactive_days =
        parse_opt_positive_u32(INACTIVE_DAYS_ENV, lookup(INACTIVE_DAYS_ENV).as_deref())?;
    let deleted_days =
        parse_opt_positive_u32(DELETED_DAYS_ENV, lookup(DELETED_DAYS_ENV).as_deref())?;
    let deceased_days =
        parse_opt_positive_u32(DECEASED_DAYS_ENV, lookup(DECEASED_DAYS_ENV).as_deref())?;
    let audit_days = parse_opt_positive_u32(AUDIT_DAYS_ENV, lookup(AUDIT_DAYS_ENV).as_deref())?;
    let sweep_secs = parse_positive_u64_default(
        SWEEP_SECS_ENV,
        lookup(SWEEP_SECS_ENV).as_deref(),
        DEFAULT_SWEEP_SECS,
    )?;
    let batch_size = parse_positive_u64_default(
        BATCH_SIZE_ENV,
        lookup(BATCH_SIZE_ENV).as_deref(),
        DEFAULT_BATCH_SIZE,
    )?;

    Ok(RetentionPolicy {
        inactive_days,
        deleted_days,
        deceased_days,
        audit_days,
        sweep_interval: Duration::from_secs(sweep_secs),
        batch_size,
    })
}

fn parse_opt_positive_u32(name: &str, raw: Option<&str>) -> Result<Option<u32>, String> {
    let trimmed = raw.map_or("", str::trim);
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<u32>() {
        Ok(v) if v > 0 => Ok(Some(v)),
        _ => Err(format!(
            "{name} must be a positive integer number of days, not {trimmed:?}"
        )),
    }
}

fn parse_positive_u64_default(name: &str, raw: Option<&str>, default: u64) -> Result<u64, String> {
    let trimmed = raw.map_or("", str::trim);
    if trimmed.is_empty() {
        return Ok(default);
    }
    match trimmed.parse::<u64>() {
        Ok(v) if v > 0 => Ok(v),
        _ => Err(format!(
            "{name} must be a positive integer, not {trimmed:?}"
        )),
    }
}

fn cutoff_for_days(now: DateTime<Utc>, days: u32) -> DateTime<Utc> {
    now - chrono::Duration::days(i64::from(days))
}

async fn collect_candidates(
    db: &PgPool,
    policy: &RetentionPolicy,
    now: DateTime<Utc>,
    report: &mut RetentionSweepReport,
) -> crate::Result<BTreeMap<Uuid, &'static str>> {
    let mut targets: BTreeMap<Uuid, &'static str> = BTreeMap::new();

    if let Some(days) = policy.inactive_days {
        let ids = erasure_repo::find_inactive_older_than(
            db,
            cutoff_for_days(now, days),
            policy.batch_size,
            None,
        )
        .await?;
        report.inactive_candidates = ids.len();
        for id in ids {
            targets.entry(id).or_insert(RULE_INACTIVE);
        }
    }
    if let Some(days) = policy.deleted_days {
        let ids = erasure_repo::find_deleted_older_than(
            db,
            cutoff_for_days(now, days),
            policy.batch_size,
            None,
        )
        .await?;
        report.deleted_candidates = ids.len();
        for id in ids {
            targets.entry(id).or_insert(RULE_DELETED);
        }
    }
    if let Some(days) = policy.deceased_days {
        let ids = erasure_repo::find_deceased_older_than(
            db,
            cutoff_for_days(now, days),
            policy.batch_size,
            None,
        )
        .await?;
        report.deceased_candidates = ids.len();
        for id in ids {
            targets.entry(id).or_insert(RULE_DECEASED);
        }
    }

    Ok(targets)
}

/// Lock record `id` and ask whether it still matches `rule`, the predicate
/// that selected it. Candidates are selected without a lock, so a record may
/// have been reactivated, restored or corrected since (`tasks.md` AUD-C2).
async fn still_qualifies(
    tx: &mut sqlx::PgConnection,
    policy: &RetentionPolicy,
    now: DateTime<Utc>,
    id: Uuid,
    rule: &str,
) -> crate::Result<bool> {
    if erasure_repo::worker_activity(&mut *tx, id).await?.is_none() {
        return Ok(false);
    }
    let days = match rule {
        RULE_INACTIVE => policy.inactive_days,
        RULE_DELETED => policy.deleted_days,
        _ => policy.deceased_days,
    };
    let Some(days) = days else {
        return Ok(false);
    };
    let cutoff = cutoff_for_days(now, days);
    let found = match rule {
        RULE_INACTIVE => {
            erasure_repo::find_inactive_older_than(&mut *tx, cutoff, 1, Some(id)).await?
        }
        RULE_DELETED => {
            erasure_repo::find_deleted_older_than(&mut *tx, cutoff, 1, Some(id)).await?
        }
        _ => erasure_repo::find_deceased_older_than(&mut *tx, cutoff, 1, Some(id)).await?,
    };
    Ok(!found.is_empty())
}

/// Evaluate and optionally execute one retention sweep pass against `db`.
///
/// When `dry_run` is `true`, no rows are modified; counts reflect eligible
/// records and unredacted expired audit rows.
///
/// Each purged record's document is removed from `search`. Pass `None` only
/// for a dry run. `events` is the process's event publisher, which is told
/// of each purge as of any erasure; a process that publishes nothing passes `None`.
///
/// Like any erasure, a purge does not cascade to the records merged with the
/// one purged. Each of those is purged when it qualifies itself.
///
/// # Errors
///
/// Returns [`crate::Error::Database`] if querying, erasing, or redacting fails.
pub async fn sweep(
    db: &PgPool,
    search: Option<&Arc<SearchEngine>>,
    events: Option<&Arc<dyn EventProducer>>,
    policy: &RetentionPolicy,
    dry_run: bool,
) -> crate::Result<RetentionSweepReport> {
    let mut report = RetentionSweepReport {
        dry_run,
        ..RetentionSweepReport::default()
    };
    if !policy.is_enabled() {
        return Ok(report);
    }

    let now = Utc::now();
    let targets = collect_candidates(db, policy, now, &mut report).await?;

    if dry_run {
        if let Some(days) = policy.audit_days {
            report.audit_rows_redacted =
                audit_repo::count_expired_audit_rows(db, cutoff_for_days(now, days)).await?;
        }
        return Ok(report);
    }

    let audit = audit_repo::AuditLogRepository::new(db.clone());
    let ctx = AccessContext::internal();
    for (id, rule) in targets {
        let mut tx = db.begin().await?;
        if !still_qualifies(&mut tx, policy, now, id, rule).await? {
            tx.rollback().await?;
            report.records_requalified += 1;
            continue;
        }
        let outcome = erasure::erase_with_basis(
            &mut tx,
            id,
            Some("system:retention"),
            &ctx,
            &audit,
            "retention_policy",
            Some(rule),
        )
        .await?;
        tx.commit().await?;
        report.records_purged += 1;
        if let Some(events) = events {
            outcome.announce(id, events.as_ref());
        }
        if let Some(search) = search
            && let Err(error) = delete_off_runtime(search, &id.to_string()).await
        {
            report.search_removals_failed += 1;
            tracing::error!(%id, %error, "erased record is still in the search index");
        }
    }

    if let Some(days) = policy.audit_days {
        let mut tx = db.begin().await?;
        audit_repo::lock_chain(&mut tx).await?;
        report.audit_rows_redacted =
            audit_repo::redact_expired_audit_rows(&mut tx, cutoff_for_days(now, days)).await?;
        tx.commit().await?;
    }

    Ok(report)
}

async fn run(
    db: PgPool,
    search: Arc<SearchEngine>,
    events: Arc<dyn EventProducer>,
    policy: RetentionPolicy,
) {
    let mut ticker = tokio::time::interval(policy.sweep_interval);
    loop {
        ticker.tick().await;
        match sweep(&db, Some(&search), Some(&events), &policy, false).await {
            Ok(report) if report.records_purged == 0 && report.audit_rows_redacted == 0 => {}
            Ok(report) => {
                tracing::info!(
                    records_purged = report.records_purged,
                    audit_rows_redacted = report.audit_rows_redacted,
                    "completed scheduled worker retention sweep"
                );
            }
            Err(error) => {
                tracing::error!(%error, "worker retention sweep failed");
            }
        }
    }
}

/// Start the background retention sweeper if any rule in [`RetentionPolicy`] is active.
///
/// # Errors
///
/// Returns an error if any retention environment setting is malformed.
pub fn spawn(
    db: PgPool,
    search: Arc<SearchEngine>,
    events: Arc<dyn EventProducer>,
) -> axa::Result<()> {
    let policy = policy_from_env().map_err(|msg| axa::Error::string(&msg))?;
    if !policy.is_enabled() {
        return Ok(());
    }
    tracing::info!(
        inactive_days = ?policy.inactive_days,
        deleted_days = ?policy.deleted_days,
        deceased_days = ?policy.deceased_days,
        audit_days = ?policy.audit_days,
        "starting worker retention sweep loop"
    );
    tokio::spawn(run(db, search, events, policy));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compliance::audit_chain;
    use crate::db::audit::{AuditActor, AuditLogRepository};
    use serde_json::json;

    #[test]
    fn parse_policy_defaults_off_and_rejects_bad_values() {
        let empty = parse_policy(|_| None).unwrap();
        assert!(!empty.is_enabled());
        assert_eq!(
            empty.sweep_interval,
            Duration::from_secs(DEFAULT_SWEEP_SECS)
        );
        assert_eq!(empty.batch_size, DEFAULT_BATCH_SIZE);
        assert!(!empty.posture().enabled);

        for bad in ["0", "-5", "thirty"] {
            let err = parse_policy(|k| (k == INACTIVE_DAYS_ENV).then(|| bad.to_owned()));
            assert!(err.is_err(), "{bad}");
            let err_audit = parse_policy(|k| (k == AUDIT_DAYS_ENV).then(|| bad.to_owned()));
            assert!(err_audit.is_err(), "{bad}");
        }

        let configured = parse_policy(|k| match k {
            INACTIVE_DAYS_ENV => Some("365".to_owned()),
            DELETED_DAYS_ENV => Some("90".to_owned()),
            DECEASED_DAYS_ENV => Some("2920".to_owned()),
            AUDIT_DAYS_ENV => Some("2190".to_owned()),
            SWEEP_SECS_ENV => Some("120".to_owned()),
            BATCH_SIZE_ENV => Some("25".to_owned()),
            _ => None,
        })
        .unwrap();
        assert!(configured.is_enabled());
        assert_eq!(configured.inactive_days, Some(365));
        assert_eq!(configured.deleted_days, Some(90));
        assert_eq!(configured.deceased_days, Some(2920));
        assert_eq!(configured.audit_days, Some(2190));
        assert_eq!(configured.sweep_interval, Duration::from_secs(120));
        assert_eq!(configured.batch_size, 25);
        assert!(configured.posture().enabled);
    }

    #[tokio::test]
    #[serial_test::serial]
    #[ignore = "requires a running PostgreSQL via DB_URL or TEST_DATABASE_URL"]
    async fn db_retention_sweep_purges_records_and_audit_rows_while_keeping_chain_verifiable() {
        let url = std::env::var("TEST_DATABASE_URL")
            .or_else(|_| std::env::var("DB_URL"))
            .expect("TEST_DATABASE_URL or DB_URL required");
        let db = PgPool::connect(&url).await.unwrap();
        crate::db::MIGRATOR.run(&db).await.unwrap();

        sqlx::query!("DELETE FROM audit_log")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query!("DELETE FROM workers")
            .execute(&db)
            .await
            .unwrap();

        let inactive_id = Uuid::new_v4();
        let fresh_id = Uuid::new_v4();
        let old_ts = Utc::now() - chrono::Duration::days(400);

        for (id, active, gender, updated_at, family) in [
            (inactive_id, false, "other", old_ts, "AgedInactive"),
            (fresh_id, true, "female", Utc::now(), "FreshActive"),
        ] {
            sqlx::query!(
                "INSERT INTO workers (id, active, gender, deceased, created_at, updated_at)
                 VALUES ($1, $2, $3, FALSE, $4, $4)",
                id,
                active,
                gender,
                updated_at,
            )
            .execute(&db)
            .await
            .unwrap();
            sqlx::query!(
                "INSERT INTO worker_names (id, worker_id, family, given, prefix, suffix, is_primary)
                 VALUES ($1, $2, $3, ARRAY['Alex']::text[], ARRAY[]::text[], ARRAY[]::text[], TRUE)",
                Uuid::new_v4(),
                id,
                family,
            )
            .execute(&db)
            .await
            .unwrap();
        }

        let repo = AuditLogRepository::new(db.clone());
        let actor = AuditActor {
            user_id: Some("actor@nhs.wales"),
            ip_address: Some("10.2.3.4"),
            user_agent: Some("test-ua"),
        };
        repo.log_create(
            "worker",
            inactive_id,
            json!({ "secret": "aged-name" }),
            &actor,
        )
        .await
        .unwrap();
        repo.log_create("worker", fresh_id, json!({ "name": "fresh" }), &actor)
            .await
            .unwrap();
        // Age only the first audit row beyond audit retention.
        sqlx::query!(
            r#"UPDATE audit_log SET "timestamp" = $2 WHERE entity_id = $1"#,
            inactive_id,
            old_ts,
        )
        .execute(&db)
        .await
        .unwrap();

        let policy = RetentionPolicy {
            inactive_days: Some(365),
            deleted_days: Some(90),
            deceased_days: Some(2920),
            audit_days: Some(300),
            sweep_interval: Duration::from_secs(60),
            batch_size: 100,
        };

        let dry = sweep(&db, None, None, &policy, true).await.unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.inactive_candidates, 1);
        assert_eq!(dry.records_purged, 0);
        assert_eq!(dry.audit_rows_redacted, 1);

        let applied = sweep(&db, None, None, &policy, false).await.unwrap();
        assert!(!applied.dry_run);
        assert_eq!(applied.records_purged, 1);

        // Erased worker became a tombstone; fresh worker remained intact.
        let inactive_family = sqlx::query_scalar!(
            "SELECT family FROM worker_names WHERE worker_id = $1 AND is_primary = TRUE",
            inactive_id,
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(inactive_family, "(erased)");

        let fresh_family = sqlx::query_scalar!(
            "SELECT family FROM worker_names WHERE worker_id = $1 AND is_primary = TRUE",
            fresh_id,
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(fresh_family, "FreshActive");

        // Chain remains verifiable with redacted rows preserved by hash linkage.
        let report: audit_chain::ChainReport = repo.verify_chain(1000).await.unwrap();
        assert!(report.verified, "{:?}", report.breaks);
        assert!(report.redacted >= 1);

        // Second pass is idempotent on already-erased tombstones & already-redacted audit rows.
        let second = sweep(&db, None, None, &policy, false).await.unwrap();
        assert_eq!(second.records_purged, 0);
        assert_eq!(second.audit_rows_redacted, 0);
    }
}
