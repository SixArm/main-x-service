//! Tamper-evident audit history — a SHA-256 hash chain over `audit_log`.
//!
//! Adopted from the care-pathway reference implementation per
//! [`spec/compliance` §8.5](../../../../spec/compliance/index.md) step 3.
//! Person is the identity spine of the family and its records are
//! personal — often special-category — data, so a silently editable audit
//! trail is the worst failure mode here.
//!
//! HIPAA §164.312(c)(1)–(2) requires protecting records from improper
//! alteration and providing a **mechanism to corroborate that data has not
//! been altered**. An append-only table is a convention; a hash chain is
//! evidence. Every audit row binds its own content **and its
//! predecessor's hash**, so inserting, deleting, reordering, or editing
//! any row breaks verification at that point and everywhere after it.
//!
//! ## Two differences from the reference implementation
//!
//! Person's `audit_log` predates the controller-style services and is shaped
//! differently, so this is a port rather than a copy:
//!
//! - **Order comes from `seq`, not the primary key.** The PK is an
//!   application-assigned `Uuid`, which carries no insertion order, and a
//!   chain needs a total order to mean anything. `timestamp` alone is not
//!   enough — two rows can share a microsecond, and the tie-break would be
//!   arbitrary — so the migration adds a `BIGSERIAL`.
//! - **The row carries an old/new value pair**, plus request provenance
//!   (`ip_address`, `user_agent`). All of it is bound, so an attacker
//!   cannot rewrite *who* did something while leaving *what* intact.
//!
//! ## Reproducibility
//!
//! As in the reference: time is hashed as epoch **microseconds** (so the
//! session time zone and Postgres's microsecond precision cannot change
//! the digest — writers truncate before storing), and JSON is hashed as
//! `serde_json`'s serialization, whose `BTreeMap` key order matches what a
//! JSONB round-trip returns.

use std::fmt::Write as _;

use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::models::audit_log;

/// Chain-format version, bound into every digest so a future change to the
/// hashed field set cannot be confused with tampering.
pub const CHAIN_VERSION: &str = "p1";

/// The version of a row that binds a commitment to its address rather than
/// the address. Everything else in the pre-image is as in [`CHAIN_VERSION`].
///
/// An address is personal data with a retention limit, and an audit row is
/// evidence with none. Binding the address itself would force a choice
/// between keeping it for ever and breaking the chain when it goes. So a
/// row binds `SHA-256(label, salt, address)`, the address and salt sit
/// beside it, and [`super::address_retention`] removes those two. What is
/// left verifies and says nothing: without the salt the commitment cannot be
/// matched against a guessed address.
///
/// [`input_for`] picks the version from the row, and the version is bound,
/// so removing a commitment to make a row read as `p1` breaks it.
pub const CHAIN_VERSION_COMMITTED: &str = "p2";

/// Field separator inside the digest pre-image: ASCII 31 (unit separator).
const SEP: char = '\u{1f}';

/// The fields one audit row binds into its chain hash.
#[derive(Debug, Clone, Copy)]
pub struct ChainInput<'a> {
    /// The preceding row's hash, or `None` for the genesis row.
    pub prev_hash: Option<&'a str>,
    /// The row's own id.
    pub id: Uuid,
    /// `timestamp` as microseconds since the Unix epoch (time-zone free).
    pub timestamp_micros: i64,
    /// The acting user id, if known.
    pub user_id: Option<&'a str>,
    /// The action verb.
    pub action: &'a str,
    /// The entity type acted on.
    pub entity_type: &'a str,
    /// The entity acted on.
    pub entity_id: Uuid,
    /// Pre-change snapshot, if any.
    pub old_values: Option<&'a serde_json::Value>,
    /// Post-change snapshot, if any.
    pub new_values: Option<&'a serde_json::Value>,
    /// Request IP, if captured. Bound only by a `p1` row.
    pub ip_address: Option<&'a str>,
    /// The commitment to the request IP, which makes this a `p2` row.
    pub ip_commitment: Option<&'a str>,
    /// Request user-agent, if captured.
    pub user_agent: Option<&'a str>,
    /// Request/processing context, if any.
    pub context: Option<&'a serde_json::Value>,
    /// Whether the access was an outward disclosure.
    pub disclosure: bool,
}

/// Compute a row's chain hash as lowercase hex.
#[must_use]
pub fn row_hash(input: &ChainInput<'_>) -> String {
    to_hex(&Sha256::digest(preimage(input)))
}

/// The same row's digest under **SHA-3** (SHA3-256).
///
/// Sibling over the byte-identical pre-image. SHA-3 is a sponge
/// construction, unrelated to SHA-256's Merkle-Damgard chaining, so the
/// two span two distinct design families.
#[must_use]
pub fn row_hash_sha3(input: &ChainInput<'_>) -> String {
    use sha3::Digest as _;
    to_hex(&sha3::Sha3_256::digest(preimage(input)))
}

/// The digest pre-image: the version tag, then every bound field, each
/// followed by the unit separator.
///
/// Built once and hashed by each algorithm, so adding an algorithm cannot
/// change *what* is covered — only how it is digested.
pub(crate) fn preimage(input: &ChainInput<'_>) -> Vec<u8> {
    let mut buf = Vec::with_capacity(256);
    let mut field = |value: &str| {
        buf.extend_from_slice(value.as_bytes());
        buf.push(SEP as u8);
    };
    field(if input.ip_commitment.is_some() {
        CHAIN_VERSION_COMMITTED
    } else {
        CHAIN_VERSION
    });
    field(input.prev_hash.unwrap_or(""));
    field(&input.id.to_string());
    field(&input.timestamp_micros.to_string());
    field(input.user_id.unwrap_or(""));
    field(input.action);
    field(input.entity_type);
    field(&input.entity_id.to_string());
    field(&canonical_json(input.old_values));
    field(&canonical_json(input.new_values));
    field(input.ip_commitment.or(input.ip_address).unwrap_or(""));
    field(input.user_agent.unwrap_or(""));
    field(&canonical_json(input.context));
    field(if input.disclosure { "1" } else { "0" });
    buf
}

/// Canonical serialization of an optional JSON value: the empty string for
/// `None`, else `serde_json`'s output. A value that somehow fails to
/// serialize degrades to a sentinel rather than panicking; verification
/// then reports a content break, which is the correct conservative
/// outcome.
fn canonical_json(value: Option<&serde_json::Value>) -> String {
    match value {
        None => String::new(),
        Some(v) => serde_json::to_string(v).unwrap_or_else(|_| "\u{0}unserializable".to_string()),
    }
}

/// A salt and a commitment for `address`, for a new row.
#[must_use]
pub fn commit_address(address: &str) -> (String, String) {
    let salt = Uuid::new_v4().to_string();
    let commitment = address_commitment(&salt, address);
    (salt, commitment)
}

/// `SHA-256(label, salt, address)` as lowercase hex.
#[must_use]
pub fn address_commitment(salt: &str, address: &str) -> String {
    let mut hasher = Sha256::new();
    for part in ["audit-address", salt, address] {
        hasher.update(part.as_bytes());
        hasher.update([SEP as u8]);
    }
    to_hex(&hasher.finalize())
}

/// Whether a row's address and salt agree with its commitment.
///
/// A `p2` row's hash covers only the commitment, so this is what notices an
/// edited address. Both present and matching passes, and both gone is a row
/// past retention. Anything else is a row someone changed.
fn address_intact(row: &audit_log::Model) -> bool {
    let Some(commitment) = row.ip_commitment.as_deref() else {
        return row.ip_salt.is_none();
    };
    match (row.ip_address.as_deref(), row.ip_salt.as_deref()) {
        (None, None) => true,
        (Some(address), Some(salt)) => address_commitment(salt, address) == commitment,
        _ => false,
    }
}

/// Lowercase hex encoding (no external dependency).
fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Infallible: writing to a `String` never fails.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// `time::OffsetDateTime` as epoch microseconds.
///
/// Postgres stores `timestamptz` at microsecond precision, so a writer
/// must truncate to microseconds before inserting or the value hashed on
/// the way in will not match the value read back.
#[must_use]
pub fn micros(ts: time::OffsetDateTime) -> i64 {
    // Nanoseconds since the epoch fits i128; microseconds fit i64 for any
    // date this system will see. Saturating rather than wrapping keeps an
    // absurd timestamp from silently aliasing onto a valid one.
    i64::try_from(ts.unix_timestamp_nanos() / 1_000).unwrap_or(i64::MAX)
}

/// Truncate an instant to whole microseconds, matching Postgres.
#[must_use]
pub fn trunc_micros(ts: time::OffsetDateTime) -> time::OffsetDateTime {
    ts.replace_nanosecond(ts.microsecond() * 1_000)
        .unwrap_or(ts)
}

/// Borrow a stored row's fields as a [`ChainInput`], using `prev` as the
/// predecessor hash.
#[must_use]
pub fn input_for<'a>(row: &'a audit_log::Model, prev: Option<&'a str>) -> ChainInput<'a> {
    ChainInput {
        prev_hash: prev,
        id: row.id,
        timestamp_micros: micros(row.timestamp),
        user_id: row.user_id.as_deref(),
        action: row.action.as_str(),
        entity_type: row.entity_type.as_str(),
        entity_id: row.entity_id,
        old_values: row.old_values.as_ref(),
        new_values: row.new_values.as_ref(),
        ip_address: row.ip_address.as_deref(),
        ip_commitment: row.ip_commitment.as_deref(),
        user_agent: row.user_agent.as_deref(),
        context: row.context.as_ref(),
        disclosure: row.disclosure,
    }
}

/// One detected break in the chain.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ChainBreak {
    /// The `audit_log.seq` at which the break was detected.
    pub seq: i64,
    /// The row's id, so an operator can find it by primary key.
    pub id: String,
    /// `linkage` — the row does not point at its predecessor's hash (a row
    /// was inserted, deleted, or reordered); `content` — the row's stored
    /// hash does not match its own content (the row was edited).
    pub kind: &'static str,
    /// Human-readable detail.
    pub detail: String,
}

/// The outcome of verifying a contiguous, ascending-`seq` run of rows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ChainReport {
    /// Rows examined.
    pub rows: usize,
    /// Rows whose content hash was recomputed and matched.
    pub intact: usize,
    /// Rows redacted under GDPR Art. 17 — linkage checked, content skipped.
    pub redacted: usize,
    /// Rows written before the chain existed (no stored hash); neither
    /// verified nor counted as breaks, and they reset the linkage
    /// expectation for the row that follows.
    pub unchained: usize,
    /// Rows whose **SHA-3** digest was recomputed and matched.
    pub sha3_intact: usize,
    /// Rows carrying no SHA-3 digest — written before the third algorithm
    /// was adopted. Neither verified nor a break.
    pub sha3_unhashed: usize,
    /// Rows whose **keyed MAC** was recomputed and matched — the only
    /// counter an adversary holding just the database cannot inflate.
    pub mac_valid: usize,
    /// Rows carrying no MAC (written before a key was configured).
    pub mac_absent: usize,
    /// Rows whose MAC names a key this service does not hold.
    pub mac_unverifiable: usize,
    /// Every break found, in `seq` order. Empty ⇒ the run verifies.
    pub breaks: Vec<ChainBreak>,
    /// The hash of the last chained row examined — the chain head an
    /// operator can record externally to detect wholesale truncation.
    pub head: Option<String>,
    /// `true` when no breaks were found.
    pub verified: bool,
}

/// Fold one MAC verdict into the report, returning whether it is a finding.
///
/// Only [`super::mac::MacVerdict::Invalid`] — a MAC that recomputes to a
/// *different* value — counts against the row. Absent, unknown-key,
/// unknown-scheme, and malformed all mean "I cannot check this", which is
/// a different statement from "this is wrong" and leads to a different
/// investigation: a key-distribution or binary-version problem, not
/// tampering. They are counted and reported, never silently rounded to
/// verified.
fn tally_mac(report: &mut ChainReport, verdict: &super::mac::MacVerdict) -> bool {
    match verdict {
        super::mac::MacVerdict::Valid => {
            report.mac_valid += 1;
            true
        }
        super::mac::MacVerdict::Absent => {
            report.mac_absent += 1;
            true
        }
        super::mac::MacVerdict::UnknownKey(_)
        | super::mac::MacVerdict::UnknownScheme(_)
        | super::mac::MacVerdict::Malformed => {
            report.mac_unverifiable += 1;
            true
        }
        super::mac::MacVerdict::Invalid => false,
    }
}

/// Verify a run of audit rows supplied in **ascending `seq` order**.
#[must_use]
pub fn verify(rows: &[audit_log::Model]) -> ChainReport {
    verify_from(None, rows)
}

/// [`verify`] for a run that continues from a row whose hash is
/// `predecessor`, so the first row's link is checked too. `None` for a run
/// with no predecessor, or one that is unchained.
#[must_use]
pub fn verify_from(predecessor: Option<String>, rows: &[audit_log::Model]) -> ChainReport {
    let mut report = ChainReport {
        rows: rows.len(),
        intact: 0,
        redacted: 0,
        unchained: 0,
        sha3_intact: 0,
        sha3_unhashed: 0,
        mac_valid: 0,
        mac_absent: 0,
        mac_unverifiable: 0,
        breaks: Vec::new(),
        head: None,
        verified: true,
    };
    // `None` = no expectation yet (start of run, or just after an
    // unchained row). `Some(x)` = the next row must carry `prev_hash == x`.
    let mut expected_prev: Option<Option<String>> = predecessor.map(Some);

    for row in rows {
        let Some(stored) = row.hash.as_deref() else {
            report.unchained += 1;
            expected_prev = None;
            continue;
        };
        if let Some(expected) = &expected_prev
            && row.prev_hash.as_deref() != expected.as_deref()
        {
            report.breaks.push(ChainBreak {
                seq: row.seq,
                id: row.id.to_string(),
                kind: "linkage",
                detail: format!(
                    "prev_hash {} does not match the preceding row's hash {}",
                    row.prev_hash.as_deref().unwrap_or("<none>"),
                    expected.as_deref().unwrap_or("<none>"),
                ),
            });
        }
        if row.redacted_at.is_some() {
            report.redacted += 1;
        } else {
            let sha256_ok = row_hash(&input_for(row, row.prev_hash.as_deref())) == stored;
            if sha256_ok {
                report.intact += 1;
            }
            let sha3_ok = match row.hash_sha3.as_deref() {
                None => {
                    report.sha3_unhashed += 1;
                    true
                }
                Some(stored_sha3) => {
                    let ok = row_hash_sha3(&input_for(row, row.prev_hash_sha3.as_deref()))
                        == stored_sha3;
                    if ok {
                        report.sha3_intact += 1;
                    }
                    ok
                }
            };
            // **One** break per row, naming which digests disagreed —
            // both means the content changed, exactly one means that
            // digest column was edited or a write path stamped only one.
            let mac_ok = tally_mac(
                &mut report,
                &super::mac::verify(
                    super::mac::Domain::AuditChain,
                    row.mac.as_deref(),
                    &preimage(&input_for(row, row.prev_hash.as_deref())),
                ),
            );
            if !address_intact(row) {
                report.breaks.push(ChainBreak {
                    seq: row.seq,
                    id: row.id.to_string(),
                    kind: "content",
                    detail: "row address does not match its stored commitment".to_string(),
                });
            }
            if !sha256_ok || !sha3_ok || !mac_ok {
                // Name every algorithm that disagreed. All three means the
                // content changed; a subset means those digest columns
                // were edited, or a write path stamped some and not
                // others — different incidents needing different fixes.
                let mut disagreed = Vec::new();
                if !sha256_ok {
                    disagreed.push("SHA-256");
                }
                if !sha3_ok {
                    disagreed.push("SHA-3");
                }
                if !mac_ok {
                    disagreed.push("the keyed MAC");
                }
                let which = disagreed.join(" and ");
                report.breaks.push(ChainBreak {
                    seq: row.seq,
                    id: row.id.to_string(),
                    kind: "content",
                    detail: format!("row content does not match its stored {which} hash"),
                });
            }
        }
        expected_prev = Some(Some(stored.to_string()));
        report.head = Some(stored.to_string());
    }
    report.verified = report.breaks.is_empty();
    report
}

#[cfg(test)]
mod tests {
    /// **Golden vector.** A fixed input hashes to this exact digest.
    ///
    /// Every other test recomputes with the same code, so they stay green
    /// even if the pre-image changes — and a changed pre-image silently
    /// invalidates every digest already stored, which is
    /// indistinguishable from mass tampering. This constant, cross-checked
    /// against an independent implementation of the format documented in
    /// `spec/12-compliance.md` §12.4z, is the only thing standing between
    /// a refactor and that outcome.
    ///
    /// If this fails, the hash format changed: bump the version tag
    /// deliberately and plan the migration — do not update the constant.
    #[test]
    fn golden_vector_pins_the_wire_format() {
        let input = ChainInput {
            prev_hash: Some("0123456789abcdef"),
            id: Uuid::from_u128(7),
            timestamp_micros: 1_700_000_000_000_000,
            user_id: Some("alice"),
            action: "CREATE",
            entity_type: "Person",
            entity_id: Uuid::from_u128(42),
            old_values: None,
            new_values: None,
            ip_address: Some("198.51.100.9"),
            ip_commitment: None,
            user_agent: Some("curl/8"),
            context: None,
            disclosure: false,
        };
        assert_eq!(
            row_hash(&input),
            "52c1c6f0f443e6a952852ef6cc7a7988b8f3172273a8143d53ecf0260f13b4dc"
        );
    }

    /// A committed row binds its commitment and its version, not the address.
    #[test]
    fn a_committed_row_hashes_the_same_with_its_address_gone() {
        let (salt, commitment) = commit_address("198.51.100.9");
        let base = ChainInput {
            prev_hash: None,
            id: Uuid::from_u128(7),
            timestamp_micros: 1,
            user_id: None,
            action: "CREATE",
            entity_type: "Person",
            entity_id: Uuid::from_u128(42),
            old_values: None,
            new_values: None,
            ip_address: Some("198.51.100.9"),
            ip_commitment: Some(&commitment),
            user_agent: None,
            context: None,
            disclosure: false,
        };
        let gone = ChainInput {
            ip_address: None,
            ..base
        };
        assert_eq!(row_hash(&base), row_hash(&gone));
        let stripped = ChainInput {
            ip_commitment: None,
            ..base
        };
        assert_ne!(row_hash(&base), row_hash(&stripped));
        // The same bytes in the address field, read as `p1`: only the bound
        // version tells this row from the one it was.
        let disguised = ChainInput {
            ip_address: Some(&commitment),
            ip_commitment: None,
            ..base
        };
        assert_ne!(row_hash(&base), row_hash(&disguised));
        assert_eq!(address_commitment(&salt, "198.51.100.9"), commitment);
        assert_ne!(commit_address("198.51.100.9").1, commitment, "salted");
    }

    fn committed_row() -> audit_log::Model {
        let (salt, commitment) = commit_address("203.0.113.7");
        let mut model = row(1, None, "CREATE");
        model.ip_address = Some("203.0.113.7".to_string());
        model.ip_salt = Some(salt);
        model.ip_commitment = Some(commitment);
        model.hash = Some(row_hash(&input_for(&model, None)));
        model.hash_sha3 = Some(row_hash_sha3(&input_for(&model, None)));
        model
    }

    #[test]
    fn removing_an_address_and_its_salt_keeps_the_row_verifying() {
        let mut model = committed_row();
        assert!(verify(std::slice::from_ref(&model)).verified);
        model.ip_address = None;
        model.ip_salt = None;
        let report = verify(std::slice::from_ref(&model));
        assert!(report.verified, "{:?}", report.breaks);
        assert_eq!(report.intact, 1, "the content check still ran");
    }

    #[test]
    fn editing_a_committed_address_is_a_content_break() {
        let mut model = committed_row();
        model.ip_address = Some("198.51.100.1".to_string());
        let report = verify(&[model]);
        assert!(!report.verified);
        assert_eq!(report.breaks[0].kind, "content");
    }

    #[test]
    fn a_salt_without_its_address_is_a_content_break() {
        let mut model = committed_row();
        model.ip_address = None;
        assert!(!verify(&[model]).verified);
    }

    /// The version tag is published in this entity's
    /// `spec/12-compliance.md` §12.4z hashing reference, and a reader
    /// verifying a digest by hand relies on it. Changing the constant
    /// without changing the spec makes that reference silently wrong —
    /// and changing it at all invalidates every stored digest, so this
    /// pin exists to make the decision deliberate rather than incidental.
    #[test]
    fn spec_documents_this_version_tag() {
        assert_eq!(super::CHAIN_VERSION, "p1");
    }

    use super::*;

    /// A fixed instant so digests in these tests are stable.
    fn at(micros_since_epoch: i64) -> time::OffsetDateTime {
        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros_since_epoch) * 1_000)
            .expect("valid instant")
    }

    /// Build a chained row the way the writer does.
    fn row(seq: i64, prev: Option<&str>, action: &str) -> audit_log::Model {
        let mut model = audit_log::Model {
            id: Uuid::from_u128(u128::try_from(seq).unwrap_or(0)),
            timestamp: at(1_700_000_000_000_000 + seq),
            user_id: Some("alice".to_string()),
            action: action.to_string(),
            entity_type: "person".to_string(),
            entity_id: Uuid::from_u128(999),
            old_values: None,
            new_values: Some(serde_json::json!({ "family_name": format!("Row{seq}") })),
            ip_address: Some("203.0.113.7".to_string()),
            user_agent: Some("curl/8".to_string()),
            seq,
            prev_hash: prev.map(ToString::to_string),
            hash: None,
            // The fixture builds *both* chains: with no SHA-3 digest
            // every row would be `sha3_unhashed` and the second
            // algorithm would go untested.
            prev_hash_sha3: prev.map(ToString::to_string),
            hash_sha3: None,
            // No key in unit tests: `mac_absent`, not a mismatch.
            mac: None,
            context: None,
            disclosure: false,
            redacted_at: None,
            ip_salt: None,
            ip_commitment: None,
        };
        model.hash = Some(row_hash(&input_for(&model, prev)));
        model.hash_sha3 = Some(row_hash_sha3(&input_for(&model, prev)));
        model
    }

    /// A well-formed chain of `n` rows.
    fn chain(n: i64) -> Vec<audit_log::Model> {
        let mut rows: Vec<audit_log::Model> = Vec::new();
        for seq in 1..=n {
            let prev = rows.last().and_then(|r| r.hash.clone());
            rows.push(row(seq, prev.as_deref(), "CREATE"));
        }
        rows
    }

    /// The digest is deterministic and SHA-256 shaped.
    #[test]
    fn row_hash_is_deterministic() {
        let rows = chain(1);
        assert_eq!(
            rows[0].hash.as_deref(),
            Some(row_hash(&input_for(&rows[0], None)).as_str())
        );
        assert_eq!(rows[0].hash.as_deref().map(str::len), Some(64));
    }

    /// Key order in a snapshot must not change the digest — the property
    /// that survives a JSONB round-trip.
    #[test]
    fn canonical_json_is_key_order_independent() {
        let a: serde_json::Value = serde_json::from_str(r#"{"b":2,"a":1}"#).expect("parse");
        let b: serde_json::Value = serde_json::from_str(r#"{"a":1,"b":2}"#).expect("parse");
        assert_eq!(canonical_json(Some(&a)), canonical_json(Some(&b)));
    }

    /// Every bound field changes the digest — including the request
    /// provenance, so an attacker cannot rewrite *who* acted while leaving
    /// *what* they did intact.
    #[test]
    fn row_hash_covers_every_bound_field() {
        let base = chain(1).remove(0);
        let baseline = base.hash.clone().expect("hashed");
        let mutate = |f: &dyn Fn(&mut audit_log::Model)| {
            let mut m = base.clone();
            f(&mut m);
            row_hash(&input_for(&m, None))
        };
        assert_ne!(mutate(&|m| m.action = "DELETE".into()), baseline, "action");
        assert_ne!(
            mutate(&|m| m.user_id = Some("mallory".into())),
            baseline,
            "user_id"
        );
        assert_ne!(mutate(&|m| m.timestamp = at(1)), baseline, "timestamp");
        assert_ne!(
            mutate(&|m| m.entity_type = "worker".into()),
            baseline,
            "entity_type"
        );
        assert_ne!(
            mutate(&|m| m.entity_id = Uuid::from_u128(7)),
            baseline,
            "entity_id"
        );
        assert_ne!(
            mutate(&|m| m.new_values = Some(serde_json::json!({ "family_name": "Tampered" }))),
            baseline,
            "new_values"
        );
        assert_ne!(
            mutate(&|m| m.old_values = Some(serde_json::json!({ "family_name": "Was" }))),
            baseline,
            "old_values"
        );
        assert_ne!(
            mutate(&|m| m.ip_address = Some("198.51.100.1".into())),
            baseline,
            "ip_address"
        );
        assert_ne!(
            mutate(&|m| m.user_agent = Some("evil/1".into())),
            baseline,
            "user_agent"
        );
        assert_ne!(mutate(&|m| m.disclosure = true), baseline, "disclosure");
        assert_ne!(
            row_hash(&input_for(&base, Some("other"))),
            baseline,
            "prev_hash"
        );
    }

    /// A well-formed chain verifies.
    #[test]
    fn intact_chain_verifies() {
        let rows = chain(5);
        let report = verify(&rows);
        assert!(report.verified, "{:?}", report.breaks);
        assert_eq!(report.intact, 5);
        assert_eq!(report.head, rows[4].hash);
    }

    /// Editing a row's content breaks verification at that row.
    #[test]
    fn edited_row_is_a_content_break() {
        let mut rows = chain(3);
        rows[1].new_values = Some(serde_json::json!({ "family_name": "Tampered" }));
        let report = verify(&rows);
        assert!(!report.verified);
        assert_eq!(report.breaks.len(), 1);
        assert_eq!(report.breaks[0].kind, "content");
        assert_eq!(report.breaks[0].seq, 2);
    }

    /// Deleting a row breaks its successor's linkage — the property an
    /// append-only convention alone cannot provide.
    #[test]
    fn deleted_row_is_a_linkage_break() {
        let mut rows = chain(4);
        rows.remove(1);
        let report = verify(&rows);
        assert!(!report.verified);
        assert!(report.breaks.iter().any(|b| b.kind == "linkage"));
    }

    /// Reordering rows breaks linkage.
    #[test]
    fn reordered_rows_are_a_linkage_break() {
        let mut rows = chain(3);
        rows.swap(1, 2);
        assert!(!verify(&rows).verified);
    }

    /// A redacted row keeps the chain verifiable: content skipped (the
    /// data is gone under Art. 17), linkage still enforced.
    #[test]
    fn redacted_row_keeps_the_chain_verifiable() {
        let mut rows = chain(3);
        rows[1].new_values = None;
        rows[1].old_values = None;
        rows[1].redacted_at = Some(at(1_800_000_000_000_000));
        let report = verify(&rows);
        assert!(report.verified, "{:?}", report.breaks);
        assert_eq!(report.redacted, 1);
        assert_eq!(report.intact, 2);
    }

    /// Redaction must not let an attacker detach the redacted row's
    /// successor.
    #[test]
    fn redaction_does_not_disable_linkage_checking() {
        let mut rows = chain(3);
        rows[1].redacted_at = Some(at(1_800_000_000_000_000));
        rows[1].new_values = None;
        rows[2].prev_hash = Some("forged".to_string());
        let report = verify(&rows);
        assert!(!report.verified);
        assert_eq!(report.breaks[0].kind, "linkage");
    }

    /// Rows written before the chain existed are `unchained`, not breaks,
    /// and clear the expectation for the row after — so adopting the chain
    /// on a populated table verifies cleanly.
    #[test]
    fn pre_chain_rows_are_unchained_not_broken() {
        let mut rows = chain(3);
        rows[0].hash = None;
        rows[0].prev_hash = None;
        rows[1].prev_hash = None;
        rows[1].hash = Some(row_hash(&input_for(&rows[1], None)));
        let prev = rows[1].hash.clone();
        rows[2].prev_hash = prev.clone();
        rows[2].hash = Some(row_hash(&input_for(&rows[2], prev.as_deref())));
        let report = verify(&rows);
        assert!(report.verified, "{:?}", report.breaks);
        assert_eq!(report.unchained, 1);
        assert_eq!(report.intact, 2);
    }

    /// An empty trail verifies vacuously.
    #[test]
    fn empty_run_verifies() {
        let report = verify(&[]);
        assert!(report.verified);
        assert_eq!(report.rows, 0);
        assert!(report.head.is_none());
    }

    /// Microsecond truncation is idempotent and drops sub-microsecond
    /// precision — the property that makes a digest survive Postgres.
    #[test]
    fn truncation_matches_postgres_precision() {
        let ts = time::OffsetDateTime::from_unix_timestamp_nanos(1_700_000_000_123_456_789)
            .expect("valid");
        let truncated = trunc_micros(ts);
        assert_eq!(truncated.nanosecond() % 1_000, 0, "sub-microsecond dropped");
        assert_eq!(trunc_micros(truncated), truncated, "idempotent");
        assert_eq!(micros(truncated), 1_700_000_000_123_456);
    }
}
