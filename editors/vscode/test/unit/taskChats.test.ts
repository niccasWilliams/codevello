import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, sep } from 'node:path';
import type { Task } from '../../src/shared/workbench';
import { handedOf, partOfAction } from '../../src/shared/workbenchMessages';
import { sameFolder } from '../../src/workbench/folders';
import { type ChatWays, taskChats } from '../../src/workbench/taskChats';
import { tasksSaid } from '../../src/shared/workbenchWords';

const HERE = process.platform === 'win32' ? 'C:\\work\\shop\\checkout-service' : '/work/shop/checkout-service';
const THERE = process.platform === 'win32' ? 'C:\\work\\shop\\storefront' : '/work/shop/storefront';
const FAR = process.platform === 'win32' ? 'C:\\work\\shop\\basket-service' : '/work/shop/basket-service';

function task(title: string, cwd: string): Task {
  return { title, prompt: `Do: ${title}`, cwd };
}

/** A window with these folders open, that says what was asked of its chats. */
function windowWith(folders: readonly string[], more: Partial<ChatWays<string>> = {}): { ways: ChatWays<string>; opened: string[] } {
  const opened: string[] = [];
  const ways: ChatWays<string> = {
    several: () => true,
    folder: (cwd) => folders.find((folder) => folder === cwd),
    inFront: (folder) => folder === folders[0],
    mayAnswer: () => 4,
    answering: () => 0,
    open: (asked) => {
      opened.push(`${asked.send ? 'send' : 'prompt'} "${asked.prompt}" in ${asked.folder}`);
      return Promise.resolve({ key: `c${opened.length}`, sent: asked.send });
    },
    ...more,
  };
  return { ways, opened };
}

test('one task is sent at once, in a chat that works in the folder the preview named', async () => {
  const { ways, opened } = windowWith([HERE, THERE]);
  assert.deepEqual(await taskChats(ways).start([task('Add lint to storefront', THERE)]), [{ state: 'started', chat: 'c1' }]);
  assert.deepEqual(opened, [`send "Do: Add lint to storefront" in ${THERE}`]);
});

test('a task for a folder the window does not have open gets no chat, and none in another folder', async () => {
  const { ways, opened } = windowWith([HERE]);
  const handed = await taskChats(ways).start([task('Add lint to storefront', THERE), task('Add lint here', HERE), task('Add lint to basket', FAR)]);
  assert.deepEqual(handed, [{ state: 'waiting', why: 'elsewhere' }, { state: 'started', chat: 'c1' }, { state: 'waiting', why: 'elsewhere' }]);
  // Nothing was opened for the two others: not in this folder, and not in any.
  assert.deepEqual(opened, [`send "Do: Add lint here" in ${HERE}`]);
});

test('above what may answer at once, a task stands unsent in the prompt of its chat', async () => {
  const { ways, opened } = windowWith([HERE, THERE, FAR], { mayAnswer: () => 4, answering: () => 3 });
  const handed = await taskChats(ways).start([task('One', HERE), task('Two', THERE), task('Three', FAR)]);
  assert.deepEqual(handed, [
    { state: 'started', chat: 'c1' },
    { state: 'composed', chat: 'c2', why: 'busy' },
    { state: 'composed', chat: 'c3', why: 'busy' },
  ]);
  assert.deepEqual(opened.map((line) => line.split(' ')[0]), ['send', 'prompt', 'prompt']);
});

test('as many tasks are sent as may answer, though each of them answers by the time of the next', async () => {
  let answering = 0;
  const { ways } = windowWith([HERE], {
    answering: () => answering,
    open: (asked) => {
      answering += asked.send ? 1 : 0;
      return Promise.resolve({ key: `c${answering}`, sent: asked.send });
    },
  });
  const handed = await taskChats(ways).start(['One', 'Two', 'Three', 'Four', 'Five'].map((title) => task(title, HERE)));
  assert.deepEqual(handed.map((how) => how.state), ['started', 'started', 'started', 'started', 'composed']);
});

test('a task that was not sent after all is not said to be at work', async () => {
  const { ways } = windowWith([HERE], { open: () => Promise.resolve({ key: 'c1', sent: false }) });
  assert.deepEqual(await taskChats(ways).start([task('One', HERE)]), [{ state: 'composed', chat: 'c1' }]);
});

test('a folder is the same one however it is reached, and no other one is', () => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), 'codevello-folders-')));
  try {
    mkdirSync(join(root, 'checkout'));
    mkdirSync(join(root, 'checkout-2'));
    // On Windows a junction, which nobody needs a right for.
    symlinkSync(join(root, 'checkout'), join(root, 'link'), 'junction');
    assert.equal(sameFolder(join(root, 'link'), join(root, 'checkout')), true);
    assert.equal(sameFolder(join(root, 'checkout') + sep, join(root, 'checkout')), true);
    assert.equal(sameFolder(join(root, 'checkout'), join(root, 'checkout-2')), false);
    assert.equal(sameFolder(join(root, 'gone'), join(root, 'checkout')), false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('once no further chat can be opened, the tasks after it wait and nothing more is asked for', async () => {
  let calls = 0;
  const { ways } = windowWith([HERE, THERE, FAR], {
    open: () => {
      calls += 1;
      return Promise.resolve(calls === 1 ? { key: 'c1', sent: true } : undefined);
    },
  });
  const handed = await taskChats(ways).start([task('One', HERE), task('Two', THERE), task('Three', FAR)]);
  assert.deepEqual(handed, [{ state: 'started', chat: 'c1' }, { state: 'waiting', why: 'full' }, { state: 'waiting', why: 'full' }]);
  assert.equal(calls, 2, 'the third task is not tried: the answer would be the same');
});

test('a program with one chat takes one task into its prompt, unsent, and only for the folder that chat is in', async () => {
  const { ways, opened } = windowWith([HERE, THERE], { several: () => false });
  const handed = await taskChats(ways).start([task('Add lint to storefront', THERE), task('Add lint here', HERE), task('Add lint here again', HERE)]);
  // The chat on screen is in the first folder. A task for another one would be worked on there.
  assert.deepEqual(handed, [{ state: 'waiting', why: 'full' }, { state: 'composed', chat: 'c1' }, { state: 'waiting', why: 'full' }]);
  assert.deepEqual(opened, [`prompt "Do: Add lint here" in ${HERE}`]);
});

test('what the host says about a task is read strictly: an unknown word means it waits', () => {
  assert.deepEqual(handedOf({ text: 'Done.', handed: [{ state: 'started', chat: 'c3' }, { state: 'composed', chat: 'c4', why: 'busy' }, { state: 'sent', chat: 'c5' }, 'started', { state: 'waiting', why: 'elsewhere', chat: 'c6' }, { state: 'started', chat: 7, why: 'because' }] }), [
    { state: 'started', chat: 'c3' },
    { state: 'composed', chat: 'c4', why: 'busy' },
    { state: 'waiting' },
    { state: 'waiting' },
    // A task that waits has no chat to lead to.
    { state: 'waiting', why: 'elsewhere' },
    { state: 'started' },
  ]);
  assert.deepEqual(handedOf({ text: 'Done.' }), []);
  assert.deepEqual(handedOf(undefined), []);
});

test('what became of the tasks is said as it is, and never as done when a task has no chat', () => {
  assert.deepEqual(tasksSaid([{ state: 'started', chat: 'c1' }]), { text: 'A chat is working on it.', tone: 'ok' });
  assert.deepEqual(tasksSaid([{ state: 'started' }, { state: 'started' }]), { text: '2 chats are working, one on each task.', tone: 'ok' });
  assert.deepEqual(tasksSaid([{ state: 'waiting', why: 'elsewhere' }]), { text: 'No chat was opened for it.', tone: 'warn' });
  assert.deepEqual(tasksSaid([{ state: 'composed', chat: 'c1' }]), { text: 'It stands unsent in the prompt of a chat.', tone: 'warn' });
  assert.deepEqual(tasksSaid([{ state: 'started' }, { state: 'composed', why: 'busy' }, { state: 'composed', why: 'busy' }, { state: 'waiting', why: 'elsewhere' }]), {
    text: 'A chat is working on 1 task. 2 tasks stand unsent in the prompt of chats. 1 task got no chat.',
    tone: 'warn',
  });
});

test('a change is shown in the part where its result is seen', () => {
  assert.equal(partOfAction('repo.align'), 'template');
  assert.equal(partOfAction('repo.keepDifference'), 'template');
  assert.equal(partOfAction('repo.install'), 'map');
  assert.equal(partOfAction('repo.addInclude'), 'map');
  assert.equal(partOfAction('repo.changeVersion'), 'versions');
  assert.equal(partOfAction('repo.saveEnvironment'), 'environment');
  assert.equal(partOfAction('gitlab.retryJob'), 'pipeline');
  assert.equal(partOfAction('git.newBranch'), 'branches');
  assert.equal(partOfAction('gitlab.createMergeRequest'), 'branches');
});
