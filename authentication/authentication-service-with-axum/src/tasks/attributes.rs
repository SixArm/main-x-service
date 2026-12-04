//! `user_attributes` task — the operator surface for **ABAC attribute
//! assignment**.
//!
//! Implements the sourcing-side operator action deferred in the shared
//! [`agents/share/authorization-attributes.md`] §6: assigning a user's
//! `users.attributes` (the string→strings subject-attribute map that is
//! copied into the session at establishment and minted into the PASETO
//! `attrs` claim), plus time-bound `attribute_grants` (`NW-4`, NWS-H3).
//! Until an operator assigns attributes a user has `{}` and is read-only
//! under the default policy; machine peers are given a `svc=true` token
//! by ops.
//!
//! Run with:
//!
//! ```text
//! # show one user's current permanent + active time-bound attributes
//! cargo run -- task user_attributes email:alice@example.com
//! cargo run -- task user_attributes op:show pid:0c4f1e2a-…
//!
//! # set (replace) one permanent key's value list
//! cargo run -- task user_attributes op:set email:alice@example.com key:access values:write
//! cargo run -- task user_attributes op:set email:alice@example.com key:dept   values:cardiology,oncology
//!
//! # issue a time-bound grant (mandatory expires_in/expires_at, approver, reason)
//! cargo run -- task user_attributes op:set email:alice@example.com key:access values:admin expires_in:2h approver:siro@nhs.wales reason:"INC-42 break-glass"
//!
//! # sweep expired time-bound grants and revoke affected sessions
//! cargo run -- task user_attributes op:sweep
//!
//! # grant a machine peer everything
//! cargo run -- task user_attributes op:set email:peer@svc key:svc values:true
//!
//! # remove one key, or clear every attribute (back to read-only)
//! cargo run -- task user_attributes op:unset email:alice@example.com key:dept
//! cargo run -- task user_attributes op:clear email:alice@example.com
//! ```
//!
//! [`agents/share/authorization-attributes.md`]:
//!     ../../../agents/share/authorization-attributes.md

use std::collections::BTreeMap;

use axa::prelude::*;

use crate::models::{
    attribute_grants,
    auth_events::{AttributeAssignmentMeta, Model as AuthEvent},
    sessions, users,
};

/// How the target user is named on the command line: exactly one of
/// `email:<addr>` or `pid:<uuid>`.
enum Selector {
    /// `email:<addr>` — the operator-friendly handle.
    Email(String),
    /// `pid:<uuid>` — the stable public id (handy once an address has
    /// been GDPR-erased to a tombstone).
    Pid(String),
}

/// A parsed attribute-assignment command over one user's attribute map.
///
/// `Show` is read-only; the rest mutate exactly one key (or, for
/// `Clear`, the whole map). Value lists **replace** a key's values —
/// there is no in-place add/remove, so the stored state is always
/// exactly what the last `set` specified (simplest to reason about for
/// an operator).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrCommand {
    /// Print the current attributes and active grants; change nothing.
    Show,
    /// Replace `key`'s permanent value list with `values` (creating the key
    /// if absent). `values` is non-empty (use `Unset` to remove a key).
    Set {
        /// The attribute key (validated by [`validate_key`]).
        key: String,
        /// The replacement value list (each validated by
        /// [`validate_value`]; de-duplicated, order preserved).
        values: Vec<String>,
    },
    /// Grant one time-bound attribute key/value list with mandatory
    /// expiration, `approver`, and `reason` (`NW-4`, NWS-H3).
    Grant {
        /// The attribute key (validated by [`validate_key`]).
        key: String,
        /// The granted value list.
        values: Vec<String>,
        /// Relative duration (`"2h"`, `"30m"`), if supplied.
        expires_in: Option<String>,
        /// Explicit RFC 3339 expiry timestamp, if supplied.
        expires_at: Option<String>,
        /// Approved by whom.
        approver: String,
        /// Why granted (ticket / incident reference).
        reason: String,
    },
    /// Remove `key` permanently and revoke active grants for `key`.
    Unset {
        /// The attribute key to remove.
        key: String,
    },
    /// Remove every permanent attribute and revoke every active grant.
    Clear,
    /// Sweep all overdue `attribute_grants` and revoke affected sessions.
    Sweep,
}

impl AttrCommand {
    /// The short op name for the audit trail (`show` / `set` / `grant` /
    /// `unset` / `clear` / `sweep`).
    #[must_use]
    pub fn op_name(&self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Set { .. } => "set",
            Self::Grant { .. } => "grant",
            Self::Unset { .. } => "unset",
            Self::Clear => "clear",
            Self::Sweep => "sweep",
        }
    }

    /// The attribute key this command changes, for the audit trail
    /// (`Set` / `Grant` / `Unset`); `None` for `Show` / `Clear` / `Sweep`.
    #[must_use]
    pub fn changed_key(&self) -> Option<&str> {
        match self {
            Self::Set { key, .. } | Self::Grant { key, .. } | Self::Unset { key } => Some(key),
            Self::Show | Self::Clear | Self::Sweep => None,
        }
    }
}

/// Split a `values:` argument (`"write,admin"`) into a validated,
/// de-duplicated, order-preserving list. Empty items (from stray commas
/// or trailing separators) are dropped; each surviving item is checked
/// by [`validate_value`].
///
/// # Errors
///
/// Returns a human-readable message if any item fails value validation,
/// or if the list is empty after trimming (use `op:unset` to remove a
/// key rather than setting it to nothing).
pub fn parse_values(raw: &str) -> std::result::Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw.split(',') {
        let value = item.trim();
        if value.is_empty() {
            continue;
        }
        validate_value(value)?;
        let value = value.to_string();
        if !out.contains(&value) {
            out.push(value);
        }
    }
    if out.is_empty() {
        return Err(
            "`values` is empty — provide at least one value, or use `op:unset` to remove a key"
                .to_string(),
        );
    }
    Ok(out)
}

/// Whether `s` is a valid attribute **key**: non-empty, lowercase, first
/// character `a`–`z`, remainder from `[a-z0-9_-]`. Keys are the
/// deployment-defined attribute names (`access`, `dept`, `svc`, …); the
/// design fixes them as "short lowercase strings"
/// (`authorization-attributes.md` §3).
///
/// # Errors
///
/// Returns a message naming the offending key, including the reserved
/// pseudo-attributes `sub` / `email` / `entity`, which resolve from the
/// verified claims / resource and must not be assigned as `attrs`.
pub fn validate_key(key: &str) -> std::result::Result<(), String> {
    if matches!(key, "sub" | "email" | "entity") {
        return Err(format!(
            "`{key}` is a reserved pseudo-attribute (resolved from the token/resource); it cannot be assigned as an attribute"
        ));
    }
    let mut chars = key.chars();
    let valid = match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {
            chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid attribute key `{key}`: use lowercase, starting with a letter, from [a-z0-9_-]"
        ))
    }
}

/// Whether `s` is a valid attribute **value**: non-empty, lowercase,
/// from `[a-z0-9_.-]`. Values are the short lowercase tokens policies
/// match on (`write`, `admin`, `cardiology`, `true`, …).
///
/// # Errors
///
/// Returns a message naming the offending value.
pub fn validate_value(value: &str) -> std::result::Result<(), String> {
    let valid = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid attribute value `{value}`: use lowercase from [a-z0-9_.-]"
        ))
    }
}

/// A per-deployment **attribute vocabulary** — the optional allow-set of
/// attribute **keys** and, per key, the allowed **values**. Configured
/// via `AUTH_ATTRIBUTE_VOCABULARY` (inline JSON) or
/// `AUTH_ATTRIBUTE_VOCABULARY_FILE` (path), e.g.
/// `{ "access": ["read","write","admin"], "dept": ["cardiology","oncology"], "svc": ["true"] }`.
///
/// It exists to catch **typos at assignment time**: without it,
/// `dept=cardiolgy` is a syntactically-valid attribute that silently
/// grants nothing; with it, the assignment is rejected. A key mapping to
/// an **empty** value list allows the key with **any** value. When
/// unconfigured the vocabulary is **unrestricted** — assignment keeps
/// today's behaviour (only the lowercase-token shape check applies).
#[derive(Debug, Clone, Default)]
pub struct AttributeVocabulary {
    /// `None` ⇒ unrestricted; `Some(map)` ⇒ allowed keys → allowed
    /// values (empty list ⇒ any value for that key).
    allowed: Option<BTreeMap<String, Vec<String>>>,
}

impl AttributeVocabulary {
    /// An unrestricted vocabulary (the default when nothing is
    /// configured): every shape-valid key/value is accepted.
    #[must_use]
    pub fn unrestricted() -> Self {
        Self { allowed: None }
    }

    /// Parse a vocabulary from its JSON object form (`{ "<key>":
    /// ["<value>", …], … }`).
    ///
    /// # Errors
    ///
    /// The underlying [`serde_json::Error`] when the document is not a
    /// JSON object of string → string-array.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let map: BTreeMap<String, Vec<String>> = serde_json::from_str(json)?;
        Ok(Self { allowed: Some(map) })
    }

    /// Check that setting `key` to `values` is permitted by the
    /// vocabulary. Unrestricted ⇒ always `Ok`. Otherwise the key must be
    /// listed, and — when that key's allowed-value list is non-empty —
    /// every value must be in it.
    ///
    /// # Errors
    ///
    /// A human-readable message naming the offending key or value and,
    /// for a value, the allowed set.
    pub fn check(&self, key: &str, values: &[String]) -> std::result::Result<(), String> {
        let Some(allowed) = &self.allowed else {
            return Ok(());
        };
        let Some(allowed_values) = allowed.get(key) else {
            return Err(format!(
                "attribute key `{key}` is not in the configured vocabulary (AUTH_ATTRIBUTE_VOCABULARY)"
            ));
        };
        if allowed_values.is_empty() {
            return Ok(()); // key allowed, any value
        }
        for value in values {
            if !allowed_values.contains(value) {
                return Err(format!(
                    "value `{value}` is not allowed for `{key}` (allowed: {})",
                    allowed_values.join(", ")
                ));
            }
        }
        Ok(())
    }
}

/// The process-wide attribute vocabulary, read once from
/// `AUTH_ATTRIBUTE_VOCABULARY` (inline JSON) / `_FILE` (path). Unset or
/// unparsable ⇒ [`AttributeVocabulary::unrestricted`] (warn-logged on a
/// parse error) — assignment always works, matching the policy-load
/// posture. Read once; restart to change.
#[must_use]
pub fn vocabulary() -> &'static AttributeVocabulary {
    use std::sync::OnceLock;
    static VOCAB: OnceLock<AttributeVocabulary> = OnceLock::new();
    VOCAB.get_or_init(|| {
        let source = std::env::var("AUTH_ATTRIBUTE_VOCABULARY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                let path = std::env::var("AUTH_ATTRIBUTE_VOCABULARY_FILE")
                    .ok()
                    .filter(|v| !v.trim().is_empty())?;
                std::fs::read_to_string(path.trim()).ok()
            });
        match source {
            Some(json) => AttributeVocabulary::from_json(&json).unwrap_or_else(|error| {
                tracing::warn!(%error, "AUTH_ATTRIBUTE_VOCABULARY invalid; no vocabulary restriction applied");
                AttributeVocabulary::unrestricted()
            }),
            None => AttributeVocabulary::unrestricted(),
        }
    })
}

/// Apply a parsed [`AttrCommand`] to a permanent attribute map, returning
/// the new map. Time-bound `Grant` and `Sweep` operate on `attribute_grants`
/// and leave the permanent map unchanged.
#[must_use]
pub fn apply(
    mut attrs: BTreeMap<String, Vec<String>>,
    command: &AttrCommand,
) -> BTreeMap<String, Vec<String>> {
    match command {
        AttrCommand::Show | AttrCommand::Grant { .. } | AttrCommand::Sweep => {}
        AttrCommand::Set { key, values } => {
            attrs.insert(key.clone(), values.clone());
        }
        AttrCommand::Unset { key } => {
            attrs.remove(key);
        }
        AttrCommand::Clear => attrs.clear(),
    }
    attrs
}

/// Parse CLI arguments into an [`AttrCommand`], supporting optional
/// time-bound grant flags (`expires_in`, `expires_at`, `approver`, `reason`)
/// and `op:sweep`.
///
/// # Errors
///
/// Returns a human-readable message on an unknown `op`, invalid/missing key
/// or values, or a time-bound grant missing `approver`/`reason`.
fn parse_command_with_grant(
    op: &str,
    key: Option<&str>,
    values: Option<&str>,
    expires_in: Option<&str>,
    expires_at: Option<&str>,
    approver: Option<&str>,
    reason: Option<&str>,
) -> std::result::Result<AttrCommand, String> {
    match op {
        "show" => Ok(AttrCommand::Show),
        "clear" => Ok(AttrCommand::Clear),
        "sweep" => Ok(AttrCommand::Sweep),
        "set" => {
            let key = key.ok_or("`op:set` requires `key:<name>`")?;
            validate_key(key)?;
            let values = values.ok_or("`op:set` requires `values:<v1,v2,…>`")?;
            let parsed_values = parse_values(values)?;
            let has_expiry = expires_in.is_some_and(|s| !s.trim().is_empty())
                || expires_at.is_some_and(|s| !s.trim().is_empty());
            if has_expiry {
                let approver = attribute_grants::validate_approver(
                    approver.ok_or("time-bound grant requires `approver:<who>`")?,
                )?;
                let reason = attribute_grants::validate_reason(
                    reason.ok_or("time-bound grant requires `reason:<why>`")?,
                )?;
                Ok(AttrCommand::Grant {
                    key: key.to_string(),
                    values: parsed_values,
                    expires_in: expires_in.map(str::to_string),
                    expires_at: expires_at.map(str::to_string),
                    approver,
                    reason,
                })
            } else {
                Ok(AttrCommand::Set {
                    key: key.to_string(),
                    values: parsed_values,
                })
            }
        }
        "unset" => {
            let key = key.ok_or("`op:unset` requires `key:<name>`")?;
            validate_key(key)?;
            Ok(AttrCommand::Unset {
                key: key.to_string(),
            })
        }
        other => Err(format!(
            "unknown op `{other}`: expected one of show | set | unset | clear | sweep"
        )),
    }
}

/// Legacy signature preserved for DB-free unit tests without expiry flags.
#[cfg(test)]
fn parse_command(
    op: &str,
    key: Option<&str>,
    values: Option<&str>,
) -> std::result::Result<AttrCommand, String> {
    parse_command_with_grant(op, key, values, None, None, None, None)
}

/// Render an attribute map as stable, human-readable lines
/// (`key = v1, v2`), one per key, sorted (the `BTreeMap` order); or
/// `(none)` when empty. Used in the task's before/after report.
fn render(attrs: &BTreeMap<String, Vec<String>>) -> String {
    if attrs.is_empty() {
        return "(none — read-only under the default policy)".to_string();
    }
    attrs
        .iter()
        .map(|(key, values)| format!("  {key} = {}", values.join(", ")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Render active time-bound grants for `op:show`.
fn render_grants(grants: &[attribute_grants::Model]) -> String {
    if grants.is_empty() {
        return "  (none)".to_string();
    }
    grants
        .iter()
        .map(|g| {
            format!(
                "  #{} {} = {} (expires {} approver={:?} reason={:?})",
                g.id,
                g.attr_key,
                g.values().join(", "),
                g.expires_at.to_rfc3339(),
                g.approver,
                g.reason
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `user_attributes` CLI task: assign / inspect a user's ABAC
/// subject attributes and time-bound grants. See the module docs for usage.
pub struct UserAttributes;

#[async_trait]
impl Task for UserAttributes {
    /// Task metadata (name + one-line description) for the axa CLI listing.
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "user_attributes".to_string(),
            detail: "Assign or inspect a user's ABAC subject attributes and time-bound grants. Args: (email:<addr>|pid:<uuid>) [op:show|set|unset|clear|sweep] [key:<name>] [values:<v1,v2,…>] [expires_in:<dur>|expires_at:<rfc3339>] [approver:<who>] [reason:<why>].".to_string(),
        }
    }

    /// Resolve the target user, parse the command, apply it (persisting
    /// on a mutation), and print a before/after report.
    ///
    /// # Errors
    ///
    /// Returns an error for bad / conflicting arguments, an unknown user,
    /// or a database failure.
    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let op = vars.cli.get("op").map_or("show", String::as_str);
        let command = parse_command_with_grant(
            op,
            vars.cli.get("key").map(String::as_str),
            vars.cli.get("values").map(String::as_str),
            vars.cli.get("expires_in").map(String::as_str),
            vars.cli.get("expires_at").map(String::as_str),
            vars.cli.get("approver").map(String::as_str),
            vars.cli.get("reason").map(String::as_str),
        )
        .map_err(|e| Error::string(&e))?;

        if matches!(command, AttrCommand::Sweep) {
            let expired = crate::compliance::attribute_grant_expiry::sweep_expired(&ctx.db)
                .await
                .map_err(|e| Error::string(&e.to_string()))?;
            println!("expired {expired} attribute grant(s)");
            return Ok(());
        }

        let selector = parse_selector(vars).map_err(|e| Error::string(&e))?;
        let user = find_target(&ctx.db, &selector).await?;
        let before_base = user.attrs();
        let (before_effective, _, before_grants) =
            attribute_grants::Model::effective_attrs_for_user(&ctx.db, &user).await?;

        if matches!(command, AttrCommand::Show) {
            println!("user {} <{}>", user.pid, user.email);
            println!("permanent attributes:\n{}", render(&before_base));
            println!(
                "active time-bound grants:\n{}",
                render_grants(&before_grants)
            );
            println!("effective attributes:\n{}", render(&before_effective));
            return Ok(());
        }

        let optional_approver = vars
            .cli
            .get("approver")
            .map(|v| attribute_grants::validate_approver(v))
            .transpose()
            .map_err(|e| Error::string(&e))?;
        let optional_reason = vars
            .cli
            .get("reason")
            .map(|v| attribute_grants::validate_reason(v))
            .transpose()
            .map_err(|e| Error::string(&e))?;

        if let AttrCommand::Grant {
            key,
            values,
            expires_in,
            expires_at,
            approver,
            reason,
        } = &command
        {
            return execute_grant(
                ctx,
                &user,
                &before_effective,
                key,
                values,
                expires_in.as_deref(),
                expires_at.as_deref(),
                approver,
                reason,
            )
            .await;
        }

        execute_permanent_mutation(
            ctx,
            user,
            &command,
            &before_base,
            &before_effective,
            optional_approver.as_deref(),
            optional_reason.as_deref(),
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_grant(
    ctx: &AppContext,
    user: &users::Model,
    before_effective: &BTreeMap<String, Vec<String>>,
    key: &str,
    values: &[String],
    expires_in: Option<&str>,
    expires_at: Option<&str>,
    approver: &str,
    reason: &str,
) -> Result<()> {
    vocabulary()
        .check(key, values)
        .map_err(|e| Error::string(&e))?;
    let max_ttl = attribute_grants::max_grant_ttl_from_env().map_err(|e| Error::string(&e))?;
    let resolved_expiry = attribute_grants::resolve_expiry(
        chrono::Local::now().fixed_offset(),
        expires_in,
        expires_at,
        max_ttl,
    )
    .map_err(|e| Error::string(&e))?;

    let grant = attribute_grants::Model::create(
        &ctx.db,
        user.pid,
        key,
        values,
        resolved_expiry,
        approver,
        reason,
        "cli",
    )
    .await?;
    sessions::Model::revoke_all_for_user(&ctx.db, user.pid).await?;
    let meta = AttributeAssignmentMeta {
        approver: Some(approver),
        reason: Some(reason),
        expires_at: Some(resolved_expiry),
    };
    AuthEvent::record_attribute_assignment_with_meta_best_effort(
        &ctx.db,
        Some(&user.email),
        user.pid,
        "grant",
        Some(key),
        "cli",
        &meta,
        None,
    )
    .await;
    let (after_effective, _, _) =
        attribute_grants::Model::effective_attrs_for_user(&ctx.db, user).await?;
    tracing::info!(
        user_pid = %user.pid,
        grant_id = grant.id,
        key = %key,
        expires_at = %resolved_expiry,
        "operator granted time-bound ABAC attribute"
    );
    println!("user {} <{}>", user.pid, user.email);
    println!(
        "grant #{} expires {}",
        grant.id,
        resolved_expiry.to_rfc3339()
    );
    println!("before effective:\n{}", render(before_effective));
    println!("after effective:\n{}", render(&after_effective));
    Ok(())
}

async fn execute_permanent_mutation(
    ctx: &AppContext,
    user: users::Model,
    command: &AttrCommand,
    before_base: &BTreeMap<String, Vec<String>>,
    before_effective: &BTreeMap<String, Vec<String>>,
    approver: Option<&str>,
    reason: Option<&str>,
) -> Result<()> {
    if let AttrCommand::Set { key, values } = command {
        let require_expiry =
            attribute_grants::require_expiry_from_env().map_err(|e| Error::string(&e))?;
        if require_expiry && key == "access" && values.iter().any(|v| v == "admin") {
            return Err(Error::string(
                "standing access=admin assignments are disabled (AUTH_ADMIN_REQUIRE_EXPIRY=true); pass expires_in:<dur> approver:<who> reason:<why>",
            ));
        }
        vocabulary()
            .check(key, values)
            .map_err(|e| Error::string(&e))?;
    }

    let pid = user.pid;
    let email = user.email.clone();
    let after_base = apply(before_base.clone(), command);
    let updated = user
        .set_attributes(&ctx.db, users::attributes_to_value(&after_base))
        .await?;
    let grants_revoked = match command {
        AttrCommand::Unset { key } => {
            !attribute_grants::Model::revoke_key_for_user(&ctx.db, pid, key)
                .await?
                .is_empty()
        }
        AttrCommand::Clear => !attribute_grants::Model::revoke_all_for_user(&ctx.db, pid)
            .await?
            .is_empty(),
        _ => false,
    };
    if *before_base != after_base || grants_revoked {
        sessions::Model::revoke_all_for_user(&ctx.db, pid).await?;
    }

    let meta = AttributeAssignmentMeta {
        approver,
        reason,
        expires_at: None,
    };
    AuthEvent::record_attribute_assignment_with_meta_best_effort(
        &ctx.db,
        Some(&email),
        pid,
        command.op_name(),
        command.changed_key(),
        "cli",
        &meta,
        None,
    )
    .await;
    let (after_effective, _, _) =
        attribute_grants::Model::effective_attrs_for_user(&ctx.db, &updated).await?;
    tracing::info!(user_pid = %pid, op = command.op_name(), "operator updated user ABAC attributes");
    println!("user {pid} <{email}>");
    println!("before:\n{}", render(before_effective));
    println!("after:\n{}", render(&after_effective));
    Ok(())
}

/// Parse the target [`Selector`] from the CLI args: exactly one of
/// `email:` or `pid:` must be present.
fn parse_selector(vars: &task::Vars) -> std::result::Result<Selector, String> {
    match (vars.cli.get("email"), vars.cli.get("pid")) {
        (Some(_), Some(_)) => {
            Err("provide exactly one of `email:<addr>` or `pid:<uuid>`, not both".to_string())
        }
        (Some(email), None) => Ok(Selector::Email(email.clone())),
        (None, Some(pid)) => Ok(Selector::Pid(pid.clone())),
        (None, None) => {
            Err("provide the target user as `email:<addr>` or `pid:<uuid>`".to_string())
        }
    }
}

/// Look up the target user by the [`Selector`], mapping a not-found into
/// a clear operator-facing message.
async fn find_target(db: &sqlx::PgPool, selector: &Selector) -> Result<users::Model> {
    let found = match selector {
        Selector::Email(email) => users::Model::find_by_email(db, email).await,
        Selector::Pid(pid) => users::Model::find_by_pid(db, pid).await,
    };
    found.map_err(|_| {
        let who = match selector {
            Selector::Email(email) => format!("email `{email}`"),
            Selector::Pid(pid) => format!("pid `{pid}`"),
        };
        Error::string(&format!("no user found for {who}"))
    })
}

#[cfg(test)]
mod tests {
    use super::{AttrCommand, apply, parse_command, parse_values, validate_key, validate_value};
    use std::collections::BTreeMap;

    fn map(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(k, vs)| {
                (
                    (*k).to_string(),
                    vs.iter().map(|v| (*v).to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn parse_values_splits_trims_and_dedups_preserving_order() {
        assert_eq!(
            parse_values(" write , admin ,write").unwrap(),
            vec!["write".to_string(), "admin".to_string()]
        );
        assert_eq!(
            parse_values("cardiology").unwrap(),
            vec!["cardiology".to_string()]
        );
    }

    fn vals(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn attribute_vocabulary_enforces_keys_and_values() {
        let vocab = super::AttributeVocabulary::from_json(
            r#"{ "access": ["read", "write", "admin"], "dept": ["cardiology", "oncology"], "svc": [] }"#,
        )
        .expect("vocabulary parses");

        // Known key + allowed value ⇒ ok.
        assert!(vocab.check("access", &vals(&["write"])).is_ok());
        assert!(vocab.check("dept", &vals(&["cardiology"])).is_ok());
        // `svc` maps to an empty list ⇒ any value allowed.
        assert!(vocab.check("svc", &vals(&["true"])).is_ok());

        // Unknown key ⇒ rejected (the typo-catching case).
        assert!(vocab.check("departmnt", &vals(&["cardiology"])).is_err());
        // Known key, disallowed value ⇒ rejected (`dept=cardiolgy`).
        assert!(vocab.check("dept", &vals(&["cardiolgy"])).is_err());
        // One bad value among good ones still rejects.
        assert!(
            vocab
                .check("access", &vals(&["write", "superuser"]))
                .is_err()
        );
    }

    #[test]
    fn unrestricted_vocabulary_allows_anything() {
        let vocab = super::AttributeVocabulary::unrestricted();
        assert!(vocab.check("anything", &vals(&["at", "all"])).is_ok());
        assert!(vocab.check("access", &vals(&["write"])).is_ok());
    }

    #[test]
    fn parse_values_rejects_empty_and_invalid() {
        assert!(parse_values("").is_err());
        assert!(parse_values("  , ,").is_err());
        assert!(parse_values("Write").is_err()); // uppercase
        assert!(parse_values("a b").is_err()); // space
    }

    #[test]
    fn validate_key_accepts_lowercase_and_rejects_reserved_and_bad() {
        assert!(validate_key("access").is_ok());
        assert!(validate_key("dept_2").is_ok());
        assert!(validate_key("svc").is_ok());
        // Reserved pseudo-attributes cannot be assigned.
        for reserved in ["sub", "email", "entity"] {
            assert!(
                validate_key(reserved).is_err(),
                "{reserved} must be rejected"
            );
        }
        // Shape violations.
        assert!(validate_key("Access").is_err()); // uppercase
        assert!(validate_key("1abc").is_err()); // leading digit
        assert!(validate_key("").is_err());
        assert!(validate_key("a.b").is_err()); // dot not allowed in keys
    }

    #[test]
    fn validate_value_charset() {
        assert!(validate_value("write").is_ok());
        assert!(validate_value("true").is_ok());
        assert!(validate_value("purpose.care").is_ok());
        assert!(validate_value("Write").is_err());
        assert!(validate_value("").is_err());
        assert!(validate_value("a b").is_err());
    }

    #[test]
    fn parse_command_defaults_and_shapes() {
        assert_eq!(
            parse_command("show", None, None).unwrap(),
            AttrCommand::Show
        );
        assert_eq!(
            parse_command("clear", None, None).unwrap(),
            AttrCommand::Clear
        );
        assert_eq!(
            parse_command("set", Some("access"), Some("write,admin")).unwrap(),
            AttrCommand::Set {
                key: "access".to_string(),
                values: vec!["write".to_string(), "admin".to_string()],
            }
        );
        assert_eq!(
            parse_command("unset", Some("dept"), None).unwrap(),
            AttrCommand::Unset {
                key: "dept".to_string(),
            }
        );
    }

    #[test]
    fn parse_command_reports_missing_and_unknown() {
        assert!(parse_command("set", None, Some("write")).is_err()); // no key
        assert!(parse_command("set", Some("access"), None).is_err()); // no values
        assert!(parse_command("unset", None, None).is_err()); // no key
        assert!(parse_command("frob", None, None).is_err()); // unknown op
        assert!(parse_command("set", Some("email"), Some("x")).is_err()); // reserved key
    }

    #[test]
    fn parse_command_with_grant_parses_grant_and_sweep_and_requires_approver_reason() {
        assert_eq!(
            super::parse_command_with_grant("sweep", None, None, None, None, None, None).unwrap(),
            AttrCommand::Sweep
        );
        assert_eq!(
            super::parse_command_with_grant(
                "set",
                Some("access"),
                Some("admin"),
                Some("2h"),
                None,
                Some("siro@nhs.wales"),
                Some("INC-42")
            )
            .unwrap(),
            AttrCommand::Grant {
                key: "access".to_string(),
                values: vec!["admin".to_string()],
                expires_in: Some("2h".to_string()),
                expires_at: None,
                approver: "siro@nhs.wales".to_string(),
                reason: "INC-42".to_string(),
            }
        );
        assert!(
            super::parse_command_with_grant(
                "set",
                Some("access"),
                Some("admin"),
                Some("2h"),
                None,
                None,
                Some("INC-42")
            )
            .is_err()
        );
        assert!(
            super::parse_command_with_grant(
                "set",
                Some("access"),
                Some("admin"),
                Some("2h"),
                None,
                Some("siro@nhs.wales"),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn apply_set_replaces_unset_removes_clear_empties_show_is_noop() {
        let base = map(&[("access", &["write"]), ("dept", &["cardiology"])]);

        // Show leaves the map untouched.
        assert_eq!(apply(base.clone(), &AttrCommand::Show), base);

        // Set replaces one key's whole value list, leaving others alone.
        let set = apply(
            base.clone(),
            &AttrCommand::Set {
                key: "access".to_string(),
                values: vec!["admin".to_string()],
            },
        );
        assert_eq!(set["access"], vec!["admin"]);
        assert_eq!(set["dept"], vec!["cardiology"]);

        // Set can also insert a brand-new key.
        let added = apply(
            base.clone(),
            &AttrCommand::Set {
                key: "svc".to_string(),
                values: vec!["true".to_string()],
            },
        );
        assert_eq!(added["svc"], vec!["true"]);
        assert_eq!(added.len(), 3);

        // Unset removes one key; unsetting an absent key is a no-op.
        let unset = apply(
            base.clone(),
            &AttrCommand::Unset {
                key: "dept".to_string(),
            },
        );
        assert!(!unset.contains_key("dept"));
        assert!(unset.contains_key("access"));
        assert_eq!(
            apply(
                base.clone(),
                &AttrCommand::Unset {
                    key: "missing".to_string()
                }
            ),
            base
        );

        // Clear empties the map.
        assert!(apply(base, &AttrCommand::Clear).is_empty());
    }
}
