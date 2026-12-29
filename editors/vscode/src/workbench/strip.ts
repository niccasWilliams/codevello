// The repository in a few facts, for the strip above the chat: where the branch stands, how
// its last pipeline went, and the one thing that is sensible to do next. Three questions to
// the program, each of which may go unanswered without the others being lost.

import type { NextStep } from '../shared/workbench';
import { failureOf, type Failure, type Strip } from '../shared/workbenchMessages';
import { gitStatus, overview, pipelineRuns } from '../shared/workbenchRead';
import { isLive } from '../shared/workbenchWords';
import { isRecord } from '../shared/read';
import type { Program } from './desk';

export interface StripAnswer {
  readonly strip: Strip;
  /** The step behind the button, to be shown as a change before anything happens. */
  readonly next?: NextStep;
  /** A pipeline runs, so it is worth looking again soon. */
  readonly live: boolean;
}

function why(error: unknown): Failure {
  const fields = isRecord(error) ? error : {};
  return failureOf({
    message: error instanceof Error ? error.message : String(error),
    code: fields['code'],
    data: fields['data'],
    closed: (error instanceof Error && error.name === 'ConnectionClosed') || fields['closed'] === true,
  });
}

const EMPTY: Readonly<Record<'unsupported' | 'no_repository' | 'stopped', string>> = {
  unsupported: 'This version of the codevello program does not show repositories yet.',
  no_repository: 'This folder is not a Git repository.',
  stopped: 'Starting Codevello\u2026',
};

export async function readStrip(program: Program, cwd: string, name: string, roots: readonly string[] = []): Promise<StripAnswer> {
  const ask = (method: string, params: Record<string, unknown> = {}): Promise<unknown> => program.call(method, { ...params, cwd });
  let status: ReturnType<typeof gitStatus>;
  try {
    status = gitStatus(await ask('git/status'));
  } catch (error) {
    const failure = why(error);
    const reason = failure.reason === 'unsupported' || failure.reason === 'no_repository' ? failure.reason : failure.reason === 'stopped' ? 'starting' : 'other';
    const text = failure.reason === 'unsupported' || failure.reason === 'no_repository' || failure.reason === 'stopped' ? EMPTY[failure.reason] : failure.message;
    return { strip: { name, empty: { text, reason }, stages: [], problems: 0 }, live: false };
  }
  const [about, runs] = await Promise.all([
    ask('repo/overview', roots.length > 0 ? { roots } : {}).then(overview, () => undefined),
    ask('gitlab/pipelines', { ...(status.branch === undefined ? {} : { ref: status.branch }), limit: 1 }).then(
      (answer) => pipelineRuns(answer),
      (error: unknown) => why(error),
    ),
  ]);
  const last = Array.isArray(runs) ? runs[0] : undefined;
  const pipeline: Strip['pipeline'] = Array.isArray(runs)
    ? last === undefined
      ? { state: 'none' }
      : { state: last.state, ref: last.ref }
    : runs.reason === 'signed_out'
      ? { state: 'signedOut' }
      : runs.reason === 'offline'
        ? { state: 'offline' }
        : undefined;
  const next = status.next[0];
  return {
    strip: {
      name: about?.name === undefined || about.name === '' ? name : about.name,
      ...(status.branch === undefined ? {} : { branch: status.branch }),
      ...(status.base === undefined ? {} : { base: { name: status.base.name, ahead: status.base.ahead, behind: status.base.behind } }),
      stages: status.stages.map((stage) => ({ branch: stage.branch, state: stage.state })),
      ...(pipeline === undefined ? {} : { pipeline }),
      ...(about?.version === undefined ? {} : { version: about.version }),
      problems: about?.findings.filter((finding) => finding.severity !== 'note').length ?? 0,
      ...(next === undefined ? {} : { next: { label: next.label, why: next.why === '' ? next.text : next.why } }),
    },
    ...(next === undefined ? {} : { next }),
    live: last !== undefined && isLive(last.state),
  };
}
