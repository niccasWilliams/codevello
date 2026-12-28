#!/bin/sh
# Publishes the platform packages, then the launcher that depends on them.
#   usage: scripts/publish-npm-packages.sh <packages-dir> <dist-tag>
#
# A version that is on the registry is skipped, so a job that failed halfway can be run again. The
# launcher goes last and only when every platform is there: npm leaves out an optional dependency
# it cannot find without a word, and the program would be missing on that platform.
set -eu

packages=${1:?usage: scripts/publish-npm-packages.sh <packages-dir> <dist-tag>}
dist_tag=${2:?usage: scripts/publish-npm-packages.sh <packages-dir> <dist-tag>}
packages=$(cd "$packages" && pwd)
cd "$(dirname "$0")/.."

log=$(mktemp)
trap 'rm -f "$log"' EXIT

publish() {
  # shellcheck disable=SC2016 # JavaScript
  id=$(node -p 'const p = JSON.parse(fs.readFileSync(process.argv[1])); `${p.name}@${p.version}`' "$1/package.json")
  if npm view "$id" version >/dev/null 2>&1; then
    echo "$id is already published"
    return 0
  fi
  if npm publish "$1" --access public --provenance --ignore-scripts --tag "$dist_tag" >"$log" 2>&1; then
    cat "$log"
    return 0
  fi
  cat "$log"
  reason=$(grep -m 1 -E '^npm (error|ERR!) [0-9]{3} ' "$log" || echo "see the log of this step")
  echo "::error title=npm refused $id::$reason"
  return 1
}

refused=0
for package in "$packages"/*/; do
  publish "${package%/}" || refused=$((refused + 1))
done
if [ "$refused" -gt 0 ]; then
  echo "::error title=npm release incomplete::$refused platform packages are missing, so the launcher was held back. Solve what npm names above and re-run this job: what is published already is skipped."
  exit 1
fi
publish .
