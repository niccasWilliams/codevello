// The picture of a branch against the one new work starts from: lengths that stay readable
// for one commit and for a thousand, where the server stands in it, and what is read out.

import assert from 'node:assert/strict';
import { test } from 'node:test';
import { LANE, laneOf, stretch, syncOf } from '../../src/shared/branchLane';
import type { Branch, SyncAnswer, SyncEntry, SyncGroup, SyncState } from '../../src/shared/workbench';
import { branches as readBranches, syncAnswer } from '../../src/shared/workbenchRead';
import { apartWords } from '../../src/shared/workbenchWords';
import { StandIn } from '../standin/workbench';

const CWD = '/work/shop/checkout-service';

const branch = (over: Partial<Branch> = {}): Branch => ({ name: 'feature/a', current: false, local: true, remote: true, ahead: 0, behind: 0, merged: false, lastCommit: '', against: 'dev', ...over });

function compared(name: string, state: SyncState, over: Partial<SyncEntry> = {}, basis: SyncAnswer['basis'] = 'server'): SyncAnswer {
  const group: SyncGroup = { state, text: '', label: '', quiet: state === 'same', entries: [{ name, ahead: 0, behind: 0, current: false, ways: [], ...over }], more: 0 };
  return { basis, tags: [], branches: [group], differences: 0, notes: [] };
}

test('a line says a few or a lot, and never runs out of the picture', () => {
  assert.equal(stretch(0), 0);
  assert.ok(stretch(1) >= 16, 'one commit is a line one can see');
  for (const [fewer, more] of [[1, 2], [2, 5], [5, 12], [12, 40]] as const) {
    assert.ok(stretch(fewer) < stretch(more), `${fewer} < ${more}`);
  }
  assert.equal(stretch(40), stretch(100_000), 'beyond a lot it is a lot');
  // The longest lines, the sign of the server beyond them and the words after them all fit.
  for (const [ahead, behind] of [[100_000, 100_000], [0, 100_000], [100_000, 0], [0, 0], [3, 12]] as const) {
    for (const against of ['dev', 'development-of-the-next-release']) {
      const lane = laneOf(branch({ ahead, behind, against }), compared('feature/a', 'behind'));
      assert.ok(lane.baseEnd < LANE.width / 2);
      for (const words of lane.words) {
        assert.ok(words.x + 6 * words.text.length <= LANE.width, `${words.text} from ${words.x}`);
        assert.ok(words.x > Math.max(lane.server?.x ?? 0, words.y === lane.tip.y ? lane.tip.x : 0) || words.y !== (lane.server?.y ?? -1), `${words.text} stands clear of the signs`);
      }
    }
  }
});

test('a branch leaves the other one only if it has commits of its own', () => {
  const none = laneOf(branch(), undefined);
  assert.deepEqual([none.leaves, none.tip], [false, { x: LANE.fork, y: LANE.base }]);
  assert.equal(none.baseEnd, LANE.fork, 'and the other one ends there if it got nothing since');
  const own = laneOf(branch({ ahead: 3, behind: 2 }), undefined);
  assert.deepEqual([own.leaves, own.tip.y], [true, LANE.own]);
  assert.ok(own.tip.x > LANE.fork + LANE.turn && own.baseEnd > LANE.fork);
  assert.deepEqual([own.ownWords, own.baseWords], ['3 of its own', '2 newer in dev']);
  assert.equal(own.said, '3 commits of its own, and dev got 2 since.');
  // A name that has no room in the picture is left out of it.
  assert.equal(laneOf(branch({ behind: 2, against: 'development-of-the-next-release' }), undefined).baseWords, '2 newer');
  assert.deepEqual(own.words, [{ text: '2 newer in dev', x: own.baseEnd + 9, y: LANE.base }, { text: '3 of its own', x: own.tip.x + 12, y: LANE.own }]);
  assert.deepEqual(none.words, [{ text: 'nothing of its own', x: LANE.fork + 12, y: LANE.base }]);
  // The branch everything is counted against is not counted against itself.
  const itself = laneOf(branch({ name: 'dev' }), undefined);
  assert.deepEqual([itself.ownWords, itself.said], ['new work starts here', 'New work starts here.']);
});

test('where the server stands is drawn only from what was compared', () => {
  const mine = branch({ ahead: 5 });
  // Nothing compared: a branch that is here is not said to be on the server as well.
  assert.equal(laneOf(mine, undefined).server, undefined);
  assert.equal(laneOf(branch({ local: false }), undefined).server?.at, 'same', 'one that is not here is known from the server alone');
  assert.equal(laneOf(branch({ local: false }), undefined).here, false);

  const same = laneOf(mine, compared('feature/a', 'same'));
  assert.deepEqual([same.server?.at, same.server?.x, same.server?.y], ['same', same.tip.x, same.tip.y]);
  assert.match(same.said, /The server has the same\.$/);

  // Three of five are not pushed: the server is on the branch's own line, before its end.
  const ahead = laneOf(mine, compared('feature/a', 'ahead', { ahead: 3 }));
  assert.deepEqual([ahead.server?.at, ahead.server?.y], ['earlier', LANE.own]);
  assert.ok((ahead.server?.x ?? 0) <= ahead.tip.x - 18, 'and the two signs do not run into each other');
  // None of them is pushed: the server is where the branch began.
  assert.deepEqual(laneOf(mine, compared('feature/a', 'ahead', { ahead: 5 })).server, { x: LANE.fork, y: LANE.base, at: 'earlier' });

  const behind = laneOf(mine, compared('feature/a', 'behind', { behind: 2 }));
  assert.equal(behind.server?.at, 'later');
  assert.ok((behind.server?.x ?? 0) > behind.tip.x);
  assert.equal(laneOf(mine, compared('feature/a', 'diverged', { ahead: 1, behind: 1 })).server?.at, 'apart');

  for (const state of ['onlyHere', 'gone', 'unknown'] as const) {
    assert.equal(laneOf(mine, compared('feature/a', state)).server, undefined, state);
  }
  assert.match(laneOf(mine, compared('feature/a', 'gone')).said, /It was deleted on the server\.$/);
  assert.match(laneOf(mine, compared('feature/a', 'onlyHere')).said, /It is only on this machine\.$/);
});

test('what was not asked is not read out as if it held now', () => {
  const old = laneOf(branch({ ahead: 2 }), compared('feature/a', 'same', {}, 'lastFetch'));
  assert.equal(old.server?.at, 'same');
  assert.match(old.said, /The server had the same when last fetched\.$/);
  assert.doesNotMatch(old.said, /has the same/);
});

test('every branch the program lists gets a picture that agrees with what was compared', async () => {
  const program = new StandIn();
  const list = readBranches(await program.call('git/branches', { cwd: CWD }));
  const sync = syncAnswer(await program.call('git/sync', { cwd: CWD }));
  assert.ok(list.every((one) => one.against === 'dev'), 'the program says what it counted against');
  const drawn = new Map(list.map((one) => [one.name, laneOf(one, sync)]));
  const current = list.find((one) => one.current);
  assert.equal(syncOf(sync, current?.name ?? '')?.state, 'ahead');
  assert.equal(drawn.get(current?.name ?? '')?.said, '5 commits of its own, and dev got 2 since. The server does not have all of it yet.');
  assert.equal(drawn.get('main')?.server?.at, 'later');
  assert.equal(drawn.get('fix/SHOP-398-rounding')?.server, undefined, 'deleted there: the server has no place in its picture');
  assert.deepEqual([drawn.get('test')?.here, drawn.get('test')?.server?.at], [false, 'same']);
  assert.equal(drawn.get('dev')?.ownWords, 'new work starts here');
});

test('how far apart two branches are is said without the words of Git', () => {
  assert.equal(apartWords(5, 2, 'dev'), '5 commits of your own \u00b7 2 new in dev');
  assert.equal(apartWords(1, 0, 'dev'), '1 commit of your own');
  assert.equal(apartWords(0, 3, 'main'), 'Nothing of your own yet \u00b7 3 new in main');
  assert.doesNotMatch([apartWords(5, 2, 'dev'), apartWords(0, 0, 'dev')].join(' '), /ahead|behind/);
});
