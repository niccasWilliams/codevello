// The prompt: text, the context that goes with it, mode and model, send and stop.

import type { ChoiceGroup } from '../agent/protocol';
import { withMentions, withRequest } from '../shared/draft';
import type { AutoContext, Frame, Select } from '../shared/model';
import { usageShown } from '../shared/usage';
import { draft, keepDraft, send } from './api';
import { add, button, h, icon } from './dom';

const SEARCH_DELAY_MS = 120;
const MAX_ROWS_PX = 220;
/** `@` and what was typed after it, up to the cursor. */
const MENTION = /(^|\s)@([^\s@]*)$/;

export class Composer {
  readonly element: HTMLElement;
  private readonly input = h('textarea', {
    rows: '1',
    placeholder: 'Ask for a change, or type @ to add a file',
    'aria-label': 'Prompt',
    spellcheck: 'false',
    // A text field with a list of files that opens at `@`, which is how it is announced.
    role: 'combobox',
    'aria-autocomplete': 'list',
    'aria-controls': 'file-suggestions',
    'aria-expanded': 'false',
  });
  private readonly queued = h('div', { class: 'queued' });
  private readonly chips = h('div', { class: 'chips' });
  private readonly suggestions = h('div', { class: 'suggestions', id: 'file-suggestions', role: 'listbox', 'aria-label': 'Files' });
  private readonly controls = h('div', { class: 'controls' });
  private frame: Frame | undefined;
  /** What the user switched on or off, by label, so a new selection starts as the setting says. */
  private readonly choice = new Map<string, boolean>();
  /** What the parts above and below the prompt were last drawn from. */
  private readonly drawn = { queued: '', chips: '', controls: '' };
  private submitButton: HTMLButtonElement | undefined;
  private found: readonly string[] = [];
  private chosen = 0;
  private searchSeq = 0;
  private searchTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    this.suggestions.hidden = true;
    this.queued.hidden = true;
    this.element = h('div', { class: 'composer' }, this.suggestions, this.queued, this.chips, this.input, this.controls);
    this.input.value = draft();
    this.input.addEventListener('input', () => {
      keepDraft(this.input.value);
      this.grow();
      this.suggest();
      this.enableSubmit();
    });
    // The box is as tall as its text, which wraps anew when the view gets wider or narrower.
    let width = 0;
    new ResizeObserver(() => {
      if (this.input.clientWidth !== width) {
        width = this.input.clientWidth;
        this.grow();
      }
    }).observe(this.input);
    this.input.addEventListener('keydown', (event) => this.key(event));
    this.input.addEventListener('blur', () => setTimeout(() => this.closeSuggestions(), 150));
    queueMicrotask(() => this.grow());
  }

  focus(): void {
    this.input.focus();
  }

  /**
   * Puts a request or mentions of files into the prompt and the cursor behind them. What
   * is written there stays, and nothing is sent: that is the user's step.
   */
  compose(request: string | undefined, mentions: readonly string[] = []): void {
    this.input.value = withMentions(withRequest(this.input.value, request ?? ''), mentions);
    keepDraft(this.input.value);
    this.grow();
    this.closeSuggestions();
    this.enableSubmit();
    this.input.focus();
    this.input.setSelectionRange(this.input.value.length, this.input.value.length);
    this.input.scrollTop = this.input.scrollHeight;
  }

  /**
   * Takes a new state of the chat. A part is drawn again only if what it shows changed:
   * a button that is replaced under the pointer between press and release gets no click.
   */
  update(frame: Frame): void {
    this.frame = frame;
    this.input.placeholder = frame.running
      ? 'Write the next message; it is sent when this answer is done'
      : 'Ask for a change, or type @ to add a file';
    this.draw('queued', frame.queued ?? '', () => this.drawQueued());
    this.draw('chips', JSON.stringify([frame.context, frame.autoContext]), () => this.drawChips());
    this.draw('controls', JSON.stringify([frame.mode, frame.model, frame.usage, frame.running]), () => this.drawControls());
  }

  private draw(part: 'queued' | 'chips' | 'controls', from: string, draw: () => void): void {
    if (this.drawn[part] !== from) {
      this.drawn[part] = from;
      draw();
    }
  }

  /** The message that waits for the answer to end, and the way to take it back. */
  private drawQueued(): void {
    const text = this.frame?.queued;
    this.queued.hidden = text === undefined;
    if (text === undefined) {
      this.queued.replaceChildren();
      return;
    }
    const state = 'Sent when this answer is done. Press to take it back into the prompt.';
    const back = button(`Next message: ${state}`, { class: 'ghost small' }, () => send({ type: 'unqueue' }), icon('cross'));
    back.title = state;
    this.queued.replaceChildren(h('span', { class: 'queued-label' }, 'Next'), h('span', { class: 'queued-text' }, text), back);
  }

  private grow(): void {
    this.input.style.height = 'auto';
    this.input.style.height = `${Math.min(this.input.scrollHeight + 2, MAX_ROWS_PX)}px`;
  }

  private auto(): AutoContext {
    return this.frame?.autoContext ?? 'fileAndSelection';
  }

  /** A choice for the file is kept apart for when lines of it are selected, where it starts off. */
  private fileKey(): string {
    const { file, selection } = this.frame?.context ?? {};
    return `${selection === undefined ? 'file' : 'file-besides-selection'}:${file}`;
  }

  private withFile(): boolean {
    const { file, selection } = this.frame?.context ?? {};
    // With a selection the whole file is extra, so it starts switched off.
    const usual = this.auto() === 'fileAndSelection' && selection === undefined;
    return file !== undefined && (this.choice.get(this.fileKey()) ?? usual);
  }

  private withSelection(): boolean {
    const selection = this.frame?.context.selection;
    return selection !== undefined && (this.choice.get(`selection:${selection}`) ?? this.auto() !== 'never');
  }

  private toggle(key: string, now: boolean): void {
    this.choice.set(key, !now);
    this.drawChips();
  }

  private chip(label: string, on: boolean, key: string, sign: 'file' | 'lines'): HTMLElement {
    const text = h('span', { class: 'chip-label' }, label);
    const state = on ? 'Included with the next prompt. Press to leave it out.' : 'Not included. Press to include it.';
    const chip = button(`${label}: ${state}`, { class: on ? 'chip on' : 'chip', 'aria-pressed': String(on) }, () =>
      this.toggle(key, on),
    icon(sign), text, icon(on ? 'cross' : 'plus'));
    chip.title = state;
    return chip;
  }

  /** Problems are there because the user put them there, so one press takes them out again. */
  private problemsChip(label: string, detail: string): HTMLElement {
    const state = `${detail}. Goes with the next prompt. Press to take it out.`;
    const chip = button(`${label}: ${state}`, { class: 'chip on' }, () => send({ type: 'dropProblems' }),
    icon('problem'), h('span', { class: 'chip-label count' }, label), icon('cross'));
    chip.title = state;
    return chip;
  }

  private drawChips(): void {
    const { file, selection, problems } = this.frame?.context ?? {};
    const chips: HTMLElement[] = [];
    if (problems !== undefined) {
      chips.push(this.problemsChip(problems.label, problems.detail));
    }
    if (selection !== undefined) {
      chips.push(this.chip(selection, this.withSelection(), `selection:${selection}`, 'lines'));
    }
    if (file !== undefined) {
      chips.push(this.chip(file, this.withFile(), this.fileKey(), 'file'));
    }
    const focused = this.chips.contains(document.activeElement) ? [...this.chips.children].indexOf(document.activeElement as Element) : -1;
    this.chips.replaceChildren(...chips);
    this.chips.hidden = chips.length === 0;
    // A chip that was pressed by key keeps the focus, so it can be pressed back.
    (chips[focused] ?? (focused >= 0 ? this.input : undefined))?.focus();
  }

  private select(label: string, select: Select, change: (value: string) => void): HTMLSelectElement {
    const element = h('select', { 'aria-label': label, title: label });
    const option = (entry: ChoiceGroup['options'][number]): HTMLOptionElement => {
      const node = h('option', { value: entry.value }, entry.name);
      node.selected = entry.value === select.current;
      if (entry.description !== undefined) {
        node.title = entry.description;
      }
      return node;
    };
    for (const group of select.groups) {
      if (group.name === '') {
        add(element, group.options.map(option));
      } else {
        const optgroup = h('optgroup', { label: group.name });
        add(optgroup, group.options.map(option));
        element.appendChild(optgroup);
      }
    }
    element.addEventListener('change', () => change(element.value));
    return element;
  }

  private drawControls(): void {
    const frame = this.frame;
    if (frame === undefined) {
      return;
    }
    const nodes: (Node | false)[] = [];
    if (frame.mode !== undefined) {
      const mode = this.select('Permission mode', frame.mode, (value) => send({ type: 'setMode', value }));
      mode.classList.add('mode');
      nodes.push(mode);
    }
    if (frame.model !== undefined) {
      const model = this.select('Model', frame.model, (value) => send({ type: 'setModel', value }));
      model.classList.add('model');
      model.disabled = frame.running;
      nodes.push(model);
    }
    nodes.push(h('span', { class: 'spacer' }));
    if (frame.usage !== undefined) {
      const { text, title, high } = usageShown(frame.usage);
      nodes.push(h('span', { class: high ? 'usage high' : 'usage', title, 'aria-label': title }, text));
    }
    if (frame.running) {
      this.submitButton = undefined;
      nodes.push(button('Stop (Esc)', { class: 'send stop' }, () => send({ type: 'stop' }), icon('stop', true)));
    } else {
      this.submitButton = button('Send', { class: 'send' }, () => this.submit(), icon('send'));
      this.enableSubmit();
      nodes.push(this.submitButton);
    }
    const hadFocus = this.controls.contains(document.activeElement)
      ? (document.activeElement as HTMLElement).getAttribute('aria-label')
      : null;
    this.controls.replaceChildren();
    add(this.controls, nodes);
    if (hadFocus !== null) {
      this.controls.querySelector<HTMLElement>(`[aria-label="${hadFocus}"]`)?.focus();
    }
  }

  private enableSubmit(): void {
    if (this.submitButton !== undefined) {
      this.submitButton.disabled = this.input.value.trim() === '';
    }
  }

  /** Sends the prompt. While an answer is written, the chat keeps it as the next message. */
  private submit(): void {
    const text = this.input.value;
    if (text.trim() === '' || this.frame?.blocked !== undefined) {
      return;
    }
    send({ type: 'send', text, withFile: this.withFile(), withSelection: this.withSelection() });
    this.input.value = '';
    keepDraft('');
    this.grow();
    this.closeSuggestions();
    this.enableSubmit();
  }

  private key(event: KeyboardEvent): void {
    if (event.isComposing) {
      return;
    }
    if (!this.suggestions.hidden && this.found.length > 0) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        const step = event.key === 'ArrowDown' ? 1 : -1;
        this.chosen = (this.chosen + step + this.found.length) % this.found.length;
        this.drawSuggestions();
        return;
      }
      if (event.key === 'Enter' || event.key === 'Tab') {
        event.preventDefault();
        this.insert(this.found[this.chosen] ?? '');
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        this.closeSuggestions();
        return;
      }
    }
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      this.submit();
    }
  }

  // ----- @ file mentions -----

  private mention(): RegExpExecArray | null {
    return MENTION.exec(this.input.value.slice(0, this.input.selectionStart));
  }

  private suggest(): void {
    clearTimeout(this.searchTimer);
    const mention = this.mention();
    if (mention === null || this.frame?.canSearchFiles !== true) {
      this.closeSuggestions();
      return;
    }
    const query = mention[2] ?? '';
    this.searchTimer = setTimeout(() => {
      this.searchSeq += 1;
      send({ type: 'searchFiles', seq: this.searchSeq, query });
    }, SEARCH_DELAY_MS);
  }

  filesFound(seq: number, paths: readonly string[]): void {
    if (seq !== this.searchSeq || this.mention() === null) {
      return;
    }
    // A mention ends at the first blank, so a path with one cannot be named this way.
    this.found = paths.filter((path) => !/\s/.test(path));
    this.chosen = 0;
    this.drawSuggestions();
  }

  private drawSuggestions(): void {
    const rows = this.found.map((path, index) => {
      const cut = path.lastIndexOf('/') + 1;
      const row = h(
        'div',
        { class: 'suggestion', id: `file-suggestion-${index}`, role: 'option', 'aria-selected': String(index === this.chosen) },
        h('span', { class: 'suggestion-name' }, path.slice(cut)),
        cut > 0 && h('span', { class: 'suggestion-dir' }, path.slice(0, cut - 1)),
      );
      // `mousedown`, so the prompt keeps its focus and its cursor.
      row.addEventListener('mousedown', (event) => {
        event.preventDefault();
        this.insert(path);
      });
      return row;
    });
    this.suggestions.replaceChildren(...rows);
    this.suggestions.hidden = rows.length === 0;
    this.input.setAttribute('aria-expanded', String(rows.length > 0));
    if (rows.length > 0) {
      this.input.setAttribute('aria-activedescendant', `file-suggestion-${this.chosen}`);
    } else {
      this.input.removeAttribute('aria-activedescendant');
    }
    this.suggestions.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }

  private closeSuggestions(): void {
    clearTimeout(this.searchTimer);
    this.found = [];
    this.suggestions.hidden = true;
    this.input.setAttribute('aria-expanded', 'false');
    this.input.removeAttribute('aria-activedescendant');
  }

  private insert(path: string): void {
    const mention = this.mention();
    if (mention === null || path === '') {
      return;
    }
    const caret = this.input.selectionStart;
    const start = caret - (mention[2] ?? '').length;
    const text = this.input.value;
    this.input.value = `${text.slice(0, start)}${path} ${text.slice(caret)}`;
    const end = start + path.length + 1;
    this.input.setSelectionRange(end, end);
    keepDraft(this.input.value);
    this.closeSuggestions();
    this.grow();
  }
}
