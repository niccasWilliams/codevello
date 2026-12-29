// The one way anything is changed from the workbench: what would happen is shown first, in
// the program's words, and one button does exactly that. The page writes none of the words
// that decide something; it only lays them out, and says in place how it went.

import type { ActionRequest, Outcome, Prepared } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { outcome as readOutcome, prepared as readPrepared } from '../../shared/workbenchRead';
import { button, exact, h, icon, type IconName, worded, set } from '../../webview/dom';
import { status } from '../../webview/parts';
import { Asks, calledOff, failureOf, run as askRun } from './host';

/** How many steps a preview shows without being asked. */
const FEW_STEPS = 3;

export interface ChangeHost {
  /** Shows where to sign in, when that is what stands in the way. */
  signIn(): void;
  openUrl(url: string): void;
  /** Hands a question to the chat, for the user to send. */
  askChat(about: string, text: string, title?: string): void;
  /** Shows another change in the same place, as the step that follows one that was made. */
  follow(request: ActionRequest, slot: HTMLElement, folder?: string): void;
  /** Something was changed, wholly or in part: what is shown elsewhere may be old now. */
  moved(): void;
}

/** What a refusal is called, where the reason says more than "did not work". */
const REFUSAL: Readonly<Partial<Record<Failure['reason'], string>>> = {
  unsupported: 'Not in this version yet',
  signed_out: 'This needs GitLab',
  forbidden: 'This needs GitLab',
  offline: 'The server cannot be reached',
  rate_limited: 'The server asks to wait',
  not_found: 'The server does not show this project',
  no_remote: 'This repository is on no server yet',
  address: 'This address is not used',
  invalid_value: 'A value does not fit',
  file: 'A file could not be written',
  refused: 'Nothing was changed',
  incomplete: 'Stopped halfway',
  busy: 'Somebody else is at this right now',
};

const CARE: Readonly<Record<Prepared['preview']['care'], readonly [IconName, string]>> = {
  safe: ['shield', 'Only on this machine'],
  shared: ['eye', 'Others will see this'],
  danger: ['problem', 'Replaces something others use'],
};

let open: Change | undefined;
let serial = 0;

/** A tick that is drawn once, for something that went well. */
function tick(): SVGSVGElement {
  const svg = icon('check');
  svg.setAttribute('class', 'icon done-tick');
  return svg;
}

export class Change {
  readonly element = h('section', { class: 'change', tabindex: '-1' });
  private readonly titleId = `change-${++serial}`;
  private closed = false;
  private running = false;
  /** The look at what it would do: called off when the change is put away before it is there. */
  private readonly asks = new Asks();

  constructor(
    private readonly request: ActionRequest,
    private readonly slot: HTMLElement,
    private readonly host: ChangeHost,
    private readonly done: (outcome: Outcome) => void,
    /** Where the focus goes back to when the change is put away. */
    private readonly from: HTMLElement | null,
    note?: string,
    /** Another repository the change is for, as a step of a plan names it. */
    private readonly folder?: string,
  ) {
    this.element.setAttribute('aria-labelledby', this.titleId);
    this.element.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && !this.running) {
        event.stopPropagation();
        this.close();
      }
    });
    set(slot, this.element);
    void this.look(note);
  }

  close(): void {
    if (this.closed) {
      return;
    }
    this.closed = true;
    this.asks.drop();
    const held = this.element.contains(document.activeElement);
    this.element.remove();
    if (open === this) {
      open = undefined;
    }
    if (held && this.from?.isConnected === true) {
      this.from.focus();
    }
  }

  private head(title: string, sign?: Node): HTMLElement {
    return h(
      'header',
      { class: 'change-head' },
      sign,
      h('h3', { id: this.titleId }, ...worded(title)),
      button('Close', { class: 'icon-btn change-close' }, () => this.close(), icon('cross')),
    );
  }

  private draw(...children: (Node | false | undefined)[]): void {
    const held = this.element.contains(document.activeElement);
    set(this.element, ...children.filter((child): child is Node => child !== false && child !== undefined));
    if (held) {
      this.element.focus();
    }
  }

  /** Asks the program what the change would do. `note` says why it is asked again. */
  private async look(note?: string): Promise<void> {
    this.element.dataset['state'] = 'looking';
    this.draw(this.head('Looking at what this would do\u2026', h('span', { class: 'spin' })), note !== undefined && status('info', note));
    let answer: Prepared | undefined;
    try {
      answer = readPrepared(await this.asks.preview(this.request, this.folder));
    } catch (error) {
      // Put away before the answer came: nobody waits, so nothing is said.
      return calledOff(error) ? undefined : this.refused(failureOf(error), () => void this.look());
    }
    if (this.closed) {
      return;
    }
    if (answer === undefined) {
      return this.refused({ reason: 'other', message: 'The program did not say what this change would do, so it is not offered.' }, () => void this.look());
    }
    this.show(answer, note);
  }

  private show(answer: Prepared, note?: string): void {
    const { preview } = answer;
    const [sign, care] = CARE[preview.care];
    const details = preview.steps.some((step) => step.detail !== null);
    const steps = h(
      'ol',
      { class: 'change-steps' },
      ...preview.steps.map((step) => h('li', {}, h('span', {}, ...worded(step.text)), step.detail !== null && h('pre', { class: 'change-detail', hidden: true }, exact(step.detail)))),
    );
    // More than a few steps are one line until asked for: the title already says what happens.
    // What cannot be taken back is never decided from a headline: its steps are always open.
    const folded = preview.steps.length > FEW_STEPS && preview.care !== 'danger';
    steps.hidden = folded;
    const all = folded ? button(`Show the ${String(preview.steps.length)} steps`, { class: 'link small change-all', 'aria-expanded': 'false' }, () => undefined) : undefined;
    const more = details ? button('Show the commands', { class: 'link small change-more', 'aria-expanded': 'false', hidden: folded }, () => undefined) : undefined;
    all?.addEventListener('click', () => {
      const shown = all.getAttribute('aria-expanded') === 'true';
      steps.hidden = shown;
      if (more !== undefined) {
        more.hidden = shown;
      }
      all.setAttribute('aria-expanded', String(!shown));
      all.textContent = shown ? `Show the ${String(preview.steps.length)} steps` : 'Hide the steps';
    });
    more?.addEventListener('click', () => {
      const shown = more.getAttribute('aria-expanded') === 'true';
      for (const detail of steps.querySelectorAll<HTMLElement>('.change-detail')) {
        detail.hidden = shown;
      }
      more.setAttribute('aria-expanded', String(!shown));
      more.textContent = shown ? 'Show the commands' : 'Hide the commands';
    });
    const blocked = preview.blocked;
    const typed = h('input', { type: 'text', class: 'change-typed', spellcheck: 'false', autocomplete: 'off', autocapitalize: 'off' });
    const needsName = blocked === null && preview.care === 'danger';
    const go = button(preview.button, { class: preview.care === 'danger' ? 'primary danger-go' : 'primary', disabled: needsName }, () => void this.go(answer, needsName ? typed.value : undefined, go));
    const typedId = `${this.titleId}-typed`;
    typed.id = typedId;
    typed.addEventListener('input', () => {
      go.disabled = typed.value !== preview.confirm;
    });
    typed.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !go.disabled) {
        event.preventDefault();
        go.click();
      }
    });
    this.element.dataset['state'] = blocked === null ? 'ready' : 'blocked';
    this.element.dataset['care'] = preview.care;
    // A gentler way to the same end stands beside the button as its equal, and before it where
    // the button replaces something: whoever reads from the left meets the safer one first.
    const other = preview.alternative;
    const gentler = other === undefined ? undefined : button(other.label, { class: 'secondary change-other', title: 'Shows what this would do instead. Nothing happens before you confirm it.' }, () => this.host.follow(other, this.slot, this.folder));
    const elsewhere = this.folder?.split(/[\\/]/).filter((piece) => piece !== '').pop();
    this.draw(
      this.head(preview.title),
      elsewhere !== undefined && h('p', { class: 'change-where' }, icon('repo'), h('span', {}, 'In another repository: ', h('code', { title: this.folder ?? '' }, exact(elsewhere)))),
      h('p', { class: `change-care ${preview.care}` }, icon(sign), h('span', {}, care)),
      note !== undefined && status('info', note),
      all,
      steps,
      more,
      preview.warnings.length > 0 && h('ul', { class: 'change-warnings' }, ...preview.warnings.map((warning) => h('li', {}, icon('problem'), h('span', {}, ...worded(warning))))),
      h('p', { class: 'change-undo' }, icon('undo'), h('span', {}, ...(preview.undo === null ? [h('strong', {}, 'This cannot be taken back.')] : [h('strong', {}, 'To take it back: '), ...worded(preview.undo)]))),
      blocked !== null && h('div', { class: 'change-blocked', role: 'status' }, status('warn', h('strong', {}, 'Not now: '), ...worded(blocked))),
      this.fetchFirst(),
      needsName && preview.confirm !== null && h('div', { class: 'field change-confirm' }, h('label', { for: typedId, class: 'field-label' }, 'Type ', h('code', {}, exact(preview.confirm)), ' to go on'), typed),
      h(
        'div',
        { class: 'form-actions' },
        preview.care === 'danger' && gentler,
        blocked === null
          ? go
          : button('Look Again', { class: 'secondary' }, () => void this.look()),
        preview.care !== 'danger' && gentler,
        blocked !== null && button('Ask Codevello', { class: 'quiet' }, () => this.host.askChat(`I wanted to: ${preview.title}. It is not possible right now.`, blocked, `Not possible: ${preview.title}`)),
        button(blocked === null ? 'Cancel' : 'Close', { class: 'quiet' }, () => this.close()),
      ),
    );
    // Where the keys land: on the button only where a slip costs nothing.
    if (needsName) {
      typed.focus();
    } else if (blocked === null && preview.care === 'safe') {
      go.focus();
    } else {
      this.element.focus();
    }
  }

  /**
   * A look at a change of branches never asks the server: it goes by what was fetched last,
   * and says so in its steps. This is the quiet way to ask first, and then look again.
   */
  private fetchFirst(): HTMLElement | false {
    const kind = this.request.kind;
    if (!kind.startsWith('git.') || kind === 'git.fetch' || kind === 'git.abort' || kind === 'git.saveStrategy') {
      return false;
    }
    const { request, slot, host, done, from } = this;
    return h(
      'p',
      { class: 'muted change-age' },
      'As of the last fetch. ',
      button('Fetch first', { class: 'link' }, () => {
        const { folder } = this;
        const after = (): void => {
          open = new Change(request, slot, host, done, from, 'Fetched. This is how it is now.', folder);
        };
        this.close();
        open = new Change({ kind: 'git.fetch' }, slot, host, after, from, undefined, folder);
      }),
    );
  }

  private async go(answer: Prepared, typed: string | undefined, go: HTMLButtonElement): Promise<void> {
    if (this.running) {
      return;
    }
    this.running = true;
    go.disabled = true;
    go.classList.add('busy');
    this.element.dataset['state'] = 'running';
    try {
      const result = readOutcome(await askRun(answer.id, typed));
      this.running = false;
      this.finished(result);
    } catch (error) {
      this.running = false;
      const failure = failureOf(error);
      if (failure.reason === 'changed' || failure.reason === 'expired') {
        // Not an error of the user's: the world moved. What holds now is shown instead.
        const why = failure.reason === 'changed' ? `Nothing was done: ${failure.message} This is how it is now.` : 'That look was more than ten minutes old, so here it is again.';
        return void this.look(why);
      }
      if (failure.reason === 'unconfirmed') {
        go.classList.remove('busy');
        this.element.dataset['state'] = 'ready';
        return;
      }
      this.refused(failure, () => void this.look());
    }
  }

  private refused(failure: Failure, again: () => void): void {
    if (this.closed) {
      return;
    }
    if (failure.reason === 'incomplete') {
      return this.halfway(failure);
    }
    this.element.dataset['state'] = 'failed';
    const signedOut = failure.reason === 'signed_out' || failure.reason === 'forbidden';
    const older = failure.reason === 'unsupported';
    const calm = older || signedOut || failure.reason === 'rate_limited' || failure.reason === 'no_remote' || failure.reason === 'busy';
    const wait = failure.retryAfter;
    this.draw(
      this.head(REFUSAL[failure.reason] ?? 'This did not work'),
      status(calm ? 'info' : failure.reason === 'refused' ? 'warn' : 'err', ...worded(failure.message.split('\n')[0] ?? '')),
      failure.reason === 'forbidden' && failure.scope !== undefined && h('p', { class: 'muted' }, 'The token needs the scope ', h('code', {}, exact(failure.scope)), '.'),
      wait !== undefined && h('p', { class: 'muted' }, `It takes requests again in ${wait < 90 ? `${wait} seconds` : `${Math.ceil(wait / 60)} minutes`}. Nothing was changed.`),
      h(
        'div',
        { class: 'form-actions' },
        signedOut && button(failure.reason === 'forbidden' ? 'Use Another Token' : 'Sign In', { class: 'primary' }, () => this.host.signIn()),
        !older && button('Try Again', { class: signedOut ? 'quiet' : 'secondary' }, again),
        button('Close', { class: 'quiet' }, () => this.close()),
      ),
    );
  }

  /**
   * A change of several steps that stopped in the middle. Nothing here is alarming by itself:
   * what was done is said, what is left is said, and one button goes on, through a new look.
   */
  private halfway(failure: Failure): void {
    this.element.dataset['state'] = 'halfway';
    const [done, left, resume] = [failure.done ?? [], failure.left ?? [], failure.resume];
    const go = resume === undefined ? undefined : button('Look at the Rest\u2026', { class: 'primary' }, () => this.host.follow(resume, this.slot, this.folder));
    this.draw(
      this.head(REFUSAL.incomplete ?? '', icon('problem')),
      h('p', { class: 'halfway-why' }, ...worded(failure.message.split('\n')[0] ?? '')),
      h(
        'div',
        { class: 'halfway' },
        h('div', {}, h('h4', {}, 'Done'), h('ul', { class: 'halfway-done' }, ...done.map((line) => h('li', {}, icon('check'), h('span', {}, ...worded(line)))))),
        h('div', {}, h('h4', {}, 'Still to do'), h('ul', { class: 'halfway-left' }, ...left.map((line) => h('li', {}, icon('minus'), h('span', {}, ...worded(line)))))),
      ),
      h('p', { class: 'muted' }, resume === undefined ? 'Start the same change again to do the rest.' : 'Nothing more happens until you say so. The rest is shown first, as before.'),
      h('div', { class: 'form-actions' }, go, button('Not Now', { class: 'quiet' }, () => this.close())),
    );
    this.element.focus();
    this.host.moved();
  }

  private finished(result: Outcome): void {
    this.element.dataset['state'] = 'done';
    const next = result.next;
    const url = result.url;
    this.draw(
      h(
        'div',
        { class: 'change-done', role: 'status' },
        h('span', { class: 'done-ring' }, tick()),
        h('span', { class: 'change-done-text' }, ...worded(result.text)),
        button('Copy this text', { class: 'icon-btn' }, (event) => {
          const at = event.currentTarget as HTMLElement;
          void navigator.clipboard.writeText(result.text).then(() => {
            set(at, icon('check'));
          });
        }, icon('copy')),
        url !== undefined && button('Open in GitLab', { class: 'link with-icon' }, () => this.host.openUrl(url), 'Open in GitLab', icon('external')),
        next !== undefined && button(next.label, { class: 'secondary small', title: next.why }, () => this.host.follow(next.action, this.slot, this.folder)),
        button('Close', { class: 'icon-btn change-close' }, () => this.close(), icon('cross')),
      ),
    );
    this.host.moved();
    this.done(result);
  }
}

/** Shows a change in `slot`. Only one is in sight at a time, so nothing is confirmed by mistake. */
export function showChange(request: ActionRequest, slot: HTMLElement, host: ChangeHost, done: (outcome: Outcome) => void, folder?: string): Change {
  const from = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  open?.close();
  open = new Change(request, slot, host, done, from, undefined, folder);
  open.element.scrollIntoView({ block: 'nearest' });
  return open;
}
