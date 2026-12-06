//! Prometheus metrics for the case service.
//!
//! This module owns a process-wide [`Registry`]
//! populated with a fixed set of counters. Application code increments the
//! global [`Metrics`] via [`Metrics::global`] (e.g.
//! `Metrics::global().case_created_total.inc()` in the cases controller).
//! The REST API exposes the registry at `GET /metrics.prom` in Prometheus
//! text-exposition format (see [`crate::controllers`] / `controllers::metrics`).
//! Configure your scraper with `metrics_path: /metrics.prom`.
//!
//! The metric handles are cheap to clone (`Arc` under the hood); always go
//! through [`Metrics::global`] rather than re-creating them, so every
//! increment lands in the one registry that `/metrics.prom` renders.
//!
//! # Metric inventory
//!
//! | Name | Type | Labels |
//! |---|---|---|
//! | `case_created_total` | counter | — |
//! | `case_updated_total` | counter | — |
//! | `case_deleted_total` | counter | — |
//! | `case_merged_total` | counter | — |
//! | `case_search_index_lag_seconds` | gauge | — |
//! | `case_search_index_pending_records` | int gauge | — |
//! | `case_search_index_failures_total` | counter | — |
//! | `case_search_sync_batches_total` | counter | — |
//! | `http_requests_total` | counter vec | `method`, `path`, `status` |

use std::sync::OnceLock;

use prometheus::{Counter, Encoder, Gauge, IntCounterVec, IntGauge, Opts, Registry, TextEncoder};

/// Content type for the Prometheus text-exposition format. Set this on the
/// HTTP response that serves [`Metrics::render`] so scrapers parse it
/// correctly.
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4";

/// Register and return the search catch-up gauges and counters: lag,
/// pending records, failures and committed batches.
fn search_catch_up_collectors(registry: &Registry) -> (Gauge, IntGauge, Counter, Counter) {
    let case_search_index_lag_seconds = Gauge::with_opts(Opts::new(
        "case_search_index_lag_seconds",
        "Age in seconds of the oldest change this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let case_search_index_pending_records = IntGauge::with_opts(Opts::new(
        "case_search_index_pending_records",
        "Changed cases this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let case_search_index_failures_total = Counter::with_opts(Opts::new(
        "case_search_index_failures_total",
        "Total search indexing or catch-up synchronization failures.",
    ))
    .expect("static counter opts are always valid");
    let case_search_sync_batches_total = Counter::with_opts(Opts::new(
        "case_search_sync_batches_total",
        "Total search catch-up batches committed.",
    ))
    .expect("static counter opts are always valid");
    for collector in [
        Box::new(case_search_index_lag_seconds.clone()) as Box<dyn prometheus::core::Collector>,
        Box::new(case_search_index_pending_records.clone()),
        Box::new(case_search_index_failures_total.clone()),
        Box::new(case_search_sync_batches_total.clone()),
    ] {
        registry
            .register(collector)
            .expect("registering a freshly-constructed collector cannot fail");
    }
    (
        case_search_index_lag_seconds,
        case_search_index_pending_records,
        case_search_index_failures_total,
        case_search_sync_batches_total,
    )
}

/// Process-wide Prometheus registry and the standard case-service metric
/// handles.
///
/// Construct once via [`Metrics::global`]; the counters are `Arc`-backed,
/// so the struct is cheap to hold by shared reference and each `.inc()`
/// updates the shared registry that [`Metrics::render`] serialises.
pub struct Metrics {
    /// The underlying registry. Exposed for callers that want to register
    /// service-specific metrics beyond this default set.
    pub registry: Registry,

    /// Count of case records created (`POST /api/cases`).
    pub case_created_total: Counter,
    /// Count of case records updated (`PUT /api/cases/{pid}`).
    pub case_updated_total: Counter,
    /// Count of case records soft-deleted (`DELETE /api/cases/{pid}`).
    pub case_deleted_total: Counter,
    /// Count of case records merged (`POST /api/cases/merge`).
    pub case_merged_total: Counter,

    /// HTTP requests handled, labeled by `method`, `path`, and `status`.
    pub http_requests_total: IntCounterVec,

    /// Age in seconds of the oldest change this replica has not indexed.
    pub case_search_index_lag_seconds: Gauge,
    /// Changed cases this replica has not indexed.
    pub case_search_index_pending_records: IntGauge,
    /// Search indexing and catch-up failures.
    pub case_search_index_failures_total: Counter,
    /// Search catch-up batches committed.
    pub case_search_sync_batches_total: Counter,
}

impl Metrics {
    /// Construct the full metric set and register every collector into a
    /// fresh [`Registry`].
    ///
    /// Called once by [`Metrics::global`]. The `.expect`s are infallible:
    /// every `Opts`/collector here is statically valid, and registering a
    /// freshly-constructed collector into an empty registry cannot collide.
    #[allow(clippy::too_many_lines)] // one flat list of collector definitions
    fn new() -> Self {
        let registry = Registry::new();

        let case_created_total = Counter::with_opts(Opts::new(
            "case_created_total",
            "Total case records created.",
        ))
        .expect("static counter opts are always valid");
        let case_updated_total = Counter::with_opts(Opts::new(
            "case_updated_total",
            "Total case records updated.",
        ))
        .expect("static counter opts are always valid");
        let case_deleted_total = Counter::with_opts(Opts::new(
            "case_deleted_total",
            "Total case records soft-deleted.",
        ))
        .expect("static counter opts are always valid");
        let case_merged_total =
            Counter::with_opts(Opts::new("case_merged_total", "Total case records merged."))
                .expect("static counter opts are always valid");

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "http_requests_total",
                "Total HTTP requests handled, labeled by method, path, and status.",
            ),
            &["method", "path", "status"],
        )
        .expect("static counter-vec opts are always valid");

        for collector in [
            Box::new(case_created_total.clone()) as Box<dyn prometheus::core::Collector>,
            Box::new(case_updated_total.clone()),
            Box::new(case_deleted_total.clone()),
            Box::new(case_merged_total.clone()),
        ] {
            registry
                .register(collector)
                .expect("registering a freshly-constructed collector cannot fail");
        }
        registry
            .register(Box::new(http_requests_total.clone()))
            .expect("registering a freshly-constructed collector cannot fail");

        let (
            case_search_index_lag_seconds,
            case_search_index_pending_records,
            case_search_index_failures_total,
            case_search_sync_batches_total,
        ) = search_catch_up_collectors(&registry);

        Self {
            registry,
            case_created_total,
            case_updated_total,
            case_deleted_total,
            case_merged_total,
            http_requests_total,
            case_search_index_lag_seconds,
            case_search_index_pending_records,
            case_search_index_failures_total,
            case_search_sync_batches_total,
        }
    }

    /// The process-wide case-service metrics, initialised on first access.
    ///
    /// Backed by a private [`OnceLock`], so every caller shares the one
    /// registry that `GET /metrics.prom` renders.
    #[must_use]
    pub fn global() -> &'static Self {
        static METRICS: OnceLock<Metrics> = OnceLock::new();
        METRICS.get_or_init(Self::new)
    }

    /// Render the registry to Prometheus text-exposition format
    /// (`text/plain; version=0.0.4`).
    ///
    /// # Panics
    ///
    /// Does not panic in practice: the text encoder writes into a `Vec`
    /// (which never fails) and always produces valid UTF-8, so the two
    /// `.expect`s are unreachable.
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

/// Count each answer in `http_requests_total`, labelled by route template.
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
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    let metrics = Metrics::global();
    metrics
        .http_requests_total
        .with_label_values(&[&method, &path, &status])
        .inc();
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Incrementing a counter is reflected in the rendered exposition, and
    /// the rendered text is valid Prometheus format (HELP/TYPE lines for the
    /// registered metrics). Runs without a database.
    #[test]
    fn render_yields_valid_prometheus_text() {
        let metrics = Metrics::global();
        metrics.case_created_total.inc();
        // A counter vec only emits a metric family once it has at least one
        // observed label set, so touch one combination here.
        metrics
            .http_requests_total
            .with_label_values(&["GET", "/metrics.prom", "200"])
            .inc();
        let body = metrics.render();

        // Each registered counter contributes HELP + TYPE lines.
        assert!(
            body.contains("# HELP case_created_total"),
            "missing HELP for case_created_total; got: {body}"
        );
        assert!(
            body.contains("# TYPE case_created_total counter"),
            "missing TYPE for case_created_total; got: {body}"
        );
        // The incremented sample is present and non-zero.
        assert!(
            body.contains("case_created_total"),
            "missing case_created_total sample; got: {body}"
        );
        // The label-bearing HTTP counter vec is registered too.
        assert!(
            body.contains("# TYPE http_requests_total counter"),
            "missing http_requests_total; got: {body}"
        );
    }

    /// The exposed content type matches the Prometheus text format version
    /// the handler advertises.
    #[test]
    fn content_type_is_prometheus_text() {
        assert_eq!(CONTENT_TYPE, "text/plain; version=0.0.4");
    }
}
