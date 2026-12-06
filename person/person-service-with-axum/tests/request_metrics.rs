//! The booted app counts every answer on `/metrics.prom`, by route template,
//! never by raw path (AUD-M27).
//!
//! `#[ignore]`d: boots the app against Postgres.

use axa_test::prelude::*;
use person_service::app::App;

#[tokio::test]
#[ignore = "requires PostgreSQL; run with: cargo test --test request_metrics -- --ignored"]
async fn answers_are_counted_by_route_template() {
    request::<App, _, _>(|request, _ctx| async move {
        assert_eq!(request.get("/_health/live").await.status_code(), 200);
        let missing = request.get("/no-such-route/4857773456").await.status_code();
        assert!(missing.is_client_error(), "{missing}");

        let body = request.get("/metrics.prom").await.text();
        for series in [
            "http_requests_total{method=\"GET\",path=\"/_health/live\",status=\"200\"} 1"
                .to_string(),
            format!(
                "http_requests_total{{method=\"GET\",path=\"unmatched\",status=\"{}\"}} 1",
                missing.as_u16()
            ),
        ] {
            assert!(body.contains(&series), "no {series} in:\n{body}");
        }
        assert!(!body.contains("4857773456"), "a raw path became a label");
        let observed = body
            .lines()
            .find_map(|line| line.strip_prefix("http_request_duration_seconds_count "))
            .expect("a duration histogram");
        assert_ne!(observed, "0", "no duration was observed");
    })
    .await;
}
