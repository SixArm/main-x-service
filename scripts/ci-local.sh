#!/bin/sh
#
# Run the CI gate on this machine — spec/local-ci/index.md, tasks.md LCI-1.
#
# Everything here shells out to the same entry points hosted CI uses
# (scripts/ci-check.sh, scripts/ci-front-ends.sh), so a local pass and a
# hosted pass run byte-identical commands. This script only chooses WHICH
# stages run and keeps the books; it adds no checks of its own.
#
# Usage:
#   scripts/ci-local.sh [fast|full]        (default: fast)
#
#   fast  fmt, docs, clippy, rustdoc, test on the crates the diff touches, plus
#         front-end check / vitest / lint on the front-ends it touches.
#   full  fast, plus deny, msrv, bench, test-db (needs Postgres), and for
#         front-ends build + the Playwright suites enrolled in
#         ci/front-end-e2e-suites.txt (run serially: two suites in
#         parallel share preview port 4173 and fail wholesale).
#
# Selection is change-aware through CI_CHANGED_SINCE, defaulting here to
# origin/main, including uncommitted and untracked edits (CI_INCLUDE_WORKTREE).
# Set CI_CHANGED_SINCE= (empty) for every crate.
# An unresolvable ref fails OPEN — every crate — never closed.
#
# A stage that cannot run is reported "SKIPPED: <reason>", never green.
# The final line says PASS only when nothing failed AND nothing was
# skipped; otherwise it says what was not proven. Exit status: 0 unless a
# stage failed; with CI_LOCAL_STRICT=1 a skip also exits 3.
#
# Each stage appends one JSON line to .ci-local/results.jsonl (git-ignored)
# — commit, whether the tree was clean, stage, target, outcome, seconds,
# tool versions, host — and its full output goes to .ci-local/logs/.
#
# Not a substitute for hosted CI: this host is not the CI host (see the
# Apple-Silicon-vs-Linux note in spec/local-ci/index.md §1).

set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT}" || exit 1

TIER="${1:-fast}"
case "${TIER}" in
  fast | full) ;;
  *) echo "usage: scripts/ci-local.sh [fast|full]" >&2; exit 2 ;;
esac

CI_CHANGED_SINCE="${CI_CHANGED_SINCE-origin/main}"
export CI_CHANGED_SINCE
CI=1
export CI
# Select uncommitted edits too (hosted CI never sets this).
CI_INCLUDE_WORKTREE=1
export CI_INCLUDE_WORKTREE

OUT=".ci-local"
LOGS="${OUT}/logs"
mkdir -p "${LOGS}"
RUN_ID="$(date +%Y%m%dT%H%M%S)"

COMMIT="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
COMMIT_SHORT="$(printf '%.8s' "${COMMIT}")"
if [ -z "$(git status --porcelain 2>/dev/null)" ]; then CLEAN=true; else CLEAN=false; fi
HOST="$(uname -sm)"
V_RUSTC="$(rustc -V 2>/dev/null || echo none)"
V_NODE="$(node -v 2>/dev/null || echo none)"
V_PNPM="$(pnpm -v 2>/dev/null || echo none)"

FAILED_LIST=""
FAILED_COUNT=0
SKIPPED_LIST=""
SKIPPED_COUNT=0
PASSED=0

record() { # stage target outcome seconds
  printf '{"run":"%s","tier":"%s","commit":"%s","clean":%s,"since":"%s","stage":"%s","target":"%s","outcome":"%s","seconds":%s,"rustc":"%s","node":"%s","pnpm":"%s","host":"%s"}\n' \
    "${RUN_ID}" "${TIER}" "${COMMIT}" "${CLEAN}" "${CI_CHANGED_SINCE}" "$1" "$2" "$3" "$4" \
    "${V_RUSTC}" "${V_NODE}" "${V_PNPM}" "${HOST}" >> "${OUT}/results.jsonl"
}

add_failed() {
  FAILED_COUNT=$((FAILED_COUNT + 1))
  if [ -z "${FAILED_LIST}" ]; then
    FAILED_LIST="$1"
  else
    FAILED_LIST="${FAILED_LIST}
$1"
  fi
}

add_skipped() {
  SKIPPED_COUNT=$((SKIPPED_COUNT + 1))
  if [ -z "${SKIPPED_LIST}" ]; then
    SKIPPED_LIST="$1"
  else
    SKIPPED_LIST="${SKIPPED_LIST}
$1"
  fi
}

skip() { # stage target reason
  echo "==> $1 [$2]: SKIPPED: $3"
  add_skipped "$1 [$2]: $3"
  record "$1" "$2" skipped 0
}

# run <stage> <target> <command...> — output teed to a per-stage log.
run() {
  _stage="$1"
  _target="$2"
  shift 2
  _target_safe="$(printf '%s' "${_target}" | tr '/' '_')"
  _log="${LOGS}/${RUN_ID}-${_stage}-${_target_safe}.log"
  echo "==> ${_stage} [${_target}]"
  _start="$(date +%s)"
  _rc_file="$(mktemp)"
  (
    "$@"
    printf '%s\n' "$?" > "${_rc_file}"
  ) 2>&1 | tee "${_log}"
  _rc="$(cat "${_rc_file}" 2>/dev/null || echo 1)"
  rm -f "${_rc_file}"
  _secs=$(( $(date +%s) - _start ))
  if [ "${_rc}" -eq 0 ]; then
    PASSED=$((PASSED + 1))
    record "${_stage}" "${_target}" pass "${_secs}"
  else
    echo "    FAILED (exit ${_rc}, ${_secs}s) — log: ${_log}" >&2
    add_failed "${_stage} [${_target}]"
    record "${_stage}" "${_target}" fail "${_secs}"
  fi
}

have() { command -v "$1" >/dev/null 2>&1; }

pg_up() {
  _pg_host="${POSTGRES_HOST:-localhost}"
  _pg_port="${POSTGRES_PORT:-5432}"
  if have pg_isready; then
    pg_isready -q -h "${_pg_host}" -p "${_pg_port}" >/dev/null 2>&1
    return $?
  elif have nc; then
    nc -z "${_pg_host}" "${_pg_port}" >/dev/null 2>&1
    return $?
  elif have python3; then
    python3 -c 'import socket, sys; s = socket.create_connection((sys.argv[1], int(sys.argv[2])), 1); s.close()' \
      "${_pg_host}" "${_pg_port}" >/dev/null 2>&1
    return $?
  else
    return 1
  fi
}

echo "ci-local: tier=${TIER} since='${CI_CHANGED_SINCE}' commit=${COMMIT_SHORT} clean=${CLEAN}"
if [ "${CLEAN}" = false ]; then
  echo "ci-local: working tree is dirty; uncommitted edits are selected, and this" >&2
  echo "          run is recorded clean=false (not attestable)." >&2
fi

# ---- Rust / repo-wide stages ------------------------------------------------
run fmt    all scripts/ci-check.sh fmt
run docs   all scripts/ci-check.sh docs
run clippy all scripts/ci-check.sh clippy
run rustdoc all scripts/ci-check.sh rustdoc
run test   all scripts/ci-check.sh test

if [ "${TIER}" = full ]; then
  if have cargo-deny; then
    run deny all scripts/ci-check.sh deny
  else
    skip deny all "cargo-deny not installed (cargo install cargo-deny)"
  fi

  # ci/msrv.txt is one bare `major.minor` line plus comments.
  MSRV="$(grep -v '^[[:space:]]*#' ci/msrv.txt | tr -d '[:space:]')"
  if have rustup && rustup toolchain list | grep -q "^${MSRV}"; then
    run msrv all scripts/ci-check.sh msrv
  else
    skip msrv all "toolchain ${MSRV} not installed (rustup toolchain install ${MSRV} --profile minimal)"
  fi

  run bench all scripts/ci-check.sh bench

  if pg_up; then
    run test-db all scripts/ci-check.sh test-db
  else
    skip test-db all "no Postgres on ${POSTGRES_HOST:-localhost}:${POSTGRES_PORT:-5432} (scripts/test-db.sh up <crate>)"
  fi

  if have trivy && { { have docker && docker info >/dev/null 2>&1; } || { have podman && podman info >/dev/null 2>&1; }; }; then
    run container-scan all scripts/ci-check.sh container-scan
  else
    skip container-scan all "trivy or a running docker/podman daemon is not available"
  fi
fi

# run_in <dir> <command...> — run a command with CWD set to <dir>.
# shellcheck disable=SC2329
run_in() {
  _dir="$1"
  shift
  ( cd "${_dir}" && "$@" )
}

# ---- Front-ends -------------------------------------------------------------
if ! have pnpm; then
  skip front-end all "pnpm not installed"
else
  # Capture discovery output and exit status BEFORE iterating: a process
  # substitution discards the producer's exit code, turning a broken
  # discovery script into a silent 0-project pass.
  fe_rc=0
  fe_list="$(scripts/ci-front-ends.sh)" || fe_rc=$?
  if [ "${fe_rc}" -ne 0 ]; then
    echo "==> front-end [discovery]: FAILED (exit ${fe_rc})" >&2
    add_failed "front-end [discovery]"
    record "front-end" "discovery" fail 0
  else
    while IFS= read -r fe; do
      [ -z "${fe}" ] && continue
      if [ ! -d "${fe}/node_modules" ]; then
        run fe-install "${fe}" run_in "${fe}" pnpm install --frozen-lockfile
      fi
      run fe-licenses "${fe}" python3 scripts/check-front-end-licenses.py "${fe}"
      run fe-check  "${fe}" run_in "${fe}" pnpm run check
      run fe-vitest "${fe}" run_in "${fe}" pnpm exec vitest run
      run fe-lint   "${fe}" run_in "${fe}" pnpm run lint
      if [ "${TIER}" = full ]; then
        run fe-build "${fe}" run_in "${fe}" pnpm run build
        if grep -Fxq "${fe}" ci/front-end-e2e-suites.txt; then
          # Serial by construction: this loop never backgrounds a suite.
          run fe-e2e "${fe}" run_in "${fe}" pnpm exec playwright test
        else
          echo "==> fe-e2e [${fe}]: not enrolled in ci/front-end-e2e-suites.txt (by design, not a skip)"
        fi
      fi
    done <<EOF_FE
${fe_list}
EOF_FE
  fi
fi

# ---- Verdict ----------------------------------------------------------------
echo
echo "ci-local: ${PASSED} passed, ${FAILED_COUNT} failed, ${SKIPPED_COUNT} skipped  (tier=${TIER}, record: ${OUT}/results.jsonl)"
if [ -n "${FAILED_LIST}" ]; then
  while IFS= read -r f; do
    [ -z "${f}" ] && continue
    echo "  FAILED  ${f}"
  done <<EOF_FAILED
${FAILED_LIST}
EOF_FAILED
fi
if [ -n "${SKIPPED_LIST}" ]; then
  while IFS= read -r s; do
    [ -z "${s}" ] && continue
    echo "  SKIPPED ${s}"
  done <<EOF_SKIPPED
${SKIPPED_LIST}
EOF_SKIPPED
fi

if [ "${FAILED_COUNT}" -gt 0 ]; then
  echo "ci-local: FAIL"
  exit 1
elif [ "${SKIPPED_COUNT}" -gt 0 ]; then
  echo "ci-local: PASS WITH SKIPS — the skipped stages above were NOT proven"
  [ "${CI_LOCAL_STRICT:-0}" = 1 ] && exit 3
  exit 0
elif [ "${CLEAN}" = false ]; then
  echo "ci-local: PASS (dirty tree — not attestable)"
  exit 0
else
  echo "ci-local: PASS (${TIER}, clean tree, ${COMMIT_SHORT})"
  exit 0
fi
