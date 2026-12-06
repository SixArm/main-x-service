//! Registers a shared Main Event Service `Client` in the router as
//! an Axum extension. Same `RoutingClient` pattern as the other
//! external services.

use async_trait::async_trait;
use axum::Router;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use crate::main_event_service::{Client, Error, MoveEvent, MoveLog, RecordMove, http::HttpClient};

/// Process-wide override slot. When `Some`, the [`RoutingClient`]
/// delegates to it instead of the HTTP fallback. Read at request time
/// (not boot time) so tests can inject a stub after the app has started.
static TEST_CLIENT: Mutex<Option<Arc<dyn Client>>> = Mutex::new(None);

/// Install a test double as the override. The next request picks it up.
///
/// # Panics
///
/// If the override slot's mutex is poisoned — i.e. a previous holder
/// panicked while swapping the client. Test-harness wiring only, so a
/// poisoned slot means the test run is already unsound.
pub fn set_test_client(client: Arc<dyn Client>) {
    *TEST_CLIENT.lock().unwrap() = Some(client);
}

/// Remove any test override and revert to the HTTP fallback.
///
/// # Panics
///
/// If the override slot's mutex is poisoned — i.e. a previous holder
/// panicked while swapping the client. Test-harness wiring only, so a
/// poisoned slot means the test run is already unsound.
pub fn clear_test_client() {
    *TEST_CLIENT.lock().unwrap() = None;
}

/// Client that the router always sees. Each call checks the override
/// slot first and otherwise routes to the HTTP `fallback`.
struct RoutingClient {
    /// Real HTTP client used whenever no test override is installed.
    fallback: HttpClient,
}

impl RoutingClient {
    /// Return the current test override (cloned `Arc`) if one is set.
    fn pick() -> Option<Arc<dyn Client>> {
        TEST_CLIENT.lock().unwrap().clone()
    }
}

#[async_trait]
impl Client for RoutingClient {
    /// Record a move event; delegates to the override else the HTTP fallback.
    async fn record(&self, input: RecordMove) -> std::result::Result<MoveEvent, Error> {
        match Self::pick() {
            Some(t) => t.record(input).await,
            None => self.fallback.record(input).await,
        }
    }

    /// Fetch one move; delegates to the override else the HTTP fallback.
    async fn find(&self, id: Uuid) -> std::result::Result<Option<MoveEvent>, Error> {
        match Self::pick() {
            Some(t) => t.find(id).await,
            None => self.fallback.find(id).await,
        }
    }

    /// List every move event; delegates to the override else the HTTP fallback.
    async fn list_all(&self) -> std::result::Result<MoveLog, Error> {
        match Self::pick() {
            Some(t) => t.list_all().await,
            None => self.fallback.list_all().await,
        }
    }

    /// List the `limit` most recent move events; override else HTTP fallback.
    async fn list_recent(&self, limit: u32) -> std::result::Result<Vec<MoveEvent>, Error> {
        match Self::pick() {
            Some(t) => t.list_recent(limit).await,
            None => self.fallback.list_recent(limit).await,
        }
    }

    /// List move events for one folder; override else HTTP fallback.
    async fn list_for_folder(&self, folder_id: Uuid) -> std::result::Result<MoveLog, Error> {
        match Self::pick() {
            Some(t) => t.list_for_folder(folder_id).await,
            None => self.fallback.list_for_folder(folder_id).await,
        }
    }

    /// List move events for one patient; override else HTTP fallback.
    async fn list_for_patient(&self, patient_id: Uuid) -> std::result::Result<MoveLog, Error> {
        match Self::pick() {
            Some(t) => t.list_for_patient(patient_id).await,
            None => self.fallback.list_for_patient(patient_id).await,
        }
    }
}

/// Layer the Main Event Service client onto `router` as an Axum
/// `Extension`, reading `MAIN_EVENT_SERVICE_BASE_URL` (default
/// `http://localhost:5155`).
pub fn install(router: Router) -> Router {
    let base_url = std::env::var("MAIN_EVENT_SERVICE_BASE_URL")
        .unwrap_or_else(|_| "http://localhost:5155".to_string());
    let client: Arc<dyn Client> = Arc::new(RoutingClient {
        fallback: HttpClient::new(base_url),
    });
    router.layer(axum::Extension(client))
}
