//! Creating, updating, matching, searching and deleting a record each show
//! on `/metrics.prom` (AUD-M28).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use person_service::app::App;
use person_service::models::{Gender, HumanName, Person};

/// The value of the unlabelled series `name`.
fn value(body: &str, name: &str) -> f64 {
    body.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .unwrap_or_else(|| panic!("no series {name} in:\n{body}"))
        .parse()
        .expect("a number")
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with: cargo test --test business_metrics -- --ignored"]
async fn record_operations_are_measured() {
    request::<App, _, _>(|request, _ctx| async move {
        let name = format!("Zq{}", uuid::Uuid::new_v4().simple());
        let record = Person::new(
            HumanName {
                use_type: None,
                family: name.clone(),
                given: vec!["Ada".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Unknown,
        );
        let created = request.post("/api/persons").json(&record).await;
        assert_eq!(created.status_code(), 201, "{}", created.text());
        let created: serde_json::Value = created.json();
        let stored = if created["data"].is_object() {
            created["data"].clone()
        } else {
            created
        };
        let id = stored["id"].as_str().expect("an id");
        let one = format!("/api/persons/{id}");

        let updated = request.put(&one).json(&stored).await;
        assert_eq!(updated.status_code(), 200, "{}", updated.text());
        // A matcher leaves the probe's own id out, so the probe has another.
        let mut probe = serde_json::to_value(&record).expect("json");
        probe["id"] = serde_json::json!(uuid::Uuid::new_v4());
        // The index reader reloads shortly after a commit.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let matched = request.post("/api/persons/match").json(&probe).await;
        assert_eq!(matched.status_code(), 200, "{}", matched.text());
        let found = request.get(&format!("/api/persons/search?q={name}")).await;
        assert_eq!(found.status_code(), 200, "{}", found.text());
        let deleted = request.delete(&one).await;
        assert!(deleted.status_code().is_success(), "{}", deleted.text());

        let body = request.get("/metrics.prom").await.text();
        for name in [
            "person_created_total",
            "person_updated_total",
            "person_deleted_total",
            "person_matched_total",
            "person_search_duration_seconds_count",
        ] {
            assert!((value(&body, name) - 1.0).abs() < f64::EPSILON, "{name}");
        }
        assert!(value(&body, "person_match_score_count") >= 1.0, "no score");
    })
    .await;
}
