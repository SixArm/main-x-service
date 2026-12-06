#!/bin/sh
# The local Fluvio broker of one crate, from its compose.fluvio.yaml.
#   scripts/fluvio-test-broker.sh up|down|logs <crate>
# `up` returns only once the topics exist, and fails if they cannot.
set -eu
cd "$(dirname "$0")/.."
usage="usage: $0 up|down|logs <crate>"
action="${1:?${usage}}"
crate="${2:?${usage}}"
file="${crate}/compose.fluvio.yaml"
[ -f "${file}" ] || {
  echo "no ${file}" >&2
  exit 2
}
setup="$(sed -n 's/^ *container_name: \(mxi-.*-fluvio-sc-setup\)$/\1/p' "${file}")"

case "${action}" in
  up)
    # Built by podman, so compose finds the image and does not build it.
    podman build -q -t localhost/mxi-fluvio-cli:0.18.1 ci/fluvio >/dev/null
    podman compose -f "${file}" up -d
    status="$(podman wait "${setup}")"
    podman logs "${setup}"
    [ "${status}" = 0 ] || {
      echo "fluvio setup failed (exit ${status}); \`down\` removes the cluster" >&2
      exit 1
    }
    ;;
  down) podman compose -f "${file}" down -v ;;
  logs) podman compose -f "${file}" logs ;;
  *)
    echo "${usage}" >&2
    exit 2
    ;;
esac
