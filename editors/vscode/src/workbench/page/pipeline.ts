// The pipeline: its stages and jobs as the file says, and in the same picture how a run of
// it went, so that one sees how the one becomes the other. A press on a job opens it beside
// the stages: what it waits for, its log, and what can be done with it.
//
// While the tab is in sight the server is asked again by itself: every few seconds for a run
// that goes on, more seldom for the list of runs, which is where a new one shows. A run that
// appears takes nobody away from what they read. Hidden, the part asks nothing.

import type { JobRun, PipelineDetail, PipelineRun, WrittenJob, WrittenPipeline } from '../../shared/workbench';
import type { Failure, Intent } from '../../shared/workbenchMessages';
import { copyName, type Entry, findingsWords, folded, groupWords, type JobRow, needsLook, progress, stageViews, type StageView, stageWords, together, waitingForClick, whyWords } from '../../shared/pipelineView';
import { arrived, follows, type Heard, lookedWords, Looker, RUN_PACE, RUNS_PACE, startFacts } from '../../shared/pipelineWatch';
import { pipelineDetail, pipelineRuns, writtenPipeline } from '../../shared/workbenchRead';
import { isLive, plural, RUN_WORDS, seconds, since } from '../../shared/workbenchWords';
import { button, exact, h, icon, set, whenReleased, worded } from '../../webview/dom';
import { openMenu } from '../../webview/menu';
import { status } from '../../webview/parts';
import { Asks, calledOff, failureOf } from './host';
import { LogPanel } from './jobLog';
import { PlanPanel } from './planned';
import { Drawn, findings, nothing, type Part, placeLink, reading, runSign, runState, type Shell, unread } from './shell';

/** How often what is said in words about time is said anew: "2 min ago", "Looked 20 s ago". */
const CLOCK_MS = 5_000;
/** Runs asked for at once: enough to see a new one, and to choose among the last. */
const RUNS = 20;

/** Whether the name of a job or stage sounds like it plans with Terraform. A hint for where to offer the plan, nothing more. */
export function soundsLikePlan(name: string): boolean {
  return /(^|[^a-z])(plan|terraform|tofu|opentofu)([^a-z]|$)/i.test(name);
}

interface Shown {
  readonly written: WrittenPipeline;
  /** Why the runs are not known, where they are not. */
  readonly runsFailure?: Failure;
  /** `undefined` until the server was asked once. */
  readonly runs?: readonly PipelineRun[];
}

/** The job that is open beside the stages. By name, because a job that is run again is a new one. */
interface Open {
  readonly stage: string;
  readonly name: string;
}

/** A failure that goes away by itself, so that what is known stays in sight meanwhile. */
function passes(failure: Failure): boolean {
  return failure.reason === 'offline' || failure.reason === 'rate_limited' || failure.reason === 'other' || failure.reason === 'stopped' || failure.reason === 'too_slow';
}

function heardOf(error: unknown): Heard {
  const failure = failureOf(error);
  if (calledOff(error)) {
    return 'off';
  }
  // What only the user can change is not asked for again and again.
  return passes(failure) ? { failed: true, ...(failure.retryAfter === undefined ? {} : { retryAfter: failure.retryAfter }) } : 'off';
}

export class PipelinePart implements Part {
  readonly element = h('div', { class: 'part pipeline-part' });
  private shown: Shown | undefined;
  private run: PipelineDetail | undefined;
  private runId: number | undefined;
  /** The run in sight could not be asked for. */
  private runFailure: Failure | undefined;
  /** A run that appeared while something else was read. */
  private news: PipelineRun | undefined;
  private open: Open | undefined;
  private visible = false;
  private old = true;
  private seq = 0;
  private clock: ReturnType<typeof setInterval> | undefined;
  /** What says a time in words, said anew now and then: by the piece of the part it stands in. */
  private readonly clocks = new Map<string, (() => void)[]>();
  /** What each piece was drawn from, so that an answer that says nothing new draws nothing. */
  private readonly headDrawn = new Drawn();
  private readonly notesDrawn = new Drawn();
  private readonly boardDrawn = new Drawn();
  private readonly sideDrawn = new Drawn();
  private readonly moreDrawn = new Drawn();
  /** Groups and folds the user opened or closed, by stage and name. */
  private readonly folds = new Map<string, boolean>();
  private readonly slot = h('div', { class: 'change-slot' });
  private readonly jobSlot = h('div', { class: 'change-slot' });
  private readonly head = h('div', { class: 'pl-head' });
  private readonly notes = h('div', { class: 'pl-notes' });
  private readonly board = h('div', { class: 'pl-board' });
  /** What the file has to say, under the stages: they come first. */
  private readonly more = h('div', { class: 'pl-more' });
  private readonly side = h('aside', { class: 'pl-side', tabindex: '-1' });
  private readonly sideHead = h('div', { class: 'pl-side-top' });
  /** What can be done with the job and what the file says of it: out of the way while a change is shown. */
  private readonly sideRest = h('div', { class: 'pl-side-top pl-side-rest' });

  private readonly asks = new Asks();
  private readonly log: LogPanel;
  private logOf: number | undefined;
  private readonly runsLook = new Looker(RUNS_PACE, () => this.lookAtRuns());
  private readonly runLook = new Looker(RUN_PACE, () => this.lookAtRun());
  /** What Terraform would change, as the jobs of the run in sight planned it. */
  private readonly plan: PlanPanel;
  /** Whether this repository has Terraform, so that its plan is offered even where no job is named after it. */
  private hasTerraform = false;
  private planAgain: PlanPanel['of'];

  constructor(private readonly shell: Shell) {
    this.log = new LogPanel(shell, this.asks, () => this.runLook.again());
    this.plan = new PlanPanel(shell, {
      closed: () => this.draw(),
      onMap: (plan) => this.shell.go('map', { kind: 'overlay', of: this.plan.of ?? { job: plan.job.id } }),
    });
    this.side.hidden = true;
    set(this.side, this.sideHead, this.jobSlot, this.sideRest, this.log.element);
    // A window that is covered or minimised shows nothing, so nothing is asked for it.
    document.addEventListener('visibilitychange', () => (this.visible ? this.watch() : undefined));
  }

  intent(intent: Intent): void {
    if (intent.kind === 'change') {
      return this.shell.change(intent.request, this.slot, () => this.changed());
    }
    if (intent.kind !== 'plan') {
      return;
    }
    const of = intent.of;
    if ('pipeline' in of && this.shown?.runs?.some((run) => run.id === of.pipeline) === true && this.runId !== of.pipeline) {
      this.choose(of.pipeline, false);
    }
    void this.plan.load(of);
  }

  show(): void {
    this.visible = true;
    if (this.shown === undefined || this.old) {
      void this.load();
    } else {
      this.watch();
    }
    const again = this.planAgain;
    if (again !== undefined) {
      this.planAgain = undefined;
      void this.plan.load(again, false);
    }
  }

  hide(): void {
    this.visible = false;
    this.watch();
    // Nobody looks any more: what is still asked is called off, and asked again when shown.
    if (this.asks.size > 0) {
      this.seq += 1;
      this.old = true;
      this.asks.drop();
    }
    // A plan that was still being read is asked for again when the part is shown.
    const of = this.plan.of;
    this.planAgain = of !== undefined && this.plan.leave() ? of : undefined;
  }

  stale(): void {
    this.old = true;
    if (this.visible) {
      void this.load();
    }
  }

  /** Looks while the part is in sight in a window that is, and stops when it is not. */
  private watch(): void {
    const seen = this.visible && document.visibilityState !== 'hidden' && this.shown !== undefined;
    clearInterval(this.clock);
    this.clock = undefined;
    if (!seen) {
      this.runsLook.unwatch();
      this.runLook.unwatch();
      this.log.unwatch();
      return;
    }
    this.clock = setInterval(() => this.clocks.forEach((says) => says.forEach((say) => say())), CLOCK_MS);
    this.runsLook.watch();
    if (this.runId !== undefined) {
      this.runLook.watch();
    }
    this.log.watch();
  }

  /** Something was changed on the server, or somebody asked: looks now. */
  private changed(): void {
    this.runsLook.again();
    this.runLook.again();
  }

  /** The name of the part for a screen reader. The tab says it to the eye, and the room is for the run. */
  private title(): HTMLElement {
    return h('h2', { class: 'visually-hidden' }, 'Pipeline');
  }

  private async load(): Promise<void> {
    const seq = ++this.seq;
    this.old = false;
    if (this.shown === undefined) {
      set(this.element, this.title(), reading('the pipeline'));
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
        [this.headDrawn, this.notesDrawn, this.boardDrawn, this.sideDrawn, this.moreDrawn].forEach((drawn) => drawn.forget());
        this.watch();
        set(this.element, this.title(), unread(this.shell, failureOf(error), () => void this.load(), 'pipelines'));
      }
      return;
    }
    if (seq !== this.seq) {
      return;
    }
    // The file is shown whatever the server says: the run is an addition to it.
    const first = this.shown === undefined;
    this.shown = { ...this.shown, written };
    if (first) {
      this.frameIn();
    } else {
      whenReleased(() => this.draw());
    }
    this.watch();
    // Whatever made this stale may have changed the runs as well, such as a sign-in.
    this.changed();
  }

  /** Asks for the newest runs. One that was not there before is followed, or told. */
  private async lookAtRuns(): Promise<Heard> {
    const seq = this.seq;
    let runs: readonly PipelineRun[];
    try {
      runs = pipelineRuns(await this.asks.read('gitlab/pipelines', { limit: RUNS }));
    } catch (error) {
      const heard = heardOf(error);
      if (heard === 'off' && calledOff(error)) {
        this.old = true;
      } else if (seq === this.seq && this.shown !== undefined) {
        this.shown = { ...this.shown, runsFailure: failureOf(error) };
        whenReleased(() => this.draw());
      }
      return heard;
    }
    const shown = this.shown;
    if (seq !== this.seq || shown === undefined) {
      return 'off';
    }
    const fresh = arrived(shown.runs, runs)[0];
    const known = shown.runs ?? [];
    this.shown = { written: shown.written, runs };
    if (this.runId === undefined || !runs.some((run) => run.id === this.runId)) {
      this.choose(runs[0]?.id, false);
    } else if (fresh !== undefined && follows(this.runId, known, this.busy())) {
      this.choose(fresh.id, false);
    } else if (fresh !== undefined) {
      this.tell(fresh);
    }
    // The list says that the run in sight moves again, as after a job was started elsewhere.
    const mine = runs.find((run) => run.id === this.runId);
    if (mine !== undefined && this.run !== undefined && mine.state !== this.run.state) {
      this.runLook.again();
    }
    if (this.news !== undefined) {
      const now = runs.find((run) => run.id === this.news?.id);
      this.news = now === undefined ? undefined : { ...this.news, state: now.state };
    }
    whenReleased(() => this.draw());
    return runs.some((run) => isLive(run.state)) ? 'live' : 'calm';
  }

  /** Whether somebody is in the middle of something that a change of the run would take away. */
  private busy(): boolean {
    return this.open !== undefined || this.slot.childElementCount > 0 || this.plan.of !== undefined;
  }

  /** Says that a run has appeared, and asks who started it: a list does not say. */
  private tell(run: PipelineRun): void {
    this.news = run;
    this.asks.read('gitlab/pipeline', { id: run.id }).then(
      (answer) => {
        const detail = pipelineDetail(answer);
        if (detail !== undefined && this.news?.id === run.id) {
          this.news = { ...this.news, ...(detail.by === undefined ? {} : { by: detail.by }), ...(detail.source === undefined ? {} : { source: detail.source }) };
          whenReleased(() => this.drawNotes());
        }
      },
      () => undefined,
    );
  }

  /** Says a time in words now, and again now and then for as long as `piece` stays as drawn. */
  private tick(piece: string, say: () => void): void {
    say();
    this.clocks.get(piece)?.push(say);
  }

  /** Draws a piece anew, and gives the focus back to what had it. */
  private anew(piece: string, root: HTMLElement, draw: () => void): void {
    const focused = document.activeElement instanceof HTMLElement && root.contains(document.activeElement) ? document.activeElement.dataset['key'] : undefined;
    this.clocks.set(piece, []);
    draw();
    if (focused !== undefined) {
      [...root.querySelectorAll<HTMLElement>('[data-key]')].find((element) => element.dataset['key'] === focused)?.focus();
    }
  }

  /** Asks for the run in sight. */
  private async lookAtRun(): Promise<Heard> {
    const id = this.runId;
    if (id === undefined) {
      return 'off';
    }
    let detail: PipelineDetail | undefined;
    try {
      detail = pipelineDetail(await this.asks.read('gitlab/pipeline', { id }));
    } catch (error) {
      const heard = heardOf(error);
      if (this.runId === id && !calledOff(error)) {
        this.runFailure = failureOf(error);
        whenReleased(() => this.draw());
      }
      return heard;
    }
    if (detail === undefined || this.runId !== id) {
      return 'off';
    }
    const cleared = this.runFailure !== undefined;
    this.runFailure = undefined;
    // A run that is asked about every few seconds mostly says what it said before.
    if (cleared || this.run === undefined || JSON.stringify(this.run) !== JSON.stringify(detail)) {
      this.run = detail;
      whenReleased(() => this.draw());
    } else {
      this.drawLooked();
    }
    return isLive(detail.state) ? 'live' : 'calm';
  }

  /** Moves to another run. `byHand` says that somebody chose it, which closes what was open. */
  private choose(id: number | undefined, byHand: boolean): void {
    if (id === this.runId) {
      return;
    }
    this.runId = id;
    this.run = undefined;
    this.runFailure = undefined;
    if (this.news?.id === id) {
      this.news = undefined;
    }
    if (byHand) {
      this.open = undefined;
      // The plan in sight was of another run.
      this.plan.close();
    }
    this.jobSlot.replaceChildren();
    whenReleased(() => this.draw());
    if (id === undefined) {
      this.runLook.unwatch();
    } else {
      this.watch();
      this.runLook.again();
    }
  }

  private frameIn(): void {
    const shown = this.shown;
    if (shown === undefined) {
      return;
    }
    set(this.element, this.title(), this.head, this.notes, this.slot, this.plan.element, h('div', { class: 'pl-body' }, h('div', { class: 'pl-left' }, this.board, this.more), this.side));
    this.draw();
    if (!this.hasTerraform) {
      void this.shell.terraform().then(
        (terraform) => {
          if (terraform.modules.length > 0 && !this.hasTerraform) {
            this.hasTerraform = true;
            this.drawHead();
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
      onPick: (value) => this.choose(Number(value), true),
    });
  }

  /** The run in sight as the list knows it, until it was asked for itself. */
  private summary(): PipelineRun | undefined {
    return this.run ?? this.shown?.runs?.find((candidate) => candidate.id === this.runId);
  }

  /** When the server was asked last, and whether it is asked again by itself. */
  private drawLooked(): void {
    const at = this.head.querySelector('.pl-looked-words');
    if (at === null) {
      return;
    }
    const looked = Math.max(this.runLook.looked ?? 0, this.runsLook.looked ?? 0);
    const words = lookedWords(looked === 0 ? undefined : looked, Date.now());
    if (at.textContent !== words) {
      at.textContent = words;
    }
  }

  private drawHead(): void {
    const shown = this.shown;
    const failing = Math.max(this.runLook.failing, this.runsLook.failing) > 0;
    if (shown === undefined || !this.headDrawn.changed(shown.written.entry, shown.written.stages.length, shown.runsFailure, shown.runs === undefined, this.summary(), failing, this.plans(), this.plan.of)) {
      return;
    }
    this.anew('head', this.head, () => this.fillHead(shown, failing));
  }

  private fillHead(shown: Shown, failing: boolean): void {
    const entry = shown.written.entry;
    const file = entry !== undefined && h('span', { class: 'pl-file', title: 'The stages and jobs are shown as this file says, and beside them how a run of them goes.' }, icon('file'), placeLink(this.shell, entry, entry.path.split(/[\\/]/).pop() ?? ''));
    const failure = shown.runsFailure;
    if (failure !== undefined && !(passes(failure) && shown.runs !== undefined)) {
      const words: Readonly<Partial<Record<Failure['reason'], string>>> = {
        signed_out: 'Sign in to GitLab to see how it ran, live.',
        offline: 'The server cannot be reached, so runs are not shown. The file is.',
        unsupported: 'Runs need a newer codevello program. The file is shown as it is.',
        forbidden: 'The token may not read pipelines.',
      };
      set(
        this.head,
        h(
          'div',
          { class: 'pl-head-line pl-wraps' },
          file,
          h('span', { class: 'pl-why' }, status(failure.reason === 'offline' || failure.reason === 'forbidden' ? 'warn' : 'info', words[failure.reason] ?? failure.message)),
          (failure.reason === 'signed_out' || failure.reason === 'forbidden') && button('Sign In', { class: 'secondary small' }, () => this.shell.signIn()),
          passes(failure) && button('Try Again', { class: 'secondary small' }, () => this.changed()),
        ),
      );
      return;
    }
    const run = this.summary();
    if (run === undefined) {
      set(this.head, h('div', { class: 'pl-head-line pl-wraps' }, file, h('span', { class: 'muted' }, shown.runs === undefined ? '' : shown.written.stages.length === 0 ? '' : 'No pipeline has run for this project yet.')));
      return;
    }
    const live = isLive(run.state);
    const detail = this.run;
    const going = detail === undefined ? undefined : progress(detail);
    // How far it is, and at what it works: the second is said where there is room for it.
    const done = going === undefined || going.total === 0 ? '' : live ? `${going.done} of ${going.total} done` : plural(going.total, 'job');
    const atWork = going === undefined || !live || going.atWork.length === 0 ? '' : `, at work: ${going.atWork.slice(0, 3).join(', ')}${going.atWork.length > 3 ? ` and ${going.atWork.length - 3} more` : ''}`;
    const facts = h('span', { class: 'pl-facts' });
    const sayFacts = (): void => {
      const parts = [...startFacts(run, Date.now()), run.seconds === undefined ? '' : `took ${seconds(run.seconds)}`].filter((part) => part !== '');
      const words = parts.join(' \u00b7 ');
      if (facts.textContent !== words) {
        facts.textContent = words;
        facts.title = words;
      }
    };
    this.tick('head', sayFacts);
    const chooser = button(`Run #${run.id}, choose another`, { class: 'picker pl-run', 'aria-haspopup': 'listbox', 'data-key': 'run' }, (event) => this.pick(event.currentTarget as HTMLElement), h('span', { class: 'picker-label' }, `#${run.id} \u00b7 ${run.ref}`), icon('down'));
    // Two lines: which run and how it stands, then what it is of and what can be done with it.
    // With a job open they become one, and the room below is the log's.
    set(
      this.head,
      h(
        'div',
        { class: 'pl-head-line' },
        chooser,
        h('span', { class: 'pl-state' }, runState(run.state)),
        done !== '' && h('span', { class: 'pl-doing', title: `${done}${atWork}` }, done, atWork !== '' && h('span', { class: 'pl-at-work' }, atWork)),
        h(
          'span',
          { class: 'pl-looked' },
          live && !failing && h('span', { class: 'pl-live', title: 'Asked again every few seconds while it runs and this tab is in sight' }, h('span', { class: 'pl-pulse' }), 'Live'),
          h('span', { class: 'pl-looked-words muted' }),
          button('Look again now', { class: 'icon-btn', 'data-key': 'look' }, () => this.changed(), icon('refresh')),
        ),
      ),
      h(
        'div',
        { class: 'pl-head-line pl-sub' },
        run.title !== undefined && h('span', { class: 'pl-commit', title: run.title }, exact(run.title)),
        facts,
        file,
        h(
          'span',
          { class: 'pl-tools' },
          this.plans() && button('What Terraform would change, as this run planned it', { class: 'secondary small with-icon pl-plan', 'aria-expanded': String(this.plan.of !== undefined), 'data-key': 'plan' }, () => this.togglePlan(run.id), icon('layers'), 'What Would Change?'),
          live && detail?.cannotRun === undefined && button('Cancel Pipeline\u2026', { class: 'quiet small pl-cancel', 'data-key': 'cancel' }, () => this.shell.change({ kind: 'gitlab.cancelPipeline', pipeline: run.id }, this.slot, () => this.changed())),
          run.url !== '' && button('Open this pipeline in GitLab', { class: 'icon-btn pl-gitlab', 'data-key': 'gitlab' }, () => this.shell.openUrl(run.url), icon('external')),
        ),
      ),
    );
    this.tick('head', () => this.drawLooked());
  }

  /** Opens what Terraform would change in this run, or closes it, and says which on the button. */
  private togglePlan(pipeline: number): void {
    if (this.plan.of === undefined) {
      void this.plan.load({ pipeline });
    } else {
      this.plan.close();
    }
    this.drawHead();
  }

  /** Whether to offer what Terraform would change: the repository has Terraform, or a job sounds like a plan. */
  private plans(): boolean {
    const names = [...(this.shown?.written.stages ?? []).flatMap((stage) => [stage.name, ...stage.jobs.map((job) => job.name)]), ...(this.run?.stages ?? []).flatMap((stage) => [stage.name, ...stage.jobs.map((job) => job.name)])];
    return this.hasTerraform || names.some(soundsLikePlan);
  }

  /** What needs saying above the stages: a run that appeared, jobs that wait for somebody, a server that does not answer. */
  private drawNotes(): void {
    const shown = this.shown;
    if (shown === undefined) {
      return;
    }
    const failure = shown.runsFailure !== undefined && passes(shown.runsFailure) && shown.runs !== undefined ? shown.runsFailure : this.runFailure;
    const waiting = waitingForClick(this.run);
    const tokenLacks = this.shell.gitlab()?.features.some((feature) => feature.id === 'runJobs' && !feature.available) === true;
    if (this.notesDrawn.changed(this.news, failure, waiting, this.run?.cannotRun, this.run?.state, tokenLacks, this.open !== undefined)) {
      this.anew('notes', this.notes, () => this.fillNotes(failure, waiting, tokenLacks));
    }
  }

  private fillNotes(failure: Failure | undefined, waiting: readonly JobRun[], tokenLacks: boolean): void {
    const notes: HTMLElement[] = [];
    const news = this.news;
    if (news !== undefined) {
      const facts = h('span', { class: 'pl-news-facts muted' });
      const say = (): void => {
        const words = startFacts(news, Date.now()).join(' \u00b7 ');
        if (facts.textContent !== words) {
          facts.textContent = words;
        }
      };
      this.tick('notes', say);
      notes.push(
        h(
          'div',
          { class: 'pl-note pl-news', role: 'status' },
          icon('bolt'),
          h('span', { class: 'pl-note-text' }, h('strong', {}, `New pipeline #${news.id}`), ' on ', h('code', {}, exact(news.ref)), news.title !== undefined && h('span', { class: 'pl-news-title' }, exact(news.title))),
          runState(news.state),
          facts,
          h(
            'span',
            { class: 'pl-note-ways' },
            button('Show It', { class: 'primary small', 'data-key': 'news' }, () => this.choose(news.id, true)),
            button('Stay here and hide this', { class: 'icon-btn', 'data-key': 'news-hide' }, () => {
              this.news = undefined;
              this.drawNotes();
              this.head.querySelector<HTMLElement>('[data-key="run"]')?.focus();
            }, icon('cross')),
          ),
        ),
      );
    }
    if (failure !== undefined) {
      const wait = h('span', { class: 'muted' });
      const say = (): void => {
        const due = Math.min(this.runLook.due ?? Infinity, this.runsLook.due ?? Infinity);
        const left = Number.isFinite(due) ? Math.max(0, Math.round((due - Date.now()) / 1000)) : undefined;
        const words = left === undefined ? '' : left < 5 ? 'Trying again now.' : `Trying again in ${left < 90 ? `${Math.ceil(left / 5) * 5} s` : `${Math.round(left / 60)} min`}.`;
        if (wait.textContent !== words) {
          wait.textContent = words;
        }
      };
      this.tick('notes', say);
      notes.push(h('div', { class: 'pl-note pl-stale', role: 'status' }, icon('problem'), h('span', { class: 'pl-note-text' }, ...worded(failure.message), ' What is shown may be old. '), wait, h('span', { class: 'pl-note-ways' }, button('Try Now', { class: 'secondary small', 'data-key': 'try' }, () => this.changed()))));
    }
    const cannot = this.run?.cannotRun;
    // With a job open the room is the log's: every job that waits says so in its row, and the
    // open one says why it cannot be started.
    const reading = this.open !== undefined;
    if (waiting.length > 0 && !reading) {
      const stageOf = (job: JobRun): string => this.run?.stages.find((stage) => stage.jobs.includes(job))?.name ?? '';
      notes.push(
        h(
          'div',
          { class: `pl-note pl-waits${cannot === undefined ? '' : ' cannot'}`, id: 'pl-waits' },
          icon('play'),
          h('span', { class: 'pl-note-text' }, h('strong', {}, cannot === undefined ? `${plural(waiting.length, 'job waits', 'jobs wait')} for you` : `${plural(waiting.length, 'job waits', 'jobs wait')} to be started`), cannot === undefined ? ': started by hand, not by the pipeline.' : '. You cannot start them here: '),
          cannot !== undefined && h('span', { class: 'pl-cannot' }, ...worded(cannot)),
          h(
            'span',
            { class: 'pl-note-ways' },
            ...waiting.slice(0, 4).map((job) => button(cannot === undefined ? `Start ${job.name}\u2026` : `Show ${job.name}`, { class: 'secondary small with-icon', 'data-key': `wait:${job.id}` }, () => this.act({ stage: stageOf(job), name: job.name }, cannot === undefined ? { kind: 'gitlab.runManualJob', job: job.id } : undefined), cannot === undefined && icon('play'), job.name)),
            waiting.length > 4 && h('span', { class: 'muted' }, `and ${waiting.length - 4} more below`),
            cannot !== undefined && tokenLacks && button('Use Another Token', { class: 'secondary small', 'data-key': 'token' }, () => this.shell.signIn()),
          ),
        ),
      );
    }
    if (waiting.length === 0 && !reading && cannot !== undefined && this.run !== undefined && isLive(this.run.state)) {
      // Where the button to cancel would be, the reason it is not there.
      notes.push(
        h(
          'div',
          { class: 'pl-note pl-waits cannot' },
          icon('lock'),
          h('span', { class: 'pl-note-text' }, h('strong', {}, 'You can watch this pipeline'), ', and not cancel it or run its jobs again: '),
          h('span', { class: 'pl-cannot' }, ...worded(cannot)),
          tokenLacks && h('span', { class: 'pl-note-ways' }, button('Use Another Token', { class: 'secondary small', 'data-key': 'token' }, () => this.shell.signIn())),
        ),
      );
    }
    set(this.notes, ...notes);
    this.notes.hidden = notes.length === 0;
  }

  /** Opens a job beside the stages and, with `change`, shows there what starting it would do. */
  private act(open: Open, change?: { readonly kind: 'gitlab.runManualJob' | 'gitlab.retryJob'; readonly job: number }): void {
    const same = this.open?.stage === open.stage && this.open.name === open.name;
    if (same && change === undefined) {
      this.open = undefined;
    } else {
      this.open = open;
    }
    if (!same) {
      this.jobSlot.replaceChildren();
    }
    this.draw();
    if (this.open === undefined) {
      // Closed: the focus goes back to the row the job was opened from.
      const key = `job:${open.stage}/${open.name}`;
      [...this.board.querySelectorAll<HTMLElement>('[data-key]')].find((element) => element.dataset['key'] === key)?.focus();
      return;
    }
    if (change !== undefined) {
      // What it would do stands right under the name of the job, with the button that does it.
      this.side.scrollTop = 0;
      this.shell.change(change, this.jobSlot, () => this.changed());
      this.sideHead.scrollIntoView({ block: 'nearest' });
    } else {
      // The job stands after every stage in the page: the focus goes there, so that the
      // keyboard and a screen reader are where the pointer is.
      this.side.focus({ preventScroll: true });
      this.side.scrollIntoView({ block: 'nearest' });
    }
  }

  private isOpen(stage: string, name: string): boolean {
    return this.open?.stage === stage && this.open.name === name;
  }

  /** What stands beside the name of a job: how long it took, or since when it runs. */
  private time(ran: JobRun): HTMLElement | false {
    if (ran.seconds !== undefined) {
      return h('span', { class: 'pl-job-time' }, seconds(ran.seconds));
    }
    const started = ran.started === undefined ? NaN : Date.parse(ran.started);
    if (ran.state !== 'running' || Number.isNaN(started)) {
      return false;
    }
    const time = h('span', { class: 'pl-job-time' });
    const say = (): void => {
      const words = seconds(Math.max(0, (Date.now() - started) / 1000));
      if (time.textContent !== words) {
        time.textContent = words;
      }
    };
    this.tick('board', say);
    return time;
  }

  /** One job as a row: its state as a sign and a word, its name, and the one thing to do with it. */
  private job(stage: string, row: JobRow, hasRun: boolean, label = row.name): HTMLElement {
    const { ran, written } = row;
    const open = this.isOpen(stage, row.name);
    const cannot = this.run?.cannotRun;
    const words = ran === undefined ? (hasRun ? 'Not in this run' : '') : ran.state === 'failed' && ran.allowFailure ? 'Failed, allowed' : RUN_WORDS[ran.state];
    const key = `job:${stage}/${row.name}`;
    const main = button(
      `${row.name}${words === '' ? '' : `, ${words}`}`,
      { class: 'pl-job-main', 'aria-expanded': String(open), 'data-key': key },
      () => this.act({ stage, name: row.name }),
      h('span', { class: 'pl-job-name' }, (ran !== undefined || hasRun) && runSign(ran?.state), h('span', {}, exact(label))),
      h('span', { class: 'pl-job-meta' }, words !== '' && h('span', { class: 'pl-job-word' }, words), ran !== undefined && this.time(ran)),
    );
    const way =
      ran === undefined || cannot !== undefined
        ? false
        : ran.state === 'manual'
          ? button(`Start ${row.name}\u2026`, { class: 'secondary small with-icon pl-job-act', 'data-key': `${key}:start` }, () => this.act({ stage, name: row.name }, { kind: 'gitlab.runManualJob', job: ran.id }), icon('play'), 'Start\u2026')
          : ran.state === 'failed' || ran.state === 'canceled'
            ? button(`Run ${row.name} again\u2026`, { class: 'secondary small with-icon pl-job-act', 'data-key': `${key}:retry` }, () => this.act({ stage, name: row.name }, { kind: 'gitlab.retryJob', job: ran.id }), icon('cycle'), 'Run Again\u2026')
            : false;
    // What the word beside the name says already is not said twice.
    const said = ran?.state === 'manual' && cannot !== undefined ? (this.open === undefined ? 'Not for you to start: the reason is above.' : 'Not for you to start.') : whyWords(ran);
    return h(
      'li',
      { class: `pl-job${ran === undefined ? ' unrun' : ` ${ran.state}`}${ran?.state === 'failed' && ran.allowFailure ? ' allowed' : ''}${open ? ' open' : ''}${written === undefined ? ' unwritten' : ''}` },
      main,
      way,
      said !== undefined && h('span', { class: 'pl-job-why', ...(ran?.state === 'manual' && cannot !== undefined ? { title: cannot } : {}) }, ...worded(said)),
    );
  }

  /** Jobs that one entry of the file became, as one row that opens. */
  private group(stage: string, entry: Extract<Entry, { kind: 'group' }>): HTMLElement {
    const ran = entry.jobs.flatMap((job) => (job.ran === undefined ? [] : [job.ran]));
    const state = together(ran);
    const key = `${stage}/${entry.name}`;
    const open = this.folds.get(key) ?? (needsLook(state) || entry.jobs.some((job) => this.isOpen(stage, job.name)));
    return h(
      'li',
      { class: `pl-group${state === undefined ? '' : ` ${state}`}${open ? ' open' : ''}` },
      button(
        `${entry.name}, ${plural(entry.jobs.length, 'job')} side by side: ${groupWords(entry.jobs)}`,
        { class: 'pl-job-main pl-group-fold', 'aria-expanded': String(open), 'data-key': `group:${key}` },
        () => {
          this.folds.set(key, !open);
          this.drawBoard();
        },
        h('span', { class: 'pl-job-name' }, runSign(state), h('span', {}, exact(entry.name)), h('span', { class: 'pl-times' }, `\u00d7${entry.jobs.length}`), icon(open ? 'down' : 'chevron')),
        h('span', { class: 'pl-job-meta' }, h('span', { class: 'pl-job-word' }, groupWords(entry.jobs))),
      ),
      open && h('ul', { class: 'pl-jobs pl-copies' }, ...entry.jobs.map((job) => this.job(stage, job, true, copyName(job.name)))),
    );
  }

  private stage(stage: StageView, index: number, hasRun: boolean, incomplete: boolean): HTMLElement {
    const { shown, rest } = folded(stage.entries);
    const more = this.folds.get(`more:${stage.name}`) === true;
    const absent = this.folds.get(`absent:${stage.name}`) === true;
    const said = stageWords(stage);
    const draw = (entry: Entry): HTMLElement => (entry.kind === 'job' ? this.job(stage.name, entry.job, hasRun) : this.group(stage.name, entry));
    const fold = (key: string, open: boolean, closed: string, opened: string): HTMLElement =>
      button(open ? opened : closed, { class: 'link pl-fold', 'aria-expanded': String(open), 'data-key': `${key}:${stage.name}` }, () => {
        this.folds.set(`${key}:${stage.name}`, !open);
        this.drawBoard();
      }, icon(open ? 'down' : 'chevron'), open ? opened : closed);
    return h(
      'section',
      { class: `pl-stage${stage.state === undefined ? '' : ` ${stage.state}`}`, 'aria-label': `Stage ${stage.name}${said === '' ? '' : `: ${said}`}` },
      h('header', {}, h('span', { class: 'pl-step' }, String(index + 1)), h('h3', {}, exact(stage.name)), stage.state !== undefined && h('span', { class: 'pl-stage-state' }, runState(stage.state, stageWords(stage, true)))),
      (shown.length > 0 || rest.length > 0) && h('ul', { class: 'pl-jobs' }, ...(more ? stage.entries : shown).map(draw)),
      rest.length > 0 && fold('more', more, `Show ${plural(rest.length, 'more job')} that need no look`, 'Show fewer'),
      stage.absent.length > 0 && fold('absent', absent, `${plural(stage.absent.length, 'job')} of the file not in this run`, `${plural(stage.absent.length, 'job')} of the file not in this run`),
      absent && h('ul', { class: 'pl-jobs pl-absent' }, ...stage.absent.map((job) => this.job(stage.name, job, true))),
      stage.entries.length + stage.absent.length === 0 && h('p', { class: 'muted pl-none' }, incomplete ? 'No job known here: they may come from a file that could not be read.' : 'No job in this stage.'),
    );
  }

  private draw(): void {
    if (this.shown === undefined) {
      return;
    }
    this.drawHead();
    this.drawNotes();
    this.drawBoard();
    this.drawMore();
    this.drawSide();
  }

  private drawBoard(): void {
    const shown = this.shown;
    if (shown === undefined) {
      return;
    }
    const run = this.run;
    if (!this.boardDrawn.changed(shown.written, run, [...this.folds], this.open)) {
      return;
    }
    this.anew('board', this.board, () => this.fillBoard(shown, run));
  }

  private fillBoard(shown: Shown, run: PipelineDetail | undefined): void {
    const stages = stageViews(shown.written, run);
    if (stages.length === 0) {
      set(this.board, nothing('stages', 'This repository has no pipeline yet.', h('p', { class: 'muted' }, 'A file called ', h('code', {}, '.gitlab-ci.yml'), ' in the folder of the project starts one. Ask Codevello in the chat to write a first version.')));
      return;
    }
    set(this.board, ...stages.map((stage, index) => this.stage(stage, index, run !== undefined, shown.written.incomplete)));
  }

  /** What the file has to say, as one line under the stages that opens. */
  private drawMore(): void {
    const written = this.shown?.written;
    if (written === undefined) {
      return;
    }
    const said = findingsWords(written.findings);
    // Folded away while it was good to know, it opens again once something will fail.
    const fold = `findings:${said?.worst ?? ''}`;
    const open = this.folds.get(fold) ?? said?.open ?? false;
    if (!this.moreDrawn.changed(written.findings, written.incomplete, open)) {
      return;
    }
    const gap = written.incomplete && h('p', { class: 'muted pl-incomplete' }, 'An included file could not be read, so there may be more jobs than these.');
    if (said === undefined) {
      set(this.more, gap);
      this.more.hidden = !written.incomplete;
      return;
    }
    this.more.hidden = false;
    const sign = said.worst === 'error' ? 'cross' : said.worst === 'warning' ? 'problem' : 'info';
    set(
      this.more,
      button(
        said.words,
        { class: `link pl-fold pl-more-fold ${said.worst}`, 'aria-expanded': String(open), 'data-key': 'findings' },
        () => {
          this.folds.set(fold, !open);
          this.drawMore();
          this.more.querySelector<HTMLElement>('[data-key="findings"]')?.focus();
        },
        icon(open ? 'down' : 'chevron'),
        icon(sign),
        said.words,
      ),
      open && gap,
      open && findings(this.shell, written.findings),
    );
  }

  /** The job that is open, as the file and the run in sight know it. */
  private opened(): { readonly stage: string; readonly row: JobRow } | undefined {
    const open = this.open;
    const shown = this.shown;
    if (open === undefined || shown === undefined) {
      return undefined;
    }
    const stage = stageViews(shown.written, this.run).find((one) => one.name === open.stage);
    const rows = [...(stage?.entries ?? []).flatMap((entry) => (entry.kind === 'job' ? [entry.job] : entry.jobs)), ...(stage?.absent ?? [])];
    const row = rows.find((one) => one.name === open.name);
    return row === undefined ? undefined : { stage: open.stage, row };
  }

  /** What the file says about a job, in a few lines. */
  private written(job: WrittenJob): HTMLElement {
    const fact = (name: string, ...value: (Node | string | false)[]): HTMLElement => h('div', { class: 'pl-fact' }, h('dt', {}, name), h('dd', {}, ...value));
    return h(
      'dl',
      { class: 'pl-written' },
      job.when.length > 0 && fact('Runs', job.when.join(', ')),
      job.needs.length > 0 && fact('After', job.needs.join(', ')),
      job.environment !== undefined && fact('Deploys to', job.environment),
      job.image !== undefined && fact('Image', h('code', {}, exact(job.image))),
      job.from !== undefined && fact('Comes from', h('code', {}, exact(job.from))),
      job.place !== undefined && fact('Written in', placeLink(this.shell, job.place)),
    );
  }

  private drawSide(): void {
    const found = this.opened();
    if (found === undefined) {
      // A job that is gone, as in another run, leaves nothing open.
      this.open = undefined;
      this.side.hidden = true;
      this.element.classList.remove('job-open');
      this.sideDrawn.forget();
      this.sideHead.replaceChildren();
      this.sideRest.replaceChildren();
      this.jobSlot.replaceChildren();
      this.log.close();
      this.logOf = undefined;
      return;
    }
    const { row, stage } = found;
    const { ran, written } = row;
    this.side.hidden = false;
    this.element.classList.add('job-open');
    this.side.setAttribute('aria-label', `Job ${row.name}`);
    const cannot = this.run?.cannotRun;
    // A job that never began has written nothing, and the server would only say so.
    const hasLog = ran !== undefined && ran.state !== 'manual' && ran.state !== 'created' && ran.state !== 'skipped' && ran.state !== 'waiting';
    // Beside a log, what the file says of the job is a press away: the room is the log's.
    const facts = written !== undefined && (this.folds.get('written') ?? !hasLog);
    if (this.sideDrawn.changed(stage, row, cannot, this.run?.id, this.run?.ref, facts)) {
      const name = row.name;
      const why = whyWords(ran);
      const start = (kind: 'gitlab.runManualJob' | 'gitlab.retryJob', job: number): void => this.act({ stage, name }, { kind, job });
      const over = ran !== undefined && (ran.state === 'failed' || ran.state === 'canceled' || ran.state === 'success');
      set(
        this.sideHead,
        h(
          'header',
          { class: 'pl-side-head' },
          h('h3', {}, exact(name)),
          ran !== undefined ? runState(ran.state, ran.state === 'failed' && ran.allowFailure ? 'Failed, allowed' : RUN_WORDS[ran.state]) : this.run !== undefined && h('span', { class: 'run-state none' }, icon('minus'), h('span', {}, 'Not in this run')),
          ran?.seconds !== undefined && h('span', { class: 'muted' }, seconds(ran.seconds)),
          ran !== undefined &&
            h(
              'span',
              { class: 'pl-side-ways' },
              ran.state === 'manual' && cannot === undefined && button(`Start ${name}\u2026`, { class: 'primary small with-icon' }, () => start('gitlab.runManualJob', ran.id), icon('play'), 'Start Job\u2026'),
              over && cannot === undefined && button(`Run ${name} again\u2026`, { class: `${ran.state === 'success' ? 'quiet' : 'secondary'} small with-icon` }, () => start('gitlab.retryJob', ran.id), icon('cycle'), 'Run Again\u2026'),
              ran.state === 'failed' &&
                button('Ask Codevello', { class: 'secondary small with-icon' }, () => {
                  const diagnosis = this.log.shown?.diagnosis;
                  this.shell.askChat(`The job \`${name}\` of pipeline #${this.run?.id ?? ''} on \`${this.run?.ref ?? ''}\` failed.${diagnosis === undefined ? '' : ` It looks like this: ${diagnosis.text}`}`, this.log.text, `Failed job ${name}`);
                }, icon('chat'), 'Ask Codevello'),
              soundsLikePlan(name) && !/apply|destroy/i.test(name) && (ran.state === 'success' || ran.state === 'failed') && button(`What would ${name} change?`, { class: 'secondary small' }, () => void this.plan.load({ job: ran.id }), 'What Would Change?'),
            ),
          h(
            'span',
            { class: 'pl-side-tools' },
            ran !== undefined && ran.url !== '' && button(`Open ${name} in GitLab`, { class: 'icon-btn' }, () => this.shell.openUrl(ran.url), icon('external')),
            written !== undefined &&
              button('What the file says about this job', { class: 'icon-btn', 'aria-expanded': String(facts), 'data-key': 'written' }, () => {
                this.folds.set('written', !facts);
                this.drawSide();
                this.sideHead.querySelector<HTMLElement>('[data-key="written"]')?.focus();
              }, icon('file')),
            button('Close this job', { class: 'icon-btn pl-side-close' }, () => this.act({ stage, name }), icon('cross')),
          ),
        ),
        // Of a failure the log below says more, once it has found the cause: then this goes.
        why !== undefined && h('p', { class: `pl-side-why${ran?.state === 'failed' ? ' pl-failure' : ''}` }, ...worded(why)),
        ran === undefined && this.run !== undefined && h('p', { class: 'pl-side-why' }, 'The file has this job, and this run has not: its rules did not ask for it here.'),
        ran !== undefined && (ran.state === 'manual' || over) && cannot !== undefined && h('p', { class: 'pl-side-why pl-cannot' }, icon('lock'), h('span', {}, ...worded(cannot))),
      );
      set(this.sideRest, written === undefined && h('p', { class: 'muted' }, 'Not written in this repository: it comes with the run.'), written !== undefined && facts && this.written(written));
    }
    if (!hasLog) {
      this.log.close();
      this.logOf = undefined;
    } else if (this.logOf !== ran.id) {
      this.logOf = ran.id;
      this.log.open(ran);
    } else {
      this.log.update(ran);
    }
  }
}
