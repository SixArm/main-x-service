//! Streaming CSV and TSV codec for worker bulk export (`agents/share/bulk-import-export.md` §5).

use std::io::Write;

use serde_json::Value;

use crate::models::Worker;
use crate::{Error, Result};

use super::columns::{COLUMNS, Kind, get, header, set};

fn render(value: &Value, kind: Kind) -> String {
    match kind {
        Kind::Scalar | Kind::Bool => match value {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        },
        Kind::Json => value.to_string(),
    }
}

/// Streaming CSV/TSV export writer emitting the header row on construction and
/// one record at a time without buffering the full export in memory.
pub struct CsvExportWriter<W: Write> {
    writer: csv::Writer<W>,
}

impl<W: Write> CsvExportWriter<W> {
    /// Construct a writer over `inner` using `delimiter` and emit the header row immediately.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`] if writing the header row fails.
    pub fn new(inner: W, delimiter: u8) -> Result<Self> {
        let mut writer = csv::WriterBuilder::new()
            .delimiter(delimiter)
            .from_writer(inner);
        writer
            .write_record(header())
            .map_err(|e| Error::Api(format!("write CSV header: {e}")))?;
        Ok(Self { writer })
    }

    /// Serialize and write one [`Worker`] row.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`] if worker serialization or writing the row fails.
    pub fn write_worker(&mut self, worker: &Worker) -> Result<()> {
        let value = serde_json::to_value(worker)
            .map_err(|e| Error::Api(format!("serialize worker to CSV: {e}")))?;
        let row: Vec<String> = COLUMNS
            .iter()
            .map(|c| render(get(&value, c.path), c.kind))
            .collect();
        self.writer
            .write_record(&row)
            .map_err(|e| Error::Api(format!("write CSV row: {e}")))
    }

    /// Flush buffered CSV output and recover the underlying writer.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Api`] if flushing fails.
    pub fn finish(self) -> Result<W> {
        self.writer
            .into_inner()
            .map_err(|e| Error::Api(format!("finish CSV: {e}")))
    }
}

/// Encode a slice of workers into CSV or TSV bytes using `delimiter`.
///
/// # Errors
///
/// Returns [`Error::Api`] if serialization or writing fails.
pub fn encode(workers: &[Worker], delimiter: u8) -> Result<Vec<u8>> {
    let mut writer = CsvExportWriter::new(Vec::new(), delimiter)?;
    for worker in workers {
        writer.write_worker(worker)?;
    }
    writer.finish()
}

/// Parse CSV/TSV bytes produced by [`encode`] back into per-row `Worker` results.
///
/// # Errors
///
/// Returns [`Error::Validation`] if the header or CSV record framing is invalid.
pub fn decode(input: &[u8], delimiter: u8) -> Result<Vec<serde_json::Result<Worker>>> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .from_reader(input);
    let headers = rdr
        .headers()
        .map_err(|e| Error::Validation(format!("read CSV header: {e}")))?
        .clone();
    let indices: Vec<Option<usize>> = COLUMNS
        .iter()
        .map(|c| headers.iter().position(|h| h == c.header))
        .collect();

    let mut out = Vec::new();
    for record in rdr.records() {
        let record = record.map_err(|e| Error::Validation(format!("read CSV row: {e}")))?;
        out.push(record_to_worker(&record, &indices));
    }
    Ok(out)
}

fn record_to_worker(
    record: &csv::StringRecord,
    indices: &[Option<usize>],
) -> serde_json::Result<Worker> {
    let mut map = serde_json::Map::new();
    for (column, index) in COLUMNS.iter().zip(indices) {
        let cell = index.and_then(|i| record.get(i)).unwrap_or("");
        match column.kind {
            Kind::Scalar => {
                if !cell.is_empty() {
                    set(&mut map, column.path, Value::String(cell.to_string()));
                }
            }
            Kind::Bool => {
                if !cell.is_empty() {
                    set(&mut map, column.path, Value::Bool(cell == "true"));
                }
            }
            Kind::Json => {
                if !cell.is_empty() {
                    set(&mut map, column.path, serde_json::from_str(cell)?);
                }
            }
        }
    }
    serde_json::from_value(Value::Object(map))
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};
    use crate::models::{Gender, HumanName, Identifier, IdentifierType, Worker, WorkerType};

    #[test]
    fn csv_and_tsv_encode_decode_round_trip() {
        let mut w = Worker::new(
            HumanName {
                use_type: None,
                family: "Jones, Jr.\tII".to_string(),
                given: vec!["Megan".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        w.worker_type = Some(WorkerType::Nurse);
        w.tax_id = Some("123-45-6789".to_string());
        w.identifiers.push(Identifier::new(
            IdentifierType::SSN,
            "http://hl7.org/fhir/sid/us-ssn".to_string(),
            "987-65-4321".to_string(),
        ));

        for delimiter in *b",\t" {
            let bytes = encode(std::slice::from_ref(&w), delimiter).expect("encode");
            let decoded = decode(&bytes, delimiter).expect("decode");
            assert_eq!(decoded.len(), 1);
            let round = decoded.into_iter().next().unwrap().expect("worker json");
            assert_eq!(round.id, w.id);
            assert_eq!(round.worker_type, Some(WorkerType::Nurse));
            assert_eq!(round.name.family, w.name.family);
            assert_eq!(round.tax_id, w.tax_id);
            assert_eq!(round.identifiers.len(), 1);
            assert_eq!(round.identifiers[0].value, "987-65-4321");
        }
    }
}
