# Post-quantum cryptography in the Main X Index family

What [index.md](index.md) (the general guidance) means for this repository:
the inventory, what has been done, what has not, and why. Written
2026-12-04. No cryptographer or security officer has reviewed it, and
**no claim of quantum safety is made** (rule 12). Open work is tracked in
repo [`tasks.md`](../../tasks.md) Phase 17.

## Status in one table

| Connection | Key exchange this code asks for | State |
|---|---|---|
| Outbound HTTPS: PASETO key fetch, OIDC, Keycloak, SIEM export, lazy verify, reconcile, case-folder and patient-flow upstream calls | `X25519MLKEM768` preferred | **Done** in code; negotiated group not measured on a deployment |
| SMTP STARTTLS (authentication) | the same | **Done** in code |
| S3 artifact store (person, care-pathway) | the same | **Done** in code |
| Fluvio broker | the same, when TLS is configured | **Done** in code; client handshake measured, no TLS broker run |
| OTLP export over TLS (`tonic`) | the same (it takes the process default) | **Done** in code |
| **Service to PostgreSQL** (`sqlx`) | **classical only** | **Not done.** Blocked upstream, below |
| Browser or peer to service | set by the ingress; services do not terminate TLS | Deployment |
| SSH, VPN, disks, backups, key wrapping | set by the host | Deployment |

"Preferred" means offered first. A peer without the hybrid still
negotiates a classical group, and the connection succeeds.

## How the code selects the hybrid

Every crate that opens TLS takes `rustls` with `aws_lc_rs` and
`prefer-post-quantum`, and every binary installs `aws-lc-rs` as the
process default before it does anything else. `ring` is still compiled in
(see below), so rustls cannot choose by itself.

Two checks keep this from failing quietly:

- each such crate's `tests/post_quantum_tls.rs` asserts that the default
  provider's first key-exchange group is `X25519MLKEM768`;
- [`scripts/check-crypto-inventory.py`](../../scripts/check-crypto-inventory.py),
  run by `scripts/ci-check.sh docs`, fails if a manifest or source of ours
  selects `ring` again, or adds a cryptographic dependency that
  [`ci/crypto-inventory.json`](../../ci/crypto-inventory.json) does not name.

Neither measures what a real connection negotiates. The verifier's
`tests/post_quantum_handshake.rs` does, for its key-set fetch: a local TLS
server records the group. person and care-pathway do the same for their S3
store, behind the `s3` feature; `ci-check.sh test` runs those too. So do
the SMTP, SIEM export, OpenID Connect, Keycloak and service HTTP clients.
All negotiate the hybrid. Database and OTLP connections are not measured:
they are known to be classical (PQC-1, PQC-6). The Fluvio client also
negotiates the hybrid, **when TLS is configured**; see
[event-bus.md](../../agents/share/event-bus.md#fluvio-connection-security).

## Where `ring` is still compiled in

Nothing in this repository selects it: every `sqlx` line takes
`tls-rustls-aws-lc-rs`, worker's AES-256-GCM uses `aws-lc-rs`, and the
verifier's Keycloak client installs `aws-lc-rs`. These dependencies still
bring it in:

| Dependency | How | Used for |
|---|---|---|
| `axa` | enables `sqlx/tls-rustls-ring-webpki` | database TLS |
| `axa-opentelemetry` | enables `opentelemetry-otlp/tls-ring` | OTLP export TLS |
| `rusty_paseto` 0.10 | a required dependency for `v4_public` | token signatures |
| `axum-keycloak-auth` 0.8 | through `jsonwebtoken` 9 | Keycloak token signatures |

## The database gap

`sqlx-core` 0.9.1 builds its TLS client with an explicit provider, and
picks `ring` whenever any `tls-rustls-ring-*` feature is on, whatever
the process default is. `axa` 0.24.2
enables `tls-rustls-ring-webpki`. So no change in this repository alone
moves database connections off `ring`. Each crate's own `sqlx` line already
selects `tls-rustls-aws-lc-rs`; `ring` wins while both are on, so database
connections move when an `axa` release stops selecting it.

The server must be set too. PostgreSQL 18 offers `X25519:prime256v1` by
default. With a server linked to OpenSSL 3.5 or later, a deployment sets:

```
ssl_groups = 'X25519MLKEM768:X25519:prime256v1'
```

Setting it before the client change is harmless and changes nothing for
these services.

The example stacks set it, and the
[first-deployment runbook](../../agents/share/runbooks/first-deployment.md#database-tls-and-key-exchange)
says how. Measured 2026-12-05 on `postgres:18-alpine` (18.4, OpenSSL
3.5.7) with TLS turned on: a client offering the hybrid alone, or the
OpenSSL 3.5 defaults, negotiated `X25519MLKEM768`; one offering `X25519`
alone connected with `X25519`.

## Inventory

"At risk" means from a quantum computer only. Direct dependencies are
listed one by one in
[`ci/crypto-inventory.json`](../../ci/crypto-inventory.json).

| Use | Where | Algorithm | At risk | Owner of the other end |
|---|---|---|---|---|
| Sign-in tokens | authentication issues; every service verifies through `authentication-verifier` | PASETO v4.public, Ed25519 | Later: forgery, not retrospective | in-tree |
| Enterprise sign-in | authentication (`oidc`), verifier (`keycloak`) | the identity provider's RSA or ECDSA | Later | identity provider |
| Magic-link token | case-folder | HS256 | No | in-tree |
| Sessions, CSRF tokens | authentication, front-ends | random, stored as SHA-256 | No | in-tree |
| Paging cursors | services using `axa` cursor paging | HMAC-SHA-256 | No | in-tree |
| Audit chains, record tags | `integrity-mac` and each service | HKDF-SHA-256, HMAC-SHA-256, SHA-256, SHA-3 | No | in-tree |
| Column encryption | worker assessments | AES-256-GCM, key from a file or environment; **not** wrapped by RSA or elliptic curves in this code | No, unless the deployment's key store wraps it that way | deployment |
| Password-style hashing | authentication | Argon2 | No | in-tree |
| Disks and backups | hosting | host's choice | Check key wrapping | deployment |
| Commits, releases, container images | repository and CI | the forge's and registry's signatures | Later | forge, registry |
| Front-end server | Node.js 26 ([node-current-version](../node-current-version/index.md)) | Node's TLS defaults prefer the hybrid; no curve list is pinned in the tree | Done by version; not measured | ingress |
| Browser | users' browsers | browser's TLS | Browser and ingress | deployment |

## What lives longest

Worker assessments (psychometric), person identity data and case data must
stay secret for years or a lifetime. That is why the database hop and the
ingress matter most: recorded traffic is the risk that grows now.

## Signatures

Unchanged, on purpose. PASETO has no post-quantum version, tokens live
about five minutes, and the verifier already dispatches on each key's
declared algorithm
([authentication-sessions.md §5.1](../../agents/share/authentication-sessions.md)).
Moving them waits for a standard, a library and every verifier.

## Library choices

- `aws-lc-rs`, native and reviewed, per rule 5.
- No `ml-kem`, `ml-dsa`, `oqs` or `pqcrypto` dependency; the inventory
  check would fail on one.
- No curve or group list is pinned in code (rule 4).
- `aws-lc-sys` builds C, so build images need a C compiler. The service
  Dockerfiles have one.

## Open questions

Answers assumed until the owner says otherwise.

| Question | Assumed |
|---|---|
| Which dates apply | None by contract. Plan for inventory by 2028 |
| Required or only preferred | Preferred; nothing refuses a classical peer |
| FIPS 140 validation | Not required. The `fips` features are not enabled |
| When tokens move to ML-DSA | When every verifier supports it |
| Who reviews this | Nobody yet |

## Measuring a hop

`scripts/check-ingress-pqc.py HOST:PORT` offers the hybrid alone and exits
`0` only when it is negotiated, `1` when the endpoint refuses it, and `2`
when it could not tell. Run it against each ingress after a deployment, and
with `--starttls postgres` against a database with TLS on. By hand:

With OpenSSL 3.5 or later, against any TLS 1.3 server (an ingress, for
example):

```sh
openssl s_client -connect HOST:443 -tls1_3 -groups X25519MLKEM768 </dev/null 2>&1 | grep -i group
```

For PostgreSQL add `-starttls postgres`.
