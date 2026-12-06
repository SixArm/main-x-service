//! Durable per-replica search catch-up and freshness lag tracking.
//!
//! Each `worker-service` replica maintains its own node-local Tantivy
//! directory (`SEARCH_INDEX_PATH`). Inline write handlers keep the writing
//! replica fresh on a best-effort basis, while [`SearchSynchronizer`](crate::search_sync::SearchSynchronizer)
//! tails PostgreSQL `workers` changes in `(change_xid, id)` order using a
//! persisted per-replica watermark (`.search_sync_watermark.json`).
//!
//! `change_xid` is the writing transaction's id. A pass notes which
//! transactions had finished when it began, and the watermark never moves
//! past that point, so a change that commits late is still read. Rows above
//! it are re-read by later passes and skipped if already applied
//! (`tasks.md` AUD-C4, AUD-G9).
//!
//! Search catch-up publishes lag and failure gauges/counters to
//! [`crate::metrics::METRICS`] so operators can observe incomplete or
//! degraded search state.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

use crate::Result;
use crate::config::SearchConfig;
use crate::db::WorkerRepository;
use crate::db::repositories::{
    SearchSnapshot, restamp_foreign_search_changes, search_changes_after, search_lag_snapshot,
    search_snapshot,
};
use crate::metrics::METRICS;
use crate::models::Worker;
use crate::search::SearchEngine;

/// Filename inside `SEARCH_INDEX_PATH` storing the committed sync cursor.
pub const WATERMARK_FILENAME: &str = ".search_sync_watermark.json";

/// Documented per-replica search convergence SLA under normal operation.
pub const DEFAULT_FRESHNESS_TARGET: Duration = Duration::from_secs(5);

/// Persisted `(change_xid, id)` cursor: every change at or before it is in
/// this replica's Tantivy index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SearchWatermark {
    /// Writing transaction id.
    pub xid: i64,
    /// Tie-breaking worker UUID for rows written by one transaction.
    pub id: Uuid,
}

/// Configuration for [`SearchSynchronizer`].
#[derive(Debug, Clone)]
pub struct SearchSyncConfig {
    /// Filesystem directory holding the replica's Tantivy index and watermark.
    pub index_path: PathBuf,
    /// Interval between catch-up polling passes.
    pub poll_interval: Duration,
    /// Maximum rows fetched per page.
    pub batch_size: u64,
}

/// Summary of one catch-up pass or drain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Total rows read from PostgreSQL, already-applied ones included.
    pub fetched: usize,
    /// Active documents upserted into the search index.
    pub upserted: usize,
    /// Documents removed from the search index.
    pub deleted: usize,
}

/// Lag report emitted by [`SearchSynchronizer::refresh_lag_metrics`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LagReport {
    /// Age in seconds of the oldest change not yet applied.
    pub lag_seconds: f64,
    /// Rows changed and not yet applied by this replica.
    pub pending_records: i64,
}

/// Abstraction over a writable local search index so catch-up failure paths
/// can be deterministically tested alongside [`SearchEngine`].
pub trait SearchIndexSink: Send + Sync + 'static {
    /// Atomically apply a batch of record upserts and deleted worker IDs.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if updating or reloading the index fails.
    fn apply_changes(&self, upserts: &[Worker], deletes: &[String]) -> Result<()>;
}

impl SearchIndexSink for Arc<SearchEngine> {
    fn apply_changes(&self, upserts: &[Worker], deletes: &[String]) -> Result<()> {
        SearchEngine::apply_changes(self, upserts, deletes)
    }
}

/// Full path to a replica's persisted watermark file inside `index_path`.
#[must_use]
pub fn watermark_path(index_path: &Path) -> PathBuf {
    index_path.join(WATERMARK_FILENAME)
}

/// Load the persisted watermark from `index_path`, returning `None` when
/// absent or corrupt so a replica cleanly catches up from PostgreSQL.
#[must_use]
pub fn load_watermark(index_path: &Path) -> Option<SearchWatermark> {
    let path = watermark_path(index_path);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "Failed to read search watermark");
            return None;
        }
    };
    match serde_json::from_str::<SearchWatermark>(&raw) {
        Ok(wm) => Some(wm),
        Err(err) => {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "Ignoring unreadable search watermark; replica will rebuild from Postgres"
            );
            None
        }
    }
}

/// Persist `watermark` atomically using a temporary file and rename inside `index_path`.
///
/// # Errors
///
/// Returns [`crate::Error::Search`] if the directory cannot be created,
/// serialized, written, or renamed into place.
pub fn save_watermark(index_path: &Path, watermark: SearchWatermark) -> Result<()> {
    std::fs::create_dir_all(index_path)
        .map_err(|e| crate::Error::Search(format!("Failed to create watermark dir: {e}")))?;
    let path = watermark_path(index_path);
    let tmp_path = index_path.join(format!("{WATERMARK_FILENAME}.tmp"));
    let payload = serde_json::to_vec(&watermark)
        .map_err(|e| crate::Error::Search(format!("Failed to serialize watermark: {e}")))?;
    std::fs::write(&tmp_path, payload)
        .map_err(|e| crate::Error::Search(format!("Failed to write temp watermark: {e}")))?;
    std::fs::rename(&tmp_path, &path)
        .map_err(|e| crate::Error::Search(format!("Failed to commit watermark file: {e}")))?;
    Ok(())
}

/// Per-replica catch-up synchronizer reading PostgreSQL `workers` changes
/// and updating a local [`SearchIndexSink`].
pub struct SearchSynchronizer<S: SearchIndexSink> {
    db: PgPool,
    repo: Arc<dyn WorkerRepository>,
    sink: Arc<S>,
    config: SearchSyncConfig,
    watermark: Option<SearchWatermark>,
    /// Versions applied at or above the watermark, which later passes re-read.
    applied: HashMap<Uuid, i64>,
}

impl<S: SearchIndexSink> SearchSynchronizer<S> {
    /// Construct a synchronizer and load any persisted watermark from `config.index_path`.
    #[must_use]
    pub fn new(
        db: PgPool,
        repo: Arc<dyn WorkerRepository>,
        sink: S,
        config: SearchSyncConfig,
    ) -> Self {
        let watermark = load_watermark(&config.index_path);
        Self {
            db,
            repo,
            sink: Arc::new(sink),
            config,
            watermark,
            applied: HashMap::new(),
        }
    }

    /// Return the currently committed watermark for this replica, if any.
    #[must_use]
    pub fn watermark(&self) -> Option<SearchWatermark> {
        self.watermark
    }

    /// Fetch and apply one page of PostgreSQL changes after the committed
    /// watermark.
    ///
    /// If writing to the index sink fails, `METRICS.worker_search_index_failures_total`
    /// is incremented, lag metrics are refreshed, and the committed watermark is
    /// left unchanged so a retry or restart recovers cleanly.
    ///
    /// # Errors
    ///
    /// Returns an error if PostgreSQL queries, record hydration, sink indexing,
    /// or watermark persistence fail.
    pub async fn sync_once(&mut self) -> Result<SyncOutcome> {
        let (snapshot, start) = self.begin_pass().await?;
        let (outcome, _) = self.sync_page(snapshot, start).await?;
        let _ = self.refresh_lag_metrics().await;
        Ok(outcome)
    }

    /// Apply every page of changes visible when the pass began. The watermark
    /// is saved after each page, so a restart resumes part of the way through.
    ///
    /// # Errors
    ///
    /// As [`Self::sync_once`].
    pub async fn sync_until_caught_up(&mut self) -> Result<SyncOutcome> {
        let (snapshot, mut cursor) = self.begin_pass().await?;
        let mut total = SyncOutcome::default();
        loop {
            let (step, next) = self.sync_page(snapshot, cursor).await?;
            total.fetched += step.fetched;
            total.upserted += step.upserted;
            total.deleted += step.deleted;
            let Some(next) = next else { break };
            cursor = next;
        }
        let _ = self.refresh_lag_metrics().await;
        Ok(total)
    }

    /// The transaction bounds of a new pass and where it starts reading.
    async fn begin_pass(&mut self) -> Result<(SearchSnapshot, SearchWatermark)> {
        let restamped = restamp_foreign_search_changes(&self.db).await?;
        if restamped > 0 {
            tracing::warn!(
                restamped,
                "re-stamped search changes from a restored database"
            );
        }
        let snapshot = search_snapshot(&self.db).await?;
        // A watermark ahead of the database belongs to another database
        // history (a restore or a new cluster): read everything again.
        if self.watermark.is_some_and(|wm| wm.xid > snapshot.xmin) {
            tracing::warn!("search watermark is ahead of the database; rebuilding");
            self.watermark = None;
            self.applied.clear();
        }
        let start = self.watermark.unwrap_or(SearchWatermark {
            xid: 0,
            id: Uuid::nil(),
        });
        Ok((snapshot, start))
    }

    /// Apply the page after `cursor`; returns where the next page starts, or
    /// `None` when this was the last.
    async fn sync_page(
        &mut self,
        snapshot: SearchSnapshot,
        cursor: SearchWatermark,
    ) -> Result<(SyncOutcome, Option<SearchWatermark>)> {
        let rows = search_changes_after(
            &self.db,
            (cursor.xid, cursor.id),
            snapshot.xmax,
            self.config.batch_size,
        )
        .await?;

        let mut upserts = Vec::new();
        let mut deletes = Vec::new();
        for row in &rows {
            if self.applied.get(&row.id) == Some(&row.change_xid) {
                continue;
            }
            // Inactive records stay searchable, as the write handlers index them.
            if row.deleted_at.is_none() {
                if let Some(worker) = self.repo.get_by_id(&row.id).await? {
                    upserts.push(worker);
                } else {
                    deletes.push(row.id.to_string());
                }
            } else {
                deletes.push(row.id.to_string());
            }
        }

        let (indexed_count, removed_count) = (upserts.len(), deletes.len());
        if !upserts.is_empty() || !deletes.is_empty() {
            // Tantivy writes block, so they run off the async runtime: on it
            // they can hold up unrelated tasks, the one returning a database
            // connection to the pool included.
            let sink = Arc::clone(&self.sink);
            let written =
                tokio::task::spawn_blocking(move || sink.apply_changes(&upserts, &deletes))
                    .await
                    .unwrap_or_else(|join| {
                        Err(crate::Error::Search(format!("search index task: {join}")))
                    });
            if let Err(err) = written {
                METRICS.worker_search_index_failures_total.inc();
                let _ = self.refresh_lag_metrics().await;
                return Err(err);
            }
            METRICS.worker_search_sync_batches_total.inc();
        }
        for row in &rows {
            self.applied.insert(row.id, row.change_xid);
        }

        let last = rows.last().map(|row| SearchWatermark {
            xid: row.change_xid,
            id: row.id,
        });
        let full = u64::try_from(rows.len()).is_ok_and(|n| n >= self.config.batch_size);
        let next = if full { last } else { None };
        // Never past the oldest transaction still running when the pass began.
        let settled = SearchWatermark {
            xid: snapshot.xmin,
            id: Uuid::nil(),
        };
        let reached = next.map_or(settled, |n| n.min(settled));
        if self.watermark.is_none_or(|current| reached > current) {
            save_watermark(&self.config.index_path, reached)?;
            self.watermark = Some(reached);
            self.applied.retain(|_, xid| *xid >= reached.xid);
        }

        Ok((
            SyncOutcome {
                fetched: rows.len(),
                upserted: indexed_count,
                deleted: removed_count,
            },
            next,
        ))
    }

    /// Query PostgreSQL for pending rows and update the Prometheus search lag
    /// gauge and pending-records gauge.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the lag snapshot query fails.
    pub async fn refresh_lag_metrics(&self) -> Result<LagReport> {
        let after = self.watermark.map_or((0, Uuid::nil()), |w| (w.xid, w.id));
        let snapshot = search_lag_snapshot(&self.db, after, &self.applied).await?;
        let lag_seconds = snapshot
            .oldest_pending_seconds
            .map_or(0.0, |age| age.max(0.001));
        METRICS.worker_search_index_lag_seconds.set(lag_seconds);
        METRICS
            .worker_search_index_pending_records
            .set(snapshot.pending_records);
        Ok(LagReport {
            lag_seconds,
            pending_records: snapshot.pending_records,
        })
    }
}

/// Spawn the background per-replica search catch-up loop when
/// `config.sync_interval_ms > 0`.
pub fn spawn(
    db: PgPool,
    repo: Arc<dyn WorkerRepository>,
    search_engine: Arc<SearchEngine>,
    config: &SearchConfig,
) {
    if config.sync_interval_ms == 0 {
        return;
    }

    let sync_config = SearchSyncConfig {
        index_path: PathBuf::from(&config.index_path),
        poll_interval: Duration::from_millis(config.sync_interval_ms),
        batch_size: config.sync_batch_size.max(1),
    };

    tokio::spawn(async move {
        let mut synchronizer =
            SearchSynchronizer::new(db, repo, search_engine, sync_config.clone());
        let mut ticker = tokio::time::interval(sync_config.poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            if let Err(err) = synchronizer.sync_until_caught_up().await {
                tracing::warn!(error = %err, "search replica catch-up pass failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn watermark_round_trip_and_missing_corrupt_handling() {
        let dir = TempDir::new().unwrap();
        assert_eq!(load_watermark(dir.path()), None);

        let wm = SearchWatermark {
            xid: 4_321,
            id: Uuid::new_v4(),
        };
        save_watermark(dir.path(), wm).unwrap();
        assert_eq!(load_watermark(dir.path()), Some(wm));

        std::fs::write(watermark_path(dir.path()), b"{not-json").unwrap();
        assert_eq!(load_watermark(dir.path()), None);
    }
}
