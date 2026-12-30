// The conversation: prompts, answers, tool calls, and the decisions asked of the user.

import { type Picture, sizeText } from '../shared/attachments';
import { plural, took } from '../shared/format';
import type { InlineDiff } from '../shared/inlineDiff';
import { type Approval, APPROVAL_GUARD_MS, type Change, type ChangedFile, type Item, type Proposal } from '../shared/model';
import { sameFileNote } from '../shared/openChats';
import { goingOn, spanned, stepsLine } from '../shared/steps';
import { send } from './api';
import { pictureUrl } from './attach';
import { columnsOf, diffBlock, showChange } from './diffView';
import { add, button, copyText, h, icon, iconButton, type IconName, worded } from './dom';
import { showPicture } from './lightbox';
import { exact, grown, pathParts, Prose } from './render';

type Tool = Extract<Item, { kind: 'tool' }>;
type Question = Extract<Item, { kind: 'question' }>;
type Changes = Extract<Item, { kind: 'changes' }>;

const GUARD_MS = APPROVAL_GUARD_MS;
/** How long "allow for the session" waits for its second press. */
const ARMED_MS = 5_000;
/** Within this distance from the end, new content keeps the view at the end. */
const STICK_PX = 48;
/** A list of changed files this long or shorter is shown without being asked for. */
const FILES_SHOWN = 4;
/** How many lines of a change a step shows when it is opened, before more are asked for. */
const STEP_LINES = 80;
/** The same where a change waits for its answer: few enough to leave the answers in sight below. */
const APPROVAL_LINES = 16;

/** Counts what is asked of the host, across chats: an answer to an earlier chat names no item of this one. */
let asked = 0;

interface Guard {
  readonly readyAt: number;
  seenEnd: boolean;
  /** Until when each choice that holds for the session waits for its second press, by its id. */
  readonly armed: Map<string, number>;
}

/** Said on the line of a call. An allowed call says so by having run. */
/** How a step that was not run ended, said beside it. */
const REFUSED: Readonly<Record<string, string>> = { denied: 'Denied', cancelled: 'Not answered' };

const APPROVAL_SIGN: Readonly<Record<Approval['kind'], IconName>> = { command: 'terminal', edit: 'pencil', mcp: 'plug', other: 'shield' };

function isOpen(item: Item): boolean {
  return item.kind === 'tool' ? item.approval !== undefined && item.approval.outcome === undefined : item.kind === 'question' && item.answer === undefined;
}

/** Whether an answer can hold beyond this chat, as for reading in another repository. */
function keeps(approval: Approval): boolean {
  return approval.choices.some((choice) => choice.id === 'allow-always');
}

/**
 * A step that is over, went well and changed no file. Several of them between two things
 * the agent said are one line until they are asked for; what failed, what changed a file
 * and what still runs stays in sight.
 */
function folds(item: Item | undefined): item is Tool {
  return (
    item?.kind === 'tool' &&
    item.status === 'done' &&
    item.toolKind !== 'edit' &&
    item.diff === undefined &&
    item.proposal === undefined &&
    (item.approval === undefined || item.approval.outcome === 'allowed' || item.approval.outcome === 'allowed-session')
  );
}

/** What goes on right now, for the line below the conversation. */
export interface Activity {
  /** In plain words, such as `Running npm test`. */
  readonly what: string;
  /** Since when, by the clock of the extension host, where that is known. */
  readonly since?: number;
  /** How many other steps run at the same time. */
  readonly more?: number;
}

/** A row opens with the arrow to the right and closes with the one to the left, as a tree does. */
function arrows(toggle: HTMLElement): void {
  toggle.addEventListener('keydown', (event) => {
    const open = toggle.getAttribute('aria-expanded') === 'true';
    if ((event.key === 'ArrowRight' && !open) || (event.key === 'ArrowLeft' && open)) {
      event.preventDefault();
      toggle.click();
    }
  });
}

/** `Edit src/a/b.ts` as the verb and the path, the path in parts. Anything else as it is. */
function titled(title: string): Node[] {
  const split = /^(\S+)\s+(\S*[\\/]\S*)$/.exec(title);
  if (split === null) {
    const whole = h('span', { class: 'what' });
    whole.appendChild(exact(title));
    return [whole];
  }
  return [h('span', { class: 'verb' }, `${split[1] ?? ''}\u00a0`), ...pathParts(split[2] ?? '')];
}

function stats(diff: { readonly additions?: number; readonly deletions?: number }): HTMLElement | false {
  if (diff.additions === undefined && diff.deletions === undefined) {
    return false;
  }
  const [added, removed] = [diff.additions ?? 0, diff.deletions ?? 0];
  // A side on which nothing happened is left out: `+22` says a new file better than `+22 −0`.
  return h(
    'span',
    { class: 'stats', role: 'img', 'aria-label': `${plural(added, 'line')} added, ${removed} removed` },
    (added > 0 || removed === 0) && h('span', { class: 'added' }, `+${added}`),
    removed > 0 && h('span', { class: 'removed' }, `\u2212${removed}`),
  );
}

export class TranscriptView {
  readonly element = h('div', { class: 'transcript', role: 'log', 'aria-label': 'Conversation' });
  private readonly items = new Map<string, Item>();
  private order: string[] = [];
  private readonly nodes = new Map<string, HTMLElement>();
  /** The line that stands for several steps in a row, by the id of the first of them. */
  private readonly groups = new Map<string, HTMLElement>();
  /** The line each folded step stands behind, by the id of the step. */
  private readonly memberOf = new Map<string, string>();
  private readonly expanded = new Set<string>();
  private readonly guards = new Map<string, Guard>();
  /** Pictures that are asked for once they come near what is in sight. */
  private readonly pictureWaits = new WeakMap<Element, () => void>();
  private readonly pictureSeen = new IntersectionObserver(
    (entries) => {
      for (const entry of entries.filter((candidate) => candidate.isIntersecting)) {
        this.pictureSeen.unobserve(entry.target);
        this.pictureWaits.get(entry.target)?.();
      }
    },
    { rootMargin: '400px' },
  );
  /** The approvals whose command does not fit its line, by their request. */
  private readonly clipped = new Set<string>();
  /** The lines of the changes that were asked for, by the item of each; `null` where the host has none. */
  private readonly diffs = new Map<string, InlineDiff | null>();
  /** What was asked of the host and is not answered yet: the item, by the number of the question. */
  private readonly diffWaits = new Map<number, string>();
  /** The changes the host said something new of since their lines were asked for. */
  private readonly diffStale = new Set<string>();
  /** How many characters a line of a change holds where it waits and its lines wrap, once one was laid out. */
  private columns: number | undefined;
  /** How wide the chat was when that was last looked at. */
  private width = 0;
  private readonly stale = new Set<string>();
  /** The text of answers and thoughts on screen, each of which grows in place. */
  private readonly prose = new Map<string, Prose>();
  private frameRequested = false;
  private readonly seen: IntersectionObserver;
  /** The end of the conversation was in sight when the view last moved or was drawn. */
  private pinned = true;
  /** The user moved away from the end, and stays away until back at it. */
  private held = false;
  /** Where the view stood when it last moved, by which a move upwards is known. */
  private lastTop = 0;
  private readonly room: ResizeObserver;
  /** Something arrived below while the end was out of sight. */
  private unseen = false;
  /** The newest prompt or text of an answer. */
  private current: HTMLElement | undefined;
  /** Told when the end goes out of sight or comes back, and whether something new is below. */
  onPinned: (pinned: boolean, unseen: boolean) => void = () => undefined;

  constructor(
    private readonly scroller: HTMLElement,
    private readonly announce: (text: string) => void,
  ) {
    this.seen = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const requestId = (entry.target as HTMLElement).dataset['request'];
          const guard = requestId === undefined ? undefined : this.guards.get(requestId);
          if (entry.isIntersecting && guard !== undefined && !guard.seenEnd) {
            guard.seenEnd = true;
            this.seen.unobserve(entry.target);
            this.redrawApproval(requestId);
          }
        }
      },
      { root: scroller, threshold: 1 },
    );
    // Whoever moves up wants to read there: the view lets go at once, however little it
    // was moved, and follows again only from the end. Only a move upwards lets go. A
    // report of a move comes a frame late, and by then the room may have changed, as it
    // does when the prompt appears: that is no move, and the view stays at the end.
    scroller.addEventListener(
      'wheel',
      (event) => {
        if (event.deltaY < 0 && this.scroller.scrollTop > 0) {
          this.held = true;
          this.pin(false);
        }
      },
      { passive: true },
    );
    scroller.addEventListener(
      'scroll',
      () => {
        const top = this.scroller.scrollTop;
        const up = top < this.lastTop - 1;
        this.lastTop = top;
        if (this.atEnd()) {
          if (this.distance() < 4) {
            this.held = false;
          }
          this.pin(!this.held);
        } else if (up) {
          this.pin(false);
        } else if (this.pinned) {
          this.follow();
        }
      },
      { passive: true },
    );
    // A view that showed the end still shows it when its room changes: the side bar is
    // made narrower, the prompt grows by a line. So does what is in it: an item that was
    // out of sight has only an estimated height until it is drawn, and grows then. Without
    // this an approval could stay below the edge, where its buttons do not act.
    this.room = new ResizeObserver(() => {
      if (this.element.clientWidth !== this.width) {
        // A change that waits is wrapped to the width there is now.
        this.width = this.element.clientWidth;
        for (const [id, node] of this.nodes) {
          if (node.querySelector('.diff.wraps') !== null) {
            this.fit(id);
          }
        }
      }
      if (this.pinned) {
        this.follow();
        this.held = false;
      }
    });
    this.watchRoom();
  }

  /**
   * An observer tells of a size only if it differs from the last one it told. A chat that is
   * drawn anew has estimated heights first and may end up as high as it was, all in one frame:
   * watched from the beginning, its size is told in any case.
   */
  private watchRoom(): void {
    this.room.disconnect();
    this.room.observe(this.scroller);
    this.room.observe(this.element);
  }

  private distance(): number {
    return this.scroller.scrollHeight - this.scroller.scrollTop - this.scroller.clientHeight;
  }

  private atEnd(): boolean {
    return this.distance() < STICK_PX;
  }

  private pin(pinned: boolean): void {
    const unseen = pinned ? false : this.unseen;
    if (pinned !== this.pinned || unseen !== this.unseen) {
      this.pinned = pinned;
      this.unseen = unseen;
      this.onPinned(pinned, unseen);
    }
  }

  /** Nothing was said yet. A notice alone, such as why this is a new chat, is no conversation. */
  get empty(): boolean {
    for (const item of this.items.values()) {
      if (item.kind !== 'notice') {
        return false;
      }
    }
    return true;
  }

  private follow(): void {
    this.scroller.scrollTop = this.scroller.scrollHeight;
    this.lastTop = this.scroller.scrollTop;
  }

  /** Shows the end of the conversation, which is where it goes on. */
  toEnd(): void {
    this.watchRoom();
    this.follow();
    this.held = false;
    this.pin(true);
  }

  /** Something in the chat waits for the user: an approval or a question. */
  get waiting(): boolean {
    for (const item of this.items.values()) {
      if (isOpen(item)) {
        return true;
      }
    }
    return false;
  }

  /** While an answer is written, it is not offered as a whole yet. */
  setRunning(running: boolean): void {
    this.element.classList.toggle('is-running', running);
  }

  reset(items: readonly Item[]): void {
    this.items.clear();
    this.order = [];
    this.nodes.clear();
    this.groups.clear();
    this.memberOf.clear();
    // The ids start over with every chat, so what was open in the last one says nothing here.
    this.expanded.clear();
    this.stale.clear();
    this.prose.clear();
    this.diffs.clear();
    this.diffWaits.clear();
    this.diffStale.clear();
    this.element.replaceChildren();
    for (const item of items) {
      this.append(item, false);
    }
    this.count();
    this.toEnd();
  }

  /** How many items the view holds, for whoever checks that all of a chat arrived. */
  private count(): void {
    this.element.dataset['items'] = String(this.items.size);
  }

  apply(changes: readonly Change[]): void {
    const follow = this.pinned;
    for (const change of changes) {
      if (change.type === 'append') {
        this.append(change.item, true);
        continue;
      }
      if (change.type === 'remove') {
        this.remove(change.id);
        continue;
      }
      const item = this.items.get(change.id);
      if (item === undefined) {
        continue;
      }
      if (change.type === 'delta') {
        if (item.kind === 'assistant' || item.kind === 'thought') {
          this.items.set(item.id, { ...item, text: item.text + change.text });
          this.redrawSoon(item.id);
        }
      } else {
        const next = { ...item, ...change.patch } as Item;
        this.items.set(item.id, next);
        if (change.patch.diff !== undefined && this.diffs.has(item.id)) {
          // Shown until the host has answered again: mostly it is the same change, now written.
          this.diffStale.add(item.id);
        }
        if (!this.outputGrew(item, next, Object.keys(change.patch))) {
          this.redraw(item.id);
        }
        if (next.kind === 'tool') {
          this.arrange(item.id);
        }
      }
    }
    this.count();
    this.settleScroll(follow);
  }

  /**
   * What the agent is doing right now: the step that runs, or what it writes. Several
   * steps can run at once: then the one that has run longest is named, with its time, and
   * the others are counted.
   */
  activity(): Activity | undefined {
    const running: Tool[] = [];
    for (const id of [...this.order].reverse()) {
      const item = this.items.get(id);
      if (item?.kind === 'user') {
        break;
      }
      if (item?.kind === 'tool' && item.status === 'running') {
        running.unshift(item);
      }
    }
    const [first, ...others] = running.sort((a, b) => (a.startedAt ?? 0) - (b.startedAt ?? 0));
    if (first !== undefined) {
      return { what: goingOn(first), ...(others.length === 0 ? {} : { more: others.length }), ...(first.startedAt === undefined ? {} : { since: first.startedAt }) };
    }
    const last = this.items.get(this.order[this.order.length - 1] ?? '');
    return last?.kind === 'thought' ? { what: 'Thinking' } : last?.kind === 'assistant' ? { what: 'Writing' } : last?.kind === 'user' ? { what: 'Waiting for the model' } : undefined;
  }

  /** At the end the view follows; elsewhere it stays where the user reads and says there is more. */
  private settleScroll(follow: boolean): void {
    if (follow) {
      this.follow();
    } else if (!this.unseen && this.distance() > STICK_PX) {
      this.unseen = true;
      this.onPinned(false, true);
    }
  }

  private append(item: Item, live: boolean): void {
    this.items.set(item.id, item);
    this.order.push(item.id);
    const node = this.draw(item);
    this.nodes.set(item.id, node);
    this.element.appendChild(node);
    if (item.kind === 'tool') {
      this.arrange(item.id);
    }
    if (item.kind === 'user' || item.kind === 'assistant') {
      if (item.kind === 'assistant') {
        // Only the last text of an answer offers the answer as a whole.
        const from = this.order.findLastIndex((id) => this.items.get(id)?.kind === 'user');
        for (const id of this.order.slice(from + 1, -1)) {
          this.nodes.get(id)?.classList.remove('last-answer');
        }
        node.classList.add('last-answer');
      }
      this.current?.classList.remove('current');
      this.current = node;
      node.classList.add('current');
    }
    if (live && item.kind === 'question' && item.answer === undefined) {
      this.announce(`Codevello asks: ${item.question}`);
      this.offerQuestion(node);
    }
  }

  /** Takes an item out. Only texts, notices and lists of changes go, which stand for themselves. */
  private remove(id: string): void {
    const node = this.nodes.get(id);
    this.items.delete(id);
    this.nodes.delete(id);
    this.prose.delete(id);
    this.stale.delete(id);
    this.diffs.delete(id);
    this.diffStale.delete(id);
    if (node !== undefined && this.current === node) {
      this.current = undefined;
    }
    const at = this.order.indexOf(id);
    this.order = this.order.filter((member) => member !== id);
    node?.remove();
    // What stood on either side of it may now be one row of steps.
    this.arrange(this.order[at - 1] ?? '');
    this.arrange(this.order[at] ?? '');
  }

  /**
   * A question takes the keys only from someone who is here and writes nothing: then the
   * digits answer it. Whoever is typing, or is elsewhere in the editor, is left alone.
   */
  private offerQuestion(node: HTMLElement): void {
    const active = document.activeElement;
    const idle = active instanceof HTMLTextAreaElement ? active.value.trim() === '' : active === document.body || active === this.scroller;
    if (document.hasFocus() && idle && this.pinned) {
      node.focus({ preventScroll: true });
    }
  }

  /** Streamed text arrives in many small pieces; it is drawn once per frame. */
  private redrawSoon(id: string): void {
    this.stale.add(id);
    if (this.frameRequested) {
      return;
    }
    this.frameRequested = true;
    requestAnimationFrame(() => {
      this.frameRequested = false;
      const follow = this.pinned;
      for (const stale of this.stale) {
        // Only the text grows: the item stays, and so does everything in it that did not change.
        this.prose.get(stale)?.update(this.text(stale));
      }
      this.stale.clear();
      this.settleScroll(follow);
    });
  }

  /**
   * A running command reports its output several times a second, each time all of it.
   * Then only the output is brought up to date, in place: the row with its buttons stays,
   * and so do a selection in what was already there and the place scrolled to.
   */
  private outputGrew(before: Item, after: Item, changed: readonly string[]): boolean {
    if (before.kind !== 'tool' || after.kind !== 'tool' || changed.some((field) => field !== 'detail')) {
      return false;
    }
    const [old, now] = [before.detail.trim(), after.detail.trim()];
    if (old === '' || now === '') {
      // The row gains or loses the part that opens, so it is drawn as a whole.
      return false;
    }
    const body = this.expanded.has(after.id) ? this.nodes.get(after.id)?.querySelector<HTMLElement>(':scope > pre.row-body') : undefined;
    if (body === undefined || body === null || old === now) {
      return true;
    }
    const atEnd = body.scrollHeight - body.scrollTop - body.clientHeight < 8;
    const place = body.scrollTop;
    const fresh = body.cloneNode(false);
    fresh.appendChild(exact(now));
    grown(body, fresh);
    body.scrollTop = atEnd ? body.scrollHeight : place;
    return true;
  }

  private text(id: string): string {
    const item = this.items.get(id);
    return item?.kind === 'assistant' || item?.kind === 'thought' ? item.text : '';
  }

  /** An element whose Markdown follows the text of an item. */
  private written(id: string, element: HTMLElement): HTMLElement {
    const prose = new Prose(element);
    prose.update(this.text(id));
    this.prose.set(id, prose);
    return element;
  }

  private redraw(id: string): void {
    const item = this.items.get(id);
    const old = this.nodes.get(id);
    if (item === undefined || old === undefined) {
      return;
    }
    const focused = old.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset['focus'] : undefined;
    const hadFocus = old === document.activeElement;
    // How far the lines of a change were moved sideways, which a new drawing would forget.
    const moved = old.querySelector('.diff-scroll')?.scrollLeft;
    const node = this.draw(item);
    for (const kept of ['last-answer', 'current']) {
      node.classList.toggle(kept, old.classList.contains(kept));
    }
    this.nodes.set(id, node);
    if (this.current === old) {
      this.current = node;
    }
    old.replaceWith(node);
    const lines = node.querySelector('.diff');
    if (moved === undefined && lines !== null) {
      // Lines that were not there before begin at what they are about.
      showChange(lines);
    } else if (moved !== undefined && moved > 0) {
      node.querySelector('.diff-scroll')?.scrollTo({ left: moved });
    }
    if (focused !== undefined) {
      node.querySelector<HTMLElement>(`[data-focus="${focused}"]`)?.focus();
    } else if (hadFocus && node.tabIndex === -1) {
      node.focus({ preventScroll: true });
    }
  }

  /**
   * Whoever opens a long row at the end reads there: it stays, and the end is let go.
   * Closing it can bring the end back without a move that would be reported.
   */
  private folded(): void {
    if (this.pinned && !this.atEnd()) {
      this.held = true;
      this.pin(false);
    } else if (!this.pinned && this.distance() < 4) {
      this.toEnd();
    }
  }

  private redrawApproval(requestId: string | undefined): void {
    for (const item of this.items.values()) {
      if (item.kind === 'tool' && item.approval?.requestId === requestId) {
        this.redraw(item.id);
      }
    }
  }

  // ----- several steps in a row as one line -----

  /**
   * Puts the steps around one that changed where they belong. Between two things the agent
   * said, the steps that are over and need no look stand behind one line, with what the
   * agent thought between them; every other step stands for itself, in the order it came.
   */
  private arrange(id: string): void {
    const at = this.order.indexOf(id);
    const step = (index: number): boolean => {
      const kind = this.items.get(this.order[index] ?? '')?.kind;
      return kind === 'tool' || kind === 'thought';
    };
    if (at < 0 || !step(at)) {
      return;
    }
    let [from, to] = [at, at];
    while (step(from - 1)) {
      from -= 1;
    }
    while (step(to + 1)) {
      to += 1;
    }
    const run = this.order.slice(from, to + 1);
    const after = this.nodes.get(this.order[to + 1] ?? '') ?? null;
    const placed: HTMLElement[] = [];
    let folded: string[] = [];
    let thoughts: string[] = [];
    const alone = (members: readonly string[]): void => {
      placed.push(...members.map((member) => this.nodes.get(member)).filter((node): node is HTMLElement => node !== undefined));
    };
    const flush = (): void => {
      if (folded.filter((member) => this.items.get(member)?.kind === 'tool').length >= 2) {
        placed.push(this.group(folded));
      } else {
        alone(folded);
      }
      // A thought nothing followed yet is still being had: it stays where it can be read.
      alone(thoughts);
      folded = [];
      thoughts = [];
    };
    for (const member of run) {
      const item = this.items.get(member);
      if (item?.kind === 'thought') {
        thoughts.push(member);
      } else if (folds(item)) {
        folded.push(...thoughts, member);
        thoughts = [];
      } else {
        flush();
        alone([member]);
      }
    }
    flush();
    const kept = new Set(placed);
    for (const member of run) {
      const wrapper = this.groups.get(member);
      if (wrapper !== undefined && !kept.has(wrapper)) {
        wrapper.remove();
        this.groups.delete(member);
      }
    }
    // Only what is out of place is moved: a node that is put in again loses the focus.
    let next: Node | null = after;
    for (const node of placed.reverse()) {
      if (node.parentNode !== this.element || node.nextSibling !== next) {
        this.element.insertBefore(node, next);
      }
      next = node;
    }
  }

  /** The one line for steps that are over, and below it, once asked for, each of them. */
  private group(members: readonly string[]): HTMLElement {
    const key = members[0] ?? '';
    const name = `group:${key}`;
    const steps = members.map((member) => this.items.get(member)).filter(folds);
    // What was open stays open: a step that joins the line while it shows its output, and
    // a line that becomes part of this one.
    for (const member of members) {
      const was = this.memberOf.get(member);
      if (was !== key && (this.expanded.has(member) || (was !== undefined && this.expanded.has(`group:${was}`)))) {
        this.expanded.add(name);
      }
      this.memberOf.set(member, key);
    }
    const open = this.expanded.has(name);
    const time = took(spanned(steps));
    const toggle = h(
      'button',
      { type: 'button', class: 'row-head', 'aria-expanded': String(open), 'data-focus': 'group' },
      h('span', { class: 'sign' }, icon('check')),
      h('span', { class: 'row-title' }, h('span', { class: 'what' }, stepsLine(steps))),
      h('span', { class: 'row-meta' }, time !== undefined && h('span', { class: 'took' }, time)),
      h('span', { class: 'fold' }, icon('chevron')),
    );
    toggle.addEventListener('click', () => {
      if (!this.expanded.delete(name)) {
        this.expanded.add(name);
      }
      this.arrange(key);
      this.groups.get(key)?.querySelector<HTMLElement>(':scope > .row-line > .row-head')?.focus();
      this.folded();
    });
    arrows(toggle);
    const old = this.groups.get(key);
    const hadFocus = old?.querySelector(':scope > .row-line > .row-head') === document.activeElement;
    const within = old !== undefined && !hadFocus && old.contains(document.activeElement) ? (document.activeElement as HTMLElement) : undefined;
    const wrapper = old ?? h('div', { class: 'item group' });
    wrapper.dataset['steps'] = String(steps.length);
    const body = h('div', { class: 'group-body' });
    if (open) {
      body.append(...members.map((member) => this.nodes.get(member)).filter((node): node is HTMLElement => node !== undefined));
    } else {
      members.forEach((member) => this.nodes.get(member)?.remove());
    }
    wrapper.replaceChildren(h('div', { class: 'row-line' }, toggle), ...(open ? [body] : []));
    this.groups.set(key, wrapper);
    if (hadFocus) {
      toggle.focus();
    } else if (within?.isConnected === true) {
      // A row inside was put in again, which took the focus from it.
      within.focus();
    }
    return wrapper;
  }

  // ----- one item -----

  private draw(item: Item): HTMLElement {
    switch (item.kind) {
      case 'user': {
        // Each on a line of its own, and of a long path the name of the file stays in sight.
        const attached =
          item.attached.length > 0 &&
          h('ul', { class: 'attached', 'aria-label': 'Sent with it' }, ...item.attached.map((entry) => h('li', { class: 'parts', title: entry }, icon(/^\d+ problems?$/.test(entry) ? 'problem' : 'file'), ...pathParts(entry))));
        const pictures = item.pictures !== undefined && item.pictures.length > 0 && h('ul', { class: 'pictures', 'aria-label': 'Images sent with it' }, ...item.pictures.map((picture) => h('li', {}, this.picture(picture))));
        return h('div', { class: 'item user' }, pictures, item.text !== '' && h('div', { class: 'user-text' }, item.text), attached);
      }
      case 'assistant': {
        const copy = iconButton('Copy answer', 'copy', () => {
          copyText(copy, this.answer(item.id));
        });
        return h('div', { class: 'item answer' }, this.written(item.id, h('div', { class: 'prose' })), h('div', { class: 'answer-tools' }, copy));
      }
      case 'thought':
        // Folded, a thought shows none of its text, so there is nothing to follow.
        this.prose.delete(item.id);
        return this.foldable(item.id, 'thought', [h('span', { class: 'row-title' }, h('span', { class: 'what' }, 'Thought'))], () =>
          this.written(item.id, h('div', { class: 'row-body prose muted' })),
        );
      case 'tool':
        return this.tool(item);
      case 'question':
        return this.question(item);
      case 'changes':
        return this.changes(item);
      case 'notice': {
        const sign = item.severity === 'info' ? 'info' : 'problem';
        return h(
          'div',
          { class: `item notice ${item.severity}`, role: item.severity === 'error' ? 'alert' : 'note' },
          icon(sign),
          h(
            'div',
            { class: 'notice-body' },
            h('strong', {}, item.title),
            item.text !== '' && h('span', { class: 'notice-text' }, ...worded(item.text)),
            item.severity === 'error' &&
              h(
                'div',
                { class: 'notice-actions' },
                item.retry === true && button('Try again', { class: 'quiet small', 'data-focus': 'retry' }, () => send({ type: 'retry' })),
                item.retry === true &&
                  item.withoutImages === true &&
                  button('Try without images', { class: 'quiet small', 'data-focus': 'without', title: 'The images stay in the chat; the model gets a note in their place.' }, () => send({ type: 'retry', withoutImages: true })),
                button('Show log', { class: 'link' }, () => send({ type: 'command', name: 'showLog' })),
              ),
          ),
        );
      }
    }
  }

  /**
   * An image of a message, small. Its place has the shape of the image before it is there,
   * so nothing moves when it arrives, and it is asked for only once it comes into sight.
   * One the program no longer has is a quiet mark with its name.
   */
  private picture(picture: Picture): HTMLElement {
    const size = picture.width !== undefined && picture.height !== undefined ? `${picture.width} \u00d7 ${picture.height}` : '';
    const detail = [size, picture.bytes === undefined ? '' : sizeText(picture.bytes)].filter((part) => part !== '').join(', ');
    const gone = (): HTMLElement => h('span', { class: 'picture gone', title: `${picture.name} is no longer stored` }, icon('image'), h('span', { class: 'picture-name' }, picture.name));
    if (picture.missing === true) {
      return gone();
    }
    const ratio = picture.width !== undefined && picture.height !== undefined ? Math.min(3, Math.max(0.5, picture.width / picture.height)) : 1.5;
    const image = h('img', { alt: picture.name, draggable: 'false' });
    const frame = h('button', { type: 'button', class: 'picture', 'aria-label': `Show ${picture.name} larger${detail === '' ? '' : `, ${detail}`}`, title: picture.name, disabled: true }, image);
    frame.style.aspectRatio = String(ratio);
    this.pictureWaits.set(frame, () => {
      void pictureUrl(picture.id).then((url) => {
        if (url === undefined) {
          return frame.replaceWith(gone());
        }
        image.src = url;
        frame.disabled = false;
        frame.addEventListener('click', () => showPicture(url, picture.name, detail));
      });
    });
    this.pictureSeen.observe(frame);
    return frame;
  }

  /** All an answer said, from the prompt before it to the next one, as it was written. */
  private answer(id: string): string {
    const at = this.order.indexOf(id);
    const isUser = (index: number): boolean => this.items.get(this.order[index] ?? '')?.kind === 'user';
    let [from, to] = [at, at];
    while (from > 0 && !isUser(from - 1)) {
      from -= 1;
    }
    while (to < this.order.length - 1 && !isUser(to + 1)) {
      to += 1;
    }
    return this.order
      .slice(from, to + 1)
      .map((member) => this.items.get(member))
      .map((member) => (member?.kind === 'assistant' ? member.text.trim() : ''))
      .filter((text) => text !== '')
      .join('\n\n');
  }

  /** A row that opens to show more. Without a body it is a plain row. */
  private foldable(
    id: string,
    kind: string,
    head: (Node | string | false)[],
    body: (() => Node) | undefined,
    beside: (Node | false)[] = [],
    status = '',
  ): HTMLElement {
    const open = this.expanded.has(id);
    const node = h('div', { class: `item row ${kind}`, 'data-status': status });
    const line = h('div', { class: 'row-line' });
    if (body === undefined) {
      const plain = h('div', { class: 'row-head' });
      add(plain, head);
      line.appendChild(plain);
    } else {
      const toggle = h('button', { type: 'button', class: 'row-head', 'aria-expanded': String(open), 'data-focus': 'head' });
      toggle.addEventListener('click', () => {
        if (!this.expanded.delete(id)) {
          this.expanded.add(id);
        }
        this.redraw(id);
        this.folded();
      });
      arrows(toggle);
      add(toggle, [...head, h('span', { class: 'fold' }, icon('chevron'))]);
      line.appendChild(toggle);
    }
    add(line, beside);
    node.appendChild(line);
    if (open && body !== undefined) {
      node.appendChild(body());
    }
    return node;
  }

  private tool(item: Tool): HTMLElement {
    if (item.approval !== undefined && item.approval.outcome === undefined) {
      return this.approval(item, item.approval);
    }
    const outcome = item.approval?.outcome;
    const refused = outcome === 'denied' || outcome === 'cancelled';
    const sign =
      item.status === 'done'
        ? icon('check')
        : refused
          ? h('span', { class: 'dot off' })
          : item.status === 'failed'
            ? icon('cross')
            : item.status === 'running'
              ? h('span', { class: 'spin' })
              : h('span', { class: 'dot' });
    const time = item.durationMs !== undefined && item.status !== 'running' ? took(item.durationMs) : undefined;
    // Beside a step stands only what changes how it is read: the size of a change, why it
    // did not run, how it failed, and a time worth mentioning. That it went well is the sign.
    const meta = h(
      'span',
      { class: 'row-meta' },
      item.diff !== undefined && stats(item.diff),
      refused && h('span', { class: 'outcome' }, REFUSED[outcome] ?? ''),
      !refused && item.status === 'failed' && item.note !== undefined && h('span', { class: 'note' }, exact(item.note)),
      time !== undefined && h('span', { class: 'took' }, time),
    );
    const how = outcome === 'allowed-session' ? (item.approval !== undefined && keeps(item.approval) ? ' \u00b7 allowed' : ' \u00b7 allowed for this chat') : item.status === 'done' && item.note !== undefined ? ` \u00b7 ${item.note}` : '';
    const title = h('span', { class: 'row-title', title: `${item.title}${how}` }, ...titled(item.title));
    const detail = item.detail.trim();
    // Of a change that was made, its lines say all that the program wrote of it. One that
    // was not made says why below them.
    const written = detail !== '' && (item.diff === undefined || item.status !== 'done');
    const body =
      !written && item.diff === undefined
        ? undefined
        : (): Node => {
            const all = document.createDocumentFragment();
            if (item.diff !== undefined) {
              all.appendChild(this.changed(item, STEP_LINES));
            }
            if (written) {
              const pre = h('pre', { class: 'row-body', tabindex: '0' });
              pre.appendChild(exact(detail));
              all.appendChild(pre);
            }
            return all;
          };
    const diff =
      item.diff?.canOpen === true &&
      iconButton('Open diff', 'diff', () => send({ type: 'openDiff', id: item.id }), { 'data-focus': 'diff' });
    const status = refused ? 'refused' : item.status;
    const row = this.foldable(item.id, 'tool', [h('span', { class: 'sign' }, sign), title, meta], body, [diff], status);
    if (item.proposal === undefined || item.status !== 'done') {
      return row;
    }
    row.classList.add('proposes');
    row.appendChild(this.proposal(item.id, item.proposal));
    return row;
  }

  /**
   * The lines a step changed. They are asked of the host when they are first shown, and
   * again once the host said something new of the change; what was shown stays until then.
   */
  private changed(item: Tool, rows: number, waits = false): HTMLElement {
    const known = this.diffs.get(item.id);
    if (item.diff?.canOpen !== true) {
      return h('p', { class: 'diff-note' }, 'What the file held before and after this change is not kept any more.');
    }
    // While an answer is on its way, a question that is due waits for it: that answer may be of before.
    const onItsWay = [...this.diffWaits.values()].includes(item.id);
    if (!onItsWay && (known === undefined || this.diffStale.delete(item.id))) {
      asked += 1;
      this.diffWaits.set(asked, item.id);
      send({ type: 'getDiff', seq: asked, id: item.id });
    }
    if (known === undefined) {
      return h('p', { class: 'diff-note' }, 'Loading the change\u2026');
    }
    if (known === null) {
      return h('p', { class: 'diff-note' }, 'The lines of this change cannot be shown right now.');
    }
    if (waits) {
      // How much fits a line is only known once the lines are laid out.
      requestAnimationFrame(() => this.fit(item.id));
    }
    const name = `diff:${item.id}`;
    return diffBlock(known, {
      wraps: waits,
      columns: this.columns,
      label: item.diff.label,
      rows,
      all: this.expanded.has(name),
      toggle: () => {
        if (!this.expanded.delete(name)) {
          this.expanded.add(name);
        }
        const follow = this.pinned;
        this.redraw(item.id);
        // A change that waits keeps its answers in sight while all of it has room. Beyond
        // that, whoever asked for more reads on where the lines go on.
        if (waits && this.hasRoom(item.id)) {
          this.settleScroll(follow);
        } else {
          this.folded();
        }
      },
      // Where a change waits, the way to the editor stands below its lines in any case.
      open: waits ? undefined : () => send({ type: 'openDiff', id: item.id }),
    });
  }

  /** An item and all that stands below it can be in sight at once. */
  private hasRoom(id: string): boolean {
    const node = this.nodes.get(id);
    const top = node === undefined ? 0 : node.getBoundingClientRect().top - this.scroller.getBoundingClientRect().top + this.scroller.scrollTop;
    return node !== undefined && this.scroller.scrollHeight - top <= this.scroller.clientHeight;
  }

  /**
   * Draws a change that waits once more if its lines hold another number of characters than
   * it was drawn for: which of a long line is shown, and how many rows, goes by that.
   */
  private fit(id: string): void {
    const block = this.nodes.get(id)?.querySelector('.diff.wraps');
    const columns = block === null || block === undefined ? undefined : columnsOf(block);
    if (columns === undefined || columns === this.columns) {
      return;
    }
    this.columns = columns;
    const follow = this.pinned;
    this.redraw(id);
    this.settleScroll(follow);
  }

  /** The host answers with the lines of a change, or without any where it has none. */
  diffTold(seq: number, diff: InlineDiff | undefined): void {
    const id = this.diffWaits.get(seq);
    this.diffWaits.delete(seq);
    const item = this.items.get(id ?? '');
    if (id === undefined || item?.kind !== 'tool') {
      return;
    }
    const before = this.diffs.get(id);
    this.diffs.set(id, diff ?? null);
    if (before !== undefined && JSON.stringify(before) === JSON.stringify(diff ?? null)) {
      return;
    }
    const follow = this.pinned;
    this.redraw(id);
    if (isOpen(item)) {
      // A change that waits keeps its answers in sight.
      this.settleScroll(follow);
    } else {
      this.folded();
    }
  }

  /**
   * What the model suggests, with its reason and the one way on: to look at what it would
   * do. Nothing holds by the suggestion, and the button changes nothing either.
   */
  private proposal(id: string, proposal: Proposal): HTMLElement {
    const title = h('strong', { class: 'proposal-title' });
    title.appendChild(exact(proposal.title));
    const why = h('p', { class: 'proposal-why' });
    why.appendChild(exact(proposal.why));
    const look = button(`Preview: ${proposal.label}`, { class: 'quiet small', 'data-focus': 'proposal', title: 'Shows what would happen. Nothing changes before you confirm it there.' }, () => send({ type: 'proposal', id }), icon('eye'), h('span', {}, 'Preview'));
    return h(
      'div',
      { class: 'proposal', role: 'group', 'aria-label': `Suggestion: ${proposal.title}` },
      title,
      proposal.why !== '' && why,
      h('div', { class: 'proposal-foot' }, look, h('span', { class: 'proposal-note' }, 'Nothing changes yet')),
    );
  }

  /**
   * What a step that waits would do, in one line: the command itself, the file with the
   * size of its change, or what the program calls it. Text that does not fit is cut with a
   * mark and one press away, never left out in silence.
   */
  private approvalWhat(item: Tool, approval: Approval): HTMLElement[] {
    const sign = icon(APPROVAL_SIGN[approval.kind]);
    const name = `approval:${approval.requestId}`;
    const all = this.expanded.has(name);
    const more = (label: string, shown: string): HTMLElement =>
      button(all ? shown : label, { class: 'link approval-more', 'aria-expanded': String(all), 'data-focus': 'more' }, () => {
        if (!this.expanded.delete(name)) {
          this.expanded.add(name);
        }
        this.redrawApproval(approval.requestId);
        this.folded();
      });
    if (item.diff !== undefined) {
      const line = h('div', { class: 'approval-what' }, sign, h('span', { class: 'approval-verb' }, 'Change'), h('span', { class: 'path', title: item.diff.label }, ...pathParts(item.diff.label)), stats(item.diff));
      const review = button('Open diff', { class: 'link approval-more', 'data-focus': 'review', title: 'Open the change in the editor. It can be answered there too.' }, () => send({ type: 'openDiff', id: item.id }));
      return [line, this.changed(item, APPROVAL_LINES, true), ...(item.diff.canOpen ? [review] : [])];
    }
    if (approval.kind !== 'command' || approval.body === '') {
      // Arguments of a tool are details: what is called says the line, the rest opens.
      const title = h('span', { class: 'approval-title' });
      title.appendChild(exact(approval.title));
      const line = h('div', { class: 'approval-what' }, sign, title);
      if (approval.body === '') {
        return [line];
      }
      const body = h('pre', { class: 'approval-body', tabindex: '0' });
      body.appendChild(exact(approval.body));
      return [line, more('Show what is sent', 'Hide what is sent'), ...(all ? [body] : [])];
    }
    const command = h('code', { class: all ? 'approval-command all' : 'approval-command', tabindex: all ? '0' : undefined });
    command.appendChild(exact(approval.body));
    const where = approval.where !== undefined && h('span', { class: 'approval-where' }, 'in ', exact(approval.where));
    const line = h('div', { class: 'approval-what', title: approval.title }, sign, h('span', { class: 'approval-verb' }, 'Run'), h('span', { class: 'approval-run' }, command, where));
    const lines = approval.body.split('\n').length;
    const toggle = more(lines > 1 ? `Show all ${lines} lines` : 'Show all of it', 'Show less');
    // Whether it fits is only known once it is laid out; a command of several lines never does.
    toggle.hidden = !all && lines <= 3 && !this.clipped.has(approval.requestId);
    if (toggle.hidden) {
      requestAnimationFrame(() => {
        if (command.scrollHeight > command.clientHeight + 1) {
          // Remembered, so the card does not lose the button for a frame when it is drawn again.
          this.clipped.add(approval.requestId);
          toggle.hidden = false;
        }
      });
    }
    return [line, toggle];
  }

  /** What an answer that holds for the chat covers, in a few words. The program's own words are one pointer away. */
  private lasting(approval: Approval, choice: Approval['choices'][number]): (Node | string)[] {
    const named = /`([^`]+)`/.exec(choice.label)?.[1];
    if (choice.id === 'allow-alike' && named !== undefined) {
      const code = h('code', {});
      code.appendChild(exact(named));
      return [code];
    }
    if (choice.id === 'allow-always') {
      return ['Always, saved in your settings'];
    }
    if (choice.id === 'allow-session') {
      if (keeps(approval)) {
        return ['For this chat'];
      }
      return [approval.kind === 'command' ? 'This exact command' : approval.kind === 'mcp' ? 'This tool' : 'Always'];
    }
    return worded(choice.label);
  }

  /**
   * A step that waits for a yes or no. One line says what would happen, the reason why it
   * is asked stays in sight, and its buttons act only once it was in sight and a moment
   * has passed.
   */
  private approval(item: Tool, approval: Approval): HTMLElement {
    let guard = this.guards.get(approval.requestId);
    if (guard === undefined) {
      guard = { readyAt: Date.now() + GUARD_MS, seenEnd: false, armed: new Map() };
      this.guards.set(approval.requestId, guard);
      this.announce(`Approval needed: ${approval.title}${approval.kind === 'command' && approval.body !== '' ? `: ${approval.body}` : ''}`);
      setTimeout(() => this.redrawApproval(approval.requestId), GUARD_MS + 20);
    }
    const state = guard;
    const ready = Date.now() >= state.readyAt && state.seenEnd;
    const card = h(
      'div',
      { class: 'item approval', role: 'group', 'aria-label': `Approval: ${approval.title}`, 'data-kind': approval.kind, 'data-status': 'waiting' },
      ...this.approvalWhat(item, approval),
    );
    if (approval.reason !== '') {
      // In the mode that runs through, a question is a stop for a risk, and reads as one.
      const reason = h('span', {});
      reason.append(...worded(approval.reason));
      card.appendChild(h('div', { class: approval.auto === true ? 'approval-reason risk' : 'approval-reason' }, icon(approval.auto === true ? 'problem' : 'info'), reason));
    }
    const others = sameFileNote(approval.others ?? []);
    if (others !== undefined) {
      card.appendChild(h('div', { class: 'approval-reason risk same-file' }, icon('problem'), h('span', {}, exact(others))));
    }
    const choose = (id: string): void => send({ type: 'approve', requestId: approval.requestId, choice: id });
    const now = h('div', { class: 'choices' });
    const later = h('div', { class: 'choices later', role: 'group', 'aria-label': keeps(approval) ? 'Allow for longer' : 'Allow for this chat' }, h('span', { class: 'later-label' }, keeps(approval) ? 'Or allow' : 'For this chat'));
    for (const choice of approval.choices) {
      if (choice.role !== 'session') {
        const key = h('kbd', { title: choice.role === 'once' ? 'Ctrl+Enter' : 'Escape' }, choice.role === 'once' ? 'Ctrl+\u21b5' : 'Esc');
        const entry = h(
          'button',
          { type: 'button', class: choice.role === 'once' ? 'primary' : 'secondary', disabled: !ready, 'data-focus': choice.id, 'data-choice': choice.id },
          h('span', {}, choice.label),
          key,
        );
        entry.addEventListener('click', () => choose(choice.id));
        now.appendChild(entry);
        continue;
      }
      // Each of these holds for more than this step, so each asks twice, and for itself:
      // a press on one never arms the other.
      const armed = Date.now() < (state.armed.get(choice.id) ?? 0);
      const label = h('span', { class: 'choice-label' });
      label.append(...(armed ? ['Press again to confirm'] : this.lasting(approval, choice)));
      const entry = h(
        'button',
        { type: 'button', class: armed ? 'quiet small armed' : 'quiet small', disabled: !ready, 'data-focus': choice.id, 'data-choice': choice.id, 'aria-live': 'polite', 'aria-label': armed ? `Press again to confirm: ${choice.label}` : choice.label, title: choice.label },
        label,
      );
      entry.addEventListener('click', () => {
        if (!armed) {
          state.armed.set(choice.id, Date.now() + ARMED_MS);
          setTimeout(() => this.redrawApproval(approval.requestId), ARMED_MS + 20);
          return this.redrawApproval(approval.requestId);
        }
        choose(choice.id);
      });
      later.appendChild(entry);
    }
    card.appendChild(now);
    if (later.childElementCount > 1) {
      card.appendChild(later);
    }
    const end = h('div', { class: 'approval-end', 'data-request': approval.requestId });
    card.appendChild(end);
    if (!state.seenEnd) {
      this.seen.observe(end);
    }
    const deny = approval.choices.find((choice) => choice.role === 'deny');
    card.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && deny !== undefined && ready) {
        event.stopPropagation();
        choose(deny.id);
      }
    });
    return card;
  }

  /**
   * Allows the one step that waits, once. Only if exactly one waits and its buttons act
   * already: with two open, a key could not say which one is meant.
   */
  allowOnce(): boolean {
    const open = [...this.items.values()].filter((item): item is Tool => item.kind === 'tool' && isOpen(item));
    const approval = open.length === 1 ? open[0]?.approval : undefined;
    const guard = approval === undefined ? undefined : this.guards.get(approval.requestId);
    const once = approval?.choices.find((choice) => choice.role === 'once');
    if (approval === undefined || guard === undefined || once === undefined || Date.now() < guard.readyAt || !guard.seenEnd) {
      return false;
    }
    send({ type: 'approve', requestId: approval.requestId, choice: once.id });
    return true;
  }

  /**
   * A question of the agent: the question itself, its answers as short buttons with what
   * each means in small beneath, and room for an answer of one's own. A long explanation
   * is cut after two lines for the eye and read out whole.
   */
  private question(item: Question): HTMLElement {
    const text = h('div', { class: 'question-text' });
    text.appendChild(exact(item.question));
    if (item.answer !== undefined) {
      // The question is Codevello's and the answer is the user's: each says whose it is,
      // and the answer is set off as what the user wrote is everywhere else.
      const answered =
        item.answer === null
          ? h('p', { class: 'answered none' }, 'Not answered')
          : h('div', { class: 'answered' }, h('span', { class: 'answered-by' }, 'Your answer'), h('span', { class: 'answered-text' }, exact(item.answer)));
      return h(
        'div',
        { class: 'item question done' },
        h('span', { class: 'sign' }, icon('question')),
        h('div', { class: 'question-body' }, h('span', { class: 'question-by' }, 'Codevello asked'), text, answered),
      );
    }
    const readyAt = Date.now() + GUARD_MS;
    const node = h('div', { class: 'item question', role: 'group', 'aria-label': `Question: ${item.question}`, tabindex: '-1', 'data-status': 'waiting' });
    const answer = (option: string): void => send({ type: 'answer', requestId: item.requestId, option });
    const decline = (): void => send({ type: 'decline', requestId: item.requestId });
    // Escape says no here as it does on an approval; anywhere else it stops the answer.
    node.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        event.stopPropagation();
        return decline();
      }
      const typing = event.target instanceof HTMLInputElement;
      if (typing || event.ctrlKey || event.metaKey || event.altKey) {
        return;
      }
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        // The arrows walk the answers, from the card itself to the first of them.
        const buttons = [...node.querySelectorAll<HTMLElement>('button.option')];
        const at = buttons.indexOf(document.activeElement as HTMLElement);
        const next = buttons[at < 0 ? 0 : (at + (event.key === 'ArrowDown' ? 1 : buttons.length - 1)) % buttons.length];
        if (next !== undefined) {
          event.preventDefault();
          next.focus();
        }
        return;
      }
      const digit = /^[1-9]$/.test(event.key) ? Number(event.key) : 0;
      const option = item.options[digit - 1];
      if (option !== undefined && Date.now() >= readyAt) {
        event.preventDefault();
        answer(option.label);
      }
    });
    const described = item.options.some((option) => option.description !== undefined && option.description !== '');
    const options = h('div', { class: described ? 'options' : 'options plain', role: 'group', 'aria-label': 'Answers' });
    item.options.forEach((option, index) => {
      const label = h('span', { class: 'option-label' });
      label.appendChild(exact(option.label));
      const about = `${item.id}-about-${index}`;
      const entry = h(
        'button',
        { type: 'button', class: option.recommended === true ? 'option primary' : 'option quiet', 'data-focus': `option-${index}`, 'aria-describedby': option.description === undefined ? undefined : about },
        index < 9 && h('kbd', {}, String(index + 1)),
        label,
      );
      entry.addEventListener('click', () => answer(option.label));
      const row = h('div', { class: 'option-row' }, h('div', { class: 'option-line' }, entry, option.recommended === true && h('span', { class: 'option-tag' }, 'Recommended')));
      if (option.description !== undefined && option.description !== '') {
        const description = h('div', { class: 'option-description clamped', id: about, title: option.description });
        description.appendChild(exact(option.description));
        // The page reads all of it out either way; the button is for whoever looks. It
        // changes the line in place: what is typed below must not be lost for it.
        const more = button('More', { class: 'link option-more', 'aria-hidden': 'true', tabindex: '-1' }, () => {
          more.textContent = description.classList.toggle('clamped') ? 'More' : 'Less';
        });
        more.hidden = true;
        requestAnimationFrame(() => (more.hidden = description.scrollHeight <= description.clientHeight + 1));
        row.append(description, more);
      }
      options.appendChild(row);
    });
    const skip = button('Skip', { class: 'ghost small', 'data-focus': 'skip' }, decline, h('span', {}, 'Skip'), h('kbd', {}, 'Esc'));
    skip.removeAttribute('title');
    const foot = h('div', { class: 'question-foot' });
    if (item.freeText) {
      const input = h('input', {
        type: 'text',
        placeholder: item.options.length > 0 ? 'Or your own answer' : 'Your answer',
        'aria-label': 'Your own answer',
        'data-focus': 'own',
      });
      const submit = (): void => {
        if (input.value.trim() !== '') {
          send({ type: 'answer', requestId: item.requestId, text: input.value });
        }
      };
      input.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' && !event.isComposing) {
          event.preventDefault();
          submit();
        }
      });
      add(foot, [h('div', { class: 'own-answer' }, input, iconButton('Send answer', 'send', submit, { class: 'send' }))]);
    }
    foot.appendChild(skip);
    node.append(h('div', { class: 'question-head' }, icon('question'), text), ...(item.options.length > 0 ? [options] : []), foot);
    return node;
  }

  /** The files an answer changed: how many, by how much, and the way to see all of it. */
  private changes(item: Changes): HTMLElement {
    const all = this.expanded.has(item.id) || item.files.length <= FILES_SHOWN + 1;
    const sum = (pick: (file: ChangedFile) => number | undefined): number | undefined =>
      item.files.some((file) => pick(file) !== undefined) ? item.files.reduce((total, file) => total + (pick(file) ?? 0), 0) : undefined;
    const [additions, deletions] = [sum((file) => file.additions), sum((file) => file.deletions)];
    const view =
      item.files.some((file) => file.canOpen) &&
      button('View Changes', { class: 'quiet small', 'data-focus': 'view', title: 'Open all changes of this answer in one view' }, () => send({ type: 'viewChanges', id: item.id }));
    const undo =
      item.files.some((file) => file.canUndo === true) &&
      button('Undo', { class: 'quiet small', 'data-focus': 'undo', title: 'Take back the changes of this answer. You are shown first what that does.' }, () => send({ type: 'undoChanges', id: item.id }));
    const head = h(
      'div',
      { class: 'changes-head' },
      h('span', { class: 'changes-sum' }, h('strong', {}, plural(item.files.length, 'file'), h('span', { class: 'changes-word' }, ' changed')), stats({ ...(additions === undefined ? {} : { additions }), ...(deletions === undefined ? {} : { deletions }) })),
      h('span', { class: 'changes-actions' }, undo, view),
    );
    const files = h('ul', { class: 'changes-files' });
    for (const file of all ? item.files : item.files.slice(0, FILES_SHOWN)) {
      const line = [h('span', { class: 'path', title: file.label }, ...pathParts(file.label)), file.undone === true && h('span', { class: 'undone' }, 'Undone'), stats(file)];
      const row = file.canOpen ? h('button', { type: 'button', class: file.undone === true ? 'changed was-undone' : 'changed', title: `Open the diff of ${file.label}` }) : h('div', { class: file.undone === true ? 'changed was-undone' : 'changed' });
      add(row, line);
      row.addEventListener('click', () => file.canOpen && send({ type: 'openDiff', id: file.itemId }));
      files.appendChild(h('li', {}, row));
    }
    const rest = item.files.length - FILES_SHOWN;
    const more =
      item.files.length > FILES_SHOWN + 1 &&
      button(all ? 'Show fewer files' : `Show all ${item.files.length} files`, { class: 'link changes-more', 'aria-expanded': String(all), 'data-focus': 'head' }, () => {
        if (!this.expanded.delete(item.id)) {
          this.expanded.add(item.id);
        }
        this.redraw(item.id);
        this.folded();
      }, all ? 'Show fewer' : `${rest} more ${rest === 1 ? 'file' : 'files'}`);
    return h('div', { class: 'item changes', role: 'group', 'aria-label': `${plural(item.files.length, 'file')} changed` }, head, files, more);
  }
}
