//! Prometheus metrics for the event service.
//!
//! This module owns a process-wide [`Registry`]
//! populated with a fixed set of counters and histograms. Application
//! code increments the global [`METRICS`] via
//! `crate::metrics::METRICS` (e.g.
//! `METRICS.event_created_total.inc()`). The REST API exposes the
//! registry at `GET /metrics.prom` in Prometheus text-exposition format
//! (see [`crate::api::rest::handlers::metrics_prom`]). Configure your
//! scraper with `metrics_path: /metrics.prom`.
//!
//! # Metric inventory
//!
//! | Name | Type | Labels |
//! |---|---|---|
//! | `event_created_total` | counter | — |
//! | `event_updated_total` | counter | — |
//! | `event_deleted_total` | counter | — |
//! | `event_matched_total` | counter | — |
//! | `http_requests_total` | counter vec | `method`, `path`, `status` |
//! | `http_request_duration_seconds` | histogram | — |
//! | `event_match_score` | histogram | — |
//! | `event_search_duration_seconds` | histogram | — |
//! | `event_search_index_lag_seconds` | gauge | — |
//! | `event_search_index_pending_records` | int gauge | — |
//! | `event_search_index_failures_total` | counter | — |
//! | `event_search_sync_batches_total` | counter | — |

use prometheus::{
    Counter, Encoder, Gauge, Histogram, HistogramOpts, IntCounterVec, IntGauge, Opts, Registry,
    TextEncoder,
};
use std::sync::LazyLock;

/// Register and return the search catch-up gauges and counters: lag,
/// pending records, failures and committed batches.
fn search_catch_up_collectors(registry: &Registry) -> (Gauge, IntGauge, Counter, Counter) {
    let event_search_index_lag_seconds = Gauge::with_opts(Opts::new(
        "event_search_index_lag_seconds",
        "Age in seconds of the oldest change this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let event_search_index_pending_records = IntGauge::with_opts(Opts::new(
        "event_search_index_pending_records",
        "Changed events this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let event_search_index_failures_total = Counter::with_opts(Opts::new(
        "event_search_index_failures_total",
        "Total search indexing or catch-up synchronization failures.",
    ))
    .expect("static counter opts are always valid");
    let event_search_sync_batches_total = Counter::with_opts(Opts::new(
        "event_search_sync_batches_total",
        "Total search catch-up batches committed.",
    ))
    .expect("static counter opts are always valid");
    for collector in [
        Box::new(event_search_index_lag_seconds.clone()) as Box<dyn prometheus::core::Collector>,
        Box::new(event_search_index_pending_records.clone()),
        Box::new(event_search_index_failures_total.clone()),
        Box::new(event_search_sync_batches_total.clone()),
    ] {
        registry
            .register(collector)
            .expect("registering a freshly-constructed collector cannot fail");
    }
    (
        event_search_index_lag_seconds,
        event_search_index_pending_records,
        event_search_index_failures_total,
        event_search_sync_batches_total,
    )
}

/// Process-wide Prometheus registry and the standard metric handles. Cloning
/// these counter handles is cheap (`Arc` under the hood); always go through
/// [`METRICS`] rather than re-creating them.
pub struct Metrics {
    /// The underlying registry. Exposed for callers that want to register
    /// service-specific metrics beyond this default set.
    pub registry: Registry,

    /// Count of event records created.
    pub event_created_total: Counter,
    /// Count of event records updated.
    pub event_updated_total: Counter,
    /// Count of event records soft-deleted.
    pub event_deleted_total: Counter,
    /// Count of match operations performed.
    pub event_matched_total: Counter,

    /// HTTP requests, labeled by method, path, and status code.
    pub http_requests_total: IntCounterVec,
    /// End-to-end HTTP request latency in seconds.
    pub http_request_duration_seconds: Histogram,
    /// Match-confidence scores produced by the matching engine.
    pub event_match_score: Histogram,
    /// Search query latency in seconds.
    pub event_search_duration_seconds: Histogram,
    /// Age in seconds of the oldest change this replica has not indexed.
    pub event_search_index_lag_seconds: Gauge,
    /// Changed events this replica has not indexed.
    pub event_search_index_pending_records: IntGauge,
    /// Search indexing and catch-up failures.
    pub event_search_index_failures_total: Counter,
    /// Search catch-up batches committed.
    pub event_search_sync_batches_total: Counter,
}

impl Metrics {
    /// Construct a fresh registry, build every counter/histogram, and
    /// register them. Called once via [`METRICS`]'s lazy initializer.
    #[allow(clippy::too_many_lines)] // one flat list of collector definitions
    fn new() -> Self {
        let registry = Registry::new();

        let event_created_total = Counter::with_opts(Opts::new(
            "event_created_total",
            "Total event records created.",
        ))
        .expect("static counter opts are always valid");
        let event_updated_total = Counter::with_opts(Opts::new(
            "event_updated_total",
            "Total event records updated.",
        ))
        .expect("static counter opts are always valid");
        let event_deleted_total = Counter::with_opts(Opts::new(
            "event_deleted_total",
            "Total event records soft-deleted, a merge's duplicate included.",
        ))
        .expect("static counter opts are always valid");
        let event_matched_total = Counter::with_opts(Opts::new(
            "event_matched_total",
            "Total event match requests.",
        ))
        .expect("static counter opts are always valid");

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "http_requests_total",
                "Total HTTP requests handled, labeled by method, path, and status.",
            ),
            &["method", "path", "status"],
        )
        .expect("static counter-vec opts are always valid");

        let http_request_duration_seconds = Histogram::with_opts(
            HistogramOpts::new(
                "http_request_duration_seconds",
                "HTTP request latency in seconds.",
            )
            .buckets(vec![
                0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
            ]),
        )
        .expect("static histogram opts are always valid");

        let event_match_score = Histogram::with_opts(
            HistogramOpts::new(
                "event_match_score",
                "Match-confidence scores produced by the matching engine (0.0–1.0).",
            )
            .buckets(vec![
                0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0,
            ]),
        )
        .expect("static histogram opts are always valid");

        let event_search_duration_seconds = Histogram::with_opts(
            HistogramOpts::new(
                "event_search_duration_seconds",
                "Search query latency in seconds.",
            )
            .buckets(vec![
                0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5,
            ]),
        )
        .expect("static histogram opts are always valid");

        let (
            event_search_index_lag_seconds,
            event_search_index_pending_records,
            event_search_index_failures_total,
            event_search_sync_batches_total,
        ) = search_catch_up_collectors(&registry);

        for c in [
            Box::new(event_created_total.clone()) as Box<dyn prometheus::core::Collector>,
            Box::new(event_updated_total.clone()),
            Box::new(event_deleted_total.clone()),
            Box::new(event_matched_total.clone()),
        ] {
            registry
                .register(c)
                .expect("registering a freshly-constructed collector cannot fail");
        }
        registry
            .register(Box::new(http_requests_total.clone()))
            .expect("registering a freshly-constructed collector cannot fail");
        registry
            .register(Box::new(http_request_duration_seconds.clone()))
            .expect("registering a freshly-constructed collector cannot fail");
        registry
            .register(Box::new(event_match_score.clone()))
            .expect("registering a freshly-constructed collector cannot fail");
        registry
            .register(Box::new(event_search_duration_seconds.clone()))
            .expect("registering a freshly-constructed collector cannot fail");

        Self {
            registry,
            event_created_total,
            event_updated_total,
            event_deleted_total,
            event_matched_total,
            http_requests_total,
            http_request_duration_seconds,
            event_match_score,
            event_search_duration_seconds,
            event_search_index_lag_seconds,
            event_search_index_pending_records,
            event_search_index_failures_total,
            event_search_sync_batches_total,
        }
    }

    /// Count one match request, and observe each score it produced.
    pub fn record_match(&self, scores: impl IntoIterator<Item = f64>) {
        self.event_matched_total.inc();
        for score in scores {
            self.event_match_score.observe(score);
        }
    }

    /// Render the registry to Prometheus text exposition format
    /// (`text/plain; version=0.0.4`).
    ///
    /// # Panics
    ///
    /// Panics if the Prometheus encoder fails to write to the in-memory
    /// buffer or produces non-UTF-8 output; neither can happen in
    /// practice for a `Vec<u8>` sink.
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

/// The process-wide `event` service metrics. Initialised on first access.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The rendered exposition text includes the registered metrics.
    #[test]
    fn render_includes_default_counters() {
        METRICS.event_created_total.inc();
        let body = METRICS.render();
        assert!(body.contains("event_created_total"), "got: {body}");
        assert!(
            body.contains("http_request_duration_seconds"),
            "got: {body}"
        );
    }
}
