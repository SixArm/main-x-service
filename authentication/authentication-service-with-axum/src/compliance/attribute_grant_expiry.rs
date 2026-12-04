//! Background sweep for expired time-bound ABAC attribute grants (`NW-4`, NWS-H3).
//!
//! Marks overdue `attribute_grants` rows as `expired_at = now()`, revokes
//! every live session belonging to affected users so stale elevated `attrs`
//! cannot continue minting privileged tokens, and records an
//! `attributes_assigned` (`op=expire`) `auth_events` row per expired grant.

use std::collections::BTreeSet;
use std::time::Duration;

use sqlx::PgPool;

use crate::models::{
    ModelError,
    attribute_grants::{self},
    auth_events::{AttributeAssignmentMeta, Model as AuthEvent},
    sessions, users,
};

/// Environment variable overriding how often the expiry sweeper runs, in
/// positive whole seconds (`30` by default).
pub const SWEEP_INTERVAL_ENV: &str = "AUTH_ATTRIBUTE_GRANT_SWEEP_SECS";

/// Default sweep cadence (seconds).
pub const DEFAULT_SWEEP_INTERVAL_SECS: u64 = 30;

/// Parse `AUTH_ATTRIBUTE_GRANT_SWEEP_SECS` (`None`/empty ⇒ default 30 s).
///
/// # Errors
///
/// Returns an error if configured to anything other than a positive integer.
pub fn sweep_interval_secs(raw: Option<&str>) -> Result<u64, String> {
    let raw = raw.map_or("", str::trim);
    if raw.is_empty() {
        return Ok(DEFAULT_SWEEP_INTERVAL_SECS);
    }
    match raw.parse::<u64>() {
        Ok(secs) if secs > 0 => Ok(secs),
        _ => Err(format!(
            "{SWEEP_INTERVAL_ENV} must be a positive integer number of seconds, not {raw:?}"
        )),
    }
}

/// Expire all overdue `attribute_grants`, revoke live sessions for each
/// affected user, and emit `attributes_assigned` (`op=expire`) audit rows.
/// Returns the number of grants expired in this pass.
///
/// # Errors
///
/// When marking due grants expired or revoking affected user sessions fails.
pub async fn sweep_expired(db: &PgPool) -> Result<usize, ModelError> {
    let expired = attribute_grants::Model::expire_due(db).await?;
    if expired.is_empty() {
        return Ok(0);
    }

    let user_pids: BTreeSet<uuid::Uuid> = expired.iter().map(|g| g.user_pid).collect();
    for pid in user_pids {
        sessions::Model::revoke_all_for_user(db, pid).await?;
    }

    for grant in &expired {
        let email = users::Model::find_by_pid(db, &grant.user_pid.to_string())
            .await
            .ok()
            .map(|u| u.email);
        let meta = AttributeAssignmentMeta {
            approver: Some(&grant.approver),
            reason: Some(&grant.reason),
            expires_at: Some(grant.expires_at),
        };
        AuthEvent::record_attribute_assignment_with_meta_best_effort(
            db,
            email.as_deref(),
            grant.user_pid,
            "expire",
            Some(&grant.attr_key),
            "system",
            &meta,
            None,
        )
        .await;
    }

    Ok(expired.len())
}

async fn run(db: PgPool, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        ticker.tick().await;
        match sweep_expired(&db).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "expired time-bound attribute grants"),
            Err(error) => tracing::error!(%error, "attribute grant expiry sweep failed"),
        }
    }
}

/// Start the background attribute-grant expiry sweeper.
///
/// # Errors
///
/// When [`SWEEP_INTERVAL_ENV`] is set to an invalid value.
pub fn spawn(db: PgPool) -> axa::Result<()> {
    let raw = std::env::var(SWEEP_INTERVAL_ENV).ok();
    let secs = sweep_interval_secs(raw.as_deref()).map_err(|msg| axa::Error::string(&msg))?;
    tokio::spawn(run(db, Duration::from_secs(secs)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_interval_defaults_to_thirty_seconds_and_rejects_bad_values() {
        assert_eq!(sweep_interval_secs(None), Ok(30));
        assert_eq!(sweep_interval_secs(Some("  ")), Ok(30));
        assert_eq!(sweep_interval_secs(Some("5")), Ok(5));
        for bad in ["0", "-1", "fast", "1.5"] {
            assert!(sweep_interval_secs(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
