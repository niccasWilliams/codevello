import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, sep } from 'node:path';
import type { Task } from '../../src/shared/workbench';
import { aheadOf, fromWorkbench, handedOf, partOfAction } from '../../src/shared/workbenchMessages';
import { sameFolder } from '../../src/workbench/folders';
import { type ChatWays, taskChats } from '../../src/workbench/taskChats';
import { tasksAhead, tasksSaid } from '../../src/shared/workbenchWords';

const HERE = process.platform === 'win32' ? 'C:\\work\\shop\\checkout-service' : '/work/shop/checkout-service';
const THERE = process.platform === 'win32' ? 'C:\\work\\shop\\storefront' : '/work/shop/storefront';
const FAR = process.platform === 'win32' ? 'C:\\work\\shop\\basket-service' : '/work/shop/basket-service';

function task(title: string, cwd: string): Task {
  return { title, prompt: `Do: ${title}`, cwd };
}

/** A window with these folders open, that says what was asked of its chats. */
function windowWith(folders: readonly string[], more: Partial<ChatWays<string>> = {}): { ways: ChatWays<string>; opened: string[]; closed: Set<string> } {
  const opened: string[] = [];
  /** The chats the user closed since. */
  const closed = new Set<string>();
  const ways: ChatWays<string> = {
    several: () => true,
    folder: (cwd) => folders.find((folder) => folder === cwd),
    inFront: (folder) => folder === folders[0],
    mayAnswer: () => 4,
    answering: () => 0,
    room: () => 12,
    isOpen: (key) => !closed.has(key),
    open: (asked) => {
      opened.push(`${asked.send ? 'send' : 'prompt'} "${asked.prompt}" in ${asked.folder}`);
      return Promise.resolve({ key: `c${opened.length}`, sent: asked.send });
    },
    ...more,
  };
  return { ways, opened, closed };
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

test('what would start is said before anything is opened, and is what starting then does', async () => {
  // Two chats answer already and one more may; one folder is not open in this window.
  const { ways, opened } = windowWith([HERE, THERE], { mayAnswer: () => 3, answering: () => 2 });
  const chats = taskChats(ways);
  const tasks = [task('One', HERE), task('Two', FAR), task('Three', THERE)];
  const ahead = await chats.ahead(tasks);
  assert.deepEqual(ahead, [{ state: 'started' }, { state: 'waiting', why: 'elsewhere' }, { state: 'composed', why: 'busy' }]);
  assert.deepEqual(opened, [], 'asking opens nothing');
  const handed = await chats.start(tasks);
  assert.deepEqual(handed.map(({ state, why }) => ({ state, ...(why === undefined ? {} : { why }) })), ahead, 'the press does what was said');
});

test('what would start counts the chats that can still be opened', async () => {
  const { ways, opened } = windowWith([HERE, THERE, FAR], { room: () => 1 });
  assert.deepEqual(await taskChats(ways).ahead([task('One', HERE), task('Two', THERE), task('Three', FAR)]), [{ state: 'started' }, { state: 'waiting', why: 'full' }, { state: 'waiting', why: 'full' }]);
  // A program that does not say how many it holds promises every one of them.
  const open = windowWith([HERE, THERE], { room: () => undefined });
  assert.deepEqual(await taskChats(open.ways).ahead([task('One', HERE), task('Two', THERE)]), [{ state: 'started' }, { state: 'started' }]);
  // One chat for everything has no chats to count: it takes one task into its prompt.
  const one = windowWith([HERE], { several: () => false, room: () => 0 });
  assert.deepEqual(await taskChats(one.ways).ahead([task('One', HERE), task('Two', HERE)]), [{ state: 'composed' }, { state: 'waiting', why: 'full' }]);
  assert.deepEqual([...opened, ...open.opened, ...one.opened], []);
});

test('a task that has a chat open gets no second one, until that is asked for or the chat is closed', async () => {
  const { ways, opened, closed } = windowWith([HERE, THERE]);
  const chats = taskChats(ways);
  const align = task('Bring checkout in line', HERE);
  assert.deepEqual(await chats.start([align]), [{ state: 'started', chat: 'c1' }]);
  // Its chat has done a part of it since, so the task reads differently: it is the same task.
  const later = { ...align, prompt: 'Do the rest' };
  assert.deepEqual(await chats.ahead([later]), [{ state: 'started', chat: 'c1', already: true }]);
  assert.deepEqual(await chats.start([later, task('Bring storefront in line', THERE)]), [
    { state: 'started', chat: 'c1', already: true },
    { state: 'started', chat: 'c2' },
  ]);
  assert.equal(opened.length, 2, 'no second chat for the first task');
  // The same name in another folder is another task.
  assert.deepEqual(await chats.ahead([{ ...align, cwd: FAR }]), [{ state: 'waiting', why: 'elsewhere' }]);
  // Asked for in so many words, it is started once more, and the newer chat is the one led to.
  assert.deepEqual(await chats.start([later], true), [{ state: 'started', chat: 'c3' }]);
  assert.deepEqual(await chats.ahead([later]), [{ state: 'started', chat: 'c3', already: true }]);
  closed.add('c3');
  assert.deepEqual(await chats.ahead([later]), [{ state: 'started' }], 'once its chat is closed, the task is free again');
  assert.deepEqual(await chats.start([later]), [{ state: 'started', chat: 'c4' }]);
});

test('the one chat of a program that has no other is never the chat of one task', async () => {
  const { ways } = windowWith([HERE], { several: () => false });
  const chats = taskChats(ways);
  assert.deepEqual(await chats.start([task('One', HERE)]), [{ state: 'composed', chat: 'c1' }]);
  assert.deepEqual(await chats.ahead([task('One', HERE)]), [{ state: 'composed' }]);
});

test('the button counts what would start, and there is none where no task would reach a chat', () => {
  const [starts, busy, elsewhere, full] = [{ state: 'started' }, { state: 'composed', why: 'busy' }, { state: 'waiting', why: 'elsewhere' }, { state: 'waiting', why: 'full' }] as const;
  const has = { state: 'started', chat: 'c1', already: true } as const;
  // Every task starts: the button is the program's, and nothing more is said.
  assert.deepEqual(tasksAhead([starts, starts, starts]), { go: undefined, tone: 'ok' });
  assert.deepEqual(tasksAhead([]), { go: undefined, tone: 'ok' });
  assert.deepEqual(tasksAhead([starts, elsewhere, elsewhere]), { go: 'Start 1 of 3 Chats', text: '1 of 3 tasks starts with the button. 2 tasks get no chat from here.', tone: 'warn' });
  assert.deepEqual(tasksAhead([starts, starts, busy, full]), { go: 'Start 2 of 4 Chats', text: '2 of 4 tasks start with the button. 1 task waits unsent in its chat. 1 task gets no chat from here.', tone: 'warn' });
  assert.deepEqual(tasksAhead([busy, busy]), { go: 'Hand Over Unsent', text: '2 tasks wait unsent in their chats.', tone: 'warn' });
  assert.deepEqual(tasksAhead([busy, elsewhere]), { go: 'Hand Over 1 of 2 Unsent', text: '1 task waits unsent in its chat. 1 task gets no chat from here.', tone: 'warn' });
  assert.deepEqual(tasksAhead([elsewhere, full]), { go: null, text: '2 tasks get no chat from here.', tone: 'warn' });
  assert.deepEqual(tasksAhead([elsewhere]), { go: null, text: 'The task gets no chat from here.', tone: 'warn' });
  assert.deepEqual(tasksAhead([{ state: 'composed' }]), { go: 'Hand Over Unsent', text: 'The task waits unsent in its chat.', tone: 'warn' });
  // A task that has its chat is not started by the button, and is not counted on it.
  assert.deepEqual(tasksAhead([has]), { go: null, text: 'This task has a chat that is open.', tone: 'ok' });
  assert.deepEqual(tasksAhead([has, has]), { go: null, text: 'Each of these tasks has a chat that is open.', tone: 'ok' });
  assert.deepEqual(tasksAhead([has, starts, elsewhere]), { go: 'Start 1 of 3 Chats', text: '1 of 3 tasks starts with the button. 1 task gets no chat from here. 1 task has a chat that is open.', tone: 'warn' });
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
  // A task has a chat already only if that chat is named: there is nothing to lead to otherwise.
  assert.deepEqual(handedOf({ handed: [{ state: 'started', chat: 'c1', already: true }, { state: 'started', already: true }, { state: 'started', chat: 'c2', already: 'yes' }] }), [{ state: 'started', chat: 'c1', already: true }, { state: 'started' }, { state: 'started', chat: 'c2' }]);
  // What would start stands beside the preview, and is read the same way.
  assert.deepEqual(aheadOf({ id: 'p1', ahead: [{ state: 'started' }, { state: 'waiting', why: 'elsewhere' }, { state: 'later' }] }), [{ state: 'started' }, { state: 'waiting', why: 'elsewhere' }, { state: 'waiting' }]);
  assert.deepEqual(aheadOf({ id: 'p1' }), []);
});

test('a page asks to start a task once more only in so many words', () => {
  assert.deepEqual(fromWorkbench({ type: 'run', id: 1, preview: 'p1' }), { type: 'run', id: 1, preview: 'p1' });
  assert.deepEqual(fromWorkbench({ type: 'run', id: 1, preview: 'p1', again: true }), { type: 'run', id: 1, preview: 'p1', again: true });
  assert.deepEqual(fromWorkbench({ type: 'run', id: 1, preview: 'p1', again: 'yes' }), { type: 'run', id: 1, preview: 'p1' });
  assert.deepEqual(fromWorkbench({ type: 'ahead', id: 2, preview: 'p1' }), { type: 'ahead', id: 2, preview: 'p1' });
  assert.equal(fromWorkbench({ type: 'ahead', id: 2, preview: '' }), undefined);
  assert.equal(fromWorkbench({ type: 'ahead', preview: 'p1' }), undefined);
});

test('what became of the tasks is said as it is, and never as done when a task has no chat', () => {
  assert.deepEqual(tasksSaid([{ state: 'started', chat: 'c1' }]), { text: 'A chat is working on it.', tone: 'ok' });
  assert.deepEqual(tasksSaid([{ state: 'started' }, { state: 'started' }]), { text: '2 chats are working, one on each task.', tone: 'ok' });
  assert.deepEqual(tasksSaid([{ state: 'waiting', why: 'elsewhere' }]), { text: 'No chat was opened for it.', tone: 'warn' });
  assert.deepEqual(tasksSaid([{ state: 'composed', chat: 'c1' }]), { text: 'It stands unsent in the prompt of a chat.', tone: 'warn' });
  assert.deepEqual(tasksSaid([{ state: 'started', chat: 'c1', already: true }]), { text: 'A chat was open on it already, so no second one was opened.', tone: 'ok' });
  assert.deepEqual(tasksSaid([{ state: 'started', chat: 'c2' }, { state: 'started', chat: 'c1', already: true }]), { text: 'A chat is working on 1 task. 1 task had a chat open already.', tone: 'ok' });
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
