// How the jobs of a pipeline are laid out: what the file says beside what a run did, jobs that
// ran side by side as one group, and of many jobs those that need a look first. Nothing here
// decides anything; it only arranges what the program said.

import type { Finding, JobRun, PipelineDetail, RunState, WrittenJob, WrittenPipeline } from './workbench';
import { plural } from './workbenchWords';

/** One job: what the file says about it, how it went, or both. */
export interface JobRow {
  readonly name: string;
  readonly written?: WrittenJob;
  readonly ran?: JobRun;
}

/** A job, or the jobs one entry of the file became because it runs several times side by side. */
export type Entry = { readonly kind: 'job'; readonly job: JobRow } | { readonly kind: 'group'; readonly name: string; readonly written?: WrittenJob; readonly jobs: readonly JobRow[] };

export interface StageView {
  readonly name: string;
  /** The jobs of the run in the order of the file, or those of the file if there is no run. */
  readonly entries: readonly Entry[];
  /** Jobs the file has and this run has not. */
  readonly absent: readonly JobRow[];
  /** The state of the stage, from those of its jobs. Missing without a run. */
  readonly state?: RunState;
  /** Its jobs in this run by state. */
  readonly counts: Readonly<Partial<Record<RunState, number>>>;
  readonly total: number;
}

/**
 * The name several jobs share that one entry of the file became: `test 1/3`, `build: [linux, arm]`.
 * `undefined` for a job that is nobody's copy.
 */
export function sharedName(name: string): string | undefined {
  const found = /^(.*?)(?:[\s:]+(?:\[[^\]]*\]|\d+\s*\/\s*\d+))+\s*$/.exec(name);
  const base = found?.[1]?.trim();
  return base === undefined || base === '' ? undefined : base;
}

/** What a copy is called beside the others of its group: `1/3`, `linux, arm`. */
export function copyName(name: string): string {
  const base = sharedName(name);
  const rest = base === undefined ? name : name.slice(name.indexOf(base) + base.length);
  return rest.replace(/^[\s:]+/, '').replace(/^\[(.*)\]$/, '$1').trim() || name;
}

/** Which state says most about several jobs together: what needs a look comes first. */
const WEIGHT: readonly RunState[] = ['failed', 'running', 'pending', 'waiting', 'manual', 'created', 'canceled', 'success', 'skipped'];

/** A job that failed and was allowed to counts as passed here: it stops nothing. */
export function together(jobs: readonly JobRun[]): RunState | undefined {
  const states = jobs.map((job) => (job.state === 'failed' && job.allowFailure ? 'success' : job.state));
  return WEIGHT.find((state) => states.includes(state));
}

function entries(rows: readonly JobRow[]): Entry[] {
  const shared = new Map<string, JobRow[]>();
  for (const row of rows) {
    const base = row.ran === undefined ? undefined : sharedName(row.name);
    if (base !== undefined) {
      shared.set(base, [...(shared.get(base) ?? []), row]);
    }
  }
  const made: Entry[] = [];
  const placed = new Set<string>();
  for (const row of rows) {
    const base = row.ran === undefined ? undefined : sharedName(row.name);
    const group = base === undefined ? undefined : shared.get(base);
    if (base === undefined || group === undefined || group.length < 2) {
      made.push({ kind: 'job', job: row });
    } else if (!placed.has(base)) {
      placed.add(base);
      const written = group.find((one) => one.written !== undefined)?.written;
      made.push({ kind: 'group', name: base, ...(written === undefined ? {} : { written }), jobs: group });
    }
  }
  return made;
}

/**
 * The stages of the file with the jobs of a run laid into them. A stage or job only the run
 * has comes after those of the file. A job of the file that ran as several copies is found by
 * the name they share.
 */
export function stageViews(written: WrittenPipeline, run: PipelineDetail | undefined): StageView[] {
  const ranIn = new Map((run?.stages ?? []).map((stage) => [stage.name, stage.jobs]));
  const names = [...written.stages.map((stage) => stage.name), ...(run?.stages ?? []).map((stage) => stage.name).filter((name) => !written.stages.some((stage) => stage.name === name))];
  return names.map((name) => {
    const inFile = written.stages.find((stage) => stage.name === name)?.jobs ?? [];
    const ran = ranIn.get(name) ?? [];
    const writtenFor = (job: JobRun): WrittenJob | undefined => inFile.find((one) => one.name === job.name) ?? inFile.find((one) => one.name === sharedName(job.name));
    const took = new Set(ran.map((job) => writtenFor(job)?.name));
    const rows: JobRow[] =
      run === undefined
        ? inFile.map((job) => ({ name: job.name, written: job }))
        : [
            // In the order of the file, then what only the run has.
            ...inFile.flatMap((job) => ran.filter((one) => writtenFor(one) === job).map((one) => ({ name: one.name, written: job, ran: one }))),
            ...ran.filter((job) => writtenFor(job) === undefined).map((job) => ({ name: job.name, ran: job })),
          ];
    const counts: Partial<Record<RunState, number>> = {};
    for (const job of ran) {
      counts[job.state] = (counts[job.state] ?? 0) + 1;
    }
    const state = together(ran);
    return {
      name,
      entries: entries(rows),
      absent: run === undefined ? [] : inFile.filter((job) => !took.has(job.name)).map((job) => ({ name: job.name, written: job })),
      ...(state === undefined ? {} : { state }),
      counts,
      total: ran.length,
    };
  });
}

/** Whether somebody should see this without looking for it. */
export function needsLook(state: RunState | undefined): boolean {
  return state === 'failed' || state === 'running' || state === 'pending' || state === 'waiting' || state === 'manual';
}

function entryState(entry: Entry): RunState | undefined {
  return entry.kind === 'job' ? entry.job.ran?.state : together(entry.jobs.flatMap((job) => (job.ran === undefined ? [] : [job.ran])));
}

/** More entries than this in one stage, and those that need no look fold away. */
export const FOLD_OVER = 8;
/** How many stay in sight then, at least. */
const KEPT = 5;

/**
 * Of many entries, those to show and those behind a fold. What needs a look is always shown,
 * and the order of the file is kept.
 */
export function folded(all: readonly Entry[]): { readonly shown: readonly Entry[]; readonly rest: readonly Entry[] } {
  if (all.length <= FOLD_OVER) {
    return { shown: all, rest: [] };
  }
  const urgent = all.filter((entry) => needsLook(entryState(entry)));
  let room = Math.max(0, KEPT - urgent.length);
  const shown = all.filter((entry) => urgent.includes(entry) || room-- > 0);
  return { shown, rest: all.filter((entry) => !shown.includes(entry)) };
}

/** The jobs of a run that wait for somebody to start them. */
export function waitingForClick(run: PipelineDetail | undefined): JobRun[] {
  return (run?.stages ?? []).flatMap((stage) => stage.jobs.filter((job) => job.state === 'manual'));
}

/** What a run is doing: how many of its jobs are over, and which are at work. */
export function progress(run: PipelineDetail): { readonly done: number; readonly total: number; readonly atWork: readonly string[] } {
  const jobs = run.stages.flatMap((stage) => stage.jobs);
  const over = (state: RunState): boolean => state === 'success' || state === 'failed' || state === 'canceled' || state === 'skipped';
  return { done: jobs.filter((job) => over(job.state)).length, total: jobs.length, atWork: jobs.filter((job) => job.state === 'running').map((job) => job.name) };
}

/**
 * A stage in a few words: what is going on in it, or how it ended. What needs a look comes
 * first, so `brief` keeps that alone and says of how many jobs it is true: `1 of 3 running`.
 */
export function stageWords(stage: StageView, brief = false): string {
  const { counts, total } = stage;
  if (total === 0) {
    return '';
  }
  const said: string[] = [];
  const say = (state: RunState, words: string): void => {
    const amount = counts[state] ?? 0;
    if (amount > 0) {
      said.push(amount === total && total > 1 ? `all ${total} ${words}` : total === 1 ? words : `${amount} ${words}`);
    }
  };
  say('failed', 'failed');
  say('running', 'running');
  say('pending', 'waiting for a runner');
  say('manual', 'to start by hand');
  say('success', 'passed');
  say('canceled', 'canceled');
  say('skipped', 'skipped');
  const waits = (counts.created ?? 0) + (counts.waiting ?? 0);
  if (waits > 0) {
    said.push(total === 1 ? 'not started' : `${waits} not started`);
  }
  return brief && said.length > 1 ? (said[0] ?? '').replace(/^(\d+) /, `$1 of ${total} `) : said.join(', ');
}

/** How many copies of a group are in which state: `2 passed, 1 failed`. */
export function groupWords(jobs: readonly JobRow[]): string {
  const states = jobs.flatMap((job) => (job.ran === undefined ? [] : [job.ran.state]));
  const words: readonly (readonly [RunState, string])[] = [['failed', 'failed'], ['running', 'running'], ['manual', 'to start'], ['pending', 'waiting'], ['success', 'passed'], ['canceled', 'canceled'], ['skipped', 'skipped'], ['created', 'not started'], ['waiting', 'waiting']];
  const said = words.flatMap(([state, word]) => {
    const amount = states.filter((one) => one === state).length;
    return amount === 0 ? [] : [`${amount} ${word}`];
  });
  return said.length === 0 ? plural(jobs.length, 'job') : said.join(', ');
}

/**
 * What is said under a job beyond the word for its state. A job that waits for a press or for
 * a runner says so in that word already, so it is not said a second time.
 */
export function whyWords(ran: JobRun | undefined): string | undefined {
  if (ran === undefined || ran.state === 'manual' || ran.state === 'pending') {
    return undefined;
  }
  return ran.state === 'failed' ? ran.failure : ran.why;
}

/** An included file that could not be read: said once under the stages, and not above them. */
const UNREAD = 'include-not-read';

/**
 * What the file has to say, in the one line that stands under the stages: how many included
 * files could not be read, or how many things of which weight. `open` says whether it has to
 * be read at once, which a note does not.
 */
export function findingsWords(findings: readonly Finding[]): { readonly words: string; readonly open: boolean; readonly worst: Finding['severity'] } | undefined {
  // The same words at several places are one thing, as they are one row.
  const texts = (which: (finding: Finding) => boolean): number => new Set(findings.filter(which).map((finding) => finding.text)).size;
  const errors = texts((finding) => finding.severity === 'error');
  const warnings = texts((finding) => finding.severity === 'warning');
  const unread = texts((finding) => finding.severity === 'note' && finding.id === UNREAD);
  const notes = texts((finding) => finding.severity === 'note' && finding.id !== UNREAD);
  if (errors + warnings + unread + notes === 0) {
    return undefined;
  }
  const worst = errors > 0 ? 'error' : warnings > 0 ? 'warning' : 'note';
  if (errors + warnings + notes === 0) {
    return { words: `${plural(unread, 'included file')} could not be read`, open: false, worst };
  }
  // In the words the workbench has for what weighs how much.
  const weights: readonly (readonly [number, string])[] = [[errors, 'will fail'], [warnings, 'worth a look'], [notes + unread, 'good to know']];
  const said = weights.filter(([amount]) => amount > 0).map(([amount, words], index) => `${index === 0 ? plural(amount, 'thing') : amount} ${words}`);
  return { words: `${said.join(', ')} in the file`, open: errors + warnings > 0, worst };
}
