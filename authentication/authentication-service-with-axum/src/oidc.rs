//! OIDC identity federation (EV-2): configuration loading and claim
//! mapping. Design: `agents/share/authentication-sessions.md` §7a.
//!
//! Magic link stays the default; this whole feature is opt-in per
//! deployment, gated at two levels: the Cargo feature `oidc` (a
//! deployment that never federates pulls in no extra HTTP/JWT stack
//! at all), and — once compiled in — [`crate::oidc::OidcConfig::from_env`] returns
//! `None` unless the deployment has actually set
//! [`crate::oidc::ISSUER_URL_ENV`], so a build with the feature compiled in still
//! behaves exactly as before until configured.

use std::collections::BTreeMap;

/// The `IdP`'s issuer URL, used for OIDC discovery
/// (`{issuer}/.well-known/openid-configuration`). Required to enable
/// federation at all.
pub const ISSUER_URL_ENV: &str = "AUTH_OIDC_ISSUER_URL";
/// This service's registered `OAuth2` client id at the `IdP`.
pub const CLIENT_ID_ENV: &str = "AUTH_OIDC_CLIENT_ID";
/// This service's client secret, inline. [`CLIENT_SECRET_FILE_ENV`]
/// takes precedence when both are set (file-sourcing outranks the
/// environment, family-wide).
pub const CLIENT_SECRET_ENV: &str = "AUTH_OIDC_CLIENT_SECRET";
/// Path to a file holding the client secret.
pub const CLIENT_SECRET_FILE_ENV: &str = "AUTH_OIDC_CLIENT_SECRET_FILE";
/// This service's own callback URL, registered with the `IdP`
/// (`.../api/auth/oidc/callback`).
pub const REDIRECT_URL_ENV: &str = "AUTH_OIDC_REDIRECT_URL";
/// Inline JSON claim-name → attribute-key map (e.g.
/// `{"groups":"dept","role":"access"}`).
/// [`CLAIM_MAP_FILE_ENV`] takes precedence when both are set.
///
/// With a map, each sign-in **replaces** the user's attributes with what the
/// map yields. Unset, empty or not a JSON object of strings, a sign-in leaves
/// them alone. A map in which no attribute key is usable refuses the sign-in
/// ([`names_a_usable_attribute`]).
pub const CLAIM_MAP_ENV: &str = "AUTH_OIDC_CLAIM_MAP";
/// Path to a file holding the same JSON shape as [`CLAIM_MAP_ENV`].
pub const CLAIM_MAP_FILE_ENV: &str = "AUTH_OIDC_CLAIM_MAP_FILE";
/// `1`/`true` ⇒ a first successful federated sign-in for an unknown
/// email auto-creates a passwordless account. Default (unset, or any
/// other value): **off** — the safer of the two documented leans in
/// §7a's open question, since auto-provisioning means the `IdP` now
/// controls account creation. A deployment opts into the more
/// convenient behaviour explicitly rather than inheriting it silently.
pub const JIT_PROVISIONING_ENV: &str = "AUTH_OIDC_JIT_PROVISIONING";
/// Comma-separated list of accepted `amr` (Authentication Methods References)
/// claim values proving MFA occurred at the `IdP` (e.g. `mfa,hwk,otp`,
/// matched case-insensitively). Unset/empty disables the `amr` check (NW-2).
pub const REQUIRED_AMR_ENV: &str = "AUTH_OIDC_REQUIRED_AMR";
/// Comma-separated list of accepted `acr` (Authentication Context Class
/// Reference) claim values proving MFA occurred at the `IdP` (exact match).
/// Unset/empty disables the `acr` check (NW-2).
pub const REQUIRED_ACR_ENV: &str = "AUTH_OIDC_REQUIRED_ACR";

/// Resolved OIDC federation configuration for one deployment. Built
/// once per request from the environment (cheap: a handful of env
/// reads, no I/O) rather than cached — a deployment that edits its
/// federation config between requests (e.g. rotating a client secret)
/// takes effect immediately, matching the ABAC policy's own hot-reload
/// posture rather than the boot-time-only key-fetch posture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidcConfig {
    /// The `IdP`'s issuer URL.
    pub issuer_url: String,
    /// This service's client id at the `IdP`.
    pub client_id: String,
    /// This service's client secret.
    pub client_secret: String,
    /// This service's own callback URL.
    pub redirect_url: String,
    /// Claim name → attribute key. `None` when no usable, non-empty map is
    /// configured, and a sign-in then leaves the user's attributes alone.
    pub claim_map: Option<BTreeMap<String, String>>,
    /// Whether an unknown email auto-provisions on first sign-in.
    pub jit_provisioning: bool,
    /// Required `amr` claim values (any one matches, case-insensitive).
    pub required_amr: Vec<String>,
    /// Required `acr` claim values (any one matches, exact).
    pub required_acr: Vec<String>,
}

impl OidcConfig {
    /// Load from the environment. `None` when [`ISSUER_URL_ENV`],
    /// [`CLIENT_ID_ENV`], the client secret, or [`REDIRECT_URL_ENV`]
    /// is unset — federation needs all four to mean anything, and a
    /// partially-configured deployment should behave as unconfigured
    /// (never a half-working federation flow) rather than erroring at
    /// boot for a feature nobody asked to enable yet.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let issuer_url = std::env::var(ISSUER_URL_ENV)
            .ok()
            .filter(|v| !v.is_empty())?;
        let client_id = std::env::var(CLIENT_ID_ENV)
            .ok()
            .filter(|v| !v.is_empty())?;
        let client_secret = client_secret_from_env()?;
        let redirect_url = std::env::var(REDIRECT_URL_ENV)
            .ok()
            .filter(|v| !v.is_empty())?;
        let claim_map = claim_map_from_env();
        let jit_provisioning = std::env::var(JIT_PROVISIONING_ENV)
            .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let auth_methods =
            std::env::var(REQUIRED_AMR_ENV).map_or_default(|raw| parse_csv_tokens(&raw));
        let context_classes =
            std::env::var(REQUIRED_ACR_ENV).map_or_default(|raw| parse_csv_tokens(&raw));
        Some(Self {
            issuer_url,
            client_id,
            client_secret,
            redirect_url,
            claim_map,
            jit_provisioning,
            required_amr: auth_methods,
            required_acr: context_classes,
        })
    }
}

/// Split a comma-separated configuration string into trimmed, non-empty tokens.
fn parse_csv_tokens(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Enforce configured MFA evidence on verified ID-token claims (NW-2).
///
/// - When `auth_methods` (`amr`) is non-empty, `claims.amr` must be a JSON
///   array of strings containing at least one entry matching any configured
///   token (case-insensitive).
/// - When `context_classes` (`acr`) is non-empty, `claims.acr` must be a
///   JSON string matching any configured token (exact match).
/// - When both are configured, both must hold.
/// - When neither is configured, returns `Ok(())`.
///
/// # Errors
///
/// Returns `Err("mfa_required")` when an enabled `amr`/`acr` policy is not
/// satisfied by `claims`.
pub fn check_mfa(
    claims: &serde_json::Value,
    auth_methods: &[String],
    context_classes: &[String],
) -> std::result::Result<(), &'static str> {
    if !auth_methods.is_empty() {
        let amr_ok = claims
            .get("amr")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .filter_map(serde_json::Value::as_str)
                    .any(|v| auth_methods.iter().any(|want| v.eq_ignore_ascii_case(want)))
            });
        if !amr_ok {
            return Err("mfa_required");
        }
    }
    if !context_classes.is_empty() {
        let acr_ok = claims
            .get("acr")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|v| context_classes.iter().any(|want| v == want));
        if !acr_ok {
            return Err("mfa_required");
        }
    }
    Ok(())
}

fn client_secret_from_env() -> Option<String> {
    if let Ok(path) = std::env::var(CLIENT_SECRET_FILE_ENV) {
        return std::fs::read_to_string(path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    std::env::var(CLIENT_SECRET_ENV)
        .ok()
        .filter(|v| !v.is_empty())
}

/// The configured claim map, or `None` when there is none to apply. An
/// invalid one is logged by its variable's name, never its contents, and is
/// not taken for an empty map, which would clear every user's attributes.
fn claim_map_from_env() -> Option<BTreeMap<String, String>> {
    let set = |name| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let (variable, raw) = if let Some(path) = set(CLAIM_MAP_FILE_ENV) {
        (CLAIM_MAP_FILE_ENV, std::fs::read_to_string(path).ok())
    } else {
        (CLAIM_MAP_ENV, Some(set(CLAIM_MAP_ENV)?))
    };
    let map: Option<BTreeMap<String, String>> = raw.and_then(|raw| serde_json::from_str(&raw).ok());
    if map.is_none() {
        tracing::error!(
            variable,
            "the OIDC claim map is not a readable JSON object of strings; \
             sign-ins leave user attributes unchanged"
        );
    }
    map.filter(|map| !map.is_empty())
}

/// Whether `claim_map` names at least one attribute this deployment can
/// assign: a valid key, listed in the vocabulary where there is one.
///
/// Without one the map yields nothing for anybody. Applying it would clear
/// every user's attributes, and ignoring it would keep a privilege the `IdP`
/// may have withdrawn, so the callback refuses the sign-in. This looks only at
/// the map: a claim a token leaves out still removes its attribute.
#[must_use]
pub fn names_a_usable_attribute(claim_map: &BTreeMap<String, String>) -> bool {
    use crate::tasks::attributes::{validate_key, vocabulary};
    claim_map
        .values()
        .any(|key| validate_key(key).is_ok() && vocabulary().check(key, &[]).is_ok())
}

/// Take a standing `access=admin` out of `attrs`, returning whether there was
/// one. An `access` left with no value goes too.
pub fn withhold_standing_admin(attrs: &mut BTreeMap<String, Vec<String>>) -> bool {
    if !crate::models::attribute_grants::contains_admin_grant(attrs) {
        return false;
    }
    if let Some(values) = attrs.get_mut("access") {
        values.retain(|value| value != "admin");
        if values.is_empty() {
            attrs.remove("access");
        }
    }
    true
}

/// Map an ID token's extra claims into an ABAC attrs map via
/// `claim_map` (claim name → attribute key), every mapped key/value
/// pushed through **exactly** the same validation an operator's CLI
/// or admin-API attribute assignment goes through
/// (`crate::tasks::attributes::{validate_key, validate_value,
/// vocabulary}`) — an `IdP` claim is no more trustworthy than an
/// operator's typo (§7a).
///
/// A claim absent from the token, or whose value is not a string or
/// array of strings, or whose mapped key/values fail validation or
/// the configured vocabulary, is **skipped, not fatal**: the sign-in
/// still succeeds with whatever attributes did map cleanly, and every
/// skip is named in the returned list so a misconfigured mapping is
/// visible in the audit trail rather than silently inert.
#[must_use]
pub fn map_claims(
    claims_json: &serde_json::Value,
    claim_map: &BTreeMap<String, String>,
) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
    let mut attrs = BTreeMap::new();
    let mut skipped = Vec::new();
    for (claim_name, attr_key) in claim_map {
        let Some(value) = claims_json.get(claim_name) else {
            continue;
        };
        let values: Vec<String> = match value {
            serde_json::Value::String(s) => vec![s.clone()],
            serde_json::Value::Array(arr) => arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => {
                skipped.push(format!("{claim_name}: not a string or an array of strings"));
                continue;
            }
        };
        if values.is_empty() {
            skipped.push(format!("{claim_name}: no usable string values"));
            continue;
        }
        if let Err(reason) = crate::tasks::attributes::validate_key(attr_key) {
            skipped.push(format!("{attr_key}: {reason}"));
            continue;
        }
        if let Some(reason) = values
            .iter()
            .find_map(|v| crate::tasks::attributes::validate_value(v).err())
        {
            skipped.push(format!("{attr_key}: {reason}"));
            continue;
        }
        if let Err(reason) = crate::tasks::attributes::vocabulary().check(attr_key, &values) {
            skipped.push(format!("{attr_key}: {reason}"));
            continue;
        }
        attrs.insert(attr_key.clone(), values);
    }
    (attrs, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_env_is_none_when_unconfigured() {
        // No test in this binary sets `AUTH_OIDC_ISSUER_URL`, and
        // `#![forbid(unsafe_code)]` rules out `remove_var` here to
        // force the point — this simply trusts the default test
        // environment leaves it unset, exactly as a deployment that
        // has not opted into federation does.
        assert!(OidcConfig::from_env().is_none());
    }

    #[test]
    fn map_claims_extracts_string_and_array_claims() {
        let claims = serde_json::json!({
            "dept": "cardiology",
            "groups": ["clinician", "on_call"],
            "sub": "user-123",
        });
        let mut map = BTreeMap::new();
        map.insert("dept".to_string(), "dept".to_string());
        map.insert("groups".to_string(), "access".to_string());
        let (attrs, skipped) = map_claims(&claims, &map);
        assert_eq!(attrs.get("dept"), Some(&vec!["cardiology".to_string()]));
        assert_eq!(
            attrs.get("access"),
            Some(&vec!["clinician".to_string(), "on_call".to_string()])
        );
        assert!(skipped.is_empty(), "{skipped:?}");
    }

    #[test]
    fn map_claims_skips_an_absent_claim_without_failing_the_rest() {
        let claims = serde_json::json!({ "dept": "cardiology" });
        let mut map = BTreeMap::new();
        map.insert("dept".to_string(), "dept".to_string());
        map.insert("missing_claim".to_string(), "access".to_string());
        let (attrs, skipped) = map_claims(&claims, &map);
        assert_eq!(attrs.len(), 1);
        assert!(
            skipped.is_empty(),
            "an absent claim is skipped silently, not reported"
        );
    }

    #[test]
    fn map_claims_skips_and_names_a_non_string_claim() {
        let claims = serde_json::json!({ "level": 5 });
        let mut map = BTreeMap::new();
        map.insert("level".to_string(), "access".to_string());
        let (attrs, skipped) = map_claims(&claims, &map);
        assert!(attrs.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].contains("level"));
    }

    #[test]
    fn map_claims_skips_and_names_an_invalid_attribute_key() {
        let claims = serde_json::json!({ "Weird Claim!": "value" });
        let mut map = BTreeMap::new();
        // An uppercase/space-containing mapped key is invalid per
        // `validate_key`'s own short-lowercase-token rule.
        map.insert("Weird Claim!".to_string(), "Not Lowercase".to_string());
        let (attrs, skipped) = map_claims(&claims, &map);
        assert!(attrs.is_empty());
        assert_eq!(skipped.len(), 1);
    }

    #[test]
    fn a_claim_map_needs_one_usable_attribute() {
        let map = |keys: &[&str]| -> BTreeMap<String, String> {
            keys.iter()
                .map(|key| (format!("claim for {key}"), (*key).to_string()))
                .collect()
        };
        assert!(names_a_usable_attribute(&map(&["dept"])));
        assert!(names_a_usable_attribute(&map(&["Not Lowercase", "dept"])));
        // Malformed, and reserved for the token's own identity.
        assert!(!names_a_usable_attribute(&map(&["Not Lowercase", "email"])));
    }

    #[test]
    fn parse_csv_tokens_trims_and_skips_empty() {
        assert_eq!(
            parse_csv_tokens(" mfa , hwk ,, otp "),
            vec!["mfa", "hwk", "otp"]
        );
        assert_eq!(parse_csv_tokens(" , , "), Vec::<String>::new());
    }

    #[test]
    fn check_mfa_disabled_when_neither_amr_nor_acr_configured() {
        let claims = serde_json::json!({ "sub": "u1" });
        assert!(check_mfa(&claims, &[], &[]).is_ok());
    }

    #[test]
    fn check_mfa_enforces_required_amr_case_insensitively() {
        let allowed = vec!["mfa".to_string(), "hwk".to_string()];
        assert_eq!(
            check_mfa(&serde_json::json!({}), &allowed, &[]),
            Err("mfa_required")
        );
        assert_eq!(
            check_mfa(&serde_json::json!({ "amr": "mfa" }), &allowed, &[]),
            Err("mfa_required")
        );
        assert_eq!(
            check_mfa(&serde_json::json!({ "amr": ["pwd"] }), &allowed, &[]),
            Err("mfa_required")
        );
        assert!(check_mfa(&serde_json::json!({ "amr": ["pwd", "MFA"] }), &allowed, &[]).is_ok());
    }

    #[test]
    fn check_mfa_enforces_required_acr_exact_and_combines_with_amr() {
        let context_classes =
            vec!["urn:oasis:names:tc:SAML:2.0:ac:classes:TimeSyncToken".to_string()];
        assert_eq!(
            check_mfa(&serde_json::json!({}), &[], &context_classes),
            Err("mfa_required")
        );
        assert_eq!(
            check_mfa(&serde_json::json!({ "acr": 123 }), &[], &context_classes),
            Err("mfa_required")
        );
        assert_eq!(
            check_mfa(
                &serde_json::json!({ "acr": "wrong" }),
                &[],
                &context_classes
            ),
            Err("mfa_required")
        );
        assert!(
            check_mfa(
                &serde_json::json!({ "acr": "urn:oasis:names:tc:SAML:2.0:ac:classes:TimeSyncToken" }),
                &[],
                &context_classes
            )
            .is_ok()
        );

        let auth_methods = vec!["mfa".to_string()];
        assert_eq!(
            check_mfa(
                &serde_json::json!({ "amr": ["mfa"], "acr": "wrong" }),
                &auth_methods,
                &context_classes
            ),
            Err("mfa_required")
        );
        assert!(
            check_mfa(
                &serde_json::json!({
                    "amr": ["pwd", "mfa"],
                    "acr": "urn:oasis:names:tc:SAML:2.0:ac:classes:TimeSyncToken"
                }),
                &auth_methods,
                &context_classes
            )
            .is_ok()
        );
    }
}
