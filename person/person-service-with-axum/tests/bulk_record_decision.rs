//! A bulk job acts with its submitter's rights on each record: an import row
//! that would replace a person the submitter may not write, or sees masked, is
//! refused, and an
//! export leaves out a person it may not read and masks one that is masked for
//! it, even under the `full` profile.
//!
//! DB-gated; its own binary, since the flag and the policy are read once
//! per process.

#![allow(unsafe_code)]
#![cfg(feature = "paseto")]

mod common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use person_service::api::rest::AppState;
use person_service::bulk::pipeline::{ExportParams, process_export_job};
use person_service::bulk::{MaskingProfile, jsonl};
use person_service::db::AuditContext;
use person_service::models::{Gender, HumanName, Identifier, IdentifierType, Person};
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
use tower::ServiceExt;
use uuid::Uuid;

/// Throwaway Ed25519 seed for test tokens; never used in production.
const SEED: [u8; 32] = [96; 32];
const TAX_ID: &str = "123-45-6789";
const BOUNDARY: &str = "bulk-record-decision-boundary";

fn keys_and_kid() -> (Value, String) {
    let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
    let keys = json!({
        "keys": [{ "kty": "OKP", "crv": "Ed25519", "use": "sig",
                   "kid": kid, "x": URL_SAFE_NO_PAD.encode(public) }]
    });
    (keys, kid)
}

fn mint(kid: &str, sub: &str, attrs: &Value) -> String {
    let iat: i64 = 1_700_000_000;
    let payload = json!({
        "sub": sub,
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

/// People of `closed` are out of reach, and the deceased are masked. Neither
/// rule can match on the coarse guard, which knows no record.
fn policy(closed: Uuid) -> Value {
    json!({
        "rules": [
            { "effect": "deny", "actions": ["*"],
              "when": { "resource.managing_org": [closed.to_string()] } },
            { "effect": "allow", "actions": ["read"],
              "when": { "resource.deceased": ["true"] }, "obligations": ["mask"] },
            { "effect": "allow", "actions": ["*"], "when": { "access": ["admin"] } },
            { "effect": "allow", "actions": ["write"], "when": { "access": ["write"] } }
        ]
    })
}

/// Enforcement on, once for this binary: the key id tokens name, and the
/// closed organization.
static ENFORCED: LazyLock<(String, Uuid)> = LazyLock::new(|| {
    let (keys, kid) = keys_and_kid();
    let closed_org = Uuid::new_v4();
    // SAFETY: every test here starts with this, before anything reads them.
    unsafe {
        std::env::set_var("PERSON_REQUIRE_AUTH", "1");
        std::env::set_var("PERSON_PASETO_KEYS", keys.to_string());
        std::env::set_var("PERSON_ABAC_POLICY", policy(closed_org).to_string());
    }
    (kid, closed_org)
});

fn a_person(family: &str) -> Person {
    let mut person = Person::new(
        HumanName {
            use_type: None,
            family: family.to_string(),
            given: vec!["Rhian".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    person.tax_id = Some(TAX_ID.to_string());
    // The stable key an import row is matched by.
    person.identifiers.push(Identifier::new(
        IdentifierType::SSN,
        "http://hl7.org/fhir/sid/us-ssn".to_string(),
        format!("SSN-{}", Uuid::new_v4()),
    ));
    person
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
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

/// Submit a job and return its id and its status, which a job run in the
/// foreground, as under test, has reached by then.
async fn submit(app: &Router, token: &str, kind: &str, request: Request<Body>) -> (Uuid, Value) {
    let (status, accepted) = send(app, request).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let id = accepted["job_id"].as_str().unwrap().to_string();
    let request = Request::get(format!("/api/persons/{kind}/{id}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let (status, job) = send(app, request).await;
    assert_eq!(status, StatusCode::OK, "{job}");
    (id.parse().unwrap(), job)
}

async fn import(app: &Router, token: &str, people: &[Person], dry_run: bool) -> (Uuid, Value) {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"dry_run\"\r\n\r\n{dry_run}\r\n\
         --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"p.jsonl\"\r\n\r\n"
    )
    .into_bytes();
    body.extend(jsonl::encode(people).unwrap());
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    let request = Request::post("/api/persons/import")
        .header("authorization", format!("Bearer {token}"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))
        .unwrap();
    submit(app, token, "import", request).await
}

/// The bytes of a stored artifact, as text.
async fn artifact(state: &AppState, url: &Value) -> String {
    let url = url.as_str().expect("an artifact");
    String::from_utf8(state.bulk_store.get(url).await.unwrap()).unwrap()
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_bulk_job_takes_the_decision_on_each_record() {
    let (kid, closed_org) = &*ENFORCED;
    let closed_org = *closed_org;
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let admin = mint(
        kid,
        "77777777-7777-7777-7777-777777777777",
        &json!({ "access": ["admin"] }),
    );
    let repo = &state.person_repository;
    let ctx = AuditContext::default();
    // `managing_organization_id` is a foreign key.
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'A closed organization')")
        .bind(closed_org)
        .execute(&state.db)
        .await
        .unwrap();
    let family = format!("Decided{}", Uuid::new_v4().simple());

    let mut closed = a_person(&family);
    closed.managing_organization = Some(closed_org);
    let mut masked = a_person(&family);
    masked.deceased = true;
    let mut stored = Vec::new();
    for record in [a_person(&family), closed, masked] {
        stored.push(repo.create(&record, &ctx).await.unwrap());
    }
    let [open, closed, masked] = &stored[..] else {
        unreachable!()
    };

    // The rows name the stored people by identifier, and the closed one's row claims
    // to be outside the closed organization: the stored record decides.
    // The third would replace a person who is masked for the submitter.
    let mut rows = vec![open.clone(), closed.clone(), masked.clone()];
    for row in &mut rows {
        row.name.given = vec!["Imported".to_string()];
        row.managing_organization = None;
        row.deceased = false;
    }
    for dry_run in [true, false] {
        let (job_id, job) = import(&app, &admin, &rows, dry_run).await;
        assert_eq!(job["status"], "completed_with_errors", "{job}");
        assert_eq!(job["rows_upserted"], 1, "dry_run={dry_run}: {job}");
        assert_eq!(job["rows_errored"], 2, "dry_run={dry_run}: {job}");
        let report = artifact(&state, &job["errors_url"]).await;
        assert!(report.contains("\n2,,forbidden,"), "{report}");
        assert!(report.contains("\n3,,forbidden,"), "{report}");

        // The job keeps the caller, and shows it to nobody.
        assert!(!job.to_string().contains("caller"), "{job}");
        let params: Value = sqlx::query_scalar("SELECT params FROM bulk_jobs WHERE id = $1")
            .bind(job_id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(params["caller"]["attrs"]["access"], json!(["admin"]));
        assert_eq!(params["caller"]["sid"], "", "{params}");
        assert_eq!(params["caller"]["name"], "", "{params}");
    }
    let given = |p: Option<Person>| p.unwrap().name.given.join(" ");
    assert_eq!(given(repo.get_by_id(&open.id).await.unwrap()), "Imported");
    assert_eq!(given(repo.get_by_id(&closed.id).await.unwrap()), "Rhian");
    assert_eq!(given(repo.get_by_id(&masked.id).await.unwrap()), "Rhian");

    let request = Request::post("/api/persons/export")
        .header("authorization", format!("Bearer {admin}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "q": family, "masking_profile": "full" }).to_string(),
        ))
        .unwrap();
    let (_, job) = submit(&app, &admin, "export", request).await;
    assert_eq!(job["rows_total"], 2, "{job}");
    let exported = artifact(&state, &job["download_url"]).await;
    let tax_id = |id: Uuid| {
        exported
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|person| person["id"] == id.to_string())
            .map(|person| person["tax_id"].clone())
    };
    assert_eq!(tax_id(open.id), Some(json!(TAX_ID)));
    assert_eq!(tax_id(masked.id), Some(json!("***-**-6789")));
    assert_eq!(tax_id(closed.id), None);

    // A job stored without its caller, as before this rule, exports nothing.
    let params = ExportParams {
        query: Some(family),
        masking_profile: MaskingProfile::Full,
        ..ExportParams::default()
    };
    let (_, rows) = process_export_job(repo.as_ref(), &params).await.unwrap();
    assert_eq!(rows, 0);

    let conn = common::db().await;
    for person in &stored {
        common::purge_record(&conn, person.id).await;
    }
    sqlx::query("DELETE FROM organizations WHERE id = $1")
        .bind(closed_org)
        .execute(&conn)
        .await
        .unwrap();
}

/// A job's status, its place in the list and its idempotency key are its
/// submitter's; a caller allowed destructive actions sees every job.
#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_bulk_job_is_its_submitters_own() {
    let (kid, _) = &*ENFORCED;
    let state = common::create_test_app_state().await;
    let app = common::create_test_router().await;
    let own = |access: &[&str]| {
        mint(
            kid,
            &Uuid::new_v4().to_string(),
            &json!({ "access": access }),
        )
    };
    let (submitter, other, admin) = (own(&["write"]), own(&["write"]), own(&["admin"]));
    let key = format!("key-{}", Uuid::new_v4().simple());
    let export = async |token: &str| {
        let request = Request::post("/api/persons/export")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("idempotency-key", &key)
            .body(Body::from(json!({ "q": key }).to_string()))
            .unwrap();
        let (status, accepted) = send(&app, request).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        accepted["job_id"].as_str().unwrap().to_string()
    };

    // The same key from another caller is another job; a retry is not.
    let job = export(&submitter).await;
    let others = export(&other).await;
    assert_ne!(job, others, "another caller's key found this job");
    assert_eq!(job, export(&submitter).await);

    // The newest job of all has no submitter recorded.
    let unowned = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO bulk_jobs (id, kind, entity, format, status, created_at, updated_at)
         VALUES ($1, 'export', 'person', 'jsonl', 'completed', $2, $2)",
    )
    .bind(unowned)
    .bind(chrono::Utc::now())
    .execute(&state.db)
    .await
    .unwrap();
    let unowned = unowned.to_string();

    let get = async |token: &str, path: &str| {
        let request = Request::get(format!("/api/persons/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        send(&app, request).await
    };
    for (who, token, id, expected) in [
        ("submitter", &submitter, &job, StatusCode::OK),
        ("other", &other, &job, StatusCode::NOT_FOUND),
        ("admin", &admin, &job, StatusCode::OK),
        ("other", &other, &unowned, StatusCode::NOT_FOUND),
        ("admin", &admin, &unowned, StatusCode::OK),
    ] {
        let (status, _) = get(token, &format!("export/{id}")).await;
        assert_eq!(status, expected, "{who} {id}");
    }

    // `limit` counts the caller's own jobs, not the newer ones of others.
    let listed = async |token: &str, query: &str| {
        let (status, jobs) = get(token, &format!("bulk-jobs{query}")).await;
        assert_eq!(status, StatusCode::OK, "{jobs}");
        let ids: Vec<String> = jobs
            .as_array()
            .unwrap()
            .iter()
            .map(|j| j["id"].as_str().unwrap().to_string())
            .collect();
        ids
    };
    assert_eq!(
        listed(&submitter, "?limit=1").await,
        std::slice::from_ref(&job)
    );
    assert_eq!(listed(&other, "").await, std::slice::from_ref(&others));
    assert!(listed(&own(&[]), "").await.is_empty());
    let all = listed(&admin, "").await;
    for id in [&job, &others, &unowned] {
        assert!(all.contains(id), "admin list lacks {id}");
    }
}
