//! Column-level AEAD encryption for special-category workforce assessment
//! fields (`NW-5`, NWS-A5 & NWS-A9).
//!
//! ## Scope & field selection
//!
//! Encrypts `worker_assessments.results` (psychometric / aptitude / personality
//! / selection scores) and `worker_assessments.notes` using **AES-256-GCM**
//! under a per-deployment data key held **outside the database**:
//!
//! - `WORKER_DATA_ENCRYPTION_KEY_FILE` (preferred — mounted secrets file;
//!   takes precedence over inline env and never falls back on read errors).
//! - `WORKER_DATA_ENCRYPTION_KEY` (hex-encoded root key, >= 32 bytes;
//!   short/placeholder/non-hex keys are refused).
//! - `WORKER_DATA_ENCRYPTION_KEY_ID` (key identifier stamped onto envelopes;
//!   default `"k1"`).
//! - `WORKER_DATA_ENCRYPTION_KEYS_RETIRED` (comma-separated `<id>:<hex>`
//!   entries kept readable for zero-downtime key rotation until history is
//!   re-encrypted by `assessment_reencrypt`).
//!
//! This key family is strictly separate from `WORKER_INTEGRITY_MAC_KEY*`.
//!
//! ## Subkey derivation, nonces & AAD binding
//!
//! Each purpose derives its own 256-bit AES-GCM subkey from the configured
//! root key via **HKDF-SHA256** (`mxi/worker-service/data-encryption/<domain>/v1`).
//! Every encryption draws a fresh 96-bit nonce from the OS CSPRNG (`getrandom`)
//! and binds row/column identity as Additional Authenticated Data:
//! `worker-service\x1fworker_assessments\x1f<field>\x1f<id>\x1f<worker_id>`,
//! preventing cross-row, cross-worker, or cross-column ciphertext substitution.
//! Root and derived subkey byte buffers are zeroized immediately after
//! constructing the cipher keys.
//!
//! ## Matching & search policy
//!
//! Encrypted assessment fields are **never** indexed in Tantivy full-text
//! search and **never** projected into `worker-matcher` (`spec/05-domain-model.md`).
//! Listing and profile filtering continue over unencrypted structural metadata
//! (`worker_id`, `category`, `status`, `administered_on`, `expires_on`).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use integrity_mac::{assess_key_hex, resolve_root_key};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;
use zeroize::Zeroize as _;

use crate::models::assessment::AssessmentResult;

/// Environment variable holding the active hex data-encryption root key inline.
pub const KEY_ENV: &str = "WORKER_DATA_ENCRYPTION_KEY";
/// Environment variable naming a file containing the hex data-encryption root
/// key (takes precedence over [`KEY_ENV`]).
pub const KEY_FILE_ENV: &str = "WORKER_DATA_ENCRYPTION_KEY_FILE";
/// Environment variable naming the active key id (default `"k1"`).
pub const KEY_ID_ENV: &str = "WORKER_DATA_ENCRYPTION_KEY_ID";
/// Environment variable holding retired `id:hex` data-encryption keys.
pub const RETIRED_KEYS_ENV: &str = "WORKER_DATA_ENCRYPTION_KEYS_RETIRED";

/// Default key identifier when [`KEY_ID_ENV`] is unset.
pub const DEFAULT_KEY_ID: &str = "k1";
/// AEAD algorithm token written into JSONB envelopes.
pub const ALGORITHM: &str = "aes-256-gcm";
/// Envelope format version.
pub const ENVELOPE_VERSION: &str = "v1";
/// Prefix identifying encrypted `worker_assessments.notes` values.
pub const NOTES_PREFIX: &str = "enc:v1:";
/// AES-256-GCM key size in bytes.
const KEY_LEN: usize = 32;
/// AES-GCM standard nonce length in bytes.
const NONCE_LEN: usize = 12;
/// Fields protected by column-level encryption.
pub const ENCRYPTED_FIELDS: &[&str] = &["worker_assessments.results", "worker_assessments.notes"];

/// HKDF domains separating subkeys across encrypted columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Domain {
    /// `worker_assessments.results` JSONB array payload.
    AssessmentResults,
    /// `worker_assessments.notes` operator notes string.
    AssessmentNotes,
}

impl Domain {
    /// Domain label embedded into the HKDF `info` string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AssessmentResults => "assessment-results",
            Self::AssessmentNotes => "assessment-notes",
        }
    }

    const ALL: [Self; 2] = [Self::AssessmentResults, Self::AssessmentNotes];
}

/// Failures surfaced by encryption or decryption (never include key material).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// Encryption/decryption key is unavailable or unusable.
    Disabled,
    /// Envelope references a key id not loaded in active or retired keys.
    UnknownKey(String),
    /// Envelope names an unsupported version or algorithm.
    UnsupportedVersion(String),
    /// Envelope structure or base64/JSON encoding is invalid.
    Malformed(String),
    /// AEAD tag verification failed (tampered ciphertext or wrong AAD/domain/key).
    AuthenticationFailed,
    /// OS CSPRNG failed while generating a nonce.
    RandomFailed,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => {
                write!(f, "data encryption key is not configured ({KEY_FILE_ENV})")
            }
            Self::UnknownKey(kid) => write!(
                f,
                "cannot decrypt data encrypted under unavailable key id {kid:?} \
                 (key missing, retired key removed, or data cryptographically erased)"
            ),
            Self::UnsupportedVersion(ver) => {
                write!(f, "unsupported encryption envelope version/alg: {ver:?}")
            }
            Self::Malformed(msg) => write!(f, "malformed encrypted column payload: {msg}"),
            Self::AuthenticationFailed => {
                write!(
                    f,
                    "AEAD authentication failed (wrong key, wrong row AAD, or tampered ciphertext)"
                )
            }
            Self::RandomFailed => write!(f, "OS CSPRNG failure while drawing AEAD nonce"),
        }
    }
}

impl std::error::Error for CryptoError {}

#[derive(Clone)]
struct DomainKeys {
    results: Arc<LessSafeKey>,
    notes: Arc<LessSafeKey>,
}

impl DomainKeys {
    fn from_root(service: &str, root: &mut [u8]) -> Option<Self> {
        let results = derive_gcm_key(service, Domain::AssessmentResults, root)?;
        let notes = derive_gcm_key(service, Domain::AssessmentNotes, root)?;
        root.zeroize();
        Some(Self {
            results: Arc::new(results),
            notes: Arc::new(notes),
        })
    }

    fn for_domain(&self, domain: Domain) -> &LessSafeKey {
        match domain {
            Domain::AssessmentResults => &self.results,
            Domain::AssessmentNotes => &self.notes,
        }
    }
}

fn derive_gcm_key(service: &str, domain: Domain, root: &[u8]) -> Option<LessSafeKey> {
    let hk = Hkdf::<Sha256>::new(None, root);
    let info = format!("mxi/{service}/data-encryption/{}/v1", domain.as_str());
    let mut subkey = [0u8; KEY_LEN];
    if hk.expand(info.as_bytes(), &mut subkey).is_err() {
        subkey.zeroize();
        return None;
    }
    let unbound = UnboundKey::new(&AES_256_GCM, &subkey).ok();
    subkey.zeroize();
    unbound.map(LessSafeKey::new)
}

/// Loaded AEAD key set for encrypting new writes and decrypting active or
/// retired envelopes.
pub struct CipherKeySet {
    active: Option<(String, DomainKeys)>,
    by_id: HashMap<String, DomainKeys>,
}

impl fmt::Debug for CipherKeySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CipherKeySet")
            .field("enabled", &self.active.is_some())
            .field("active_key_id", &self.active_key_id())
            .field("decryption_keys", &self.by_id.len())
            .finish()
    }
}

impl CipherKeySet {
    /// Load a key set from explicit inputs (testable without mutating env vars).
    #[must_use]
    pub fn load(
        service: &str,
        active_hex: Option<&str>,
        retired_spec: Option<&str>,
        active_id: Option<&str>,
    ) -> Self {
        let mut by_id = HashMap::new();
        if let Some(spec) = retired_spec {
            for entry in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let Some((kid_raw, hex_raw)) = entry.split_once(':') else {
                    tracing::warn!("ignoring malformed retired encryption key entry (no colon)");
                    continue;
                };
                let kid = kid_raw.trim();
                let hex = hex_raw.trim();
                if !valid_key_id(kid) || hex.is_empty() {
                    tracing::warn!("ignoring retired encryption key entry with invalid id");
                    continue;
                }
                if !assess_key_hex(hex).is_usable() {
                    tracing::warn!(kid, "ignoring unusable retired data encryption key");
                    continue;
                }
                if let Some(mut raw) = decode_hex(hex)
                    && let Some(keys) = DomainKeys::from_root(service, &mut raw)
                {
                    by_id.insert(kid.to_string(), keys);
                }
            }
        }

        let active = match active_hex.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(hex) => {
                let assessment = assess_key_hex(hex);
                if assessment.is_usable() {
                    let kid = active_id
                        .map(str::trim)
                        .filter(|s| valid_key_id(s))
                        .unwrap_or(DEFAULT_KEY_ID)
                        .to_string();
                    decode_hex(hex).and_then(|mut raw| {
                        let keys = DomainKeys::from_root(service, &mut raw)?;
                        by_id.insert(kid.clone(), keys.clone());
                        Some((kid, keys))
                    })
                } else {
                    tracing::error!(
                        "data encryption root key rejected: {}; column encryption disabled",
                        assessment.describe()
                    );
                    None
                }
            }
        };

        Self { active, by_id }
    }

    /// True when an active encryption key is loaded.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.active.is_some()
    }

    /// Identifier of the active key used for new writes, if enabled.
    #[must_use]
    pub fn active_key_id(&self) -> Option<&str> {
        self.active.as_ref().map(|(kid, _)| kid.as_str())
    }

    /// True if any active or retired key is available for decryption.
    #[must_use]
    pub fn can_decrypt_any(&self) -> bool {
        !self.by_id.is_empty()
    }

    /// Encrypt `plaintext` under `domain` bound to `aad`, returning
    /// `(key_id, base64url(nonce12 || ciphertext || tag16))`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::Disabled`] when encryption is unconfigured or
    /// [`CryptoError::RandomFailed`] if OS entropy fails.
    pub fn encrypt(
        &self,
        domain: Domain,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(String, String), CryptoError> {
        let Some((kid, domain_keys)) = &self.active else {
            return Err(CryptoError::Disabled);
        };
        let mut nonce_bytes = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce_bytes).map_err(|_| CryptoError::RandomFailed)?;

        let key = domain_keys.for_domain(domain);
        let mut buf = Vec::with_capacity(NONCE_LEN + plaintext.len() + 16);
        buf.extend_from_slice(&nonce_bytes);
        let mut ct = plaintext.to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad),
            &mut ct,
        )
        .map_err(|_| CryptoError::AuthenticationFailed)?;
        buf.extend_from_slice(&ct);
        ct.zeroize();

        Ok((kid.clone(), URL_SAFE_NO_PAD.encode(buf)))
    }

    /// Decrypt `payload_b64` previously created under `key_id`, `domain`, and `aad`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::Disabled`] when no decryption keys are loaded,
    /// [`CryptoError::UnknownKey`] if `key_id` is absent, [`CryptoError::Malformed`]
    /// on bad base64 or truncated payload, or [`CryptoError::AuthenticationFailed`]
    /// if the tag fails.
    pub fn decrypt(
        &self,
        domain: Domain,
        key_id: &str,
        aad: &[u8],
        payload_b64: &str,
    ) -> Result<Vec<u8>, CryptoError> {
        if self.by_id.is_empty() {
            return Err(CryptoError::UnknownKey(key_id.to_string()));
        }
        let Some(domain_keys) = self.by_id.get(key_id) else {
            return Err(CryptoError::UnknownKey(key_id.to_string()));
        };
        let raw = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|e| CryptoError::Malformed(format!("invalid base64 payload: {e}")))?;
        if raw.len() < NONCE_LEN + 16 {
            return Err(CryptoError::Malformed(
                "encrypted payload shorter than nonce + tag".to_string(),
            ));
        }
        let (nonce_slice, cipher_slice) = raw.split_at(NONCE_LEN);
        let mut nonce_bytes = [0u8; NONCE_LEN];
        nonce_bytes.copy_from_slice(nonce_slice);
        let mut buf = cipher_slice.to_vec();
        let key = domain_keys.for_domain(domain);
        let pt = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(aad),
                &mut buf,
            )
            .map_err(|_| CryptoError::AuthenticationFailed)?;
        Ok(pt.to_vec())
    }
}

fn valid_key_id(kid: &str) -> bool {
    !kid.is_empty()
        && !kid.contains(':')
        && !kid.contains('.')
        && !kid.chars().any(char::is_whitespace)
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let trimmed = hex.trim();
    if trimmed.is_empty() || !trimmed.len().is_multiple_of(2) {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let (pairs, _) = bytes.as_chunks::<2>();
    let mut out = Vec::with_capacity(pairs.len());
    for &[hi_b, lo_b] in pairs {
        let hi = hex_nibble(hi_b)?;
        let lo = hex_nibble(lo_b)?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Process-wide loaded data encryption key set.
#[must_use]
pub fn keys() -> &'static CipherKeySet {
    static KEYS: OnceLock<CipherKeySet> = OnceLock::new();
    KEYS.get_or_init(|| {
        let source = resolve_root_key(
            std::env::var(KEY_ENV).ok().as_deref(),
            std::env::var(KEY_FILE_ENV).ok().as_deref(),
        );
        if let Some(warning) = &source.warning {
            tracing::warn!("{warning}");
        }
        if let Some(error) = &source.error {
            tracing::error!("{error}; column-level encryption disabled");
        } else if source.key.is_none() {
            tracing::info!(
                "no {KEY_ENV} or {KEY_FILE_ENV} configured; assessment columns stored unencrypted"
            );
        }
        let retired = std::env::var(RETIRED_KEYS_ENV).ok();
        let active_id = std::env::var(KEY_ID_ENV).ok();
        let loaded = CipherKeySet::load(
            env!("CARGO_PKG_NAME"),
            source.key.as_deref(),
            retired.as_deref(),
            active_id.as_deref(),
        );
        // Acknowledge `Domain::ALL` stays complete.
        let _ = Domain::ALL;
        loaded
    })
}

/// True when column-level encryption is enabled in this process.
#[must_use]
pub fn is_enabled() -> bool {
    keys().is_enabled()
}

/// Active data-encryption key id for this process, if configured.
#[must_use]
pub fn active_key_id() -> Option<&'static str> {
    keys().active_key_id()
}

/// Runtime data-encryption status published at `GET /api/compliance`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct EncryptionPosture {
    /// True when an active data encryption key is loaded.
    pub enabled: bool,
    /// AEAD cipher algorithm (`"aes-256-gcm"`).
    pub algorithm: &'static str,
    /// Active key id for new writes, if enabled.
    pub active_key_id: Option<&'static str>,
    /// Columns covered by application-level encryption.
    pub encrypted_fields: &'static [&'static str],
}

/// Current process column-encryption posture for `/api/compliance`.
#[must_use]
pub fn posture() -> EncryptionPosture {
    let ks = keys();
    EncryptionPosture {
        enabled: ks.is_enabled(),
        algorithm: ALGORITHM,
        active_key_id: ks.active_key_id(),
        encrypted_fields: ENCRYPTED_FIELDS,
    }
}

/// Build the AAD binding an encrypted value to its exact table/column/row/worker.
#[must_use]
pub fn assessment_aad(field: &str, id: Uuid, worker_id: Uuid) -> Vec<u8> {
    format!("worker-service\x1fworker_assessments\x1f{field}\x1f{id}\x1f{worker_id}").into_bytes()
}

#[derive(Debug, Serialize, Deserialize)]
struct ResultsEnvelope {
    #[serde(rename = "_enc")]
    enc: String,
    alg: String,
    kid: String,
    ct: String,
}

/// True if `value` is a stored `worker_assessments.results` encrypted envelope.
#[must_use]
pub fn is_encrypted_results(value: &serde_json::Value) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.contains_key("_enc"))
}

/// Return the `kid` from an encrypted `results` JSONB envelope, if present.
#[must_use]
pub fn results_key_id(value: &serde_json::Value) -> Option<&str> {
    value
        .as_object()
        .and_then(|obj| obj.get("kid"))
        .and_then(serde_json::Value::as_str)
}

/// True if `notes` carries an encrypted envelope prefix.
#[must_use]
pub fn is_encrypted_notes(notes: Option<&str>) -> bool {
    notes.is_some_and(|s| s.starts_with(NOTES_PREFIX))
}

/// Return the `kid` from an encrypted `notes` envelope, if present.
#[must_use]
pub fn notes_key_id(notes: Option<&str>) -> Option<&str> {
    notes
        .and_then(|s| s.strip_prefix(NOTES_PREFIX))
        .and_then(|rest| rest.split_once(':'))
        .map(|(kid, _)| kid)
}

/// Encode `results` as JSONB for storage under `keys` (plain array when
/// disabled; `{_enc, alg, kid, ct}` envelope when enabled).
///
/// # Errors
///
/// When JSON serialization or encryption fails.
pub fn encrypt_assessment_results_with(
    keys: &CipherKeySet,
    id: Uuid,
    worker_id: Uuid,
    results: &[AssessmentResult],
) -> Result<serde_json::Value, CryptoError> {
    let serialized = serde_json::to_value(results)
        .map_err(|e| CryptoError::Malformed(format!("cannot serialize assessment results: {e}")))?;
    if !keys.is_enabled() {
        return Ok(serialized);
    }
    let mut plaintext = serde_json::to_vec(&serialized)
        .map_err(|e| CryptoError::Malformed(format!("cannot serialize assessment bytes: {e}")))?;
    let aad = assessment_aad("results", id, worker_id);
    let encrypted = keys.encrypt(Domain::AssessmentResults, &aad, &plaintext);
    plaintext.zeroize();
    let (kid, ct) = encrypted?;
    serde_json::to_value(ResultsEnvelope {
        enc: ENVELOPE_VERSION.to_string(),
        alg: ALGORITHM.to_string(),
        kid,
        ct,
    })
    .map_err(|e| CryptoError::Malformed(format!("cannot build envelope JSON: {e}")))
}

/// Encode `results` using the process key set.
///
/// # Errors
///
/// Propagates [`encrypt_assessment_results_with`] errors.
pub fn encrypt_assessment_results(
    id: Uuid,
    worker_id: Uuid,
    results: &[AssessmentResult],
) -> Result<serde_json::Value, CryptoError> {
    encrypt_assessment_results_with(keys(), id, worker_id, results)
}

/// Decode `worker_assessments.results` (either an encrypted JSONB envelope or
/// a legacy plaintext JSON array) into domain `AssessmentResult`s.
///
/// # Errors
///
/// Fails closed if an encrypted envelope cannot be authenticated or decoded, or
/// if plaintext JSON does not deserialize as `Vec<AssessmentResult>`.
pub fn decrypt_assessment_results_with(
    keys: &CipherKeySet,
    id: Uuid,
    worker_id: Uuid,
    stored: &serde_json::Value,
) -> Result<Vec<AssessmentResult>, CryptoError> {
    if !is_encrypted_results(stored) {
        return serde_json::from_value(stored.clone()).map_err(|e| {
            CryptoError::Malformed(format!("stored assessment {id} has malformed results: {e}"))
        });
    }
    let env: ResultsEnvelope = serde_json::from_value(stored.clone())
        .map_err(|e| CryptoError::Malformed(format!("invalid results envelope: {e}")))?;
    if env.enc != ENVELOPE_VERSION || env.alg != ALGORITHM {
        return Err(CryptoError::UnsupportedVersion(format!(
            "{}/{}",
            env.enc, env.alg
        )));
    }
    let aad = assessment_aad("results", id, worker_id);
    let mut pt = keys.decrypt(Domain::AssessmentResults, &env.kid, &aad, &env.ct)?;
    let parsed = serde_json::from_slice(&pt).map_err(|e| {
        CryptoError::Malformed(format!(
            "decrypted assessment {id} results invalid JSON: {e}"
        ))
    });
    pt.zeroize();
    parsed
}

/// Decode `worker_assessments.results` using the process key set.
///
/// # Errors
///
/// Propagates [`decrypt_assessment_results_with`] errors.
pub fn decrypt_assessment_results(
    id: Uuid,
    worker_id: Uuid,
    stored: &serde_json::Value,
) -> Result<Vec<AssessmentResult>, CryptoError> {
    decrypt_assessment_results_with(keys(), id, worker_id, stored)
}

/// Encode `worker_assessments.notes` for storage (`"enc:v1:<kid>:<ct>"` when
/// `keys` is enabled and `notes` is `Some`).
///
/// # Errors
///
/// When encryption fails.
pub fn encrypt_assessment_notes_with(
    keys: &CipherKeySet,
    id: Uuid,
    worker_id: Uuid,
    notes: Option<&str>,
) -> Result<Option<String>, CryptoError> {
    let Some(text) = notes else {
        return Ok(None);
    };
    if !keys.is_enabled() {
        return Ok(Some(text.to_string()));
    }
    let aad = assessment_aad("notes", id, worker_id);
    let (kid, ct) = keys.encrypt(Domain::AssessmentNotes, &aad, text.as_bytes())?;
    Ok(Some(format!("{NOTES_PREFIX}{kid}:{ct}")))
}

/// Encode `worker_assessments.notes` using the process key set.
///
/// # Errors
///
/// Propagates [`encrypt_assessment_notes_with`] errors.
pub fn encrypt_assessment_notes(
    id: Uuid,
    worker_id: Uuid,
    notes: Option<&str>,
) -> Result<Option<String>, CryptoError> {
    encrypt_assessment_notes_with(keys(), id, worker_id, notes)
}

/// Decode `worker_assessments.notes` (decrypts `"enc:v1:<kid>:<ct>"` or
/// passes legacy plaintext notes through unchanged).
///
/// # Errors
///
/// Fails closed on malformed envelopes, unavailable keys, or bad tags.
pub fn decrypt_assessment_notes_with(
    keys: &CipherKeySet,
    id: Uuid,
    worker_id: Uuid,
    stored: Option<&str>,
) -> Result<Option<String>, CryptoError> {
    let Some(raw) = stored else {
        return Ok(None);
    };
    let Some(rest) = raw.strip_prefix(NOTES_PREFIX) else {
        return Ok(Some(raw.to_string()));
    };
    let Some((kid, ct)) = rest.split_once(':') else {
        return Err(CryptoError::Malformed(
            "missing key id separator in encrypted notes".to_string(),
        ));
    };
    if kid.is_empty() || ct.is_empty() {
        return Err(CryptoError::Malformed(
            "empty key id or ciphertext in encrypted notes".to_string(),
        ));
    }
    let aad = assessment_aad("notes", id, worker_id);
    let mut pt = keys.decrypt(Domain::AssessmentNotes, kid, &aad, ct)?;
    let s = String::from_utf8(pt.clone())
        .map_err(|_| CryptoError::Malformed("decrypted notes not valid UTF-8".to_string()));
    pt.zeroize();
    s.map(Some)
}

/// Decode `worker_assessments.notes` using the process key set.
///
/// # Errors
///
/// Propagates [`decrypt_assessment_notes_with`] errors.
pub fn decrypt_assessment_notes(
    id: Uuid,
    worker_id: Uuid,
    stored: Option<&str>,
) -> Result<Option<String>, CryptoError> {
    decrypt_assessment_notes_with(keys(), id, worker_id, stored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::assessment::AssessmentScale;

    const KEY_1: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const KEY_2: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    /// Written by the `ring` implementation: data stored then must still open
    /// whatever library provides AES-256-GCM now.
    #[test]
    fn an_envelope_written_by_the_earlier_aead_library_still_opens() {
        let ks = CipherKeySet::load("worker-service", Some(KEY_1), None, Some("k1"));
        let opened = ks
            .decrypt(
                Domain::AssessmentNotes,
                "k1",
                b"row-aad",
                "O5h1bhAv7rSDczDRoPgah4Gg-U-sYJmDioq1kpj9YE6tiE5UOINLi8XU91Zpb-xdRcFtGQ",
            )
            .unwrap();
        assert_eq!(opened, b"stored before the change");
    }

    #[test]
    fn disabled_keyset_keeps_plaintext_and_refuses_envelopes() {
        let disabled = CipherKeySet::load("worker-service", None, None, None);
        assert!(!disabled.is_enabled());

        let id = Uuid::new_v4();
        let worker_id = Uuid::new_v4();
        let results = vec![AssessmentResult::percentile(
            AssessmentScale::EmotionalIntelligence,
            74.0,
        )];
        let stored_res =
            encrypt_assessment_results_with(&disabled, id, worker_id, &results).unwrap();
        assert!(!is_encrypted_results(&stored_res));
        let plain_decoded =
            decrypt_assessment_results_with(&disabled, id, worker_id, &stored_res).unwrap();
        assert_eq!(plain_decoded.len(), 1);
        assert_eq!(plain_decoded[0].scale, results[0].scale);
        assert_eq!(plain_decoded[0].percentile, results[0].percentile);

        let enabled = CipherKeySet::load("worker-service", Some(KEY_1), None, Some("k1"));
        let enc_res = encrypt_assessment_results_with(&enabled, id, worker_id, &results).unwrap();
        assert!(is_encrypted_results(&enc_res));
        assert_eq!(
            decrypt_assessment_results_with(&disabled, id, worker_id, &enc_res).unwrap_err(),
            CryptoError::UnknownKey("k1".to_string())
        );
    }

    #[test]
    fn round_trip_hides_plaintext_uses_random_nonces_and_binds_row_aad() {
        let ks = CipherKeySet::load("worker-service", Some(KEY_1), None, Some("k1"));
        let id = Uuid::new_v4();
        let worker_id = Uuid::new_v4();
        let results = vec![AssessmentResult::percentile(
            AssessmentScale::LogicalThinking,
            88.5,
        )];
        let note = "Highly sensitive occupational health observation";

        let enc_a = encrypt_assessment_results_with(&ks, id, worker_id, &results).unwrap();
        let enc_b = encrypt_assessment_results_with(&ks, id, worker_id, &results).unwrap();
        assert_ne!(enc_a, enc_b, "fresh random nonces must vary ciphertext");

        let dump = serde_json::to_string(&enc_a).unwrap();
        assert!(!dump.contains("88.5"));
        assert!(!dump.contains("logical_thinking"));

        let decoded = decrypt_assessment_results_with(&ks, id, worker_id, &enc_a).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].scale, results[0].scale);
        assert_eq!(decoded[0].percentile, results[0].percentile);

        let enc_notes = encrypt_assessment_notes_with(&ks, id, worker_id, Some(note)).unwrap();
        assert!(is_encrypted_notes(enc_notes.as_deref()));
        assert!(!enc_notes.as_deref().unwrap().contains("occupational"));
        assert_eq!(
            decrypt_assessment_notes_with(&ks, id, worker_id, enc_notes.as_deref())
                .unwrap()
                .as_deref(),
            Some(note)
        );

        // Wrong worker_id or assessment id fails AAD authentication.
        assert_eq!(
            decrypt_assessment_results_with(&ks, id, Uuid::new_v4(), &enc_a).unwrap_err(),
            CryptoError::AuthenticationFailed
        );
        assert_eq!(
            decrypt_assessment_results_with(&ks, Uuid::new_v4(), worker_id, &enc_a).unwrap_err(),
            CryptoError::AuthenticationFailed
        );

        // Cross-column ciphertext splice fails both HKDF domain & AAD.
        let note_ct = enc_notes
            .as_deref()
            .unwrap()
            .strip_prefix("enc:v1:k1:")
            .unwrap();
        let spliced = serde_json::json!({
            "_enc": "v1",
            "alg": "aes-256-gcm",
            "kid": "k1",
            "ct": note_ct
        });
        assert_eq!(
            decrypt_assessment_results_with(&ks, id, worker_id, &spliced).unwrap_err(),
            CryptoError::AuthenticationFailed
        );
    }

    #[test]
    fn rotation_retired_keys_and_cryptographic_erasure() {
        let k1_only = CipherKeySet::load("worker-service", Some(KEY_1), None, Some("k1"));
        let k2_with_retired = CipherKeySet::load(
            "worker-service",
            Some(KEY_2),
            Some(&format!("k1:{KEY_1}")),
            Some("k2"),
        );
        let k2_only = CipherKeySet::load("worker-service", Some(KEY_2), None, Some("k2"));

        let id = Uuid::new_v4();
        let worker_id = Uuid::new_v4();
        let results = vec![AssessmentResult::percentile(
            AssessmentScale::NumericalReasoning,
            91.0,
        )];

        let enc_k1 = encrypt_assessment_results_with(&k1_only, id, worker_id, &results).unwrap();
        assert_eq!(results_key_id(&enc_k1), Some("k1"));
        let rotated_read =
            decrypt_assessment_results_with(&k2_with_retired, id, worker_id, &enc_k1).unwrap();
        assert_eq!(rotated_read.len(), 1);
        assert_eq!(rotated_read[0].scale, results[0].scale);
        assert_eq!(rotated_read[0].percentile, results[0].percentile);

        let enc_k2 =
            encrypt_assessment_results_with(&k2_with_retired, id, worker_id, &results).unwrap();
        assert_eq!(results_key_id(&enc_k2), Some("k2"));
        let active_read =
            decrypt_assessment_results_with(&k2_only, id, worker_id, &enc_k2).unwrap();
        assert_eq!(active_read.len(), 1);
        assert_eq!(active_read[0].percentile, results[0].percentile);

        // Dropping k1 (cryptographic erasure) makes k1 ciphertext unrecoverable.
        assert_eq!(
            decrypt_assessment_results_with(&k2_only, id, worker_id, &enc_k1).unwrap_err(),
            CryptoError::UnknownKey("k1".to_string())
        );
    }

    #[test]
    fn placeholder_and_short_keys_are_refused() {
        let short = CipherKeySet::load("worker-service", Some("abcd"), None, None);
        assert!(!short.is_enabled());
        let repeated = "aa".repeat(32);
        let placeholder = CipherKeySet::load("worker-service", Some(&repeated), None, None);
        assert!(!placeholder.is_enabled());
    }
}
