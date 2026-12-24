//! In-memory Main Place Service for unit + integration tests.

use async_trait::async_trait;
use std::sync::Mutex;
use uuid::Uuid;

use super::{Client, CreatePlace, Error, Place};

/// In-memory test double for the Main Place Service [`Client`]. Holds
/// places in a `Mutex`-guarded `Vec`; no network involved.
#[derive(Default)]
pub struct StubClient {
    /// Stored places, in insertion order.
    places: Mutex<Vec<Place>>,
    /// When set, `find_by_id` fails as an unreachable service would.
    lookup_fails: std::sync::atomic::AtomicBool,
    /// When set, `create` fails the same way.
    create_fails: std::sync::atomic::AtomicBool,
}

impl StubClient {
    /// Creates an empty stub.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-loads `places`, skipping any whose `id` is already present
    /// (dedupe-by-id).
    ///
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    pub fn seed(&self, places: Vec<Place>) {
        let mut guard = self.places.lock().unwrap();
        for p in places {
            if !guard.iter().any(|q| q.id == p.id) {
                guard.push(p);
            }
        }
    }

    /// Returns a clone of all stored places (test inspection helper).
    ///
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    pub fn snapshot(&self) -> Vec<Place> {
        self.places.lock().unwrap().clone()
    }

    /// Makes `find_by_id` fail (or work again).
    pub fn set_lookup_fails(&self, fails: bool) {
        self.lookup_fails
            .store(fails, std::sync::atomic::Ordering::SeqCst);
    }

    /// Makes `create` fail (or work again).
    pub fn set_create_fails(&self, fails: bool) {
        self.create_fails
            .store(fails, std::sync::atomic::Ordering::SeqCst);
    }

    /// Removes all stored places and turns off the failure switches.
    ///
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    pub fn clear(&self) {
        self.places.lock().unwrap().clear();
        self.set_lookup_fails(false);
        self.set_create_fails(false);
    }
}

#[async_trait]
impl Client for StubClient {
    /// Case-insensitive substring name search, optionally filtered by an
    /// exact `place_type` match. Empty query matches all places.
    ///
    /// # Errors
    /// Infallible; returns `Result` for trait parity.
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    async fn search(&self, query: &str, place_type: Option<&str>) -> Result<Vec<Place>, Error> {
        let q = query.trim().to_lowercase();
        let guard = self.places.lock().unwrap();
        Ok(guard
            .iter()
            .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q))
            .filter(|p| place_type.is_none() || p.place_type.as_deref() == place_type)
            .cloned()
            .collect())
    }

    /// Finds a place by UUID.
    ///
    /// # Errors
    /// [`Error::Transport`] while [`StubClient::set_lookup_fails`] is on.
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    async fn find_by_id(&self, id: Uuid) -> Result<Option<Place>, Error> {
        if self.lookup_fails.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::Transport("stub: place lookup fails".into()));
        }
        let guard = self.places.lock().unwrap();
        Ok(guard.iter().find(|p| p.id == id).cloned())
    }

    /// Stores a new place with a fresh UUID and returns it.
    ///
    /// # Errors
    /// [`Error::Transport`] while [`StubClient::set_create_fails`] is on.
    /// # Panics
    /// Panics if the internal mutex is poisoned.
    async fn create(&self, input: CreatePlace) -> Result<Place, Error> {
        if self.create_fails.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::Transport("stub: place create fails".into()));
        }
        let place = Place {
            id: Uuid::new_v4(),
            name: input.name,
            place_type: Some(input.place_type),
            description: input.description,
            contained_in_place: input.contained_in_place,
            capacity: input.capacity,
        };
        self.places.lock().unwrap().push(place.clone());
        Ok(place)
    }
}
