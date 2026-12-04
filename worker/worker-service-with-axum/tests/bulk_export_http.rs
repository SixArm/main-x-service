//! Integration tests for worker bulk export (`NW-14`, NWS-A9, SEC-B4, SEC-B8, SEC-B9).
//!
//! `#[ignore]`d — requires a running `PostgreSQL` via `DB_URL`.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::NaiveDate;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;
use worker_service::bulk::pipeline::{ExportParams, stream_export_to_store};
use worker_service::bulk::store::{ArtifactStore, LocalFsArtifactStore};
use worker_service::bulk::{BulkFormat, MaskingProfile, csv, jsonl};
use worker_service::models::Worker;

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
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

async fn post_json(
    app: &axum::Router,
    uri: &str,
    body: &Value,
    key: Option<&str>,
    purpose: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::post(uri).header("content-type", "application/json");
    if let Some(k) = key {
        builder = builder.header("idempotency-key", k);
    }
    if let Some(p) = purpose {
        builder = builder.header("x-purpose-of-use", p);
    }
    send(
        app,
        builder
            .body(Body::from(serde_json::to_vec(body).unwrap()))
            .unwrap(),
    )
    .await
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    send(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

async fn delete_worker(app: &axum::Router, id: &str) -> StatusCode {
    let (status, _) = send(
        app,
        Request::delete(format!("/api/workers/{id}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    status
}

fn read_artifact(download_url: &str) -> String {
    let path = download_url
        .strip_prefix("file://")
        .expect("local store returns file:// reference");
    std::fs::read_to_string(path).expect("read export artifact")
}

fn letters() -> String {
    Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(10)
        .map(|c| char::from(b'a' + u8::try_from(c.to_digit(16).unwrap()).unwrap()))
        .collect()
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn bulk_export_formats_masking_soft_deleted_audit_and_idempotency() {
    let app = common::create_test_router().await;
    let marker = format!("NwExit{}", letters());

    // Create two active workers (one with sensitive fields) and soft-delete the second.
    let (status, w1) = post_json(
        &app,
        "/api/workers",
        &json!({
            "name": { "family": format!("{marker}Active"), "given": ["Aled"] },
            "gender": "male",
            "worker_type": "doctor",
            "birth_date": "1980-03-14",
            "tax_id": "123-45-6789"
        }),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{w1}");

    let (status, w2) = post_json(
        &app,
        "/api/workers",
        &json!({
            "name": { "family": format!("{marker}Deleted"), "given": ["Beth"] },
            "gender": "female",
            "worker_type": "nurse",
            "tax_id": "987-65-4321"
        }),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{w2}");
    let w2_id = w2["id"].as_str().expect("w2 id");
    assert_eq!(
        delete_worker(&app, w2_id).await,
        StatusCode::NO_CONTENT,
        "soft-delete w2"
    );

    // 1. Default JSONL export (`masked`): redacts tax_id and omits soft-deleted w2.
    let (status, accepted) = post_json(
        &app,
        "/api/workers/export",
        &json!({ "format": "jsonl" }),
        None,
        Some("care"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let jsonl_id = accepted["job_id"].as_str().expect("job_id").to_string();

    let (status, job) = get(&app, &format!("/api/workers/export/{jsonl_id}")).await;
    assert_eq!(status, StatusCode::OK, "{job}");
    assert_eq!(job["kind"], "export");
    assert_eq!(job["format"], "jsonl");
    assert_eq!(job["status"], "completed");

    let jsonl_text = read_artifact(job["download_url"].as_str().expect("download_url"));
    let exported_workers: Vec<Worker> = jsonl_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| jsonl::parse_line(l).expect("valid worker JSONL line"))
        .collect();
    let w1_exported = exported_workers
        .iter()
        .find(|w| w.name.family == format!("{marker}Active"))
        .expect("active worker included in default export");
    assert_eq!(w1_exported.tax_id.as_deref(), Some("***-**-6789"));
    assert!(
        !exported_workers.iter().any(|w| w.id.to_string() == w2_id),
        "soft-deleted worker must be omitted by default"
    );

    // 2. Full CSV exit export with `include_soft_deleted: true`: includes unmasked tax_id and w2.
    let (status, accepted_csv) = post_json(
        &app,
        "/api/workers/export",
        &json!({
            "format": "csv",
            "masking_profile": "full",
            "include_soft_deleted": true
        }),
        None,
        Some("legal"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted_csv}");
    let csv_id = accepted_csv["job_id"].as_str().unwrap();
    let (status, csv_job) = get(&app, &format!("/api/workers/export/{csv_id}")).await;
    assert_eq!(status, StatusCode::OK, "{csv_job}");
    assert_eq!(csv_job["format"], "csv");
    assert_eq!(csv_job["status"], "completed");

    let csv_bytes = read_artifact(csv_job["download_url"].as_str().unwrap());
    let csv_workers: Vec<Worker> = csv::decode(csv_bytes.as_bytes(), b',')
        .expect("csv decode")
        .into_iter()
        .map(|r| r.expect("valid CSV worker row"))
        .collect();
    let full_w1 = csv_workers
        .iter()
        .find(|w| w.name.family == format!("{marker}Active"))
        .expect("active worker in full CSV");
    assert_eq!(full_w1.tax_id.as_deref(), Some("123-45-6789"));
    assert!(
        csv_workers.iter().any(|w| w.id.to_string() == w2_id),
        "soft-deleted worker included when include_soft_deleted=true"
    );

    // 3. Zero-row TSV export: still writes valid TSV header + EXPORT audit row.
    let missing_q = format!("NoSuchWorker{}", Uuid::new_v4().simple());
    let (status, accepted_zero) = post_json(
        &app,
        "/api/workers/export",
        &json!({ "format": "tsv", "q": missing_q }),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted_zero}");
    let zero_id = accepted_zero["job_id"].as_str().unwrap();
    let (status, zero_job) = get(&app, &format!("/api/workers/export/{zero_id}")).await;
    assert_eq!(status, StatusCode::OK, "{zero_job}");
    assert_eq!(zero_job["rows_total"], 0);
    let tsv_text = read_artifact(zero_job["download_url"].as_str().unwrap());
    assert_eq!(tsv_text.lines().count(), 1, "zero-row TSV still has header");
    assert!(tsv_text.contains('\t'));

    // Check recent audit rows contain WorkerBulkExport EXPORT for zero_id and chain verifies.
    let (status, recent) = get(&app, "/api/audit/recent?limit=20").await;
    assert_eq!(status, StatusCode::OK, "{recent}");
    let logs = recent.as_array().expect("recent audit array");
    assert!(
        logs.iter().any(|row| {
            row["action"] == "EXPORT"
                && row["entity_type"] == "WorkerBulkExport"
                && row["entity_id"] == zero_id
        }),
        "zero-row bulk export must be audited: {recent}"
    );
    let (status, verify) = get(&app, "/api/audit/verify").await;
    assert_eq!(status, StatusCode::OK, "{verify}");
    assert_eq!(verify["verified"], true, "{verify}");

    // 4. Bulk-jobs listing & by-id lookup, plus validation refusals & idempotency.
    let (status, jobs) = get(&app, "/api/workers/bulk-jobs?limit=10").await;
    assert_eq!(status, StatusCode::OK, "{jobs}");
    assert!(jobs.as_array().unwrap().iter().any(|j| j["id"] == jsonl_id));
    let (status, one) = get(&app, &format!("/api/workers/bulk-jobs/{csv_id}")).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["id"], csv_id);

    let (status, bad_fmt) = post_json(
        &app,
        "/api/workers/export",
        &json!({ "format": "xml" }),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_fmt}");

    let (status, bad_profile) = post_json(
        &app,
        "/api/workers/export",
        &json!({ "format": "jsonl", "masking_profile": "raw" }),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_profile}");

    let (status, missing) = get(&app, &format!("/api/workers/export/{}", Uuid::new_v4())).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");

    let idem_key = format!("idem-{}", Uuid::new_v4());
    let (_, e1) = post_json(
        &app,
        "/api/workers/export",
        &json!({ "format": "jsonl" }),
        Some(&idem_key),
        None,
    )
    .await;
    let (_, e2) = post_json(
        &app,
        "/api/workers/export",
        &json!({ "format": "jsonl" }),
        Some(&idem_key),
        None,
    )
    .await;
    assert_eq!(e1["job_id"], e2["job_id"]);
}

#[tokio::test]
#[ignore = "requires a running PostgreSQL via DB_URL"]
async fn bulk_export_enforces_per_record_abac_omission_and_obligations() {
    let state = common::create_test_app_state().await;
    let dir = tempfile::tempdir().unwrap();
    let store = LocalFsArtifactStore::new(dir.path());

    // Ensure at least two distinct records exist with demographics set.
    let marker = format!("NwAbac{}", letters());
    let mut denied_worker = Worker::new(
        worker_service::models::HumanName {
            use_type: None,
            family: format!("{marker}Denied"),
            given: vec!["Catrin".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        worker_service::models::Gender::Female,
    );
    denied_worker.birth_date = NaiveDate::from_ymd_opt(1991, 6, 1);

    let mut masked_worker = Worker::new(
        worker_service::models::HumanName {
            use_type: None,
            family: format!("{marker}Allowed"),
            given: vec!["Dafydd".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        worker_service::models::Gender::Male,
    );
    masked_worker.birth_date = NaiveDate::from_ymd_opt(1988, 2, 20);
    masked_worker.tax_id = Some("555-44-3333".to_string());

    let ctx = worker_service::db::AuditContext::default();
    let denied_saved = state
        .worker_repository
        .create(&denied_worker, &ctx)
        .await
        .unwrap();
    let allowed_saved = state
        .worker_repository
        .create(&masked_worker, &ctx)
        .await
        .unwrap();

    let params = ExportParams {
        format: BulkFormat::Jsonl,
        masking_profile: MaskingProfile::Full,
        limit: 1000,
        ..ExportParams::default()
    };

    let (reference, outcome) = stream_export_to_store(
        state.worker_repository.as_ref(),
        None,
        &store,
        "jobs/abac-test/export.jsonl",
        &params,
        |w| {
            if w.id == denied_saved.id {
                None
            } else if w.id == allowed_saved.id {
                Some(vec!["mask:demographics".to_string()])
            } else {
                Some(Vec::new())
            }
        },
    )
    .await
    .expect("stream export");

    assert!(outcome.rows_omitted_by_abac >= 1);
    let raw = String::from_utf8(store.get(&reference).await.unwrap()).unwrap();
    let rows: Vec<Worker> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| jsonl::parse_line(l).unwrap())
        .collect();

    assert!(!rows.iter().any(|w| w.id == denied_saved.id));
    let got_allowed = rows
        .iter()
        .find(|w| w.id == allowed_saved.id)
        .expect("allowed worker exported");
    // Even under MaskingProfile::Full, the ABAC `mask:demographics` obligation hid birth_date and gender.
    assert_eq!(got_allowed.birth_date, None);
    assert_eq!(got_allowed.gender, worker_service::models::Gender::Unknown);
    assert_eq!(got_allowed.tax_id.as_deref(), Some("555-44-3333"));
}
