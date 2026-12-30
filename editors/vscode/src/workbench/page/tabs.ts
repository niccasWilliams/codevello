// What the parts Template and Environment share: a heading nobody can miss, the state in one
// sentence right below it, and groups that each say in a line what they are.

import type { Said, SaidTone } from '../../shared/tabWords';
import { h, icon, type IconName, worded } from '../../webview/dom';

type Child = Node | string | false | undefined;

const TONE: Readonly<Record<SaidTone, readonly [IconName, string]>> = {
  ok: ['check', 'All right'],
  warn: ['problem', 'Worth a look'],
  err: ['cross', 'Will fail'],
  info: ['info', 'Good to know'],
};

/**
 * The head of a part: its name, what the part is about, and the state in one sentence. The
 * sentence is what a screen reader says when the state changes. `main` is the one thing to do.
 */
export function tabHead(title: string, about: string, said: Said | undefined, ...main: Child[]): HTMLElement {
  const state =
    said !== undefined &&
    h(
      'div',
      { class: `tab-said ${said.tone}`, role: 'status' },
      icon(TONE[said.tone][0]),
      h('p', {}, h('span', { class: 'visually-hidden' }, `${TONE[said.tone][1]}: `), h('strong', {}, ...worded(said.text)), said.more !== undefined && said.more !== '' && h('span', { class: 'tab-said-more' }, ' ', ...worded(said.more))),
    );
  return h('header', { class: 'tab-head' }, h('div', { class: 'tab-name' }, h('h2', {}, title), h('p', { class: 'muted' }, about)), state, h('div', { class: 'tab-main' }, ...main));
}

/** A group of a part: a heading, a number where one helps, and one line that says what is in it. */
export function group(id: string, title: string, amount: number | undefined, about: Child, ...children: Child[]): HTMLElement {
  return h(
    'section',
    { class: 'tab-group', id },
    h('h3', { tabindex: '-1' }, title, amount !== undefined && h('span', { class: 'tab-count' }, String(amount))),
    about !== undefined && about !== false && h('p', { class: 'muted tab-about' }, about),
    ...children,
  );
}

/** A group that is folded until asked for. `open` unfolds it from the start. */
export function folded(id: string, title: string, amount: number | undefined, about: Child, open: boolean, ...children: Child[]): HTMLDetailsElement {
  const details = h(
    'details',
    { class: 'fold-part tab-fold', id, open },
    h('summary', {}, icon('chevron'), h('span', { class: 'tab-fold-title' }, title), amount !== undefined && h('span', { class: 'tab-count' }, String(amount))),
    h('div', { class: 'fold-body' }, about !== undefined && about !== false && h('p', { class: 'muted tab-about' }, about), ...children),
  );
  return details;
}

/** Brings a group into sight, unfolded, with the keys on its heading. */
export function reveal(within: HTMLElement, id: string): void {
  const target = within.querySelector<HTMLElement>(`#${id}`);
  if (target === null) {
    return;
  }
  if (target instanceof HTMLDetailsElement) {
    target.open = true;
  }
  const heading = target.querySelector<HTMLElement>('h3, summary');
  heading?.focus({ preventScroll: true });
  target.scrollIntoView({ block: 'start', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
}

/** Marks a statement as a guess, in a word and a sign, never by its look alone. */
export function guess(words = 'A guess', title = 'A conclusion from the files. Nobody confirmed it, and nothing fails because of it.'): HTMLElement {
  return h('span', { class: 'certainty guessed', title }, icon('question'), h('span', {}, words));
}
