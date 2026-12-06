//! Tantivy-backed search facade for Place records.
//!
//! Open/create at a directory path, index on every CRUD write, force
//! `reload()` after each commit so reads observe the new segment
//! immediately. The duplicate detector blocks candidates via
//! `search_by_name`.

use std::path::Path;

use tantivy::{
    TantivyDocument,
    collector::{Count, TopDocs},
    doc,
    query::{BooleanQuery, FuzzyTermQuery, Occur, Query, QueryParser},
    schema::{Term, Value},
};

use crate::Result;
use crate::models::place::Place;

pub mod index;

mod write_lock;

pub use index::{IndexStats, PlaceIndex, PlaceIndexSchema};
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
    pub fn add(&mut self, place: &Place) -> Result<()> {
        self.writer
            .add_document(self.engine.document(place))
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

/// High-level search facade over a [`PlaceIndex`].
pub struct SearchEngine {
    /// Held across each write: Tantivy allows one writer per directory.
    write_lock: std::sync::Arc<WriteLock>,
    /// The underlying Tantivy index wrapper.
    index: PlaceIndex,
    /// Filesystem path the index lives at (for diagnostics / reopen).
    pub index_path: String,
}

impl SearchEngine {
    /// Open or create the index under `path`, creating the directory if
    /// it does not yet exist.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the directory cannot be created
    /// or the index cannot be opened/created.
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self> {
        let p = path.as_ref();
        std::fs::create_dir_all(p)
            .map_err(|e| crate::Error::Search(format!("ensure index dir: {e}")))?;
        let index = PlaceIndex::create_or_open(p)?;
        let write_lock = WriteLock::for_directory(p);
        Ok(Self {
            write_lock,
            index,
            index_path: p.to_string_lossy().into_owned(),
        })
    }

    /// The index document for one place.
    fn document(&self, place: &Place) -> TantivyDocument {
        let s = self.index.schema();

        let kw = place.keywords.join(" ");
        let locality = place
            .address
            .as_ref()
            .and_then(|a| a.address_locality.clone())
            .unwrap_or_default();
        let idents: String = place
            .identifiers
            .iter()
            .map(|i| i.value.as_str())
            .collect::<Vec<_>>()
            .join(" ");

        doc!(
            s.id => place.id.to_string(),
            s.name => place.name.clone(),
            s.alternate_name => place.alternate_name.clone().unwrap_or_default(),
            s.keywords => kw,
            s.locality => locality,
            s.identifiers => idents,
            s.gln => place.global_location_number.clone().unwrap_or_default(),
        )
    }

    /// Apply a batch of upserts and deletions in one writer commit, then
    /// reload the reader.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the writer cannot be created,
    /// adding a document fails, or committing or reloading fails.
    pub fn apply_changes(&self, upserts: &[Place], deletes: &[String]) -> Result<()> {
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        for place_id in deletes {
            writer.delete_term(self.id_term(place_id));
        }
        for place in upserts {
            writer.delete_term(self.id_term(&place.id.to_string()));
            writer
                .add_document(self.document(place))
                .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        }
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.index.reload()?;
        Ok(())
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

    /// The term matching exactly one place's document.
    fn id_term(&self, id: &str) -> Term {
        Term::from_field_text(self.index.schema().id, id)
    }

    /// Wait for the single writer.
    fn lock_writer(&self) -> WriteGuard {
        self.write_lock.acquire()
    }

    /// Index one place, replacing any document with the same id.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if acquiring the writer, adding the
    /// document, committing, or reloading the reader fails.
    pub fn index_place(&self, place: &Place) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        writer.delete_term(self.id_term(&place.id.to_string()));
        writer
            .add_document(self.document(place))
            .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// Full-text search over name + `alternate_name` + keywords + locality +
    /// identifiers.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the query fails to parse or the
    /// search itself fails.
    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let query = self.exact_query(query_str)?;
        self.collect_ids(&searcher, query.as_ref(), limit)
    }

    /// Fuzzy search — tolerates typos. A query that tokenises to nothing
    /// returns an empty result rather than an error.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the underlying search fails.
    pub fn fuzzy_search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let Some(query) = self.fuzzy_query(query_str) else {
            return Ok(Vec::new());
        };
        self.collect_ids(&searcher, query.as_ref(), limit)
    }

    /// One page of hits **plus the true total**: `(ids, total)`.
    ///
    /// The total comes from Tantivy's `Count` collector rather than the
    /// page length. The REST surface no longer reports it (a cursor page
    /// sends `Link: rel="next"` instead, `agents/share/restful.md`), but
    /// diagnostics and tests still read it. `fuzzy` selects the
    /// same two retrieval routes [`search`](Self::search) /
    /// [`fuzzy_search`](Self::fuzzy_search) expose.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the query fails to parse or the
    /// underlying search fails.
    pub fn search_page(
        &self,
        query_str: &str,
        fuzzy: bool,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<String>, usize)> {
        let searcher = self.index.reader().searcher();
        let query = if fuzzy {
            let Some(q) = self.fuzzy_query(query_str) else {
                return Ok((Vec::new(), 0));
            };
            q
        } else {
            self.exact_query(query_str)?
        };
        // Ask for the whole prefix up to the page end, then skip: Tantivy
        // has no "start at N" collector. The offset comes only from a signed
        // cursor, so it is never past the hits a caller has already walked.
        let wanted = offset.saturating_add(limit).max(1);
        let s = self.index.schema();
        let (top, total) = searcher
            .search(
                query.as_ref(),
                &(TopDocs::with_limit(wanted).order_by_score(), Count),
            )
            .map_err(|e| crate::Error::Search(format!("search: {e}")))?;
        let mut ids = Vec::new();
        for (_score, addr) in top.into_iter().skip(offset) {
            let doc: TantivyDocument = searcher
                .doc(addr)
                .map_err(|e| crate::Error::Search(format!("retrieve doc: {e}")))?;
            if let Some(v) = doc.get_first(s.id)
                && let Some(t) = v.as_str()
            {
                ids.push(t.to_string());
            }
        }
        Ok((ids, total))
    }

    /// Build the exact/full-text query over name + `alternate_name` +
    /// keywords + locality + identifiers.
    fn exact_query(&self, query_str: &str) -> Result<Box<dyn Query>> {
        let s = self.index.schema();
        let parser = QueryParser::for_index(
            self.index.index(),
            vec![
                s.name,
                s.alternate_name,
                s.keywords,
                s.locality,
                s.identifiers,
            ],
        );
        parser
            .parse_query(query_str)
            .map_err(|e| crate::Error::Search(format!("parse query: {e}")))
    }

    /// Build the fuzzy (typo-tolerant) query, or `None` when the input
    /// tokenises to nothing.
    fn fuzzy_query(&self, query_str: &str) -> Option<Box<dyn Query>> {
        let s = self.index.schema();
        let tokens = tokenise(query_str);
        if tokens.is_empty() {
            return None;
        }
        let fields = [s.name, s.alternate_name, s.keywords, s.locality];
        let mut sub: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for t in &tokens {
            for f in fields {
                let term = Term::from_field_text(f, t);
                sub.push((Occur::Should, Box::new(FuzzyTermQuery::new(term, 2, true))));
            }
        }
        Some(Box::new(BooleanQuery::new(sub)))
    }

    /// Blocking query used by the duplicate detector: fuzzy name match.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the underlying search fails.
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

    /// Delete a place from the index by id.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if acquiring the writer, committing
    /// the delete, or reloading the reader fails.
    pub fn delete_place(&self, place_id: &str) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let s = self.index.schema();
        let term = Term::from_field_text(s.id, place_id);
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
    /// Returns [`crate::Error::Search`] if reading the index stats fails.
    pub fn stats(&self) -> Result<IndexStats> {
        self.index.stats()
    }

    /// Force the reader to observe the latest committed segments.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the reader reload fails.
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

/// Split a query string into lowercase alphanumeric tokens, dropping
/// empties.
fn tokenise(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// [`SearchEngine::index_place`] on the blocking pool. The write waits for
/// the writer lock and commits to disk, which must not hold a runtime
/// thread (AUD-M21).
///
/// # Errors
///
/// As [`SearchEngine::index_place`], or when the blocking task fails.
pub async fn index_off_runtime(engine: &std::sync::Arc<SearchEngine>, place: &Place) -> Result<()> {
    let (engine, place) = (std::sync::Arc::clone(engine), place.clone());
    tokio::task::spawn_blocking(move || engine.index_place(&place))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

/// [`SearchEngine::delete_place`] on the blocking pool, as
/// [`index_off_runtime`].
///
/// # Errors
///
/// As [`SearchEngine::delete_place`], or when the blocking task fails.
pub async fn delete_off_runtime(engine: &std::sync::Arc<SearchEngine>, id: &str) -> Result<()> {
    let (engine, id) = (std::sync::Arc::clone(engine), id.to_string());
    tokio::task::spawn_blocking(move || engine.delete_place(&id))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

#[cfg(test)]
mod tests {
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

        let record = place("Held");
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

    fn place(name: &str) -> Place {
        Place::new(name)
    }

    /// Indexing a place again replaces its document: the old name stops
    /// matching and the place is listed once (`tasks.md` AUD-G9).
    #[test]
    fn indexing_a_place_again_replaces_the_document() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let mut record = place("Harbour");
        eng.index_place(&record).unwrap();
        record.name = "Quay".to_string();
        eng.index_place(&record).unwrap();
        assert_eq!(eng.search("Harbour", 10).unwrap(), Vec::<String>::new());
        assert_eq!(eng.search("Quay", 10).unwrap(), vec![record.id.to_string()]);
    }

    /// A rebuild that is abandoned, as when a record cannot be read, leaves
    /// the old index in place.
    #[test]
    fn an_abandoned_rebuild_changes_nothing() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let record = place("Harbour");
        eng.index_place(&record).unwrap();
        drop(eng.rebuild().unwrap());
        eng.index_place(&place("Quay")).unwrap();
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
        let places: Vec<Place> = (0..8).map(|i| place(&format!("Harbour {i}"))).collect();
        std::thread::scope(|scope| {
            let writes: Vec<_> = places
                .iter()
                .map(|p| scope.spawn(|| eng.index_place(p)))
                .collect();
            for write in writes {
                write.join().unwrap().expect("concurrent index write");
            }
        });
        assert_eq!(eng.search("Harbour", 50).unwrap().len(), places.len());
    }

    /// A place is indexed and found by an exact full-text query.
    #[test]
    fn index_and_exact_search() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let p = place("Central Park");
        eng.index_place(&p).unwrap();
        let hits = eng.search("Central Park", 10).unwrap();
        assert_eq!(hits, vec![p.id.to_string()]);
    }

    /// Fuzzy search finds a place despite a single-character typo.
    #[test]
    fn fuzzy_search_tolerates_typo() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let p = place("Yellowstone");
        eng.index_place(&p).unwrap();
        let hits = eng.fuzzy_search("Yellowstoen", 10).unwrap();
        assert_eq!(hits, vec![p.id.to_string()]);
    }

    /// `search_page` reports the true total (ignoring the page window)
    /// A single "word" (no internal separator) longer than Tantivy's
    /// default tokenizer's 40-character `RemoveLongFilter` cutoff is
    /// dropped at index time — silently, exactly like a stop word — so
    /// it can never be found even by an exact query for the same
    /// string. Pinned because it is a sharp edge for anyone building a
    /// "unique token" test fixture by concatenating a prefix directly
    /// against a 32-hex-character UUID with no separator (an easy
    /// mistake: `format!("Prefix{}", Uuid::new_v4().simple())` reliably
    /// produces a >40-char single token).
    #[test]
    fn overlong_single_token_is_not_indexed() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        // 11 + 32 = 43 chars, no separator: one token, over the cutoff.
        let overlong = format!("Offsetville{}", "a1b2c3d4e5f60708090a0b0c0d0e0f10");
        assert_eq!(overlong.len(), 43);
        eng.index_place(&place(&overlong)).unwrap();
        assert_eq!(
            eng.search(&overlong, 10).unwrap(),
            Vec::<String>::new(),
            "an over-length single token must not be findable — it was never indexed"
        );
        // The same prefix, separated so it tokenises into two ≤40-char
        // terms, IS findable — the fix a caller should reach for.
        let dir2 = TempDir::new().unwrap();
        let eng2 = SearchEngine::new(dir2.path()).unwrap();
        let separated = format!("Offsetville-{}", "a1b2c3d4e5f60708090a0b0c0d0e0f10");
        let p = place(&separated);
        eng2.index_place(&p).unwrap();
        assert_eq!(eng2.search(&separated, 10).unwrap(), vec![p.id.to_string()]);
    }

    /// and `offset` skips the requested number of results.
    #[test]
    fn search_page_offset_skips_and_reports_total() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        for n in ["Park One", "Park Two", "Park Three"] {
            eng.index_place(&place(n)).unwrap();
        }
        let (page0, total0) = eng.search_page("Park", false, 2, 0).unwrap();
        assert_eq!(page0.len(), 2);
        assert_eq!(total0, 3);
        let (page1, total1) = eng.search_page("Park", false, 2, 2).unwrap();
        assert_eq!(page1.len(), 1);
        assert_eq!(total1, 3);
        // The two pages together cover every hit exactly once (no overlap,
        // nothing missed).
        let mut all: Vec<String> = page0.into_iter().chain(page1).collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 3);
    }

    /// An offset at or past the total returns an empty page, not an error.
    #[test]
    fn search_page_offset_past_total_is_empty() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        eng.index_place(&place("Solo Park")).unwrap();
        let (page, total) = eng.search_page("Park", false, 10, 5).unwrap();
        assert!(page.is_empty());
        assert_eq!(total, 1);
    }

    /// Deleting a place removes it from the index document count.
    #[test]
    fn delete_removes_from_index() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let p = place("Hyde Park");
        eng.index_place(&p).unwrap();
        assert_eq!(eng.stats().unwrap().num_docs, 1);
        eng.delete_place(&p.id.to_string()).unwrap();
        assert_eq!(eng.stats().unwrap().num_docs, 0);
    }

    /// `tokenise` splits on punctuation and drops blanks.
    #[test]
    fn tokenise_handles_punctuation() {
        assert_eq!(tokenise("Central-Park"), vec!["central", "park"]);
        assert_eq!(tokenise("   "), Vec::<String>::new());
    }
}
