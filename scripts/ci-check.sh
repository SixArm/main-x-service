#!/bin/sh
#
# Run one CI stage across one crate (or every crate).
#
# Shared by the GitHub Actions and Woodpecker pipelines so both run
# byte-identical commands — a check that only fails on one platform is a
# check nobody trusts.
#
# Usage:
#   scripts/ci-check.sh <stage> [crate-path]
#
# Stages:
#   fmt         cargo fmt --check
#   clippy      cargo clippy --all-targets -- -D warnings
#   rustdoc     cargo doc --no-deps with warnings as errors, except crates
#               listed in ci/rustdoc-exempt.txt (RUSTDOC_FORCE=1 overrides)
#   test        cargo test            (DB-gated suites stay skipped;
#               a crate named in extra_test_features_for() below also
#               gets its listed --features, e.g. authentication-verifier's
#               `fetch` — otherwise never compiled or run, AV-1)
#   test-db     cargo test -- --ignored --test-threads=1, for crates
#               enrolled in ci/db-suites.txt; a no-op for any other
#               crate. Serial because the suites share one database.
#               Before the tests it migrates up, down (every migration,
#               leaving nothing behind: scripts/db-leftovers.sql) and up.
#               Set DB_SUITES_FORCE=1 to run an unenrolled crate anyway —
#               that is how a crate gets *observed* green before being
#               added to the allowlist. Never set it in CI: the point of
#               the allowlist is that CI starts green and stays meaningful.
#
# A local Postgres for any of this: scripts/test-db.sh up <crate-path>
# starts the container declared by <crate-path>/compose.test.yaml, with
# the same user/port CI provides.
#   deny        cargo deny --all-features check   (where a deny.toml exists)
#   evidence    IEC 62304 artefacts: SBOM + requirement->test traceability
#   fuzz        coverage-guided libFuzzer smoke run, FUZZ_SECONDS (default
#               30) per target, for crates with a fuzz_targets/ directory
#               (each matcher's fuzz/ sub-crate, plus authentication-verifier's
#               and person's own); a no-op for any other crate. Needs
#               nightly + cargo-fuzz on PATH — the CI job installs both;
#               locally: rustup toolchain install nightly && cargo install
#               cargo-fuzz. Short smoke, not exhaustive fuzzing: no corpus
#               is persisted between runs. See each crate's fuzz/README.md.
#   msrv        Minimum Supported Rust Version: assert the crate declares
#               `rust-version` equal to ci/msrv.txt, then `cargo +<msrv>
#               check --all-targets` against that toolchain. A no-op for
#               the nightly-only fuzz/ sub-crates. Needs the MSRV
#               toolchain installed: rustup toolchain install <msrv>
#               --profile minimal. See spec/rust-msrv-n-minus-2/index.md.
#   bench       cargo bench --no-run, for crates declaring a [[bench]].
#               Compiles and links the Criterion harnesses without
#               running them: a benchmark nobody runs still rots, and a
#               bench that no longer compiles is how you find out too
#               late. Measuring on shared CI hardware would produce
#               numbers not worth trusting, so this stage deliberately
#               does not.
#   container-scan
#               build the crate's Dockerfile and scan the resulting image
#               with Trivy (`scripts/scan-container-images.py`), failing
#               on Critical vulnerabilities (NW-8 / NWS-A2); a no-op when
#               no Dockerfile exists. Set CONTAINER_SCAN_MODE=base-image
#               to scan the runtime FROM image remotely without a daemon.
#   docs        Repo-wide convention checks (runs once; ignores any crate
#               argument). Today: the agents directory is lowercase —
#               no tracked path and no tracked file content may name an
#               uppercase `AGENTS/` directory. Reads the git index rather
#               than the filesystem, because a case-insensitive
#               filesystem answers for either spelling and hides the
#               defect. See spec/agents-directory-name-is-lowercase/index.md.
#
#   auth-smoke  Repo-wide (ignores any crate argument): boot authentication
#               and one enforcing peer against Postgres and check the peer
#               accepts an issued token and refuses bad ones
#               (scripts/auth-smoke-test.py).
#   upstream-contract  case-folder's live contract test against thing and
#               event services (scripts/case-folder-contract-test.py).
#   image-smoke  build the image, boot it against Postgres and call a
#               database route (scripts/image-smoke-test.py).
#
# With no crate path, the stage runs across every crate from
# scripts/ci-crates.sh.
#
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT}"

STAGE="${1:?usage: ci-check.sh <stage> [crate-path]}"
CRATE="${2:-}"

# Postgres connection CI provides. Each crate gets its own database so a
# truncating test harness in one cannot corrupt another's run.
PG_HOST="${POSTGRES_HOST:-localhost}"
PG_PORT="${POSTGRES_PORT:-5432}"
PG_USER="${POSTGRES_USER:-postgres}"
PG_PASSWORD="${POSTGRES_PASSWORD:-postgres}"

# sqlx checks `query!` against the committed `.sqlx/` data, never a live
# database, so every stage builds the same way with or without Postgres.
# Drift between that data and the schema is the `test-db` stage's to find
# (`cargo sqlx prepare --check`, below). Set before any cargo runs.
export SQLX_OFFLINE=true

# A crate on sqlx keeps flat sqlx migrations: migrations/<version>_<name>.up.sql.
uses_sqlx_migrations() {
  for _mig in "$1"/migrations/*.up.sql; do
    [ -e "${_mig}" ] && return 0
  done
  return 1
}

has_subdir_up_migrations() {
  for _mig in "$1"/migrations/*/up.sql; do
    [ -e "${_mig}" ] && return 0
  done
  return 1
}

# SQL a service builds from text rather than writes as a literal: the ways
# round sqlx 0.9's refusal of a non-literal `query()`. Each is allowed only
# in a file `ci/sql-allowlist.txt` names, with its reason, so a reviewer has
# a list of every place dynamic SQL is assembled (spec/tech-stack §5.2).
check_sql_safety() {
  _sql_crate="$1"
  _sql_bad=0
  [ -d "${_sql_crate}/src" ] || return 0
  _sql_hits="$(grep -rlE 'AssertSqlSafe|QueryBuilder|raw_sql' "${_sql_crate}/src" "${_sql_crate}/tests" 2>/dev/null || true)"
  while IFS= read -r _sql_file; do
    [ -z "${_sql_file}" ] && continue
    if ! grep -v '^[[:space:]]*#' ci/sql-allowlist.txt | awk '{print $1}' | grep -Fxq "${_sql_file}"; then
      echo "  ${_sql_file}: builds SQL from text (AssertSqlSafe, QueryBuilder or raw_sql)"
      echo "    and is not listed in ci/sql-allowlist.txt"
      _sql_bad=1
    fi
  done <<EOF_SQL
${_sql_hits}
EOF_SQL
  return "${_sql_bad}"
}

# Is this crate enrolled for DB-gated tests? (see ci/db-suites.txt)
enrolled_for_db() {
  grep -v '^[[:space:]]*#' ci/db-suites.txt \
    | grep -v '^[[:space:]]*$' \
    | grep -Fxq "$1"
}

# Extra `cargo test` flags for a crate whose optional Cargo features are
# otherwise never compiled, let alone run, by this script's plain
# `cargo test` (AV-1). A crate-specific override here, not a file like
# `ci/db-suites.txt`, because there are only a couple of entries — switch
# to a file if this grows unwieldy.
extra_test_features_for() {
  case "$1" in
    authentication/authentication-verifier-rust-crate)
      # `fetch` gates `from_paseto_keys_url` and its SEC-V1 HTTPS-only /
      # timeout / no-redirect / body-cap tests — dead code and untested
      # invariants from CI's point of view without this. `keycloak` gates
      # the Keycloak verifier and (with `test-idp`) its tests/keycloak_e2e.rs
      # (a real RS256 JWT against a local OIDC discovery + JWKS server); `paseto` is
      # already a default feature.
      printf -- '--features fetch,keycloak,test-idp'
      ;;
    organization/organization-service-with-axum|\
    worker/worker-service-with-axum|\
    place/place-service-with-axum|\
    thing/thing-service-with-axum|\
    event/event-service-with-axum|\
    course/course-service-with-axum|\
    care-pathway/care-pathway-service-with-axum|\
    case/case-service-with-axum|\
    link/link-graph-service-with-axum|\
    patient-flow/patient-flow-service-with-rust|\
    workforce-planning-management/workforce-planning-management-service-with-rust|\
    contact-relationship-management/contact-relationship-management-service-with-rust|\
    content-management-system/content-management-system-service-with-rust)
      # `keycloak` gates the optional Keycloak bearer path and its
      # DB-free tests/keycloak_guard.rs (a real RS256 token through the real
      # guard, KC-1); without it CI never compiles that code. Every service
      # whose `keycloak_guard` test needs no database is listed here.
      printf -- '--features keycloak'
      ;;
    person/person-service-with-axum)
      # `parquet` gates `src/bulk/parquet_format.rs` (the bulk-export
      # Parquet codec, agents/share/bulk-import-export.md §11 step 4) —
      # self-contained (no live endpoint needed, unlike this crate's `s3`
      # feature), and until now never compiled or run by CI at all
      # (documented as a known gap in that same doc). `keycloak` gates the
      # optional Keycloak bearer path and its DB-free tests/keycloak_guard.rs
      # (KC-1).
      printf -- '--features parquet,keycloak'
      ;;
    authentication/authentication-service-with-axum)
      # `oidc` gates SAML/OIDC identity federation (EV-2,
      # agents/share/authentication-sessions.md §7a): `src/oidc.rs`,
      # `src/controllers/oidc.rs`, and their DB-gated request suite
      # (`tests/requests/oidc.rs`, a stub OIDC provider signing real
      # ES256 ID tokens) — self-contained, no live IdP needed. Off by
      # default so a deployment that never federates pulls in no extra
      # HTTP/JWT stack; without this override the whole feature would
      # never compile or run in CI, same class of gap `parquet` above
      # was found to have.
      printf -- '--features oidc'
      ;;
  esac
}

# The declared MSRV, from its single source of truth. Every crate's
# `rust-version` must equal this; keeping the number in one file is what
# stops ~50 hand-edited manifests drifting apart.
# (spec/rust-msrv-n-minus-2/index.md)
msrv_version() {
  grep -v '^[[:space:]]*#' ci/msrv.txt \
    | grep -v '^[[:space:]]*$' \
    | head -n 1 \
    | tr -d '[:space:]'
}

# A Postgres-safe database name derived from the crate path.
db_name_for() {
  printf 'ci_%s' "$(printf '%s' "$1" | tr '/-' '__' | cut -c1-55)"
}

# Whether ${1} (a crate path, relative to ${ROOT}) commits its own
# Cargo.lock. Explicit `git -C "${ROOT}"` rather than a bare `git
# ls-files`: every caller here runs from inside an already-`cd`'d
# subshell, so a crate-prefixed *relative* pathspec would resolve against
# the wrong base and never match.
crate_has_committed_lockfile() {
  git -C "${ROOT}" ls-files --error-unmatch "${1}/Cargo.lock" >/dev/null 2>&1
}

# Apply every applicable line of ci/dependency-pins.txt (DEP-3,
# spec/rust-msrv-n-minus-2/index.md §4) to one *unlocked* crate.
apply_dependency_pins() {
  _pin_crate="$1"
  _pins="${ROOT}/ci/dependency-pins.txt"
  crate_has_committed_lockfile "${_pin_crate}" && return 0
  [ -f "${_pins}" ] || return 0
  _pin_applied=0
  while IFS= read -r _pin_line; do
    _pin_line="${_pin_line%%#*}"
    _pin_line="$(printf '%s' "${_pin_line}" | tr -d '[:space:]')"
    [ -z "${_pin_line}" ] && continue
    _pin_pkg="${_pin_line%%@*}"
    _pin_ver="${_pin_line#*@}"
    if [ -z "${_pin_pkg}" ] || [ -z "${_pin_ver}" ] || [ "${_pin_pkg}" = "${_pin_line}" ]; then
      echo "  ci/dependency-pins.txt: malformed line '${_pin_line}' (want pkg@version), skipping" >&2
      continue
    fi
    ( cd "${ROOT}/${_pin_crate}" && cargo generate-lockfile >/dev/null 2>&1 ) || true
    if ( cd "${ROOT}/${_pin_crate}" && cargo update -p "${_pin_pkg}" --precise "${_pin_ver}" >/dev/null 2>&1 ); then
      echo "  pinned ${_pin_pkg}@${_pin_ver} (ci/dependency-pins.txt)" >&2
      _pin_applied=1
    fi
  done < "${_pins}"
  # An `if`, not `&&`: a false test as the last command makes this function
  # fail, and `set -e` then ends the script without a word.
  if [ "${_pin_applied}" = 1 ]; then
    printf -- '--locked'
  fi
}

# `--locked` for a crate with a committed lockfile, or one this run just
# pinned (see apply_dependency_pins, above).
locked_flag() {
  if crate_has_committed_lockfile "$1"; then
    printf -- '--locked'
    return 0
  fi
  apply_dependency_pins "$1"
}

run_stage() {
  _crate="$1"
  case "${STAGE}" in
    fmt)
      ( cd "${_crate}" && cargo fmt --check )
      ;;
    clippy)
      # `-D warnings` turns the crate-root `#![warn(clippy::pedantic)]`
      # into a hard failure, which is the only way the lint stays at zero.
      check_sql_safety "${_crate}"
      _lock="$(locked_flag "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" && cargo clippy --all-targets ${_lock} -- -D warnings )
      # The real-broker sink is behind a feature nothing else compiles.
      if grep -q '^fluvio *=' "${_crate}/Cargo.toml"; then
        # shellcheck disable=SC2086
        ( cd "${_crate}" \
          && cargo clippy --all-targets --features fluvio ${_lock} -- -D warnings )
      fi
      # `--all-targets` pulls in dev-dependencies, and their features. A
      # deployable crate is also checked as a release build sees it.
      if [ -f "${_crate}/Dockerfile" ]; then
        # shellcheck disable=SC2086
        ( cd "${_crate}" && cargo check ${_lock} )
      fi
      ;;
    rustdoc)
      if [ "${RUSTDOC_FORCE:-}" != "1" ] \
         && grep -qxF "${_crate}" ci/rustdoc-exempt.txt; then
        echo "  (exempt — see ci/rustdoc-exempt.txt)"
        return 0
      fi
      _lock="$(locked_flag "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" && RUSTDOCFLAGS="-D warnings" cargo doc --no-deps ${_lock} )
      ;;
    test)
      _lock="$(locked_flag "${_crate}")"
      _extra="$(extra_test_features_for "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" && cargo test ${_lock} ${_extra} )
      # An optional S3 store brings its own TLS client. Its handshake test
      # needs no endpoint, unlike the feature's other tests, so it runs alone.
      if grep -q '^s3 *=' "${_crate}/Cargo.toml" \
        && [ -f "${_crate}/tests/post_quantum_handshake.rs" ]; then
        # shellcheck disable=SC2086
        ( cd "${_crate}" \
          && cargo test ${_lock} --features s3 --test post_quantum_handshake )
      fi
      # The same for the Fluvio client, which needs no broker.
      if [ -f "${_crate}/tests/fluvio_tls.rs" ]; then
        # shellcheck disable=SC2086
        ( cd "${_crate}" && cargo test ${_lock} --features fluvio --test fluvio_tls )
      fi
      ;;
    test-db)
      if ! enrolled_for_db "${_crate}"; then
        if [ "${DB_SUITES_FORCE:-}" = "1" ]; then
          echo "  (not enrolled — running anyway because DB_SUITES_FORCE=1)"
        else
          echo "  (not enrolled for DB-gated tests — see ci/db-suites.txt;"
          echo "   to try it locally: DB_SUITES_FORCE=1 $0 test-db ${_crate})"
          return 0
        fi
      fi
      _db="$(db_name_for "${_crate}")"
      echo "  database: ${_db}"
      PGPASSWORD="${PG_PASSWORD}" dropdb --if-exists -h "${PG_HOST}" \
        -p "${PG_PORT}" -U "${PG_USER}" "${_db}"
      PGPASSWORD="${PG_PASSWORD}" createdb -h "${PG_HOST}" -p "${PG_PORT}" \
        -U "${PG_USER}" "${_db}"
      PGPASSWORD="${PG_PASSWORD}" psql -h "${PG_HOST}" -p "${PG_PORT}" \
        -U "${PG_USER}" -d "${_db}" -q -c \
        'CREATE EXTENSION IF NOT EXISTS "uuid-ossp";
         CREATE EXTENSION IF NOT EXISTS citext;
         CREATE EXTENSION IF NOT EXISTS unaccent;' || true
      _lock="$(locked_flag "${_crate}")"
      if uses_sqlx_migrations "${_crate}"; then
        # shellcheck disable=SC2086
        ( cd "${_crate}" \
          && DB_URL="postgres://${PG_USER}:${PG_PASSWORD}@${PG_HOST}:${PG_PORT}/${_db}" \
             cargo run --quiet ${_lock} -- db migrate )
        echo "  ran sqlx migrations"
        # Every down migration runs, leaves nothing behind, and the schema
        # comes back. `db down` refuses to run outside development or test.
        _all="$(find "${_crate}/migrations" -name '*.up.sql' | wc -l | tr -d ' ')"
        ( cd "${_crate}" \
          && APP_ENV=test AXA_DESTROY_DATA=true \
             DB_URL="postgres://${PG_USER}:${PG_PASSWORD}@${PG_HOST}:${PG_PORT}/${_db}" \
             cargo run --quiet ${_lock} -- db down "${_all}" )
        _left="$(PGPASSWORD="${PG_PASSWORD}" psql -h "${PG_HOST}" -p "${PG_PORT}" \
          -U "${PG_USER}" -d "${_db}" -tA -v ON_ERROR_STOP=1 -f scripts/db-leftovers.sql)"
        if [ -n "${_left}" ]; then
          echo "  down migrations left behind:" >&2
          echo "${_left}" >&2
          return 1
        fi
        # shellcheck disable=SC2086
        ( cd "${_crate}" \
          && DB_URL="postgres://${PG_USER}:${PG_PASSWORD}@${PG_HOST}:${PG_PORT}/${_db}" \
             cargo run --quiet ${_lock} -- db migrate )
        echo "  ${_all} down migrations ran, left nothing, and migrated up again"
        if [ -d "${_crate}/.sqlx" ]; then
          ( cd "${_crate}" \
            && DATABASE_URL="postgres://${PG_USER}:${PG_PASSWORD}@${PG_HOST}:${PG_PORT}/${_db}" \
               SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets )
          echo "  .sqlx/ matches the schema"
        fi
      elif [ -d "${_crate}/migration" ] && has_subdir_up_migrations "${_crate}"; then
        # shellcheck disable=SC2086
        ( cd "${_crate}" \
          && DB_URL="postgres://${PG_USER}:${PG_PASSWORD}@${PG_HOST}:${PG_PORT}/${_db}" \
             cargo run --quiet ${_lock} -- db migrate )
        echo "  ran the migrator"
      elif has_subdir_up_migrations "${_crate}"; then
        _mig_count=0
        for _up in "${_crate}"/migrations/*/up.sql; do
          PGPASSWORD="${PG_PASSWORD}" psql -h "${PG_HOST}" -p "${PG_PORT}" \
            -U "${PG_USER}" -d "${_db}" -q -v ON_ERROR_STOP=1 -f "${_up}"
          _mig_count=$((_mig_count + 1))
        done
        echo "  applied ${_mig_count} SQL migrations"
      fi
      _extra="$(extra_test_features_for "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" \
        && DB_URL="postgres://${PG_USER}:${PG_PASSWORD}@${PG_HOST}:${PG_PORT}/${_db}" \
           cargo test ${_lock} ${_extra} -- --ignored --test-threads=1 )
      ;;
    deny)
      if [ ! -f "${_crate}/deny.toml" ]; then
        echo "  (no deny.toml)"
        return 0
      fi
      # All features: an advisory behind an optional feature must be fixed or
      # waived with a date (ci/advisory-register.json), not go unseen.
      ( cd "${_crate}" && cargo deny --all-features check )
      ;;
    evidence)
      # IEC 62304 §8.1.2 / FD&C §524B. Only crates carrying the evidence
      # artefacts participate; the rest are a no-op.
      if [ ! -f "${_crate}/compliance/traceability.tsv" ]; then
        echo "  (no compliance/ artefacts)"
        return 0
      fi
      _lock="$(locked_flag "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" && cargo run ${_lock} --quiet --bin sbom > /tmp/sbom.json \
        && echo "  SBOM: $(wc -c < /tmp/sbom.json) bytes" )
      ;;
    fuzz)
      if [ ! -d "${_crate}/fuzz_targets" ]; then
        echo "  (no fuzz_targets/)"
        return 0
      fi
      _parent="$(dirname "${_crate}")"
      _seconds="${FUZZ_SECONDS:-30}"
      for _target_path in "${_crate}"/fuzz_targets/*.rs; do
        [ -e "${_target_path}" ] || continue
        _target="$(basename "${_target_path}" .rs)"
        echo "  fuzz target: ${_target} (${_seconds}s)"
        ( cd "${_parent}" && cargo +nightly fuzz run "${_target}" -- \
            -max_total_time="${_seconds}" -rss_limit_mb=4096 )
      done
      ;;
    bench)
      if ! grep -q '^\[\[bench\]\]' "${_crate}/Cargo.toml"; then
        echo "  (no [[bench]] target)"
        return 0
      fi
      _lock="$(locked_flag "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" && cargo bench --no-run ${_lock} )
      ;;
    msrv)
      case "${_crate}" in
        */fuzz)
          echo "  (fuzz sub-crate — nightly only, exempt from the MSRV)"
          return 0
          ;;
      esac
      _msrv="$(msrv_version)"
      _declared="$(sed -n 's/^rust-version *= *"\([^"]*\)".*/\1/p' \
                     "${_crate}/Cargo.toml" | head -n 1)"
      if [ -z "${_declared}" ]; then
        echo "  ${_crate}/Cargo.toml declares no rust-version (expected ${_msrv})" >&2
        return 1
      fi
      if [ "${_declared}" != "${_msrv}" ]; then
        echo "  ${_crate}/Cargo.toml rust-version = ${_declared}, but ci/msrv.txt says ${_msrv}" >&2
        return 1
      fi
      _toolchain="${MSRV_TOOLCHAIN:-${_msrv}}"
      if ! rustup toolchain list 2>/dev/null | grep -q "^${_toolchain}"; then
        echo "  Rust ${_toolchain} is not installed:" >&2
        echo "    rustup toolchain install ${_toolchain} --profile minimal" >&2
        return 1
      fi
      _lock="$(locked_flag "${_crate}")"
      # shellcheck disable=SC2086
      ( cd "${_crate}" && cargo "+${_toolchain}" check --all-targets ${_lock} )
      ;;
    container-scan)
      if [ ! -f "${_crate}/Dockerfile" ]; then
        echo "  (no Dockerfile)"
        return 0
      fi
      _report_dir="${CONTAINER_SCAN_REPORT_DIR:-}"
      _scan_mode="${CONTAINER_SCAN_MODE:-image}"
      if [ -n "${_report_dir}" ]; then
        _crate_safe="$(printf '%s' "${_crate}" | tr '/' '_')"
        python3 scripts/scan-container-images.py \
          --mode "${_scan_mode}" \
          --report-json "${_report_dir}/${_crate_safe}.trivy.json" \
          "${_crate}"
      else
        python3 scripts/scan-container-images.py \
          --mode "${_scan_mode}" \
          "${_crate}"
      fi
      ;;
    image-smoke)
      if [ ! -f "${_crate}/Dockerfile" ]; then
        echo "  (no Dockerfile)"
        return 0
      fi
      python3 scripts/image-smoke-test.py "${_crate}"
      ;;
    *)
      echo "unknown stage: ${STAGE}" >&2
      exit 2
      ;;
  esac
}

if [ "${STAGE}" = "auth-smoke" ]; then
  echo "==> auth-smoke: a token from authentication, checked by a peer"
  export POSTGRES_HOST="${PG_HOST}" POSTGRES_PORT="${PG_PORT}"
  export POSTGRES_USER="${PG_USER}" POSTGRES_PASSWORD="${PG_PASSWORD}"
  exec python3 scripts/auth-smoke-test.py
fi

if [ "${STAGE}" = "upstream-contract" ]; then
  echo "==> upstream-contract: case-folder against live thing and event services"
  export POSTGRES_HOST="${PG_HOST}" POSTGRES_PORT="${PG_PORT}"
  export POSTGRES_USER="${PG_USER}" POSTGRES_PASSWORD="${PG_PASSWORD}"
  exec python3 scripts/case-folder-contract-test.py
fi

# Repo-wide stages run once and ignore any crate argument: they check the
# git index and tracked content, which have no per-crate slicing.
if [ "${STAGE}" = "docs" ]; then
  echo "==> docs: agents-directory-name-is-lowercase"
  docs_failed=0
  bad_paths="$(git ls-files | grep -E '(^|/)AGENTS/' || true)"
  if [ -n "${bad_paths}" ]; then
    echo "  tracked paths with an uppercase AGENTS/ directory segment:" >&2
    while IFS= read -r _p; do
      [ -z "${_p}" ] && continue
      printf '    %s\n' "${_p}" >&2
    done <<EOF_BAD_PATHS
${bad_paths}
EOF_BAD_PATHS
    echo "  rename via a temporary name (a case-only git mv is a silent" >&2
    echo "  no-op otherwise) — see the spec, §3." >&2
    docs_failed=1
  fi
  bad_refs="$(git grep -lI 'AGENTS/' -- . \
      ':(exclude)scripts/ci-check.sh' \
      ':(exclude)spec/agents-directory-name-is-lowercase/index.md' \
      ':(exclude)vendor/**' \
      ':(exclude)main-x-service.github.io/static/assets/themes/**' || true)"
  if [ -n "${bad_refs}" ]; then
    echo "  files referencing an uppercase AGENTS/ directory:" >&2
    while IFS= read -r _r; do
      [ -z "${_r}" ] && continue
      printf '    %s\n' "${_r}" >&2
    done <<EOF_BAD_REFS
${bad_refs}
EOF_BAD_REFS
    echo "  the directory is 'agents/'; AGENTS.md the *file* is unchanged." >&2
    docs_failed=1
  fi
  [ "${docs_failed}" = 0 ] && echo "  ok: no uppercase AGENTS/ directory path or reference"

  # A merge once left a conflict marker and a stale copy of a task behind it.
  echo "==> docs: no merge conflict markers"
  if git grep -nIE '^(<<<<<<<|>>>>>>>|\|\|\|\|\|\|\|)( |$)' -- . ':(exclude)vendor/**' >&2; then
    echo "  resolve the merge: these lines are conflict markers" >&2
    docs_failed=1
  else
    echo "  ok: none"
  fi

  # spec/post-quantum-cryptography/main-x-service.md: no cryptographic
  # dependency outside the inventory, and no TLS back on ring.
  echo "==> docs: cryptographic inventory"
  if python3 -c 'import tomllib' 2>/dev/null; then
    python3 scripts/check-crypto-inventory.py || docs_failed=1
  else
    echo "  python3 3.11 or later is required for this check" >&2
    docs_failed=1
  fi

  # AUD-M8: nothing that is, or could be, committed holds a credential.
  echo "==> docs: secret scan"
  if command -v python3 >/dev/null 2>&1; then
    python3 -B scripts/check-secrets.py || docs_failed=1
  else
    echo "  python3 is required for this check" >&2
    docs_failed=1
  fi

  # Every scripts/test_*.py, by discovery: a test no stage runs goes stale.
  echo "==> docs: script unit tests"
  python3 -B -m unittest discover -q -s scripts -p 'test_*.py' || docs_failed=1
  exit "${docs_failed}"
fi

if [ -n "${CRATE}" ]; then
  echo "==> ${STAGE}: ${CRATE}"
  run_stage "${CRATE}"
else
  # Capture discovery output and exit status BEFORE iterating: a process
  # substitution discards the producer's exit code, turning a broken
  # discovery script into a silent 0-crate pass.
  rc=0
  crates_list="$(scripts/ci-crates.sh)" || rc=$?
  if [ "${rc}" -ne 0 ]; then
    echo "ci-check.sh: crate discovery failed (exit ${rc})" >&2
    exit "${rc}"
  fi
  failed=0
  while IFS= read -r crate; do
    [ -z "${crate}" ] && continue
    echo "==> ${STAGE}: ${crate}"
    # Not `if ! run_stage`: inside a condition the shell ignores `set -e`,
    # so a later success would hide a failed step. stdin is closed off so
    # no command can swallow the rest of the crate list.
    set +e
    ( set -e; run_stage "${crate}" ) </dev/null
    rc=$?
    set -e
    if [ "${rc}" -ne 0 ]; then
      echo "    FAILED: ${crate}" >&2
      failed=1
    fi
  done <<EOF_CRATES
${crates_list}
EOF_CRATES
  exit "${failed}"
fi
