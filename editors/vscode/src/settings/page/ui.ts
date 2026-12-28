// The parts the sections of the settings are built from: a field with its help, a switch,
// a line that says what happened. Text only ever becomes a text node.

import { add, button, exact, h, icon, set, worded } from '../../webview/dom';
import { type Option, status } from '../../webview/parts';
import { openMenu, type MenuGroup, picker } from '../../webview/menu';
import { post, Refused, said } from './host';

/** One of a few, chosen from a list that opens at a button which looks like a field. */
export function choice(label: string, options: readonly Option[], current: string, change: (value: string) => void, extra: { disabled?: boolean; groups?: () => MenuGroup[]; own?: boolean; search?: boolean } = {}): HTMLButtonElement {
  let now = current;
  const shown = (): string => options.find((option) => option.value === now)?.name ?? (now === '' ? 'Choose\u2026' : now);
  const element = picker(label, shown(), false, (anchor) => {
    openMenu({
      label,
      anchor,
      groups: extra.groups?.() ?? [{ name: '', entries: options }],
      current: now,
      ...(extra.search === undefined ? {} : { search: extra.search }),
      ...(extra.own === true ? { ownValue: (typed: string) => (typed === '' ? undefined : typed), search: true, searchLabel: 'Search, or type a name' } : {}),
      onPick: (value) => {
        set(value);
        change(value);
      },
    });
  }, 'field-like');
  const set = (value: string): void => {
    now = value;
    const text = element.querySelector('.picker-label');
    if (text !== null) {
      text.textContent = shown();
    }
    element.setAttribute('aria-label', `${label}: ${shown()}`);
    element.title = shown();
  };
  element.disabled = extra.disabled === true;
  (element as HTMLButtonElement & { set?: (value: string) => void }).set = set;
  return element;
}

export function setChoice(element: HTMLButtonElement, value: string): void {
  (element as HTMLButtonElement & { set?: (value: string) => void }).set?.(value);
}

/** A part of the page that is being read. Said only once it takes long enough to be noticed. */
export function reading(into: HTMLElement, title: HTMLElement, what: string): void {
  const line = status('busy', `Reading ${what}\u2026`);
  line.classList.add('late');
  into.replaceChildren(title, line);
}

/**
 * A part of the page that could not be read: what went wrong, and the ways on. A mistake
 * in the configuration file is corrected in the file, so the file is one press away.
 */
export function unread(error: unknown, again: () => void): HTMLElement {
  const refused = error instanceof Refused ? error : undefined;
  const inFile = refused?.reason === 'config_invalid' || refused?.reason === 'config';
  const line = refused?.reason === 'config_invalid' && typeof refused.data['line'] === 'number' ? refused.data['line'] : undefined;
  return h(
    'div',
    { class: 'problem err unread' },
    status('err', said(error)),
    inFile && h('p', { class: 'suggestion' }, h('strong', {}, 'Next step: '), 'Correct the file and try again. These pages change nothing in it while it cannot be read.'),
    h(
      'div',
      { class: 'form-actions' },
      inFile && button('Open the Configuration File', { class: 'secondary' }, () => post({ type: 'openFile', file: 'configuration', ...(line === undefined ? {} : { line }) })),
      button('Try Again', { class: inFile ? 'quiet' : 'secondary' }, again),
    ),
  );
}

export { add, button, exact, h, icon, set, worded };
export { during, Feedback, field, fold, heading, input, locked, segmented, setToggle, status, toggle, type Option, type Tone, uid } from '../../webview/parts';
