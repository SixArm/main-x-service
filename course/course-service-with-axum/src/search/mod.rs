//! Tantivy-backed search index.
//!
//! Mirrors the family-wide pattern: open / create at a directory path,
//! index on every CRUD write, force `reload()` after each commit so
//! reads observe the new segment immediately. The duplicate detector
//! blocks candidates via `search_by_name_and_provider`.

use std::path::Path;

use tantivy::{
    TantivyDocument,
    collector::TopDocs,
    doc,
    query::{BooleanQuery, FuzzyTermQuery, Occur, Query, QueryParser, TermQuery},
    schema::{IndexRecordOption, Term, Value},
};

use crate::Result;
use crate::models::Course;

pub mod index;

mod write_lock;

pub use index::{CourseIndex, CourseIndexSchema, IndexStats};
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
    pub fn add(&mut self, course: &Course) -> Result<()> {
        self.writer
            .add_document(self.engine.document(course))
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

/// High-level search facade over a [`CourseIndex`]. Owns the index and
/// exposes the indexing + query operations the service needs.
pub struct SearchEngine {
    /// Held across each write: Tantivy allows one writer per directory.
    write_lock: std::sync::Arc<WriteLock>,
    /// The underlying Tantivy index wrapper.
    index: CourseIndex,
    /// Filesystem path the index lives at (for diagnostics / reopen).
    pub index_path: String,
}

impl SearchEngine {
    /// Open or create the index under `path`, creating the directory if
    /// it does not yet exist.
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the directory cannot be created or
    /// the index cannot be opened/created.
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self> {
        let p = path.as_ref();
        std::fs::create_dir_all(p)
            .map_err(|e| crate::Error::Search(format!("ensure index dir: {e}")))?;
        let index = CourseIndex::create_or_open(p)?;
        let write_lock = WriteLock::for_directory(p);
        Ok(Self {
            write_lock,
            index,
            index_path: p.to_string_lossy().into_owned(),
        })
    }

    /// The index document for one course.
    fn document(&self, course: &Course) -> TantivyDocument {
        let s = self.index.schema();

        let alt = course.alternate_names.join(" ");
        let kw = course.keywords.join(" ");
        let teaches = course.teaches.join(" ");
        let idents: String = course
            .identifiers
            .iter()
            .map(|i| i.value.as_str())
            .collect::<Vec<_>>()
            .join(" ");

        doc!(
            s.id => course.id.to_string(),
            s.name => course.name.clone(),
            s.alternate_names => alt,
            s.course_code => course.course_code.clone().unwrap_or_default(),
            s.provider_id => course.provider_id.map_or_default(|p| p.to_string()),
            s.provider_name => String::new(),
            s.keywords => kw,
            s.teaches => teaches,
            s.identifiers => idents,
            s.active => if course.active { "true" } else { "false" },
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

    /// Wait for the single writer.
    fn lock_writer(&self) -> WriteGuard {
        self.write_lock.acquire()
    }

    /// Index one course, replacing any document already held for its id.
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the writer cannot be acquired or
    /// the commit fails.
    pub fn index_course(&self, course: &Course) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        writer.delete_term(self.id_term(&course.id.to_string()));
        writer
            .add_document(self.document(course))
            .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// The term matching exactly one course's document.
    fn id_term(&self, id: &str) -> Term {
        Term::from_field_text(self.index.schema().id, id)
    }

    /// Apply a batch of upserts and deletions in one writer commit, then
    /// reload the reader.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the writer cannot be created,
    /// adding a document fails, or committing or reloading fails.
    pub fn apply_changes(&self, upserts: &[Course], deletes: &[String]) -> Result<()> {
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        for course_id in deletes {
            writer.delete_term(self.id_term(course_id));
        }
        for course in upserts {
            writer.delete_term(self.id_term(&course.id.to_string()));
            writer
                .add_document(self.document(course))
                .map_err(|e| crate::Error::Search(format!("add document: {e}")))?;
        }
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// Full-text search over name + `alternate_names` + keywords +
    /// teaches + identifiers.
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the query fails to parse or the
    /// search fails.
    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let parser = QueryParser::for_index(
            self.index.index(),
            vec![
                s.name,
                s.alternate_names,
                s.keywords,
                s.teaches,
                s.identifiers,
            ],
        );
        let query = parser
            .parse_query(query_str)
            .map_err(|e| crate::Error::Search(format!("parse query: {e}")))?;
        self.collect_ids(&searcher, query.as_ref(), limit)
    }

    /// Fuzzy search — tolerates typos. Multi-token queries decompose
    /// into one `FuzzyTermQuery` per (token × field), combined with
    /// `Occur::Should`. A query that tokenises to nothing returns an
    /// empty result rather than an error (matches the person-service
    /// behaviour).
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the search fails.
    pub fn fuzzy_search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let tokens: Vec<String> = tokenise(query_str);
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let fields = [s.name, s.alternate_names, s.keywords, s.teaches];
        let mut sub: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for t in &tokens {
            for f in fields {
                let term = Term::from_field_text(f, t);
                sub.push((Occur::Should, Box::new(FuzzyTermQuery::new(term, 2, true))));
            }
        }
        let q = BooleanQuery::new(sub);
        self.collect_ids(&searcher, &q, limit)
    }

    /// Blocking query used by the duplicate detector. Fuzzy name match
    /// AND-combined with an exact `provider_id` filter when supplied.
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the search fails.
    pub fn search_by_name_and_provider(
        &self,
        name: &str,
        provider_id: Option<uuid::Uuid>,
        limit: usize,
    ) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let tokens = tokenise(name);
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let name_query: Box<dyn Query> = if tokens.len() == 1 {
            Box::new(FuzzyTermQuery::new(
                Term::from_field_text(s.name, &tokens[0]),
                2,
                true,
            ))
        } else {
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
            Box::new(BooleanQuery::new(sub))
        };

        let final_q: Box<dyn Query> = if let Some(pid) = provider_id {
            let pid_term = Term::from_field_text(s.provider_id, &pid.to_string());
            let pid_q: Box<dyn Query> =
                Box::new(TermQuery::new(pid_term, IndexRecordOption::Basic));
            Box::new(BooleanQuery::new(vec![
                (Occur::Must, name_query),
                (Occur::Must, pid_q),
            ]))
        } else {
            name_query
        };

        self.collect_ids(&searcher, final_q.as_ref(), limit)
    }

    /// Delete a course from the index by id.
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the delete commit fails.
    pub fn delete_course(&self, course_id: &str) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let s = self.index.schema();
        let term = Term::from_field_text(s.id, course_id);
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
    /// Returns [`enum@crate::Error`] if index stats cannot be read.
    pub fn stats(&self) -> Result<IndexStats> {
        self.index.stats()
    }

    /// Force the reader to observe the latest committed segments.
    ///
    /// # Errors
    ///
    /// Returns [`enum@crate::Error`] if the reader fails to reload.
    pub fn reload(&self) -> Result<()> {
        self.index.reload()
    }

    /// Run `query` and project the top `limit` hits down to their stored
    /// `id` strings, dropping any document missing an `id`.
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
/// empties. Underscores and punctuation act as separators (so
/// `"CS101_intro"` yields `["cs101", "intro"]`).
fn tokenise(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// [`SearchEngine::index_course`] on the blocking pool. The write waits for
/// the writer lock and commits to disk, which must not hold a runtime
/// thread (AUD-M21).
///
/// # Errors
///
/// As [`SearchEngine::index_course`], or when the blocking task fails.
pub async fn index_off_runtime(
    engine: &std::sync::Arc<SearchEngine>,
    course: &Course,
) -> Result<()> {
    let (engine, course) = (std::sync::Arc::clone(engine), course.clone());
    tokio::task::spawn_blocking(move || engine.index_course(&course))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

/// [`SearchEngine::delete_course`] on the blocking pool, as
/// [`index_off_runtime`].
///
/// # Errors
///
/// As [`SearchEngine::delete_course`], or when the blocking task fails.
pub async fn delete_off_runtime(engine: &std::sync::Arc<SearchEngine>, id: &str) -> Result<()> {
    let (engine, id) = (std::sync::Arc::clone(engine), id.to_string());
    tokio::task::spawn_blocking(move || engine.delete_course(&id))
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

        let record = course("Held");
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

    /// Test fixture: a minimal course with the given name.
    fn course(name: &str) -> Course {
        Course::new(name)
    }

    /// Indexing a course again replaces its document (`tasks.md` AUD-G9).
    #[test]
    fn indexing_a_course_again_replaces_the_document() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let mut record = course("Harbour");
        eng.index_course(&record).unwrap();
        record.name = "Quay".to_string();
        eng.index_course(&record).unwrap();
        assert_eq!(eng.search("Harbour", 10).unwrap(), Vec::<String>::new());
        assert_eq!(eng.search("Quay", 10).unwrap(), vec![record.id.to_string()]);
    }

    /// A rebuild that is abandoned, as when a record cannot be read, leaves
    /// the old index in place.
    #[test]
    fn an_abandoned_rebuild_changes_nothing() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let record = course("Harbour");
        eng.index_course(&record).unwrap();
        drop(eng.rebuild().unwrap());
        eng.index_course(&course("Quay")).unwrap();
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
        let records: Vec<Course> = (0..8).map(|i| course(&format!("Harbour {i}"))).collect();
        std::thread::scope(|scope| {
            let writes: Vec<_> = records
                .iter()
                .map(|r| scope.spawn(|| eng.index_course(r)))
                .collect();
            for write in writes {
                write.join().unwrap().expect("concurrent index write");
            }
        });
        assert_eq!(eng.search("Harbour", 50).unwrap().len(), records.len());
    }

    /// A course is indexed and found by an exact full-text query.
    #[test]
    fn index_and_exact_search() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let c = course("Introduction to Computer Science");
        eng.index_course(&c).unwrap();
        let hits = eng.search("Computer Science", 10).unwrap();
        assert_eq!(hits, vec![c.id.to_string()]);
    }

    /// Fuzzy search finds a course despite a single-character typo.
    #[test]
    fn fuzzy_search_tolerates_typo() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let c = course("Algorithms");
        eng.index_course(&c).unwrap();
        let hits = eng.fuzzy_search("Algoritms", 10).unwrap();
        assert_eq!(hits, vec![c.id.to_string()]);
    }

    /// The blocking query returns only the course under the requested provider.
    #[test]
    fn blocking_query_filters_by_provider() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let p1 = uuid::Uuid::new_v4();
        let p2 = uuid::Uuid::new_v4();

        let mut a = course("Linear Algebra");
        a.provider_id = Some(p1);
        let mut b = course("Linear Algebra");
        b.provider_id = Some(p2);

        eng.index_course(&a).unwrap();
        eng.index_course(&b).unwrap();

        let hits = eng
            .search_by_name_and_provider("Linear Algebra", Some(p1), 10)
            .unwrap();
        assert_eq!(hits, vec![a.id.to_string()]);
    }

    /// Deleting a course removes it from the index document count.
    #[test]
    fn delete_removes_from_index() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let c = course("Discrete Math");
        eng.index_course(&c).unwrap();
        assert_eq!(eng.stats().unwrap().num_docs, 1);
        eng.delete_course(&c.id.to_string()).unwrap();
        assert_eq!(eng.stats().unwrap().num_docs, 0);
    }

    /// `tokenise` splits on underscores/punctuation and drops blanks.
    #[test]
    fn tokenise_handles_underscores_and_punctuation() {
        assert_eq!(tokenise("CS101_intro"), vec!["cs101", "intro"]);
        assert_eq!(tokenise("   "), Vec::<String>::new());
    }
}
