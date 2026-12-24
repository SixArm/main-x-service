//! Request tests for handler branches the flow tests in `auth.rs` do not
//! reach: the per-email limit as the endpoints apply it, the default
//! display name, a token outliving its erased account, and the
//! per-subject audit export. DB-gated like the rest of the suite.

use authentication_service::{
    app::App,
    models::{auth_events::Model as AuthEvent, users},
    rate_limit,
};
use axa_test::prelude::*;
use serial_test::serial;

use super::prepare_data;

/// The limiter is tested on its own in `rate_limit.rs`; this pins that both
/// issuance endpoints apply it: past the limit they answer `429`, issue no
/// further link, and record the refusal.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn issuance_endpoints_answer_429_past_the_limit() {
    request::<App, _, _>(|request, ctx| async move {
        for (path, email) in [
            ("/api/auth/signup", "limited-signup@example.com"),
            ("/api/auth/magic-link", "limited-link@example.com"),
        ] {
            let body = serde_json::json!({ "email": email, "name": "limited" });
            if path == "/api/auth/magic-link" {
                // Sign-in issuance needs an existing account.
                users::Model::create_passwordless(&ctx.db, email, "limited")
                    .await
                    .expect("account created");
            }
            for n in 0..rate_limit::MAX_REQUESTS {
                let r = request.post(path).json(&body).await;
                assert_eq!(
                    r.status_code(),
                    200,
                    "{path} request {n} is within the limit"
                );
            }
            let over = request.post(path).json(&body).await;
            assert_eq!(over.status_code(), 429, "{path} past the limit");
            let refused = AuthEvent::recent(&ctx.db, 100)
                .await
                .unwrap()
                .into_iter()
                .filter(|e| e.detail.as_deref() == Some("rate_limited"))
                .count();
            assert!(refused >= 1, "{path}: the refusal is audited");
        }
    })
    .await;
}

/// A name shorter than two characters falls back to the email's local
/// part, and to `user` when that is also too short.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn a_too_short_name_falls_back() {
    request::<App, _, _>(|request, ctx| async move {
        for (email, name, expected) in [
            ("morgan@example.com", Some("M"), "morgan"),
            ("q@example.com", None, "user"),
        ] {
            let body = serde_json::json!({ "email": email, "name": name });
            assert_eq!(
                request
                    .post("/api/auth/signup")
                    .json(&body)
                    .await
                    .status_code(),
                200
            );
            let user = users::Model::find_by_email(&ctx.db, email)
                .await
                .expect("created");
            assert_eq!(user.name, expected, "{email}");
        }
    })
    .await;
}

/// A PASETO still verifies after its account is erased, until it expires;
/// `/me` must refuse to serve the erased subject anyway.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn me_refuses_an_erased_account() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        let (key, value) = prepare_data::auth_header(&logged_in.token);
        let erase = request
            .delete("/api/auth/account")
            .add_header(key.clone(), value.clone())
            .await;
        assert_eq!(erase.status_code(), 200);
        let me = request.get("/api/auth/me").add_header(key, value).await;
        assert_eq!(me.status_code(), 401, "an erased subject is not served");
    })
    .await;
}

/// GDPR Art. 15: the per-subject audit export returns the caller's own
/// events, and none of anyone else's.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn account_audit_returns_only_the_callers_events() {
    request::<App, _, _>(|request, ctx| async move {
        let other = serde_json::json!({ "email": "someone-else@example.com", "name": "other" });
        assert_eq!(
            request
                .post("/api/auth/signup")
                .json(&other)
                .await
                .status_code(),
            200
        );
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        let (key, value) = prepare_data::auth_header(&logged_in.token);
        let response = request
            .get("/api/auth/account/audit")
            .add_header(key, value)
            .await;
        assert_eq!(response.status_code(), 200);
        let text = response.text();
        let rows: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
        assert!(
            !rows.is_empty(),
            "sign-up and sign-in are on the caller's trail"
        );
        assert!(
            !text.contains("someone-else@example.com"),
            "another subject's events leaked: {text}"
        );
    })
    .await;
}

/// The address-retention sweep removes a client address once it is older
/// than the retention period, from audit rows and sessions alike, and
/// leaves a fresh one alone. The rows themselves stay.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn the_address_sweep_removes_only_old_addresses() {
    use authentication_service::{compliance::address_retention, models::sessions};

    request::<App, _, _>(|_request, ctx| async move {
        let user = users::Model::create_passwordless(&ctx.db, "sweep@example.com", "sweep")
            .await
            .unwrap();
        AuthEvent::record_best_effort(
            &ctx.db,
            "signup",
            Some("sweep@example.com"),
            Some(user.pid),
            Some("ok"),
            Some("203.0.113.9"),
        )
        .await;
        sessions::Model::issue(
            &ctx.db,
            "sweep-session",
            user.pid,
            None,
            Some("203.0.113.9".into()),
            serde_json::json!({}),
        )
        .await
        .unwrap();

        assert_eq!(
            address_retention::scrub(&ctx.db, 7).await.unwrap(),
            0,
            "fresh addresses stay"
        );

        sqlx::query("UPDATE auth_events SET created_at = created_at - interval '30 days'")
            .execute(&ctx.db)
            .await
            .unwrap();
        sqlx::query("UPDATE sessions SET created_at = created_at - interval '30 days'")
            .execute(&ctx.db)
            .await
            .unwrap();
        assert_eq!(
            address_retention::scrub(&ctx.db, 7).await.unwrap(),
            2,
            "one row in each table"
        );
        let remaining: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM auth_events WHERE source_ip IS NOT NULL)
                  + (SELECT count(*) FROM sessions WHERE source_ip IS NOT NULL)",
        )
        .fetch_one(&ctx.db)
        .await
        .unwrap();
        assert_eq!(remaining, 0);
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM auth_events")
            .fetch_one(&ctx.db)
            .await
            .unwrap();
        assert!(rows >= 1, "the audit row itself survives");
    })
    .await;
}

/// How many rate-limiter rows there are for `key`.
async fn limiter_rows(ctx: &axa::AppContext, key: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM auth_rate_limits WHERE email_key = $1")
        .bind(key)
        .fetch_one(&ctx.db)
        .await
        .unwrap()
}

/// An address too long to be deliverable gets the answer an unknown one
/// gets, and is neither rate-limited nor stored. The longest allowed one
/// still is.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn an_overlong_email_is_answered_as_usual_and_stored_nowhere() {
    request::<App, _, _>(|request, ctx| async move {
        let domain = "@example.com";
        let of_length = |bytes: usize| format!("{}{domain}", "a".repeat(bytes - domain.len()));

        for path in ["/api/auth/signup", "/api/auth/magic-link"] {
            let usual = request
                .post(path)
                .json(&serde_json::json!({ "email": of_length(254) }))
                .await;
            let events = AuthEvent::recent(&ctx.db, 100).await.unwrap().len();
            assert!(events >= 1, "{path}: an allowed address is audited");

            for bytes in [255, 20_000] {
                let overlong = request
                    .post(path)
                    .json(&serde_json::json!({ "email": of_length(bytes) }))
                    .await;
                assert_eq!(overlong.status_code(), 200, "{path} {bytes}");
                assert_eq!(overlong.status_code(), usual.status_code());
                assert_eq!(overlong.text(), usual.text(), "{path} {bytes}");
                let names = |r: &axum_test::TestResponse| {
                    let mut names: Vec<_> = r.headers().keys().cloned().collect();
                    names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                    names
                };
                assert_eq!(names(&overlong), names(&usual), "{path} {bytes}");
                assert_eq!(
                    AuthEvent::recent(&ctx.db, 100).await.unwrap().len(),
                    events,
                    "{path} {bytes}: no audit row"
                );
                assert_eq!(limiter_rows(&ctx, &of_length(bytes)).await, 0);
            }
        }
        assert_eq!(limiter_rows(&ctx, &of_length(254)).await, 2);
    })
    .await;
}

/// GDPR Art. 17: erasure also removes the address from the rate limiter,
/// under the key it is stored by, and no one else's.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn erasure_removes_the_address_from_the_rate_limiter() {
    request::<App, _, _>(|request, ctx| async move {
        let logged_in = prepare_data::init_user_login(&request, &ctx).await;
        rate_limit::check(&ctx.db, "someone-else@example.com")
            .await
            .expect("within quota");
        let key = rate_limit::normalize_key(&logged_in.user.email);
        assert!(
            limiter_rows(&ctx, &key).await >= 1,
            "sign-up was counted against the address"
        );

        let (name, value) = prepare_data::auth_header(&logged_in.token);
        let erase = request
            .delete("/api/auth/account")
            .add_header(name, value)
            .await;
        assert_eq!(erase.status_code(), 200);

        assert_eq!(limiter_rows(&ctx, &key).await, 0);
        assert_eq!(limiter_rows(&ctx, "someone-else@example.com").await, 1);
    })
    .await;
}

/// The hourly sweep drops rate-limiter rows past the window, whoever they
/// belong to, and keeps those still counted.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn the_sweep_drops_rate_limiter_rows_past_the_window() {
    use authentication_service::compliance::address_retention;

    request::<App, _, _>(|_request, ctx| async move {
        let now = chrono::Utc::now();
        let window = chrono::Duration::from_std(rate_limit::WINDOW).unwrap();
        let aged = now - window - chrono::Duration::minutes(1);
        rate_limit::check_at(&ctx.db, "aged@example.com", aged)
            .await
            .expect("within quota");
        rate_limit::check_at(&ctx.db, "fresh@example.com", now)
            .await
            .expect("within quota");

        address_retention::scrub(&ctx.db, 7).await.unwrap();

        assert_eq!(limiter_rows(&ctx, "aged@example.com").await, 0);
        assert_eq!(limiter_rows(&ctx, "fresh@example.com").await, 1);
    })
    .await;
}

/// A display name past the text cap is ignored, like one that is too short:
/// the account gets the default name and the usual answer.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test -- --ignored"]
async fn an_overlong_name_is_not_stored() {
    request::<App, _, _>(|request, ctx| async move {
        let email = "long-name@example.com";
        let response = request
            .post("/api/auth/signup")
            .json(&serde_json::json!({ "email": email, "name": "n".repeat(1025) }))
            .await;
        assert_eq!(response.status_code(), 200);
        let user = users::Model::find_by_email(&ctx.db, email)
            .await
            .expect("signup should create the user");
        assert_eq!(user.name, "long-name");
    })
    .await;
}
