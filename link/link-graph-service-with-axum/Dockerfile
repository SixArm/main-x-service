# Multi-stage Containerfile for Link Graph Service.
#
# Container runtime: Podman (Docker-compatible — `docker build` still
# works if a user has Docker installed instead).
# Base image:        debian:13-slim (Trixie, current Debian stable).
#
# IMPORTANT — build context must be the REPOSITORY ROOT, not this
# crate's own directory. This crate's Cargo.toml (like every crate in
# the family — there is no root Cargo.toml, so no shared vendor/lock
# step) depends on sibling crates by path: `integrity-mac`,
# `authentication-verifier`, `entity-ref`, `person-matcher`. Those live outside
# `link/link-graph-service-with-axum/`, so a build context scoped to
# this directory alone cannot resolve them. Build with:
#
#   podman build -f link/link-graph-service-with-axum/Dockerfile \
#     -t link-graph-service .
#
# run from the repository root (see examples/compose/ for the wired
# multi-service stacks that build every image this way).

FROM rust:1.100-slim AS builder

# Build dependencies — `libssl-dev` for openssl-sys, `libpq-dev` for
# the PostgreSQL C client headers (sqlx itself is pure Rust).
RUN apt-get update && apt-get install -y --no-install-recommends \
        pkg-config \
        libssl-dev \
        libpq-dev \
        ca-certificates \
        perl \
        make \
        gcc \
        curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Sibling path dependencies, copied in before this crate's own sources
# so they layer-cache independently of day-to-day edits here.
COPY integrity/integrity-mac-rust-crate integrity/integrity-mac-rust-crate
COPY authentication/authentication-verifier-rust-crate authentication/authentication-verifier-rust-crate
COPY link/entity-ref-rust-crate link/entity-ref-rust-crate
COPY person/person-matcher-rust-crate person/person-matcher-rust-crate

# This crate itself: manifests first (better layer caching), then the
# plain-SQL migrations `sqlx::migrate!` embeds, then the `.sqlx/` query
# data the `query!` macros check against (no database at build time),
# then sources.
COPY link/link-graph-service-with-axum/Cargo.toml link/link-graph-service-with-axum/Cargo.lock link/link-graph-service-with-axum/
COPY link/link-graph-service-with-axum/migrations link/link-graph-service-with-axum/migrations
COPY link/link-graph-service-with-axum/.sqlx link/link-graph-service-with-axum/.sqlx
COPY link/link-graph-service-with-axum/src link/link-graph-service-with-axum/src

WORKDIR /app/link/link-graph-service-with-axum

# Build the binary target declared by src/bin/main.rs. Migration SQL
# is embedded into the binary at compile time by `sqlx::migrate!`, so
# the runtime stage below needs no loose migration files.
# `SQLX_OFFLINE=true` makes the `query!` macros read `.sqlx/` instead of
# connecting to a database.
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked --bin link-graph-service

# Stage 2: runtime — minimal Debian 13 slim base.
FROM debian:13-slim

# Runtime libraries. libpq5 for the PostgreSQL connector,
# libssl3 for openssl, ca-certificates for HTTPS chains (PASETO
# key-set fetch, presence probes), curl for the HEALTHCHECK below.
RUN apt-get update && apt-get install -y --no-install-recommends \
        libpq5 \
        libssl3 \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/*

# Non-root user. Podman maps host UID 1000 to the container UID 1000
# by default when running rootless, so bind-mounted volumes stay
# accessible without `:Z` relabel headaches.
RUN useradd --create-home --uid 1000 --shell /bin/bash linkgraph

WORKDIR /app

COPY --from=builder --chown=linkgraph:linkgraph \
    /app/link/link-graph-service-with-axum/target/release/link-graph-service \
    /app/link-graph-service

# The crates inside the program, for vulnerability scanners.
COPY --from=builder /app/link/link-graph-service-with-axum/Cargo.lock /usr/share/doc/link-graph-service/Cargo.lock


USER linkgraph

# Run the program once, so that a missing library fails the build.
RUN ["/app/link-graph-service", "--version"]

EXPOSE 5160

# axa's liveness route `/_health/live` (this crate mounts no bespoke health route
# — see spec/09-api-surface.md). NOTE: Podman's default OCI image
# format silently drops HEALTHCHECK ("HEALTHCHECK is not supported for
# OCI image format and will be ignored" — build with `--format docker`
# to bake it in). The examples/compose/ stacks set an equivalent
# compose-level `healthcheck:`, which works under either image format,
# so this instruction is kept for direct `docker build`/`docker run`
# users rather than relied on as the only health signal.
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl --silent --fail http://localhost:5160/_health/live || exit 1

# Runtime defaults; override at `podman run -e …`. APP_ENV=production
# means a container with no override boots in production mode rather
# than defaulting to "development".
ENV APP_ENV=production \
    PORT=5160

# axa's CLI entry point: `<bin> start` runs the server (see
# src/bin/main.rs — `axa::cli::main`).
CMD ["/app/link-graph-service", "start"]
