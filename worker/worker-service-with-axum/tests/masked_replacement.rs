//! A caller who sees a worker masked cannot replace it: sending the masked
//! view back would store the redacted values over the real ones. The refusal is
//! decided on the locked row, for every field group a replacement writes.
//!
//! DB-gated; its own binary, since the flag and the policy are read once
//! per process.

#![allow(unsafe_code)]
#![cfg(feature = "paseto")]

mod common;

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;
use worker_service::api::rest::AppState;
use worker_service::db::AuditContext;
use worker_service::models::{Gender, HumanName, Worker};

/// Throwaway Ed25519 seed for test tokens; never used in production.
const SEED: [u8; 32] = [97; 32];
const TAX_ID: &str = "123-45-6789";

fn keys_and_kid() -> (Value, String) {
    let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
    let keys = json!({
        "keys": [{ "kty": "OKP", "crv": "Ed25519", "use": "sig",
                   "kid": kid, "x": URL_SAFE_NO_PAD.encode(public) }]
    });
    (keys, kid)
}

fn mint(kid: &str, attrs: &Value) -> String {
    let iat: i64 = 1_700_000_000;
    let payload = json!({
        "sub": "77777777-7777-7777-7777-777777777777",
        "email": "caller@example.test", "name": "Caller",
        "iss": "authentication-service", "aud": "main-x-service",
        "exp": iat + 10_000_000_000_i64, "iat": iat,
        "sid": "test-sid", "attrs": attrs,
    })
    .to_string();
    let key = Key::<64>::from(SigningKey::from_bytes(&SEED).to_keypair_bytes());
    let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
    let footer = format!(r#"{{"kid":"{kid}"}}"#);
    let mut builder = Paseto::<V4, Public>::builder();
    builder.set_payload(Payload::from(payload.as_str()));
    builder.set_footer(Footer::from(footer.as_str()));
    builder.try_sign(&private).expect("sign")
}

/// Each department may write; what is masked for it, and on which action,
/// differs. A deceased worker is masked for the open one.
fn policy() -> Value {
    let read = |dept: &str, obligation: &str| {
        json!({ "effect": "allow", "actions": ["read"],
                "when": { "dept": [dept] }, "obligations": [obligation] })
    };
    json!({
        "rules": [
            read("all", "mask"),
            read("one_group", "mask:identifiers"),
            read("assessments", "mask:assessments"),
            { "effect": "allow", "actions": ["write"],
              "when": { "dept": ["on_write"] }, "obligations": ["mask:contacts"] },
            { "effect": "allow", "actions": ["read"],
              "when": { "dept": ["open"], "resource.deceased": ["true"] },
              "obligations": ["mask"] },
            { "effect": "allow", "actions": ["read", "write"], "when": {} }
        ]
    })
}

async fn call(
    app: &Router,
    token: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn seed(state: &AppState) -> Uuid {
    let mut record = Worker::new(
        HumanName {
            use_type: None,
            family: "Masked".to_string(),
            given: vec!["Rhian".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    record.tax_id = Some(TAX_ID.to_string());
    state
        .worker_repository
        .create(&record, &AuditContext::default())
        .await
        .expect("seed a worker")
        .id
}

/// Wait until some backend of this database is blocked on a row lock.
async fn wait_for_a_blocked_backend(db: &PgPool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let blocked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(db)
        .await
        .expect("read pg_stat_activity");
        if blocked > 0 {
            return;
        }
        assert!(Instant::now() < deadline, "the request never blocked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test masked_replacement -- --ignored`"]
async fn a_caller_who_sees_a_worker_masked_cannot_replace_it() {
    let (keys, kid) = keys_and_kid();
    // SAFETY: the only test in this binary, before anything reads them.
    unsafe {
        std::env::set_var("WORKER_REQUIRE_AUTH", "1");
        std::env::set_var("WORKER_PASETO_KEYS", keys.to_string());
        std::env::set_var("WORKER_ABAC_POLICY", policy().to_string());
    }
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let mut stored = Vec::new();
    // Every check runs before the test fails, so one run names each gap.
    let mut wrong = Vec::new();

    for (dept, wanted) in [
        ("all", StatusCode::FORBIDDEN),
        ("one_group", StatusCode::FORBIDDEN),
        ("on_write", StatusCode::FORBIDDEN),
        // A group the record itself does not hold hides nothing in it.
        ("assessments", StatusCode::OK),
        ("open", StatusCode::OK),
    ] {
        let token = mint(&kid, &json!({ "dept": [dept] }));
        let id = seed(&state).await;
        stored.push(id);

        // What the caller sees, sent straight back.
        let uri = format!("/api/workers/{id}");
        let (_, seen) = call(&app, &token, "GET", &uri, None).await;
        let (status, body) = call(&app, &token, "PUT", &uri, Some(seen)).await;
        if status != wanted || (status != StatusCode::OK && body["code"] != "forbidden") {
            wrong.push(format!("PUT, {dept}: {status} {body}"));
        }
        let now = state.worker_repository.get_by_id(&id).await.unwrap();
        if now.unwrap().tax_id.as_deref() != Some(TAX_ID) {
            wrong.push(format!("PUT, {dept}: the tax id was overwritten"));
        }

        let resource = json!({
            "resourceType": "Practitioner",
            "name": [{ "use": "official", "family": "Changed", "given": ["Rhian"] }],
            "gender": "female"
        });
        let uri = format!("/fhir/Practitioner/{id}");
        let (status, body) = call(&app, &token, "PUT", &uri, Some(resource)).await;
        if status != wanted || (status != StatusCode::OK && body["issue"][0]["code"] != "forbidden")
        {
            wrong.push(format!("FHIR PUT, {dept}: {status} {body}"));
        }
        let now = state.worker_repository.get_by_id(&id).await.unwrap();
        let changed = now.unwrap().name.family == "Changed";
        if changed != (wanted == StatusCode::OK) {
            wrong.push(format!("FHIR PUT, {dept}: changed is {changed}"));
        }
    }

    // An assessment edit writes what the masked view hides: results and notes.
    let id = seed(&state).await;
    stored.push(id);
    let writer = mint(&kid, &json!({ "dept": ["open"] }));
    let base = format!("/api/workers/{id}/assessments");
    let body = json!({ "category": "aptitude", "instrument": "Numerical", "status": "completed",
                       "administered_on": "2026-01-10", "notes": "kept",
                       "results": [{ "scale": "numerical_reasoning", "percentile": 80.0 }] });
    let (status, created) = call(&app, &writer, "POST", &base, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let uri = format!("{base}/{}", created["id"].as_str().unwrap());
    for (dept, wanted) in [
        ("all", StatusCode::FORBIDDEN),
        ("assessments", StatusCode::FORBIDDEN),
        ("one_group", StatusCode::OK),
    ] {
        let token = mint(&kid, &json!({ "dept": [dept] }));
        let (_, seen) = call(&app, &token, "GET", &uri, None).await;
        let edit = json!({ "notes": seen["notes"], "results": seen["results"] });
        let (status, body) = call(&app, &token, "PUT", &uri, Some(edit)).await;
        if status != wanted {
            wrong.push(format!("assessment PUT, {dept}: {status} {body}"));
        }
        let (_, now) = call(&app, &writer, "GET", &uri, None).await;
        if now["notes"] != "kept" || now["results"][0]["percentile"] != 80.0 {
            wrong.push(format!("assessment PUT, {dept}: it was overwritten: {now}"));
        }
    }

    // The worker becomes masked while the request waits for its row.
    let id = seed(&state).await;
    stored.push(id);
    let token = mint(&kid, &json!({ "dept": ["open"] }));
    let uri = format!("/api/workers/{id}");
    let (_, seen) = call(&app, &token, "GET", &uri, None).await;
    let mut txn = state.db.begin().await.unwrap();
    sqlx::query("UPDATE workers SET deceased = TRUE WHERE id = $1")
        .bind(id)
        .execute(&mut *txn)
        .await
        .unwrap();
    let waiting = tokio::spawn(async move { call(&app, &token, "PUT", &uri, Some(seen)).await });
    wait_for_a_blocked_backend(&state.db).await;
    txn.commit().await.unwrap();
    let (status, body) = waiting.await.unwrap();
    if status != StatusCode::FORBIDDEN {
        wrong.push(format!("PUT decided before the lock: {status} {body}"));
    }

    assert_eq!(wrong, Vec::<String>::new());
    let conn = common::db().await;
    for id in stored {
        common::purge_record(&conn, id).await;
    }
}
