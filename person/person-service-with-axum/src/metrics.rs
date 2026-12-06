//! Prometheus metrics for the person service.
//!
//! This module owns a process-wide [`Registry`](prometheus::Registry) populated with a fixed set
//! of counters and histograms. Application code increments the global
//! [`METRICS`](crate::metrics::METRICS) via `crate::metrics::METRICS` (e.g.
//! `METRICS.person_created_total.inc()`). The REST API exposes the
//! registry at `GET /metrics.prom` in Prometheus text-exposition format
//! (see [`crate::api::rest::handlers::metrics_prom`]). Configure your
//! scraper with `metrics_path: /metrics.prom`.
//!
//! # Metric inventory
//!
//! | Name | Type | Labels |
//! |---|---|---|
//! | `person_created_total` | counter | — |
//! | `person_updated_total` | counter | — |
//! | `person_deleted_total` | counter | — |
//! | `person_matched_total` | counter | — |
//! | `http_requests_total` | counter vec | `method`, `path`, `status` |
//! | `http_request_duration_seconds` | histogram | — |
//! | `person_match_score` | histogram | — |
//! | `person_search_duration_seconds` | histogram | — |
//! | `person_search_index_lag_seconds` | gauge | — |
//! | `person_search_index_pending_records` | int gauge | — |
//! | `person_search_index_failures_total` | counter | — |
//! | `person_search_sync_batches_total` | counter | — |

use prometheus::{
    Counter, Encoder, Gauge, Histogram, HistogramOpts, IntCounterVec, IntGauge, Opts, Registry,
    TextEncoder,
};
use std::sync::LazyLock;

/// Process-wide Prometheus registry and the standard metric handles. Cloning
/// these counter handles is cheap (`Arc` under the hood); always go through
/// [`METRICS`] rather than re-creating them.
pub struct Metrics {
    /// The underlying registry. Exposed for callers that want to register
    /// service-specific metrics beyond this default set.
    pub registry: Registry,

    /// Count of person records created.
    pub person_created_total: Counter,
    /// Count of person records updated.
    pub person_updated_total: Counter,
    /// Count of person records soft-deleted.
    pub person_deleted_total: Counter,
    /// Count of person match operations performed.
    pub person_matched_total: Counter,

    /// HTTP requests, labeled by method, path, and status code.
    pub http_requests_total: IntCounterVec,
    /// Records the SIEM collector rejected from an accepted batch.
    pub siem_rejected_records_total: Counter,
    /// End-to-end HTTP request latency in seconds.
    pub http_request_duration_seconds: Histogram,
    /// Match-confidence scores produced by the matching engine.
    pub person_match_score: Histogram,
    /// Search query latency in seconds.
    pub person_search_duration_seconds: Histogram,
    /// Age in seconds between the latest person update in `PostgreSQL` and this replica's committed search watermark.
    pub person_search_index_lag_seconds: Gauge,
    /// Count of person rows in `PostgreSQL` newer than this replica's committed search watermark.
    pub person_search_index_pending_records: IntGauge,
    /// Total search indexing or catch-up synchronization failures.
    pub person_search_index_failures_total: Counter,
    /// Total search catch-up batches committed.
    pub person_search_sync_batches_total: Counter,
}

fn register_counter(registry: &Registry, name: &str, help: &str) -> Counter {
    let collector =
        Counter::with_opts(Opts::new(name, help)).expect("static counter opts are always valid");
    registry
        .register(Box::new(collector.clone()))
        .expect("registering a freshly-constructed collector cannot fail");
    collector
}

fn register_gauge(registry: &Registry, name: &str, help: &str) -> Gauge {
    let collector =
        Gauge::with_opts(Opts::new(name, help)).expect("static gauge opts are always valid");
    registry
        .register(Box::new(collector.clone()))
        .expect("registering a freshly-constructed collector cannot fail");
    collector
}

fn register_int_gauge(registry: &Registry, name: &str, help: &str) -> IntGauge {
    let collector =
        IntGauge::with_opts(Opts::new(name, help)).expect("static int-gauge opts are always valid");
    registry
        .register(Box::new(collector.clone()))
        .expect("registering a freshly-constructed collector cannot fail");
    collector
}

fn register_histogram(registry: &Registry, name: &str, help: &str, buckets: Vec<f64>) -> Histogram {
    let collector = Histogram::with_opts(HistogramOpts::new(name, help).buckets(buckets))
        .expect("static histogram opts are always valid");
    registry
        .register(Box::new(collector.clone()))
        .expect("registering a freshly-constructed collector cannot fail");
    collector
}

impl Metrics {
    /// Construct the full metric set and register every collector into a
    /// fresh [`Registry`]. Called once by [`METRICS`]; the `.expect`s are
    /// infallible because all opts/collectors are statically valid.
    fn new() -> Self {
        let registry = Registry::new();

        let person_created_total = register_counter(
            &registry,
            "person_created_total",
            "Total person records created.",
        );
        let person_updated_total = register_counter(
            &registry,
            "person_updated_total",
            "Total person records updated.",
        );
        let person_deleted_total = register_counter(
            &registry,
            "person_deleted_total",
            "Total person records soft-deleted, a merge's duplicate included.",
        );
        let person_matched_total = register_counter(
            &registry,
            "person_matched_total",
            "Total person match requests.",
        );
        let person_search_index_failures_total = register_counter(
            &registry,
            "person_search_index_failures_total",
            "Total search indexing or catch-up synchronization failures.",
        );
        let person_search_sync_batches_total = register_counter(
            &registry,
            "person_search_sync_batches_total",
            "Total search catch-up batches committed.",
        );

        let siem_rejected_records_total = register_counter(
            &registry,
            "person_siem_rejected_records_total",
            "Total records the SIEM collector rejected from accepted batches.",
        );

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "http_requests_total",
                "Total HTTP requests handled, labeled by method, path, and status.",
            ),
            &["method", "path", "status"],
        )
        .expect("static counter-vec opts are always valid");
        registry
            .register(Box::new(http_requests_total.clone()))
            .expect("registering a freshly-constructed collector cannot fail");

        let http_request_duration_seconds = register_histogram(
            &registry,
            "http_request_duration_seconds",
            "HTTP request latency in seconds.",
            vec![
                0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
            ],
        );
        let person_match_score = register_histogram(
            &registry,
            "person_match_score",
            "Match-confidence scores produced by the matching engine (0.0–1.0).",
            vec![
                0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0,
            ],
        );
        let person_search_duration_seconds = register_histogram(
            &registry,
            "person_search_duration_seconds",
            "Search query latency in seconds.",
            vec![0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5],
        );

        let person_search_index_lag_seconds = register_gauge(
            &registry,
            "person_search_index_lag_seconds",
            "Age in seconds between the latest person update in PostgreSQL and this replica's committed search watermark.",
        );
        let person_search_index_pending_records = register_int_gauge(
            &registry,
            "person_search_index_pending_records",
            "Count of person rows in PostgreSQL newer than this replica's committed search watermark.",
        );

        Self {
            registry,
            person_created_total,
            person_updated_total,
            person_deleted_total,
            person_matched_total,
            http_requests_total,
            siem_rejected_records_total,
            http_request_duration_seconds,
            person_match_score,
            person_search_duration_seconds,
            person_search_index_lag_seconds,
            person_search_index_pending_records,
            person_search_index_failures_total,
            person_search_sync_batches_total,
        }
    }

    /// Count one match request, and observe each score it produced.
    pub fn record_match(&self, scores: impl IntoIterator<Item = f64>) {
        self.person_matched_total.inc();
        for score in scores {
            self.person_match_score.observe(score);
        }
    }

    /// Render the registry to Prometheus text exposition format
    /// (`text/plain; version=0.0.4`).
    ///
    /// # Panics
    ///
    /// Panics only if the Prometheus text encoder fails to write to an
    /// in-memory buffer or produces non-UTF-8 output; neither occurs in
    /// practice.
    #[must_use]
    pub fn render(&self) -> String {
        let encoder = TextEncoder::new();
        let metric_families = self.registry.gather();
        let mut buf = Vec::new();
        encoder
            .encode(&metric_families, &mut buf)
            .expect("text encoder writes to a Vec which never fails");
        String::from_utf8(buf).expect("Prometheus text encoder produces UTF-8")
    }
}

/// The process-wide `person` service metrics. Initialised on first access.
pub static METRICS: LazyLock<Metrics> = LazyLock::new(Metrics::new);

/// Content type for the Prometheus text-exposition format. Use this on
/// HTTP responses serving [`Metrics::render`].
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Count each answer in `http_requests_total`, labelled by route template,
/// and observe how long it took.
///
/// Layer it outside `axa::middleware::apply`, so that refusals, rate limits,
/// timeouts and caught panics are counted too. A request that matched no
/// route is `unmatched`: a raw path could mint series without limit, and can
/// carry an identifier.
pub async fn track_http_requests_mw(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |m| m.as_str().to_owned());
    // A caller chooses the method, so only known ones name a series.
    let method = match req.method().as_str() {
        known @ ("GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS") => {
            known.to_owned()
        }
        _ => "OTHER".to_owned(),
    };
    let started = std::time::Instant::now();
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    METRICS
        .http_requests_total
        .with_label_values(&[&method, &path, &status])
        .inc();
    METRICS
        .http_request_duration_seconds
        .observe(started.elapsed().as_secs_f64());
    response
}

/// Tests for the Prometheus registry and text rendering.
#[cfg(test)]
mod tests {
    use super::*;

    /// Incrementing a counter is reflected in the rendered exposition,
    /// and default histograms appear even before being observed.
    #[test]
    fn render_includes_default_counters() {
        METRICS.person_created_total.inc();
        let body = METRICS.render();
        assert!(body.contains("person_created_total"), "got: {body}");
        assert!(
            body.contains("http_request_duration_seconds"),
            "got: {body}"
        );
        assert!(
            body.contains("person_search_index_lag_seconds"),
            "got: {body}"
        );
        assert!(
            body.contains("person_search_index_pending_records"),
            "got: {body}"
        );
        assert!(
            body.contains("person_search_index_failures_total"),
            "got: {body}"
        );
        assert!(
            body.contains("person_search_sync_batches_total"),
            "got: {body}"
        );
    }
}
