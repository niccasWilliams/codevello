import assert from 'node:assert/strict';
import { test } from 'node:test';
import { withMentions, withRequest } from '../../src/shared/draft';

test('a request fills an empty prompt and goes below what is written in a full one', () => {
  // (draft, request, prompt afterwards)
  const cases: [string, string, string][] = [
    ['', 'Fix this problem.', 'Fix this problem.'],
    ['  \n', 'Fix this problem.', 'Fix this problem.'],
    ['Rename the parser to', 'Fix this problem.', 'Rename the parser to\n\nFix this problem.'],
    ['Rename the parser to\n', 'Fix this problem.', 'Rename the parser to\n\nFix this problem.'],
    ['Keep me', '', 'Keep me'],
    // A message that comes back is not taken for the end of what is written there.
    ['Please run the tests', 'tests', 'Please run the tests\n\ntests'],
  ];
  for (const [draft, request, expected] of cases) {
    assert.equal(withRequest(draft, request), expected, JSON.stringify(draft));
  }
});

test('asking twice writes the request once, and the draft is never shortened', () => {
  const once = withRequest('Mind the tests.', 'Explain this problem.');
  assert.equal(withRequest(once, 'Explain this problem.'), once);
  assert.equal(withRequest(`${once}\n`, 'Explain this problem.'), `${once}\n`);
  for (const draft of ['', 'a', 'a\n\nb', 'Fix this problem.']) {
    assert.ok(withRequest(draft, 'Fix this problem.').startsWith(draft.trimEnd()));
  }
});

test('files are named as mentions, each once, after what is written', () => {
  // (draft, paths, prompt afterwards)
  const cases: [string, string[], string][] = [
    ['', ['src/app.ts'], '@src/app.ts '],
    ['Compare', ['a.ts', 'b.ts'], 'Compare @a.ts @b.ts '],
    ['Compare ', ['a.ts', 'a.ts'], 'Compare @a.ts '],
    ['Look at @a.ts', ['a.ts', 'b.ts'], 'Look at @a.ts @b.ts '],
    ['Look at @a.ts', ['a.ts'], 'Look at @a.ts'],
    ['Keep', ['My Notes.md', ''], 'Keep'],
    ['Keep', [], 'Keep'],
  ];
  for (const [draft, paths, expected] of cases) {
    assert.equal(withMentions(draft, paths), expected, JSON.stringify([draft, paths]));
  }
});
