//! Event full-text search over an embedded Tantivy index.
//!
//! [`SearchEngine`] is the high-level
//! facade used by the API and matching layers. It wraps an
//! [`EventIndex`] (the low-level
//! schema + reader/writer in [`index`]) and offers
//! free-text, fuzzy, date-range, and combined name+date queries plus
//! indexing and deletion. Documents are flattened from the rich
//! [`Event`] aggregate by the private `build_doc`
//! helper; queries return matching event-id strings.
//!
//! Heavy I/O setup (a Tantivy index lives on disk) means the examples
//! here are described in prose rather than as runnable doctests; see the
//! `#[cfg(test)]` module for usage against a `tempfile::TempDir`.

use std::path::Path;
use tantivy::{
    collector::TopDocs,
    doc,
    query::{BooleanQuery, FuzzyTermQuery, Occur, Query, QueryParser},
    schema::{Term, Value},
};

use crate::Result;
use crate::models::{Event, Location, Party};

pub mod index;
pub mod query;

mod write_lock;

pub use index::{EventIndex, EventIndexSchema, IndexStats};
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
    pub fn add(&mut self, event: &Event) -> Result<()> {
        self.writer
            .add_document(build_doc(event, self.engine.index.schema()))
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

/// High-level facade over the Tantivy [`EventIndex`].
pub struct SearchEngine {
    /// Held across each write: Tantivy allows one writer per directory.
    write_lock: std::sync::Arc<WriteLock>,
    /// The underlying index (schema + reader/writer).
    index: EventIndex,
}

impl SearchEngine {
    /// Open (or create) the index at `index_path` and wrap it.
    ///
    /// # Errors
    ///
    /// Returns an error if the index directory cannot be created or the
    /// index cannot be opened.
    pub fn new<P: AsRef<Path>>(index_path: P) -> Result<Self> {
        std::fs::create_dir_all(index_path.as_ref())
            .map_err(|e| crate::Error::Search(format!("ensure index dir: {e}")))?;
        let index = EventIndex::create_or_open(index_path.as_ref())?;
        let write_lock = WriteLock::for_directory(index_path.as_ref());
        Ok(Self { write_lock, index })
    }

    /// Apply a batch of upserts and deletions in one writer commit, then
    /// reload the reader.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Search`] if the writer cannot be created,
    /// adding a document fails, or committing or reloading fails.
    pub fn apply_changes(&self, upserts: &[Event], deletes: &[String]) -> Result<()> {
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(());
        }
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        for event_id in deletes {
            writer.delete_term(self.id_term(event_id));
        }
        let schema = self.index.schema();
        for event in upserts {
            writer.delete_term(self.id_term(&event.id.to_string()));
            writer
                .add_document(build_doc(event, schema))
                .map_err(|e| crate::Error::Search(format!("add_document: {e}")))?;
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

    /// The term matching exactly one event's document.
    fn id_term(&self, id: &str) -> Term {
        Term::from_field_text(self.index.schema().id, id)
    }

    /// Wait for the single writer.
    fn lock_writer(&self) -> WriteGuard {
        self.write_lock.acquire()
    }

    /// Add one event to the index, replacing any document with the same id.
    ///
    /// # Errors
    ///
    /// Returns an error if the document cannot be written or the commit
    /// fails.
    pub fn index_event(&self, event: &Event) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let s = self.index.schema();
        writer.delete_term(self.id_term(&event.id.to_string()));
        let d = build_doc(event, s);
        writer
            .add_document(d)
            .map_err(|e| crate::Error::Search(format!("add_document: {e}")))?;
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        // Read-your-writes: the reader reloads on commit only after a
        // delay, so without this the next request's duplicate check did
        // not see an event created a moment before.
        self.index.reload()?;
        Ok(())
    }

    /// Bulk index. Single commit at the end.
    ///
    /// # Errors
    ///
    /// Returns an error if any document cannot be written or the commit
    /// fails.
    pub fn index_events(&self, events: &[Event]) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(100)?;
        let s = self.index.schema();
        for event in events {
            writer.delete_term(self.id_term(&event.id.to_string()));
            writer
                .add_document(build_doc(event, s))
                .map_err(|e| crate::Error::Search(format!("add_document: {e}")))?;
        }
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit: {e}")))?;
        // Read-your-writes: the reader reloads on commit only after a
        // delay, so without this the next request's duplicate check did
        // not see an event created a moment before.
        self.index.reload()?;
        Ok(())
    }

    /// Free-text search across name / description / keywords /
    /// `alternate_names` / organizer / performer / `identifier_value`.
    ///
    /// # Errors
    ///
    /// Returns an error if the query cannot be parsed or executed.
    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let parser = QueryParser::for_index(
            self.index.index(),
            vec![
                s.name,
                s.alternate_names,
                s.description,
                s.keywords,
                s.organizer_name,
                s.performer_name,
                s.identifier_value,
            ],
        );
        let query = parser
            .parse_query(query_str)
            .map_err(|e| crate::Error::Search(format!("parse_query: {e}")))?;
        let top = searcher
            .search(&query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| crate::Error::Search(format!("search: {e}")))?;
        Ok(extract_ids(&searcher, s.id, &top))
    }

    /// A query matching events whose name shares at least one word with
    /// `text`, each word within an edit distance that grows with its
    /// length, ranked by how many words match.
    ///
    /// `text` is split with the `name` field's own tokenizer, so it is
    /// compared word for word with what was indexed. Comparing the whole
    /// string as one term, as this did, never matched a name of more than
    /// one word. Words of up to two characters must match exactly and
    /// words of up to five may differ by one edit, so a short word does
    /// not match every other short word in the index.
    fn fuzzy_name_query(&self, text: &str) -> Result<Box<dyn Query>> {
        let s = self.index.schema();
        let mut tokenizer = self
            .index
            .index()
            .tokenizer_for_field(s.name)
            .map_err(|e| crate::Error::Search(format!("name tokenizer: {e}")))?;
        let mut stream = tokenizer.token_stream(text);
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        while stream.advance() {
            let word = &stream.token().text;
            let distance = match word.chars().count() {
                0..=2 => 0,
                3..=5 => 1,
                _ => 2,
            };
            let term = Term::from_field_text(s.name, word);
            clauses.push((
                Occur::Should,
                Box::new(FuzzyTermQuery::new(term, distance, true)),
            ));
        }
        Ok(Box::new(BooleanQuery::new(clauses)))
    }

    /// Fuzzy search on the event title, word by word.
    ///
    /// # Errors
    ///
    /// Returns an error if the search cannot be executed.
    pub fn fuzzy_search(&self, query_str: &str, limit: usize) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let query = self.fuzzy_name_query(query_str)?;
        let top = searcher
            .search(query.as_ref(), &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| crate::Error::Search(format!("fuzzy_search: {e}")))?;
        Ok(extract_ids(&searcher, s.id, &top))
    }

    /// Filter by a `start_date` range (inclusive). Either bound may
    /// be `None` for unbounded.
    ///
    /// # Errors
    ///
    /// Returns an error if the range query cannot be parsed or executed.
    pub fn search_by_date_range(
        &self,
        from_yyyy_mm_dd: Option<&str>,
        to_yyyy_mm_dd: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        // We approximate a range filter by parsing a query string of
        // the form `start_date:[from TO to]`.
        let from = from_yyyy_mm_dd.unwrap_or("*");
        let to = to_yyyy_mm_dd.unwrap_or("*");
        let query_str = format!("start_date:[{from} TO {to}]");
        let parser = QueryParser::for_index(self.index.index(), vec![s.start_date]);
        let query = parser
            .parse_query(&query_str)
            .map_err(|e| crate::Error::Search(format!("parse range: {e}")))?;
        let top = searcher
            .search(&query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| crate::Error::Search(format!("search range: {e}")))?;
        Ok(extract_ids(&searcher, s.id, &top))
    }

    /// Combined name + date filter (used by the matching layer as a
    /// blocking step).
    ///
    /// # Errors
    ///
    /// Returns an error if the combined query cannot be executed.
    pub fn search_by_name_and_date(
        &self,
        name: &str,
        date_yyyy_mm_dd: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>> {
        let searcher = self.index.reader().searcher();
        let s = self.index.schema();
        let name_q = self.fuzzy_name_query(name)?;
        let final_q: Box<dyn Query> = if let Some(date) = date_yyyy_mm_dd {
            let parser = QueryParser::for_index(self.index.index(), vec![s.start_date]);
            if let Ok(date_q) = parser.parse_query(date) {
                Box::new(BooleanQuery::new(vec![
                    (Occur::Must, name_q),
                    (Occur::Should, date_q),
                ]))
            } else {
                name_q
            }
        } else {
            name_q
        };
        let top = searcher
            .search(
                final_q.as_ref(),
                &TopDocs::with_limit(limit).order_by_score(),
            )
            .map_err(|e| crate::Error::Search(format!("search name+date: {e}")))?;
        Ok(extract_ids(&searcher, s.id, &top))
    }

    /// Remove an event from the index by its id string.
    ///
    /// # Errors
    ///
    /// Returns an error if the delete commit fails.
    pub fn delete_event(&self, event_id: &str) -> Result<()> {
        let _guard = self.lock_writer();
        let mut writer = self.index.writer(50)?;
        let s = self.index.schema();
        let term = Term::from_field_text(s.id, event_id);
        writer.delete_term(term);
        writer
            .commit()
            .map_err(|e| crate::Error::Search(format!("commit delete: {e}")))?;
        self.index.reload()?;
        Ok(())
    }

    /// Return index statistics (document count, …).
    ///
    /// # Errors
    ///
    /// Returns an error if the index cannot be read.
    pub fn stats(&self) -> Result<IndexStats> {
        self.index.stats()
    }

    /// Merge index segments to reclaim space and speed up reads.
    ///
    /// # Errors
    ///
    /// Returns an error if the segment merge fails.
    pub fn optimize(&self) -> Result<()> {
        self.index.optimize()
    }

    /// Reload the reader so recently committed writes become visible.
    ///
    /// # Errors
    ///
    /// Returns an error if the reader cannot be reloaded.
    pub fn reload(&self) -> Result<()> {
        self.index.reload()
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// Flatten an [`Event`] aggregate into a Tantivy document, joining
/// multi-valued fields into space-separated strings and summarizing
/// locations/parties into searchable text fields.
fn build_doc(event: &Event, s: &EventIndexSchema) -> tantivy::TantivyDocument {
    let alternate_names = event.alternate_names.join(" ");
    let keywords = event.keywords.join(" ");
    let languages = event.in_language.join(" ");
    let identifier_values = event
        .identifiers
        .iter()
        .map(|id| id.value.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let (loc_name, loc_city, loc_country, loc_url) = summarize_locations(&event.location);
    let organizer_name = parties_names(&event.organizers);
    let performer_name = parties_names(&event.performers);
    let start_date = event.start_date.format("%Y-%m-%d").to_string();
    let end_date = event
        .end_date
        .map_or_default(|d| d.format("%Y-%m-%d").to_string());
    let description = event.description.clone().unwrap_or_default();

    doc!(
        s.id => event.id.to_string(),
        s.name => event.name.clone(),
        s.alternate_names => alternate_names,
        s.description => description,
        s.keywords => keywords,
        s.start_date => start_date,
        s.end_date => end_date,
        s.event_status => serde_plain(&event.event_status),
        s.event_attendance_mode => serde_plain(&event.event_attendance_mode),
        s.event_type => serde_plain(&event.event_type),
        s.in_language => languages,
        s.location_name => loc_name,
        s.location_city => loc_city,
        s.location_country => loc_country,
        s.location_url => loc_url,
        s.organizer_name => organizer_name,
        s.performer_name => performer_name,
        s.identifier_value => identifier_values,
        s.active => if event.active { "true" } else { "false" },
    )
}

/// Join all party names into one space-separated, searchable string.
fn parties_names(parties: &[Party]) -> String {
    parties
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Collapse a `Vec<Location>` into four space-joined searchable strings:
/// `(names, cities, countries, urls)`, dispatched per variant.
fn summarize_locations(locs: &[Location]) -> (String, String, String, String) {
    let mut names = Vec::new();
    let mut cities = Vec::new();
    let mut countries = Vec::new();
    let mut urls = Vec::new();
    for l in locs {
        match l {
            Location::Place(p) => {
                names.push(p.name.clone());
                if let Some(ref addr) = p.address {
                    if let Some(c) = &addr.city {
                        cities.push(c.clone());
                    }
                    if let Some(c) = &addr.country {
                        countries.push(c.clone());
                    }
                }
                if let Some(u) = &p.url {
                    urls.push(u.clone());
                }
            }
            Location::PostalAddress(addr) => {
                if let Some(c) = &addr.city {
                    cities.push(c.clone());
                }
                if let Some(c) = &addr.country {
                    countries.push(c.clone());
                }
            }
            Location::Virtual(v) => {
                if let Some(n) = &v.name {
                    names.push(n.clone());
                }
                urls.push(v.url.clone());
            }
            Location::Text { value } => names.push(value.clone()),
        }
    }
    (
        names.join(" "),
        cities.join(" "),
        countries.join(" "),
        urls.join(" "),
    )
}

/// Serialize an enum to its serde-default lowercase string form.
fn serde_plain<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|x| x.as_str().map(std::string::ToString::to_string))
        .unwrap_or_default()
}

/// Pull the stored `id` string from each scored hit, skipping any
/// document that fails to load or lacks the field.
fn extract_ids(
    searcher: &tantivy::Searcher,
    id_field: tantivy::schema::Field,
    docs: &[(f32, tantivy::DocAddress)],
) -> Vec<String> {
    let mut ids = Vec::new();
    for (_, addr) in docs {
        let doc: tantivy::TantivyDocument = match searcher.doc(*addr) {
            Ok(d) => d,
            Err(_) => continue,
        };
        if let Some(v) = doc.get_first(id_field)
            && let Some(s) = v.as_str()
        {
            ids.push(s.to_string());
        }
    }
    ids
}

/// [`SearchEngine::index_event`] on the blocking pool. The write waits for
/// the writer lock and commits to disk, which must not hold a runtime
/// thread (AUD-M21).
///
/// # Errors
///
/// As [`SearchEngine::index_event`], or when the blocking task fails.
pub async fn index_off_runtime(engine: &std::sync::Arc<SearchEngine>, event: &Event) -> Result<()> {
    let (engine, event) = (std::sync::Arc::clone(engine), event.clone());
    tokio::task::spawn_blocking(move || engine.index_event(&event))
        .await
        .map_err(|e| crate::Error::Search(format!("index task failed: {e}")))?
}

/// [`SearchEngine::delete_event`] on the blocking pool, as
/// [`index_off_runtime`].
///
/// # Errors
///
/// As [`SearchEngine::delete_event`], or when the blocking task fails.
pub async fn delete_off_runtime(engine: &std::sync::Arc<SearchEngine>, id: &str) -> Result<()> {
    let (engine, id) = (std::sync::Arc::clone(engine), id.to_string());
    tokio::task::spawn_blocking(move || engine.delete_event(&id))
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

        let record = evt("Held", Utc::now());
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
    use crate::models::{Event, EventType, Party, PartyKind};
    use chrono::{DateTime, TimeZone, Utc};
    use tempfile::TempDir;

    /// Build a minimal event for indexing tests.
    fn evt(name: &str, when: DateTime<Utc>) -> Event {
        Event::new(name, when)
    }

    /// Indexing an event again replaces its document: the old name stops
    /// matching and the event is listed once (`tasks.md` AUD-G9).
    #[test]
    fn indexing_an_event_again_replaces_the_document() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let mut record = evt(
            "Harbour",
            Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap(),
        );
        eng.index_event(&record).unwrap();
        record.name = "Quay".to_string();
        eng.index_event(&record).unwrap();
        eng.index_events(std::slice::from_ref(&record)).unwrap();
        assert_eq!(eng.search("Harbour", 10).unwrap(), Vec::<String>::new());
        assert_eq!(eng.search("Quay", 10).unwrap(), vec![record.id.to_string()]);
    }

    /// A rebuild that is abandoned, as when a record cannot be read, leaves
    /// the old index in place.
    #[test]
    fn an_abandoned_rebuild_changes_nothing() {
        let dir = TempDir::new().unwrap();
        let eng = SearchEngine::new(dir.path()).unwrap();
        let record = evt(
            "Harbour",
            Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap(),
        );
        eng.index_event(&record).unwrap();
        drop(eng.rebuild().unwrap());
        eng.index_event(&evt(
            "Quay",
            Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap(),
        ))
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
        let records: Vec<Event> = (0..8)
            .map(|i| {
                evt(
                    &format!("Harbour {i}"),
                    Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap(),
                )
            })
            .collect();
        std::thread::scope(|scope| {
            let writes: Vec<_> = records
                .iter()
                .map(|r| scope.spawn(|| eng.index_event(r)))
                .collect();
            for write in writes {
                write.join().unwrap().expect("concurrent index write");
            }
        });
        assert_eq!(eng.search("Harbour", 50).unwrap().len(), records.len());
    }

    /// An indexed event is found by a token from its name.
    #[test]
    fn index_and_search_event_by_name() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let event = evt("Annual Conference", when);
        engine.index_event(&event).unwrap();
        engine.reload().unwrap();
        let ids = engine.search("Conference", 10).unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0], event.id.to_string());
    }

    /// The duplicate check's blocking query finds an event by its own
    /// multi-word name, and by that name with a typo. It searched for the
    /// whole name as one term, which a tokenized field never holds, so any
    /// name of more than one word found nothing and the create path's
    /// duplicate check never fired.
    #[test]
    fn name_and_date_blocking_finds_a_multi_word_name() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let event = evt("Annual Cardiology Conference", when);
        engine.index_event(&event).unwrap();
        engine.reload().unwrap();
        for probe in [
            "Annual Cardiology Conference",
            "annual cardiology conference",
            "Anual Cardiology Conferense",
        ] {
            let ids = engine
                .search_by_name_and_date(probe, Some("2026-03-01"), 10)
                .unwrap();
            assert_eq!(ids, vec![event.id.to_string()], "{probe}");
        }
        let fuzzy = engine.fuzzy_search("Cardiolgy Conference", 10).unwrap();
        assert_eq!(fuzzy, vec![event.id.to_string()]);
    }

    /// An indexed event is visible to the very next search, with no
    /// explicit reload: the duplicate check on create depends on it.
    #[test]
    fn a_write_is_visible_to_the_next_search_without_a_reload() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let event = evt("Grand Rounds", when);
        engine.index_event(&event).unwrap();
        let ids = engine
            .search_by_name_and_date("Grand Rounds", Some("2026-03-01"), 10)
            .unwrap();
        assert_eq!(ids, vec![event.id.to_string()]);
        engine.delete_event(&event.id.to_string()).unwrap();
        assert!(engine.fuzzy_search("Grand Rounds", 10).unwrap().is_empty());
    }

    /// Short words are matched exactly, not within two edits, so "t5" does
    /// not match every two-letter word in the index.
    #[test]
    fn short_name_words_are_not_fuzzed_into_everything() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let other = evt("Q3 Review", when);
        engine.index_event(&other).unwrap();
        engine.reload().unwrap();
        assert!(engine.fuzzy_search("T5", 10).unwrap().is_empty());
    }

    /// Fuzzy search tolerates a one-character typo in the title.
    #[test]
    fn fuzzy_search_finds_typo() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let event = evt("Hackathon", when);
        engine.index_event(&event).unwrap();
        engine.reload().unwrap();
        let ids = engine.fuzzy_search("Hakathon", 10).unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0], event.id.to_string());
    }

    /// Free-text search matches against an indexed organizer name.
    #[test]
    fn search_finds_organizer_name() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let mut event = evt("Talk", when);
        event.event_type = EventType::Conference;
        event.organizers.push(Party {
            kind: PartyKind::Organization,
            id: None,
            name: "Cal Performances".into(),
            email: None,
            url: None,
        });
        engine.index_event(&event).unwrap();
        engine.reload().unwrap();
        let ids = engine.search("Performances", 10).unwrap();
        assert_eq!(ids.len(), 1);
    }

    /// Deleting an event removes it from subsequent search results.
    #[test]
    fn delete_event_drops_from_index() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let event = evt("Workshop", when);
        engine.index_event(&event).unwrap();
        engine.reload().unwrap();
        assert_eq!(engine.stats().unwrap().num_docs, 1);
        engine.delete_event(&event.id.to_string()).unwrap();
        engine.reload().unwrap();
        assert_eq!(engine.search("Workshop", 10).unwrap().len(), 0);
    }

    /// Bulk indexing commits all events in a single batch.
    #[test]
    fn bulk_index() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let events = vec![evt("One", when), evt("Two", when), evt("Three", when)];
        engine.index_events(&events).unwrap();
        engine.reload().unwrap();
        assert_eq!(engine.stats().unwrap().num_docs, 3);
    }

    /// Every location kind feeds the index: a place's name and city, a
    /// bare address's city, a virtual venue's name, and free text. Free-text
    /// search does not cover locations by design, so these are looked up by
    /// field.
    #[test]
    fn locations_are_searchable() {
        use crate::models::{Address, Location, Place, VirtualLocation};
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let when = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let address = |city: &str| Address {
            use_type: None,
            line1: None,
            line2: None,
            city: Some(city.to_string()),
            state: None,
            postal_code: None,
            country: Some("GB".to_string()),
        };
        let mut a = evt("First", when);
        a.location = vec![Location::Place(Place {
            id: None,
            name: "Zephyrhall".to_string(),
            address: Some(address("Aberystwyth")),
            latitude_as_decimal_degrees: None,
            longitude_as_decimal_degrees: None,
            url: Some("https://hall.example".to_string()),
        })];
        let mut b = evt("Second", when);
        b.location = vec![Location::PostalAddress(address("Llandudno"))];
        let mut c = evt("Third", when);
        c.location = vec![
            Location::Virtual(VirtualLocation {
                name: Some("Quokkastream".to_string()),
                url: "https://v.example".to_string(),
            }),
            Location::Text {
                value: "Marquee".to_string(),
            },
        ];
        engine
            .index_events(&[a.clone(), b.clone(), c.clone()])
            .unwrap();
        engine.reload().unwrap();
        for (probe, want) in [
            ("location_name:Zephyrhall", &a),
            ("location_city:Aberystwyth", &a),
            ("location_city:Llandudno", &b),
            ("location_name:Quokkastream", &c),
            ("location_name:Marquee", &c),
        ] {
            let ids = engine.search(probe, 10).unwrap();
            assert!(ids.contains(&want.id.to_string()), "{probe}: {ids:?}");
        }

        engine.delete_event(&a.id.to_string()).unwrap();
        engine.reload().unwrap();
        assert!(
            engine
                .search("location_name:Zephyrhall", 10)
                .unwrap()
                .is_empty(),
            "a deleted event is not found"
        );
        engine.optimize().unwrap();
    }

    /// The date range is inclusive at both ends and either end may be open.
    #[test]
    fn date_range_search() {
        let tmp = TempDir::new().unwrap();
        let engine = SearchEngine::new(tmp.path()).unwrap();
        let on = |d: u32| evt("Dated", Utc.with_ymd_and_hms(2026, 5, d, 9, 0, 0).unwrap());
        let (early, middle, late) = (on(1), on(15), on(28));
        engine
            .index_events(&[early.clone(), middle.clone(), late.clone()])
            .unwrap();
        engine.reload().unwrap();
        let found = |from, to| engine.search_by_date_range(from, to, 10).unwrap();
        let only_middle = found(Some("2026-05-10"), Some("2026-05-20"));
        assert_eq!(only_middle, vec![middle.id.to_string()]);
        let from_middle = found(Some("2026-05-15"), None);
        assert!(
            from_middle.contains(&middle.id.to_string())
                && from_middle.contains(&late.id.to_string())
        );
        assert!(!from_middle.contains(&early.id.to_string()));
        let until_middle = found(None, Some("2026-05-15"));
        assert!(
            until_middle.contains(&early.id.to_string())
                && !until_middle.contains(&late.id.to_string())
        );
        assert!(
            engine.search_by_date_range(Some("[[["), None, 10).is_err(),
            "a malformed bound is an error"
        );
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
