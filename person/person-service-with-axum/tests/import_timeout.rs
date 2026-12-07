//! A bulk import has its own time limit, longer than `REQUEST_TIMEOUT_SECONDS`.
//! The test mounts the real routes with a one-second default and sends each
//! body two seconds after its headers: the import must still be read, and the
//! export, which has no limit of its own, must time out.

use std::net::SocketAddr;
use std::time::Duration;

use axa::AppContext;
use axa::config::{Config, Defaults};
use axa::environment::Environment;
use axa::routes::AppRoutes;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use person_service::api::rest::{AppState, persons_routes};
use person_service::matching::ProbabilisticMatcher;
use person_service::search::SearchEngine;

/// The routes, behind axa's middleware with a one-second request timeout.
async fn serve() -> SocketAddr {
    let mut config = Config::from_env(&Environment::Test, &Defaults::default()).expect("config");
    config.http.timeout_seconds = 1;
    // Never connected: neither request gets as far as the database.
    let db = PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/none").expect("lazy pool");
    let http = config.http.clone();
    let ctx = AppContext::new(Environment::Test, db, config);
    // The import handler reads this before the form.
    let service = person_service::config::Config::default();
    let index = tempfile::tempdir().expect("index directory");
    let search = SearchEngine::new(index.path().to_str().expect("utf-8 path")).expect("search");
    let matcher = ProbabilisticMatcher::new(service.matching.clone());
    let state = AppState::new(ctx.db.clone(), search, matcher, service)
        .await
        .expect("state");
    ctx.shared_store.insert(state);
    let router = AppRoutes::empty()
        .add_route(persons_routes())
        .into_router(ctx);
    let app = axa::middleware::apply(router, &http).expect("middleware");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("serve");
    });
    address
}

/// The status of a POST whose body arrives two seconds after its headers.
async fn status_of_late_body(address: SocketAddr, path: &str, kind: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(address).await.expect("connect");
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
         Content-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.expect("headers");
    tokio::time::sleep(Duration::from_secs(2)).await;
    // The server may already have answered and closed.
    let _ = stream.write_all(body.as_bytes()).await;
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer).await;
    let answer = String::from_utf8_lossy(&answer);
    answer
        .split_whitespace()
        .nth(1)
        .unwrap_or("none")
        .to_owned()
}

#[tokio::test]
async fn a_bulk_import_outlives_the_request_timeout() {
    let address = serve().await;

    let export =
        status_of_late_body(address, "/api/persons/export", "application/json", "{}").await;
    assert_eq!(export, "408", "the one-second default is not in force");

    // A form with no file: refused once it has been read, before any storage.
    let import = status_of_late_body(
        address,
        "/api/persons/import",
        "multipart/form-data; boundary=X",
        "--X--\r\n",
    )
    .await;
    assert!(
        import.starts_with('4') && import != "408",
        "the import answered {import}"
    );
}
