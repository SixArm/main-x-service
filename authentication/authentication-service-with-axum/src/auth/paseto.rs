//! PASETO v4.public token issuance + verification + public-key publication.
//!
//! This crate is the federation's single auth provider. The durable
//! session is a server-side cookie session (see the auth controller and
//! [`agents/share/authentication-sessions.md`]); from that session this
//! module mints short-lived **PASETO v4.public** (Ed25519) access tokens,
//! which every other service verifies *offline* against the public key set
//! published at `/.well-known/paseto-keys`. There is no shared secret and
//! no per-request introspection call.
//!
//! This supersedes the crate's prior RS256-JWT + JWKS design: PASETO is a
//! versioned, misuse-resistant format with no algorithm agility, so the
//! `alg=none` / "alg confusion" class of JWT attacks does not exist.
//!
//! ## Key rotation (zero-downtime)
//!
//! [`AuthKeys`] is a **key set**: one *primary* signing key plus zero or
//! more *additional* verify-only public keys. [`sign_access_token`] always
//! signs with the primary and stamps the primary's `kid` in the token
//! footer; [`verify_token`] selects the verifying key by the footer `kid`,
//! so a token signed by a key that has since rotated down to "additional"
//! still verifies until it expires. The published key set carries every
//! key (primary first). Additional keys load from
//! `TOKEN_ADDITIONAL_PUBLIC_KEYS` (comma-separated base64url Ed25519 public
//! keys); unset ⇒ just the primary.
//!
//! [`agents/share/authentication-sessions.md`]: https://github.com/sixarm/main-x-service
//!
//! Compiled only with the default-on `paseto` Cargo feature.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use rusty_paseto::core::{
    Footer, ImplicitAssertion, Key, Paseto, PasetoAsymmetricPrivateKey, PasetoAsymmetricPublicKey,
    Public, UntrustedToken, V4,
};
use sha2::{Digest, Sha256};

use super::{AuthUser, Claims};

/// Default access-token lifetime (seconds). Deliberately short (~5 min):
/// the cookie session is the durable thing, and with offline verification a
/// revoked session's already-minted tokens remain valid at peers until they
/// expire, so the window is kept small.
const DEFAULT_EXPIRATION_SECS: i64 = 300;

/// Built-in development signing seed (32 bytes). Used only when no
/// `TOKEN_PRIVATE_KEY_SEED` env / file is configured, so `cargo test` and
/// local dev run offline and deterministically. **Never** relied on in
/// production — set `TOKEN_PRIVATE_KEY_SEED` there. Mirrors the prior
/// committed dev keypair.
const DEV_SEED: [u8; 32] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
    27, 28, 29, 30, 31, 32,
];

/// Resolved signing/verification material plus the published key set.
///
/// Holds a **set**: exactly one primary signing key (used by
/// [`sign_access_token`]) and zero or more additional verify-only public
/// keys whose still-live tokens must keep verifying. [`verify_token`]
/// selects among them by the token footer `kid`.
pub struct AuthKeys {
    /// Primary Ed25519 signing keypair bytes (64-byte seed||public), the
    /// form `rusty_paseto` expects for `PasetoAsymmetricPrivateKey`.
    signing_keypair: [u8; 64],
    /// Verification public keys (raw 32 bytes) keyed by `kid`: the primary
    /// plus any additional.
    by_kid: HashMap<String, [u8; 32]>,
    /// `kid` of the **primary** key — stamped into every token footer and
    /// the first entry of the published key set.
    pub kid: String,
    /// `iss` claim and key-set issuer.
    pub issuer: String,
    /// `aud` claim — the federation audience.
    pub audience: String,
    /// Access-token lifetime in seconds.
    pub expiration: i64,
    /// Pre-rendered key-set document served at `/.well-known/paseto-keys`
    /// (every key, primary first), in the OKP/Ed25519 JWK form the
    /// `authentication-verifier` crate parses.
    pub paseto_keys: serde_json::Value,
}

impl AuthKeys {
    /// Number of verification keys in the set (1 primary + additional).
    #[must_use]
    pub fn key_count(&self) -> usize {
        self.by_kid.len()
    }
}

/// Errors from key loading or token handling.
#[derive(Debug)]
pub enum AuthError {
    /// Key material could not be loaded or parsed.
    Keys(String),
    /// Token signing failed.
    Sign(String),
    /// Token verification failed (bad token, unknown `kid`, or rejected
    /// claim).
    Verify(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::Keys(m) => write!(f, "paseto key error: {m}"),
            AuthError::Sign(m) => write!(f, "paseto sign error: {m}"),
            AuthError::Verify(m) => write!(f, "paseto verify error: {m}"),
        }
    }
}

impl std::error::Error for AuthError {}

static KEYS: OnceLock<AuthKeys> = OnceLock::new();

/// Process-wide accessor for the resolved key material. Initialised on
/// first use; a misconfiguration is a fatal boot error, so it panics with
/// actionable context rather than degrading silently.
///
/// # Panics
///
/// Panics if key material cannot be loaded (see [`load_keys`]).
pub fn keys() -> &'static AuthKeys {
    KEYS.get_or_init(|| {
        load_keys().unwrap_or_else(|e| {
            panic!(
                "failed to load PASETO keys ({e}). Set TOKEN_PRIVATE_KEY_SEED \
                 (base64url 32-byte Ed25519 seed) or TOKEN_PRIVATE_KEY_FILE, \
                 or rely on the built-in dev seed for local development."
            )
        })
    })
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}

/// `kid` for an Ed25519 public key: `base64url(SHA-256(public bytes))`,
/// stable across restarts and identical in token footers and the key set.
fn kid_for(public: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(public))
}

/// Render the OKP/Ed25519 JWK the key set publishes for one public key.
fn jwk_for(kid: &str, public: &[u8; 32]) -> serde_json::Value {
    serde_json::json!({
        "kty": "OKP",
        "crv": "Ed25519",
        "use": "sig",
        "kid": kid,
        "x": URL_SAFE_NO_PAD.encode(public),
    })
}

/// The variables that name the environment. `APP_ENV` is the one the shared
/// configuration reads; `RUST_ENV` is an older name still honoured here so a
/// deployment that sets either is covered.
const ENVIRONMENT_VARS: [&str; 2] = ["APP_ENV", "RUST_ENV"];

/// True when any environment variable names a production-like environment.
///
/// We key the [`DEV_SEED`] refusal on this so a production deploy that
/// forgets to set a real signing seed fails closed instead of silently
/// signing forgeable tokens (SEC-A1). Anything but `development` and `test`
/// counts, so `staging` or a typo gets the strict behaviour too.
///
/// Takes the lookup as a parameter so every case can be tested without
/// mutating the process environment.
fn names_production(lookup: impl Fn(&str) -> Option<String>) -> bool {
    ENVIRONMENT_VARS
        .iter()
        .filter_map(|name| lookup(name))
        .any(|value| axa::Environment::parse(&value).is_production_like())
}

/// True when the process environment names a production-like environment.
fn is_production_env() -> bool {
    names_production(|name| std::env::var(name).ok())
}

/// Refuse to boot in `production` with no signing seed configured.
///
/// [`is_production_env`] cannot see `--environment production` on the command
/// line, so boot calls this with the resolved environment. The failure then
/// comes at startup rather than on the first token, and a flag cannot get
/// past the SEC-A1 guard.
///
/// The seed is loaded, not just looked for, so a malformed or unreadable
/// one stops boot too, instead of passing here and failing on the first
/// token.
///
/// # Errors
///
/// Fails in production when neither `TOKEN_PRIVATE_KEY_SEED` nor
/// `TOKEN_PRIVATE_KEY_FILE` is set, and in any environment when the one
/// that is set does not hold a base64url 32-byte seed.
pub fn ensure_signing_seed(production: bool) -> Result<(), AuthError> {
    ensure_signing_seed_with(production, |name| std::env::var(name).ok())
}

/// [`ensure_signing_seed`] through `lookup`, for tests.
fn ensure_signing_seed_with(
    production: bool,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<(), AuthError> {
    load_seed_with(production, lookup).map(|_| ())
}

/// Resolve the primary signing seed: `TOKEN_PRIVATE_KEY_SEED` (inline
/// base64url 32 bytes) → `TOKEN_PRIVATE_KEY_FILE` (a file holding the same)
/// → the built-in [`DEV_SEED`] (development/test only).
///
/// In production ([`is_production_env`]) the `DEV_SEED` fallback is
/// **refused** with an error: the committed dev seed is public, so signing
/// with it would let anyone forge a valid PASETO (e.g. `attrs.access =
/// ["admin"]`). Boot fails via [`keys`] rather than serving with a known key.
fn load_seed() -> Result<[u8; 32], AuthError> {
    load_seed_with(is_production_env(), |name| std::env::var(name).ok())
}

/// [`load_seed`] for a given environment, through `lookup`.
fn load_seed_with(
    production: bool,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<[u8; 32], AuthError> {
    let b64 = if let Some(seed) = lookup("TOKEN_PRIVATE_KEY_SEED") {
        Some(seed)
    } else if let Some(path) = lookup("TOKEN_PRIVATE_KEY_FILE") {
        Some(
            std::fs::read_to_string(&path)
                .map_err(|e| AuthError::Keys(format!("read {path}: {e}")))?,
        )
    } else {
        None
    };
    match b64 {
        Some(s) => {
            let bytes = URL_SAFE_NO_PAD
                .decode(s.trim())
                .map_err(|e| AuthError::Keys(format!("seed base64url: {e}")))?;
            bytes
                .as_slice()
                .try_into()
                .map_err(|_| AuthError::Keys("seed is not 32 bytes".to_string()))
        }
        None => dev_seed_fallback(production),
    }
}

/// The [`DEV_SEED`] fallback decision, factored out as a pure function so it
/// is unit-testable without mutating process env (forbidden under edition
/// 2024 + `#![forbid(unsafe_code)]`). Refuses the fallback in production.
fn dev_seed_fallback(is_production: bool) -> Result<[u8; 32], AuthError> {
    if is_production {
        return Err(AuthError::Keys(
            "refusing to sign with the built-in development seed in production: \
             set TOKEN_PRIVATE_KEY_SEED (base64url 32-byte Ed25519 seed) or \
             TOKEN_PRIVATE_KEY_FILE"
                .to_string(),
        ));
    }
    Ok(DEV_SEED)
}

/// Resolve additional verify-only public keys from
/// `TOKEN_ADDITIONAL_PUBLIC_KEYS` (comma-separated base64url 32-byte
/// Ed25519 public keys). Unset/empty ⇒ none.
fn additional_public_keys() -> Result<Vec<[u8; 32]>, AuthError> {
    additional_public_keys_from(std::env::var("TOKEN_ADDITIONAL_PUBLIC_KEYS").ok())
}

/// Parse a `TOKEN_ADDITIONAL_PUBLIC_KEYS` value.
fn additional_public_keys_from(value: Option<String>) -> Result<Vec<[u8; 32]>, AuthError> {
    let mut out = Vec::new();
    if let Some(list) = value {
        for entry in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let bytes = URL_SAFE_NO_PAD
                .decode(entry)
                .map_err(|e| AuthError::Keys(format!("additional key base64url: {e}")))?;
            let key: [u8; 32] = bytes
                .as_slice()
                .try_into()
                .map_err(|_| AuthError::Keys("additional key is not 32 bytes".to_string()))?;
            out.push(key);
        }
    }
    Ok(out)
}

/// Resolve key material from the environment (or the dev seed) and build
/// the signing key, verification set, and published key-set document.
///
/// # Errors
///
/// Returns [`AuthError::Keys`] when a key is missing or not a valid 32-byte
/// Ed25519 value.
pub fn load_keys() -> Result<AuthKeys, AuthError> {
    let seed = load_seed()?;
    let additional = additional_public_keys()?;
    build_keys(&seed, &additional)
}

/// Build an [`AuthKeys`] set from an explicit primary seed plus additional
/// verify-only public keys, reading issuer / audience / expiration from the
/// environment. Factored out so tests can construct a deterministic set
/// without mutating process env.
///
/// # Errors
///
/// Returns [`AuthError::Keys`] if a key is invalid.
pub fn build_keys(seed: &[u8; 32], additional: &[[u8; 32]]) -> Result<AuthKeys, AuthError> {
    let signing = SigningKey::from_bytes(seed);
    let primary_public = signing.verifying_key().to_bytes();
    let kid = kid_for(&primary_public);

    let mut by_kid: HashMap<String, [u8; 32]> = HashMap::new();
    let mut jwk_list: Vec<serde_json::Value> = Vec::new();

    jwk_list.push(jwk_for(&kid, &primary_public));
    by_kid.insert(kid.clone(), primary_public);

    for public in additional {
        let extra_kid = kid_for(public);
        if by_kid.contains_key(&extra_kid) {
            continue; // duplicate of the primary or a prior additional key
        }
        jwk_list.push(jwk_for(&extra_kid, public));
        by_kid.insert(extra_kid, *public);
    }

    let issuer = env_or("TOKEN_ISSUER", "authentication-service");
    let audience = env_or("TOKEN_AUDIENCE", "main-x-service");
    let expiration = std::env::var("TOKEN_EXPIRATION")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(DEFAULT_EXPIRATION_SECS);

    Ok(AuthKeys {
        signing_keypair: signing.to_keypair_bytes(),
        by_kid,
        kid,
        issuer,
        audience,
        expiration,
        paseto_keys: serde_json::json!({ "keys": jwk_list }),
    })
}

/// Mint a PASETO `v4.public` access token for a user, bound to session
/// `sid` and carrying the subject's ABAC `attrs` map (empty ⇒ the claim
/// is omitted from the wire form). Returns the token, the `sid` (echoed
/// for the caller's convenience), and its expiry (unix seconds).
///
/// # Errors
///
/// Returns [`AuthError::Sign`] when signing fails.
/// Mint an access token for `user_pid`, capping its `exp` at `max_exp` (epoch
/// seconds) when supplied so tokens never outlive a time-bound attribute grant
/// or capped session ceiling.
///
/// # Errors
///
/// When token signing fails.
pub fn sign_access_token_with_max_exp(
    user_pid: &str,
    email: &str,
    name: &str,
    sid: &str,
    attrs: BTreeMap<String, Vec<String>>,
    max_exp: Option<i64>,
) -> Result<(String, String, i64), AuthError> {
    let k = keys();
    let now = chrono::Utc::now().timestamp();
    let exp = capped_expiration(now + k.expiration, max_exp);
    let claims = Claims {
        sub: user_pid.to_string(),
        email: email.to_string(),
        name: name.to_string(),
        iss: k.issuer.clone(),
        aud: k.audience.clone(),
        exp,
        iat: now,
        nbf: None,
        sid: sid.to_string(),
        scope: Vec::new(),
        roles: Vec::new(),
        attrs,
    };
    let token = mint(&k.signing_keypair, &k.kid, &claims)?;
    Ok((token, sid.to_string(), exp))
}

/// Return `default_exp`, capped to `max_exp` when present.
#[must_use]
pub fn capped_expiration(default_exp: i64, max_exp: Option<i64>) -> i64 {
    match max_exp {
        Some(cap) if cap < default_exp => cap,
        _ => default_exp,
    }
}

/// Mint an access token for `user_pid` using the default token expiration.
///
/// # Errors
///
/// When token signing fails.
pub fn sign_access_token(
    user_pid: &str,
    email: &str,
    name: &str,
    sid: &str,
    attrs: BTreeMap<String, Vec<String>>,
) -> Result<(String, String, i64), AuthError> {
    sign_access_token_with_max_exp(user_pid, email, name, sid, attrs, None)
}

/// Sign `claims` into a `v4.public` token with `kid` in the footer, using
/// the given 64-byte Ed25519 keypair.
fn mint(keypair: &[u8; 64], kid: &str, claims: &Claims) -> Result<String, AuthError> {
    let key = Key::<64>::from(keypair);
    let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
    let payload = serde_json::to_string(claims).map_err(|e| AuthError::Sign(e.to_string()))?;
    let footer = format!(r#"{{"kid":"{kid}"}}"#);
    let mut builder = Paseto::<V4, Public>::builder();
    builder.set_payload(rusty_paseto::core::Payload::from(payload.as_str()));
    builder.set_footer(Footer::from(footer.as_str()));
    builder
        .try_sign(&private)
        .map_err(|e| AuthError::Sign(e.to_string()))
}

/// Verify a `v4.public` token against the local key **set** (selecting the
/// key by the footer `kid`), enforcing issuer, audience, expiry, and
/// not-before. Mirrors the peer-side `authentication-verifier`.
///
/// # Errors
///
/// Returns [`AuthError::Verify`] on any structural, signature, or claim
/// failure (including a missing/unknown footer `kid`).
pub fn verify_token(token: &str) -> Result<Claims, AuthError> {
    let k = keys();
    verify_with(k, token)
}

/// Verify against an explicit key set (used by [`verify_token`] and tests).
fn verify_with(k: &AuthKeys, token: &str) -> Result<Claims, AuthError> {
    if !token.starts_with("v4.public.") {
        return Err(AuthError::Verify("not a v4.public token".to_string()));
    }
    let untrusted =
        UntrustedToken::try_parse(token).map_err(|e| AuthError::Verify(e.to_string()))?;
    let footer = untrusted
        .footer_str()
        .map_err(|e| AuthError::Verify(e.to_string()))?
        .ok_or_else(|| AuthError::Verify("token footer has no kid".to_string()))?;
    let footer_json: serde_json::Value =
        serde_json::from_str(&footer).map_err(|e| AuthError::Verify(format!("footer: {e}")))?;
    let kid = footer_json
        .get("kid")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| AuthError::Verify("token footer has no kid".to_string()))?;
    let public = k
        .by_kid
        .get(kid)
        .ok_or_else(|| AuthError::Verify(format!("no key for kid {kid:?}")))?;
    let key = Key::<32>::from(public);
    let public_key = PasetoAsymmetricPublicKey::<V4, Public>::from(&key);
    let payload = Paseto::<V4, Public>::try_verify(
        token,
        &public_key,
        Footer::from(footer.as_str()),
        Option::<ImplicitAssertion>::None,
    )
    .map_err(|e| AuthError::Verify(e.to_string()))?;
    let claims: Claims =
        serde_json::from_str(&payload).map_err(|e| AuthError::Verify(format!("payload: {e}")))?;
    if claims.iss != k.issuer {
        return Err(AuthError::Verify("issuer mismatch".to_string()));
    }
    if claims.aud != k.audience {
        return Err(AuthError::Verify("audience mismatch".to_string()));
    }
    let now = chrono::Utc::now().timestamp();
    if let Some(nbf) = claims.nbf
        && now < nbf
    {
        return Err(AuthError::Verify("token not yet valid (nbf)".to_string()));
    }
    if now >= claims.exp {
        return Err(AuthError::Verify("token expired".to_string()));
    }
    Ok(claims)
}

// Bearer extractor: pulls `Authorization: Bearer <paseto>`, verifies it,
// and yields the `Claims`. Stateless — it does not touch the database;
// revocation (signout) is enforced separately by handlers that consult
// the `sessions` table.

impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = (StatusCode, &'static str);

    // The trait requires `async`; nothing here awaits.
    #[allow(clippy::unused_async_trait_impl)]
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or((StatusCode::UNAUTHORIZED, "missing authorization header"))?;
        let token = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
            .ok_or((StatusCode::UNAUTHORIZED, "expected bearer token"))?;
        let claims =
            verify_token(token.trim()).map_err(|_| (StatusCode::UNAUTHORIZED, "invalid token"))?;
        Ok(AuthUser(claims))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Build a deterministic key set from the dev seed (no env, no files).
    fn dev_keys() -> AuthKeys {
        build_keys(&DEV_SEED, &[]).expect("build dev keys")
    }

    // SEC-A1: the built-in DEV_SEED must NOT be usable as a signing key in
    // production — a deploy that forgets TOKEN_PRIVATE_KEY_SEED would
    // otherwise sign forgeable tokens. In production the fallback errors
    // (boot fails via `keys()`); in dev/test it still yields DEV_SEED so
    // local runs and this suite work offline.
    #[test]
    fn app_env_production_is_recognised() {
        // The regression this pins: the images set `APP_ENV`, so a guard that
        // did not read it would let production sign with the public dev seed.
        let lookup = |name: &str| (name == "APP_ENV").then(|| "production".to_string());
        assert!(names_production(lookup));
    }

    #[test]
    fn older_environment_name_is_still_honoured() {
        assert!(names_production(
            |name| (name == "RUST_ENV").then(|| "Production".to_string())
        ));
    }

    #[test]
    fn unknown_environments_fail_closed() {
        assert!(names_production(|name| {
            (name == "APP_ENV").then(|| "staging".to_string())
        }));
    }

    #[test]
    fn development_and_test_may_use_the_dev_seed() {
        assert!(!names_production(|_| None));
        for value in ["development", "test"] {
            assert!(!names_production(|name| {
                (name == "APP_ENV").then(|| value.to_string())
            }));
        }
    }

    #[test]
    fn any_production_signal_wins_over_a_development_one() {
        assert!(names_production(|name| match name {
            "APP_ENV" => Some("development".to_string()),
            "RUST_ENV" => Some("production".to_string()),
            _ => None,
        }));
    }

    #[test]
    fn dev_seed_fallback_refused_in_production() {
        assert!(
            dev_seed_fallback(true).is_err(),
            "DEV_SEED must be refused in production"
        );
        assert_eq!(
            dev_seed_fallback(false).expect("dev/test allows the dev seed"),
            DEV_SEED,
        );
    }

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        }
    }

    fn b64(bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(bytes)
    }

    /// A seed file in the temp directory, removed when dropped.
    struct SeedFile(std::path::PathBuf);
    impl SeedFile {
        fn new(contents: &str) -> Self {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!("auth-seed-{}-{n}", std::process::id()));
            std::fs::write(&path, contents).expect("write seed file");
            Self(path)
        }
        fn path(&self) -> &str {
            self.0.to_str().expect("utf-8 temp path")
        }
    }
    impl Drop for SeedFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// SEC-A1 at boot: production with no seed is refused; with a valid
    /// seed, inline or from a file, it boots; development may use the dev
    /// seed.
    #[test]
    fn boot_check_refuses_production_without_a_seed() {
        assert!(ensure_signing_seed_with(true, lookup(&[])).is_err());
        assert!(ensure_signing_seed_with(false, lookup(&[])).is_ok());
        let seed = b64(&OTHER_SEED);
        assert!(
            ensure_signing_seed_with(true, lookup(&[("TOKEN_PRIVATE_KEY_SEED", &seed)])).is_ok()
        );
        let file = SeedFile::new(&format!("{seed}\n"));
        assert!(
            ensure_signing_seed_with(true, lookup(&[("TOKEN_PRIVATE_KEY_FILE", file.path())]))
                .is_ok()
        );
    }

    /// A seed that is set but unusable stops boot, rather than passing the
    /// check and failing on the first token.
    #[test]
    fn boot_check_refuses_a_malformed_or_unreadable_seed() {
        for (why, pairs) in [
            ("empty", vec![("TOKEN_PRIVATE_KEY_SEED", "")]),
            ("not base64url", vec![("TOKEN_PRIVATE_KEY_SEED", "!!!")]),
            (
                "16 bytes",
                vec![("TOKEN_PRIVATE_KEY_SEED", "AAAAAAAAAAAAAAAAAAAAAA")],
            ),
            (
                "missing file",
                vec![("TOKEN_PRIVATE_KEY_FILE", "/nonexistent/seed")],
            ),
        ] {
            for production in [true, false] {
                assert!(
                    ensure_signing_seed_with(production, lookup(&pairs)).is_err(),
                    "{why} (production={production})"
                );
            }
        }
    }

    #[test]
    fn inline_seed_wins_over_file_and_both_are_trimmed() {
        let file = SeedFile::new(&b64(&DEV_SEED));
        let inline = format!("  {}  ", b64(&OTHER_SEED));
        let seed = load_seed_with(
            true,
            lookup(&[
                ("TOKEN_PRIVATE_KEY_SEED", &inline),
                ("TOKEN_PRIVATE_KEY_FILE", file.path()),
            ]),
        )
        .expect("loads");
        assert_eq!(seed, OTHER_SEED);
        let from_file = load_seed_with(true, lookup(&[("TOKEN_PRIVATE_KEY_FILE", file.path())]));
        assert_eq!(from_file.expect("loads"), DEV_SEED);
    }

    #[test]
    fn additional_keys_parse_skip_blanks_and_refuse_bad_entries() {
        assert_eq!(
            additional_public_keys_from(None).unwrap(),
            Vec::<[u8; 32]>::new()
        );
        let a = b64(&[1u8; 32]);
        let b = b64(&[2u8; 32]);
        let keys = additional_public_keys_from(Some(format!(" {a}, ,{b},"))).unwrap();
        assert_eq!(keys, vec![[1u8; 32], [2u8; 32]]);
        assert!(additional_public_keys_from(Some("!!!".into())).is_err());
        assert!(additional_public_keys_from(Some(b64(&[3u8; 16]))).is_err());
    }

    /// Each structural and claim check refuses its own failure.
    #[test]
    fn verify_refuses_each_kind_of_bad_token() {
        let k = dev_keys();
        let good = mint(&k.signing_keypair, &k.kid, &claims_for(&k, "s", 3600)).unwrap();
        assert!(verify_with(&k, &good).is_ok());

        let with = |edit: &dyn Fn(&mut Claims)| {
            let mut c = claims_for(&k, "s", 3600);
            edit(&mut c);
            mint(&k.signing_keypair, &k.kid, &c).unwrap()
        };
        let cases: Vec<(&str, String)> = vec![
            ("wrong prefix", good.replacen("v4.public.", "v4.local.", 1)),
            ("issuer", with(&|c| c.iss = "someone-else".into())),
            ("audience", with(&|c| c.aud = "another-api".into())),
            (
                "not yet valid",
                with(&|c| c.nbf = Some(chrono::Utc::now().timestamp() + 600)),
            ),
        ];
        for (why, token) in cases {
            assert!(verify_with(&k, &token).is_err(), "{why}");
        }

        // A footer that is not JSON, or carries no kid, selects no key.
        let unsigned = good.rsplit_once('.').unwrap().0;
        for footer in ["not-json", r#"{"other":"x"}"#] {
            let token = format!("{unsigned}.{}", b64(footer.as_bytes()));
            assert!(verify_with(&k, &token).is_err(), "footer {footer}");
        }
    }

    #[test]
    fn key_errors_display_their_kind() {
        assert_eq!(
            AuthError::Keys("k".into()).to_string(),
            "paseto key error: k"
        );
        assert_eq!(
            AuthError::Sign("s".into()).to_string(),
            "paseto sign error: s"
        );
        assert_eq!(
            AuthError::Verify("v".into()).to_string(),
            "paseto verify error: v"
        );
    }

    // A second, throwaway seed distinct from the dev seed.
    const OTHER_SEED: [u8; 32] = [
        9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9,
        9, 9,
    ];

    fn claims_for(k: &AuthKeys, sid: &str, exp_offset: i64) -> Claims {
        let now = chrono::Utc::now().timestamp();
        Claims {
            sub: "11111111-1111-1111-1111-111111111111".to_string(),
            email: "alice@example.com".to_string(),
            name: "Alice".to_string(),
            iss: k.issuer.clone(),
            aud: k.audience.clone(),
            exp: now + exp_offset,
            iat: now,
            nbf: None,
            sid: sid.to_string(),
            scope: Vec::new(),
            roles: Vec::new(),
            attrs: BTreeMap::new(),
        }
    }

    #[test]
    fn published_key_set_is_one_ed25519_key() {
        let k = dev_keys();
        let key = &k.paseto_keys["keys"][0];
        assert_eq!(key["kty"], "OKP");
        assert_eq!(key["crv"], "Ed25519");
        assert_eq!(key["use"], "sig");
        assert_eq!(key["kid"].as_str(), Some(k.kid.as_str()));
        assert!(key["x"].as_str().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn mint_then_verify_round_trips_claims() {
        let k = dev_keys();
        let claims = claims_for(&k, "session-abc", 3600);
        let token = mint(&k.signing_keypair, &k.kid, &claims).expect("mint");
        let got = verify_with(&k, &token).expect("verify");
        assert_eq!(got.sub, claims.sub);
        assert_eq!(got.email, "alice@example.com");
        assert_eq!(got.iss, k.issuer);
        assert_eq!(got.aud, k.audience);
        assert_eq!(got.sid, "session-abc");
    }

    #[test]
    fn attrs_claim_round_trips_mint_to_verify() {
        let k = dev_keys();
        let mut claims = claims_for(&k, "session-abc", 3600);
        claims
            .attrs
            .insert("access".to_string(), vec!["write".to_string()]);
        claims.attrs.insert(
            "dept".to_string(),
            vec!["cardiology".to_string(), "oncology".to_string()],
        );
        let token = mint(&k.signing_keypair, &k.kid, &claims).expect("mint");
        let got = verify_with(&k, &token).expect("verify");
        assert_eq!(got.attrs, claims.attrs);
    }

    #[test]
    fn empty_attrs_claim_is_omitted_from_the_payload() {
        // skip_serializing_if: an empty map never reaches the wire, so
        // pre-ABAC verifiers see the exact pre-0.3 payload shape.
        let k = dev_keys();
        let claims = claims_for(&k, "s", 3600);
        let payload = serde_json::to_value(&claims).expect("serialize");
        assert!(payload.get("attrs").is_none());
        // …and it still deserializes back to an empty map.
        let got: Claims = serde_json::from_value(payload).expect("deserialize");
        assert!(got.attrs.is_empty());
    }

    #[test]
    fn expired_token_is_rejected() {
        let k = dev_keys();
        let claims = claims_for(&k, "s", -10_000);
        let token = mint(&k.signing_keypair, &k.kid, &claims).expect("mint");
        assert!(verify_with(&k, &token).is_err());
    }

    #[test]
    fn tampered_token_is_rejected() {
        let k = dev_keys();
        let claims = claims_for(&k, "s", 3600);
        let token = mint(&k.signing_keypair, &k.kid, &claims).expect("mint");
        let mut parts: Vec<&str> = token.split('.').collect();
        let mut payload = parts[2].to_string();
        let last = payload.len() - 1;
        let swapped = if &payload[last..] == "A" { "B" } else { "A" };
        payload.replace_range(last.., swapped);
        parts[2] = &payload;
        let tampered = parts.join(".");
        assert!(verify_with(&k, &tampered).is_err());
    }

    #[test]
    fn garbage_token_is_rejected() {
        let k = dev_keys();
        assert!(verify_with(&k, "not.a.paseto").is_err());
        assert!(verify_with(&k, "").is_err());
        assert!(verify_with(&k, "v2.public.aaaa").is_err());
    }

    #[test]
    fn additional_key_token_still_verifies_after_rotation() {
        // OTHER used to be primary; now it is an additional verify-only key
        // alongside the dev primary.
        let other_public = SigningKey::from_bytes(&OTHER_SEED)
            .verifying_key()
            .to_bytes();
        let k = build_keys(&DEV_SEED, &[other_public]).expect("build");
        assert_eq!(k.key_count(), 2);

        // A token signed by the (now additional) OTHER key verifies.
        let other_keypair = SigningKey::from_bytes(&OTHER_SEED).to_keypair_bytes();
        let other_kid = kid_for(&other_public);
        let claims = claims_for(&k, "s", 3600);
        let token = mint(&other_keypair, &other_kid, &claims).expect("mint");
        assert!(verify_with(&k, &token).is_ok());

        // A token signed by the primary also verifies.
        let primary = mint(&k.signing_keypair, &k.kid, &claims).expect("mint");
        assert!(verify_with(&k, &primary).is_ok());
    }

    #[test]
    fn unknown_kid_token_is_rejected() {
        // Set with only the primary; OTHER is not in the set.
        let k = build_keys(&DEV_SEED, &[]).expect("build");
        let other_keypair = SigningKey::from_bytes(&OTHER_SEED).to_keypair_bytes();
        let other_kid = kid_for(
            &SigningKey::from_bytes(&OTHER_SEED)
                .verifying_key()
                .to_bytes(),
        );
        let claims = claims_for(&k, "s", 3600);
        let token = mint(&other_keypair, &other_kid, &claims).expect("mint");
        assert!(verify_with(&k, &token).is_err());
    }

    #[test]
    fn duplicate_additional_key_is_deduplicated() {
        let primary_public = SigningKey::from_bytes(&DEV_SEED).verifying_key().to_bytes();
        // Passing the primary's own public key as "additional" must not add
        // a second key-set entry.
        let k = build_keys(&DEV_SEED, &[primary_public]).expect("build");
        assert_eq!(k.key_count(), 1);
        assert_eq!(k.paseto_keys["keys"].as_array().unwrap().len(), 1);
    }
}
