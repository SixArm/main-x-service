# The `fluvio` CLI for every compose.fluvio.yaml's one-shot `sc-setup` step.
# Its version matches the broker image those files pin.
FROM docker.io/library/ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends curl unzip ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# The CLI from the broker's own release, pinned and checked by digest.
RUN set -eu; \
    case "$(uname -m)" in \
      aarch64) sha=a004491659838c170b02ca13f839211aef311733cfc3115ded9c720deebd5a4f ;; \
      x86_64) sha=1b2e0167497b6c5a5e7805505e34a8f26d36f3f01112e5cf8d5e39eddbdaa2be ;; \
      *) echo "no pinned fluvio CLI for $(uname -m)" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/fluvio.zip "https://github.com/fluvio-community/fluvio/releases/download/v0.18.1/fluvio-$(uname -m)-unknown-linux-musl.zip"; \
    echo "$sha  /tmp/fluvio.zip" | sha256sum -c -; \
    unzip -j /tmp/fluvio.zip -d /usr/local/bin; \
    chmod +x /usr/local/bin/fluvio; \
    rm /tmp/fluvio.zip; \
    fluvio version
