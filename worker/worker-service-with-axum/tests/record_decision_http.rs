//! The record-level decision on the reads and writes around a worker: the
//! export, the masked view, the audit trail, merge and erasure.
//!
//! `GET /api/workers/{id}` refuses a record a `resource.*` rule denies and
//! masks one a `mask` obligation covers. These routes did neither, so the
//! same caller could read the record through its export or its audit
//! snapshots, or destroy it. The system-wide audit lists, which carry
//! snapshots of every record, were open to any reader.
//!
//! DB-gated; its own binary, since the flag and the policy are read once
//! per process.

#![cfg(feature = "paseto")]

mod common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use uuid::Uuid;
use worker_service::api::rest::AppState;
use worker_service::db::AuditContext;
use worker_service::models::{Gender, HumanName, Worker};

/// Throwaway Ed25519 seed for test tokens; never used in production.
const SEED: [u8; 32] = [96; 32];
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

/// An inactive worker is closed to everyone but the records office; a
/// deceased one is masked for everyone else, its name included. The merge
/// desk may merge what it may not read.
fn policy() -> Value {
    json!({
        "rules": [
            { "effect": "allow", "actions": ["*"], "when": { "dept": ["records"] } },
            { "effect": "deny", "actions": ["*"], "when": { "resource.active": ["false"] } },
            { "effect": "deny", "actions": ["read"], "when": { "dept": ["merging"] } },
            { "effect": "allow", "actions": ["destructive"], "when": { "dept": ["merging"] } },
            { "effect": "allow", "actions": ["read"],
              "when": { "resource.deceased": ["true"] },
              "obligations": ["mask", "mask:identity"] },
            { "effect": "allow", "actions": ["write", "destructive"],
              "when": { "access": ["admin"] } }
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

/// Store a worker directly, past the create-time duplicate check.
async fn seed(state: &AppState, active: bool, deceased: bool) -> Uuid {
    let mut record = Worker::new(
        HumanName {
            use_type: None,
            family: "Decision".to_string(),
            given: vec!["Rhian".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    record.active = active;
    record.deceased = deceased;
    record.tax_id = Some(TAX_ID.to_string());
    state
        .worker_repository
        .create(&record, &AuditContext::default())
        .await
        .expect("seed a worker")
        .id
}

/// Whether any audit row in `rows` carries a value snapshot.
fn has_snapshot(rows: &Value) -> bool {
    rows.as_array()
        .expect("a list of audit rows")
        .iter()
        .any(|row| !row["old_values"].is_null() || !row["new_values"].is_null())
}

/// Every check runs before the test fails, so one run names every route
/// that skips the decision.
#[derive(Default)]
struct Checks(Vec<String>);

impl Checks {
    fn status(&mut self, what: &str, (status, body): &(StatusCode, Value), wanted: StatusCode) {
        if *status != wanted {
            let body: String = body.to_string().chars().take(200).collect();
            self.0
                .push(format!("{what}: {status}, wanted {wanted}: {body}"));
        }
    }

    fn holds(&mut self, what: &str, held: bool) {
        if !held {
            self.0.push(what.to_string());
        }
    }

    fn finish(self) {
        assert!(self.0.is_empty(), "\n{}", self.0.join("\n"));
    }
}

/// The merge response shows the caller what `GET` would, and no more; and the
/// decision is on the records as they stand when the merge writes them.
async fn check_merges(checks: &mut Checks, state: &AppState, app: &Router, kid: &str) {
    let admin = mint(kid, &json!({ "access": ["admin"] }));
    let desk = mint(kid, &json!({ "dept": ["merging"] }));
    let uri = "/api/workers/merge";
    let main = seed(state, true, false).await;
    let deceased = seed(state, true, true).await;
    let mut spares = Vec::new();
    for _ in 0..4 {
        spares.push(seed(state, true, false).await);
    }
    let merge = |main: Uuid, duplicate: Uuid| {
        Some(json!({ "main_worker_id": main, "duplicate_worker_id": duplicate }))
    };

    let (status, got) = call(app, &admin, "POST", uri, merge(main, spares[0])).await;
    checks.holds("an open merge", status == StatusCode::OK);
    checks.holds("is shown whole", got["main_worker"]["tax_id"] == TAX_ID);
    checks.holds(
        "with what it moved",
        got["merge_record"]["transferred_data"].is_object(),
    );

    let (status, got) = call(app, &admin, "POST", uri, merge(deceased, spares[1])).await;
    checks.holds("a merge into a masked record", status == StatusCode::OK);
    checks.holds("is masked", !got.to_string().contains(TAX_ID));
    checks.holds(
        "by group too",
        got["main_worker"]["name"]["family"] == "***",
    );
    checks.holds(
        "without what it moved",
        got["merge_record"]["transferred_data"].is_null(),
    );

    let (status, got) = call(app, &admin, "POST", uri, merge(main, deceased)).await;
    checks.holds("a merge of a masked duplicate", status == StatusCode::OK);
    checks.holds(
        "withholds what it moved",
        got["merge_record"]["transferred_data"].is_null(),
    );

    let (status, got) = call(app, &desk, "POST", uri, merge(main, spares[2])).await;
    checks.holds(
        "a merge by a caller who may not read",
        status == StatusCode::OK,
    );
    checks.holds("shows no record", got["main_worker"].is_null());
    checks.holds(
        "nor what it moved",
        got["merge_record"]["transferred_data"].is_null(),
    );
    checks.holds(
        "but says what was merged",
        got["merge_record"]["main_worker_id"] == main.to_string(),
    );

    // The duplicate is closed to the caller while the merge waits for it.
    let mut closing = state.db.begin().await.unwrap();
    sqlx::query("UPDATE workers SET active = FALSE WHERE id = $1")
        .bind(spares[3])
        .execute(&mut *closing)
        .await
        .unwrap();
    let merging = tokio::spawn({
        let app = app.clone();
        let body = merge(main, spares[3]);
        async move { call(&app, &admin, "POST", uri, body).await }
    });
    let mut blocked = 0_i64;
    for _ in 0..500 {
        blocked = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        if blocked > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    checks.holds("the merge waited for the change", blocked > 0);
    closing.commit().await.unwrap();
    let got = merging.await.unwrap();
    checks.status(
        "merge of a duplicate closed meanwhile",
        &got,
        StatusCode::FORBIDDEN,
    );

    let conn = common::db().await;
    for id in spares.into_iter().chain([main, deceased]) {
        common::purge_record(&conn, id).await;
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test record_decision_http -- --ignored`"]
async fn every_route_about_a_record_takes_its_decision() {
    const OK: StatusCode = StatusCode::OK;
    const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;

    let (keys, kid) = keys_and_kid();
    // SAFETY: the only test in this binary, before anything reads them.
    unsafe {
        std::env::set_var("WORKER_REQUIRE_AUTH", "1");
        std::env::set_var("WORKER_PASETO_KEYS", keys.to_string());
        std::env::set_var("WORKER_ABAC_POLICY", policy().to_string());
    }
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let reader = mint(&kid, &json!({}));
    let admin = mint(&kid, &json!({ "access": ["admin"] }));
    let office = mint(&kid, &json!({ "dept": ["records"] }));

    let open = seed(&state, true, false).await;
    let other = seed(&state, true, false).await;
    let closed = seed(&state, false, false).await;
    let survivor = seed(&state, false, false).await;
    let masked = seed(&state, true, true).await;
    let retired = seed(&state, false, false).await;
    state
        .worker_repository
        .delete(&retired, &AuditContext::default())
        .await
        .expect("soft-delete");
    let unknown = Uuid::new_v4();
    let mut checks = Checks::default();

    // The plain read, which the rest must agree with.
    for (id, wanted) in [(open, OK), (closed, FORBIDDEN), (masked, OK)] {
        let got = call(&app, &reader, "GET", &format!("/api/workers/{id}"), None).await;
        checks.status("GET", &got, wanted);
    }

    for route in ["export", "masked", "audit", "audit/disclosures"] {
        for (name, id, wanted) in [
            ("open", open, OK),
            ("closed", closed, FORBIDDEN),
            ("masked", masked, OK),
        ] {
            let uri = format!("/api/workers/{id}/{route}");
            let got = call(&app, &reader, "GET", &uri, None).await;
            checks.status(&format!("{route} of the {name} record"), &got, wanted);
            if wanted == FORBIDDEN && got.0 == FORBIDDEN {
                checks.holds("a refusal says forbidden", got.1["code"] == "forbidden");
            }
        }
    }

    // A `mask` obligation holds on all three.
    let uri = format!("/api/workers/{masked}/export");
    let (_, export) = call(&app, &reader, "GET", &uri, None).await;
    checks.holds("export masks", !export.to_string().contains(TAX_ID));
    let uri = format!("/api/workers/{masked}/masked");
    let (_, view) = call(&app, &reader, "GET", &uri, None).await;
    checks.holds(
        "masked view hides the group",
        view["name"]["family"] == "***",
    );
    let uri = format!("/api/workers/{masked}/audit");
    let (_, rows) = call(&app, &reader, "GET", &uri, None).await;
    checks.holds("masked audit drops snapshots", !has_snapshot(&rows));
    checks.holds("masked audit keeps rows", rows[0]["action"].is_string());

    // Without one, nothing is withheld.
    let uri = format!("/api/workers/{open}/export");
    let (_, export) = call(&app, &reader, "GET", &uri, None).await;
    checks.holds("open export is whole", export["tax_id"] == TAX_ID);
    let uri = format!("/api/workers/{open}/audit");
    let (_, rows) = call(&app, &reader, "GET", &uri, None).await;
    checks.holds("open audit keeps snapshots", has_snapshot(&rows));

    // The trail outlives a soft delete, for a caller the policy allows. An
    // id with no stored row is decided as a destructive action.
    let uri = format!("/api/workers/{retired}/audit");
    let got = call(&app, &admin, "GET", &uri, None).await;
    checks.status("audit of a deleted closed record", &got, FORBIDDEN);
    let got = call(&app, &office, "GET", &uri, None).await;
    checks.status("audit of a deleted record, allowed", &got, OK);
    checks.holds("its rows are there", has_snapshot(&got.1));
    let uri = format!("/api/workers/{unknown}/audit");
    let got = call(&app, &reader, "GET", &uri, None).await;
    checks.status("audit of an unknown id, reader", &got, FORBIDDEN);
    let got = call(&app, &admin, "GET", &uri, None).await;
    checks.status("audit of an unknown id, admin", &got, OK);

    // So does the accounting of disclosures.
    for (who, token, id, wanted) in [
        ("deleted closed, admin", &admin, retired, FORBIDDEN),
        ("deleted closed, allowed", &office, retired, OK),
        ("unknown, reader", &reader, unknown, FORBIDDEN),
        ("unknown, admin", &admin, unknown, OK),
    ] {
        let uri = format!("/api/workers/{id}/audit/disclosures");
        let got = call(&app, token, "GET", &uri, None).await;
        checks.status(&format!("disclosures, {who}"), &got, wanted);
    }

    // The lists that span records.
    for uri in ["/api/audit/recent", "/api/audit/user?user_id=nobody"] {
        let got = call(&app, &reader, "GET", uri, None).await;
        checks.status(&format!("{uri}, reader"), &got, FORBIDDEN);
        let got = call(&app, &admin, "GET", uri, None).await;
        checks.status(&format!("{uri}, admin"), &got, OK);
    }

    // A merge needs the policy's leave on both records, whichever way round.
    let merge = |main: Uuid, duplicate: Uuid| {
        Some(json!({ "main_worker_id": main, "duplicate_worker_id": duplicate }))
    };
    let uri = "/api/workers/merge";
    let got = call(&app, &admin, "POST", uri, merge(open, closed)).await;
    checks.status("merge a closed duplicate", &got, FORBIDDEN);
    let got = call(&app, &admin, "POST", uri, merge(survivor, other)).await;
    checks.status("merge into a closed record", &got, FORBIDDEN);
    let got = call(&app, &admin, "POST", uri, merge(open, other)).await;
    checks.status("merge two open records", &got, OK);

    check_merges(&mut checks, &state, &app, &kid).await;

    // Erasure decides on the stored row, deleted or not.
    for (name, id) in [("closed", closed), ("deleted closed", retired)] {
        let uri = format!("/api/workers/{id}/erase");
        let got = call(&app, &admin, "POST", &uri, None).await;
        checks.status(&format!("erase the {name} record"), &got, FORBIDDEN);
    }
    let uri = format!("/api/workers/{retired}/erase");
    let got = call(&app, &office, "POST", &uri, None).await;
    checks.status("erase a deleted record, allowed", &got, OK);

    let conn = common::db().await;
    for id in [open, other, closed, survivor, masked, retired] {
        common::purge_record(&conn, id).await;
    }
    checks.finish();
}
