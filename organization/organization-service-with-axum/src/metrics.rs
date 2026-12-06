//! Prometheus metrics for the organization service.
//!
//! This module owns a process-wide [`Registry`](prometheus::Registry)
//! populated with a fixed set of counters. Application code increments the
//! global handles via [`Metrics::global`](crate::metrics::Metrics::global) (e.g.
//! `crate::metrics::Metrics::global().organization_created_total.inc()`).
//! The REST surface exposes the registry at the **root** path
//! `GET /metrics.prom` in Prometheus text-exposition format (see
//! [`crate::controllers::metrics`]). Configure your scraper with
//! `metrics_path: /metrics.prom`.
//!
//! Like [`crate::auth::verifier`], the registry is a process-wide
//! `OnceLock` built on first access — there is no axa state to thread
//! through, so controllers reach the metrics directly.
//!
//! # Metric inventory
//!
//! | Name | Type | Labels |
//! |---|---|---|
//! | `organization_created_total` | counter | — |
//! | `organization_updated_total` | counter | — |
//! | `organization_deleted_total` | counter | — |
//! | `organization_merged_total` | counter | — |
//! | `organization_search_index_lag_seconds` | gauge | — |
//! | `organization_search_index_pending_records` | int gauge | — |
//! | `organization_search_index_failures_total` | counter | — |
//! | `organization_search_sync_batches_total` | counter | — |
//! | `http_requests_total` | counter vec | `path`, `status` |

use std::sync::OnceLock;

use prometheus::{Counter, Encoder, Gauge, IntCounterVec, IntGauge, Opts, Registry, TextEncoder};

/// Content type for the Prometheus text-exposition format (version
/// `0.0.4`). Use this on HTTP responses serving [`Metrics::render`].
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4; charset=utf-8";

/// Register and return the search catch-up gauges and counters: lag,
/// pending records, failures and committed batches.
fn search_catch_up_collectors(registry: &Registry) -> (Gauge, IntGauge, Counter, Counter) {
    let organization_search_index_lag_seconds = Gauge::with_opts(Opts::new(
        "organization_search_index_lag_seconds",
        "Age in seconds of the oldest change this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let organization_search_index_pending_records = IntGauge::with_opts(Opts::new(
        "organization_search_index_pending_records",
        "Changed organizations this replica has not indexed.",
    ))
    .expect("static gauge opts are always valid");
    let organization_search_index_failures_total = Counter::with_opts(Opts::new(
        "organization_search_index_failures_total",
        "Total search indexing or catch-up synchronization failures.",
    ))
    .expect("static counter opts are always valid");
    let organization_search_sync_batches_total = Counter::with_opts(Opts::new(
        "organization_search_sync_batches_total",
        "Total search catch-up batches committed.",
    ))
    .expect("static counter opts are always valid");
    for collector in [
        Box::new(organization_search_index_lag_seconds.clone())
            as Box<dyn prometheus::core::Collector>,
        Box::new(organization_search_index_pending_records.clone()),
        Box::new(organization_search_index_failures_total.clone()),
        Box::new(organization_search_sync_batches_total.clone()),
    ] {
        registry
            .register(collector)
            .expect("registering a freshly-constructed collector cannot fail");
    }
    (
        organization_search_index_lag_seconds,
        organization_search_index_pending_records,
        organization_search_index_failures_total,
        organization_search_sync_batches_total,
    )
}

/// Process-wide Prometheus registry and the standard metric handles.
/// Cloning a counter handle is cheap (`Arc` under the hood); always go
/// through [`Metrics::global`] rather than re-constructing the set.
pub struct Metrics {
    /// The underlying registry. Exposed for callers that want to register
    /// service-specific metrics beyond this default set.
    pub registry: Registry,

    /// Count of organization records created (`POST /api/organizations`).
    pub organization_created_total: Counter,
    /// Count of organization records updated (`PUT /api/organizations/{pid}`).
    pub organization_updated_total: Counter,
    /// Count of organization records soft-deleted
    /// (`DELETE /api/organizations/{pid}`).
    pub organization_deleted_total: Counter,
    /// Count of organization merges (`POST /api/organizations/merge`).
    pub organization_merged_total: Counter,

    /// HTTP requests, labelled by `path` and `status`. Reserved for an
    /// observability middleware; declared here so the metric appears in
    /// the exposition from the first scrape even before any request is
    /// recorded.
    pub http_requests_total: IntCounterVec,

    /// Age in seconds of the oldest change this replica has not indexed.
    pub organization_search_index_lag_seconds: Gauge,
    /// Changed organizations this replica has not indexed.
    pub organization_search_index_pending_records: IntGauge,
    /// Search indexing and catch-up failures.
    pub organization_search_index_failures_total: Counter,
    /// Search catch-up batches committed.
    pub organization_search_sync_batches_total: Counter,
}

impl Metrics {
    /// Construct the full metric set and register every collector into a
    /// fresh [`Registry`]. Called once by [`Metrics::global`]; the
    /// `.expect`s are infallible because all opts/collectors are
    /// statically valid (distinct names, well-formed labels).
    #[allow(clippy::too_many_lines)] // one flat list of collector definitions
    fn new() -> Self {
        let registry = Registry::new();

        let organization_created_total = Counter::with_opts(Opts::new(
            "organization_created_total",
            "Total organization records created.",
        ))
        .expect("static counter opts are always valid");
        let organization_updated_total = Counter::with_opts(Opts::new(
            "organization_updated_total",
            "Total organization records updated.",
        ))
        .expect("static counter opts are always valid");
        let organization_deleted_total = Counter::with_opts(Opts::new(
            "organization_deleted_total",
            "Total organization records soft-deleted.",
        ))
        .expect("static counter opts are always valid");
        let organization_merged_total = Counter::with_opts(Opts::new(
            "organization_merged_total",
            "Total organization merges performed.",
        ))
        .expect("static counter opts are always valid");

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "http_requests_total",
                "Total HTTP requests handled, labelled by path and status.",
            ),
            &["path", "status"],
        )
        .expect("static counter-vec opts are always valid");

        let (
            organization_search_index_lag_seconds,
            organization_search_index_pending_records,
            organization_search_index_failures_total,
            organization_search_sync_batches_total,
        ) = search_catch_up_collectors(&registry);

        for c in [
            Box::new(organization_created_total.clone()) as Box<dyn prometheus::core::Collector>,
            Box::new(organization_updated_total.clone()),
            Box::new(organization_deleted_total.clone()),
            Box::new(organization_merged_total.clone()),
            Box::new(http_requests_total.clone()),
        ] {
            registry
                .register(c)
                .expect("registering a freshly-constructed collector cannot fail");
        }

        Self {
            registry,
            organization_created_total,
            organization_updated_total,
            organization_deleted_total,
            organization_merged_total,
            http_requests_total,
            organization_search_index_lag_seconds,
            organization_search_index_pending_records,
            organization_search_index_failures_total,
            organization_search_sync_batches_total,
        }
    }

    /// The process-wide organization-service metrics, initialised on first
    /// access. Mirrors [`crate::auth::verifier`]: a [`OnceLock`] built once
    /// and shared read-only thereafter.
    #[must_use]
    pub fn global() -> &'static Metrics {
        static METRICS: OnceLock<Metrics> = OnceLock::new();
        METRICS.get_or_init(Metrics::new)
    }

    /// Render the registry to Prometheus text-exposition format
    /// (`text/plain; version=0.0.4`). The output is what
    /// `GET /metrics.prom` returns.
    ///
    /// # Panics
    ///
    /// Never in practice: the [`TextEncoder`] writes into a `Vec` (which
    /// cannot fail to grow) and always produces valid UTF-8.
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
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string();
    let metrics = Metrics::global();
    metrics
        .http_requests_total
        .with_label_values(&[&path, &status])
        .inc();
    response
}

/// DB-free pins for the Prometheus registry and its text rendering: the
/// declared counters appear in the exposition (with `# HELP`/`# TYPE`
/// banners) even before being incremented, and an increment is reflected
/// in the rendered output.
#[cfg(test)]
mod tests {
    use super::*;

    /// The plain counters, their `# HELP`/`# TYPE` banners, and the
    /// counter type are present in the rendered exposition — the format a
    /// `0.0.4`-compatible scraper consumes. Plain counters render even
    /// before being observed because they hold a single (label-free)
    /// series registered up front. The labelled `http_requests_total`
    /// vector emits no line until a label combination is observed, so it
    /// is asserted separately below once a sample exists.
    #[test]
    fn render_includes_declared_metrics() {
        let metrics = Metrics::global();
        let body = metrics.render();
        for name in [
            "organization_created_total",
            "organization_updated_total",
            "organization_deleted_total",
            "organization_merged_total",
        ] {
            assert!(body.contains(name), "missing metric {name}; got: {body}");
        }
        // Prometheus text-exposition banners (one HELP + one TYPE per family).
        assert!(
            body.contains("# HELP organization_created_total"),
            "missing HELP banner; got: {body}"
        );
        assert!(
            body.contains("# TYPE organization_created_total counter"),
            "missing TYPE banner; got: {body}"
        );

        // The labelled vector appears once a label combination is touched.
        metrics
            .http_requests_total
            .with_label_values(&["/metrics.prom", "200"])
            .inc();
        let body = metrics.render();
        assert!(
            body.contains("# TYPE http_requests_total counter"),
            "missing http_requests_total after observing a label; got: {body}"
        );

        // The content type advertises the 0.0.4 exposition version.
        assert!(CONTENT_TYPE.contains("version=0.0.4"));
    }

    /// Incrementing a counter is reflected in the rendered exposition: the
    /// sample line for the metric reports a value of at least 1.
    #[test]
    fn increment_is_reflected_in_exposition() {
        Metrics::global().organization_merged_total.inc();
        let body = Metrics::global().render();
        // The counter sample line is `organization_merged_total <value>`.
        let line = body
            .lines()
            .find(|l| l.starts_with("organization_merged_total "))
            .expect("counter sample line present");
        let value: f64 = line
            .rsplit(' ')
            .next()
            .and_then(|v| v.parse().ok())
            .expect("counter sample has a numeric value");
        assert!(value >= 1.0, "expected >= 1 after inc(), got {value}");
    }
}
