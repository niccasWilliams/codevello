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
  if (transcript.waiting) {
    // The clock would read as work being done, while it is the user's turn.
    working.textContent = 'Waiting for your answer';
    return;
  }
  working.textContent = seconds < 2 ? 'Working\u2026' : `Working\u2026 ${seconds} s`;
  ticker ??= setInterval(tick, 1000);
}

function layout(): void {
  if (frame === undefined) {
    return;
  }
  const blocked = frame.blocked;
  setup.element.hidden = !setupOpen || blocked !== undefined;
  const chat = setup.element.hidden;
  scroller.hidden = !chat;
  composer.element.hidden = !chat || blocked !== undefined;
  transcript.element.hidden = blocked !== undefined;
  if (blocked !== undefined) {
    before.replaceChildren(blockedPanel(blocked));
  } else if (transcript.empty) {
    before.replaceChildren(welcome(frame, (request) => composer.compose(request)));
  } else {
    before.replaceChildren();
  }
  composer.update(frame);
  tick();
}

/** Messages come from the extension host only; anything without a known type is dropped. */
function receive(message: ToView): void {
  switch (message.type) {
    case 'reset':
      frame = message.frame;
      transcript.reset(message.items);
      return layout();
    case 'frame':
      frame = message.frame;
      return layout();
    case 'changes':
      transcript.apply(message.changes);
      return layout();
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

// Escape leaves the connection form, as it leaves any dialog.
window.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && setupOpen) {
    send({ type: 'closeSetup' });
  }
});

send({ type: 'ready' });
