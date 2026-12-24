//! Concrete [`EventProducer`] implementations.
//!
//! [`InMemoryEventPublisher`] buffers events in a shared `Vec` for
//! development and tests (and lets tests assert on what was published),
//! implementing the [`EventProducer`] trait from the parent module. The
//! real production broker path is the Phase-3 durable-bus outbox relay
//! (`crate::relay`) — an earlier unimplemented producer placeholder here
//! (every method panicking, zero callers) was removed rather than filled
//! in (spec §13 T-16): the relay superseded this shape entirely before
//! it was ever wired up.

use super::{EventProducer, WorkerEvent};
use crate::Result;
use crate::compliance::erasure::TOMBSTONE_NAME;
use crate::models::{Gender, HumanName, Worker};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// An [`EventProducer`] that records events in an in-memory buffer.
///
/// Intended for development and testing; in production this is swapped for a
/// durable broker (Kafka, NATS, or Fluvio). Cheaply cloneable — clones share
/// the same underlying buffer via `Arc<Mutex<…>>`.
#[derive(Clone)]
pub struct InMemoryEventPublisher {
    /// Shared, mutex-guarded buffer of every published event.
    events: Arc<Mutex<Vec<WorkerEvent>>>,
}

impl InMemoryEventPublisher {
    /// Creates a publisher with an empty event buffer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Returns a clone of all events published so far (test helper).
    ///
    /// # Panics
    ///
    /// Panics if the internal mutex is poisoned (a prior holder panicked).
    #[must_use]
    pub fn get_events(&self) -> Vec<WorkerEvent> {
        self.events.lock().unwrap().clone()
    }

    /// Empties the event buffer (test helper).
    ///
    /// # Panics
    ///
    /// Panics if the internal mutex is poisoned.
    pub fn clear(&self) {
        self.events.lock().unwrap().clear();
    }

    /// Returns the number of buffered events.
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
    /// Logs the event at `info` level and appends it to the in-memory buffer.
    /// Always returns `Ok` — the in-memory transport cannot fail delivery.
    ///
    /// # Errors
    ///
    /// Never returns an error; the [`Result`] exists only to satisfy the
    /// [`EventProducer`] trait shared with fallible transports.
    ///
    /// # Panics
    ///
    /// Panics if the internal mutex is poisoned.
    fn publish(&self, event: WorkerEvent) -> Result<()> {
        // Resolve the variant to its wire label for the structured log line;
        // mirrors the serde `event_type` discriminator on `WorkerEvent`.
        tracing::info!(
            "Publishing event: {} for worker {}",
            match &event {
                WorkerEvent::Created { .. } => "Created",
                WorkerEvent::Updated { .. } => "Updated",
                WorkerEvent::Deleted { .. } => "Deleted",
                WorkerEvent::Merged { .. } => "Merged",
                WorkerEvent::Linked { .. } => "Linked",
                WorkerEvent::Unlinked { .. } => "Unlinked",
            },
            event.worker_id()
        );

        self.events.lock().unwrap().push(event);
        Ok(())
    }

    /// Replace the record in each buffered `Created` / `Updated` event about
    /// `id` with an erased one. The other kinds hold ids only.
    fn forget(&self, id: Uuid) {
        for event in self.events.lock().unwrap().iter_mut() {
            if let WorkerEvent::Created { worker, .. } | WorkerEvent::Updated { worker, .. } = event
                && worker.id == id
            {
                *worker = erased_worker(id);
            }
        }
    }
}

/// The record an erased worker's buffered events carry: its id and the
/// tombstone name.
pub(crate) fn erased_worker(id: Uuid) -> Worker {
    let mut worker = Worker::new(
        HumanName {
            use_type: None,
            family: TOMBSTONE_NAME.to_string(),
            given: Vec::new(),
            prefix: Vec::new(),
            suffix: Vec::new(),
        },
        Gender::Unknown,
    );
    worker.id = id;
    worker.active = false;
    worker
}
