// The checkout against its server, as the page reads it: nothing the program did not say is
// shown as the same, and no button stands for a change the page does not know.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { SyncAnswer, SyncGroup } from '../../src/shared/workbench';
import { ACTIONS } from '../../src/shared/workbench';
import { READ_METHODS, partOfAction } from '../../src/shared/workbenchMessages';
import { outcome, prepared, syncAnswer } from '../../src/shared/workbenchRead';
import { differWords, tagNote } from '../../src/shared/workbenchWords';
import { StandIn } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

async function looked(program: StandIn): Promise<SyncAnswer> {
  const raw = await program.call('git/sync', { cwd: CWD });
  const read = syncAnswer(raw);
  // An entry a reader drops is one the page never shows, and nobody would notice.
  assert.deepEqual(JSON.parse(JSON.stringify(read)), raw);
  return read;
}

const group = (groups: readonly SyncGroup[], state: SyncGroup['state']): SyncGroup | undefined => groups.find((one) => one.state === state);
const names = (groups: readonly SyncGroup[], state: SyncGroup['state']): string[] => group(groups, state)?.entries.map((entry) => entry.name) ?? [];

async function take(program: StandIn, answer: SyncAnswer, name: string, label: string): Promise<string> {
  const entry = [...answer.tags, ...answer.branches].flatMap((one) => one.entries).find((one) => one.name === name);
  const way = entry?.ways.find((one) => one.label === label);
  assert.ok(way !== undefined, `${name} has the way ${label}`);
  const shown = prepared(await program.call('actions/preview', { cwd: CWD, ...way.action }));
  assert.ok(shown !== undefined && shown.preview.blocked === null);
  return outcome(await program.call('actions/run', { cwd: CWD, id: shown.id })).text;
}

test('the page may ask how the checkout stands, and every way to put it right is a change it knows', () => {
  assert.ok(READ_METHODS.includes('git/sync'));
  for (const kind of ['git.pushTag', 'git.fetchTag', 'git.deleteTag', 'git.fetchBranch', 'git.pushBranch', 'git.forwardBranch'] as const) {
    assert.ok(ACTIONS.includes(kind), kind);
    assert.equal(partOfAction(kind), 'branches');
  }
  // Nothing deletes or overwrites on the server except the one guarded way for a published version.
  assert.deepEqual(ACTIONS.filter((kind) => /delete|replace|force/i.test(kind)), ['git.deleteBranch', 'git.deleteTag', 'gitlab.replaceVersion']);
});

test('what differs is told apart, and each step changes the picture', async () => {
  const program = new StandIn();
  let answer = await looked(program);
  assert.equal(answer.basis, 'server');
  assert.equal(group(answer.tags, 'onlyHere')?.text, '1 tag is only here');
  // A row of the list says its state in a word or two, without the words of Git.
  assert.deepEqual([...answer.branches, ...answer.tags].map((one) => one.label), ['Not pushed yet', 'Server is newer', 'Deleted on server', 'Only on the server', 'The same', 'Another commit', 'Only here', 'Only on the server', 'The same']);
  assert.deepEqual(names(answer.tags, 'onlyHere'), ['2.9.0']);
  assert.deepEqual(names(answer.tags, 'differs'), ['2.7.2']);
  assert.deepEqual(names(answer.tags, 'onlyThere'), ['2.8.1']);
  assert.deepEqual(names(answer.branches, 'behind'), ['main']);
  assert.deepEqual(names(answer.branches, 'gone'), ['fix/SHOP-398-rounding']);
  // What needs nothing done is marked so, and does not count.
  const quiet = [...answer.branches, ...answer.tags].filter((one) => one.quiet).map((one) => one.state);
  assert.deepEqual(quiet, ['onlyThere', 'same', 'same']);
  assert.equal(answer.differences, 6);
  assert.equal(differWords(answer.differences), '6 differ');

  assert.match(await take(program, answer, '2.9.0', 'Push'), /is on the server/);
  answer = await looked(program);
  assert.deepEqual(names(answer.tags, 'onlyHere'), []);
  assert.match(await take(program, answer, '2.7.2', "Use the Server's"), /kept as/);
  assert.match(await take(program, answer, '2.8.1', 'Fetch'), /is here now/);
  assert.match(await take(program, answer, 'main', 'Catch Up'), /where the server is/);
  assert.match(await take(program, answer, 'test', 'Fetch'), /on this machine now/);
  answer = await looked(program);
  assert.deepEqual(answer.tags.map((one) => one.state), ['same']);
  assert.ok(names(answer.branches, 'same').includes('main') && names(answer.branches, 'same').includes('test'));
  assert.equal(answer.differences, 2);
  assert.equal(differWords(1), '1 differs');
  assert.equal(differWords(0), '');
});

test('a token that may only read is not offered to replace a version on the server', async () => {
  const labels = async (signedIn: true | 'read'): Promise<string[]> => group((await looked(new StandIn({ signedIn }))).tags, 'differs')?.entries[0]?.ways.map((way) => way.label) ?? [];
  assert.deepEqual(await labels(true), ["Use the Server's", 'Replace on the Server\u2026']);
  assert.deepEqual(await labels('read'), ["Use the Server's"]);
});

test('without the server nothing is called the same, nothing counts and nothing is offered', async () => {
  for (const [options, reason] of [[{ signedIn: false }, 'signed_out'], [{ offline: true }, 'offline'], [{ noGitlab: true }, 'no_remote']] as const) {
    const answer = await looked(new StandIn(options));
    assert.equal(answer.basis, 'lastFetch');
    assert.equal(answer.unseen?.reason, reason);
    assert.ok(answer.lastFetch !== undefined, 'how old the knowledge is');
    assert.deepEqual(answer.tags, [], 'tags have no copy to compare with');
    assert.equal(answer.differences, 0);
    const all = answer.branches.flatMap((one) => one.entries);
    assert.ok(all.length > 0 && all.every((entry) => entry.ways.length === 0));
    assert.doesNotMatch(JSON.stringify(answer), /the same here/);
    assert.equal(tagNote(answer, '2.7.2'), '');
  }
});

test('an answer of the wrong shape reads as nothing known, never as agreement', () => {
  for (const wrong of [undefined, null, 7, 'same', [], { basis: 'everything', differences: 'none', tags: 'all', branches: { state: 'same' } }]) {
    const read = syncAnswer(wrong);
    assert.equal(read.basis, 'none');
    assert.deepEqual([read.tags, read.branches, read.differences], [[], [], 0]);
  }
  const read = syncAnswer({
    basis: 'lastFetch',
    // A count that came without the server is not shown as one.
    differences: 4,
    unseen: { reason: 'offline' },
    tags: [
      { state: 'identical', text: '3 tags are fine', quiet: true, entries: [{ name: 'a' }] },
      { state: 'onlyHere', text: '1 tag is only here', quiet: 'yes', entries: [{ name: '1.0.0', ahead: -3, behind: 'many', ways: [{ label: 'Push', action: { kind: 'git.pushTag', name: '1.0.0' } }, { label: 'Erase Everywhere', action: { kind: 'git.eraseTag', name: '1.0.0' } }, { label: '', action: { kind: 'git.deleteTag' } }, { label: 'Delete Here' }] }, { ways: [] }], more: 2.9 },
    ],
  });
  assert.equal(read.differences, 0);
  assert.deepEqual(read.unseen, { reason: 'offline', message: '' });
  assert.equal(read.tags.length, 1, 'a state nobody knows is not drawn');
  const only = read.tags[0];
  assert.equal(only?.quiet, false, 'only the program says that nothing is to be done');
  assert.deepEqual([only?.entries.length, only?.more], [1, 2]);
  const entry = only?.entries[0];
  assert.deepEqual([entry?.ahead, entry?.behind, entry?.current], [0, 0, false]);
  // A way without a change the page knows is no button.
  assert.deepEqual(entry?.ways, [{ label: 'Push', about: 'Push', action: { kind: 'git.pushTag', name: '1.0.0' } }]);
});

test('a version that is another commit here is said so where it is chosen', async () => {
  const answer = await looked(new StandIn());
  assert.equal(tagNote(answer, '2.7.2'), 'another commit here');
  assert.equal(tagNote(answer, '2.8.1'), 'not fetched');
  assert.equal(tagNote(answer, '2.8.0'), '');
  assert.equal(tagNote(answer, 'never-heard-of'), '');
  assert.equal(tagNote(undefined, '2.7.2'), '');
});
