#!/bin/sh
# Starts the jobs of a finished workflow run again for which GitHub had no machine.
#   usage: GH_REPO=<owner>/<name> scripts/rerun-unserved-jobs.sh <run-id>
#
# When GitHub is short of macOS machines, it gives a queued job up after 15 minutes: "The job was
# not acquired by Runner of type hosted even after multiple attempts". Nothing of the job has run
# then, so the next attempt is its first. A run in which any job really failed is left alone, and
# a run without a machine to the end stays red.
set -eu

run=${1:?usage: scripts/rerun-unserved-jobs.sh <run-id>}
: "${GH_REPO:?}"
max_attempts=12
pause=${RERUN_PAUSE:-60}

api() { gh api "repos/$GH_REPO/actions/$1" --jq "$2"; }

while :; do
  state=$(api "runs/$run" '"\(.status) \(.conclusion) \(.run_attempt) \(.workflow_id) \(.head_branch)"')
  # shellcheck disable=SC2086 # split on purpose; a branch name has no blanks
  set -- $state
  if [ "$1" != completed ]; then
    sleep "$pause"
    continue
  fi
  # `cancelled` is a run that a newer commit replaced or somebody stopped.
  if [ "$2" != failure ]; then
    echo "The run ended with: $2"
    exit 0
  fi
  attempt=$3
  # A second run on the same branch would cancel this one or be cancelled by it.
  if [ "$(api "workflows/$4/runs?branch=$5&per_page=1" '.workflow_runs[0].id')" != "$run" ]; then
    echo "A newer run has taken over"
    exit 0
  fi
  # shellcheck disable=SC2016 # jq
  counts=$(api "runs/$run/attempts/$attempt/jobs?per_page=100" '
    [.jobs[] | select(.conclusion == "cancelled" and (.runner_name // "") == "")] as $unserved
    | [.jobs[] | select(.conclusion != "success" and .conclusion != "skipped")] as $bad
    | "\($unserved | length) \($bad | length)"')
  unserved=${counts% *}
  if [ "$unserved" = 0 ] || [ "$unserved" != "${counts#* }" ]; then
    echo "Not a matter of missing machines: $unserved of ${counts#* } unfinished jobs had none"
    exit 0
  fi
  if [ "$attempt" -ge "$max_attempts" ]; then
    echo "::warning::GitHub had no machine for $unserved jobs in $attempt attempts; the run stays red"
    exit 0
  fi
  echo "No machine for $unserved jobs in attempt $attempt, starting them again"
  gh run rerun "$run" --failed
  sleep "$pause"
done
