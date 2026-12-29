import assert from 'node:assert/strict';
import { test } from 'node:test';
import { type ChatSummary, closingQuestion, described, keptChats, MAX_KEPT_DRAFT_CHARS, sameFileNote, spoken, waitLine, whoWaits, worthKeeping } from '../../src/shared/openChats';

const chat = (over: Partial<ChatSummary> = {}): ChatSummary => ({
  key: 'c1',
  title: 'Fix the build',
  project: 'shop-api',
  folder: 'file:///w/shop-api',
  state: 'idle',
  doing: '',
  commands: 0,
  place: 'side',
  current: false,
  changed: [],
  ...over,
});

test('a row of the list says in one line what its chat does, what it has running and where it is', () => {
  // (the chat, with several projects, the line)
  const cases: [Partial<ChatSummary>, boolean, string][] = [
    [{}, false, ''],
    [{ state: 'running', doing: 'Run npm test' }, false, 'Run npm test'],
    [{ state: 'running' }, false, 'Working'],
    [{ state: 'waiting', doing: 'Change guide.md' }, false, 'Waits for you: Change guide.md'],
    [{ state: 'waiting' }, false, 'Waits for you'],
    [{ state: 'opening' }, false, 'Opening'],
    [{ commands: 1 }, false, '1 command in the background'],
    [{ state: 'running', doing: 'Writing an answer', commands: 2, place: 'tab' }, true, 'Writing an answer \u00b7 2 commands in the background \u00b7 shop-api \u00b7 in a tab'],
    // The project is named only where the chats of a window work in more than one.
    [{ place: 'tab' }, false, 'in a tab'],
  ];
  for (const [over, several, line] of cases) {
    assert.equal(described(chat(over), several), line, JSON.stringify(over));
  }
});

test('a screen reader hears the same as one sentence, and that nothing runs where nothing does', () => {
  assert.equal(spoken(chat(), false), 'Chat Fix the build, nothing runs');
  assert.equal(spoken(chat({ state: 'waiting', doing: 'Change guide.md', commands: 1, place: 'tab' }), true), 'Chat Fix the build, Waits for you: Change guide.md, 1 command in the background, shop-api, in a tab');
});

test('whoever waits is named once there is more than one chat to mean', () => {
  const waiting = chat({ state: 'waiting', doing: 'Change guide.md' });
  // One chat in the window: there is nothing to tell apart, and the words are those of before.
  assert.equal(whoWaits(waiting, 1, false), 'Codevello waits for your answer');
  assert.deepEqual(waitLine([waiting], 1, false), { text: 'Codevello waits for your answer', tooltip: 'Change guide.md\nShow the chat' });
  // What matters stands first: the editor cuts a long entry of the status bar at its end.
  assert.equal(whoWaits(waiting, 3, false), 'Codevello waits for your answer in "Fix the build"');
  assert.equal(whoWaits(waiting, 3, true), 'Codevello waits for your answer in "Fix the build" (shop-api)');
  const long = chat({ state: 'waiting', title: 'Raise the timeout in the guide to 60 seconds, as agreed.' });
  assert.equal(whoWaits(long, 2, false), 'Codevello waits for your answer in "Raise the timeout in the guide to 60 se\u2026"');
  assert.equal(waitLine([long], 2, false)?.tooltip, '"Raise the timeout in the guide to 60 seconds, as agreed."\nShow the chat');

  const other = chat({ key: 'c2', title: 'Update the docs', project: 'shop-web', state: 'waiting' });
  assert.deepEqual(waitLine([waiting, other], 3, true), {
    text: 'Codevello: 2 chats wait for your answer',
    tooltip: '"Fix the build" (shop-api): Change guide.md\n"Update the docs" (shop-web)\nChoose one to answer',
  });
  assert.equal(waitLine([], 3, false), undefined);
});

test('what a window kept is read with care, and never more of it than is worth keeping', () => {
  const kept = keptChats({
    chats: [
      { key: 'c1', folder: 'file:///w/a', place: 'tab', session: 's1', title: 'One', draft: 'half a question' },
      { key: 'c2', folder: 'file:///w/a', place: 'window', session: 7, draft: '' },
      // Named twice, without a folder, or no chat at all.
      { key: 'c1', folder: 'file:///w/b' },
      { key: 'c3' },
      'c4',
      null,
    ],
    shown: 'c2',
  });
  assert.deepEqual(kept, {
    chats: [
      { key: 'c1', folder: 'file:///w/a', place: 'tab', session: 's1', title: 'One', draft: 'half a question' },
      { key: 'c2', folder: 'file:///w/a', place: 'side' },
    ],
    shown: 'c2',
  });
  for (const nothing of [undefined, null, 'x', 7, [], { chats: 'x' }, { shown: 'c9' }]) {
    assert.deepEqual(keptChats(nothing), { chats: [] });
  }
  // The chat that was shown is one of those that were kept, or none.
  assert.equal(keptChats({ chats: [{ key: 'c1', folder: 'file:///w/a' }], shown: 'c7' }).shown, undefined);
  const long = keptChats({ chats: [{ key: 'c1', folder: 'file:///w/a', draft: 'x'.repeat(MAX_KEPT_DRAFT_CHARS + 5) }] });
  assert.equal(long.chats[0]?.draft?.length, MAX_KEPT_DRAFT_CHARS);
  assert.equal(keptChats({ chats: Array.from({ length: 60 }, (_, index) => ({ key: `c${index}`, folder: 'file:///w/a' })) }).chats.length, 32);
});

test('a chat is kept once something was said or written in it', () => {
  const empty = { key: 'c1', folder: 'file:///w/a', place: 'side' } as const;
  assert.equal(worthKeeping(empty), false);
  assert.equal(worthKeeping({ ...empty, draft: '  \n' }), false);
  assert.equal(worthKeeping({ ...empty, draft: 'half a question' }), true);
  assert.equal(worthKeeping({ ...empty, session: 's1' }), true);
  // A name alone is no reason: a task that was taken out of the prompt again leaves nothing behind.
  assert.equal(worthKeeping({ ...empty, name: 'Failed job unit' }), false);
  // The name a task gave comes back with what waited in the prompt.
  const named = keptChats({ chats: [{ key: 'c1', folder: 'file:///w/a', name: `Failed job unit${'!'.repeat(200)}`, draft: 'The job failed.' }] }).chats[0];
  assert.equal(named?.name?.length, 80);
  assert.equal(named?.draft, 'The job failed.');
});

test('closing a chat asks only if something still goes on in it, and says what', () => {
  assert.equal(closingQuestion(chat()), undefined);
  assert.equal(closingQuestion(chat({ state: 'opening' })), undefined);
  assert.equal(closingQuestion(chat({ state: 'running' }))?.message, 'Close the chat "Fix the build"? An answer is still being written.');
  assert.equal(closingQuestion(chat({ state: 'waiting' }))?.message, 'Close the chat "Fix the build"? It waits for your answer.');
  assert.equal(closingQuestion(chat({ commands: 1 }))?.message, 'Close the chat "Fix the build"? 1 command still runs in the background.');
  assert.equal(closingQuestion(chat({ state: 'running', commands: 2 }))?.message, 'Close the chat "Fix the build"? An answer is still being written and 2 commands still run in the background.');
  assert.match(closingQuestion(chat({ commands: 1 }))?.detail ?? '', /kept/);
});

test('an approval says which other chats have to do with the same file, and what follows from it', () => {
  assert.equal(sameFileNote([]), undefined);
  const changed = sameFileNote([{ title: 'Update the docs', state: 'changed' }]) ?? '';
  assert.match(changed, /^The chat "Update the docs" changed this file too\./);
  assert.match(changed, /nothing is written/);
  const several = sameFileNote([
    { title: 'Update the docs', state: 'changed' },
    { title: 'Fix the build', state: 'changed' },
    { title: 'Fix the build', state: 'changed' },
  ]);
  assert.match(several ?? '', /^The chats "Update the docs" and "Fix the build" changed this file too\. This change builds on theirs\./);
  // A chat that waits right now matters more than one that changed the file before.
  const waiting = sameFileNote([
    { title: 'Update the docs', state: 'changed' },
    { title: 'Fix the build', state: 'waiting' },
  ]);
  assert.equal(waiting, 'The chat "Fix the build" also waits to change this file. Whichever is allowed first is written. The other is then not written, and its chat reads the file again.');
});
