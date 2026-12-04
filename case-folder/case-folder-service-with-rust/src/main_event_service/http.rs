//! HTTP implementation of the Main Event Service [`Client`].
//!
//! Talks to `event-service-with-axum`'s `/api/events` and `/api/events/search`
//! endpoints using `snake_case` `EventType::Generic` / `EventStatus::Scheduled`
//! / `EventAttendanceMode::Offline` enums, the `"event_type=FolderMove"`
//! marker keyword, and per-move unique `TRANSACTIONID` + `url` (`CF-X1`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{Client, Error, MoveEvent, RecordMove};

/// Upstream enum wire tokens for `event-service-with-axum`.
const EVENT_TYPE_WIRE: &str = "generic";
const EVENT_STATUS_WIRE: &str = "scheduled";
const EVENT_ATTENDANCE_WIRE: &str = "offline";

/// Keyword marker distinguishing folder-move events among `generic` events.
const LEGACY_EVENT_TYPE: &str = "FolderMove";
const KEY_EVENT_TYPE_MARKER: &str = "event_type=FolderMove";
/// Identifier system URI for unique move transaction IDs.
const MOVE_ID_SYSTEM: &str = "https://main-x-service.nhs.uk/ids/folder-move";
/// Max page size enforced by `event-service`'s `GET /api/events/search`.
const SEARCH_PAGE_SIZE: usize = 100;

/// Keyword prefixes packed into `Event.keywords`.
const KEY_FOLDER_ID: &str = "folder_id=";
const KEY_PATIENT_ID: &str = "patient_id=";
const KEY_NHS: &str = "nhs_number=";
const KEY_PATIENT_NAME: &str = "patient_name=";
const KEY_FROM_CABINET_ID: &str = "from_cabinet_id=";
const KEY_TO_CABINET_ID: &str = "to_cabinet_id=";
const KEY_FROM_CABINET_LABEL: &str = "from_cabinet_label=";
const KEY_TO_CABINET_LABEL: &str = "to_cabinet_label=";
const KEY_WORKER_ID: &str = "worker_id=";
const KEY_MOVED_BY: &str = "moved_by=";
const KEY_WORKER_ROLE: &str = "worker_role=";

/// Envelope returned by `GET /api/events/search` (`events` in live `event-service`).
#[derive(Debug, Deserialize, Default)]
struct SearchEnvelope {
    #[serde(default, alias = "results")]
    events: Vec<EventDto>,
}

/// Wire projection of an upstream `Event` record.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EventDto {
    id: Uuid,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    event_type: Option<serde_json::Value>,
    #[serde(default)]
    start_date: Option<DateTime<Utc>>,
    #[serde(default)]
    keywords: Vec<String>,
}

fn is_folder_move(dto: &EventDto) -> bool {
    if dto.keywords.iter().any(|k| k == KEY_EVENT_TYPE_MARKER) {
        return true;
    }
    match dto.event_type.as_ref() {
        Some(serde_json::Value::String(s)) => s == LEGACY_EVENT_TYPE,
        Some(serde_json::Value::Object(map)) => map
            .get("Other")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s == LEGACY_EVENT_TYPE),
        _ => false,
    }
}

impl EventDto {
    fn into_move_event(self) -> Option<MoveEvent> {
        if !is_folder_move(&self) {
            return None;
        }
        let moved_at = self.start_date.unwrap_or_else(Utc::now);
        let mut folder_id: Option<Uuid> = None;
        let mut patient_id: Option<Uuid> = None;
        let mut nhs_number = String::new();
        let mut patient_name = String::new();
        let mut from_cabinet_id: Option<Uuid> = None;
        let mut to_cabinet_id: Option<Uuid> = None;
        let mut from_cabinet_label = String::new();
        let mut to_cabinet_label = String::new();
        let mut worker_id: Option<Uuid> = None;
        let mut moved_by = String::new();
        let mut worker_role: Option<String> = None;
        for kw in &self.keywords {
            if let Some(v) = kw.strip_prefix(KEY_FOLDER_ID) {
                folder_id = Uuid::parse_str(v).ok();
            } else if let Some(v) = kw.strip_prefix(KEY_PATIENT_ID) {
                patient_id = Uuid::parse_str(v).ok();
            } else if let Some(v) = kw.strip_prefix(KEY_NHS) {
                nhs_number = v.to_string();
            } else if let Some(v) = kw.strip_prefix(KEY_PATIENT_NAME) {
                patient_name = v.to_string();
            } else if let Some(v) = kw.strip_prefix(KEY_FROM_CABINET_ID) {
                from_cabinet_id = Uuid::parse_str(v).ok();
            } else if let Some(v) = kw.strip_prefix(KEY_TO_CABINET_ID) {
                to_cabinet_id = Uuid::parse_str(v).ok();
            } else if let Some(v) = kw.strip_prefix(KEY_FROM_CABINET_LABEL) {
                from_cabinet_label = v.to_string();
            } else if let Some(v) = kw.strip_prefix(KEY_TO_CABINET_LABEL) {
                to_cabinet_label = v.to_string();
            } else if let Some(v) = kw.strip_prefix(KEY_WORKER_ID) {
                worker_id = Uuid::parse_str(v).ok();
            } else if let Some(v) = kw.strip_prefix(KEY_MOVED_BY) {
                moved_by = v.to_string();
            } else if let Some(v) = kw.strip_prefix(KEY_WORKER_ROLE) {
                worker_role = Some(v.to_string());
            }
        }
        Some(MoveEvent {
            id: self.id,
            folder_id: folder_id.unwrap_or_else(Uuid::nil),
            patient_id: patient_id.unwrap_or_else(Uuid::nil),
            nhs_number,
            patient_name,
            folder_title: self.name,
            from_cabinet_id,
            to_cabinet_id,
            from_cabinet_label,
            to_cabinet_label,
            worker_id,
            moved_by,
            worker_role_snapshot: worker_role,
            moved_at,
            reason: self.description,
        })
    }
}

fn build_keywords(input: &RecordMove) -> Vec<String> {
    let mut out = vec![
        KEY_EVENT_TYPE_MARKER.to_string(),
        format!("{KEY_FOLDER_ID}{}", input.folder_id),
        format!("{KEY_PATIENT_ID}{}", input.patient_id),
        format!("{KEY_NHS}{}", input.nhs_number),
        format!("{KEY_PATIENT_NAME}{}", input.patient_name),
        format!("{KEY_FROM_CABINET_LABEL}{}", input.from_cabinet_label),
        format!("{KEY_TO_CABINET_LABEL}{}", input.to_cabinet_label),
        format!("{KEY_MOVED_BY}{}", input.moved_by),
    ];
    if let Some(id) = input.from_cabinet_id {
        out.push(format!("{KEY_FROM_CABINET_ID}{id}"));
    }
    if let Some(id) = input.to_cabinet_id {
        out.push(format!("{KEY_TO_CABINET_ID}{id}"));
    }
    if let Some(id) = input.worker_id {
        out.push(format!("{KEY_WORKER_ID}{id}"));
    }
    if let Some(role) = &input.worker_role_snapshot {
        out.push(format!("{KEY_WORKER_ROLE}{role}"));
    }
    out
}

/// REST [`Client`] for the Main Event Service.
#[derive(Clone)]
pub struct HttpClient {
    base_url: String,
    http: reqwest::Client,
}

impl HttpClient {
    /// Builds a client for `event-service` at `base_url`.
    ///
    /// # Panics
    ///
    /// Panics if the underlying `reqwest` client cannot be constructed.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http: crate::tls::client_builder()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .expect("build reqwest client"),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    async fn search_paginated(&self, q: &str, max_results: usize) -> Result<Vec<MoveEvent>, Error> {
        if max_results == 0 {
            return Ok(Vec::new());
        }
        let mut collected = Vec::new();
        let mut offset = 0usize;

        while collected.len() < max_results {
            let page_limit = SEARCH_PAGE_SIZE.min(max_results - collected.len());
            let query = [
                ("q", q.to_string()),
                ("event_type", EVENT_TYPE_WIRE.to_string()),
                ("limit", page_limit.to_string()),
                ("offset", offset.to_string()),
            ];
            let response = self
                .http
                .get(self.url("/api/events/search"))
                .query(&query)
                .send()
                .await
                .map_err(|e| Error::Transport(e.to_string()))?;
            if !response.status().is_success() {
                return Err(Error::Transport(format!(
                    "search returned HTTP {}",
                    response.status()
                )));
            }
            let body: SearchEnvelope = response
                .json()
                .await
                .map_err(|e| Error::BadResponse(e.to_string()))?;
            let raw_count = body.events.len();
            collected.extend(
                body.events
                    .into_iter()
                    .filter_map(EventDto::into_move_event),
            );
            if raw_count < page_limit {
                break;
            }
            offset = offset.saturating_add(raw_count);
        }

        collected.sort_by_key(|e| std::cmp::Reverse(e.moved_at));
        Ok(collected)
    }
}

#[async_trait]
impl Client for HttpClient {
    async fn record(&self, input: RecordMove) -> Result<MoveEvent, Error> {
        let now = Utc::now();
        let event_id = Uuid::new_v4();
        let payload = json!({
            "id": event_id,
            "name": input.folder_title,
            "description": input.reason,
            "url": format!("https://main-x-service.nhs.uk/moves/{event_id}"),
            "event_type": EVENT_TYPE_WIRE,
            "start_date": now,
            "event_status": EVENT_STATUS_WIRE,
            "event_attendance_mode": EVENT_ATTENDANCE_WIRE,
            "keywords": build_keywords(&input),
            "identifiers": [
                {
                    "identifier_type": "TRANSACTIONID",
                    "system": MOVE_ID_SYSTEM,
                    "value": event_id.to_string(),
                }
            ],
            "active": true,
        });
        let response = self
            .http
            .post(self.url("/api/events"))
            .json(&payload)
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Transport(format!(
                "record returned non-success: {body}"
            )));
        }
        let body: EventDto = response
            .json()
            .await
            .map_err(|e| Error::BadResponse(e.to_string()))?;
        EventDto::into_move_event(body)
            .ok_or_else(|| Error::BadResponse("record returned a record it cannot use".into()))
    }

    async fn list_all(&self) -> Result<Vec<MoveEvent>, Error> {
        self.search_paginated(LEGACY_EVENT_TYPE, 500).await
    }

    async fn list_recent(&self, limit: u32) -> Result<Vec<MoveEvent>, Error> {
        self.search_paginated(LEGACY_EVENT_TYPE, limit as usize)
            .await
    }

    async fn list_for_folder(&self, folder_id: Uuid) -> Result<Vec<MoveEvent>, Error> {
        let mut moves = self
            .search_paginated(&format!("\"{folder_id}\""), 500)
            .await?;
        moves.retain(|m| m.folder_id == folder_id);
        Ok(moves)
    }

    async fn list_for_patient(&self, patient_id: Uuid) -> Result<Vec<MoveEvent>, Error> {
        let mut moves = self
            .search_paginated(&format!("\"{patient_id}\""), 500)
            .await?;
        moves.retain(|m| m.patient_id == patient_id);
        Ok(moves)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::extract::{Query, State};
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::{Json, Router};

    use super::*;

    #[derive(Clone, Default)]
    struct MockState {
        events: Arc<Mutex<Vec<EventDto>>>,
    }

    async fn mock_create(
        State(state): State<MockState>,
        Json(val): Json<serde_json::Value>,
    ) -> (StatusCode, Json<EventDto>) {
        // Assert snake_case closed enums matching event-service-with-axum.
        assert_eq!(val["event_type"], "generic");
        assert_eq!(val["event_status"], "scheduled");
        assert_eq!(val["event_attendance_mode"], "offline");
        assert!(val["end_date"].is_null());
        assert_eq!(val["identifiers"][0]["identifier_type"], "TRANSACTIONID");

        let dto: EventDto = serde_json::from_value(val).unwrap();
        state.events.lock().unwrap().push(dto.clone());
        (StatusCode::CREATED, Json(dto))
    }

    async fn mock_search(
        State(state): State<MockState>,
        Query(params): Query<HashMap<String, String>>,
    ) -> Json<serde_json::Value> {
        let q = params.get("q").map_or("", String::as_str).trim_matches('"');
        assert_eq!(
            params.get("event_type").map(String::as_str),
            Some("generic")
        );
        let limit: usize = params
            .get("limit")
            .and_then(|v| v.parse().ok())
            .unwrap_or(10)
            .min(100);
        let offset: usize = params
            .get("offset")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);

        let all = state.events.lock().unwrap();
        let filtered: Vec<EventDto> = all
            .iter()
            .filter(|e| e.name.contains(q) || e.keywords.iter().any(|k| k.contains(q)))
            .skip(offset)
            .take(limit)
            .cloned()
            .collect();
        let total = filtered.len();
        Json(json!({ "events": filtered, "total": total }))
    }

    #[tokio::test]
    async fn http_client_uses_snake_case_enums_and_marker_keyword() {
        let app = Router::new()
            .route("/api/events", post(mock_create))
            .route("/api/events/search", get(mock_search))
            .with_state(MockState::default());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });

        let client = HttpClient::new(format!("http://{addr}"));
        let folder_id = Uuid::new_v4();
        let patient_id = Uuid::new_v4();

        let recorded = client
            .record(RecordMove {
                folder_id,
                patient_id,
                nhs_number: "943 476 5919".to_string(),
                patient_name: "Jane Doe".to_string(),
                folder_title: "Surgical Notes".to_string(),
                from_cabinet_id: None,
                to_cabinet_id: Some(Uuid::new_v4()),
                from_cabinet_label: "Transit".to_string(),
                to_cabinet_label: "Cab 1".to_string(),
                worker_id: None,
                moved_by: "Sam Porter".to_string(),
                worker_role_snapshot: Some("porter".to_string()),
                reason: Some("Clinic prep".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(recorded.folder_id, folder_id);
        assert_eq!(recorded.patient_id, patient_id);

        assert_eq!(client.list_all().await.unwrap().len(), 1);
        assert_eq!(client.list_recent(5).await.unwrap().len(), 1);
        assert_eq!(client.list_for_folder(folder_id).await.unwrap().len(), 1);
        assert_eq!(client.list_for_patient(patient_id).await.unwrap().len(), 1);

        server.abort();
    }
}
