### Privacy

- Data masking for sensitive fields (coordinates, telephone numbers, email contacts, postal addresses)
- Masked person view endpoint (GET /\*/{id}/masked)
- GDPR data export (GET /\*/{id}/export)
- Consent management model (DataProcessing, DataSharing, Marketing, Research)
- Consent status tracking (Active, Revoked, Expired)
- Active consent checking utility

### Erasure (GDPR Art. 17)

Person, worker, case and care-pathway serve `POST /api/<plural>/{id}/erase`,
which destroys the data and cannot be undone. In one transaction it:

- replaces the payload with a tombstone and redacts the audit rows' content;
- deletes the record's published outbox rows, and puts the tombstone name in
  those still to be sent;
- withdraws its cross-service links
  ([cross-service-linking.md](cross-service-linking.md) §5.4).

After the commit it clears the in-memory event buffer and the search index. The
buffer is per process, so another replica keeps its own until it restarts.

**Erasure does not cascade through merges.** A merge copies one record's content
into another, and the other may be a different person's record if the merge was
wrong. The response lists every connected record not yet erased in
`also_held_by`. The erasure is complete only when the caller has erased each of
those too.

Not cleared: bulk artifact files, which expire on their own, and an operator's
free text in care-pathway's merge `reason`.

### Fairness/bias slices by demographic attributes — computed by the caller, not the registry

Settled family-wide (repo `tasks.md` PA-5, from care-pathway's
[OQ-7](../../care-pathway/spec/16-open-questions.md)): a fairness or
bias slice ("who is breaching the standard, by age/sex/ethnicity/
deprivation") is **never computed inside an entity registry**. The
registries that carry demographic attributes (person) and the ones that
carry the outcome being sliced (e.g. care-pathway's [time-based
analysis](time-based-analysis.md)) are different services by design, and
joining them inside either one makes it a processor of data it never
collected for that purpose, with everything that implies for consent and
export governance.

The answer is instead: **the caller joins in its own secure processing
environment, over already-exported features** — care-pathway's
`journey_features` codec ([bulk-import-export.md
§5.1](bulk-import-export.md), PA-4) is exactly what such an export is
for. A registry may still offer `journey_features`/equivalent exports
(patient-level, gated as a disclosure, never as a read — §5.1), but it
does not itself perform the demographic join, the standardised-
mean-difference computation, or the case-mix adjustment. This closes the
question for every entity that might otherwise re-open it (`case`,
`patient-flow`) — the join-elsewhere answer is the family's, not a
per-service call.

### Special-category status follows content, not only setting — and reaches the operational layer

Settled by `care-pathway` T-15a and T-15h (and audited family-wide in `tasks.md` TI-2):

1. **Special-category status follows content, not only setting.** A record whose coded content or recorded instruments are special-category (for example mental-health condition codes — ICD-10 chapter V `F00`–`F99`, ICD-11 chapter 06 `6*` — or recorded mental-health screening instruments) is sensitive whatever its care setting or structural container (for example, a critical-care psychology pathway is `Inpatient`, yet every instance on it carries trauma, anxiety, and depression scores).
   - **Widen an existing attribute rather than adding a parallel one (fail-closed).** When deployed policies already key on an existing attribute (such as `care-pathway`'s `resource.sensitive_setting`), widen what sets that attribute and keep its name for compatibility; adding a parallel `sensitive_content` attribute leaves deployed policies silently not covering the new case (fail-open).
   - **State vocabulary limits honestly; never guess.** When a coding system cannot be placed in a sensitive hierarchy without a terminology server (e.g. SNOMED CT) or a field is free text, document the limit rather than guessing from code structure or substrings.
2. **A sensitivity or scope attribute protects only what takes a record-level decision against it.** Every operational and sub-resource layer — enrolments, stays, transfers, bed requests, Red2Green days, infection flags, segments, measures, masked views, and per-record/ward audit slices — must take a record-level ABAC decision against the parent record or ward attributes (`authorize_record`), never relying on the coarse blanket guard alone.
   - **Aggregates, lists, and masked views follow the single read** (`agents/share/security.md` invariant 5): list endpoints omit denied records (concealment), masked views withhold identifying and special-category clinical content across every view, and callers under a `mask` obligation are refused writes that would mutate protected operational records.
3. **Per-service audit status (checked 2026-12-02, TI-2):**
   - `care-pathway`: `sensitive_setting` widened to ICD-10 Ch. V / ICD-11 Ch. 06 condition codes (T-15a); instance, measure, cohort, screening, and time-analysis handlers take record-level decisions against the pathway template (`controllers/access.rs`, T-15h).
   - `case`: `case_resource_attrs` maps `resource.case_type`, `resource.status`, `resource.priority` directly (no setting-only boolean sensitivity flag; `Case` has no clinical condition codes or instruments, and `case/spec/12-compliance.md` §12.1 prohibits personal/clinical content in `keywords`). Record-level checks also cover `GET /api/cases/{pid}/masked`, `GET /api/cases/{pid}/audit`, `POST /api/cases/merge`, and `POST /api/cases/{pid}/erase`.
   - `patient-flow`: `ward_resource_attrs` includes `resource.specialty` alongside `ward`/`ward_code`/`kind`, and `stay_resource_attrs_with_ward` / `bed_request_resource_attrs` carry ward and specialty attributes without guessing a boolean sensitivity flag from free text. Record-level checks cover all stay mutations (`admit`, `update`, `transfer`, `discharge-ready`, `discharge`, `red-green`, `infection-flags` add/clear), bed-request endpoints (`create`, `list`, `eligible`, `allocate`, `cancel`), bed state transitions (`POST /api/beds/{pid}/state`), ward handover (`GET /api/audits?ward=`), and per-entity audit (`GET /api/audits/{entity_pid}`). Masked `get_stay` and `whiteboard` views also redact `infection.organism` and `red_green.note` while keeping bed state and precaution class visible.
