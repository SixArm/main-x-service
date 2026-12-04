//! Admin HTTP surface — **ABAC attribute assignment over HTTP**.
//!
//! The operator counterpart to the `user_attributes` CLI task (per
//! [`agents/share/authorization-attributes.md`] §6): assign / inspect a
//! user's `users.attributes` and time-bound `attribute_grants` (`NW-4`)
//! from an authenticated admin caller.
//!
//! | Method | Path | Purpose |
//! |---|---|---|
//! | `GET` | `/api/auth/admin/users/{pid}/attributes` | The user's effective attribute map and active grants. |
//! | `PUT` | `/api/auth/admin/users/{pid}/attributes` | **Replace** permanent attributes (`{ "attributes": ..., "approver"?, "reason"? }`). |
//! | `POST` | `/api/auth/admin/users/{pid}/attribute-grants` | Grant a time-bound attribute (`expires_in` or `expires_at`, `approver`, `reason`). |
//! | `DELETE` | `/api/auth/admin/users/{pid}/attribute-grants/{grant_id}` | Revoke an active time-bound grant early. |
//!
//! **Authorization.** The caller presents a valid PASETO bearer
//! ([`AuthUser`]) whose own attributes include `access=admin` — the
//! bootstrap admin is assigned via the CLI task (DB access only), after
//! which admins manage others over HTTP. A missing/invalid token is
//! `401` (the extractor); a valid non-admin token is `403`. Revocation
//! honours the family's short-token window (~5 min), same as the peer
//! services — this endpoint trusts the offline-verifiable token, it does
//! not re-check the session.
//!
//! **Validation.** Keys and values are validated exactly as the CLI task
//! validates them (short lowercase tokens; the reserved pseudo-attributes
//! `sub`/`email`/`entity` refused; no empty value lists) — a bad body is
//! `422`. Every successful change writes an `attributes_assigned`
//! `auth_events` audit row whose actor is the admin's `pid:<uuid>`.
//!
//! [`agents/share/authorization-attributes.md`]:
//!     ../../../agents/share/authorization-attributes.md

use axa::extract::{Json, Path};
use std::collections::BTreeMap;

use axa::client::ClientAddr;
use axa::error::ErrorDetail;
use axa::prelude::*;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};

use crate::{
    auth::{AuthUser, Claims},
    models::{
        attribute_grants,
        auth_events::{AttributeAssignmentMeta, Model as AuthEvent},
        sessions, users,
    },
    tasks::attributes::{validate_key, validate_value},
};

/// Active time-bound grant summary returned by the admin endpoints.
#[derive(Debug, Serialize)]
struct AttributeGrantView {
    /// Internal grant id (passed to `DELETE .../attribute-grants/{grant_id}`).
    id: i64,
    /// Attribute key granted.
    key: String,
    /// Attribute values granted.
    values: Vec<String>,
    /// Hard UTC expiration timestamp (RFC 3339).
    expires_at: String,
    /// Recorded approver identity/reference.
    approver: String,
    /// Recorded justification / ticket reference.
    reason: String,
    /// Actor who created the grant (`pid:<uuid>` or `cli`).
    granted_by: String,
    /// Creation timestamp (RFC 3339).
    created_at: String,
}

impl AttributeGrantView {
    fn from_model(model: &attribute_grants::Model) -> Self {
        Self {
            id: model.id,
            key: model.attr_key.clone(),
            values: model.values(),
            expires_at: model.expires_at.to_rfc3339(),
            approver: model.approver.clone(),
            reason: model.reason.clone(),
            granted_by: model.granted_by.clone(),
            created_at: model.created_at.to_rfc3339(),
        }
    }
}

/// Response body for attribute inspection / replacement / revocation:
/// the user's public id, email, effective ABAC attribute map, and active
/// time-bound grants.
#[derive(Debug, Serialize)]
struct AttributesResponse {
    /// The user's public id (`pid`).
    pid: String,
    /// The user's email.
    email: String,
    /// Effective ABAC subject-attribute map (`users.attributes` + active grants).
    attributes: BTreeMap<String, Vec<String>>,
    /// Active time-bound grants currently in effect for this user.
    grants: Vec<AttributeGrantView>,
}

impl AttributesResponse {
    fn new(
        user: &users::Model,
        attributes: BTreeMap<String, Vec<String>>,
        grants: &[attribute_grants::Model],
    ) -> Self {
        Self {
            pid: user.pid.to_string(),
            email: user.email.clone(),
            attributes,
            grants: grants.iter().map(AttributeGrantView::from_model).collect(),
        }
    }
}

/// Request body for `PUT …/attributes`: the full replacement map plus
/// optional governance metadata (`approver`, `reason`).
#[derive(Debug, Deserialize)]
struct ReplaceAttributesBody {
    /// The complete permanent attribute map to store (replaces `users.attributes`).
    attributes: BTreeMap<String, Vec<String>>,
    /// Optional approver recorded on the audit event.
    #[serde(default)]
    approver: Option<String>,
    /// Optional reason / ticket recorded on the audit event.
    #[serde(default)]
    reason: Option<String>,
}

/// Request body for `POST …/attribute-grants`: creates one time-bound
/// attribute grant with mandatory `approver`, `reason`, and expiry.
#[derive(Debug, Deserialize)]
struct CreateAttributeGrantBody {
    /// Attribute key to grant (e.g. `"access"`).
    key: String,
    /// Attribute values to grant (non-empty list, e.g. `["admin"]`).
    values: Vec<String>,
    /// Relative duration such as `"2h"` or `"30m"` (mutually exclusive with `expires_at`).
    #[serde(default)]
    expires_in: Option<String>,
    /// Explicit RFC 3339 expiry timestamp (mutually exclusive with `expires_in`).
    #[serde(default)]
    expires_at: Option<String>,
    /// Who approved this temporary privilege elevation.
    approver: String,
    /// Justification / ticket reference.
    reason: String,
}

/// Response body for `POST …/attribute-grants` (`201 Created`).
#[derive(Debug, Serialize)]
struct CreateAttributeGrantResponse {
    /// The newly created grant.
    grant: AttributeGrantView,
    /// The target user's public id (`pid`).
    pid: String,
    /// The target user's email.
    email: String,
    /// Updated effective attribute map (`users.attributes` + active grants).
    attributes: BTreeMap<String, Vec<String>>,
    /// Active time-bound grants currently in effect for this user.
    grants: Vec<AttributeGrantView>,
}

/// `403 Forbidden` unless the caller carries `access=admin`.
fn require_admin(claims: &Claims) -> Result<()> {
    let is_admin = claims
        .attrs
        .get("access")
        .is_some_and(|values| values.iter().any(|v| v == "admin"));
    if is_admin {
        Ok(())
    } else {
        Err(Error::CustomError(
            StatusCode::FORBIDDEN,
            ErrorDetail::new(
                "forbidden",
                "admin attribute required (access=admin) to assign attributes",
            ),
        ))
    }
}

/// Map a validation message to a `422 Unprocessable Entity`.
fn unprocessable(message: impl Into<String>) -> Error {
    Error::CustomError(
        StatusCode::UNPROCESSABLE_ENTITY,
        ErrorDetail::new("unprocessable_entity", message.into()),
    )
}

/// Validate one key + value list against format and attribute vocabulary.
fn validate_key_values(key: &str, values: &[String]) -> Result<()> {
    validate_key(key).map_err(unprocessable)?;
    if values.is_empty() {
        return Err(unprocessable(format!(
            "attribute `{key}` has no values; omit the key to remove it"
        )));
    }
    for value in values {
        validate_value(value).map_err(unprocessable)?;
    }
    crate::tasks::attributes::vocabulary()
        .check(key, values)
        .map_err(unprocessable)?;
    Ok(())
}

/// Validate a submitted attribute map with the same rules as the CLI
/// task: every key is a short lowercase token and not a reserved
/// pseudo-attribute; every value is a short lowercase token; no key may
/// map to an empty value list (omit the key to remove it).
fn validate_map(map: &BTreeMap<String, Vec<String>>) -> Result<()> {
    for (key, values) in map {
        validate_key_values(key, values)?;
    }
    Ok(())
}

/// Validate `PUT .../attributes` body, enforcing `AUTH_ADMIN_REQUIRE_EXPIRY`
/// on permanent `access=admin` assignments.
fn validate_replace_body(
    body: &ReplaceAttributesBody,
    require_expiry: bool,
) -> Result<(Option<String>, Option<String>)> {
    validate_map(&body.attributes)?;
    if require_expiry && attribute_grants::contains_admin_grant(&body.attributes) {
        return Err(unprocessable(
            "standing access=admin assignments are disabled (AUTH_ADMIN_REQUIRE_EXPIRY=true); use POST /api/auth/admin/users/{pid}/attribute-grants with expires_in/expires_at, approver, and reason",
        ));
    }
    let approver = body
        .approver
        .as_deref()
        .map(attribute_grants::validate_approver)
        .transpose()
        .map_err(unprocessable)?;
    let reason = body
        .reason
        .as_deref()
        .map(attribute_grants::validate_reason)
        .transpose()
        .map_err(unprocessable)?;
    Ok((approver, reason))
}

/// Validate `POST .../attribute-grants` body and resolve expiry against the
/// configured maximum grant TTL cap.
fn validate_grant_body(
    body: &CreateAttributeGrantBody,
    now: chrono::DateTime<chrono::FixedOffset>,
    max_ttl_secs: Option<i64>,
) -> Result<(String, String, chrono::DateTime<chrono::FixedOffset>)> {
    validate_key_values(&body.key, &body.values)?;
    let approver = attribute_grants::validate_approver(&body.approver).map_err(unprocessable)?;
    let reason = attribute_grants::validate_reason(&body.reason).map_err(unprocessable)?;
    let expires_at = attribute_grants::resolve_expiry(
        now,
        body.expires_in.as_deref(),
        body.expires_at.as_deref(),
        max_ttl_secs,
    )
    .map_err(unprocessable)?;
    Ok((approver, reason, expires_at))
}

/// `GET /api/auth/admin/users/{pid}/attributes` — the user's current
/// effective ABAC attribute map and active time-bound grants. `403` unless
/// the caller is an admin; `404` for an unknown or GDPR-erased user.
/// Writes an `attributes_viewed` audit row (actor = the admin's pid).
#[debug_handler]
async fn show_attributes(
    auth: AuthUser,
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    ClientAddr(client): ClientAddr,
) -> Result<Response> {
    let AuthUser(claims) = auth;
    require_admin(&claims)?;
    let user = users::Model::find_active_by_pid(&ctx.db, &pid)
        .await
        .map_err(|_| Error::NotFound)?;
    let (effective, _, grants) =
        attribute_grants::Model::effective_attrs_for_user(&ctx.db, &user).await?;
    AuthEvent::record_attribute_view_best_effort(
        &ctx.db,
        Some(&user.email),
        user.pid,
        &format!("pid:{}", claims.sub),
        client.map(|address| address.to_string()).as_deref(),
    )
    .await;
    format::json(AttributesResponse::new(&user, effective, &grants))
}

/// `PUT /api/auth/admin/users/{pid}/attributes` — **replace** the user's
/// permanent ABAC attribute map. `403` unless the caller is an admin; `422`
/// on an invalid body or standing `access=admin` when
/// `AUTH_ADMIN_REQUIRE_EXPIRY=true`; `404` for an unknown or GDPR-erased
/// user. Writes an `attributes_assigned` audit row (actor = the admin's pid).
#[debug_handler]
async fn replace_attributes(
    auth: AuthUser,
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    ClientAddr(client): ClientAddr,
    Json(body): Json<ReplaceAttributesBody>,
) -> Result<Response> {
    let AuthUser(claims) = auth;
    require_admin(&claims)?;
    let require_expiry =
        attribute_grants::require_expiry_from_env().map_err(|e| Error::string(&e))?;
    let (approver, reason) = validate_replace_body(&body, require_expiry)?;

    let user = users::Model::find_active_by_pid(&ctx.db, &pid)
        .await
        .map_err(|_| Error::NotFound)?;
    let target_pid = user.pid;
    let target_email = user.email.clone();
    let updated = user
        .set_attributes(&ctx.db, users::attributes_to_value(&body.attributes))
        .await?;
    if body.attributes.is_empty() {
        attribute_grants::Model::revoke_all_for_user(&ctx.db, target_pid).await?;
    }
    // SEC-A8: revoke the user's sessions so the attribute change takes
    // effect now — the next login copies the new attributes into a fresh
    // session.
    sessions::Model::revoke_all_for_user(&ctx.db, target_pid).await?;

    let meta = AttributeAssignmentMeta {
        approver: approver.as_deref(),
        reason: reason.as_deref(),
        expires_at: None,
    };
    AuthEvent::record_attribute_assignment_with_meta_best_effort(
        &ctx.db,
        Some(&target_email),
        target_pid,
        "replace",
        None,
        &format!("pid:{}", claims.sub),
        &meta,
        client.map(|address| address.to_string()).as_deref(),
    )
    .await;
    let (effective, _, grants) =
        attribute_grants::Model::effective_attrs_for_user(&ctx.db, &updated).await?;
    tracing::info!(target_pid = %target_pid, actor_pid = %claims.sub, "admin replaced user ABAC attributes");
    format::json(AttributesResponse::new(&updated, effective, &grants))
}

/// `POST /api/auth/admin/users/{pid}/attribute-grants` — issue a time-bound
/// attribute grant with mandatory `approver`, `reason`, and expiry (`NW-4`).
#[debug_handler]
async fn create_attribute_grant(
    auth: AuthUser,
    Path(pid): Path<String>,
    State(ctx): State<AppContext>,
    ClientAddr(client): ClientAddr,
    Json(body): Json<CreateAttributeGrantBody>,
) -> Result<Response> {
    let AuthUser(claims) = auth;
    require_admin(&claims)?;
    let max_ttl = attribute_grants::max_grant_ttl_from_env().map_err(|e| Error::string(&e))?;
    let (approver, reason, expires_at) =
        validate_grant_body(&body, chrono::Local::now().fixed_offset(), max_ttl)?;

    let user = users::Model::find_active_by_pid(&ctx.db, &pid)
        .await
        .map_err(|_| Error::NotFound)?;
    let actor = format!("pid:{}", claims.sub);
    let grant = attribute_grants::Model::create(
        &ctx.db,
        user.pid,
        &body.key,
        &body.values,
        expires_at,
        &approver,
        &reason,
        &actor,
    )
    .await?;
    // Revoke existing sessions so the next login mints claims bounded by
    // this grant's ceiling and carrying the new grant.
    sessions::Model::revoke_all_for_user(&ctx.db, user.pid).await?;

    let meta = AttributeAssignmentMeta {
        approver: Some(&approver),
        reason: Some(&reason),
        expires_at: Some(expires_at),
    };
    AuthEvent::record_attribute_assignment_with_meta_best_effort(
        &ctx.db,
        Some(&user.email),
        user.pid,
        "grant",
        Some(&body.key),
        &actor,
        &meta,
        client.map(|address| address.to_string()).as_deref(),
    )
    .await;

    let (effective, _, grants) =
        attribute_grants::Model::effective_attrs_for_user(&ctx.db, &user).await?;
    tracing::info!(
        target_pid = %user.pid,
        actor_pid = %claims.sub,
        key = %body.key,
        expires_at = %expires_at,
        "admin created time-bound attribute grant"
    );
    Ok((
        StatusCode::CREATED,
        axum::Json(CreateAttributeGrantResponse {
            grant: AttributeGrantView::from_model(&grant),
            pid: user.pid.to_string(),
            email: user.email,
            attributes: effective,
            grants: grants.iter().map(AttributeGrantView::from_model).collect(),
        }),
    )
        .into_response())
}

/// `DELETE /api/auth/admin/users/{pid}/attribute-grants/{grant_id}` — revoke
/// an active time-bound grant early and revoke the user's live sessions.
#[debug_handler]
async fn revoke_attribute_grant(
    auth: AuthUser,
    Path((pid, grant_id)): Path<(String, i64)>,
    State(ctx): State<AppContext>,
    ClientAddr(client): ClientAddr,
) -> Result<Response> {
    let AuthUser(claims) = auth;
    require_admin(&claims)?;
    let user = users::Model::find_active_by_pid(&ctx.db, &pid)
        .await
        .map_err(|_| Error::NotFound)?;
    let revoked = attribute_grants::Model::revoke_by_id(&ctx.db, grant_id, user.pid).await?;
    sessions::Model::revoke_all_for_user(&ctx.db, user.pid).await?;

    let actor = format!("pid:{}", claims.sub);
    let meta = AttributeAssignmentMeta {
        approver: Some(&revoked.approver),
        reason: Some(&revoked.reason),
        expires_at: Some(revoked.expires_at),
    };
    AuthEvent::record_attribute_assignment_with_meta_best_effort(
        &ctx.db,
        Some(&user.email),
        user.pid,
        "revoke_grant",
        Some(&revoked.attr_key),
        &actor,
        &meta,
        client.map(|address| address.to_string()).as_deref(),
    )
    .await;

    let (effective, _, grants) =
        attribute_grants::Model::effective_attrs_for_user(&ctx.db, &user).await?;
    tracing::info!(
        target_pid = %user.pid,
        actor_pid = %claims.sub,
        grant_id,
        key = %revoked.attr_key,
        "admin revoked time-bound attribute grant"
    );
    format::json(AttributesResponse::new(&user, effective, &grants))
}

/// Routes for the admin surface, mounted under `/api/auth/admin`.
pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/auth/admin")
        .add("/users/{pid}/attributes", get(show_attributes))
        .add("/users/{pid}/attributes", put(replace_attributes))
        .add(
            "/users/{pid}/attribute-grants",
            post(create_attribute_grant),
        )
        .add(
            "/users/{pid}/attribute-grants/{grant_id}",
            delete(revoke_attribute_grant),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        CreateAttributeGrantBody, ReplaceAttributesBody, require_admin, validate_grant_body,
        validate_map, validate_replace_body,
    };
    use crate::auth::Claims;
    use chrono::{FixedOffset, TimeZone};
    use std::collections::BTreeMap;

    fn claims_with_access(values: &[&str]) -> Claims {
        let mut attrs = BTreeMap::new();
        if !values.is_empty() {
            attrs.insert(
                "access".to_string(),
                values.iter().map(ToString::to_string).collect(),
            );
        }
        Claims {
            sub: "11111111-1111-1111-1111-111111111111".to_string(),
            email: "admin@example.com".to_string(),
            name: "Admin".to_string(),
            iss: "authentication-service".to_string(),
            aud: "main-x-service".to_string(),
            exp: 2_000_000_000,
            iat: 1_900_000_000,
            nbf: None,
            sid: "22222222-2222-2222-2222-222222222222".to_string(),
            scope: vec![],
            roles: vec![],
            attrs,
        }
    }

    #[test]
    fn require_admin_gates_on_access_admin() {
        assert!(require_admin(&claims_with_access(&["admin"])).is_ok());
        // write tier is not admin
        assert!(require_admin(&claims_with_access(&["write"])).is_err());
        // no access attr at all
        assert!(require_admin(&claims_with_access(&[])).is_err());
        // admin among several values still counts
        assert!(require_admin(&claims_with_access(&["write", "admin"])).is_ok());
    }

    fn map(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(k, vs)| {
                (
                    (*k).to_string(),
                    vs.iter().map(|v| (*v).to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn validate_map_accepts_good_and_rejects_bad() {
        assert!(validate_map(&map(&[("access", &["write"]), ("dept", &["cardiology"])])).is_ok());
        assert!(validate_map(&BTreeMap::new()).is_ok()); // empty map clears
        // reserved key
        assert!(validate_map(&map(&[("email", &["x"])])).is_err());
        // uppercase key
        assert!(validate_map(&map(&[("Access", &["write"])])).is_err());
        // bad value
        assert!(validate_map(&map(&[("access", &["Write"])])).is_err());
        // empty value list for a key
        assert!(validate_map(&map(&[("access", &[])])).is_err());
    }

    #[test]
    fn validate_replace_body_enforces_require_expiry_for_standing_admin() {
        let admin_body = ReplaceAttributesBody {
            attributes: map(&[("access", &["admin"])]),
            approver: Some("siro@nhs.wales".to_string()),
            reason: Some("emergency".to_string()),
        };
        assert!(validate_replace_body(&admin_body, false).is_ok());
        assert!(validate_replace_body(&admin_body, true).is_err());

        let write_body = ReplaceAttributesBody {
            attributes: map(&[("access", &["write"])]),
            approver: None,
            reason: None,
        };
        assert!(validate_replace_body(&write_body, true).is_ok());
    }

    #[test]
    fn validate_grant_body_requires_valid_approver_reason_values_and_expiry() {
        let now = FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 2, 12, 0, 0)
            .unwrap();
        let ok = CreateAttributeGrantBody {
            key: "access".to_string(),
            values: vec!["admin".to_string()],
            expires_in: Some("2h".to_string()),
            expires_at: None,
            approver: "siro@nhs.wales".to_string(),
            reason: "CHG-1002 incident fix".to_string(),
        };
        let (approver, reason, exp) = validate_grant_body(&ok, now, Some(14_400)).unwrap();
        assert_eq!(approver, "siro@nhs.wales");
        assert_eq!(reason, "CHG-1002 incident fix");
        assert_eq!(exp, now + chrono::Duration::hours(2));

        let mut blank_reason = CreateAttributeGrantBody {
            reason: "   ".to_string(),
            ..ok
        };
        assert!(validate_grant_body(&blank_reason, now, None).is_err());
        blank_reason.reason = "ok".to_string();
        blank_reason.values = vec![];
        assert!(validate_grant_body(&blank_reason, now, None).is_err());
    }
}
