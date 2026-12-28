// The conversation: prompts, answers, tool calls, and the decisions asked of the user.

import { type Approval, APPROVAL_GUARD_MS, type Change, type Item } from '../shared/model';
import { send } from './api';
import { add, button, h, icon } from './dom';
import { duration, exact, grown, Prose } from './render';

type Tool = Extract<Item, { kind: 'tool' }>;
type Question = Extract<Item, { kind: 'question' }>;

const GUARD_MS = APPROVAL_GUARD_MS;
/** How long "allow for the session" waits for its second press. */
const ARMED_MS = 5_000;
/** Within this distance from the end, new content keeps the view at the end. */
const STICK_PX = 48;

interface Guard {
  readonly readyAt: number;
  seenEnd: boolean;
  armedUntil: number;
}

/** Said on the line of a call. An allowed call says so by having run. */
const OUTCOME: Readonly<Record<string, string>> = {
  'allowed-session': 'for the session',
  denied: 'denied',
  cancelled: 'not answered',
};

export class TranscriptView {
  readonly element = h('div', { class: 'transcript', role: 'log', 'aria-label': 'Conversation' });
  private readonly items = new Map<string, Item>();
  private readonly nodes = new Map<string, HTMLElement>();
  private readonly expanded = new Set<string>();
  private readonly guards = new Map<string, Guard>();
  private readonly stale = new Set<string>();
  /** The text of answers and thoughts on screen, each of which grows in place. */
  private readonly prose = new Map<string, Prose>();
  private frameRequested = false;
  private readonly seen: IntersectionObserver;
  /** The end of the conversation was in sight when the view last moved or was drawn. */
  private pinned = true;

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
    // A view that showed the end still shows it when its room changes: the side bar is
    // made narrower, the prompt grows by a line.
    // A scroll that comes with new room is the browser's doing and not the user leaving the end.
    let room = scroller.clientHeight;
    scroller.addEventListener(
      'scroll',
      () => {
        if (this.atEnd()) {
          this.pinned = true;
        } else if (scroller.clientHeight === room) {
          this.pinned = false;
        }
      },
      { passive: true },
    );
    new ResizeObserver(() => {
      room = scroller.clientHeight;
      if (this.pinned) {
        this.toEnd();
      }
    }).observe(scroller);
  }

  private atEnd(): boolean {
    return this.scroller.scrollHeight - this.scroller.scrollTop - this.scroller.clientHeight < STICK_PX;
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

  /** Shows the end of the conversation, which is where it goes on. */
  toEnd(): void {
    this.scroller.scrollTop = this.scroller.scrollHeight;
    this.pinned = true;
  }

  /** Something in the chat waits for the user: an approval or a question. */
  get waiting(): boolean {
    for (const item of this.items.values()) {
      const open =
        item.kind === 'tool'
          ? item.approval !== undefined && item.approval.outcome === undefined
          : item.kind === 'question' && item.answer === undefined;
      if (open) {
        return true;
      }
    }
    return false;
  }

  reset(items: readonly Item[]): void {
    this.items.clear();
    this.nodes.clear();
    this.stale.clear();
    this.prose.clear();
    this.element.replaceChildren();
    for (const item of items) {
      this.append(item);
    }
    this.toEnd();
  }

  apply(changes: readonly Change[]): void {
    const atEnd = this.atEnd();
    for (const change of changes) {
      if (change.type === 'append') {
        this.append(change.item);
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
        if (!this.outputGrew(item, next, Object.keys(change.patch))) {
          this.redraw(item.id);
        }
      }
    }
    if (atEnd) {
      this.toEnd();
    }
  }

  private append(item: Item): void {
    this.items.set(item.id, item);
    const node = this.draw(item);
    this.nodes.set(item.id, node);
    this.element.appendChild(node);
    if (item.kind === 'question' && item.answer === undefined) {
      this.announce(`Codevello asks: ${item.question}`);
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
      const atEnd = this.scroller.scrollHeight - this.scroller.scrollTop - this.scroller.clientHeight < STICK_PX;
      for (const stale of this.stale) {
        // Only the text grows: the item stays, and so does everything in it that did not change.
        this.prose.get(stale)?.update(this.text(stale));
      }
      this.stale.clear();
      if (atEnd) {
        this.scroller.scrollTop = this.scroller.scrollHeight;
      }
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
    const focused = old.contains(document.activeElement)
      ? (document.activeElement as HTMLElement).dataset['focus']
      : undefined;
    const node = this.draw(item);
    this.nodes.set(id, node);
    old.replaceWith(node);
    if (focused !== undefined) {
      node.querySelector<HTMLElement>(`[data-focus="${focused}"]`)?.focus();
    }
  }

  private redrawApproval(requestId: string | undefined): void {
    for (const item of this.items.values()) {
      if (item.kind === 'tool' && item.approval?.requestId === requestId) {
        this.redraw(item.id);
      }
    }
  }

  private draw(item: Item): HTMLElement {
    switch (item.kind) {
      case 'user': {
        const attached = item.attached.length > 0 && h('div', { class: 'attached' }, `with ${item.attached.join(', ')}`);
        return h('div', { class: 'item user' }, h('div', { class: 'user-text' }, item.text), attached);
      }
      case 'assistant':
        return this.written(item.id, h('div', { class: 'item prose' }));
      case 'thought':
        // Folded, a thought shows none of its text, so there is nothing to follow.
        this.prose.delete(item.id);
        return this.foldable(item.id, 'thought', [h('span', { class: 'row-title' }, 'Thought')], () =>
          this.written(item.id, h('div', { class: 'row-body prose muted' })),
        );
      case 'tool':
        return this.tool(item);
      case 'question':
        return this.question(item);
      case 'notice':
        return h(
          'div',
          { class: `item notice ${item.severity}`, role: item.severity === 'error' ? 'alert' : 'note' },
          h('strong', {}, item.title),
          item.text !== '' && h('span', { class: 'notice-text' }, item.text),
        );
    }
  }

  /** A row that opens to show more. Without a body it is a plain row. */
  private foldable(
    id: string,
    kind: string,
    head: (Node | string | false)[],
    body: (() => HTMLElement) | undefined,
    extra: (Node | false)[] = [],
    status = '',
  ): HTMLElement {
    const open = this.expanded.has(id);
    const node = h('div', { class: `item row ${kind}`, 'data-status': status });
    if (body === undefined) {
      const line = h('div', { class: 'row-head' });
      add(line, head);
      node.appendChild(line);
    } else {
      const toggle = button(
        '',
        { class: 'row-head', 'aria-expanded': String(open), 'data-focus': 'head' },
        () => {
          if (open) {
            this.expanded.delete(id);
          } else {
            this.expanded.add(id);
          }
          this.redraw(id);
        },
      );
      toggle.replaceChildren();
      add(toggle, [...head, h('span', { class: 'fold' }, icon('chevron'))]);
      node.appendChild(toggle);
      if (open) {
        node.appendChild(body());
      }
    }
    add(node, extra);
    return node;
  }

  private tool(item: Tool): HTMLElement {
    const open = item.approval !== undefined && item.approval.outcome === undefined;
    const sign =
      item.status === 'done'
        ? icon('check')
        : item.status === 'failed'
          ? icon('cross')
          : h('span', { class: `pulse ${item.status}` });
    const stats =
      item.diff !== undefined &&
      (item.diff.additions !== undefined || item.diff.deletions !== undefined) &&
      h(
        'span',
        { class: 'stats' },
        h('span', { class: 'added' }, `+${item.diff.additions ?? 0}`),
        ' ',
        h('span', { class: 'removed' }, `\u2212${item.diff.deletions ?? 0}`),
      );
    const outcome = item.approval?.outcome;
    const meta = h(
      'span',
      { class: 'row-meta' },
      stats,
      outcome !== undefined &&
        OUTCOME[outcome] !== undefined &&
        h('span', { class: `outcome ${outcome}` }, OUTCOME[outcome]),
      item.note !== undefined && h('span', { class: 'note' }, exact(item.note)),
      item.durationMs !== undefined && item.status !== 'running' && h('span', {}, duration(item.durationMs)),
    );
    const head = [h('span', { class: 'sign' }, sign), h('span', { class: 'row-title' }, item.title), meta];
    const detail = item.detail.trim();
    const body =
      detail === ''
        ? undefined
        : (): HTMLElement => {
            const pre = h('pre', { class: 'row-body', tabindex: '0' });
            pre.appendChild(exact(detail));
            return pre;
          };
    const diff =
      item.diff?.canOpen === true &&
      !open &&
      h(
        'div',
        { class: 'row-actions' },
        button('Open diff', { class: 'link', 'data-focus': 'diff' }, () => send({ type: 'openDiff', id: item.id })),
      );
    const approval = open ? this.approval(item, item.approval) : false;
    return this.foldable(item.id, 'tool', head, body, [diff, approval], item.status);
  }

  private approval(item: Tool, approval: Approval): HTMLElement {
    let guard = this.guards.get(approval.requestId);
    if (guard === undefined) {
      guard = { readyAt: Date.now() + GUARD_MS, seenEnd: false, armedUntil: 0 };
      this.guards.set(approval.requestId, guard);
      this.announce(`Approval needed: ${approval.title}`);
      setTimeout(() => this.redrawApproval(approval.requestId), GUARD_MS + 20);
    }
    const state = guard;
    const ready = Date.now() >= state.readyAt && state.seenEnd;
    const card = h('div', { class: 'approval', role: 'group', 'aria-label': `Approval: ${approval.title}` });
    if (approval.title !== item.title && item.diff === undefined) {
      // Otherwise the line above the card, or the file named in it, already says it.
      const title = h('div', { class: 'approval-title' });
      title.appendChild(exact(approval.title));
      card.appendChild(title);
    }
    if (item.diff !== undefined) {
      const path = h('span', { class: 'path' });
      path.appendChild(exact(item.diff.label));
      card.appendChild(
        h(
          'div',
          { class: 'approval-file' },
          path,
          item.diff.canOpen &&
            button('Review diff', { class: 'secondary', 'data-focus': 'review' }, () =>
              send({ type: 'openDiff', id: item.id }),
            ),
        ),
      );
    }
    if (approval.body !== '') {
      // Shown in full and exactly: what is approved must be what is read.
      const body = h('pre', { class: 'approval-body', tabindex: '0' });
      body.appendChild(exact(approval.body));
      card.appendChild(body);
    }
    if (approval.reason !== '') {
      card.appendChild(h('div', { class: 'approval-reason' }, approval.reason));
    }
    const choices = h('div', { class: 'choices' });
    for (const choice of approval.choices) {
      const armed = choice.role === 'session' && Date.now() < state.armedUntil;
      const label = armed ? 'Press again to allow' : choice.label;
      const entry = button(
        label,
        {
          class: choice.role === 'once' ? 'primary' : 'secondary',
          disabled: !ready,
          'data-focus': choice.id,
        },
        () => {
          if (choice.role === 'session' && !armed) {
            state.armedUntil = Date.now() + ARMED_MS;
            setTimeout(() => this.redrawApproval(approval.requestId), ARMED_MS + 20);
            this.redrawApproval(approval.requestId);
            return;
          }
          send({ type: 'approve', requestId: approval.requestId, choice: choice.id });
        },
      );
      choices.appendChild(entry);
    }
    card.appendChild(choices);
    const end = h('div', { class: 'approval-end', 'data-request': approval.requestId });
    card.appendChild(end);
    if (!state.seenEnd) {
      this.seen.observe(end);
    }
    const deny = approval.choices.find((choice) => choice.role === 'deny');
    card.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && deny !== undefined) {
        event.stopPropagation();
        send({ type: 'approve', requestId: approval.requestId, choice: deny.id });
      }
    });
    return card;
  }

  private question(item: Question): HTMLElement {
    const text = h('div', { class: 'question-text' });
    text.appendChild(exact(item.question));
    const node = h('div', { class: 'item question', role: 'group', 'aria-label': 'Question' }, text);
    if (item.answer === undefined) {
      // Escape says no here as it does on an approval; anywhere else it stops the answer.
      node.addEventListener('keydown', (event) => {
        if (event.key === 'Escape') {
          event.stopPropagation();
          send({ type: 'decline', requestId: item.requestId });
        }
      });
    }
    if (item.answer !== undefined) {
      const answered = h('div', { class: 'answered' });
      if (item.answer === null) {
        answered.textContent = 'Not answered';
      } else {
        add(answered, ['Answered: ']);
        answered.appendChild(exact(item.answer));
      }
      node.appendChild(answered);
      return node;
    }
    const options = h('div', { class: 'options' });
    item.options.forEach((option, index) => {
      const label = h('span', { class: 'option-label' });
      label.appendChild(exact(option.label));
      const entry = button(
        '',
        { class: 'option', 'data-focus': `option-${index}` },
        () => send({ type: 'answer', requestId: item.requestId, option: option.label }),
      );
      entry.replaceChildren(label);
      if (option.description !== undefined && option.description !== '') {
        const description = h('span', { class: 'option-description' });
        description.appendChild(exact(option.description));
        entry.appendChild(description);
      }
      options.appendChild(entry);
    });
    node.appendChild(options);
    const row = h('div', { class: 'own-answer' });
    if (item.freeText) {
      const input = h('input', {
        type: 'text',
        placeholder: 'Your own answer',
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
      add(row, [input, button('Answer', { class: 'secondary' }, submit)]);
    }
    row.appendChild(
      button('Skip', { class: 'link', 'data-focus': 'skip' }, () => send({ type: 'decline', requestId: item.requestId })),
    );
    node.appendChild(row);
    return node;
  }
}
