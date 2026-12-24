//! In-memory Main Worker Service for unit + integration tests.

use async_trait::async_trait;
use std::sync::Mutex;
use uuid::Uuid;

use super::{Client, Error, Worker};

/// In-memory test double for the Main Worker Service [`Client`]. Holds
/// workers in a `Mutex`-guarded `Vec`; no network involved.
#[derive(Default)]
pub struct StubClient {
    /// Stored workers, in insertion order.
    workers: Mutex<Vec<Worker>>,
    /// When set, `find_by_id` fails as an unreachable service would.
    lookup_fails: std::sync::atomic::AtomicBool,
}

impl StubClient {
    /// Creates an empty stub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-loads `workers`, skipping any whose `id` is already present
    /// (dedupe-by-id).
    ///
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    pub fn seed(&self, workers: Vec<Worker>) {
        let mut guard = self.workers.lock().unwrap();
        for w in workers {
            if !guard.iter().any(|q| q.id == w.id) {
                guard.push(w);
            }
        }
    }

    /// Returns a clone of all stored workers (test inspection helper).
    ///
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    pub fn snapshot(&self) -> Vec<Worker> {
        self.workers.lock().unwrap().clone()
    }

    /// Makes `find_by_id` fail (or work again).
    pub fn set_lookup_fails(&self, fails: bool) {
        self.lookup_fails
            .store(fails, std::sync::atomic::Ordering::SeqCst);
    }

    /// Removes all stored workers and turns off `set_lookup_fails`.
    ///
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    pub fn clear(&self) {
        self.workers.lock().unwrap().clear();
        self.set_lookup_fails(false);
    }
}

#[async_trait]
impl Client for StubClient {
    /// Case-insensitive substring name search. Empty query matches all.
    ///
    /// # Errors
    /// Infallible; returns `Result` for trait parity.
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    async fn search(&self, query: &str) -> Result<Vec<Worker>, Error> {
        let q = query.trim().to_lowercase();
        let guard = self.workers.lock().unwrap();
        Ok(guard
            .iter()
            .filter(|w| q.is_empty() || w.name.to_lowercase().contains(&q))
            .cloned()
            .collect())
    }

    /// Finds a worker by UUID.
    ///
    /// # Errors
    /// [`Error::Transport`] while [`StubClient::set_lookup_fails`] is on.
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    async fn find_by_id(&self, id: Uuid) -> Result<Option<Worker>, Error> {
        if self.lookup_fails.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::Transport("stub: worker lookup fails".into()));
        }
        let guard = self.workers.lock().unwrap();
        Ok(guard.iter().find(|w| w.id == id).cloned())
    }
}
