//! `retention_sweep` task — dry-run or apply configured record & audit retention (`NW-13`).
//!
//! ```text
//! # dry-run report (default; modifies nothing)
//! cargo run -- task retention_sweep
//! cargo run -- task retention_sweep op:report limit:500
//!
//! # apply configured retention rules (`WORKER_RETENTION_*`, `WORKER_AUDIT_RETENTION_DAYS`)
//! cargo run -- task retention_sweep op:apply
//! ```

use axa::prelude::*;

use crate::compliance::retention::{self, DEFAULT_BATCH_SIZE, RetentionPolicy};
use crate::config::Config;
use crate::search::SearchEngine;

/// Parse `(apply, batch_size)` from CLI `op:` / `limit:` arguments.
///
/// # Errors
///
/// When `op:` is not `report`/`dry-run`/`apply` or `limit:` is not a positive integer.
pub fn parse_args(
    vars: &std::collections::BTreeMap<String, String>,
) -> std::result::Result<(bool, Option<u64>), String> {
    let apply = match vars.get("op").map_or("report", String::as_str) {
        "report" | "dry-run" | "dry_run" | "check" | "plan" => false,
        "apply" | "run" => true,
        other => return Err(format!("unknown op:{other} — expected report or apply")),
    };
    let limit = match vars.get("limit") {
        None => None,
        Some(s) => match s.parse::<u64>() {
            Ok(v) if v > 0 => Some(v),
            _ => {
                return Err(format!(
                    "limit:{s} must be a positive integer (default {DEFAULT_BATCH_SIZE})"
                ));
            }
        },
    };
    Ok((apply, limit))
}

fn override_batch(mut policy: RetentionPolicy, limit: Option<u64>) -> RetentionPolicy {
    if let Some(batch_size) = limit {
        policy.batch_size = batch_size;
    }
    policy
}

/// The `retention_sweep` CLI task.
pub struct RetentionSweep;

#[async_trait]
impl Task for RetentionSweep {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "retention_sweep".to_string(),
            detail: "Report or apply controller-configured record & audit retention (NW-13)"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let (apply, limit) = parse_args(&vars.cli).map_err(|e| Error::string(&e))?;
        let policy = override_batch(
            retention::policy_from_env().map_err(|e| Error::string(&e))?,
            limit,
        );
        // Applying removes each purged record from this node's search index,
        // so run with the server's `SEARCH_INDEX_PATH`. A report opens nothing.
        let search = if apply {
            let config = Config::from_env().map_err(|e| Error::string(&e.to_string()))?;
            let engine = SearchEngine::new(&config.search.index_path)
                .map_err(|e| Error::string(&e.to_string()))?;
            Some(std::sync::Arc::new(engine))
        } else {
            None
        };
        let report = retention::sweep(&ctx.db, search.as_ref(), None, &policy, !apply)
            .await
            .map_err(|e| Error::string(&e.to_string()))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| Error::string(&e.to_string()))?
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::parse_args;

    fn vars(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn defaults_to_dry_run_report() {
        assert_eq!(parse_args(&vars(&[])), Ok((false, None)));
        assert_eq!(parse_args(&vars(&[("op", "dry-run")])), Ok((false, None)));
        assert_eq!(
            parse_args(&vars(&[("op", "apply"), ("limit", "50")])),
            Ok((true, Some(50)))
        );
        assert!(parse_args(&vars(&[("op", "destroy")])).is_err());
        assert!(parse_args(&vars(&[("limit", "0")])).is_err());
    }
}
