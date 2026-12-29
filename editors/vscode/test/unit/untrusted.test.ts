import assert from 'node:assert/strict';
import { test } from 'node:test';
import { hasHidden, segments, unlinked, visible } from '../../src/shared/untrusted';

test('characters that hide or reorder text are spelled out', () => {
  // (text, as shown)
  const cases: [string, string][] = [
    ['rm -rf build', 'rm -rf build'],
    ['echo \u202egnp.exe', 'echo \\u{202e}gnp.exe'],
    ['a\u200bb', 'a\\u{200b}b'],
    ['a\u2066b\u2069', 'a\\u{2066}b\\u{2069}'],
    ['x\u0007y\u001b[2J', 'x\\u{0007}y\\u{001b}[2J'],
    ['bom\ufeff', 'bom\\u{feff}'],
    ['tag\u{e0041}', 'tag\\u{e0041}'],
    ['line one\n\tline two', 'line one\n\tline two'],
    ['caf\u00e9 \u4f60\u597d', 'caf\u00e9 \u4f60\u597d'],
  ];
  for (const [text, shown] of cases) {
    assert.equal(visible(text), shown, JSON.stringify(text));
    assert.equal(hasHidden(text), text !== shown, JSON.stringify(text));
  }
});

test('nothing in a notification becomes a link that runs a command', () => {
  // What the editor reads as a link in the text of a notification.
  const link = /\[([^\]]+)\]\(((?:https?:\/\/|command:|file:)[^)\s]+)(?: (["'])(.+?)(\3))?\)/i;
  for (const text of ['Run `[Details](command:workbench.action.quit)`', 'echo [a](https://example.com "b")[c](file:///d)']) {
    assert.match(text, link);
    assert.doesNotMatch(unlinked(text), link);
  }
  assert.equal(unlinked('[ -f a ] && (b)'), '[ -f a ] && (b)');
});

test('a joiner is kept only where it shapes a script', () => {
  const family = '\u{1f468}\u200d\u{1f469}';
  assert.equal(visible(family), family);
  assert.equal(visible('\u0646\u200c\u0645'), '\u0646\u200c\u0645');
  assert.equal(visible('a\u200db'), 'a\\u{200d}b');
  assert.equal(visible('rm\u200d -rf'), 'rm\\u{200d} -rf');
  assert.equal(visible('\u200dstart'), '\\u{200d}start');
});

test('segments keep the order and mark what was hidden', () => {
  assert.deepEqual(segments('a\u202eb'), [
    { text: 'a', hidden: false },
    { text: '\\u{202e}', hidden: true },
    { text: 'b', hidden: false },
  ]);
  assert.deepEqual(segments(''), []);
});
