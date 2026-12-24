//! OIDC identity federation (EV-2) request tests. `#[ignore]`d: needs
//! PostgreSQL. Run with `cargo test --features oidc -- --ignored`.
//!
//! A minimal stub IdP is served from a local ephemeral-port HTTP
//! listener (mirroring `tests/enforcement.rs`'s PASETO key-set stub):
//! `/.well-known/openid-configuration`, `/jwks`, and `/token`. Its ID
//! tokens are signed ES256 (P-256 ECDSA) — a pure-Rust algorithm with
//! no `rsa`/RUSTSEC-2023-0071 exposure, dev-dependency only.

use authentication_service::app::App;
use axa_test::prelude::*;
use axum::Json;
use axum::extract::State;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use serial_test::serial;
use std::sync::Arc;

/// A fixed, deterministic P-256 seed — test-only, never a real key.
const SEED: [u8; 32] = [7; 32];

fn signing_key() -> SigningKey {
    SigningKey::from_bytes((&SEED).into()).expect("valid seed")
}

fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Sign `claims` as a compact ES256 JWT.
fn sign_id_token(claims: &Value, kid: &str) -> String {
    let header = json!({ "alg": "ES256", "typ": "JWT", "kid": kid });
    let signing_input = format!(
        "{}.{}",
        b64url(header.to_string().as_bytes()),
        b64url(claims.to_string().as_bytes())
    );
    let signature: Signature = signing_key().sign(signing_input.as_bytes());
    format!("{signing_input}.{}", b64url(&signature.to_bytes()))
}

/// The JWK for the stub IdP's public key.
fn jwk(kid: &str) -> Value {
    let point = signing_key().verifying_key().to_sec1_point(false);
    let (x, y) = (
        point.x().expect("uncompressed point has x"),
        point.y().expect("uncompressed point has y"),
    );
    json!({
        "kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256",
        "kid": kid, "x": b64url(x), "y": b64url(y),
    })
}

/// Shared state for the stub IdP: the next ID token it should hand
/// back from `/token` (set by the test, read once).
#[derive(Clone)]
struct StubState {
    id_token: Arc<std::sync::Mutex<Option<String>>>,
}

/// Serve a minimal stub OIDC provider. Returns the issuer base URL.
async fn serve_stub_idp() -> (String, StubState) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    let issuer = format!("http://{addr}");
    let state = StubState {
        id_token: Arc::new(std::sync::Mutex::new(None)),
    };

    let discovery_issuer = issuer.clone();
    let app_state = state.clone();
    let app = axum::Router::new()
        .route(
            "/.well-known/openid-configuration",
            axum::routing::get(move || {
                let issuer = discovery_issuer.clone();
                async move {
                    Json(json!({
                        "issuer": issuer,
                        "authorization_endpoint": format!("{issuer}/authorize"),
                        "token_endpoint": format!("{issuer}/token"),
                        "jwks_uri": format!("{issuer}/jwks"),
                        "response_types_supported": ["code"],
                        "subject_types_supported": ["public"],
                        "id_token_signing_alg_values_supported": ["ES256"],
                    }))
                }
            }),
        )
        .route(
            "/jwks",
            axum::routing::get(|| async { Json(json!({ "keys": [jwk("test-kid")] })) }),
        )
        .route(
            "/token",
            axum::routing::post(move |State(state): State<StubState>| async move {
                let id_token = state
                    .id_token
                    .lock()
                    .expect("lock")
                    .clone()
                    .expect("test set an ID token before exercising /token");
                Json(json!({
                    "access_token": "stub-access-token",
                    "token_type": "Bearer",
                    "id_token": id_token,
                    "expires_in": 300,
                }))
            }),
        )
        .with_state(app_state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve stub IdP");
    });
    (issuer, state)
}

/// Configure the OIDC env vars for one test. Cleared at the end by
/// the caller (`#[serial]` avoids cross-test races on these globals —
/// `OidcConfig::from_env` reads them fresh per request, so there is no
/// boot-time-only cache to contend with, unlike the PASETO verifier).
fn set_oidc_env(issuer: &str, redirect: &str, claim_map: Option<&str>, jit: bool) {
    // SAFETY: `tests/` binaries are not subject to the lib crate's
    // `#![forbid(unsafe_code)]`; `#[serial]` on every test in this
    // file prevents concurrent env mutation.
    unsafe {
        std::env::set_var("AUTH_OIDC_ISSUER_URL", issuer);
        std::env::set_var("AUTH_OIDC_CLIENT_ID", "test-client");
        std::env::set_var("AUTH_OIDC_CLIENT_SECRET", "test-secret");
        std::env::set_var("AUTH_OIDC_REDIRECT_URL", redirect);
        if let Some(map) = claim_map {
            std::env::set_var("AUTH_OIDC_CLAIM_MAP", map);
        } else {
            std::env::remove_var("AUTH_OIDC_CLAIM_MAP");
        }
        std::env::set_var("AUTH_OIDC_JIT_PROVISIONING", if jit { "1" } else { "0" });
    }
}

fn clear_oidc_env() {
    // SAFETY: see `set_oidc_env`.
    unsafe {
        std::env::remove_var("AUTH_OIDC_ISSUER_URL");
        std::env::remove_var("AUTH_OIDC_CLIENT_ID");
        std::env::remove_var("AUTH_OIDC_CLIENT_SECRET");
        std::env::remove_var("AUTH_OIDC_REDIRECT_URL");
        std::env::remove_var("AUTH_OIDC_CLAIM_MAP");
        std::env::remove_var("AUTH_OIDC_JIT_PROVISIONING");
        std::env::remove_var("AUTH_OIDC_REQUIRED_AMR");
        std::env::remove_var("AUTH_OIDC_REQUIRED_ACR");
        std::env::remove_var("AUTH_OIDC_CLAIM_MAP_FILE");
        std::env::remove_var("AUTH_ADMIN_REQUIRE_EXPIRY");
    }
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn both_routes_are_404_when_federation_is_unconfigured() {
    clear_oidc_env();
    request::<App, _, _>(|request, _ctx| async move {
        assert_eq!(request.get("/api/auth/oidc/login").await.status_code(), 404);
        assert_eq!(
            request
                .get("/api/auth/oidc/callback?code=x&state=y")
                .await
                .status_code(),
            404
        );
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn login_redirects_to_the_idp_with_pkce_state_and_nonce() {
    let (issuer, _state) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        None,
        false,
    );
    request::<App, _, _>(|request, _ctx| async move {
        let response = request.get("/api/auth/oidc/login").await;
        assert_eq!(response.status_code(), 303);
        let location = response
            .header("location")
            .to_str()
            .expect("location header")
            .to_string();
        assert!(
            location.starts_with(&format!("{issuer}/authorize")),
            "{location}"
        );
        assert!(location.contains("code_challenge="));
        assert!(location.contains("state="));
        assert!(location.contains("nonce="));
        let set_cookie = response
            .header("set-cookie")
            .to_str()
            .expect("cookie")
            .to_string();
        assert!(set_cookie.starts_with("__Host-mxi_oidc_flow="));
        assert!(set_cookie.contains("HttpOnly"));
    })
    .await;
    clear_oidc_env();
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
// `return_url` is the same per-app SSO knob `MagicLinkParams::return_url`
// already gives the magic-link flow: honoured only when it exactly
// matches `AUTH_ALLOWED_FRONTENDS`, carried in the flow cookie across
// the round trip to the stub IdP, and used as the bridge's `/verify`
// base instead of the family-wide `FRONTEND_URL` default.
async fn login_return_url_is_carried_into_the_bridge_when_allow_listed() {
    use authentication_service::models::users;

    let (issuer, stub) = serve_stub_idp().await;
    let redirect_url = "http://localhost:3000/api/auth/oidc/callback";
    set_oidc_env(&issuer, redirect_url, None, false);
    // SAFETY: see `set_oidc_env`; `#[serial]` prevents cross-test races.
    unsafe {
        std::env::set_var("AUTH_ALLOWED_FRONTENDS", "https://portfolio.example.com");
    }

    request::<App, _, _>(|request, ctx| async move {
        let email = "sso.user@example.com";
        users::Model::create_passwordless(&ctx.db, email, "SSO User")
            .await
            .expect("seed an existing account (JIT is off)");

        let login_response = request
            .get("/api/auth/oidc/login?return_url=https://portfolio.example.com")
            .await;
        let location = login_response
            .header("location")
            .to_str()
            .expect("location")
            .to_string();
        let parsed = url::Url::parse(&location).expect("valid authorize URL");
        let query: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        let state = query.get("state").expect("state").clone();
        let nonce = query.get("nonce").expect("nonce").clone();
        let flow_cookie = login_response
            .header("set-cookie")
            .to_str()
            .expect("cookie")
            .split(';')
            .next()
            .expect("cookie pair")
            .to_string();

        let now = chrono::Utc::now().timestamp();
        let claims = json!({
            "iss": issuer, "sub": "idp-subject-456", "aud": "test-client",
            "exp": now + 300, "iat": now, "nonce": nonce,
            "email": email, "email_verified": true,
        });
        *stub.id_token.lock().expect("lock") = Some(sign_id_token(&claims, "test-kid"));

        let callback_response = request
            .get(&format!(
                "/api/auth/oidc/callback?code=stub-code&state={state}"
            ))
            .add_header(
                axum::http::header::COOKIE,
                flow_cookie.parse::<axum::http::HeaderValue>().unwrap(),
            )
            .await;
        assert_eq!(callback_response.status_code(), 303);
        let bridge_location = callback_response
            .header("location")
            .to_str()
            .expect("bridge redirect")
            .to_string();
        assert!(
            bridge_location.starts_with("https://portfolio.example.com/verify?token="),
            "{bridge_location}"
        );
    })
    .await;

    // SAFETY: see `set_oidc_env`.
    unsafe {
        std::env::remove_var("AUTH_ALLOWED_FRONTENDS");
    }
    clear_oidc_env();
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_refuses_a_state_mismatch_before_ever_calling_the_idp() {
    let (issuer, _state) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        None,
        false,
    );
    request::<App, _, _>(|request, _ctx| async move {
        let login_response = request.get("/api/auth/oidc/login").await;
        let flow_cookie = login_response
            .header("set-cookie")
            .to_str()
            .expect("cookie")
            .split(';')
            .next()
            .expect("cookie pair")
            .to_string();
        let response = request
            .get("/api/auth/oidc/callback?code=whatever&state=not-the-real-state")
            .add_header(
                axum::http::header::COOKIE,
                flow_cookie.parse::<axum::http::HeaderValue>().unwrap(),
            )
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
    clear_oidc_env();
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_reports_an_idp_error_without_touching_the_token_endpoint() {
    let (issuer, _state) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        None,
        false,
    );
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .get("/api/auth/oidc/callback?error=access_denied")
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
    clear_oidc_env();
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
// The full round trip: login -> a real ES256-signed ID token from the
// stub IdP -> callback verifies it (signature + nonce, via
// `openidconnect`'s own verifier) -> claims map to attrs -> the
// existing account is found (JIT off, the safer default) -> a
// magic-link bridge token -> the front end's `/verify` BFF route would
// consume it via `GET /api/auth/magic-link/{token}`, exactly as it
// already does for a real magic-link sign-in (this test drives that
// second hop directly, the way the BFF's server-side `fetch` would).
// This is the one test that proves the whole sequence is wired
// correctly end to end, not just that each piece type-checks.
async fn callback_establishes_a_session_from_a_real_signed_id_token() {
    use authentication_service::models::users;

    let (issuer, stub) = serve_stub_idp().await;
    let redirect_url = "http://localhost:3000/api/auth/oidc/callback";
    set_oidc_env(&issuer, redirect_url, Some(r#"{"dept":"dept"}"#), false);

    request::<App, _, _>(|request, ctx| async move {
        let email = "federated.user@example.com";
        users::Model::create_passwordless(&ctx.db, email, "Federated User")
            .await
            .expect("seed an existing account (JIT is off)");

        let login_response = request.get("/api/auth/oidc/login").await;
        let location = login_response
            .header("location")
            .to_str()
            .expect("location")
            .to_string();
        let parsed = url::Url::parse(&location).expect("valid authorize URL");
        let query: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        let state = query.get("state").expect("state").clone();
        let nonce = query.get("nonce").expect("nonce").clone();
        let flow_cookie = login_response
            .header("set-cookie")
            .to_str()
            .expect("cookie")
            .split(';')
            .next()
            .expect("cookie pair")
            .to_string();

        let now = chrono::Utc::now().timestamp();
        let claims = json!({
            "iss": issuer,
            "sub": "idp-subject-123",
            "aud": "test-client",
            "exp": now + 300,
            "iat": now,
            "nonce": nonce,
            "email": email,
            "email_verified": true,
            "dept": "cardiology",
        });
        *stub.id_token.lock().expect("lock") = Some(sign_id_token(&claims, "test-kid"));

        let callback_response = request
            .get(&format!(
                "/api/auth/oidc/callback?code=stub-code&state={state}"
            ))
            .add_header(
                axum::http::header::COOKIE,
                flow_cookie.parse::<axum::http::HeaderValue>().unwrap(),
            )
            .await;
        assert_eq!(
            callback_response.status_code(),
            303,
            "{:?}",
            callback_response.text()
        );

        // The callback redirects the *browser* to the front end's own
        // `/verify?token=…` — it cannot set a usable session cookie
        // itself, since `__Host-mxi_session` is host-locked to this
        // service's own origin and the browser is about to leave it
        // (see this module's `src/controllers/oidc.rs` doc comment).
        let bridge_location = callback_response
            .header("location")
            .to_str()
            .expect("a bridge redirect was set")
            .to_string();
        assert!(
            bridge_location.starts_with("http://localhost:5173/verify?token="),
            "{bridge_location}"
        );
        let bridge_token = bridge_location
            .split("token=")
            .nth(1)
            .expect("token query param")
            .to_string();

        // No flow cookie survives the bridge — a replay of the callback
        // URL (e.g. a browser back button) cannot mint a second bridge.
        let cleared_flow = callback_response
            .header("set-cookie")
            .to_str()
            .expect("the flow cookie is cleared")
            .to_string();
        assert!(cleared_flow.starts_with("__Host-mxi_oidc_flow=;"));

        // This is exactly the server-to-server call the front end's
        // `/verify` BFF route makes (`src/lib/server/auth.ts`'s
        // `verifyMagicLink`) — same endpoint a real magic-link sign-in
        // consumes, now reused as the OIDC session-establishment hop.
        let verify_response = request
            .get(&format!("/api/auth/magic-link/{bridge_token}"))
            .await;
        assert_eq!(verify_response.status_code(), 200);
        let session_cookie = verify_response
            .header("set-cookie")
            .to_str()
            .expect("a session cookie was set")
            .to_string();
        assert!(session_cookie.contains("__Host-mxi_session="));

        let updated = users::Model::find_by_email(&ctx.db, email)
            .await
            .expect("account still exists");
        assert_eq!(
            updated.attrs().get("dept"),
            Some(&vec!["cardiology".to_string()]),
            "the mapped claim landed in users.attributes"
        );
    })
    .await;
    clear_oidc_env();
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_without_a_flow_cookie_is_refused() {
    let (issuer, _state) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        None,
        false,
    );
    request::<App, _, _>(|request, _ctx| async move {
        let response = request
            .get("/api/auth/oidc/callback?code=whatever&state=whatever")
            .await;
        assert_eq!(response.status_code(), 401);
    })
    .await;
    clear_oidc_env();
}

/// Drive login, then a callback carrying a signed ID token for `email`,
/// and return the callback response.
async fn callback_for(
    request: &TestServer,
    issuer: &str,
    stub: &StubState,
    email: &str,
) -> axum_test::TestResponse {
    callback_with_claims(request, issuer, stub, email, json!({})).await
}

/// [`callback_for`], with `extra` claims in the ID token.
async fn callback_with_claims(
    request: &TestServer,
    issuer: &str,
    stub: &StubState,
    email: &str,
    extra: Value,
) -> axum_test::TestResponse {
    let login = request.get("/api/auth/oidc/login").await;
    let location = login.header("location").to_str().unwrap().to_string();
    let query: std::collections::HashMap<_, _> = url::Url::parse(&location)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    let flow_cookie = login
        .header("set-cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let now = chrono::Utc::now().timestamp();
    let mut claims = json!({
        "iss": issuer, "sub": "idp-subject-jit", "aud": "test-client",
        "exp": now + 300, "iat": now, "nonce": query["nonce"],
        "email": email, "email_verified": true,
    });
    for (name, value) in extra.as_object().expect("extra claims are an object") {
        claims[name] = value.clone();
    }
    *stub.id_token.lock().expect("lock") = Some(sign_id_token(&claims, "test-kid"));
    request
        .get(&format!(
            "/api/auth/oidc/callback?code=stub-code&state={}",
            query["state"]
        ))
        .add_header(
            axum::http::header::COOKIE,
            flow_cookie.parse::<axum::http::HeaderValue>().unwrap(),
        )
        .await
}

/// The shipped default: an IdP identity with no local account is refused
/// with a named `403`, the refusal is audited, and no account is created.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_refuses_an_unknown_identity_when_jit_is_off() {
    use authentication_service::models::{auth_events::Model as AuthEvent, users};

    let (issuer, stub) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        None,
        false,
    );
    request::<App, _, _>(|request, ctx| async move {
        let email = "stranger@example.com";
        let response = callback_for(&request, &issuer, &stub, email).await;
        assert_eq!(response.status_code(), 403, "{}", response.text());
        assert!(
            users::Model::find_by_email(&ctx.db, email).await.is_err(),
            "no account made"
        );
        let audited = AuthEvent::recent(&ctx.db, 50)
            .await
            .unwrap()
            .into_iter()
            .any(|e| e.event == "oidc_sign_in" && e.detail.as_deref() == Some("no_account"));
        assert!(audited, "the refusal is audited");
    })
    .await;
    clear_oidc_env();
}

/// With JIT opted in, the same identity gets an account and the bridge.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_provisions_an_unknown_identity_when_jit_is_on() {
    use authentication_service::models::users;

    let (issuer, stub) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        None,
        true,
    );
    request::<App, _, _>(|request, ctx| async move {
        let email = "newcomer@example.com";
        let response = callback_for(&request, &issuer, &stub, email).await;
        assert_eq!(response.status_code(), 303, "{}", response.text());
        assert!(
            users::Model::find_by_email(&ctx.db, email).await.is_ok(),
            "account provisioned"
        );
    })
    .await;
    clear_oidc_env();
}

/// NW-2: when `AUTH_OIDC_REQUIRED_AMR` is configured, an ID token lacking an
/// accepted MFA `amr` value is refused with `403`, audited as `mfa_required`
/// without updating user attributes or issuing a bridge token, and an ID token
/// carrying `["pwd", "mfa"]` succeeds.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_enforces_required_amr_mfa_and_audits_refusal() {
    use authentication_service::models::{auth_events::Model as AuthEvent, users};

    let (issuer, stub) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        Some(r#"{"dept":"dept"}"#),
        false,
    );
    // SAFETY: see `set_oidc_env`; `#[serial]` prevents cross-test races.
    unsafe {
        std::env::set_var("AUTH_OIDC_REQUIRED_AMR", "mfa,hwk");
    }

    request::<App, _, _>(|request, ctx| async move {
        let email = "mfa.user@example.com";
        users::Model::create_passwordless(&ctx.db, email, "MFA User")
            .await
            .expect("seed user");

        let complete_with_amr = |amr: Value| {
            let request = &request;
            let issuer = &issuer;
            let stub = &stub;
            async move {
                let login = request.get("/api/auth/oidc/login").await;
                let location = login.header("location").to_str().unwrap().to_string();
                let query: std::collections::HashMap<_, _> = url::Url::parse(&location)
                    .unwrap()
                    .query_pairs()
                    .into_owned()
                    .collect();
                let flow_cookie = login
                    .header("set-cookie")
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_string();
                let now = chrono::Utc::now().timestamp();
                let claims = json!({
                    "iss": issuer, "sub": "idp-subject-mfa", "aud": "test-client",
                    "exp": now + 300, "iat": now, "nonce": query["nonce"],
                    "email": email, "email_verified": true,
                    "dept": "cardiology",
                    "amr": amr,
                });
                *stub.id_token.lock().expect("lock") = Some(sign_id_token(&claims, "test-kid"));
                request
                    .get(&format!(
                        "/api/auth/oidc/callback?code=stub-code&state={}",
                        query["state"]
                    ))
                    .add_header(
                        axum::http::header::COOKIE,
                        flow_cookie.parse::<axum::http::HeaderValue>().unwrap(),
                    )
                    .await
            }
        };

        // 1. Single-factor `["pwd"]` is refused with 403 and audited as `mfa_required`.
        let denied = complete_with_amr(json!(["pwd"])).await;
        assert_eq!(denied.status_code(), 403, "{}", denied.text());
        let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
        assert_eq!(
            user.attributes,
            json!({}),
            "attributes must not be updated when MFA fails"
        );
        let audited = AuthEvent::recent(&ctx.db, 50)
            .await
            .unwrap()
            .into_iter()
            .any(|e| e.event == "oidc_sign_in" && e.detail.as_deref() == Some("mfa_required"));
        assert!(audited, "MFA refusal must be audited");

        // 2. Multi-factor `["pwd", "mfa"]` succeeds and redirects to /verify bridge.
        let allowed = complete_with_amr(json!(["pwd", "mfa"])).await;
        assert_eq!(allowed.status_code(), 303, "{}", allowed.text());
    })
    .await;
    clear_oidc_env();
}

/// The details of the `event` audit rows, newest first.
async fn audited(ctx: &axa::AppContext, event: &str) -> Vec<String> {
    authentication_service::models::auth_events::Model::recent(&ctx.db, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.event == event)
        .filter_map(|e| e.detail)
        .collect()
}

/// `AUTH_ADMIN_REQUIRE_EXPIRY` holds for an identity provider too: a mapped
/// `access=admin` is withheld and the rest is stored. A change of
/// attributes is audited once, and signing in again unchanged is not.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_withholds_a_standing_admin_and_audits_the_assignment() {
    use authentication_service::models::users;

    let (issuer, stub) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        Some(r#"{"role":"access","dept":"dept"}"#),
        false,
    );
    // SAFETY: see `set_oidc_env`; `#[serial]` prevents cross-test races.
    unsafe {
        std::env::set_var("AUTH_ADMIN_REQUIRE_EXPIRY", "true");
    }
    request::<App, _, _>(|request, ctx| async move {
        let email = "idp.admin@example.com";
        users::Model::create_passwordless(&ctx.db, email, "IdP Admin")
            .await
            .expect("seed user");
        let claims = json!({ "role": ["admin", "write"], "dept": "cardiology" });

        let response = callback_with_claims(&request, &issuer, &stub, email, claims.clone()).await;
        assert_eq!(response.status_code(), 303, "{}", response.text());
        let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
        assert_eq!(
            user.attributes,
            json!({ "access": ["write"], "dept": ["cardiology"] })
        );
        assert_eq!(
            audited(&ctx, "attributes_assigned").await,
            ["op=replace actor=oidc"]
        );
        assert!(
            audited(&ctx, "oidc_sign_in")
                .await
                .contains(&"standing_admin_withheld".to_string())
        );

        // The same claims again change nothing, so no second row.
        let response = callback_with_claims(&request, &issuer, &stub, email, claims).await;
        assert_eq!(response.status_code(), 303, "{}", response.text());
        assert_eq!(audited(&ctx, "attributes_assigned").await.len(), 1);

        // Admin alone leaves no empty `access` key behind.
        let claims = json!({ "role": "admin", "dept": "cardiology" });
        let response = callback_with_claims(&request, &issuer, &stub, email, claims.clone()).await;
        assert_eq!(response.status_code(), 303, "{}", response.text());
        let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
        assert_eq!(user.attributes, json!({ "dept": ["cardiology"] }));

        // Without the policy the same claim is stored, and audited.
        // SAFETY: as above.
        unsafe {
            std::env::set_var("AUTH_ADMIN_REQUIRE_EXPIRY", "false");
        }
        let response = callback_with_claims(&request, &issuer, &stub, email, claims).await;
        assert_eq!(response.status_code(), 303, "{}", response.text());
        let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
        assert_eq!(
            user.attributes,
            json!({ "access": ["admin"], "dept": ["cardiology"] })
        );
        assert_eq!(audited(&ctx, "attributes_assigned").await.len(), 3);
    })
    .await;
    clear_oidc_env();
}

/// With no usable claim map (unset, blank, empty, malformed, or a file
/// that cannot be read) a sign-in leaves the operator's attributes and the
/// user's live sessions alone.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_leaves_attributes_alone_without_a_usable_claim_map() {
    use authentication_service::models::{sessions, users};

    let (issuer, stub) = serve_stub_idp().await;
    request::<App, _, _>(|request, ctx| async move {
        let email = "operator.assigned@example.com";
        let assigned = json!({ "access": ["write"], "dept": ["oncology"] });
        let user = users::Model::create_passwordless(&ctx.db, email, "Assigned")
            .await
            .expect("seed user")
            .set_attributes(&ctx.db, assigned.clone())
            .await
            .expect("operator assigns attributes");
        sessions::Model::issue(&ctx.db, "live-session", user.pid, None, None, json!({}))
            .await
            .expect("a live session");

        let missing_file = "/nonexistent/claim-map.json";
        for (map, map_file) in [
            (None, None),
            (Some(" "), None),
            (Some("{}"), None),
            (Some("{not json"), None),
            (Some(r#"{"dept":["dept"]}"#), None),
            (Some(r#"{"dept":"dept"}"#), Some(missing_file)),
        ] {
            set_oidc_env(
                &issuer,
                "http://localhost:3000/api/auth/oidc/callback",
                map,
                false,
            );
            if let Some(path) = map_file {
                // SAFETY: see `set_oidc_env`.
                unsafe {
                    std::env::set_var("AUTH_OIDC_CLAIM_MAP_FILE", path);
                }
            }
            let claims = json!({ "dept": "cardiology" });
            let response = callback_with_claims(&request, &issuer, &stub, email, claims).await;
            assert_eq!(response.status_code(), 303, "{map:?}: {}", response.text());
            let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
            assert_eq!(user.attributes, assigned, "{map:?} {map_file:?}");
            assert!(
                sessions::Model::find_all_by_user_pid(&ctx.db, user.pid)
                    .await
                    .unwrap()
                    .iter()
                    .all(sessions::Model::is_active),
                "{map:?} {map_file:?}: sessions stay live"
            );
        }
        assert!(audited(&ctx, "attributes_assigned").await.is_empty());
    })
    .await;
    clear_oidc_env();
}

/// A sign-in whose claims yield the attributes the user already has changes
/// nothing: their other sessions stay live. A changed or withdrawn claim
/// does revoke them, since each holds a copy of the old attributes, and a
/// withdrawn claim removes the attribute it maps to (UPD-7).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_revokes_sessions_only_when_the_attributes_change() {
    use authentication_service::models::{sessions, users};

    let (issuer, stub) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        Some(r#"{"groups":"team","dept":"dept"}"#),
        false,
    );
    request::<App, _, _>(|request, ctx| async move {
        let email = "two.devices@example.com";
        let user = users::Model::create_passwordless(&ctx.db, email, "Two Devices")
            .await
            .expect("seed user")
            .set_attributes(
                &ctx.db,
                json!({ "team": ["a", "b"], "dept": ["cardiology"] }),
            )
            .await
            .expect("stored attributes");

        for (claims, stored, stays_live) in [
            // The same groups in another order are the same attributes.
            (
                json!({ "groups": ["b", "a"], "dept": "cardiology" }),
                json!({ "team": ["a", "b"], "dept": ["cardiology"] }),
                true,
            ),
            (
                json!({ "groups": ["a"], "dept": "cardiology" }),
                json!({ "team": ["a"], "dept": ["cardiology"] }),
                false,
            ),
            // `dept` is gone from the token, so it is gone from the user.
            (json!({ "groups": ["a"] }), json!({ "team": ["a"] }), false),
        ] {
            let sid = format!("session for {claims}");
            sessions::Model::issue(&ctx.db, &sid, user.pid, None, None, json!({}))
                .await
                .expect("a live session");
            let response =
                callback_with_claims(&request, &issuer, &stub, email, claims.clone()).await;
            assert_eq!(response.status_code(), 303, "{claims}: {}", response.text());
            let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
            assert_eq!(user.attributes, stored, "{claims}");
            let live = sessions::Model::find_all_by_user_pid(&ctx.db, user.pid)
                .await
                .unwrap()
                .iter()
                .any(sessions::Model::is_active);
            assert_eq!(live, stays_live, "{claims}");
        }
        assert_eq!(audited(&ctx, "attributes_assigned").await.len(), 2);
    })
    .await;
    clear_oidc_env();
}

/// A claim map that names no usable attribute can say nothing about the
/// user, so the sign-in is refused: applying it would clear their attributes,
/// and ignoring it would keep a privilege the identity provider may have
/// withdrawn. Nothing changes, and no account is provisioned (UPD-7).
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (config/test.yaml); run with `cargo test --features oidc -- --ignored`"]
async fn callback_refuses_a_claim_map_with_no_usable_attribute() {
    use authentication_service::models::{sessions, users};

    let (issuer, stub) = serve_stub_idp().await;
    set_oidc_env(
        &issuer,
        "http://localhost:3000/api/auth/oidc/callback",
        Some(r#"{"dept":"Dept","mail":"email"}"#),
        true,
    );
    request::<App, _, _>(|request, ctx| async move {
        let email = "operator.assigned@example.com";
        let assigned = json!({ "access": ["write"], "dept": ["oncology"] });
        let user = users::Model::create_passwordless(&ctx.db, email, "Assigned")
            .await
            .expect("seed user")
            .set_attributes(&ctx.db, assigned.clone())
            .await
            .expect("operator assigns attributes");
        sessions::Model::issue(&ctx.db, "live-session", user.pid, None, None, json!({}))
            .await
            .expect("a live session");

        let claims = json!({ "dept": "cardiology" });
        let response = callback_with_claims(&request, &issuer, &stub, email, claims.clone()).await;
        assert_eq!(response.status_code(), 500, "{}", response.text());
        let user = users::Model::find_by_email(&ctx.db, email).await.unwrap();
        assert_eq!(user.attributes, assigned);
        assert!(
            sessions::Model::find_all_by_user_pid(&ctx.db, user.pid)
                .await
                .unwrap()
                .iter()
                .all(sessions::Model::is_active)
        );
        assert_eq!(audited(&ctx, "oidc_sign_in").await, ["claim_map_unusable"]);

        let newcomer = "new.starter@example.com";
        let response = callback_with_claims(&request, &issuer, &stub, newcomer, claims).await;
        assert_eq!(response.status_code(), 500, "{}", response.text());
        assert!(
            users::Model::find_by_email(&ctx.db, newcomer)
                .await
                .is_err()
        );
    })
    .await;
    clear_oidc_env();
}
