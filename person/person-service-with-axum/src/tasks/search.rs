//! `search_reindex`: rebuild the search index from the database.
//!
//! The database is the source of truth. This repairs an index that has lost
//! records: a failed write, a lost disk, or a changed schema.
//!
//! ```text
//! person-service task search_reindex
//! ```
//!
//! Run it with the service stopped: a write the running service attempts can
//! be refused. The catch-up watermark is left alone, so changes made by other
//! replicas while it runs are applied afterwards.

use axa::prelude::*;
use sqlx::PgPool;

use crate::config::Config;
use crate::db::repositories::{self, PersonRepository, PgPersonRepository};
use crate::search::SearchEngine;

/// Ids read per query.
const BATCH: i64 = 500;

/// Replace the index with every active person that is not deleted, and return how
/// many that was.
///
/// # Errors
///
/// When the database or the index fails, or a record cannot be read. The
/// old index is then left as it was.
pub async fn reindex(db: &PgPool, engine: &SearchEngine) -> Result<usize> {
    let failed = |e: crate::Error| Error::string(&e.to_string());
    let repository = PgPersonRepository::new(db.clone());
    let mut rebuild = engine.rebuild().map_err(failed)?;
    let mut after = None;
    let mut indexed = 0;
    loop {
        let ids = repositories::ids_to_index(db, after, BATCH)
            .await
            .map_err(failed)?;
        let Some(last) = ids.last() else { break };
        after = Some(*last);
        for id in &ids {
            if let Some(record) = repository.get_by_id(id).await.map_err(failed)? {
                rebuild.add(&record).map_err(failed)?;
                indexed += 1;
            }
        }
    }
    rebuild.commit().map_err(failed)?;
    Ok(indexed)
}

/// The `search_reindex` command-line task.
pub struct SearchReindex;

#[async_trait]
impl Task for SearchReindex {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "search_reindex".to_string(),
            detail: "Rebuild the search index from the database. Stop the service first."
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let config = Config::from_env().map_err(|e| Error::string(&e.to_string()))?;
        let engine = SearchEngine::new(&config.search.index_path)
            .map_err(|e| Error::string(&e.to_string()))?;
        let indexed = reindex(&ctx.db, &engine).await?;
        println!("reindexed {indexed} persons");
        Ok(())
    }
}
