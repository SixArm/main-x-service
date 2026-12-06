//! A scrape of `/metrics.prom` shows the outbox backlog and send failures
//! (AUD-M6). Its own binary: it counts every unpublished row.
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use care_pathway_service::app::App;
use care_pathway_service::relay::{EventSink, SinkError, drain_once};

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

/// The value of the unlabelled series `care_pathway_outbox_{name}`.
fn value(body: &str, name: &str) -> f64 {
    let series = format!("care_pathway_outbox_{name} ");
    body.lines()
        .find_map(|line| line.strip_prefix(&series))
        .unwrap_or_else(|| panic!("no series {series}in:\n{body}"))
        .parse()
        .expect("a number")
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run with: cargo test --test outbox_metrics -- --ignored"]
async fn a_scrape_shows_backlog_age_and_send_failures() {
    request::<App, _, _>(|request, ctx| async move {
        sqlx::query("DELETE FROM event_outbox")
            .execute(&ctx.db)
            .await
            .unwrap();
        let empty = request.get("/metrics.prom").await.text();
        assert!((value(&empty, "pending")).abs() < f64::EPSILON);
        assert!((value(&empty, "oldest_pending_age_seconds")).abs() < f64::EPSILON);
        assert!((value(&empty, "sample_ok") - 1.0).abs() < f64::EPSILON);

        for age in ["1 hour", "1 minute"] {
            sqlx::query(
                "INSERT INTO event_outbox
                     (event_id, entity, entity_pid, kind, occurred_at, schema_version, payload)
                 VALUES (gen_random_uuid(), 'care_pathway', gen_random_uuid(), 'created',
                         now() - $1::text::interval, 1, '{}')",
            )
            .bind(age)
            .execute(&ctx.db)
            .await
            .unwrap();
        }
        let backlog = request.get("/metrics.prom").await.text();
        assert!((value(&backlog, "pending") - 2.0).abs() < f64::EPSILON);
        let oldest = value(&backlog, "oldest_pending_age_seconds");
        assert!((3600.0..3700.0).contains(&oldest), "oldest: {oldest}");

        let failures = value(&backlog, "send_failures_total");
        drain_once(&ctx.db, &Failing, 10).await.expect("drain");
        let after = request.get("/metrics.prom").await.text();
        assert!((value(&after, "send_failures_total") - failures - 1.0).abs() < f64::EPSILON);

        sqlx::query("UPDATE event_outbox SET published_at = now()")
            .execute(&ctx.db)
            .await
            .unwrap();
        let drained = request.get("/metrics.prom").await.text();
        assert!((value(&drained, "pending")).abs() < f64::EPSILON);
        assert!((value(&drained, "oldest_pending_age_seconds")).abs() < f64::EPSILON);
    })
    .await;
}
