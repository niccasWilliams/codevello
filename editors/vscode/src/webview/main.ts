// The chat view. It draws what the extension host sends and reports what the user does;
// it holds no state worth keeping and decides nothing.

import type { ToView } from '../shared/messages';
import type { Frame } from '../shared/model';
import { send } from './api';
import { Composer } from './composer';
import { h } from './dom';
import { blockedPanel, SetupPanel, welcome } from './panels';
import { TranscriptView } from './transcript';

const root = document.getElementById('app');
if (root === null) {
  throw new Error('The page has no place for the view.');
}

const live = h('div', { class: 'visually-hidden', 'aria-live': 'polite' });
const scroller = h('div', { class: 'scroller', tabindex: '-1' });
const transcript = new TranscriptView(scroller, (text) => (live.textContent = text));
const before = h('div', { class: 'before' });
const composer = new Composer();
const setup = new SetupPanel();
const working = h('div', { class: 'working', role: 'status' });

scroller.append(before, transcript.element, working);
root.append(scroller, setup.element, composer.element, live);
setup.element.hidden = true;

let frame: Frame | undefined;
let setupOpen = false;
let startedAt = 0;
let ticker: ReturnType<typeof setInterval> | undefined;

function showSetup(open: boolean): void {
  setupOpen = open;
  if (!open) {
    setup.forget();
  }
  layout();
  if (!open) {
    composer.focus();
  }
}

/** While an answer is running, says so, with the time it has taken. */
function tick(): void {
  if (frame?.running !== true) {
    clearInterval(ticker);
    ticker = undefined;
    startedAt = 0;
    working.hidden = true;
    return;
  }
  if (startedAt === 0) {
    startedAt = Date.now();
  }
  const seconds = Math.floor((Date.now() - startedAt) / 1000);
  working.hidden = false;
  // The clock would read as work being done while it is the user's turn.
  const state = transcript.waiting ? 'Waiting for your answer' : seconds < 2 ? 'Working\u2026' : `Working\u2026 ${seconds} s`;
  if (working.textContent !== state) {
    working.textContent = state;
  }
  ticker ??= setInterval(tick, 1000);
}

function layout(): void {
  if (frame === undefined) {
    return;
  }
  const blocked = frame.blocked;
  const returns = transcript.element.hidden && blocked === undefined;
  setup.element.hidden = !setupOpen || blocked !== undefined;
  const chat = setup.element.hidden;
  scroller.hidden = !chat;
  composer.element.hidden = !chat || blocked !== undefined;
  transcript.element.hidden = blocked !== undefined;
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
  if (!frameChanged && kind === beforeDrawn) {
    return;
  }
  beforeDrawn = kind;
  if (frame.blocked !== undefined) {
    before.replaceChildren(blockedPanel(frame.blocked));
  } else if (transcript.empty) {
    before.replaceChildren(welcome(frame, (request) => composer.compose(request)));
  } else {
    before.replaceChildren();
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
    case 'setup':
      if (message.open) {
        showSetup(true);
        setup.open(message.active, message.connections ?? [], message.error);
      } else {
        showSetup(false);
      }
      return;
    case 'tested':
      return setup.tested(message.result);
    case 'saved':
      return setup.saved(message.error);
    case 'focus':
      return composer.focus();
    case 'compose':
      return composer.compose(message.request, message.mentions);
  }
}

window.addEventListener('message', (event: MessageEvent<unknown>) => {
  const data = event.data;
  if (typeof data === 'object' && data !== null && typeof (data as { type?: unknown }).type === 'string') {
    receive(data as ToView);
  }
});

// Escape leaves the connection form, as it leaves any dialog, and stops an answer. An
// approval and the list of files take the key first and keep it.
window.addEventListener('keydown', (event) => {
  if (event.key !== 'Escape' || event.defaultPrevented) {
    return;
  }
  if (setupOpen) {
    send({ type: 'closeSetup' });
  } else if (frame?.running === true) {
    send({ type: 'stop' });
  }
});

send({ type: 'ready' });
