# Stack & versions

> Part of the [Axum edition specification](index.md).

| Layer                  | Choice                                      | Pin                   |
| ---------------------- | ------------------------------------------- | --------------------- |
| Web framework          | [axa](https://github.com/publicprojects-io/axa) (on Axum 0.8) | `axa = "0.25"` |
| Serialization          | `serde` + `serde_json`                      | `serde = "1"`         |
| Database               | none — the service owns no tables           | —                     |
| Async runtime          | Tokio (rustls)                              | `1.45`                |
| HTTP client (upstream) | `reqwest` (rustls)                          | `0.12`                |
| Rust toolchain         | stable                                      | `rust-toolchain.toml` |
| Observability          | OpenTelemetry                               |                       |
| Metrics                | Prometheus                                  |                       |

**axa-version caveat.** axa's public Rust API moves between minor
releases. This spec describes the project as written for `0.11`. A later
release may need small adjustments to `app.rs` and the controllers; the
domain model and JSON shapes are stable.

## Container image

`Dockerfile` builds the server on `debian:13-slim` and runs it as a non-root
user on port 5150. Build from the repository root:

```sh
podman build -f case-folder/case-folder-service-with-rust/Dockerfile -t case-folder-service .
```

It has no database. Outside development it refuses to start without
`AUTH_SECRET`, and it needs the `MAIN_*_SERVICE_BASE_URL` settings to reach
its five upstream services.

A release build MUST compile without `[dev-dependencies]`: a feature the
server uses is listed under `[dependencies]`.
