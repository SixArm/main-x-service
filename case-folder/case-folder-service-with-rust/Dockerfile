# Multi-stage Containerfile for the Case Folder Service.
#
# Build from the REPOSITORY ROOT, as for every service here:
#
#   podman build -f case-folder/case-folder-service-with-rust/Dockerfile \
#     -t case-folder-service .
#
# There is no database. Production needs AUTH_SECRET, and the
# MAIN_*_SERVICE_BASE_URL settings for the five upstream services.

FROM rust:1.100-slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        pkg-config \
        ca-certificates \
        perl \
        make \
        gcc \
        g++ \
        cmake \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app/case-folder/case-folder-service-with-rust

# Not rust-toolchain.toml: it names "stable", which would download a
# second toolchain over the one this image pins.
COPY case-folder/case-folder-service-with-rust/Cargo.toml case-folder/case-folder-service-with-rust/Cargo.lock ./
COPY case-folder/case-folder-service-with-rust/src src

RUN cargo build --release --locked --bin case-folder-service-with-rust-cli

FROM debian:13-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --create-home --uid 1000 --shell /bin/bash casefolder

WORKDIR /app

COPY --from=builder --chown=casefolder:casefolder \
    /app/case-folder/case-folder-service-with-rust/target/release/case-folder-service-with-rust-cli \
    /app/case-folder-service

# The crates inside the program, for vulnerability scanners.
COPY --from=builder /app/case-folder/case-folder-service-with-rust/Cargo.lock /usr/share/doc/case-folder-service/Cargo.lock

USER casefolder

# Run the program once, so that a missing library fails the build.
RUN ["/app/case-folder-service", "--version"]

EXPOSE 5150

# Podman's default OCI format drops HEALTHCHECK; build with
# `--format docker` to keep it.
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --retries=3 \
    CMD curl --silent --fail http://localhost:5150/_health/live || exit 1

ENV APP_ENV=production \
    PORT=5150

CMD ["/app/case-folder-service", "start"]
