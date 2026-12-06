//! Outbox backlog and send-failure metrics, appended to `/metrics.prom`
//! (AUD-M6, `agents/share/runbooks/event-bus-outage-replay.md`).
//!
//! | Name | Type | Meaning |
//! |---|---|---|
//! | `care_pathway_outbox_pending` | gauge | unpublished rows, counted up to 100000 |
//! | `care_pathway_outbox_oldest_pending_age_seconds` | gauge | age of the next row to send |
//! | `care_pathway_outbox_sample_ok` | gauge | 0 when the two above could not be read |
//! | `care_pathway_outbox_send_failures_total` | counter | failed sends by this process's relay |
//!
//! The backlog is read when scraped, so it shows whether or not a relay runs.

use std::sync::{LazyLock, PoisonError, RwLock};
use std::time::Duration;

use prometheus::{Encoder, Gauge, IntCounter, IntGauge, Registry, TextEncoder};
use sqlx::PgPool;

/// How long a scrape waits for the database.
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(2);

struct Outbox {
    registry: Registry,
    db: RwLock<Option<PgPool>>,
    pending: IntGauge,
    oldest_age: Gauge,
    sample_ok: IntGauge,
    send_failures: IntCounter,
}

static OUTBOX: LazyLock<Outbox> = LazyLock::new(|| {
    let outbox = Outbox {
        registry: Registry::new(),
        db: RwLock::new(None),
        pending: IntGauge::new("care_pathway_outbox_pending", "Unpublished outbox rows.")
            .expect("static opts are valid"),
        oldest_age: Gauge::new(
            "care_pathway_outbox_oldest_pending_age_seconds",
            "Age of the oldest unpublished outbox row.",
        )
        .expect("static opts are valid"),
        sample_ok: IntGauge::new(
            "care_pathway_outbox_sample_ok",
            "1 when the outbox backlog was read for this scrape.",
        )
        .expect("static opts are valid"),
        send_failures: IntCounter::new(
            "care_pathway_outbox_send_failures_total",
            "Outbox sends that failed.",
        )
        .expect("static opts are valid"),
    };
    for collector in [
        Box::new(outbox.pending.clone()) as Box<dyn prometheus::core::Collector>,
        Box::new(outbox.oldest_age.clone()),
        Box::new(outbox.sample_ok.clone()),
        Box::new(outbox.send_failures.clone()),
    ] {
        outbox
            .registry
            .register(collector)
            .expect("distinct collectors register");
    }
    outbox
});

/// Set the database whose outbox a scrape reads. Called once at boot.
pub fn watch(db: PgPool) {
    *OUTBOX.db.write().unwrap_or_else(PoisonError::into_inner) = Some(db);
}

/// Count one failed send.
pub fn record_send_failure() {
    OUTBOX.send_failures.inc();
}

/// Read the backlog and render these metrics in Prometheus text format.
///
/// # Panics
///
/// Never in practice: writing to a `Vec` cannot fail and the encoder
/// writes UTF-8.
pub async fn scrape() -> String {
    let db = OUTBOX
        .db
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let sample = match db {
        Some(db) => tokio::time::timeout(SAMPLE_TIMEOUT, crate::models::event_outbox::backlog(&db))
            .await
            .ok()
            .and_then(|read| {
                read.inspect_err(|error| tracing::warn!(%error, "outbox backlog read failed"))
                    .ok()
            }),
        None => None,
    };
    if let Some((pending, oldest_age)) = sample {
        OUTBOX.pending.set(pending);
        OUTBOX.oldest_age.set(oldest_age);
    }
    OUTBOX.sample_ok.set(i64::from(sample.is_some()));

    let mut buffer = Vec::new();
    TextEncoder::new()
        .encode(&OUTBOX.registry.gather(), &mut buffer)
        .expect("writing to a Vec cannot fail");
    String::from_utf8(buffer).expect("the text encoder writes UTF-8")
}
