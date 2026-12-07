# axa

https://github.com/publicprojects-io/axa

The Main X Index services are plain Axum, using
[axa](https://github.com/publicprojects-io/axa) for the plumbing they share:
routes, middleware, health checks, errors, configuration, logging, graceful
shutdown, the command line, background jobs, and test helpers. They are
backend-only, with no view or template tier.

axa is a library, not a framework. Each service's `src/app.rs` holds ordinary
functions, and its `main.rs` calls them. axa's own specification is
[`spec/index.md`](https://github.com/publicprojects-io/axa/blob/main/spec/index.md).

Services take it from crates.io, as `axa = "0.25"`. The request-level test
helpers are a separate crate, `axa-test = "0.16"`, taken as a dev-dependency:
import `axa_test::prelude::*` in a test, since `axa::prelude` does not bring in
`request`, `boot_test`, `TestApp`, or `TestServer`.

## TLS provider

Since 0.25 `axa` runs every TLS connection on `aws-lc-rs`, `sqlx` included, and
installs it as the process default when nothing else has. Every service binary
still installs it first, so the choice does not wait for `axa`, and
`scripts/check-crypto-inventory.py` fails a binary that does not. A dependency
that turns on a `ring` TLS feature of `sqlx` would put database connections back
on `ring`.

## Errors

Every error axa answers is an RFC 9457 problem, `application/problem+json`, with
`type`, `title`, and `status`, plus `detail` where there is more to say and the `code`
and `errors` extension members. Successes stay bare JSON. The older services build
their own errors the same way with `ApiProblem` (`spec/restful` §1.3), and FHIR errors
stay `OperationOutcome`. A client reads the reason from `detail`, and `title` when a `500`
has none.

An error with no `content-type`, or `text/plain`, becomes a problem with no `detail`,
so a handler returning `(StatusCode, "why")` loses the text: return an `Error`. A
violated unique or foreign key constraint answers `409`, not `500`.

## Stack

Use:

- Tantivy search engine
- OpenTelemetry metrics
- Prometheus metrics
- Podman containerization with Debian 13 slim

## Configuration

Settings come from the environment, with each service's defaults stated in code
in `src/app.rs`. There are no config files. The variables are listed in the
`axa::config` rustdoc, and [configuration.md](configuration.md) covers the
service-specific ones.

The environment is `APP_ENV`; `LOCO_ENV` is no longer read. The database is
`DB_URL`, not `DATABASE_URL`, which only sqlx-cli (`cargo sqlx prepare`) still
reads. Since axa 0.11 the HTTP limits are `HTTP_REQUEST_BODY_LIMIT_BYTE_COUNT`
and `HTTP_REQUEST_HEADER_READ_TIMEOUT_SECONDS`, and the CSP is
`HTTP_CONTENT_SECURITY_POLICY`. The old names are not read, so a deployment
still setting one gets the default.

## Health routes

Every service answers axa's three probes, which every auth guard leaves public:
`/_health/live` asks nothing, `/_health/ready` asks the database, the queue and
named checks and answers `503` once shutdown begins, and `/_health/startup` asks
the database until it first passes. `/_ping`, `/_health` and `/_readiness`
answer `404`. An image whose `HEALTHCHECK` used `/_health` now uses
`/_health/live`; the older services' images keep their own `/api/health`.

A database that cannot serve, from a full pool to a read-only server, answers
`503` with `code` `unavailable` and `Retry-After: 5`, not `500`.

## Background jobs

Jobs run on a Postgres queue, the `axa_queue` table, using `FOR UPDATE SKIP
LOCKED`. There is no external broker, and no SQLite.

`start` runs only the server, so a service with jobs must run `start --all`, or
`start --worker` separately. Its image uses `start --all`, and it warns at boot
when nothing here serves the queue.

A job gets one attempt by default, because a retry repeats its work. A job lost
with its worker waits in `needs_review` and is not run again by itself, unless it
was queued as safe to repeat (`NewJob::safe_to_repeat`); `max_attempts` alone
does not do that. Finished rows are deleted
after seven days.

## Production database

In production `DB_URL` must set `sslmode` to `require`, `verify-ca`, or
`verify-full`, or the service refuses to start. `require` encrypts without checking
who answers, so use `verify-full` across a network. A loopback address or socket is
exempt. `DB_ALLOW_INSECURE=true` is the way out for a network that protects its own
traffic, such as one host's private bridge in `examples/compose`.

## Destructive commands

`db down`, `db reset`, and `db truncate` run only in development or test, with
`AXA_DESTROY_DATA=true`. `axa::cli::parse` refuses them before the service does
anything, and `--environment` cannot lift that.

## Extractors

Take `Json`, `Path`, and `Query` from `axa::extract`, not axum, in REST
handlers. A request they cannot read is answered with a problem whose
`detail` says what was wrong and quotes nothing the caller sent; axum's
own rejection reaches the caller with no `detail`. `axa::extract::Json`
is a response type too. `axa::prelude` still exports axum's, so import
these explicitly.

## Request limits

Each service layers `axa::ratelimit` through its `src/client_limits.rs`,
after its auth guard and inside `axa::middleware::apply`. Both limits are off
unless set: `RATE_LIMIT_PER_MINUTE` counts a client's requests, and
`LOCKOUT_AFTER_FAILURES` counts the `401`s it earns in fifteen minutes. A
client is the address axa resolved, so set `TRUSTED_PROXIES` behind a proxy,
or every client shares one limit. Each process counts for itself, so this
slows a noisy client and does not stop a distributed attack.

## Paging

List and search page by signed cursor through `axa::cursor_pagination`, the
`cursor-pagination` feature: `?limit=&cursor=`, `Link: rel="next"`, no total, and
a `422` for a bad limit or cursor. Each service signs with its `CURSOR_KEY`
through `src/cursor_key.rs`. Its `escape_like` escapes user text for `LIKE`.
Offset paging, `axa::offset_pagination`, is insecure and not used. See
[restful.md](restful.md) §Pagination.

## Router order

`App::router` builds the routes with `into_router`, adds the service's own layers in
`after_routes`, and calls `axa::middleware::apply` last. Anything layered after `apply`
sits outside it, so a response from that layer has no request id, security headers,
or CORS headers, and gets no panic or timeout protection. A guard's refusal sends only
`invalid token` or `forbidden`, and the reason goes to the log.

## Swagger UI

Serve it through `axa::openapi`, behind the `openapi` feature. The page names one exact
version with integrity hashes and sends `PAGE_CSP`, because axa's production default of
`default-src 'none'` would otherwise blank it.

## Limits

Keep the service-wide body limit small. A route that needs more, such as a bulk
import, wraps its method router in `axa::middleware::body_limit(post(h), bytes)`,
which binds a handler that reads the body itself too, and sets its own timeout
on the route with `Routes::add_with_timeout`. Do not use
`Http::timeout_overrides`: it matches a whole path, and one that matches nothing
says nothing.
