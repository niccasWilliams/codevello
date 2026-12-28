import assert from 'node:assert/strict';
import { test } from 'node:test';
import { usageShown } from '../../src/shared/usage';

test('a window of known length is shown as the share that is used', () => {
  assert.deepEqual(usageShown({ used: 1280, size: 128000 }), {
    text: '1%',
    title: '1,280 of 128,000 tokens of the context window used',
    high: false,
  });
  assert.equal(usageShown({ used: 102400, size: 128000 }).high, true);
  assert.equal(usageShown({ used: 200000, size: 128000 }).text, '100%', 'never more than all of it');
});

test('a window of unknown length shows the tokens used, and divides by nothing', () => {
  assert.deepEqual(usageShown({ used: 850, size: 0 }), {
    text: '850',
    title: '850 tokens used. The connection does not say how long the context window of the model is.',
    high: false,
  });
  assert.equal(usageShown({ used: 12345, size: 0 }).text, '12k');
  assert.equal(usageShown({ used: 0, size: 0 }).text, '0');
  for (const size of [0, -1, Number.NaN]) {
    assert.doesNotMatch(usageShown({ used: 5000, size }).text, /NaN|Infinity|%/);
  }
});
