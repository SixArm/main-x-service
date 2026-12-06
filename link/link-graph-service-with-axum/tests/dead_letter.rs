//! What happens to a bus record the consumer cannot apply (spec §10.3),
//! driven through [`consumer::process_record`] with no broker: a record
//! that can never apply is kept in `dead_letters` before its offset may be
//! committed, and a record that failed for a passing reason is left for
//! redelivery.
//!
//! `#[ignore]`d: needs PostgreSQL (`DB_URL`). Run with
//! `cargo test --test dead_letter -- --ignored`.

use axa_test::prelude::*;
use link_graph_service::app::App;
use link_graph_service::consumer::{BusRecord, Disposition, process_record};
use link_graph_service::models::{dead_letters, edges, processed_events};
use serde_json::json;
use serial_test::serial;
use uuid::Uuid;

const TOPIC: &str = "mxi.person.events";

fn linked(event_id: Uuid, role: &str) -> Vec<u8> {
    let from = Uuid::new_v4();
    serde_json::to_vec(&json!({
        "entity": "person",
        "pid": from,
        "kind": "linked",
        "event_id": event_id,
        "seq": 1,
        "occurred_at": "2026-12-05T10:00:00Z",
        "data": {
            "edge_id": Uuid::new_v4(),
            "from_ref": format!("person:{from}"),
            "to_ref": format!("organization:{}", Uuid::new_v4()),
            "edge_kind": "works_at",
            "role": role,
            "provenance": "operator"
        }
    }))
    .unwrap()
}

fn record(offset: i64, bytes: &[u8]) -> BusRecord<'_> {
    BusRecord {
        topic: TOPIC,
        partition: 0,
        offset,
        bytes,
    }
}

async fn execute(db: &sqlx::PgPool, sql: &'static str) {
    sqlx::raw_sql(sql).execute(db).await.expect(sql);
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test dead_letter -- --ignored`"]
async fn a_record_that_can_never_apply_is_kept() {
    request::<App, _, _>(|_request, ctx| async move {
        let not_json: &[u8] = b"{not json";
        let bad_payload = serde_json::to_vec(&json!({
            "entity": "person", "pid": Uuid::new_v4(), "kind": "linked", "data": {}
        }))
        .unwrap();
        let unstorable_id = Uuid::new_v4();
        let unstorable = linked(unstorable_id, "nul\u{0}role");

        for (offset, bytes, reason) in [
            (1, not_json, "invalid_envelope"),
            (2, bad_payload.as_slice(), "invalid_linked_payload"),
            (3, unstorable.as_slice(), "rejected_by_database"),
        ] {
            // Twice: a redelivery must not store it twice.
            for _ in 0..2 {
                let done = process_record(&ctx.db, record(offset, bytes))
                    .await
                    .expect(reason);
                assert_eq!(done, Disposition::DeadLettered(reason));
            }
        }

        let kept = dead_letters::Model::all(&ctx.db).await.unwrap();
        assert_eq!(kept.len(), 3, "{kept:?}");
        assert_eq!(kept[0].payload, not_json, "the bytes are kept as they came");
        assert_eq!((kept[0].topic.as_str(), kept[0].offset_val), (TOPIC, 1));
        assert_eq!(kept[2].payload, unstorable);
        assert!(
            edges::Model::all_edge_ids(&ctx.db)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            !processed_events::Model::is_processed(&ctx.db, unstorable_id)
                .await
                .unwrap(),
            "a corrected record with the same id must still apply"
        );
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test dead_letter -- --ignored`"]
async fn a_passing_failure_leaves_the_record_for_redelivery() {
    request::<App, _, _>(|_request, ctx| async move {
        execute(
            &ctx.db,
            "CREATE OR REPLACE FUNCTION interrupt() RETURNS trigger LANGUAGE plpgsql \
             AS $$ BEGIN RAISE EXCEPTION 'interrupted'; END $$; \
             CREATE TRIGGER interrupt_edges BEFORE INSERT ON edges \
             FOR EACH ROW EXECUTE FUNCTION interrupt();",
        )
        .await;
        let event_id = Uuid::new_v4();
        let bytes = linked(event_id, "nurse");
        let failed = process_record(&ctx.db, record(7, &bytes)).await;
        execute(&ctx.db, "DROP TRIGGER interrupt_edges ON edges").await;

        assert!(failed.is_err(), "the offset must not be committed");
        assert!(dead_letters::Model::all(&ctx.db).await.unwrap().is_empty());
        assert!(
            !processed_events::Model::is_processed(&ctx.db, event_id)
                .await
                .unwrap()
        );

        // The redelivery after the failure clears.
        let done = process_record(&ctx.db, record(7, &bytes)).await.unwrap();
        assert_eq!(done, Disposition::Applied);
        assert_eq!(edges::Model::all_edge_ids(&ctx.db).await.unwrap().len(), 1);
    })
    .await;
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL); run with `cargo test --test dead_letter -- --ignored`"]
async fn a_record_that_cannot_be_kept_is_not_acknowledged() {
    request::<App, _, _>(|_request, ctx| async move {
        execute(
            &ctx.db,
            "ALTER TABLE dead_letters RENAME TO dead_letters_away",
        )
        .await;
        let failed = process_record(&ctx.db, record(9, b"{not json")).await;
        execute(
            &ctx.db,
            "ALTER TABLE dead_letters_away RENAME TO dead_letters",
        )
        .await;
        assert!(failed.is_err(), "the offset must not be committed");
    })
    .await;
}
