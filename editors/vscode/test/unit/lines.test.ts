import assert from 'node:assert/strict';
import { test } from 'node:test';
import { selectedLines } from '../../src/shared/lines';

test('a selection names the lines it covers, counted from one', () => {
  // (start line, end line, end character, lines)
  const cases: [number, number, number, [number, number]][] = [
    [0, 0, 5, [1, 1]],
    [2, 8, 3, [3, 9]],
    // Ending at the start of a line, the selection does not include that line.
    [2, 9, 0, [3, 9]],
    [4, 4, 0, [5, 5]],
  ];
  for (const [start, end, character, lines] of cases) {
    const selection = { start: { line: start }, end: { line: end, character } };
    assert.deepEqual(selectedLines(selection), lines);
  }
});
