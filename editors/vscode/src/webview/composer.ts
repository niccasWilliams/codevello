// The prompt: text, the context that goes with it, mode and model, send and stop.

import type { ChoiceGroup } from '../agent/protocol';
import { withMentions, withRequest } from '../shared/draft';
import type { Frame, Select } from '../shared/model';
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
  private readonly chips = h('div', { class: 'chips' });
  private readonly suggestions = h('div', { class: 'suggestions', id: 'file-suggestions', role: 'listbox', 'aria-label': 'Files' });
  private readonly controls = h('div', { class: 'controls' });
  private frame: Frame | undefined;
  /** What the user switched off, by label, so a new selection starts switched on again. */
  private readonly without = new Set<string>();
  private found: readonly string[] = [];
  private chosen = 0;
  private searchSeq = 0;
  private searchTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    this.suggestions.hidden = true;
    this.element = h('div', { class: 'composer' }, this.suggestions, this.chips, this.input, this.controls);
    this.input.value = draft();
    this.input.addEventListener('input', () => {
      keepDraft(this.input.value);
      this.grow();
      this.suggest();
      this.drawControls();
    });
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
    this.drawControls();
    this.input.focus();
    this.input.setSelectionRange(this.input.value.length, this.input.value.length);
    this.input.scrollTop = this.input.scrollHeight;
  }

  update(frame: Frame): void {
    this.frame = frame;
    this.drawChips();
    this.drawControls();
  }

  private grow(): void {
    this.input.style.height = 'auto';
    this.input.style.height = `${Math.min(this.input.scrollHeight + 2, MAX_ROWS_PX)}px`;
  }

  private withFile(): boolean {
    const { file, selection } = this.frame?.context ?? {};
    // With a selection the whole file is extra, so it starts switched off.
    const wanted = selection === undefined ? !this.without.has(`file:${file}`) : this.without.has(`nofile:${file}`);
    return file !== undefined && wanted;
  }

  private withSelection(): boolean {
    const selection = this.frame?.context.selection;
    return selection !== undefined && !this.without.has(`selection:${selection}`);
  }

  private toggle(key: string): void {
    if (this.without.has(key)) {
      this.without.delete(key);
    } else {
      this.without.add(key);
    }
    this.drawChips();
  }

  private chip(label: string, on: boolean, key: string, sign: 'file' | 'lines'): HTMLElement {
    const text = h('span', { class: 'chip-label' }, label);
    const state = on ? 'Included with the next prompt. Press to leave it out.' : 'Not included. Press to include it.';
    const chip = button(`${label}: ${state}`, { class: on ? 'chip on' : 'chip', 'aria-pressed': String(on) }, () =>
      this.toggle(key),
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
      const key = selection === undefined ? `file:${file}` : `nofile:${file}`;
      chips.push(this.chip(file, this.withFile(), key, 'file'));
    }
    this.chips.replaceChildren(...chips);
    this.chips.hidden = chips.length === 0;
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
      const percent = Math.min(100, Math.round((frame.usage.used / frame.usage.size) * 100));
      const title = `${frame.usage.used.toLocaleString()} of ${frame.usage.size.toLocaleString()} tokens of the context window used`;
      nodes.push(h('span', { class: percent >= 80 ? 'usage high' : 'usage', title, 'aria-label': title }, `${percent}%`));
    }
    if (frame.running) {
      nodes.push(button('Stop', { class: 'send stop' }, () => send({ type: 'stop' }), icon('stop', true)));
    } else {
      const submit = button('Send', { class: 'send', disabled: this.input.value.trim() === '' }, () => this.submit(), icon('send'));
      nodes.push(submit);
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

  private submit(): void {
    const text = this.input.value;
    if (text.trim() === '' || this.frame?.running === true || this.frame?.blocked !== undefined) {
      return;
    }
    send({ type: 'send', text, withFile: this.withFile(), withSelection: this.withSelection() });
    this.input.value = '';
    keepDraft('');
    this.grow();
    this.closeSuggestions();
    this.drawControls();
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
