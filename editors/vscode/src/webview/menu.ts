// A list to choose from that opens at its button, and the small window that opens the
// same way. Both work by pointer and by keys alone, close on Escape, on a press beside
// them and when the view loses the focus, and give the focus back to where it was.

import { add, h, icon } from './dom';

export interface MenuEntry {
  readonly value: string;
  readonly name: string;
  readonly description?: string;
  /** A short fact at the end of the line, such as the size of a model's context window. */
  readonly meta?: string;
  /** Marked as new in the list. */
  readonly isNew?: boolean;
}

export interface MenuGroup {
  readonly name: string;
  readonly entries: readonly MenuEntry[];
  /** Said below the name of the group, such as why it lists nothing. */
  readonly note?: string;
}

export interface MenuContent {
  readonly groups: readonly MenuGroup[];
  readonly current?: string;
}

export interface MenuOptions extends MenuContent {
  /** What the list is, for a screen reader. */
  readonly label: string;
  readonly anchor: HTMLElement;
  /** A field to narrow the list down. Without a word here it is there for long lists. */
  readonly search?: boolean;
  readonly searchLabel?: string;
  /** Typed text that names nothing in the list can be taken as it is. */
  readonly ownValue?: (typed: string) => string | undefined;
  readonly foot?: (menu: Menu) => (Node | false)[];
  readonly onPick: (value: string) => void;
  readonly onClose?: () => void;
}

export interface Menu {
  close(): void;
  /** Shows other entries in the list that is open, as after its content was asked for again. */
  update(content: MenuContent): void;
  /** Says something below the list, such as that it is being loaded. */
  say(text: string, isError?: boolean): void;
}

const MARGIN = 8;
const SEARCH_FROM = 8;
let open: { close(): void } | undefined;
let serial = 0;

interface Floating {
  readonly element: HTMLElement;
  place(): void;
  close(): void;
}

/** With this much room below its anchor a layer opens downwards, as lists usually do. */
const ENOUGH_BELOW = 280;

/**
 * A layer above the view at `anchor`. It opens below it where there is room enough, as on a
 * page, and else on the side with more room: above the prompt at the foot of the side bar.
 * The side depends on the room alone, so it does not change while a list is searched.
 */
function float(anchor: HTMLElement, element: HTMLElement, width: number, onClose: () => void, tallest = 420): Floating {
  open?.close();
  const place = (): void => {
    const at = anchor.getBoundingClientRect();
    const [viewWidth, viewHeight] = [document.documentElement.clientWidth, document.documentElement.clientHeight];
    const wide = Math.min(Math.max(width, at.width), viewWidth - 2 * MARGIN);
    const above = at.top - MARGIN * 2;
    const below = viewHeight - at.bottom - MARGIN * 2;
    const up = below < ENOUGH_BELOW && above > below;
    element.style.width = `${wide}px`;
    element.style.left = `${Math.max(MARGIN, Math.min(at.left, viewWidth - wide - MARGIN))}px`;
    element.style.maxHeight = `${Math.max(120, Math.min(up ? above : below, tallest))}px`;
    element.style.top = up ? '' : `${at.bottom + 4}px`;
    element.style.bottom = up ? `${viewHeight - at.top + 4}px` : '';
  };
  let closed = false;
  const outside = (event: Event): void => {
    if (event.target instanceof Node && !element.contains(event.target) && !anchor.contains(event.target)) {
      close(false);
    }
  };
  const resized = (): void => place();
  const blurred = (): void => close(false);
  const close = (refocus = true): void => {
    if (closed) {
      return;
    }
    closed = true;
    open = undefined;
    document.removeEventListener('pointerdown', outside, true);
    window.removeEventListener('resize', resized);
    window.removeEventListener('blur', blurred);
    const hadFocus = element.contains(document.activeElement);
    element.remove();
    anchor.setAttribute('aria-expanded', 'false');
    if (refocus && hadFocus) {
      anchor.focus();
    }
    onClose();
  };
  document.addEventListener('pointerdown', outside, true);
  window.addEventListener('resize', resized);
  window.addEventListener('blur', blurred);
  element.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      // Escape closes what is open and nothing else: it does not also stop an answer.
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === 'Tab') {
      const stops = [...element.querySelectorAll<HTMLElement>('button:not(:disabled), input, [tabindex="0"]')];
      const [first, last] = [stops[0], stops[stops.length - 1]];
      // The focus stays in what is open until it is closed.
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last?.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first?.focus();
      }
    }
  });
  anchor.setAttribute('aria-expanded', 'true');
  document.body.appendChild(element);
  place();
  const floating = { element, place, close: () => close() };
  open = floating;
  return floating;
}

/** Closes the list or window that is open, if one is. */
export function closeFloating(): void {
  open?.close();
}

export function openMenu(options: MenuOptions): Menu {
  serial += 1;
  const id = `menu-${serial}`;
  let content: MenuContent = options;
  let shown: MenuEntry[] = [];
  let active = 0;
  const total = options.groups.reduce((sum, group) => sum + group.entries.length, 0);
  const withSearch = options.search ?? total >= SEARCH_FROM;
  const list = h('div', { class: 'menu-list', role: 'listbox', id, 'aria-label': options.label, tabindex: withSearch ? undefined : '0' });
  const input = h('input', {
    type: 'search',
    placeholder: options.searchLabel ?? 'Search',
    'aria-label': options.searchLabel ?? 'Search',
    role: 'combobox',
    'aria-controls': id,
    'aria-expanded': 'true',
    'aria-autocomplete': 'list',
    spellcheck: 'false',
  });
  const said = h('span', { class: 'said', role: 'status' });
  said.hidden = true;
  const element = h('div', { class: 'menu' }, withSearch && h('div', { class: 'menu-search' }, icon('search'), input), list);
  const focusTarget = withSearch ? input : list;

  const mark = (): void => {
    list.querySelectorAll('.menu-item').forEach((row, index) => row.classList.toggle('active', index === active));
    const row = list.querySelector<HTMLElement>('.menu-item.active');
    if (row === null) {
      focusTarget.removeAttribute('aria-activedescendant');
    } else {
      focusTarget.setAttribute('aria-activedescendant', row.id);
      row.scrollIntoView({ block: 'nearest' });
    }
  };

  const pick = (value: string): void => {
    floating.close();
    options.onPick(value);
  };

  const draw = (keep = false): void => {
    const words = input.value.trim().toLowerCase().split(/\s+/).filter((word) => word !== '');
    const matches = (entry: MenuEntry, group: string): boolean => {
      const hay = `${entry.name} ${entry.value} ${group} ${entry.description ?? ''}`.toLowerCase();
      return words.every((word) => hay.includes(word));
    };
    const rows: Node[] = [];
    shown = [];
    for (const group of content.groups) {
      const entries = group.entries.filter((entry) => matches(entry, group.name));
      if (entries.length === 0 && (group.note === undefined || words.length > 0)) {
        continue;
      }
      if (group.name !== '') {
        rows.push(h('div', { class: 'menu-group eyebrow', role: 'presentation' }, group.name));
      }
      if (group.note !== undefined && words.length === 0) {
        rows.push(h('div', { class: 'menu-empty menu-about', role: 'presentation' }, group.note));
      }
      for (const entry of entries) {
        const index = shown.length;
        shown.push(entry);
        const row = h(
          'div',
          { class: 'menu-item', role: 'option', id: `${id}-${index}`, 'aria-selected': String(entry.value === content.current) },
          icon('check'),
          h('span', { class: 'menu-name' }, entry.name, entry.isNew === true && h('span', { class: 'new-mark' }, 'New')),
          entry.meta !== undefined && h('span', { class: 'menu-meta' }, entry.meta),
          entry.description !== undefined && h('span', { class: 'menu-desc' }, entry.description),
        );
        row.addEventListener('click', () => pick(entry.value));
        row.addEventListener('pointermove', () => {
          if (active !== index) {
            active = index;
            mark();
          }
        });
        rows.push(row);
      }
    }
    const own = options.ownValue?.(input.value.trim());
    if (own !== undefined && !shown.some((entry) => entry.value === own)) {
      const index = shown.length;
      shown.push({ value: own, name: own });
      const row = h('div', { class: 'menu-item', role: 'option', id: `${id}-${index}`, 'aria-selected': 'false' }, icon('check'), h('span', { class: 'menu-name' }, `Use "${own}"`));
      row.addEventListener('click', () => pick(own));
      rows.push(row);
    }
    if (shown.length === 0 && rows.length === 0) {
      rows.push(h('div', { class: 'menu-empty' }, words.length > 0 ? 'Nothing matches.' : 'Nothing to choose from.'));
    }
    list.replaceChildren(...rows);
    if (!keep) {
      const current = shown.findIndex((entry) => entry.value === content.current);
      active = words.length > 0 || current < 0 ? 0 : current;
    }
    active = Math.max(0, Math.min(active, shown.length - 1));
    mark();
  };

  let typed = '';
  let typedAt = 0;
  element.addEventListener('keydown', (event) => {
    if (event.isComposing) {
      return;
    }
    const move = (to: number): void => {
      event.preventDefault();
      if (shown.length > 0) {
        active = (to + shown.length) % shown.length;
        mark();
      }
    };
    const inList = document.activeElement === focusTarget;
    if (event.key === 'ArrowDown') {
      focusTarget.focus();
      move(inList ? active + 1 : active);
    } else if (event.key === 'ArrowUp') {
      focusTarget.focus();
      move(inList ? active - 1 : active);
    } else if (!inList) {
      return;
    } else if (event.key === 'Home' && !withSearch) {
      move(0);
    } else if (event.key === 'End' && !withSearch) {
      move(shown.length - 1);
    } else if (event.key === 'PageDown') {
      move(Math.min(shown.length - 1, active + 8));
    } else if (event.key === 'PageUp') {
      move(Math.max(0, active - 8));
    } else if (event.key === 'Enter' || (event.key === ' ' && !withSearch)) {
      event.preventDefault();
      const entry = shown[active];
      if (entry !== undefined) {
        pick(entry.value);
      }
    } else if (!withSearch && event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
      // Without a field to search in, letters lead to the entry that begins with them.
      typed = Date.now() - typedAt > 700 ? event.key : typed + event.key;
      typedAt = Date.now();
      const found = shown.findIndex((entry) => entry.name.toLowerCase().startsWith(typed.toLowerCase()));
      if (found >= 0) {
        move(found);
      }
    }
  });
  input.addEventListener('input', () => draw());

  const floating = float(options.anchor, element, 300, () => options.onClose?.());
  const menu: Menu = {
    close: () => floating.close(),
    update: (next) => {
      content = next;
      draw(true);
      floating.place();
    },
    say: (text, isError = false) => {
      said.textContent = text;
      said.hidden = text === '';
      said.classList.toggle('err', isError);
      floating.place();
    },
  };
  const foot = options.foot?.(menu) ?? [];
  if (foot.some((node) => node !== false)) {
    const bar = h('div', { class: 'menu-foot' });
    add(bar, [...foot, said]);
    element.appendChild(bar);
  }
  draw();
  floating.place();
  focusTarget.focus();
  mark();
  return menu;
}

/** A small window at a button, for something to read and act on. */
export function openPopover(anchor: HTMLElement, label: string, body: HTMLElement, onClose: () => void = () => undefined): { close(): void; place(): void } {
  const element = h('div', { class: 'menu popover', role: 'dialog', 'aria-label': label, tabindex: '-1' }, body);
  // An account is read as a whole, so it takes the room there is before it scrolls.
  const floating = float(anchor, element, 320, onClose, 560);
  element.focus();
  return floating;
}

/** The button a list opens at: what is chosen, and a sign that there is more. */
export function picker(label: string, shown: string, sign: Node | false, onOpen: (anchor: HTMLButtonElement) => void, extraClass = '', key = label): HTMLButtonElement {
  const element = h(
    'button',
    { type: 'button', class: `picker ${extraClass}`.trim(), 'aria-haspopup': 'listbox', 'aria-expanded': 'false', 'aria-label': `${label}: ${shown}`, title: `${label}: ${shown}`, 'data-picker': key },
    sign,
    h('span', { class: 'picker-label' }, shown),
    icon('down'),
  );
  element.addEventListener('click', () => {
    if (element.getAttribute('aria-expanded') === 'true') {
      closeFloating();
    } else {
      onOpen(element);
    }
  });
  return element;
}
