import assert from 'node:assert/strict';
import { test } from 'node:test';
import { ago, insteadOfLast, listed, refused, shownTitle } from '../../src/shared/chats';

/** A moment of the machine's own day, so the test reads the same in every time zone. */
const at = (day: number, hour = 12, minute = 0, year = 2026): number => new Date(year, 2, day, hour, minute).getTime();

test('how long ago a chat was written is said the way one would say it', () => {
  const now = at(20);
  // (when, how it reads)
  const cases: [number, string][] = [
    [now, 'just now'],
    [now - 59_000, 'just now'],
    [at(20, 11, 59), '1 minute ago'],
    [at(20, 11, 15), '45 minutes ago'],
    [at(20, 11), '1 hour ago'],
    [at(20, 10), '2 hours ago'],
    [at(19, 13), '23 hours ago'],
    [at(19, 12), 'yesterday'],
    [at(18, 11), '2 days ago'],
    [at(14, 11), '6 days ago'],
    [at(13, 12), 'Mar 13'],
    [at(20, 12, 0, 2025), 'Mar 20, 2025'],
    // A clock that was set back: not in the future.
    [now + 5 * 60_000, 'just now'],
  ];
  for (const [then, expected] of cases) {
    assert.equal(ago(then, now), expected, new Date(then).toString());
  }
  // The same in a narrow column.
  assert.deepEqual(
    [now, now - 22 * 60_000, now - 3 * 3_600_000, now - 26 * 3_600_000, now - 3 * 24 * 3_600_000, at(13, 12)].map((then) => ago(then, now, true)),
    ['just now', '22 min ago', '3 h ago', 'yesterday', '3 d ago', 'Mar 13'],
  );
});

test('a title is one line that hides nothing, whatever the file says', () => {
  // (as saved, as shown)
  const cases: [string | undefined, string][] = [
    ['Raise the timeout', 'Raise the timeout'],
    ['  two\n lines\t here ', 'two lines here'],
    [undefined, 'Untitled chat'],
    ['   ', 'Untitled chat'],
    ['safe\u202etxt.exe', 'safe\\u{202e}txt.exe'],
    ['a\u200bb', 'a\\u{200b}b'],
    ['x'.repeat(200), `${'x'.repeat(79)}\u2026`],
  ];
  for (const [saved, shown] of cases) {
    assert.equal(shownTitle(saved), shown, JSON.stringify(saved));
  }
});

test('a row of the list names the chat, says when it was written and which one is open', () => {
  const now = at(20);
  const chat = { id: 's', title: 'Raise the timeout', updatedAt: at(20, 10), current: false };
  assert.deepEqual(listed(chat, now), { label: 'Raise the timeout', description: '2 hours ago' });
  assert.deepEqual(listed({ ...chat, current: true }, now), { label: 'Raise the timeout', description: 'current chat \u00b7 2 hours ago' });
  assert.deepEqual(listed({ ...chat, updatedAt: undefined, current: true }, now), { label: 'Raise the timeout', description: 'current chat' });
  assert.deepEqual(listed({ ...chat, title: undefined, updatedAt: undefined }, now), { label: 'Untitled chat', description: '' });
  // The list would draw this as its own sign for "deleted".
  assert.equal(listed({ ...chat, title: '$(trash) $(check) done' }, now).label, '\\$(trash) \\$(check) done');
});

test('every reason a chat is not opened has words of its own, and none of them blames the user', () => {
  const reasons = ['unknown', 'in_use', 'damaged', 'other_project', 'storage', 'other'] as const;
  const said = 'permission denied (os error 13)';
  for (const why of reasons) {
    const instead = insteadOfLast(why, said);
    assert.match(instead.text, /new chat/, why);
    assert.doesNotMatch(`${instead.title} ${instead.text}`.replace(said, ''), /error|fail|invalid|wrong/i, why);
    for (const action of ['opened', 'deleted'] as const) {
      assert.match(refused(action, why, said), /^This chat /, `${why} ${action}`);
    }
  }
  assert.ok(insteadOfLast('in_use', said).text.includes('Close it there'));
  assert.ok(insteadOfLast('storage', said).text.endsWith(said));
  assert.ok(refused('deleted', 'in_use', said).includes('was not deleted'));
});
