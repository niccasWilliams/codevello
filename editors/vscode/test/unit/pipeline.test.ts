// The pipeline part without a page: when it asks again, what becomes of a run that appears,
// how jobs are laid out, and how a log becomes rows and pieces.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { keyLines, lastLine, logRows, logText, MAX_SHOWN_LINES, mergeLog, pieces } from '../../src/shared/logView';
import { copyName, findingsWords, folded, FOLD_OVER, groupWords, progress, sharedName, stageViews, stageWords, together, waitingForClick, whyWords, type Entry } from '../../src/shared/pipelineView';
import { arrived, follows, type Heard, lookedWords, Looker, LONGEST_MS, nextLook, RUN_PACE, RUNS_PACE, sourceWords, startFacts, type Timers } from '../../src/shared/pipelineWatch';
import type { Finding, JobLog, JobRun, PipelineDetail, PipelineRun, RunState, WrittenJob, WrittenPipeline } from '../../src/shared/workbench';
import { jobLog, pipelineDetail, pipelineRuns } from '../../src/shared/workbenchRead';
import { StandIn } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

/** Time that moves only when told to, and what is planned in it. */
class Clock implements Timers {
  at = 0;
  private next = 1;
  private readonly planned = new Map<number, { readonly act: () => void; readonly due: number }>();

  set(act: () => void, ms: number): unknown {
    this.planned.set(this.next, { act, due: this.at + ms });
    return this.next++;
  }

  clear(timer: unknown): void {
    this.planned.delete(timer as number);
  }

  now(): number {
    return this.at;
  }

  get waiting(): number {
    return this.planned.size;
  }

  /** Lets `ms` pass, and what falls due in it happen, each with time for its answer to come. */
  async pass(ms: number): Promise<void> {
    const end = this.at + ms;
    for (;;) {
      const due = [...this.planned].filter(([, plan]) => plan.due <= end).sort((a, b) => a[1].due - b[1].due)[0];
      if (due === undefined) {
        break;
      }
      this.planned.delete(due[0]);
      this.at = due[1].due;
      due[1].act();
      await turn();
    }
    this.at = end;
  }
}

const turn = async (): Promise<void> => {
  for (let index = 0; index < 5; index += 1) {
    await Promise.resolve();
  }
};

function run(id: number, more: Partial<PipelineRun> = {}): PipelineRun {
  return { id, state: 'success', ref: 'dev', tag: false, commit: 'abc1234', created: '2031-03-04T08:00:00Z', url: '', ...more };
}

function ran(id: number, name: string, state: RunState, more: Partial<JobRun> = {}): JobRun {
  return { id, name, state, allowFailure: false, artifacts: [], url: '', ...more };
}

function writes(name: string): WrittenJob {
  return { name, needs: [], artifacts: [], when: [], tags: [] };
}

function file(stages: Readonly<Record<string, readonly string[]>>): WrittenPipeline {
  return { stages: Object.entries(stages).map(([name, jobs]) => ({ name, jobs: jobs.map(writes) })), findings: [], incomplete: false };
}

function detail(stages: Readonly<Record<string, readonly JobRun[]>>): PipelineDetail {
  return { ...run(1, { state: 'running' }), stages: Object.entries(stages).map(([name, jobs]) => ({ name, jobs })), downstream: [] };
}

test('how long until the next look: by what was heard, longer after every failure', () => {
  assert.equal(nextLook(RUNS_PACE, 'live', 0), 15_000);
  assert.equal(nextLook(RUNS_PACE, 'calm', 0), 30_000, 'nothing runs: asked more seldom');
  assert.equal(nextLook(RUN_PACE, 'live', 0), 5_000);
  assert.equal(nextLook(RUN_PACE, 'calm', 0), undefined, 'a run that is over is not asked for again');
  assert.equal(nextLook(RUNS_PACE, 'off', 3), undefined);
  assert.equal(nextLook(RUNS_PACE, { failed: true }, 1), 60_000);
  assert.equal(nextLook(RUNS_PACE, { failed: true }, 2), 120_000);
  assert.equal(nextLook(RUNS_PACE, { failed: true }, 30), LONGEST_MS, 'and never longer than this');
  assert.equal(nextLook(RUN_PACE, { failed: true, retryAfter: 90 }, 1), 91_000, 'a server that asks for a pause gets it');
});

test('a looker asks at the pace of what it hears, backs off, and asks nothing unwatched', async () => {
  const clock = new Clock();
  const heard: Heard[] = ['live', 'live', 'calm', { failed: true }, { failed: true, retryAfter: 200 }, 'live'];
  let asked = 0;
  const looker = new Looker(RUNS_PACE, () => Promise.resolve(heard[asked++] ?? 'calm'), clock);
  assert.equal(clock.waiting, 0, 'nothing is asked before somebody watches');
  looker.watch();
  await clock.pass(0);
  assert.equal(asked, 1);
  assert.equal(looker.looked, 0);
  await clock.pass(14_999);
  assert.equal(asked, 1);
  await clock.pass(1);
  assert.equal(asked, 2, 'something runs: every 15 s');
  await clock.pass(15_000);
  assert.equal(asked, 3);
  await clock.pass(29_999);
  assert.equal(asked, 3, 'nothing runs: every 30 s');
  await clock.pass(1);
  assert.equal(asked, 4);
  assert.equal(looker.failing, 1);
  assert.equal(looker.due, clock.at + 60_000, 'a failure doubles the wait');
  await clock.pass(60_000);
  assert.equal(asked, 5);
  assert.equal(looker.failing, 2);
  await clock.pass(200_999);
  assert.equal(asked, 5, 'the pause the server asked for is kept');
  await clock.pass(1);
  assert.equal(asked, 6);
  assert.equal(looker.failing, 0, 'an answer ends the backing off');

  looker.unwatch();
  assert.equal(clock.waiting, 0);
  await clock.pass(10 * 60_000);
  assert.equal(asked, 6, 'nobody watches: nothing is asked');
  looker.again();
  await clock.pass(60_000);
  assert.equal(asked, 6, 'and asking for a look changes nothing about that');
  looker.watch();
  await clock.pass(0);
  assert.equal(asked, 7, 'watched again, it looks at once');
});

test('a looker never asks twice at once, and looks again after an answer if somebody wanted to', async () => {
  const clock = new Clock();
  let asked = 0;
  let answer: (heard: Heard) => void = () => undefined;
  const looker = new Looker(RUN_PACE, () => new Promise<Heard>((done) => ((asked += 1), (answer = done))), clock);
  looker.watch();
  await clock.pass(0);
  assert.equal(asked, 1);
  looker.again();
  looker.again();
  await clock.pass(60_000);
  assert.equal(asked, 1, 'the first question is still open');
  answer('calm');
  await turn();
  await clock.pass(0);
  assert.equal(asked, 2, 'what was wanted meanwhile is asked once');
  answer('calm');
  await turn();
  await clock.pass(60_000);
  assert.equal(asked, 2, 'a run at rest is left alone');
  // A look that fails by throwing counts as a failure, and does not stop the looking.
  const failing = new Looker(RUNS_PACE, () => Promise.reject(new Error('gone')), clock);
  failing.watch();
  await clock.pass(0);
  assert.equal(failing.failing, 1);
  assert.equal(failing.due, clock.at + 60_000);
  failing.again();
  assert.equal(failing.failing, 0, 'somebody who asks is answered at once, not after the wait');
  failing.unwatch();
});

test('a run that appears is noticed, and followed only by somebody who reads nothing else', () => {
  const known = [run(12), run(11), run(9)];
  assert.deepEqual(arrived(undefined, known), [], 'the first list has no news');
  assert.deepEqual(arrived(known, known), []);
  assert.deepEqual(arrived(known, [run(14), run(13), ...known]).map((one) => one.id), [14, 13]);
  assert.deepEqual(arrived(known, [run(12), run(10)]), [], 'an older run that shows up is no news');

  assert.equal(follows(12, known, false), true, 'at the newest run with nothing open: move on');
  assert.equal(follows(12, known, true), false, 'a job is open: stay');
  assert.equal(follows(11, known, false), false, 'an older run was chosen: stay');
  assert.equal(follows(undefined, [], false), true);
});

test('who started a run, how and when, and when the server was asked', () => {
  const now = Date.parse('2031-03-04T08:05:00Z');
  assert.deepEqual(startFacts(run(1, { by: 'Sam Example', source: 'web' }), now), ['Sam Example', 'started by hand', '5 min ago']);
  assert.deepEqual(startFacts(run(1), now), ['5 min ago'], 'what is not known is left out');
  assert.equal(sourceWords('merge_request_event'), 'merge request');
  assert.equal(sourceWords('security_orchestration_policy'), 'security orchestration policy', 'a source nobody knows is said as it is');
  assert.equal(lookedWords(undefined, now), '');
  assert.equal(lookedWords(now - 4_000, now), 'Looked just now');
  assert.equal(lookedWords(now - 27_000, now), 'Looked 20 s ago');
  assert.equal(lookedWords(now - 190_000, now), 'Looked 3 min ago');
});

test('jobs that one entry became are known by the name they share', () => {
  assert.equal(sharedName('unit 2/3'), 'unit');
  assert.equal(sharedName('build: [linux, arm64]'), 'build');
  assert.equal(sharedName('deploy [eu] 1/2'), 'deploy');
  assert.equal(sharedName('plan:prod'), undefined);
  assert.equal(sharedName('test 2'), undefined, 'a number alone is part of a name');
  assert.equal(copyName('unit 2/3'), '2/3');
  assert.equal(copyName('build: [linux, arm64]'), 'linux, arm64');
  assert.equal(copyName('lint'), 'lint');
});

test('the jobs of a run are laid into the stages of the file', () => {
  const written = file({ build: ['compile'], test: ['unit', 'browser', 'nightly'], deploy: ['ship'] });
  const stages = stageViews(written, detail({ build: [ran(1, 'compile', 'success')], test: [ran(2, 'unit 1/2', 'failed'), ran(3, 'unit 2/2', 'success'), ran(4, 'browser', 'manual'), ran(5, 'sast', 'running')], extra: [ran(6, 'report', 'created')] }));
  assert.deepEqual(stages.map((stage) => stage.name), ['build', 'test', 'deploy', 'extra'], 'a stage only the run has comes last');
  const test = stages[1];
  assert.deepEqual(test?.entries.map((entry) => (entry.kind === 'group' ? `${entry.name} x${entry.jobs.length}` : entry.job.name)), ['unit x2', 'browser', 'sast']);
  const group = test?.entries[0];
  assert.equal(group?.kind === 'group' && group.written?.name, 'unit', 'the copies belong to the entry of the file');
  assert.equal(test?.entries[2]?.kind === 'job' && test.entries[2].job.written, undefined, 'a job only the run has');
  assert.deepEqual(test?.absent.map((job) => job.name), ['nightly'], 'a job of the file that is not in this run');
  assert.equal(test?.state, 'failed');
  assert.deepEqual([test?.total, test?.counts.failed, test?.counts.manual], [4, 1, 1]);
  assert.equal(stages[2]?.state, undefined, 'a stage that did not run has no state');
  assert.deepEqual(stages[2]?.absent.map((job) => job.name), ['ship']);

  // Without a run, the file alone.
  const alone = stageViews(written, undefined);
  assert.deepEqual(alone[1]?.entries.map((entry) => entry.kind === 'job' && entry.job.name), ['unit', 'browser', 'nightly']);
  assert.deepEqual(alone[1]?.absent, []);
  // One copy alone is no group.
  const single = stageViews(file({ test: ['unit'] }), detail({ test: [ran(2, 'unit 1/1', 'success')] }));
  assert.equal(single[0]?.entries[0]?.kind, 'job');
});

test('what a stage and a group say in words, and which state speaks for several jobs', () => {
  assert.equal(together([ran(1, 'a', 'success'), ran(2, 'b', 'running')]), 'running');
  assert.equal(together([ran(1, 'a', 'success'), ran(2, 'b', 'failed', { allowFailure: true })]), 'success', 'a failure that is allowed stops nothing');
  assert.equal(together([]), undefined);
  const [stage] = stageViews(file({ test: [] }), detail({ test: [ran(1, 'a', 'failed'), ran(2, 'b', 'running'), ran(3, 'c', 'manual')] }));
  assert.ok(stage);
  assert.equal(stageWords(stage), '1 failed, 1 running, 1 to start by hand');
  assert.equal(stageWords(stage, true), '1 of 3 failed', 'in brief, what needs a look most');
  const [passed] = stageViews(file({ test: [] }), detail({ test: [ran(1, 'a', 'success'), ran(2, 'b', 'success')] }));
  assert.ok(passed);
  assert.equal(stageWords(passed, true), 'all 2 passed');
  const [one] = stageViews(file({ test: [] }), detail({ test: [ran(1, 'a', 'created')] }));
  assert.ok(one);
  assert.equal(stageWords(one), 'not started');
  assert.equal(groupWords([{ name: 'a', ran: ran(1, 'a', 'failed') }, { name: 'b', ran: ran(2, 'b', 'success') }, { name: 'c', ran: ran(3, 'c', 'success') }]), '1 failed, 2 passed');
  const going = detail({ build: [ran(1, 'compile', 'success')], test: [ran(2, 'unit', 'running'), ran(3, 'browser', 'manual'), ran(4, 'late', 'skipped')] });
  assert.deepEqual(progress(going), { done: 2, total: 4, atWork: ['unit'] });
  assert.deepEqual(waitingForClick(going).map((job) => job.name), ['browser']);
  assert.deepEqual(waitingForClick(undefined), []);
});

test('what a job says under its name is not what the word for its state says already', () => {
  const job = (state: RunState, more: Partial<JobRun> = {}): JobRun => ({ id: 1, name: 'job', state, allowFailure: false, artifacts: [], url: '', ...more });
  assert.equal(whyWords(undefined), undefined);
  // "Waits for a click" and "Waiting for a runner" are the words of the state itself.
  assert.equal(whyWords(job('manual', { why: 'Waits for somebody to start it.' })), undefined);
  assert.equal(whyWords(job('pending', { why: 'Waits for a runner.' })), undefined);
  assert.equal(whyWords(job('created', { why: 'Waits for the stage test.' })), 'Waits for the stage test.');
  assert.equal(whyWords(job('skipped', { why: 'Skipped after a failure before it: unit.' })), 'Skipped after a failure before it: unit.');
  assert.equal(whyWords(job('failed', { failure: 'The job ran into its time limit.', why: 'never said' })), 'The job ran into its time limit.');
  assert.equal(whyWords(job('success')), undefined);
});

test('what the file has to say is one line under the stages, open only where something is wrong', () => {
  const finding = (id: string, severity: Finding['severity'], text: string): Finding => ({ id, severity, text });
  assert.equal(findingsWords([]), undefined);
  // The same include at two places is one file that could not be read.
  const unread = [finding('include-not-read', 'note', 'No local copy of `a`.'), finding('include-not-read', 'note', 'No local copy of `a`.'), finding('include-not-read', 'note', 'No local copy of `b`.')];
  assert.deepEqual(findingsWords(unread), { words: '2 included files could not be read', open: false, worst: 'note' });
  assert.deepEqual(findingsWords(unread.slice(0, 2)), { words: '1 included file could not be read', open: false, worst: 'note' });
  assert.deepEqual(findingsWords([finding('moving-version', 'note', 'It moves.')]), { words: '1 thing good to know in the file', open: false, worst: 'note' });
  assert.deepEqual(findingsWords([...unread, finding('image-not-reachable', 'error', 'Cannot be pulled.')]), { words: '1 thing will fail, 2 good to know in the file', open: true, worst: 'error' });
  assert.deepEqual(findingsWords([finding('include-not-found', 'warning', 'No such file.'), finding('include-not-found', 'warning', 'No other file.')]), { words: '2 things worth a look in the file', open: true, worst: 'warning' });
});

test('of many jobs, those that need a look stay in sight', () => {
  const entry = (name: string, state: RunState): Entry => ({ kind: 'job', job: { name, ran: ran(1, name, state) } });
  const few = Array.from({ length: FOLD_OVER }, (_, index) => entry(`job-${index}`, 'success'));
  assert.equal(folded(few).rest.length, 0, 'up to this many, all are shown');
  const many = [...Array.from({ length: 10 }, (_, index) => entry(`ok-${index}`, 'success')), entry('broken', 'failed'), entry('by-hand', 'manual')];
  const { shown, rest } = folded(many);
  const names = (entries: readonly Entry[]): string[] => entries.map((one) => (one.kind === 'job' ? one.job.name : one.name));
  assert.deepEqual(names(shown), ['ok-0', 'ok-1', 'ok-2', 'broken', 'by-hand'], 'in the order of the file');
  assert.equal(rest.length, 7);
  // What needs a look is never folded away, however much of it there is.
  const all = Array.from({ length: 12 }, (_, index) => entry(`bad-${index}`, 'failed'));
  assert.equal(folded(all).rest.length, 0);
});

function log(more: Partial<JobLog> = {}): JobLog {
  return { job: 7, totalLines: 100, complete: true, sections: [], ...more };
}

test('lines that come later join those in sight, and the newer line counts', () => {
  const shown = log({ complete: false, totalLines: 12, sections: [{ title: 'The end of the log', reason: 'end', firstLine: 10, lines: ['ten', 'eleven', 'twel'], marks: [{}, {}, {}] }], steps: [{ name: 'step_script', title: 'The script', firstLine: 1, lines: 12 }] });
  assert.equal(lastLine(shown), 12);
  const more = log({ complete: false, totalLines: 14, sections: [{ title: 'Lines 12 to 14', reason: 'asked', firstLine: 12, lines: ['twelve', 'thirteen', 'fourteen'], marks: [{}, { kind: 'error' }, {}] }], steps: [{ name: 'step_script', title: 'The script', firstLine: 1, lines: 14 }] });
  const merged = mergeLog(shown, more);
  assert.equal(merged.totalLines, 14);
  assert.equal(merged.steps?.[0]?.lines, 14, 'the steps are as the newer answer has them');
  assert.deepEqual(merged.sections.map((section) => [section.firstLine, section.lines.join(' ')]), [[10, 'ten eleven'], [12, 'twelve thirteen fourteen']]);
  assert.equal(merged.sections[1]?.marks?.[1]?.kind, 'error');
  assert.equal(lastLine(merged), 14);
  // What was said about the whole log stays when some lines of it arrive.
  const diagnosed = log({ diagnosis: { text: 'It broke.', line: 3 }, sections: [{ title: 'The first failure', reason: 'error', firstLine: 3, lines: ['broke'] }] });
  assert.equal(mergeLog(diagnosed, log({ sections: [{ title: 'Lines 1 to 2', reason: 'asked', firstLine: 1, lines: ['a', 'b'] }] })).diagnosis?.line, 3);
  // A log that goes on for long is not kept as a whole: its end counts.
  const long = mergeLog(log({ totalLines: 4000 }), log({ totalLines: 4000, sections: [{ title: '', reason: 'asked', firstLine: 1, lines: Array.from({ length: 4000 }, (_, index) => `line ${index + 1}`) }] }));
  assert.equal(long.sections.reduce((sum, section) => sum + section.lines.length, 0), MAX_SHOWN_LINES);
  assert.equal(lastLine(long), 4000);
  assert.equal(long.sections[0]?.firstLine, 1001);
});

test('a log becomes steps that fold, lines, and what is left out between them', () => {
  const failed = log({
    totalLines: 30,
    sections: [
      { title: 'The first failure', reason: 'error', firstLine: 14, lines: ['not ok', 'expected 3'], marks: [{ kind: 'error' }, {}] },
      { title: 'The end of the log', reason: 'end', firstLine: 29, lines: ['Cleaning up', 'ERROR: Job failed'] },
    ],
    steps: [
      { name: 'get_sources', title: 'Getting the sources', firstLine: 1, lines: 9, seconds: 4 },
      { name: 'step_script', title: 'The script', firstLine: 10, lines: 19, seconds: 80 },
      { name: 'cleanup', title: 'Cleaning up', firstLine: 29, lines: 1, seconds: 1 },
    ],
    diagnosis: { text: 'A test failed.', line: 14 },
  });
  const rows = logRows(failed);
  const said = rows.map((row) => (row.kind === 'step' ? `${row.step.name}${row.open ? ' open' : ''}${row.failed ? ' failed' : ''}` : row.kind === 'gap' ? `gap ${row.from}-${row.to}${row.below ? ' below' : ''}` : row.kind === 'line' ? `line ${row.number}${row.cause ? ' cause' : ''}` : `title ${row.text}`));
  assert.deepEqual(said, ['get_sources', 'step_script open failed', 'gap 10-13 below', 'line 14 cause', 'line 15', 'gap 16-28', 'cleanup open', 'line 29', 'line 30']);
  // What the user folded or opened counts more than what would be open by itself.
  const chosen = logRows(failed, new Map([['step_script', false], ['get_sources', true]])).map((row) => (row.kind === 'step' ? `${row.step.name}${row.open ? ' open' : ''}` : row.kind === 'gap' ? `gap ${row.from}-${row.to}` : row.kind));
  assert.deepEqual(chosen.slice(0, 4), ['get_sources open', 'gap 1-9', 'step_script', 'cleanup open']);
  // Without steps, as an older program answers: the sections under their titles.
  const plain = logRows(log({ totalLines: 20, sections: [{ title: 'The first failure', reason: 'error', firstLine: 5, lines: ['a', 'b'] }] })).map((row) => row.kind);
  assert.deepEqual(plain, ['gap', 'title', 'line', 'line', 'gap']);
  // What was looked for stands by itself, without steps and gaps.
  const found = logRows(log({ found: 2, steps: failed.steps ?? [], sections: [{ title: '', reason: 'found', firstLine: 4, lines: ['here'] }, { title: '', reason: 'found', firstLine: 90, lines: ['and here'] }] }));
  assert.deepEqual(found.map((row) => (row.kind === 'line' ? row.number : row.kind)), [4, 90]);

  assert.deepEqual(keyLines(failed).map((line) => line.number), [14, 15], 'the cause first, with what follows it');
  assert.deepEqual(keyLines(log({ sections: [{ title: 'x', reason: 'end', firstLine: 1, lines: ['fine'] }] })), [], 'no error, nothing to read first');
  assert.equal(logText(failed), 'not ok\nexpected 3\n\u2026\nCleaning up\nERROR: Job failed');
});

test('a line falls into pieces by its colours and by what was looked for, and stays the line', () => {
  const text = 'ERROR: Job failed: exit code 1';
  const runs = [{ from: 0, to: 6, fg: 9, bold: true }, { from: 7, to: 30, fg: [200, 10, 10] as const }];
  const plain = pieces(text, runs);
  assert.deepEqual(plain.map((piece) => [piece.text, piece.run?.fg ?? null, piece.hit]), [['ERROR:', 9, false], [' ', null, false], ['Job failed: exit code 1', [200, 10, 10], false]]);
  const looked = pieces(text, runs, 'job FAILED');
  assert.deepEqual(looked.filter((piece) => piece.hit).map((piece) => piece.text), ['Job failed'], 'whatever its case');
  assert.equal(looked.map((piece) => piece.text).join(''), text);
  assert.equal(looked.find((piece) => piece.hit)?.run?.fg !== undefined, true, 'what was found keeps its colour');
  // A run that reaches past the line, as after a line was shortened, is cut to it.
  assert.equal(pieces('short', [{ from: 2, to: 99, fg: 1 }]).map((piece) => piece.text).join(''), 'short');
  assert.deepEqual(pieces('', [], 'x'), []);
  assert.deepEqual(pieces('aaa', [], 'a').map((piece) => piece.hit), [true, true, true]);
});

test('what the program says about colours is read strictly, and anything else is left out', () => {
  const read = jobLog({
    job: 7,
    totalLines: 3,
    complete: true,
    sections: [
      { title: 'End', reason: 'end', firstLine: 1, lines: ['red text', 'plain'], marks: [{ kind: 'error', runs: [{ from: 0, to: 3, fg: 1, bold: true }, { from: 4, to: 8, fg: [1, 2, 3], bg: 300 }, { from: 2, to: 5, fg: 2 }, { from: 6, to: 99, fg: 2 }, { from: 'a', to: 2 }] }, { kind: 'shout' }] },
      { title: 'Found', reason: 'found', firstLine: 9, lines: ['one'], marks: [{}, {}] },
    ],
    steps: [{ name: 'step_script', title: 'The script', firstLine: 1, lines: 3, seconds: 12 }, { name: 'broken', firstLine: 'x' }],
    found: 4,
  });
  const marks = read.sections[0]?.marks;
  assert.equal(marks?.[0]?.kind, 'error');
  assert.deepEqual(marks?.[0]?.runs, [{ from: 0, to: 3, fg: 1, bold: true }, { from: 4, to: 8, fg: [1, 2, 3] }], 'a run that overlaps, leaves the line or names no colour of a terminal is dropped');
  assert.equal(marks?.[1]?.kind, undefined, 'a kind nobody knows is none');
  assert.equal(read.sections[1]?.marks, undefined, 'marks that do not fit the lines are not used');
  assert.equal(read.sections[1]?.reason, 'found');
  assert.deepEqual(read.steps?.map((step) => step.name), ['step_script']);
  assert.equal(read.found, 4);
  // An escape sequence that came through anyway is text, and nothing else: no reader here makes markup of it.
  const raw = jobLog({ job: 1, totalLines: 1, complete: true, sections: [{ title: '', reason: 'end', firstLine: 1, lines: ['\u001b[31m<b>red</b>'] }] });
  assert.equal(pieces(raw.sections[0]?.lines[0] ?? '').map((piece) => piece.text).join(''), '\u001b[31m<b>red</b>');

  const detailed = pipelineDetail({ id: 5, state: 'running', ref: 'dev', tag: false, commit: 'abc', created: '2031-03-04T08:00:00Z', url: '', source: 'web', by: 'Sam Example', cannotRun: 'Your role is Reporter.', stages: [{ name: 'test', jobs: [{ id: 1, name: 'unit', state: 'running', allowFailure: false, artifacts: [], url: '', started: '2031-03-04T08:01:00Z', why: 7 }, { id: 2, name: 'late', state: 'created', allowFailure: false, artifacts: [], url: '', why: 'Waits for the stage build.' }] }], downstream: [] });
  assert.deepEqual([detailed?.by, detailed?.source, detailed?.cannotRun], ['Sam Example', 'web', 'Your role is Reporter.']);
  assert.deepEqual(detailed?.stages[0]?.jobs.map((job) => [job.started ?? null, job.why ?? null]), [['2031-03-04T08:01:00Z', null], [null, 'Waits for the stage build.']]);
  assert.equal(pipelineRuns([{ id: 5, state: 'running', ref: 'dev', tag: false, commit: 'abc', created: '2031-03-04T08:00:00Z', url: '', source: 'schedule' }])[0]?.source, 'schedule');
});

test('the stand-in answers as the program does: a new run, why a job waits, a log with colours', async () => {
  const program = new StandIn();
  const before = pipelineRuns(await program.call('gitlab/pipelines', { cwd: CWD, limit: 20 }));
  program.set({ newRun: true });
  const after = pipelineRuns(await program.call('gitlab/pipelines', { cwd: CWD, limit: 20 }));
  const [fresh] = arrived(before, after);
  assert.equal(fresh?.ref, 'dev');
  const started = pipelineDetail(await program.call('gitlab/pipeline', { cwd: CWD, id: fresh?.id ?? 0 }));
  assert.deepEqual([started?.by, started?.source], ['Sam Example', 'web']);

  const first = pipelineDetail(await program.call('gitlab/pipeline', { cwd: CWD, id: 8124 }));
  assert.ok(first);
  const jobs = first.stages.flatMap((stage) => stage.jobs);
  assert.equal(jobs.find((job) => job.name === 'browser')?.why, 'Waits for somebody to start it.');
  assert.equal(jobs.find((job) => job.name === 'build-image')?.why, 'Waits for the stage test.');
  assert.ok(jobs.find((job) => job.name === 'unit')?.started);
  assert.equal(first.cannotRun, undefined);
  assert.deepEqual(waitingForClick(first).map((job) => job.name), ['browser', 'apply:prod']);

  // A log that is still written grows from look to look.
  const live = jobLog(await program.call('gitlab/log', { cwd: CWD, job: 9103 }));
  assert.equal(live.complete, false);
  const more = jobLog(await program.call('gitlab/log', { cwd: CWD, job: 9103, from: lastLine(live), lines: 500 }));
  assert.ok(more.totalLines > live.totalLines);
  assert.ok(lastLine(mergeLog(live, more)) > lastLine(live));

  program.set({ looks: 2, parallel: 3, role: 'reporter' });
  const failed = pipelineDetail(await program.call('gitlab/pipeline', { cwd: CWD, id: 8124 }));
  assert.ok(failed);
  assert.match(failed.cannotRun ?? '', /Reporter/);
  const test = stageViews(file({ test: ['unit', 'contract', 'browser'] }), failed).find((stage) => stage.name === 'test');
  assert.deepEqual(test?.entries.map((entry) => (entry.kind === 'group' ? `${entry.name} x${entry.jobs.length}` : entry.job.name)), ['unit x3', 'contract', 'browser']);
  const whole = jobLog(await program.call('gitlab/log', { cwd: CWD, job: 9103 }));
  assert.equal(whole.complete, true);
  assert.ok(whole.steps?.some((step) => step.name === 'step_script' && step.seconds !== undefined));
  assert.ok(whole.sections.every((section) => section.marks?.length === section.lines.length));
  assert.equal(keyLines(whole)[0]?.number, whole.diagnosis?.line);
  const found = jobLog(await program.call('gitlab/log', { cwd: CWD, job: 9103, find: 'FAIL' }));
  assert.equal(found.found, 3);
  assert.ok(found.sections.every((section) => section.reason === 'found' && /fail/i.test(section.lines[0] ?? '')));
  // What a reporter may not do is said in the preview as well, so that it cannot be run.
  const preview = (await program.call('actions/preview', { cwd: CWD, kind: 'gitlab.runManualJob', job: 9105 })) as { preview: { blocked: string | null } };
  assert.match(preview.preview.blocked ?? '', /Reporter/);
});
