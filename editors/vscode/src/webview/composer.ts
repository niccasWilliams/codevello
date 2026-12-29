// The prompt: text, the context that goes with it, mode and model, send and stop.

import type { Choice } from '../agent/protocol';
import { type Pending, sizeText } from '../shared/attachments';
import { withMentions, withRequest } from '../shared/draft';
import { tokens } from '../shared/format';
import type { AutoContext, ContextAnswer, Frame, Select } from '../shared/model';
import { usageShown } from '../shared/usage';
import { draft, keepDraft, send } from './api';
import { attachAll, attachRead, carriesFiles, draggedUris, pictureUrl } from './attach';
import { contextBody, ring } from './context';
import { add, button, h, icon, iconButton, type IconName, set } from './dom';
import { showPicture } from './lightbox';
import { pathParts } from './render';
import { closeFloating, type Menu, type MenuContent, type MenuGroup, openMenu, openPopover, picker } from './menu';

const SEARCH_DELAY_MS = 120;
const MAX_ROWS_PX = 220;
/** `@` and what was typed after it, up to the cursor. */
const MENTION = /(^|\s)@([^\s@]*)$/;
const PLACEHOLDER = 'Ask for a change, or @ a file';

const MODE_SIGN: Readonly<Record<string, IconName>> = { 'read-only': 'eye', ask: 'shield', auto: 'bolt' };

type Kind = 'mode' | 'model' | 'thought';

function chosen(select: Select): Choice | undefined {
  return select.groups.flatMap((group) => group.options).find((option) => option.value === select.current);
}

function groupsOf(select: Select, kind: Kind): MenuGroup[] {
  return select.groups.map((group) => ({
    name: group.name,
    ...(group.note === undefined ? {} : { note: group.note }),
    entries: group.options.map((option) => ({
      value: option.value,
      name: option.name,
      ...(option.description === undefined ? {} : { description: option.description }),
      ...(kind === 'model' && option.contextWindow !== undefined ? { meta: tokens(option.contextWindow) } : {}),
      ...(option.warning !== undefined ? { meta: 'asks first' } : {}),
      ...(option.isNew === true ? { isNew: true } : {}),
    })),
  }));
}

export class Composer {
  readonly element: HTMLElement;
  private readonly input = h('textarea', {
    rows: '1',
    placeholder: PLACEHOLDER,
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
  /** What is attached to the next message, each with the way to take it out again. */
  private readonly tray = h('div', { class: 'tray', role: 'group', 'aria-label': 'Attached to the next message' });
  private readonly dropPlace = h('div', { class: 'drop-place', 'aria-hidden': 'true' }, icon('clip'), h('span', {}, 'Drop to attach'));
  /** Said while something that was pasted or dropped is looked at, and of what was not taken. */
  private said = '';
  private readonly suggestions = h('div', { class: 'suggestions', id: 'file-suggestions', role: 'listbox', 'aria-label': 'Files' });
  private readonly controls = h('div', { class: 'controls' });
  /** What is said above the prompt for as long as it holds: a mode that acts unasked, a window that fills up. */
  private readonly strips = h('div', { class: 'strips' });
  private frame: Frame | undefined;
  /** The list that is open, which follows the chat while it is. */
  private menu: { readonly kind: Kind; readonly menu: Menu } | undefined;
  private context: { readonly seq: number; readonly body: HTMLElement; readonly place: () => void; answer?: ContextAnswer; saving: boolean; error?: string | undefined } | undefined;
  private contextSeq = 0;
  /** What the user switched on or off, by label, so a new selection starts as the setting says. */
  private readonly choice = new Map<string, boolean>();
  /** What the parts above and below the prompt were last drawn from. */
  private readonly drawn = { queued: '', chips: '', controls: '', strips: '', tray: '' };
  private submitButton: HTMLButtonElement | undefined;
  private found: readonly string[] = [];
  private chosen = 0;
  private searchSeq = 0;
  private searchTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    this.suggestions.hidden = true;
    this.queued.hidden = true;
    this.tray.hidden = true;
    this.dropPlace.hidden = true;
    const box = h('div', { class: 'box' }, this.chips, this.tray, this.input, this.controls, this.dropPlace);
    // A press anywhere in the box that is on no control goes to the prompt.
    box.addEventListener('mousedown', (event) => {
      if (event.target === box || event.target === this.controls || event.target === this.chips) {
        event.preventDefault();
        this.input.focus();
      }
    });
    this.element = h('div', { class: 'composer' }, this.suggestions, this.strips, this.queued, box);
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
    this.input.addEventListener('paste', (event) => {
      const files = [...(event.clipboardData?.files ?? [])];
      // A screenshot or a copied file. Text that is pasted stays text of the prompt.
      if (files.length > 0 && this.frame?.attach !== undefined) {
        event.preventDefault();
        void this.take(files);
      }
    });
    this.watchDrops();
    this.input.addEventListener('blur', () => setTimeout(() => this.closeSuggestions(), 150));
    queueMicrotask(() => this.grow());
  }

  focus(): void {
    this.input.focus();
  }

  /** Nothing is written in the prompt. */
  get idle(): boolean {
    return this.input.value.trim() === '';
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
    this.input.placeholder = frame.running ? 'Queue the next message' : PLACEHOLDER;
    this.draw('queued', JSON.stringify([frame.queued, frame.queuedWith]), () => this.drawQueued());
    this.draw('tray', JSON.stringify([frame.attachments, frame.attachNote, this.said]), () => this.drawTray());
    this.enableSubmit();
    this.draw('chips', JSON.stringify([frame.context, frame.autoContext]), () => this.drawChips());
    this.draw('strips', JSON.stringify([frame.mode, frame.usage, frame.canCompact, frame.running, frame.compacting, this.blind(), frame.compactLater]), () => this.drawStrips());
    if (this.menu !== undefined) {
      // The button a list hangs on stays until the list is closed; the list itself follows.
      const select = this.selectOf(this.menu.kind);
      if (select === undefined) {
        closeFloating();
      } else {
        this.menu.menu.update(this.content(this.menu.kind, select));
      }
      return;
    }
    const controls = [frame.mode, frame.model, frame.thought, frame.usage, frame.running, frame.canRefreshModels, frame.canSetUp, frame.canShowContext, frame.attach !== undefined];
    this.draw('controls', JSON.stringify(controls), () => this.drawControls());
  }

  private draw(part: 'queued' | 'chips' | 'controls' | 'strips' | 'tray', from: string, draw: () => void): void {
    if (this.drawn[part] !== from) {
      this.drawn[part] = from;
      draw();
    }
  }

  /** The message that waits for the answer to end, and the way to take it back. */
  private drawQueued(): void {
    const more = this.frame?.queuedWith ?? 0;
    const written = this.frame?.queued;
    const text = written === undefined ? undefined : written === '' ? `${more} attached` : more > 0 ? `${written} (${more} attached)` : written;
    this.queued.hidden = text === undefined;
    if (text === undefined) {
      this.queued.replaceChildren();
      return;
    }
    const state = 'Sent when this answer is done. Press to take it back into the prompt.';
    const back = iconButton(`Next message: ${state}`, 'cross', () => send({ type: 'unqueue' }));
    back.title = state;
    this.queued.replaceChildren(h('span', { class: 'queued-label' }, 'Next'), h('span', { class: 'queued-text' }, text), back);
  }

  // ----- images and files -----

  /** Attaches what was pasted, dropped or read, and says what could not be taken. */
  private async take(files: readonly File[], read?: readonly { readonly name: string; readonly data: string }[]): Promise<void> {
    const limits = this.frame?.attach;
    if (limits === undefined) {
      return;
    }
    this.say('Reading\u2026');
    const refused = read === undefined ? await attachAll(files, limits) : await attachRead(read, limits);
    this.say(refused.length === 0 ? '' : `Not attached: ${refused.join(', ')}. ${limits.files === undefined ? 'Only images can go with a message here.' : 'It is too large, or no image that can be read.'}`);
  }

  /** Images the host read from files the user chose. */
  scale(images: readonly { readonly name: string; readonly data: string }[]): void {
    void this.take([], images);
  }

  private say(text: string): void {
    this.said = text;
    if (this.frame !== undefined) {
      this.update(this.frame);
    }
  }

  /**
   * A drop anywhere on the view attaches. The editor keeps a drag away from this page
   * unless Shift is held, so the place shows only then, and the button says how.
   */
  private watchDrops(): void {
    let depth = 0;
    const leave = (): void => {
      depth = 0;
      this.dropPlace.hidden = true;
    };
    const ours = (event: DragEvent): boolean => this.frame?.attach !== undefined && carriesFiles(event.dataTransfer);
    document.addEventListener('dragenter', (event) => {
      if (ours(event)) {
        depth += 1;
        this.dropPlace.hidden = false;
      }
    });
    document.addEventListener('dragleave', () => {
      depth = Math.max(0, depth - 1);
      if (depth === 0) {
        leave();
      }
    });
    document.addEventListener('dragover', (event) => {
      if (ours(event) && event.dataTransfer !== null) {
        event.preventDefault();
        event.dataTransfer.dropEffect = 'copy';
      }
    });
    document.addEventListener('drop', (event) => {
      leave();
      if (!ours(event) || event.dataTransfer === null) {
        return;
      }
      event.preventDefault();
      const files = [...event.dataTransfer.files];
      const uris = draggedUris(event.dataTransfer);
      // With an address the host reads the file itself, which keeps its path for the program.
      if (uris.length > 0) {
        send({ type: 'attachPaths', uris });
      } else if (files.length > 0) {
        void this.take(files);
      }
      this.input.focus();
    });
  }

  private attachment(entry: Pending): HTMLElement {
    const size = entry.bytes === undefined ? '' : sizeText(entry.bytes);
    const detail = entry.kind === 'image' && entry.width !== undefined && entry.height !== undefined ? `${entry.width} \u00d7 ${entry.height}, ${size}` : size;
    const remove = iconButton(`Remove ${entry.name}`, 'cross', () => send({ type: 'detach', id: entry.id }), { class: 'attachment-remove', 'data-focus': `remove:${entry.id}` });
    const name = h('span', { class: 'attachment-name' }, entry.name);
    const meta = h('span', { class: 'attachment-size' }, entry.kind === 'image' ? size : detail);
    if (entry.kind !== 'image') {
      return h('div', { class: 'attachment', title: `${entry.where ?? entry.name}${detail === '' ? '' : `, ${detail}`}` }, h('span', { class: 'attachment-sign' }, icon('file')), name, meta, remove);
    }
    const thumb = h('img', { class: 'attachment-thumb', alt: '' });
    const look = h('button', { type: 'button', class: 'attachment-look', 'aria-label': `Show ${entry.name} larger, ${detail}`, title: `${entry.name}, ${detail}`, 'data-focus': `look:${entry.id}` }, thumb);
    look.disabled = true;
    void pictureUrl(entry.id).then((url) => {
      if (url !== undefined) {
        thumb.src = url;
        look.disabled = false;
        look.addEventListener('click', () => showPicture(url, entry.name, detail));
      }
    });
    return h('div', { class: 'attachment image' }, look, name, meta, remove);
  }

  private drawTray(): void {
    const frame = this.frame;
    const entries = frame?.attachments ?? [];
    const note = this.said !== '' ? this.said : (frame?.attachNote ?? '');
    const focused = this.tray.contains(document.activeElement) ? (document.activeElement as HTMLElement).dataset['focus'] : undefined;
    const before = this.tray.querySelectorAll('.attachment').length;
    this.tray.replaceChildren(
      ...entries.map((entry) => this.attachment(entry)),
      ...(note === '' ? [] : [h('div', { class: this.said === 'Reading\u2026' ? 'tray-note' : 'tray-note warn', role: 'status' }, this.said === 'Reading\u2026' ? h('span', { class: 'spin' }) : icon('problem'), h('span', {}, note))]),
    );
    this.tray.hidden = entries.length === 0 && note === '';
    if (focused !== undefined) {
      // Taking one out leaves the focus where the next can be taken out, or in the prompt.
      (this.tray.querySelector<HTMLElement>(`[data-focus="${CSS.escape(focused)}"]`) ?? this.tray.querySelector<HTMLElement>('.attachment-remove') ?? this.input).focus();
    }
    if (entries.length !== before) {
      this.grow();
    }
  }

  /** The model in use is known to see no images, and one waits to be sent: its name. */
  private blind(): string | undefined {
    const model = this.frame?.model === undefined ? undefined : chosen(this.frame.model);
    const images = this.frame?.attachments?.some((entry) => entry.kind === 'image') === true;
    return images && model?.images === 'no' ? model.name : undefined;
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
    const text = h('span', { class: 'chip-label parts' }, ...pathParts(label));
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

  private selectOf(kind: Kind): Select | undefined {
    return kind === 'mode' ? this.frame?.mode : kind === 'model' ? this.frame?.model : this.frame?.thought;
  }

  private content(kind: Kind, select: Select): MenuContent {
    return { groups: groupsOf(select, kind), current: select.current };
  }

  /** The mode a chat goes back to from one that acts unasked: asking, where that is offered. */
  private calmMode(): string | undefined {
    const options = this.frame?.mode?.groups.flatMap((group) => group.options) ?? [];
    return (options.find((option) => option.value === 'ask') ?? options.find((option) => option.warning === undefined))?.value;
  }

  /** What holds for the whole chat and must not be overlooked, each with the way out of it. */
  private drawStrips(): void {
    const frame = this.frame;
    const rows: HTMLElement[] = [];
    const mode = frame?.mode === undefined ? undefined : chosen(frame.mode);
    if (mode?.warning !== undefined) {
      const calm = this.calmMode();
      rows.push(
        h(
          'div',
          { class: 'strip alert', role: 'status', 'data-strip': 'mode' },
          icon(MODE_SIGN[mode.value] ?? 'bolt'),
          h('span', { class: 'strip-text', title: mode.warning }, h('strong', {}, `${mode.name} mode is on`), h('span', { class: 'strip-more' }, 'Changes and commands run without asking')),
          calm !== undefined && button('Turn off', { class: 'quiet small' }, () => send({ type: 'setMode', value: calm })),
        ),
      );
    }
    const usage = frame?.usage === undefined ? undefined : usageShown(frame.usage);
    // Compacting is recommended well before the program does it by itself, and only ever
    // done by the press of the button. A recommendation can be put away for the chat; that
    // the window is almost full cannot. A program that cannot compact says it as it always did.
    const urgent = usage?.level === 'full';
    const early = usage?.level === 'near';
    const told = usage?.notice !== undefined && (urgent || (frame?.canCompact === true ? frame.compactLater !== true : !early));
    if (usage?.notice !== undefined && told && frame !== undefined && frame.compacting !== true) {
      const why = urgent ? 'Almost full: the next answer may not fit' : frame.canCompact ? 'Later the program does it by itself, mid-answer' : 'A new chat starts with an empty window';
      rows.push(
        h(
          'div',
          { class: `strip wraps ${usage.level}`, role: 'status', 'data-strip': 'context' },
          icon(early ? 'info' : 'problem'),
          h('span', { class: 'strip-text', title: usage.advice }, h('strong', {}, usage.notice)),
          h(
            'span',
            { class: 'strip-actions' },
            frame.canCompact
              ? button('Compact now', { class: 'quiet small', disabled: frame.running, title: frame.running ? 'Possible once this answer is done' : 'Sums up the older part of the conversation to make room' }, () => send({ type: 'compact' }))
              : button('New chat', { class: 'quiet small' }, () => send({ type: 'newChat' })),
            frame.canCompact && !urgent && iconButton('Not in this chat', 'cross', () => send({ type: 'compactLater' }), { class: 'strip-away' }),
          ),
          h('span', { class: 'strip-why' }, why),
        ),
      );
    }
    const blind = this.blind();
    if (blind !== undefined) {
      const model = (): void => this.controls.querySelector<HTMLButtonElement>('[data-picker="model"]')?.click();
      rows.push(
        h(
          'div',
          { class: 'strip wraps', role: 'status', 'data-strip': 'images' },
          icon('image'),
          h('span', { class: 'strip-text', title: 'The model in use does not see images. It would get a note in their place.' }, h('strong', {}, blind), ' sees no images'),
          h(
            'span',
            { class: 'strip-actions' },
            button('Other model', { class: 'quiet small', disabled: frame?.running === true, 'data-focus': 'model' }, model),
            button('Send without', { class: 'quiet small', title: 'The images stay in the chat; the model gets a note in their place.', 'data-focus': 'without' }, () => this.submit(true)),
          ),
        ),
      );
    }
    const focused = this.strips.contains(document.activeElement) ? (document.activeElement?.closest<HTMLElement>('[data-strip]')?.dataset['strip'] ?? '') : undefined;
    this.strips.replaceChildren(...rows);
    this.strips.hidden = rows.length === 0;
    if (focused !== undefined) {
      (this.strips.querySelector<HTMLElement>(`[data-strip="${focused}"] button`) ?? this.input).focus();
    }
  }

  private open(kind: Kind, anchor: HTMLButtonElement): void {
    const select = this.selectOf(kind);
    const frame = this.frame;
    if (select === undefined || frame === undefined) {
      return;
    }
    const type = kind === 'mode' ? 'setMode' : kind === 'model' ? 'setModel' : 'setThought';
    const news = kind === 'model' ? select.groups.flatMap((group) => group.options).filter((option) => option.isNew === true).map((option) => option.value) : [];
    const refresh =
      kind === 'model' &&
      frame.canRefreshModels &&
      button('Refresh list', {}, () => {
        menu.say('Asking the connection for its models\u2026');
        send({ type: 'refreshModels' });
      }, icon('refresh'), 'Refresh list');
    const manage =
      kind === 'model' &&
      frame.canSetUp &&
      button('Manage connections', {}, () => {
        menu.close();
        send({ type: 'settings', section: 'connections' });
      }, icon('sliders'), 'Manage connections');
    const menu = openMenu({
      label: kind === 'mode' ? 'Permission mode' : kind === 'model' ? 'Model' : 'Thinking',
      anchor,
      ...this.content(kind, select),
      ...(kind === 'model' ? { searchLabel: 'Search models' } : { search: false }),
      foot: () => [refresh, manage],
      onPick: (value) => send({ type, value }),
      onClose: () => {
        this.menu = undefined;
        if (news.length > 0) {
          // The list was looked at, so what was new in it is known now.
          send({ type: 'modelsSeen', values: news });
        }
        this.drawn.controls = '';
        if (this.frame !== undefined) {
          this.update(this.frame);
        }
      },
    });
    this.menu = { kind, menu };
  }

  /** The list of models was asked for again. */
  modelsTold(error: string | undefined): void {
    if (this.menu?.kind === 'model') {
      this.menu.menu.say(error ?? 'The list is up to date.', error !== undefined);
    }
  }

  private openContext(anchor: HTMLButtonElement): void {
    const frame = this.frame;
    if (frame === undefined) {
      return;
    }
    this.contextSeq += 1;
    const body = h('div', { class: 'context' });
    const popover = openPopover(anchor, 'Context window', body, () => (this.context = undefined));
    this.context = { seq: this.contextSeq, body, place: () => popover.place(), saving: false };
    // What the frame knows is there at once; the parts follow when the program has said them.
    this.contextTold(this.contextSeq, frame.canShowContext ? 'loading' : undefined);
    if (frame.canShowContext) {
      send({ type: 'getContext', seq: this.contextSeq });
    }
  }

  /** The account of the window arrived, or the frame it is drawn from changed. */
  contextTold(seq: number, answer: ContextAnswer | 'loading' | undefined): void {
    const frame = this.frame;
    if (this.context === undefined || this.context.seq !== seq || frame === undefined) {
      return;
    }
    if (answer !== undefined && answer !== 'loading') {
      this.context.answer = answer;
    }
    const compact = (): void => {
      closeFloating();
      send({ type: 'compact' });
    };
    const connection = (): void => {
      closeFloating();
      send({ type: 'settings', section: 'connections' });
    };
    const context = this.context;
    const field = context.body.querySelector<HTMLInputElement>('.window-field input');
    const typed = field === null ? undefined : { value: field.value, focused: document.activeElement === field };
    const setWindow = (tokens: number | null): void => {
      context.saving = true;
      context.error = undefined;
      send({ type: 'setWindow', seq, tokens });
      this.contextTold(seq, undefined);
    };
    set(context.body, ...contextBody(frame, answer ?? context.answer, compact, connection, { set: setWindow, saving: context.saving, error: context.error }));
    const again = context.body.querySelector<HTMLInputElement>('.window-field input');
    if (again !== null && typed !== undefined && !context.saving) {
      // What is being typed outlives a frame that arrives meanwhile.
      again.value = typed.value;
      if (typed.focused) {
        again.focus();
      }
    }
    context.place();
  }

  /** The length of the window was saved, or was not: the account is read again, or the reason shown. */
  windowSet(seq: number, error: string | undefined): void {
    if (this.context === undefined || this.context.seq !== seq) {
      return;
    }
    this.context.saving = false;
    this.context.error = error;
    if (error === undefined) {
      send({ type: 'getContext', seq });
    }
    this.contextTold(seq, undefined);
  }

  private drawControls(): void {
    const frame = this.frame;
    if (frame === undefined) {
      return;
    }
    const nodes: (Node | false)[] = [];
    const pick = (kind: Kind, label: string, select: Select, sign: IconName | undefined, extra = ''): HTMLButtonElement => {
      const now = chosen(select);
      return picker(label, now?.name ?? select.current, sign !== undefined && icon(sign), (anchor) => this.open(kind, anchor), `${kind} ${extra}`.trim(), kind);
    };
    if (frame.mode !== undefined) {
      const now = chosen(frame.mode);
      nodes.push(pick('mode', 'Permission mode', frame.mode, MODE_SIGN[frame.mode.current] ?? 'shield', now?.warning === undefined ? '' : 'alert'));
    }
    if (frame.model !== undefined) {
      const model = pick('model', 'Model', frame.model, undefined);
      const fresh = frame.model.groups.some((group) => group.options.some((option) => option.isNew === true));
      if (fresh) {
        model.classList.add('has-new');
        model.title = `${model.title}. New models are available.`;
      }
      model.disabled = frame.running;
      nodes.push(model);
    }
    if (frame.thought !== undefined) {
      nodes.push(pick('thought', 'Thinking', frame.thought, 'gauge'));
    }
    nodes.push(h('span', { class: 'spacer' }));
    if (frame.attach !== undefined) {
      const what = frame.attach.files === undefined ? 'images' : 'files or images';
      nodes.push(iconButton(`Attach ${what}. Or paste them, or drop them here while holding Shift.`, 'clip', () => send({ type: 'command', name: 'attach' }), { class: 'attach' }));
    }
    {
      // Always there, so the window and its length are found before anything was sent.
      const shown = frame.usage === undefined ? { text: '', title: 'Nothing in the context window yet', part: 0, level: 'calm' } : usageShown(frame.usage);
      const usage = h(
        'button',
        { type: 'button', class: `usage ${shown.level}`, title: `${shown.title}. Press to see what takes the room.`, 'aria-label': shown.title, 'aria-haspopup': 'dialog', 'aria-expanded': 'false' },
        ring(shown.part),
        h('span', { class: 'usage-text' }, shown.text),
      );
      usage.addEventListener('click', () => (usage.getAttribute('aria-expanded') === 'true' ? closeFloating() : this.openContext(usage)));
      nodes.push(usage);
    }
    if (frame.running) {
      this.submitButton = undefined;
      nodes.push(iconButton('Stop (Esc)', 'stop', () => send({ type: 'stop' }), { class: 'send stop' }));
    } else {
      this.submitButton = iconButton('Send (Enter)', 'send', () => this.submit(), { class: 'send' });
      this.enableSubmit();
      nodes.push(this.submitButton);
    }
    const hadFocus = this.controls.contains(document.activeElement)
      ? ((document.activeElement as HTMLElement).dataset['picker'] ?? (document.activeElement as HTMLElement).className)
      : null;
    this.controls.replaceChildren();
    add(this.controls, nodes);
    if (hadFocus !== null) {
      const again = [...this.controls.querySelectorAll<HTMLElement>('button')].find((node) => node.dataset['picker'] === hadFocus || node.className === hadFocus);
      (again ?? this.input).focus();
    }
  }

  private enableSubmit(): void {
    if (this.submitButton !== undefined) {
      this.submitButton.disabled = this.input.value.trim() === '' && (this.frame?.attachments?.length ?? 0) === 0;
    }
  }

  /** Sends the prompt. While an answer is written, the chat keeps it as the next message. */
  private submit(withoutImages = false): void {
    const text = this.input.value;
    const attached = (this.frame?.attachments?.length ?? 0) > 0;
    if ((text.trim() === '' && !attached) || this.frame?.blocked !== undefined) {
      return;
    }
    if (this.blind() !== undefined && !withoutImages) {
      // Sent like this it would only fail. The two ways on are right above the prompt.
      this.strips.querySelector<HTMLElement>('[data-strip="images"] button:not(:disabled)')?.focus();
      return;
    }
    send({ type: 'send', text: text.trim() === '' ? '' : text, withFile: this.withFile(), withSelection: this.withSelection(), ...(withoutImages ? { withoutImages } : {}) });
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
      if (this.idle && (this.frame?.attachments?.length ?? 0) === 0) {
        // Nothing to send. With Ctrl the key belongs to a step that waits to be allowed.
        if (!event.ctrlKey && !event.metaKey) {
          event.preventDefault();
        }
        return;
      }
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
