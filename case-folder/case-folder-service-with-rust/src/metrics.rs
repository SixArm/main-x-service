//! Prometheus metrics: the answers this process has given, by status class.
//!
//! The only label is the class (`2xx` … `5xx`). Paths, identifiers and
//! callers are never labels: a path here can carry an NHS number. A `503`
//! from an upstream service shows in `5xx`.

use std::sync::LazyLock;

use axum::{extract::Request, middleware::Next, response::Response};
use prometheus::{Encoder, IntCounterVec, Opts, Registry, TextEncoder};

/// Content type of the Prometheus text exposition format.
pub const CONTENT_TYPE: &str = "text/plain; version=0.0.4";

struct Metrics {
    registry: Registry,
    requests: IntCounterVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| {
    let registry = Registry::new();
    let requests = IntCounterVec::new(
        Opts::new(
            "case_folder_http_requests_total",
            "HTTP requests answered, by status class.",
        ),
        &["status"],
    )
    .expect("static counter options are valid");
    registry
        .register(Box::new(requests.clone()))
        .expect("a new registry holds no collector of this name");
    // Present from the start, so a rate over them is defined.
    for class in ["2xx", "3xx", "4xx", "5xx"] {
        requests.with_label_values(&[class]);
    }
    Metrics { registry, requests }
});

/// Middleware counting each response. Layer it outermost, so that refusals,
/// timeouts and caught panics are counted too.
pub async fn count(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let class = match response.status().as_u16() {
        100..=199 => "1xx",
        200..=299 => "2xx",
        300..=399 => "3xx",
        400..=499 => "4xx",
        _ => "5xx",
    };
    METRICS.requests.with_label_values(&[class]).inc();
    response
}

/// The registry in the Prometheus text exposition format.
///
/// # Errors
///
/// When the encoder cannot write the metric families.
pub fn render() -> Result<Vec<u8>, prometheus::Error> {
    let mut body = Vec::new();
    TextEncoder::new().encode(&METRICS.registry.gather(), &mut body)?;
    Ok(body)
}
