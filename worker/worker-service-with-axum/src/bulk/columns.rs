//! Worker wire-type flattening declaration (`agents/share/bulk-import-export.md` §5).
//!
//! Mirrors person's shared column specification while including Worker's
//! `worker_type` field so CSV and TSV exports capture every `Worker` field.

use serde_json::Value;

/// How a column's value is serialized to text.
#[derive(Clone, Copy)]
pub enum Kind {
    /// Scalar JSON value rendered directly (`Null` -> empty cell).
    Scalar,
    /// Boolean value rendered as `"true"` / `"false"` (`Null` -> empty cell).
    Bool,
    /// Nested array or object serialized as compact JSON text.
    Json,
}

/// One column in flat CSV/TSV export output.
pub struct Column {
    /// Header column name.
    pub header: &'static str,
    /// Path into the serialized [`crate::models::Worker`] JSON object.
    pub path: &'static [&'static str],
    /// Rendering classification.
    pub kind: Kind,
}

/// Ordered column list matching the Worker domain schema (§10.4).
pub const COLUMNS: &[Column] = &[
    col("id", &["id"], Kind::Scalar),
    col("active", &["active"], Kind::Bool),
    col("worker_type", &["worker_type"], Kind::Scalar),
    col("name.family", &["name", "family"], Kind::Scalar),
    col("name.use_type", &["name", "use_type"], Kind::Scalar),
    col("name.given", &["name", "given"], Kind::Json),
    col("name.prefix", &["name", "prefix"], Kind::Json),
    col("name.suffix", &["name", "suffix"], Kind::Json),
    col("gender", &["gender"], Kind::Scalar),
    col("birth_date", &["birth_date"], Kind::Scalar),
    col("tax_id", &["tax_id"], Kind::Scalar),
    col("deceased", &["deceased"], Kind::Bool),
    col("deceased_datetime", &["deceased_datetime"], Kind::Scalar),
    col("marital_status", &["marital_status"], Kind::Scalar),
    col("multiple_birth", &["multiple_birth"], Kind::Bool),
    col(
        "managing_organization",
        &["managing_organization"],
        Kind::Scalar,
    ),
    col("created_at", &["created_at"], Kind::Scalar),
    col("updated_at", &["updated_at"], Kind::Scalar),
    col("identifiers", &["identifiers"], Kind::Json),
    col("additional_names", &["additional_names"], Kind::Json),
    col("telecom", &["telecom"], Kind::Json),
    col("documents", &["documents"], Kind::Json),
    col("emergency_contacts", &["emergency_contacts"], Kind::Json),
    col("addresses", &["addresses"], Kind::Json),
    col("photo", &["photo"], Kind::Json),
    col("links", &["links"], Kind::Json),
];

const fn col(header: &'static str, path: &'static [&'static str], kind: Kind) -> Column {
    Column { header, path, kind }
}

/// Export header row in [`COLUMNS`] order.
#[must_use]
pub fn header() -> Vec<&'static str> {
    COLUMNS.iter().map(|c| c.header).collect()
}

/// Navigate `value` by `path`, returning [`Value::Null`] when absent.
#[must_use]
pub fn get<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    let mut cur = value;
    for key in path {
        cur = cur.get(*key).unwrap_or(&Value::Null);
    }
    cur
}

/// Set `val` at `path` inside `map`, creating intermediate objects.
pub fn set(map: &mut serde_json::Map<String, Value>, path: &[&str], val: Value) {
    match path {
        [key] => {
            map.insert((*key).to_string(), val);
        }
        [key, rest @ ..] => {
            let entry = map
                .entry((*key).to_string())
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Value::Object(obj) = entry {
                set(obj, rest, val);
            }
        }
        [] => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, header};
    use crate::models::{Gender, HumanName, Worker, WorkerType};

    #[test]
    fn header_lists_every_worker_top_level_field() {
        let mut worker = Worker::new(
            HumanName {
                use_type: None,
                family: "Okafor".to_string(),
                given: vec!["Ada".to_string()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        worker.worker_type = Some(WorkerType::Doctor);

        // Exhaustive destructure guarantees any new field on `Worker` must be
        // reviewed for inclusion in `COLUMNS`.
        let Worker {
            id: _,
            identifiers: _,
            active: _,
            name: _,
            additional_names: _,
            telecom: _,
            gender: _,
            worker_type: _,
            birth_date: _,
            tax_id: _,
            documents: _,
            emergency_contacts: _,
            deceased: _,
            deceased_datetime: _,
            addresses: _,
            marital_status: _,
            multiple_birth: _,
            photo: _,
            managing_organization: _,
            links: _,
            created_at: _,
            updated_at: _,
        } = &worker;

        let serialized = serde_json::to_value(&worker).expect("serialize worker");
        let roots: std::collections::HashSet<&str> = COLUMNS.iter().map(|c| c.path[0]).collect();
        for key in serialized.as_object().expect("json object").keys() {
            assert!(
                roots.contains(key.as_str()),
                "serialized field {key} missing from COLUMNS"
            );
        }

        let h = header();
        assert_eq!(h.len(), COLUMNS.len());
        assert_eq!(h.first(), Some(&"id"));
        assert!(h.contains(&"worker_type"));
        assert!(h.contains(&"name.family"));
    }
}
