//! Privacy and data-masking utilities.
//!
//! Supports the privacy endpoints:
//! [`mask_worker`](crate::privacy::mask_worker) redacts sensitive fields for
//! the masked-view endpoint,
//! [`export_worker_data`](crate::privacy::export_worker_data) serialises a
//! full record for GDPR right-of-access, and
//! [`has_active_consent`](crate::privacy::has_active_consent) gates
//! purpose-bound processing.
//!
//! # Examples
//!
//! ```
//! use worker_service::privacy::mask_worker;
//! use worker_service::models::{Worker, HumanName, Gender};
//!
//! let mut w = Worker::new(
//!     HumanName { use_type: None, family: "Smith".into(),
//!         given: vec!["John".into()], prefix: vec![], suffix: vec![] },
//!     Gender::Male,
//! );
//! w.tax_id = Some("123-45-6789".into());
//! let masked = mask_worker(&w);
//! assert_eq!(masked.tax_id.as_deref(), Some("***-**-6789"));
//! // Non-sensitive fields are untouched.
//! assert_eq!(masked.name.family, "Smith");
//! ```

use crate::models::{Gender, HumanName, Worker};
use authentication_verifier::MaskPlan;

/// Returns a clone of `worker` with sensitive fields redacted: the tax ID,
/// SSN/TAX/passport/driver's-license identifiers, all document numbers, and
/// phone/SMS/fax telecom values are masked to their last four characters.
/// Names, addresses, and email are left untouched.
#[must_use]
pub fn mask_worker(worker: &Worker) -> Worker {
    let mut masked = worker.clone();

    // Mask tax ID: show only last 4 characters
    if let Some(ref tid) = masked.tax_id {
        masked.tax_id = Some(mask_value(tid, 4));
    }

    // Mask SSN and other sensitive identifiers
    for id in &mut masked.identifiers {
        match id.identifier_type {
            crate::models::IdentifierType::SSN
            | crate::models::IdentifierType::TAX
            | crate::models::IdentifierType::PPN
            | crate::models::IdentifierType::DL => {
                id.value = mask_value(&id.value, 4);
            }
            _ => {}
        }
    }

    // Mask document numbers
    for doc in &mut masked.documents {
        doc.number = mask_value(&doc.number, 4);
    }

    // Mask phone numbers: show only last 4 digits
    mask_phone_numbers(&mut masked.telecom);
    // An emergency contact is a third party: their numbers are masked as
    // the record's own are. They were left whole, so the masked view
    // showed a stranger's phone number beside the subject's masked one.
    for contact in &mut masked.emergency_contacts {
        mask_phone_numbers(&mut contact.telecom);
    }

    masked
}

/// Map a serialized [`Worker`] field name to its ABAC field group (`NW-3`).
///
/// Every serialized field belongs to one canonical group; any unknown/unassigned
/// field name returns `None` and is hidden fail-closed under any active mask or
/// field-group obligation.
#[must_use]
pub fn worker_field_group(field_name: &str) -> Option<&'static str> {
    match field_name {
        "name" | "additional_names" | "worker_type" => Some("identity"),
        "tax_id" | "identifiers" => Some("identifiers"),
        "documents" => Some("documents"),
        "telecom" => Some("contacts"),
        "emergency_contacts" => Some("emergency_contacts"),
        "addresses" => Some("addresses"),
        "gender" | "birth_date" | "deceased" | "deceased_datetime" | "marital_status"
        | "multiple_birth" => Some("demographics"),
        "photo" => Some("photos"),
        "links" => Some("links"),
        "id" | "active" | "managing_organization" | "created_at" | "updated_at" => Some("metadata"),
        _ => None,
    }
}

/// The field groups replacing a whole worker writes: every group
/// [`worker_field_group`] names.
const REPLACED_GROUPS: [&str; 10] = [
    "identity",
    "identifiers",
    "documents",
    "contacts",
    "emergency_contacts",
    "addresses",
    "demographics",
    "photos",
    "links",
    "metadata",
];

/// Whether `plan` hides any field that replacing a whole worker writes. Such
/// a caller must not replace it: sending back the masked view would store
/// the redacted values over the real ones. A group that is not of the
/// record itself, such as `assessments`, hides nothing here.
#[must_use]
pub fn hides_replaced_fields(plan: &MaskPlan) -> bool {
    REPLACED_GROUPS.iter().any(|group| plan.masks_group(group))
}

/// Project `worker` according to an ABAC [`MaskPlan`] (`NW-3`).
///
/// - Empty plan → returns `worker` untouched.
/// - `plan.mask_all` (`"mask"`, `"mask:"`, or client `mask_sensitive`) →
///   applies the legacy [`mask_worker`] partial redaction (`***-**-6789`), preserving
///   compatibility with all existing masked-view callers.
/// - Targeted `"mask:<group>"` entries → hides the full fields in each named group.
#[must_use]
pub fn mask_worker_with_plan(worker: &Worker, plan: &MaskPlan) -> Worker {
    // Exhaustive field binding ensures any field added to `Worker` must be
    // reviewed and assigned to a canonical field group above (`NWS-A4`).
    let Worker {
        id: _,
        active: _,
        name: _,
        additional_names: _,
        worker_type: _,
        tax_id: _,
        identifiers: _,
        documents: _,
        telecom: _,
        emergency_contacts: _,
        addresses: _,
        gender: _,
        birth_date: _,
        deceased: _,
        deceased_datetime: _,
        marital_status: _,
        multiple_birth: _,
        photo: _,
        managing_organization: _,
        links: _,
        created_at: _,
        updated_at: _,
    } = worker;

    if plan.is_empty() {
        return worker.clone();
    }

    let mut masked = if plan.mask_all {
        mask_worker(worker)
    } else {
        worker.clone()
    };

    for group in &plan.groups {
        match group.as_str() {
            "identity" => {
                masked.name = HumanName {
                    use_type: None,
                    family: "***".to_string(),
                    given: Vec::new(),
                    prefix: Vec::new(),
                    suffix: Vec::new(),
                };
                masked.additional_names.clear();
                masked.worker_type = None;
            }
            "identifiers" => {
                masked.tax_id = None;
                masked.identifiers.clear();
            }
            "documents" => masked.documents.clear(),
            "contacts" => masked.telecom.clear(),
            "emergency_contacts" => masked.emergency_contacts.clear(),
            "addresses" => masked.addresses.clear(),
            "demographics" => {
                masked.gender = Gender::Unknown;
                masked.birth_date = None;
                masked.deceased = false;
                masked.deceased_datetime = None;
                masked.marital_status = None;
                masked.multiple_birth = None;
            }
            "photos" => masked.photo.clear(),
            "links" => masked.links.clear(),
            "metadata" => masked.managing_organization = None,
            // Unknown group names (e.g. `"assessments"` enforced on assessment routes)
            // require no additional top-level `Worker` field clearing.
            _ => {}
        }
    }

    masked
}

/// Apply ABAC `obligations` and client `mask_sensitive` parameter to `worker`.
#[must_use]
pub fn mask_worker_with_obligations(
    worker: &Worker,
    obligations: &[String],
    mask_sensitive: bool,
) -> Worker {
    let mut plan = MaskPlan::from_obligations(obligations);
    if mask_sensitive {
        plan = plan.with_mask_all();
    }
    mask_worker_with_plan(worker, &plan)
}

/// Mask phone, SMS and fax values to their last four characters, leaving
/// e-mail and other systems as they are.
fn mask_phone_numbers(telecom: &mut [crate::models::ContactPoint]) {
    for cp in telecom {
        match cp.system {
            crate::models::ContactPointSystem::Phone
            | crate::models::ContactPointSystem::Sms
            | crate::models::ContactPointSystem::Fax => {
                cp.value = mask_value(&cp.value, 4);
            }
            _ => {}
        }
    }
}

/// Masks all but the last `visible_chars` characters of `value`, replacing
/// each masked *alphanumeric* with `'*'` while leaving punctuation in place
/// (so "123-45-6789" becomes "***-**-6789"). Values no longer than
/// `visible_chars` are returned unchanged.
fn mask_value(value: &str, visible_chars: usize) -> String {
    // Counted in `char`s, not bytes: slicing by byte length panicked on a
    // value with a multi-byte character near the cut.
    let char_count = value.chars().count();
    if char_count <= visible_chars {
        return value.to_string();
    }
    let hidden = char_count - visible_chars;
    value
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if i < hidden && c.is_alphanumeric() {
                '*'
            } else {
                c
            }
        })
        .collect()
}

/// Returns `true` when `consents` contains an entry of the given type that is
/// [`Active`](crate::models::ConsentStatus::Active) and not past its expiry
/// date (a `None` expiry is treated as never-expiring).
#[must_use]
pub fn has_active_consent(
    consents: &[crate::models::Consent],
    consent_type: crate::models::ConsentType,
) -> bool {
    let today = chrono::Utc::now().date_naive();

    consents.iter().any(|c| {
        c.consent_type == consent_type
            && c.status == crate::models::ConsentStatus::Active
            && c.expiry_date.is_none_or(|exp| exp >= today)
    })
}

/// Serialises the full worker record to a JSON value for a GDPR
/// right-of-access export. Falls back to `Value::Null` only if serialisation
/// fails (which, for the always-serializable [`Worker`], does not happen in
/// practice).
#[must_use]
pub fn export_worker_data(worker: &Worker) -> serde_json::Value {
    serde_json::to_value(worker).unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Multi-byte characters are counted as characters, and never sliced
    /// through: this panicked when the cut fell inside one.
    #[test]
    fn mask_value_is_char_safe() {
        assert_eq!(mask_value("€€€€€€", 4), "€€€€€€");
        assert_eq!(mask_value("1é345", 4), "*é345");
        assert_eq!(mask_value("josé@ex.com", 4), "****@**.com");
        assert_eq!(mask_value("naïve12", 4), "***ve12");
    }

    /// Masking keeps the last N chars and leaves punctuation in place.
    #[test]
    fn test_mask_value() {
        assert_eq!(mask_value("123-45-6789", 4), "***-**-6789");
        assert_eq!(mask_value("AB12345", 4), "***2345");
        assert_eq!(mask_value("short", 10), "short");
    }

    /// Tax ID and SSN are masked while the family name is preserved.
    #[test]
    fn test_mask_worker() {
        use crate::models::*;

        let mut worker = Worker::new(
            HumanName {
                use_type: None,
                family: "Smith".into(),
                given: vec!["John".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Male,
        );
        worker.tax_id = Some("123-45-6789".into());
        worker
            .identifiers
            .push(Identifier::ssn("123-45-6789".into()));

        let masked = mask_worker(&worker);
        assert_eq!(masked.tax_id.as_deref(), Some("***-**-6789"));
        assert_eq!(masked.identifiers[0].value, "***-**-6789");
        // Family name should NOT be masked
        assert_eq!(masked.name.family, "Smith");
    }

    /// Masking an email keeps the last four characters visible.
    #[test]
    fn test_mask_email() {
        // mask_value on an email-like string
        let masked = mask_value("john.doe@example.com", 4);
        assert_eq!(
            masked.get(masked.len() - 4..),
            Some(".com"),
            "Should keep last 4 chars visible, got {masked}"
        );
        assert!(masked.contains('*'), "Should contain masked characters");
    }

    /// Masking a phone keeps the last four digits visible.
    #[test]
    fn test_mask_phone() {
        let masked = mask_value("+1-555-123-4567", 4);
        assert!(
            masked.ends_with("4567"),
            "Last 4 digits should be visible, got {masked}"
        );
    }

    /// Masking an SSN yields the canonical "***-**-NNNN" form.
    #[test]
    fn test_mask_ssn() {
        let masked = mask_value("123-45-6789", 4);
        assert_eq!(masked, "***-**-6789");
    }

    /// Values no longer than the visible count are returned unchanged.
    #[test]
    fn test_mask_short_value() {
        // Value shorter than visible_chars should be returned as-is
        assert_eq!(mask_value("AB", 4), "AB");
        assert_eq!(mask_value("", 4), "");
        assert_eq!(mask_value("ABCD", 4), "ABCD");
    }

    /// The GDPR export is a JSON object containing the core worker fields.
    #[test]
    fn test_export_worker_data_includes_all_fields() {
        use crate::models::*;

        let mut worker = Worker::new(
            HumanName {
                use_type: None,
                family: "Doe".into(),
                given: vec!["Jane".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        worker.tax_id = Some("987-65-4321".into());
        worker.birth_date = Some(chrono::NaiveDate::from_ymd_opt(1990, 5, 20).unwrap());

        let export = export_worker_data(&worker);
        assert!(export.is_object(), "Export should be a JSON object");
        let obj = export.as_object().unwrap();
        assert!(obj.contains_key("name"), "Export should contain name");
        assert!(obj.contains_key("gender"), "Export should contain gender");
        assert!(obj.contains_key("tax_id"), "Export should contain tax_id");
        assert!(
            obj.contains_key("birth_date"),
            "Export should contain birth_date"
        );
        assert!(obj.contains_key("id"), "Export should contain id");
    }

    /// An active, unexpired consent of the right type is detected.
    #[test]
    fn test_consent_active_check() {
        use crate::models::{Consent, ConsentStatus, ConsentType};

        let consent = Consent {
            id: uuid::Uuid::new_v4(),
            worker_id: uuid::Uuid::new_v4(),
            consent_type: ConsentType::DataProcessing,
            status: ConsentStatus::Active,
            granted_date: chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            expiry_date: Some(chrono::NaiveDate::from_ymd_opt(2099, 12, 31).unwrap()),
            revoked_date: None,
            purpose: Some("General data processing".into()),
            method: Some("electronic".into()),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };

        assert!(has_active_consent(&[consent], ConsentType::DataProcessing));
    }

    /// A consent past its expiry date is not treated as active.
    #[test]
    fn test_consent_expired_check() {
        use crate::models::{Consent, ConsentStatus, ConsentType};

        let expired_consent = Consent {
            id: uuid::Uuid::new_v4(),
            worker_id: uuid::Uuid::new_v4(),
            consent_type: ConsentType::Marketing,
            status: ConsentStatus::Active,
            granted_date: chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            expiry_date: Some(chrono::NaiveDate::from_ymd_opt(2021, 1, 1).unwrap()), // expired
            revoked_date: None,
            purpose: None,
            method: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };

        assert!(
            !has_active_consent(&[expired_consent], ConsentType::Marketing),
            "Expired consent should not be considered active"
        );
    }

    /// An emergency contact's phone number is masked like the subject's
    /// own; it was returned whole in the masked view. Their e-mail is left,
    /// as the subject's is.
    #[test]
    fn emergency_contact_phone_numbers_are_masked() {
        use crate::models::*;

        let mut subject = Worker::new(
            HumanName {
                use_type: None,
                family: "Smith".into(),
                given: vec!["John".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Male,
        );
        subject.emergency_contacts.push(
            serde_json::from_value(serde_json::json!({
                "name": "Jane Smith",
                "relationship": "spouse",
                "telecom": [
                    { "system": "phone", "value": "+44 7700 900123" },
                    { "system": "email", "value": "jane@example.org" }
                ],
                "is_primary": true
            }))
            .expect("an emergency contact"),
        );

        let masked = mask_worker(&subject);
        let telecom = &masked.emergency_contacts[0].telecom;
        assert_eq!(telecom[0].value, "+** **** **0123");
        assert_eq!(telecom[1].value, "jane@example.org");
        assert_eq!(masked.emergency_contacts[0].name, "Jane Smith");
    }

    #[test]
    fn every_serialized_worker_field_has_a_group() {
        use crate::models::*;

        let worker = Worker::new(
            HumanName {
                use_type: Some(NameUse::Official),
                family: "Evans".into(),
                given: vec!["Gareth".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Male,
        );
        let serde_json::Value::Object(mut obj) = serde_json::to_value(&worker).unwrap() else {
            panic!("worker must serialize to object");
        };
        for key in obj.keys() {
            assert!(
                worker_field_group(key).is_some(),
                "Worker field `{key}` must belong to an ABAC field group"
            );
        }

        // Unassigned fields fail closed under any active field-group obligation.
        obj.insert(
            "sickness_notes".to_string(),
            serde_json::Value::String("classified".into()),
        );
        let plan = MaskPlan::from_obligations(&["mask:assessments".into()]);
        authentication_verifier::mask_json_object_fields(&mut obj, &plan, worker_field_group);
        assert!(obj.contains_key("name"));
        assert!(!obj.contains_key("sickness_notes"));
    }

    #[test]
    fn mask_worker_with_field_groups_hides_only_targeted_groups() {
        use crate::models::*;

        let mut w = Worker::new(
            HumanName {
                use_type: None,
                family: "Davies".into(),
                given: vec!["Nia".into()],
                prefix: vec![],
                suffix: vec![],
            },
            Gender::Female,
        );
        w.tax_id = Some("123-45-6789".into());
        w.identifiers.push(Identifier::ssn("123-45-6789".into()));
        w.telecom.push(ContactPoint {
            system: ContactPointSystem::Phone,
            value: "+447700900111".into(),
            use_type: None,
        });

        let id_masked = mask_worker_with_obligations(&w, &["mask:identifiers".into()], false);
        assert_eq!(id_masked.name.family, "Davies");
        assert!(id_masked.tax_id.is_none());
        assert!(id_masked.identifiers.is_empty());
        assert_eq!(id_masked.telecom.len(), 1);

        let contact_masked = mask_worker_with_obligations(&w, &["mask:contacts".into()], false);
        assert_eq!(contact_masked.tax_id.as_deref(), Some("123-45-6789"));
        assert!(contact_masked.telecom.is_empty());

        // Legacy bare `"mask"` preserves partial redaction (`***-**-6789`).
        let legacy_masked = mask_worker_with_obligations(&w, &["mask".into()], false);
        assert_eq!(legacy_masked.tax_id.as_deref(), Some("***-**-6789"));
        assert_eq!(legacy_masked.name.family, "Davies");

        // Malformed `"mask:"` escalates fail-closed to legacy whole-record masking.
        let malformed_masked = mask_worker_with_obligations(&w, &["mask:".into()], false);
        assert_eq!(malformed_masked.tax_id.as_deref(), Some("***-**-6789"));
    }

    /// Every field group of the record is one its replacement writes, so a
    /// new group cannot be masked and still be written back.
    #[test]
    fn a_plan_hiding_any_record_group_hides_replaced_fields() {
        let plan = |token: &str| MaskPlan::from_obligations(&[token.to_string()]);
        let name = HumanName {
            use_type: None,
            family: "Davies".into(),
            given: vec![],
            prefix: vec![],
            suffix: vec![],
        };
        let record = serde_json::to_value(Worker::new(name, Gender::Female)).unwrap();
        for field in record.as_object().unwrap().keys() {
            let group = worker_field_group(field).expect("every field has a group");
            assert!(
                hides_replaced_fields(&plan(&format!("mask:{group}"))),
                "{group}"
            );
        }
        assert!(hides_replaced_fields(&plan("mask")));
        assert!(hides_replaced_fields(&plan("mask:")));
        assert!(!hides_replaced_fields(&plan("mask:assessments")));
        assert!(!hides_replaced_fields(&plan("audit")));
    }
}
