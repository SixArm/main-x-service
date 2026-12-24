#!/usr/bin/env bash
# Run one front-end's Playwright suite the way CI does.
#
#   scripts/ci-front-end-e2e.sh <front-end dir>
#
# A project with a `smoke` Playwright project keeps a second one that needs
# live services, so only `smoke` runs here. The one place that decides this,
# for GitHub, Woodpecker and scripts/ci-local.sh. A front-end that is not in
# ci/front-end-e2e-suites.txt is not run. Install the browser first.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fe="${1:?usage: scripts/ci-front-end-e2e.sh <front-end dir>}"
fe="${fe%/}"

if ! grep -Fxq -- "${fe}" "${root}/ci/front-end-e2e-suites.txt"; then
  echo "${fe}: not enrolled in ci/front-end-e2e-suites.txt, so its e2e suite is not run"
  exit 0
fi

cd "${root}/${fe}"
if grep -Eq "name: [\"']smoke[\"']" playwright.config.ts; then
  exec pnpm exec playwright test --project=smoke
fi
exec pnpm exec playwright test
