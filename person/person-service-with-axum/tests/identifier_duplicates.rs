//! A person sharing a decisive identifier is a duplicate candidate whatever the
//! family name is (AUD-M17).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::TestApp;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use person_service::app::App;
use person_service::db::{AuditContext, PersonRepository, PgPersonRepository};
use person_service::models::{
    DocumentType, Gender, HumanName, Identifier, IdentifierType, IdentityDocument, Person,
};
use serde_json::Value;
use tower::ServiceExt;

/// A value no other record holds.
fn unique() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Someone whose names no other record resembles.
fn stranger() -> Person {
    Person::new(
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

/// A stranger with tax ID `tax_id`.
fn taxed(tax_id: &str) -> Person {
    let mut person = stranger();
    person.tax_id = Some(tax_id.to_string());
    person
}

/// A stranger holding passport `number`.
fn travelling(number: &str) -> Person {
    let mut person = stranger();
    person.documents = vec![IdentityDocument {
        document_type: DocumentType::Passport,
        number: number.to_string(),
        issuing_country: Some("GB".into()),
        issuing_authority: None,
        issue_date: None,
        expiry_date: None,
        verified: false,
    }];
    person
}

/// A stranger whose tax ID is among the identifiers.
fn tax_identified(value: &str) -> Person {
    let mut person = stranger();
    person.identifiers = vec![Identifier {
        use_type: None,
        identifier_type: IdentifierType::TAX,
        system: "urn:test:tax".into(),
        value: value.to_string(),
        assigner: None,
    }];
    person
}

/// One woman, under a family name that starts with `family`, with the NHS
/// number `nhs` among her identifiers.
fn registered(family: &str, nhs: &str) -> Person {
    let mut person = stranger();
    person.name.family = format!("{family}{}", unique());
    person.name.given = vec!["Alexandra".into()];
    person.gender = Gender::Female;
    person.birth_date = chrono::NaiveDate::from_ymd_opt(1987, 3, 14);
    person.identifiers = vec![Identifier {
        use_type: None,
        identifier_type: IdentifierType::Other,
        system: "https://fhir.nhs.uk/Id/nhs-number".into(),
        value: nhs.to_string(),
        assigner: None,
    }];
    person
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test identifier_duplicates -- --ignored"]
async fn a_shared_identifier_under_another_name_is_flagged() {
    let config = person_service::config::Config::from_env().expect("config");
    std::fs::create_dir_all(&config.search.index_path).expect("index dir");
    let app = App::boot_test().await.expect("boot");
    let repository = PgPersonRepository::new(app.app_context.db.clone());
    let router = app.router.expect("router");

    let (tax, passport, typed) = (unique(), unique(), unique());
    let pairs = [
        ("tax id", taxed(&tax), taxed(&tax)),
        ("tax identifier", tax_identified(&typed), taxed(&typed)),
        ("passport", travelling(&passport), travelling(&passport)),
        (
            "identifier, new family name",
            registered("Maiden", &typed),
            registered("Married", &typed),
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
                    .uri("/api/persons/check-duplicates")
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
        if body["potential_matches"][0]["person"]["id"] != Value::String(id) {
            missed.push(case);
        }
    }
    assert!(missed.is_empty(), "duplicates not flagged: {missed:?}");
}
