# Multi-stage Containerfile for Course Service.
#
# Container runtime: Podman (Docker-compatible — `docker build` still
# works if a user has Docker installed instead).
# Base image:        debian:13-slim (Trixie, current Debian stable).
#
# IMPORTANT — build context must be the REPOSITORY ROOT, not this
# crate's own directory. This crate's Cargo.toml (like every crate in
# the family — there is no root Cargo.toml, so no shared vendor/lock
# step) depends on sibling crates by path: `integrity-mac`,
# `authentication-verifier`, and (as of course-matcher 0.7.0) its
# matcher `course-matcher` itself — previously a crates.io-only
# registry dependency with no sibling COPY, now a `path` dependency
# (PRO-H7) so local matcher changes reach this service without a
# publish round-trip first.
# Build with:
#
#   podman build -f course/course-service-with-axum/Dockerfile \
#     -t course-service .
#
# run from the repository root (see examples/compose/ for the wired
# multi-service stacks that build every image this way).

FROM rust:1.101-slim AS builder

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
COPY course/course-matcher-rust-crate course/course-matcher-rust-crate

# This crate itself: manifests first (better layer caching), then the
# plain-SQL `migrations/` that `sqlx::migrate!` embeds, the `.sqlx/`
# query data the `query!` macros check against (no database at build
# time), `benches/` (Cargo.toml declares
# `[[bench]]` targets — cargo refuses to parse the manifest for ANY
# target, including `--bin`-only builds, if a declared bench file is
# missing; this crate has no `compliance/` directory), then sources.
COPY course/course-service-with-axum/Cargo.toml course/course-service-with-axum/Cargo.lock course/course-service-with-axum/
COPY course/course-service-with-axum/migrations course/course-service-with-axum/migrations
COPY course/course-service-with-axum/.sqlx course/course-service-with-axum/.sqlx
COPY course/course-service-with-axum/benches course/course-service-with-axum/benches
COPY course/course-service-with-axum/src course/course-service-with-axum/src

WORKDIR /app/course/course-service-with-axum

# Build the binary target declared by src/bin/main.rs. Migration SQL
# is embedded into the binary at compile time by `sqlx::migrate!`.
# `SQLX_OFFLINE=true` makes the `query!` macros read `.sqlx/` instead of
# connecting to a database.
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked --bin course-service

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
RUN useradd --create-home --uid 1000 --shell /bin/bash course

WORKDIR /app

COPY --from=builder --chown=course:course \
    /app/course/course-service-with-axum/target/release/course-service \
    /app/course-service

# The crates inside the program, for vulnerability scanners.
COPY --from=builder /app/course/course-service-with-axum/Cargo.lock /usr/share/doc/course-service/Cargo.lock

# Migrations are NOT auto-applied on boot; keep the raw SQL in the
# image so an operator can shell in and run them against the
# configured `DB_URL` without re-mounting.
COPY --chown=course:course course/course-service-with-axum/migrations ./migrations


RUN mkdir -p /app/data/search_index && chown -R course:course /app

USER course

# Run the program once, so that a missing library fails the build.
RUN ["/app/course-service", "--version"]

EXPOSE 8080

# NOTE: Podman's default OCI image format silently drops HEALTHCHECK
# ("HEALTHCHECK is not supported for OCI image format and will be
# ignored" — build with `--format docker` to bake it in). The
# examples/compose/ stacks set an equivalent compose-level
# `healthcheck:`, which works under either image format, so this
# instruction is kept for direct `docker build`/`docker run` users
# rather than relied on as the only health signal.
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl --silent --fail http://localhost:8080/api/health || exit 1

# Runtime defaults; override at `podman run -e …`. APP_ENV=production
# means a container with no override boots in production mode rather
# than defaulting to "development".
# NOTE: axa binds `PORT` (this crate's own default is 8084, unlike its
# siblings' 8080; PORT is set explicitly below so the running container
# matches EXPOSE/HEALTHCHECK regardless). The `SERVER_PORT` this crate's
# separate `src/config/mod.rs` documents is a different config surface
# and does NOT change what port the server binds.
ENV APP_ENV=production \
    PORT=8080 \
    RUST_LOG=info \
    SERVER_HOST=0.0.0.0 \
    SERVER_PORT=8080 \
    SEARCH_INDEX_PATH=/app/data/search_index

# axa's CLI entry point: `<bin> start` runs the server (see
# src/bin/main.rs — `axa::cli::main`). A bare `<bin>` with no
# subcommand only prints the CLI's own --help and exits.
CMD ["/app/course-service", "start"]
