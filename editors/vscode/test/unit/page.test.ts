// What a page keeps and when it draws, without one: the prompt from before the host kept
// prompts, and what waits while a pointer is down.

import assert from 'node:assert/strict';
import { test } from 'node:test';

const page = new EventTarget();
let state: unknown = { draft: 'Written with an older version' };
const sent: unknown[] = [];
Object.assign(globalThis, {
  window: page,
  acquireVsCodeApi: () => ({
    postMessage: (message: unknown) => sent.push(message),
    getState: () => state,
    setState: (next: unknown) => (state = next),
  }),
});

const turn = (): Promise<void> => new Promise((done) => setTimeout(done, 5));
const pointer = (type: string, buttons = 0): void => void page.dispatchEvent(Object.assign(new Event(type), { buttons }));

test('a prompt of an older version waits for the chat that names its own, and is given out once', async () => {
  const { claimDraft, keepDraft, showing } = await import('../../src/webview/api');
  // The page is told which chat it shows before it hears what is in the prompt of that chat.
  showing('c1');
  assert.equal(claimDraft(), 'Written with an older version');
  assert.equal(claimDraft(), '');
  keepDraft('Of this chat');
  assert.equal(claimDraft(), '', 'what is written in a chat belongs to it');
  assert.deepEqual(sent.map((message) => ({ ...(message as object), at: 1 })), [{ type: 'draft', text: 'Of this chat', at: 1, chat: 'c1' }]);
});

test('what waits for the pointer is done in its order, and one failure holds nothing up', async (context) => {
  const { whenReleased } = await import('../../src/webview/dom');
  const failed = context.mock.method(console, 'error', () => undefined);
  const done: string[] = [];
  whenReleased(() => done.push('at once'));
  pointer('pointerdown', 1);
  whenReleased(() => {
    throw new Error('cannot be drawn');
  });
  whenReleased(() => done.push('first'));
  whenReleased(() => done.push('second'));
  assert.deepEqual(done, ['at once']);
  pointer('pointerup');
  await turn();
  assert.deepEqual(done, ['at once', 'first', 'second']);
  assert.equal(failed.mock.callCount(), 1);
  whenReleased(() => done.push('later'));
  assert.deepEqual(done.at(-1), 'later');
});

for (const [how, release] of [
  ['a touch the browser takes over', () => pointer('pointercancel')],
  ['a press released outside the page', () => pointer('pointermove', 0)],
  ['a window that loses the focus', () => pointer('blur')],
] as const) {
  test(`${how} does not leave the page waiting`, async () => {
    const { whenReleased } = await import('../../src/webview/dom');
    const done: string[] = [];
    pointer('pointerdown', 1);
    whenReleased(() => done.push('drawn'));
    release();
    await turn();
    assert.deepEqual(done, ['drawn']);
  });
}
