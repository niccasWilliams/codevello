// Here and on the server: which branches and tags are not the same on both sides, and the
// one step that puts each of them right. The program compares, orders and says what can be
// done; this draws it as one list for branches and one for tags. A row is a line: the state
// as a sign with a word, the name, both sides next to each other, and the step. What is the
// same is folded away, and what a row knows beyond its line opens below it.

import type { ActionRequest, SyncAnswer, SyncEntry, SyncGroup, SyncSide, SyncState } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { plural, since } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { status } from '../../webview/parts';
import { calledOff, failureOf } from './host';
import { block, Drawn, reading, type Shell } from './shell';

type Kind = 'branch' | 'tag';

/** A state is never a colour alone: each has a sign, and the program gives the word. */
const SIGN: Readonly<Record<SyncState, IconName>> = {
  same: 'check',
  onlyHere: 'folder',
  onlyThere: 'server',
  differs: 'diff',
  ahead: 'send',
  behind: 'insert',
  diverged: 'problem',
  unfetched: 'insert',
  gone: 'cross',
  unknown: 'question',
};

/** How many commits one side has that the other does not. */
function extra(entry: SyncEntry, side: 'here' | 'there'): number {
  return side === 'here' ? entry.ahead : entry.behind;
}

export class SyncView {
  readonly element = h('div', { class: 'sync-place' });
  private answer: SyncAnswer | undefined;
  private failure: Failure | undefined;
  private seq = 0;
  private readonly drawn = new Drawn();
  /** Where a change asked for from a row is shown: under that row. */
  private readonly slot = h('div', { class: 'change-slot' });
  private slotAt: string | undefined;
  /** The folded groups and the rows the user opened. */
  private readonly opened = new Set<string>();

  constructor(
    private readonly shell: Shell,
    private readonly change: (request: ActionRequest, slot: HTMLElement) => void,
  ) {}

  /** Asks what the shell knows. The answer is shared with the head, so the server is asked once. */
  refresh(): void {
    const seq = ++this.seq;
    if (this.answer === undefined && this.failure === undefined) {
      set(this.element, block('Here and on the server', reading('what the server has')));
    }
    this.shell.sync().then(
      (answer) => {
        if (seq === this.seq) {
          [this.answer, this.failure] = [answer, undefined];
          this.draw();
        }
      },
      (error: unknown) => {
        if (seq === this.seq && !calledOff(error)) {
          [this.answer, this.failure] = [undefined, failureOf(error)];
          this.draw();
        }
      },
    );
  }

  /** Another repository, or a program that knows nothing of this: nothing of before stays. */
  forget(): void {
    this.seq += 1;
    [this.answer, this.failure] = [undefined, undefined];
    this.drawn.forget();
    set(this.element);
  }

  private draw(): void {
    if (!this.drawn.changed(this.answer, this.failure, this.shell.gitlab()?.signedIn)) {
      return;
    }
    const failure = this.failure;
    if (failure !== undefined) {
      // A program that is older than this page does not know the question. Nothing is missing then.
      const quiet = failure.reason === 'unsupported' || failure.reason === 'no_repository' || failure.reason === 'no_git' || failure.reason === 'untrusted' || failure.reason === 'stopped';
      set(this.element, !quiet && block('Here and on the server', h('div', { class: 'working-line' }, status('warn', ...worded(failure.message)), button('Try Again', { class: 'link' }, () => this.again()))));
      return;
    }
    const answer = this.answer;
    if (answer === undefined) {
      return;
    }
    const asked = answer.basis === 'server';
    const lists = [this.list('branch', answer.branches, asked), this.list('tag', answer.tags, asked)];
    const top = h('div', { class: 'sync-top' }, this.summary(answer));
    set(this.element, block('Here and on the server', top, ...lists, ...answer.notes.map((note) => h('p', { class: 'muted sync-note' }, ...worded(note)))));
    // A preview that is open stays where it was asked for, also when its row is gone by now.
    (this.home() ?? top).append(this.slot);
  }

  /** The row a preview was asked from, if it is still there. */
  private home(): Element | undefined {
    const at = this.slotAt;
    return at === undefined ? undefined : [...this.element.querySelectorAll<HTMLElement>('.sync-row')].find((row) => row.dataset['key'] === at);
  }

  private again(): void {
    this.shell.sync(true).catch(() => undefined);
    this.refresh();
  }

  /** One sentence about the whole, and why the server was not asked if it was not. */
  private summary(answer: SyncAnswer): HTMLElement {
    const unseen = answer.unseen;
    if (answer.basis === 'none') {
      return h('p', { class: 'muted' }, 'This repository has no server yet, so there is nothing to compare with.');
    }
    if (answer.basis === 'server') {
      const remote = h('code', {}, exact(answer.remote ?? 'the server'));
      if (answer.differences === 0) {
        return status('ok', 'Everything here is as on ', remote, '.');
      }
      return h(
        'p',
        { class: 'sync-lead' },
        h('strong', {}, answer.differences === 1 ? '1 name is not the same' : `${answer.differences} names are not the same`),
        ' here and on ',
        remote,
        '. ',
        h('span', { class: 'muted' }, 'Asked just now. Every step is shown before it is made.'),
      );
    }
    const age = answer.lastFetch === undefined ? '' : since(answer.lastFetch, Date.now());
    const reason = unseen?.reason ?? '';
    const way =
      reason === 'signed_out'
        ? button('Sign In', { class: 'secondary' }, () => this.shell.signIn())
        : reason === 'forbidden' || reason === 'not_found'
          ? button('Use Another Token', { class: 'secondary' }, () => this.shell.signIn())
          : reason === 'no_remote'
            ? false
            : button('Try Again', { class: 'secondary' }, () => this.again());
    return h(
      'div',
      { class: 'notice sync-unseen' },
      status(reason === 'signed_out' || reason === 'no_remote' ? 'info' : 'warn', ...worded(unseen?.message !== undefined && unseen.message !== '' ? unseen.message : 'The server was not asked.')),
      h('p', { class: 'muted' }, age === '' ? 'This machine has not fetched yet, so nothing is known about the server.' : `Below is what this machine knew when it last fetched, ${age}.`),
      way !== false && h('div', { class: 'form-actions' }, way),
    );
  }

  /** All branches, or all tags: what differs as rows, the most pressing first, the rest folded. */
  private list(kind: Kind, groups: readonly SyncGroup[], asked: boolean): HTMLElement | false {
    if (groups.length === 0) {
      return false;
    }
    const loud = groups.filter((group) => !group.quiet);
    const differing = loud.reduce((sum, group) => sum + group.entries.length + group.more, 0);
    const title = kind === 'branch' ? 'Branches' : 'Tags';
    const ways = loud.flatMap((group) => (group.way === undefined ? [] : [group.way]));
    const there = asked ? 'Server' : 'Last fetch';
    return h(
      'section',
      { class: `sync-list of-${kind}`, 'aria-label': `${title} here and on the server` },
      h(
        'div',
        { class: 'sync-list-head' },
        h('h4', { class: 'sync-title' }, icon(kind), title, loud.length > 0 && h('span', { class: 'sync-count' }, asked ? `${differing} ${differing === 1 ? 'differs' : 'differ'}` : `${differing} differed`)),
        // Every cell says its side to a screen reader itself. These two are for the eye.
        loud.length > 0 && h('span', { class: 'sync-col', 'aria-hidden': 'true' }, icon('folder'), 'Here'),
        loud.length > 0 && h('span', { class: 'sync-col', 'aria-hidden': 'true' }, icon('server'), there),
        h('span', { class: 'sync-list-ways' }, ...ways.map((way) => button(way.about, { class: 'link' }, () => this.ask(`${kind}:`, way.action), way.label))),
      ),
      loud.length > 0 &&
        h(
          'ul',
          { class: 'sync-rows' },
          ...loud.flatMap((group) => [...group.entries.map((entry) => this.row(kind, entry, group, asked)), group.more > 0 && h('li', { class: 'sync-row-more muted' }, `and ${group.more} more: ${group.text}`)]),
        ),
      ...groups.filter((group) => group.quiet).map((group) => this.fold(kind, group, asked)),
    );
  }

  /** Shows a change under the row it was asked from. */
  private ask(key: string, action: ActionRequest): void {
    this.slotAt = key;
    (this.home() ?? this.element.querySelector('.sync-top'))?.append(this.slot);
    this.change(action, this.slot);
  }

  /**
   * One side of a row: a box that says where it is, and what is there. A side without the
   * name is an empty box, so that the gap shows before a word is read.
   */
  private side(kind: Kind, entry: SyncEntry, where: 'here' | 'there', asked: boolean, state: SyncState): HTMLElement {
    const side: SyncSide | undefined = where === 'here' ? entry.here : entry.there;
    const name = where === 'here' ? 'Here' : asked ? 'Server' : 'Last fetch';
    const place = h('span', { class: 'sync-where' }, icon(where === 'here' ? 'folder' : 'server'), h('span', { class: 'sync-where-name' }, name, h('span', { class: 'visually-hidden' }, ': ')));
    if (side === undefined) {
      return h('div', { class: 'sync-side none' }, place, h('span', { class: 'sync-absent' }, state === 'gone' && where === 'there' ? 'deleted' : 'none'));
    }
    const more = kind === 'branch' ? extra(entry, where) : 0;
    const about = [side.subject ?? '', side.date === undefined ? '' : since(side.date, Date.now())].filter((part) => part !== '').join(', ');
    return h(
      'div',
      { class: `sync-side has${more === 0 ? '' : ' more'}`, title: `${name}: ${side.commit.slice(0, 8)}${about === '' ? '' : ` ${about}`}` },
      place,
      h('code', {}, side.commit.slice(0, 8)),
      more > 0 && h('strong', { class: 'sync-more' }, `+${more}`, h('span', { class: 'visually-hidden' }, more === 1 ? ' commit the other side does not have' : ' commits the other side does not have')),
    );
  }

  /** What a row knows beyond its line: what each side names, and the rule that protects it. */
  private detail(kind: Kind, entry: SyncEntry, asked: boolean, state: SyncState, id: string, open: boolean): HTMLElement {
    const line = (where: 'here' | 'there'): HTMLElement => {
      const side = where === 'here' ? entry.here : entry.there;
      const name = where === 'here' ? 'Here' : asked ? 'On the server' : 'At the last fetch';
      const more = kind === 'branch' ? extra(entry, where) : 0;
      const other = where === 'here' ? 'the server does not have' : 'are not here';
      const said =
        side === undefined
          ? [state === 'gone' && where === 'there' ? 'Deleted. It was there before.' : `No ${kind} of this name.`]
          : [h('code', { title: side.commit }, side.commit.slice(0, 10)), ' ', exact(side.subject ?? ''), side.date !== undefined && h('span', { class: 'muted' }, ` \u00b7 ${since(side.date, Date.now())}`), more > 0 && h('span', { class: 'muted' }, ` \u00b7 ${plural(more, 'commit')} that ${other}`)];
      return h('div', { class: 'sync-detail-line' }, h('dt', {}, icon(where === 'here' ? 'folder' : 'server'), name), h('dd', {}, ...said));
    };
    const detail = h('dl', { class: 'sync-detail', id }, line('here'), line('there'), entry.protected !== undefined && h('div', { class: 'sync-detail-line' }, h('dt', {}, icon('lock'), 'Rule'), h('dd', {}, ...worded(entry.protected))));
    detail.hidden = !open;
    return detail;
  }

  private row(kind: Kind, entry: SyncEntry, group: SyncGroup, asked: boolean): HTMLElement {
    const key = `${kind}:${entry.name}`;
    const state = group.state;
    const id = `sync-${kind}-${state}-${Array.from(entry.name, (letter) => letter.codePointAt(0)?.toString(36) ?? '').join('')}`;
    const detail = this.detail(kind, entry, asked, state, id, this.opened.has(key));
    const ways = entry.ways.map((way, index) => button(way.about, { class: index === 0 ? 'secondary small' : 'link' }, () => this.ask(key, way.action), way.label));
    const row = h('li', { class: `sync-row of-${kind} ${state}${entry.current ? ' current' : ''}${group.quiet ? ' quiet' : ''}`, 'data-key': key });
    const toggle = button(`What ${entry.name} is on each side`, { class: 'icon-btn sync-toggle', 'aria-expanded': String(!detail.hidden), 'aria-controls': id }, () => {
      detail.hidden = !detail.hidden;
      toggle.setAttribute('aria-expanded', String(!detail.hidden));
      row.classList.toggle('open', !detail.hidden);
      if (detail.hidden) {
        this.opened.delete(key);
      } else {
        this.opened.add(key);
      }
    }, icon('chevron'));
    row.classList.toggle('open', !detail.hidden);
    row.append(
      // The word of the program, with the whole sentence a pointer away.
      h('span', { class: 'sync-state', title: group.text }, icon(SIGN[state]), h('span', {}, group.label === '' ? group.text : group.label)),
      h(
        'div',
        { class: 'sync-name' },
        icon(kind),
        h('code', { class: 'row-name', title: entry.name }, exact(entry.name)),
        // The name alone has little room here: where one is, is a sign, and said to whoever cannot see it.
        entry.current && h('span', { class: 'tag sync-current', title: 'You are on this branch' }, icon('check'), h('span', { class: 'visually-hidden' }, 'you are here')),
        // The whole rule is read out in full, opens with the row, and stands in the preview of every step.
        entry.protected !== undefined && h('span', { class: 'lock-words', title: entry.protected }, icon('lock'), h('span', { class: 'visually-hidden' }, entry.protected)),
      ),
      this.side(kind, entry, 'here', asked, state),
      this.side(kind, entry, 'there', asked, state),
      h('div', { class: 'sync-ways' }, h('div', { class: 'sync-steps' }, ...ways), toggle),
    );
    if (entry.note !== undefined) {
      row.append(h('p', { class: 'sync-row-note muted' }, icon('info'), h('span', {}, ...worded(entry.note))));
    }
    row.append(detail);
    return row;
  }

  /** What needs nothing done: one line that opens. */
  private fold(kind: Kind, group: SyncGroup, asked: boolean): HTMLElement {
    const key = `${kind}-${group.state}`;
    const rows = h('ul', { class: 'sync-rows' }, ...group.entries.map((entry) => this.row(kind, entry, group, asked)), group.more > 0 && h('li', { class: 'sync-row-more muted' }, `and ${group.more} more`));
    const fold = h('details', { class: `sync-fold of-${kind} ${group.state}`, 'data-key': key }, h('summary', {}, icon('chevron'), h('span', {}, group.text)), rows);
    fold.open = this.opened.has(key);
    fold.addEventListener('toggle', () => {
      if (fold.open) {
        this.opened.add(key);
      } else {
        this.opened.delete(key);
      }
    });
    return fold;
  }
}
