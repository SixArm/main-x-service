//! An erasure leaves nothing about the case in the database, the
//! transactional outbox included, and tells the link-graph aggregator that
//! the case's edges and the case are gone (UPD-4).
//!
//! `#[ignore]`d: boots the app against Postgres. Its own binary, because the
//! event transport is read once per process.

#![allow(unsafe_code)]

use axa_test::prelude::*;
use case_service::app::App;
use case_service::models::ModelError;
use case_service::models::entity_links::Model as EntityLink;
use case_service::models::event_outbox::{Model as OutboxRow, OutboxInsert};
use case_service::streaming::{self, ENTITY, Envelope, EventKind, SCHEMA_VERSION};
use serde_json::{Value, json};
use serial_test::serial;
use uuid::Uuid;

/// What the subject would search for: it is in the title, a subject, the
/// link's role and a merge reason, and nowhere else.
const SECRET: &str = "Zerubbabel";

/// Pin the `outbox` transport and a private search index, before the app
/// boots.
fn setup() {
    // SAFETY: set before the app boots or any other thread reads it.
    unsafe {
        std::env::set_var(
            "CASE_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!("case-erasure-index-{}", std::process::id())),
        );
        std::env::set_var("CASE_SEARCH_BOOT_REINDEX", "0");
        std::env::set_var("CASE_EVENT_TRANSPORT", "outbox");
    }
}

/// Create a case about [`SECRET`] with one live edge. Returns its pid, the
/// edge id and the edge's `to_ref`.
async fn linked_case(request: &axa_test::TestServer) -> (Uuid, String, String) {
    let created: Value = request
        .post("/api/cases")
        .json(&json!({ "title": format!("Appeal by {SECRET}"), "subjects": [SECRET] }))
        .await
        .json();
    let pid: Uuid = created["pid"].as_str().expect("pid").parse().expect("uuid");
    let to_ref = format!("person:{}", Uuid::new_v4());
    let link = request
        .post(&format!("/api/cases/{pid}/links"))
        .json(&json!({ "to_ref": to_ref, "kind": "subject_of", "role": SECRET }))
        .await;
    assert_eq!(link.status_code(), 200, "{}", link.text());
    let edge = link.json::<Value>()["id"].as_str().expect("id").to_string();
    (pid, edge, to_ref)
}

/// Every table in the schema with a row whose text contains [`SECRET`].
/// Postgres builds and runs the per-table query, quoting the names itself.
async fn tables_holding_the_secret(db: &sqlx::PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = 'public' AND table_type = 'BASE TABLE'
           AND query_to_xml(
                 format('SELECT 1 AS hit FROM %I t WHERE t::text LIKE %L',
                        table_name, '%' || $1 || '%'),
                 false, false, '')::text LIKE '%<hit>%'
         ORDER BY 1",
    )
    .bind(SECRET)
    .fetch_all(db)
    .await
    .expect("scan every table")
}

/// Erase `pid` and return the answer and its `erased` row's context.
async fn erase(request: &axa_test::TestServer, db: &sqlx::PgPool, pid: Uuid) -> (Value, Value) {
    let erased = request.post(&format!("/api/cases/{pid}/erase")).await;
    assert_eq!(erased.status_code(), 200, "{}", erased.text());
    let context = sqlx::query_scalar(
        "SELECT context FROM audit_logs WHERE entity_pid = $1 AND action = 'erased'
         ORDER BY id DESC LIMIT 1",
    )
    .bind(pid)
    .fetch_one(db)
    .await
    .expect("the erased row");
    (erased.json(), context)
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn erasure_clears_every_table_and_withdraws_the_edges() {
    setup();
    request::<App, _, _>(|request, ctx| async move {
        let (pid, edge, to_ref) = linked_case(&request).await;
        let before = OutboxRow::for_entity(&ctx.db, pid).await.expect("outbox");
        let kinds: Vec<&str> = before.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["created", "linked"]);
        assert_eq!(
            tables_holding_the_secret(&ctx.db).await,
            ["audit_logs", "cases", "entity_links", "event_outbox"],
            "the scan sees the copies the erasure has to find"
        );
        // The relay has shipped the first event and not the second.
        sqlx::query("UPDATE event_outbox SET published_at = now() WHERE id = $1")
            .bind(before[0].id)
            .execute(&ctx.db)
            .await
            .expect("publish");

        let (outcome, context) = erase(&request, &ctx.db, pid).await;
        assert_eq!(outcome["links_withdrawn"], 1, "{outcome}");
        assert_eq!(context["outbox_rows_cleared"], 2, "{context}");
        assert_eq!(context["also_held_by"], 0, "{context}");

        let after = OutboxRow::for_entity(&ctx.db, pid).await.expect("outbox");
        let kinds: Vec<&str> = after.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["linked", "unlinked", "deleted"]);
        for row in &after {
            assert_eq!(row.payload["name"], "(erased)", "{}", row.payload);
            assert!(row.published_at.is_none(), "still to be sent");
            serde_json::from_value::<Envelope>(row.payload.clone()).expect("still an envelope");
        }
        // The unsent event still ships as itself, with the refs the
        // aggregator needs.
        assert_eq!(after[0].event_id, before[1].event_id);
        assert_eq!(after[0].payload["seq"], before[1].payload["seq"]);
        for row in &after[..2] {
            assert_eq!(row.payload["data"]["edge_id"], edge.as_str());
            assert_eq!(row.payload["data"]["to_ref"], to_ref.as_str());
        }

        assert_eq!(
            tables_holding_the_secret(&ctx.db).await,
            Vec::<String>::new()
        );
    })
    .await;
}

/// A withdrawal that read its edge before the erasure and runs after it
/// writes nothing, so the title it read does not reach the outbox.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn a_withdrawal_overtaken_by_an_erasure_writes_nothing() {
    setup();
    request::<App, _, _>(|request, ctx| async move {
        let (pid, edge, _) = linked_case(&request).await;
        let link = EntityLink::find_active(&ctx.db, pid, edge.parse().unwrap())
            .await
            .expect("the live edge");
        erase(&request, &ctx.db, pid).await;
        let late = streaming::unlink_and_emit(&ctx.db, link, SECRET, None).await;
        assert!(matches!(late, Err(ModelError::EntityNotFound)), "{late:?}");
        assert_eq!(
            tables_holding_the_secret(&ctx.db).await,
            Vec::<String>::new()
        );
    })
    .await;
}

/// A case already deleted announced that then: its erasure withdraws the
/// edges the delete left, and does not announce a second delete.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn erasing_a_deleted_case_withdraws_its_edges_only() {
    setup();
    request::<App, _, _>(|request, ctx| async move {
        let (pid, _, _) = linked_case(&request).await;
        let deleted = request.delete(&format!("/api/cases/{pid}")).await;
        assert_eq!(deleted.status_code(), 200, "{}", deleted.text());
        erase(&request, &ctx.db, pid).await;
        let kinds: Vec<String> = OutboxRow::for_entity(&ctx.db, pid)
            .await
            .expect("outbox")
            .into_iter()
            .map(|r| r.kind)
            .collect();
        assert_eq!(kinds, ["created", "linked", "deleted", "unlinked"]);
        assert_eq!(
            tables_holding_the_secret(&ctx.db).await,
            Vec::<String>::new()
        );
    })
    .await;
}

/// An id with no case row can still have events, so they are cleared too.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn erasing_an_unknown_id_clears_its_outbox_rows() {
    setup();
    request::<App, _, _>(|request, ctx| async move {
        let pid = Uuid::new_v4();
        let envelope = Envelope {
            event_id: Uuid::new_v4(),
            schema_version: SCHEMA_VERSION,
            entity: ENTITY,
            kind: EventKind::Created,
            pid: pid.to_string(),
            seq: 1,
            actor: None,
            name: SECRET.to_string(),
            data: None,
            merged_from: None,
        };
        OutboxInsert::from_envelope(&envelope, chrono::Utc::now().into())
            .expect("map")
            .insert_on(&ctx.db)
            .await
            .expect("insert");
        let (outcome, context) = erase(&request, &ctx.db, pid).await;
        assert_eq!(outcome["payload_erased"], false);
        assert_eq!(outcome["also_held_by"], json!([]));
        assert_eq!(context["outbox_rows_cleared"], 1, "{context}");
        assert_eq!(
            tables_holding_the_secret(&ctx.db).await,
            Vec::<String>::new()
        );
    })
    .await;
}

/// The relay is sending this case's events when the erasure runs: the
/// erasure waits, and removes the rows the relay has just marked sent.
#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn an_erasure_during_a_relay_batch_leaves_no_sent_row() {
    use sqlx::Connection as _;
    setup();
    request::<App, _, _>(|request, ctx| async move {
        let (pid, _, _) = linked_case(&request).await;
        let options = ctx.db.connect_options();
        let mut relay = sqlx::PgConnection::connect_with(&options).await.unwrap();
        let mut watcher = sqlx::PgConnection::connect_with(&options).await.unwrap();
        let mut batch = relay.begin().await.unwrap();
        let ids: Vec<i32> = OutboxRow::unpublished(&mut batch, 100)
            .await
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids.len(), 2);
        let finish = async {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let waiting: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'",
                )
                .fetch_one(&mut watcher)
                .await
                .unwrap();
                if waiting > 0 {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "the erasure never reached the relay's rows"
                );
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            OutboxRow::mark_published(&mut batch, &ids).await.unwrap();
            batch.commit().await.unwrap();
        };
        tokio::join!(erase(&request, &ctx.db, pid), finish);
        assert_eq!(
            tables_holding_the_secret(&ctx.db).await,
            Vec::<String>::new()
        );
    })
    .await;
}
