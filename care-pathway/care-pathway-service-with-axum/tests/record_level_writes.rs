//! The record-level decision on every write to one care pathway, and on
//! the reads that name one (UPD-2): update, delete and their FHIR twins,
//! merge, erase, a review decision and the queue it is taken from, the
//! masked view, the audit trail and its disclosures, recent events, and
//! bulk import and export, FHIR `$export` included.
//!
//! Its **own test binary**, because `require_auth` / `policy` / `verifier`
//! are process-wide `OnceLock`s (see `tests/masking.rs`).
//!
//! `#[ignore]`d — boots the app, so it needs PostgreSQL via `DB_URL`. Run
//! with `cargo test --test record_level_writes -- --ignored`.
#![cfg(feature = "paseto")]

use axa_test::prelude::*;
use axum_test::multipart::{MultipartForm, Part};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use care_pathway_service::app::App;
use care_pathway_service::streaming::{self, EventKind};
use ed25519_dalek::SigningKey;
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use serial_test::serial;
use sha2::{Digest, Sha256};

/// Fixed signing seed, so the published key set and the minted tokens
/// agree without a running auth service.
const SEED: [u8; 32] = [7; 32];
const ISSUER: &str = "authentication-service";
const AUDIENCE: &str = "main-x-service";

/// The published Ed25519 key set plus its `kid`, derived the way the
/// verifier derives it (SHA-256 of the public key, base64url).
fn keys_and_kid() -> (Value, String) {
    let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
    let keys = json!({
        "keys": [{ "kty": "OKP", "crv": "Ed25519", "use": "sig",
                   "kid": kid, "x": URL_SAFE_NO_PAD.encode(public) }]
    });
    (keys, kid)
}

/// Mint a `v4.public` token carrying the given ABAC subject attributes.
fn mint(kid: &str, attrs: &[(&str, &[&str])]) -> String {
    mint_as(kid, "11111111-1111-1111-1111-111111111111", attrs)
}

/// [`mint`], for the user `sub`.
fn mint_as(kid: &str, sub: &str, attrs: &[(&str, &[&str])]) -> String {
    let attrs_map: serde_json::Map<String, Value> = attrs
        .iter()
        .map(|(k, vs)| {
            (
                (*k).to_string(),
                Value::Array(vs.iter().map(|v| Value::String((*v).to_string())).collect()),
            )
        })
        .collect();
    let iat: i64 = 1_700_000_000;
    let payload = json!({
        "sub": sub,
        "email": "alice@example.com", "name": "Alice",
        "iss": ISSUER, "aud": AUDIENCE,
        "exp": iat + 10_000_000_000_i64, "iat": iat,
        "sid": "test-sid", "attrs": attrs_map,
    })
    .to_string();
    let keypair = SigningKey::from_bytes(&SEED).to_keypair_bytes();
    let key = Key::<64>::from(keypair);
    let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
    let footer = format!(r#"{{"kid":"{kid}"}}"#);
    let mut builder = Paseto::<V4, Public>::builder();
    builder.set_payload(Payload::from(payload.as_str()));
    builder.set_footer(Footer::from(footer.as_str()));
    builder.try_sign(&private).expect("sign")
}

fn auth_header(token: &str) -> (axum::http::HeaderName, axum::http::HeaderValue) {
    (
        axum::http::header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    )
}

/// Turn enforcement on with a policy keyed on the stored care setting:
/// `MentalHealth` may not be read, `Palliative` reads masked, `Inpatient`
/// may be read but not written, and `access=admin` may otherwise write,
/// delete, merge and erase.
fn enforce() -> String {
    let (keys, kid) = keys_and_kid();
    let policy = json!({
        "rules": [
            { "effect": "deny", "actions": ["read"],
              "when": { "resource.care_setting": ["mentalhealth"] } },
            { "effect": "allow", "actions": ["read"],
              "when": { "resource.care_setting": ["palliative"] }, "obligations": ["mask"] },
            { "effect": "deny", "actions": ["write", "destructive"],
              "when": { "resource.care_setting": ["inpatient"] } },
            { "effect": "allow", "actions": ["write", "destructive"],
              "when": { "access": ["admin"] } },
            { "effect": "allow", "actions": ["write"],
              "when": { "access": ["write"] } },
            { "effect": "allow", "actions": ["delete"],
              "when": { "access": ["delete"] } }
        ]
    });
    unsafe {
        std::env::set_var("CARE_PATHWAY_REQUIRE_AUTH", "1");
        std::env::set_var("CARE_PATHWAY_PASETO_KEYS", keys.to_string());
        std::env::set_var("CARE_PATHWAY_ABAC_POLICY", policy.to_string());
        std::env::set_var(
            "CARE_PATHWAY_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!(
                "care-pathway-record-writes-index-{}",
                std::process::id()
            )),
        );
        std::env::set_var("CARE_PATHWAY_SEARCH_BOOT_REINDEX", "0");
    }
    kid
}

/// A payload in `setting`, under a name no other test uses.
fn payload(name: &str, setting: &str) -> Value {
    json!({ "name": name, "care_setting": setting })
}

/// Seed a care pathway through the model layer and return its pid.
async fn seed(ctx: &axa::AppContext, body: Value) -> uuid::Uuid {
    let pathway: care_pathway_matcher::CarePathway = serde_json::from_value(body).unwrap();
    care_pathway_service::streaming::create_and_emit(&ctx.db, &pathway, None)
        .await
        .expect("seed")
        .pid
}

/// Enrol someone on `pathway`, past the API, and return the enrolment.
async fn enrol(ctx: &axa::AppContext, pathway: uuid::Uuid) -> uuid::Uuid {
    let pid = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO pathway_instances (pid, pathway_pid, subject_ref, status, urgency, enrolled_on)
         VALUES ($1, $2, 'person:00000000-0000-4000-8000-000000000001', 'active', 'routine',
                 '2026-01-01')",
    )
    .bind(pid)
    .bind(pathway)
    .execute(&ctx.db)
    .await
    .unwrap();
    pid
}

/// The stored payload and whether the row is still active.
async fn stored(ctx: &axa::AppContext, pid: uuid::Uuid) -> (Value, bool) {
    sqlx::query_as("SELECT data, active FROM care_pathways WHERE pid = $1")
        .bind(pid)
        .fetch_one(&ctx.db)
        .await
        .unwrap()
}

/// How many audit rows name `pid`.
async fn audit_rows(ctx: &axa::AppContext, pid: uuid::Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_pid = $1")
        .bind(pid)
        .fetch_one(&ctx.db)
        .await
        .unwrap()
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn a_write_takes_the_decision_on_the_stored_record() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let (k, v) = auth_header(&mint(&kid, &[("access", &["admin"])]));
        for (what, setting) in [("denied", "Inpatient"), ("masked", "Palliative")] {
            let name = format!("Stored {what} {}", uuid::Uuid::new_v4().simple());
            let pid = seed(&ctx, payload(&name, setting)).await;
            let before = stored(&ctx, pid).await;
            let audited = audit_rows(&ctx, pid).await;
            // The body claims a setting the policy would allow: the
            // stored one decides.
            let put = request
                .put(&format!("/api/care-pathways/{pid}"))
                .add_header(k.clone(), v.clone())
                .json(&payload(&name, "Outpatient"))
                .await;
            assert_eq!(put.status_code(), 403, "{what} PUT: {}", put.text());
            let delete = request
                .delete(&format!("/api/care-pathways/{pid}"))
                .add_header(k.clone(), v.clone())
                .await;
            assert_eq!(
                delete.status_code(),
                403,
                "{what} DELETE: {}",
                delete.text()
            );

            let fhir = format!("/fhir/PlanDefinition/{pid}");
            let body: Value = request
                .get(&fhir)
                .add_header(k.clone(), v.clone())
                .await
                .json();
            let put = request
                .put(&fhir)
                .add_header(k.clone(), v.clone())
                .json(&body)
                .await;
            assert_eq!(put.status_code(), 403, "{what} FHIR PUT: {}", put.text());
            let outcome: Value = put.json();
            assert_eq!(outcome["resourceType"], "OperationOutcome");
            assert_eq!(outcome["issue"][0]["code"], "forbidden");
            let delete = request.delete(&fhir).add_header(k.clone(), v.clone()).await;
            assert_eq!(delete.status_code(), 403, "{what} FHIR DELETE");
            assert_eq!(delete.json::<Value>()["issue"][0]["code"], "forbidden");

            assert_eq!(stored(&ctx, pid).await, before, "{what}: untouched");
            assert_eq!(audit_rows(&ctx, pid).await, audited, "{what}: no audit row");
        }

        // An allowed caller still writes, over both surfaces.
        let name = format!("Stored allowed {}", uuid::Uuid::new_v4().simple());
        let pid = seed(&ctx, payload(&name, "Outpatient")).await;
        let put = request
            .put(&format!("/api/care-pathways/{pid}"))
            .add_header(k.clone(), v.clone())
            .json(&payload(&name, "Outpatient"))
            .await;
        assert_eq!(put.status_code(), 200, "{}", put.text());
        let delete = request
            .delete(&format!("/fhir/PlanDefinition/{pid}"))
            .add_header(k, v)
            .await;
        assert_eq!(delete.status_code(), 204, "{}", delete.text());
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn a_merge_takes_the_decision_on_both_records() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let (k, v) = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let name = format!("Merge sides {}", uuid::Uuid::new_v4().simple());
        let open = seed(&ctx, payload(&name, "Outpatient")).await;
        for (what, setting) in [
            ("denied", "Inpatient"),
            ("masked", "Palliative"),
            ("hidden", "MentalHealth"),
        ] {
            let other = seed(&ctx, payload(&name, setting)).await;
            for (main, duplicate) in [(open, other), (other, open)] {
                let merge = request
                    .post("/api/care-pathways/merge")
                    .add_header(k.clone(), v.clone())
                    .json(&json!({ "main_pid": main, "duplicate_pid": duplicate }))
                    .await;
                assert_eq!(merge.status_code(), 403, "{what}: {}", merge.text());
            }
            assert!(stored(&ctx, other).await.1, "{what}: still active");
            assert!(stored(&ctx, open).await.1);
        }
        let twin = seed(&ctx, payload(&name, "Outpatient")).await;
        let merge = request
            .post("/api/care-pathways/merge")
            .add_header(k, v)
            .json(&json!({ "main_pid": open, "duplicate_pid": twin }))
            .await;
        assert_eq!(merge.status_code(), 200, "{}", merge.text());
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn a_review_decision_takes_the_decision_on_both_records() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let (k, v) = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let name = format!("Review sides {}", uuid::Uuid::new_v4().simple());
        let open = seed(&ctx, payload(&name, "Outpatient")).await;
        for (setting, expected) in [
            ("MentalHealth", 404),
            ("Palliative", 403),
            ("Inpatient", 403),
            ("Outpatient", 200),
        ] {
            let other = seed(&ctx, payload(&name, setting)).await;
            let id: uuid::Uuid = sqlx::query_scalar(
                "INSERT INTO review_queue
                     (id, record_id_a, record_id_b, match_score, match_quality,
                      detection_method, status, provenance)
                 VALUES ($1, LEAST($2::uuid, $3::uuid), GREATEST($2::uuid, $3::uuid),
                         0.9, 'probable', 'test', 'pending', 'operator')
                 RETURNING id",
            )
            .bind(uuid::Uuid::new_v4())
            .bind(open)
            .bind(other)
            .fetch_one(&ctx.db)
            .await
            .unwrap();
            let queue: Value = request
                .get("/api/care-pathways/review-queue?limit=500")
                .add_header(k.clone(), v.clone())
                .await
                .json();
            let listed = queue["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == id.to_string());
            assert_eq!(listed, expected != 404, "{setting}: listed");
            let decided = request
                .post(&format!("/api/care-pathways/review-queue/{id}/decision"))
                .add_header(k.clone(), v.clone())
                .json(&json!({ "status": "rejected" }))
                .await;
            assert_eq!(
                decided.status_code().as_u16(),
                expected,
                "{setting}: {}",
                decided.text()
            );
            let status: String =
                sqlx::query_scalar("SELECT status FROM review_queue WHERE id = $1")
                    .bind(id)
                    .fetch_one(&ctx.db)
                    .await
                    .unwrap();
            let left = if expected == 200 {
                "rejected"
            } else {
                "pending"
            };
            assert_eq!(status, left, "{setting}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn the_masked_view_and_the_audit_trail_answer_as_the_read_does() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let (k, v) = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let name = format!("Audit reads {}", uuid::Uuid::new_v4().simple());
        let hidden = seed(&ctx, payload(&name, "MentalHealth")).await;
        let shown = seed(&ctx, payload(&name, "Outpatient")).await;
        let enrolment = enrol(&ctx, hidden).await;
        for deleted in [false, true] {
            if deleted {
                for pid in [hidden, shown] {
                    let gone = request
                        .delete(&format!("/api/care-pathways/{pid}"))
                        .add_header(k.clone(), v.clone())
                        .await;
                    assert_eq!(gone.status_code(), 200, "{}", gone.text());
                }
            } else {
                for view in ["", "/masked"] {
                    let denied = request
                        .get(&format!("/api/care-pathways/{hidden}{view}"))
                        .add_header(k.clone(), v.clone())
                        .await;
                    assert_eq!(denied.status_code(), 403, "{view}: {}", denied.text());
                }
            }
            // An enrolment's trail is its pathway's to protect, and its
            // denied read is a `404`.
            for (path, expected) in [
                (format!("{hidden}/audit"), 403),
                (format!("{hidden}/audit/disclosures"), 403),
                (format!("{enrolment}/audit"), 404),
            ] {
                let denied = request
                    .get(&format!("/api/care-pathways/{path}"))
                    .add_header(k.clone(), v.clone())
                    .await;
                assert_eq!(
                    denied.status_code().as_u16(),
                    expected,
                    "deleted={deleted} {path}"
                );
            }
            let disclosures = request
                .get(&format!("/api/care-pathways/{shown}/audit/disclosures"))
                .add_header(k.clone(), v.clone())
                .await;
            assert_eq!(disclosures.status_code(), 200, "deleted={deleted}");
            let allowed = request
                .get(&format!("/api/care-pathways/{shown}/audit"))
                .add_header(k.clone(), v.clone())
                .await;
            assert_eq!(allowed.status_code(), 200, "deleted={deleted}");
            let rows: Value = allowed.json();
            assert!(!rows.as_array().unwrap().is_empty(), "deleted={deleted}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn recent_events_hide_what_the_caller_may_not_read() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let (k, v) = auth_header(&mint(&kid, &[]));
        let name = format!("Events {}", uuid::Uuid::new_v4().simple());
        let hidden = seed(&ctx, payload(&name, "MentalHealth")).await;
        let masked = seed(&ctx, payload(&name, "Palliative")).await;
        let full = seed(&ctx, payload(&name, "Outpatient")).await;
        // A record with no row left: no decision can be made on it.
        let lost = seed(&ctx, payload(&name, "Outpatient")).await;
        sqlx::query("DELETE FROM care_pathways WHERE pid = $1")
            .bind(lost)
            .execute(&ctx.db)
            .await
            .unwrap();
        // A journey link is published under the enrolment, with the
        // pathway's name.
        let on_hidden = enrol(&ctx, hidden).await;
        let on_masked = enrol(&ctx, masked).await;
        let on_full = enrol(&ctx, full).await;
        for pid in [on_hidden, on_masked, on_full] {
            streaming::publish(EventKind::Linked, &pid.to_string(), &name);
        }
        let answer = request
            .get("/api/care-pathways/events/recent")
            .add_header(k, v)
            .await;
        assert_eq!(answer.status_code(), 200, "{}", answer.text());
        let events: Value = answer.json();
        let name_of = |pid: uuid::Uuid| {
            events
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["pid"] == pid.to_string())
                .map(|e| e["name"].clone())
        };
        assert_eq!(name_of(hidden), None, "hidden");
        assert_eq!(name_of(lost), None, "no row");
        assert_eq!(name_of(masked), Some(json!("")), "masked");
        assert_eq!(name_of(full), Some(json!(name)), "full");
        assert_eq!(name_of(on_hidden), None, "enrolment on hidden");
        assert_eq!(name_of(on_masked), Some(json!("")), "enrolment on masked");
        assert_eq!(name_of(on_full), Some(json!(name)), "enrolment on full");
    })
    .await;
}

/// Submit a JSONL import and return its status view.
async fn import(
    request: &axum_test::TestServer,
    auth: &(axum::http::HeaderName, axum::http::HeaderValue),
    rows: &[Value],
    dry_run: bool,
) -> Value {
    let lines: Vec<String> = rows.iter().map(Value::to_string).collect();
    let form = MultipartForm::new()
        .add_text("format", "jsonl")
        .add_text("dry_run", dry_run.to_string())
        .add_part(
            "file",
            Part::bytes(lines.join("\n").into_bytes())
                .file_name("import.jsonl")
                .mime_type("application/octet-stream"),
        );
    let accepted = request
        .post("/api/care-pathways/import")
        .add_header(auth.0.clone(), auth.1.clone())
        .multipart(form)
        .await;
    assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
    let job = accepted.json::<Value>()["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    request
        .get(&format!("/api/care-pathways/import/{job}"))
        .add_header(auth.0.clone(), auth.1.clone())
        .await
        .json()
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn bulk_jobs_take_the_submitters_decision_on_each_record() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let auth = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let name = format!("Bulk rows {}", uuid::Uuid::new_v4().simple());
        let provider = format!("trust-{}", uuid::Uuid::new_v4().simple());
        let keyed = |setting: &str, value: &str| {
            json!({ "name": name, "care_setting": setting,
                    "provider_id": provider, "pathway_code": value })
        };
        let denied = seed(&ctx, keyed("Inpatient", "DENIED-1")).await;
        let open = seed(&ctx, keyed("Outpatient", "OPEN-1")).await;
        let hidden = seed(&ctx, payload(&name, "MentalHealth")).await;
        let mut with_provider = payload(&name, "Palliative");
        with_provider["provider_name"] = json!("Riverside Hospice Trust");
        let masked = seed(&ctx, with_provider).await;
        let before = stored(&ctx, denied).await;

        // The rows claim a setting the caller may write; the stored
        // record behind each key decides.
        let rows = [
            keyed("Outpatient", "DENIED-1"),
            keyed("Outpatient", "OPEN-1"),
        ];
        for dry_run in [true, false] {
            let status = import(&request, &auth, &rows, dry_run).await;
            assert_eq!(status["rows_errored"], 1, "dry_run={dry_run}: {status}");
            assert_eq!(status["rows_upserted"], 1, "dry_run={dry_run}: {status}");
        }
        assert_eq!(stored(&ctx, denied).await, before, "refused row untouched");

        // The submitter is kept for the worker, without the session id.
        let kept: Value = sqlx::query_scalar(
            "SELECT params->'caller' FROM bulk_jobs ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(&ctx.db)
        .await
        .unwrap();
        assert_eq!(kept["sid"], "", "{kept}");
        assert_eq!(kept["name"], "", "{kept}");

        // A `full` export leaves out what the submitter may not read, and
        // masks what is masked for it.
        let accepted = request
            .post("/api/care-pathways/export")
            .add_header(auth.0.clone(), auth.1.clone())
            .json(&json!({ "format": "jsonl", "masking_profile": "full" }))
            .await;
        assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
        let job = accepted.json::<Value>()["job_id"]
            .as_str()
            .unwrap()
            .to_string();
        let status: Value = request
            .get(&format!("/api/care-pathways/export/{job}"))
            .add_header(auth.0.clone(), auth.1.clone())
            .await
            .json();
        let path = status["download_url"].as_str().expect("download_url");
        let text = std::fs::read_to_string(path.strip_prefix("file://").unwrap()).unwrap();
        assert!(text.contains(&open.to_string()), "{text}");
        assert!(!text.contains(&hidden.to_string()), "hidden row exported");
        let line = text
            .lines()
            .find(|l| l.contains(&masked.to_string()))
            .expect("masked row exported");
        assert!(!line.contains("Riverside"), "masked under `full`: {line}");

        // The FHIR bulk export takes the same decisions.
        let accepted = request
            .get("/fhir/$export")
            .add_header(auth.0.clone(), auth.1.clone())
            .await;
        assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
        let location = accepted.header("content-location");
        let job = location.to_str().unwrap().rsplit('/').next().unwrap();
        let text = request
            .get(&format!("/fhir/$export-file/{job}/PlanDefinition.ndjson"))
            .add_header(auth.0.clone(), auth.1.clone())
            .await
            .text();
        assert!(text.contains(&open.to_string()), "{text}");
        assert!(!text.contains(&hidden.to_string()), "hidden row exported");
        let line = text
            .lines()
            .find(|l| l.contains(&masked.to_string()))
            .expect("masked row exported");
        assert!(!line.contains("Riverside"), "masked in $export: {line}");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn an_erasure_takes_the_decision_on_the_stored_record() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let (k, v) = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let name = format!("Erase {}", uuid::Uuid::new_v4().simple());
        for (what, setting) in [("denied", "Inpatient"), ("masked", "Palliative")] {
            let pid = seed(&ctx, payload(&name, setting)).await;
            for deleted in [false, true] {
                if deleted {
                    sqlx::query(
                        "UPDATE care_pathways SET active = false, deleted_at = now() WHERE pid = $1",
                    )
                    .bind(pid)
                    .execute(&ctx.db)
                    .await
                    .unwrap();
                }
                let before = stored(&ctx, pid).await;
                let audited = audit_rows(&ctx, pid).await;
                let erase = request
                    .post(&format!("/api/care-pathways/{pid}/erase"))
                    .add_header(k.clone(), v.clone())
                    .await;
                assert_eq!(erase.status_code(), 403, "{what} {deleted}: {}", erase.text());
                assert_eq!(stored(&ctx, pid).await, before, "{what} {deleted}");
                assert_eq!(audit_rows(&ctx, pid).await, audited, "{what} {deleted}");
            }
        }

        // An enrolment's history is its pathway's to protect.
        let denied = seed(&ctx, payload(&name, "Inpatient")).await;
        let enrolment = enrol(&ctx, denied).await;
        let open = seed(&ctx, payload(&name, "Outpatient")).await;
        for (pid, expected) in [(enrolment, 404), (open, 200), (uuid::Uuid::new_v4(), 200)] {
            let erase = request
                .post(&format!("/api/care-pathways/{pid}/erase"))
                .add_header(k.clone(), v.clone())
                .await;
            assert_eq!(erase.status_code().as_u16(), expected, "{}", erase.text());
        }
        assert_eq!(audit_rows(&ctx, enrolment).await, 0);
    })
    .await;
}

/// The job a submit answered with.
fn job_of(accepted: &axum_test::TestResponse) -> String {
    assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
    let body: Value = accepted.json();
    body["job_id"].as_str().unwrap().to_string()
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
#[allow(clippy::too_many_lines)] // one set of jobs, every route that shows one
async fn a_bulk_job_is_its_submitters_own() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let own = |access: &[&str]| {
            auth_header(&mint_as(&kid, &uuid::Uuid::new_v4().to_string(), &[("access", access)]))
        };
        let (submitter, other) = (own(&["write", "delete"]), own(&["write", "delete"]));
        let admin = own(&["admin"]);
        let get = async |auth: &(axum::http::HeaderName, axum::http::HeaderValue), path: &str| {
            let r = request
                .get(path)
                .add_header(auth.0.clone(), auth.1.clone())
                .await;
            // Neither the submitter's claims nor where they are kept.
            for claim in ["alice@example.com", "caller", "params", "attrs"] {
                assert!(!r.text().contains(claim), "{path} shows {claim}: {}", r.text());
            }
            r
        };
        let key = format!("key-{}", uuid::Uuid::new_v4().simple());
        let export = async |auth: &(axum::http::HeaderName, axum::http::HeaderValue)| {
            let accepted = request
                .post("/api/care-pathways/export")
                .add_header(auth.0.clone(), auth.1.clone())
                .add_header("idempotency-key", key.as_str())
                .json(&json!({ "format": "jsonl" }))
                .await;
            job_of(&accepted)
        };

        // An idempotency key is its sender's: the same one from another
        // caller is another job, and a retry is the same job.
        let job = export(&submitter).await;
        let others = export(&other).await;
        assert_ne!(job, others, "another caller's key found this job");
        assert_eq!(job, export(&submitter).await);

        // An import, submitted by the admin, whose status nobody else sees.
        let row = payload(&format!("Owned {key}"), "Outpatient");
        let form = MultipartForm::new().add_part(
            "file",
            Part::bytes(row.to_string().into_bytes())
                .file_name("import.jsonl")
                .mime_type("application/octet-stream"),
        );
        let accepted = request
            .post("/api/care-pathways/import")
            .add_header(admin.0.clone(), admin.1.clone())
            .multipart(form)
            .await;
        let imported = job_of(&accepted);

        // A job from before enforcement, with no submitter recorded.
        let unowned = uuid::Uuid::new_v4();
        sqlx::query(
            "INSERT INTO bulk_jobs (id, kind, entity, format, status, params, created_at, updated_at)
             VALUES ($1, 'export', 'care_pathway', 'jsonl', 'completed', '{}', now(), now())",
        )
        .bind(unowned)
        .execute(&ctx.db)
        .await
        .unwrap();

        let export_path = format!("/api/care-pathways/export/{job}");
        let import_path = format!("/api/care-pathways/import/{imported}");
        let unowned_path = format!("/api/care-pathways/export/{unowned}");
        for (who, auth, path, expected) in [
            ("submitter", &submitter, &export_path, 200),
            ("other", &other, &export_path, 404),
            ("admin", &admin, &export_path, 200),
            ("other", &other, &import_path, 404),
            ("admin", &admin, &import_path, 200),
            ("other", &other, &unowned_path, 404),
            ("admin", &admin, &unowned_path, 200),
        ] {
            let status = get(auth, path).await.status_code();
            assert_eq!(status.as_u16(), expected, "{who} {path}");
        }

        // The list is the caller's own jobs, and `limit` counts those only:
        // the newest job of all is the unowned one.
        let listed = async |auth: &(axum::http::HeaderName, axum::http::HeaderValue), query: &str| {
            let body: Value = get(auth, &format!("/api/care-pathways/bulk-jobs{query}")).await.json();
            let ids: Vec<String> = body
                .as_array()
                .unwrap()
                .iter()
                .map(|j| j["id"].as_str().unwrap().to_string())
                .collect();
            ids
        };
        assert_eq!(listed(&submitter, "?limit=1").await, std::slice::from_ref(&job));
        assert_eq!(listed(&other, "").await, [others]);
        assert!(listed(&own(&[]), "").await.is_empty());
        let all = listed(&admin, "?limit=500").await;
        for id in [&job, &imported, &unowned.to_string()] {
            assert!(all.contains(id), "admin list lacks {id}");
        }

        // The FHIR bulk export: status, file and cancel.
        let accepted = request
            .get("/fhir/$export")
            .add_header(submitter.0.clone(), submitter.1.clone())
            .await;
        assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
        let status = accepted.header("content-location").to_str().unwrap().to_string();
        let id = status.rsplit('/').next().unwrap().to_string();
        let file = format!("/fhir/$export-file/{id}/PlanDefinition.ndjson");
        for path in [&status, &file] {
            for (who, auth, expected) in [
                ("submitter", &submitter, 200),
                ("other", &other, 404),
                ("admin", &admin, 200),
            ] {
                let r = get(auth, path).await;
                assert_eq!(r.status_code().as_u16(), expected, "{who} {path}");
                if expected == 404 {
                    assert_eq!(r.json::<Value>()["resourceType"], "OperationOutcome");
                }
            }
        }
        sqlx::query("UPDATE bulk_jobs SET status = 'queued' WHERE id = $1::uuid")
            .bind(&id)
            .execute(&ctx.db)
            .await
            .unwrap();
        for (who, auth, expected, left) in [
            ("other", &other, 404, "queued"),
            ("submitter", &submitter, 202, "cancelled"),
        ] {
            let cancel = request
                .delete(&status)
                .add_header(auth.0.clone(), auth.1.clone())
                .await;
            assert_eq!(cancel.status_code().as_u16(), expected, "{who}: {}", cancel.text());
            let now: String = sqlx::query_scalar("SELECT status FROM bulk_jobs WHERE id = $1::uuid")
                .bind(&id)
                .fetch_one(&ctx.db)
                .await
                .unwrap();
            assert_eq!(now, left, "after {who}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test record_level_writes -- --ignored`"]
async fn the_insight_views_cover_only_what_the_caller_may_read() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let auth = auth_header(&mint(&kid, &[]));
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let body = |what: &str, setting: &str| {
            json!({
                "name": format!("{what} {tag}"),
                "care_setting": setting,
                "provider_id": format!("{what}-{tag}"),
                "condition_codes": [
                    { "system": "Icd10", "code": format!("{what}-{tag}") },
                    { "system": "Icd10", "code": format!("SHARED-{tag}") }
                ],
                "keywords": [format!("specialty:{what}-{tag}")],
                "in_language": [format!("x-{what}-{tag}")],
            })
        };
        let hidden = seed(&ctx, body("hidden", "MentalHealth")).await;
        let open = seed(&ctx, body("open", "Outpatient")).await;
        let masked = seed(&ctx, body("masked", "Palliative")).await;

        for view in [
            "directory",
            "coverage",
            "variants",
            "providers",
            "languages",
        ] {
            let r = request
                .get(&format!("/api/care-pathways/insights/{view}"))
                .add_header(auth.0.clone(), auth.1.clone())
                .await;
            assert_eq!(r.status_code(), 200, "{view}: {}", r.text());
            let text = r.text();
            let shown: Value = r.json();
            assert!(text.contains(&format!("open-{tag}")), "{view}: {text}");
            assert!(!text.contains(&hidden.to_string()), "{view} names it");
            assert!(!text.contains(&format!("hidden-{tag}")), "{view} counts it");
            match view {
                // The total is the pathways shown, not the pathways held.
                "directory" => {
                    let listed: usize = shown["by_setting"]
                        .as_object()
                        .unwrap()
                        .values()
                        .map(|group| group.as_array().unwrap().len())
                        .sum();
                    assert_eq!(shown["total"], listed);
                    assert!(shown["by_setting"]["MentalHealth"].is_null());
                    assert!(text.contains(&open.to_string()));
                    assert!(text.contains(&masked.to_string()));
                }
                // Two of the three providers of the shared condition, the
                // masked one under its masked id.
                "variants" => {
                    let shared = shown["variants"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|v| v["condition"] == format!("Icd10:SHARED-{tag}"))
                        .expect("shared condition");
                    assert_eq!(shared["providers"], 2, "{shared}");
                    assert!(shared["by_provider"][format!("masked-{tag}")].is_null());
                }
                "providers" => {
                    assert!(!text.contains(&format!("masked-{tag}")), "{text}");
                }
                _ => {}
            }
        }
    })
    .await;
}
