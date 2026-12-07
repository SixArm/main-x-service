//! Full-text person search backed by the Tantivy index.
//!
//! `SearchEngine` wraps a `PersonIndex` and is the only type the
//! rest of the service touches. It flattens a `Person` into a Tantivy
//! document, supports plain, fuzzy, and name+year ("blocking") queries,
//! and keeps the reader fresh after each write so create/update/merge
//! handlers see their own writes immediately.
//!
//! Search returns person *IDs* (as strings); callers then hydrate the
//! full records from the repository. Index internals (schema, stats,
//! reader/writer lifecycle) live in [`index`](crate::search::index); the query helpers live in
//! [`query`](crate::search::query).
//!
//! Examples are omitted here because constructing an engine requires an
//! on-disk index directory (typically a `tempfile::tempdir()` in tests);
//! see the module test suite for end-to-end usage.

use std::path::Path;
use tantivy::{
    collector::TopDocs,
    doc,
    query::{BooleanQuery, FuzzyTermQuery, Occur, Query, QueryParser},
    schema::{Term, Value},
};

use crate::Result;
use crate::models::Person;

/// Tantivy index wrapper: schema, reader/writer, and stats.
pub mod index;
/// Query-building helpers for the search engine.
pub mod query;
mod write_lock;

use write_lock::{WriteGuard, WriteLock};

pub use index::{IndexStats, PersonIndex, PersonIndexSchema};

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
    pub fn add(&mut self, person: &Person) -> Result<()> {
        let doc = SearchEngine::build_document(self.engine.index.schema(), person);
        self.writer
            .add_document(doc)
            .map_err(|e| crate::Error::Search(format!("Failed to add document: {e}")))?;
        Ok(())
    }

    /// Swap the replacement in.
    ///
    /// # Errors
    /// Returns [`crate::Error::Search`] if the commit or reload fails.
    pub fn commit(mut self) -> Result<()> {
        self.writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit: {e}")))?;
        self.engine.index.reload()
    }
}

/// Full-text search engine over indexed [`Person`] records.
///
/// Owns a [`PersonIndex`] and exposes index/search/delete operations.
/// All search methods return person IDs as strings. Writes are serialized by
/// `write_lock` because Tantivy allows only one active `IndexWriter` per
/// index directory at a time, allowing inline handlers and the background
/// catch-up synchronizer to share the same `SearchEngine` safely.
pub struct SearchEngine {
    /// The underlying Tantivy index wrapper.
    index: PersonIndex,
    /// Mutex serializing writer acquisition across concurrent tasks.
    write_lock: std::sync::Arc<WriteLock>,
}

impl SearchEngine {
    /// Open the index at `index_path`, creating it if absent.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the index cannot be opened or created at `index_path`.
    pub fn new<P: AsRef<Path>>(index_path: P) -> Result<Self> {
        std::fs::create_dir_all(index_path.as_ref())
            .map_err(|e| crate::Error::Search(format!("ensure index dir: {e}")))?;
        let index = PersonIndex::create_or_open(index_path.as_ref())?;
        let write_lock = WriteLock::for_directory(index_path.as_ref());
        Ok(Self { index, write_lock })
    }

    fn lock_writer(&self) -> WriteGuard {
        self.write_lock.acquire()
    }

    fn build_document(schema: &PersonIndexSchema, person: &Person) -> tantivy::TantivyDocument {
        // Build full name ("Given Family") for the tokenized full_name field.
        let full_name = person.full_name();

        // Space-join given names into one tokenized text value.
        let given_names = person.name.given.join(" ");

        // Flatten identifiers to `type:value` tokens (e.g. `mrn:12345`)
        // so the tokenizer indexes both the scheme and the value.
        let identifiers: Vec<String> = person
            .identifiers
            .iter()
            .map(|id| format!("{}:{}", id.identifier_type, id.value))
            .collect();
        let identifiers_str = identifiers.join(" ");

        // Only the primary (first) address feeds the index; absent
        // address means empty strings rather than skipping the fields.
        let (postal_code, city, state) = if let Some(addr) = person.addresses.first() {
            (
                addr.postal_code.clone().unwrap_or_default(),
                addr.city.clone().unwrap_or_default(),
                addr.state.clone().unwrap_or_default(),
            )
        } else {
            (String::new(), String::new(), String::new())
        };

        doc!(
            schema.id => person.id.to_string(),
            schema.family_name => person.name.family.clone(),
            schema.given_names => given_names,
            schema.full_name => full_name,
            schema.birth_date => person.birth_date.map_or_default(|d| d.to_string()),
            schema.gender => format!("{:?}", person.gender).to_lowercase(),
            schema.postal_code => postal_code,
            schema.city => city,
            schema.state => state,
            schema.identifiers => identifiers_str,
            schema.active => if person.active { "true" } else { "false" },
        )
    }

    /// Upsert a single person, committing and reloading so the new
    /// document is immediately searchable and replaces any prior version.
    ///
    /// Flattens the structured [`Person`] into the flat Tantivy document
    /// shape declared by [`PersonIndexSchema`]: name parts are
    /// space-joined into tokenizable text, the first address supplies the
    /// geographic fields, and each identifier becomes a `type:value`
    /// token. Deletes any existing document with the same `id`, adds the
    /// fresh document, commits, and reloads the reader so the write is
    /// visible to a search issued on the next line.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be locked or
    /// created, the document cannot be added, the commit fails, or the
    /// reader reload fails.
    pub fn index_person(&self, person: &Person) -> Result<()> {
        let _guard = self.lock_writer();
        // 50 MiB write buffer for a single-document write; small but
        // far larger than one document needs.
        let mut writer = self.index.writer(50)?;
        let schema = self.index.schema();

        let term = Term::from_field_text(schema.id, &person.id.to_string());
        writer.delete_term(term);

        let doc = Self::build_document(schema, person);
        writer
            .add_document(doc)
            .map_err(|e| crate::Error::Search(format!("Failed to add document: {e}")))?;

        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit: {e}")))?;

        // Force reader to pick up the new segment so a search issued
        // immediately after this call (as the create / update / merge
        // handlers do via the audit-then-search dance in the e2e
        // suite) sees the new record. Without this the default
        // `OnCommitWithDelay` policy lets queries observe a stale view.
        self.index.reload()?;
        Ok(())
    }

    /// Upsert many persons in one writer batch (single commit), then
    /// reload the reader.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be locked or
    /// created, a document fails to index, or the commit/reload fails.
    pub fn index_persons(&self, persons: &[Person]) -> Result<()> {
        if persons.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(100)?;
        let schema = self.index.schema();

        for person in persons {
            let term = Term::from_field_text(schema.id, &person.id.to_string());
            writer.delete_term(term);
            let doc = Self::build_document(schema, person);
            writer
                .add_document(doc)
                .map_err(|e| crate::Error::Search(format!("Failed to add document: {e}")))?;
        }

        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit: {e}")))?;

        self.index.reload()?;
        Ok(())
    }

    /// Atomically apply a batch of upserts and deletions in one writer
    /// commit, then reload the reader.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be locked or
    /// created, adding a document fails, or committing/reloading fails.
    pub fn apply_changes(&self, upserts: &[Person], deletes: &[String]) -> Result<()> {
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let schema = self.index.schema();

        for person_id in deletes {
            let term = Term::from_field_text(schema.id, person_id);
            writer.delete_term(term);
        }

        for person in upserts {
            let term = Term::from_field_text(schema.id, &person.id.to_string());
            writer.delete_term(term);
            let doc = Self::build_document(schema, person);
            writer
                .add_document(doc)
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
    /// Returns [`crate::Error::Search`] if another process holds the index.
    pub fn rebuild(&self) -> Result<Rebuild<'_>> {
        let lock = self.lock_writer();
        let writer = self.index.writer(100)?;
        writer
            .delete_all_documents()
            .map_err(|e| crate::Error::Search(format!("Failed to clear: {e}")))?;
        Ok(Rebuild {
            engine: self,
            writer,
            _lock: lock,
        })
    }

    /// Run a parsed query across name and identifier fields, returning
    /// up to `limit` matching person IDs.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if query parsing or the Tantivy search fails.
    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let schema = self.index.schema();

        // Create query parser for name and identifier fields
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

        let mut person_ids = Vec::new();
        for (_score, doc_address) in top_docs {
            let retrieved_doc: tantivy::TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| crate::Error::Search(format!("Failed to retrieve document: {e}")))?;

            if let Some(id_value) = retrieved_doc.get_first(schema.id)
                && let Some(id_text) = id_value.as_str()
            {
                person_ids.push(id_text.to_string());
            }
        }

        Ok(person_ids)
    }

    /// Search for persons with fuzzy matching.
    ///
    /// Multi-token queries (e.g. `"E2E_search_test"` which the default
    /// text tokenizer splits as `["e2e", "search", "test"]`) are
    /// supported: each alphanumeric run becomes its own `FuzzyTermQuery`
    /// with edit distance 2, combined with `Occur::Should`, and any
    /// match across `family_name`, `given_names`, or `full_name`
    /// counts. A query that tokenizes to nothing returns an empty
    /// result rather than an error.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the Tantivy search fails.
    pub fn fuzzy_search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let schema = self.index.schema();

        // Split on non-alphanumeric runs (matches the default Tantivy
        // SimpleTokenizer behaviour) and lowercase (matches the default
        // LowerCaseFilter that TEXT fields apply at index time).
        let tokens: Vec<String> = query_str
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect();

        if tokens.is_empty() {
            return Ok(Vec::new());
        }

        let fuzzy_fields = [schema.family_name, schema.given_names, schema.full_name];
        let mut subqueries: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for token in &tokens {
            for field in fuzzy_fields {
                let term = Term::from_field_text(field, token);
                subqueries.push((Occur::Should, Box::new(FuzzyTermQuery::new(term, 2, true))));
            }
        }

        let bool_query = BooleanQuery::new(subqueries);
        let top_docs = searcher
            .search(&bool_query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| crate::Error::Search(format!("Fuzzy search failed: {e}")))?;

        let mut person_ids = Vec::new();
        for (_score, doc_address) in top_docs {
            let retrieved_doc: tantivy::TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| crate::Error::Search(format!("Failed to retrieve document: {e}")))?;

            if let Some(id_value) = retrieved_doc.get_first(schema.id)
                && let Some(id_text) = id_value.as_str()
            {
                person_ids.push(id_text.to_string());
            }
        }

        Ok(person_ids)
    }

    /// Fuzzy-match a family name, optionally boosted by birth year, for
    /// candidate "blocking" in the matching pipeline.
    ///
    /// The family name is tokenized and each run becomes an
    /// edit-distance-2 fuzzy clause; a present `birth_year` is added as a
    /// `Should` clause so same-year records rank higher without
    /// excluding others.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the Tantivy search fails.
    pub fn search_by_name_and_year(
        &self,
        family_name: &str,
        birth_year: Option<i32>,
        limit: usize,
    ) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let schema = self.index.schema();

        // Build fuzzy query for family name. The `family_name` field
        // is TEXT, so the indexer lowercases + splits on
        // non-alphanumeric. FuzzyTermQuery does NOT pre-process its
        // term — we have to match the indexer's normalisation
        // ourselves. For underscored or compound family names
        // (`"E2E_seed_…"`) we fan out one fuzzy clause per
        // alphanumeric run so duplicate detection finds them.
        let tokens: Vec<String> = family_name
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let name_query: Box<dyn Query> = if tokens.len() == 1 {
            Box::new(FuzzyTermQuery::new(
                Term::from_field_text(schema.family_name, &tokens[0]),
                2,
                true,
            ))
        } else {
            let subqueries: Vec<(Occur, Box<dyn Query>)> = tokens
                .iter()
                .map(|t| {
                    let q: Box<dyn Query> = Box::new(FuzzyTermQuery::new(
                        Term::from_field_text(schema.family_name, t),
                        2,
                        true,
                    ));
                    (Occur::Should, q)
                })
                .collect();
            Box::new(BooleanQuery::new(subqueries))
        };

        // If birth year provided, add it to the query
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

        let mut person_ids = Vec::new();
        for (_score, doc_address) in top_docs {
            let retrieved_doc: tantivy::TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| crate::Error::Search(format!("Failed to retrieve document: {e}")))?;

            if let Some(id_value) = retrieved_doc.get_first(schema.id)
                && let Some(id_text) = id_value.as_str()
            {
                person_ids.push(id_text.to_string());
            }
        }

        Ok(person_ids)
    }

    /// Delete the indexed document with the given person ID, then
    /// reload the reader.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be created or the delete commit/reload fails.
    pub fn delete_person(&self, person_id: &str) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let schema = self.index.schema();

        let term = Term::from_field_text(schema.id, person_id);
        writer.delete_term(term);

        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("Failed to commit deletion: {e}")))?;

        self.index.reload()?;
        Ok(())
    }

    /// Return index statistics (e.g. document count).
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the underlying index stats lookup fails.
    pub fn stats(&self) -> Result<IndexStats> {
        self.index.stats()
    }

    /// Merge index segments to reclaim space and speed queries.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be locked or segment merging fails.
    pub fn optimize(&self) -> Result<()> {
        let _guard = self.lock_writer();
        self.index.optimize()
    }

    /// Force the reader to observe the latest committed segments.
    ///
    /// Useful in tests (and after writes) to guarantee a subsequent
    /// query sees freshly indexed documents.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the reader reload fails.
    pub fn reload(&self) -> Result<()> {
        self.index.reload()
    }
}

/// [`SearchEngine::index_person`] on the blocking pool. The write waits for
/// the writer lock and commits to disk, which must not hold a runtime
/// thread (AUD-M21).
///
/// # Errors
///
/// As [`SearchEngine::index_person`], or when the blocking task fails.
pub async fn index_off_runtime(
    engine: &std::sync::Arc<SearchEngine>,
    person: &Person,
) -> Result<()> {
    let (engine, person) = (std::sync::Arc::clone(engine), person.clone());
    tokio::task::spawn_blocking(move || engine.index_person(&person))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

/// [`SearchEngine::delete_person`] on the blocking pool, as
/// [`index_off_runtime`].
///
/// # Errors
///
/// As [`SearchEngine::delete_person`], or when the blocking task fails.
pub async fn delete_off_runtime(engine: &std::sync::Arc<SearchEngine>, id: &str) -> Result<()> {
    let (engine, id) = (std::sync::Arc::clone(engine), id.to_string());
    tokio::task::spawn_blocking(move || engine.delete_person(&id))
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

        let record = crate::models::Person::new(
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

    /// Build a minimal male person with the given name and birth date.
    fn create_test_person(family: &str, given: &str, birth_date: Option<NaiveDate>) -> Person {
        Person {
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

    /// An indexed person is found by an exact family-name query.
    #[test]
    fn test_index_and_search_person() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let person = create_test_person("Smith", "John", None);
        engine.index_person(&person).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document

        let results = engine.search("Smith", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], person.id.to_string());
    }

    /// A typo'd query (Smyth) still finds the indexed Smith via fuzzy search.
    #[test]
    fn test_fuzzy_search() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let person = create_test_person("Smith", "John", None);
        engine.index_person(&person).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document

        // Fuzzy search with typo
        let results = engine.fuzzy_search("Smyth", 10).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], person.id.to_string());
    }

    /// Bulk indexing three persons yields a document count of three.
    #[test]
    fn test_bulk_indexing() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let persons = vec![
            create_test_person("Smith", "John", None),
            create_test_person("Johnson", "Jane", None),
            create_test_person("Williams", "Bob", None),
        ];

        engine.index_persons(&persons).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new documents

        let stats = engine.stats().unwrap();
        assert_eq!(stats.num_docs, 3);
    }

    /// Deleting an indexed person removes it from search results.
    #[test]
    fn test_delete_person() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let person = create_test_person("Smith", "John", None);
        let person_id = person.id.to_string();

        engine.index_person(&person).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document
        assert_eq!(engine.stats().unwrap().num_docs, 1);

        engine.delete_person(&person_id).unwrap();
        engine.reload().unwrap(); // Ensure reader sees deletion

        let results = engine.search("Smith", 10).unwrap();
        assert_eq!(results.len(), 0);
    }

    /// Name+year blocking search finds the matching record.
    #[test]
    fn test_search_by_name_and_year() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let dob = Some(NaiveDate::from_ymd_opt(1980, 1, 15).unwrap());
        let person = create_test_person("Smith", "John", dob);
        engine.index_person(&person).unwrap();
        engine.reload().unwrap(); // Ensure reader sees new document

        let results = engine
            .search_by_name_and_year("Smith", Some(1980), 10)
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], person.id.to_string());
    }

    /// Re-indexing the same person UUID replaces the stale document rather than duplicating it.
    #[test]
    fn test_update_person_replaces_stale_document() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let mut person = create_test_person("Smith", "John", None);
        engine.index_person(&person).unwrap();
        assert_eq!(engine.search("Smith", 10).unwrap().len(), 1);

        person.name.family = "Jones".to_string();
        engine.index_person(&person).unwrap();

        assert!(engine.search("Smith", 10).unwrap().is_empty());
        assert_eq!(
            engine.search("Jones", 10).unwrap(),
            vec![person.id.to_string()]
        );
        assert_eq!(engine.stats().unwrap().num_docs, 1);
    }

    /// Mixed batch upserts and deletes commit atomically in a single writer pass.
    #[test]
    fn test_apply_changes_upserts_and_deletes_atomically() {
        let temp_dir = TempDir::new().unwrap();
        let engine = SearchEngine::new(temp_dir.path()).unwrap();

        let mut p1 = create_test_person("Alpha", "One", None);
        let p2 = create_test_person("Beta", "Two", None);
        engine.index_persons(&[p1.clone(), p2.clone()]).unwrap();

        p1.name.family = "Gamma".to_string();
        let p3 = create_test_person("Delta", "Three", None);
        engine
            .apply_changes(&[p1.clone(), p3.clone()], &[p2.id.to_string()])
            .unwrap();

        assert!(engine.search("Alpha", 10).unwrap().is_empty());
        assert!(engine.search("Beta", 10).unwrap().is_empty());
        assert_eq!(engine.search("Gamma", 10).unwrap(), vec![p1.id.to_string()]);
        assert_eq!(engine.search("Delta", 10).unwrap(), vec![p3.id.to_string()]);
        assert_eq!(engine.stats().unwrap().num_docs, 2);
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
