//! Per-replica search catch-up and freshness lag.
//!
//! Each replica has its own Tantivy directory. The write path keeps the
//! writing replica fresh on a best-effort basis; [`SearchSynchronizer`](crate::search_sync::SearchSynchronizer) reads
//! `care_pathways` changes in `(change_xid, pid)` order, from a cursor saved
//! beside the index, so a write the replica missed or never saw reaches it.
//!
//! `change_xid` is the writing transaction's id. A pass notes which
//! transactions had finished when it began, and the cursor never moves past
//! that point, so a change that commits late is still read. Rows above it are
//! read again by later passes and skipped if already applied (`tasks.md`
//! AUD-C4, AUD-G9).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use care_pathway_matcher::CarePathway;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::metrics::Metrics;
use crate::models::care_pathways::Model as PathwayModel;
use crate::models::search_changes::{self, SearchSnapshot};
use crate::search::{Result, SearchEngine, err};

/// Environment variable: milliseconds between catch-up passes; `0` turns
/// catch-up off.
pub const INTERVAL_ENV: &str = "CARE_PATHWAY_SEARCH_SYNC_INTERVAL_MS";

/// Environment variable: rows read per catch-up page.
pub const BATCH_ENV: &str = "CARE_PATHWAY_SEARCH_SYNC_BATCH_SIZE";

const DEFAULT_INTERVAL_MS: u64 = 1000;
const DEFAULT_BATCH: u64 = 200;

/// Filename inside the index directory storing the committed cursor.
pub const WATERMARK_FILENAME: &str = ".search_sync_watermark.json";

/// Persisted `(change_xid, pid)` cursor: every change at or before it is in
/// this replica's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SearchWatermark {
    /// Writing transaction id.
    pub xid: i64,
    /// Tie-breaking care pathway pid for rows written by one transaction.
    pub id: Uuid,
}

/// Configuration for [`SearchSynchronizer`].
#[derive(Debug, Clone)]
pub struct SearchSyncConfig {
    /// Directory holding the replica's index and cursor.
    pub index_path: PathBuf,
    /// Interval between catch-up passes.
    pub poll_interval: Duration,
    /// Maximum rows read per page.
    pub batch_size: u64,
}

impl SearchSyncConfig {
    /// Settings from `get`, which looks up an environment variable. `None`
    /// when the interval is `0`.
    ///
    /// # Errors
    ///
    /// When a set value is not a number, or the batch size is `0`.
    pub fn from_source(
        index_path: PathBuf,
        get: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>> {
        let number = |name: &str, default: u64| match get(name) {
            None => Ok(default),
            Some(raw) => raw
                .trim()
                .parse::<u64>()
                .map_err(|_| err(&format!("{name}={raw:?}: not a whole number"))),
        };
        let interval = number(INTERVAL_ENV, DEFAULT_INTERVAL_MS)?;
        let batch_size = number(BATCH_ENV, DEFAULT_BATCH)?;
        if batch_size == 0 {
            return Err(err(&format!("{BATCH_ENV}=0: must be at least 1")));
        }
        Ok((interval > 0).then(|| Self {
            index_path,
            poll_interval: Duration::from_millis(interval),
            batch_size,
        }))
    }
}

/// Summary of one catch-up pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Rows read, already-applied ones included.
    pub fetched: usize,
    /// Documents added or replaced.
    pub upserted: usize,
    /// Documents removed.
    pub deleted: usize,
}

/// Lag reported by [`SearchSynchronizer::refresh_lag_metrics`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LagReport {
    /// Age in seconds of the oldest change not yet applied.
    pub lag_seconds: f64,
    /// Rows changed and not yet applied by this replica.
    pub pending_records: i64,
}

/// A writable local index, so catch-up failure paths can be tested.
pub trait SearchIndexSink: Send + Sync + 'static {
    /// Atomically apply a batch of upserts and deletions.
    ///
    /// # Errors
    ///
    /// When updating or reloading the index fails.
    fn apply_changes(&self, upserts: &[(Uuid, CarePathway)], deletes: &[Uuid]) -> Result<()>;
}

impl SearchIndexSink for Arc<SearchEngine> {
    fn apply_changes(&self, upserts: &[(Uuid, CarePathway)], deletes: &[Uuid]) -> Result<()> {
        SearchEngine::apply_changes(self, upserts, deletes)
    }
}

impl SearchIndexSink for &'static SearchEngine {
    fn apply_changes(&self, upserts: &[(Uuid, CarePathway)], deletes: &[Uuid]) -> Result<()> {
        SearchEngine::apply_changes(self, upserts, deletes)
    }
}

/// Full path of the cursor file inside `index_path`.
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
/// Returns `crate::Error::Search` if the directory cannot be created,
/// serialized, written, or renamed into place.
pub fn save_watermark(index_path: &Path, watermark: SearchWatermark) -> Result<()> {
    std::fs::create_dir_all(index_path)
        .map_err(|e| err(&format!("Failed to create watermark dir: {e}")))?;
    let path = watermark_path(index_path);
    let tmp_path = index_path.join(format!("{WATERMARK_FILENAME}.tmp"));
    let payload = serde_json::to_vec(&watermark)
        .map_err(|e| err(&format!("Failed to serialize watermark: {e}")))?;
    std::fs::write(&tmp_path, payload)
        .map_err(|e| err(&format!("Failed to write temp watermark: {e}")))?;
    std::fs::rename(&tmp_path, &path)
        .map_err(|e| err(&format!("Failed to commit watermark file: {e}")))?;
    Ok(())
}

/// Reads changes and applies them to a local [`SearchIndexSink`].
pub struct SearchSynchronizer<S: SearchIndexSink> {
    db: PgPool,
    sink: Arc<S>,
    config: SearchSyncConfig,
    watermark: Option<SearchWatermark>,
    /// Versions applied at or above the cursor, which later passes read again.
    applied: HashMap<Uuid, i64>,
}

impl<S: SearchIndexSink> SearchSynchronizer<S> {
    /// A synchronizer starting from any cursor saved in the index directory.
    #[must_use]
    pub fn new(db: PgPool, sink: S, config: SearchSyncConfig) -> Self {
        let watermark = load_watermark(&config.index_path);
        Self {
            db,
            sink: Arc::new(sink),
            config,
            watermark,
            applied: HashMap::new(),
        }
    }

    /// The committed cursor, if any.
    #[must_use]
    pub fn watermark(&self) -> Option<SearchWatermark> {
        self.watermark
    }

    /// Apply one page of changes after the cursor. If the index write fails
    /// the failure counter rises and the cursor does not move.
    ///
    /// # Errors
    ///
    /// When a query, the index write or saving the cursor fails.
    pub async fn sync_once(&mut self) -> Result<SyncOutcome> {
        let (snapshot, start) = self.begin_pass().await?;
        let (outcome, _) = self.sync_page(snapshot, start).await?;
        let _ = self.refresh_lag_metrics().await;
        Ok(outcome)
    }

    /// Apply every page of changes visible when the pass began, saving the
    /// cursor after each.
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
        let restamped = search_changes::restamp_foreign(&self.db).await?;
        if restamped > 0 {
            tracing::warn!(
                restamped,
                "re-stamped search changes from a restored database"
            );
        }
        let snapshot = search_changes::snapshot(&self.db).await?;
        // A cursor ahead of the database belongs to another database history
        // (a restore or a new cluster): read everything again.
        if self.watermark.is_some_and(|wm| wm.xid > snapshot.xmin) {
            tracing::warn!("search cursor is ahead of the database; rebuilding");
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
        let rows = search_changes::changes_after(
            &self.db,
            (cursor.xid, cursor.id),
            snapshot.xmax,
            self.config.batch_size,
        )
        .await?;

        let mut deletes = Vec::new();
        let mut live = Vec::new();
        for row in &rows {
            if self.applied.get(&row.pid) == Some(&row.change_xid) {
                continue;
            }
            if row.is_deleted {
                deletes.push(row.pid);
            } else {
                live.push(row.pid);
            }
        }
        let upserts = self.load(&live, &mut deletes).await?;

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
                        Err(crate::search::err(&format!("search index task: {join}")))
                    });
            if let Err(e) = written {
                Metrics::global()
                    .care_pathway_search_index_failures_total
                    .inc();
                let _ = self.refresh_lag_metrics().await;
                return Err(e);
            }
            Metrics::global()
                .care_pathway_search_sync_batches_total
                .inc();
        }
        for row in &rows {
            self.applied.insert(row.pid, row.change_xid);
        }

        let last = rows.last().map(|row| SearchWatermark {
            xid: row.change_xid,
            id: row.pid,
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

    /// The stored care pathways for `pids`. One that is gone, or whose payload
    /// cannot be read, is added to `deletes` instead.
    async fn load(
        &self,
        pids: &[Uuid],
        deletes: &mut Vec<Uuid>,
    ) -> Result<Vec<(Uuid, CarePathway)>> {
        let mut found = HashMap::new();
        for row in PathwayModel::find_by_pids(&self.db, pids).await? {
            match row.to_pathway() {
                Ok(pathway) => {
                    found.insert(row.pid, pathway);
                }
                Err(e) => {
                    // Not retried: it would hold the cursor for ever.
                    Metrics::global()
                        .care_pathway_search_index_failures_total
                        .inc();
                    tracing::error!(pid = %row.pid, error = %e, "catch-up: unreadable payload");
                }
            }
        }
        let mut upserts = Vec::new();
        for pid in pids {
            match found.remove(pid) {
                Some(pathway) => upserts.push((*pid, pathway)),
                None => deletes.push(*pid),
            }
        }
        Ok(upserts)
    }

    /// Update the lag and pending-records gauges.
    ///
    /// # Errors
    ///
    /// When the query fails.
    pub async fn refresh_lag_metrics(&self) -> Result<LagReport> {
        let after = self.watermark.map_or((0, Uuid::nil()), |w| (w.xid, w.id));
        let snapshot = search_changes::lag(&self.db, after, &self.applied).await?;
        let lag_seconds = snapshot
            .oldest_pending_seconds
            .map_or(0.0, |age| age.max(0.001));
        Metrics::global()
            .care_pathway_search_index_lag_seconds
            .set(lag_seconds);
        Metrics::global()
            .care_pathway_search_index_pending_records
            .set(snapshot.pending_records);
        Ok(LagReport {
            lag_seconds,
            pending_records: snapshot.pending_records,
        })
    }
}

/// Start the background catch-up loop, unless the interval is `0` or the
/// index cannot be opened (already logged; search then answers `503`).
///
/// # Errors
///
/// When a setting is invalid, which stops the boot.
pub fn spawn(db: PgPool) -> Result<()> {
    let index_path = PathBuf::from(crate::search::index_path());
    let Some(config) = SearchSyncConfig::from_source(index_path, |name| std::env::var(name).ok())?
    else {
        return Ok(());
    };
    let Some(engine) = crate::search::engine() else {
        return Ok(());
    };

    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(config.poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut synchronizer = SearchSynchronizer::new(db, engine, config);
        loop {
            ticker.tick().await;
            if let Err(e) = synchronizer.sync_until_caught_up().await {
                tracing::warn!(error = %e, "search catch-up pass failed");
            }
        }
    });
    Ok(())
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

    #[test]
    fn settings_default_turn_off_and_refuse_bad_values() {
        let with = |pairs: &'static [(&str, &str)]| {
            SearchSyncConfig::from_source(PathBuf::from("index"), move |name| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_string())
            })
        };
        let defaults = with(&[]).unwrap().expect("on by default");
        assert_eq!(defaults.poll_interval, Duration::from_secs(1));
        assert_eq!(defaults.batch_size, 200);
        assert!(with(&[(INTERVAL_ENV, "0")]).unwrap().is_none());
        assert!(with(&[(INTERVAL_ENV, "soon")]).is_err());
        assert!(with(&[(BATCH_ENV, "0")]).is_err());
    }
}
