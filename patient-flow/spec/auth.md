# Authentication & authorization

Patient Flow adopts the family stack unchanged
([authentication-sessions.md](../../agents/share/authentication-sessions.md),
[authorization-attributes.md](../../agents/share/authorization-attributes.md),
[security.md](../../agents/share/security.md)).

## Authentication

- Humans: cookie session against the central
  authentication-service; the front-end is a **BFF** (SvelteKit
  server) that exchanges the session for a short-lived **PASETO
  v4.public** token per outbound API call. No token in browser JS.
- Services: bearer PASETO, verified **offline** via
  `authentication-verifier` (`PATIENT_FLOW_PASETO_KEYS_URL` with
  `PATIENT_FLOW_PASETO_KEYS` env fallback, per the family pattern).

## Blanket guard

`PATIENT_FLOW_REQUIRE_AUTH` (default **off**, per the family
activation-gate posture — see security.md §4; activation is a
release gate for any real deployment). Guard-all /
deny-unless-public; public allow-list: `/api/health`, `/_health/live`, `/_health/ready`, `/_health/startup`, docs, `/metrics.prom`.

## ABAC

Standard action derivation (read / write / delete / destructive) with
the shared policy engine. Patient-flow-specific notes:

- **Destructive named POSTs**: none in v1 (no merge/dedupe/import);
  `DELETE` covers it.
- **Suggested deployment vocabulary** (policy config, not code):
  `access = write` for ward staff actions (bed states, stays,
  red2green), `access = admin` for topology changes (wards/bays/
  beds), closures, and deletes; `ward` / `dept` / `specialty` attributes
  to scope staff to their wards or clinical specialties via
  `resource.ward`, `resource.ward_code`, `resource.kind`, and
  `resource.specialty` record-level rules.
- **Record-level checks + masking across the operational layer (TI-2)**:
  whiteboard, locate, stay detail, stay time-analysis, all stay lifecycle
  mutations (`admit`, `PUT`, `transfer` source + destination ward,
  `discharge-ready`, `discharge`, `red-green`, `infection-flags` add/clear),
  bed-request operations (`create`, `list` concealment, `eligible`, `allocate`,
  `cancel`), `POST /api/beds/{pid}/state`, ward handover
  (`GET /api/audits?ward=`), per-entity audits (`GET /api/audits/{pid}`),
  creating, updating or deleting a ward, bay or bed (a new ward on its own
  attributes, a ward update on the ward before and after), and reading one
  ward or bed take record-level ABAC decisions against the
  ward/stay/bed-request
  attributes (`stay_resource_attrs_with_ward`,
  `bed_request_resource_attrs_with_ward`, `ward_resource_attrs`). `GET /api/wards`, eligible
  beds and their count, and the ward rows of `at-a-glance` and
  `capacity/metrics` leave out a ward the caller may not read; site tiles and
  gauges count the whole estate, so they can reveal that ward's totals. Under
  the `mask` obligation, whiteboard and stay detail redact patient display names,
  alerts, `home_location_note`, `infection.organism`, and `red_green.note`,
  locate redacts the display name, and audit snapshots redact the same fields
  and `override_reason`
  (bed states and infection precaution classes remain visible for domestic and
  IPC safety), and masked callers are refused operational writes
  (`authorize_record_write`).
- **One mask**: `mask`, any `mask:<group>` and a malformed `mask:` all give
  the full mask. This service has no field groups, so a policy that names one
  hides more than it asked for, never less.
- **Estate-wide feeds**: `GET /api/audits/recent` and
  `GET /api/events/recent` cross every ward, so they need an explicit allow
  for `destructive` with no resource attributes (`svc=true` or
  `access=admin` under the built-in policy). A masked caller reads redacted
  snapshots, and no event `name`.

## Kiosk devices

A wall display signs in as **its own device identity**: an
authentication-service account used by nothing else, with the attribute
`device=kiosk`. The service treats such a token specially, in code rather
than policy, so no rule or extra attribute on the account can widen it:

- it may read a ward whiteboard (`GET /api/whiteboard/{ward_pid}`) and
  nothing else — every other request is `403`;
- that whiteboard is **always masked**, with no `?masked=1`.

The front end's `/wards/{pid}/kiosk` route also always asks for the masked
board, whatever its address says.

To set one up: create the account, assign it with
`user_attributes op:set email:<kiosk account> device=kiosk`, and sign the
display in once at `/signin`. It signs in again when its session reaches the
absolute lifetime.

Limit: the kiosk restriction is applied by the guard, so it needs
`PATIENT_FLOW_REQUIRE_AUTH` on (PF-T-G3). With it off, a kiosk token's
whiteboard is still masked, but a request with no token is not.

## Sensitivity

An inpatient stay reveals that a person is in hospital — and ward specialty,
infection organisms, and free-text notes can carry special-category clinical
detail — that is **health-adjacent personal data**. No boolean sensitivity
flag is guessed from free text; policies scope directly on
`resource.specialty` (propagated from target/current wards to stays and bed
requests), `resource.ward`, and `resource.kind` per
[privacy.md](../../agents/share/privacy.md). Consequences, mirrored in
[audit.md](audit.md) and [regulatory.md](regulatory.md):

- locate and stay reads are audited (who looked up whom, when);
- whiteboard endpoints support masked rendering for
  public-facing/corridor screens;
- infection flags are clinical information: visible on ward
  whiteboards (operationally necessary) but excluded from any
  wider-than-ward view except as anonymous counts
  ([capacity.md](capacity.md) reports numbers, never names).
