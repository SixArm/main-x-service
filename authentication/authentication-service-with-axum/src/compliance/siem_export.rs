//! Background OTLP/HTTP JSON Logs SIEM export of `auth_events` (`NW-7`, NWS-A6).
//!
//! When `AUTH_SIEM_ENDPOINT` is configured, ships each committed `auth_events`
//! row in ascending `id` order to an OpenTelemetry collector (`POST .../v1/logs`,
//! `Content-Type: application/json`), advancing `siem_export_cursor.last_exported_seq`
//! only after the collector returns a 2xx HTTP status (at-least-once delivery).
//! A partial success also advances it: the batch's range and the rejected
//! count go to `siem_export_rejections` and a counter, and are not replayed.
//! Redirects are not followed.
//!
//! Security & privacy invariants:
//! - Non-loopback plain `http://` endpoints are refused unless
//!   `AUTH_SIEM_ALLOW_INSECURE=true`.
//! - Optional bearer authentication is read from `AUTH_SIEM_BEARER_TOKEN_FILE`
//!   and redacted from `Debug` output and tracing logs.
//! - Every row carries its tamper-evidence metadata (`hash`, `hash_sha3`, `mac`)
//!   so the downstream SIEM detects post-hoc alteration or truncation.

use std::fmt;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use sqlx::PgPool;

use crate::models::ModelError;
use crate::models::auth_events::Model as AuthEvent;

/// Collector base or full `/v1/logs` URL. Empty or unset disables export.
pub const ENDPOINT_ENV: &str = "AUTH_SIEM_ENDPOINT";
/// Path to a file containing the HTTP Bearer token sent in `Authorization`.
pub const BEARER_TOKEN_FILE_ENV: &str = "AUTH_SIEM_BEARER_TOKEN_FILE";
/// Maximum `auth_events` rows shipped per OTLP batch (`100` by default).
pub const BATCH_SIZE_ENV: &str = "AUTH_SIEM_BATCH_SIZE";
/// Poll interval in seconds when idle (`10` by default).
pub const INTERVAL_SECS_ENV: &str = "AUTH_SIEM_INTERVAL_SECS";
/// HTTP request timeout in seconds (`10` by default).
pub const TIMEOUT_SECS_ENV: &str = "AUTH_SIEM_TIMEOUT_SECS";
/// Set to `true` to permit plain `http://` to non-loopback hosts (default `false`).
pub const ALLOW_INSECURE_ENV: &str = "AUTH_SIEM_ALLOW_INSECURE";

/// Default batch size.
pub const DEFAULT_BATCH_SIZE: u64 = 100;
/// Default poll interval in seconds.
pub const DEFAULT_INTERVAL_SECS: u64 = 10;
/// Default HTTP request timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 10;

/// Validated SIEM export configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct SiemConfig {
    /// Normalized OTLP/HTTP `/v1/logs` POST URL.
    pub endpoint: String,
    /// Optional Bearer token read from [`BEARER_TOKEN_FILE_ENV`].
    pub bearer_token: Option<String>,
    /// Maximum rows per export HTTP request.
    pub batch_size: u64,
    /// Poll interval when fewer than `batch_size` rows were pending.
    pub interval: Duration,
    /// Per-request HTTP timeout.
    pub timeout: Duration,
}

impl fmt::Debug for SiemConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SiemConfig")
            .field("endpoint", &self.endpoint)
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| "<redacted>"),
            )
            .field("batch_size", &self.batch_size)
            .field("interval", &self.interval)
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// Errors produced by a single SIEM export cycle.
#[derive(Debug)]
pub enum SiemExportError {
    /// Database read or cursor update failure.
    Db(ModelError),
    /// Collector transport or non-2xx HTTP status failure.
    Http(String),
}

impl fmt::Display for SiemExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(err) => write!(f, "database error: {err}"),
            Self::Http(msg) => write!(f, "collector HTTP error: {msg}"),
        }
    }
}

impl std::error::Error for SiemExportError {}

impl From<ModelError> for SiemExportError {
    fn from(err: ModelError) -> Self {
        Self::Db(err)
    }
}

/// Parse `AUTH_SIEM_*` from the process environment.
///
/// Returns `Ok(None)` when [`ENDPOINT_ENV`] is unset or blank.
///
/// # Errors
///
/// Returns an error if any `AUTH_SIEM_*` setting is invalid, if the endpoint
/// uses plain `http://` to a non-loopback host without
/// `AUTH_SIEM_ALLOW_INSECURE=true`, or if `AUTH_SIEM_BEARER_TOKEN_FILE` cannot
/// be read or is empty.
pub fn config_from_env() -> Result<Option<SiemConfig>, String> {
    let endpoint_raw = std::env::var(ENDPOINT_ENV).ok();
    let allow_raw = std::env::var(ALLOW_INSECURE_ENV).ok();
    let token_file_raw = std::env::var(BEARER_TOKEN_FILE_ENV).ok();
    let batch_raw = std::env::var(BATCH_SIZE_ENV).ok();
    let interval_raw = std::env::var(INTERVAL_SECS_ENV).ok();
    let timeout_raw = std::env::var(TIMEOUT_SECS_ENV).ok();
    parse_config(
        endpoint_raw.as_deref(),
        allow_raw.as_deref(),
        token_file_raw.as_deref(),
        batch_raw.as_deref(),
        interval_raw.as_deref(),
        timeout_raw.as_deref(),
    )
}

fn parse_config(
    endpoint_raw: Option<&str>,
    allow_raw: Option<&str>,
    token_file_raw: Option<&str>,
    batch_raw: Option<&str>,
    interval_raw: Option<&str>,
    timeout_raw: Option<&str>,
) -> Result<Option<SiemConfig>, String> {
    let allow_insecure = parse_bool_env(ALLOW_INSECURE_ENV, allow_raw)?;
    let endpoint_trimmed = endpoint_raw.map_or("", str::trim);
    if endpoint_trimmed.is_empty() {
        return Ok(None);
    }
    let endpoint = normalize_endpoint(endpoint_trimmed, allow_insecure)?;
    let bearer_token = match token_file_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(path) => Some(read_token_file(Path::new(path))?),
        None => None,
    };
    let batch_size = parse_positive_u64(BATCH_SIZE_ENV, batch_raw, DEFAULT_BATCH_SIZE)?;
    let interval_secs = parse_positive_u64(INTERVAL_SECS_ENV, interval_raw, DEFAULT_INTERVAL_SECS)?;
    let timeout_secs = parse_positive_u64(TIMEOUT_SECS_ENV, timeout_raw, DEFAULT_TIMEOUT_SECS)?;

    Ok(Some(SiemConfig {
        endpoint,
        bearer_token,
        batch_size,
        interval: Duration::from_secs(interval_secs),
        timeout: Duration::from_secs(timeout_secs),
    }))
}

fn parse_bool_env(name: &str, raw: Option<&str>) -> Result<bool, String> {
    match raw.map_or("", str::trim) {
        "" | "false" => Ok(false),
        "true" => Ok(true),
        other => Err(format!(
            "{name} must be \"true\" or \"false\", not {other:?}"
        )),
    }
}

fn parse_positive_u64(name: &str, raw: Option<&str>, default: u64) -> Result<u64, String> {
    let trimmed = raw.map_or("", str::trim);
    if trimmed.is_empty() {
        return Ok(default);
    }
    match trimmed.parse::<u64>() {
        Ok(v) if v > 0 => Ok(v),
        _ => Err(format!(
            "{name} must be a positive integer, not {trimmed:?}"
        )),
    }
}

fn normalize_endpoint(raw: &str, allow_insecure: bool) -> Result<String, String> {
    let mut url = reqwest::Url::parse(raw)
        .map_err(|e| format!("{ENDPOINT_ENV} is not a valid URL ({raw:?}): {e}"))?;
    let scheme = url.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(format!(
            "{ENDPOINT_ENV} scheme must be \"https\" or \"http\", not {scheme:?}"
        ));
    }
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| format!("{ENDPOINT_ENV} must include a host ({raw:?})"))?;
    if scheme == "http" && !is_loopback_host(host) && !allow_insecure {
        return Err(format!(
            "{ENDPOINT_ENV} uses plain http:// to non-loopback host {host:?}; set https:// or {ALLOW_INSECURE_ENV}=true"
        ));
    }
    if url.path().is_empty() || url.path() == "/" {
        url.set_path("/v1/logs");
    }
    Ok(url.into())
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let stripped = host.trim_start_matches('[').trim_end_matches(']');
    stripped
        .parse::<IpAddr>()
        .is_ok_and(|addr| addr.is_loopback())
}

fn read_token_file(path: &Path) -> Result<String, String> {
    let content = std::fs::read_to_string(path).map_err(|e| {
        format!(
            "cannot read {BEARER_TOKEN_FILE_ENV} {}: {e}",
            path.display()
        )
    })?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{BEARER_TOKEN_FILE_ENV} {} is empty",
            path.display()
        ));
    }
    Ok(trimmed.to_owned())
}

/// Most of a collector's response that is read.
const MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// How many records a 2xx OTLP response says the collector rejected. An
/// empty body or one without `partialSuccess` rejects none.
fn rejected_records(body: &[u8]) -> Result<u64, String> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(0);
    }
    let parsed: Value =
        serde_json::from_slice(body).map_err(|_| "collector response is not JSON".to_owned())?;
    let Some(response) = parsed.as_object() else {
        return Err("collector response is not a JSON object".to_owned());
    };
    let count = match response
        .get("partialSuccess")
        .and_then(|partial| partial.get("rejectedLogRecords"))
    {
        None | Some(Value::Null) => Some(0),
        // A 64-bit integer is a string in OTLP's JSON mapping.
        Some(Value::String(count)) => count.parse().ok(),
        Some(count) => count.as_u64(),
    };
    count.ok_or_else(|| "collector response has an unreadable rejected count".to_owned())
}

/// Build an HTTP client configured with the `aws-lc-rs` rustls provider and timeout.
///
/// # Errors
///
/// Returns an error if the TLS client builder fails.
pub fn build_http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(timeout)
        // A followed redirect turns the POST into a GET, whose 200 would
        // read as delivery.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("failed to build SIEM HTTP client: {e}"))
}

fn kv_str(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": { "stringValue": value } })
}

fn kv_int(key: &str, value: i64) -> Value {
    json!({ "key": key, "value": { "intValue": value.to_string() } })
}

fn push_opt_str(attrs: &mut Vec<Value>, key: &str, value: Option<&str>) {
    if let Some(v) = value {
        attrs.push(kv_str(key, v));
    }
}

fn unix_nanos_string(dt: &chrono::DateTime<chrono::FixedOffset>) -> String {
    let nanos = dt
        .timestamp_nanos_opt()
        .unwrap_or_else(|| dt.timestamp().saturating_mul(1_000_000_000));
    u128::try_from(nanos).unwrap_or(0).to_string()
}

/// Serialize a batch of `auth_events` rows into an OTLP/HTTP `ExportLogsServiceRequest`
/// JSON document (`application/json`).
#[must_use]
pub fn build_otlp_payload(rows: &[AuthEvent]) -> Value {
    let log_records: Vec<Value> = rows.iter().map(event_to_log_record).collect();
    json!({
        "resourceLogs": [
            {
                "resource": {
                    "attributes": [
                        kv_str("service.name", "authentication-service"),
                        kv_str("service.version", env!("CARGO_PKG_VERSION")),
                    ]
                },
                "scopeLogs": [
                    {
                        "scope": { "name": "compliance.siem_export" },
                        "logRecords": log_records
                    }
                ]
            }
        ]
    })
}

fn event_to_log_record(row: &AuthEvent) -> Value {
    let ts_nanos = unix_nanos_string(&row.created_at);
    let mut attrs = vec![
        kv_str("audit.table", "auth_events"),
        kv_int("audit.id", row.id),
        kv_str("audit.event", &row.event),
    ];
    push_opt_str(&mut attrs, "audit.email", row.email.as_deref());
    if let Some(pid) = row.user_pid {
        attrs.push(kv_str("audit.user_pid", &pid.to_string()));
    }
    push_opt_str(&mut attrs, "audit.detail", row.detail.as_deref());
    push_opt_str(&mut attrs, "audit.source_ip", row.source_ip.as_deref());
    push_opt_str(&mut attrs, "audit.hash", row.hash.as_deref());
    push_opt_str(&mut attrs, "audit.hash_sha3", row.hash_sha3.as_deref());
    push_opt_str(&mut attrs, "audit.mac", row.mac.as_deref());

    json!({
        "timeUnixNano": ts_nanos,
        "observedTimeUnixNano": ts_nanos,
        "severityNumber": 9,
        "severityText": "INFO",
        "body": { "stringValue": row.event },
        "attributes": attrs
    })
}

async fn post_batch(
    client: &reqwest::Client,
    config: &SiemConfig,
    rows: &[AuthEvent],
) -> Result<u64, SiemExportError> {
    let payload = build_otlp_payload(rows);
    let mut req = client.post(&config.endpoint).json(&payload);
    if let Some(token) = &config.bearer_token {
        req = req.bearer_auth(token);
    }
    let mut resp = req
        .send()
        .await
        .map_err(|e| SiemExportError::Http(format!("request failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(SiemExportError::Http(format!(
            "collector returned status {}",
            resp.status()
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| SiemExportError::Http(format!("reading the response failed: {e}")))?
    {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(SiemExportError::Http(
                "collector response is too large".to_owned(),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    rejected_records(&body).map_err(SiemExportError::Http)
}

/// Export up to `config.batch_size` unexported `auth_events` rows after the
/// persistent cursor and advance the cursor only after the collector accepts
/// the batch. Returns the number of exported rows.
///
/// # Errors
///
/// When querying `auth_events`, posting to the SIEM collector, or updating
/// `siem_export_cursor` fails.
pub async fn export_once(
    db: &PgPool,
    client: &reqwest::Client,
    config: &SiemConfig,
) -> Result<usize, SiemExportError> {
    let cursor = AuthEvent::siem_cursor_get(db).await?;
    let rows = AuthEvent::after_id(db, cursor, config.batch_size).await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let rejected = post_batch(client, config, &rows).await?;
    let new_cursor = rows.last().map_or(cursor, |r| r.id);
    if rejected == 0 {
        AuthEvent::siem_cursor_advance(db, new_cursor).await?;
    } else {
        // Not replayed: OTLP forbids retrying a partial success, and a
        // collector that rejects a record will reject it again.
        let first = rows.first().map_or(new_cursor, |r| r.id);
        let batch = i64::try_from(rows.len()).unwrap_or(i64::MAX);
        let rejected = i64::try_from(rejected).unwrap_or(i64::MAX).min(batch);
        AuthEvent::siem_record_rejection(db, first, new_cursor, batch, rejected).await?;
        crate::metrics::Metrics::global()
            .siem_rejected_records_total
            .inc_by(u32::try_from(rejected).map_or(f64::from(u32::MAX), f64::from));
        tracing::error!(
            rejected,
            first_seq = first,
            last_seq = new_cursor,
            "SIEM collector rejected records; recorded in siem_export_rejections, not replayed"
        );
    }
    Ok(rows.len())
}

async fn run(db: PgPool, client: reqwest::Client, config: SiemConfig) {
    let mut ticker = tokio::time::interval(config.interval);
    loop {
        ticker.tick().await;
        loop {
            match export_once(&db, &client, &config).await {
                Ok(0) => break,
                Ok(n) => {
                    tracing::debug!(count = n, endpoint = %config.endpoint, "exported auth_events batch to SIEM");
                    if (n as u64) < config.batch_size {
                        break;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, endpoint = %config.endpoint, "SIEM export batch failed; cursor retained");
                    break;
                }
            }
        }
    }
}

/// Start the background SIEM exporter task if [`ENDPOINT_ENV`] is configured.
///
/// # Errors
///
/// Returns an error if `AUTH_SIEM_*` settings are invalid or the HTTP client
/// fails to initialize.
pub fn spawn(db: PgPool) -> axa::Result<()> {
    let Some(config) = config_from_env().map_err(|msg| axa::Error::string(&msg))? else {
        return Ok(());
    };
    let client = build_http_client(config.timeout).map_err(|msg| axa::Error::string(&msg))?;
    tracing::info!(endpoint = %config.endpoint, "starting SIEM OTLP/HTTP export loop");
    tokio::spawn(run(db, client, config));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// What the real export client negotiates (`spec/post-quantum-cryptography`).
    #[tokio::test]
    async fn the_export_client_negotiates_the_post_quantum_hybrid() {
        let server = crate::tls_probe::https();
        let client = build_http_client(Duration::from_secs(5)).expect("client");

        let sent = client
            .post(format!("https://localhost:{}/v1/logs", server.port))
            .send()
            .await;

        assert!(sent.is_err(), "the certificate is not trusted");
        assert_eq!(server.group(), Some(rustls::NamedGroup::X25519MLKEM768));
    }

    #[test]
    fn parse_config_defaults_and_normalizes_v1_logs_path() {
        assert!(
            parse_config(None, None, None, None, None, None)
                .unwrap()
                .is_none()
        );
        assert!(
            parse_config(Some("   "), None, None, None, None, None)
                .unwrap()
                .is_none()
        );

        let https = parse_config(
            Some("https://siem.example.nhs.uk"),
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(https.endpoint, "https://siem.example.nhs.uk/v1/logs");
        assert_eq!(https.batch_size, DEFAULT_BATCH_SIZE);
        assert_eq!(https.interval, Duration::from_secs(DEFAULT_INTERVAL_SECS));
        assert_eq!(https.timeout, Duration::from_secs(DEFAULT_TIMEOUT_SECS));

        let custom_path = parse_config(
            Some("https://siem.example.nhs.uk/ingest/otlp"),
            None,
            None,
            Some("25"),
            Some("5"),
            Some("3"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            custom_path.endpoint,
            "https://siem.example.nhs.uk/ingest/otlp"
        );
        assert_eq!(custom_path.batch_size, 25);
        assert_eq!(custom_path.interval, Duration::from_secs(5));
        assert_eq!(custom_path.timeout, Duration::from_secs(3));
    }

    #[test]
    fn parse_config_rejects_insecure_non_loopback_and_allows_loopback() {
        let err = parse_config(
            Some("http://siem.internal:4318/v1/logs"),
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(err.contains("AUTH_SIEM_ALLOW_INSECURE"));

        assert!(
            parse_config(
                Some("http://siem.internal:4318"),
                Some("true"),
                None,
                None,
                None,
                None,
            )
            .is_ok()
        );

        for loopback in [
            "http://127.0.0.1:4318",
            "http://localhost:4318",
            "http://[::1]:4318",
        ] {
            let cfg = parse_config(Some(loopback), None, None, None, None, None)
                .unwrap()
                .unwrap();
            assert!(cfg.endpoint.ends_with("/v1/logs"));
        }

        assert!(parse_config(Some("ftp://siem.example"), None, None, None, None, None).is_err());
        assert!(
            parse_config(
                Some("https://siem.example"),
                Some("maybe"),
                None,
                None,
                None,
                None
            )
            .is_err()
        );
        assert!(
            parse_config(
                Some("https://siem.example"),
                None,
                None,
                Some("0"),
                None,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn debug_redacts_bearer_token() {
        let cfg = SiemConfig {
            endpoint: "https://siem.example/v1/logs".to_owned(),
            bearer_token: Some("super-secret-siem-token".to_owned()),
            batch_size: 10,
            interval: Duration::from_secs(10),
            timeout: Duration::from_secs(5),
        };
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("super-secret-siem-token"));
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn otlp_payload_carries_tamper_evidence_hashes_and_metadata() {
        let ts = FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 2, 12, 0, 0)
            .unwrap();
        let row = AuthEvent {
            created_at: ts,
            updated_at: ts,
            id: 42,
            event: "attributes_assigned".to_owned(),
            email: Some("alice@nhs.wales".to_owned()),
            user_pid: Some(uuid::Uuid::nil()),
            detail: Some("op=grant key=access actor=pid:admin".to_owned()),
            hash: Some("blake3hex".to_owned()),
            hash_sha3: Some("sha3hex".to_owned()),
            mac: Some("machex".to_owned()),
            source_ip: Some("10.0.0.1".to_owned()),
        };
        let payload = build_otlp_payload(&[row]);
        let record = &payload["resourceLogs"][0]["scopeLogs"][0]["logRecords"][0];
        assert_eq!(record["body"]["stringValue"], "attributes_assigned");
        let attrs = record["attributes"].as_array().unwrap();
        let find = |k: &str| attrs.iter().find(|a| a["key"] == k).map(|a| &a["value"]);
        assert_eq!(find("audit.table").unwrap()["stringValue"], "auth_events");
        assert_eq!(find("audit.id").unwrap()["intValue"], "42");
        assert_eq!(find("audit.hash").unwrap()["stringValue"], "blake3hex");
        assert_eq!(find("audit.hash_sha3").unwrap()["stringValue"], "sha3hex");
        assert_eq!(find("audit.mac").unwrap()["stringValue"], "machex");
    }

    #[test]
    fn reads_the_rejected_count_from_a_success_response() {
        for (body, rejected) in [
            ("", 0),
            ("{}", 0),
            (r#"{"partialSuccess":{}}"#, 0),
            (r#"{"partialSuccess":{"errorMessage":"deprecated"}}"#, 0),
            (r#"{"partialSuccess":{"rejectedLogRecords":"2"}}"#, 2),
            (r#"{"partialSuccess":{"rejectedLogRecords":3}}"#, 3),
        ] {
            assert_eq!(rejected_records(body.as_bytes()), Ok(rejected), "{body}");
        }
        for body in [
            "<html>proxy</html>",
            "[]",
            r#"{"partialSuccess":{"rejectedLogRecords":"many"}}"#,
        ] {
            assert!(rejected_records(body.as_bytes()).is_err(), "{body}");
        }
    }

    #[tokio::test]
    async fn a_redirect_is_not_delivery() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for reply in [
                "HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            ] {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 16384];
                let _ = sock.read(&mut buf).await.unwrap();
                sock.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let url = format!("http://{addr}");
        let cfg = parse_config(Some(&url), None, None, None, None, None)
            .unwrap()
            .unwrap();
        let client = build_http_client(cfg.timeout).unwrap();

        assert!(post_batch(&client, &cfg, &[]).await.is_err());
    }

    #[tokio::test]
    async fn post_batch_sends_otlp_json_with_bearer_header() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let token_path =
            std::env::temp_dir().join(format!("mxi-auth-siem-token-{}", uuid::Uuid::new_v4()));
        std::fs::write(&token_path, "test-bearer-secret\n").unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req_str = String::from_utf8_lossy(&buf[..n]).into_owned();
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .await
                .unwrap();
            req_str
        });

        let cfg = parse_config(
            Some(&format!("http://{addr}")),
            None,
            Some(token_path.to_str().unwrap()),
            None,
            None,
            None,
        )
        .unwrap()
        .unwrap();
        let client = build_http_client(cfg.timeout).unwrap();
        let ts = FixedOffset::east_opt(0)
            .unwrap()
            .with_ymd_and_hms(2026, 12, 2, 12, 0, 0)
            .unwrap();
        let row = AuthEvent {
            created_at: ts,
            updated_at: ts,
            id: 7,
            event: "login".to_owned(),
            email: None,
            user_pid: None,
            detail: None,
            hash: Some("h1".to_owned()),
            hash_sha3: Some("h3".to_owned()),
            mac: None,
            source_ip: None,
        };

        post_batch(&client, &cfg, &[row]).await.unwrap();
        let _ = std::fs::remove_file(&token_path);
        let captured = server.await.unwrap();
        let lower = captured.to_ascii_lowercase();
        assert!(captured.starts_with("POST /v1/logs HTTP/1.1"));
        assert!(lower.contains("authorization: bearer test-bearer-secret"));
        assert!(lower.contains("content-type: application/json"));
        assert!(captured.contains("\"resourceLogs\""));
        assert!(captured.contains("\"h3\""));
    }

    #[tokio::test]
    #[ignore = "requires a running PostgreSQL via DB_URL or TEST_DATABASE_URL"]
    async fn db_export_once_is_at_least_once_and_advances_cursor_monotonically() {
        let url = std::env::var("TEST_DATABASE_URL")
            .or_else(|_| std::env::var("DB_URL"))
            .expect("TEST_DATABASE_URL or DB_URL required");
        let db = PgPool::connect(&url).await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        crate::models::delete_all_rows(&db).await.unwrap();

        AuthEvent::record_best_effort(&db, "siem_test_one", Some("a@nhs.wales"), None, None, None)
            .await;
        AuthEvent::record_best_effort(&db, "siem_test_two", Some("b@nhs.wales"), None, None, None)
            .await;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let mut bodies = Vec::new();
            for status in [
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
            ] {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap();
                bodies.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                sock.write_all(status.as_bytes()).await.unwrap();
            }
            bodies
        });

        let cfg = parse_config(
            Some(&format!("http://{addr}")),
            None,
            None,
            Some("10"),
            None,
            None,
        )
        .unwrap()
        .unwrap();
        let client = build_http_client(cfg.timeout).unwrap();

        assert!(export_once(&db, &client, &cfg).await.is_err());
        assert_eq!(AuthEvent::siem_cursor_get(&db).await.unwrap(), 0);

        let exported = export_once(&db, &client, &cfg).await.unwrap();
        assert_eq!(exported, 2);
        let cursor_after = AuthEvent::siem_cursor_get(&db).await.unwrap();
        assert!(cursor_after > 0);
        assert_eq!(export_once(&db, &client, &cfg).await.unwrap(), 0);

        let bodies = server.await.unwrap();
        assert!(bodies[1].contains("siem_test_one"));
        assert!(bodies[1].contains("siem_test_two"));

        // A collector that takes the batch but rejects a record in it.
        sqlx::query!("DELETE FROM siem_export_rejections")
            .execute(&db)
            .await
            .unwrap();
        let before = AuthEvent::siem_cursor_get(&db).await.unwrap();
        AuthEvent::record_best_effort(&db, "siem_test_three", None, None, None, None).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 16384];
            let _ = sock.read(&mut buf).await.unwrap();
            let body = r#"{"partialSuccess":{"rejectedLogRecords":"1"}}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(reply.as_bytes()).await.unwrap();
        });
        let url = format!("http://{addr}");
        let cfg = parse_config(Some(&url), None, None, None, None, None)
            .unwrap()
            .unwrap();

        assert_eq!(export_once(&db, &client, &cfg).await.unwrap(), 1);
        assert_eq!(export_once(&db, &client, &cfg).await.unwrap(), 0);
        let after = AuthEvent::siem_cursor_get(&db).await.unwrap();
        let kept = sqlx::query!(
            "SELECT first_seq, last_seq, batch_records, rejected_records
             FROM siem_export_rejections"
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert!(after > before);
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].first_seq, kept[0].last_seq), (after, after));
        assert_eq!((kept[0].batch_records, kept[0].rejected_records), (1, 1));
    }
}
