//! `GET /metrics.prom`: the Prometheus scrape endpoint, at the root.
//!
//! It is outside `/api`, so the session guard does not cover it; it reports
//! counts by status class only (see [`crate::metrics`]).

use axa::prelude::*;
use axum::{
    http::{StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};

/// Render the metrics, or `500` when they cannot be encoded.
#[debug_handler]
async fn metrics_prom() -> Response {
    match crate::metrics::render() {
        Ok(body) => ([(CONTENT_TYPE, crate::metrics::CONTENT_TYPE)], body).into_response(),
        Err(error) => {
            tracing::warn!(%error, "metrics could not be encoded");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Mount the scrape route: `GET /metrics.prom`.
pub fn routes() -> Routes {
    Routes::new().add("/metrics.prom", get(metrics_prom))
}
