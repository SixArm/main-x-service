//! Durable event bus — the real Fluvio consumer (BUS-2; spec §13 T-6,
//! `agents/share/event-bus.md` §5/§8/§9).
//!
//! One consumer task per entity topic (`mxi-<entity>-events`,
//! [`entity_ref::EntityType::ALL`]), each folding every consumed
//! envelope into the read-model via
//! [`events::apply_event_idempotent`].
//! Behind this crate's own `fluvio` Cargo feature (off by default) — a
//! default build has no consumer at all, and lazy verify-on-read
//! (`crate::probe`, spec T-10) plus periodic reconciliation
//! (`crate::reconcile`, design §8) remain the read-model's integrity
//! path with no broker configured, exactly as before this task.
//!
//! ## Resume position & explicit offset acknowledgement (GRAPH-2)
//!
//! Each consumer connects with a stable, per-topic **named** consumer
//! (`offset_consumer`) and `OffsetManagementStrategy::Manual`, so offsets
//! are committed and flushed to Fluvio's SC **only after** the database
//! transaction commits, or after a record that can never apply is kept in
//! `dead_letters` ([`process_record`]) and counted under
//! `link_graph_events_malformed_total`. Any other failure
//! does **not** commit the offset and aborts the stream so
//! the reconnect loop resumes from the last committed offset and retries.
//! `offset_start(Offset::beginning())` is only the fallback for a
//! brand-new named consumer that has never committed a position; a
//! consumer with prior history resumes from there regardless.
//!
//! This leaves `consumer_offsets.offset_val` exactly what
//! [`events::apply_event`] has always
//! written to it: the envelope's own per-`entity_pid` `seq` — a
//! diagnostic/freshness value (spec §10.3's "last committed bus offset"
//! wording predates a real consumer and is read here as "last committed
//! **event**", not a literal Fluvio partition byte offset). Changing
//! `apply_event`'s signature to thread a real Fluvio-record offset
//! through it would touch roughly two dozen existing test call sites
//! for no behavioural gain, since resume does not depend on it.
//!
//! ## Idempotency is independent of the resume mechanism
//!
//! Delivery is at-least-once regardless of how offsets are tracked
//! (event-bus.md §6), so `processed_events` dedup
//! ([`events::apply_event_idempotent`])
//! is required either way — it is not a stand-in for offset tracking,
//! and offset tracking is not a stand-in for it.

#[cfg(feature = "fluvio")]
use std::time::Duration;

#[cfg(feature = "fluvio")]
use entity_ref::EntityType;
use sqlx::PgPool;

use crate::events;
use crate::models::dead_letters;

/// One record read from a topic, independent of the broker client.
#[derive(Debug, Clone, Copy)]
pub struct BusRecord<'a> {
    /// The topic it was read from.
    pub topic: &'a str,
    /// The partition it was read from.
    pub partition: i32,
    /// Its offset in that partition.
    pub offset: i64,
    /// Its bytes.
    pub bytes: &'a [u8],
}

/// What became of a record whose offset may now be committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// Folded into the read-model (or already was).
    Applied,
    /// It can never apply; kept in `dead_letters` for this reason.
    DeadLettered(&'static str),
}

/// Apply one record, or keep it if it can never apply. `Ok` means the
/// record's offset may be committed.
///
/// # Errors
///
/// When applying it failed for a reason that may pass, or it could not be
/// kept. The offset must then stay uncommitted, so it is redelivered.
pub async fn process_record(db: &PgPool, record: BusRecord<'_>) -> axa::Result<Disposition> {
    let envelope = match serde_json::from_slice::<events::Envelope>(record.bytes) {
        Ok(envelope) => envelope,
        Err(err) => return dead_letter(db, record, "invalid_envelope", &err.to_string()).await,
    };
    let decoded = match events::DecodedEnvelope::parse(envelope) {
        Ok(decoded) => decoded,
        Err(err) => return dead_letter(db, record, err.reason_label(), &err.to_string()).await,
    };
    match events::apply_decoded_idempotent(db, decoded).await {
        Ok(()) => Ok(Disposition::Applied),
        // The same bytes will be refused every time: retrying would stall
        // the topic.
        Err(err) if is_data_exception(&err) => {
            dead_letter(db, record, "rejected_by_database", &err.to_string()).await
        }
        Err(err) => Err(err),
    }
}

/// SQLSTATE class 22: the database refuses the value itself.
fn is_data_exception(err: &axa::Error) -> bool {
    matches!(
        err,
        axa::Error::Sqlx(sqlx::Error::Database(db))
            if db.code().is_some_and(|code| code.starts_with("22"))
    )
}

async fn dead_letter(
    db: &PgPool,
    record: BusRecord<'_>,
    reason: &'static str,
    error: &str,
) -> axa::Result<Disposition> {
    dead_letters::Model::keep(
        db,
        record.topic,
        record.partition,
        record.offset,
        reason,
        error,
        record.bytes,
    )
    .await?;
    crate::metrics::Metrics::event_malformed(record.topic, reason);
    tracing::warn!(
        topic = record.topic,
        partition = record.partition,
        offset = record.offset,
        reason,
        "record cannot be applied; kept in dead_letters"
    );
    Ok(Disposition::DeadLettered(reason))
}

/// Fluvio broker endpoint (`LINK_GRAPH_FLUVIO_ENDPOINT`, event-bus.md
/// §7). Unset/blank ⇒ no bus consumption at all — lazy verify-on-read
/// and reconciliation are the read-model's only integrity path, exactly
/// as before this task.
#[must_use]
pub fn fluvio_endpoint() -> Option<String> {
    std::env::var("LINK_GRAPH_FLUVIO_ENDPOINT")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// `processed_events` retention in days
/// (`LINK_GRAPH_PROCESSED_EVENTS_RETENTION_DAYS`, default 7) — mirrors
/// the family's outbox-row retention convention (event-bus.md §3).
#[must_use]
pub fn retention_days() -> i64 {
    std::env::var("LINK_GRAPH_PROCESSED_EVENTS_RETENTION_DAYS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(7)
}

/// How often the retention purge runs, in seconds
/// (`LINK_GRAPH_PROCESSED_EVENTS_PURGE_INTERVAL_SECS`, default 3600).
#[must_use]
pub fn purge_interval_secs() -> u64 {
    std::env::var("LINK_GRAPH_PROCESSED_EVENTS_PURGE_INTERVAL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(3600)
        .max(1)
}

/// Spawn one consumer task per entity topic, plus the retention purge
/// loop, if (and only if) `LINK_GRAPH_FLUVIO_ENDPOINT` is configured. A
/// no-op otherwise — so with no endpoint set, behaviour is unchanged.
///
/// An endpoint configured **without** the `fluvio` cargo feature is a
/// clean refusal (logged at `error`) rather than silently starting no
/// consumer at all with no warning — the read-model would then fall
/// behind with nothing telling the operator why, the same
/// no-silent-fallback shape as BUS-1's relay sink selection
/// (`case/case-service-with-axum/src/relay.rs`).
///
/// `db` is only actually consumed (moved into the per-topic tasks) under
/// the `fluvio` feature; the lints below are scoped to a build without
/// it, where the function's tail is the early-return branches above.
#[cfg_attr(
    not(feature = "fluvio"),
    allow(
        unused_variables,
        clippy::needless_pass_by_value,
        clippy::needless_return
    )
)]
pub fn spawn(db: PgPool) {
    let Some(endpoint) = fluvio_endpoint() else {
        return;
    };
    if !cfg!(feature = "fluvio") {
        tracing::error!(
            "LINK_GRAPH_FLUVIO_ENDPOINT is set but this binary was built without the \
             `fluvio` cargo feature; no bus consumer will start — rebuild with \
             `--features fluvio` (the read-model would otherwise silently fall behind \
             with no live consumption and no warning)"
        );
        return;
    }
    if let Err(reason) = crate::fluvio_connection::check(&endpoint) {
        tracing::error!("{reason}; no bus consumer will start");
        return;
    }
    #[cfg(feature = "fluvio")]
    {
        tracing::info!(endpoint, "starting per-topic bus consumers");
        for entity in EntityType::ALL {
            let db = db.clone();
            let endpoint = endpoint.clone();
            tokio::spawn(async move {
                run_topic_consumer(db, endpoint, entity).await;
            });
        }
        tokio::spawn(purge_loop(db));
    }
}

/// Periodically purge `processed_events` rows older than
/// [`retention_days`] — a short-lived dedup window, not durable history
/// (event-bus.md §3).
#[cfg(feature = "fluvio")]
async fn purge_loop(db: PgPool) {
    let interval = purge_interval_secs();
    let retention = retention_days();
    loop {
        match crate::models::processed_events::Model::purge_older_than(&db, retention).await {
            Ok(n) if n > 0 => tracing::info!(purged = n, "purged old processed_events rows"),
            Ok(_) => {}
            Err(err) => tracing::warn!(error = %err, "processed_events retention purge failed"),
        }
        tokio::time::sleep(Duration::from_secs(interval)).await;
    }
}

/// Seconds between reconnect attempts after the consumer stream for a
/// topic ends or errors.
#[cfg(feature = "fluvio")]
const RECONNECT_BACKOFF_SECS: u64 = 5;

/// Consume `mxi-<entity>-events` forever, folding every record into the
/// read-model via [`events::apply_event_idempotent`]. Never returns
/// under normal operation; a connection or stream error is logged and
/// retried after a backoff rather than propagated — this runs detached
/// via [`tokio::spawn`], so there is no caller to propagate an error to.
#[cfg(feature = "fluvio")]
async fn run_topic_consumer(db: PgPool, endpoint: String, entity: EntityType) {
    let topic = events::topic_for(entity.as_str());
    loop {
        if let Err(err) = consume_once(&db, &endpoint, &topic).await {
            tracing::warn!(topic, error = %err, "bus consumer stream ended; reconnecting");
        }
        tokio::time::sleep(Duration::from_secs(RECONNECT_BACKOFF_SECS)).await;
    }
}

/// Connect, open a consumer stream for `topic`, and consume records
/// until the stream ends or errors.
///
/// Offset acknowledgement is **manual** (GRAPH-2): it follows an `Ok` from
/// [`process_record`], so after the apply commits or the record is kept. An
/// error returns here uncommitted, and the caller reconnects after backoff
/// and replays from the last committed offset.
#[cfg(feature = "fluvio")]
async fn consume_once(
    db: &PgPool,
    endpoint: &str,
    topic: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use fluvio::consumer::{ConsumerConfigExtBuilder, ConsumerStream, OffsetManagementStrategy};
    use fluvio::{Fluvio, Offset};
    use futures_util::StreamExt;

    let security = crate::fluvio_connection::Settings::from_env().security(endpoint)?;
    let config = crate::fluvio_connection::client_config(endpoint, security);
    let client = Fluvio::connect_with_config(&config).await?;
    let mut stream = client
        .consumer_with_config(
            ConsumerConfigExtBuilder::default()
                .topic(topic.to_string())
                .offset_consumer(format!("link-graph-{topic}"))
                .offset_start(Offset::beginning())
                .offset_strategy(OffsetManagementStrategy::Manual)
                .build()?,
        )
        .await?;

    tracing::info!(topic, "bus consumer connected (manual offset management)");
    while let Some(record) = stream.next().await {
        let record = record?;
        let offset = record.offset();
        let bus_record = BusRecord {
            topic,
            partition: i32::try_from(record.partition())?,
            offset,
            bytes: record.as_ref(),
        };
        if let Err(err) = process_record(db, bus_record).await {
            tracing::error!(
                topic,
                offset,
                error = %err,
                "record not applied; leaving offset uncommitted and reconnecting to retry"
            );
            return Err(err.into());
        }
        stream.offset_commit().await?;
        stream.offset_flush().await?;
    }
    Ok(())
}
