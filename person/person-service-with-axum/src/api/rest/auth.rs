//! Bearer-token authentication for the REST surface.
//!
//! [`AuthUser`](crate::api::rest::auth::AuthUser) is an Axum extractor that pulls `Authorization: Bearer
//! <paseto>`, verifies the PASETO `v4.public` (Ed25519) signature and
//! claims against the authentication-service published key set (carried
//! in `AppState::verifier`), and yields the verified `Claims`.
//! Verification is stateless and offline — no database hit, no
//! introspection call — so any handler can require authentication by
//! taking an `AuthUser` argument. See
//! `agents/share/authentication-sessions.md` for the family-wide design
//! (cookie sessions + short-lived PASETO v4.public cross-service tokens;
//! this replaces the earlier RS256-JWT + JWKS model).
//!
//! ## Blanket enforcement
//!
//! When `PERSON_REQUIRE_AUTH` is truthy (`1`/`true`/`yes`/`on`,
//! case-insensitive), the [`enforce`](crate::api::rest::auth::enforce) decision — wired as an Axum
//! middleware layer in the axa `after_routes` hook — requires a valid bearer token on every
//! route except the public allow-list in [`PUBLIC_PATHS`](crate::api::rest::auth::PUBLIC_PATHS). It is **off
//! by default**: unset/blank/junk ⇒ today's behaviour, where the
//! extractor is opt-in per handler and `GET /api/whoami` proves
//! end-to-end verification. The flag is read **once at router
//! construction** ([`Enforcement::from_env`](crate::api::rest::auth::Enforcement::from_env)), so changing the
//! environment variable requires a restart. Activation is an
//! operations decision once the SSO token flow is live; see
//! `agents/share/jwt-enforcement.md` for the family-wide contract.
//!
//! ## Authorization (ABAC)
//!
//! Inside the same guard — so it applies only when `PERSON_REQUIRE_AUTH`
//! is on — a verified token is further checked against an
//! **attribute-based access control** policy per
//! `agents/share/authorization-attributes.md`: the request's action is
//! derived from the HTTP method plus this crate's destructive named
//! POSTs ([`DESTRUCTIVE_POST_SUFFIXES`](crate::api::rest::auth::DESTRUCTIVE_POST_SUFFIXES)), and the shared engine in the
//! `authentication-verifier` crate evaluates the policy over the
//! token's `attrs` claim. The policy is read once at router
//! construction (`policy_from_env`) from `PERSON_ABAC_POLICY` (inline
//! JSON) or `PERSON_ABAC_POLICY_FILE` (path); unset or unparsable ⇒ the
//! built-in default policy (`svc=true` ⇒ everything; `access=admin` ⇒
//! destructive+write; `access=write` ⇒ write; otherwise read-only) —
//! the service always boots. **401** = missing/bad credential; **403**
//! = valid credential, policy denied (body carries the deciding rule).

use axa::client::ClientAddr;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use authentication_verifier::{Action, Claims, MaskPlan, Policy, ReloadablePolicy};
#[cfg(feature = "paseto")]
use authentication_verifier::{ReloadableVerifier, Verifier};
use axum::Json;
use axum::extract::{FromRef, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::state::AppState;
use crate::models::person::Person;

/// The resource entity this crate guards, as seen by ABAC policies
/// (the `entity` pseudo-attribute in rule `when` clauses).
pub const ENTITY: &str = "person";

/// Path suffixes of this crate's **destructive named POSTs** (per
/// `authorization-attributes.md` §2): record merge and batch
/// deduplicate today, bulk import when T-10 lands. A POST whose path
/// ends with one of these derives [`Action::Destructive`] instead of
/// [`Action::Write`].
pub const DESTRUCTIVE_POST_SUFFIXES: [&str; 4] = ["/merge", "/deduplicate", "/import", "/erase"];

/// Paths that stay public even when blanket enforcement is on. This is
/// what the crate actually serves without a token:
///
/// - `/api/health` — this service's own health endpoint (under `/api`);
/// - `/_health/live` / `/_health/ready` / `/_health/startup` — axa's probe routes (present
///   on the axa router only);
/// - `/api-docs/openapi.json` — the `OpenAPI` 3 document;
/// - `/metrics.prom` — the root-mounted Prometheus scrape path (outside
///   `/api`, but the middleware layers the whole router, so it is
///   allow-listed explicitly for scrapers).
///
/// The Swagger UI (`/swagger-ui` + everything under `/swagger-ui/`) is
/// also public, matched by prefix in `is_public_path`. Everything
/// else requires a valid bearer token when enforcement is on.
pub const PUBLIC_PATHS: [&str; 6] = [
    "/api/health",
    "/_health/live",
    "/_health/ready",
    "/_health/startup",
    "/api-docs/openapi.json",
    "/metrics.prom",
];

/// Whether `path` is on the public allow-list ([`PUBLIC_PATHS`] plus
/// the Swagger UI prefix).
fn is_public_path(path: &str) -> bool {
    PUBLIC_PATHS.contains(&path) || path == "/swagger-ui" || path.starts_with("/swagger-ui/")
}

/// Lenient boolean parse for the `PERSON_REQUIRE_AUTH` flag:
/// `1`/`true`/`yes`/`on` (case-insensitive, surrounding whitespace
/// ignored) ⇒ `true`; everything else (incl. empty/unset/junk) ⇒
/// `false`. Family contract: `agents/share/jwt-enforcement.md`.
#[must_use]
pub fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Read the `PERSON_REQUIRE_AUTH` flag from the environment via
/// [`parse_bool`]. Called once at router construction (see
/// [`Enforcement::from_env`]) — changing the variable requires a
/// restart.
#[must_use]
pub fn require_auth_from_env() -> bool {
    parse_bool(&std::env::var("PERSON_REQUIRE_AUTH").unwrap_or_default())
}

/// Derive the request's ABAC action from its HTTP method and path (per
/// `authorization-attributes.md` §2): `GET`/`HEAD`/`OPTIONS` ⇒ `Read`;
/// `DELETE` ⇒ `Delete`; a `POST` whose path ends with a
/// [`DESTRUCTIVE_POST_SUFFIXES`] entry ⇒ `Destructive`; every other
/// `POST`/`PUT`/`PATCH` (and any unrecognised method) ⇒ `Write`.
#[must_use]
pub fn derive_action(method: &Method, path: &str) -> Action {
    // SEC-G6: normalise a trailing slash before the destructive-suffix
    // check, so `POST …/merge/` stays `Destructive` rather than being
    // downgraded to `Write` (which an `access=write` non-admin caller
    // could exploit to reach a destructive op).
    let path = path.trim_end_matches('/');
    match *method {
        Method::GET | Method::HEAD | Method::OPTIONS => Action::Read,
        Method::DELETE => Action::Delete,
        Method::POST
            if DESTRUCTIVE_POST_SUFFIXES
                .iter()
                .any(|suffix| path.ends_with(suffix)) =>
        {
            Action::Destructive
        }
        _ => Action::Write,
    }
}

/// Load the ABAC policy: `PERSON_ABAC_POLICY` (inline JSON) wins, then
/// `PERSON_ABAC_POLICY_FILE` (path to a JSON file), else the built-in
/// default policy. A present-but-unparsable policy (bad JSON, unknown
/// effect/action names, unreadable file) `tracing::warn!`s and falls
/// back to the default — the service always boots, matching the
/// key-fetch posture. Read once at router construction; restart to
/// change.
#[must_use]
pub fn policy_from_env() -> Policy {
    let source = std::env::var("PERSON_ABAC_POLICY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            let path = std::env::var("PERSON_ABAC_POLICY_FILE")
                .ok()
                .filter(|v| !v.trim().is_empty())?;
            match std::fs::read_to_string(path.trim()) {
                Ok(contents) => Some(contents),
                Err(error) => {
                    tracing::warn!(%error, %path, "ABAC policy file unreadable; using the built-in default policy");
                    None
                }
            }
        });
    match source {
        Some(json) => Policy::from_json(&json).unwrap_or_else(|error| {
            tracing::warn!(%error, "ABAC policy JSON invalid; using the built-in default policy");
            Policy::default_policy()
        }),
        None => Policy::default_policy(),
    }
}

/// The blanket-enforcement decision: authentication, then ABAC
/// authorization. `Ok(())` ⇒ let the request through; `Err((401|403,
/// msg))` ⇒ reject. Pure: the caller passes the flag, method, path,
/// headers, verifier and policy, so it is fully unit-testable without
/// booting the app or a database.
///
/// # Errors
///
/// `401` when enforcement is on, the path is not public, and the
/// request carries no valid bearer token
/// (missing/malformed/expired/tampered). `403` when the token is valid
/// but the ABAC policy denies the derived action (the message names
/// the deciding rule, per `authorization-attributes.md` §5).
#[cfg(feature = "paseto")]
pub fn enforce(
    require_auth: bool,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    verifier: &Verifier,
    policy: &Policy,
) -> Result<(), (StatusCode, String)> {
    if !require_auth || is_public_path(path) {
        return Ok(());
    }
    let claims = bearer_claims(headers, verifier)?;
    decide(&claims, method, path, policy)
}

/// The ABAC half of [`enforce`]: `Ok` when the policy allows the request's
/// derived action for `claims`, else `403` carrying the deciding rule.
fn decide(
    claims: &Claims,
    method: &Method,
    path: &str,
    policy: &Policy,
) -> Result<(), (StatusCode, String)> {
    let decision = policy.evaluate(claims, derive_action(method, path), ENTITY);
    if decision.allowed {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, decision.reason))
    }
}

/// The blanket guard the middleware runs: like [`enforce`], but the caller
/// is authenticated through every credential type this build accepts
/// (PASETO with `paseto`, a Keycloak access token with `keycloak`) via
/// [`request_claims`], against the process-wide verifiers.
///
/// # Errors
///
/// `401` when enforcement is on and no accepted credential is presented;
/// `403` when the ABAC policy denies the derived action.
pub async fn enforce_request(
    require_auth: bool,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    policy: &Policy,
) -> Result<(), (StatusCode, String)> {
    if !require_auth || is_public_path(path) {
        return Ok(());
    }
    let claims = request_claims(headers).await?;
    decide(&claims, method, path, policy)
}

/// State for the blanket-enforcement middleware: just the flag.
///
/// The verifier and the policy are **not** snapshotted here. They live
/// in the process-wide reloadable holders ([`verifier`], [`policy`]),
/// which the middleware reads per request — otherwise a key rotation or
/// a policy edit would reach the handlers but not the guard, which is
/// the half-applied state worst of all. The flag stays a snapshot:
/// turning enforcement on or off mid-flight is not something to do
/// without a restart.
#[derive(Clone, Copy)]
pub struct Enforcement {
    /// Whether blanket enforcement is on (`PERSON_REQUIRE_AUTH`,
    /// snapshotted at construction — restart to change).
    pub require_auth: bool,
}

impl Enforcement {
    /// Snapshot `PERSON_REQUIRE_AUTH`.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            require_auth: require_auth_from_env(),
        }
    }
}

impl Default for Enforcement {
    /// Same as [`Enforcement::from_env`].
    fn default() -> Self {
        Self::from_env()
    }
}

/// Axum middleware applying the blanket [`enforce`] decision to every
/// request on the router it is layered onto. A near-noop when the flag
/// is off, so it is wired unconditionally and
/// `PERSON_REQUIRE_AUTH` is the only switch.
pub async fn require_auth_middleware(
    State(enforcement): State<Enforcement>,
    request: Request,
    next: Next,
) -> Response {
    // Snapshots taken per request: whatever the refresh loop and the
    // policy watcher have most recently swapped in.
    let policy = policy().current();
    match enforce_request(
        enforcement.require_auth,
        request.method(),
        request.uri().path(),
        request.headers(),
        &policy,
    )
    .await
    {
        Ok(()) => next.run(request).await,
        Err((status, reason)) => {
            // The reason goes to the log, never to the caller.
            tracing::warn!(status = status.as_u16(), %reason, "auth_refused");
            let text = if status == axum::http::StatusCode::UNAUTHORIZED {
                "invalid token"
            } else {
                "forbidden"
            };
            (status, text).into_response()
        }
    }
}

/// Extract and verify the bearer token from request headers. Pure (the
/// verifier is passed in), so it is unit-testable without an [`AppState`]
/// or a database.
///
/// # Errors
///
/// `401` when the `Authorization` header is missing, is not a bearer
/// token, or the token fails PASETO signature / issuer / audience /
/// expiry verification.
#[cfg(feature = "paseto")]
pub fn bearer_claims(
    headers: &HeaderMap,
    verifier: &Verifier,
) -> Result<Claims, (StatusCode, String)> {
    let token = bearer_token(headers)?;
    verifier
        .verify(token)
        .map_err(|e| (StatusCode::UNAUTHORIZED, e.to_string()))
}

/// The bearer token from the `Authorization` header, trimmed.
///
/// # Errors
///
/// `401` when the header is missing or is not a bearer token.
fn bearer_token(headers: &HeaderMap) -> Result<&str, (StatusCode, String)> {
    let header = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or((
            StatusCode::UNAUTHORIZED,
            "missing authorization header".to_string(),
        ))?;
    header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))
        .map(str::trim)
        .ok_or((
            StatusCode::UNAUTHORIZED,
            "expected bearer token".to_string(),
        ))
}

/// Authenticate a request through every credential type this build
/// accepts, against the process-wide verifiers. See [`claims_from_token`].
///
/// # Errors
///
/// `401` when the header is missing or not a bearer token, the token fails
/// verification, or no verifier in this build accepts its type.
pub async fn request_claims(headers: &HeaderMap) -> Result<Claims, (StatusCode, String)> {
    claims_from_token(bearer_token(headers)?).await
}

/// Verify one bearer `token` against the process-wide verifiers. A token
/// beginning `v4.` is a PASETO; anything else is offered to Keycloak when
/// configured. Each path fails closed with `401`. Shared by the REST guard
/// and the gRPC surface, so both transports accept the same credentials.
///
/// # Errors
///
/// `401` when the token fails verification or no verifier in this build
/// accepts its type.
// `async` for the Keycloak path (JWKS refresh); a PASETO-only build never awaits.
#[allow(clippy::unused_async)]
pub async fn claims_from_token(token: &str) -> Result<Claims, (StatusCode, String)> {
    #[cfg(feature = "keycloak")]
    if !token.starts_with("v4.")
        && let Some(keycloak) = keycloak_verifier()
    {
        return keycloak
            .verify(token)
            .await
            .map_err(|e| (StatusCode::UNAUTHORIZED, e.to_string()));
    }
    #[cfg(feature = "paseto")]
    {
        verifier()
            .current()
            .verify(token)
            .map_err(|e| (StatusCode::UNAUTHORIZED, e.to_string()))
    }
    #[cfg(not(feature = "paseto"))]
    {
        let _ = token;
        Err((
            StatusCode::UNAUTHORIZED,
            "no verifier accepts this credential".to_string(),
        ))
    }
}

/// A request whose bearer token passed PASETO `v4.public` signature /
/// issuer / audience / expiry verification. The wrapped [`Claims`]
/// identify the caller (`sub` is the user `pid`).
pub struct AuthUser(pub Claims);

impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = (StatusCode, String);

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        // The live holder, not an `AppState` snapshot: a rotated key set
        // must reach the extractors and the guard together.
        request_claims(&parts.headers).await.map(AuthUser)
    }
}

/// The caller's verified claims **when present** — `Some(claims)` for a
/// valid bearer, `None` otherwise. Never rejects, so a handler can run a
/// **record-level** authorization pass ([`authorize_record`]) only when
/// enforcement is on (behind the blanket guard a token is guaranteed).
#[derive(Debug, Clone, Default)]
pub struct MaybeAuthUser(pub Option<Claims>);

impl MaybeAuthUser {
    /// The verified claims if a valid token was presented.
    #[must_use]
    pub fn claims(&self) -> Option<&Claims> {
        self.0.as_ref()
    }

    /// The caller as a bulk job's `params` keep it, so the worker takes
    /// the record-level decisions the caller's own requests would get;
    /// `null` with no token. The session id and the display name decide
    /// nothing and are left out.
    #[must_use]
    pub fn to_job_param(&self) -> serde_json::Value {
        let claims = self.0.as_ref().map(|c| Claims {
            sid: String::new(),
            name: String::new(),
            ..c.clone()
        });
        serde_json::to_value(claims).unwrap_or_default()
    }

    /// The caller [`Self::to_job_param`] stored. Absent or unreadable is
    /// no caller, which every record-level decision refuses while
    /// `PERSON_REQUIRE_AUTH` is on.
    #[must_use]
    pub fn from_job_param(stored: Option<&serde_json::Value>) -> Self {
        Self(stored.and_then(|v| serde_json::from_value(v.clone()).ok()))
    }
}

impl<S> FromRequestParts<S> for MaybeAuthUser
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(MaybeAuthUser(request_claims(&parts.headers).await.ok()))
    }
}

/// The process-wide **hot-reloadable** token verifier.
///
/// Built lazily from `PERSON_PASETO_KEYS` on first use; [`init`] swaps
/// in the boot-time fetched key set and [`spawn_key_refresh`] swaps in a
/// re-fetched one periodically, so **a key rotation at the auth service
/// is picked up without restarting this service**. Every verification
/// path — the blanket guard and the `AuthUser` / `MaybeAuthUser`
/// extractors — reads this one holder, so they can never disagree about
/// which keys are current.
#[cfg(feature = "paseto")]
static VERIFIER: OnceLock<ReloadableVerifier> = OnceLock::new();

/// The process-wide reloadable verifier. Take a snapshot per request
/// with `verifier().current()`.
#[cfg(feature = "paseto")]
#[must_use]
pub fn verifier() -> &'static ReloadableVerifier {
    VERIFIER.get_or_init(|| ReloadableVerifier::new(super::state::verifier_from_env()))
}

/// Seed [`verifier`] before the app serves traffic (call once from
/// boot). With `PERSON_PASETO_KEYS_URL` set, the published key set is
/// fetched over HTTP once and swapped in; on failure — or with the URL
/// unset — the env-built verifier stands, so the service always boots.
// `async` in every feature shape so `app.rs` has one call site; only the
// `paseto` half awaits (the key fetch).
#[allow(clippy::unused_async)]
pub async fn init() {
    #[cfg(feature = "paseto")]
    init_paseto().await;
    #[cfg(feature = "keycloak")]
    init_keycloak();
}

/// Seed the PASETO [`verifier`] (the `paseto` half of [`init`]).
#[cfg(feature = "paseto")]
async fn init_paseto() {
    if std::env::var("PERSON_PASETO_KEYS_URL").is_ok_and(|u| !u.trim().is_empty()) {
        verifier().store(super::state::verifier_from_env_or_fetch().await);
    }
}

/// The process-wide Keycloak verifier, present only when
/// `PERSON_KEYCLOAK_URL` is set and valid.
#[cfg(feature = "keycloak")]
static KEYCLOAK: OnceLock<authentication_verifier::keycloak::KeycloakVerifier> = OnceLock::new();

/// The Keycloak verifier, or `None` when Keycloak is not configured (or was
/// configured badly — see [`init_keycloak`]).
#[cfg(feature = "keycloak")]
#[must_use]
pub fn keycloak_verifier() -> Option<&'static authentication_verifier::keycloak::KeycloakVerifier> {
    KEYCLOAK.get()
}

/// Build the Keycloak verifier from `PERSON_KEYCLOAK_*`. Fail-closed and
/// non-fatal, like the PASETO key loaders: a missing URL leaves Keycloak
/// off; a malformed configuration logs an error and leaves it off
/// (Keycloak tokens are then rejected), and the service still boots.
/// Must run inside the Tokio runtime (discovery starts in the background).
#[cfg(feature = "keycloak")]
fn init_keycloak() {
    use authentication_verifier::keycloak::{KeycloakSettings, KeycloakVerifier};
    if KEYCLOAK.get().is_some() {
        return;
    }
    match KeycloakSettings::from_env("PERSON") {
        Ok(None) => {}
        Ok(Some(settings)) => {
            let issuer = settings.expected_issuer();
            match KeycloakVerifier::new(settings) {
                Ok(verifier) => {
                    let _ = KEYCLOAK.set(verifier);
                    tracing::info!(%issuer, "auth: Keycloak access tokens accepted");
                }
                Err(error) => {
                    tracing::error!(%error, "auth: Keycloak configuration rejected; Keycloak tokens will be refused");
                }
            }
        }
        Err(error) => {
            tracing::error!(%error, "auth: PERSON_KEYCLOAK_* is invalid; Keycloak tokens will be refused");
        }
    }
}

/// Default key-set refresh interval (seconds) when
/// `PERSON_PASETO_KEYS_REFRESH_SECS` is unset. One hour: rotation is
/// infrequent, so a slow poll suffices.
#[cfg(feature = "paseto")]
const KEY_REFRESH_DEFAULT_SECS: u64 = 3600;

/// Spawn the background loop that re-fetches the published key set from
/// `PERSON_PASETO_KEYS_URL` and swaps it into the live [`verifier`].
///
/// A failed fetch **keeps the current key set** — a transient
/// auth-service outage must not lock every caller out. Interval from
/// `PERSON_PASETO_KEYS_REFRESH_SECS` (default
/// `KEY_REFRESH_DEFAULT_SECS`); `0` disables the loop. A no-op when
/// the URL is unset, since an env-supplied key set has nothing to
/// re-fetch.
pub fn spawn_key_refresh() {
    #[cfg(feature = "paseto")]
    spawn_paseto_key_refresh();
}

/// The `paseto` half of [`spawn_key_refresh`].
#[cfg(feature = "paseto")]
fn spawn_paseto_key_refresh() {
    let Some(url) = std::env::var("PERSON_PASETO_KEYS_URL")
        .ok()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
    else {
        return;
    };
    let secs = std::env::var("PERSON_PASETO_KEYS_REFRESH_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(KEY_REFRESH_DEFAULT_SECS);
    if secs == 0 {
        return;
    }
    let issuer = super::state::env_or("PERSON_TOKEN_ISSUER", super::state::DEFAULT_ISSUER);
    let audience = super::state::env_or("PERSON_TOKEN_AUDIENCE", super::state::DEFAULT_AUDIENCE);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(secs));
        ticker.tick().await; // the first tick is immediate — skip it
        loop {
            ticker.tick().await;
            match Verifier::from_paseto_keys_url(&url, &issuer, &audience).await {
                Ok(fetched) => {
                    tracing::info!(keys = fetched.key_count(), "refreshed PASETO key set");
                    verifier().store(fetched);
                }
                Err(error) => {
                    tracing::warn!(%error, "PASETO key-set refresh failed; keeping current keys");
                }
            }
        }
    });
    tracing::info!(secs, "polling PERSON_PASETO_KEYS_URL for key rotation");
}

/// Re-read the ABAC policy from the environment and swap it into the
/// live [`policy`] holder. A malformed policy falls back to the built-in
/// default, so a bad edit can never leave the service unprotected.
pub fn reload_policy() {
    policy().store(policy_from_env());
    tracing::info!("ABAC policy reloaded");
}

/// How often the policy-file watcher polls for a change (seconds).
const POLICY_WATCH_SECS: u64 = 15;

/// Spawn the background task that hot-reloads the ABAC policy when
/// `PERSON_ABAC_POLICY_FILE` changes on disk, so an operator can edit
/// the policy and have it take effect without a restart. Polls the
/// file's mtime (not an OS notify — this stays dependency-light).
///
/// A no-op when the variable is unset: an inline `PERSON_ABAC_POLICY`
/// (or the built-in default) has nothing to watch, and environment
/// variables do not change under a running process.
pub fn spawn_policy_watcher() {
    let Some(path) = std::env::var("PERSON_ABAC_POLICY_FILE")
        .ok()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
    else {
        return;
    };
    tokio::spawn(async move {
        let mut last = file_mtime(&path);
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(POLICY_WATCH_SECS));
        ticker.tick().await; // skip the immediate first tick
        loop {
            ticker.tick().await;
            let now = file_mtime(&path);
            if now != last {
                last = now;
                reload_policy();
            }
        }
    });
    tracing::info!(
        secs = POLICY_WATCH_SECS,
        "watching PERSON_ABAC_POLICY_FILE for changes"
    );
}

/// The last-modified time of `path`, or `None` when it cannot be read
/// (missing file, permission error, platform without mtime).
fn file_mtime(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// Whether blanket enforcement is on, cached from `PERSON_REQUIRE_AUTH`
/// on first use (mirrors what `EnforcementState` snapshots at router
/// construction). Used by [`authorize_record`] so a handler's
/// record-level pass is gated the same way as the blanket guard.
#[must_use]
pub fn require_auth() -> bool {
    static FLAG: OnceLock<bool> = OnceLock::new();
    *FLAG.get_or_init(require_auth_from_env)
}

/// The process-wide **hot-reloadable** ABAC policy — the one the
/// blanket guard and every handler-level record check read. Take a
/// snapshot per request with `policy().current()`; [`reload_policy`]
/// swaps it at runtime, so a policy edit needs no restart.
#[must_use]
pub fn policy() -> &'static ReloadablePolicy {
    static POLICY: OnceLock<ReloadablePolicy> = OnceLock::new();
    POLICY.get_or_init(|| ReloadablePolicy::new(policy_from_env()))
}

/// Derive the **record-level resource attributes** of a stored person
/// for the ABAC decision (`authorization-attributes.md` §9). Maps the
/// record's coarse status to `resource.<key>` tokens a policy matches:
///
/// | Resource key | From | Tokens |
/// |---|---|---|
/// | `resource.active` | `Person::active` | `true` / `false` |
/// | `resource.deceased` | `Person::deceased` | `true` / `false` |
/// | `resource.managing_org` | `Person::managing_organization` | the org `pid` (present only when set) |
///
/// A deployment can then write e.g. "deny write on a deceased person's
/// record unless `access=admin`", or "deny read unless
/// `resource.managing_org` is in the caller's orgs". No schema change —
/// these are existing fields.
#[must_use]
pub fn person_resource_attrs(person: &Person) -> BTreeMap<String, Vec<String>> {
    let mut attrs = BTreeMap::new();
    attrs.insert("active".to_string(), vec![person.active.to_string()]);
    attrs.insert("deceased".to_string(), vec![person.deceased.to_string()]);
    if let Some(org) = person.managing_organization {
        attrs.insert("managing_org".to_string(), vec![org.to_string()]);
    }
    attrs
}

/// Environment attributes for the current request, for the `env.*`
/// policy namespace (`authorization-attributes.md` §10): `env.hour`
/// (UTC 0–23) and `env.after_hours` (true outside 08:00–17:59 UTC).
/// Derived at the service edge so the engine stays deterministic.
#[must_use]
pub fn request_env_attrs() -> BTreeMap<String, Vec<String>> {
    use chrono::Timelike;
    env_attrs_at(chrono::Utc::now().hour())
}

/// Pure derivation of [`request_env_attrs`] for a given UTC `hour`, so it
/// is unit-testable without a clock.
#[must_use]
fn env_attrs_at(hour: u32) -> BTreeMap<String, Vec<String>> {
    let after_hours = !(8..18).contains(&hour);
    let mut env = BTreeMap::new();
    env.insert("hour".to_string(), vec![hour.to_string()]);
    env.insert("after_hours".to_string(), vec![after_hours.to_string()]);
    env
}

/// **Record-level** authorization for a handler that has loaded the
/// target person: evaluate the policy with the record's resource
/// attributes ([`person_resource_attrs`]) and the request's environment
/// attributes ([`request_env_attrs`]). A finer, second pass on top of
/// the coarse blanket guard.
///
/// Gated on `PERSON_REQUIRE_AUTH`: a no-op when enforcement is off;
/// when on, the blanket guard guarantees a token, so absent claims are a
/// `401` fail-safe. On an **allow**, returns the decision's
/// **obligations** (e.g. `["mask"]`) for the handler to honour.
///
/// # Errors
///
/// `401` if enforcement is on but no verified claims are present. `403`
/// if the policy denies the action given the record's / request's
/// attributes (the message names the deciding rule).
pub fn authorize_record(
    caller: &MaybeAuthUser,
    action: Action,
    resource: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<String>, (StatusCode, String)> {
    if !require_auth() {
        return Ok(Vec::new());
    }
    let claims = caller
        .claims()
        .ok_or((StatusCode::UNAUTHORIZED, "missing bearer token".to_string()))?;
    let decision = policy().current().evaluate_with_context(
        claims,
        action,
        ENTITY,
        resource,
        &request_env_attrs(),
    );
    if decision.allowed {
        Ok(decision.obligations)
    } else {
        Err((StatusCode::FORBIDDEN, decision.reason))
    }
}

/// Authorize replacing the whole stored `person` (UPD-2): `write` on its
/// attributes, for a caller from whom no field the replacement writes is
/// masked, on the write or on the read. A no-op when `PERSON_REQUIRE_AUTH`
/// is off, like [`authorize_record`].
///
/// # Errors
///
/// `401` with no verified claims; `403` when the policy denies the write or
/// masks the record for the caller.
pub fn authorize_replacement(
    caller: &MaybeAuthUser,
    person: &Person,
) -> Result<(), (StatusCode, String)> {
    let attrs = person_resource_attrs(person);
    let mut obligations = authorize_record(caller, Action::Write, &attrs)?;
    obligations.extend(authorize_record(caller, Action::Read, &attrs).unwrap_or_default());
    if crate::privacy::hides_replaced_fields(&MaskPlan::from_obligations(&obligations)) {
        return Err((
            StatusCode::FORBIDDEN,
            "this person is masked for the caller, so it may not be replaced".to_string(),
        ));
    }
    Ok(())
}

/// SEC-G3 — **read visibility** of one person for an aggregate read
/// (`search`), mirroring the case service's reference helper. Returns
/// `Some(obligations)` when the caller may read the record (with any
/// `mask` obligation to honour), or `None` when the policy denies the
/// read — in which case the record must be **omitted** from the result
/// so an unauthorised caller never even learns it exists (rather than
/// `403`-ing the whole page). A no-op-`Some(vec![])` when
/// `PERSON_REQUIRE_AUTH` is off, so the aggregate paths keep today's
/// behaviour until enforcement is switched on.
#[must_use]
pub fn read_visibility(caller: &MaybeAuthUser, person: &Person) -> Option<Vec<String>> {
    authorize_record(caller, Action::Read, &person_resource_attrs(person)).ok()
}

/// Build a [`AuditContext`](crate::db::AuditContext) for a mutating
/// request from the caller's verified claims (SEC-B8): `user_id` is the
/// bearer `sub` when a valid token was presented, falling back to the
/// `"system"` actor when the caller is anonymous (enforcement off, or a
/// public/internal path) — the same fallback
/// [`AuditContext::default()`](crate::db::AuditContext) already uses,
/// spelled out here so the repository never has to fabricate an actor
/// itself. `client` is the address [`ClientAddr`] resolved, which believes
/// `X-Forwarded-For` only from a peer listed in `TRUSTED_PROXIES`. No
/// per-request user-agent capture exists in this crate yet, so that stays
/// `None`.
#[must_use]
pub fn audit_context_of(
    caller: &MaybeAuthUser,
    ClientAddr(client): ClientAddr,
) -> crate::db::AuditContext {
    crate::db::AuditContext {
        user_id: caller
            .claims()
            .map(|c| c.sub.clone())
            .or_else(|| Some("system".to_string())),
        ip_address: client.map(|address| address.to_string()),
        user_agent: None,
    }
}

/// `GET /api/whoami` — echo the verified claims of the bearer token.
/// Returns `401` when the token is missing, malformed, or fails
/// verification. Useful for confirming peer PASETO verification end to
/// end.
#[utoipa::path(
    get,
    path = "/api/whoami",
    tag = "auth",
    responses(
        (status = 200, description = "Verified token claims"),
        (status = 401, description = "Missing or invalid bearer token"),
    ),
    security(("bearer" = [])),
)]
pub async fn whoami(AuthUser(claims): AuthUser) -> impl IntoResponse {
    Json(claims)
}

/// DB-free, fully in-process pins for the bearer-verification path. A
/// throwaway Ed25519 key mints PASETO `v4.public` tokens and a matching
/// key set, so valid / missing / non-bearer / expired / tampered /
/// no-key cases are exercised without the auth service or a network.
#[cfg(all(test, feature = "paseto"))]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ed25519_dalek::SigningKey;
    use rusty_paseto::core::{
        Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4,
    };

    /// Issuer the test tokens and verifier agree on.
    const ISSUER: &str = "authentication-service";
    /// Audience the test tokens and verifier agree on.
    const AUDIENCE: &str = "main-x-service";
    /// Key id stamped in the token footer and published in the key set.
    const KID: &str = "test-key-1";
    /// A throwaway Ed25519 seed, used only to mint test tokens and a
    /// matching key set in-process. Not a secret — never used in
    /// production.
    const SEED: [u8; 32] = [
        7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7,
        7, 7,
    ];

    /// Build a key set from the test public key, the same way the auth
    /// service publishes it at `/.well-known/paseto-keys`.
    fn test_keys() -> serde_json::Value {
        let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
        serde_json::json!({
            "keys": [{
                "kty": "OKP", "crv": "Ed25519", "use": "sig",
                "kid": KID, "x": URL_SAFE_NO_PAD.encode(public),
            }]
        })
    }

    /// Mint a signed PASETO `v4.public` token for the test identity with
    /// [`KID`] in the footer and `exp` set `exp_offset_secs` from a fixed
    /// `iat` (negative offsets produce an already-expired token).
    fn sign(exp_offset_secs: i64) -> String {
        sign_with_attrs(exp_offset_secs, &[])
    }

    /// Like [`sign`], with the given ABAC subject attributes minted into
    /// the token's `attrs` claim (e.g. `&[("access", &["write"])]`).
    fn sign_with_attrs(exp_offset_secs: i64, attrs: &[(&str, &[&str])]) -> String {
        let iat: i64 = 1_700_000_000;
        let claims = Claims {
            sub: "11111111-1111-1111-1111-111111111111".into(),
            email: "alice@example.com".into(),
            name: "Alice".into(),
            iss: ISSUER.into(),
            aud: AUDIENCE.into(),
            exp: iat + exp_offset_secs,
            iat,
            nbf: None,
            sid: "test-sid".into(),
            scope: Vec::new(),
            roles: Vec::new(),
            attrs: attrs
                .iter()
                .map(|(key, values)| {
                    (
                        (*key).to_string(),
                        values.iter().map(ToString::to_string).collect(),
                    )
                })
                .collect(),
        };
        let keypair = SigningKey::from_bytes(&SEED).to_keypair_bytes();
        let key = Key::<64>::from(keypair);
        let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
        let payload = serde_json::to_string(&claims).expect("serialize claims");
        let footer = format!(r#"{{"kid":"{KID}"}}"#);
        let mut builder = Paseto::<V4, Public>::builder();
        builder.set_payload(Payload::from(payload.as_str()));
        builder.set_footer(Footer::from(footer.as_str()));
        builder.try_sign(&private).expect("sign")
    }

    /// The verifier the tests share, built from the in-process key set.
    fn verifier() -> Verifier {
        Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).expect("key set builds")
    }

    /// Wrap a token in a `HeaderMap` with `Authorization: Bearer <token>`.
    fn bearer(token: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        h
    }

    #[test]
    fn test_valid_token_yields_claims() {
        let token = sign(10_000_000_000);
        let claims = bearer_claims(&bearer(&token), &verifier()).expect("valid token verifies");
        assert_eq!(claims.sub, "11111111-1111-1111-1111-111111111111");
        assert_eq!(claims.email, "alice@example.com");
        assert_eq!(claims.iss, ISSUER);
        assert_eq!(claims.aud, AUDIENCE);
    }

    #[test]
    fn test_missing_header_is_401() {
        let err = bearer_claims(&HeaderMap::new(), &verifier()).unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn test_non_bearer_header_is_401() {
        let mut h = HeaderMap::new();
        h.insert(
            axum::http::header::AUTHORIZATION,
            "Basic abc123".parse().unwrap(),
        );
        assert_eq!(
            bearer_claims(&h, &verifier()).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn test_expired_token_is_401() {
        let token = sign(-60);
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier()).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn test_tampered_token_is_401() {
        let mut token = sign(10_000_000_000);
        let last = token.pop().unwrap();
        token.push(if last == 'a' { 'b' } else { 'a' });
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier()).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn test_empty_key_set_rejects_valid_token() {
        let empty = serde_json::json!({ "keys": [] });
        let no_keys =
            Verifier::from_paseto_keys_value(&empty, ISSUER, AUDIENCE).expect("empty set builds");
        let token = sign(10_000_000_000);
        assert_eq!(
            bearer_claims(&bearer(&token), &no_keys).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// `parse_bool` accepts the documented truthy set and rejects the
    /// rest (including empty, `0`, and junk) — the
    /// `PERSON_REQUIRE_AUTH` flag semantics from
    /// `agents/share/jwt-enforcement.md`.
    #[test]
    fn test_parse_bool_truthy_and_falsy() {
        for truthy in ["1", "true", "TRUE", "Yes", "on", " on ", "ON"] {
            assert!(parse_bool(truthy), "{truthy:?} should parse true");
        }
        for falsy in ["", " ", "0", "false", "no", "off", "junk", "2"] {
            assert!(!parse_bool(falsy), "{falsy:?} should parse false");
        }
    }

    /// The default policy the enforcement tests share (what an
    /// unconfigured service uses).
    fn policy() -> Policy {
        Policy::default_policy()
    }

    /// Enforcement off ⇒ a protected path passes with no token
    /// (default-off keeps today's behaviour) — for reads and mutations
    /// alike (no authn and no authz when the flag is off).
    #[test]
    fn test_enforce_off_allows_without_token() {
        let (verifier, policy) = (verifier(), policy());
        for method in [Method::GET, Method::POST, Method::DELETE] {
            assert!(
                enforce(
                    false,
                    &method,
                    "/api/persons",
                    &HeaderMap::new(),
                    &verifier,
                    &policy
                )
                .is_ok(),
                "{method} should pass with enforcement off"
            );
        }
    }

    /// SEC-G8 — the default-off **exposure pin**. With `PERSON_REQUIRE_AUTH`
    /// off (the shipped default), the most sensitive reads — a person's PII,
    /// the GDPR export, the audit trail, and the `same_identity`
    /// cross-service links — are **open without a token**. This is by design
    /// (see `agents/share/security.md` §4), but it means **activation is a
    /// tracked release gate**: a deployment exposed to untrusted callers
    /// MUST set the flag before it is reachable. This test documents that
    /// exposure explicitly so flipping the default cannot happen silently.
    #[test]
    fn default_off_exposes_sensitive_reads_activation_is_a_release_gate() {
        let (verifier, policy) = (verifier(), policy());
        let no_token = HeaderMap::new();
        let pid = "0c4f1e2a-0000-4000-8000-000000000001";
        for path in [
            format!("/api/persons/{pid}"),        // a person's PII
            format!("/api/persons/{pid}/export"), // GDPR export
            format!("/api/persons/{pid}/audit"),  // audit trail
            "/api/audit/recent".to_string(),      // system-wide audit
            format!("/api/persons/{pid}/links"),  // same_identity cross-service links
        ] {
            assert!(
                enforce(false, &Method::GET, &path, &no_token, &verifier, &policy).is_ok(),
                "SEC-G8: with the flag OFF, {path} is open without a token (activation is the gate)"
            );
        }
    }

    /// Enforcement on ⇒ every allow-listed public path (health/ping,
    /// `OpenAPI` doc, Swagger UI, Prometheus metrics) still passes
    /// without a token.
    #[test]
    fn test_enforce_on_allows_public_paths() {
        let (verifier, policy) = (verifier(), policy());
        for path in PUBLIC_PATHS {
            assert!(
                enforce(
                    true,
                    &Method::GET,
                    path,
                    &HeaderMap::new(),
                    &verifier,
                    &policy
                )
                .is_ok(),
                "{path} should be public"
            );
        }
        for path in ["/swagger-ui", "/swagger-ui/index.html"] {
            assert!(
                enforce(
                    true,
                    &Method::GET,
                    path,
                    &HeaderMap::new(),
                    &verifier,
                    &policy
                )
                .is_ok(),
                "{path} should be public"
            );
        }
    }

    /// Enforcement on, protected path, no token ⇒ `401`.
    #[test]
    fn test_enforce_on_protected_without_token_is_401() {
        let err = enforce(
            true,
            &Method::GET,
            "/api/persons",
            &HeaderMap::new(),
            &verifier(),
            &policy(),
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// Enforcement on, protected path, valid token ⇒ a read passes.
    #[test]
    fn test_enforce_on_protected_with_valid_token_is_ok() {
        let token = sign(10_000_000_000);
        assert!(
            enforce(
                true,
                &Method::GET,
                "/api/persons",
                &bearer(&token),
                &verifier(),
                &policy()
            )
            .is_ok()
        );
    }

    /// Enforcement on, protected path, expired token ⇒ `401`.
    #[test]
    fn test_enforce_on_protected_with_expired_token_is_401() {
        let token = sign(-60);
        let err = enforce(
            true,
            &Method::GET,
            "/api/persons",
            &bearer(&token),
            &verifier(),
            &policy(),
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// Enforcement on, protected path, tampered token ⇒ `401`.
    #[test]
    fn test_enforce_on_protected_with_tampered_token_is_401() {
        let mut token = sign(10_000_000_000);
        let last = token.pop().unwrap();
        token.push(if last == 'a' { 'b' } else { 'a' });
        let err = enforce(
            true,
            &Method::GET,
            "/api/persons",
            &bearer(&token),
            &verifier(),
            &policy(),
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// Action derivation (`authorization-attributes.md` §2): safe
    /// methods read; DELETE deletes; the crate's destructive named
    /// POSTs (merge / deduplicate / import) are destructive, not
    /// write; every other POST/PUT/PATCH writes.
    #[test]
    fn test_derive_action_matrix() {
        for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert_eq!(derive_action(&method, "/api/persons"), Action::Read);
        }
        assert_eq!(
            derive_action(&Method::DELETE, "/api/persons/1"),
            Action::Delete
        );
        for path in [
            "/api/persons/merge",
            "/api/persons/deduplicate",
            "/api/persons/import",
        ] {
            assert_eq!(derive_action(&Method::POST, path), Action::Destructive);
        }
        // SEC-G6: a trailing slash must not downgrade a destructive POST.
        for path in [
            "/api/x/merge/",
            "/api/x/merge//",
            "/api/x/deduplicate/",
            "/api/x/import/",
        ] {
            assert_eq!(
                derive_action(&Method::POST, path),
                Action::Destructive,
                "{path}"
            );
        }
        assert_eq!(derive_action(&Method::POST, "/api/persons"), Action::Write);
        assert_eq!(
            derive_action(&Method::POST, "/api/persons/check-duplicates"),
            Action::Write
        );
        assert_eq!(derive_action(&Method::PUT, "/api/persons/1"), Action::Write);
        assert_eq!(
            derive_action(&Method::PATCH, "/api/persons/1"),
            Action::Write
        );
        // GET on a destructive-suffixed path is still a read — only
        // POST consults the suffix list.
        assert_eq!(
            derive_action(&Method::GET, "/api/persons/merge"),
            Action::Read
        );
    }

    /// ABAC default policy, empty `attrs` ⇒ GET allowed, POST `403`
    /// (default allow-read / deny-mutation).
    #[test]
    fn test_abac_empty_attrs_reads_but_cannot_write() {
        let (verifier, policy) = (verifier(), policy());
        let token = sign_with_attrs(10_000_000_000, &[]);
        assert!(
            enforce(
                true,
                &Method::GET,
                "/api/persons",
                &bearer(&token),
                &verifier,
                &policy
            )
            .is_ok()
        );
        let err = enforce(
            true,
            &Method::POST,
            "/api/persons",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);
    }

    /// ABAC `access=write` ⇒ POST/PUT allowed; DELETE and the merge
    /// POST still `403` (write is not destructive).
    #[test]
    fn test_abac_access_write_writes_but_not_destructive() {
        let (verifier, policy) = (verifier(), policy());
        let token = sign_with_attrs(10_000_000_000, &[("access", &["write"])]);
        for method in [Method::POST, Method::PUT] {
            assert!(
                enforce(
                    true,
                    &method,
                    "/api/persons",
                    &bearer(&token),
                    &verifier,
                    &policy
                )
                .is_ok(),
                "{method} should be allowed for access=write"
            );
        }
        let delete = enforce(
            true,
            &Method::DELETE,
            "/api/persons/1",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(delete.0, StatusCode::FORBIDDEN);
        let merge = enforce(
            true,
            &Method::POST,
            "/api/persons/merge",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(merge.0, StatusCode::FORBIDDEN);
    }

    /// ABAC `access=admin` ⇒ DELETE and the destructive named POSTs
    /// are allowed (destructive covers delete).
    #[test]
    fn test_abac_access_admin_allows_destructive() {
        let (verifier, policy) = (verifier(), policy());
        let token = sign_with_attrs(10_000_000_000, &[("access", &["admin"])]);
        assert!(
            enforce(
                true,
                &Method::DELETE,
                "/api/persons/1",
                &bearer(&token),
                &verifier,
                &policy
            )
            .is_ok()
        );
        for path in ["/api/persons/merge", "/api/persons/deduplicate"] {
            assert!(
                enforce(
                    true,
                    &Method::POST,
                    path,
                    &bearer(&token),
                    &verifier,
                    &policy
                )
                .is_ok(),
                "{path} should be allowed for access=admin"
            );
        }
    }

    /// ABAC `svc=true` (machine peer) ⇒ everything is allowed.
    #[test]
    fn test_abac_svc_true_allows_everything() {
        let (verifier, policy) = (verifier(), policy());
        let token = sign_with_attrs(10_000_000_000, &[("svc", &["true"])]);
        for (method, path) in [
            (Method::GET, "/api/persons"),
            (Method::POST, "/api/persons"),
            (Method::PUT, "/api/persons/1"),
            (Method::DELETE, "/api/persons/1"),
            (Method::POST, "/api/persons/merge"),
            (Method::POST, "/api/persons/deduplicate"),
        ] {
            assert!(
                enforce(true, &method, path, &bearer(&token), &verifier, &policy).is_ok(),
                "{method} {path} should be allowed for svc=true"
            );
        }
    }

    /// A configured deny rule ahead of an allow rule wins
    /// (first-match-wins pin, through the guard).
    #[test]
    fn test_abac_configured_deny_beats_later_allow() {
        let verifier = verifier();
        let policy = Policy::from_json(
            r#"{ "rules": [
                { "effect": "deny",  "actions": ["write"], "when": { "dept": ["oncology"] } },
                { "effect": "allow", "actions": ["write"], "when": { "access": ["write"] } }
            ] }"#,
        )
        .expect("policy parses");
        let denied = sign_with_attrs(
            10_000_000_000,
            &[("access", &["write"]), ("dept", &["oncology"])],
        );
        let err = enforce(
            true,
            &Method::POST,
            "/api/persons",
            &bearer(&denied),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        let allowed = sign_with_attrs(10_000_000_000, &[("access", &["write"])]);
        assert!(
            enforce(
                true,
                &Method::POST,
                "/api/persons",
                &bearer(&allowed),
                &verifier,
                &policy
            )
            .is_ok()
        );
    }

    /// 401 vs 403: missing/bad credential is `401`; a valid credential
    /// the policy denies is `403` with the deciding-rule reason.
    #[test]
    fn test_abac_401_versus_403_distinction() {
        let (verifier, policy) = (verifier(), policy());
        let no_token = enforce(
            true,
            &Method::POST,
            "/api/persons",
            &HeaderMap::new(),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(no_token.0, StatusCode::UNAUTHORIZED);
        let token = sign_with_attrs(10_000_000_000, &[]);
        let denied = enforce(
            true,
            &Method::POST,
            "/api/persons",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(denied.0, StatusCode::FORBIDDEN);
        assert_eq!(denied.1, "default deny");
    }

    /// `policy_from_env` never breaks boot: bad inline JSON falls back
    /// to the built-in default policy (the pure fallback path it takes
    /// on parse failure is `Policy::default_policy()`).
    #[test]
    fn test_policy_from_env_bad_json_falls_back_to_default() {
        assert!(Policy::from_json("{ not json").is_err());
        assert_eq!(
            Policy::from_json("{ not json").unwrap_or_else(|_| Policy::default_policy()),
            Policy::default_policy()
        );
    }

    // ---- Boot-time key-set fetch (`PERSON_PASETO_KEYS_URL`, T-1c) ----

    use crate::api::rest::state::verifier_from_url_or_env;

    /// Serve `test_keys()` from a local ephemeral-port HTTP listener,
    /// the way the auth service publishes `/.well-known/paseto-keys`.
    /// Returns the full key-set URL; the server task lives until the
    /// test process exits.
    async fn serve_test_keys() -> String {
        let router = axum::Router::new().route(
            "/.well-known/paseto-keys",
            axum::routing::get(|| async { Json(test_keys()) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            axum::serve(listener, router).await.expect("serve keys");
        });
        format!("http://{addr}/.well-known/paseto-keys")
    }

    /// URL unset ⇒ the env-key-set path: with no `PERSON_PASETO_KEYS`
    /// pointing at the test key, a token signed by it is rejected (and
    /// the builder never panics).
    #[tokio::test]
    async fn test_fetch_builder_without_url_uses_env_path() {
        let v = verifier_from_url_or_env(None, ISSUER, AUDIENCE).await;
        let token = sign(10_000_000_000);
        assert_eq!(
            bearer_claims(&bearer(&token), &v).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// URL set and reachable ⇒ the fetched key set wins: a token signed
    /// by the served key verifies end to end.
    #[tokio::test]
    async fn test_fetch_builder_fetches_key_set_from_url() {
        let url = serve_test_keys().await;
        let v = verifier_from_url_or_env(Some(&url), ISSUER, AUDIENCE).await;
        assert_eq!(v.key_count(), 1);
        let token = sign(10_000_000_000);
        let claims = bearer_claims(&bearer(&token), &v).expect("token from fetched key verifies");
        assert_eq!(claims.sub, "11111111-1111-1111-1111-111111111111");
        assert_eq!(claims.iss, ISSUER);
        assert_eq!(claims.aud, AUDIENCE);
    }

    /// URL set but unreachable (bind an ephemeral port, note it, drop
    /// the listener) ⇒ the builder falls back to the env-key-set path
    /// without panicking, so the service always boots: the test-key
    /// token is rejected exactly as on the env path.
    #[tokio::test]
    async fn test_fetch_builder_falls_back_on_fetch_failure() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        drop(listener);
        let url = format!("http://{addr}/.well-known/paseto-keys");
        let v = verifier_from_url_or_env(Some(&url), ISSUER, AUDIENCE).await;
        let token = sign(10_000_000_000);
        assert_eq!(
            bearer_claims(&bearer(&token), &v).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// The record-level resource-attribute derivation maps a person's
    /// coarse status to the `resource.*` tokens a policy matches
    /// (`authorization-attributes.md` §9).
    #[test]
    fn person_resource_attrs_maps_status_fields() {
        use crate::models::Gender;
        use crate::models::person::HumanName;
        let mut person = Person::new(
            HumanName {
                use_type: None,
                family: "Smith".to_string(),
                given: vec!["John".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Male,
        );
        person.active = true;
        person.deceased = true;
        let org = uuid::Uuid::new_v4();
        person.managing_organization = Some(org);

        let attrs = person_resource_attrs(&person);
        assert_eq!(attrs["active"], vec!["true".to_string()]);
        assert_eq!(attrs["deceased"], vec!["true".to_string()]);
        assert_eq!(attrs["managing_org"], vec![org.to_string()]);

        // No managing org ⇒ the key is omitted.
        person.managing_organization = None;
        assert!(!person_resource_attrs(&person).contains_key("managing_org"));
    }

    /// The environment-attribute derivation flags working vs after hours.
    #[test]
    fn env_attrs_at_flags_after_hours() {
        for hour in 8..18 {
            assert_eq!(env_attrs_at(hour)["after_hours"], vec!["false".to_string()]);
        }
        for hour in [0, 7, 18, 23] {
            assert_eq!(env_attrs_at(hour)["after_hours"], vec!["true".to_string()]);
        }
    }

    /// SEC-B8: `audit_context_of` carries the bearer `sub` as the actor
    /// when a valid token was presented, and falls back to `"system"` for
    /// an anonymous caller — never a fabricated identity, never a silently
    /// dropped one.
    #[test]
    fn audit_context_of_uses_the_real_actor_or_falls_back_to_system() {
        let claims = Claims {
            sub: "user-123".to_string(),
            email: "user-123@example.com".to_string(),
            name: "Test User".to_string(),
            iss: ISSUER.to_string(),
            aud: AUDIENCE.to_string(),
            exp: 0,
            iat: 0,
            nbf: None,
            sid: "test-sid".to_string(),
            scope: Vec::new(),
            roles: Vec::new(),
            attrs: std::collections::BTreeMap::new(),
        };
        let authenticated = MaybeAuthUser(Some(claims));
        assert_eq!(
            audit_context_of(&authenticated, ClientAddr(None))
                .user_id
                .as_deref(),
            Some("user-123"),
            "the real bearer sub is threaded, not \"system\""
        );

        let anonymous = MaybeAuthUser(None);
        assert_eq!(
            audit_context_of(&anonymous, ClientAddr(None))
                .user_id
                .as_deref(),
            Some("system"),
            "no caller ⇒ the legitimate \"system\" fallback"
        );
    }
}
