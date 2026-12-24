//! Request tests for the admin ABAC attribute-assignment surface
//! (`/api/auth/admin/users/{pid}/attributes`, spec §13).
//!
//! The DB-backed flow tests boot the axa app and need the PostgreSQL
//! instance from `config/test.yaml`; they are `#[ignore]`d so a checkout
//! without Postgres keeps `cargo test` green. Run them with:
//!
//! ```text
//! cargo test -- --ignored
//! ```

use authentication_service::{
    app::App,
    models::{auth_events, users},
};
use axa::AppContext;
use axa_test::TestServer;
use axa_test::prelude::*;
use serial_test::serial;

use super::prepare_data::auth_header;

/// Sign up `email`, grant it `attributes`, then run the magic-link flow
/// so the returned bearer carries those attributes in its `attrs` claim
/// (session establishment copies `users.attributes` at redemption). This
/// is how the bootstrap admin (`access=admin`) gets an admin token.
async fn sign_in_with_attributes(
    request: &TestServer,
    ctx: &AppContext,
    email: &str,
    attributes: serde_json::Value,
) -> String {
    // Create the account (first magic link is minted with empty attrs).
    let signup = request
        .post("/api/auth/signup")
        .json(&serde_json::json!({ "email": email, "name": "admin" }))
        .await;
    assert_eq!(signup.status_code(), 200);

    // Grant the attributes, then request a fresh link and redeem it — the
    // new session/token now carries them.
    let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
    user.set_attributes(&ctx.db, attributes).await.unwrap();
    let link = request
        .post("/api/auth/magic-link")
        .json(&serde_json::json!({ "email": email }))
        .await;
    assert_eq!(link.status_code(), 200);

    // The stored token is a hash (SEC-A9), so issue one whose plaintext we
    // hold — see `prepare_data::issue_magic_link`.
    let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
    let token = super::prepare_data::issue_magic_link(ctx, user).await;
    let redeem = request.get(&format!("/api/auth/magic-link/{token}")).await;
    assert_eq!(redeem.status_code(), 200);
    let body: authentication_service::views::auth::LoginResponse =
        serde_json::from_str(&redeem.text()).unwrap();
    body.token
}

/// An admin can replace a user's attributes; the change persists, an
/// audit row is written, and GET reflects it — and GET itself writes
/// its own `attributes_viewed` audit row (T-15): reading another user's
/// privilege attributes is activity HIPAA §164.312(b) requires audited,
/// not just the mutation.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn admin_can_replace_and_show_user_attributes() {
    request::<App, _, _>(|request, ctx| async move {
        let admin_token = sign_in_with_attributes(
            &request,
            &ctx,
            "admin@example.com",
            serde_json::json!({ "access": ["admin"] }),
        )
        .await;

        // A fresh target user with no attributes.
        request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": "target@example.com", "name": "target" }))
            .await;
        let target_pid = users::Model::find_by_email(&ctx.db, "target@example.com")
            .await
            .unwrap()
            .pid;

        // SEC-A8: give the target a live session that snapshotted the OLD
        // (empty) attributes — it must be revoked by the attribute change.
        use authentication_service::models::sessions;
        sessions::Model::issue(
            &ctx.db,
            "a8-target-session",
            target_pid,
            Some("test-agent".to_string()),
            None,
            serde_json::json!({}),
        )
        .await
        .expect("issue a target session");

        // PUT replaces the whole map.
        let (k, v) = auth_header(&admin_token);
        let put = request
            .put(&format!("/api/auth/admin/users/{target_pid}/attributes"))
            .add_header(k, v)
            .json(&serde_json::json!({
                "attributes": { "access": ["write"], "dept": ["cardiology"] }
            }))
            .await;
        assert_eq!(put.status_code(), 200, "admin PUT should succeed");

        // SEC-A8: the attribute change revoked the target's sessions, so the
        // stale-attribute session can no longer mint tokens.
        let target_sessions = sessions::Model::find_all_by_user_pid(&ctx.db, target_pid)
            .await
            .expect("target sessions should query");
        assert!(
            target_sessions.iter().all(|s| !s.is_active()),
            "SEC-A8: an attribute change must revoke the target's sessions"
        );

        // Persisted.
        let updated = users::Model::find_by_email(&ctx.db, "target@example.com")
            .await
            .unwrap();
        assert_eq!(updated.attrs()["access"], vec!["write".to_string()]);
        assert_eq!(updated.attrs()["dept"], vec!["cardiology".to_string()]);

        // Audited.
        let events = auth_events::Model::for_subject(&ctx.db, target_pid, "target@example.com")
            .await
            .unwrap();
        assert!(
            events
                .iter()
                .any(|e| e.event == auth_events::ATTRIBUTES_ASSIGNED),
            "an attributes_assigned audit row should exist"
        );

        // GET reflects the new map.
        let (k, v) = auth_header(&admin_token);
        let get = request
            .get(&format!("/api/auth/admin/users/{target_pid}/attributes"))
            .add_header(k, v)
            .await;
        assert_eq!(get.status_code(), 200);

        // T-15: the GET itself is audited — exactly one new
        // `attributes_viewed` row, distinct from the PUT's
        // `attributes_assigned` row asserted above.
        let events_after_get =
            auth_events::Model::for_subject(&ctx.db, target_pid, "target@example.com")
                .await
                .unwrap();
        let viewed_count = events_after_get
            .iter()
            .filter(|e| e.event == auth_events::ATTRIBUTES_VIEWED)
            .count();
        assert_eq!(
            viewed_count, 1,
            "exactly one attributes_viewed row should exist after the GET"
        );
    })
    .await;
}

/// A valid but non-admin token is rejected with `403`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn non_admin_token_is_forbidden() {
    request::<App, _, _>(|request, ctx| async move {
        // A signed-in user with no attributes (write-less, not admin).
        let user_token = sign_in_with_attributes(
            &request,
            &ctx,
            "plain@example.com",
            serde_json::json!({ "access": ["write"] }),
        )
        .await;
        let pid = users::Model::find_by_email(&ctx.db, "plain@example.com")
            .await
            .unwrap()
            .pid;

        let (k, v) = auth_header(&user_token);
        let put = request
            .put(&format!("/api/auth/admin/users/{pid}/attributes"))
            .add_header(k, v)
            .json(&serde_json::json!({ "attributes": { "access": ["admin"] } }))
            .await;
        assert_eq!(
            put.status_code(),
            403,
            "a non-admin token must not assign attributes"
        );
    })
    .await;
}

/// No bearer token at all is rejected with `401` (the extractor).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn missing_token_is_unauthorized() {
    request::<App, _, _>(|request, _ctx| async move {
        let put = request
            .put("/api/auth/admin/users/00000000-0000-0000-0000-000000000000/attributes")
            .json(&serde_json::json!({ "attributes": {} }))
            .await;
        assert_eq!(put.status_code(), 401);
    })
    .await;
}

fn cookie_value(response: &axum_test::TestResponse, name: &str) -> String {
    let prefix = format!("{name}=");
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.strip_prefix(&prefix))
        .and_then(|rest| rest.split(';').next())
        .unwrap_or_else(|| panic!("no {name} cookie set"))
        .to_string()
}

/// Time-bound `access=admin` grant requires approver/reason/expiry, clamps
/// minted PASETO `exp` and session lifetime to grant expiry, and revokes live
/// sessions when swept after expiry (`NW-4`, NWS-H3).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn time_bound_admin_grant_caps_session_token_audits_and_expires() {
    use authentication_service::{
        auth::verify_token,
        compliance::attribute_grant_expiry::sweep_expired,
        cookie::SESSION_COOKIE,
        csrf::{CSRF_COOKIE, CSRF_HEADER},
        models::{attribute_grants, sessions},
    };
    use axum::http::{HeaderName, HeaderValue};

    request::<App, _, _>(|request, ctx| async move {
        let admin_token = sign_in_with_attributes(
            &request,
            &ctx,
            "admin-nw4@example.com",
            serde_json::json!({ "access": ["admin"] }),
        )
        .await;

        let signup = request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": "tempadmin@example.com", "name": "tempadmin" }))
            .await;
        assert_eq!(signup.status_code(), 200);
        let target = users::Model::find_by_email(&ctx.db, "tempadmin@example.com")
            .await
            .unwrap();
        let target_pid = target.pid;

        // Grant `access=admin` for 10s (shorter than token & session TTLs).
        let (k, v) = auth_header(&admin_token);
        let create = request
            .post(&format!(
                "/api/auth/admin/users/{target_pid}/attribute-grants"
            ))
            .add_header(k, v)
            .json(&serde_json::json!({
                "key": "access",
                "values": ["admin"],
                "expires_in": "10s",
                "approver": "siro@nhs.wales",
                "reason": "INC-900 emergency break-glass"
            }))
            .await;
        assert_eq!(create.status_code(), 201);
        let body: serde_json::Value = serde_json::from_str(&create.text()).unwrap();
        let grant_id = body["grant"]["id"].as_i64().unwrap();
        let grant_exp =
            chrono::DateTime::parse_from_rfc3339(body["grant"]["expires_at"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["attributes"]["access"], serde_json::json!(["admin"]));
        assert_eq!(body["grant"]["approver"], "siro@nhs.wales");
        assert_eq!(body["grant"]["reason"], "INC-900 emergency break-glass");

        // Audit row recorded approver, reason, and expires_at.
        let events = auth_events::Model::for_subject(&ctx.db, target_pid, "tempadmin@example.com")
            .await
            .unwrap();
        assert!(events.iter().any(|e| {
            e.event == auth_events::ATTRIBUTES_ASSIGNED
                && e.detail.as_deref().is_some_and(|d| {
                    d.contains("op=grant")
                        && d.contains("key=access")
                        && d.contains("siro@nhs.wales")
                        && d.contains("INC-900 emergency break-glass")
                        && d.contains("expires_at=")
                })
        }));

        // Target redeems magic link while grant is active -> receives capped
        // PASETO `exp` and capped session ceiling + effective `access=admin`.
        let link = super::prepare_data::issue_magic_link(&ctx, target).await;
        let redeem = request.get(&format!("/api/auth/magic-link/{link}")).await;
        assert_eq!(redeem.status_code(), 200);
        let session_cookie = format!(
            "{}={}",
            SESSION_COOKIE,
            cookie_value(&redeem, SESSION_COOKIE)
        );
        let csrf_token = cookie_value(&redeem, CSRF_COOKIE);
        let login_body: authentication_service::views::auth::LoginResponse =
            serde_json::from_str(&redeem.text()).unwrap();
        let initial_claims = verify_token(&login_body.token).expect("valid initial paseto");
        assert_eq!(initial_claims.attrs["access"], vec!["admin".to_string()]);
        assert!(
            initial_claims.exp <= grant_exp.timestamp(),
            "token exp {} must be <= grant exp {}",
            initial_claims.exp,
            grant_exp.timestamp()
        );

        let target_sessions = sessions::Model::find_all_by_user_pid(&ctx.db, target_pid)
            .await
            .unwrap();
        assert!(
            target_sessions
                .iter()
                .filter(|s| s.is_active())
                .all(|s| s.absolute_expires_at.is_some_and(|abs| abs <= grant_exp)),
            "session absolute_expires_at must be capped at grant expiry"
        );

        // `POST /api/auth/token` also caps newly minted PASETO `exp`.
        let token_res = request
            .post("/api/auth/token")
            .add_header(
                HeaderName::from_static("cookie"),
                HeaderValue::from_str(&session_cookie).unwrap(),
            )
            .add_header(
                HeaderName::from_static("x-csrf-token"),
                HeaderValue::from_str(&csrf_token).unwrap(),
            )
            .await;
        assert_eq!(
            token_res.status_code(),
            200,
            "csrf header name {CSRF_HEADER}"
        );
        let exchanged_json: serde_json::Value = serde_json::from_str(&token_res.text()).unwrap();
        let exchanged_claims = verify_token(exchanged_json["token"].as_str().unwrap()).unwrap();
        assert!(exchanged_claims.exp <= grant_exp.timestamp());

        // Advance expiry into the past and run the expiry sweep.
        sqlx::query(
            "UPDATE attribute_grants SET expires_at = now() - interval '1 second' WHERE id = $1",
        )
        .bind(grant_id)
        .execute(&ctx.db)
        .await
        .unwrap();

        let expired_count = sweep_expired(&ctx.db).await.unwrap();
        assert_eq!(expired_count, 1);

        // Live sessions revoked; effective attributes no longer include admin.
        let after_sessions = sessions::Model::find_all_by_user_pid(&ctx.db, target_pid)
            .await
            .unwrap();
        assert!(after_sessions.iter().all(|s| !s.is_active()));
        assert!(
            attribute_grants::Model::active_for_user(&ctx.db, target_pid)
                .await
                .unwrap()
                .is_empty()
        );

        let (k, v) = auth_header(&admin_token);
        let show = request
            .get(&format!("/api/auth/admin/users/{target_pid}/attributes"))
            .add_header(k, v)
            .await;
        assert_eq!(show.status_code(), 200);
        let show_body: serde_json::Value = serde_json::from_str(&show.text()).unwrap();
        assert!(show_body["grants"].as_array().unwrap().is_empty());
        assert!(show_body["attributes"]["access"].is_null());

        let events_after =
            auth_events::Model::for_subject(&ctx.db, target_pid, "tempadmin@example.com")
                .await
                .unwrap();
        assert!(events_after.iter().any(|e| {
            e.event == auth_events::ATTRIBUTES_ASSIGNED
                && e.detail
                    .as_deref()
                    .is_some_and(|d| d.contains("op=expire") && d.contains("actor=system"))
        }));
    })
    .await;
}

/// Early `DELETE .../attribute-grants/{grant_id}` revokes grant & sessions, and
/// missing approver/reason returns `422`.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn revoke_attribute_grant_early_and_reject_missing_reason() {
    use authentication_service::models::sessions;

    request::<App, _, _>(|request, ctx| async move {
        let admin_token = sign_in_with_attributes(
            &request,
            &ctx,
            "admin-revoke@example.com",
            serde_json::json!({ "access": ["admin"] }),
        )
        .await;
        request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": "target2@example.com", "name": "target2" }))
            .await;
        let target_pid = users::Model::find_by_email(&ctx.db, "target2@example.com")
            .await
            .unwrap()
            .pid;

        // Missing reason -> 422.
        let (k, v) = auth_header(&admin_token);
        let bad = request
            .post(&format!(
                "/api/auth/admin/users/{target_pid}/attribute-grants"
            ))
            .add_header(k, v)
            .json(&serde_json::json!({
                "key": "access",
                "values": ["admin"],
                "expires_in": "2h",
                "approver": "siro@nhs.wales",
                "reason": "   "
            }))
            .await;
        assert_eq!(bad.status_code(), 422);

        // A duration no date can hold, or cut inside a character -> 422.
        for expires_in in ["2é", "9000000000000000s"] {
            let (k, v) = auth_header(&admin_token);
            let bad = request
                .post(&format!(
                    "/api/auth/admin/users/{target_pid}/attribute-grants"
                ))
                .add_header(k, v)
                .json(&serde_json::json!({
                    "key": "access",
                    "values": ["admin"],
                    "expires_in": expires_in,
                    "approver": "siro@nhs.wales",
                    "reason": "CHG-1001"
                }))
                .await;
            assert_eq!(bad.status_code(), 422, "{expires_in}");
        }

        // Valid grant -> 201.
        let (k, v) = auth_header(&admin_token);
        let create = request
            .post(&format!(
                "/api/auth/admin/users/{target_pid}/attribute-grants"
            ))
            .add_header(k, v)
            .json(&serde_json::json!({
                "key": "access",
                "values": ["admin"],
                "expires_in": "2h",
                "approver": "siro@nhs.wales",
                "reason": "CHG-1002"
            }))
            .await;
        assert_eq!(create.status_code(), 201);
        let body: serde_json::Value = serde_json::from_str(&create.text()).unwrap();
        let grant_id = body["grant"]["id"].as_i64().unwrap();

        sessions::Model::issue(
            &ctx.db,
            "nw4-early-revoke-sess",
            target_pid,
            None,
            None,
            serde_json::json!({ "attrs": { "access": ["admin"] } }),
        )
        .await
        .unwrap();

        let (k, v) = auth_header(&admin_token);
        let del = request
            .delete(&format!(
                "/api/auth/admin/users/{target_pid}/attribute-grants/{grant_id}"
            ))
            .add_header(k, v)
            .await;
        assert_eq!(del.status_code(), 200);
        let del_body: serde_json::Value = serde_json::from_str(&del.text()).unwrap();
        assert!(del_body["grants"].as_array().unwrap().is_empty());

        let after_sessions = sessions::Model::find_all_by_user_pid(&ctx.db, target_pid)
            .await
            .unwrap();
        assert!(after_sessions.iter().all(|s| !s.is_active()));

        // Second revoke returns 404.
        let (k, v) = auth_header(&admin_token);
        let second = request
            .delete(&format!(
                "/api/auth/admin/users/{target_pid}/attribute-grants/{grant_id}"
            ))
            .add_header(k, v)
            .await;
        assert_eq!(second.status_code(), 404);
    })
    .await;
}
