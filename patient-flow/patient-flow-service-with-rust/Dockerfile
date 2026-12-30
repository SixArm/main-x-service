# Multi-stage Containerfile for the Patient Flow Service.
#
# Build from the REPOSITORY ROOT, because the crate depends on sibling
# crates by path:
#
#   podman build -f patient-flow/patient-flow-service-with-rust/Dockerfile \
#     -t patient-flow-service .
#
# The image runs the server only. Migrate first
# (`/app/patient-flow-service db migrate`) or set DB_AUTO_MIGRATE=true.
# Production needs DB_URL with sslmode (see agents/share/axa.md).

FROM rust:1.101-slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        pkg-config \
        ca-certificates \
        perl \
        make \
        gcc \
        g++ \
        cmake \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY link/entity-ref-rust-crate link/entity-ref-rust-crate
COPY authentication/authentication-verifier-rust-crate authentication/authentication-verifier-rust-crate

# Manifests, then the migrations `sqlx::migrate!` embeds and the `.sqlx/`
# data the `query!` macros check against, then sources.
COPY patient-flow/patient-flow-service-with-rust/Cargo.toml patient-flow/patient-flow-service-with-rust/Cargo.lock patient-flow/patient-flow-service-with-rust/
COPY patient-flow/patient-flow-service-with-rust/migrations patient-flow/patient-flow-service-with-rust/migrations
COPY patient-flow/patient-flow-service-with-rust/.sqlx patient-flow/patient-flow-service-with-rust/.sqlx
COPY patient-flow/patient-flow-service-with-rust/src patient-flow/patient-flow-service-with-rust/src

WORKDIR /app/patient-flow/patient-flow-service-with-rust

ENV SQLX_OFFLINE=true
RUN cargo build --release --locked --bin patient-flow-service

FROM debian:13-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --create-home --uid 1000 --shell /bin/bash patientflow

WORKDIR /app

COPY --from=builder --chown=patientflow:patientflow \
    /app/patient-flow/patient-flow-service-with-rust/target/release/patient-flow-service \
    /app/patient-flow-service

# The crates inside the program, for vulnerability scanners.
COPY --from=builder /app/patient-flow/patient-flow-service-with-rust/Cargo.lock /usr/share/doc/patient-flow-service/Cargo.lock

USER patientflow

# Run the program once, so that a missing library fails the build.
RUN ["/app/patient-flow-service", "--version"]

EXPOSE 5150

# Podman's default OCI format drops HEALTHCHECK; build with
# `--format docker` to keep it.
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl --silent --fail http://localhost:5150/_health/live || exit 1

ENV APP_ENV=production \
    PORT=5150

CMD ["/app/patient-flow-service", "start"]
