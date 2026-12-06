//! Prometheus metrics for the thing service.
//!
//! This module owns a process-wide [`Registry`](prometheus::Registry)
//! populated with a fixed set of counters and histograms. Application code
//! increments the global [`METRICS`](crate::metrics::METRICS) via
//! `crate::metrics::METRICS` (e.g. `METRICS.thing_created_total.inc()`). Call
//! [`Metrics::render`](crate::metrics::Metrics::render) to
//! produce the Prometheus text-exposition format string; the crate
//! does not currently ship an HTTP server to serve it.
//!
//! # Metric inventory
//!
//! | Name | Type | Labels |
//! |---|---|---|
//! | `thing_created_total` | counter | — |
//! | `thing_updated_total` | counter | — |
//! | `thing_deleted_total` | counter | — |
//! | `thing_matched_total` | counter | — |
//! | `http_requests_total` | counter vec | `method`, `path`, `status` |
//! | `http_request_duration_seconds` | histogram | — |
//! | `thing_match_score` | histogram | — |
//! | `thing_search_duration_seconds` | histogram | — |
//! | `thing_search_index_lag_seconds` | gauge | — |
//! | `thing_search_index_pending_records` | int gauge | — |
//! | `thing_search_index_failures_total` | counter | — |
//! | `thing_search_sync_batches_total` | counter | — |

use prometheus::{
    Counter, Encoder, Gauge, Histogram, HistogramOpts, IntCounterVec, IntGauge, Opts, Registry,
    TextEncoder,
};
use std::sync::LazyLock;

/// Register and return the search catch-up gauges and counters: lag,
/// pending records, failures and committed batches.
fn search_catch_up_collectors(registry: &Registry) -> (Gauge, IntGauge, Counter, Counter) {
    let thing_search_index_lag_seconds = Gauge::with_opts(Opts::new(
        "thing_search_index_lag_seconds",
        "Age in seconds of the oldest change this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let thing_search_index_pending_records = IntGauge::with_opts(Opts::new(
        "thing_search_index_pending_records",
        "Changed things this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let thing_search_index_failures_total = Counter::with_opts(Opts::new(
        "thing_search_index_failures_total",
        "Total search indexing or catch-up synchronization failures.",
    ))
    .expect("static counter opts are always valid");
    let thing_search_sync_batches_total = Counter::with_opts(Opts::new(
        "thing_search_sync_batches_total",
        "Total search catch-up batches committed.",
    ))
    .expect("static counter opts are always valid");
    for collector in [
        Box::new(thing_search_index_lag_seconds.clone()) as Box<dyn prometheus::core::Collector>,
        Box::new(thing_search_index_pending_records.clone()),
        Box::new(thing_search_index_failures_total.clone()),
        Box::new(thing_search_sync_batches_total.clone()),
    ] {
        registry
            .register(collector)
            .expect("registering a freshly-constructed collector cannot fail");
    }
    (
        thing_search_index_lag_seconds,
        thing_search_index_pending_records,
        thing_search_index_failures_total,
        thing_search_sync_batches_total,
    )
}

/// Process-wide Prometheus registry and the standard metric handles. Cloning
/// these counter handles is cheap (`Arc` under the hood); always go through
/// [`METRICS`] rather than re-creating them.
pub struct Metrics {
    /// The underlying registry. Exposed for callers that want to register
    /// service-specific metrics beyond this default set.
    pub registry: Registry,

    /// Count of thing records created.
    pub thing_created_total: Counter,
    /// Count of thing records updated.
    pub thing_updated_total: Counter,
    /// Count of thing records deleted.
    pub thing_deleted_total: Counter,
    /// Count of thing match operations performed.
    pub thing_matched_total: Counter,

    /// HTTP requests, labeled by method, path, and status code.
    pub http_requests_total: IntCounterVec,
    /// End-to-end HTTP request latency in seconds.
    pub http_request_duration_seconds: Histogram,
    /// Match-confidence scores produced by the matching engine.
    pub thing_match_score: Histogram,
    /// Search query latency in seconds.
    pub thing_search_duration_seconds: Histogram,
    /// Age in seconds of the oldest change this replica has not indexed.
    pub thing_search_index_lag_seconds: Gauge,
    /// Changed things this replica has not indexed.
    pub thing_search_index_pending_records: IntGauge,
    /// Search indexing and catch-up failures.
    pub thing_search_index_failures_total: Counter,
    /// Search catch-up batches committed.
    pub thing_search_sync_batches_total: Counter,
}

impl Metrics {
    /// Construct the metric set: build each counter/histogram and register
    /// it on a fresh Prometheus `Registry`. Called once via the process-wide
    /// lazy singleton, so the `expect`s below can only fire on a programmer
    /// error in the static opts.
    ///
    /// # Panics
    ///
    /// Panics if a metric's static options are invalid or if registration
    /// collides — both impossible with the hard-coded opts here.
    #[allow(clippy::too_many_lines)] // one flat list of collector definitions
    fn new() -> Self {
        let registry = Registry::new();

        let thing_created_total = Counter::with_opts(Opts::new(
            "thing_created_total",
            "Total thing records created.",
        ))
        .expect("static counter opts are always valid");
        let thing_updated_total = Counter::with_opts(Opts::new(
            "thing_updated_total",
            "Total thing records updated.",
        ))
        .expect("static counter opts are always valid");
        let thing_deleted_total = Counter::with_opts(Opts::new(
            "thing_deleted_total",
            "Total thing records soft-deleted, a merge's duplicate included.",
        ))
        .expect("static counter opts are always valid");
        let thing_matched_total = Counter::with_opts(Opts::new(
            "thing_matched_total",
            "Total thing match requests.",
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

        let thing_match_score = Histogram::with_opts(
            HistogramOpts::new(
                "thing_match_score",
                "Match-confidence scores produced by the matching engine (0.0–1.0).",
            )
            .buckets(vec![
                0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 1.0,
            ]),
        )
        .expect("static histogram opts are always valid");

        let thing_search_duration_seconds = Histogram::with_opts(
            HistogramOpts::new(
                "thing_search_duration_seconds",
                "Search query latency in seconds.",
            )
            .buckets(vec![
                0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5,
            ]),
        )
        .expect("static histogram opts are always valid");

        let (
            thing_search_index_lag_seconds,
            thing_search_index_pending_records,
            thing_search_index_failures_total,
            thing_search_sync_batches_total,
        ) = search_catch_up_collectors(&registry);

        for c in [
            Box::new(thing_created_total.clone()) as Box<dyn prometheus::core::Collector>,
            Box::new(thing_updated_total.clone()),
            Box::new(thing_deleted_total.clone()),
            Box::new(thing_matched_total.clone()),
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
            .register(Box::new(thing_match_score.clone()))
            .expect("registering a freshly-constructed collector cannot fail");
        registry
            .register(Box::new(thing_search_duration_seconds.clone()))
            .expect("registering a freshly-constructed collector cannot fail");

        Self {
            registry,
            thing_created_total,
            thing_updated_total,
            thing_deleted_total,
            thing_matched_total,
            http_requests_total,
            http_request_duration_seconds,
            thing_match_score,
            thing_search_duration_seconds,
            thing_search_index_lag_seconds,
            thing_search_index_pending_records,
            thing_search_index_failures_total,
            thing_search_sync_batches_total,
        }
    }

    /// Count one match request, and observe each score it produced.
    pub fn record_match(&self, scores: impl IntoIterator<Item = f64>) {
        self.thing_matched_total.inc();
        for score in scores {
            self.thing_match_score.observe(score);
        }
    }

    /// Render the registry to Prometheus text exposition format
    /// (`text/plain; version=0.0.4`).
    ///
    /// # Panics
    ///
    /// Panics if the text encoder fails to write to the in-memory buffer or
    /// produces non-UTF-8 output; neither can happen with the Prometheus
    /// text encoder writing to a `Vec`.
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

/// The process-wide `thing` service metrics. Initialised on first access.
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
    //! Unit tests for the Prometheus metrics registry and rendering.
    use super::*;

    /// Pins that `render` emits the text-exposition format and that the
    /// registry actually contains the entity counter (after an increment)
    /// plus the HTTP latency histogram — i.e. the registration wiring works.
    #[test]
    fn render_includes_default_counters() {
        METRICS.thing_created_total.inc();
        let body = METRICS.render();
        assert!(body.contains("thing_created_total"), "got: {body}");
        assert!(
            body.contains("http_request_duration_seconds"),
            "got: {body}"
        );
    }
}
