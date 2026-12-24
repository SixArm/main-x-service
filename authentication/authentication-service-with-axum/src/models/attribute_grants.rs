//! Time-bound ABAC attribute grants (`NW-4`, NWS-H3).
//!
//! Stores temporary privilege elevations (for example `access=admin` for
//! 2 hours) with a mandatory `approver`, `reason`, and `expires_at`
//! ceiling. Permanent baseline attributes live on `users.attributes`;
//! effective attributes merge active rows from `attribute_grants` on top
//! of `users.attributes` and clamp session/token lifetimes to the earliest
//! active grant expiry.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, FixedOffset, offset::Local};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use super::{ModelError, ModelResult, users};

/// Environment variable requiring time-bound expiry (and approver +
/// reason) for `access=admin` assignments (`false` by default).
pub const REQUIRE_EXPIRY_ENV: &str = "AUTH_ADMIN_REQUIRE_EXPIRY";

/// Optional environment variable capping the TTL (in positive seconds) of
/// any created time-bound attribute grant.
pub const MAX_GRANT_TTL_ENV: &str = "AUTH_ADMIN_MAX_GRANT_TTL_SECS";

/// Maximum accepted character length for `approver`.
const MAX_APPROVER_LEN: usize = 256;
/// Maximum accepted character length for `reason`.
const MAX_REASON_LEN: usize = 512;

/// One row from `attribute_grants`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    /// Row creation time.
    pub created_at: DateTime<FixedOffset>,
    /// Last update time.
    pub updated_at: DateTime<FixedOffset>,
    /// Internal primary key.
    pub id: i64,
    /// Target user's public id (`users.pid`).
    pub user_pid: Uuid,
    /// Attribute key granted (for example `"access"`).
    pub attr_key: String,
    /// Attribute values granted, stored as a JSON string array.
    pub attr_values: serde_json::Value,
    /// Hard UTC timestamp at which this grant expires.
    pub expires_at: DateTime<FixedOffset>,
    /// Identity or reference of the customer/operator who approved this grant.
    pub approver: String,
    /// Justification / ticket reference recorded at grant creation.
    pub reason: String,
    /// Actor who recorded the grant (`pid:<uuid>` or `cli`).
    pub granted_by: String,
    /// Explicit early revocation timestamp, if revoked.
    pub revoked_at: Option<DateTime<FixedOffset>>,
    /// Automatic expiry sweep timestamp, if swept.
    pub expired_at: Option<DateTime<FixedOffset>>,
}

impl Model {
    /// Extract the string values stored in `attr_values`. Non-string items
    /// are ignored for forward-compatibility, matching `users::attributes_map`.
    #[must_use]
    pub fn values(&self) -> Vec<String> {
        self.attr_values.as_array().map_or_default(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
    }

    /// True if this grant is active at `now` (neither revoked nor swept,
    /// and `expires_at > now`).
    #[must_use]
    pub fn is_active_at(&self, now: DateTime<FixedOffset>) -> bool {
        self.revoked_at.is_none() && self.expired_at.is_none() && self.expires_at > now
    }

    /// Persist a new time-bound attribute grant row.
    ///
    /// # Errors
    ///
    /// When the insert fails.
    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        user_pid: Uuid,
        attr_key: &str,
        attr_values: &[String],
        expires_at: DateTime<FixedOffset>,
        approver: &str,
        reason: &str,
        granted_by: &str,
    ) -> ModelResult<Self> {
        let mut conn = db.into().acquire().await?;
        let attr_values_json = serde_json::Value::Array(
            attr_values
                .iter()
                .map(|v| serde_json::Value::String(v.clone()))
                .collect(),
        );
        let row = sqlx::query_as!(
            Self,
            r#"INSERT INTO attribute_grants
                   (user_pid, attr_key, attr_values, expires_at, approver, reason, granted_by)
               VALUES ($1, $2, $3, $4, $5, $6, $7)
               RETURNING created_at AS "created_at: _", updated_at AS "updated_at: _",
                         id, user_pid, attr_key, attr_values,
                         expires_at AS "expires_at: _", approver, reason, granted_by,
                         revoked_at AS "revoked_at: _", expired_at AS "expired_at: _""#,
            user_pid,
            attr_key,
            attr_values_json,
            expires_at,
            approver,
            reason,
            granted_by,
        )
        .fetch_one(&mut *conn)
        .await?;
        Ok(row)
    }

    /// Return every currently active grant for `user_pid`, ordered earliest
    /// expiry first.
    ///
    /// # Errors
    ///
    /// When the query fails.
    pub async fn active_for_user(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        user_pid: Uuid,
    ) -> ModelResult<Vec<Self>> {
        let mut conn = db.into().acquire().await?;
        let rows = sqlx::query_as!(
            Self,
            r#"SELECT created_at AS "created_at: _", updated_at AS "updated_at: _",
                      id, user_pid, attr_key, attr_values,
                      expires_at AS "expires_at: _", approver, reason, granted_by,
                      revoked_at AS "revoked_at: _", expired_at AS "expired_at: _"
               FROM attribute_grants
               WHERE user_pid = $1
                 AND revoked_at IS NULL
                 AND expired_at IS NULL
                 AND expires_at > now()
               ORDER BY expires_at ASC, id ASC"#,
            user_pid,
        )
        .fetch_all(&mut *conn)
        .await?;
        Ok(rows)
    }

    /// Revoke one active grant belonging to `user_pid`. Returns
    /// [`ModelError::EntityNotFound`] if the grant does not exist or is
    /// already inactive.
    ///
    /// # Errors
    ///
    /// When no matching active grant exists or the query fails.
    pub async fn revoke_by_id(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        id: i64,
        user_pid: Uuid,
    ) -> ModelResult<Self> {
        let mut conn = db.into().acquire().await?;
        let row = sqlx::query_as!(
            Self,
            r#"UPDATE attribute_grants
               SET revoked_at = now(), updated_at = now()
               WHERE id = $1
                 AND user_pid = $2
                 AND revoked_at IS NULL
                 AND expired_at IS NULL
               RETURNING created_at AS "created_at: _", updated_at AS "updated_at: _",
                         id, user_pid, attr_key, attr_values,
                         expires_at AS "expires_at: _", approver, reason, granted_by,
                         revoked_at AS "revoked_at: _", expired_at AS "expired_at: _""#,
            id,
            user_pid,
        )
        .fetch_optional(&mut *conn)
        .await?;
        row.ok_or(ModelError::EntityNotFound)
    }

    /// Revoke every active grant for `user_pid` targeting `attr_key`.
    ///
    /// # Errors
    ///
    /// When the update fails.
    pub async fn revoke_key_for_user(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        user_pid: Uuid,
        attr_key: &str,
    ) -> ModelResult<Vec<Self>> {
        let mut conn = db.into().acquire().await?;
        let rows = sqlx::query_as!(
            Self,
            r#"UPDATE attribute_grants
               SET revoked_at = now(), updated_at = now()
               WHERE user_pid = $1
                 AND attr_key = $2
                 AND revoked_at IS NULL
                 AND expired_at IS NULL
               RETURNING created_at AS "created_at: _", updated_at AS "updated_at: _",
                         id, user_pid, attr_key, attr_values,
                         expires_at AS "expires_at: _", approver, reason, granted_by,
                         revoked_at AS "revoked_at: _", expired_at AS "expired_at: _""#,
            user_pid,
            attr_key,
        )
        .fetch_all(&mut *conn)
        .await?;
        Ok(rows)
    }

    /// Revoke every active grant for `user_pid`.
    ///
    /// # Errors
    ///
    /// When the update fails.
    pub async fn revoke_all_for_user(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        user_pid: Uuid,
    ) -> ModelResult<Vec<Self>> {
        let mut conn = db.into().acquire().await?;
        let rows = sqlx::query_as!(
            Self,
            r#"UPDATE attribute_grants
               SET revoked_at = now(), updated_at = now()
               WHERE user_pid = $1
                 AND revoked_at IS NULL
                 AND expired_at IS NULL
               RETURNING created_at AS "created_at: _", updated_at AS "updated_at: _",
                         id, user_pid, attr_key, attr_values,
                         expires_at AS "expires_at: _", approver, reason, granted_by,
                         revoked_at AS "revoked_at: _", expired_at AS "expired_at: _""#,
            user_pid,
        )
        .fetch_all(&mut *conn)
        .await?;
        Ok(rows)
    }

    /// GDPR erasure: take the subject's email, and in their own rows their
    /// name, out of the free text of every grant, past ones included
    /// ([`users::TOMBSTONE_NAME`] stands in its place).
    ///
    /// # Errors
    ///
    /// When an update fails.
    pub async fn scrub_subject(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        user_pid: Uuid,
        email: &str,
        name: &str,
    ) -> ModelResult<()> {
        let mut conn = db.into().acquire().await?;
        for (whose, pattern) in super::erasure_patterns(user_pid, email, name) {
            sqlx::query!(
                "UPDATE attribute_grants
                 SET approver = regexp_replace(approver, $2, $3, 'gi'),
                     reason = regexp_replace(reason, $2, $3, 'gi')
                 WHERE ($1::uuid IS NULL OR user_pid = $1)
                   AND (approver ~* $2 OR reason ~* $2)",
                whose,
                pattern,
                users::TOMBSTONE_NAME,
            )
            .execute(&mut *conn)
            .await?;
        }
        Ok(())
    }

    /// Atomically mark every overdue unrevoked grant as expired and return
    /// the newly expired rows.
    ///
    /// # Errors
    ///
    /// When the update fails.
    pub async fn expire_due(db: &PgPool) -> ModelResult<Vec<Self>> {
        let rows = sqlx::query_as!(
            Self,
            r#"UPDATE attribute_grants
               SET expired_at = now(), updated_at = now()
               WHERE revoked_at IS NULL
                 AND expired_at IS NULL
                 AND expires_at <= now()
               RETURNING created_at AS "created_at: _", updated_at AS "updated_at: _",
                         id, user_pid, attr_key, attr_values,
                         expires_at AS "expires_at: _", approver, reason, granted_by,
                         revoked_at AS "revoked_at: _", expired_at AS "expired_at: _""#,
        )
        .fetch_all(db)
        .await?;
        Ok(rows)
    }

    /// Compute `(effective_attrs, earliest_grant_expiry, active_grants)` for
    /// `user`, merging active rows from `attribute_grants` onto
    /// `user.attrs()`.
    ///
    /// # Errors
    ///
    /// When querying `attribute_grants` fails.
    pub async fn effective_attrs_for_user(
        db: impl Into<axa::postgres_sqlx::Db<'_>>,
        user: &users::Model,
    ) -> ModelResult<(
        BTreeMap<String, Vec<String>>,
        Option<DateTime<FixedOffset>>,
        Vec<Self>,
    )> {
        let grants = Self::active_for_user(db, user.pid).await?;
        let now = Local::now().fixed_offset();
        let effective = merge_effective_attributes(user.attrs(), &grants, now);
        let ceiling = earliest_active_expiry(&grants, now);
        Ok((effective, ceiling, grants))
    }
}

/// Parse `AUTH_ADMIN_REQUIRE_EXPIRY` (`true`/`1`/`yes`/`on` vs
/// `false`/`0`/`no`/`off` or unset ⇒ `false`).
///
/// # Errors
///
/// Returns an operator-facing message on an unrecognised value.
pub fn parse_require_expiry(raw: Option<&str>) -> Result<bool, String> {
    let raw = raw.map_or("", str::trim);
    if raw.is_empty() {
        return Ok(false);
    }
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        other => Err(format!(
            "{REQUIRE_EXPIRY_ENV} must be a boolean (true/false), not {other:?}"
        )),
    }
}

/// Read `AUTH_ADMIN_REQUIRE_EXPIRY` from the process environment.
///
/// # Errors
///
/// When the variable is set to a non-boolean value.
pub fn require_expiry_from_env() -> Result<bool, String> {
    let raw = std::env::var(REQUIRE_EXPIRY_ENV).ok();
    parse_require_expiry(raw.as_deref())
}

/// Parse `AUTH_ADMIN_MAX_GRANT_TTL_SECS` (optional positive integer seconds).
///
/// # Errors
///
/// When non-empty and not a strictly positive `i64`.
pub fn parse_max_grant_ttl_secs(raw: Option<&str>) -> Result<Option<i64>, String> {
    let raw = raw.map_or("", str::trim);
    if raw.is_empty() {
        return Ok(None);
    }
    match raw.parse::<i64>() {
        Ok(secs) if secs > 0 => Ok(Some(secs)),
        _ => Err(format!(
            "{MAX_GRANT_TTL_ENV} must be a positive integer number of seconds, not {raw:?}"
        )),
    }
}

/// Read `AUTH_ADMIN_MAX_GRANT_TTL_SECS` from the process environment.
///
/// # Errors
///
/// When the variable is set to an invalid value.
pub fn max_grant_ttl_from_env() -> Result<Option<i64>, String> {
    let raw = std::env::var(MAX_GRANT_TTL_ENV).ok();
    parse_max_grant_ttl_secs(raw.as_deref())
}

/// Validate both NW-4 environment policy settings at startup (`Command::Start`).
///
/// # Errors
///
/// When either `AUTH_ADMIN_REQUIRE_EXPIRY` or `AUTH_ADMIN_MAX_GRANT_TTL_SECS`
/// is malformed.
pub fn ensure_policy_from_env() -> Result<(), String> {
    let _ = require_expiry_from_env()?;
    let _ = max_grant_ttl_from_env()?;
    Ok(())
}

/// Parse a relative grant duration like `"30s"`, `"15m"`, `"2h"`, `"1d"` into
/// positive seconds.
///
/// # Errors
///
/// When empty, non-positive, overflowing `i64`, or missing a supported unit
/// (`s`, `m`, `h`, `d`).
pub fn parse_duration_secs(raw: &str) -> Result<i64, String> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 {
        return Err(format!(
            "invalid duration `{raw}`: expected `<positive-int><s|m|h|d>`, e.g. `2h`"
        ));
    }
    let mut chars = trimmed.chars();
    let unit = chars
        .next_back()
        .map(|c| c.to_ascii_lowercase())
        .ok_or_else(|| format!("invalid duration `{raw}`"))?;
    let amount_str = chars.as_str();
    if !amount_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "invalid duration `{raw}`: expected digits followed by s, m, h, or d"
        ));
    }
    let amount = amount_str
        .parse::<i64>()
        .map_err(|_| format!("duration `{raw}` is out of range"))?;
    if amount <= 0 {
        return Err(format!("duration `{raw}` must be greater than zero"));
    }
    let factor: i64 = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3_600,
        'd' => 86_400,
        _ => {
            return Err(format!(
                "invalid duration unit `{unit}` in `{raw}`: expected s, m, h, or d"
            ));
        }
    };
    amount
        .checked_mul(factor)
        .ok_or_else(|| format!("duration `{raw}` overflows maximum supported TTL"))
}

/// `secs` after `now`, or `None` when no date can hold it.
fn seconds_after(now: DateTime<FixedOffset>, secs: i64) -> Option<DateTime<FixedOffset>> {
    now.checked_add_signed(Duration::try_seconds(secs)?)
}

/// Resolve grant expiration from mutually exclusive `expires_in` or
/// `expires_at` (RFC 3339), rejecting past timestamps and anything above
/// `max_ttl_secs` when configured.
///
/// # Errors
///
/// When neither or both are supplied, the value fails to parse, is not in the
/// future relative to `now`, is beyond the last date that can be represented,
/// or exceeds `max_ttl_secs`.
pub fn resolve_expiry(
    now: DateTime<FixedOffset>,
    expires_in: Option<&str>,
    expires_at: Option<&str>,
    max_ttl_secs: Option<i64>,
) -> Result<DateTime<FixedOffset>, String> {
    let expires_in = expires_in.map(str::trim).filter(|s| !s.is_empty());
    let expires_at = expires_at.map(str::trim).filter(|s| !s.is_empty());

    let resolved = match (expires_in, expires_at) {
        (Some(_), Some(_)) => {
            return Err("provide either `expires_in` or `expires_at`, not both".to_string());
        }
        (None, None) => {
            return Err("an expiry is required (`expires_in` or `expires_at`)".to_string());
        }
        (Some(dur), None) => {
            let secs = parse_duration_secs(dur)?;
            seconds_after(now, secs)
                .ok_or_else(|| format!("duration `{dur}` is beyond the last supported date"))?
        }
        (None, Some(ts)) => DateTime::parse_from_rfc3339(ts)
            .map_err(|e| format!("invalid `expires_at` timestamp `{ts}`: {e}"))?,
    };

    if resolved <= now {
        return Err("grant expiry must be in the future".to_string());
    }
    if let Some(max_secs) = max_ttl_secs
        && seconds_after(now, max_secs).is_some_and(|latest| resolved > latest)
    {
        return Err(format!(
            "grant expiry exceeds configured maximum TTL of {max_secs}s ({MAX_GRANT_TTL_ENV})"
        ));
    }
    Ok(resolved)
}

/// Validate a non-empty `approver` string (`<= 256` chars, no control chars).
///
/// # Errors
///
/// When empty, too long, or containing ASCII control characters.
pub fn validate_approver(raw: &str) -> Result<String, String> {
    validate_audit_text("approver", raw, MAX_APPROVER_LEN)
}

/// Validate a non-empty `reason` string (`<= 512` chars, no control chars).
///
/// # Errors
///
/// When empty, too long, or containing ASCII control characters.
pub fn validate_reason(raw: &str) -> Result<String, String> {
    validate_audit_text("reason", raw, MAX_REASON_LEN)
}

fn validate_audit_text(field: &str, raw: &str, max_len: usize) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("`{field}` must not be empty"));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("`{field}` must be at most {max_len} characters"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!("`{field}` must not contain control characters"));
    }
    Ok(trimmed.to_string())
}

/// True when `attrs` grants `access=admin`.
#[must_use]
pub fn contains_admin_grant(attrs: &BTreeMap<String, Vec<String>>) -> bool {
    attrs
        .get("access")
        .is_some_and(|values| values.iter().any(|v| v == "admin"))
}

/// Overlay active `grants` (as of `now`) onto a user's permanent `base`
/// attribute map, preserving insertion order and de-duplicating values per key.
#[must_use]
pub fn merge_effective_attributes(
    mut base: BTreeMap<String, Vec<String>>,
    grants: &[Model],
    now: DateTime<FixedOffset>,
) -> BTreeMap<String, Vec<String>> {
    for grant in grants {
        if !grant.is_active_at(now) {
            continue;
        }
        let values = grant.values();
        if values.is_empty() {
            continue;
        }
        let entry = base.entry(grant.attr_key.clone()).or_default();
        for value in values {
            if !entry.contains(&value) {
                entry.push(value);
            }
        }
    }
    base
}

/// Return the earliest expiration among active grants at `now`, if any.
#[must_use]
pub fn earliest_active_expiry(
    grants: &[Model],
    now: DateTime<FixedOffset>,
) -> Option<DateTime<FixedOffset>> {
    grants
        .iter()
        .filter(|g| g.is_active_at(now))
        .map(|g| g.expires_at)
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(year: i32, month: u32, day: u32, hour: u32, min: u32) -> DateTime<FixedOffset> {
        FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(year, month, day, hour, min, 0)
            .unwrap()
    }

    fn grant_at(key: &str, values: &[&str], expires_at: DateTime<FixedOffset>) -> Model {
        let now = utc(2026, 12, 2, 10, 0);
        Model {
            created_at: now,
            updated_at: now,
            id: 1,
            user_pid: Uuid::nil(),
            attr_key: key.to_string(),
            attr_values: serde_json::json!(values),
            expires_at,
            approver: "alice.approver@nhs.example".to_string(),
            reason: "INC-1042".to_string(),
            granted_by: "cli".to_string(),
            revoked_at: None,
            expired_at: None,
        }
    }

    #[test]
    fn parse_duration_secs_handles_units_and_rejects_bad_inputs() {
        assert_eq!(parse_duration_secs("30s"), Ok(30));
        assert_eq!(parse_duration_secs("15m"), Ok(900));
        assert_eq!(parse_duration_secs(" 2H "), Ok(7_200));
        assert_eq!(parse_duration_secs("1d"), Ok(86_400));

        for bad in ["", "0h", "-1h", "2w", "hours", "2", "1.5h", "2m "] {
            let trimmed_bad = if bad == "2m " { continue } else { bad };
            assert!(parse_duration_secs(trimmed_bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse_duration_secs("2m "), Ok(120));
    }

    /// A unit that is not one byte long is refused, not sliced through.
    #[test]
    fn parse_duration_secs_refuses_a_multibyte_unit() {
        for bad in ["2é", "é", "2時", "é2h", "２h"] {
            assert!(parse_duration_secs(bad).is_err(), "{bad:?}");
        }
    }

    /// An expiry beyond the last representable date is refused, whichever
    /// limit it passes, and an unreachable TTL cap refuses nothing.
    #[test]
    fn resolve_expiry_refuses_an_unrepresentable_date() {
        let now = utc(2026, 12, 2, 12, 0);
        for bad in ["9000000000000000s", "9223372036854775807s", "100000000000d"] {
            assert!(resolve_expiry(now, Some(bad), None, None).is_err(), "{bad}");
            assert!(
                resolve_expiry(now, Some(bad), None, Some(3_600)).is_err(),
                "{bad} with a cap"
            );
        }
        assert_eq!(
            resolve_expiry(now, Some("2h"), None, Some(i64::MAX)),
            Ok(utc(2026, 12, 2, 14, 0))
        );
    }

    #[test]
    fn resolve_expiry_enforces_exclusive_future_and_max_ttl() {
        let now = utc(2026, 12, 2, 12, 0);
        let two_hours = resolve_expiry(now, Some("2h"), None, Some(14_400)).unwrap();
        assert_eq!(two_hours, utc(2026, 12, 2, 14, 0));

        let exact = resolve_expiry(now, None, Some("2026-12-02T13:30:00Z"), Some(14_400)).unwrap();
        assert_eq!(exact, utc(2026, 12, 2, 13, 30));

        // Exceeds cap.
        assert!(resolve_expiry(now, Some("5h"), None, Some(14_400)).is_err());
        assert!(resolve_expiry(now, None, Some("2026-12-02T17:00:00Z"), Some(14_400)).is_err());

        // Past or present timestamp rejected.
        assert!(resolve_expiry(now, None, Some("2026-12-02T12:00:00Z"), None).is_err());
        assert!(resolve_expiry(now, None, Some("2026-12-02T11:59:00Z"), None).is_err());

        // Both or neither rejected.
        assert!(resolve_expiry(now, None, None, None).is_err());
        assert!(resolve_expiry(now, Some("1h"), Some("2026-12-02T13:00:00Z"), None).is_err());
    }

    #[test]
    fn validate_approver_and_reason_reject_empty_long_and_control_chars() {
        assert_eq!(
            validate_approver("  siro@nhs.wales "),
            Ok("siro@nhs.wales".to_string())
        );
        assert!(validate_approver("   ").is_err());
        assert!(validate_approver("alice\nbob").is_err());
        assert!(validate_approver(&"a".repeat(257)).is_err());

        assert_eq!(
            validate_reason("CHG-123 emergency patch"),
            Ok("CHG-123 emergency patch".to_string())
        );
        assert!(validate_reason("").is_err());
        assert!(validate_reason("line1\r\nline2").is_err());
        assert!(validate_reason(&"r".repeat(513)).is_err());
    }

    #[test]
    fn parse_policy_env_helpers_accept_defaults_and_reject_invalid() {
        assert_eq!(parse_require_expiry(None), Ok(false));
        assert_eq!(parse_require_expiry(Some("")), Ok(false));
        assert_eq!(parse_require_expiry(Some("true")), Ok(true));
        assert_eq!(parse_require_expiry(Some("FALSE")), Ok(false));
        assert!(parse_require_expiry(Some("maybe")).is_err());

        assert_eq!(parse_max_grant_ttl_secs(None), Ok(None));
        assert_eq!(parse_max_grant_ttl_secs(Some(" 3600 ")), Ok(Some(3600)));
        assert!(parse_max_grant_ttl_secs(Some("0")).is_err());
        assert!(parse_max_grant_ttl_secs(Some("-10")).is_err());
        assert!(parse_max_grant_ttl_secs(Some("1h")).is_err());
    }

    #[test]
    fn merge_effective_attributes_and_ceiling_respect_active_status_and_expiry() {
        let now = utc(2026, 12, 2, 12, 0);
        let mut base = BTreeMap::new();
        base.insert("access".to_string(), vec!["read".to_string()]);

        let active_early = grant_at("access", &["admin", "read"], utc(2026, 12, 2, 13, 0));
        let active_later = grant_at("dept", &["hr"], utc(2026, 12, 2, 14, 0));
        let mut revoked = grant_at("access", &["superuser"], utc(2026, 12, 2, 12, 30));
        revoked.revoked_at = Some(utc(2026, 12, 2, 11, 55));
        let expired = grant_at("dept", &["payroll"], utc(2026, 12, 2, 12, 0));

        let grants = vec![active_early, active_later, revoked, expired];
        let merged = merge_effective_attributes(base, &grants, now);
        assert_eq!(
            merged["access"],
            vec!["read".to_string(), "admin".to_string()]
        );
        assert_eq!(merged["dept"], vec!["hr".to_string()]);
        assert!(contains_admin_grant(&merged));
        assert_eq!(
            earliest_active_expiry(&grants, now),
            Some(utc(2026, 12, 2, 13, 0))
        );
    }
}
