// The pipeline: its stages and jobs as the file says, and in the same picture how a run of
// it went, so that one sees how the one becomes the other. A failed job opens what matters of
// its log beside it. While a run is going on and the tab is in sight, it is asked again every
// few seconds; otherwise never.

import type { JobLog, JobRun, PipelineDetail, PipelineRun, WrittenJob, WrittenPipeline } from '../../shared/workbench';
import type { Failure, Intent } from '../../shared/workbenchMessages';
import { jobLog, pipelineDetail, pipelineRuns, writtenPipeline } from '../../shared/workbenchRead';
import { isLive, plural, RUN_WORDS, seconds, since } from '../../shared/workbenchWords';
import { button, exact, h, icon, worded, set } from '../../webview/dom';
import { openMenu } from '../../webview/menu';
import { status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { PlanPanel } from './planned';
import { Drawn, findings, nothing, type Part, partHead, placeLink, reading, runState, type Shell, tag, unread } from './shell';

/** How often a run that is going on is asked for again. */
const LIVE_MS = 5_000;
/** Lines asked for at once when more of a log is wanted. */
const MORE_LINES = 40;

/** Whether the name of a job or stage sounds like it plans with Terraform. A hint for where to offer the plan, nothing more. */
export function soundsLikePlan(name: string): boolean {
  return /(^|[^a-z])(plan|terraform|tofu|opentofu)([^a-z]|$)/i.test(name);
}

interface Shown {
  readonly written: WrittenPipeline;
  /** Why the runs are not known, where they are not. */
  readonly runsFailure?: Failure;
  readonly runs: readonly PipelineRun[];
}

export class PipelinePart implements Part {
  readonly element = h('div', { class: 'part pipeline-part' });
  private shown: Shown | undefined;
  private run: PipelineDetail | undefined;
  private runId: number | undefined;
  private openJob: number | undefined;
  private log: JobLog | undefined;
  private logFailure: Failure | undefined;
  private visible = false;
  private old = true;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private seq = 0;
  private readonly drawn = new Drawn();
  private readonly slot = h('div', { class: 'change-slot' });
  private readonly board = h('div', { class: 'pipe-board' });
  private readonly bar = h('div', { class: 'pipe-bar' });
  private readonly side = h('aside', { class: 'pipe-log', 'aria-live': 'polite' });

  private readonly asks = new Asks();
  /** What Terraform would change, as the jobs of the run in sight planned it. */
  private readonly plan: PlanPanel;
  /** Whether this repository has Terraform, so that its plan is offered even where no job is named after it. */
  private hasTerraform = false;

  constructor(private readonly shell: Shell) {
    this.plan = new PlanPanel(shell, {
      closed: () => this.draw(),
      onMap: (plan) => this.shell.go('map', { kind: 'overlay', of: this.plan.of ?? { job: plan.job.id } }),
    });
  }

  intent(intent: Intent): void {
    if (intent.kind === 'change') {
      return this.shell.change(intent.request, this.slot, () => this.poll(0));
    }
    if (intent.kind !== 'plan') {
      return;
    }
    const of = intent.of;
    if ('pipeline' in of && this.shown?.runs.some((run) => run.id === of.pipeline) === true && this.runId !== of.pipeline) {
      this.runId = of.pipeline;
      this.run = undefined;
      this.openJob = undefined;
      this.log = undefined;
      this.draw();
      this.poll(0);
    }
    void this.plan.load(of);
  }

  show(): void {
    this.visible = true;
    // A log that was still being read when the part was left is asked for again. Whether one
    // is being read is seen before the part itself asks anything.
    const log = this.openJob !== undefined && this.log === undefined && this.logFailure === undefined && this.asks.size === 0 ? this.openJob : undefined;
    if (this.shown === undefined || this.old) {
      void this.load();
    } else {
      this.poll(0);
    }
    if (log !== undefined) {
      this.readLog(log);
    }
    const again = this.planAgain;
    if (again !== undefined) {
      this.planAgain = undefined;
      void this.plan.load(again, false);
    }
  }

  hide(): void {
    this.visible = false;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.leave();
    // A plan that was still being read is asked for again when the part is shown.
    const of = this.plan.of;
    this.planAgain = of !== undefined && this.plan.leave() ? of : undefined;
  }

  private planAgain: PlanPanel['of'];

  /** Nobody looks any more: what is still asked is called off, and asked again when shown. */
  private leave(): void {
    if (this.asks.size > 0) {
      this.seq += 1;
      this.old = true;
      this.asks.drop();
    }
  }

  stale(): void {
    this.old = true;
    if (this.visible) {
      void this.load();
    }
  }

  private head(): HTMLElement {
    return partHead('Pipeline', 'The stages and jobs as the file says, and how the last run of them went.');
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.old = false;
    if (this.shown === undefined) {
      set(this.element, this.head(), reading('the pipeline'));
    }
    let written: WrittenPipeline;
    try {
      written = writtenPipeline(await this.asks.read('repo/pipeline'));
    } catch (error) {
      if (calledOff(error)) {
        // Called off, by leaving or by the editor: nothing is said, and it is asked again when shown.
        this.old = true;
      } else if (seq === this.seq) {
        this.shown = undefined;
        this.drawn.forget();
        set(this.element, this.head(), unread(this.shell, failureOf(error), () => void this.load(), 'pipelines'));
      }
      return;
    }
    // The file is shown whatever the server says: the run is an addition to it.
    let runs: readonly PipelineRun[] = [];
    let runsFailure: Failure | undefined;
    try {
      runs = pipelineRuns(await this.asks.read('gitlab/pipelines', { limit: 20 }));
    } catch (error) {
      if (calledOff(error)) {
        this.old = true;
      } else {
        runsFailure = failureOf(error);
      }
    }
    if (seq !== this.seq) {
      return;
    }
    // The same file and the same runs again: every job and button stays the one it was.
    if (this.drawn.changed(written, runs, runsFailure, this.shell.gitlab())) {
      this.shown = { written, runs, ...(runsFailure === undefined ? {} : { runsFailure }) };
      if (this.runId === undefined || !runs.some((run) => run.id === this.runId)) {
        this.runId = runs[0]?.id;
        this.run = undefined;
      }
      this.frameIn();
    }
    this.poll(0);
  }

  /** Asks for the run in sight, now or after a while; again later only while it can still change. */
  private poll(after: number): void {
    clearTimeout(this.timer);
    this.timer = undefined;
    const id = this.runId;
    if (!this.visible || id === undefined) {
      return;
    }
    this.timer = setTimeout(() => {
      this.timer = undefined;
      this.asks.read('gitlab/pipeline', { id }).then(
        (answer) => {
          const detail = pipelineDetail(answer);
          if (detail === undefined || this.runId !== id) {
            return;
          }
          // A run that is asked about every few seconds mostly says what it said before.
          if (this.run === undefined || JSON.stringify(this.run) !== JSON.stringify(detail)) {
            this.run = detail;
            this.draw();
          }
          if (isLive(detail.state) && this.visible) {
            this.poll(LIVE_MS);
          }
        },
        (error: unknown) => {
          if (this.runId === id && this.shown !== undefined && !calledOff(error)) {
            this.shown = { ...this.shown, runsFailure: failureOf(error) };
            this.draw();
          }
        },
      );
    }, after);
  }

  private frameIn(): void {
    const shown = this.shown;
    if (shown === undefined) {
      return;
    }
    set(this.element, this.head(), this.bar, findings(this.shell, shown.written.findings), this.slot, this.plan.element, h('div', { class: 'pipe-body' }, this.board, this.side));
    this.draw();
    if (!this.hasTerraform) {
      void this.shell.terraform().then(
        (terraform) => {
          if (terraform.modules.length > 0 && !this.hasTerraform) {
            this.hasTerraform = true;
            this.drawBar();
          }
        },
        () => undefined,
      );
    }
  }

  private pick(anchor: HTMLElement): void {
    const runs = this.shown?.runs ?? [];
    openMenu({
      label: 'Runs',
      anchor,
      groups: [{ name: 'Last runs', entries: runs.map((run) => ({ value: String(run.id), name: `#${run.id} \u00b7 ${run.ref}`, description: run.title ?? '', meta: `${RUN_WORDS[run.state]} \u00b7 ${since(run.created, Date.now())}` })) }],
      ...(this.runId === undefined ? {} : { current: String(this.runId) }),
      onPick: (value) => {
        this.runId = Number(value);
        this.run = undefined;
        this.openJob = undefined;
        this.log = undefined;
        // The plan in sight was of another run.
        this.plan.close();
        this.draw();
        this.poll(0);
      },
    });
  }

  private drawBar(): void {
    const shown = this.shown;
    if (shown === undefined) {
      return;
    }
    const failure = shown.runsFailure;
    const entry = shown.written.entry;
    const file = entry !== undefined && h('span', { class: 'pipe-file' }, icon('file'), placeLink(this.shell, entry, entry.path.split(/[\\/]/).pop() ?? ''));
    if (failure !== undefined) {
      const words: Readonly<Partial<Record<Failure['reason'], string>>> = {
        signed_out: 'Sign in to GitLab to see how it ran, live.',
        offline: 'The server cannot be reached, so runs are not shown. The file is.',
        unsupported: 'Runs need a newer codevello program. The file is shown as it is.',
        forbidden: 'The token may not read pipelines.',
      };
      set(this.bar, 
        file,
        h('span', { class: 'pipe-why' }, status(failure.reason === 'offline' || failure.reason === 'forbidden' ? 'warn' : 'info', words[failure.reason] ?? failure.message)),
        (failure.reason === 'signed_out' || failure.reason === 'forbidden') && button('Sign In', { class: 'secondary small' }, () => this.shell.signIn()),
        failure.reason === 'offline' && button('Try Again', { class: 'secondary small' }, () => void this.load()),
      );
      return;
    }
    const summary = shown.runs.find((candidate) => candidate.id === this.runId);
    const run = this.run ?? summary;
    if (run === undefined) {
      set(this.bar, file, h('span', { class: 'muted' }, shown.written.stages.length === 0 ? '' : 'No pipeline has run for this project yet.'));
      return;
    }
    const live = isLive(run.state);
    const chooser = button(`Run #${run.id}, choose another`, { class: 'picker pipe-run', 'aria-haspopup': 'listbox' }, (event) => this.pick(event.currentTarget as HTMLElement), h('span', { class: 'picker-label' }, `#${run.id} \u00b7 ${run.ref}`), icon('down'));
    set(this.bar, 
      file,
      chooser,
      runState(run.state),
      h('span', { class: 'muted pipe-when' }, [run.seconds === undefined ? '' : seconds(run.seconds), since(run.created, Date.now())].filter((part) => part !== '').join(' \u00b7 ')),
      live && h('span', { class: 'pipe-live', title: `Asked again every ${LIVE_MS / 1000} seconds while it runs and this tab is in sight` }, h('span', { class: 'pulse' }), 'Live'),
      h('span', { class: 'spacer' }),
      this.plans() && button('What Terraform would change, as this run planned it', { class: 'secondary small with-icon pipe-plan', 'aria-expanded': String(this.plan.of !== undefined) }, () => (this.plan.of === undefined ? void this.plan.load({ pipeline: run.id }) : (this.plan.close(), this.drawBar())), icon('layers'), 'What Would Change?'),
      live && button('Cancel Pipeline\u2026', { class: 'quiet small' }, () => this.shell.change({ kind: 'gitlab.cancelPipeline', pipeline: run.id }, this.slot, () => this.poll(0))),
      run.url !== '' && button('Open in GitLab', { class: 'link with-icon' }, () => this.shell.openUrl(run.url), 'Open in GitLab', icon('external')),
    );
  }

  /** Whether to offer what Terraform would change: the repository has Terraform, or a job sounds like a plan. */
  private plans(): boolean {
    const names = [...(this.shown?.written.stages ?? []).flatMap((stage) => [stage.name, ...stage.jobs.map((job) => job.name)]), ...(this.run?.stages ?? []).flatMap((stage) => [stage.name, ...stage.jobs.map((job) => job.name)])];
    return this.hasTerraform || names.some(soundsLikePlan);
  }

  /** One job: on the left what the file says about it, on the right how it went. */
  private job(written: WrittenJob | undefined, ran: JobRun | undefined, hasRun: boolean): HTMLElement {
    const name = written?.name ?? ran?.name ?? '';
    const place = written?.place;
    const open = ran !== undefined && ran.id === this.openJob;
    const facts = written === undefined ? [] : [written.when.join(', '), written.needs.length > 0 ? `after ${written.needs.join(', ')}` : '', written.environment === undefined ? '' : `deploys to ${written.environment}`].filter((part) => part !== '');
    const state =
      ran !== undefined
        ? runState(ran.state, ran.state === 'failed' && ran.allowFailure ? 'Failed, allowed' : RUN_WORDS[ran.state])
        : hasRun && h('span', { class: 'run-state none' }, icon('minus'), h('span', {}, 'Not in this run'));
    const card = h(
      'li',
      { class: `job${ran === undefined ? '' : ` ${ran.state}`}${open ? ' open' : ''}${written === undefined ? ' unwritten' : ''}` },
      h(
        'div',
        { class: 'job-top' },
        place !== undefined ? placeLink(this.shell, place, name) : h('span', { class: 'job-name' }, exact(name)),
        state,
      ),
      h(
        'div',
        { class: 'job-facts' },
        facts.length > 0 && h('span', {}, facts.join(' \u00b7 ')),
        written?.from !== undefined && h('span', { class: 'job-from' }, icon('blocks'), exact(written.from)),
        written === undefined && h('span', {}, 'Not written in this repository: it comes with the run.'),
        ran?.seconds !== undefined && h('span', { class: 'job-time' }, seconds(ran.seconds)),
      ),
    );
    if (ran !== undefined) {
      const ways = h('div', { class: 'job-ways' });
      if (ran.state === 'failed') {
        ways.append(button(open ? 'Hide the log' : 'Why did it fail?', { class: 'link', 'aria-expanded': String(open) }, () => this.toggleLog(ran.id)));
        ways.append(button('Run Again\u2026', { class: 'link' }, () => this.shell.change({ kind: 'gitlab.retryJob', job: ran.id }, this.slot, () => this.poll(0))));
      } else if (ran.state === 'manual') {
        ways.append(button('Start\u2026', { class: 'link' }, () => this.shell.change({ kind: 'gitlab.runManualJob', job: ran.id }, this.slot, () => this.poll(0))));
      } else if (ran.state === 'success' || ran.state === 'canceled') {
        ways.append(button(open ? 'Hide the log' : 'Log', { class: 'link', 'aria-expanded': String(open) }, () => this.toggleLog(ran.id)));
      }
      if (soundsLikePlan(name) && !/apply|destroy/i.test(name) && (ran.state === 'success' || ran.state === 'failed')) {
        ways.append(button(`What would ${name} change?`, { class: 'link' }, () => void this.plan.load({ job: ran.id }), 'What would change?'));
      }
      if (ways.childElementCount > 0) {
        card.append(ways);
      }
    }
    return card;
  }

  private draw(): void {
    const shown = this.shown;
    if (shown === undefined) {
      return;
    }
    this.drawBar();
    const run = shown.runsFailure === undefined ? this.run : undefined;
    const ranIn = new Map((run?.stages ?? []).map((stage) => [stage.name, stage.jobs]));
    const names = [...shown.written.stages.map((stage) => stage.name), ...(run?.stages ?? []).map((stage) => stage.name).filter((name) => !shown.written.stages.some((stage) => stage.name === name))];
    if (names.length === 0) {
      set(this.board, nothing('stages', 'This repository has no pipeline yet.', h('p', { class: 'muted' }, 'A file called ', h('code', {}, '.gitlab-ci.yml'), ' in the folder of the project starts one. Ask Codevello in the chat to write a first version.')));
      this.side.hidden = true;
      return;
    }
    set(this.board, 
      ...names.map((name, index) => {
        const written = shown.written.stages.find((stage) => stage.name === name)?.jobs ?? [];
        const ran = ranIn.get(name) ?? [];
        const extra = ran.filter((job) => !written.some((candidate) => candidate.name === job.name));
        const passed = ran.filter((job) => job.state === 'success').length;
        return h(
          'section',
          { class: 'pipe-stage', 'aria-label': `Stage ${name}` },
          h('header', {}, h('span', { class: 'pipe-step' }, String(index + 1)), h('h3', {}, exact(name)), run !== undefined && ran.length > 0 && h('span', { class: 'muted' }, `${passed} of ${ran.length} passed`)),
          h('ul', {}, ...written.map((job) => this.job(job, ran.find((candidate) => candidate.name === job.name), run !== undefined)), ...extra.map((job) => this.job(undefined, job, true))),
          written.length + extra.length === 0 && h('p', { class: 'muted pipe-none' }, shown.written.incomplete ? 'No job known here: they may come from a file that could not be read.' : 'No job in this stage.'),
        );
      }),
    );
    if (shown.written.incomplete) {
      this.board.append(h('p', { class: 'muted pipe-more' }, 'An included file could not be read, so there may be more jobs than these.'));
    }
    this.drawLog();
  }

  private toggleLog(job: number): void {
    if (this.openJob === job) {
      this.openJob = undefined;
      this.log = undefined;
      return this.draw();
    }
    this.openJob = job;
    this.log = undefined;
    this.logFailure = undefined;
    this.draw();
    this.readLog(job);
  }

  private readLog(job: number): void {
    this.asks.read('gitlab/log', { job }).then(
      (answer) => {
        if (this.openJob === job) {
          this.log = jobLog(answer);
          this.drawLog();
        }
      },
      (error: unknown) => {
        // Called off because the part was left: it is asked again when the part comes back.
        if (this.openJob === job && !calledOff(error)) {
          this.logFailure = failureOf(error);
          this.drawLog();
        }
      },
    );
  }

  /** Asks for lines between the parts that are shown, and puts them where they belong. */
  private more(job: number, from: number, lines: number, at: HTMLButtonElement): void {
    at.disabled = true;
    at.classList.add('busy');
    this.asks.read('gitlab/log', { job, from, lines }).then(
      (answer) => {
        const log = this.log;
        if (log === undefined || this.openJob !== job) {
          return;
        }
        const sections = [...log.sections, ...jobLog(answer).sections].sort((a, b) => a.firstLine - b.firstLine);
        this.log = { ...log, sections };
        this.drawLog();
      },
      (error: unknown) => {
        at.disabled = false;
        at.classList.remove('busy');
        if (!calledOff(error)) {
          at.textContent = 'Could not read these lines. Try again';
        }
      },
    );
  }

  private drawLog(): void {
    const job = this.run?.stages.flatMap((stage) => stage.jobs).find((candidate) => candidate.id === this.openJob);
    this.side.hidden = job === undefined;
    if (job === undefined) {
      this.side.replaceChildren();
      return;
    }
    const close = button('Close the log', { class: 'icon-btn' }, () => this.toggleLog(job.id), icon('cross'));
    const head = h('header', { class: 'log-head' }, h('h3', {}, exact(job.name)), runState(job.state), close);
    const log = this.log;
    if (this.logFailure !== undefined) {
      set(this.side, head, unread(this.shell, this.logFailure, () => {
        this.openJob = undefined;
        this.toggleLog(job.id);
      }, 'logs'));
      return;
    }
    if (log === undefined) {
      set(this.side, head, reading('the log'));
      return;
    }
    const diagnosis = log.diagnosis;
    const parts: HTMLElement[] = [];
    let next = 1;
    const gap = (from: number, to: number): void => {
      if (to < from) {
        return;
      }
      const lines = Math.min(MORE_LINES, to - from + 1);
      // The lines nearest to what is shown below come first: that is where the cause sits.
      const first = to - lines + 1;
      const ask = button(`Show lines ${first} to ${to}`, { class: 'link log-more' }, () => this.more(job.id, first, lines, ask));
      parts.push(h('div', { class: 'log-gap' }, h('span', { class: 'muted' }, `${plural(to - from + 1, 'line')} left out`), ask));
    };
    for (const section of log.sections) {
      gap(next, section.firstLine - 1);
      const body = h('ol', { class: 'log-lines' });
      section.lines.forEach((line, index) => {
        const number = section.firstLine + index;
        const marked = diagnosis?.line === number;
        body.append(h('li', { class: marked ? 'marked' : '', ...(marked ? { 'aria-current': 'true' } : {}) }, h('span', { class: 'log-no' }, String(number)), h('span', { class: 'log-text' }, exact(line))));
      });
      const reason = section.reason === 'error' && tag('where it failed', 'cross', 'err');
      parts.push(h('section', { class: `log-section ${section.reason}` }, h('h4', {}, exact(section.title), reason), body));
      next = Math.max(next, section.firstLine + section.lines.length);
    }
    gap(next, log.totalLines);
    const text = log.sections.map((section) => section.lines.join('\n')).join('\n\u2026\n');
    set(this.side, 
      head,
      diagnosis !== undefined &&
        h('div', { class: 'log-diagnosis' }, icon('bolt'), h('div', {}, h('strong', {}, 'Most likely: '), ...worded(diagnosis.text), ' ', button(`Line ${diagnosis.line}`, { class: 'link' }, () => this.side.querySelector('.marked')?.scrollIntoView({ block: 'center' })))),
      h(
        'div',
        { class: 'form-actions log-ways' },
        button('Ask Codevello', { class: 'secondary with-icon' }, () => this.shell.askChat(`The job \`${job.name}\` of pipeline #${this.run?.id ?? ''} on \`${this.run?.ref ?? ''}\` failed.${diagnosis === undefined ? '' : ` It looks like this: ${diagnosis.text}`}`, text, `Failed job ${job.name}`), icon('chat'), 'Ask Codevello'),
        job.state === 'failed' && button('Run Again\u2026', { class: 'quiet' }, () => this.shell.change({ kind: 'gitlab.retryJob', job: job.id }, this.slot, () => this.poll(0))),
        job.url !== '' && button('Open in GitLab', { class: 'link with-icon' }, () => this.shell.openUrl(job.url), 'Open in GitLab', icon('external')),
      ),
      h('div', { class: 'log-body', tabindex: '0', role: 'group', 'aria-label': `Log of ${job.name}, ${plural(log.totalLines, 'line')}` }, ...parts),
      !log.complete && h('p', { class: 'muted' }, 'The job is still writing its log.'),
      job.runner !== undefined && h('p', { class: 'muted log-foot' }, `Ran on ${job.runner}`),
    );
  }
}
