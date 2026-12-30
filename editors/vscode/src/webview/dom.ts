// Element building without markup strings: text only ever becomes a text node.

import { segments } from '../shared/untrusted';

type Attributes = Readonly<Record<string, string | boolean | undefined>>;
type Child = Node | string | undefined | false;

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attributes: Attributes = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value === undefined || value === false) {
      continue;
    }
    if (name === 'class') {
      element.className = String(value);
    } else {
      element.setAttribute(name, value === true ? '' : value);
    }
  }
  add(element, children);
  return element;
}

export function add(parent: Node, children: readonly Child[]): void {
  for (const child of children) {
    if (child !== undefined && child !== false) {
      parent.appendChild(typeof child === 'string' ? document.createTextNode(child) : child);
    }
  }
}

// An element that is replaced while the pointer is down on it gets no click: the press began
// on something that is gone when it ends. What comes from outside, at a moment nobody chose,
// therefore waits for the pointer to be let go.
const held: (() => void)[] = [];
let down = false;
let watching = false;
let longest: ReturnType<typeof setTimeout> | undefined;
/** A press that lasts longer than this is a drag or a rest, and no longer waited for. */
const LONGEST_PRESS_MS = 3000;

function letGo(): void {
  if (!down) {
    return;
  }
  down = false;
  clearTimeout(longest);
  // The click of this press comes right after the release: what waited comes after the click.
  setTimeout(handOn, 0);
}

function handOn(): void {
  while (!down && held.length > 0) {
    try {
      held.shift()?.();
    } catch (error) {
      // One thing that cannot be drawn must not keep the others waiting, and with them all that comes later.
      console.error(error);
    }
  }
}

/**
 * Does `act` now, or once the pointer that is down was let go. For everything that draws
 * because of a message or a timer and not because of what the user just did. What waits is
 * done in the order it came in.
 */
export function whenReleased(act: () => void): void {
  if (!watching) {
    watching = true;
    window.addEventListener(
      'pointerdown',
      () => {
        down = true;
        clearTimeout(longest);
        longest = setTimeout(letGo, LONGEST_PRESS_MS);
      },
      true,
    );
    window.addEventListener('pointerup', letGo, true);
    window.addEventListener('pointercancel', letGo, true);
    window.addEventListener('blur', letGo);
    // Let go outside the page: the page hears of it only when the pointer comes back.
    window.addEventListener('pointermove', (event) => (event.buttons === 0 ? letGo() : undefined), true);
  }
  if (!down && held.length === 0) {
    act();
  } else {
    held.push(act);
  }
}

/** Shows these in `parent` in place of what it held. Anything that is not there is left out. */
export function set(parent: Element, ...children: Child[]): void {
  parent.replaceChildren();
  add(parent, children);
}

const SVG = 'http://www.w3.org/2000/svg';

/** The few signs the view draws, as paths on a 16 px grid. Drawn for this extension. */
const ICONS = {
  chevron: 'M6 3.5 10.5 8 6 12.5',
  down: 'M3.5 6 8 10.5 12.5 6',
  check: 'M3 8.5 6.5 12 13 4.5',
  cross: 'M4 4 12 12M12 4 4 12',
  plus: 'M8 3.5v9M3.5 8h9',
  send: 'M8 13V3.5M3.5 7.5 8 3 12.5 7.5',
  toEnd: 'M8 3v9.5M3.5 8.5 8 13l4.5-4.5',
  stop: 'M4.5 4.5h7v7h-7z',
  file: 'M4 2.5h5l3 3v8H4zM9 2.5v3h3',
  lines: 'M3 4.5h10M3 8h10M3 11.5h6',
  problem: 'M8 2.5 14 13H2zM8 6.5v3M8 11.2v.1',
  folder: 'M2.5 4.5h4l1.5 1.5h5.5v6.5h-11z',
  back: 'M9.5 3.5 5 8l4.5 4.5',
  copy: 'M5.5 5.5h7v7h-7zM3.5 10.5v-7h7',
  plug: 'M6 2.5v3M10 2.5v3M4.5 5.5h7v2.5a3.5 3.5 0 0 1-7 0zM8 11.5v2',
  refresh: 'M12.5 8a4.5 4.5 0 1 1-1.4-3.2M12.5 2.5V5.5H9.5',
  terminal: 'M2.5 3.5h11v9h-11zM5 6.5 7 8 5 9.5M8.5 10h2.5',
  insert: 'M8 2.5v7M5 6.5 8 9.5l3-3M3 12.5h10',
  diff: 'M4.5 2.5v4M2.5 4.5h4M9.5 11.5h4M11 2.5 5 13.5',
  search: 'M7 11.5a4.5 4.5 0 1 1 0-9 4.5 4.5 0 0 1 0 9zM10.5 10.5l3 3',
  lock: 'M4 7.5h8v6H4zM5.5 7.5V5.5a2.5 2.5 0 0 1 5 0v2',
  shield: 'M8 2.5 13 4.5V8c0 3-2.2 4.8-5 5.5C5.2 12.8 3 11 3 8V4.5z',
  pencil: 'M3 13l.6-2.8L10.8 3 13 5.2 5.8 12.4zM9.5 4.5l2 2',
  question: 'M6 6.2a2 2 0 1 1 3 1.7c-.7.5-1 .9-1 1.8M8 12.2v.1',
  info: 'M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 7.5v3.5M8 5v.1',
  trash: 'M3.5 4.5h9M6.5 4.5v-2h3v2M4.5 4.5l.5 9h6l.5-9M6.8 7v4M9.2 7v4',
  key: 'M10.5 8.5a3 3 0 1 0-2.8-2L2.5 11.7v1.8h2V12H6v-1.5h1.3l1.2-1.2c.6.4 1.3.7 2 .7zM11 5v.1',
  server: 'M2.5 3.5h11v4h-11zM2.5 8.5h11v4h-11zM5 5.5v.1M5 10.5v.1',
  external: 'M6.5 3.5h-3v9h9v-3M9 3.5h3.5V7M12.5 3.5l-5 5',
  eye: 'M1.5 8S4 3.5 8 3.5 14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8zM8 10a2 2 0 1 0 0-4 2 2 0 0 0 0 4z',
  bolt: 'M9 2 3.5 9H8l-1 5 5.5-7H8z',
  gauge: 'M3 11.5a5.5 5.5 0 1 1 10 0M8 10.5l2.5-4',
  chat: 'M2.5 3.5h11v7.5H8l-3 2.5V11H2.5z',
  sliders: 'M3 5h6M12 5h1M3 11h1M7 11h6M10.5 3.5v3M5.5 9.5v3',
  book: 'M3 3.5h4.5c.6 0 1 .4 1 1V13c0-.6-.4-1-1-1H3zM13 3.5H8.5v9.5c0-.6.4-1 1-1H13z',
  branch: 'M4.5 5.5v5M4.5 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM4.5 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM11.5 4a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM11.5 7c0 2.6-7 1.4-7 3.5',
  tag: 'M2.5 2.5h5l6 6-5 5-6-6zM5.6 5.5v.1',
  box: 'M8 2 13.5 5v6L8 14 2.5 11V5zM2.5 5 8 8l5.5-3M8 8v6',
  layers: 'M8 2.5 14 5.5 8 8.5 2 5.5zM2 9l6 3 6-3',
  globe: 'M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM2 8h12M8 2c-2.4 2-2.4 10 0 12M8 2c2.4 2 2.4 10 0 12',
  blocks: 'M3 3h4v4H3zM9 3h4v4H9zM3 9h4v4H3zM11 9.5v3M9.5 11h3',
  repo: 'M4 2.5h8v11H4zM4 10.5h8M6.5 5.5h3',
  archive: 'M2.5 3.5h11v3h-11zM3.5 6.5v6.5h9V6.5M6.5 9.2h3',
  play: 'M5 3.5v9l7-4.5z',
  clock: 'M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 4.5V8l2.5 1.5',
  minus: 'M3.5 8h9',
  clip: 'M12.5 7.5 8 12a3 3 0 0 1-4.2-4.2l5-5a2 2 0 0 1 2.9 2.8l-5 5a1 1 0 0 1-1.4-1.4L9.5 5',
  image: 'M2.5 3.5h11v9h-11zM2.5 10.5 6 7.5l3 2.5 2-1.5 2.5 2M10.5 6.2v.1',
  undo: 'M5.5 4 2.5 7l3 3M2.5 7h6.5a3.5 3.5 0 0 1 0 7H7',
  fit: 'M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10',
  turnLeft: 'M3 3v3.5h3.5M3 6.5a5.2 5.2 0 1 1 1.4 5.2',
  turnRight: 'M13 3v3.5H9.5M13 6.5a5.2 5.2 0 1 0-1.4 5.2',
  list: 'M5.5 4h8M5.5 8h8M5.5 12h8M2.5 4v.1M2.5 8v.1M2.5 12v.1',
  graph: 'M5.5 4.5a1.5 1.5 0 1 0-3 0 1.5 1.5 0 0 0 3 0zM13.5 8a1.5 1.5 0 1 0-3 0 1.5 1.5 0 0 0 3 0zM5.5 11.5a1.5 1.5 0 1 0-3 0 1.5 1.5 0 0 0 3 0zM5.5 4.5c3 0 2 3.5 5 3.5M5.5 11.5c3 0 2-3.5 5-3.5',
  pin: 'M8 2.5v4M5 6.5h6l-1 4H6zM8 10.5v3',
  cycle: 'M3.5 6a5 5 0 0 1 9-1.5M12.5 2v2.5H10M12.5 10a5 5 0 0 1-9 1.5M3.5 14v-2.5H6',
  user: 'M8 8a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM3 13.5c.5-2.5 2.5-3.5 5-3.5s4.5 1 5 3.5',
  noEntry: 'M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM3.8 3.8l8.4 8.4',
  stages: 'M2 6h3v4H2zM6.5 6h3v4h-3zM11 6h3v4h-3zM5 8h1.5M9.5 8H11',
  merge: 'M4.5 5.5v5M4.5 10.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM4.5 2.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM11.5 9a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM4.5 5.5c0 3.5 3 5 5.5 5',
  database: 'M3 4.5c0-1.1 2.2-2 5-2s5 .9 5 2-2.2 2-5 2-5-.9-5-2zM3 4.5v7c0 1.1 2.2 2 5 2s5-.9 5-2v-7M3 8c0 1.1 2.2 2 5 2s5-.9 5-2',
  network: 'M6.5 2.5h3v3h-3zM2.5 10.5h3v3h-3zM10.5 10.5h3v3h-3zM8 5.5V8M4 10.5V8h8v2.5',
  cloud: 'M4.5 12.5a3 3 0 0 1-.4-6 4 4 0 0 1 7.7 1 2.5 2.5 0 0 1-.3 5z',
  template: 'M3 2.5h10v11H3zM3 6h10M6.5 6v7.5',
} as const;

export type IconName = keyof typeof ICONS;

export function icon(name: IconName, filled = false): SVGSVGElement {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('class', `icon icon-${name}`);
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS(SVG, 'path');
  path.setAttribute('d', ICONS[name]);
  path.setAttribute('fill', filled ? 'currentColor' : 'none');
  path.setAttribute('stroke', 'currentColor');
  path.setAttribute('stroke-width', '1.5');
  path.setAttribute('stroke-linecap', 'round');
  path.setAttribute('stroke-linejoin', 'round');
  svg.appendChild(path);
  return svg;
}

/** The sign of the extension, as its entry in the activity bar draws it. */
export function mark(): SVGSVGElement {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('class', 'mark');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of ['M18 5.9A8.6 8.6 0 1 0 18 18.1', 'M9.2 9.6 12.2 15.2 15.2 9.6']) {
    const path = document.createElementNS(SVG, 'path');
    path.setAttribute('d', d);
    path.setAttribute('fill', 'none');
    path.setAttribute('stroke', 'currentColor');
    path.setAttribute('stroke-width', '2.2');
    path.setAttribute('stroke-linecap', 'round');
    path.setAttribute('stroke-linejoin', 'round');
    svg.appendChild(path);
  }
  return svg;
}

/** A button that is a sign alone, said in words to a pointer that rests on it and to a screen reader. */
export function iconButton(label: string, sign: IconName, onClick: (event: MouseEvent) => void, attributes: Attributes = {}): HTMLButtonElement {
  const { class: extra, ...rest } = attributes;
  return button(label, { class: `icon-btn${typeof extra === 'string' ? ` ${extra}` : ''}`, ...rest }, onClick, icon(sign));
}

/** For a moment a button says that what it does was done, in a word and by a tick. */
/**
 * Puts text on the clipboard and says at the button that it is there, or that it is not:
 * a page may be refused the clipboard, and then nothing must look as if it had worked.
 */
export function copyText(target: HTMLButtonElement, text: string): void {
  // The type says it is always there; a page that is not trusted with it has none.
  const clipboard = navigator.clipboard as Clipboard | undefined;
  const copying: Promise<void> = clipboard === undefined ? Promise.reject(new Error('no clipboard')) : clipboard.writeText(text);
  copying.then(
    () => confirmDone(target, 'Copied'),
    () => confirmDone(target, 'Could not copy', 'cross'),
  );
}

export function confirmDone(target: HTMLButtonElement, said: string, sign: IconName = 'check'): void {
  const [label, children] = [target.getAttribute('aria-label'), [...target.childNodes]];
  target.replaceChildren(icon(sign));
  target.setAttribute('aria-label', said);
  target.title = said;
  target.classList.add(sign === 'check' ? 'done' : 'undone');
  setTimeout(() => {
    target.replaceChildren(...children);
    target.classList.remove('done', 'undone');
    if (label !== null) {
      target.setAttribute('aria-label', label);
      target.title = label;
    }
  }, 1400);
}

export function button(
  label: string,
  attributes: Attributes,
  onClick: (event: MouseEvent) => void,
  ...children: Child[]
): HTMLButtonElement {
  const element = h('button', { type: 'button', ...attributes }, ...(children.length > 0 ? children : [label]));
  if (children.length > 0) {
    element.setAttribute('aria-label', label);
    element.title = label;
  }
  element.addEventListener('click', onClick);
  return element;
}

/**
 * Text the user is about to decide on, drawn exactly: characters that would hide or
 * reorder it are spelled out and marked.
 */
export function exact(text: string): DocumentFragment {
  const fragment = document.createDocumentFragment();
  for (const segment of segments(text)) {
    fragment.appendChild(
      segment.hidden
        ? h('span', { class: 'hidden-char', title: 'A character that would not be visible' }, segment.text)
        : document.createTextNode(segment.text),
    );
  }
  return fragment;
}

/**
 * What the program said, with the names it set between backticks shown as code: a command,
 * a file, a setting. Nothing else in it is read as markup, and what would hide in it is
 * spelled out as everywhere.
 */
export function worded(text: string): Node[] {
  return text.split('`').map((part, index) => {
    if (index % 2 === 0 || part === '') {
      return exact(part);
    }
    const code = h('code', {});
    code.appendChild(exact(part));
    return code;
  });
}
