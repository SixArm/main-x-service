# Multi-stage Containerfile for Thing Service.
#
# Container runtime: Podman (Docker-compatible — `docker build` still
# works if a user has Docker installed instead).
# Base image:        debian:13-slim (Trixie, current Debian stable).
#
# IMPORTANT — build context must be the REPOSITORY ROOT, not this
# crate's own directory. This crate's Cargo.toml (like every crate in
# the family — there is no root Cargo.toml, so no shared vendor/lock
# step) depends on sibling crates by path: `integrity-mac`,
# `thing-matcher`, `authentication-verifier`.
# Build with:
#
#   podman build -f thing/thing-service-with-axum/Dockerfile \
#     -t thing-service .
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
COPY thing/thing-matcher-rust-crate thing/thing-matcher-rust-crate
COPY authentication/authentication-verifier-rust-crate authentication/authentication-verifier-rust-crate

# This crate itself: manifests first (better layer caching), then the
# plain-SQL migrations `sqlx::migrate!` embeds, then the `.sqlx/` query
# data the `query!` macros check against (no database at build time),
# then sources.
COPY thing/thing-service-with-axum/Cargo.toml thing/thing-service-with-axum/Cargo.lock thing/thing-service-with-axum/
COPY thing/thing-service-with-axum/migrations thing/thing-service-with-axum/migrations
COPY thing/thing-service-with-axum/.sqlx thing/thing-service-with-axum/.sqlx
COPY thing/thing-service-with-axum/src thing/thing-service-with-axum/src
# `benches/` is included because Cargo.toml's `[[bench]]` declarations
# require the files to exist even when we only build the `--bin` target.
COPY thing/thing-service-with-axum/benches thing/thing-service-with-axum/benches

WORKDIR /app/thing/thing-service-with-axum

# Build the binary target declared by src/bin/main.rs. Migration SQL
# is embedded into the binary at compile time by `sqlx::migrate!`, so
# the runtime stage below needs no loose migration files.
# `SQLX_OFFLINE=true` makes the `query!` macros read `.sqlx/` instead of
# connecting to a database.
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked --bin thing-service

# Stage 2: runtime — minimal Debian 13 slim base.
FROM debian:13-slim

# Runtime libraries. libpq5 for the PostgreSQL connector,
# libssl3 for openssl, ca-certificates for HTTPS chains (PASETO
# key-set fetch), curl for the HEALTHCHECK below.
RUN apt-get update && apt-get install -y --no-install-recommends \
        libpq5 \
        libssl3 \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/*

# Non-root user. Podman maps host UID 1000 to the container UID 1000
# by default when running rootless, so bind-mounted volumes stay
# accessible without `:Z` relabel headaches.
RUN useradd --create-home --uid 1000 --shell /bin/bash thing

WORKDIR /app

COPY --from=builder --chown=thing:thing \
    /app/thing/thing-service-with-axum/target/release/thing-service \
    /app/thing-service

# The crates inside the program, for vulnerability scanners.
COPY --from=builder /app/thing/thing-service-with-axum/Cargo.lock /usr/share/doc/thing-service/Cargo.lock


# Tantivy full-text index (SEARCH_INDEX_PATH — this crate's own
# src/config/ module, not axa's configuration; default
# `./data/search_index` relative to CWD).
RUN mkdir -p /app/data/search_index && chown -R thing:thing /app

USER thing

# Run the program once, so that a missing library fails the build.
RUN ["/app/thing-service", "--version"]

EXPOSE 8080

# This crate mounts an explicit /api/health route (unlike the
# controller-style crates, which rely on /_health/live) — see
# src/api/rest/handlers.rs. NOTE: Podman's default OCI image format
# silently drops HEALTHCHECK ("HEALTHCHECK is not supported for OCI
# image format and will be ignored" — build with `--format docker` to
# bake it in). The examples/compose/ stacks set an equivalent
# compose-level `healthcheck:`, which works under either image format,
# so this instruction is kept for direct `docker build`/`docker run`
# users rather than relied on as the only health signal.
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl --silent --fail http://localhost:8080/api/health || exit 1

# Runtime defaults; override at `podman run -e …`. APP_ENV=production
# means a container with no override boots in production mode rather
# than defaulting to "development".
# SEARCH_INDEX_PATH matches the volume created above.
ENV APP_ENV=production \
    PORT=8080 \
    SEARCH_INDEX_PATH=/app/data/search_index

# axa's CLI entry point: `<bin> start` runs the server (see
# src/bin/main.rs — `axa::cli::main`).
CMD ["/app/thing-service", "start"]
