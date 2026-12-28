// The parts the sections of the settings are built from: a field with its help, a switch,
// a line that says what happened. Text only ever becomes a text node.

import { add, button, h, icon, type IconName, set } from '../../webview/dom';
import { openMenu, type MenuGroup, picker } from '../../webview/menu';
import { post, Refused, said } from './host';

type Child = Node | string | false | undefined;
let serial = 0;

export function uid(prefix: string): string {
  serial += 1;
  return `${prefix}-${serial}`;
}

/** A label, a control and one line of help, tied together for a screen reader. */
export function field(label: string, control: HTMLElement, help?: Child | Child[], options: { note?: HTMLElement; wide?: boolean } = {}): HTMLElement {
  const id = control.id !== '' ? control.id : uid('f');
  control.id = id;
  const helpId = `${id}-help`;
  const helps = Array.isArray(help) ? help : [help];
  const hasHelp = helps.some((part) => part !== undefined && part !== false);
  if (hasHelp) {
    control.setAttribute('aria-describedby', helpId);
  }
  const tag = control instanceof HTMLButtonElement || control instanceof HTMLDivElement ? 'span' : 'label';
  const name = h(tag, { class: 'field-label', ...(tag === 'label' ? { for: id } : { id: `${id}-label` }) }, label);
  if (tag === 'span') {
    control.setAttribute('aria-labelledby', `${id}-label`);
  }
  const helpLine = h('p', { class: 'field-help', id: helpId });
  add(helpLine, helps);
  return h('div', { class: options.wide === true ? 'field wide' : 'field' }, name, control, hasHelp && helpLine, options.note);
}

export function input(value: string, attributes: Record<string, string | boolean | undefined> = {}): HTMLInputElement {
  const element = h('input', { type: 'text', spellcheck: 'false', autocomplete: 'off', ...attributes });
  element.value = value;
  return element;
}

/** On or off, as a switch that says which. */
export function toggle(on: boolean, label: string, change: (on: boolean) => void, disabled = false): HTMLButtonElement {
  const element = h('button', { type: 'button', class: 'switch', role: 'switch', 'aria-checked': String(on), 'aria-label': label, disabled }, h('span', { class: 'switch-knob' }));
  element.addEventListener('click', () => {
    const next = element.getAttribute('aria-checked') !== 'true';
    element.setAttribute('aria-checked', String(next));
    change(next);
  });
  return element;
}

export function setToggle(element: HTMLButtonElement, on: boolean): void {
  element.setAttribute('aria-checked', String(on));
}

export interface Option {
  readonly value: string;
  readonly name: string;
  readonly description?: string;
  readonly meta?: string;
  readonly isNew?: boolean;
}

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

/** A few to choose from that are all in sight, as for the kind of a provider. */
export function segmented(label: string, options: readonly Option[], current: string, change: (value: string) => void, disabled = false): HTMLElement {
  const group = h('div', { class: 'segmented', role: 'radiogroup', 'aria-label': label });
  const draw = (now: string): void => {
    group.replaceChildren(
      ...options.map((option) => {
        const entry = h('button', { type: 'button', role: 'radio', 'aria-checked': String(option.value === now), tabindex: option.value === now ? '0' : '-1', disabled, title: option.description }, option.name);
        entry.addEventListener('click', () => {
          draw(option.value);
          group.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
          change(option.value);
        });
        return entry;
      }),
    );
  };
  group.addEventListener('keydown', (event) => {
    const step = event.key === 'ArrowRight' || event.key === 'ArrowDown' ? 1 : event.key === 'ArrowLeft' || event.key === 'ArrowUp' ? -1 : 0;
    const entries = [...group.querySelectorAll<HTMLButtonElement>('button')];
    const at = entries.findIndex((entry) => entry.getAttribute('aria-checked') === 'true');
    if (step !== 0 && entries.length > 0) {
      event.preventDefault();
      entries[(at + step + entries.length) % entries.length]?.click();
    }
  });
  draw(current);
  return group;
}

export type Tone = 'ok' | 'warn' | 'err' | 'info' | 'busy';

const TONE_SIGN: Readonly<Record<Exclude<Tone, 'busy'>, IconName>> = { ok: 'check', warn: 'problem', err: 'cross', info: 'info' };

/** A line that says how something went, with a sign besides its colour. */
/**
 * What the program said, with the names it set between backticks shown as code. Nothing
 * else in it is read as markup.
 */
export function worded(text: string): Child[] {
  return text.split('`').map((part, index) => (index % 2 === 1 && part !== '' ? h('code', {}, part) : part));
}

export function status(tone: Tone, ...text: Child[]): HTMLElement {
  const line = h('div', { class: `state ${tone} status-line`, role: tone === 'err' ? 'alert' : 'status' }, tone === 'busy' ? h('span', { class: 'spin' }) : icon(TONE_SIGN[tone]));
  const words = h('span', {});
  add(words, text.flatMap((part) => (typeof part === 'string' ? worded(part) : [part])));
  line.appendChild(words);
  return line;
}

/** A place where the last thing that happened is said, and stays until the next. */
export class Feedback {
  readonly element = h('div', { class: 'feedback', 'aria-live': 'polite' });
  private timer: ReturnType<typeof setTimeout> | undefined;

  say(tone: Tone, ...text: Child[]): void {
    clearTimeout(this.timer);
    this.element.replaceChildren(status(tone, ...text));
  }

  /** Said for a moment, as for something that went well and needs nothing more. */
  flash(tone: Tone, ...text: Child[]): void {
    this.say(tone, ...text);
    this.timer = setTimeout(() => this.clear(), 6000);
  }

  clear(): void {
    clearTimeout(this.timer);
    this.element.replaceChildren();
  }
}

/** A part that is folded away until asked for. */
export function fold(summary: string, ...content: Child[]): HTMLDetailsElement {
  const details = h('details', { class: 'fold-part' }, h('summary', {}, icon('chevron'), h('span', {}, summary)));
  const body = h('div', { class: 'fold-body' });
  add(body, content);
  details.appendChild(body);
  return details;
}

export function heading(title: string, lead?: string, ...actions: Child[]): HTMLElement {
  const bar = h('div', { class: 'section-actions' });
  add(bar, actions);
  return h('header', { class: 'section-head' }, h('div', {}, h('h2', {}, title), lead !== undefined && h('p', { class: 'muted' }, lead)), bar);
}

/** A button that shows that its work is being done, and cannot be pressed again meanwhile. */
export async function during<T>(target: HTMLButtonElement, work: () => Promise<T>): Promise<T> {
  target.disabled = true;
  target.classList.add('busy');
  try {
    return await work();
  } finally {
    target.disabled = false;
    target.classList.remove('busy');
  }
}

export function locked(reason: string): HTMLElement {
  return h('p', { class: 'locked' }, icon('lock'), h('span', {}, reason));
}

export { add, button, h, icon, set };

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
