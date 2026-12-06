//! A worker sharing a decisive identifier is a duplicate candidate whatever the
//! family name is (AUD-M17).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;
use worker_service::app::App;
use worker_service::db::{AuditContext, PgWorkerRepository, WorkerRepository};
use worker_service::models::{
    DocumentType, Gender, HumanName, Identifier, IdentifierType, IdentityDocument, Worker,
};

/// A value no other record holds.
fn unique() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Someone whose names no other record resembles.
fn stranger() -> Worker {
    Worker::new(
        HumanName {
            use_type: None,
            family: format!("Zq{}", unique()),
            given: vec![format!("Gv{}", unique())],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Unknown,
    )
}

/// A valid NHS number, unlikely to be held by another record.
fn nhs_number() -> String {
    loop {
        let body = format!("{:09}", uuid::Uuid::new_v4().as_u128() % 1_000_000_000);
        let sum: u32 = body
            .chars()
            .zip((2..=10).rev())
            .map(|(digit, weight)| digit.to_digit(10).expect("digit") * weight)
            .sum();
        let check = (11 - sum % 11) % 11;
        if check < 10 {
            return format!("{body}{check}");
        }
    }
}

/// One woman, under a family name that starts with `family`.
fn woman(family: &str) -> Worker {
    let mut worker = stranger();
    worker.name.family = format!("{family}{}", unique());
    worker.name.given = vec!["Alexandra".into()];
    worker.gender = Gender::Female;
    worker.birth_date = chrono::NaiveDate::from_ymd_opt(1987, 3, 14);
    worker
}

/// A well-formed US Social Security number, the form the matcher reads a
/// worker's tax ID as, unlikely to be held by another record.
fn ssn() -> String {
    let n = uuid::Uuid::new_v4().as_u128();
    format!(
        "{:03}-{:02}-{:04}",
        1 + n % 665,
        1 + (n >> 16) % 99,
        1 + (n >> 32) % 9999
    )
}

/// [`woman`] with tax ID `tax_id`.
fn taxed(family: &str, tax_id: &str) -> Worker {
    let mut worker = woman(family);
    worker.tax_id = Some(tax_id.to_string());
    worker
}

/// [`woman`] holding passport `number`.
fn travelling(family: &str, number: &str) -> Worker {
    let mut worker = woman(family);
    worker.documents = vec![IdentityDocument {
        document_type: DocumentType::Passport,
        number: number.to_string(),
        issuing_country: Some("GB".into()),
        issuing_authority: None,
        issue_date: None,
        expiry_date: None,
        verified: false,
    }];
    worker
}

/// [`woman`] with NHS number `nhs`.
fn employed(family: &str, nhs: &str) -> Worker {
    let mut worker = woman(family);
    worker.identifiers = vec![Identifier {
        use_type: None,
        identifier_type: IdentifierType::Other,
        system: "https://fhir.nhs.uk/Id/nhs-number".into(),
        value: nhs.to_string(),
        assigner: None,
    }];
    worker
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_shared_identifier_under_another_name_is_flagged() {
    let config = worker_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let app = App::boot_test().await.expect("boot");
    let repository = PgWorkerRepository::new(app.app_context.db.clone());
    let router = app.router.expect("router");

    // The same woman before and after she changed her family name. A pair
    // with nothing else in common is compared too, but the matcher's score
    // decides whether it is flagged.
    let (tax, passport, nhs) = (ssn(), unique(), nhs_number());
    let pairs = [
        ("tax id", taxed("Maiden", &tax), taxed("Married", &tax)),
        (
            "passport",
            travelling("Maiden", &passport),
            travelling("Married", &passport),
        ),
        (
            "NHS number",
            employed("Maiden", &nhs),
            employed("Married", &nhs),
        ),
    ];

    let mut missed = Vec::new();
    for (case, stored, probe) in pairs {
        let id = repository
            .create(&stored, &AuditContext::default())
            .await
            .expect("create")
            .id
            .to_string();
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/workers/check-duplicates")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&probe).expect("json")))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK, "{case}");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        if body["potential_matches"][0]["worker"]["id"] != Value::String(id) {
            missed.push(case);
        }
    }
    assert!(missed.is_empty(), "duplicates not flagged: {missed:?}");
}

/// `POST path` with a JSON body, answered `200`.
async fn post(router: &axum::Router, path: &str, body: Vec<u8>) -> Value {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

/// Above every score the pairs below reach, so only their evidence can queue
/// them.
const SCAN_THRESHOLD: f64 = 0.9;

/// Runs the batch scan over every record, a page at a time.
async fn scan_all(router: &axum::Router) {
    let mut after = Value::Null;
    loop {
        // An `auto_merge_threshold` below `threshold` must not let a pair
        // queued only on its evidence be merged.
        let mut request = serde_json::json!({
            "max_candidates": 50,
            "threshold": SCAN_THRESHOLD,
            "auto_merge_threshold": 0.1,
        });
        if !after.is_null() {
            request["after"] = after.clone();
        }
        let body = post(
            router,
            "/api/workers/deduplicate",
            serde_json::to_vec(&request).expect("json"),
        )
        .await;
        after = body["next_after"].clone();
        if after.is_null() {
            return;
        }
    }
}

// AUD-M18: evidence that proves two records are one person flags them for
// review however low the score, and never merges them by itself.
#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_proven_pair_under_the_threshold_is_queued_for_review() {
    let config = worker_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let app = App::boot_test().await.expect("boot");
    let db = app.app_context.db.clone();
    let repository = PgWorkerRepository::new(db.clone());
    let router = app.router.expect("router");

    // Unrelated names; only the identifier, sex and birth date agree.
    let renamed = |mut worker: Worker| {
        worker.name = stranger().name;
        worker
    };
    let (tax, passport) = (ssn(), unique());
    let pairs = [
        (
            "tax id",
            taxed("Maiden", &tax),
            renamed(taxed("Married", &tax)),
        ),
        (
            "passport",
            travelling("Maiden", &passport),
            renamed(travelling("Married", &passport)),
        ),
    ];

    let mut missed = Vec::new();
    let mut stored_pairs = Vec::new();
    for (case, first, second) in pairs {
        let mut ids = Vec::new();
        for worker in [&first, &second] {
            let created = repository
                .create(worker, &AuditContext::default())
                .await
                .expect("create");
            ids.push(created.id);
        }
        let mut probe = second.clone();
        probe.id = ids[1];
        let body = post(
            &router,
            "/api/workers/check-duplicates",
            serde_json::to_vec(&probe).expect("json"),
        )
        .await;
        let found = &body["potential_matches"][0];
        if found["worker"]["id"] != Value::String(ids[0].to_string()) {
            missed.push(format!("{case}: check-duplicates"));
        }
        stored_pairs.push((case, ids[0], ids[1]));
    }

    scan_all(&router).await;
    for (case, a, b) in stored_pairs {
        let row: Option<(String, f64)> = sqlx::query_as(
            "SELECT status, match_score FROM review_queue \
             WHERE (record_id_a = $1 AND record_id_b = $2) \
                OR (record_id_a = $2 AND record_id_b = $1)",
        )
        .bind(a)
        .bind(b)
        .fetch_optional(&db)
        .await
        .expect("review queue");
        match row {
            Some((status, score)) => {
                assert_eq!(status, "pending", "{case} scored {score}");
                assert!(
                    score < SCAN_THRESHOLD,
                    "{case} no longer tests a low score: {score}"
                );
            }
            None => missed.push(format!("{case}: deduplicate")),
        }
    }
    assert!(missed.is_empty(), "proven pairs not flagged: {missed:?}");
}
