//! The `merged` event a merge writes to the outbox names the record it
//! retired, which the link-graph aggregator needs to move its edges
//! (AUD-G11), and the merge moves its links to the survivor (AUD-M24).
//!
//! `#[ignore]`d: boots the app against Postgres. Its own binary, because the
//! event transport is read once per process.

#![allow(unsafe_code)]

use axa_test::prelude::*;
use case_matcher::Case;
use case_service::app::App;
use case_service::models::cases::Model;
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_merge_event_names_the_retired_record() {
    // SAFETY: set before the app boots or any other thread reads it.
    unsafe { std::env::set_var("CASE_EVENT_TRANSPORT", "outbox") };
    request::<App, _, _>(|request, ctx| async move {
        let main = Model::create(&ctx.db, &Case::new("Alpha"))
            .await
            .expect("create");
        let dup = Model::create(&ctx.db, &Case::new("Omega"))
            .await
            .expect("create");
        let only_dup = format!("person:{}", uuid::Uuid::new_v4());
        let both = format!("person:{}", uuid::Uuid::new_v4());
        let mut ids = Vec::new();
        for (from, to) in [(dup.pid, &only_dup), (dup.pid, &both), (main.pid, &both)] {
            let link = request
                .post(&format!("/api/cases/{from}/links"))
                .json(&json!({ "to_ref": to, "kind": "subject_of" }))
                .await;
            assert_eq!(link.status_code(), 200, "{}", link.text());
            ids.push(link.json::<Value>()["id"].as_str().expect("id").to_string());
        }

        let response = request
            .post("/api/cases/merge")
            .json(&json!({"main_pid": main.pid, "duplicate_pid": dup.pid}))
            .await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        let (payload,): (Value,) =
            sqlx::query_as("SELECT payload FROM event_outbox WHERE payload->>'kind' = 'merged'")
                .fetch_one(&ctx.db)
                .await
                .expect("one merged event");
        assert_eq!(payload["pid"], main.pid.to_string(), "{payload}");
        assert_eq!(payload["merged_from"], dup.pid.to_string(), "{payload}");

        let links: Value = request
            .get(&format!("/api/cases/{}/links", main.pid))
            .await
            .json();
        let mut held: Vec<&str> = links
            .as_array()
            .expect("links")
            .iter()
            .map(|l| l["id"].as_str().expect("id"))
            .collect();
        held.sort_unstable();
        let mut expected = vec![ids[0].as_str(), ids[2].as_str()];
        expected.sort_unstable();
        assert_eq!(held, expected, "{links}");

        // The events after the merge: the moved edge, then the withdrawn one.
        // Each is labelled with the title of the case it belongs to, so an
        // erasure of either case finds every event that names it.
        let events: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT payload->>'kind', payload->'data'->>'edge_id', payload->>'name'
             FROM event_outbox
             WHERE payload->'data' IS NOT NULL
               AND id > (SELECT id FROM event_outbox WHERE payload->>'kind' = 'merged')
             ORDER BY id",
        )
        .fetch_all(&ctx.db)
        .await
        .expect("link events");
        assert_eq!(
            events,
            [
                ("linked".to_string(), ids[0].clone(), "Alpha".to_string()),
                ("unlinked".to_string(), ids[1].clone(), "Omega".to_string()),
            ]
        );
    })
    .await;
}
