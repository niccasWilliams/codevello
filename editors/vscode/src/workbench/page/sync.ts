// Here and on the server: which branches and tags are not the same on both sides, and the
// one step that puts each of them right. The program compares and says what can be done;
// this draws it. What differs stands first, each row with both sides next to each other.
// What is the same is folded away.

import type { ActionRequest, SyncAnswer, SyncEntry, SyncGroup, SyncSide, SyncState } from '../../shared/workbench';
import type { Failure } from '../../shared/workbenchMessages';
import { since } from '../../shared/workbenchWords';
import { button, exact, h, icon, type IconName, set, worded } from '../../webview/dom';
import { status } from '../../webview/parts';
import { calledOff, failureOf } from './host';
import { block, Drawn, reading, type Shell } from './shell';

type Kind = 'branch' | 'tag';

/** How many commits one side has that the other does not, in the words of that side. */
function extra(entry: SyncEntry, side: 'here' | 'there'): string {
  const amount = side === 'here' ? entry.ahead : entry.behind;
  return amount === 0 ? '' : `${amount} ${amount === 1 ? 'commit' : 'commits'} more`;
}

export class SyncView {
  readonly element = h('div', { class: 'sync-place' });
  private answer: SyncAnswer | undefined;
  private failure: Failure | undefined;
  private seq = 0;
  private readonly drawn = new Drawn();
  /** Where a change asked for from a row is shown: under the group of that row. */
  private readonly slot = h('div', { class: 'change-slot' });
  private slotAt: string | undefined;
  /** The folded groups the user opened. */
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
    const groups: readonly (readonly [Kind, SyncGroup])[] = [...answer.branches.map((group) => ['branch', group] as const), ...answer.tags.map((group) => ['tag', group] as const)];
    const loud = groups.filter(([, group]) => !group.quiet);
    const quiet = groups.filter(([, group]) => group.quiet);
    const asked = answer.basis === 'server';
    const sections = loud.map(([kind, group]) => this.group(kind, group, asked));
    const folds = quiet.map(([kind, group]) => this.fold(kind, group, asked));
    const slotHome = [...sections, ...folds].find((section) => section.dataset['key'] === this.slotAt);
    const top = h('div', { class: 'sync-top' }, this.summary(answer, loud.length));
    // A preview that is open stays where it was asked for, also when its group is gone by now.
    (slotHome ?? top).append(this.slot);
    set(
      this.element,
      block(
        'Here and on the server',
        top,
        ...sections,
        ...folds,
        ...answer.notes.map((note) => h('p', { class: 'muted sync-note' }, ...worded(note))),
      ),
    );
  }

  private again(): void {
    this.shell.sync(true).catch(() => undefined);
    this.refresh();
  }

  /** One sentence about the whole, and why the server was not asked if it was not. */
  private summary(answer: SyncAnswer, loud: number): HTMLElement {
    const unseen = answer.unseen;
    if (answer.basis === 'none') {
      return h('p', { class: 'muted' }, 'This repository has no server yet, so there is nothing to compare with.');
    }
    if (answer.basis === 'server') {
      const remote = answer.remote ?? 'the server';
      return loud === 0 ? status('ok', `Everything here is as on ${remote}.`) : h('p', { class: 'muted' }, 'Compared with what ', h('code', {}, exact(remote)), ' has right now. Each step is shown before it is made.');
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

  /**
   * One side of a row: a box that says where it is, and what is there. A side without the
   * name is an empty box, so that the gap shows before a word is read.
   */
  private side(kind: Kind, entry: SyncEntry, where: 'here' | 'there', asked: boolean, state: SyncState): HTMLElement {
    const side: SyncSide | undefined = where === 'here' ? entry.here : entry.there;
    const sign: IconName = where === 'here' ? 'folder' : 'server';
    const place = h('span', { class: 'sync-where' }, icon(sign), h('span', {}, where === 'here' ? 'Here' : asked ? 'Server' : 'Last fetch'), where === 'there' && !asked && h('span', { class: 'visually-hidden' }, ' from the server'));
    if (side === undefined) {
      return h('div', { class: 'sync-side none' }, h('div', { class: 'sync-line' }, place, h('span', { class: 'sync-absent' }, state === 'gone' && where === 'there' ? 'Deleted' : `No such ${kind}`)));
    }
    const more = kind === 'branch' ? extra(entry, where) : '';
    const age = side.date === undefined ? '' : since(side.date, Date.now());
    return h(
      'div',
      { class: `sync-side has${more === '' ? '' : ' more'}` },
      h('div', { class: 'sync-line' }, place, h('code', { title: side.commit }, side.commit.slice(0, 8)), more !== '' && h('strong', { class: 'sync-more' }, more)),
      (side.subject !== undefined || age !== '') && h('div', { class: 'sync-line sync-about' }, side.subject !== undefined && h('span', { class: 'sync-subject', title: side.subject }, exact(side.subject)), age !== '' && h('span', { class: 'sync-age muted' }, age)),
    );
  }

  private row(kind: Kind, entry: SyncEntry, asked: boolean, key: string, state: SyncState): HTMLElement {
    const ways = entry.ways.map((way, index) =>
      button(way.about, { class: index === 0 ? 'secondary small' : 'link' }, () => {
        this.slotAt = key;
        this.element.querySelector(`[data-key="${key}"]`)?.append(this.slot);
        this.change(way.action, this.slot);
      }, way.label),
    );
    return h(
      'li',
      { class: `sync-row${entry.current ? ' current' : ''}` },
      h(
        'div',
        { class: 'sync-name' },
        h('span', { class: 'row-title' }, icon(kind), h('code', { class: 'row-name', title: entry.name }, exact(entry.name)), entry.current && h('span', { class: 'tag' }, icon('check'), 'you are here')),
        // The whole rule is a pointer away, is read out in full, and stands in the preview of every step.
        entry.protected !== undefined && h('span', { class: 'lock-words', title: entry.protected }, icon('lock'), h('span', { 'aria-hidden': 'true' }, 'Protected'), h('span', { class: 'visually-hidden' }, entry.protected)),
        entry.note !== undefined && h('span', { class: 'sync-row-note muted' }, ...worded(entry.note)),
      ),
      this.side(kind, entry, 'here', asked, state),
      this.side(kind, entry, 'there', asked, state),
      h('div', { class: 'sync-ways' }, ...ways),
    );
  }

  private rows(kind: Kind, group: SyncGroup, asked: boolean, key: string): HTMLElement {
    return h(
      'ul',
      { class: 'sync-rows' },
      ...group.entries.map((entry) => this.row(kind, entry, asked, key, group.state)),
      group.more > 0 && h('li', { class: 'sync-row-more muted' }, `and ${group.more} more`),
    );
  }

  private group(kind: Kind, group: SyncGroup, asked: boolean): HTMLElement {
    const key = `${kind}-${group.state}`;
    const way = group.way;
    return h(
      'section',
      { class: `sync-group of-${kind} ${group.state}`, 'data-key': key },
      h(
        'div',
        { class: 'sync-group-head' },
        h('h4', { class: 'sync-said' }, group.text),
        way !== undefined &&
          button(way.about, { class: 'link' }, () => {
            this.slotAt = key;
            this.element.querySelector(`[data-key="${key}"]`)?.append(this.slot);
            this.change(way.action, this.slot);
          }, way.label),
      ),
      this.rows(kind, group, asked, key),
    );
  }

  /** What needs nothing done: one line that opens. */
  private fold(kind: Kind, group: SyncGroup, asked: boolean): HTMLElement {
    const key = `${kind}-${group.state}`;
    const fold = h('details', { class: `sync-fold of-${kind} ${group.state}`, 'data-key': key }, h('summary', {}, icon('chevron'), h('span', {}, group.text)), this.rows(kind, group, asked, key));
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
