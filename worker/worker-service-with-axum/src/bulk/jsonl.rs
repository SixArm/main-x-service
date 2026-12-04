//! JSONL codec — the lossless reference export format (`agents/share/bulk-import-export.md` §5).

use std::io::Write;

use crate::models::Worker;
use crate::{Error, Result};

/// Serialize one worker to a single JSONL line (no trailing newline).
///
/// # Errors
///
/// Returns [`Error::Api`] if the worker fails to serialize.
pub fn to_line(worker: &Worker) -> Result<String> {
    serde_json::to_string(worker).map_err(|e| Error::Api(format!("serialize worker to JSONL: {e}")))
}

/// Stream one worker record as a newline-terminated JSONL line into `writer`.
///
/// # Errors
///
/// Returns [`Error::Api`] if serialization fails or the underlying write fails.
pub fn write_line<W: Write>(writer: &mut W, worker: &Worker) -> Result<()> {
    serde_json::to_writer(&mut *writer, worker)
        .map_err(|e| Error::Api(format!("write worker to JSONL: {e}")))?;
    writer
        .write_all(b"\n")
        .map_err(|e| Error::Api(format!("write JSONL newline: {e}")))
}

/// Encode a slice of workers to a JSONL byte buffer.
///
/// # Errors
///
/// Returns [`Error::Api`] if any worker fails to serialize.
pub fn encode(workers: &[Worker]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for worker in workers {
        write_line(&mut out, worker)?;
    }
    Ok(out)
}

/// Parse one JSONL line into a [`Worker`].
///
/// # Errors
///
/// Returns [`serde_json::Error`] on malformed JSON or schema mismatch.
pub fn parse_line(line: &str) -> serde_json::Result<Worker> {
    serde_json::from_str(line)
}

#[cfg(test)]
mod tests {
    use super::{encode, parse_line};
    use crate::models::{Gender, HumanName, Worker, WorkerType};

    #[test]
    fn jsonl_encode_round_trips_losslessly() {
        let mut w = Worker::new(
            HumanName {
                use_type: None,
                family: "Evans".to_string(),
                given: vec!["Gareth".to_string()],
                prefix: vec!["Dr".to_string()],
                suffix: vec![],
            },
            Gender::Male,
        );
        w.worker_type = Some(WorkerType::Doctor);
        w.tax_id = Some("999-88-7777".to_string());

        let bytes = encode(std::slice::from_ref(&w)).expect("encode");
        let text = std::str::from_utf8(&bytes).expect("utf-8");
        let parsed = parse_line(text.trim_end()).expect("parse");
        assert_eq!(parsed.id, w.id);
        assert_eq!(parsed.name.family, "Evans");
        assert_eq!(parsed.worker_type, Some(WorkerType::Doctor));
        assert_eq!(parsed.tax_id.as_deref(), Some("999-88-7777"));
    }
}
