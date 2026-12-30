// What the view beside a pyproject.toml takes from the program and from its page.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { entryAt, findings, findingWords, fromPyprojectPage, placesOf, pyproject } from '../../src/shared/pyproject';
import { answerOf } from '../standin/pyproject';

test('an answer of the program is read whole', () => {
  const read = pyproject(answerOf('full'));
  assert.ok(read !== undefined);
  assert.equal(read.about.name?.text, 'storefront');
  assert.equal(read.about.python?.says, 'Python 3.11 or newer, below 3.14');
  assert.deepEqual(read.groups.map((group) => [group.kind, group.name]), [['main', ''], ['optional', 'postgres'], ['group', 'dev'], ['group', 'docs']]);
  const sdk = read.groups[0]?.items.find((entry) => entry.name === 'acme-sdk');
  assert.equal(sdk?.state, 'outdated');
  assert.equal(sdk?.newest, '1.3.0');
  assert.ok(read.tools.some((tool) => !tool.known), 'a tool nobody knows is listed too');
  assert.equal(read.pipeline?.uses.filter((use) => use.certainty === 'guessed').length, 1);
  assert.equal(read.broken, undefined);
});

test('what is missing or of another type is absent, never trusted', () => {
  assert.equal(pyproject('nothing'), undefined);
  const read = pyproject({
    about: { name: { text: 7 }, version: { text: '1.0', line: -3 } },
    groups: [{ kind: 'main', items: [{ name: 'a', held: 'forever', state: 'broken', line: 2.7 }, { means: 'no name' }] }, { kind: 'other' }],
    pipeline: { entry: { path: '/work/.gitlab-ci.yml' }, uses: [{ job: 'a', does: 'test', certainty: 'sure' }, { job: 'b', does: 'dance' }] },
    tools: [{ key: 'x', settings: [{ name: 'a' }, {}] }],
    broken: { line: 2 },
  });
  assert.ok(read !== undefined);
  assert.equal(read.about.name, undefined);
  assert.equal(read.about.version?.line, 1);
  assert.equal(read.groups.length, 1);
  assert.deepEqual(read.groups[0]?.items, [{ name: 'a', extras: [], means: '', held: 'unknown', line: 2 }]);
  // Only what the program calls read counts as read: a guess never becomes more by a mistake.
  assert.deepEqual(read.pipeline?.uses.map((use) => [use.job, use.certainty]), [['a', 'guessed']]);
  assert.deepEqual(read.tools[0]?.settings, [{ name: 'a', value: '', line: 1 }]);
  assert.equal(read.broken, undefined, 'without words there is nothing to say about a break');
});

test('a broken text says where, and the places of the last good answer stay the ones to open', () => {
  const broken = pyproject(answerOf('broken'));
  assert.deepEqual(broken?.broken, { text: 'string values must be quoted, expected literal string', line: 3, column: 11 });
  assert.deepEqual(placesOf(broken ?? { about: { more: [] }, writtenFor: [], groups: [], sources: [], commands: [], tools: [], rest: [] }), []);
  const good = pyproject(answerOf('full'));
  assert.ok(good !== undefined);
  const paths = placesOf(good).map((place) => place.path);
  assert.ok(paths.includes('/work/shop/storefront/.gitlab-ci.yml'));
  assert.ok(paths.includes('/work/shop/storefront/uv.lock'));
  assert.ok(paths.every((path) => path.startsWith('/work/shop/storefront/')));
});

test('a finding is said in words, and only where there is one', () => {
  assert.deepEqual(findingWords({ state: 'outdated', newest: '1.3.0' }), { tone: 'warn', words: 'Behind: 1.3.0 is published.' });
  assert.equal(findingWords({ state: 'missing' })?.tone, 'err');
  assert.equal(findingWords({ state: 'current' }), undefined);
  assert.equal(findingWords({}), undefined);
  const good = pyproject(answerOf('full'));
  assert.ok(good !== undefined);
  assert.deepEqual(findings(good).map((entry) => entry.name), ['acme-sdk', 'tools']);
});

test('the cursor is in the entry that starts last at or before it', () => {
  const lines = [2, 3, 8, 8, 12, 30];
  assert.equal(entryAt(lines, 1), undefined);
  assert.equal(entryAt(lines, 2), 2);
  assert.equal(entryAt(lines, 11), 8);
  assert.equal(entryAt(lines, 400), 30);
  assert.equal(entryAt([], 4), undefined);
});

test('a page can ask for a line, a place, a change and three commands, and for nothing else', () => {
  assert.deepEqual(fromPyprojectPage({ type: 'ready' }), { type: 'ready' });
  assert.deepEqual(fromPyprojectPage({ type: 'open', line: 12 }), { type: 'open', line: 12 });
  assert.deepEqual(fromPyprojectPage({ type: 'openPlace', path: '/work/a/.gitlab-ci.yml', line: 3 }), { type: 'openPlace', path: '/work/a/.gitlab-ci.yml', line: 3 });
  assert.deepEqual(fromPyprojectPage({ type: 'changeVersion', use: 'package|pyproject.toml|acme-sdk|==1.2.0|1' }), { type: 'changeVersion', use: 'package|pyproject.toml|acme-sdk|==1.2.0|1' });
  assert.deepEqual(fromPyprojectPage({ type: 'command', name: 'manageTrust' }), { type: 'command', name: 'manageTrust' });
  for (const nonsense of [
    undefined,
    'open',
    { type: 'open' },
    { type: 'open', line: 0 },
    { type: 'open', line: 1.5 },
    { type: 'open', line: '3' },
    { type: 'openPlace', path: '' },
    { type: 'openPlace', path: 'x'.repeat(5000) },
    { type: 'changeVersion' },
    { type: 'command', name: 'workbench.action.terminal.new' },
    { type: 'write', path: '/work/a/pyproject.toml' },
  ]) {
    assert.equal(fromPyprojectPage(nonsense), undefined, JSON.stringify(nonsense));
  }
});

test('the page beside the text is held as the other pages are, and nothing of it changes the file', () => {
  // Tests run from the extension's directory, as `npm test` starts them.
  const source = (path: string): string => readFileSync(join(process.cwd(), path), 'utf8');
  const [view, page] = [source('src/pyproject/view.ts'), source('src/pyproject/page/main.ts')];
  assert.match(view, /default-src 'none'/);
  assert.match(view, /script-src 'nonce-\$\{nonce\}'/);
  assert.doesNotMatch(view, /unsafe-inline|unsafe-eval|https:|http:/);
  assert.doesNotMatch(view + page, /writeFile|applyEdit|WorkspaceEdit|\.save(As)?\(|\beditor\.edit\(|insertSnippet|openExternal\(/, 'the text stays the editor\u2019s');
  assert.doesNotMatch(page, /\.innerHTML|\.outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function\(/, 'text only ever becomes a text node');
  assert.equal((page.match(/= acquireVsCodeApi\(\)/g) ?? []).length, 1);
  // Another file is opened only if the program named it in its last answer.
  assert.match(view, /const known = this\.places\.find\([^]*?if \(known !== undefined\) \{\s*void this\.openPlace\(known\.path/);
});
