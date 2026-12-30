// The one way anything is changed from the workbench: what would happen is shown first, in
// the program's words, and one button does exactly that. The page writes none of the words
// that decide something; it only lays them out, and says in place how it went.

import type { ActionKind, ActionRequest, Outcome, Place, Prepared, Task } from '../../shared/workbench';
import { aheadOf, type Failure, type Handed, handedOf } from '../../shared/workbenchMessages';
import { outcome as readOutcome, prepared as readPrepared } from '../../shared/workbenchRead';
import { plural, tasksAhead, tasksSaid } from '../../shared/workbenchWords';
import { button, copyText, exact, h, icon, type IconName, worded, set } from '../../webview/dom';
import { status } from '../../webview/parts';
import { ahead as askAhead, Asks, calledOff, failureOf, run as askRun } from './host';

/** How many steps a preview shows without being asked. */
const FEW_STEPS = 3;
/** Up to this many tasks are open at once. More are a line each, and open in full when asked. */
const FEW_TASKS = 2;
/**
 * Changes whose look does not rest on what was fetched last: they fetch or ask the server
 * themselves when they run, or touch this machine alone.
 */
const NOT_BY_LAST_FETCH: ReadonlySet<ActionKind> = new Set<ActionKind>(['git.fetch', 'git.abort', 'git.saveStrategy', 'git.pushTag', 'git.fetchTag', 'git.deleteTag', 'git.fetchBranch', 'git.forwardBranch']);

/** The last piece of a folder's path: what it is called. */
function folderName(path: string): string {
  return path.split(/[\\/]/).filter((piece) => piece !== '').pop() ?? path;
}

/**
 * How a task reached a chat, as a sign and a sentence: or, before the button is pressed, how
 * it would. Nothing here says more than happened, or than the window said would.
 */
function handedWords(how: Handed, before: boolean, made: boolean): readonly [IconName, string] {
  if (how.already === true) {
    return ['chat', before ? 'A chat is open on this task already.' : 'A chat was open on it already, so no second one was opened.'];
  }
  switch (how.state) {
    case 'started':
      return ['check', before ? 'Starts in a chat of its own.' : 'A chat of its own is working on it.'];
    case 'composed':
      if (before) {
        return ['chat', how.why === 'busy' ? 'Its chat opens with the task unsent in the prompt: as many chats answer as can at once. Send it there when one is done.' : 'It is put in the prompt of the chat, unsent. Read it there once more and send it.'];
      }
      return ['chat', how.why === 'busy' ? 'It stands unsent in the prompt of a chat of its own: as many chats answer as can at once. Send it there when one is done.' : 'It stands in the prompt of the chat, unsent. Read it there once more and send it.'];
    case 'waiting':
      if (before) {
        return how.why === 'elsewhere'
          ? ['clock', made ? 'No chat opens for it from here: its folder is made by this, and a chat works only in a folder that is open in its window. Open the folder afterwards and give the task to a chat there.' : 'No chat opens for it from here: its folder is not open in this window, and a chat works only in a folder that is. Open the folder and give the task to a chat there.']
          : ['clock', 'No chat opens for it: no further chat can be opened right now. Close one that is done, or copy the task.'];
      }
      return how.why === 'elsewhere'
        ? ['clock', 'No chat was opened for it: its folder is not open in this window, and a chat works only in a folder that is. Open the folder and give the task to the chat there.']
        : ['clock', 'No chat was opened for it: no further chat can be opened right now. Close one that is done and ask for this again, or copy the task.'];
  }
}

interface TaskList {
  readonly element: HTMLElement;
  /** Says beside each task what became of it, or what would: `how` in the order of the tasks. */
  tell(how: readonly Handed[]): void;
}

/**
 * The tasks of a change, each with every word a chat would be opened with. Nothing of a
 * prompt is cut or summed up: what an agent is told is read before anything starts.
 *
 * `before` is the look before the button is pressed. `made` says that the folder of the task
 * is made by the change, so that there is nothing to open before it.
 */
function taskList(tasks: readonly Task[], ways: { open(place: Place): void; showChat(key: string): void }, before: boolean, made = false): TaskList {
  const rows = tasks.map((task, index) => {
    const item = h(
      'details',
      { class: 'task' },
      h('summary', {}, icon('chevron'), h('span', { class: 'task-title' }, ...worded(task.title)), h('span', { class: 'muted task-where', title: task.cwd }, icon('folder'), exact(folderName(task.cwd)))),
      h('p', { class: 'muted task-cwd' }, 'Works in ', h('code', {}, exact(task.cwd))),
      h('pre', { class: 'task-prompt', tabindex: '0', 'aria-label': `What the chat is told for: ${task.title}` }, exact(task.prompt)),
      (task.attachments?.length ?? 0) > 0 && h('p', { class: 'muted task-files' }, 'With these files attached: ', ...(task.attachments ?? []).flatMap((file, at) => [at > 0 && ', ', h('code', {}, exact(file))])),
    );
    // Before the press the text is what one reads; after it, the text was read and is folded.
    item.open = before && (index < FEW_TASKS || tasks.length <= FEW_TASKS);
    return { task, item, row: h('li', {}, item) };
  });
  const all = button('Open All', { class: 'link small' }, () => {
    for (const { item } of rows) {
      item.open = true;
    }
  });
  const said = h('div', { class: 'tasks-ahead', hidden: true });
  const element = h(
    'section',
    { class: 'change-tasks', 'aria-label': 'Tasks for an agent' },
    h('h4', {}, icon('chat'), h('span', {}, before ? `${plural(tasks.length, 'task')} for an agent, ${tasks.length === 1 ? 'in a chat of its own' : 'each in a chat of its own'}` : plural(tasks.length, 'task')), tasks.length > FEW_TASKS && all),
    before && h('p', { class: 'muted' }, 'No file is changed by this. An agent is told exactly the words below, works in the folder named, and asks before it changes anything there.'),
    said,
    h('ol', { class: 'task-list' }, ...rows.map(({ row }) => row)),
  );
  const tell = (how: readonly Handed[]): void => {
    // Before the press, a list in which every task simply starts needs no word beside each.
    const plain = before && how.every((one) => one.state === 'started' && one.already !== true);
    const ahead = before ? tasksAhead(how).text : undefined;
    said.hidden = ahead === undefined;
    set(said, ahead !== undefined && status(tasksAhead(how).tone === 'warn' ? 'warn' : 'info', ahead));
    rows.forEach(({ task, item, row }, index) => {
      const one = how[index];
      while (row.lastChild !== null && row.lastChild !== item) {
        row.lastChild.remove();
      }
      item.className = `task${before || one === undefined ? '' : ` ${one.state}`}`;
      if (one === undefined || plain) {
        return;
      }
      // What became of the task stands beside it, also while it is folded: a task that is with
      // no chat, or stands unsent in one, must not look like the ones that are at work.
      const chat = one.chat;
      const left = before || one.state !== 'started' || one.already === true;
      const waits = one.state === 'waiting' && !(before && made);
      const [sign, words] = handedWords(one, before, made);
      const copy = button('Copy the Task', { class: 'secondary small with-icon' }, () => copyText(copy, task.prompt), icon('copy'), 'Copy the Task');
      row.append(
        ...(left ? [h('p', { class: `task-handed ${one.already === true ? 'already' : one.state}` }, icon(sign), h('span', {}, words))] : []),
        ...(chat !== undefined || waits
          ? [
              h(
                'div',
                { class: 'task-ways' },
                chat !== undefined && button(`Show the chat for: ${task.title}`, { class: 'link small with-icon task-chat' }, () => ways.showChat(chat), icon('chat'), 'Show the Chat'),
                waits && one.why === 'elsewhere' && button('Open the Folder', { class: 'secondary small' }, () => ways.open({ path: task.cwd })),
                waits && copy,
              ),
            ]
          : []),
      );
    });
  };
  return { element, tell };
}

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
  /** Opens a place the program named, such as the folder a task is for. */
  open(place: Place): void;
  /** Brings a chat that came of a task to the front. */
  showChat(key: string): void;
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
  /** The look that is on the page, by what the program calls it. */
  private shown: string | undefined;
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
    this.shown = undefined;
    this.draw(this.head('Looking at what this would do\u2026', h('span', { class: 'spin' })), note !== undefined && status('info', note));
    let answer: Prepared | undefined;
    let ahead: readonly Handed[] = [];
    try {
      const answered = await this.asks.preview(this.request, this.folder);
      answer = readPrepared(answered);
      ahead = aheadOf(answered);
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
    this.show(answer, ahead, note);
  }

  private show(answer: Prepared, ahead: readonly Handed[], note?: string): void {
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
    const tasks = preview.tasks ?? [];
    const list = tasks.length > 0 ? taskList(tasks, this.host, true, this.request.kind === 'repo.startFromTemplate') : undefined;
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
    const actions = h('div', { class: 'form-actions' });
    const lookAgain = button('Look Again', { class: 'secondary' }, () => void this.look());
    const ask = blocked !== null && button('Ask Codevello', { class: 'quiet' }, () => this.host.askChat(`I wanted to: ${preview.title}. It is not possible right now.`, blocked, `Not possible: ${preview.title}`));
    const cancel = button(blocked === null ? 'Cancel' : 'Close', { class: 'quiet' }, () => this.close());
    /**
     * The buttons, and beside each task what would become of it, from what the window said
     * would start right now. A host that said nothing promises nothing: then the button is
     * the program's, and the answer after the press says how it went.
     */
    const lay = (now: readonly Handed[]): void => {
      const would = now.length === tasks.length ? now : [];
      const held = this.element.contains(document.activeElement) ? document.activeElement : null;
      list?.tell(would);
      const word = tasksAhead(would);
      const open = would.filter((one) => one.already === true);
      // Every task has its chat: the way leads there, and starting it once more is asked for in so many words.
      const lead = would.length > 0 && open.length === would.length;
      const only = would.length === 1 ? open[0]?.chat : undefined;
      // A new repository gets its folder by this, whether or not a chat can be opened for it.
      const makes = word.go === null && this.request.kind === 'repo.startFromTemplate';
      go.textContent = makes ? 'Create the Folder' : (word.go ?? preview.button);
      set(
        actions,
        preview.care === 'danger' && gentler,
        blocked !== null ? lookAgain : lead ? only !== undefined && button('Show the Chat', { class: 'primary with-icon change-lead' }, () => this.host.showChat(only), icon('chat'), 'Show the Chat') : (word.go !== null || makes) && go,
        preview.care !== 'danger' && gentler,
        blocked === null &&
          open.length > 0 &&
          button(`${open.length === 1 ? 'Start a Second Chat' : 'Start Second Chats'}${word.go === null ? '' : ' Too'}`, { class: 'secondary change-again', title: 'Starts every task, also one that has a chat open already.' }, (event) => void this.go(answer, undefined, event.currentTarget as HTMLButtonElement, true)),
        ask,
        cancel,
      );
      // The keys stay where they were: on the same button if it is still there, else on the change.
      if (held instanceof HTMLElement && document.activeElement !== held && (this.element.contains(held) || !held.isConnected) && this.element.isConnected) {
        (held.isConnected ? held : this.element).focus({ preventScroll: true });
      }
    };
    this.shown = answer.id;
    this.draw(
      this.head(preview.title),
      elsewhere !== undefined && h('p', { class: 'change-where' }, icon('repo'), h('span', {}, 'In another repository: ', h('code', { title: this.folder ?? '' }, exact(elsewhere)))),
      h('p', { class: `change-care ${preview.care}` }, icon(sign), h('span', {}, care)),
      note !== undefined && status('info', note),
      all,
      steps,
      more,
      list?.element,
      preview.warnings.length > 0 && h('ul', { class: 'change-warnings' }, ...preview.warnings.map((warning) => h('li', {}, icon('problem'), h('span', {}, ...worded(warning))))),
      h('p', { class: 'change-undo' }, icon('undo'), h('span', {}, ...(preview.undo === null ? [h('strong', {}, 'This cannot be taken back.')] : [h('strong', {}, 'To take it back: '), ...worded(preview.undo)]))),
      blocked !== null && h('div', { class: 'change-blocked', role: 'status' }, status('warn', h('strong', {}, 'Not now: '), ...worded(blocked))),
      this.fetchFirst(),
      needsName && preview.confirm !== null && h('div', { class: 'field change-confirm' }, h('label', { for: typedId, class: 'field-label' }, 'Type ', h('code', {}, exact(preview.confirm)), ' to go on'), typed),
      actions,
    );
    lay(ahead);
    if (list !== undefined && blocked === null) {
      // Chats close and folders open while a task is read. Whenever the page is come back to,
      // what would start is asked again, so that the button never counts what is no longer so.
      let said = JSON.stringify(ahead);
      const again = (): void => {
        if (this.closed || this.shown !== answer.id) {
          window.removeEventListener('focus', again);
          return;
        }
        if (this.running) {
          return;
        }
        void askAhead(answer.id).then(
          (answered) => {
            const now = aheadOf(answered);
            if (!this.closed && !this.running && this.shown === answer.id && JSON.stringify(now) !== said) {
              said = JSON.stringify(now);
              lay(now);
            }
          },
          // The look is too old to ask about: the press says so, and shows it anew.
          () => undefined,
        );
      };
      window.addEventListener('focus', again);
    }
    // Where the keys land: on the button only where a slip costs nothing. A task is longer
    // than a window, and its button stands below it: the keys land where the reading starts,
    // or the first thing in sight would be the button and none of the words it sends.
    if (needsName) {
      typed.focus();
    } else if (blocked === null && preview.care === 'safe' && list === undefined) {
      go.focus();
    } else if (list !== undefined) {
      this.element.focus({ preventScroll: true });
      // Only the part scrolls: the head of the page above it stays where it is.
      const panel = this.element.closest<HTMLElement>('.wb-panel');
      if (panel === null) {
        this.element.scrollIntoView({ block: 'start' });
      } else {
        panel.scrollTop += this.element.getBoundingClientRect().top - panel.getBoundingClientRect().top - 8;
      }
    } else {
      this.element.focus();
    }
  }

  /**
   * A look at a change of branches never asks the server: it goes by what was fetched last,
   * and says so in its steps. This is the quiet way to ask first, and then look again.
   * Not where that would be false: a change that asks the server itself when it runs, and
   * says so in its steps, or one the server plays no part in.
   */
  private fetchFirst(): HTMLElement | false {
    const kind = this.request.kind;
    if (!kind.startsWith('git.') || NOT_BY_LAST_FETCH.has(kind)) {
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

  /** `again` opens a chat also for a task that has one open already. */
  private async go(answer: Prepared, typed: string | undefined, go: HTMLButtonElement, again = false): Promise<void> {
    if (this.running) {
      return;
    }
    this.running = true;
    go.disabled = true;
    go.classList.add('busy');
    this.element.dataset['state'] = 'running';
    try {
      const answered = await askRun(answer.id, typed, again);
      const result = readOutcome(answered);
      this.running = false;
      this.finished(result, handedOf(answered));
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
    this.shown = undefined;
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

  private finished(result: Outcome, handed: readonly Handed[] = []): void {
    this.element.dataset['state'] = 'done';
    this.shown = undefined;
    const next = result.next;
    const url = result.url;
    const tasks = result.tasks ?? [];
    const how = tasks.map((_, index): Handed => handed[index] ?? { state: 'waiting' });
    // Where tasks were made, what counts is whether a chat has them: that is said, not assumed.
    const said = tasks.length === 0 ? undefined : tasksSaid(how);
    const short = said !== undefined && said.tone !== 'ok';
    const list = tasks.length > 0 ? taskList(tasks, this.host, false) : undefined;
    list?.tell(how);
    this.draw(
      h(
        'div',
        { class: `change-done${short ? ' partly' : ''}`, role: 'status' },
        short ? h('span', { class: 'state warn' }, icon('clock')) : h('span', { class: 'done-ring' }, tick()),
        h('span', { class: 'change-done-text' }, ...(said === undefined ? worded(result.text) : [said.text])),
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
      list?.element,
    );
    // The button that was pressed is gone with the look it belonged to. The keys stay with
    // the change, where what became of it is said, instead of with nothing. Only while the
    // page has them: somebody who went on to write elsewhere keeps writing there.
    if (document.hasFocus() && (document.activeElement === document.body || document.activeElement === null)) {
      this.element.focus({ preventScroll: true });
    }
    this.host.moved();
    this.done(result);
  }
}

/** Shows a change in `slot`. Only one is in sight at a time, so nothing is confirmed by mistake. */
/** Puts away the change that is open, if there is one. One that runs is not stopped by it. */
export function closeChange(): void {
  open?.close();
}

export function showChange(request: ActionRequest, slot: HTMLElement, host: ChangeHost, done: (outcome: Outcome) => void, folder?: string): Change {
  const from = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  open?.close();
  open = new Change(request, slot, host, done, from, undefined, folder);
  open.element.scrollIntoView({ block: 'nearest' });
  return open;
}
