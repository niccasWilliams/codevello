import assert from 'node:assert/strict';
import { test } from 'node:test';
import { undoReport } from '../../src/agent/protocol';
import { undoDetail } from '../../src/shared/undo';

test('what taking back does is said file by file, with what it does not reach', () => {
  const report = undoReport({
    files: [
      { path: 'a.md', action: 'restore', reason: null },
      { path: 'new.md', action: 'delete', reason: null },
      { path: 'b.md', action: 'keep', reason: 'It was changed since.' },
    ],
    commands: true,
  });
  assert.equal(
    undoDetail(report),
    [
      'These files hold again what they held before:\na.md',
      'These files were created by the answer and are deleted:\nnew.md',
      'These files are not touched:\nb.md: It was changed since.',
      'The answer also ran commands or tools. What those did is not undone.',
    ].join('\n\n'),
  );
});

test('an action this version does not know is no promise, and a name hides nothing', () => {
  const report = undoReport({ files: [{ path: 'a\u202Eb.md', action: 'merge' }, { action: 'delete' }] });
  assert.deepEqual(report.files.map((file) => file.action), ['keep']);
  assert.equal(report.commands, false);
  assert.doesNotMatch(undoDetail(report), /\u202E/);
});
