//! Durable per-replica search catch-up and freshness lag tracking.
//!
//! Each `person-service` replica maintains its own node-local Tantivy
//! directory (`SEARCH_INDEX_PATH`). Inline write handlers keep the writing
//! replica fresh on a best-effort basis, while [`SearchSynchronizer`]
//! tails PostgreSQL `persons` changes via `(updated_at, id)` using a
//! persisted per-replica watermark (`.search_sync_watermark.json`) and a
//! short lookback window to absorb `CURRENT_TIMESTAMP` commit-visibility
//! skew across concurrent transactions.
//!
//! Search catch-up publishes lag and failure gauges/counters to
//! [`crate::metrics::METRICS`] so operators can observe incomplete or
//! degraded search state.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

use crate::Result;
use crate::config::SearchConfig;
use crate::db::PersonRepository;
use crate::db::repositories::{SearchLagSnapshot, search_changes_since, search_lag_snapshot};
use crate::metrics::METRICS;
use crate::models::Person;
use crate::search::SearchEngine;

/// Filename inside `SEARCH_INDEX_PATH` storing the committed sync cursor.
pub const WATERMARK_FILENAME: &str = ".search_sync_watermark.json";

/// Overlap window re-scanned before the committed watermark to catch rows
/// whose `CURRENT_TIMESTAMP` precedes an already-committed watermark while
/// committing slightly later.
pub const DEFAULT_LOOKBACK_WINDOW: Duration = Duration::from_secs(5);

/// Documented per-replica search convergence SLA under normal operation.
pub const DEFAULT_FRESHNESS_TARGET: Duration = Duration::from_secs(5);

/// Persisted cursor representing the latest `(updated_at, id)` committed to
/// this replica's Tantivy index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SearchWatermark {
    /// Database `updated_at` of the newest synchronized row.
    pub updated_at: DateTime<Utc>,
    /// Tie-breaking person UUID for rows sharing the same `updated_at`.
    pub id: Uuid,
}

/// Configuration for [`SearchSynchronizer`].
#[derive(Debug, Clone)]
pub struct SearchSyncConfig {
    /// Filesystem directory holding the replica's Tantivy index and watermark.
    pub index_path: PathBuf,
    /// Interval between catch-up polling passes.
    pub poll_interval: Duration,
    /// Maximum rows fetched per pass.
    pub batch_size: u64,
    /// Overlap window re-checked behind the persisted watermark.
    pub lookback_window: Duration,
}

/// Summary of one catch-up pass or drain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Total rows inspected from PostgreSQL (before lookback deduplication).
    pub fetched: usize,
    /// Active documents upserted into the search index.
    pub upserted: usize,
    /// Documents removed from the search index.
    pub deleted: usize,
}

/// Lag report emitted by [`SearchSynchronizer::refresh_lag_metrics`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LagReport {
    /// Estimated age in seconds between PostgreSQL's latest update and the watermark.
    pub lag_seconds: f64,
    /// Number of rows in PostgreSQL newer than the replica's watermark.
    pub pending_records: i64,
}

/// Abstraction over a writable local search index so catch-up failure paths
/// can be deterministically tested alongside [`SearchEngine`].
pub trait SearchIndexSink: Send + Sync {
    /// Atomically apply a batch of active record upserts and deleted person IDs.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if updating or reloading the index fails.
    fn apply_changes(&self, upserts: &[Person], deletes: &[String]) -> Result<()>;
}

impl SearchIndexSink for Arc<SearchEngine> {
    fn apply_changes(&self, upserts: &[Person], deletes: &[String]) -> Result<()> {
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
                "Ignoring corrupt search watermark; replica will rebuild from Postgres"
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

/// Compute non-negative lag in seconds from a [`SearchLagSnapshot`], replica
/// watermark, and reference current timestamp.
#[must_use]
pub fn compute_lag_seconds(
    snapshot: SearchLagSnapshot,
    watermark: Option<SearchWatermark>,
    now: DateTime<Utc>,
) -> f64 {
    if snapshot.pending_records <= 0 {
        return 0.0;
    }
    match (snapshot.latest_updated_at, watermark) {
        (Some(latest), Some(wm)) => {
            let secs = (latest - wm.updated_at)
                .to_std()
                .map_or(0.0, |d| d.as_secs_f64());
            secs.max(0.001)
        }
        (Some(latest), None) => {
            let secs = (now - latest).to_std().map_or(0.0, |d| d.as_secs_f64());
            secs.max(0.001)
        }
        (None, _) => 0.0,
    }
}

/// Per-replica catch-up synchronizer reading PostgreSQL `persons` changes
/// and updating a local [`SearchIndexSink`].
pub struct SearchSynchronizer<S: SearchIndexSink> {
    db: PgPool,
    repo: Arc<dyn PersonRepository>,
    sink: S,
    config: SearchSyncConfig,
    watermark: Option<SearchWatermark>,
    recent_seen: HashMap<Uuid, DateTime<Utc>>,
}

impl<S: SearchIndexSink> SearchSynchronizer<S> {
    /// Construct a synchronizer and load any persisted watermark from `config.index_path`.
    #[must_use]
    pub fn new(
        db: PgPool,
        repo: Arc<dyn PersonRepository>,
        sink: S,
        config: SearchSyncConfig,
    ) -> Self {
        let watermark = load_watermark(&config.index_path);
        Self {
            db,
            repo,
            sink,
            config,
            watermark,
            recent_seen: HashMap::new(),
        }
    }

    /// Return the currently committed watermark for this replica, if any.
    #[must_use]
    pub fn watermark(&self) -> Option<SearchWatermark> {
        self.watermark
    }

    /// Fetch and apply one batch of PostgreSQL changes since the committed
    /// watermark (minus `lookback_window`).
    ///
    /// If writing to the index sink fails, `METRICS.person_search_index_failures_total`
    /// is incremented, lag metrics are refreshed, and the committed watermark is
    /// left unchanged so a retry or restart recovers cleanly.
    ///
    /// # Errors
    ///
    /// Returns an error if PostgreSQL queries, record hydration, sink indexing,
    /// or watermark persistence fail.
    pub async fn sync_once(&mut self) -> Result<SyncOutcome> {
        let lookback = chrono::Duration::from_std(self.config.lookback_window)
            .unwrap_or_else(|_| chrono::Duration::seconds(5));
        let since_ts = self.watermark.map(|wm| wm.updated_at - lookback);
        let since_id = Uuid::nil();

        let rows =
            search_changes_since(&self.db, since_ts, since_id, self.config.batch_size).await?;

        let mut upserts = Vec::new();
        let mut deletes = Vec::new();
        let mut max_cursor: Option<SearchWatermark> = None;

        for row in &rows {
            let cursor = SearchWatermark {
                updated_at: row.updated_at,
                id: row.id,
            };
            max_cursor = Some(max_cursor.map_or(cursor, |cur| cur.max(cursor)));

            if self
                .recent_seen
                .get(&row.id)
                .is_some_and(|seen_at| *seen_at >= row.updated_at)
            {
                continue;
            }

            if row.deleted_at.is_none() && row.active {
                if let Some(person) = self.repo.get_by_id(&row.id).await? {
                    upserts.push(person);
                } else {
                    deletes.push(row.id.to_string());
                }
            } else {
                deletes.push(row.id.to_string());
            }
        }

        if !upserts.is_empty() || !deletes.is_empty() {
            if let Err(err) = self.sink.apply_changes(&upserts, &deletes) {
                METRICS.person_search_index_failures_total.inc();
                let _ = self.refresh_lag_metrics().await;
                return Err(err);
            }
            METRICS.person_search_sync_batches_total.inc();
        }

        if let Some(candidate_wm) = max_cursor {
            let advanced = self.watermark.is_none_or(|cur| candidate_wm > cur);
            if advanced {
                save_watermark(&self.config.index_path, candidate_wm)?;
                self.watermark = Some(candidate_wm);
            }
        }

        for row in &rows {
            self.recent_seen.insert(row.id, row.updated_at);
        }
        if let Some(wm) = self.watermark {
            let prune_before = wm.updated_at - lookback;
            self.recent_seen
                .retain(|_, seen_at| *seen_at >= prune_before);
        }

        let _ = self.refresh_lag_metrics().await;
        Ok(SyncOutcome {
            fetched: rows.len(),
            upserted: upserts.len(),
            deleted: deletes.len(),
        })
    }

    /// Repeatedly run [`Self::sync_once`] until fewer than `batch_size` rows
    /// are returned or the committed watermark stops advancing.
    ///
    /// # Errors
    ///
    /// Propagates any error from [`Self::sync_once`].
    pub async fn sync_until_caught_up(&mut self) -> Result<SyncOutcome> {
        let mut total = SyncOutcome::default();
        let batch_limit = usize::try_from(self.config.batch_size).unwrap_or(usize::MAX);
        loop {
            let prev_wm = self.watermark;
            let step = self.sync_once().await?;
            total.fetched += step.fetched;
            total.upserted += step.upserted;
            total.deleted += step.deleted;

            if step.fetched < batch_limit || self.watermark == prev_wm {
                break;
            }
        }
        Ok(total)
    }

    /// Query PostgreSQL for pending rows and update the Prometheus search lag
    /// gauge and pending-records gauge.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Database`] if the lag snapshot query fails.
    pub async fn refresh_lag_metrics(&self) -> Result<LagReport> {
        let snapshot = search_lag_snapshot(
            &self.db,
            self.watermark.map(|w| w.updated_at),
            self.watermark.map_or(Uuid::nil(), |w| w.id),
        )
        .await?;
        let lag_seconds = compute_lag_seconds(snapshot, self.watermark, Utc::now());
        METRICS.person_search_index_lag_seconds.set(lag_seconds);
        METRICS
            .person_search_index_pending_records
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
    repo: Arc<dyn PersonRepository>,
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
        lookback_window: DEFAULT_LOOKBACK_WINDOW,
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
    use chrono::TimeZone;
    use tempfile::TempDir;

    #[test]
    fn watermark_round_trip_and_missing_corrupt_handling() {
        let dir = TempDir::new().unwrap();
        assert_eq!(load_watermark(dir.path()), None);

        let wm = SearchWatermark {
            updated_at: Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap(),
            id: Uuid::new_v4(),
        };
        save_watermark(dir.path(), wm).unwrap();
        assert_eq!(load_watermark(dir.path()), Some(wm));

        std::fs::write(watermark_path(dir.path()), b"{not-json").unwrap();
        assert_eq!(load_watermark(dir.path()), None);
    }

    #[test]
    fn compute_lag_reports_zero_when_no_pending_and_positive_otherwise() {
        let now = Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 10).unwrap();
        let wm_ts = Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 2).unwrap();
        let latest = Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 7).unwrap();
        let wm = Some(SearchWatermark {
            updated_at: wm_ts,
            id: Uuid::new_v4(),
        });

        assert!(
            compute_lag_seconds(
                SearchLagSnapshot {
                    latest_updated_at: Some(latest),
                    pending_records: 0,
                },
                wm,
                now,
            )
            .abs()
                < f64::EPSILON
        );

        let lag = compute_lag_seconds(
            SearchLagSnapshot {
                latest_updated_at: Some(latest),
                pending_records: 3,
            },
            wm,
            now,
        );
        assert!((lag - 5.0).abs() < 1e-6, "expected 5s lag, got {lag}");

        let tie_lag = compute_lag_seconds(
            SearchLagSnapshot {
                latest_updated_at: Some(wm_ts),
                pending_records: 1,
            },
            wm,
            now,
        );
        assert!(
            (tie_lag - 0.001).abs() < 1e-6,
            "same-timestamp pending tie should still report positive lag, got {tie_lag}"
        );

        let cold_lag = compute_lag_seconds(
            SearchLagSnapshot {
                latest_updated_at: Some(latest),
                pending_records: 2,
            },
            None,
            now,
        );
        assert!(
            (cold_lag - 3.0).abs() < 1e-6,
            "cold replica should report 3s lag, got {cold_lag}"
        );
    }
}
