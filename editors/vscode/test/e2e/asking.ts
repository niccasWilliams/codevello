// What the steps in the editor ask of the launcher, which reaches the editor's window from
// outside, and how they wait for what comes of it.

import assert from 'node:assert/strict';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { handOver } from './handOver';

const ASKED = process.env['CODEVELLO_E2E_ASKED'] ?? '';
const WAIT_MS = 60_000;

export const pause = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** Waits until `probe` returns something, and says what was missing if it never does. */
export async function until<T>(
  what: string,
  probe: () => T | undefined | false | Promise<T | undefined | false>,
  timeout = WAIT_MS,
): Promise<T> {
  const end = Date.now() + timeout;
  for (;;) {
    const found = await probe();
    if (found !== undefined && found !== false) {
      return found;
    }
    if (Date.now() > end) {
      throw new Error(`timed out waiting for ${what}`);
    }
    await pause(50);
  }
}

let asks = 0;

/**
 * Asks the launcher to do something to the editor's window that only a hand or an eye can:
 * press the pointer or a key in the chat view, or read what the view shows.
 */
export async function page<T = null>(kind: 'picture' | 'click' | 'clickWindow' | 'clickSettings' | 'clickWorkbench' | 'holdWorkbench' | 'clickPyproject' | 'readPyproject' | 'release' | 'press' | 'write' | 'read' | 'readSettings' | 'readWorkbench' | 'measureWorkbench' | 'look', what: string, name = `ask-${++asks}`): Promise<T> {
  const done = join(ASKED, `${name}.done`);
  // In the next editor of a scenario the count starts again, and an answer of before is not this one.
  rmSync(done, { force: true });
  handOver(join(ASKED, `${name}.${kind}`), what);
  await until(`the launcher to ${kind} ${what.slice(0, 60)}`, () => existsSync(done), 20_000);
  const answer = JSON.parse(readFileSync(done, 'utf8')) as { value?: T; error?: string };
  assert.equal(answer.error, undefined, `${kind} ${what.slice(0, 60)}`);
  return answer.value as T;
}

/** What an expression yields in the chat view, where `doc` is its page and `win` its window. */
export const inView = <T>(expression: string): Promise<T> => page<T>('read', expression);

/** Writes into the prompt the way typing does. */
export const type = (text: string): Promise<string> =>
  inView<string>(
    `(() => { const input = doc.querySelector('textarea'); input.value = ${JSON.stringify(text)}; input.dispatchEvent(new win.Event('input')); return input.value; })()`,
  );

/**
 * Where the focus is, from the outside in: the window, the frame the editor made for the page,
 * and the page. A window without it is not in front, and then no page can have it.
 */
async function whereTheFocusIs(): Promise<string> {
  const said = (what: string, from: string): string =>
    `(() => { const at = ${from}.activeElement; return '${what} ' + (${from}.hasFocus() ? 'has it' : 'does not have it') + ', at ' + (at === null ? 'nothing' : [at.tagName.toLowerCase(), ...at.classList].join('.')); })()`;
  const window = await page<string>('look', said('the window', 'document')).catch(String);
  const inside = await inView<string>(`${said('the frame', 'document')} + '; ' + ${said('the page', 'doc')}`).catch(String);
  return `${window}; ${inside}`;
}

/** Waits until whoever types writes into the prompt of the chat: the page has the focus, and the prompt has it there. */
export const cursorInPrompt = (after: string): Promise<boolean> =>
  until(`the cursor in the prompt after ${after}`, () => inView<boolean>("doc.hasFocus() && doc.activeElement === doc.querySelector('textarea')"), 10_000).catch(async (error: unknown) => {
    throw new Error(`${error instanceof Error ? error.message : String(error)}. The focus: ${await whereTheFocusIs()}`);
  });
