//! HTTP implementation of the Main Event Service [`Client`].
//!
//! Talks to `event-service-with-axum`'s `/api/events` endpoints, using `snake_case` `EventType::Generic` / `EventStatus::Scheduled`
//! / `EventAttendanceMode::Offline` enums, the `"event_type=FolderMove"`
//! marker keyword, and per-move unique `TRANSACTIONID` + `url` (`CF-X1`).

use std::collections::HashSet;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{Client, Error, MoveEvent, MoveLog, RecordMove};

/// Upstream enum wire tokens for `event-service-with-axum`.
const EVENT_TYPE_WIRE: &str = "generic";
const EVENT_STATUS_WIRE: &str = "scheduled";
const EVENT_ATTENDANCE_WIRE: &str = "offline";

/// Keyword marker distinguishing folder-move events among `generic` events.
const LEGACY_EVENT_TYPE: &str = "FolderMove";
const KEY_EVENT_TYPE_MARKER: &str = "event_type=FolderMove";
/// Identifier system URI for unique move transaction IDs.
const MOVE_ID_SYSTEM: &str = "https://main-x-service.nhs.uk/ids/folder-move";
/// `event-service`'s collection: create, and the newest-first listing.
const EVENTS_PATH: &str = "/api/events";
/// Its largest page.
const PAGE_SIZE: usize = 500;
/// Most moves one query returns before reporting truncation.
const MAX_MOVES: usize = 500;
/// Most pages one query reads, however few of their events are moves.
const MAX_PAGES: usize = 4;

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

    /// The newest moves carrying `keyword`, at most `max_results`, read from
    /// `event-service`'s chronological listing.
    async fn newest_moves(&self, keyword: &str, max_results: usize) -> Result<MoveLog, Error> {
        let mut collected: Vec<MoveEvent> = Vec::new();
        let mut seen = HashSet::new();
        let mut request = (max_results > 0).then(|| {
            self.http.get(self.url(EVENTS_PATH)).query(&[
                ("keyword", keyword.to_string()),
                ("limit", PAGE_SIZE.min(max_results).to_string()),
            ])
        });
        let mut pages = 0;
        let mut more = false;

        while let Some(next) = request.take() {
            let response = next
                .send()
                .await
                .map_err(|e| Error::Transport(e.to_string()))?;
            if !response.status().is_success() {
                return Err(Error::Transport(format!(
                    "listing returned HTTP {}",
                    response.status()
                )));
            }
            let link = response
                .headers()
                .get(reqwest::header::LINK)
                .map(|value| {
                    value
                        .to_str()
                        .ok()
                        .and_then(next_page)
                        .map(str::to_string)
                        .ok_or_else(|| Error::BadResponse("unusable next link".into()))
                })
                .transpose()?;
            let events: Vec<EventDto> = response
                .json()
                .await
                .map_err(|e| Error::BadResponse(e.to_string()))?;
            // A row added between pages can repeat one; it is kept once.
            collected.extend(
                events
                    .into_iter()
                    .filter_map(EventDto::into_move_event)
                    .filter(|m| seen.insert(m.id)),
            );
            pages += 1;
            more = link.is_some();
            if let Some(link) = link
                && collected.len() < max_results
                && pages < MAX_PAGES
            {
                request = Some(self.http.get(self.url(&link)));
            }
        }

        collected.sort_by_key(|e| std::cmp::Reverse(e.moved_at));
        let truncated = more || collected.len() > max_results;
        collected.truncate(max_results);
        if truncated {
            tracing::warn!(read = collected.len(), "move history truncated");
        }
        Ok(MoveLog {
            moves: collected,
            truncated,
        })
    }
}

/// The path and query of a `Link: rel="next"` into the event listing. Nothing
/// else is followed, so a response cannot send the client to another host.
fn next_page(link: &str) -> Option<&str> {
    let (target, rel) = link.trim().strip_prefix('<')?.split_once('>')?;
    (rel.contains("rel=\"next\"") && target.starts_with("/api/events?")).then_some(target)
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

    async fn find(&self, id: Uuid) -> Result<Option<MoveEvent>, Error> {
        let response = self
            .http
            .get(self.url(&format!("/api/events/{id}")))
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(Error::Transport(format!(
                "fetch returned HTTP {}",
                response.status()
            )));
        }
        let body: EventDto = response
            .json()
            .await
            .map_err(|e| Error::BadResponse(e.to_string()))?;
        Ok(body.into_move_event())
    }

    async fn list_all(&self) -> Result<MoveLog, Error> {
        self.newest_moves(KEY_EVENT_TYPE_MARKER, MAX_MOVES).await
    }

    async fn list_recent(&self, limit: u32) -> Result<Vec<MoveEvent>, Error> {
        Ok(self
            .newest_moves(KEY_EVENT_TYPE_MARKER, limit as usize)
            .await?
            .moves)
    }

    async fn list_for_folder(&self, folder_id: Uuid) -> Result<MoveLog, Error> {
        self.newest_moves(&format!("{KEY_FOLDER_ID}{folder_id}"), MAX_MOVES)
            .await
    }

    async fn list_for_patient(&self, patient_id: Uuid) -> Result<MoveLog, Error> {
        self.newest_moves(&format!("{KEY_PATIENT_ID}{patient_id}"), MAX_MOVES)
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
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

    async fn mock_list(
        State(state): State<MockState>,
        Query(params): Query<HashMap<String, String>>,
    ) -> (HeaderMap, Json<Vec<EventDto>>) {
        let keyword = params.get("keyword").expect("a keyword filter");
        let limit: usize = params.get("limit").unwrap().parse().unwrap();
        assert!(limit <= 500, "event-service refuses a larger page");
        let offset: usize = params.get("cursor").map_or(0, |v| v.parse().unwrap());

        let mut matching: Vec<EventDto> = state
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.keywords.contains(keyword))
            .cloned()
            .collect();
        matching.sort_by_key(|e| std::cmp::Reverse(e.start_date));
        let mut headers = HeaderMap::new();
        if matching.len() > offset + limit {
            let link = format!(
                "</api/events?keyword={}&limit={limit}&cursor={}>; rel=\"next\"",
                keyword.replace('=', "%3D"),
                offset + limit
            );
            headers.insert(axum::http::header::LINK, link.parse().unwrap());
        }
        // Like the live service, a row deleted mid-read shortens its page.
        let page = matching
            .into_iter()
            .skip(offset)
            .take(limit)
            .filter(|e| e.name != "deleted")
            .collect();
        (headers, Json(page))
    }

    async fn mock_get(
        State(state): State<MockState>,
        Path(id): Path<Uuid>,
    ) -> Result<Json<EventDto>, StatusCode> {
        let all = state.events.lock().unwrap();
        all.iter()
            .find(|e| e.id == id)
            .cloned()
            .map(Json)
            .ok_or(StatusCode::NOT_FOUND)
    }

    fn move_dto(name: &str, folder_id: Uuid, minute: i64) -> EventDto {
        EventDto {
            id: Uuid::new_v4(),
            name: name.to_string(),
            description: None,
            event_type: None,
            start_date: Some(DateTime::from_timestamp(minute * 60, 0).unwrap()),
            keywords: vec![
                KEY_EVENT_TYPE_MARKER.to_string(),
                format!("{KEY_FOLDER_ID}{folder_id}"),
            ],
        }
    }

    async fn serve(events: Vec<EventDto>) -> HttpClient {
        let state = MockState {
            events: Arc::new(Mutex::new(events)),
        };
        let app = Router::new()
            .route("/api/events/{id}", get(mock_get))
            .route("/api/events", get(mock_list))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        HttpClient::new(format!("http://{addr}"))
    }

    #[tokio::test]
    async fn history_past_the_cap_keeps_the_newest_and_says_so() {
        let folder = Uuid::new_v4();
        // Stored oldest first: the newest are the ones a cap would lose.
        let events: Vec<_> = (0..501).map(|n| move_dto("notes", folder, n)).collect();
        let (oldest, newest) = (events[0].id, events[500].id);
        let client = serve(events).await;

        for log in [
            client.list_all().await.unwrap(),
            client.list_for_folder(folder).await.unwrap(),
        ] {
            assert_eq!(log.moves.len(), 500);
            assert!(log.truncated);
            assert_eq!(log.moves[0].id, newest);
            assert!(log.moves.iter().all(|m| m.id != oldest));
        }
        assert_eq!(client.list_recent(1).await.unwrap()[0].id, newest);
        assert_eq!(client.find(oldest).await.unwrap().unwrap().id, oldest);
        assert!(client.find(Uuid::new_v4()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_short_page_does_not_end_the_walk() {
        let folder = Uuid::new_v4();
        let events: Vec<_> = (0..650)
            .map(|n| move_dto(if n == 600 { "deleted" } else { "notes" }, folder, n))
            .collect();
        let client = serve(events).await;

        let log = client.list_for_folder(folder).await.unwrap();

        assert_eq!(log.moves.len(), 500);
        assert_eq!(log.moves[499].moved_at.timestamp(), 149 * 60);
        assert!(log.truncated);
    }

    #[tokio::test]
    async fn only_the_listing_of_the_configured_service_is_followed() {
        assert_eq!(
            next_page(r#"</api/events?cursor=a>; rel="next""#),
            Some("/api/events?cursor=a")
        );
        for link in [
            r#"<https://elsewhere.example/api/events?cursor=a>; rel="next""#,
            r#"</api/audit/recent>; rel="next""#,
            r#"</api/events?cursor=a>; rel="prev""#,
        ] {
            assert_eq!(next_page(link), None, "{link}");
        }
    }

    #[tokio::test]
    async fn http_client_uses_snake_case_enums_and_marker_keyword() {
        let app = Router::new()
            .route("/api/events", post(mock_create).get(mock_list))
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

        assert_eq!(client.list_all().await.unwrap().moves.len(), 1);
        assert_eq!(client.list_recent(5).await.unwrap().len(), 1);
        let folder_log = client.list_for_folder(folder_id).await.unwrap();
        assert_eq!(folder_log.moves.len(), 1);
        let patient_log = client.list_for_patient(patient_id).await.unwrap();
        assert_eq!(patient_log.moves.len(), 1);

        server.abort();
    }
}
