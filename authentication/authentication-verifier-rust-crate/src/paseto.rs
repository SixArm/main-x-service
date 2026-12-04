//! PASETO v4.public verification: the `paseto` feature (on by default).
//!
//! Everything that touches `rusty_paseto` lives here so a build with
//! `--no-default-features` carries no PASETO code at all.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

// base64url (no padding) decodes the published key's `x` component.
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
// The PASETO v4.public verify primitive plus the key / footer wrapper
// types. `UntrustedToken` lets us read the (authenticated) footer to
// select a key *before* verifying the signature.
use rusty_paseto::core::{
    Footer, ImplicitAssertion, Key, Paseto, PasetoAsymmetricPublicKey, Public, UntrustedToken, V4,
};

use crate::{Claims, VerifyError};

/// One published verification key, tagged with the algorithm it is for.
///
/// Modelled as an enum rather than a byte string plus an algorithm field
/// so that **verification cannot fall through to a default**. Adding a
/// variant forces every match to be revisited; an unrecognised key can
/// only ever land in [`Unsupported`](VerificationKey::Unsupported), which
/// has no key material and therefore no path to an accept.
#[derive(Debug, Clone)]
enum VerificationKey {
    /// Ed25519 raw public key — the algorithm PASETO `v4.public` uses.
    Ed25519(Box<[u8; 32]>),
    /// A key this build does not implement, retained only so the verifier
    /// can say *why* it is refusing rather than reporting the `kid` as
    /// unknown. Carries no key material.
    Unsupported {
        /// Algorithm label from the key set, for the error message.
        label: String,
    },
}

impl VerificationKey {
    /// Parse one JWK-shaped entry.
    ///
    /// Returns `None` when the entry cannot be indexed at all (no `kid`),
    /// since such a key could never be selected.
    fn from_jwk(jwk: &serde_json::Value) -> Result<Option<(String, Self)>, VerifyError> {
        let Some(kid) = jwk.get("kid").and_then(serde_json::Value::as_str) else {
            // An entry with no `kid` is unselectable. For a supported
            // algorithm that is a malformed key set; for one we do not
            // implement it is simply not our business.
            if is_ed25519(jwk) {
                return Err(VerifyError::Keys("ed25519 jwk missing \"kid\"".to_string()));
            }
            return Ok(None);
        };
        if !is_ed25519(jwk) {
            return Ok(Some((
                kid.to_string(),
                Self::Unsupported {
                    label: algorithm_label(jwk),
                },
            )));
        }
        let x = jwk
            .get("x")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| VerifyError::Keys(format!("jwk {kid} missing \"x\"")))?;
        let bytes = URL_SAFE_NO_PAD
            .decode(x)
            .map_err(|err| VerifyError::Keys(format!("jwk {kid}: bad base64url x: {err}")))?;
        let key: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| VerifyError::Keys(format!("jwk {kid}: x is not 32 bytes")))?;
        Ok(Some((kid.to_string(), Self::Ed25519(Box::new(key)))))
    }
}

/// Whether a JWK entry declares the one algorithm this build implements.
fn is_ed25519(jwk: &serde_json::Value) -> bool {
    jwk.get("kty").and_then(serde_json::Value::as_str) == Some("OKP")
        && jwk.get("crv").and_then(serde_json::Value::as_str) == Some("Ed25519")
}

/// A human-readable label for an algorithm this build does not implement.
///
/// Deliberately assembled from whatever the entry advertises rather than
/// matched against a fixed list of future algorithms: the JOSE/COSE
/// registrations for post-quantum signatures were still settling when
/// this was written, and guessing at names here would age badly. The
/// label exists to be read in a log line, not to be matched on.
fn algorithm_label(jwk: &serde_json::Value) -> String {
    let field = |name: &str| {
        jwk.get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?")
            .to_string()
    };
    match jwk.get("alg").and_then(serde_json::Value::as_str) {
        Some(alg) => format!("{}/{alg}", field("kty")),
        None => format!("{}/{}", field("kty"), field("crv")),
    }
}

/// A set of published verification keys (indexed by `kid`) plus the issuer /
/// audience policy applied to every token. Construct once at boot, then
/// share behind an `Arc` and call [`verify`](Verifier::verify) per
/// request — verification is read-only and allocation-light.
///
/// `kid` is an opaque string assigned by the auth-service and carried in
/// each token's footer; the verifier indexes its keys by exactly that
/// `kid`, so key selection at verify time is a direct map lookup.
pub struct Verifier {
    /// Published keys by `kid`, each tagged with its algorithm. Populated
    /// at construction; never mutated, so a `Verifier` is safe to share
    /// immutably across threads.
    ///
    /// Keys for algorithms this build does not implement are **kept**
    /// rather than dropped, so a token naming one is refused with a
    /// diagnosis instead of being reported as an unknown `kid`.
    keys: HashMap<String, VerificationKey>,
    /// Expected issuer (`iss`) enforced on every token.
    issuer: String,
    /// Expected audience (`aud`) enforced on every token.
    audience: String,
}

impl Verifier {
    /// Build a verifier from an in-memory key-set document, validating
    /// tokens against `issuer` (`iss`) and `audience` (`aud`).
    ///
    /// The document mirrors a JWK set restricted to Ed25519:
    /// `{ "keys": [ { "kty": "OKP", "crv": "Ed25519", "kid": "...",
    /// "x": "<base64url 32-byte public key>" }, ... ] }`. Entries whose
    /// `kty`/`crv` are not `OKP`/`Ed25519` are skipped. An empty key set is
    /// permitted — it yields a verifier that rejects every token with
    /// [`VerifyError::UnknownKid`], so a service can boot before its key
    /// source is reachable without panicking.
    ///
    /// # Errors
    ///
    /// [`VerifyError::Keys`] when the document lacks a `keys` array, an
    /// Ed25519 key is missing `kid` / `x`, or `x` is not a 32-byte
    /// base64url value.
    ///
    /// # Examples
    ///
    /// ```
    /// # use authentication_verifier::Verifier;
    /// let keys = serde_json::json!({ "keys": [] });
    /// let verifier = Verifier::from_paseto_keys_value(&keys, "authentication-service", "main-x-service")?;
    /// assert_eq!(verifier.key_count(), 0);
    /// # Ok::<(), authentication_verifier::VerifyError>(())
    /// ```
    pub fn from_paseto_keys_value(
        keys_doc: &serde_json::Value,
        issuer: &str,
        audience: &str,
    ) -> Result<Self, VerifyError> {
        let entries = keys_doc
            .get("keys")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| VerifyError::Keys("missing \"keys\" array".to_string()))?;

        let mut keys: HashMap<String, VerificationKey> = HashMap::new();
        for jwk in entries {
            let Some((kid, key)) = VerificationKey::from_jwk(jwk)? else {
                continue;
            };
            // A repeated `kid` is a malformed key set, not a last-wins
            // merge. Silently overwriting would let a key set that
            // advertises the same id twice — say, mid-rotation across two
            // algorithms — resolve differently depending on array order,
            // and a verifier whose answer depends on JSON ordering is not
            // one anybody should trust.
            if keys.insert(kid.clone(), key).is_some() {
                return Err(VerifyError::Keys(format!(
                    "duplicate kid {kid:?} in key set"
                )));
            }
        }

        Ok(Self {
            keys,
            issuer: issuer.to_string(),
            audience: audience.to_string(),
        })
    }

    /// Number of **usable** verification keys loaded.
    ///
    /// Counts only keys whose algorithm this build implements, so a
    /// health check reading this cannot be reassured by a key set full of
    /// keys it cannot verify with. A count of zero means no token can
    /// verify, which usually signals a key set that failed to load — or,
    /// now, an issuer that has moved entirely to an algorithm this binary
    /// does not support.
    #[must_use]
    pub fn key_count(&self) -> usize {
        self.keys
            .values()
            .filter(|k| matches!(k, VerificationKey::Ed25519(_)))
            .count()
    }

    /// Number of loaded keys whose algorithm this build does **not**
    /// implement.
    ///
    /// Non-zero means the issuer publishes keys this binary cannot use.
    /// That is normal and expected mid-rollout — the issuer adds the new
    /// algorithm before every verifier understands it — and is the signal
    /// to upgrade verifiers before the old keys are withdrawn. Worth
    /// exporting as a metric for exactly that reason.
    #[must_use]
    pub fn unsupported_key_count(&self) -> usize {
        self.keys
            .values()
            .filter(|k| matches!(k, VerificationKey::Unsupported { .. }))
            .count()
    }

    /// The algorithm labels this verifier holds keys for, usable or not,
    /// sorted and deduplicated — for logging what a key set actually
    /// advertises.
    #[must_use]
    pub fn algorithms(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .keys
            .values()
            .map(|k| match k {
                VerificationKey::Ed25519(_) => "OKP/Ed25519".to_string(),
                VerificationKey::Unsupported { label } => label.clone(),
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Verify a PASETO `v4.public` bearer token: select the key by the
    /// footer `kid`, check the Ed25519 signature, then enforce issuer,
    /// audience, expiry, and not-before.
    ///
    /// Steps run cheapest-rejection-first: confirm the `v4.public` header,
    /// read the (authenticated) footer for its `kid`, select the key, then
    /// perform the signature check and finally the claim policy.
    ///
    /// # Errors
    ///
    /// - [`VerifyError::Malformed`] if the token is not a structurally
    ///   valid `v4.public` token or its footer is not `{ "kid": ... }`.
    /// - [`VerifyError::MissingKid`] if the footer carries no `kid`.
    /// - [`VerifyError::UnknownKid`] if the `kid` matches no loaded key.
    /// - [`VerifyError::Paseto`] if the Ed25519 signature check fails.
    /// - [`VerifyError::Claim`] if `iss` / `aud` / `exp` / `nbf` do not
    ///   satisfy the policy.
    ///
    /// # Examples
    ///
    /// ```
    /// # use authentication_verifier::{Verifier, VerifyError};
    /// let keys = serde_json::json!({ "keys": [] });
    /// let verifier = Verifier::from_paseto_keys_value(&keys, "authentication-service", "main-x-service")?;
    /// assert!(verifier.verify("not.a.paseto").is_err());
    /// # Ok::<(), VerifyError>(())
    /// ```
    pub fn verify(&self, token: &str) -> Result<Claims, VerifyError> {
        // 1. Pin the version + purpose by the literal header. PASETO has no
        //    algorithm field, so this is the whole "alg" decision.
        if !token.starts_with("v4.public.") {
            return Err(VerifyError::Malformed("not a v4.public token".to_string()));
        }
        // 2. Parse the token without trusting it, and read its footer. The
        //    footer is authenticated (covered by the signature), so reading
        //    the `kid` here and feeding the same footer back to `try_verify`
        //    is safe: tampering with it fails the signature check in step 4.
        let untrusted =
            UntrustedToken::try_parse(token).map_err(|err| VerifyError::Paseto(err.to_string()))?;
        let footer = untrusted
            .footer_str()
            .map_err(|err| VerifyError::Paseto(err.to_string()))?
            .ok_or(VerifyError::MissingKid)?;
        let footer_json: serde_json::Value = serde_json::from_str(&footer)
            .map_err(|err| VerifyError::Malformed(format!("footer is not json: {err}")))?;
        let kid = footer_json
            .get("kid")
            .and_then(serde_json::Value::as_str)
            .ok_or(VerifyError::MissingKid)?;
        // 3. Select the published key for this `kid`. A miss means we hold
        //    no key for this signer (stale cache, wrong issuer, or forgery).
        let selected = self
            .keys
            .get(kid)
            .ok_or_else(|| VerifyError::UnknownKid(kid.to_string()))?;
        // Dispatch on the key's declared algorithm. The match is
        // exhaustive over `VerificationKey`, so a future algorithm cannot
        // silently reach the Ed25519 path: adding a variant breaks this
        // compile until it is handled deliberately.
        let key_bytes = match selected {
            VerificationKey::Ed25519(bytes) => bytes,
            VerificationKey::Unsupported { label } => {
                return Err(VerifyError::UnsupportedAlgorithm {
                    kid: kid.to_string(),
                    algorithm: label.clone(),
                });
            }
        };
        let key = Key::<32>::from(key_bytes.as_ref());
        let public_key = PasetoAsymmetricPublicKey::<V4, Public>::from(&key);
        // 4. Verify the Ed25519 signature over (header, payload, footer).
        let payload = Paseto::<V4, Public>::try_verify(
            token,
            &public_key,
            Footer::from(footer.as_str()),
            Option::<ImplicitAssertion>::None,
        )
        .map_err(|err| VerifyError::Paseto(err.to_string()))?;
        // 5. Reconstruct claims and apply the issuer/audience/expiry policy.
        let claims: Claims = serde_json::from_str(&payload)
            .map_err(|err| VerifyError::Malformed(format!("payload is not claims json: {err}")))?;
        self.check_claims(&claims)?;
        Ok(claims)
    }

    /// Apply the registered-claim policy: `iss`, `aud`, `exp`, and `nbf`.
    fn check_claims(&self, claims: &Claims) -> Result<(), VerifyError> {
        if claims.iss != self.issuer {
            return Err(VerifyError::Claim(format!(
                "issuer mismatch: expected {:?}, got {:?}",
                self.issuer, claims.iss
            )));
        }
        if claims.aud != self.audience {
            return Err(VerifyError::Claim(format!(
                "audience mismatch: expected {:?}, got {:?}",
                self.audience, claims.aud
            )));
        }
        let now = now_unix();
        if let Some(nbf) = claims.nbf
            && now < nbf
        {
            return Err(VerifyError::Claim("token not yet valid (nbf)".to_string()));
        }
        if now >= claims.exp {
            return Err(VerifyError::Claim("token expired (exp)".to_string()));
        }
        Ok(())
    }
}

/// Current unix time in seconds, saturating to `i64::MAX` if the clock is
/// before the epoch (which would make every token "expired").
fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(i64::MAX)
}

/// HTTP-loading constructor, available only with the `fetch` feature.
///
/// Kept in its own `cfg`-gated `impl` so the default build pulls in no
/// HTTP stack and does no I/O whatsoever.
#[cfg(feature = "fetch")]
impl Verifier {
    /// Fetch the key set from `url` over HTTPS and build a verifier. Call
    /// once at boot; the auth-service rotates keys rarely, so a process can
    /// cache the result for its lifetime (or refetch on
    /// [`VerifyError::UnknownKid`] to pick up a rotation).
    ///
    /// # Errors
    ///
    /// [`VerifyError::Fetch`] on any transport / non-2xx / decode error, or
    /// [`VerifyError::Keys`] when the fetched body is not a valid key set.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use authentication_verifier::Verifier;
    /// # async fn run() -> Result<(), authentication_verifier::VerifyError> {
    /// let verifier = Verifier::from_paseto_keys_url(
    ///     "https://auth.example.com/.well-known/paseto-keys",
    ///     "authentication-service",
    ///     "main-x-service",
    /// )
    /// .await?;
    /// # let _ = verifier;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn from_paseto_keys_url(
        url: &str,
        issuer: &str,
        audience: &str,
    ) -> Result<Self, VerifyError> {
        // SEC-V1: hard cap on the key-set body so a hostile endpoint can't
        // OOM the peer. A published key set is a few hundred bytes.
        const MAX_KEYS_BYTES: usize = 64 * 1024;
        // SEC-V1: only fetch the key set over TLS — a plaintext (`http://`)
        // or silently-downgraded fetch lets a network attacker inject their
        // own Ed25519 public key, which is full **token forgery**. The one
        // exception is a **loopback** host (`127.0.0.1` / `::1` / `localhost`),
        // which is not reachable by a network attacker and is where dev/CI
        // key servers run. Redirects are forbidden below so an `https` URL
        // can't be bounced to plaintext.
        if !url_scheme_is_permitted(url) {
            return Err(VerifyError::Fetch(format!(
                "key-set URL must be https:// (or http:// on loopback); refusing to fetch {url}"
            )));
        }
        // reqwest's `rustls-no-provider` panics when a client is built with no
        // process-default provider, and rustls picking the one compiled-in
        // provider by itself does not satisfy it. An `Err` only means a
        // provider is already installed, which is fine.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = reqwest::Client::builder()
            // SEC-V1: bound boot time so a hung/slow key endpoint can't stall
            // startup indefinitely.
            .timeout(std::time::Duration::from_secs(10))
            // SEC-V1: no redirects, so an https→http (or cross-host) bounce
            // can't defeat the scheme check above.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| VerifyError::Fetch(e.to_string()))?;
        let mut response = client
            .get(url)
            .send()
            .await
            .map_err(|e| VerifyError::Fetch(e.to_string()))?
            .error_for_status()
            .map_err(|e| VerifyError::Fetch(e.to_string()))?;

        // SEC-V1: read the body with the hard size cap (above) so a hostile
        // endpoint can't OOM the peer with an unbounded response.
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| VerifyError::Fetch(e.to_string()))?
        {
            if buf.len() + chunk.len() > MAX_KEYS_BYTES {
                return Err(VerifyError::Fetch(format!(
                    "key set exceeds the {MAX_KEYS_BYTES}-byte limit"
                )));
            }
            buf.extend_from_slice(&chunk);
        }
        let body: serde_json::Value =
            serde_json::from_slice(&buf).map_err(|e| VerifyError::Fetch(e.to_string()))?;
        Self::from_paseto_keys_value(&body, issuer, audience)
    }
}

/// A **hot-reloadable** [`Verifier`] holder for **key rotation**: the
/// active verifier (its published Ed25519 key set) can be swapped at
/// runtime — e.g. by a periodic re-fetch of `/.well-known/paseto-keys` —
/// **without a restart**, while the per-request verify path stays
/// lock-light.
///
/// It wraps an `Arc<Verifier>` behind an `RwLock` (the same shape as
/// [`ReloadablePolicy`](crate::ReloadablePolicy)). Per request a guard
/// calls [`current`](Self::current) — a brief read-lock returning a cheap
/// `Arc` clone it verifies against; a refresh calls
/// [`store`](Self::store) — a brief write-lock swapping the `Arc`. A
/// verification in flight during a refresh finishes against its snapshot.
/// Poison-safe: a panic elsewhere never makes `current`/`store` panic.
///
/// The **refresh trigger** (a periodic timer, a signal) is the service's
/// concern — this type only holds and swaps the value. A refresh should
/// keep the current verifier on a fetch failure (never swap to an empty
/// key set), so a transient auth-service outage cannot lock everyone out.
///
/// (No `Debug` — [`Verifier`] deliberately does not derive it, so its key
/// material never lands in a debug log.)
pub struct ReloadableVerifier {
    inner: std::sync::RwLock<std::sync::Arc<Verifier>>,
}

impl ReloadableVerifier {
    /// Wrap an initial verifier (e.g. the one built/fetched at boot).
    #[must_use]
    pub fn new(verifier: Verifier) -> Self {
        Self {
            inner: std::sync::RwLock::new(std::sync::Arc::new(verifier)),
        }
    }

    /// The currently active verifier — a cheap `Arc` clone taken under a
    /// brief read-lock. Verify against the returned snapshot; a
    /// concurrent [`store`](Self::store) does not affect it.
    #[must_use]
    pub fn current(&self) -> std::sync::Arc<Verifier> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Atomically replace the active verifier (a brief write-lock) — e.g.
    /// after re-fetching a rotated key set. New requests verify against
    /// the new key set; in-flight ones finish against their snapshot.
    pub fn store(&self, verifier: Verifier) {
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = std::sync::Arc::new(verifier);
    }
}

/// Whether a key-set URL may be fetched (SEC-V1): `https` to any host, or
/// `http` only to a **loopback** host (`127.0.0.1` / `::1` / `localhost`),
/// which a network attacker cannot intercept and where dev/CI key servers
/// run. Any other scheme, a non-loopback `http` host, or an unparseable URL
/// is refused. Pure, so it is unit-tested without network access.
#[cfg(feature = "fetch")]
fn url_scheme_is_permitted(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    match parsed.scheme() {
        "https" => true,
        "http" => matches!(
            parsed.host_str(),
            Some("127.0.0.1" | "::1" | "[::1]" | "localhost")
        ),
        _ => false,
    }
}

/// Offline unit tests.
///
/// The whole suite runs without network access: a fixed Ed25519 keypair
/// plays the auth-service's signing role, a key set is derived from its
/// public half exactly as the service would publish it, and tokens are
/// minted locally so each verification path is exercised deterministically.
#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use rusty_paseto::core::{PasetoAsymmetricPrivateKey, Payload};
    use std::collections::BTreeMap;

    // A fixed 32-byte Ed25519 seed → deterministic keypair, used only to
    // exercise the verifier offline. Not used anywhere in production.
    const TEST_SEED: [u8; 32] = [
        7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7,
        7, 7,
    ];
    const ISSUER: &str = "authentication-service";
    const AUDIENCE: &str = "main-x-service";
    const KID: &str = "test-key-1";

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&TEST_SEED)
    }

    // Build a key-set document from the test public key, mirroring exactly
    // how the auth-service publishes (kty, crv, kid, x).
    fn test_keys() -> serde_json::Value {
        let public = signing_key().verifying_key().to_bytes();
        let x = URL_SAFE_NO_PAD.encode(public);
        serde_json::json!({
            "keys": [{ "kty": "OKP", "crv": "Ed25519", "use": "sig", "kid": KID, "x": x }]
        })
    }

    // Mint a v4.public token with the given footer kid and claims, using
    // the test private key — the inverse of what the verifier does.
    fn sign(kid: &str, claims: &Claims) -> String {
        let payload = serde_json::to_string(claims).expect("serialize claims");
        sign_payload(kid, &payload)
    }

    // Mint a v4.public token from a raw JSON payload string, so tests can
    // exercise wire forms `Claims` itself would not serialize (e.g. a
    // pre-0.3 token with no `attrs` member at all).
    fn sign_payload(kid: &str, payload: &str) -> String {
        let keypair = signing_key().to_keypair_bytes(); // [u8; 64]
        let key = Key::<64>::from(keypair);
        let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
        let footer = format!(r#"{{"kid":"{kid}"}}"#);
        let mut builder = Paseto::<V4, Public>::builder();
        builder.set_payload(Payload::from(payload));
        builder.set_footer(Footer::from(footer.as_str()));
        builder.try_sign(&private).expect("sign")
    }

    // Claims whose `exp` is `exp_offset` seconds from a fixed reference
    // "now" comfortably in the future, so well-formed tokens are unexpired
    // regardless of the real clock; large negative offsets expire them.
    fn claims(exp_offset: i64) -> Claims {
        let now = 1_900_000_000; // year 2030
        Claims {
            sub: "11111111-1111-1111-1111-111111111111".to_string(),
            email: "alice@example.com".to_string(),
            name: "Alice".to_string(),
            iss: ISSUER.to_string(),
            aud: AUDIENCE.to_string(),
            exp: now + exp_offset,
            iat: now,
            nbf: None,
            sid: "22222222-2222-2222-2222-222222222222".to_string(),
            scope: vec![],
            roles: vec![],
            attrs: BTreeMap::new(),
        }
    }

    #[test]
    fn valid_token_round_trips_claims() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        assert_eq!(verifier.key_count(), 1);
        let token = sign(KID, &claims(3600));
        let got = verifier.verify(&token).expect("verify");
        assert_eq!(got.sub, "11111111-1111-1111-1111-111111111111");
        assert_eq!(got.email, "alice@example.com");
        assert_eq!(got.iss, ISSUER);
        assert_eq!(got.aud, AUDIENCE);
        assert_eq!(got.sid, "22222222-2222-2222-2222-222222222222");
    }

    #[test]
    fn attrs_claim_round_trips_mint_to_verify() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let mut c = claims(3600);
        c.attrs.insert(
            "access".to_string(),
            vec!["write".to_string(), "admin".to_string()],
        );
        c.attrs
            .insert("dept".to_string(), vec!["cardiology".to_string()]);
        let token = sign(KID, &c);
        let got = verifier.verify(&token).expect("verify");
        assert_eq!(got.attrs, c.attrs);
    }

    #[test]
    fn absent_attrs_claim_verifies_to_empty_map() {
        // A pre-0.3 token carries no `attrs` member at all; it must verify
        // and land as an empty map — no re-issue needed.
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let now = 1_900_000_000_i64;
        let payload = serde_json::json!({
            "sub": "11111111-1111-1111-1111-111111111111",
            "email": "alice@example.com",
            "name": "Alice",
            "iss": ISSUER,
            "aud": AUDIENCE,
            "exp": now + 3600,
            "iat": now,
            "sid": "22222222-2222-2222-2222-222222222222",
        })
        .to_string();
        let token = sign_payload(KID, &payload);
        let got = verifier.verify(&token).expect("verify");
        assert!(got.attrs.is_empty());
    }

    #[test]
    fn expired_token_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let token = sign(KID, &claims(-10_000_000_000));
        assert!(matches!(
            verifier.verify(&token),
            Err(VerifyError::Claim(_))
        ));
    }

    #[test]
    fn not_yet_valid_token_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let mut c = claims(3600);
        c.nbf = Some(1_900_000_000); // year 2030, after the real clock
        let token = sign(KID, &c);
        assert!(matches!(
            verifier.verify(&token),
            Err(VerifyError::Claim(_))
        ));
    }

    #[test]
    fn wrong_audience_is_rejected() {
        let verifier =
            Verifier::from_paseto_keys_value(&test_keys(), ISSUER, "some-other-service").unwrap();
        let token = sign(KID, &claims(3600));
        assert!(matches!(
            verifier.verify(&token),
            Err(VerifyError::Claim(_))
        ));
    }

    #[test]
    fn wrong_issuer_is_rejected() {
        let verifier =
            Verifier::from_paseto_keys_value(&test_keys(), "some-other-issuer", AUDIENCE).unwrap();
        let token = sign(KID, &claims(3600));
        assert!(matches!(
            verifier.verify(&token),
            Err(VerifyError::Claim(_))
        ));
    }

    /// A published key with no `x` is a key-set error naming the kid.
    #[test]
    fn key_without_x_is_a_key_set_error() {
        let mut keys = test_keys();
        keys["keys"][0].as_object_mut().unwrap().remove("x");
        match Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE) {
            Err(VerifyError::Keys(msg)) => assert!(msg.contains("missing \"x\""), "{msg}"),
            Err(other) => panic!("expected a key-set error, got {other:?}"),
            Ok(_) => panic!("a key without x must not load"),
        }
    }

    /// A token with no footer carries no kid, so it cannot select a key.
    #[test]
    fn token_without_footer_is_missing_kid() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let token = sign(KID, &claims(3600));
        let no_footer = token.rsplit_once('.').expect("has a footer").0.to_string();
        assert!(matches!(
            verifier.verify(&no_footer),
            Err(VerifyError::MissingKid)
        ));
    }

    #[test]
    fn unknown_kid_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let token = sign("not-a-known-kid", &claims(3600));
        assert!(matches!(
            verifier.verify(&token),
            Err(VerifyError::UnknownKid(_))
        ));
    }

    #[test]
    fn tampered_payload_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let token = sign(KID, &claims(3600));
        // Flip a character in the payload segment (index 2 of v4.public.X.Y).
        let mut parts: Vec<&str> = token.split('.').collect();
        let mut payload = parts[2].to_string();
        let last = payload.len() - 1;
        let swapped = if &payload[last..] == "A" { "B" } else { "A" };
        payload.replace_range(last.., swapped);
        parts[2] = &payload;
        let tampered = parts.join(".");
        assert!(verifier.verify(&tampered).is_err());
    }

    #[test]
    fn garbage_token_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        assert!(verifier.verify("not.a.paseto").is_err());
        assert!(verifier.verify("").is_err());
        // A wrong-version token is rejected on the header check.
        assert!(matches!(
            verifier.verify("v2.public.aaaa"),
            Err(VerifyError::Malformed(_))
        ));
    }

    #[test]
    fn empty_key_set_builds_but_rejects_everything() {
        let keys = serde_json::json!({ "keys": [] });
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        assert_eq!(verifier.key_count(), 0);
        let token = sign(KID, &claims(3600));
        assert!(matches!(
            verifier.verify(&token),
            Err(VerifyError::UnknownKid(_))
        ));
    }

    #[test]
    fn key_set_without_keys_array_errors() {
        let keys = serde_json::json!({ "not_keys": [] });
        assert!(matches!(
            Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE),
            Err(VerifyError::Keys(_))
        ));
    }

    #[test]
    fn non_ed25519_keys_are_skipped() {
        let keys = serde_json::json!({
            "keys": [{ "kty": "RSA", "kid": "rsa-1", "n": "a", "e": "b" }]
        });
        let verifier = Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE).unwrap();
        assert_eq!(verifier.key_count(), 0);
    }

    #[test]
    fn ed25519_key_missing_kid_errors() {
        let public = signing_key().verifying_key().to_bytes();
        let x = URL_SAFE_NO_PAD.encode(public);
        let keys = serde_json::json!({
            "keys": [{ "kty": "OKP", "crv": "Ed25519", "x": x }]
        });
        assert!(matches!(
            Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE),
            Err(VerifyError::Keys(_))
        ));
    }

    #[test]
    fn ed25519_key_with_bad_x_errors() {
        let keys = serde_json::json!({
            "keys": [{ "kty": "OKP", "crv": "Ed25519", "kid": "bad-1", "x": "!!!not-base64!!!" }]
        });
        assert!(matches!(
            Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE),
            Err(VerifyError::Keys(_))
        ));
    }

    #[test]
    fn ed25519_key_with_wrong_length_x_errors() {
        // Valid base64url, but only 3 bytes — not a 32-byte Ed25519 key.
        let keys = serde_json::json!({
            "keys": [{ "kty": "OKP", "crv": "Ed25519", "kid": "short-1", "x": URL_SAFE_NO_PAD.encode([1, 2, 3]) }]
        });
        assert!(matches!(
            Verifier::from_paseto_keys_value(&keys, ISSUER, AUDIENCE),
            Err(VerifyError::Keys(_))
        ));
    }

    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn from_paseto_keys_url_maps_transport_error_to_fetch() {
        let result = Verifier::from_paseto_keys_url("not-a-url://nowhere", ISSUER, AUDIENCE).await;
        assert!(matches!(result, Err(VerifyError::Fetch(_))));
    }

    #[test]
    fn reloadable_verifier_swaps_the_key_set_for_rotation() {
        // Start with an empty key set (rejects every token), then
        // hot-swap to the real published key set — simulating a key
        // rotation picked up by a periodic re-fetch.
        let empty = serde_json::json!({ "keys": [] });
        let holder = ReloadableVerifier::new(
            Verifier::from_paseto_keys_value(&empty, ISSUER, AUDIENCE).unwrap(),
        );
        let token = sign(KID, &claims(3600));
        assert!(
            holder.current().verify(&token).is_err(),
            "before rotation: the empty key set rejects the token"
        );

        holder.store(Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap());
        assert!(
            holder.current().verify(&token).is_ok(),
            "after rotation: the token verifies against the new key set"
        );

        // A snapshot taken before a swap keeps the key set it captured.
        let snapshot = holder.current();
        holder.store(Verifier::from_paseto_keys_value(&empty, ISSUER, AUDIENCE).unwrap());
        assert!(
            snapshot.verify(&token).is_ok(),
            "an in-flight verification keeps the key set it snapshotted"
        );
        assert!(
            holder.current().verify(&token).is_err(),
            "new requests see the latest key set"
        );
    }

    // A DIFFERENT (attacker) seed → a keypair the published key set does NOT
    // contain. Signing with it while stamping the honest `kid` is the forgery
    // attempt the SEC-V4 test below must reject.
    const ATTACKER_SEED: [u8; 32] = [
        9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9,
        9, 9,
    ];

    fn attacker_sign_payload(kid: &str, payload: &str) -> String {
        let keypair = SigningKey::from_bytes(&ATTACKER_SEED).to_keypair_bytes();
        let key = Key::<64>::from(keypair);
        let private = PasetoAsymmetricPrivateKey::<V4, Public>::from(&key);
        let footer = format!(r#"{{"kid":"{kid}"}}"#);
        let mut builder = Paseto::<V4, Public>::builder();
        builder.set_payload(Payload::from(payload));
        builder.set_footer(Footer::from(footer.as_str()));
        builder.try_sign(&private).expect("attacker sign")
    }

    /// SEC-V4 (the previously-missing forgery path): a token **validly signed
    /// by an attacker key** but stamped with the *honest* published `kid`
    /// must be rejected. The verifier selects the honest public key by `kid`,
    /// then the Ed25519 signature check fails — proving `kid` selection can't
    /// be abused to verify a token the honest key never signed.
    #[test]
    fn cross_key_forgery_with_honest_kid_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let payload = serde_json::to_string(&claims(3600)).unwrap();
        let forged = attacker_sign_payload(KID, &payload);
        assert!(matches!(
            verifier.verify(&forged),
            Err(VerifyError::Paseto(_))
        ));
    }

    /// SEC-V4: a token whose payload omits the required `exp` claim must be
    /// rejected (not treated as never-expiring) — `exp` is a non-`Option`
    /// field, so deserialization fails after the signature verifies.
    #[test]
    fn token_missing_exp_is_rejected() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let now = 1_900_000_000_i64;
        let payload = serde_json::json!({
            "sub": "11111111-1111-1111-1111-111111111111",
            "email": "alice@example.com",
            "name": "Alice",
            "iss": ISSUER,
            "aud": AUDIENCE,
            // no "exp"
            "iat": now,
            "sid": "22222222-2222-2222-2222-222222222222",
        })
        .to_string();
        let token = sign_payload(KID, &payload);
        assert!(verifier.verify(&token).is_err(), "missing exp must reject");
    }

    /// SEC-V4 (parser robustness / fuzz-lite): the verifier must only ever
    /// return `Err` — never panic — on arbitrary / malformed / truncated
    /// input. Pairs with `#![forbid(unsafe_code)]`.
    #[test]
    fn malformed_tokens_never_panic() {
        let verifier = Verifier::from_paseto_keys_value(&test_keys(), ISSUER, AUDIENCE).unwrap();
        let valid = sign(KID, &claims(3600));
        let mut cases: Vec<String> = vec![
            String::new(),
            ".".into(),
            "....".into(),
            "v4".into(),
            "v4.public".into(),
            "v4.public.".into(),
            "v4.public.!!!!".into(),
            "v4.local.deadbeef".into(),
            "v3.public.deadbeef".into(),
            "v4.public.YWJj.YWJj".into(),
            format!("v4.public.{}", "A".repeat(10_000)),
            format!("{valid}.extrasegment"),
            valid[..valid.len() / 2].to_string(),
            "🔥.🔥.🔥".into(),
        ];
        // A valid token with a wildly oversized footer.
        cases.push(sign_payload(
            &"k".repeat(5_000),
            &serde_json::to_string(&claims(3600)).unwrap(),
        ));
        for c in cases {
            // The contract: an `Err`, and above all no panic / no unwind.
            let _ = verifier.verify(&c);
        }
    }

    /// A one-shot HTTP server on loopback (which the scheme check allows):
    /// it answers the first request with `response` and records whether it
    /// was contacted at all.
    #[cfg(feature = "fetch")]
    async fn serve_once(
        response: Vec<u8>,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let url = format!(
            "http://{}/.well-known/paseto-keys",
            listener.local_addr().unwrap()
        );
        let contacted = std::sync::Arc::new(AtomicBool::new(false));
        let flag = contacted.clone();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                flag.store(true, Ordering::SeqCst);
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = socket.write_all(&response).await;
                let _ = socket.shutdown().await;
            }
        });
        (url, contacted)
    }

    #[cfg(feature = "fetch")]
    fn http_response(status: &str, extra_headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n{extra_headers}\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    /// The happy path: a published key set over loopback loads, and a token
    /// signed with that key verifies.
    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn fetched_key_set_loads_and_verifies() {
        let body = serde_json::to_vec(&test_keys()).unwrap();
        let (url, _) = serve_once(http_response("200 OK", "", &body)).await;
        let verifier = Verifier::from_paseto_keys_url(&url, ISSUER, AUDIENCE)
            .await
            .expect("key set loads");
        assert!(verifier.verify(&sign(KID, &claims(3600))).is_ok());
    }

    /// SEC-V1: a redirect is not followed, so an `https` URL cannot be
    /// bounced to an attacker's key set. The target is never contacted.
    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn fetch_does_not_follow_a_redirect() {
        let body = serde_json::to_vec(&test_keys()).unwrap();
        let (target, target_contacted) = serve_once(http_response("200 OK", "", &body)).await;
        let (url, _) = serve_once(http_response(
            "302 Found",
            &format!("location: {target}\r\n"),
            b"",
        ))
        .await;
        let r = Verifier::from_paseto_keys_url(&url, ISSUER, AUDIENCE).await;
        assert!(
            matches!(r, Err(VerifyError::Fetch(_))),
            "a redirect must not yield a verifier"
        );
        assert!(
            !target_contacted.load(std::sync::atomic::Ordering::SeqCst),
            "the redirect target must never be fetched"
        );
    }

    /// An error status is refused, not parsed.
    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn fetch_refuses_an_error_status() {
        let body = serde_json::to_vec(&test_keys()).unwrap();
        let (url, _) = serve_once(http_response("500 Internal Server Error", "", &body)).await;
        let r = Verifier::from_paseto_keys_url(&url, ISSUER, AUDIENCE).await;
        assert!(matches!(r, Err(VerifyError::Fetch(_))));
    }

    /// SEC-V1: a body over 64 KiB is refused before it is parsed, so a
    /// hostile endpoint cannot make the peer buffer without bound.
    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn fetch_refuses_an_oversized_key_set() {
        let body = vec![b' '; 64 * 1024 + 1];
        let (url, _) = serve_once(http_response("200 OK", "", &body)).await;
        match Verifier::from_paseto_keys_url(&url, ISSUER, AUDIENCE).await {
            Err(VerifyError::Fetch(msg)) => assert!(msg.contains("limit"), "{msg}"),
            Err(other) => panic!("expected the size limit, got {other:?}"),
            Ok(_) => panic!("an oversized key set must be refused"),
        }
    }

    /// A body that is not JSON is a fetch error, not a panic.
    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn fetch_refuses_a_body_that_is_not_json() {
        let (url, _) = serve_once(http_response("200 OK", "", b"<html>nope</html>")).await;
        let r = Verifier::from_paseto_keys_url(&url, ISSUER, AUDIENCE).await;
        assert!(matches!(r, Err(VerifyError::Fetch(_))));
    }

    /// SEC-V1: the `fetch` path refuses a non-`https` key-set URL outright
    /// (before any network I/O), so a plaintext / downgraded fetch can't
    /// inject attacker keys. No network needed — the scheme check fails fast.
    #[cfg(feature = "fetch")]
    #[tokio::test]
    async fn non_https_keys_url_is_refused() {
        for url in [
            "http://auth.example.com/.well-known/paseto-keys",
            "ftp://x",
            "//x",
            "auth",
        ] {
            let r = Verifier::from_paseto_keys_url(url, ISSUER, AUDIENCE).await;
            assert!(
                matches!(r, Err(VerifyError::Fetch(_))),
                "non-https URL {url:?} must be refused"
            );
        }
    }

    /// SEC-V1 scheme policy (pure): `https` anywhere is permitted; `http` is
    /// permitted only to a loopback host (where dev/CI key servers run);
    /// everything else — non-loopback `http`, other schemes, garbage — is
    /// refused. This loopback exception is why the services' own
    /// `http://127.0.0.1` key-fetch tests keep working.
    #[cfg(feature = "fetch")]
    #[test]
    fn url_scheme_policy_allows_https_and_loopback_http_only() {
        assert!(url_scheme_is_permitted("https://auth.example.com/keys"));
        assert!(url_scheme_is_permitted("http://127.0.0.1:8080/keys"));
        assert!(url_scheme_is_permitted("http://localhost:3000/keys"));
        assert!(url_scheme_is_permitted("http://[::1]:9000/keys"));
        assert!(!url_scheme_is_permitted("http://auth.example.com/keys"));
        assert!(!url_scheme_is_permitted("http://10.0.0.5/keys"));
        assert!(!url_scheme_is_permitted("ftp://x"));
        assert!(!url_scheme_is_permitted("not a url"));
    }

    // ─── Algorithm agility ──────────────────────────────────────────────
    //
    // The system's only Shor-vulnerable component is this signature: the
    // audit digests are hash-based, and sessions are opaque ids. When the
    // issuer eventually adds a post-quantum algorithm it will publish both
    // key types for a while, so a verifier must (a) keep working off the
    // Ed25519 keys, and (b) refuse a token naming the new algorithm with
    // an error that tells an operator to upgrade rather than to refetch.

    // A key set advertising a post-quantum key alongside the Ed25519 one.
    // The exact `kty` / `alg` spelling is invented: the JOSE registrations
    // were still settling when this was written, and the verifier is built
    // not to care — it matches only what it supports and labels the rest.
    fn mixed_keys() -> serde_json::Value {
        let public = signing_key().verifying_key().to_bytes();
        let x = URL_SAFE_NO_PAD.encode(public);
        serde_json::json!({
            "keys": [
                { "kty": "OKP", "crv": "Ed25519", "use": "sig", "kid": KID, "x": x },
                { "kty": "AKP", "alg": "ML-DSA-44", "use": "sig", "kid": "pq-1",
                  "pub": "irrelevant-to-this-build" }
            ]
        })
    }

    /// A key set carrying an algorithm this build does not implement still
    /// verifies tokens signed with the one it does. This is the property
    /// that lets an issuer roll a new algorithm out ahead of its verifiers.
    #[test]
    fn unknown_algorithm_in_the_key_set_does_not_break_ed25519() {
        let verifier =
            Verifier::from_paseto_keys_value(&mixed_keys(), ISSUER, AUDIENCE).expect("keys");
        assert_eq!(verifier.key_count(), 1, "one usable key");
        assert_eq!(verifier.unsupported_key_count(), 1);
        let claims = verifier.verify(&sign(KID, &claims(3600))).expect("verify");
        assert_eq!(claims.iss, ISSUER);
    }

    /// A token naming a key this build cannot use is refused **as such** —
    /// not as an unknown `kid`.
    ///
    /// Both reject, so this is not a security fix; it is a diagnosis fix,
    /// and the distinction is the point. `UnknownKid` invites an operator
    /// to refetch the key set, which during an algorithm rollout will
    /// cheerfully return the same key and the same failure forever. The
    /// error has to say "upgrade this binary" instead.
    #[test]
    fn token_naming_an_unsupported_algorithm_reports_the_algorithm() {
        let verifier =
            Verifier::from_paseto_keys_value(&mixed_keys(), ISSUER, AUDIENCE).expect("keys");
        // Signed with the Ed25519 test key but footered with the PQ kid:
        // enough to select the key, which is all this test needs.
        let err = verifier
            .verify(&sign("pq-1", &claims(3600)))
            .expect_err("must refuse");
        match err {
            VerifyError::UnsupportedAlgorithm { kid, algorithm } => {
                assert_eq!(kid, "pq-1");
                assert_eq!(algorithm, "AKP/ML-DSA-44", "the label must be actionable");
            }
            other => panic!("expected UnsupportedAlgorithm, got {other:?}"),
        }
    }

    /// **Fail closed.** An unsupported key carries no material and cannot
    /// reach the signature check, so a token cannot be accepted by
    /// selecting it — even when signed with a key the verifier does hold.
    ///
    /// Without the enum this is exactly the bug that would appear: store a
    /// byte string plus an algorithm tag, forget one branch, and a
    /// "post-quantum" key verifies as Ed25519.
    #[test]
    fn an_unsupported_key_can_never_produce_an_accept() {
        let verifier =
            Verifier::from_paseto_keys_value(&mixed_keys(), ISSUER, AUDIENCE).expect("keys");
        for offset in [3600, -3600] {
            assert!(
                verifier.verify(&sign("pq-1", &claims(offset))).is_err(),
                "no token selecting an unsupported key may verify"
            );
        }
    }

    /// A repeated `kid` is a malformed key set, not a last-wins merge.
    ///
    /// Silently overwriting would make the verifier's answer depend on
    /// JSON array order — the failure would surface as intermittent auth
    /// errors after a rotation, which is close to undiagnosable.
    #[test]
    fn duplicate_kid_is_rejected_rather_than_resolved_by_order() {
        let public = signing_key().verifying_key().to_bytes();
        let x = URL_SAFE_NO_PAD.encode(public);
        let doc = serde_json::json!({
            "keys": [
                { "kty": "OKP", "crv": "Ed25519", "kid": KID, "x": x },
                { "kty": "AKP", "alg": "ML-DSA-44", "kid": KID }
            ]
        });
        let result = Verifier::from_paseto_keys_value(&doc, ISSUER, AUDIENCE);
        let Err(err) = result else {
            panic!("duplicate kid must fail");
        };
        assert!(matches!(err, VerifyError::Keys(m) if m.contains("duplicate kid")));
    }

    /// An unsupported entry with no `kid` is skipped rather than fatal: it
    /// could never be selected, so it is not this verifier's problem. A
    /// *supported* entry missing its `kid` is still a malformed key set.
    #[test]
    fn unselectable_unsupported_entry_is_skipped_not_fatal() {
        let doc = serde_json::json!({
            "keys": [{ "kty": "AKP", "alg": "ML-DSA-44" }]
        });
        let verifier = Verifier::from_paseto_keys_value(&doc, ISSUER, AUDIENCE).expect("keys");
        assert_eq!(verifier.key_count(), 0);
        assert_eq!(verifier.unsupported_key_count(), 0);

        let bad = serde_json::json!({
            "keys": [{ "kty": "OKP", "crv": "Ed25519", "x": "AAAA" }]
        });
        assert!(Verifier::from_paseto_keys_value(&bad, ISSUER, AUDIENCE).is_err());
    }

    /// `algorithms()` reports what the key set actually advertises, so a
    /// service can log it at boot and an operator can see a rollout
    /// arriving before it breaks anything.
    #[test]
    fn algorithms_reports_what_is_published() {
        let verifier =
            Verifier::from_paseto_keys_value(&mixed_keys(), ISSUER, AUDIENCE).expect("keys");
        assert_eq!(verifier.algorithms(), vec!["AKP/ML-DSA-44", "OKP/Ed25519"]);
    }
}
