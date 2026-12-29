// What stands in the prompt of a page when the host draws a chat: the host answers with what
// it had heard by then, and whoever types does not wait for it.

import assert from 'node:assert/strict';
import { test } from 'node:test';

let state: unknown = { chat: 'c1', draft: 'Typed to the last letter', at: 50 };
const sent: { type: string; text?: string; at?: number; chat?: string }[] = [];
Object.assign(globalThis, {
  window: new EventTarget(),
  acquireVsCodeApi: () => ({
    postMessage: (message: { type: string }) => sent.push(message),
    getState: () => state,
    setState: (next: unknown) => (state = next),
  }),
});

const page = import('../../src/webview/api');

test('what the page before kept later than the host heard is there again, and the host is told', async () => {
  const { draft, promptOf } = await page;
  assert.equal(draft(), 'Typed to the last letter');
  assert.deepEqual(promptOf('Typed to the last', 40), { text: 'Typed to the last letter', tell: true });
  assert.deepEqual(promptOf('Changed by the host since', 50), { text: 'Changed by the host since', tell: false });
});

test('a letter typed while the host draws the chat is not taken away', async () => {
  const { keepDraft, promptOf, showing } = await page;
  showing('c2');
  keepDraft('Use the port 543');
  const heard = sent.at(-1)?.at ?? 0;
  keepDraft('Use the port 5433');
  assert.deepEqual(promptOf('Use the port 543', heard), { text: 'Use the port 5433', tell: true });
});

test('what came back into the prompt stands below what the host had not heard of', async () => {
  const { keepDraft, promptOf, showing } = await page;
  showing('c6');
  keepDraft('And');
  assert.deepEqual(promptOf('Raise the timeout.', 0, ['Raise the timeout.']), { text: 'And\n\nRaise the timeout.', tell: true });
});

test('a chat that is shown again before the host heard its last words has them', async () => {
  const { keepDraft, promptOf, showing } = await page;
  showing('c3');
  keepDraft('Use the port 5433.');
  showing('c4');
  assert.deepEqual(promptOf('', 0), { text: '', tell: false }, 'nothing of it is in the other chat');
  showing('c3');
  assert.deepEqual(promptOf('', 0), { text: 'Use the port 5433.', tell: true });
});

test('what is written counts on from what the host heard, also after the clock was set back', async () => {
  const { keepDraft, promptOf, showing } = await page;
  showing('c5');
  const later = Date.now() + 3_600_000;
  promptOf('', later);
  keepDraft('x');
  assert.ok((sent.at(-1)?.at ?? 0) > later);
});
