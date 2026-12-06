//! The relay's drain and purge against a real outbox, with no broker:
//! a sink that fails leaves every row unpublished (and per-pid order
//! intact), a sink that succeeds stamps `published_at` on what it sent,
//! and the retention purge removes published rows. `fluvio_relay.rs`
//! covers a live broker behind the `fluvio` feature; this needs none.
//!
//! Its own binary: the transport is read once, and is pinned to `outbox`
//! here. `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use care_pathway_matcher::CarePathway;
use care_pathway_service::app::App;
use care_pathway_service::models::event_outbox;
use care_pathway_service::relay::{EventSink, SinkError, drain_once, purge_published};
use care_pathway_service::streaming;
use serial_test::serial;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Capturing(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl EventSink for Capturing {
    async fn send(
        &self,
        _entity: &str,
        key: &str,
        _payload: &serde_json::Value,
    ) -> Result<(), SinkError> {
        self.0.lock().unwrap().push(key.to_string());
        Ok(())
    }
}

struct Failing;

#[async_trait::async_trait]
impl EventSink for Failing {
    async fn send(
        &self,
        _entity: &str,
        _key: &str,
        _payload: &serde_json::Value,
    ) -> Result<(), SinkError> {
        Err("broker unavailable".into())
    }
}

#[tokio::test]
#[serial]
#[ignore = "requires PostgreSQL; run with: cargo test --test relay_drain -- --ignored"]
async fn drain_publishes_on_success_holds_on_failure_and_purge_removes() {
    // SAFETY: single-threaded setup, before the app reads them.
    unsafe {
        std::env::set_var("CARE_PATHWAY_EVENT_TRANSPORT", "outbox");
        std::env::set_var(
            "CARE_PATHWAY_SEARCH_INDEX_PATH",
            std::env::temp_dir().join(format!(
                "care-pathway-relay-test-index-{}",
                std::process::id()
            )),
        );
    }
    request::<App, _, _>(|_request, ctx| async move {
        let model =
            streaming::create_and_emit(&ctx.db, &CarePathway::new("Relay drain pathway"), None)
                .await
                .expect("create under the outbox transport");
        let pid = model.pid;
        let ours = || async { event_outbox::Model::for_entity(&ctx.db, pid).await.unwrap() };
        assert_eq!(ours().await.len(), 1, "one outbox row for the create");
        assert!(ours().await[0].published_at.is_none());

        let sent = drain_once(&ctx.db, &Failing, 1000)
            .await
            .expect("drain with a failing sink");
        assert_eq!(sent, 0, "nothing is published when the first send fails");
        assert!(
            ours().await[0].published_at.is_none(),
            "the row waits for the next tick"
        );

        let sink = Capturing(Mutex::new(Vec::new()));
        let sent = drain_once(&ctx.db, &sink, 1000).await.expect("drain");
        assert!(sent >= 1);
        assert!(
            sink.0.lock().unwrap().contains(&pid.to_string()),
            "keyed by pid"
        );
        assert!(
            ours().await[0].published_at.is_some(),
            "published_at is stamped"
        );
        assert_eq!(
            drain_once(&ctx.db, &sink, 1000).await.unwrap(),
            0,
            "a published row is not resent"
        );

        let purged = purge_published(&ctx.db, 0).await.expect("purge");
        assert!(purged >= 1);
        assert!(ours().await.is_empty(), "retention removes published rows");

        partial_send_and_failed_ack_lose_nothing(&ctx.db).await;
    })
    .await;
}

/// Refuses its second record only; remembers what it accepted.
struct RefusesSecond(AtomicUsize, Mutex<Vec<String>>);

#[async_trait::async_trait]
impl EventSink for RefusesSecond {
    async fn send(
        &self,
        _entity: &str,
        key: &str,
        _payload: &serde_json::Value,
    ) -> Result<(), SinkError> {
        if self.0.fetch_add(1, Ordering::Relaxed) == 1 {
            return Err("broker went away".into());
        }
        self.1.lock().unwrap().push(key.to_string());
        Ok(())
    }
}

/// Makes every update of the outbox fail, so a send cannot be recorded.
const REFUSE_ACK: &str = "
    DROP TRIGGER IF EXISTS refuse_relay_ack ON event_outbox;
    CREATE OR REPLACE FUNCTION refuse_relay_ack() RETURNS trigger LANGUAGE plpgsql
        AS $$ BEGIN RAISE EXCEPTION 'ack refused'; END $$;
    CREATE TRIGGER refuse_relay_ack BEFORE UPDATE ON event_outbox
        FOR EACH ROW EXECUTE FUNCTION refuse_relay_ack();";
const ALLOW_ACK: &str = "
    DROP TRIGGER refuse_relay_ack ON event_outbox;
    DROP FUNCTION refuse_relay_ack();";

async fn execute(db: &sqlx::PgPool, sql: &'static str) {
    sqlx::raw_sql(sql).execute(db).await.expect(sql);
}

/// Puts one record on the outbox: its record id and its send key.
async fn enqueue(db: &sqlx::PgPool) -> (uuid::Uuid, String) {
    let model = streaming::create_and_emit(db, &CarePathway::new("Relay failure record"), None)
        .await
        .expect("create under the outbox transport");
    (model.pid, model.pid.to_string())
}

async fn is_published(db: &sqlx::PgPool, row: &(uuid::Uuid, String)) -> bool {
    event_outbox::Model::for_entity(db, row.0)
        .await
        .expect("outbox rows")[0]
        .published_at
        .is_some()
}

/// A send that stops partway marks only what was sent, and a send that
/// cannot be recorded is sent again: the outbox loses nothing. Needs an
/// outbox with nothing waiting.
async fn partial_send_and_failed_ack_lose_nothing(db: &sqlx::PgPool) {
    let first = enqueue(db).await;
    let second = enqueue(db).await;
    let third = enqueue(db).await;
    let waiting = [second.1.clone(), third.1.clone()];

    let sink = RefusesSecond(AtomicUsize::new(0), Mutex::new(Vec::new()));
    assert_eq!(drain_once(db, &sink, 10_000).await.unwrap(), 1);
    assert_eq!(
        *sink.1.lock().unwrap(),
        std::slice::from_ref(&first.1),
        "nothing overtakes"
    );
    assert!(is_published(db, &first).await, "the sent row is marked");
    assert!(!is_published(db, &second).await, "the refused row waits");
    assert!(!is_published(db, &third).await, "and so does the next");

    execute(db, REFUSE_ACK).await;
    let sink = Capturing(Mutex::new(Vec::new()));
    let outcome = drain_once(db, &sink, 10_000).await;
    execute(db, ALLOW_ACK).await;
    assert!(outcome.is_err(), "a refused ack is an error");
    assert_eq!(*sink.0.lock().unwrap(), waiting, "they were sent");
    assert!(!is_published(db, &second).await, "and still wait");

    let sink = Capturing(Mutex::new(Vec::new()));
    assert_eq!(drain_once(db, &sink, 10_000).await.unwrap(), 2);
    assert_eq!(*sink.0.lock().unwrap(), waiting, "sent again, in order");
    assert!(is_published(db, &third).await);
}
