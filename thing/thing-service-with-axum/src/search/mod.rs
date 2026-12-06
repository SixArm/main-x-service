//! `Tantivy`-backed search facade for Thing records.
//!
//! [`SearchEngine`](crate::search::SearchEngine) wraps a [`ThingIndex`](crate::search::index::ThingIndex) with the operations the REST layer
//! needs: index/delete a record, exact full-text search, fuzzy (typo-tolerant)
//! search, and the name-only "blocking" query the duplicate detector uses to
//! narrow the candidate set before scoring. The index stores only the `id`
//! (the searchable text fields are indexed for retrieval of ids), so every hit
//! is later hydrated from the database.

use std::path::Path;

use tantivy::{
    TantivyDocument,
    collector::TopDocs,
    doc,
    query::{BooleanQuery, FuzzyTermQuery, Occur, Query, QueryParser},
    schema::{Term, Value},
};

use crate::Result;
use crate::models::thing::Thing;

pub mod index;

mod write_lock;

pub use index::{IndexStats, ThingIndex, ThingIndexSchema};
use write_lock::{WriteGuard, WriteLock};

/// A replacement of the whole index, from [`SearchEngine::rebuild`].
pub struct Rebuild<'a> {
    engine: &'a SearchEngine,
    writer: tantivy::IndexWriter,
    /// Held while `writer` lives; declared after it, so dropped after it.
    _lock: WriteGuard,
}

impl Rebuild<'_> {
    /// Add one record to the replacement.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the document cannot be added.
    pub fn add(&mut self, thing: &Thing) -> Result<()> {
        self.writer
            .add_document(self.engine.document(thing))
            .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        Ok(())
    }

    /// Swap the replacement in.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the commit or reload fails.
    pub fn commit(mut self) -> Result<()> {
        self.writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.engine.index.reload()?;
        Ok(())
    }
}

/// High-level search facade over a [`ThingIndex`].
pub struct SearchEngine {
    /// Held across each write: Tantivy allows one writer per directory.
    write_lock: std::sync::Arc<WriteLock>,
    /// The underlying `Tantivy` index wrapper.
    index: ThingIndex,
    /// Filesystem path the index lives at (for diagnostics / reopen).
    pub index_path: String,
}

impl SearchEngine {
    /// Open or create the index under `path`, creating the directory if
    /// it does not yet exist.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory cannot be created or the index
    /// cannot be opened or created.
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self> {
        let p = path.as_ref();
        std::fs::create_dir_all(p)
            .map_err(|e| crate::Error::Search(format!("ensure index dir: {e}")))?;
        let index = ThingIndex::create_or_open(p)?;
        let write_lock = WriteLock::for_directory(p);
        Ok(Self {
            write_lock,
            index,
            index_path: p.to_string_lossy().into_owned(),
        })
    }

    /// The index document for one thing.
    fn document(&self, thing: &Thing) -> TantivyDocument {
        let s = self.index.schema();

        // Flatten the repeating collections into single space-joined text
        // fields so they are searchable as ordinary tokens.
        let alt = thing.alternate_names.join(" ");
        let idents: String = thing
            .identifiers
            .iter()
            .map(|i| i.value.as_str())
            .collect::<Vec<_>>()
            .join(" ");

        doc!(
            s.id => thing.id.to_string(),
            s.name => thing.name.clone(),
            s.alternate_names => alt,
            s.description => thing.description.clone().unwrap_or_default(),
            s.identifiers => idents,
        )
    }

    /// Start replacing the whole index. Nothing changes for readers until
    /// [`Rebuild::commit`]; dropping it instead leaves the index as it was.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if another process or write holds
    /// the index.
    pub fn rebuild(&self) -> Result<Rebuild<'_>> {
        let lock = self.lock_writer();
        let writer = self.index.writer(100)?;
        writer
            .delete_all_documents()
            .map_err(|e| crate::Error::Search(format!("clear: {e}")))?;
        Ok(Rebuild {
            engine: self,
            writer,
            _lock: lock,
        })
    }

    /// The term matching exactly one thing's document.
    fn id_term(&self, id: &str) -> Term {
        Term::from_field_text(self.index.schema().id, id)
    }

    /// Apply a batch of upserts and deletions in one writer commit, then
    /// reload the reader.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the writer cannot be created,
    /// adding a document fails, or committing or reloading fails.
    pub fn apply_changes(&self, upserts: &[Thing], deletes: &[String]) -> Result<()> {
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        for thing_id in deletes {
            writer.delete_term(self.id_term(thing_id));
        }
        for thing in upserts {
            writer.delete_term(self.id_term(&thing.id.to_string()));
            writer
                .add_document(self.document(thing))
                .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        }
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// Wait for the single writer.
    fn lock_writer(&self) -> WriteGuard {
        self.write_lock.acquire()
    }

    /// Index (or re-index) one thing.
    ///
    /// # Errors
    ///
    /// Returns an error if the document cannot be written or committed.
    pub fn index_thing(&self, thing: &Thing) -> Result<()> {
        // 50 MB writer heap budget — ample for single-document writes.
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        writer.delete_term(self.id_term(&thing.id.to_string()));
        writer
            .add_document(self.document(thing))
            .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// Full-text search over name + `alternate_names` + description +
    /// identifiers.
    ///
    /// # Errors
    ///
    /// Returns an error if the query cannot be parsed or executed.
    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let parser = QueryParser::for_index(
            self.index.index(),
            vec![s.name, s.alternate_names, s.description, s.identifiers],
        );
        let query = parser
            .parse_query(query_str)
            .map_err(|e| crate::Error::Search(format!("parse query: {e}")))?;
        self.collect_ids(&searcher, query.as_ref(), limit)
    }

    /// Fuzzy search — tolerates typos.
    ///
    /// # Errors
    ///
    /// Returns an error if the query cannot be executed.
    pub fn fuzzy_search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let tokens = tokenise(query_str);
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let fields = [s.name, s.alternate_names, s.description];
        // Build a Should-of-fuzzy-terms boolean query: each token may match any
        // field within a Levenshtein distance of 2, with prefix matching on
        // (so a missing trailing char still hits). Any one match contributes.
        let mut sub: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for t in &tokens {
            for f in fields {
                let term = Term::from_field_text(f, t);
                // distance = 2 (max edits), transposition_cost_one = true (prefix).
                sub.push((Occur::Should, Box::new(FuzzyTermQuery::new(term, 2, true))));
            }
        }
        let q = BooleanQuery::new(sub);
        self.collect_ids(&searcher, &q, limit)
    }

    /// Blocking query used by the duplicate detector: fuzzy name match.
    ///
    /// # Errors
    ///
    /// Returns an error if the query cannot be executed.
    pub fn search_by_name(&self, name: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let tokens = tokenise(name);
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let sub: Vec<(Occur, Box<dyn Query>)> = tokens
            .iter()
            .map(|t| {
                let q: Box<dyn Query> = Box::new(FuzzyTermQuery::new(
                    Term::from_field_text(s.name, t),
                    2,
                    true,
                ));
                (Occur::Should, q)
            })
            .collect();
        let q = BooleanQuery::new(sub);
        self.collect_ids(&searcher, &q, limit)
    }

    /// Delete a thing from the index by id.
    ///
    /// # Errors
    ///
    /// Returns an error if the delete cannot be committed.
    pub fn delete_thing(&self, thing_id: &str) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let s = self.index.schema();
        let term = Term::from_field_text(s.id, thing_id);
        writer.delete_term(term);
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit delete: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// Document and segment counts for the live index.
    ///
    /// # Errors
    ///
    /// Returns an error if index statistics cannot be read.
    pub fn stats(&self) -> Result<IndexStats> {
        self.index.stats()
    }

    /// Force the reader to observe the latest committed segments.
    ///
    /// # Errors
    ///
    /// Returns an error if the reader fails to reload.
    pub fn reload(&self) -> Result<()> {
        self.index.reload()
    }

    /// Run `query` and project the top `limit` hits to their `id` strings.
    fn collect_ids(
        &self,
        searcher: &tantivy::Searcher,
        query: &dyn Query,
        limit: usize,
    ) -> Result<Vec<String>> {
        let s = self.index.schema();
        let top = searcher
            .search(query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| crate::Error::Search(format!("search: {e}")))?;
        let mut ids = Vec::with_capacity(top.len());
        for (_score, addr) in top {
            let doc: TantivyDocument = searcher
                .doc(addr)
                .map_err(|e| crate::Error::Search(format!("retrieve doc: {e}")))?;
            if let Some(v) = doc.get_first(s.id)
                && let Some(t) = v.as_str()
            {
                ids.push(t.to_string());
            }
        }
        Ok(ids)
    }
}

/// Split a query string into lowercase alphanumeric tokens.
fn tokenise(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// [`SearchEngine::index_thing`] on the blocking pool. The write waits for
/// the writer lock and commits to disk, which must not hold a runtime
/// thread (AUD-M21).
///
/// # Errors
///
/// As [`SearchEngine::index_thing`], or when the blocking task fails.
pub async fn index_off_runtime(engine: &std::sync::Arc<SearchEngine>, thing: &Thing) -> Result<()> {
    let (engine, thing) = (std::sync::Arc::clone(engine), thing.clone());
    tokio::task::spawn_blocking(move || engine.index_thing(&thing))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

/// [`SearchEngine::delete_thing`] on the blocking pool, as
/// [`index_off_runtime`].
///
/// # Errors
///
/// As [`SearchEngine::delete_thing`], or when the blocking task fails.
pub async fn delete_off_runtime(engine: &std::sync::Arc<SearchEngine>, id: &str) -> Result<()> {
    let (engine, id) = (std::sync::Arc::clone(engine), id.to_string());
    tokio::task::spawn_blocking(move || engine.delete_thing(&id))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    //! Unit tests for the Tantivy-backed `SearchEngine` (index + query).
    use super::*;

    /// A request-path write waiting for the writer lock must not hold the
    /// runtime thread (AUD-M21): on this one-thread runtime the timer still
    /// fires while the write waits.
    #[tokio::test]
    async fn a_waiting_index_write_does_not_hold_the_runtime() {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = std::sync::Arc::new(SearchEngine::new(dir.path()).expect("engine"));
        let (locked, is_locked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Arc::clone(&engine);
        let holder = std::thread::spawn(move || {
            let _guard = held.lock_writer();
            locked.send(()).expect("signal");
            // The timeout frees a write that blocked this test's only thread.
            let _ = released.recv_timeout(std::time::Duration::from_secs(5));
        });
        is_locked.recv().expect("locked");

        let record = thing("Held");
        for removing in [false, true] {
            let write = async {
                if removing {
                    delete_off_runtime(&engine, "absent").await
                } else {
                    index_off_runtime(&engine, &record).await
                }
            };
            tokio::select! {
                _ = write => panic!("removing={removing}: the write held the runtime"),
                () = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
            }
        }
        release.send(()).expect("release");
        holder.join().expect("holder");
    }

    /// No request handler writes the index on a runtime thread (AUD-M21):
    /// they go through the `_off_runtime` functions.
    #[test]
    fn request_handlers_write_the_index_off_the_runtime() {
        fn scan(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for path in entries.map(|e| e.expect("entry").path()) {
                if path.is_dir() {
                    scan(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).expect("source");
                    let code: String = text.split_whitespace().collect();
                    if code.contains("search_engine.index_")
                        || code.contains("search_engine.delete_")
                    {
                        found.push(path);
                    }
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        scan(&src.join("api"), &mut found);
        scan(&src.join("controllers"), &mut found);
        assert!(found.is_empty(), "blocking index writes in {found:?}");
    }

    /// A rebuild keeps the write lock until it is committed or dropped, so
    /// a write made meanwhile waits instead of failing (AUD-M13).
    #[test]
    fn a_write_during_a_rebuild_waits_for_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = SearchEngine::new(dir.path()).expect("first engine");
        let second = SearchEngine::new(dir.path()).expect("second engine");
        let rebuild = first.rebuild().expect("rebuild");
        let writing =
            std::thread::spawn(move || second.apply_changes(&[], &["absent".to_string()]));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!writing.is_finished(), "the write did not wait");
        rebuild.commit().expect("commit");
        writing.join().expect("join").expect("write");
    }

    /// Tantivy allows one writer per directory, so a second engine on the same
    /// directory has to wait for it rather than fail with `LockBusy`.
    #[test]
    fn a_second_engine_on_one_directory_waits_for_the_writer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = SearchEngine::new(dir.path()).expect("first engine");
        let second = SearchEngine::new(dir.path()).expect("second engine");
        let held = first.lock_writer();
        let writing =
            std::thread::spawn(move || second.apply_changes(&[], &["absent".to_string()]));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!writing.is_finished(), "the second engine did not wait");
        drop(held);
        writing.join().expect("join").expect("write");
    }
    use tempfile::TempDir;

    /// Test helper: a minimally-populated `Thing` with just a name, enough
    /// to exercise name indexing and querying.
    fn thing(name: &str) -> Thing {
        Thing::new(name)
    }

    /// Indexing a thing again replaces its document (`tasks.md` AUD-G9).
    #[test]
    fn indexing_a_thing_again_replaces_the_document() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let mut record = Thing::new("Harbour");
        eng.index_thing(&record).unwrap();
        record.name = "Quay".to_string();
        eng.index_thing(&record).unwrap();
        assert_eq!(eng.search("Harbour", 10).unwrap(), Vec::<String>::new());
        assert_eq!(eng.search("Quay", 10).unwrap(), vec![record.id.to_string()]);
    }

    /// A rebuild that is abandoned, as when a record cannot be read, leaves
    /// the old index in place.
    #[test]
    fn an_abandoned_rebuild_changes_nothing() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let record = thing("Harbour");
        eng.index_thing(&record).unwrap();
        drop(eng.rebuild().unwrap());
        eng.index_thing(&thing("Quay")).unwrap();
        assert_eq!(
            eng.search("Harbour", 10).unwrap(),
            vec![record.id.to_string()]
        );
    }

    /// Writes arriving together must all land (AUD-M10): Tantivy allows
    /// one writer per directory, and a refused write leaves a record that
    /// duplicate detection cannot see.
    #[test]
    fn concurrent_writes_are_all_indexed() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let records: Vec<Thing> = (0..8).map(|i| thing(&format!("Harbour {i}"))).collect();
        std::thread::scope(|scope| {
            let writes: Vec<_> = records
                .iter()
                .map(|r| scope.spawn(|| eng.index_thing(r)))
                .collect();
            for write in writes {
                write.join().unwrap().expect("concurrent index write");
            }
        });
        assert_eq!(eng.search("Harbour", 50).unwrap().len(), records.len());
    }

    /// A thing is indexed and found by an exact full-text query.
    #[test]
    fn index_and_exact_search() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let t = thing("Pride and Prejudice");
        eng.index_thing(&t).unwrap();
        let hits = eng.search("Pride and Prejudice", 10).unwrap();
        assert_eq!(hits, vec![t.id.to_string()]);
    }

    /// Fuzzy search finds a thing despite a single-character typo.
    #[test]
    fn fuzzy_search_tolerates_typo() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let t = thing("Algorithms");
        eng.index_thing(&t).unwrap();
        let hits = eng.fuzzy_search("Algoritms", 10).unwrap();
        assert_eq!(hits, vec![t.id.to_string()]);
    }

    /// Deleting a thing removes it from the index document count.
    #[test]
    fn delete_removes_from_index() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let t = thing("War and Peace");
        eng.index_thing(&t).unwrap();
        assert_eq!(eng.stats().unwrap().num_docs, 1);
        eng.delete_thing(&t.id.to_string()).unwrap();
        assert_eq!(eng.stats().unwrap().num_docs, 0);
    }

    /// `tokenise` splits on punctuation and drops blanks.
    #[test]
    fn tokenise_handles_punctuation() {
        assert_eq!(tokenise("War-and-Peace"), vec!["war", "and", "peace"]);
        assert_eq!(tokenise("   "), Vec::<String>::new());
    }
}
