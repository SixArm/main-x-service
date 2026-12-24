//! Bearer-token authentication for the care-pathway API.
//!
//! [`AuthUser`] is an Axum extractor that pulls `Authorization: Bearer
//! <paseto>`, verifies the PASETO `v4.public` (Ed25519) signature, issuer,
//! audience and expiry against the
//! [authentication-service](../../../authentication/authentication-service-with-axum)
//! published key set, and yields the verified [`Claims`]. Verification is
//! stateless and offline — no database hit, no introspection call — so any
//! handler can require authentication by taking an `AuthUser` argument, and
//! a handler that wants the caller identity *when present* (e.g. to stamp
//! an audit `actor`) takes [`MaybeAuthUser`] instead.
//!
//! ## Key source
//!
//! The process-wide [`verifier`] is seeded at boot by [`init_from_env`]
//! (called from `App::after_routes` before serving) and configured from the
//! environment:
//!
//! - `CARE_PATHWAY_PASETO_KEYS_URL` — when set, the key set is **fetched
//!   over HTTP once at boot** via `Verifier::from_paseto_keys_url`
//!   (typically the auth service's `/.well-known/paseto-keys`). On success
//!   the fetched key set wins over `CARE_PATHWAY_PASETO_KEYS`; on failure a
//!   warning is logged and the env path below applies — the service always
//!   boots. There is no refresh loop; periodic re-fetch on key rotation is
//!   a future spec item.
//! - `CARE_PATHWAY_PASETO_KEYS` — the Ed25519 key set (JSON, OKP/Ed25519
//!   JWK form) the auth service publishes at `/.well-known/paseto-keys`.
//!   Absent ⇒ an empty key set, so every token is rejected (the service
//!   still boots).
//! - `CARE_PATHWAY_TOKEN_ISSUER` — expected `iss` (default
//!   `authentication-service`).
//! - `CARE_PATHWAY_TOKEN_AUDIENCE` — expected `aud` (default
//!   `main-x-service`).
//!
//! ## Blanket enforcement
//!
//! When `CARE_PATHWAY_REQUIRE_AUTH` is truthy (`1`/`true`/`yes`/`on`,
//! case-insensitive), the [`enforce`] decision — wired as an Axum
//! middleware layer in `src/app.rs` — requires a valid bearer token on
//! every route except the public health/ping, OpenAPI/Swagger, and
//! Prometheus metrics paths (see `is_public_path`). It is **off by
//! default**: unset/blank/junk
//! ⇒ today's behaviour, where the extractor is opt-in per handler and
//! `GET /api/care-pathways/whoami` proves end-to-end verification.
//! Activation is an operations decision once the SSO token flow is live;
//! see `agents/share/authentication-sessions.md` and
//! `agents/share/jwt-enforcement.md` for the family-wide contract.
//!
//! ## Authorization (ABAC)
//!
//! Inside the same guard — so it applies only when
//! `CARE_PATHWAY_REQUIRE_AUTH` is on — a verified token is further
//! checked against an **attribute-based access control** policy per
//! `agents/share/authorization-attributes.md`: the request's action is
//! derived from the HTTP method plus this crate's destructive named
//! POSTs ([`DESTRUCTIVE_POST_SUFFIXES`]), and the shared engine in the
//! `authentication-verifier` crate evaluates the policy over the
//! token's `attrs` claim. The policy is read once from
//! `CARE_PATHWAY_ABAC_POLICY` (inline JSON) or
//! `CARE_PATHWAY_ABAC_POLICY_FILE` (path) and cached process-wide
//! ([`policy`], mirroring [`require_auth`]); unset or unparsable ⇒ the
//! built-in default policy (`svc=true` ⇒ everything; `access=admin` ⇒
//! destructive+write; `access=write` ⇒ write; otherwise read-only) —
//! the service always boots. **401** = missing/bad credential; **403**
//! = valid credential, policy denied (body carries the deciding rule).

use std::sync::OnceLock;

use authentication_verifier::{Action, Claims, Policy, ReloadablePolicy};
#[cfg(feature = "paseto")]
use authentication_verifier::{ReloadableVerifier, Verifier};
use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};

/// The resource entity this crate guards, as seen by ABAC policies
/// (the `entity` pseudo-attribute in rule `when` clauses); matches the
/// family `EntityRef` entity-type naming
/// (`agents/share/cross-service-linking.md` §3).
pub const ENTITY: &str = "care_pathway";

/// Path suffixes of this crate's **destructive named POSTs** (per
/// `authorization-attributes.md` §2). The list is family-wide: record
/// **merge** (`POST /api/care-pathways/merge`) and **GDPR Art. 17
/// erasure** (`POST /api/care-pathways/{pid}/erase`) are live today;
/// `/deduplicate` (batch dedup scan) and `/import` (bulk import) are
/// declared ahead of those features landing so the guard is already
/// correct when they do. A POST whose path ends with one of these
/// derives [`Action::Destructive`] instead of [`Action::Write`];
/// `POST …/check-duplicates` deliberately does not match (`ends_with`,
/// not substring).
///
/// `/erase` is destructive rather than a write because it is
/// **irreversible**: unlike `DELETE /{pid}` (a reversible soft delete) it
/// destroys the payload and redacts the audit content, so it must require
/// `access=admin` under the default policy.
pub const DESTRUCTIVE_POST_SUFFIXES: [&str; 4] = ["/merge", "/deduplicate", "/import", "/erase"];

/// Default issuer expected in tokens (`iss`).
#[cfg(feature = "paseto")]
const DEFAULT_ISSUER: &str = "authentication-service";
/// Default audience expected in tokens (`aud`).
#[cfg(feature = "paseto")]
const DEFAULT_AUDIENCE: &str = "main-x-service";

/// The process-wide token verifier cell: seeded at boot by
/// [`init_from_env`] (which may fetch the key set over HTTP), else filled
/// lazily by [`verifier`] from the env key set.
#[cfg(feature = "paseto")]
static VERIFIER: OnceLock<ReloadableVerifier> = OnceLock::new();

/// The process-wide token verifier: whatever [`init_from_env`] seeded at
/// boot, or — when boot never ran (unit tests, tools) — built lazily from
/// the environment (see the module docs). Shared behind an `Arc` and
/// read-only.
#[cfg(feature = "paseto")]
#[must_use]
pub fn verifier() -> &'static ReloadableVerifier {
    VERIFIER.get_or_init(|| ReloadableVerifier::new(build_from_env()))
}

/// Seed the process-wide [`verifier`] at boot. When
/// `CARE_PATHWAY_PASETO_KEYS_URL` is set (non-blank), fetch the key set
/// over HTTP **once** — the fetched set wins over the env key set; on any
/// fetch failure, log a warning and fall back to the env path so the
/// service always boots. Unset/blank URL ⇒ the env path, exactly as
/// before. Idempotent: a no-op when the verifier is already built.
// `async` in every feature shape so `app.rs` has one call site; only the
// `paseto` half awaits (the key fetch).
#[allow(clippy::unused_async)]
pub async fn init_from_env() {
    #[cfg(feature = "paseto")]
    init_paseto().await;
    #[cfg(feature = "keycloak")]
    init_keycloak();
}

/// Seed the PASETO [`verifier`] (the `paseto` half of [`init_from_env`]).
#[cfg(feature = "paseto")]
async fn init_paseto() {
    if VERIFIER.get().is_some() {
        return;
    }
    let issuer = env_or("CARE_PATHWAY_TOKEN_ISSUER", DEFAULT_ISSUER);
    let audience = env_or("CARE_PATHWAY_TOKEN_AUDIENCE", DEFAULT_AUDIENCE);
    let keys_url = std::env::var("CARE_PATHWAY_PASETO_KEYS_URL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let built = build_verifier(keys_url.as_deref(), &issuer, &audience).await;
    // `store` rather than `set`: the holder may already exist (a lazy
    // `verifier()` call beat us here), and the boot-fetched key set
    // should win either way.
    verifier().store(built);
}

/// The process-wide Keycloak verifier, present only when
/// `CARE_PATHWAY_KEYCLOAK_URL` is set and valid.
#[cfg(feature = "keycloak")]
static KEYCLOAK: OnceLock<authentication_verifier::keycloak::KeycloakVerifier> = OnceLock::new();

/// The Keycloak verifier, or `None` when Keycloak is not configured (or was
/// configured badly — see [`init_keycloak`]).
#[cfg(feature = "keycloak")]
#[must_use]
pub fn keycloak_verifier() -> Option<&'static authentication_verifier::keycloak::KeycloakVerifier> {
    KEYCLOAK.get()
}

/// Build the Keycloak verifier from `CARE_PATHWAY_KEYCLOAK_*`. Fail-closed
/// and non-fatal, like the PASETO key loaders: a missing URL leaves
/// Keycloak off; a malformed configuration logs an error and leaves it off
/// (Keycloak tokens are then rejected), and the service still boots.
/// Must run inside the Tokio runtime (discovery starts in the background).
#[cfg(feature = "keycloak")]
fn init_keycloak() {
    use authentication_verifier::keycloak::{KeycloakSettings, KeycloakVerifier};
    if KEYCLOAK.get().is_some() {
        return;
    }
    match KeycloakSettings::from_env("CARE_PATHWAY") {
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
            tracing::error!(%error, "auth: CARE_PATHWAY_KEYCLOAK_* is invalid; Keycloak tokens will be refused");
        }
    }
}

/// Default key-set refresh interval (seconds) when
/// `CARE_PATHWAY_PASETO_KEYS_REFRESH_SECS` is unset. One hour: rotation
/// is infrequent, so a slow poll suffices.
#[cfg(feature = "paseto")]
const KEY_REFRESH_DEFAULT_SECS: u64 = 3600;

/// Spawn the background loop that re-fetches the published key set from
/// `CARE_PATHWAY_PASETO_KEYS_URL` and swaps it into the live
/// [`verifier`], so **a key rotation needs no restart**.
///
/// A failed fetch **keeps the current key set** — a transient
/// auth-service outage must not lock every caller out. Interval from
/// `CARE_PATHWAY_PASETO_KEYS_REFRESH_SECS` (default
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
    let Some(url) = std::env::var("CARE_PATHWAY_PASETO_KEYS_URL")
        .ok()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
    else {
        return;
    };
    let secs = std::env::var("CARE_PATHWAY_PASETO_KEYS_REFRESH_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(KEY_REFRESH_DEFAULT_SECS);
    if secs == 0 {
        return;
    }
    let issuer = env_or("CARE_PATHWAY_TOKEN_ISSUER", DEFAULT_ISSUER);
    let audience = env_or("CARE_PATHWAY_TOKEN_AUDIENCE", DEFAULT_AUDIENCE);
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
    tracing::info!(
        secs,
        "polling CARE_PATHWAY_PASETO_KEYS_URL for key rotation"
    );
}

/// Build the boot verifier. `keys_url` set ⇒ fetch the key set over HTTP
/// via `Verifier::from_paseto_keys_url`; success wins (`tracing::info!`),
/// failure warns and falls back to the env key set. `None` ⇒ the env key
/// set directly. Fetches at most once — no refresh loop (future spec
/// item).
#[cfg(feature = "paseto")]
async fn build_verifier(keys_url: Option<&str>, issuer: &str, audience: &str) -> Verifier {
    if let Some(url) = keys_url {
        match Verifier::from_paseto_keys_url(url, issuer, audience).await {
            Ok(fetched) => {
                tracing::info!(
                    url,
                    keys = fetched.key_count(),
                    "auth: PASETO key set fetched over HTTP; fetched set wins over env"
                );
                return fetched;
            }
            Err(err) => {
                tracing::warn!(
                    url,
                    error = %err,
                    "auth: PASETO key-set fetch failed; falling back to the env key set"
                );
            }
        }
    }
    env_verifier(issuer, audience)
}

/// Whether blanket `/api/*` enforcement is on, read once from
/// `CARE_PATHWAY_REQUIRE_AUTH` and cached. Off by default — see the
/// module docs and `agents/share/jwt-enforcement.md`. Mirrors
/// [`verifier`]: a process-wide `OnceLock` built from the environment.
#[must_use]
pub fn require_auth() -> bool {
    static REQUIRE_AUTH: OnceLock<bool> = OnceLock::new();
    *REQUIRE_AUTH
        .get_or_init(|| parse_bool(&std::env::var("CARE_PATHWAY_REQUIRE_AUTH").unwrap_or_default()))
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

/// Load the ABAC policy: `CARE_PATHWAY_ABAC_POLICY` (inline JSON) wins,
/// then `CARE_PATHWAY_ABAC_POLICY_FILE` (path to a JSON file), else the
/// built-in default policy. A present-but-unparsable policy (bad JSON,
/// unknown effect/action names, unreadable file) `tracing::warn!`s and
/// falls back to the default — the service always boots, matching the
/// key-fetch posture.
#[must_use]
pub fn policy_from_env() -> Policy {
    let source = std::env::var("CARE_PATHWAY_ABAC_POLICY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            let path = std::env::var("CARE_PATHWAY_ABAC_POLICY_FILE")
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

/// The process-wide ABAC policy, read once from the environment
/// ([`policy_from_env`]) and cached — restart to change. Mirrors
/// [`require_auth`]: a process-wide `OnceLock` built lazily.
#[must_use]
pub fn policy() -> &'static ReloadablePolicy {
    static POLICY: OnceLock<ReloadablePolicy> = OnceLock::new();
    POLICY.get_or_init(|| ReloadablePolicy::new(policy_from_env()))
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
/// `CARE_PATHWAY_ABAC_POLICY_FILE` changes on disk, so an operator can
/// edit the policy and have it take effect without a restart. Polls the
/// file's mtime (not an OS notify — this stays dependency-light).
///
/// A no-op when the variable is unset: an inline
/// `CARE_PATHWAY_ABAC_POLICY` (or the built-in default) has nothing to
/// watch, and environment variables do not change under a running
/// process.
pub fn spawn_policy_watcher() {
    let Some(path) = std::env::var("CARE_PATHWAY_ABAC_POLICY_FILE")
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
        "watching CARE_PATHWAY_ABAC_POLICY_FILE for changes"
    );
}

/// The last-modified time of `path`, or `None` when it cannot be read
/// (missing file, permission error, platform without mtime).
fn file_mtime(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// Lenient boolean parse: `1`/`true`/`yes`/`on` (case-insensitive,
/// surrounding whitespace ignored) ⇒ `true`; everything else
/// (incl. empty) ⇒ `false`.
#[must_use]
pub fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Paths that stay public even when enforcement is on: health/ping, the
/// `OpenAPI` doc + Swagger UI, the Prometheus metrics endpoint (so a
/// scraper needs no bearer token), and the two **FHIR discovery**
/// documents. Everything else requires a valid bearer token.
///
/// FHIR discovery is public by design, per
/// `agents/share/fhir.md` §8 (`/fhir/metadata` MAY be public) and the
/// SMART App Launch specification, which requires
/// `/.well-known/smart-configuration` to be reachable **before** a client
/// has a credential — a discovery document behind the credential it tells
/// you how to obtain is useless. Neither document exposes pathway data:
/// `metadata` describes the API surface, and `smart-configuration` is
/// emitted only when the deployment has configured an authorization server
/// and merely names its already-public endpoints.
fn is_public_path(path: &str) -> bool {
    path == "/_health/live"
        || path == "/_health/ready"
        || path == "/_health/startup"
        || path == "/api-docs/openapi.json"
        || path.starts_with("/swagger-ui")
        || path == "/metrics.prom"
        || path == "/fhir/metadata"
        || path == "/fhir/.well-known/smart-configuration"
}

/// The blanket-enforcement decision: authentication, then ABAC
/// authorization. `Ok(())` ⇒ let the request through; `Err((401|403,
/// msg))` ⇒ reject. Pure: the caller passes the flag, method, path,
/// headers, verifier and policy, so it is fully unit-testable without
/// booting the app or a database.
///
/// # Errors
///
/// `401` when enforcement is on, the path is not public, and the request
/// carries no valid bearer token (missing/malformed/expired/tampered).
/// `403` when the token is valid but the ABAC policy denies the derived
/// action (the message names the deciding rule, per
/// `authorization-attributes.md` §5).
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

/// Resource attributes describing **one** care pathway, for the
/// record-level ABAC pass (shared
/// `agents/share/authorization-attributes.md` §9). Matched by policy
/// `when` keys prefixed `resource.`.
///
/// `care_setting` is the useful discriminator (a deployment may want
/// `resource.care_setting` rules — e.g. an oncology-only reader).
/// `sensitive_setting` flags **special-category content**: material that
/// carries tighter handling under the UK Common Law Duty of
/// Confidentiality and analogous regimes (`compliance-for-healthcare.md`
/// §1), even though the pathway *template* itself names no patient. It is
/// `true` when the setting is `mental_health` or `palliative`, **or** when
/// any condition code is a mental-health code
/// ([`is_mental_health_code`]). The second test exists because content and
/// setting diverge: a critical-care psychology pathway is `Inpatient`, yet
/// every instance on it carries trauma, anxiety and depression scores
/// (entity spec T-15a).
///
/// The attribute keeps its original name on purpose. Deployed policies
/// already key on `resource.sensitive_setting`; widening what sets it
/// makes those policies cover the new case on the next deploy, where a
/// new attribute would leave every one of them silently not covering it.
#[must_use]
pub fn care_pathway_resource_attrs(
    pathway: &care_pathway_matcher::CarePathway,
) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut attrs = std::collections::BTreeMap::new();
    if let Some(setting) = &pathway.care_setting {
        attrs.insert(
            "care_setting".to_string(),
            vec![format!("{setting:?}").to_lowercase()],
        );
    }
    let sensitive = matches!(
        pathway.care_setting,
        Some(
            care_pathway_matcher::CareSetting::MentalHealth
                | care_pathway_matcher::CareSetting::Palliative
        )
    ) || pathway.condition_codes.iter().any(is_mental_health_code);
    attrs.insert("sensitive_setting".to_string(), vec![sensitive.to_string()]);
    attrs
}

/// Whether a condition code names a mental, behavioural or
/// neurodevelopmental disorder: ICD-10 chapter V (`F00`–`F99`) or ICD-11
/// chapter 06, whose stem codes all begin with `6` (in ICD-11 the first
/// character names the chapter).
///
/// SNOMED CT and custom codes are never classed here. Placing a SNOMED
/// concept under the mental-disorder hierarchy needs a terminology server,
/// and guessing from the digits would be wrong both ways (entity spec
/// §12.5). A deployment that codes mental-health pathways only in SNOMED
/// gets the flag from `care_setting`, or not at all.
///
/// The code is trimmed and upper-cased first. Validation already rejects
/// non-canonical forms on write, but a row stored before that check must
/// err towards sensitive rather than open.
#[must_use]
pub fn is_mental_health_code(code: &care_pathway_matcher::ConditionCode) -> bool {
    let first = code
        .code
        .trim()
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase());
    match code.system {
        care_pathway_matcher::CodeSystem::Icd10 => first == Some('F'),
        care_pathway_matcher::CodeSystem::Icd11 => first == Some('6'),
        _ => false,
    }
}

/// Authorize an action against **one specific record**, returning the
/// allow's **obligations** (e.g. `["mask"]`) or the HTTP refusal.
///
/// A no-op returning no obligations when `CARE_PATHWAY_REQUIRE_AUTH` is
/// off, so wiring it into a handler changes nothing until a deployment
/// activates enforcement — the same posture as the blanket guard.
///
/// This is the second, finer decision described in
/// `agents/share/authorization-attributes.md` §9: the blanket guard has
/// already run on the coarse (no-record) path, and this one runs after
/// the record is loaded, so a policy can say "mask this one" or "not
/// this one" rather than only "not this endpoint".
///
/// # Errors
///
/// `401` when enforcement is on and no valid token was presented; `403`
/// when the policy denies, carrying the deciding rule as the reason.
pub fn authorize_record(
    caller: &MaybeAuthUser,
    action: Action,
    resource: &std::collections::BTreeMap<String, Vec<String>>,
) -> Result<Vec<String>, (StatusCode, String)> {
    if !require_auth() {
        return Ok(Vec::new());
    }
    let claims = caller
        .0
        .as_ref()
        .ok_or((StatusCode::UNAUTHORIZED, "missing bearer token".to_string()))?;
    let decision = policy()
        .current()
        .evaluate_with_resource(claims, action, ENTITY, resource);
    if decision.allowed {
        Ok(decision.obligations)
    } else {
        Err((StatusCode::FORBIDDEN, decision.reason))
    }
}

/// Whether `caller` may see every bulk job, whoever submitted it: a
/// destructive action on no particular record, which the built-in policy
/// grants `access=admin` and `svc=true`. Always `true` while
/// `CARE_PATHWAY_REQUIRE_AUTH` is off.
#[must_use]
pub fn sees_every_bulk_job(caller: &MaybeAuthUser) -> bool {
    authorize_record(
        caller,
        Action::Destructive,
        &std::collections::BTreeMap::new(),
    )
    .is_ok()
}

/// Whether `caller` may see the bulk job `submitter` submitted: their own,
/// or any with [`sees_every_bulk_job`]. A job with no submitter recorded
/// is nobody's own.
#[must_use]
pub fn may_see_bulk_job(caller: &MaybeAuthUser, submitter: Option<&str>) -> bool {
    (submitter.is_some() && submitter == caller.actor()) || sees_every_bulk_job(caller)
}

/// Authorize a **write** to one stored care pathway (UPD-2): `action` on
/// its resource attributes, for a caller who is not under a `mask`
/// obligation there, on the write or on the read.
///
/// A masked caller is refused because it cannot send back what it was not
/// shown: a replacement built from the masked view would overwrite the
/// real values with the redacted ones. A no-op when
/// `CARE_PATHWAY_REQUIRE_AUTH` is off, like [`authorize_record`].
///
/// # Errors
///
/// `401` with no valid token; `403` when the policy denies the action, or
/// masks this record for the caller.
pub fn authorize_record_write(
    caller: &MaybeAuthUser,
    action: Action,
    pathway: &care_pathway_matcher::CarePathway,
) -> Result<(), (StatusCode, String)> {
    let attrs = care_pathway_resource_attrs(pathway);
    let granted = authorize_record(caller, action, &attrs)?;
    let read = authorize_record(caller, Action::Read, &attrs).unwrap_or_default();
    if is_masked(&granted) || is_masked(&read) {
        return Err((
            StatusCode::FORBIDDEN,
            "this care pathway is masked for the caller, so it may not be written".to_string(),
        ));
    }
    Ok(())
}

/// Whether an allow's obligations ask for the masked view.
///
/// This service has one mask and no field groups, so any mask obligation
/// asks for the whole of it: `mask`, `mask:<group>`, and a malformed
/// `mask:`. Reading only the bare `mask` would serve the full record to
/// a caller the policy says must not see it.
#[must_use]
pub fn is_masked(obligations: &[String]) -> bool {
    !authentication_verifier::MaskPlan::from_obligations(obligations).is_empty()
}

/// The obligations `caller` reads `pathway` under, or `None` when the
/// record-level policy denies the read: the decision
/// [`authorize_record`] takes for `GET /api/care-pathways/{pid}`, for a
/// path that shows many records and leaves a denied one out rather than
/// failing. Always `Some(vec![])` with `CARE_PATHWAY_REQUIRE_AUTH` off.
#[must_use]
pub fn read_visibility(
    caller: &MaybeAuthUser,
    pathway: &care_pathway_matcher::CarePathway,
) -> Option<Vec<String>> {
    authorize_record(caller, Action::Read, &care_pathway_resource_attrs(pathway)).ok()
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

/// Read env var `name`, treating unset/blank as absent and falling back
/// to `default`. Used for the issuer/audience so a blank value doesn't
/// override the sensible default.
#[cfg(feature = "paseto")]
fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// Build the process-wide [`Verifier`] from the environment: issuer,
/// audience, and the published key set. A missing/blank/unparseable key
/// set yields an empty key set (every token rejected) so the service still
/// boots without credentials configured.
#[cfg(feature = "paseto")]
fn build_from_env() -> Verifier {
    let issuer = env_or("CARE_PATHWAY_TOKEN_ISSUER", DEFAULT_ISSUER);
    let audience = env_or("CARE_PATHWAY_TOKEN_AUDIENCE", DEFAULT_AUDIENCE);
    env_verifier(&issuer, &audience)
}

/// Build a [`Verifier`] from the `CARE_PATHWAY_PASETO_KEYS` env key set —
/// the non-fetch path (and the fetch-failure fallback). Missing / blank /
/// unparseable ⇒ an empty key set, so every token is rejected but the
/// service still boots.
#[cfg(feature = "paseto")]
fn env_verifier(issuer: &str, audience: &str) -> Verifier {
    let keys = std::env::var("CARE_PATHWAY_PASETO_KEYS")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .unwrap_or_else(|| serde_json::json!({ "keys": [] }));
    Verifier::from_paseto_keys_value(&keys, issuer, audience)
        .unwrap_or_else(|_| empty_verifier(issuer, audience))
}

/// A verifier with no keys: rejects every token until a real key set is
/// configured. Infallible — an empty `keys` array always parses.
#[cfg(feature = "paseto")]
fn empty_verifier(issuer: &str, audience: &str) -> Verifier {
    let empty = serde_json::json!({ "keys": [] });
    Verifier::from_paseto_keys_value(&empty, issuer, audience).expect("empty key set always builds")
}

/// Extract and verify the bearer token from request headers. Pure (the
/// verifier is passed in), so it is unit-testable without the global.
///
/// # Errors
///
/// `401` when the `Authorization` header is missing, is not a bearer
/// token, or the token fails PASETO signature / issuer / audience / expiry
/// verification.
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
        .get(AUTHORIZATION)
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
/// accepts, against the process-wide verifiers. A token beginning `v4.` is
/// a PASETO; anything else is offered to Keycloak when configured. Each
/// path fails closed with `401`.
///
/// # Errors
///
/// `401` when the header is missing or not a bearer token, the token fails
/// verification, or no verifier in this build accepts its type.
// `async` for the Keycloak path (JWKS refresh); a PASETO-only build never awaits.
#[allow(clippy::unused_async)]
pub async fn request_claims(headers: &HeaderMap) -> Result<Claims, (StatusCode, String)> {
    let token = bearer_token(headers)?;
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

/// A request whose bearer token passed PASETO signature / issuer /
/// audience / expiry verification. The wrapped [`Claims`] identify the
/// caller (`sub` is the user `pid`). Taking this argument makes a handler
/// require authentication.
pub struct AuthUser(pub Claims);

/// Extracting an [`AuthUser`] verifies the request's bearer token against
/// the process-wide [`verifier`]; a missing/invalid token rejects with
/// `401` before the handler runs, so the type is the "require auth" gate.
impl<S: Send + Sync> FromRequestParts<S> for AuthUser {
    type Rejection = (StatusCode, String);

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        request_claims(&parts.headers).await.map(AuthUser)
    }
}

/// Like [`AuthUser`], but never rejects: yields `Some(claims)` when a
/// valid bearer token is present and `None` otherwise. Handlers use it to
/// stamp the caller identity (e.g. the audit `actor`) without requiring
/// authentication on the route.
#[derive(Debug, Clone, Default)]
pub struct MaybeAuthUser(pub Option<Claims>);

impl MaybeAuthUser {
    /// The caller's `sub` (user `pid`) if a valid token was presented.
    #[must_use]
    pub fn actor(&self) -> Option<&str> {
        self.0.as_ref().map(|c| c.sub.as_str())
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
    /// `CARE_PATHWAY_REQUIRE_AUTH` is on.
    #[must_use]
    pub fn from_job_param(stored: Option<&serde_json::Value>) -> Self {
        Self(stored.and_then(|v| serde_json::from_value(v.clone()).ok()))
    }
}

/// Extracting a [`MaybeAuthUser`] never rejects: a valid token yields
/// `Some(claims)`, anything else `None`. Handlers use it to opportunistically
/// stamp the caller identity without requiring authentication.
impl<S: Send + Sync> FromRequestParts<S> for MaybeAuthUser {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(request_claims(&parts.headers).await.ok()))
    }
}

/// DB-free, fully in-process pins for token verification and the blanket
/// `enforce` decision. A throwaway Ed25519 key mints PASETO tokens and a
/// matching key set, so the whole verification path (valid / missing /
/// non-bearer / expired / tampered / empty-keys) and the on/off/public-path
/// enforcement matrix are exercised without the auth service or a database.
/// The boot-time key-set fetch is pinned against a local ephemeral-port
/// HTTP listener (fetched-set-wins) and a fast-failing URL (env fallback,
/// no panic).
#[cfg(all(test, feature = "paseto"))]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ed25519_dalek::SigningKey;
    use rusty_paseto::core::{
        Footer, Key, Paseto, PasetoAsymmetricPrivateKey, Payload, Public, V4,
    };
    use sha2::{Digest, Sha256};

    /// Issuer the test tokens and verifier agree on.
    const ISSUER: &str = "authentication-service";
    /// Audience the test tokens and verifier agree on.
    const AUDIENCE: &str = "main-x-service";

    /// Every spelling of a mask obligation asks for the masked view,
    /// including a field group this service does not know and a malformed
    /// empty one; nothing else does.
    #[test]
    fn any_mask_obligation_masks() {
        let of = |o: &[&str]| is_masked(&o.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
        assert!(of(&["mask"]));
        assert!(of(&["audit", "mask"]));
        assert!(of(&["mask:contacts"]));
        assert!(of(&["mask:"]));
        assert!(of(&["MASK"]));
        assert!(!of(&[]));
        assert!(!of(&["audit"]));
    }
    /// A throwaway Ed25519 seed, used only to mint test tokens and a
    /// matching key set in-process. Not a secret — never used in production.
    const SEED: [u8; 32] = [
        3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
        3, 3,
    ];

    /// Build a key set + matching `kid` from the test public key, the same
    /// way the auth service publishes it.
    fn test_keys_and_kid() -> (serde_json::Value, String) {
        let public = SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
        let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(public));
        let keys = serde_json::json!({
            "keys": [{
                "kty": "OKP", "crv": "Ed25519", "use": "sig",
                "kid": kid, "x": URL_SAFE_NO_PAD.encode(public),
            }]
        });
        (keys, kid)
    }

    /// Mint a signed PASETO `v4.public` token for the test identity with
    /// `kid` in the footer and `exp` set `exp_offset_secs` from a fixed
    /// `iat` (negative offsets produce an already-expired token).
    fn sign(kid: &str, exp_offset_secs: i64) -> String {
        sign_with_attrs(kid, exp_offset_secs, &[])
    }

    /// Like [`sign`], with the given ABAC subject attributes minted into
    /// the token's `attrs` claim (e.g. `&[("access", &["write"])]`).
    fn sign_with_attrs(kid: &str, exp_offset_secs: i64, attrs: &[(&str, &[&str])]) -> String {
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
        let footer = format!(r#"{{"kid":"{kid}"}}"#);
        let mut builder = Paseto::<V4, Public>::builder();
        builder.set_payload(Payload::from(payload.as_str()));
        builder.set_footer(Footer::from(footer.as_str()));
        builder.try_sign(&private).expect("sign")
    }

    /// Wrap a token in a `HeaderMap` with `Authorization: Bearer <token>`.
    fn bearer(token: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, format!("Bearer {token}").parse().unwrap());
        h
    }

    /// A well-formed, in-date, correctly-signed token verifies and yields
    /// the expected claims.
    #[test]
    fn valid_token_yields_claims() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let token = sign(&kid, 10_000_000_000);
        let claims = bearer_claims(&bearer(&token), &verifier).expect("valid token verifies");
        assert_eq!(claims.sub, "11111111-1111-1111-1111-111111111111");
        assert_eq!(claims.email, "alice@example.com");
    }

    /// No `Authorization` header ⇒ `401`.
    #[test]
    fn missing_header_is_401() {
        let (keys, _) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let err = bearer_claims(&HeaderMap::new(), &verifier).unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// A non-bearer scheme (e.g. `Basic`) ⇒ `401`.
    #[test]
    fn non_bearer_header_is_401() {
        let (keys, _) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let mut h = HeaderMap::new();
        h.insert(AUTHORIZATION, "Basic abc123".parse().unwrap());
        assert_eq!(
            bearer_claims(&h, &verifier).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// A token whose `exp` is in the past ⇒ `401`.
    #[test]
    fn expired_token_is_401() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let token = sign(&kid, -60);
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// Flipping a token character breaks PASETO verification ⇒ `401`.
    #[test]
    fn tampered_token_is_401() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let mut token = sign(&kid, 10_000_000_000);
        let last = token.pop().unwrap();
        token.push(if last == 'a' { 'b' } else { 'a' });
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// A no-key verifier (the boot fallback) rejects even a valid token.
    #[test]
    fn empty_verifier_rejects_everything() {
        let verifier = empty_verifier(ISSUER, AUDIENCE);
        let (_, kid) = test_keys_and_kid();
        let token = sign(&kid, 10_000_000_000);
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// `parse_bool` accepts the documented truthy set and rejects the
    /// rest (including empty, `0`, and junk).
    #[test]
    fn parse_bool_truthy_and_falsy() {
        for t in ["1", "true", "TRUE", "Yes", "on", " on ", "ON"] {
            assert!(parse_bool(t), "{t:?} should parse true");
        }
        for f in ["", " ", "0", "false", "no", "off", "junk", "2"] {
            assert!(!parse_bool(f), "{f:?} should parse false");
        }
    }

    /// The default policy the enforcement tests share (what an
    /// unconfigured service uses).
    fn policy() -> Policy {
        Policy::default_policy()
    }

    /// Enforcement off ⇒ a protected path passes with no token — for
    /// reads and mutations alike (no authn and no authz when the flag
    /// is off; behaviour-neutral).
    #[test]
    fn enforce_off_allows_without_token() {
        let (keys, _) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        for method in [Method::GET, Method::POST, Method::DELETE] {
            assert!(
                enforce(
                    false,
                    &method,
                    "/api/care-pathways",
                    &HeaderMap::new(),
                    &verifier,
                    &policy
                )
                .is_ok(),
                "{method} should pass with enforcement off"
            );
        }
    }

    /// Enforcement on ⇒ the public paths (health/ping, `OpenAPI`,
    /// Swagger UI, Prometheus metrics) still pass without a token.
    #[test]
    fn enforce_on_allows_public_paths() {
        let (keys, _) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        for path in [
            "/_health/live",
            "/_health/ready",
            "/_health/startup",
            "/api-docs/openapi.json",
            "/swagger-ui",
            "/swagger-ui/index.html",
            "/metrics.prom",
            // FHIR discovery — public by design (see `is_public_path`).
            "/fhir/metadata",
            "/fhir/.well-known/smart-configuration",
        ] {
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
    fn enforce_on_protected_without_token_is_401() {
        let (keys, _) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let err = enforce(
            true,
            &Method::GET,
            "/api/care-pathways",
            &HeaderMap::new(),
            &verifier,
            &policy(),
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// Enforcement on, protected path, valid token ⇒ a read passes.
    #[test]
    fn enforce_on_protected_with_valid_token_is_ok() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let token = sign(&kid, 10_000_000_000);
        assert!(
            enforce(
                true,
                &Method::GET,
                "/api/care-pathways",
                &bearer(&token),
                &verifier,
                &policy()
            )
            .is_ok()
        );
    }

    /// Enforcement on, protected path, expired token ⇒ `401`.
    #[test]
    fn enforce_on_protected_with_expired_token_is_401() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let token = sign(&kid, -60);
        let err = enforce(
            true,
            &Method::GET,
            "/api/care-pathways",
            &bearer(&token),
            &verifier,
            &policy(),
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// Enforcement on, protected path, tampered token ⇒ `401`.
    #[test]
    fn enforce_on_protected_with_tampered_token_is_401() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let mut token = sign(&kid, 10_000_000_000);
        let last = token.pop().unwrap();
        token.push(if last == 'a' { 'b' } else { 'a' });
        let err = enforce(
            true,
            &Method::GET,
            "/api/care-pathways",
            &bearer(&token),
            &verifier,
            &policy(),
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    /// Action derivation (`authorization-attributes.md` §2): safe
    /// methods read; DELETE deletes; the crate's destructive named
    /// POSTs (merge / deduplicate / import) are destructive, not
    /// write; every other POST/PUT/PATCH writes — including
    /// `check-duplicates` (suffix match, not substring).
    #[test]
    fn derive_action_matrix() {
        for method in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert_eq!(derive_action(&method, "/api/care-pathways"), Action::Read);
        }
        assert_eq!(
            derive_action(&Method::DELETE, "/api/care-pathways/1"),
            Action::Delete
        );
        for path in [
            "/api/care-pathways/merge",
            "/api/care-pathways/deduplicate",
            "/api/care-pathways/import",
            // GDPR Art. 17 erasure is irreversible, so it is destructive
            // rather than a write — `access=write` must not reach it.
            "/api/care-pathways/0c4f1e2a-0000-4000-8000-000000000000/erase",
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
        assert_eq!(
            derive_action(&Method::POST, "/api/care-pathways"),
            Action::Write
        );
        assert_eq!(
            derive_action(&Method::POST, "/api/care-pathways/check-duplicates"),
            Action::Write
        );
        assert_eq!(
            derive_action(&Method::POST, "/api/care-pathways/match"),
            Action::Write
        );
        assert_eq!(
            derive_action(&Method::PUT, "/api/care-pathways/1"),
            Action::Write
        );
        assert_eq!(
            derive_action(&Method::PATCH, "/api/care-pathways/1"),
            Action::Write
        );
        // GET on a destructive-suffixed path is still a read — only
        // POST consults the suffix list.
        assert_eq!(
            derive_action(&Method::GET, "/api/care-pathways/merges/recent"),
            Action::Read
        );
    }

    /// ABAC default policy, empty `attrs` ⇒ GET allowed, POST `403`
    /// (default allow-read / deny-mutation).
    #[test]
    fn abac_empty_attrs_reads_but_cannot_write() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        let token = sign_with_attrs(&kid, 10_000_000_000, &[]);
        assert!(
            enforce(
                true,
                &Method::GET,
                "/api/care-pathways",
                &bearer(&token),
                &verifier,
                &policy
            )
            .is_ok()
        );
        let err = enforce(
            true,
            &Method::POST,
            "/api/care-pathways",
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
    fn abac_access_write_writes_but_not_destructive() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        let token = sign_with_attrs(&kid, 10_000_000_000, &[("access", &["write"])]);
        for method in [Method::POST, Method::PUT] {
            assert!(
                enforce(
                    true,
                    &method,
                    "/api/care-pathways",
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
            "/api/care-pathways/1",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(delete.0, StatusCode::FORBIDDEN);
        let merge = enforce(
            true,
            &Method::POST,
            "/api/care-pathways/merge",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(merge.0, StatusCode::FORBIDDEN);
        // GDPR erasure is irreversible: a write-tier caller must not reach it.
        let erase = enforce(
            true,
            &Method::POST,
            "/api/care-pathways/1/erase",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(erase.0, StatusCode::FORBIDDEN);
    }

    /// ABAC `access=admin` ⇒ DELETE and the destructive named POSTs
    /// are allowed (destructive covers delete).
    #[test]
    fn abac_access_admin_allows_destructive() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        let token = sign_with_attrs(&kid, 10_000_000_000, &[("access", &["admin"])]);
        assert!(
            enforce(
                true,
                &Method::DELETE,
                "/api/care-pathways/1",
                &bearer(&token),
                &verifier,
                &policy
            )
            .is_ok()
        );
        assert!(
            enforce(
                true,
                &Method::POST,
                "/api/care-pathways/merge",
                &bearer(&token),
                &verifier,
                &policy
            )
            .is_ok(),
            "merge should be allowed for access=admin"
        );
    }

    /// ABAC `svc=true` (machine peer) ⇒ everything is allowed.
    #[test]
    fn abac_svc_true_allows_everything() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        let token = sign_with_attrs(&kid, 10_000_000_000, &[("svc", &["true"])]);
        for (method, path) in [
            (Method::GET, "/api/care-pathways"),
            (Method::POST, "/api/care-pathways"),
            (Method::PUT, "/api/care-pathways/1"),
            (Method::DELETE, "/api/care-pathways/1"),
            (Method::POST, "/api/care-pathways/merge"),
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
    fn abac_configured_deny_beats_later_allow() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = Policy::from_json(
            r#"{ "rules": [
                { "effect": "deny",  "actions": ["write"], "when": { "dept": ["oncology"] } },
                { "effect": "allow", "actions": ["write"], "when": { "access": ["write"] } }
            ] }"#,
        )
        .expect("policy parses");
        let denied = sign_with_attrs(
            &kid,
            10_000_000_000,
            &[("access", &["write"]), ("dept", &["oncology"])],
        );
        let err = enforce(
            true,
            &Method::POST,
            "/api/care-pathways",
            &bearer(&denied),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        let allowed = sign_with_attrs(&kid, 10_000_000_000, &[("access", &["write"])]);
        assert!(
            enforce(
                true,
                &Method::POST,
                "/api/care-pathways",
                &bearer(&allowed),
                &verifier,
                &policy
            )
            .is_ok()
        );
    }

    /// 401 vs 403: missing/bad credential is `401`; a valid credential
    /// the policy denies is `403` with the "default deny" reason.
    #[test]
    fn abac_401_versus_403_distinction() {
        let (keys, kid) = test_keys_and_kid();
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        let policy = policy();
        let no_token = enforce(
            true,
            &Method::POST,
            "/api/care-pathways",
            &HeaderMap::new(),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(no_token.0, StatusCode::UNAUTHORIZED);
        let token = sign_with_attrs(&kid, 10_000_000_000, &[]);
        let denied = enforce(
            true,
            &Method::POST,
            "/api/care-pathways",
            &bearer(&token),
            &verifier,
            &policy,
        )
        .unwrap_err();
        assert_eq!(denied.0, StatusCode::FORBIDDEN);
        assert_eq!(denied.1, "default deny");
    }

    /// `policy_from_env` never breaks boot: bad policy JSON is an
    /// `Err` (never a panic) and the fallback path yields the built-in
    /// default policy.
    #[test]
    fn bad_policy_json_falls_back_to_default() {
        assert!(Policy::from_json("{ not json").is_err());
        assert_eq!(
            Policy::from_json("{ not json").unwrap_or_else(|_| Policy::default_policy()),
            Policy::default_policy()
        );
    }

    /// Serve `keys` as JSON from a local ephemeral-port HTTP listener
    /// (the auth service's `/.well-known/paseto-keys` stand-in) and
    /// return the URL to fetch it from.
    async fn serve_keys(keys: serde_json::Value) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        let app = axum::Router::new().route(
            "/.well-known/paseto-keys",
            axum::routing::get(move || {
                let keys = keys.clone();
                async move { axum::Json(keys) }
            }),
        );
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve key set");
        });
        format!("http://{addr}/.well-known/paseto-keys")
    }

    /// Boot-time fetch happy path: a key set served over HTTP builds the
    /// verifier, and it accepts a token signed by the served key. The
    /// `CARE_PATHWAY_PASETO_KEYS` env is not set here, so the env path
    /// alone would reject everything — verification succeeding proves the
    /// fetched key set won.
    #[tokio::test]
    async fn fetched_key_set_wins_and_verifies_tokens() {
        let (keys, kid) = test_keys_and_kid();
        let url = serve_keys(keys).await;
        let verifier = build_verifier(Some(&url), ISSUER, AUDIENCE).await;
        let token = sign(&kid, 10_000_000_000);
        let claims = bearer_claims(&bearer(&token), &verifier).expect("fetched key set verifies");
        assert_eq!(claims.sub, "11111111-1111-1111-1111-111111111111");
    }

    /// Boot-time fetch failure path: a fast-failing URL (nothing listens
    /// on port 1) must not panic or abort the boot — the builder falls
    /// back to the env key set (empty here, so tokens are rejected).
    #[tokio::test]
    async fn fetch_failure_falls_back_to_env_key_set() {
        let verifier = build_verifier(Some("http://127.0.0.1:1/"), ISSUER, AUDIENCE).await;
        let (_, kid) = test_keys_and_kid();
        let token = sign(&kid, 10_000_000_000);
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// No fetch URL ⇒ the env path exactly as before, with no HTTP
    /// involved: the test key is not in the env key set, so its token is
    /// rejected.
    #[tokio::test]
    async fn no_url_uses_env_path() {
        let verifier = build_verifier(None, ISSUER, AUDIENCE).await;
        let (_, kid) = test_keys_and_kid();
        let token = sign(&kid, 10_000_000_000);
        assert_eq!(
            bearer_claims(&bearer(&token), &verifier).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    /// `care_setting` is carried through lowercased, and `sensitive_setting`
    /// is `true` for the two settings that carry special-category
    /// treatment (mental health, palliative) and `false` for an ordinary
    /// one.
    #[test]
    fn resource_attrs_flag_the_sensitive_settings() {
        let mut pathway = care_pathway_matcher::CarePathway::new("Acute Stroke Care Pathway");
        pathway.care_setting = Some(care_pathway_matcher::CareSetting::Inpatient);
        let attrs = care_pathway_resource_attrs(&pathway);
        assert_eq!(
            attrs.get("care_setting"),
            Some(&vec!["inpatient".to_string()])
        );
        assert_eq!(
            attrs.get("sensitive_setting"),
            Some(&vec!["false".to_string()])
        );

        pathway.care_setting = Some(care_pathway_matcher::CareSetting::MentalHealth);
        assert_eq!(
            care_pathway_resource_attrs(&pathway).get("sensitive_setting"),
            Some(&vec!["true".to_string()])
        );

        pathway.care_setting = Some(care_pathway_matcher::CareSetting::Palliative);
        assert_eq!(
            care_pathway_resource_attrs(&pathway).get("sensitive_setting"),
            Some(&vec!["true".to_string()])
        );
    }

    /// Content makes a pathway sensitive whatever its setting (T-15a): an
    /// `Inpatient` critical-care psychology pathway coded ICD-10 `F43.1`
    /// is flagged, and an ICD-11 chapter 06 code does the same.
    #[test]
    fn resource_attrs_flag_mental_health_codes_in_any_setting() {
        use care_pathway_matcher::{CodeSystem, ConditionCode};
        let mut pathway =
            care_pathway_matcher::CarePathway::new("ICU Survival to Recovery Pathway");
        pathway.care_setting = Some(care_pathway_matcher::CareSetting::Inpatient);
        pathway.condition_codes = vec![
            ConditionCode {
                system: CodeSystem::Icd10,
                code: "J96.0".to_string(),
            },
            ConditionCode {
                system: CodeSystem::Icd10,
                code: "F43.1".to_string(),
            },
        ];
        assert_eq!(
            care_pathway_resource_attrs(&pathway).get("sensitive_setting"),
            Some(&vec!["true".to_string()])
        );

        pathway.condition_codes = vec![ConditionCode {
            system: CodeSystem::Icd11,
            code: "6B40".to_string(),
        }];
        assert_eq!(
            care_pathway_resource_attrs(&pathway).get("sensitive_setting"),
            Some(&vec!["true".to_string()])
        );
    }

    /// The classification is by chapter and nothing wider: physical codes
    /// that merely look nearby stay ordinary, SNOMED and custom codes are
    /// never guessed at, and a non-canonical stored form errs towards
    /// sensitive.
    #[test]
    fn mental_health_code_classification_is_by_chapter() {
        use care_pathway_matcher::{CodeSystem, ConditionCode};
        let code = |system: CodeSystem, value: &str| ConditionCode {
            system,
            code: value.to_string(),
        };
        for c in ["F00", "F32.9", "F43.1", "F99"] {
            assert!(is_mental_health_code(&code(CodeSystem::Icd10, c)), "{c}");
        }
        for c in ["I63.9", "G30.0", "J96.0", "E11"] {
            assert!(!is_mental_health_code(&code(CodeSystem::Icd10, c)), "{c}");
        }
        for c in ["6A70", "6B40", "6D80"] {
            assert!(is_mental_health_code(&code(CodeSystem::Icd11, c)), "{c}");
        }
        for c in ["1A00", "8B20.0", "BA00"] {
            assert!(!is_mental_health_code(&code(CodeSystem::Icd11, c)), "{c}");
        }
        // SNOMED 192080009 (chronic depression) is a mental disorder, but
        // without a terminology server it is not classed: a stated limit.
        assert!(!is_mental_health_code(&code(
            CodeSystem::Snomed,
            "192080009"
        )));
        assert!(!is_mental_health_code(&code(
            CodeSystem::Custom("local".to_string()),
            "F43.1"
        )));
        assert!(is_mental_health_code(&code(CodeSystem::Icd10, " f43.1")));
    }

    /// No `care_setting` at all ⇒ no `care_setting` attribute (nothing to
    /// key a policy on), but `sensitive_setting` is still present and
    /// `false` — absence must not silently mean "unfiltered by a policy
    /// that expects the key to exist".
    #[test]
    fn resource_attrs_without_a_setting_are_not_sensitive() {
        let pathway = care_pathway_matcher::CarePathway::new("Untitled");
        let attrs = care_pathway_resource_attrs(&pathway);
        assert!(!attrs.contains_key("care_setting"));
        assert_eq!(
            attrs.get("sensitive_setting"),
            Some(&vec!["false".to_string()])
        );
    }
}
