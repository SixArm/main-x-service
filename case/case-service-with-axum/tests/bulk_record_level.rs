//! Bulk import and export take the submitter's record-level decision on each
//! stored case, as `PUT` and `GET /api/cases/{pid}` do.
//!
//! Its **own test binary**, because the auth flag, policy and key set are
//! process-wide `OnceLock`s (see `tests/masking.rs`).
//!
//! `#[ignore]`d: boots the app against PostgreSQL. Run with
//! `cargo test --test bulk_record_level -- --ignored`.
#![cfg(feature = "paseto")]

use axa_test::prelude::*;
use axum_test::multipart::{MultipartForm, Part};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use case_service::app::App;
use case_service::bulk::worker::run_bulk_job;
use ed25519_dalek::SigningKey;
use rusty_paseto::core::{Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4};
use serde_json::{Value, json};
use serial_test::serial;
use sha2::{Digest, Sha256};
use uuid::Uuid;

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

/// [`mint`] for the user `sub`.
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

/// Turn enforcement on: investigations may not be read, complaints read
/// masked, a closed case may not be written, `access=admin` may
/// otherwise write and import, and `access=write` may write.
fn enforce() -> String {
    let (keys, kid) = keys_and_kid();
    let policy = json!({
        "rules": [
            { "effect": "deny", "actions": ["read"],
              "when": { "resource.case_type": ["investigation"] } },
            { "effect": "allow", "actions": ["read"],
              "when": { "resource.case_type": ["complaint"] }, "obligations": ["mask:contacts"] },
            { "effect": "deny", "actions": ["write"],
              "when": { "resource.status": ["closed"] } },
            { "effect": "allow", "actions": ["write", "destructive"],
              "when": { "access": ["admin"] } },
            { "effect": "allow", "actions": ["write"],
              "when": { "access": ["write"] } }
        ]
    });
    unsafe {
        std::env::set_var("CASE_REQUIRE_AUTH", "1");
        std::env::set_var("CASE_PASETO_KEYS", keys.to_string());
        std::env::set_var("CASE_ABAC_POLICY", policy.to_string());
        std::env::set_var(
            "CASE_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!("case-bulk-record-index-{}", std::process::id())),
        );
        std::env::set_var("CASE_SEARCH_BOOT_REINDEX", "0");
    }
    kid
}

type Auth = (axum::http::HeaderName, axum::http::HeaderValue);

/// Submit `rows` as a JSONL import and return the job id.
async fn import(
    request: &axa_test::TestServer,
    auth: &Auth,
    rows: &[Value],
    dry_run: bool,
) -> String {
    let lines: Vec<String> = rows.iter().map(Value::to_string).collect();
    let form = MultipartForm::new()
        .add_text("format", "jsonl")
        .add_text("dry_run", dry_run.to_string())
        .add_part(
            "file",
            Part::bytes(lines.join("\n").into_bytes()).file_name("import.jsonl"),
        );
    let accepted = request
        .post("/api/cases/import")
        .add_header(auth.0.clone(), auth.1.clone())
        .multipart(form)
        .await;
    assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
    accepted.json::<Value>()["job_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The answer to `GET path`, which must hold none of the submitter's claims.
async fn view(request: &axa_test::TestServer, auth: &Auth, path: &str) -> Value {
    let answer = request
        .get(path)
        .add_header(auth.0.clone(), auth.1.clone())
        .await;
    assert_eq!(answer.status_code(), 200, "{}", answer.text());
    let text = answer.text();
    assert!(
        !text.contains("alice@example.com") && !text.contains("caller"),
        "{text}"
    );
    answer.json()
}

/// The text of the artifact `url` names.
fn artifact(url: &Value) -> String {
    let path = url.as_str().expect("an artifact");
    std::fs::read_to_string(path.strip_prefix("file://").unwrap()).unwrap()
}

/// The stored title of `pid`.
async fn title(db: &sqlx::PgPool, pid: Uuid) -> String {
    sqlx::query_scalar("SELECT title FROM cases WHERE pid = $1")
        .bind(pid)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Store `payload` as a case, past the API.
async fn seed(db: &sqlx::PgPool, payload: &Value) -> Uuid {
    let case = serde_json::from_value(payload.clone()).unwrap();
    case_service::models::cases::Model::create(db, &case)
        .await
        .unwrap()
        .pid
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test bulk_record_level -- --ignored`"]
async fn an_import_takes_the_submitters_write_decision_on_the_stored_case() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let auth = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let agency = format!("agency-{}", Uuid::new_v4());
        let row = |title: &str, number: &str, status: &str| {
            json!({ "title": title, "agency_id": agency, "case_number": number,
                    "status": status })
        };
        let open = seed(&ctx.db, &row("Open", "1", "Open")).await;
        let closed = seed(&ctx.db, &row("Closed", "2", "Closed")).await;
        let by_pid = seed(&ctx.db, &json!({ "title": "By pid", "status": "Closed" })).await;

        // Every row claims a status the submitter may write; the stored
        // case behind its key decides.
        let mut named = json!({ "title": "Rewritten", "status": "Open" });
        named["pid"] = json!(by_pid);
        let rows = [
            row("Rewritten", "1", "Open"),
            row("Rewritten", "2", "Open"),
            named,
            row("New", "3", "Closed"),
        ];
        for dry_run in [true, false] {
            let job = import(&request, &auth, &rows, dry_run).await;
            let status = view(&request, &auth, &format!("/api/cases/import/{job}")).await;
            assert_eq!(status["rows_errored"], 2, "dry_run={dry_run}: {status}");
            assert_eq!(status["rows_upserted"], 1, "dry_run={dry_run}: {status}");
            assert_eq!(status["rows_created"], 1, "dry_run={dry_run}: {status}");
            let report = artifact(&status["errors_url"]);
            for refused in ["2,,forbidden,", "3,,forbidden,"] {
                assert!(report.contains(refused), "dry_run={dry_run}: {report}");
            }
        }
        assert_eq!(title(&ctx.db, open).await, "Rewritten");
        assert_eq!(title(&ctx.db, closed).await, "Closed");
        assert_eq!(title(&ctx.db, by_pid).await, "By pid");

        // The submitter is kept for the worker, without the session id and
        // display name, and no job view shows it.
        let kept: Value = sqlx::query_scalar(
            "SELECT params->'caller' FROM bulk_jobs ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(&ctx.db)
        .await
        .unwrap();
        assert_eq!(kept["attrs"], json!({ "access": ["admin"] }), "{kept}");
        assert_eq!(kept["sid"], "", "{kept}");
        assert_eq!(kept["name"], "", "{kept}");
        view(&request, &auth, "/api/cases/bulk-jobs").await;

        // A job with no submitter recorded may replace nothing.
        let job = import(&request, &auth, &[row("Again", "1", "Open")], true).await;
        sqlx::query("UPDATE bulk_jobs SET params = '{}' WHERE id = $1::uuid")
            .bind(&job)
            .execute(&ctx.db)
            .await
            .unwrap();
        run_bulk_job(&ctx, job.parse().unwrap()).await.unwrap();
        let status = view(&request, &auth, &format!("/api/cases/import/{job}")).await;
        assert_eq!(status["rows_errored"], 1, "{status}");
        assert_eq!(title(&ctx.db, open).await, "Rewritten");
    })
    .await;
}

/// An exported masked row, imported again, must not put the redacted values
/// over the real ones: a row naming a case masked for the submitter is
/// refused, whatever the row itself claims to be.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test bulk_record_level -- --ignored`"]
async fn an_import_may_not_replace_a_case_masked_for_the_submitter() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let auth = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let pid = seed(
            &ctx.db,
            &json!({ "title": "Real", "case_type": "Complaint", "subjects": ["person:real"] }),
        )
        .await;
        let rows = [json!({ "pid": pid, "title": "Redacted", "case_type": "Housing" })];
        for dry_run in [true, false] {
            let job = import(&request, &auth, &rows, dry_run).await;
            let status = view(&request, &auth, &format!("/api/cases/import/{job}")).await;
            assert_eq!(status["rows_errored"], 1, "dry_run={dry_run}: {status}");
            let report = artifact(&status["errors_url"]);
            assert!(report.contains("1,,forbidden,"), "{report}");
        }
        assert_eq!(title(&ctx.db, pid).await, "Real");
    })
    .await;
}

/// The decision is on the row the import holds the lock on: a case closed
/// while the import waited for it is refused.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test bulk_record_level -- --ignored`"]
async fn an_import_racing_a_change_of_status_is_decided_on_the_new_status() {
    use sqlx::Connection as _;

    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let auth = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let mut row = json!({ "title": "Raced", "status": "Open", "case_number": "1",
                              "agency_id": format!("agency-{}", Uuid::new_v4()) });
        let pid = seed(&ctx.db, &row).await;
        row["title"] = json!("Rewritten");

        // Both on connections of their own: the import holds the pool's.
        let options = ctx.db.connect_options();
        let mut holder = sqlx::PgConnection::connect_with(&options).await.unwrap();
        let mut watcher = sqlx::PgConnection::connect_with(&options).await.unwrap();
        let mut held = holder.begin().await.unwrap();
        sqlx::query(
            "UPDATE cases SET data = jsonb_set(data, '{status}', '\"Closed\"') WHERE pid = $1",
        )
        .bind(pid)
        .execute(&mut *held)
        .await
        .unwrap();
        let close = async {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let waiting: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM pg_stat_activity \
                     WHERE datname = current_database() AND wait_event_type = 'Lock' \
                       AND query ILIKE '%cases%'",
                )
                .fetch_one(&mut watcher)
                .await
                .unwrap();
                if waiting > 0 {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "the import never waited"
                );
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            held.commit().await.unwrap();
        };
        let rows = [row];
        let (job, ()) = tokio::join!(import(&request, &auth, &rows, false), close);
        let status = view(&request, &auth, &format!("/api/cases/import/{job}")).await;
        assert_eq!(status["rows_errored"], 1, "{status}");
        assert_eq!(title(&ctx.db, pid).await, "Raced");
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test bulk_record_level -- --ignored`"]
async fn an_export_takes_the_submitters_read_decision_on_each_case() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let auth = auth_header(&mint(&kid, &[("access", &["admin"])]));
        let subject = |case_type: &str| {
            json!({ "title": "Exported", "case_type": case_type,
                    "subjects": [format!("person:{case_type}")] })
        };
        let open = seed(&ctx.db, &subject("Housing")).await;
        let masked = seed(&ctx.db, &subject("Complaint")).await;
        // An unreadable payload, stored after the others, so listed first:
        // it is left out and must not shift the ids of the rows after it.
        let unreadable = seed(&ctx.db, &subject("Housing")).await;
        sqlx::query("UPDATE cases SET data = '5' WHERE pid = $1")
            .bind(unreadable)
            .execute(&ctx.db)
            .await
            .unwrap();
        let hidden = seed(&ctx.db, &subject("Investigation")).await;

        for (profile, filter) in [("full", None), ("full", Some("Exported")), ("masked", None)] {
            let accepted = request
                .post("/api/cases/export")
                .add_header(auth.0.clone(), auth.1.clone())
                .json(&json!({ "masking_profile": profile, "q": filter }))
                .await;
            assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
            let job = accepted.json::<Value>()["job_id"]
                .as_str()
                .unwrap()
                .to_string();
            let status = view(&request, &auth, &format!("/api/cases/export/{job}")).await;
            let text = artifact(&status["download_url"]);
            let rows: Vec<Value> = text
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(status["rows_total"], rows.len(), "{status}");
            let subjects = |pid: Uuid| {
                rows.iter()
                    .find(|row| row["pid"] == json!(pid))
                    .map(|row| row["subjects"].clone())
            };
            let shown = if profile == "full" {
                json!(["person:Housing"])
            } else {
                json!([])
            };
            assert_eq!(subjects(open), Some(shown), "{profile}: {text}");
            assert_eq!(subjects(masked), Some(json!([])), "{profile}: {text}");
            assert_eq!(subjects(hidden), None, "{profile}: {text}");
            assert_eq!(subjects(unreadable), None, "{profile}: {text}");

            // With no submitter recorded, nothing is exported.
            sqlx::query("UPDATE bulk_jobs SET params = params - 'caller' WHERE id = $1::uuid")
                .bind(&job)
                .execute(&ctx.db)
                .await
                .unwrap();
            run_bulk_job(&ctx, job.parse().unwrap()).await.unwrap();
            let status = view(&request, &auth, &format!("/api/cases/export/{job}")).await;
            assert_eq!(status["rows_total"], 0, "{status}");
        }
    })
    .await;
}

/// A job's status, its place in the list and its idempotency key are its
/// submitter's; a caller allowed destructive actions sees every job.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with `cargo test --test bulk_record_level -- --ignored`"]
async fn a_bulk_job_is_its_submitters_own() {
    let kid = enforce();
    request::<App, _, _>(|request, ctx| async move {
        let own = |access: &[&str]| {
            auth_header(&mint_as(&kid, &Uuid::new_v4().to_string(), &[("access", access)]))
        };
        let (submitter, other, admin) = (own(&["write"]), own(&["write"]), own(&["admin"]));
        let key = format!("key-{}", Uuid::new_v4());
        let export = async |auth: &Auth| {
            let accepted = request
                .post("/api/cases/export")
                .add_header(auth.0.clone(), auth.1.clone())
                .add_header("idempotency-key", key.as_str())
                .json(&json!({ "format": "jsonl" }))
                .await;
            assert_eq!(accepted.status_code(), 202, "{}", accepted.text());
            accepted.json::<Value>()["job_id"]
                .as_str()
                .unwrap()
                .to_string()
        };

        // The same key from another caller is another job; a retry is not.
        let job = export(&submitter).await;
        let others = export(&other).await;
        assert_ne!(job, others, "another caller's key found this job");
        assert_eq!(job, export(&submitter).await);

        // The newest job of all has no submitter recorded.
        let unowned = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO bulk_jobs (id, kind, entity, format, status, params, created_at, updated_at)
             VALUES ($1, 'export', 'case', 'jsonl', 'completed', '{}', $2, $2)",
        )
        .bind(unowned)
        .bind(chrono::Utc::now())
        .execute(&ctx.db)
        .await
        .unwrap();
        let unowned = unowned.to_string();

        for (who, auth, id, expected) in [
            ("submitter", &submitter, &job, 200),
            ("other", &other, &job, 404),
            ("admin", &admin, &job, 200),
            ("other", &other, &unowned, 404),
            ("admin", &admin, &unowned, 200),
        ] {
            let answer = request
                .get(&format!("/api/cases/export/{id}"))
                .add_header(auth.0.clone(), auth.1.clone())
                .await;
            assert_eq!(answer.status_code().as_u16(), expected, "{who} {id}");
        }

        // `limit` counts the caller's own jobs, not the newer ones of others.
        let listed = async |auth: &Auth, query: &str| {
            let jobs = view(&request, auth, &format!("/api/cases/bulk-jobs{query}")).await;
            let ids: Vec<String> = jobs
                .as_array()
                .unwrap()
                .iter()
                .map(|j| j["id"].as_str().unwrap().to_string())
                .collect();
            ids
        };
        assert_eq!(listed(&submitter, "?limit=1").await, std::slice::from_ref(&job));
        assert_eq!(listed(&other, "").await, std::slice::from_ref(&others));
        assert!(listed(&own(&[]), "").await.is_empty());
        let all = listed(&admin, "").await;
        for id in [&job, &others, &unowned] {
            assert!(all.contains(id), "admin list lacks {id}");
        }
    })
    .await;
}
