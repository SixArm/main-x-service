use axa_test::prelude::*;
use case_folder_service_with_rust::app::App;
use serial_test::serial;

/// The count reported for `class`, or 0 when the series is absent.
fn count(body: &str, class: &str) -> u64 {
    let series = format!("case_folder_http_requests_total{{status=\"{class}\"}} ");
    body.lines()
        .find_map(|line| line.strip_prefix(&series))
        .map_or(0, |value| value.parse().expect("a count"))
}

/// Pins: `GET /metrics.prom` is a Prometheus text exposition that counts the
/// answers given, by status class only.
#[tokio::test]
#[serial]
async fn metrics_count_answers_by_status_class() {
    request::<App, _, _>(|request, _ctx| async move {
        let before = request.get("/metrics.prom").await;
        assert_eq!(before.status_code(), 200);
        assert!(
            before
                .header("content-type")
                .to_str()
                .expect("ascii")
                .starts_with("text/plain")
        );
        let before = before.text();

        assert_eq!(request.get("/healthz").await.status_code(), 200);
        assert_eq!(request.get("/api/no-such-route").await.status_code(), 404);

        let after = request.get("/metrics.prom").await.text();
        assert!(after.contains("# TYPE case_folder_http_requests_total counter"));
        // The first scrape is counted too, after it was rendered.
        assert_eq!(count(&after, "2xx"), count(&before, "2xx") + 2);
        assert_eq!(count(&after, "4xx"), count(&before, "4xx") + 1);
        assert!(!after.contains("no-such-route"));
    })
    .await;
}
