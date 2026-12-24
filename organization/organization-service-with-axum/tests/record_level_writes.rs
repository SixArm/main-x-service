//! The record-level decision on every write to one organization, and on
//! the reads that name one (UPD-2): update, delete and their FHIR twins,
//! merge, a review decision, the masked view, the audit trail, recent
//! events, and bulk import and export.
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
use ed25519_dalek::SigningKey;
use organization_service::app::App;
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

/// Turn enforcement on with a policy keyed on the stored jurisdiction:
/// `je` may not be read, `im` reads masked, `fr` may be read but not
/// written, and `access=admin` may otherwise write, delete and merge.
fn enforce() -> String {
    let (keys, kid) = keys_and_kid();
    let policy = json!({
        "rules": [
            { "effect": "deny", "actions": ["read"],
              "when": { "resource.jurisdiction": ["je"] } },
            { "effect": "allow", "actions": ["read"],
              "when": { "resource.jurisdiction": ["im"] }, "obligations": ["mask"] },
            { "effect": "deny", "actions": ["write", "destructive"],
              "when": { "resource.jurisdiction": ["fr"] } },
            { "effect": "allow", "actions": ["write", "destructive"],
              "when": { "access": ["admin"] } },
            { "effect": "allow", "actions": ["write"],
              "when": { "access": ["write"] } },
            { "effect": "allow", "actions": ["delete"],
              "when": { "access": ["delete"] } }
        ]
    });
    unsafe {
        std::env::set_var("ORGANIZATION_REQUIRE_AUTH", "1");
        std::env::set_var("ORGANIZATION_PASETO_KEYS", keys.to_string());
        std::env::set_var("ORGANIZATION_ABAC_POLICY", policy.to_string());
        std::env::set_var(
            "ORGANIZATION_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!(
                "organization-record-writes-index-{}",
                std::process::id()
            )),
        );
        std::env::set_var("ORGANIZATION_SEARCH_BOOT_REINDEX", "0");
    }
    kid
}

/// A payload in `jurisdiction`, under a name no other test uses.
fn payload(name: &str, jurisdiction: &str) -> Value {
    json!({ "name": name, "jurisdiction": jurisdiction })
}

/// Seed an organization through the model layer and return its pid.
async fn seed(ctx: &axa::AppContext, body: Value) -> uuid::Uuid {
    let org: organization_matcher::Organization = serde_json::from_value(body).unwrap();
    organization_service::streaming::create_and_emit(&ctx.db, &org, None)
        .await
        .expect("seed")
        .pid
}

/// The stored payload and whether the row is still active.
async fn stored(ctx: &axa::AppContext, pid: uuid::Uuid) -> (Value, bool) {
    sqlx::query_as("SELECT data, active FROM organizations WHERE pid = $1")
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
        for (what, jurisdiction) in [("denied", "FR"), ("masked", "IM")] {
            let name = format!("Stored {what} {}", uuid::Uuid::new_v4().simple());
            let pid = seed(&ctx, payload(&name, jurisdiction)).await;
            let before = stored(&ctx, pid).await;
            let audited = audit_rows(&ctx, pid).await;
            // The body claims a jurisdiction the policy would allow: the
            // stored one decides.
            let put = request
                .put(&format!("/api/organizations/{pid}"))
                .add_header(k.clone(), v.clone())
                .json(&payload(&name, "GB"))
                .await;
            assert_eq!(put.status_code(), 403, "{what} PUT: {}", put.text());
            let delete = request
                .delete(&format!("/api/organizations/{pid}"))
                .add_header(k.clone(), v.clone())
                .await;
            assert_eq!(
                delete.status_code(),
                403,
                "{what} DELETE: {}",
                delete.text()
            );

            let fhir = format!("/fhir/Organization/{pid}");
            let put = request
                .put(&fhir)
                .add_header(k.clone(), v.clone())
                .json(&json!({ "resourceType": "Organization", "name": name }))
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
        let pid = seed(&ctx, payload(&name, "GB")).await;
        let put = request
            .put(&format!("/api/organizations/{pid}"))
            .add_header(k.clone(), v.clone())
            .json(&payload(&name, "GB"))
            .await;
        assert_eq!(put.status_code(), 200, "{}", put.text());
        let delete = request
            .delete(&format!("/fhir/Organization/{pid}"))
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
        let open = seed(&ctx, payload(&name, "GB")).await;
        for (what, jurisdiction) in [("denied", "FR"), ("masked", "IM"), ("hidden", "JE")] {
            let other = seed(&ctx, payload(&name, jurisdiction)).await;
            for (main, duplicate) in [(open, other), (other, open)] {
                let merge = request
                    .post("/api/organizations/merge")
                    .add_header(k.clone(), v.clone())
                    .json(&json!({ "main_pid": main, "duplicate_pid": duplicate }))
                    .await;
                assert_eq!(merge.status_code(), 403, "{what}: {}", merge.text());
            }
            assert!(stored(&ctx, other).await.1, "{what}: still active");
            assert!(stored(&ctx, open).await.1);
        }
        let twin = seed(&ctx, payload(&name, "GB")).await;
        let merge = request
            .post("/api/organizations/merge")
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
        let open = seed(&ctx, payload(&name, "GB")).await;
        for (jurisdiction, expected) in [("JE", 404), ("IM", 403), ("FR", 403), ("GB", 200)] {
            let other = seed(&ctx, payload(&name, jurisdiction)).await;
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
            let decided = request
                .post(&format!("/api/organizations/review-queue/{id}/decision"))
                .add_header(k.clone(), v.clone())
                .json(&json!({ "status": "rejected" }))
                .await;
            assert_eq!(
                decided.status_code().as_u16(),
                expected,
                "{jurisdiction}: {}",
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
            assert_eq!(status, left, "{jurisdiction}");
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
        let hidden = seed(&ctx, payload(&name, "JE")).await;
        let shown = seed(&ctx, payload(&name, "GB")).await;
        for deleted in [false, true] {
            if deleted {
                for pid in [hidden, shown] {
                    let gone = request
                        .delete(&format!("/api/organizations/{pid}"))
                        .add_header(k.clone(), v.clone())
                        .await;
                    assert_eq!(gone.status_code(), 200, "{}", gone.text());
                }
            } else {
                for view in ["", "/masked"] {
                    let denied = request
                        .get(&format!("/api/organizations/{hidden}{view}"))
                        .add_header(k.clone(), v.clone())
                        .await;
                    assert_eq!(denied.status_code(), 403, "{view}: {}", denied.text());
                }
            }
            let denied = request
                .get(&format!("/api/organizations/{hidden}/audit"))
                .add_header(k.clone(), v.clone())
                .await;
            assert_eq!(denied.status_code(), 403, "deleted={deleted}");
            let allowed = request
                .get(&format!("/api/organizations/{shown}/audit"))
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
        let hidden = seed(&ctx, payload(&name, "JE")).await;
        let masked = seed(&ctx, payload(&name, "IM")).await;
        let full = seed(&ctx, payload(&name, "GB")).await;
        // A record with no row left: no decision can be made on it.
        let lost = seed(&ctx, payload(&name, "GB")).await;
        sqlx::query("DELETE FROM organizations WHERE pid = $1")
            .bind(lost)
            .execute(&ctx.db)
            .await
            .unwrap();
        let answer = request
            .get("/api/organizations/events/recent")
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
        .post("/api/organizations/import")
        .add_header(auth.0.clone(), auth.1.clone())
        .multipart(form)
        .await;
    assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
    let job = accepted.json::<Value>()["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    request
        .get(&format!("/api/organizations/import/{job}"))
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
        let keyed = |jurisdiction: &str, value: &str| {
            json!({ "name": name, "jurisdiction": jurisdiction,
                    "identifiers": [{ "scheme": "Lei", "value": value }] })
        };
        let denied = seed(&ctx, keyed("FR", "5493001KJTIIGC8Y1R12")).await;
        let open = seed(&ctx, keyed("GB", "529900T8BM49AURSDO55")).await;
        let hidden = seed(&ctx, payload(&name, "JE")).await;
        let mut with_phone = payload(&name, "IM");
        with_phone["telephone"] = json!("+44 1624 555 0199");
        let masked = seed(&ctx, with_phone).await;
        let before = stored(&ctx, denied).await;

        // The rows claim a jurisdiction the caller may write; the stored
        // record behind each key decides.
        let rows = [
            keyed("GB", "5493001KJTIIGC8Y1R12"),
            keyed("GB", "529900T8BM49AURSDO55"),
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
            .post("/api/organizations/export")
            .add_header(auth.0.clone(), auth.1.clone())
            .json(&json!({ "format": "jsonl", "masking_profile": "full" }))
            .await;
        assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
        let job = accepted.json::<Value>()["job_id"]
            .as_str()
            .unwrap()
            .to_string();
        let status: Value = request
            .get(&format!("/api/organizations/export/{job}"))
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
        assert!(!line.contains("555 0199"), "masked under `full`: {line}");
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
                .post("/api/organizations/export")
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
        let row = payload(&format!("Owned {key}"), "GB");
        let form = MultipartForm::new().add_part(
            "file",
            Part::bytes(row.to_string().into_bytes())
                .file_name("import.jsonl")
                .mime_type("application/octet-stream"),
        );
        let accepted = request
            .post("/api/organizations/import")
            .add_header(admin.0.clone(), admin.1.clone())
            .multipart(form)
            .await;
        let imported = job_of(&accepted);

        // A job from before enforcement, with no submitter recorded.
        let unowned = uuid::Uuid::new_v4();
        sqlx::query(
            "INSERT INTO bulk_jobs (id, kind, entity, format, status, params, created_at, updated_at)
             VALUES ($1, 'export', 'organization', 'jsonl', 'completed', '{}', now(), now())",
        )
        .bind(unowned)
        .execute(&ctx.db)
        .await
        .unwrap();

        let export_path = format!("/api/organizations/export/{job}");
        let import_path = format!("/api/organizations/import/{imported}");
        let unowned_path = format!("/api/organizations/export/{unowned}");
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
            let body: Value = get(auth, &format!("/api/organizations/bulk-jobs{query}")).await.json();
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
    })
    .await;
}
