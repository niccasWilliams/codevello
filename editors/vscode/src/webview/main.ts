// The chat view. It draws what the extension host sends and reports what the user does;
// it holds no state worth keeping and decides nothing.

import type { ToView } from '../shared/messages';
import type { Frame } from '../shared/model';
import { send } from './api';
import { Composer } from './composer';
import { button, h, icon, set } from './dom';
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
const working = h('div', { class: 'working', role: 'status' });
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
let startedAt = 0;
let ticker: ReturnType<typeof setInterval> | undefined;
let said = '';

/** While an answer is running, says so, with the time it has taken once that is worth saying. */
function tick(): void {
  if (frame?.running !== true) {
    clearInterval(ticker);
    ticker = undefined;
    startedAt = 0;
    said = '';
    working.hidden = true;
    return;
  }
  if (startedAt === 0) {
    startedAt = Date.now();
  }
  const seconds = Math.floor((Date.now() - startedAt) / 1000);
  // The clock would read as work being done while it is the user's turn.
  const waiting = transcript.waiting;
  const what = frame.compacting === true ? 'Compacting the conversation' : 'Working';
  const state = waiting ? 'Waiting for you' : seconds < 5 ? `${what}\u2026` : `${what}\u2026 ${seconds < 60 ? `${seconds} s` : `${Math.floor(seconds / 60)} min ${seconds % 60} s`}`;
  if (state !== said) {
    said = state;
    set(working, h('span', { class: 'sign' }, h('span', { class: waiting ? 'dot' : 'spin' })), h('span', {}, state), !waiting && h('kbd', {}, 'Esc'));
    working.classList.toggle('waiting', waiting);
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
  composer.element.hidden = blocked !== undefined;
  transcript.element.hidden = blocked !== undefined;
  transcript.setRunning(frame.running);
  showBefore(true);
  composer.update(frame);
  tick();
  if (returns) {
    // While it was hidden there was no end to scroll to.
    transcript.toEnd();
  }
}

let beforeDrawn = '';

/** What stands in place of a conversation: why there is none, or how to begin one. */
function showBefore(frameChanged = false): void {
  if (frame === undefined) {
    return;
  }
  const kind = frame.blocked !== undefined ? 'blocked' : transcript.empty ? 'welcome' : 'none';
  // The chat is named above it once something was said; before that the greeting stands there.
  const named = kind === 'none' && frame.title !== undefined && frame.title !== '';
  title.hidden = !named;
  if (named && title.textContent !== frame.title) {
    title.textContent = frame.title ?? '';
    title.title = frame.title ?? '';
  }
  if (!frameChanged && kind === beforeDrawn) {
    return;
  }
  const drawn = kind === 'welcome' ? JSON.stringify([frame.context, frame.recent, frame.demo, frame.folder, frame.folders, frame.canSetUp]) : kind;
  if (drawn === beforeDrawn) {
    // Nothing it shows has changed: a button that is drawn again under the pointer gets no click.
    return;
  }
  beforeDrawn = drawn;
  const focused = before.contains(document.activeElement);
  if (frame.blocked !== undefined) {
    before.replaceChildren(blockedPanel(frame.blocked));
  } else if (transcript.empty) {
    before.replaceChildren(welcome(frame, (request) => composer.compose(request)));
  } else {
    before.replaceChildren();
  }
  if (focused) {
    composer.focus();
  }
}

/** Messages come from the extension host only; anything without a known type is dropped. */
function receive(message: ToView): void {
  switch (message.type) {
    case 'reset':
      frame = message.frame;
      transcript.reset(message.items);
      layout();
      // Only now is everything in sight that the end is measured by.
      return transcript.toEnd();
    case 'frame':
      frame = message.frame;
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
    case 'models':
      return composer.modelsTold(message.error);
    case 'focus':
      return composer.focus();
    case 'compose':
      return composer.compose(message.request, message.mentions);
    case 'strip':
      return strip.show(message.strip);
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
