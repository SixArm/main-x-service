#!/bin/sh
# Registers the SPU and creates the topics of a local Fluvio cluster, and
# exits non-zero when it cannot. Every compose.fluvio.yaml mounts it.
#   SPU_PUBLIC  host:port a client on the host reaches the SPU at
#   TOPICS      space-separated topic names
set -eu
: "${SPU_PUBLIC:?}" "${TOPICS:?}"

fail() {
  echo "fluvio setup: $*" >&2
  exit 1
}

# wait_for <what> <command...>: retry the command for a minute.
wait_for() {
  what="$1"
  shift
  tries=0
  until "$@"; do
    tries=$((tries + 1))
    [ "${tries}" -lt 60 ] || fail "timed out waiting for ${what}"
    sleep 1
  done
}

sc_answers() { fluvio cluster spu list >/dev/null 2>&1; }
spu_registered() { fluvio cluster spu list | awk '$1 == 5001' | grep -q .; }
spu_online() { fluvio cluster spu list | awk '$1 == 5001 && $3 == "Online"' | grep -q .; }
topic_exists() { fluvio topic list | awk -v t="$1" '$1 == t' | grep -q .; }
topic_ready() { fluvio topic list | awk -v t="$1" '$1 == t' | grep -q 'resolution::provisioned'; }

fluvio profile add docker sc:9003 docker >/dev/null
wait_for "the sc" sc_answers
spu_registered || fluvio cluster spu register --id 5001 -p "${SPU_PUBLIC}" --private-server spu:9011
wait_for "the spu to be online" spu_online
for topic in ${TOPICS}; do
  topic_exists "${topic}" || fluvio topic create "${topic}"
  wait_for "topic ${topic}" topic_ready "${topic}"
done
echo "fluvio setup: ready: ${TOPICS}"
