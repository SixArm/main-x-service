//! Worker bulk export (`NW-14`, NWS-A9, `agents/share/bulk-import-export.md`).
//!
//! Provides the async, Postgres-backed whole-workforce export in **JSONL**
//! (lossless reference), **CSV**, and **TSV** formats, enforcing the same
//! field masking, per-record ABAC authorization, and HIPAA/GDPR audit posture
//! as single-record reads.

/// Shared flat column declaration (`csv` uses it for worker export).
pub mod columns;
/// Streaming CSV/TSV encoder and round-trip decoder.
pub mod csv;
/// REST handlers for the worker bulk export and job-status surface.
pub mod handlers;
/// Streaming JSONL encoder and line parser (lossless reference format).
pub mod jsonl;
/// Streaming export pipeline (paging, ABAC visibility, masking, temp-file spool).
pub mod pipeline;
/// Reconcile `bulk_jobs` with `axa_queue` so a lost job reaches `failed`.
pub mod reconcile;
/// Artifact storage abstraction and confined local-filesystem implementation.
pub mod store;
/// Periodic physical-artifact deletion sweep past `expires_at` (`SEC-B4`).
pub mod sweep;
/// `axa` `BackgroundWorker` draining `bulk_jobs`.
pub mod worker;

use serde::{Deserialize, Serialize};

/// Maximum number of records a single export may materialise (`SEC-B2`).
pub const MAX_EXPORT_ROWS: u64 = 1_000_000;

/// Database page size while streaming an export to the temporary spool file.
pub const EXPORT_PAGE_SIZE: u64 = 500;

/// Lifetime, in seconds, of a bulk job and its stored artifact (`SEC-B4`: 7 days).
pub const BULK_ARTIFACT_TTL_SECS: i64 = 7 * 24 * 60 * 60;

/// The kind of a bulk job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BulkKind {
    /// Load records from an uploaded file (reserved in shared §3 schema).
    Import,
    /// Extract records to a downloadable artifact.
    Export,
}

impl BulkKind {
    /// The persisted lowercase token (`import` / `export`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            BulkKind::Import => "import",
            BulkKind::Export => "export",
        }
    }

    /// Parse the persisted token, or `None` if unrecognized.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "import" => Some(BulkKind::Import),
            "export" => Some(BulkKind::Export),
            _ => None,
        }
    }
}

/// Supported file format tokens for worker bulk export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BulkFormat {
    /// JSON Lines — one worker wire record per line (lossless reference).
    Jsonl,
    /// CSV — flattened columns separated by commas.
    Csv,
    /// TSV — flattened columns separated by tabs.
    Tsv,
}

impl BulkFormat {
    /// The persisted lowercase token (`jsonl` / `csv` / `tsv`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            BulkFormat::Jsonl => "jsonl",
            BulkFormat::Csv => "csv",
            BulkFormat::Tsv => "tsv",
        }
    }

    /// Parse a format token (case-sensitive lowercase), or `None` if unsupported.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "jsonl" => Some(BulkFormat::Jsonl),
            "csv" => Some(BulkFormat::Csv),
            "tsv" => Some(BulkFormat::Tsv),
            _ => None,
        }
    }

    /// Delimiter byte for delimited-text formats, or `None` for JSONL.
    #[must_use]
    pub fn delimiter(self) -> Option<u8> {
        match self {
            BulkFormat::Jsonl => None,
            BulkFormat::Csv => Some(b','),
            BulkFormat::Tsv => Some(b'\t'),
        }
    }
}

/// Export masking profile (`agents/share/bulk-import-export.md` §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaskingProfile {
    /// Redact sensitive fields via `mask_worker` plus any ABAC obligations.
    #[default]
    Masked,
    /// Unmasked export except for any explicit ABAC field-group obligations.
    Full,
}

impl MaskingProfile {
    /// The persisted lowercase token (`masked` / `full`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            MaskingProfile::Masked => "masked",
            MaskingProfile::Full => "full",
        }
    }

    /// Parse a masking-profile token, or `None` if unrecognized.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "masked" => Some(MaskingProfile::Masked),
            "full" => Some(MaskingProfile::Full),
            _ => None,
        }
    }

    /// Whether this profile asks for unmasked records (requires elevation).
    #[must_use]
    pub fn is_full(self) -> bool {
        matches!(self, MaskingProfile::Full)
    }
}

/// Lifecycle status of a `bulk_jobs` row (`agents/share/bulk-import-export.md` §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Accepted and waiting for a background queue worker.
    Queued,
    /// Currently draining.
    Running,
    /// Completed cleanly.
    Completed,
    /// Completed with per-row errors recorded.
    CompletedWithErrors,
    /// Whole job failed.
    Failed,
}

impl JobStatus {
    /// Persisted lowercase status string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Queued => "queued",
            JobStatus::Running => "running",
            JobStatus::Completed => "completed",
            JobStatus::CompletedWithErrors => "completed_with_errors",
            JobStatus::Failed => "failed",
        }
    }

    /// Parse a persisted status token, or `None` if unrecognized.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(JobStatus::Queued),
            "running" => Some(JobStatus::Running),
            "completed" => Some(JobStatus::Completed),
            "completed_with_errors" => Some(JobStatus::CompletedWithErrors),
            "failed" => Some(JobStatus::Failed),
            _ => None,
        }
    }
}
