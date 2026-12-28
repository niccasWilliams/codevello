// Which files are worth starting the program for. It decides itself what it helps with; this
// only keeps it from running in projects that have nothing to do with GitLab.

const NAME = /\.ya?ml$/i;
const PIPELINE_NAME = /gitlab-ci[^/\\]*\.ya?ml$/i;
/** A line only few other files in YAML have: a keyword at the top, or one of a job. */
const PIPELINE_LINE = /^(?:include|stages|workflow|spec|default):|^[ \t]+(?:script|extends|trigger|before_script):/m;
/** Enough to find such a line, and little enough to look through on every change. */
const LOOKED_AT = 20_000;

export function isCandidate(path: string, text: string): boolean {
  return NAME.test(path) && (PIPELINE_NAME.test(path) || PIPELINE_LINE.test(text.slice(0, LOOKED_AT)));
}
