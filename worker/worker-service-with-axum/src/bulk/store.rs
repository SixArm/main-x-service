//! Confined artifact storage for worker bulk exports (`agents/share/bulk-import-export.md` §3, §12).

use std::path::{Path, PathBuf};

use async_trait::async_trait;

use crate::{Error, Result};

/// Async persistence seam for bulk export artifacts.
#[async_trait]
pub trait ArtifactStore: Send + Sync {
    /// Store `bytes` under relative `key`, returning a backend-specific reference.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] if the key is unsafe or the write fails.
    async fn put(&self, key: &str, bytes: &[u8]) -> Result<String>;

    /// Resolve a stored `reference` back to its raw bytes.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] if the reference escapes confinement or fails to read.
    async fn get(&self, reference: &str) -> Result<Vec<u8>>;

    /// Stream `src` incrementally into `key`, avoiding full-file allocation in memory (`SEC-B2`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] if reading `src` or storing the artifact fails.
    async fn put_stream(
        &self,
        key: &str,
        src: &mut (dyn tokio::io::AsyncRead + Send + Unpin),
    ) -> Result<String> {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        src.read_to_end(&mut buf)
            .await
            .map_err(|e| Error::Internal(format!("read artifact source for {key}: {e}")))?;
        self.put(key, &buf).await
    }

    /// Open a stored artifact for incremental reading.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] if the artifact cannot be read or fails confinement.
    async fn get_stream(
        &self,
        reference: &str,
    ) -> Result<Box<dyn tokio::io::AsyncRead + Send + Unpin>> {
        let bytes = self.get(reference).await?;
        Ok(Box::new(std::io::Cursor::new(bytes)))
    }

    /// Issue a short-lived pre-signed download URL when supported (`None` on local fs).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] if URL signing fails.
    async fn presigned_get(&self, _reference: &str, _ttl_secs: u64) -> Result<Option<String>> {
        Ok(None)
    }

    /// Delete the stored artifact at `reference` idempotently (`SEC-B4`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] if the reference fails confinement or removal fails.
    async fn delete(&self, reference: &str) -> Result<()>;
}

/// Build the configured artifact store from `WORKER_BULK_ARTIFACT_BACKEND`.
///
/// # Errors
///
/// Returns [`Error::Internal`] if `s3` is requested (unsupported here without silent fallback).
pub fn from_env() -> Result<Box<dyn ArtifactStore>> {
    let backend = std::env::var("WORKER_BULK_ARTIFACT_BACKEND").unwrap_or_default();
    from_backend(&backend)
}

/// Select the artifact store backend for an explicit `WORKER_BULK_ARTIFACT_BACKEND` token.
///
/// # Errors
///
/// Returns [`Error::Internal`] when `"s3"` is requested instead of silently falling back to
/// local disk storage.
pub fn from_backend(backend: &str) -> Result<Box<dyn ArtifactStore>> {
    match backend.trim().to_ascii_lowercase().as_str() {
        "" | "local" | "fs" | "file" => Ok(Box::new(LocalFsArtifactStore::from_env())),
        "s3" => Err(Error::Internal(
            "WORKER_BULK_ARTIFACT_BACKEND=s3 is not compiled into worker-service; \
             refusing to silently fall back to ephemeral local disk"
                .to_string(),
        )),
        other => {
            tracing::warn!(
                backend = other,
                "unknown WORKER_BULK_ARTIFACT_BACKEND; falling back to the local store"
            );
            Ok(Box::new(LocalFsArtifactStore::from_env()))
        }
    }
}

/// Local-filesystem [`ArtifactStore`] rooted at `WORKER_BULK_ARTIFACT_DIR`.
pub struct LocalFsArtifactStore {
    base: PathBuf,
}

impl LocalFsArtifactStore {
    /// Build a store confined to `base`.
    #[must_use]
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }

    /// Build from `WORKER_BULK_ARTIFACT_DIR`, falling back to `<temp_dir>/worker-bulk-artifacts`.
    #[must_use]
    pub fn from_env() -> Self {
        let base = std::env::var("WORKER_BULK_ARTIFACT_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || std::env::temp_dir().join("worker-bulk-artifacts"),
                PathBuf::from,
            );
        Self::new(base)
    }

    fn path_for(&self, key: &str) -> PathBuf {
        self.base.join(key)
    }

    fn resolve_confined_path(&self, reference: &str) -> Result<PathBuf> {
        let candidate = if let Some(stripped) = reference.strip_prefix("file://") {
            Path::new(stripped).to_path_buf()
        } else {
            if !is_safe_key(reference) {
                return Err(Error::Internal(format!(
                    "refusing unsafe artifact reference: {reference}"
                )));
            }
            self.path_for(reference)
        };
        let base_abs = canonicalize_lenient(&self.base);
        let resolved = canonicalize_lenient(&candidate);
        if resolved.starts_with(&base_abs) {
            Ok(resolved)
        } else {
            Err(Error::Internal(format!(
                "artifact reference escapes the store base: {reference}"
            )))
        }
    }
}

/// Return `true` only when `key` is a clean relative path with no traversal or backslash (`SEC-B4`).
#[must_use]
pub fn is_safe_key(key: &str) -> bool {
    use std::path::Component;
    if key.is_empty() || key.contains('\\') {
        return false;
    }
    Path::new(key)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
}

fn canonicalize_lenient(path: &Path) -> PathBuf {
    let mut existing = path;
    let mut missing_tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(mut canonical) = std::fs::canonicalize(existing) {
            for component in missing_tail.into_iter().rev() {
                canonical.push(component);
            }
            return canonical;
        }
        let Some(parent) = existing.parent() else {
            return path.to_path_buf();
        };
        if let Some(name) = existing.file_name() {
            missing_tail.push(name.to_os_string());
        }
        existing = parent;
    }
}

#[async_trait]
impl ArtifactStore for LocalFsArtifactStore {
    async fn put(&self, key: &str, bytes: &[u8]) -> Result<String> {
        if !is_safe_key(key) {
            return Err(Error::Internal(format!(
                "refusing unsafe artifact key: {key}"
            )));
        }
        let path = self.path_for(key);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::Internal(format!("create artifact dir: {e}")))?;
        }
        std::fs::write(&path, bytes)
            .map_err(|e| Error::Internal(format!("write artifact {key}: {e}")))?;
        let abs = std::fs::canonicalize(&path).unwrap_or(path);
        Ok(format!("file://{}", abs.display()))
    }

    async fn get(&self, reference: &str) -> Result<Vec<u8>> {
        let path = self.resolve_confined_path(reference)?;
        std::fs::read(&path).map_err(|e| Error::Internal(format!("read artifact {reference}: {e}")))
    }

    async fn put_stream(
        &self,
        key: &str,
        src: &mut (dyn tokio::io::AsyncRead + Send + Unpin),
    ) -> Result<String> {
        use tokio::io::AsyncWriteExt;

        if !is_safe_key(key) {
            return Err(Error::Internal(format!(
                "refusing unsafe artifact key: {key}"
            )));
        }
        let path = self.path_for(key);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Error::Internal(format!("create artifact dir: {e}")))?;
        }
        let mut dest = tokio::fs::File::create(&path)
            .await
            .map_err(|e| Error::Internal(format!("create artifact {key}: {e}")))?;
        tokio::io::copy(src, &mut dest)
            .await
            .map_err(|e| Error::Internal(format!("stream artifact {key}: {e}")))?;
        dest.flush()
            .await
            .map_err(|e| Error::Internal(format!("flush artifact {key}: {e}")))?;
        let abs = std::fs::canonicalize(&path).unwrap_or(path);
        Ok(format!("file://{}", abs.display()))
    }

    async fn get_stream(
        &self,
        reference: &str,
    ) -> Result<Box<dyn tokio::io::AsyncRead + Send + Unpin>> {
        let path = self.resolve_confined_path(reference)?;
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| Error::Internal(format!("open artifact {reference}: {e}")))?;
        Ok(Box::new(file))
    }

    async fn delete(&self, reference: &str) -> Result<()> {
        let path = self.resolve_confined_path(reference)?;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Error::Internal(format!("delete artifact {reference}: {e}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtifactStore, LocalFsArtifactStore, from_backend, is_safe_key};

    #[test]
    fn key_safety_rejects_traversal_and_absolute_paths() {
        assert!(is_safe_key("jobs/123/export.jsonl"));
        assert!(!is_safe_key(""));
        assert!(!is_safe_key("/etc/passwd"));
        assert!(!is_safe_key("../escape"));
        assert!(!is_safe_key("a\\b"));
    }

    #[tokio::test]
    async fn local_store_streams_confines_and_deletes_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocalFsArtifactStore::new(dir.path());

        let mut reader = std::io::Cursor::new(b"hello worker export".to_vec());
        let reference = store
            .put_stream("jobs/abc/export.jsonl", &mut reader)
            .await
            .expect("put_stream");
        assert!(reference.starts_with("file://"));

        let got = store.get(&reference).await.expect("get");
        assert_eq!(got, b"hello worker export");

        assert!(store.get("file:///etc/passwd").await.is_err());

        store.delete(&reference).await.expect("delete");
        store.delete(&reference).await.expect("idempotent delete");
    }

    #[test]
    fn s3_backend_refuses_silent_local_fallback() {
        assert!(from_backend("s3").is_err());
        assert!(from_backend("local").is_ok());
    }
}
