import assert from 'node:assert/strict';
import { test } from 'node:test';
import { plural, share, tokens, took } from '../../src/shared/format';

test('a count of tokens is short and never claims more exactness than it has', () => {
  assert.deepEqual([0, 7, 999, 1000, 1049, 1050, 12345, 128000, 999999, 1000000, 1250000, 2000000].map(tokens), [
    '0', '7', '999', '1k', '1k', '1.1k', '12k', '128k', '1M', '1M', '1.3M', '2M',
  ]);
  for (const odd of [-5, Number.NaN, Number.POSITIVE_INFINITY]) {
    assert.equal(tokens(odd), '0');
  }
});

test('one thing is one thing, and several are several', () => {
  assert.equal(plural(1, 'file'), '1 file');
  assert.equal(plural(0, 'file'), '0 files');
  assert.equal(plural(1200, 'match', 'matches'), '1,200 matches');
});

test('how long a step took is only said when it is worth saying', () => {
  assert.equal(took(undefined), undefined);
  assert.equal(took(0), undefined, 'no "0 ms" beside every step');
  assert.equal(took(4999), undefined);
  assert.equal(took(5000), '5 s');
  assert.equal(took(59400), '59 s');
  assert.equal(took(61000), '1 min 1 s');
  assert.equal(took(120000), '2 min');
});

test('a share of a whole is a whole percent, and the smallest that is not nothing says so', () => {
  assert.equal(share(50, 200), '25%');
  assert.equal(share(1, 1000), '<1%');
  assert.equal(share(0, 1000), '0%');
  assert.equal(share(5, 0), '0%', 'and nothing is divided by nothing');
});
