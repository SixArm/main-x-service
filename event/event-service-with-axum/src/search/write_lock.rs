//! The write lock of an index directory, shared by every engine this process
//! opens on it: Tantivy allows one writer per directory (AUD-M13).
//!
//! Its guard owns the lock and is `Send`, so a rebuild can hold it for as
//! long as its writer lives, across the `await`s of reading the records.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, PoisonError};

/// One directory's lock.
#[derive(Debug, Default)]
pub(super) struct WriteLock {
    held: Mutex<bool>,
    freed: Condvar,
}

/// Holds a [`WriteLock`] until dropped.
#[derive(Debug)]
pub(super) struct WriteGuard(Arc<WriteLock>);

impl WriteLock {
    /// The lock for the index directory `path`.
    pub(super) fn for_directory(path: &Path) -> Arc<Self> {
        static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<WriteLock>>>> =
            LazyLock::new(Mutex::default);
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(locks.entry(key).or_default())
    }

    /// Block until the lock is free, then take it.
    pub(super) fn acquire(self: &Arc<Self>) -> WriteGuard {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let mut held = self
            .freed
            .wait_while(held, |held| *held)
            .unwrap_or_else(PoisonError::into_inner);
        *held = true;
        WriteGuard(Arc::clone(self))
    }
}

impl Drop for WriteGuard {
    fn drop(&mut self) {
        *self.0.held.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.freed.notify_one();
    }
}
