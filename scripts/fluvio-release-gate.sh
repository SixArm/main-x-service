#!/bin/sh
# The real-broker release gate (repo tasks.md AUD-G4). Run it by hand before
# a release that touches the event path; CI does not run it. It needs Podman,
# psql, curl, python3 and a Postgres it may create databases on:
#
#   PG_URL=postgres://postgres:postgres@127.0.0.1:5432 scripts/fluvio-release-gate.sh
#
# 1. Each crate with a compose.fluvio.yaml: its live-broker tests.
# 2. Case to link-graph as running processes: a link arrives, and one made
#    while link-graph is stopped arrives after it restarts.
set -eu
cd "$(dirname "$0")/.."
root="$(pwd)"
: "${PG_URL:?set PG_URL to a Postgres server URL without a database}"
case_port="${GATE_CASE_PORT:-5461}"
graph_port="${GATE_GRAPH_PORT:-5462}"
work="$(mktemp -d)"
broker=""
case_pid=""
graph_pid=""

cleanup() {
  [ -z "${case_pid}" ] || kill "${case_pid}" 2>/dev/null || true
  [ -z "${graph_pid}" ] || kill "${graph_pid}" 2>/dev/null || true
  [ -z "${broker}" ] || "${root}/scripts/fluvio-test-broker.sh" down "${broker}" >/dev/null 2>&1 || true
  rm -rf "${work}"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

fail() {
  echo "fluvio release gate: FAILED: $*" >&2
  exit 1
}

fresh_db() { # <name>: prints its URL
  psql "${PG_URL}/postgres" -qv ON_ERROR_STOP=1 -c "SET client_min_messages = warning" \
    -c "DROP DATABASE IF EXISTS $1 WITH (FORCE)" -c "CREATE DATABASE $1" >/dev/null
  echo "${PG_URL}/$1"
}

up() { # <crate>
  broker="$1"
  "${root}/scripts/fluvio-test-broker.sh" up "$1" >"${work}/broker.log" 2>&1 || {
    tail -20 "${work}/broker.log" >&2
    fail "no broker for $1"
  }
}

down() {
  "${root}/scripts/fluvio-test-broker.sh" down "${broker}" >/dev/null 2>&1
  broker=""
}

host_port() { # <crate>: the sc's host port
  sed -n 's/.*- "\([0-9]*\):9003".*/\1/p' "$1/compose.fluvio.yaml"
}

for file in */*/compose.fluvio.yaml; do
  crate="$(dirname "${file}")"
  entity="$(dirname "${crate}")"
  case "${entity}" in
    link) prefix=LINK_GRAPH test=fluvio_consumer ;;
    *) prefix="$(echo "${entity}" | tr 'a-z-' 'A-Z_')" test=fluvio_relay ;;
  esac
  echo "==> ${crate}: ${test}"
  url="$(fresh_db "mxi_gate_$(echo "${entity}" | tr - _)")"
  up "${crate}"
  (
    cd "${crate}"
    export DB_URL="${url}" APP_ENV=development
    export "${prefix}_FLUVIO_ENDPOINT=127.0.0.1:$(host_port .)"
    cargo run --quiet --features fluvio -- db migrate >/dev/null &&
      cargo test --quiet --features fluvio --test "${test}" -- --ignored
  ) >"${work}/test.log" 2>&1 || {
    tail -30 "${work}/test.log" >&2
    fail "${crate} ${test}"
  }
  grep -q 'test result: ok\. [1-9]' "${work}/test.log" || fail "${crate}: no live test ran"
  down
done

echo "==> case to link-graph: restart and resume"
case_crate=case/case-service-with-axum
graph_crate=link/link-graph-service-with-axum
binary() { # <crate> <name>: builds it and prints its path
  (
    cd "$1"
    cargo build --quiet --features fluvio --bin "$2" >&2
    cargo metadata --format-version 1 --no-deps |
      python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])'
  ) | sed "s|\$|/debug/$2|"
}
case_bin="$(binary "${case_crate}" case-service)"
graph_bin="$(binary "${graph_crate}" link-graph-service)"
case_url="$(fresh_db mxi_gate_case)"
graph_url="$(fresh_db mxi_gate_link)"
up "${graph_crate}"
endpoint="127.0.0.1:$(host_port "${graph_crate}")"
export APP_ENV=development
DB_URL="${case_url}" "${case_bin}" db migrate >/dev/null
DB_URL="${graph_url}" "${graph_bin}" db migrate >/dev/null

ready() { # <port>
  tries=0
  until curl -sf "http://localhost:$1/_health/ready" >/dev/null; do
    tries=$((tries + 1))
    [ "${tries}" -lt 60 ] || fail "no service on port $1"
    sleep 1
  done
}

start_graph() {
  DB_URL="${graph_url}" PORT="${graph_port}" LINK_GRAPH_FLUVIO_ENDPOINT="${endpoint}" \
    "${graph_bin}" start >>"${work}/graph.log" 2>&1 &
  graph_pid=$!
  ready "${graph_port}"
}

link_a_case() {
  pid="$(curl -sf -H 'content-type: application/json' -d '{"title":"Release gate"}' \
    "http://localhost:${case_port}/api/cases" |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["pid"])')"
  person="$(python3 -c 'import uuid; print(uuid.uuid4())')"
  curl -sf -o /dev/null -H 'content-type: application/json' \
    -d "{\"kind\":\"subject_of\",\"to_ref\":\"person:${person}\"}" \
    "http://localhost:${case_port}/api/cases/${pid}/links" || fail "could not link a case"
}

wait_edges() { # <count>
  tries=0
  until [ "$(psql "${graph_url}" -Atc 'SELECT count(*) FROM edges')" = "$1" ]; do
    tries=$((tries + 1))
    [ "${tries}" -lt 30 ] || {
      tail -20 "${work}/graph.log" >&2
      fail "link-graph never reached $1 edges"
    }
    sleep 1
  done
}

DB_URL="${case_url}" PORT="${case_port}" CASE_EVENT_TRANSPORT=outbox CASE_EVENT_RELAY=1 \
  CASE_EVENT_RELAY_INTERVAL_SECS=1 CASE_FLUVIO_ENDPOINT="${endpoint}" \
  CASE_SEARCH_INDEX_PATH="${work}/case-index" "${case_bin}" start >"${work}/case.log" 2>&1 &
case_pid=$!
ready "${case_port}"
start_graph
link_a_case
wait_edges 1
kill "${graph_pid}"
wait "${graph_pid}" 2>/dev/null || true
graph_pid=""
link_a_case
start_graph
wait_edges 2

echo "fluvio release gate: PASSED"
