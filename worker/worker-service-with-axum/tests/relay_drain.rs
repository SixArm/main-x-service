//! The relay's drain and purge against a real outbox, with no broker:
//! a sink that fails leaves the row unpublished, a sink that succeeds
//! stamps `published_at` and does not resend, and the retention purge
//! removes published rows. `fluvio_relay.rs` covers a live broker behind
//! the `fluvio` feature; this needs none.
//!
//! `#[ignore]`d — run with `DB_URL=… cargo test --test relay_drain -- --ignored`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use worker_service::config::Config;
use worker_service::db::create_connection;
use worker_service::db::outbox::OutboxInsert;
use worker_service::models::{Gender, HumanName, Worker};
use worker_service::relay::{EventSink, SinkError, drain_once, purge_published};
use worker_service::streaming::envelope::EventKind;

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

async fn published_at(db: &sqlx::PgPool, id: i64) -> Option<Option<chrono::DateTime<chrono::Utc>>> {
    sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>(
        "SELECT published_at FROM event_outbox WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires PostgreSQL (DB_URL)"]
async fn drain_publishes_on_success_holds_on_failure_and_purge_removes() {
    let config = Config::from_env().expect("config");
    let db = create_connection(&config.database).await.expect("connect");
    let worker = Worker::new(
        HumanName {
            use_type: None,
            family: "Relaydrain".to_string(),
            given: vec!["Rhian".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    let mut conn = db.acquire().await.unwrap();
    let row = OutboxInsert::for_event(&worker, EventKind::Created)
        .unwrap()
        .insert_on(&mut conn)
        .await
        .unwrap();
    drop(conn);
    assert_eq!(
        published_at(&db, row.id).await,
        Some(None),
        "starts unpublished"
    );

    assert_eq!(
        drain_once(&db, &Failing, 10_000).await.unwrap(),
        0,
        "a failing first send publishes noperson"
    );
    assert_eq!(
        published_at(&db, row.id).await,
        Some(None),
        "the row waits for the next tick"
    );

    let sink = Capturing(Mutex::new(Vec::new()));
    assert!(drain_once(&db, &sink, 10_000).await.unwrap() >= 1);
    assert!(
        sink.0.lock().unwrap().contains(&worker.id.to_string()),
        "keyed by the worker id"
    );
    assert!(
        published_at(&db, row.id).await.unwrap().is_some(),
        "published_at is stamped"
    );
    assert_eq!(
        drain_once(&db, &sink, 10_000).await.unwrap(),
        0,
        "a published row is not resent"
    );

    assert!(purge_published(&db, 0).await.unwrap() >= 1);
    assert_eq!(
        published_at(&db, row.id).await,
        None,
        "retention removes published rows"
    );

    partial_send_and_failed_ack_lose_nothing(&db).await;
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

/// Puts one record on the outbox: its row id and its send key.
async fn enqueue(db: &sqlx::PgPool) -> (i64, String) {
    let worker = Worker::new(
        HumanName {
            use_type: None,
            family: "Relaydrain".to_string(),
            given: vec!["Rhian".to_string()],
            prefix: vec![],
            suffix: vec![],
        },
        Gender::Female,
    );
    let mut conn = db.acquire().await.unwrap();
    let row = OutboxInsert::for_event(&worker, EventKind::Created)
        .unwrap()
        .insert_on(&mut conn)
        .await
        .unwrap();
    (row.id, worker.id.to_string())
}

async fn is_published(db: &sqlx::PgPool, row: &(i64, String)) -> bool {
    published_at(db, row.0).await.expect("the row").is_some()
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
