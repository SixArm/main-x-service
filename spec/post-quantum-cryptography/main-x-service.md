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
| Fluvio broker | the same | **Done** in code; no broker run |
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
(`sqlx`, and AES-256-GCM in worker), so rustls cannot choose by itself.

Two checks keep this from failing quietly:

- each such crate's `tests/post_quantum_tls.rs` asserts that the default
  provider's first key-exchange group is `X25519MLKEM768`;
- [`scripts/check-crypto-inventory.py`](../../scripts/check-crypto-inventory.py),
  run by `scripts/ci-check.sh docs`, fails if anything selects `ring` for
  TLS again, or adds a cryptographic dependency that
  [`ci/crypto-inventory.json`](../../ci/crypto-inventory.json) does not name.

Neither measures what a real connection negotiates.

## The database gap

`sqlx-core` 0.9.1 builds its TLS client with an explicit provider, and
picks `ring` whenever any `tls-rustls-ring-*` feature is on, whatever
the process default is. `axa` 0.20 (and the current `axa` source)
enables `tls-rustls-ring-webpki`. So no change in this repository alone
moves database connections off `ring`. It needs an `axa` release that
selects `tls-rustls-aws-lc-rs`, and then the same change to each crate's
own `sqlx` line, in one step.

The server must be set too. PostgreSQL 18 offers `X25519:prime256v1` by
default. With a server linked to OpenSSL 3.5 or later, a deployment sets:

```
ssl_groups = 'X25519MLKEM768:X25519:prime256v1'
```

Setting it before the client change is harmless and changes nothing for
these services.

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

With OpenSSL 3.5 or later, against any TLS 1.3 server (an ingress, for
example):

```sh
openssl s_client -connect HOST:443 -tls1_3 -groups X25519MLKEM768 </dev/null 2>&1 | grep -i group
```

For PostgreSQL add `-starttls postgres`.
