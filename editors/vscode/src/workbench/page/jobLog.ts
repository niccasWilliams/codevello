// The log of one job: what matters of it first, then its lines under the steps of the runner.
// Colours a job wrote come as numbers and become classes; every piece of text is a text node,
// so that nothing a job prints can become part of the page. A log that is still written is
// asked for again while it is in sight, and stays at its end until somebody scrolls up.

import type { JobLog, JobRun, LogColour, LogMark, LogRun } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { ANSI_NAMES, keyLines, lastLine, logRows, logText, type LogRow, mergeLog, pieces } from '../../shared/logView';
import { type Heard, LOG_PACE, Looker } from '../../shared/pipelineWatch';
import { jobLog } from '../../shared/workbenchRead';
import { isLive, plural, seconds } from '../../shared/workbenchWords';
import { button, exact, h, icon, set, whenReleased, worded } from '../../webview/dom';
import { type Asks, calledOff, failureOf } from './host';
import { reading, type Shell, tag, unread } from './shell';

/** Lines asked for at once when more of a log is wanted. */
const MORE_LINES = 40;
/** Lines asked for at once of a log that is still written: all that came since the last look. */
const FOLLOW_LINES = 500;
/** Lines around one that was found, asked for when somebody goes to it. */
const AROUND = 12;
/** This close to the end counts as being at it. */
const AT_END_PX = 28;

/** The colour of a piece: one of the sixteen of the theme as a class, any other set on the element. */
function paint(element: HTMLElement, colour: LogColour | undefined, what: 'fg' | 'bg'): void {
  if (typeof colour === 'number') {
    element.classList.add(`ansi-${what}-${ANSI_NAMES[colour] ?? 'white'}`);
  } else if (colour !== undefined) {
    // Set by script and not as an attribute: the page forbids styles in markup.
    element.style.setProperty(what === 'fg' ? 'color' : 'background-color', `rgb(${colour[0]}, ${colour[1]}, ${colour[2]})`);
  }
}

function look(run: LogRun | undefined, hit: boolean): string {
  const words = [run?.bold === true ? 'ansi-bold' : '', run?.dim === true ? 'ansi-dim' : '', run?.italic === true ? 'ansi-italic' : '', run?.underline === true ? 'ansi-underline' : '', hit ? 'log-hit' : ''];
  return words.filter((word) => word !== '').join(' ');
}

/** The text of a line, coloured as it was written, with what was looked for marked. */
export function lineText(text: string, mark: LogMark | undefined, needle = ''): HTMLElement {
  const line = h('span', { class: 'pl-line-text' });
  for (const piece of pieces(text, mark?.runs, needle)) {
    if (piece.run === undefined && !piece.hit) {
      line.append(exact(piece.text));
      continue;
    }
    const part = h(piece.hit ? 'mark' : 'span', { class: look(piece.run, piece.hit) }, exact(piece.text));
    paint(part, piece.run?.fg, 'fg');
    paint(part, piece.run?.bg, 'bg');
    line.append(part);
  }
  return line;
}

const KIND_WORD: Readonly<Record<NonNullable<LogMark['kind']>, string>> = { command: 'Command', error: 'Error', warning: 'Warning' };

export class LogPanel {
  readonly element = h('div', { class: 'pl-log' });
  private job: JobRun | undefined;
  private log: JobLog | undefined;
  private failure: Failure | undefined;
  /** What was looked for, and the lines that have it. */
  private search: { readonly needle: string; readonly hits?: JobLog; readonly failure?: Failure } | undefined;
  private readonly folds = new Map<string, boolean>();
  /** The log is kept at its end while it grows. */
  private following = true;
  /** A line to bring into sight once it is drawn. */
  private goTo: number | undefined;
  private readonly body = h('div', { class: 'pl-log-body', tabindex: '0', role: 'group' });
  private readonly top = h('div', { class: 'pl-log-top' });
  private readonly bar = h('div', { class: 'pl-log-bar' });
  private readonly foot = h('div', { class: 'pl-log-foot' });
  private readonly find = h('input', { type: 'search', class: 'pl-find', placeholder: 'Find in the whole log', 'aria-label': 'Find in the whole log', spellcheck: 'false' });
  private readonly looker: Looker;
  /** A read that was called off because the part was left. */
  private unanswered = false;
  private serial = 0;

  /** `ended` is told when a log says that its job is over before the run in sight does. */
  constructor(
    private readonly shell: Shell,
    private readonly asks: Asks,
    private readonly ended: () => void = () => undefined,
  ) {
    this.looker = new Looker(LOG_PACE, () => this.follow());
    this.body.addEventListener('scroll', () => {
      const atEnd = this.body.scrollHeight - this.body.scrollTop - this.body.clientHeight < AT_END_PX;
      if (atEnd !== this.following) {
        this.following = atEnd;
        this.drawBar();
      }
    });
    this.find.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        this.lookFor(this.find.value);
      } else if (event.key === 'Escape' && (this.search !== undefined || this.find.value !== '')) {
        event.stopPropagation();
        this.lookFor('');
      }
    });
  }

  /** The log in sight, for whoever hands it on. */
  get shown(): JobLog | undefined {
    return this.log;
  }

  get text(): string {
    return this.log === undefined ? '' : logText(this.log);
  }

  /** Shows the log of `job`, read anew. */
  open(job: JobRun): void {
    this.serial += 1;
    this.job = job;
    this.log = undefined;
    this.failure = undefined;
    this.search = undefined;
    this.find.value = '';
    this.folds.clear();
    this.following = true;
    this.goTo = undefined;
    this.draw();
    this.read();
  }

  close(): void {
    this.serial += 1;
    this.job = undefined;
    this.log = undefined;
    this.looker.unwatch();
    this.element.replaceChildren();
  }

  /** The run was looked at again: a job that has ended gets its log read as a whole once more. */
  update(job: JobRun): void {
    const before = this.job;
    this.job = job;
    if (before !== undefined && before.id === job.id && before.state !== job.state) {
      this.read();
    }
  }

  /** The part is in sight again. */
  watch(): void {
    if (this.job === undefined) {
      return;
    }
    if (this.unanswered) {
      this.read();
    } else if (this.live()) {
      this.looker.watch();
    }
  }

  unwatch(): void {
    this.looker.unwatch();
  }

  private live(): boolean {
    return this.job !== undefined && this.log !== undefined && !this.log.complete && isLive(this.job.state);
  }

  private read(): void {
    const job = this.job;
    if (job === undefined) {
      return;
    }
    const serial = this.serial;
    this.unanswered = false;
    this.asks.read('gitlab/log', { job: job.id }).then(
      (answer) => {
        if (serial !== this.serial) {
          return;
        }
        this.log = jobLog(answer);
        this.failure = undefined;
        whenReleased(() => this.draw());
        if (this.live()) {
          this.looker.watch();
        } else {
          this.looker.unwatch();
        }
      },
      (error: unknown) => {
        if (serial !== this.serial) {
          return;
        }
        if (calledOff(error)) {
          // Called off because the part was left: asked again when it comes back.
          this.unanswered = true;
        } else {
          this.failure = failureOf(error);
          this.draw();
        }
      },
    );
  }

  /** Asks for what a log that is still written has got since the last look. */
  private async follow(): Promise<Heard> {
    const [job, log, serial] = [this.job, this.log, this.serial];
    if (job === undefined || log === undefined || !this.live()) {
      return 'calm';
    }
    try {
      // The last line in sight is asked for again: it may have been written on.
      const more = jobLog(await this.asks.read('gitlab/log', { job: job.id, from: Math.max(1, lastLine(log)), lines: FOLLOW_LINES }));
      if (serial !== this.serial || this.log !== log) {
        return 'off';
      }
      const merged = mergeLog(log, more);
      if (JSON.stringify(merged) !== JSON.stringify(log)) {
        this.log = merged;
        whenReleased(() => this.draw());
      }
      if (merged.complete) {
        this.ended();
      }
      return this.live() ? 'live' : 'calm';
    } catch (error) {
      if (calledOff(error)) {
        return 'off';
      }
      const failure = failureOf(error);
      // A log that has no line yet is no failure of the server.
      return failure.reason === 'not_found' ? 'live' : { failed: true, ...(failure.retryAfter === undefined ? {} : { retryAfter: failure.retryAfter }) };
    }
  }

  /** Asks for lines that are left out, and puts them where they belong. */
  private more(from: number, lines: number, at: HTMLButtonElement): void {
    const [job, serial] = [this.job, this.serial];
    if (job === undefined) {
      return;
    }
    at.disabled = true;
    at.classList.add('busy');
    this.asks.read('gitlab/log', { job: job.id, from, lines }).then(
      (answer) => {
        if (serial === this.serial && this.log !== undefined) {
          this.log = mergeLog(this.log, jobLog(answer));
          this.draw();
        }
      },
      (error: unknown) => {
        at.disabled = false;
        at.classList.remove('busy');
        if (!calledOff(error)) {
          const failure = failureOf(error);
          at.textContent = failure.reason === 'not_found' ? 'These lines are not kept. Open the job in GitLab' : 'Could not read these lines. Try again';
        }
      },
    );
  }

  /** Looks for `needle` in the whole log, or goes back to the log with an empty one. */
  private lookFor(typed: string): void {
    const needle = typed.trim();
    const job = this.job;
    if (needle === '' || job === undefined) {
      this.search = undefined;
      this.find.value = '';
      return this.draw();
    }
    const serial = this.serial;
    this.search = { needle };
    this.draw();
    this.asks.read('gitlab/log', { job: job.id, find: needle }).then(
      (answer) => {
        if (serial === this.serial && this.search?.needle === needle) {
          this.search = { needle, hits: jobLog(answer) };
          this.draw();
        }
      },
      (error: unknown) => {
        if (serial === this.serial && this.search?.needle === needle) {
          this.search = calledOff(error) ? undefined : { needle, failure: failureOf(error) };
          this.draw();
        }
      },
    );
  }

  /** Leaves what was found for the log itself, at line `number`, with the lines around it. */
  private goToLine(number: number): void {
    const [job, serial] = [this.job, this.serial];
    this.search = undefined;
    this.find.value = '';
    this.goTo = number;
    this.following = false;
    const step = this.log?.steps?.find((one) => number >= one.firstLine && number < one.firstLine + one.lines);
    if (step !== undefined) {
      this.folds.set(step.name, true);
    }
    this.draw();
    if (job === undefined) {
      return;
    }
    this.asks.read('gitlab/log', { job: job.id, from: Math.max(1, number - AROUND), lines: 2 * AROUND + 1 }).then(
      (answer) => {
        if (serial === this.serial && this.log !== undefined) {
          this.log = mergeLog(this.log, jobLog(answer));
          this.goTo = number;
          this.draw();
        }
      },
      () => undefined,
    );
  }

  private toggle(name: string, open: boolean, from: number, lines: number, shown: number): void {
    this.folds.set(name, open);
    this.draw();
    // A step nothing was read of yet shows its beginning.
    if (open && shown === 0) {
      const ask = this.body.querySelector<HTMLButtonElement>(`[data-gap="${from}"]`);
      if (ask !== null) {
        this.more(from, Math.min(lines, MORE_LINES), ask);
      }
    }
  }

  private drawBar(): void {
    const log = this.log;
    const live = this.live();
    set(
      this.bar,
      h('label', { class: 'pl-find-box' }, icon('search'), this.find),
      log !== undefined && h('span', { class: 'muted pl-log-size' }, plural(log.totalLines, 'line')),
      live && this.following && h('span', { class: 'pl-live', title: 'New lines are shown as they are written. Scroll up to stay where you are.' }, h('span', { class: 'pl-pulse' }), 'Following'),
      live &&
        !this.following &&
        button('Go to the end and follow the log', { class: 'secondary small with-icon' }, () => {
          this.following = true;
          this.body.scrollTop = this.body.scrollHeight;
          this.drawBar();
        }, icon('toEnd'), 'Follow'),
    );
  }

  private row(row: LogRow, needle: string): HTMLElement {
    switch (row.kind) {
      case 'step': {
        const { step } = row;
        const time = step.seconds === undefined ? (this.live() && step === this.log?.steps?.at(-1) ? 'running' : '') : seconds(step.seconds);
        return h(
          'div',
          { class: `pl-step-row${row.failed ? ' failed' : ''}`, role: 'heading', 'aria-level': '4' },
          button(
            `${step.title}, ${plural(step.lines, 'line')}${time === '' ? '' : `, ${time}`}`,
            { class: 'pl-step-fold', 'aria-expanded': String(row.open) },
            () => this.toggle(step.name, !row.open, step.firstLine, step.lines, row.shown),
            icon(row.open ? 'down' : 'chevron'),
            h('span', { class: 'pl-step-title' }, exact(step.title)),
            row.failed && tag('where it failed', 'cross', 'err'),
            h('span', { class: 'pl-step-facts' }, plural(step.lines, 'line'), time !== '' && h('span', { class: 'pl-step-time' }, time)),
          ),
        );
      }
      case 'title':
        return h('div', { class: `pl-log-title ${row.reason}`, role: 'heading', 'aria-level': '4' }, exact(row.text), row.reason === 'error' && tag('where it failed', 'cross', 'err'));
      case 'gap': {
        const amount = row.to - row.from + 1;
        const lines = Math.min(MORE_LINES, amount);
        // The lines next to what is shown below come first: that is where the cause sits.
        const first = row.below ? row.to - lines + 1 : row.from;
        const ask = button(amount <= lines ? `Show ${plural(amount, 'line')}` : `Show lines ${first} to ${first + lines - 1}`, { class: 'link pl-gap-more', 'data-gap': String(row.from) }, () => this.more(first, lines, ask));
        return h('div', { class: `pl-gap${row.inStep ? ' in-step' : ''}` }, h('span', { class: 'muted' }, `${plural(amount, 'line')} not shown`), ask);
      }
      case 'line': {
        const kind = row.mark?.kind;
        return h(
          'div',
          { class: `pl-line${kind === undefined ? '' : ` ${kind}`}${row.cause ? ' cause' : ''}${row.inStep ? ' in-step' : ''}`, 'data-line': String(row.number), ...(row.cause ? { 'aria-current': 'true' } : {}) },
          needle === ''
            ? h('span', { class: 'pl-line-no' }, String(row.number))
            : button(`Go to line ${row.number} in the log`, { class: 'pl-line-no link' }, () => this.goToLine(row.number), String(row.number)),
          kind !== undefined && h('span', { class: 'visually-hidden' }, `${KIND_WORD[kind]}: `),
          lineText(row.text, row.mark, needle),
        );
      }
    }
  }

  /** What to read first: the cause in a sentence, and the lines that say it. */
  private summary(log: JobLog): HTMLElement | false {
    const diagnosis = log.diagnosis;
    const lines = this.job?.state === 'failed' ? keyLines(log) : [];
    if (diagnosis === undefined && lines.length === 0) {
      return false;
    }
    return h(
      'div',
      { class: 'pl-cause', role: 'status' },
      diagnosis !== undefined && h('p', { class: 'pl-cause-text' }, icon('bolt'), h('span', {}, h('strong', {}, 'Most likely: '), ...worded(diagnosis.text))),
      lines.length > 0 &&
        h(
          'div',
          { class: 'pl-cause-lines', role: 'group', 'aria-label': 'The lines that say it' },
          ...lines.map((line) => h('div', { class: `pl-line${line.mark?.kind === undefined ? '' : ` ${line.mark.kind}`}` }, button(`Go to line ${line.number} in the log`, { class: 'pl-line-no link' }, () => this.show(line.number), String(line.number)), lineText(line.text, line.mark))),
        ),
    );
  }

  /** Brings a line of the log into sight. */
  private show(number: number): void {
    const step = this.log?.steps?.find((one) => number >= one.firstLine && number < one.firstLine + one.lines);
    if (step !== undefined && this.folds.get(step.name) === false) {
      this.folds.set(step.name, true);
    }
    this.goTo = number;
    this.following = false;
    this.draw();
  }

  private draw(): void {
    const job = this.job;
    if (job === undefined) {
      return;
    }
    if (this.failure !== undefined) {
      set(this.element, unread(this.shell, this.failure, () => this.open(job), 'logs'));
      return;
    }
    const log = this.log;
    if (log === undefined) {
      set(this.element, reading('the log'));
      return;
    }
    const search = this.search;
    const keep = this.body.scrollTop;
    const hadFocus = this.find === document.activeElement;
    this.drawBar();
    this.body.setAttribute('aria-label', `Log of ${job.name}, ${plural(log.totalLines, 'line')}`);
    if (search !== undefined) {
      const hits = search.hits;
      set(
        this.top,
        h(
          'div',
          { class: 'pl-found', role: 'status' },
          hits === undefined && search.failure === undefined && reading('the log'),
          search.failure !== undefined && h('span', {}, ...worded(search.failure.message)),
          hits !== undefined &&
            h(
              'span',
              {},
              hits.found === undefined
                ? 'This version of the program cannot look through a whole log. What is shown below is what it has of it.'
                : hits.found === 0
                  ? `No line has \u201c${search.needle}\u201d.`
                  : `${plural(hits.found, 'line has', 'lines have')} \u201c${search.needle}\u201d.${hits.found > shownLines(hits) ? ` The first ${shownLines(hits)} are shown.` : ''}`,
            ),
          button('Back to the log', { class: 'link' }, () => this.lookFor('')),
        ),
      );
      set(this.body, ...(hits === undefined ? [] : logRows(hits).map((row) => this.row(row, hits.found === undefined ? '' : search.needle))));
      set(this.foot);
    } else {
      set(this.top, this.summary(log));
      const rows = logRows(log, this.folds);
      set(this.body, ...(rows.length === 0 ? [h('p', { class: 'muted pl-log-none' }, isLive(job.state) ? 'The job has not written anything yet.' : 'This job has no log.')] : rows.map((row) => this.row(row, ''))));
      set(this.foot, !log.complete && isLive(job.state) && h('p', { class: 'muted' }, 'The job is still writing its log.'), job.runner !== undefined && h('p', { class: 'muted' }, `Ran on ${job.runner}`));
    }
    if (this.body.parentElement !== this.element) {
      set(this.element, this.bar, this.top, this.body, this.foot);
    }
    if (hadFocus) {
      this.find.focus();
    }
    const target = this.goTo === undefined ? null : this.body.querySelector<HTMLElement>(`[data-line="${this.goTo}"]`);
    if (target !== null) {
      this.goTo = undefined;
      target.scrollIntoView({ block: 'center' });
      target.classList.add('flash');
    } else if (search === undefined && this.live() && this.following) {
      this.body.scrollTop = this.body.scrollHeight;
    } else {
      this.body.scrollTop = keep;
    }
  }
}

/** How many lines of an answer are in its sections. */
function shownLines(log: JobLog): number {
  return log.sections.reduce((sum, section) => sum + section.lines.length, 0);
}
