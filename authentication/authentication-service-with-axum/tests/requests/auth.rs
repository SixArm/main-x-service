//! Request tests for the passwordless magic-link surface (spec §6):
//!
//! - `POST /api/auth/signup`            — create account, issue magic link
//! - `POST /api/auth/magic-link`        — issue magic link (sign in)
//! - `GET  /api/auth/magic-link/{token}`— redeem link → RS256 token
//! - `GET  /api/auth/me`                — current user (bearer)
//! - `POST /api/auth/signout`           — revoke session (bearer)
//! - `GET  /.well-known/jwks.json`      — public keys
//!
//! The HTTP tests boot the axa app and therefore need the PostgreSQL
//! instance from `config/test.yaml` (DB_URL overridable). They
//! are `#[ignore]`d so a checkout without Postgres keeps `cargo test`
//! green; run them with:
//!
//! ```text
//! cargo test -- --ignored
//! ```
//!
//! The route-table and request/response-shape tests at the bottom are
//! DB-free and always run.

use authentication_service::{
    app::App,
    models::{auth_events::Model as AuthEvent, sessions, users},
};
use axa_test::prelude::*;
use serial_test::serial;

#[cfg(feature = "paseto")]
use super::prepare_data;

// ---------------------------------------------------------------------------
// DB-backed HTTP flow tests (require PostgreSQL; see module docs).
// ---------------------------------------------------------------------------

/// Pins that signup persists the user and issues a magic-link token with
/// an expiry, returning 200.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_signup_and_issue_magic_link() {
    request::<App, _, _>(|request, ctx| async move {
        let email = "test@example.com";
        let payload = serde_json::json!({
            "email": email,
            "name": "test",
        });

        let response = request.post("/api/auth/signup").json(&payload).await;
        assert_eq!(response.status_code(), 200, "Signup should succeed");

        let user = users::Model::find_by_email(&ctx.db, email)
            .await
            .expect("signup should create the user");
        assert_eq!(user.name, "test");
        assert!(
            user.magic_link_token.is_some(),
            "signup should issue a magic link token"
        );
        assert!(
            user.magic_link_expiration.is_some(),
            "magic link should carry an expiration"
        );
    })
    .await;
}

/// Pins anti-enumeration on signup: an existing email is indistinguishable
/// from a fresh one — same 200, and it still receives a fresh link.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn signup_with_existing_email_still_returns_200() {
    // Anti-enumeration (spec §6.1): an existing email must not be
    // distinguishable from a fresh one — it gets a new link, same 200.
    request::<App, _, _>(|request, ctx| async move {
        crate::seed_users(&ctx).await.unwrap();

        let payload = serde_json::json!({
            "email": "user1@example.com",
            "name": "duplicate",
        });
        let response = request.post("/api/auth/signup").json(&payload).await;
        assert_eq!(response.status_code(), 200, "Duplicate signup must be 200");

        let user = users::Model::find_by_email(&ctx.db, "user1@example.com")
            .await
            .expect("seeded user should exist");
        assert!(
            user.magic_link_token.is_some(),
            "existing account should still receive a fresh magic link"
        );
    })
    .await;
}

/// SEC-A6: signup is case-insensitive on the email — a case variant of an
/// existing address is the **same** account, never a duplicate, and
/// `find_by_email` resolves any case to it.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn signup_is_case_insensitive_and_does_not_duplicate_accounts() {
    request::<App, _, _>(|request, ctx| async move {
        // First signup with a mixed-case address.
        let first = request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": "Victim@Example.com", "name": "one" }))
            .await;
        assert_eq!(first.status_code(), 200);

        // Second signup with a different case of the same address.
        let second = request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": "victim@example.com", "name": "two" }))
            .await;
        assert_eq!(second.status_code(), 200, "case variant must still be 200");

        // Exactly one account exists, found by any case, stored lowercased.
        for lookup in [
            "Victim@Example.com",
            "victim@example.com",
            "VICTIM@EXAMPLE.COM",
        ] {
            let user = users::Model::find_by_email(&ctx.db, lookup)
                .await
                .unwrap_or_else(|_| panic!("find_by_email should resolve {lookup}"));
            assert_eq!(
                user.email, "victim@example.com",
                "email is stored normalised (lowercased)"
            );
        }
    })
    .await;
}

/// Pins that requesting a magic link for a known account issues a token
/// and returns 200 (the sign-in request path).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_request_magic_link_for_existing_account() {
    request::<App, _, _>(|request, ctx| async move {
        crate::seed_users(&ctx).await.unwrap();

        let payload = serde_json::json!({ "email": "user1@example.com" });
        let response = request.post("/api/auth/magic-link").json(&payload).await;
        assert_eq!(
            response.status_code(),
            200,
            "Magic link request should succeed"
        );

        let user = users::Model::find_by_email(&ctx.db, "user1@example.com")
            .await
            .expect("seeded user should exist");
        assert!(
            user.magic_link_token.is_some(),
            "magic link token should be generated"
        );
    })
    .await;
}

/// Pins anti-enumeration on the sign-in request: an unknown email gets
/// the same 200 as a known one (no account-existence leak).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn magic_link_for_unknown_email_still_returns_200() {
    // Anti-enumeration (spec §6.2): unknown emails get the same 200.
    request::<App, _, _>(|request, _ctx| async move {
        let payload = serde_json::json!({ "email": "nobody@example.com" });
        let response = request.post("/api/auth/magic-link").json(&payload).await;
        assert_eq!(
            response.status_code(),
            200,
            "Unknown email must be indistinguishable (200)"
        );
    })
    .await;
}

/// Pins redemption: a valid token yields a verifying RS256 access token,
/// marks the email verified, and is single-use (second redeem → 401).
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_redeem_magic_link_for_access_token() {
    request::<App, _, _>(|request, ctx| async move {
        crate::seed_users(&ctx).await.unwrap();

        let payload = serde_json::json!({ "email": "user1@example.com" });
        let response = request.post("/api/auth/magic-link").json(&payload).await;
        assert_eq!(response.status_code(), 200);

        // SEC-A9: the DB stores only the *hash* of the magic-link token, so
        // obtain the usable plaintext the way the mailer does — from the model
        // `create_magic_link` returns — then redeem it over HTTP.
        let user = users::Model::find_by_email(&ctx.db, "user1@example.com")
            .await
            .expect("seeded user should exist");
        let user_pid = user.pid;
        let token = user
            .create_magic_link(&ctx.db)
            .await
            .expect("mint magic link")
            .magic_link_token
            .expect("create_magic_link returns the plaintext token in-memory");

        let redeem = request.get(&format!("/api/auth/magic-link/{token}")).await;
        assert_eq!(redeem.status_code(), 200, "Redemption should succeed");

        let body: serde_json::Value = serde_json::from_str(&redeem.text()).unwrap();
        assert_eq!(body["email"], "user1@example.com");
        assert_eq!(body["pid"], user_pid.to_string());
        assert_eq!(body["is_verified"], true, "redemption verifies the email");
        let access_token = body["token"].as_str().expect("token should be a string");

        // The issued token is a valid RS256 JWT for this service.
        let claims = authentication_service::auth::verify_token(access_token)
            .expect("issued token should verify against the local key");
        assert_eq!(claims.sub, user_pid.to_string());
        assert_eq!(claims.email, "user1@example.com");

        // Magic links are single-use (spec §6): the second redemption fails.
        let again = request.get(&format!("/api/auth/magic-link/{token}")).await;
        assert_eq!(again.status_code(), 401, "Magic links must be single-use");
    })
    .await;
}

/// Sign up a new email, sending `forwarded`, and return the address on its
/// audit row. `TRUSTED_PROXIES` is read at boot, so `trusted` is set first.
async fn signup_source_ip(trusted: Option<&str>, forwarded: &'static str) -> Option<String> {
    unsafe {
        match trusted {
            Some(list) => std::env::set_var("TRUSTED_PROXIES", list),
            None => std::env::remove_var("TRUSTED_PROXIES"),
        }
    }
    let email = format!("client-address-{}@example.com", uuid::Uuid::new_v4());
    let found = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = found.clone();
    request::<App, _, _>(|request, ctx| async move {
        let response = request
            .post("/api/auth/signup")
            .add_header(
                axum::http::HeaderName::from_static("x-forwarded-for"),
                axum::http::HeaderValue::from_static(forwarded),
            )
            .json(&serde_json::json!({ "email": email }))
            .await;
        assert_eq!(response.status_code(), 200);
        let event = sqlx::query!(
            "SELECT source_ip FROM auth_events WHERE email = $1 LIMIT 1",
            email.as_str()
        )
        .fetch_optional(&ctx.db)
        .await
        .unwrap()
        .expect("signup writes an audit row");
        *seen.lock().unwrap() = event.source_ip;
    })
    .await;
    unsafe { std::env::remove_var("TRUSTED_PROXIES") };
    std::sync::Arc::into_inner(found)
        .unwrap()
        .into_inner()
        .unwrap()
}

/// A caller that is not a listed proxy cannot choose the address on the trail.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn a_forged_forwarded_header_does_not_reach_the_audit_row() {
    let address = signup_source_ip(None, "6.6.6.6").await;
    assert_eq!(address.as_deref(), Some("127.0.0.1"));
}

/// Behind a listed proxy the row names the client, not the proxy, and not the
/// entry the caller wrote to the left of the one the proxy appended.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn behind_a_listed_proxy_the_audit_row_names_the_client() {
    let address = signup_source_ip(Some("127.0.0.0/8"), "6.6.6.6, 198.51.100.7").await;
    assert_eq!(address.as_deref(), Some("198.51.100.7"));
}

/// T-14: a real signup → redeem round trip stores a non-null
/// An address past its retention leaves both tables, and the audit rows
/// still verify, because `source_ip` is outside their pre-image.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn an_old_address_leaves_sessions_and_events() {
    use authentication_service::compliance::address_retention::scrub;

    request::<App, _, _>(|request, ctx| async move {
        let email = "ip-retention@example.com";
        let payload = serde_json::json!({ "email": email });
        request.post("/api/auth/signup").json(&payload).await;
        let user = users::Model::find_by_email(&ctx.db, email)
            .await
            .expect("signup should have created the user");
        let user_pid = user.pid;
        let token = user
            .create_magic_link(&ctx.db)
            .await
            .expect("mint magic link")
            .magic_link_token
            .expect("create_magic_link returns the plaintext token");
        request.get(&format!("/api/auth/magic-link/{token}")).await;

        let held = || async {
            let sessions = sessions::Model::find_all_by_user_pid(&ctx.db, user_pid)
                .await
                .expect("query sessions");
            let events = AuthEvent::for_subject(&ctx.db, user_pid, email)
                .await
                .expect("query auth_events");
            sessions
                .iter()
                .filter(|row| row.source_ip.is_some())
                .count()
                + events.iter().filter(|row| row.source_ip.is_some()).count()
        };
        let before = held().await;
        assert!(before >= 3, "one session and two events: {before}");

        scrub(&ctx.db, 7).await.expect("scrub");
        assert_eq!(held().await, before, "a new address stays");
        scrub(&ctx.db, 0).await.expect("scrub");
        assert_eq!(held().await, 0, "an address past the limit goes");
    })
    .await;
}

/// An event's `created_at` is the database's time, not this process's, so
/// it falls between two readings of the database clock taken around it.
/// Retention compares it with Postgres `now()`, and an application clock
/// that drifted would move that edge. The row's digests still verify,
/// because they were computed over the time that was stored.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn an_event_is_stamped_with_the_database_clock() {
    use authentication_service::compliance::audit_integrity::verify;

    request::<App, _, _>(|_request, ctx| async move {
        let db_now = || async {
            sqlx::query_scalar!(
                r#"SELECT clock_timestamp() AS "now!: chrono::DateTime<chrono::FixedOffset>""#
            )
            .fetch_one(&ctx.db)
            .await
            .expect("read database clock")
        };
        let before = db_now().await;
        let row = AuthEvent::record(&ctx.db, "clock_check", None, None, None, None)
            .await
            .expect("record event");
        let after = db_now().await;

        assert!(
            before <= row.created_at && row.created_at <= after,
            "{before} <= {} <= {after}",
            row.created_at
        );
        let report = verify(std::slice::from_ref(&row));
        assert!(report.verified && report.intact == 1, "{report:?}");
    })
    .await;
}

/// `source_ip` on both the issued session and every `auth_events` row
/// the flow writes — the address `axa::client::ClientAddr` resolves from
/// the connection the `axum-test` harness supplies, the same mechanism
/// production boots with.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn source_ip_is_captured_on_signup_and_redeem() {
    request::<App, _, _>(|request, ctx| async move {
        let payload = serde_json::json!({ "email": "ip-capture@example.com" });
        assert_eq!(
            request
                .post("/api/auth/signup")
                .json(&payload)
                .await
                .status_code(),
            200
        );
        let user = users::Model::find_by_email(&ctx.db, "ip-capture@example.com")
            .await
            .expect("signup should have created the user");
        let user_pid = user.pid;
        let token = user
            .create_magic_link(&ctx.db)
            .await
            .expect("mint magic link")
            .magic_link_token
            .expect("create_magic_link returns the plaintext token");

        let redeem = request.get(&format!("/api/auth/magic-link/{token}")).await;
        assert_eq!(redeem.status_code(), 200, "redemption should succeed");

        // The session `verify` issued carries a non-null, non-empty
        // source_ip (and, incidentally, the user_agent axum-test sends —
        // previously hardcoded `None` regardless of the request).
        let issued_sessions = sessions::Model::find_all_by_user_pid(&ctx.db, user_pid)
            .await
            .expect("query sessions");
        assert_eq!(issued_sessions.len(), 1, "one session from the redemption");
        let source_ip = issued_sessions[0]
            .source_ip
            .as_deref()
            .expect("session.source_ip should be populated");
        assert!(!source_ip.is_empty());

        // Every auth_events row this flow wrote (signup + redeem) also
        // carries a non-null source_ip.
        let events = AuthEvent::for_subject(&ctx.db, user_pid, "ip-capture@example.com")
            .await
            .expect("query auth_events");
        assert!(
            events.len() >= 2,
            "signup + redeem should both be audited: {events:?}"
        );
        for event in &events {
            assert!(
                event.source_ip.as_deref().is_some_and(|ip| !ip.is_empty()),
                "event {} is missing source_ip",
                event.event
            );
        }
    })
    .await;
}

/// SEC-A4: two **concurrent** redemptions of the same magic link must not
/// both succeed. The atomic `consume_magic_token` (a single `UPDATE … WHERE
/// token=$1 RETURNING`) lets exactly one win; the other gets `401`. Before
/// the fix, the SELECT-then-UPDATE let both pass the read and mint a session.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn concurrent_magic_link_redemptions_only_one_wins() {
    request::<App, _, _>(|request, ctx| async move {
        crate::seed_users(&ctx).await.unwrap();

        let payload = serde_json::json!({ "email": "user1@example.com" });
        assert_eq!(
            request
                .post("/api/auth/magic-link")
                .json(&payload)
                .await
                .status_code(),
            200
        );
        // SEC-A9: the DB stores only the hash, so mint via the model to get
        // the usable plaintext, then race two redemptions of it.
        let token = users::Model::find_by_email(&ctx.db, "user1@example.com")
            .await
            .expect("seeded user should exist")
            .create_magic_link(&ctx.db)
            .await
            .expect("mint magic link")
            .magic_link_token
            .expect("create_magic_link returns the plaintext token in-memory");

        let url = format!("/api/auth/magic-link/{token}");
        let (first, second) = tokio::join!(async { request.get(&url).await }, async {
            request.get(&url).await
        },);
        let codes = [first.status_code().as_u16(), second.status_code().as_u16()];
        assert!(
            codes.contains(&200) && codes.contains(&401),
            "exactly one concurrent redemption must win, got {codes:?}"
        );
    })
    .await;
}

/// Pins that an unknown/invalid magic-link token is rejected with 401
/// (same status as expired/consumed — no distinguishing leak).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn invalid_magic_link_token_is_rejected() {
    request::<App, _, _>(|request, ctx| async move {
        crate::seed_users(&ctx).await.unwrap();

        let response = request.get("/api/auth/magic-link/invalid-token").await;
        assert_eq!(
            response.status_code(),
            401,
            "Invalid token must be rejected"
        );
    })
    .await;
}

/// Pins `/me` with a valid bearer token returns the current user's
/// public fields (pid / email / name).
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn can_get_current_user() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;

        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);
        let response = request
            .get("/api/auth/me")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(
            response.status_code(),
            200,
            "/me should succeed with a bearer token"
        );

        let body: serde_json::Value = serde_json::from_str(&response.text()).unwrap();
        assert_eq!(body["pid"], logged_in.user.pid.to_string());
        assert_eq!(body["email"], logged_in.user.email);
        assert_eq!(body["name"], logged_in.user.name);
    })
    .await;
}

/// T-28f (repo `tasks.md` EV-1): `/me` must carry the caller's own ABAC
/// attrs, live from `users.attributes` — not merely the token's `attrs`
/// claim, which is a snapshot from mint time. Assigns attrs **after**
/// the bearer was minted, so a stale-claim implementation would fail
/// this while the live-DB-read one (the actual implementation) passes.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn current_user_carries_live_abac_attrs() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;

        let user = users::Model::find_by_email(&ctx.db, &logged_in.user.email)
            .await
            .expect("user exists");
        user.set_attributes(&ctx.db, serde_json::json!({ "view": ["executive"] }))
            .await
            .expect("attrs update should succeed");

        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);
        let response = request
            .get("/api/auth/me")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(response.status_code(), 200);

        let body: serde_json::Value = serde_json::from_str(&response.text()).unwrap();
        assert_eq!(body["attrs"]["view"], serde_json::json!(["executive"]));
    })
    .await;
}

/// Pins that `/me` without a bearer token is 401 (the route is gated).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn me_without_bearer_token_is_unauthorized() {
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.get("/api/auth/me").await;
        assert_eq!(response.status_code(), 401, "/me requires a bearer token");
    })
    .await;
}

/// Pins local revocation: after signout the JWT still verifies
/// cryptographically, but `/me` rejects the revoked session with 401.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn signout_revokes_the_session() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;

        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);
        let signout = request
            .post("/api/auth/signout")
            .add_header(auth_key.clone(), auth_value.clone())
            .await;
        assert_eq!(signout.status_code(), 200, "Signout should succeed");

        // The JWT signature is still valid, but the session is revoked
        // locally, so /me must now reject it (spec §6.4).
        let me = request
            .get("/api/auth/me")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(
            me.status_code(),
            401,
            "Revoked session must be rejected by /me"
        );
    })
    .await;
}

/// Pins that the public JWKS endpoint serves the RSA signing key and the
/// published `kid` matches the one stamped into token headers.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn paseto_keys_endpoint_publishes_the_signing_key() {
    request::<App, _, _>(|request, _ctx| async move {
        // RS256 + JWKS were decommissioned when the family moved to
        // PASETO v4.public (agents/share/authentication-sessions.md §5);
        // this test still asked for `/.well-known/jwks.json`, a route
        // that no longer exists. The published set is now Ed25519 keys
        // at `/.well-known/paseto-keys`, which is what peers fetch to
        // verify offline.
        // Assert on the *body*, not the status: axa's default middleware
        // stack includes a fallback that answers every unmatched route
        // with 200, so a status check here would pass whether or not the
        // route existed. What must be true is that nothing serves a key
        // set at the old path.
        let gone = request.get("/.well-known/jwks.json").await;
        let served_keys = serde_json::from_str::<serde_json::Value>(&gone.text())
            .ok()
            .and_then(|v| v.get("keys").cloned());
        assert!(
            served_keys.is_none(),
            "the JWKS endpoint was decommissioned and must not come back"
        );

        let response = request.get("/.well-known/paseto-keys").await;
        assert_eq!(response.status_code(), 200, "the key set must be public");

        let keys: serde_json::Value = serde_json::from_str(&response.text()).unwrap();
        let key = &keys["keys"][0];
        assert_eq!(key["kty"], "OKP");
        assert_eq!(key["crv"], "Ed25519");
        assert_eq!(key["use"], "sig");
        assert!(
            key["x"].as_str().is_some_and(|x| !x.is_empty()),
            "the public key material must be published"
        );
        // The published kid is the one stamped into token footers.
        assert_eq!(
            key["kid"].as_str().unwrap(),
            authentication_service::auth::keys().kid,
        );
    })
    .await;
}

/// Pins the per-email rate limit end-to-end: the first `MAX_REQUESTS`
/// issuance calls stay 200, and the next is throttled with 429 — without
/// leaking account existence.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn magic_link_issuance_is_rate_limited() {
    use authentication_service::rate_limit;

    request::<App, _, _>(|request, ctx| async move {
        // The limiter is DB-backed; start from a clean slate so the
        // per-email window is deterministic for this email.
        rate_limit::reset(&ctx.db).await.ok();

        let email = "rate-limit@example.com";
        let payload = serde_json::json!({ "email": email });

        // The first MAX_REQUESTS are accepted with the always-200
        // anti-enumeration shape, even though the email is unknown.
        for i in 0..rate_limit::MAX_REQUESTS {
            let response = request.post("/api/auth/magic-link").json(&payload).await;
            assert_eq!(
                response.status_code(),
                200,
                "request {i} (within the quota) must stay 200"
            );
        }

        // The N+1th request inside the window is throttled with 429.
        let throttled = request.post("/api/auth/magic-link").json(&payload).await;
        assert_eq!(
            throttled.status_code(),
            429,
            "the (MAX_REQUESTS+1)th request must be rate-limited"
        );

        rate_limit::reset(&ctx.db).await.ok();
    })
    .await;
}

/// Pins the audit trail: signup and an unknown-email request both write
/// `auth_events` rows (the latter with the `unknown_email` outcome), the
/// rows never carry token-like material, and the system-wide
/// `/audit/recent` read endpoint is admin-gated (`401` without a token).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn auth_events_are_recorded_and_queryable() {
    use authentication_service::{models::auth_events::Model as AuthEvent, rate_limit};

    request::<App, _, _>(|request, ctx| async move {
        rate_limit::reset(&ctx.db).await.ok();

        // A signup writes a `signup` audit row (created/existing).
        let signup_email = "audit-signup@example.com";
        let signup = request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": signup_email, "name": "Audit" }))
            .await;
        assert_eq!(signup.status_code(), 200);

        // A magic-link request for an unknown email writes a
        // `magic_link_requested` row with the `unknown_email` outcome —
        // even though the HTTP response is the same 200 as a known one.
        let unknown_email = "audit-unknown@example.com";
        let magic = request
            .post("/api/auth/magic-link")
            .json(&serde_json::json!({ "email": unknown_email }))
            .await;
        assert_eq!(magic.status_code(), 200);

        // The model sees both rows.
        let rows = AuthEvent::recent(&ctx.db, 100)
            .await
            .expect("recent auth events should query");
        assert!(
            rows.iter()
                .any(|r| r.event == "signup" && r.email.as_deref() == Some(signup_email)),
            "expected a signup auth event for {signup_email}; got {rows:?}"
        );
        assert!(
            rows.iter().any(|r| r.event == "magic_link_requested"
                && r.email.as_deref() == Some(unknown_email)
                && r.detail.as_deref() == Some("unknown_email")),
            "expected an unknown_email magic_link_requested event; got {rows:?}"
        );
        // No row ever carries a token or secret column.
        assert!(
            !rows.iter().any(|r| r
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("token") && d.len() > 32)),
            "audit detail must not leak token-like material"
        );

        // SEC-A2: the system-wide read endpoint is now admin-gated — an
        // unauthenticated caller is refused (`401`), so the emails + outcome
        // markers can't be used as an account-enumeration oracle. (The
        // model-level assertions above already prove the rows exist and
        // carry the expected data; the admin-authorised read path is
        // exercised by the admin controller's own tests.)
        let recent = request.get("/api/auth/audit/recent").await;
        assert_eq!(
            recent.status_code(),
            401,
            "/audit/recent must require a bearer token (SEC-A2)"
        );

        rate_limit::reset(&ctx.db).await.ok();
    })
    .await;
}

/// Pins the GDPR Art. 15 export: it returns the subject's user row,
/// sessions, and audit events — and never any password / api key / token.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn account_export_returns_the_callers_data() {
    // GDPR Art. 15 (right of access): the export gathers the subject's
    // users row, sessions, and auth_events.
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);

        let response = request
            .get("/api/auth/account/export")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(
            response.status_code(),
            200,
            "export should succeed with a bearer token"
        );

        let body: serde_json::Value = serde_json::from_str(&response.text()).unwrap();
        assert_eq!(body["user"]["pid"], logged_in.user.pid.to_string());
        assert_eq!(body["user"]["email"], logged_in.user.email);
        // At least the redemption session is present.
        assert!(
            body["sessions"].as_array().is_some_and(|s| !s.is_empty()),
            "export should include the subject's sessions"
        );
        // The audit trail (signup + redeem) is present.
        assert!(
            body["auth_events"]
                .as_array()
                .is_some_and(|e| !e.is_empty()),
            "export should include the subject's auth events"
        );
        // T-14: the GDPR export surfaces source_ip alongside user_agent.
        assert!(
            body["sessions"][0]["source_ip"].is_string(),
            "export sessions should carry source_ip: {}",
            body["sessions"][0]
        );
        assert!(
            body["auth_events"][0]["source_ip"].is_string(),
            "export auth_events should carry source_ip: {}",
            body["auth_events"][0]
        );
        // No credentials/secrets ever appear.
        let raw = response.text();
        assert!(
            !raw.contains("password"),
            "export must not expose the password"
        );
        assert!(
            !raw.contains("api_key"),
            "export must not expose the api key"
        );
        assert!(
            !raw.contains("\"token\""),
            "export must not expose any token"
        );
    })
    .await;
}

/// Pins that the GDPR account routes (export / per-subject audit /
/// erasure) all require a bearer token (401 without one).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn account_export_and_delete_require_a_bearer_token() {
    request::<App, _, _>(|request, _ctx| async move {
        assert_eq!(
            request.get("/api/auth/account/export").await.status_code(),
            401,
            "export requires a bearer token"
        );
        assert_eq!(
            request.get("/api/auth/account/audit").await.status_code(),
            401,
            "per-subject audit requires a bearer token"
        );
        assert_eq!(
            request.delete("/api/auth/account").await.status_code(),
            401,
            "erasure requires a bearer token"
        );
    })
    .await;
}

/// Pins GDPR Art. 17 erasure end-to-end: the row survives but is
/// soft-deleted + anonymised (tombstone email/name), the original email
/// no longer resolves, all sessions are revoked, an `account_erased`
/// audit row is written, and post-erasure `/me` + export return 401.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn account_erasure_soft_deletes_anonymises_revokes_and_audits() {
    // GDPR Art. 17 (right to erasure): soft-delete + anonymise + revoke
    // sessions + audit; after erasure /me and export are gone.
    use authentication_service::models::{auth_events::Model as AuthEvent, sessions, users};

    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        let pid = logged_in.user.pid;
        let original_email = logged_in.user.email.clone();
        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);

        let erase = request
            .delete("/api/auth/account")
            .add_header(auth_key.clone(), auth_value.clone())
            .await;
        assert_eq!(erase.status_code(), 200, "erasure should succeed");

        // The row survives but is soft-deleted + anonymised.
        let erased = users::Model::find_by_pid(&ctx.db, &pid.to_string())
            .await
            .expect("the row must survive erasure for audit integrity");
        assert!(erased.deleted_at.is_some(), "deleted_at must be stamped");
        assert_ne!(erased.email, original_email, "email must be anonymised");
        assert!(
            erased.email.ends_with("@invalid"),
            "email must be tombstoned"
        );
        assert_eq!(erased.name, "deleted user", "name must be tombstoned");
        // The original email no longer resolves.
        assert!(
            users::Model::find_by_email(&ctx.db, &original_email)
                .await
                .is_err(),
            "the original email must no longer resolve to the account"
        );

        // All sessions are revoked, and — SEC-A7 — their `user_agent` (a
        // retained PII fragment) is scrubbed, not just left behind.
        let sessions = sessions::Model::find_all_by_user_pid(&ctx.db, pid)
            .await
            .expect("sessions should query");
        assert!(
            sessions.iter().all(|s| !s.is_active()),
            "every session must be revoked after erasure"
        );
        assert!(
            sessions.iter().all(|s| s.user_agent.is_none()),
            "SEC-A7: every session's user_agent must be scrubbed"
        );

        // An account_erased audit row was written.
        let events = AuthEvent::for_subject(&ctx.db, pid, &original_email)
            .await
            .expect("subject audit should query");
        assert!(
            events.iter().any(|e| e.event == "account_erased"),
            "an account_erased audit row must be recorded; got {events:?}"
        );
        // SEC-A7: the subject's email must not survive anywhere in the audit
        // trail — every remaining row has its `email` scrubbed to NULL (and
        // the terminal `account_erased` row was written without it).
        assert!(
            events.iter().all(|e| e.email.is_none()),
            "SEC-A7: no auth_events row may retain the erased email; got {events:?}"
        );

        // Post-erasure: /me and export treat the subject as gone (401),
        // even though the bearer token still verifies cryptographically.
        let me = request
            .get("/api/auth/me")
            .add_header(auth_key.clone(), auth_value.clone())
            .await;
        assert_eq!(me.status_code(), 401, "/me must reject an erased account");
        let export = request
            .get("/api/auth/account/export")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(
            export.status_code(),
            401,
            "export must reject an erased account"
        );
    })
    .await;
}

/// AU-G1: GDPR erasure is all or nothing. A trigger makes the **last**
/// step — scrubbing `sessions.user_agent` — fail for this one subject,
/// and the erasure must then leave every earlier step undone too: the
/// sessions still active, the account still un-erased under its original
/// email, and the audit trail's email unscrubbed. Before the fix the
/// three earlier statements had already committed one by one, leaving
/// the subject half erased.
///
/// The trigger fires only on an `UPDATE` that names `user_agent` in its
/// `SET` list, which only the scrub does. It is installed and dropped
/// around the one request, before any assertion, and the suite is
/// `#[serial]`, so it cannot reach another test.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn account_erasure_failing_late_leaves_nothing_changed() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        let pid = logged_in.user.pid;
        let original_email = logged_in.user.email.clone();
        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);

        sqlx::query!(
            "CREATE OR REPLACE FUNCTION au_g1_fail_scrub() RETURNS trigger
                 LANGUAGE plpgsql AS $$
                 BEGIN RAISE EXCEPTION 'AU-G1 test: user_agent scrub refused'; END $$"
        )
        .execute(&ctx.db)
        .await
        .expect("install the failing function");
        sqlx::query!("DROP TRIGGER IF EXISTS au_g1_fail_scrub ON sessions")
            .execute(&ctx.db)
            .await
            .expect("clear any stale trigger");
        sqlx::query!(
            "CREATE TRIGGER au_g1_fail_scrub BEFORE UPDATE OF user_agent ON sessions
                 FOR EACH ROW EXECUTE FUNCTION au_g1_fail_scrub()"
        )
        .execute(&ctx.db)
        .await
        .expect("install the failing trigger");

        let erase = request
            .delete("/api/auth/account")
            .add_header(auth_key.clone(), auth_value.clone())
            .await;

        sqlx::query!("DROP TRIGGER au_g1_fail_scrub ON sessions")
            .execute(&ctx.db)
            .await
            .expect("drop the failing trigger");
        sqlx::query!("DROP FUNCTION au_g1_fail_scrub()")
            .execute(&ctx.db)
            .await
            .expect("drop the failing function");

        assert_eq!(
            erase.status_code(),
            500,
            "a failed scrub must fail the erasure: {}",
            erase.text()
        );

        // Step 1 undone: the sessions are still live.
        let sessions = sessions::Model::find_all_by_user_pid(&ctx.db, pid)
            .await
            .expect("sessions should query");
        assert!(!sessions.is_empty(), "the login session must exist");
        assert!(
            sessions.iter().all(sessions::Model::is_active),
            "no session may be revoked by a failed erasure"
        );
        // Step 2 undone: the account still resolves, un-erased.
        let user = users::Model::find_by_email(&ctx.db, &original_email)
            .await
            .expect("a failed erasure must leave the account under its email");
        assert!(user.deleted_at.is_none(), "deleted_at must not be stamped");
        assert_eq!(user.name, logged_in.user.name, "name must be untouched");
        // Step 3 undone: the audit trail still carries the email.
        let events = AuthEvent::for_subject(&ctx.db, pid, &original_email)
            .await
            .expect("subject audit should query");
        assert!(
            events
                .iter()
                .any(|e| e.email.as_deref() == Some(original_email.as_str())),
            "the audit email scrub must be rolled back; got {events:?}"
        );
        assert!(
            events.iter().all(|e| e.event != "account_erased"),
            "no account_erased row for an erasure that did not happen"
        );
        // Step 4 undone: the rate limiter still counts the address.
        let counted: i64 =
            sqlx::query_scalar("SELECT count(*) FROM auth_rate_limits WHERE email_key = $1")
                .bind(&original_email)
                .fetch_one(&ctx.db)
                .await
                .unwrap();
        assert!(counted > 0, "the rate-limiter delete must be rolled back");

        // The bearer still works, and a retry with the fault gone erases fully.
        let retry = request
            .delete("/api/auth/account")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(retry.status_code(), 200, "the retry should succeed");
        let erased = users::Model::find_by_pid(&ctx.db, &pid.to_string())
            .await
            .expect("the row survives erasure");
        assert!(erased.deleted_at.is_some(), "the retry must erase");
        let sessions = sessions::Model::find_all_by_user_pid(&ctx.db, pid)
            .await
            .expect("sessions should query");
        assert!(
            sessions
                .iter()
                .all(|s| !s.is_active() && s.user_agent.is_none())
        );
    })
    .await;
}

/// spec §13 T-13: every `/api/*` response carries the negotiated
/// `Accepts-version` header, regardless of the handler's own status
/// code. `/api/auth/audit/recent` is admin-gated (`403` for a
/// non-admin bearer), which is exactly the point: the header comes from
/// `require_version_mw` wrapping the whole response, not from the
/// handler body.
///
/// The task text that opened this called for a "DB-free" version of
/// this test; this crate's `request()` harness boots the full axa
/// `App` (a real Postgres connection), so — as every other request
/// test in this file already does — it needs one. There is no DB-free
/// way to exercise a real HTTP round trip through the mounted
/// middleware in this crate; the DB-free half of T-13's acceptance
/// (`resolve_version`'s own unit tests) lives in `src/version.rs`.
#[cfg(feature = "paseto")]
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn api_responses_carry_the_accepts_version_header() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        let (auth_key, auth_value) = prepare_data::auth_header(&logged_in.token);

        let response = request
            .get("/api/auth/audit/recent")
            .add_header(auth_key, auth_value)
            .await;
        assert_eq!(
            response.status_code(),
            403,
            "a non-admin bearer is forbidden from the system-wide audit trail"
        );
        assert_eq!(
            response
                .headers()
                .get("accepts-version")
                .and_then(|v| v.to_str().ok()),
            Some("1.0"),
            "the response must carry the negotiated Accepts-version header"
        );

        // An explicitly-unsupported version is a clean 406, still on the
        // same `/api/*` path.
        let unsupported = request
            .get("/api/auth/audit/recent")
            .add_header(
                axum::http::HeaderName::from_static("accepts-version"),
                axum::http::HeaderValue::from_static("9.9"),
            )
            .await;
        assert_eq!(unsupported.status_code(), 406);
        // The refusal is an RFC 9457 problem naming what is served.
        let problem: serde_json::Value = unsupported.json();
        assert_eq!(problem["code"], "unsupported_api_version");
        assert_eq!(problem["supported"], serde_json::json!(["1.0"]));

        // A non-API path (the published key set) is exempt — no header.
        let keys = request.get("/.well-known/paseto-keys").await;
        assert!(
            keys.headers().get("accepts-version").is_none(),
            "non-API paths must not carry Accepts-version"
        );
    })
    .await;
}

// ---------------------------------------------------------------------------
// DB-free contract assertions (always run).
// ---------------------------------------------------------------------------

/// Pins (DB-free) that the auth route table is mounted under `/api/auth`
/// and exposes every expected path, and that the JWKS route is mounted
/// under `/.well-known/jwks.json`.
#[test]
fn route_table_covers_the_magic_link_surface() {
    let routes = authentication_service::controllers::auth::routes();
    assert_eq!(routes.prefix.as_deref(), Some("/api/auth"));
    let uris: Vec<&str> = routes.handlers.iter().map(|h| h.uri.as_str()).collect();
    for expected in [
        "/signup",
        "/magic-link",
        "/magic-link/{token}",
        "/me",
        "/signout",
        "/audit/recent",
        "/account/export",
        "/account/audit",
        "/account",
    ] {
        assert!(
            uris.contains(&expected),
            "missing route {expected}; have {uris:?}"
        );
    }

    #[cfg(feature = "paseto")]
    {
        let keys = authentication_service::controllers::paseto_keys::routes();
        assert_eq!(keys.prefix.as_deref(), Some("/.well-known"));
        assert!(keys.handlers.iter().any(|h| h.uri == "/paseto-keys"));
    }
    // No `paseto` feature: no token exchange route in the table.
    #[cfg(not(feature = "paseto"))]
    assert!(!uris.contains(&"/token"));
}

/// Pins (DB-free) that the docs routes expose the `OpenAPI` JSON and the
/// Swagger UI page.
#[test]
fn route_table_covers_the_api_docs_surface() {
    let docs = authentication_service::controllers::docs::routes();
    let uris: Vec<&str> = docs.handlers.iter().map(|h| h.uri.as_str()).collect();
    for expected in ["/api-docs/openapi.json", "/swagger-ui"] {
        assert!(
            uris.contains(&expected),
            "missing docs route {expected}; have {uris:?}"
        );
    }
}

/// Pins (DB-free) the `SignupParams` deserialization contract: `name` is
/// optional, but `email` is required.
#[test]
fn signup_params_accept_an_optional_name() {
    use authentication_service::controllers::auth::SignupParams;

    let with_name: SignupParams =
        serde_json::from_value(serde_json::json!({"email": "a@example.com", "name": "A"}))
            .expect("email + name should deserialize");
    assert_eq!(with_name.name.as_deref(), Some("A"));

    let without_name: SignupParams =
        serde_json::from_value(serde_json::json!({"email": "a@example.com"}))
            .expect("name should be optional");
    assert!(without_name.name.is_none());

    serde_json::from_value::<SignupParams>(serde_json::json!({"name": "A"}))
        .expect_err("email should be required");
}

/// Pins (DB-free) that `SignupParams` accepts an optional `locale` field.
#[test]
fn signup_params_accept_an_optional_locale() {
    use authentication_service::controllers::auth::SignupParams;

    let with_locale: SignupParams =
        serde_json::from_value(serde_json::json!({"email": "a@example.com", "locale": "cy"}))
            .expect("email + locale should deserialize");
    assert_eq!(with_locale.locale.as_deref(), Some("cy"));

    let without_locale: SignupParams =
        serde_json::from_value(serde_json::json!({"email": "a@example.com"}))
            .expect("locale should be optional");
    assert!(without_locale.locale.is_none());
}

/// Pins (DB-free) that `MagicLinkParams` accepts an optional `locale` field.
#[test]
fn magic_link_params_accept_an_optional_locale() {
    use authentication_service::controllers::auth::MagicLinkParams;

    let with_locale: MagicLinkParams =
        serde_json::from_value(serde_json::json!({"email": "a@example.com", "locale": "cy"}))
            .expect("email + locale should deserialize");
    assert_eq!(with_locale.locale.as_deref(), Some("cy"));

    let without_locale: MagicLinkParams =
        serde_json::from_value(serde_json::json!({"email": "a@example.com"}))
            .expect("locale should be optional");
    assert!(without_locale.locale.is_none());
}

/// Pins (DB-free) the localized magic-link email bridge that
/// `Emailer::send_magic_link` uses: a request-body `locale` is normalised
/// by `i18n::select_locale`, the chosen catalog entry renders the
/// `{frontend}/verify?token={token}` link into both bodies, and the
/// subject/body language tracks the locale. This pins the
/// `params.locale → select_locale → magic_link_email → render` path at the
/// exact expression the mailer evaluates, without SMTP or a database.
#[test]
fn selected_locale_renders_the_mailer_email_copy() {
    use authentication_service::i18n;

    // The mailer builds this link, then renders the locale's copy onto it.
    let frontend = "https://example.test";
    let token = "magic-token-abc";
    let link = format!("{frontend}/verify?token={token}");

    // A `cy` request renders the Welsh subject + the substituted link.
    let cy_locale = i18n::select_locale(Some("cy-GB"));
    let (cy_subject, cy_text, cy_html) = i18n::magic_link_email(&cy_locale).render(&link);
    assert_eq!(cy_subject, "Eich dolen hud i fewngofnodi");
    assert!(cy_text.contains(&link), "link must appear in the text body");
    assert!(
        cy_html.contains(&format!("href=\"{link}\"")),
        "link must appear in the html body"
    );
    assert!(!cy_text.contains("{link}"), "placeholder must be consumed");
    assert!(cy_text.contains("Cliciwch y ddolen"));

    // An unknown locale falls back to the English subject (still localised
    // at the catalog, never an error or an empty body).
    let fallback_locale = i18n::select_locale(Some("zz"));
    let (en_subject, en_text, _en_html) = i18n::magic_link_email(&fallback_locale).render(&link);
    assert_eq!(en_subject, "Your magic sign-in link");
    assert!(en_text.contains(&link));

    // Absent `locale` (the common request) is English.
    let default_locale = i18n::select_locale(None);
    assert_eq!(
        i18n::magic_link_email(&default_locale).subject,
        "Your magic sign-in link"
    );
}

/// Anti-enumeration is locale-independent: passing an unknown / Welsh /
/// absent `locale` must not change the always-`200` response shape. The
/// email language differs (covered by the un-gated `i18n` unit tests),
/// but the wire response does not.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with: cargo test -- --ignored"]
async fn signup_locale_does_not_change_the_response_shape() {
    request::<App, _, _>(|request, _ctx| async move {
        for locale in [
            serde_json::Value::Null,
            serde_json::json!("cy"),
            serde_json::json!("fr"),
            serde_json::json!("not-a-locale"),
        ] {
            let payload = serde_json::json!({
                "email": "locale-probe@example.com",
                "name": "test",
                "locale": locale,
            });
            let response = request.post("/api/auth/signup").json(&payload).await;
            assert_eq!(
                response.status_code(),
                200,
                "signup must be 200 regardless of locale {locale:?}"
            );
        }
    })
    .await;
}
