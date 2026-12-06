//! A duplicate is still flagged when more records share a name than the
//! search index returns as candidates (AUD-M15).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use organization_matcher::Organization;
use organization_service::app::App;
use organization_service::models::organizations::Model;
use serde_json::Value;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with DB_URL=… cargo test --test same_name_duplicates -- --ignored"]
async fn a_duplicate_outside_the_candidate_block_is_flagged() {
    request::<App, _, _>(|request, ctx| async move {
        let name = format!("Chain zq{}", uuid::Uuid::new_v4().simple());
        // 210 branches with one name, each with its own site and keywords.
        let one = |i: u32| {
            let mut org = Organization::new(&name);
            org.url = Some(format!("https://branch{i}.example{i}.test/"));
            org.keywords = vec![format!("keyword{i}"), format!("strand{i}")];
            org
        };

        // Seeded through the model: a `POST` would refuse near-duplicates.
        let index = organization_service::search::engine().expect("search index");
        let mut pids = Vec::new();
        for i in 0..210 {
            let row = Model::create(&ctx.db, &one(i)).await.expect("create");
            // Off the runtime: the write waits for catch-up's commit, and on the
            // test's one thread that would stall every other task.
            let (pid, record) = (row.pid, one(i));
            tokio::task::spawn_blocking(move || index.index_organization(pid, &record))
                .await
                .expect("join")
                .expect("index");
            pids.push(row.pid.to_string());
        }

        // Which records the search leaves out is the index's business, so
        // duplicate every one.
        let mut missed = Vec::new();
        for (number, target) in (0u32..).zip(&pids) {
            let response = request
                .post("/api/organizations/check-duplicates")
                .json(&one(number))
                .await;
            assert_eq!(response.status_code(), 200);
            let body: Value = response.json();
            if body[0]["pid"] != Value::String(target.clone()) {
                missed.push(number);
            }
        }
        assert!(
            missed.is_empty(),
            "duplicates not flagged first: {missed:?}"
        );
    })
    .await;
}
