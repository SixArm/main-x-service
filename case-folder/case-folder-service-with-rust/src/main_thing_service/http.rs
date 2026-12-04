//! HTTP implementation of the Main Thing Service [`Client`].
//!
//! Talks to `thing-service-with-axum`'s live REST endpoints (`POST /api/things`,
//! `GET /api/things`, `GET /api/things/search`, `GET /api/things/{id}`,
//! `PUT /api/things/{id}`). See [mod@super] for the wire mapping (`CF-X1`).

use std::collections::HashSet;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{Client, Error, Folder, NewFolder, NewVolume, Volume};

/// Tag prefix for the owning patient's UUID (`"patient_id=<uuid>"`).
const KEY_PATIENT_ID: &str = "patient_id=";
/// Tag prefix for the patient-name snapshot.
const KEY_PATIENT_NAME: &str = "patient_name=";
/// Tag prefix for the cabinet UUID (`"cabinet_id=<uuid>"`).
const KEY_CABINET_ID: &str = "cabinet_id=";
/// Tag prefix for the cabinet path snapshot.
const KEY_CABINET_PATH: &str = "cabinet_path=";
/// Tag prefix for the owning volume's UUID.
const KEY_VOLUME_ID: &str = "volume_id=";
/// Tag prefix for the owning volume's title snapshot.
const KEY_VOLUME_TITLE: &str = "volume_title=";
/// NHS Number `property_id` registered in `Thing.identifiers`.
const NHS_PROPERTY_ID: &str = "nhs-number";

/// Canonical `schema.org/additionalType` URL identifying a case-file folder `Thing`.
pub const CASE_FILE_TYPE_URL: &str = "https://main-x-service.nhs.uk/types/case-file";
/// Canonical `schema.org/additionalType` URL identifying a case-file volume `Thing`.
pub const VOLUME_TYPE_URL: &str = "https://main-x-service.nhs.uk/types/volume";

/// Legacy mock tokens accepted read-only for transition safety.
const LEGACY_CASE_FILE_TYPE: &str = "CaseFile";
const LEGACY_VOLUME_TYPE: &str = "Volume";

/// Upper bound on paginated `/api/things` walks (20 pages x 500 = 10,000 rows).
const MAX_LIST_PAGES: usize = 20;
/// Page size requested from `GET /api/things` (service max is 500).
const LIST_PAGE_LIMIT: &str = "500";

/// Envelope returned by `GET /api/things` and `GET /api/things/search`.
/// Accepts both `thing-service`'s `results` key and legacy `things` key.
#[derive(Debug, Deserialize, Default)]
struct SearchEnvelope {
    #[serde(default, alias = "results")]
    things: Vec<ThingDto>,
}

/// Wire shape of an upstream `thing-service` `Thing` record.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ThingDto {
    id: Uuid,
    name: String,
    #[serde(default)]
    alternate_names: Vec<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    disambiguating_description: Option<String>,
    #[serde(default)]
    additional_type: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    identifiers: Vec<IdentifierDto>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    main_entity_of_page: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    same_as: Vec<String>,
    #[serde(default)]
    subject_of: Option<String>,
    #[serde(default)]
    potential_action: Option<String>,
    #[serde(default)]
    is_deleted: bool,
    #[serde(default)]
    deleted_at: Option<DateTime<Utc>>,
    #[serde(default = "Utc::now")]
    created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    updated_at: DateTime<Utc>,

    // Legacy optional read-only fields accepted from older test fixtures,
    // never serialized onto `POST` / `PUT` bodies sent to `thing-service`.
    #[serde(default, skip_serializing)]
    thing_type: Option<serde_json::Value>,
    #[serde(default, skip_serializing)]
    contained_in_thing: Option<Uuid>,
    #[serde(default, skip_serializing)]
    keywords: Vec<String>,
}

/// Wire shape of a single `ThingIdentifier`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct IdentifierDto {
    property_id: serde_json::Value,
    value: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Default)]
struct ParsedThingTags {
    patient_id: Option<Uuid>,
    patient_name: Option<String>,
    cabinet_id: Option<Uuid>,
    cabinet_path: Option<String>,
    volume_id: Option<Uuid>,
    volume_title: Option<String>,
}

impl ThingDto {
    fn tag_slice(&self) -> &[String] {
        if self.alternate_names.is_empty() {
            &self.keywords
        } else {
            &self.alternate_names
        }
    }

    fn nhs_number(&self) -> String {
        self.identifiers
            .iter()
            .find(|i| identifier_is_nhs_number(&i.property_id))
            .map_or_default(|i| i.value.clone())
    }

    fn into_folder(self) -> Option<Folder> {
        if !is_case_file(&self) {
            return None;
        }
        let tags = parse_thing_tags(self.tag_slice());
        let nhs_number = self.nhs_number();
        Some(Folder {
            id: self.id,
            title: self.name,
            patient_id: tags.patient_id.unwrap_or_else(Uuid::nil),
            nhs_number_snapshot: nhs_number,
            patient_name_snapshot: tags.patient_name.unwrap_or_default(),
            cabinet_id: tags.cabinet_id.or(self.contained_in_thing),
            cabinet_path_snapshot: tags.cabinet_path,
            notes: self.description,
            volume_id: tags.volume_id,
            volume_title_snapshot: tags.volume_title,
        })
    }

    fn into_volume(self) -> Option<Volume> {
        if !is_volume(&self) {
            return None;
        }
        let tags = parse_thing_tags(self.tag_slice());
        let nhs_number = self.nhs_number();
        Some(Volume {
            id: self.id,
            title: self.name,
            patient_id: tags.patient_id.unwrap_or_else(Uuid::nil),
            nhs_number_snapshot: nhs_number,
            patient_name_snapshot: tags.patient_name.unwrap_or_default(),
            cabinet_id: tags.cabinet_id.or(self.contained_in_thing),
            cabinet_path_snapshot: tags.cabinet_path,
        })
    }
}

fn parse_thing_tags(tags: &[String]) -> ParsedThingTags {
    let mut parsed = ParsedThingTags::default();
    for tag in tags {
        if let Some(v) = tag.strip_prefix(KEY_PATIENT_ID) {
            parsed.patient_id = Uuid::parse_str(v).ok();
        } else if let Some(v) = tag.strip_prefix(KEY_PATIENT_NAME) {
            parsed.patient_name = Some(v.to_string());
        } else if let Some(v) = tag.strip_prefix(KEY_CABINET_ID) {
            parsed.cabinet_id = Uuid::parse_str(v).ok();
        } else if let Some(v) = tag.strip_prefix(KEY_CABINET_PATH) {
            parsed.cabinet_path = Some(v.to_string());
        } else if let Some(v) = tag.strip_prefix(KEY_VOLUME_ID) {
            parsed.volume_id = Uuid::parse_str(v).ok();
        } else if let Some(v) = tag.strip_prefix(KEY_VOLUME_TITLE) {
            parsed.volume_title = Some(v.to_string());
        }
    }
    parsed
}

fn replace_key(tags: &mut Vec<String>, prefix: &str, value: Option<String>) {
    tags.retain(|t| !t.starts_with(prefix));
    if let Some(v) = value
        && !v.trim().is_empty()
    {
        tags.push(format!("{prefix}{v}"));
    }
}

fn is_legacy_type(value: Option<&serde_json::Value>, target: &str) -> bool {
    match value {
        Some(serde_json::Value::String(s)) => s == target,
        Some(serde_json::Value::Object(map)) => map
            .get("Other")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s == target),
        _ => false,
    }
}

fn is_case_file(dto: &ThingDto) -> bool {
    dto.additional_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case(CASE_FILE_TYPE_URL))
        || is_legacy_type(dto.thing_type.as_ref(), LEGACY_CASE_FILE_TYPE)
}

fn is_volume(dto: &ThingDto) -> bool {
    dto.additional_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case(VOLUME_TYPE_URL))
        || is_legacy_type(dto.thing_type.as_ref(), LEGACY_VOLUME_TYPE)
}

fn identifier_is_nhs_number(property_id: &serde_json::Value) -> bool {
    match property_id {
        serde_json::Value::Object(map) => map
            .get("Custom")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s == NHS_PROPERTY_ID),
        serde_json::Value::String(s) => s == NHS_PROPERTY_ID,
        _ => false,
    }
}

fn nhs_identifiers(nhs_number_snapshot: &str) -> Vec<serde_json::Value> {
    let trimmed = nhs_number_snapshot.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    vec![json!({
        "property_id": { "Custom": NHS_PROPERTY_ID },
        "value": trimmed,
        "name": "NHS Number",
        "url": "https://fhir.nhs.uk/Id/nhs-number",
    })]
}

fn build_tags(input: &NewFolder) -> Vec<String> {
    let mut out = vec![
        format!("{KEY_PATIENT_ID}{}", input.patient_id),
        format!("{KEY_PATIENT_NAME}{}", input.patient_name_snapshot),
    ];
    if let Some(id) = input.cabinet_id {
        out.push(format!("{KEY_CABINET_ID}{id}"));
    }
    if let Some(p) = &input.cabinet_path_snapshot {
        out.push(format!("{KEY_CABINET_PATH}{p}"));
    }
    if let Some(v) = &input.volume_id {
        out.push(format!("{KEY_VOLUME_ID}{v}"));
    }
    if let Some(t) = &input.volume_title_snapshot {
        out.push(format!("{KEY_VOLUME_TITLE}{t}"));
    }
    out
}

fn build_volume_payload(id: Uuid, input: &NewVolume) -> serde_json::Value {
    let mut tags = vec![
        format!("{KEY_PATIENT_ID}{}", input.patient_id),
        format!("{KEY_PATIENT_NAME}{}", input.patient_name_snapshot),
    ];
    if let Some(c) = input.cabinet_id {
        tags.push(format!("{KEY_CABINET_ID}{c}"));
    }
    if let Some(p) = &input.cabinet_path_snapshot {
        tags.push(format!("{KEY_CABINET_PATH}{p}"));
    }
    json!({
        "id": id,
        "name": input.title,
        "additional_type": VOLUME_TYPE_URL,
        "alternate_names": tags,
        "identifiers": nhs_identifiers(&input.nhs_number_snapshot),
    })
}

fn build_payload(id: Uuid, input: &NewFolder) -> serde_json::Value {
    json!({
        "id": id,
        "name": input.title,
        "description": input.notes,
        "additional_type": CASE_FILE_TYPE_URL,
        "alternate_names": build_tags(input),
        "identifiers": nhs_identifiers(&input.nhs_number_snapshot),
    })
}

/// Extract the next-page URL/path from an RFC 8288 `Link` header containing `rel="next"`.
fn parse_next_link(header_val: &str) -> Option<String> {
    for part in header_val.split(',') {
        let trimmed = part.trim();
        let Some(rest) = trimmed.strip_prefix('<') else {
            continue;
        };
        let Some((target, params)) = rest.split_once('>') else {
            continue;
        };
        let is_next = params.split(';').any(|p| {
            let p = p.trim();
            p.eq_ignore_ascii_case("rel=\"next\"") || p.eq_ignore_ascii_case("rel=next")
        });
        if is_next && !target.trim().is_empty() {
            return Some(target.trim().to_string());
        }
    }
    None
}

/// REST [`Client`] for the Main Thing Service.
#[derive(Clone)]
pub struct HttpClient {
    base_url: String,
    http: reqwest::Client,
}

impl HttpClient {
    /// Builds a client for `thing-service` at `base_url`.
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
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else if path.starts_with('/') {
            format!("{}{}", self.base_url, path)
        } else {
            format!("{}/{}", self.base_url, path)
        }
    }

    async fn search_raw(&self, q: &[(&str, String)]) -> Result<Vec<Folder>, Error> {
        let response = self
            .http
            .get(self.url("/api/things/search"))
            .query(q)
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
        Ok(body
            .things
            .into_iter()
            .filter_map(ThingDto::into_folder)
            .collect())
    }

    async fn list_all_things(&self) -> Result<Vec<ThingDto>, Error> {
        let mut collected = Vec::new();
        let mut seen = HashSet::new();
        let mut next_target = Some(self.url(&format!("/api/things?limit={LIST_PAGE_LIMIT}")));
        let mut pages = 0usize;

        while let Some(url) = next_target.take() {
            if pages >= MAX_LIST_PAGES {
                break;
            }
            pages += 1;

            let response = self
                .http
                .get(&url)
                .send()
                .await
                .map_err(|e| Error::Transport(e.to_string()))?;
            if !response.status().is_success() {
                return Err(Error::Transport(format!(
                    "list returned HTTP {}",
                    response.status()
                )));
            }
            let next_rel = response
                .headers()
                .get(reqwest::header::LINK)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_next_link)
                .map(|link| self.url(&link));

            let body: SearchEnvelope = response
                .json()
                .await
                .map_err(|e| Error::BadResponse(e.to_string()))?;
            for dto in body.things {
                if seen.insert(dto.id) {
                    collected.push(dto);
                }
            }
            next_target = next_rel;
        }
        Ok(collected)
    }

    async fn get_raw(&self, id: Uuid) -> Result<Option<ThingDto>, Error> {
        let response = self
            .http
            .get(self.url(&format!("/api/things/{id}")))
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(Error::Transport(format!(
                "get returned HTTP {}",
                response.status()
            )));
        }
        let body: ThingDto = response
            .json()
            .await
            .map_err(|e| Error::BadResponse(e.to_string()))?;
        Ok(Some(body))
    }

    async fn put_raw(&self, id: Uuid, thing: &ThingDto) -> Result<ThingDto, Error> {
        let response = self
            .http
            .put(self.url(&format!("/api/things/{id}")))
            .json(thing)
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            return Err(Error::Transport(format!(
                "update returned HTTP {status}: {text}"
            )));
        }
        response
            .json()
            .await
            .map_err(|e| Error::BadResponse(e.to_string()))
    }
}

#[async_trait]
impl Client for HttpClient {
    async fn search(&self, query: &str) -> Result<Vec<Folder>, Error> {
        if query.trim().is_empty() {
            let all = self.list_all_things().await?;
            return Ok(all.into_iter().filter_map(ThingDto::into_folder).collect());
        }
        let q = vec![("q", query.to_string()), ("limit", "100".to_string())];
        self.search_raw(&q).await
    }

    async fn find_by_id(&self, id: Uuid) -> Result<Option<Folder>, Error> {
        Ok(self.get_raw(id).await?.and_then(ThingDto::into_folder))
    }

    async fn list_for_patient(&self, patient_id: Uuid) -> Result<Vec<Folder>, Error> {
        let q = vec![
            ("q", format!("\"{patient_id}\"")),
            ("limit", "100".to_string()),
        ];
        let mut folders = self.search_raw(&q).await?;
        folders.retain(|f| f.patient_id == patient_id);
        Ok(folders)
    }

    async fn list_for_nhs_number(&self, nhs_number: &str) -> Result<Vec<Folder>, Error> {
        let q = vec![
            ("q", format!("\"{nhs_number}\"")),
            ("limit", "100".to_string()),
        ];
        let mut folders = self.search_raw(&q).await?;
        folders.retain(|f| f.nhs_number_snapshot == nhs_number);
        Ok(folders)
    }

    async fn create(&self, input: NewFolder) -> Result<Folder, Error> {
        let id = Uuid::new_v4();
        let payload = build_payload(id, &input);
        let response = self
            .http
            .post(self.url("/api/things"))
            .json(&payload)
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if response.status() == StatusCode::CONFLICT {
            return Err(Error::DuplicateTitle);
        }
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Transport(format!(
                "create returned non-success: {body}"
            )));
        }
        let body: ThingDto = response
            .json()
            .await
            .map_err(|e| Error::BadResponse(e.to_string()))?;
        ThingDto::into_folder(body)
            .ok_or_else(|| Error::BadResponse("create returned a record it cannot use".into()))
    }

    async fn update_cabinet(
        &self,
        id: Uuid,
        cabinet_id: Option<Uuid>,
        cabinet_path_snapshot: Option<String>,
    ) -> Result<Folder, Error> {
        let mut thing = self
            .get_raw(id)
            .await?
            .filter(is_case_file)
            .ok_or_else(|| Error::Transport(format!("folder '{id}' not found")))?;
        replace_key(
            &mut thing.alternate_names,
            KEY_CABINET_ID,
            cabinet_id.map(|c| c.to_string()),
        );
        replace_key(
            &mut thing.alternate_names,
            KEY_CABINET_PATH,
            cabinet_path_snapshot,
        );
        let updated = self.put_raw(id, &thing).await?;
        ThingDto::into_folder(updated)
            .ok_or_else(|| Error::BadResponse("update returned a record it cannot use".into()))
    }

    async fn create_volume(&self, input: NewVolume) -> Result<Volume, Error> {
        let id = Uuid::new_v4();
        let payload = build_volume_payload(id, &input);
        let response = self
            .http
            .post(self.url("/api/things"))
            .json(&payload)
            .send()
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        if response.status() == StatusCode::CONFLICT {
            return Err(Error::DuplicateTitle);
        }
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(Error::Transport(format!(
                "create volume returned non-success: {body}"
            )));
        }
        let body: ThingDto = response
            .json()
            .await
            .map_err(|e| Error::BadResponse(e.to_string()))?;
        ThingDto::into_volume(body).ok_or_else(|| {
            Error::BadResponse("create volume returned a record it cannot use".into())
        })
    }

    async fn find_volume_by_id(&self, id: Uuid) -> Result<Option<Volume>, Error> {
        Ok(self.get_raw(id).await?.and_then(ThingDto::into_volume))
    }

    async fn list_volumes(&self) -> Result<Vec<Volume>, Error> {
        let all = self.list_all_things().await?;
        Ok(all.into_iter().filter_map(ThingDto::into_volume).collect())
    }

    async fn rename_volume(&self, id: Uuid, title: String) -> Result<Volume, Error> {
        let mut thing = self
            .get_raw(id)
            .await?
            .filter(is_volume)
            .ok_or_else(|| Error::Transport(format!("volume '{id}' not found")))?;
        thing.name = title;
        let updated = self.put_raw(id, &thing).await?;
        ThingDto::into_volume(updated)
            .ok_or_else(|| Error::BadResponse("update returned a record it cannot use".into()))
    }

    async fn update_volume_cabinet(
        &self,
        id: Uuid,
        cabinet_id: Option<Uuid>,
        cabinet_path_snapshot: Option<String>,
    ) -> Result<Volume, Error> {
        let mut thing = self
            .get_raw(id)
            .await?
            .filter(is_volume)
            .ok_or_else(|| Error::Transport(format!("volume '{id}' not found")))?;
        replace_key(
            &mut thing.alternate_names,
            KEY_CABINET_ID,
            cabinet_id.map(|c| c.to_string()),
        );
        replace_key(
            &mut thing.alternate_names,
            KEY_CABINET_PATH,
            cabinet_path_snapshot,
        );
        let updated = self.put_raw(id, &thing).await?;
        ThingDto::into_volume(updated)
            .ok_or_else(|| Error::BadResponse("update returned a record it cannot use".into()))
    }

    async fn set_folder_volume(
        &self,
        folder_id: Uuid,
        volume_id: Option<Uuid>,
        volume_title_snapshot: Option<String>,
    ) -> Result<Folder, Error> {
        let mut thing = self
            .get_raw(folder_id)
            .await?
            .filter(is_case_file)
            .ok_or_else(|| Error::Transport(format!("folder '{folder_id}' not found")))?;
        replace_key(
            &mut thing.alternate_names,
            KEY_VOLUME_ID,
            volume_id.map(|v| v.to_string()),
        );
        replace_key(
            &mut thing.alternate_names,
            KEY_VOLUME_TITLE,
            volume_title_snapshot,
        );
        let updated = self.put_raw(folder_id, &thing).await?;
        ThingDto::into_folder(updated)
            .ok_or_else(|| Error::BadResponse("update returned a record it cannot use".into()))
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
        things: Arc<Mutex<HashMap<Uuid, ThingDto>>>,
    }

    async fn mock_create(
        State(state): State<MockState>,
        Json(dto): Json<ThingDto>,
    ) -> (StatusCode, Json<ThingDto>) {
        // Reject phantom pre-CF-X1 fields that live thing-service does not use.
        assert!(dto.thing_type.is_none());
        assert!(dto.contained_in_thing.is_none());
        assert_eq!(dto.keywords, Vec::<String>::new());
        state.things.lock().unwrap().insert(dto.id, dto.clone());
        (StatusCode::CREATED, Json(dto))
    }

    async fn mock_list(
        State(state): State<MockState>,
        Query(params): Query<HashMap<String, String>>,
    ) -> (HeaderMap, Json<serde_json::Value>) {
        let cursor_page = params.get("cursor").map(String::as_str);
        let mut all: Vec<ThingDto> = state.things.lock().unwrap().values().cloned().collect();
        all.sort_by_key(|t| t.id);

        let mut headers = HeaderMap::new();
        let page = if all.len() > 1 && cursor_page.is_none() {
            headers.insert(
                reqwest::header::LINK,
                "</api/things?cursor=page2>; rel=\"next\"".parse().unwrap(),
            );
            vec![all[0].clone()]
        } else if cursor_page == Some("page2") {
            all.into_iter().skip(1).collect()
        } else {
            all
        };

        (headers, Json(json!({ "results": page })))
    }

    async fn mock_search(
        State(state): State<MockState>,
        Query(params): Query<HashMap<String, String>>,
    ) -> Json<serde_json::Value> {
        let q = params.get("q").map_or("", String::as_str).trim_matches('"');
        let hits: Vec<ThingDto> = state
            .things
            .lock()
            .unwrap()
            .values()
            .filter(|t| {
                t.name.contains(q)
                    || t.alternate_names.iter().any(|a| a.contains(q))
                    || t.identifiers.iter().any(|i| i.value.contains(q))
            })
            .cloned()
            .collect();
        let total = hits.len();
        Json(json!({ "results": hits, "total": total }))
    }

    async fn mock_get(
        State(state): State<MockState>,
        Path(id): Path<Uuid>,
    ) -> Result<Json<ThingDto>, StatusCode> {
        state
            .things
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .map(Json)
            .ok_or(StatusCode::NOT_FOUND)
    }

    async fn mock_put(
        State(state): State<MockState>,
        Path(id): Path<Uuid>,
        Json(mut dto): Json<ThingDto>,
    ) -> Result<Json<ThingDto>, StatusCode> {
        dto.id = id;
        let mut map = state.things.lock().unwrap();
        if !map.contains_key(&id) {
            return Err(StatusCode::NOT_FOUND);
        }
        map.insert(id, dto.clone());
        Ok(Json(dto))
    }

    #[test]
    fn parse_next_link_reads_relative_and_absolute_next_links() {
        assert_eq!(
            parse_next_link("</api/things?cursor=abc&limit=500>; rel=\"next\""),
            Some("/api/things?cursor=abc&limit=500".to_string())
        );
        assert_eq!(
            parse_next_link("</prev>; rel=\"prev\", <https://example/next>; rel=next"),
            Some("https://example/next".to_string())
        );
        assert_eq!(parse_next_link("</prev>; rel=\"prev\""), None);
    }

    #[tokio::test]
    async fn http_client_round_trips_against_thing_service_contract() {
        let state = MockState::default();
        let app = Router::new()
            .route("/api/things", post(mock_create).get(mock_list))
            .route("/api/things/search", get(mock_search))
            .route("/api/things/{id}", get(mock_get).put(mock_put))
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });

        let client = HttpClient::new(format!("http://{addr}"));
        let patient_id = Uuid::new_v4();
        let cab_a = Uuid::new_v4();
        let cab_b = Uuid::new_v4();

        let volume = client
            .create_volume(NewVolume {
                patient_id,
                nhs_number_snapshot: "9434765919".to_string(),
                patient_name_snapshot: "Jane Doe".to_string(),
                title: "Vol 1".to_string(),
                cabinet_id: Some(cab_a),
                cabinet_path_snapshot: Some("Cab A".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(volume.cabinet_id, Some(cab_a));

        let folder = client
            .create(NewFolder {
                patient_id,
                nhs_number_snapshot: "9434765919".to_string(),
                patient_name_snapshot: "Jane Doe".to_string(),
                title: "Orthopaedics".to_string(),
                cabinet_id: Some(cab_a),
                cabinet_path_snapshot: Some("Cab A".to_string()),
                notes: Some("Keep upright".to_string()),
                volume_id: Some(volume.id),
                volume_title_snapshot: Some("Vol 1".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(folder.cabinet_id, Some(cab_a));
        assert_eq!(folder.volume_id, Some(volume.id));

        // Update cabinet via GET+PUT and verify patient/volume snapshots survive.
        let moved = client
            .update_cabinet(folder.id, Some(cab_b), Some("Cab B".to_string()))
            .await
            .unwrap();
        assert_eq!(moved.cabinet_id, Some(cab_b));
        assert_eq!(moved.cabinet_path_snapshot.as_deref(), Some("Cab B"));
        assert_eq!(moved.patient_id, patient_id);
        assert_eq!(moved.volume_id, Some(volume.id));

        // Clear volume assignment without losing cabinet or patient metadata.
        let unlinked = client
            .set_folder_volume(folder.id, None, None)
            .await
            .unwrap();
        assert_eq!(unlinked.volume_id, None);
        assert_eq!(unlinked.cabinet_id, Some(cab_b));
        assert_eq!(unlinked.patient_id, patient_id);

        // Search and paginated list both return folders and omit volumes.
        let all_folders = client.search("").await.unwrap();
        assert_eq!(all_folders.len(), 1);
        assert_eq!(all_folders[0].id, folder.id);

        let by_patient = client.list_for_patient(patient_id).await.unwrap();
        assert_eq!(by_patient.len(), 1);

        let by_nhs = client.list_for_nhs_number("9434765919").await.unwrap();
        assert_eq!(by_nhs.len(), 1);

        let renamed = client
            .rename_volume(volume.id, "Volume I".to_string())
            .await
            .unwrap();
        assert_eq!(renamed.title, "Volume I");

        let vols = client.list_volumes().await.unwrap();
        assert_eq!(vols.len(), 1);
        assert_eq!(vols[0].id, volume.id);

        server.abort();
    }
}
