#!/bin/sh
#
# List every Cargo workspace root in the repository.
#
# This repository has **no root `Cargo.toml`** — each crate is its own
# workspace — so `cargo fmt --all` / `cargo test --workspace` cannot cover
# the tree from one place. Every CI job therefore iterates this list.
#
# Usage:
#   scripts/ci-crates.sh            # newline-separated paths
#   scripts/ci-crates.sh --json     # JSON array, for a CI matrix
#   scripts/ci-crates.sh --db       # only crates enrolled in ci/db-suites.txt
#                                   # (combinable with --json)
#   scripts/ci-crates.sh --docker   # only crates carrying a Dockerfile
#                                   # (combinable with --json)
#   scripts/ci-crates.sh --msrv     # all but the nightly-only fuzz/ sub-crates,
#                                   # which the msrv stage exempts
#                                   # (combinable with --json)
#
# Change-aware mode (repo tasks.md WEB-8). When CI_CHANGED_SINCE names a
# git ref — a pull request's base — only the crates *affected* by the diff
# from `merge-base(ref, HEAD)` to HEAD are listed. A crate is affected when
#
#   - a changed path lies inside it (its `migration/` and `fuzz/` sub-crates
#     are inside it too, so they come along), or
#   - it depends, through a `path = "…"` dependency, on an affected crate —
#     transitively, so editing `entity-ref` re-checks every service that
#     embeds it, and editing a matcher re-checks its service and both fuzz
#     sub-crates, or
#   - the change touches the CI machinery itself (`ci/`, `scripts/`, the
#     workflow files, `rust-toolchain.toml`, `deny.toml`, `.cargo/`), in
#     which case every crate is listed — a change to how checks run is a
#     change to every check.
#
# Unset or empty (a push to main, workflow_dispatch, a local run) lists
# every crate, exactly as before. If the ref cannot be resolved the script
# fails OPEN — every crate, with a note on stderr — because "ran too much"
# is recoverable and "ran nothing" is not. Both pipelines get this from the
# same script (GitHub through the `discover` matrix, Woodpecker through
# `ci-check.sh`'s all-crates loop), so a crate skipped on one is skipped on
# the other. An empty result is printed as `[]` / nothing; the GitHub
# workflow gates its matrix jobs on that.
#
# A directory qualifies when it holds a `Cargo.toml` and is not inside
# `target/` or `node_modules/`. Nested workspaces (a crate's `migration/`
# and `fuzz/` sub-crates) are listed separately because they really are
# separate workspaces and are checked separately.
#
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT}"

# `-prune` rather than `-not -path`: the latter still *descends* into
# `target/`, which holds hundreds of thousands of build artefacts and turns
# a sub-second scan into minutes.
# `find` runs on its own so that its failure ends the script: a pipeline
# reports only its last command's status.
found="$(
  find . \
       \( -name target -o -name node_modules -o -name .svelte-kit -o -name .git \) -prune \
       -o -name Cargo.toml -print
)"
crates="$(printf '%s\n' "${found}" | sed 's|^\./||; s|/Cargo\.toml$||; s|^Cargo\.toml$|.|' | sort -u)"
if [ -z "${crates}" ]; then
  echo "ci-crates.sh: found no Cargo.toml under ${ROOT}" >&2
  exit 1
fi

# ---------------------------------------------------------------- filters
json=0
db_only=0
docker_only=0
msrv_only=0
for arg in "$@"; do
  case "${arg}" in
    --json)   json=1 ;;
    --db)     db_only=1 ;;
    --docker) docker_only=1 ;;
    --msrv)   msrv_only=1 ;;
    *) echo "ci-crates.sh: unknown argument '${arg}'" >&2; exit 2 ;;
  esac
done

# Is ${1} inside crate directory ${2}?  ("a/b/c" is inside "a/b"; "a/bc" is not.)
inside() {
  case "$1" in
    "$2"|"$2"/*) return 0 ;;
    *) return 1 ;;
  esac
}

has_line() {
  [ -n "$1" ] && printf '%s\n' "$1" | grep -Fxq -- "$2"
}

if [ -n "${CI_CHANGED_SINCE:-}" ]; then
  if base="$(git merge-base "${CI_CHANGED_SINCE}" HEAD 2>/dev/null)"; then
    if [ -n "${CI_INCLUDE_WORKTREE:-}" ]; then
      # Local runs (scripts/ci-local.sh): also select uncommitted edits, so a
      # dirty tree cannot pass by hiding its own changes. Hosted CI leaves
      # this unset and keeps merge-base..HEAD.
      changed="$({ git diff --name-only "${base}"; git ls-files --others --exclude-standard; } | sort -u)"
    else
      changed="$(git diff --name-only "${base}" HEAD)"
    fi
    run_everything=0
    while IFS= read -r f; do
      [ -z "${f}" ] && continue
      case "${f}" in
        ci/*|scripts/*|.github/*|.woodpecker.yml|rust-toolchain.toml|deny.toml|.cargo/*)
          run_everything=1 ;;
      esac
    done <<EOF
${changed}
EOF

    if [ "${run_everything}" = 0 ]; then
      # Directly affected: a changed path inside the crate.
      affected="$(
        while IFS= read -r c; do
          [ -z "${c}" ] && continue
          while IFS= read -r f; do
            [ -z "${f}" ] && continue
            if inside "${f}" "${c}"; then printf '%s\n' "${c}"; break; fi
          done <<EOF_INNER
${changed}
EOF_INNER
        done <<EOF_OUTER | sort -u
${crates}
EOF_OUTER
      )"

      # Path-dependency edges: `crate<TAB>dep`. Only `path = "…"` values
      # that resolve to another discovered crate count; `[lib] path =
      # "src/lib.rs"`-style entries resolve to no Cargo.toml and fall out.
      # Resolved with `cd … && pwd -P` rather than `realpath -m`, which
      # macOS lacks.
      edges="$(
        while IFS= read -r c; do
          [ -z "${c}" ] && continue
          sed -nE 's/.*path[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' "${c}/Cargo.toml" \
            | sort -u \
            | while IFS= read -r rel; do
                [ -z "${rel}" ] && continue
                d="$(cd "${c}/${rel}" 2>/dev/null && pwd -P)" || continue
                d="${d#"${ROOT}/"}"
                [ -f "${d}/Cargo.toml" ] || continue
                printf '%s\t%s\n' "${c}" "${d}"
              done
        done <<EOF_CRATES
${crates}
EOF_CRATES
      )"

      # Transitive closure over reverse edges: a dependant of an affected
      # crate is affected. Iterate to a fixpoint (the graph is tiny).
      TAB="$(printf '\t')"
      grew=1
      while [ "${grew}" = 1 ]; do
        grew=0
        while IFS="${TAB}" read -r c d; do
          [ -z "${c}" ] && continue
          if has_line "${affected}" "${d}" && ! has_line "${affected}" "${c}"; then
            affected="$(printf '%s\n%s\n' "${affected}" "${c}" | grep -v '^$' | sort -u)"
            grew=1
          fi
        done <<EOF_EDGES
${edges}
EOF_EDGES
      done

      crates="${affected}"
    fi
  else
    echo "ci-crates.sh: cannot resolve CI_CHANGED_SINCE='${CI_CHANGED_SINCE}'; listing every crate" >&2
  fi
fi

if [ "${db_only}" = 1 ]; then
  crates="$(
    printf '%s\n' "${crates}" \
      | awk 'NR==FNR {
               sub(/^[[:space:]]+/, ""); sub(/[[:space:]]+$/, "");
               if ($0 != "" && substr($0, 1, 1) != "#") enrolled[$0] = 1;
               next
             }
             ($0 in enrolled)' ci/db-suites.txt - \
      | sort -u
  )"
fi

if [ "${docker_only}" = 1 ]; then
  crates="$(
    while IFS= read -r c; do
      [ -z "${c}" ] && continue
      if [ -f "${c}/Dockerfile" ]; then
        printf '%s\n' "${c}"
      fi
    done <<EOF_DOCKER | sort -u
${crates}
EOF_DOCKER
  )"
fi

if [ "${msrv_only}" = 1 ]; then
  # The same exemption as ci-check.sh's msrv stage. An empty list is fine.
  crates="$(printf '%s\n' "${crates}" | sed '/\/fuzz$/d')"
fi

if [ "${json}" = 1 ]; then
  # Hand-rolled rather than shelling out to jq, which CI images may lack.
  printf '['
  first=1
  while IFS= read -r c; do
    [ -z "${c}" ] && continue
    [ "${first}" = 1 ] || printf ','
    printf '"%s"' "${c}"
    first=0
  done <<EOF_JSON
${crates}
EOF_JSON
  printf ']\n'
else
  # Nothing affected prints nothing at all — not one blank line, which
  # ci-check.sh's `while read` loop would run once as an empty crate path.
  if [ -n "${crates}" ]; then
    printf '%s\n' "${crates}"
  fi
  exit 0
fi
