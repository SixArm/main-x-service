//! Concrete [`EventProducer`] implementations.
//!
//! [`InMemoryEventPublisher`] buffers events in a shared `Vec` for
//! development and testing — it lets tests assert on what was emitted.
//! It implements the [`EventProducer`]
//! trait from the parent module. The real production transport is
//! `crate::relay::FluvioSink` (`EventSink`, not `EventProducer` — a
//! separate, already-implemented seam) — an earlier unimplemented
//! producer placeholder for this trait was removed rather than finished,
//! since it named the wrong seam entirely (spec T-33).

use super::{EventProducer, PersonEvent};
use crate::Result;
use crate::compliance::erasure::TOMBSTONE_NAME;
use crate::models::{Gender, HumanName, Person};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// An [`EventProducer`] that records events in memory.
///
/// Intended for development and tests; in production swap in a durable
/// transport such as Kafka, NATS, or Fluvio. Cloning is cheap and shares
/// the same buffer (the `Vec` lives behind an `Arc<Mutex<_>>`), so all
/// clones observe the same events.
#[derive(Clone)]
pub struct InMemoryEventPublisher {
    /// Shared, mutex-guarded buffer of every published event.
    events: Arc<Mutex<Vec<PersonEvent>>>,
}

impl InMemoryEventPublisher {
    /// Create a publisher with an empty event buffer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Return a snapshot clone of every event published so far.
    ///
    /// # Panics
    ///
    /// Panics if the internal mutex is poisoned.
    #[must_use]
    pub fn get_events(&self) -> Vec<PersonEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Discard all buffered events (test convenience).
    ///
    /// # Panics
    ///
    /// Panics if the internal mutex is poisoned.
    pub fn clear(&self) {
        self.events.lock().unwrap().clear();
    }

    /// Return the number of events currently buffered.
    ///
    /// # Panics
    ///
    /// Panics if the internal mutex is poisoned.
    #[must_use]
    pub fn event_count(&self) -> usize {
        self.events.lock().unwrap().len()
    }
}

impl Default for InMemoryEventPublisher {
    /// Equivalent to [`InMemoryEventPublisher::new`].
    fn default() -> Self {
        Self::new()
    }
}

impl EventProducer for InMemoryEventPublisher {
    /// Log the event at `info` level, then append it to the buffer.
    ///
    /// Always succeeds (returns `Ok`) since the buffer never fails.
    fn publish(&self, event: PersonEvent) -> Result<()> {
        tracing::info!(
            "Publishing event: {} for person {}",
            match &event {
                PersonEvent::Created { .. } => "Created",
                PersonEvent::Updated { .. } => "Updated",
                PersonEvent::Deleted { .. } => "Deleted",
                PersonEvent::Merged { .. } => "Merged",
                PersonEvent::Linked { .. } => "Linked",
                PersonEvent::Unlinked { .. } => "Unlinked",
            },
            event.person_id()
        );

        self.events.lock().unwrap().push(event);
        Ok(())
    }

    /// Replace the record in each buffered `Created` / `Updated` event about
    /// `id` with an erased one. The other kinds hold ids only.
    fn forget(&self, id: Uuid) {
        for event in self.events.lock().unwrap().iter_mut() {
            if let PersonEvent::Created { person, .. } | PersonEvent::Updated { person, .. } = event
                && person.id == id
            {
                *person = erased_person(id);
            }
        }
    }
}

/// The record an erased person's buffered events carry: its id and the
/// tombstone name.
pub(crate) fn erased_person(id: Uuid) -> Person {
    let mut person = Person::new(
        HumanName {
            use_type: None,
            family: TOMBSTONE_NAME.to_string(),
            given: Vec::new(),
            prefix: Vec::new(),
            suffix: Vec::new(),
        },
        Gender::Unknown,
    );
    person.id = id;
    person.active = false;
    person
}
