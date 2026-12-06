#!/usr/bin/env bash
#
# Run a CI stage on Linux, inside the image hosted CI uses —
# spec/local-ci/index.md §3 option C, tasks.md LCI-5.
#
# Usage:
#   scripts/ci-container.sh [--platform linux/amd64] <stage> [crate...]
#   scripts/ci-container.sh [--platform linux/amd64] front-end <project...>
#
#   stage  fmt, docs, clippy, rustdoc, test, bench or msrv, run by
#          scripts/ci-check.sh. No crate means every crate.
#   front-end  install, check, vitest, build and lint (not Playwright).
#
# Not provided here, and refused rather than passed: test-db (needs Postgres),
# deny, fuzz, evidence and the end-to-end suites.
#
# The container gets a copy of the tree: tracked files and untracked files git
# does not ignore, as they are on disk. Nothing on the host is mounted, so the
# run cannot change the working tree, and ignored files (`.env`, `target/`,
# `node_modules/`) are not sent. Downloads and build output are kept in named
# volumes, one set per platform: remove them with
#   podman volume ls -q | grep '^mxi-ci-' | xargs podman volume rm

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${ROOT}"

usage() {
  echo "usage: scripts/ci-container.sh [--platform linux/amd64] <stage> [crate...]" >&2
  exit 2
}

platform=""
if [ "${1:-}" = "--platform" ]; then
  [ $# -ge 2 ] || usage
  platform="$2"
  shift 2
fi
[ $# -ge 1 ] || usage
stage="$1"
shift

case "${stage}" in
  fmt | docs | clippy | rustdoc | test | bench | msrv)
    # The image name lives in the pipeline file, so the two cannot drift.
    image="$(sed -n "s/.*&rust_image '\(.*\)'.*/\1/p" .woodpecker.yml)"
    ;;
  front-end)
    [ $# -ge 1 ] || usage
    image="$(sed -n "s/.*image: '\(node:[^']*\)'.*/\1/p" .woodpecker.yml | head -n 1)"
    ;;
  *)
    echo "ci-container: '${stage}' is not provided in a container; nothing was run" >&2
    exit 2
    ;;
esac
[ -n "${image}" ] || { echo "ci-container: no image found in .woodpecker.yml" >&2; exit 2; }

# Always named: pulling another platform moves the image tag, so a run that
# names none would then use that one, with this platform's volumes.
[ -n "${platform}" ] || platform="linux/$(podman info --format '{{.Host.Arch}}')"
suffix="$(printf '%s' "${platform}" | tr '/' '-')"
run=(podman run --rm -i --env CI=1 --platform "${platform}")
if [ "${stage}" = "front-end" ]; then
  run+=(--volume "mxi-ci-pnpm-${suffix}:/root/.local/share/pnpm/store")
else
  run+=(
    --env CARGO_TARGET_DIR=/target
    --volume "mxi-ci-target-${suffix}:/target"
    --volume "mxi-ci-registry-${suffix}:/usr/local/cargo/registry"
    --volume "mxi-ci-rustup-${suffix}:/usr/local/rustup"
  )
fi

# shellcheck disable=SC2016
inner='
set -eu
mkdir -p /work
tar -xf - -C /work
cd /work
git init -q .
git add -A
stage="$1"
shift
case "${stage}" in
  front-end)
    # The version hosted CI pins; see .woodpecker.yml. Node 26 has no Corepack.
    npm install --global pnpm@11.0.8
    apt-get update -qq && apt-get install -qq -y python3 python3-yaml >/dev/null
    for project in "$@"; do
      echo "=== ${project} ==="
      ( cd "${project}"
        pnpm install --frozen-lockfile
        python3 /work/scripts/check-front-end-licenses.py "/work/${project}"
        pnpm run check
        pnpm exec vitest run
        pnpm run build
        pnpm run lint )
    done
    ;;
  *)
    command -v python3 >/dev/null || { apt-get update -qq && apt-get install -qq -y python3 >/dev/null; }
    if [ "${stage}" = "msrv" ]; then
      # The version is the line that is not a comment, as ci-check.sh reads it.
      rustup toolchain install "$(grep -v "^[[:space:]]*#" ci/msrv.txt | tr -d "[:space:]")" --profile minimal
    fi
    scripts/ci-check.sh "${stage}" "$@"
    ;;
esac
'

# Tracked and untracked-but-not-ignored files that exist on disk.
tree_files() {
  git ls-files -z --cached --others --exclude-standard |
    while IFS= read -r -d '' path; do
      if [ -e "${path}" ] || [ -L "${path}" ]; then
        printf '%s\0' "${path}"
      fi
    done
}

echo "ci-container: ${stage} in ${image} (${platform})"
start=${SECONDS}
status=0
tree_files |
  COPYFILE_DISABLE=1 tar --no-xattrs --null -T - -cf - |
  "${run[@]}" "${image}" bash -c "${inner}" ci "${stage}" "$@" || status=$?
echo "ci-container: ${stage} exit ${status} after $((SECONDS - start)) s"
exit "${status}"
