// The chat view. It draws what the extension host sends and reports what the user does;
// it holds no state worth keeping and decides nothing.

import type { ToView } from '../shared/messages';
import type { Frame } from '../shared/model';
import { promptOf, send, showing, shows } from './api';
import { keepOnly, pictureTold } from './attach';
import { closePicture } from './lightbox';
import { Composer } from './composer';
import { elapsed } from '../shared/steps';
import { button, exact, h, icon, set, whenReleased } from './dom';
import { OverviewStrip } from './overview';
import { blockedPanel, welcome } from './panels';
import { TranscriptView } from './transcript';

const root = document.getElementById('app');
if (root === null) {
  throw new Error('The page has no place for the view.');
}

const live = h('div', { class: 'visually-hidden', 'aria-live': 'polite' });
const title = h('div', { class: 'chat-title', role: 'heading', 'aria-level': '1' });
const scroller = h('div', { class: 'scroller', tabindex: '-1' });
const transcript = new TranscriptView(scroller, (text) => (live.textContent = text));
const before = h('div', { class: 'before' });
const composer = new Composer();
// Only what goes on is announced when it changes. The time beside it counts on in silence.
const workingSign = h('span', { class: 'sign' });
const workingWhat = h('span', { class: 'working-what', role: 'status' });
/** How many other steps run beside the one that is named. It keeps its place when the name is cut. */
const workingMore = h('span', { class: 'working-more' });
const workingTime = h('span', { class: 'working-time' });
const workingKey = h('kbd', {}, 'Esc');
const working = h('div', { class: 'working' }, workingSign, workingWhat, workingMore, workingTime, workingKey);
const toEnd = button('Jump to the latest message', { class: 'to-end' }, () => transcript.toEnd(), icon('toEnd'), h('span', { class: 'to-end-new' }, 'New'));
const stage = h('div', { class: 'stage' }, scroller, toEnd);

scroller.append(before, transcript.element, working);
const strip = new OverviewStrip();
root.append(strip.element, title, stage, composer.element, live);
title.hidden = true;
toEnd.hidden = true;
working.hidden = true;

transcript.onPinned = (pinned, unseen) => {
  toEnd.hidden = pinned;
  toEnd.classList.toggle('unseen', unseen);
};

let frame: Frame | undefined;
/** How far the clock of the extension host is ahead of the one here. */
let ahead = 0;
/** When this page first saw the answer run, for a host that does not say since when. */
let seenRunning = 0;
let ticker: ReturnType<typeof setInterval> | undefined;
let said = '';
/** A time is worth saying once somebody could be waiting for it. */
const WORTH_SAYING_MS = 3000;

/**
 * While an answer is running, one line says what goes on right now and for how long: the
 * step that runs, or that the model thinks or writes. It keeps its height, so nothing
 * above it moves when the words change.
 */
function tick(): void {
  if (frame?.running !== true) {
    clearInterval(ticker);
    ticker = undefined;
    seenRunning = 0;
    said = '';
    working.hidden = true;
    return;
  }
  const now = Date.now() + ahead;
  seenRunning ||= now;
  // The clock would read as work being done while it is the user's turn.
  const waiting = transcript.waiting;
  const activity = waiting ? undefined : transcript.activity();
  const what = waiting ? 'Waiting for you' : frame.compacting === true ? 'Compacting the conversation' : (activity?.what ?? 'Working');
  const more = activity?.more === undefined || frame.compacting === true ? '' : `+${activity.more} more`;
  const since = activity?.since ?? frame.runningSince ?? seenRunning;
  const took = waiting || now - since < WORTH_SAYING_MS ? '' : elapsed(now - since);
  if (`${what}${more}` !== said) {
    said = `${what}${more}`;
    set(workingSign, h('span', { class: waiting ? 'dot' : 'spin' }));
    // Read out as one sentence; drawn in two parts, of which the count is never cut.
    set(workingWhat, exact(what), more !== '' && h('span', { class: 'sr-only' }, ` and ${activity?.more ?? 0} more`));
    workingMore.textContent = more;
    workingMore.hidden = more === '';
    working.title = more === '' ? what : `${what} and ${activity?.more ?? 0} more`;
    working.classList.toggle('waiting', waiting);
    workingKey.hidden = waiting;
  }
  if (workingTime.textContent !== took) {
    workingTime.textContent = took;
  }
  working.hidden = false;
  ticker ??= setInterval(tick, 1000);
}

function layout(): void {
  if (frame === undefined) {
    return;
  }
  const blocked = frame.blocked;
  const returns = transcript.element.hidden && blocked === undefined;
  // A prompt that is taken out of sight for a moment gets its cursor back with it.
  cursorOwed ||= blocked !== undefined && composer.element.contains(document.activeElement);
  composer.element.hidden = blocked !== undefined;
  transcript.element.hidden = blocked !== undefined;
  transcript.setRunning(frame.running);
  showBefore(true);
  composer.update(frame);
  payCursor();
  tick();
  if (returns) {
    // While it was hidden there was no end to scroll to.
    transcript.toEnd();
  }
}

/** The cursor belongs in the prompt, and could not be put there yet. */
let cursorOwed = false;

/**
 * Puts the cursor into the prompt, now or as soon as it can stay there: while a chat is
 * opened there is no prompt to see, and a page that is not in front would take the focus
 * from what the user went to meanwhile, such as a list that then closes.
 */
function cursorInPrompt(): void {
  cursorOwed = true;
  payCursor();
}

function payCursor(): void {
  if (cursorOwed && !composer.element.hidden && document.hasFocus()) {
    cursorOwed = false;
    composer.focus();
  }
}

/**
 * The user went to this chat. The editor brought its page to the front and left the focus
 * where it was, so the page takes it, even with no prompt to see yet. A page of a window that
 * is not in front gets none: its cursor waits until that window is.
 */
function takeFocus(ask: number): void {
  if (composer.element.hidden) {
    scroller.focus({ preventScroll: true });
  } else {
    composer.focus();
  }
  const focused = document.hasFocus();
  cursorOwed = !focused || Boolean(composer.element.hidden);
  send({ type: 'arrived', ask, focused });
}

window.addEventListener('focus', payCursor);

// The page can lose the focus and have it back at once: the editor does that when it brings a
// page to the front that is there already. A cursor that was in the prompt is there again then.
let left: EventTarget | null = null;
window.addEventListener('focusout', (event) => {
  left = event.target;
  // Only a page that loses the focus as a whole says so in the same breath.
  setTimeout(() => (left = null), 0);
});
window.addEventListener('blur', () => (cursorOwed ||= left instanceof HTMLTextAreaElement));
// Whoever presses something here, or goes on with the keyboard, has chosen a place for the cursor.
window.addEventListener('pointerdown', () => (cursorOwed = false), true);
window.addEventListener('keydown', (event) => (cursorOwed &&= event.key !== 'Tab'), true);

let beforeDrawn = '';
let beforeKind = '';

function compose(request: string | undefined, mentions: readonly string[] = []): void {
  composer.compose(request, mentions);
  cursorInPrompt();
}

/** What stands in place of a conversation: why there is none, or how to begin one. */
function showBefore(frameChanged = false): void {
  if (frame === undefined) {
    return;
  }
  const kind = frame.blocked !== undefined ? 'blocked' : transcript.empty ? 'welcome' : 'none';
  // The chat is named above it once something was said; before that the greeting stands there.
  const named = kind === 'none' && frame.title !== undefined && frame.title !== '';
  title.hidden = !named;
  const where = frame.folders > 1 ? frame.folder : '';
  const head = JSON.stringify([frame.title, where]);
  if (named && title.dataset['shown'] !== head) {
    title.dataset['shown'] = head;
    title.replaceChildren(h('span', { class: 'chat-title-name' }, frame.title ?? ''), where === '' ? '' : h('span', { class: 'chat-title-where' }, where));
    title.title = where === '' ? (frame.title ?? '') : `${frame.title ?? ''} \u00b7 ${where}`;
  }
  if (!frameChanged && kind === beforeKind) {
    return;
  }
  beforeKind = kind;
  const drawn = kind === 'welcome' ? JSON.stringify([frame.context, frame.recent, frame.demo, frame.folder, frame.folders, frame.canSetUp]) : JSON.stringify([kind, frame.blocked]);
  if (drawn === beforeDrawn) {
    // Nothing it shows has changed: a button that is drawn again under the pointer gets no click.
    return;
  }
  beforeDrawn = drawn;
  const focused = before.contains(document.activeElement);
  if (frame.blocked !== undefined) {
    before.replaceChildren(blockedPanel(frame.blocked));
  } else if (transcript.empty) {
    before.replaceChildren(welcome(frame, (request) => compose(request)));
  } else {
    before.replaceChildren();
  }
  if (focused) {
    cursorInPrompt();
  }
}

/** Messages come from the extension host only; anything without a known type is dropped. */
function receive(message: ToView): void {
  switch (message.type) {
    case 'reset': {
      showing(message.frame.chat);
      frame = message.frame;
      ahead = message.now === undefined ? ahead : message.now - Date.now();
      if (message.draft !== undefined) {
        const { text, tell } = promptOf(message.draft, message.heard ?? 0, message.returned);
        composer.write(text, tell);
      }
      closePicture();
      keepOnly(new Set([...message.items.flatMap((item) => (item.kind === 'user' ? (item.pictures ?? []) : [])), ...(message.frame.attachments ?? [])].map((picture) => picture.id)));
      transcript.reset(message.items);
      layout();
      // Only now is everything in sight that the end is measured by.
      return transcript.toEnd();
    }
    case 'frame':
      if (!shows(message.frame.chat)) {
        // Of a chat that is about to be drawn: until then the prompt here is that of another one.
        return;
      }
      frame = message.frame;
      ahead = message.now === undefined ? ahead : message.now - Date.now();
      return layout();
    case 'changes':
      // The frame is the same, so nothing around the transcript is drawn again: while an
      // answer is written this runs for every piece of it.
      transcript.apply(message.changes);
      showBefore();
      return tick();
    case 'files':
      return composer.filesFound(message.seq, message.paths);
    case 'context':
      return composer.contextTold(message.seq, message.answer);
    case 'commandOutput':
      return composer.outputTold(message.id, message.output, message.error);
    case 'commandKept':
      return composer.commandKept(message.id, message.error);
    case 'windowSet':
      return composer.windowSet(message.seq, message.error);
    case 'models':
      return composer.modelsTold(message.error);
    case 'focus':
      return message.ask === undefined ? cursorInPrompt() : takeFocus(message.ask);
    case 'compose':
      compose(message.request, message.mentions);
      return message.ask === undefined ? undefined : takeFocus(message.ask);
    case 'strip':
      return strip.show(message.strip);
    case 'scale':
      return composer.scale(message.images);
    case 'picture':
      return pictureTold(message.id, message.data);
    case 'diff':
      // It draws a step anew at a moment nobody chose: a press that is under way ends first.
      return whenReleased(() => transcript.diffTold(message.seq, message.diff));
  }
}

window.addEventListener('message', (event: MessageEvent<unknown>) => {
  const data = event.data;
  if (typeof data === 'object' && data !== null && typeof (data as { type?: unknown }).type === 'string') {
    receive(data as ToView);
  }
});

// Escape stops an answer. An approval, a question, a list that is open and the list of
// files take the key first and keep it. Ctrl+Enter allows the one step that waits, but
// never while something is written in the prompt: there it would be read as sending.
window.addEventListener('keydown', (event) => {
  if (event.defaultPrevented || event.isComposing) {
    return;
  }
  if (event.key === 'Escape' && frame?.running === true) {
    send({ type: 'stop' });
  } else if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey && composer.idle && transcript.allowOnce()) {
    event.preventDefault();
  }
});

send({ type: 'ready' });
