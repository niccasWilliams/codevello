import assert from 'node:assert/strict';
import { test } from 'node:test';
import { usageShown } from '../../src/shared/usage';

test('a window of known length is shown as the share that is used', () => {
  assert.deepEqual(usageShown({ used: 1280, size: 128000 }), {
    text: '1%',
    title: '1,280 of 128,000 tokens of the context window used',
    part: 0.01,
    level: 'calm',
    high: false,
  });
  assert.equal(usageShown({ used: 200000, size: 128000 }).text, '100%', 'never more than all of it');
  assert.equal(usageShown({ used: 200000, size: 128000 }).part, 1);
});

test('a window that fills up says so early, and what to do about it', () => {
  const at = (percent: number) => usageShown({ used: percent * 1000, size: 100000 });
  assert.deepEqual([64, 65, 79, 80, 91, 92, 100].map((percent) => at(percent).level), ['calm', 'near', 'near', 'high', 'high', 'full', 'full']);
  assert.equal(at(64).advice, undefined);
  assert.equal(at(64).notice, undefined);
  // Well before the program compacts by itself, it is recommended, with the reason.
  assert.equal(at(65).notice, 'Context 65% full');
  assert.match(at(65).advice ?? '', /Later the program does it by itself/);
  assert.equal(at(79).high, false);
  assert.match(at(80).advice ?? '', /Compact the conversation/);
  assert.equal(at(80).notice, 'Context 80% full');
  assert.equal(at(80).high, true);
  assert.match(at(95).advice ?? '', /almost full/);
  assert.equal(at(95).notice, 'Context 95% full');
});

test('an estimate is marked as one, in the number and in words', () => {
  const shown = usageShown({ used: 3987, size: 128000, estimated: true });
  assert.equal(shown.text, '~3%');
  assert.equal(shown.title, 'About 3,987 of 128,000 tokens of the context window used (estimated)');
  assert.equal(usageShown({ used: 3987, size: 0, estimated: true }).text, '~4k');
});

test('a window of unknown length shows the tokens used, and divides by nothing', () => {
  assert.deepEqual(usageShown({ used: 850, size: 0 }), {
    text: '850',
    title: '850 tokens in the context. The connection does not say how long the context window of the model is.',
    part: undefined,
    level: 'calm',
    high: false,
  });
  assert.equal(usageShown({ used: 12345, size: 0 }).text, '12k');
  assert.equal(usageShown({ used: 0, size: 0 }).text, '0');
  for (const size of [0, -1, Number.NaN]) {
    const shown = usageShown({ used: 5000, size });
    assert.doesNotMatch(shown.text, /NaN|Infinity|%/);
    assert.equal(shown.advice, undefined, 'and nothing is warned of that nobody can know');
  }
});
