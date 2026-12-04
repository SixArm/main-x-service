//! `bulk_artifact_sweep` CLI task — physically remove expired bulk export artifacts (`SEC-B4`).

use axa::prelude::*;

use crate::bulk::sweep::{self, SweepOutcome};

/// Default candidate limit per sweep pass.
pub const DEFAULT_LIMIT: u64 = 10_000;

/// Parsed operator command for `bulk_artifact_sweep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SweepCommand {
    /// `false` (default / `op:report`) prints counts without deleting; `true` (`op:apply`) deletes.
    pub apply: bool,
    /// Maximum jobs inspected this pass.
    pub limit: u64,
}

/// Parse `key:value` CLI task variables (`op:report|apply`, `limit:<n>`).
///
/// # Errors
///
/// Returns an error if `op:` or `limit:` has an invalid value.
pub fn parse(vars: &std::collections::BTreeMap<String, String>) -> Result<SweepCommand, String> {
    let apply = match vars.get("op").map_or("report", String::as_str) {
        "report" | "dry_run" | "dry-run" => false,
        "apply" => true,
        other => return Err(format!("unknown op:{other} — expected report or apply")),
    };
    let limit = match vars.get("limit") {
        None => DEFAULT_LIMIT,
        Some(s) => s
            .parse::<u64>()
            .map_err(|_| format!("limit:{s} is not a non-negative integer"))?,
    };
    Ok(SweepCommand { apply, limit })
}

/// Registered axa CLI task (`worker-service task bulk_artifact_sweep`).
pub struct BulkArtifactSweep;

#[async_trait]
impl Task for BulkArtifactSweep {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "bulk_artifact_sweep".to_string(),
            detail: "Physically delete artifacts of expired bulk export jobs (SEC-B4)".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let command = parse(&vars.cli).map_err(|e| Error::string(&e))?;
        if !command.apply {
            let candidates = crate::db::bulk_jobs::list_artifact_sweep_candidates(
                &ctx.db,
                time::OffsetDateTime::now_utc(),
                command.limit,
            )
            .await
            .map_err(|e| Error::string(&e.to_string()))?;
            println!(
                "bulk_artifact_sweep (dry-run): {} expired job(s) qualify",
                candidates.len()
            );
            return Ok(());
        }
        let store = crate::bulk::store::from_env().map_err(|e| Error::string(&e.to_string()))?;
        let SweepOutcome {
            jobs_examined,
            jobs_swept,
            jobs_failed,
        } = sweep::sweep(&ctx.db, store.as_ref(), command.limit)
            .await
            .map_err(|e| Error::string(&e.to_string()))?;
        println!(
            "bulk_artifact_sweep: examined={jobs_examined} swept={jobs_swept} failed={jobs_failed}"
        );
        Ok(())
    }
}
