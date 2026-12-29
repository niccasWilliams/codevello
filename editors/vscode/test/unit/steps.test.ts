import assert from 'node:assert/strict';
import { test } from 'node:test';
import { elapsed, goingOn, spanned, stepsLine } from '../../src/shared/steps';

const read = (path: string): { toolKind: string; title: string } => ({ toolKind: 'read', title: `Read ${path}` });
const run = (command: string): { toolKind: string; title: string } => ({ toolKind: 'execute', title: `$ ${command}` });

test('several steps are one line that counts each sort, one and many said rightly', () => {
  assert.equal(stepsLine([read('a'), read('b'), read('c'), read('d'), read('e'), read('f'), run('x'), run('y')]), 'Read 6 files, ran 2 commands');
  assert.equal(stepsLine([read('a'), run('x')]), 'Read 1 file, ran 1 command');
  assert.equal(stepsLine([run('x'), read('a'), run('y')]), 'Ran 2 commands, read 1 file');
  assert.equal(stepsLine([{ toolKind: 'search', title: "Search 'retry'" }, { toolKind: 'search', title: 'List src' }]), 'Searched 2 times');
  assert.equal(stepsLine([{ toolKind: 'search', title: 'List src' }, read('a')]), 'Searched once, read 1 file');
});

test('what was looked up elsewhere is not counted as a file, and a tool nobody knows is a tool', () => {
  const steps = [read('a'), { toolKind: 'read', title: 'Read GitLab pipelines' }, { toolKind: 'read', title: 'Look at repository map' }, { toolKind: 'other', title: 'Call find on MCP server docs' }];
  assert.equal(stepsLine(steps), 'Read 1 file, looked up 2 things, used 1 tool');
  assert.equal(stepsLine([{ toolKind: 'read', title: 'Look at repository map' }, { toolKind: 'fetch', title: 'Fetch a page' }]), 'Looked up 1 thing, used 1 tool');
});

test('a running step is said as what goes on', () => {
  assert.equal(goingOn(run('npm test -- payment')), 'Running npm test -- payment');
  assert.equal(goingOn(read('src/app.ts')), 'Reading src/app.ts');
  assert.equal(goingOn({ toolKind: 'search', title: "Search 'retry'" }), "Searching for 'retry'");
  assert.equal(goingOn({ toolKind: 'search', title: 'List src' }), 'Listing src');
  assert.equal(goingOn({ toolKind: 'edit', title: 'Edit src/app.ts' }), 'Editing src/app.ts');
  assert.equal(goingOn({ toolKind: 'read', title: 'Look at repository map' }), 'Looking at repository map');
  assert.equal(goingOn({ toolKind: 'other', title: 'Ask: Which branch?' }), 'Asking you');
  // A title of another agent is said as it is.
  assert.equal(goingOn({ toolKind: 'other', title: 'Summarising' }), 'Summarising');
  assert.equal(goingOn({ toolKind: 'other', title: 'Read' }), 'Read');
});

test('how long something has been going on counts seconds, then minutes', () => {
  assert.deepEqual([0, 999, 8400, 59_999, 60_000, 75_300, 3_600_000].map(elapsed), ['0 s', '0 s', '8 s', '59 s', '1 min 0 s', '1 min 15 s', '60 min 0 s']);
  assert.equal(elapsed(-50), '0 s');
});

test('steps that ran at the same time count once in what they took together', () => {
  assert.equal(spanned([{ durationMs: 9000 }, { durationMs: 1000 }, {}]), 10_000);
  // Three at once: by the clock it was from the first start to the last end.
  assert.equal(spanned([{ startedAt: 1000, durationMs: 20_000 }, { startedAt: 2000, durationMs: 5000 }, { startedAt: 3000, durationMs: 21_000 }]), 23_000);
  // One after the other, with a pause between that is nobody's time.
  assert.equal(spanned([{ startedAt: 0, durationMs: 2000 }, { startedAt: 10_000, durationMs: 3000 }]), 5000);
  assert.equal(spanned([{ startedAt: 0, durationMs: 2000 }, { durationMs: 500 }]), 2500);
  assert.equal(spanned([]), 0);
});
