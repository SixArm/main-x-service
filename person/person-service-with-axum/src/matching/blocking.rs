//! Which records a probe is scored against.

use chrono::Datelike;
use uuid::Uuid;

use crate::db::PersonRepository;
use crate::models::Person;
use crate::search::SearchEngine;

/// Most namesakes scored beyond the name search.
const SAME_NAME_MAX: i64 = 1_000;

/// Most records sharing an identifier that are scored.
const SAME_IDENTIFIER_MAX: i64 = 1_000;

/// The records to score against `probe`: those chosen by name, and every
/// record sharing a tax ID, identifier value or document number with it.
///
/// A failed namesake or identifier lookup is logged and leaves the rest.
///
/// # Errors
///
/// When the search itself fails.
pub async fn candidate_ids(
    repository: &dyn PersonRepository,
    search: &SearchEngine,
    probe: &Person,
    block: usize,
) -> crate::Result<Vec<Uuid>> {
    let mut ids = name_candidate_ids(repository, search, probe, block).await?;
    let keys = identifier_keys(probe);
    if keys.is_empty() {
        return Ok(ids);
    }
    match repository
        .ids_sharing_identifier(&keys, SAME_IDENTIFIER_MAX)
        .await
    {
        Ok(shared) => {
            let seen: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
            ids.extend(shared.into_iter().filter(|id| !seen.contains(id)));
        }
        Err(error) => tracing::warn!(%error, "identifier lookup failed"),
    }
    Ok(ids)
}

/// The probe's tax ID, identifier values and document numbers, in the form
/// [`PersonRepository::ids_sharing_identifier`] compares.
fn identifier_keys(probe: &Person) -> Vec<String> {
    let mut keys: Vec<String> = probe
        .tax_id
        .iter()
        .chain(probe.identifiers.iter().map(|id| &id.value))
        .chain(probe.documents.iter().map(|d| &d.number))
        .map(|value| {
            value
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|key| !key.is_empty())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The records chosen by name: up to `block` name-search hits and,
/// when that block is full and so may have left some out, every namesake
/// sharing the probe's birth date or first given name.
///
/// A failed namesake lookup is logged and leaves the search hits.
///
/// # Errors
///
/// When the search itself fails.
async fn name_candidate_ids(
    repository: &dyn PersonRepository,
    search: &SearchEngine,
    probe: &Person,
    block: usize,
) -> crate::Result<Vec<Uuid>> {
    let year = probe.birth_date.map(|d| d.year());
    let hits = search.search_by_name_and_year(&probe.name.family, year, block)?;
    let full = hits.len() >= block;
    let mut ids: Vec<Uuid> = hits
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect();
    if !full {
        return Ok(ids);
    }
    let given = probe.name.given.first().map(String::as_str);
    match repository
        .ids_sharing_name(&probe.name.family, given, probe.birth_date, SAME_NAME_MAX)
        .await
    {
        Ok(namesakes) => {
            if namesakes.len() >= usize::try_from(SAME_NAME_MAX).unwrap_or(usize::MAX) {
                tracing::warn!(
                    limit = SAME_NAME_MAX,
                    "more namesakes than are compared; a duplicate may be missed"
                );
            }
            let seen: std::collections::HashSet<Uuid> = ids.iter().copied().collect();
            ids.extend(namesakes.into_iter().filter(|id| !seen.contains(id)));
        }
        Err(error) => tracing::warn!(%error, "namesake lookup failed"),
    }
    Ok(ids)
}
