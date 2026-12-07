//! Full-text search over worker records, backed by Tantivy.
//!
//! [`SearchEngine`](crate::search::SearchEngine) wraps a
//! [`WorkerIndex`](crate::search::index::WorkerIndex) and exposes index/search
//! operations used by the REST search endpoint and by the matching layer's
//! candidate-blocking step. Indexed fields include the names, birth date,
//! gender, primary-address components, and identifiers; see
//! [`index`](crate::search::index) for the schema.
//!
//! Searches return worker-ID strings; the caller hydrates full records from
//! the repository. The index is kept in sync with database writes by the
//! handlers that call [`index_worker`](crate::search::SearchEngine::index_worker) and
//! [`delete_worker`](crate::search::SearchEngine::delete_worker).

use std::path::Path;
use tantivy::TantivyDocument;
use tantivy::{
    collector::TopDocs,
    doc,
    query::{BooleanQuery, FuzzyTermQuery, Occur, Query, QueryParser},
    schema::{Term, Value},
};

use crate::Result;
use crate::models::Worker;

pub mod index;
pub mod query;

mod write_lock;

pub use index::{IndexStats, WorkerIndex, WorkerIndexSchema};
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
    pub fn add(&mut self, worker: &Worker) -> Result<()> {
        self.writer
            .add_document(self.engine.document(worker))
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

/// Search engine for worker records.
///
/// A thin wrapper over [`WorkerIndex`] (the Tantivy index plus reader/writer
/// handles) that translates [`Worker`] domain records into index documents
/// and translates query hits back into worker-ID strings. The REST search
/// endpoint and the matching layer's candidate-blocking step both call into
/// this type. Construct one per index directory via [`SearchEngine::new`].
pub struct SearchEngine {
    /// Held across each write: Tantivy allows one writer per directory.
    write_lock: std::sync::Arc<WriteLock>,
    /// The underlying Tantivy index, schema, reader, and writer factory.
    index: WorkerIndex,
}

impl SearchEngine {
    /// Opens the Tantivy index at `index_path`, creating it (and the schema)
    /// if the directory does not yet hold one. Returns an error if the index
    /// cannot be created or opened.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the index directory cannot be
    /// created, opened, or its reader built.
    pub fn new<P: AsRef<Path>>(index_path: P) -> Result<Self> {
        std::fs::create_dir_all(index_path.as_ref())
            .map_err(|e| crate::Error::Search(format!("ensure index dir: {e}")))?;
        let index = WorkerIndex::create_or_open(index_path.as_ref())?;
        let write_lock = WriteLock::for_directory(index_path.as_ref());
        Ok(Self { write_lock, index })
    }

    /// The index document for one worker.
    fn document(&self, worker: &Worker) -> TantivyDocument {
        let schema = self.index.schema();

        // Build full name ("Given Family") for the free-text name field.
        let full_name = worker.full_name();

        // Join the given-name list into a single searchable field.
        let given_names = worker.name.given.join(" ");

        // Flatten identifiers to "TYPE:value" tokens so a search for either
        // the type or the value matches.
        let identifiers: Vec<String> = worker
            .identifiers
            .iter()
            .map(|id| format!("{}:{}", id.identifier_type, id.value))
            .collect();
        let identifiers_str = identifiers.join(" ");

        // Only the first (primary) address is indexed; missing components
        // become empty strings rather than absent fields.
        let (postal_code, city, state) = if let Some(addr) = worker.addresses.first() {
            (
                addr.postal_code.clone().unwrap_or_default(),
                addr.city.clone().unwrap_or_default(),
                addr.state.clone().unwrap_or_default(),
            )
        } else {
            (String::new(), String::new(), String::new())
        };

        // Assemble the Tantivy document from the schema field handles. Every
        // field is stored as text: birth date as an ISO string, gender as the
        // lower-cased Debug name, and active as "true"/"false" — Tantivy holds
        // no native date/bool columns in this schema, so all filters are
        // exact-match string terms.
        doc!(
            schema.id => worker.id.to_string(),
            schema.family_name => worker.name.family.clone(),
            schema.given_names => given_names,
            schema.full_name => full_name,
            schema.birth_date => worker.birth_date.map_or_default(|d| d.to_string()),
            schema.gender => format!("{:?}", worker.gender).to_lowercase(),
            schema.postal_code => postal_code,
            schema.city => city,
            schema.state => state,
            schema.identifiers => identifiers_str,
            schema.worker_type => worker.worker_type.as_ref().map_or_default(std::string::ToString::to_string),
            schema.active => if worker.active { "true" } else { "false" },
        )
    }

    /// Apply a batch of upserts and deletions in one writer commit, then
    /// reload the reader.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be created,
    /// adding a document fails, or committing or reloading fails.
    pub fn apply_changes(&self, upserts: &[Worker], deletes: &[String]) -> Result<()> {
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        for worker_id in deletes {
            writer.delete_term(self.id_term(worker_id));
        }
        for worker in upserts {
            writer.delete_term(self.id_term(&worker.id.to_string()));
            writer
                .add_document(self.document(worker))
                .map_err(|e| crate::Error::Search(format!("Failed to add document: {e}")))?;
        }
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit: {e}")))?;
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

    /// The term matching exactly one worker's document.
    fn id_term(&self, id: &str) -> Term {
        Term::from_field_text(self.index.schema().id, id)
    }

    /// Wait for the single writer.
    fn lock_writer(&self) -> WriteGuard {
        self.write_lock.acquire()
    }

    /// Adds a single `worker` to the index, replacing any document with the
    /// same id, and commits immediately so the
    /// document is durable.
    ///
    /// The worker is flattened into the index schema: family name, joined
    /// given names, full name, birth date (as a string), lower-cased gender,
    /// the primary address's postal code / city / state, a space-joined
    /// `type:value` list of identifiers, worker type, and active flag. For
    /// bulk loads prefer [`index_workers`](Self::index_workers), which commits
    /// once for the whole batch.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be created, the
    /// document cannot be added, or the commit fails.
    pub fn index_worker(&self, worker: &Worker) -> Result<()> {
        // 50 MB writer heap; the writer is dropped at end of scope after commit.
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        writer.delete_term(self.id_term(&worker.id.to_string()));
        writer
            .add_document(self.document(worker))
            .map_err(|e| crate::Error::Search(format!("Failed to add document: {e}")))?;

        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit: {e}")))?;

        // Read-your-writes: the reader reloads on commit only after a
        // delay, so without this the next request's duplicate check did
        // not see a worker created a moment before.
        self.index.reload()?;

        Ok(())
    }

    /// Indexes a slice of workers in one writer session, committing only once
    /// at the end. Preferred over repeated [`index_worker`](Self::index_worker)
    /// calls for initial loads or re-indexing, as a single commit is far
    /// cheaper than one per document.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be created, any
    /// document cannot be added, or the final commit fails.
    pub fn index_workers(&self, workers: &[Worker]) -> Result<()> {
        // Larger 100 MB heap for batch throughput.
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(100)?;

        for worker in workers {
            writer.delete_term(self.id_term(&worker.id.to_string()));
            writer
                .add_document(self.document(worker))
                .map_err(|e| crate::Error::Search(format!("Failed to add document: {e}")))?;
        }

        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit: {e}")))?;

        // Read-your-writes: the reader reloads on commit only after a
        // delay, so without this the next request's duplicate check did
        // not see a worker created a moment before.
        self.index.reload()?;

        Ok(())
    }

    /// Runs a full-text query over the name and identifier fields and returns
    /// up to `limit` matching worker-ID strings, ranked by relevance.
    ///
    /// `query_str` uses Tantivy's [`QueryParser`] syntax (supports boolean
    /// operators, field prefixes, etc.). The caller hydrates full [`Worker`]
    /// records from the repository using the returned IDs. For typo-tolerant
    /// lookups use [`fuzzy_search`](Self::fuzzy_search).
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if `query_str` fails to parse, the
    /// search fails, or a matched document cannot be retrieved.
    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let schema = self.index.schema();

        // Search across the free-text name fields and the identifier tokens.
        let query_parser = QueryParser::for_index(
            self.index.index(),
            vec![
                schema.full_name,
                schema.family_name,
                schema.given_names,
                schema.identifiers,
            ],
        );

        let query = query_parser
            .parse_query(query_str)
            .map_err(|e| crate::Error::Search(format!("Failed to parse query: {e}")))?;

        let top_docs = searcher
            .search(&query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| crate::Error::Search(format!("Search failed: {e}")))?;

        // Resolve each hit's stored `id` field into a worker-ID string.
        let mut worker_ids = Vec::new();
        for (_score, doc_address) in top_docs {
            let retrieved_doc: tantivy::TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| crate::Error::Search(format!("Failed to retrieve document: {e}")))?;

            if let Some(id_value) = retrieved_doc.get_first(schema.id)
                && let Some(id_text) = id_value.as_str()
            {
                worker_ids.push(id_text.to_string());
            }
        }

        Ok(worker_ids)
    }

    /// Performs a typo-tolerant search on the family name, returning up to
    /// `limit` worker-ID strings.
    ///
    /// Uses a Tantivy [`FuzzyTermQuery`] with a Levenshtein edit distance of
    /// `2` and prefix matching enabled, so "Smyth" matches "Smith". Useful
    /// when the input may contain spelling errors.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the search fails or a matched
    /// document cannot be retrieved.
    pub fn fuzzy_search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let schema = self.index.schema();

        let fuzzy_query = self.fuzzy_family_query(query_str)?;

        let top_docs = searcher
            .search(
                fuzzy_query.as_ref(),
                &TopDocs::with_limit(limit).order_by_score(),
            )
            .map_err(|e| crate::Error::Search(format!("Fuzzy search failed: {e}")))?;

        // Resolve each hit's stored `id` field into a worker-ID string.
        let mut worker_ids = Vec::new();
        for (_score, doc_address) in top_docs {
            let retrieved_doc: tantivy::TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| crate::Error::Search(format!("Failed to retrieve document: {e}")))?;

            if let Some(id_value) = retrieved_doc.get_first(schema.id)
                && let Some(id_text) = id_value.as_str()
            {
                worker_ids.push(id_text.to_string());
            }
        }

        Ok(worker_ids)
    }

    /// A query matching workers whose family name shares at least one word
    /// with `text`, each word within an edit distance that grows with its
    /// length, ranked by how many words match.
    ///
    /// `text` is split with the field's own tokenizer, so it is compared
    /// word for word with what was indexed. Comparing the whole string as
    /// one term, as this did, never matched a family name of more than one
    /// word. Words of up to two characters must match exactly and words of
    /// up to five may differ by one edit.
    fn fuzzy_family_query(&self, text: &str) -> Result<Box<dyn Query>> {
        let schema = self.index.schema();
        let mut tokenizer = self
            .index
            .index()
            .tokenizer_for_field(schema.family_name)
            .map_err(|e| crate::Error::Search(format!("family-name tokenizer: {e}")))?;
        let mut stream = tokenizer.token_stream(text);
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        while stream.advance() {
            let word = &stream.token().text;
            let distance = match word.chars().count() {
                0..=2 => 0,
                3..=5 => 1,
                _ => 2,
            };
            let term = Term::from_field_text(schema.family_name, word);
            clauses.push((
                Occur::Should,
                Box::new(FuzzyTermQuery::new(term, distance, true)),
            ));
        }
        Ok(Box::new(BooleanQuery::new(clauses)))
    }

    /// Blocking query for the matching layer: finds candidate workers by a
    /// fuzzy family-name match, optionally boosted by birth year.
    ///
    /// The family name is matched with edit distance 2 (a `Must` clause); when
    /// `birth_year` is supplied it is added as a `Should` clause so matching
    /// years rank higher without excluding name-only matches. Returns up to
    /// `limit` worker-ID strings — a reduced candidate set the matcher then
    /// scores precisely.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the combined query search fails or
    /// a matched document cannot be retrieved. A `birth_year` that fails to
    /// parse is not an error — the query falls back to name-only.
    pub fn search_by_name_and_year(
        &self,
        family_name: &str,
        birth_year: Option<i32>,
        limit: usize,
    ) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let schema = self.index.schema();

        // Required clause: fuzzy family-name match, word by word.
        let name_query = self.fuzzy_family_query(family_name)?;

        // When a birth year is given, OR it in as a `Should` clause so it
        // boosts ranking but does not filter out name-only matches.
        let final_query: Box<dyn Query> = if let Some(year) = birth_year {
            let year_str = year.to_string();
            let year_query_parser =
                QueryParser::for_index(self.index.index(), vec![schema.birth_date]);

            if let Ok(year_query) = year_query_parser.parse_query(&year_str) {
                Box::new(BooleanQuery::new(vec![
                    (Occur::Must, name_query),
                    (Occur::Should, year_query),
                ]))
            } else {
                // If the year fails to parse as a query, fall back to name only.
                name_query
            }
        } else {
            name_query
        };

        let top_docs = searcher
            .search(
                final_query.as_ref(),
                &TopDocs::with_limit(limit).order_by_score(),
            )
            .map_err(|e| crate::Error::Search(format!("Search failed: {e}")))?;

        // Resolve each hit's stored `id` field into a worker-ID string.
        let mut worker_ids = Vec::new();
        for (_score, doc_address) in top_docs {
            let retrieved_doc: tantivy::TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| crate::Error::Search(format!("Failed to retrieve document: {e}")))?;

            if let Some(id_value) = retrieved_doc.get_first(schema.id)
                && let Some(id_text) = id_value.as_str()
            {
                worker_ids.push(id_text.to_string());
            }
        }

        Ok(worker_ids)
    }

    /// Removes the worker whose `id` field equals `worker_id` from the index,
    /// committing the deletion. Called when a record is soft-deleted or merged
    /// away so it no longer appears in search results.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be created or the
    /// deletion commit fails.
    pub fn delete_worker(&self, worker_id: &str) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let schema = self.index.schema();

        // Delete by exact term on the unique `id` field.
        let term = Term::from_field_text(schema.id, worker_id);
        writer.delete_term(term);

        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit deletion: {e}")))?;

        // Read-your-writes: the reader reloads on commit only after a
        // delay, so without this the next request's duplicate check did
        // not see a worker created a moment before.
        self.index.reload()?;

        Ok(())
    }

    /// Returns index statistics (e.g. the live document count) from the
    /// underlying [`WorkerIndex`].
    ///
    /// # Errors
    ///
    /// Propagates any [`crate::Error::Search`] from the underlying index.
    pub fn stats(&self) -> Result<IndexStats> {
        self.index.stats()
    }

    /// Merges the index segments to reclaim space and improve query speed.
    /// Delegates to the underlying [`WorkerIndex`].
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the merge cannot be completed.
    pub fn optimize(&self) -> Result<()> {
        self.index.optimize()
    }

    /// Forces the index reader to pick up the latest committed documents.
    ///
    /// Tantivy readers are eventually consistent, so a commit is not
    /// immediately visible to searches. Tests call this after indexing to
    /// guarantee the just-written documents are searchable.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the reader fails to reload.
    pub fn reload(&self) -> Result<()> {
        self.index.reload()
    }
}

/// [`SearchEngine::index_worker`] on the blocking pool. The write waits for
/// the writer lock and commits to disk, which must not hold a runtime
/// thread (AUD-M21).
///
/// # Errors
///
/// As [`SearchEngine::index_worker`], or when the blocking task fails.
pub async fn index_off_runtime(
    engine: &std::sync::Arc<SearchEngine>,
    worker: &Worker,
) -> Result<()> {
    let (engine, worker) = (std::sync::Arc::clone(engine), worker.clone());
    tokio::task::spawn_blocking(move || engine.index_worker(&worker))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

/// [`SearchEngine::delete_worker`] on the blocking pool, as
/// [`index_off_runtime`].
///
/// # Errors
///
/// As [`SearchEngine::delete_worker`], or when the blocking task fails.
pub async fn delete_off_runtime(engine: &std::sync::Arc<SearchEngine>, id: &str) -> Result<()> {
    let (engine, id) = (std::sync::Arc::clone(engine), id.to_string());
    tokio::task::spawn_blocking(move || engine.delete_worker(&id))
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

        let record = crate::models::Worker::new(
            crate::models::HumanName {
                use_type: None,
                family: "Held".to_string(),
                given: vec!["Ann".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            crate::models::Gender::Unknown,
        );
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

    /// No request handler, bulk job or retention sweep writes the index on a
    /// runtime thread (AUD-M21, AUD-M26): they go through the `_off_runtime`
    /// functions. Test modules, which end their files, are not looked at.
    #[test]
    fn async_code_writes_the_index_off_the_runtime() {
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
                    let code = code.split("#[cfg(test)]mod").next().unwrap_or_default();
                    if ["search_engine.", "search."].iter().any(|engine| {
                        [
                            "index_person(",
                            "index_worker(",
                            "delete_person(",
                            "delete_worker(",
                        ]
                        .iter()
                        .any(|write| code.contains(&format!("{engine}{write}")))
                    }) {
                        found.push(path);
                    }
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        scan(&src.join("api"), &mut found);
        scan(&src.join("controllers"), &mut found);
        scan(&src.join("bulk"), &mut found);
        scan(&src.join("compliance"), &mut found);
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
    use crate::models::{Gender, HumanName};
    use chrono::{NaiveDate, Utc};
    use tempfile::TempDir;
    use uuid::Uuid;

    /// Builds a minimal active worker with the given name and optional birth
    /// date; all other fields are empty/default for focused search tests.
    fn create_test_worker(family: &str, given: &str, birth_date: Option<NaiveDate>) -> Worker {
        Worker {
            id: Uuid::new_v4(),
            identifiers: vec![],
            active: true,
            name: HumanName {
                use_type: None,
                family: family.to_string(),
                given: vec![given.to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            additional_names: vec![],
            telecom: vec![],
            gender: Gender::Male,
            worker_type: None,
            birth_date,
            tax_id: None,
            documents: vec![],
            emergency_contacts: vec![],
            deceased: false,
            deceased_datetime: None,
            addresses: vec![],
            marital_status: None,
            multiple_birth: None,
            photo: vec![],
            managing_organization: None,
            links: vec![],
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    /// Indexing a worker again replaces their document: the old name stops
    /// matching and the worker is listed once (`tasks.md` AUD-G9).
    #[test]
    fn indexing_a_worker_again_replaces_the_document() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let mut record = create_test_worker("Harbour", "Ann", None);
        eng.index_worker(&record).unwrap();
        record.name.family = "Quay".to_string();
        eng.index_worker(&record).unwrap();
        eng.index_workers(std::slice::from_ref(&record)).unwrap();
        assert_eq!(eng.search("Harbour", 10).unwrap(), Vec::<String>::new());
        assert_eq!(eng.search("Quay", 10).unwrap(), vec![record.id.to_string()]);
    }

    /// A rebuild that is abandoned, as when a record cannot be read, leaves
    /// the old index in place.
    #[test]
    fn an_abandoned_rebuild_changes_nothing() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let record = create_test_worker("Harbour", "Ann", None);
        eng.index_worker(&record).unwrap();
        drop(eng.rebuild().unwrap());
        eng.index_worker(&create_test_worker("Quay", "Ann", None))
            .unwrap();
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
        let records: Vec<Worker> = (0..8)
            .map(|i| create_test_worker(&format!("Harbour{i}"), "Ann", None))
            .collect();
        std::thread::scope(|scope| {
            let writes: Vec<_> = records
                .iter()
                .map(|r| scope.spawn(|| eng.index_worker(r)))
                .collect();
            for write in writes {
                write.join().unwrap().expect("concurrent index write");
            }
        });
        for record in &records {
            let family = record.name.family.clone();
            assert_eq!(eng.search(&family, 5).unwrap(), vec![record.id.to_string()]);
        }
    }

    /// Blocking finds a worker by a family name of more than one word, and
    /// by that name with a typo. It searched the whole name as one term,
    /// which the tokenized field never holds, so "van der Berg" found
    /// nothing and the duplicate check on create never fired for it.
    #[test]
    fn name_blocking_finds_a_multi_word_family_name() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let worker = create_test_worker("van der Berg", "Anna", None);
        engine.index_worker(&worker).unwrap();
        for probe in ["van der Berg", "Van Der Berg", "van der Bergh"] {
            let ids = engine.search_by_name_and_year(probe, None, 10).unwrap();
            assert_eq!(ids, vec![worker.id.to_string()], "{probe}");
        }
        assert_eq!(
            engine.fuzzy_search("Garcia Lopez", 10).unwrap(),
            Vec::<String>::new()
        );
    }

    /// A worker indexed a moment ago is visible to the next search with no
    /// explicit reload: the duplicate check on create depends on it.
    #[test]
    fn a_write_is_visible_to_the_next_search_without_a_reload() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let worker = create_test_worker("Okonkwo", "Chidi", None);
        engine.index_worker(&worker).unwrap();
        assert_eq!(
            engine.search_by_name_and_year("Okonkwo", None, 10).unwrap(),
            vec![worker.id.to_string()]
        );
        engine.delete_worker(&worker.id.to_string()).unwrap();
        assert!(engine.fuzzy_search("Okonkwo", 10).unwrap().is_empty());
    }

    /// Indexing then searching a family name returns that worker's ID.
    #[test]
    fn test_index_and_search_worker() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let worker = create_test_worker("Smith", "John", None);
        engine.index_worker(&worker).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document

        let results = engine.search("Smith", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], worker.id.to_string());
    }

    /// Fuzzy search tolerates a typo ("Smyth" finds "Smith").
    #[test]
    fn test_fuzzy_search() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let worker = create_test_worker("Smith", "John", None);
        engine.index_worker(&worker).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document

        // Fuzzy search with typo
        let results = engine.fuzzy_search("Smyth", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], worker.id.to_string());
    }

    /// Bulk indexing three workers yields a document count of three.
    #[test]
    fn test_bulk_indexing() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let workers = vec![
            create_test_worker("Smith", "John", None),
            create_test_worker("Johnson", "Jane", None),
            create_test_worker("Williams", "Bob", None),
        ];

        engine.index_workers(&workers).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new documents

        let stats = engine.stats().unwrap();
        assert_eq!(stats.num_docs, 3);
    }

    /// Deleting an indexed worker removes it from subsequent search results.
    #[test]
    fn test_delete_worker() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let worker = create_test_worker("Smith", "John", None);
        let worker_id = worker.id.to_string();

        engine.index_worker(&worker).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document
        assert_eq!(engine.stats().unwrap().num_docs, 1);

        engine.delete_worker(&worker_id).unwrap();
        engine.reload().unwrap(); // Ensure reader sees deletion

        let results = engine.search("Smith", 10).unwrap();
        assert_eq!(results.len(), 0);
    }

    /// Name-plus-year blocking returns the matching worker's ID.
    #[test]
    fn test_search_by_name_and_year() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let dob = Some(chrono::NaiveDate::from_ymd_opt(1980, 1, 15).unwrap());
        let worker = create_test_worker("Smith", "John", dob);
        engine.index_worker(&worker).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document

        let results = engine
            .search_by_name_and_year("Smith", Some(1980), 10)
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], worker.id.to_string());
    }
}

#[cfg(test)]
mod index_directory_tests {
    use super::SearchEngine;

    /// A new install, or a fresh checkout, has no index directory yet.
    #[test]
    fn a_missing_index_directory_is_created() {
        let base = tempfile::tempdir().expect("tempdir");
        let path = base.path().join("data").join("search_index");

        SearchEngine::new(&path).expect("the engine opens");

        assert!(path.join("meta.json").exists());
    }
}
