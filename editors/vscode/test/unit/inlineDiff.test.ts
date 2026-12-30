import assert from 'node:assert/strict';
import { test } from 'node:test';
import { languageOf } from '../../src/shared/highlight';
import { around, between, CLIP_SLACK, clipped, type DiffRow, fitting, type InlineDiff, inlineDiff, leftWords, LINES_OF_A_ROW, MAX_DIFF_ROWS, MAX_LINE_CHARS, painted, rowCount, spoken } from '../../src/shared/inlineDiff';

const rows = (diff: InlineDiff): DiffRow[] => diff.hunks.flatMap((hunk) => hunk.rows);
/** Each row as its sign, its number and its text: `-2 old`. */
const drawn = (diff: InlineDiff): string[] => rows(diff).map((row) => `${row.kind === 'added' ? '+' : row.kind === 'removed' ? '-' : ' '}${row.line} ${row.text}`);
const numbered = (count: number, change: (index: number) => string | undefined = () => undefined): string =>
  Array.from({ length: count }, (_, index) => change(index + 1) ?? `line ${index + 1}`)
    .map((line) => `${line}\n`)
    .join('');
/** The marked parts of a row, as the text they cover. */
const marked = (row: DiffRow | undefined): string[] => (row?.marks ?? []).map(([from, to]) => row?.text.slice(from, to) ?? '');

test('a changed line is shown as what went and what came, with the lines around it', () => {
  const diff = inlineDiff(numbered(10), numbered(10, (line) => (line === 5 ? 'line five' : undefined)));
  assert.equal(diff.state, 'changed');
  assert.deepEqual(drawn(diff), [' 2 line 2', ' 3 line 3', ' 4 line 4', '-5 line 5', '+5 line five', ' 6 line 6', ' 7 line 7', ' 8 line 8']);
  assert.deepEqual(diff.hunks.map((hunk) => hunk.above), [1]);
  assert.equal(diff.left, undefined);
});

test('a line is numbered as in the file it is of: the old one where it went, the new one elsewhere', () => {
  const diff = inlineDiff('a\nb\nc\nd\n', 'a\nnew 1\nnew 2\nb\nd\n');
  assert.deepEqual(drawn(diff), [' 1 a', '+2 new 1', '+3 new 2', ' 4 b', '-3 c', ' 5 d']);
});

test('places far apart are told apart, and one line between two places is shown instead of counted', () => {
  const apart = inlineDiff(numbered(30), numbered(30, (line) => (line === 3 || line === 25 ? 'changed' : undefined)));
  assert.equal(apart.hunks.length, 2);
  assert.deepEqual(apart.hunks.map((hunk) => hunk.above), [0, 15]);
  assert.deepEqual(apart.hunks.map((hunk) => hunk.rows[0]?.line), [1, 22]);
  // Lines 4 to 6 and 8 to 10 are shown as surroundings, which leaves line 7 alone between them.
  const near = inlineDiff(numbered(12), numbered(12, (line) => (line === 3 || line === 11 ? 'changed' : undefined)));
  assert.equal(near.hunks.length, 1);
  assert.equal(drawn(near).includes(' 7 line 7'), true);
});

test('the rows tell the whole change: applied to the old text they give the new one', () => {
  let seed = 7;
  const random = (below: number): number => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed % below;
  };
  for (let round = 0; round < 300; round += 1) {
    const before = Array.from({ length: random(14) }, () => `l${random(5)}`);
    const after = before.flatMap((line) => (random(4) === 0 ? [] : random(4) === 0 ? [line, `n${random(5)}`] : [line]));
    const text = (lines: readonly string[]): string => lines.map((line) => `${line}\n`).join('');
    const diff = inlineDiff(text(before), text(after), MAX_DIFF_ROWS, 100);
    const all = rows(diff);
    if (text(before) === text(after)) {
      assert.equal(diff.state, 'same');
      continue;
    }
    assert.deepEqual(all.filter((row) => row.kind !== 'added').map((row) => row.text), before, `round ${round}: the old side`);
    assert.deepEqual(all.filter((row) => row.kind !== 'removed').map((row) => row.text), after, `round ${round}: the new side`);
    // No more is removed and added than has to be: what stays is the longest part both share.
    const common = lcs(before, after);
    assert.equal(all.filter((row) => row.kind === 'same').length, common, `round ${round}: as little as possible changes`);
    all.filter((row) => row.kind === 'removed').forEach((row) => assert.equal(before[row.line - 1], row.text));
    all.filter((row) => row.kind !== 'removed').forEach((row) => assert.equal(after[row.line - 1], row.text));
  }
});

function lcs(a: readonly string[], b: readonly string[]): number {
  const table = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  a.forEach((one, i) =>
    b.forEach((other, j) => {
      const row = table[i + 1];
      if (row !== undefined) {
        row[j + 1] = one === other ? (table[i]?.[j] ?? 0) + 1 : Math.max(table[i]?.[j + 1] ?? 0, row[j] ?? 0);
      }
    }),
  );
  return table[a.length]?.[b.length] ?? 0;
}

test('of lines that are replaced, the removed ones come first', () => {
  const diff = inlineDiff('a\nb\nc\n', 'x\ny\nc\n');
  assert.deepEqual(drawn(diff), ['-1 a', '-2 b', '+1 x', '+2 y', ' 3 c']);
});

test('the part of a line that changed is marked in both lines', () => {
  const diff = inlineDiff('  for (let attempt = 1; attempt <= ATTEMPTS + 1; attempt += 1) {\n', '  for (let attempt = 1; attempt <= ATTEMPTS; attempt += 1) {\n');
  const [old, now] = rows(diff);
  assert.deepEqual(marked(old), [' + 1']);
  assert.deepEqual(marked(now), []);
  const renamed = rows(inlineDiff('const timeout = 30;\n', 'const timeoutMs = 30_000;\n'));
  assert.deepEqual([marked(renamed[0]), marked(renamed[1])], [['timeout', '30'], ['timeoutMs', '30_000']]);
});

test('words that changed side by side are one mark, not stripes', () => {
  const [old, now] = rows(inlineDiff('return left right; // the same words follow here\n', 'return up down; // the same words follow here\n'));
  assert.deepEqual([marked(old), marked(now)], [['left right'], ['up down']]);
});

test('a line that only moved in or out is not marked where it begins', () => {
  const [old, now] = rows(inlineDiff('  return charge(order);\n', '    return charge(order);\n'));
  assert.deepEqual([old?.marks, now?.marks], [undefined, undefined]);
  const [, inside] = rows(inlineDiff('a  b\n', 'a b\n'));
  assert.deepEqual(marked(inside), [' ']);
});

test('lines with little in common are two lines: nothing in them is marked', () => {
  const [old, now] = rows(inlineDiff('import { wait } from "../time";\n', 'const ATTEMPTS = 3;\n'));
  assert.deepEqual([old?.marks, now?.marks], [undefined, undefined]);
});

test('a line finds the one that replaced it also below a line that was added', () => {
  const diff = rows(inlineDiff('const limit = 3;\n', '// How often a payment is tried.\nconst limit = 4;\n'));
  assert.deepEqual(diff.map((row) => row.kind), ['removed', 'added', 'added']);
  assert.deepEqual([marked(diff[0]), marked(diff[1]), marked(diff[2])], [['3'], [], ['4']]);
});

test('a new file is all added, and a file nothing is left in is all removed', () => {
  const fresh = inlineDiff(undefined, 'one\ntwo\n');
  assert.equal(fresh.state, 'new');
  assert.deepEqual(drawn(fresh), ['+1 one', '+2 two']);
  const emptied = inlineDiff('one\ntwo\n', '');
  assert.equal(emptied.state, 'emptied');
  assert.deepEqual(drawn(emptied), ['-1 one', '-2 two']);
  assert.deepEqual(inlineDiff(undefined, ''), { state: 'new', hunks: [] });
  assert.deepEqual(inlineDiff('same\n', 'same\n'), { state: 'same', hunks: [] });
});

test('a line break that is missing at the end of a file is a difference, and said', () => {
  const diff = inlineDiff('a\nb', 'a\nb\n');
  assert.deepEqual(drawn(diff), [' 1 a', '-2 b', '+2 b']);
  assert.deepEqual(rows(diff).map((row) => row.open), [undefined, true, undefined]);
  assert.equal(rows(inlineDiff(undefined, 'no end')).at(-1)?.open, true);
});

test('a file of Windows shows no line ends, and one whose line ends change shows them', () => {
  assert.deepEqual(drawn(inlineDiff('a\r\nb\r\n', 'a\r\nc\r\n')), [' 1 a', '-2 b', '+2 c']);
  assert.deepEqual(drawn(inlineDiff('a\nb\n', 'a\r\nb\n')), ['-1 a', '+1 a\r', ' 2 b']);
});

test('a large change is cut after so many rows, and what is left out is counted', () => {
  const diff = inlineDiff(numbered(1000), numbered(1000, (line) => `new ${line}`));
  assert.equal(rowCount(diff), MAX_DIFF_ROWS);
  assert.deepEqual(diff.left, { rows: 2000 - MAX_DIFF_ROWS, added: 1000, removed: 1000 - MAX_DIFF_ROWS });
  assert.equal(leftWords({ rows: 1600, added: 1000, removed: 600 }), '1,600 more lines are not shown: 1,000 added, 600 removed.');
  assert.equal(leftWords({ rows: 1, added: 0, removed: 0 }), '1 more unchanged line is not shown.');
  assert.equal(leftWords({ rows: 3, added: 3, removed: 0 }), '3 more lines are not shown: 3 added.');
  assert.equal(spoken(diff), '1,000 lines added, 1000 removed');
});

test('texts that share nothing are one that goes and one that comes, however long', () => {
  const started = Date.now();
  const diff = inlineDiff(numbered(30_000, (line) => `old ${line}`), numbered(30_000, (line) => `new ${line}`));
  assert.equal(rowCount(diff), MAX_DIFF_ROWS);
  assert.deepEqual([diff.left?.added, diff.left?.removed], [30_000, 30_000 - MAX_DIFF_ROWS]);
  assert.ok(Date.now() - started < 3000, 'no work that grows with the square of the lines');
});

test('a small change in a long file is found without comparing all of it', () => {
  const started = Date.now();
  const diff = inlineDiff(numbered(60_000), numbered(60_000, (line) => (line === 30_000 ? 'changed' : undefined)));
  assert.deepEqual(drawn(diff).slice(3, 5), ['-30000 line 30000', '+30000 changed']);
  assert.ok(Date.now() - started < 3000);
});

test('what a view shows of a change is its first rows; a few more are shown rather than hidden', () => {
  const diff = inlineDiff(numbered(40), numbered(40, (line) => (line <= 12 ? `new ${line}` : undefined)));
  assert.equal(rowCount(diff), 27);
  const cut = clipped(diff, 10);
  assert.equal(rowCount(cut), 10);
  assert.deepEqual(cut.left, { rows: 17, added: 12, removed: 2 });
  assert.equal(clipped(diff, 27 - CLIP_SLACK), diff, 'four rows are not worth a button');
  // Three lines, a line that changed, and so on: the rows end before a change, not between what went and what came.
  const spread = inlineDiff(numbered(60), numbered(60, (line) => (line % 4 === 0 ? `new ${line}` : undefined)));
  assert.deepEqual(drawn(clipped(spread, 9)).slice(-3), [' 5 line 5', ' 6 line 6', ' 7 line 7']);
  assert.deepEqual(drawn(clipped(spread, 10)).slice(-2), ['-8 line 8', '+8 new 8']);
  // What the host left out is counted with what the view leaves out.
  const large = inlineDiff(numbered(1000), numbered(1000, (line) => `new ${line}`));
  assert.deepEqual(clipped(large, 100).left, { rows: 1900, added: 1000, removed: 900 });
});

test('a line longer than a view should hold is cut, and says by how much', () => {
  const long = 'x'.repeat(MAX_LINE_CHARS + 250);
  const row = rows(inlineDiff(undefined, `${long}\n`))[0];
  assert.deepEqual([row?.text.length, row?.cut], [MAX_LINE_CHARS, 250]);
  // A sign that is two halves is not cut between them.
  const sign = rows(inlineDiff(undefined, `${'x'.repeat(MAX_LINE_CHARS - 1)}\u{1f600}tail\n`))[0];
  assert.deepEqual([sign?.text.length, sign?.cut], [MAX_LINE_CHARS - 1, 6]);
});

test('of a line too long to hold, the part that changed is kept and what stands before and after it is counted', () => {
  const table = (tries: number): string => `[${Array.from({ length: 80 }, (_, index) => `{"path":"/route-${index}","retries":${index === 40 ? tries : 1}}`).join(',')}]`;
  const [old, now] = rows(inlineDiff(`${table(2)}\n`, `${table(5)}\n`));
  assert.ok(old !== undefined && now !== undefined);
  assert.deepEqual([marked(old), marked(now)], [['2'], ['5']]);
  assert.equal(old.text.length, MAX_LINE_CHARS);
  assert.ok((old.skipped ?? 0) > 0 && (old.cut ?? 0) > 0, 'the change is far in, and the line goes on after it');
  assert.equal(table(2).slice(old.skipped, (old.skipped ?? 0) + old.text.length), old.text, 'the text is the line from there on');
  assert.equal((old.skipped ?? 0) + old.text.length + (old.cut ?? 0), table(2).length, 'nothing of the line is unaccounted for');
  assert.deepEqual([now.skipped, now.cut], [old.skipped, old.cut], 'both lines show the same part');
  // Where something was only put in, the line that went is shown at the place it came to stand.
  const [gone, come] = rows(inlineDiff(`${'a'.repeat(1500)}${'b'.repeat(900)}\n`, `${'a'.repeat(1500)} put in ${'b'.repeat(900)}\n`));
  assert.deepEqual(marked(come), [' put in ']);
  assert.deepEqual(marked(gone), ['']);
  assert.equal(gone?.skipped, come?.skipped);
  assert.ok((gone?.skipped ?? 0) > 1000);
  // Two long lines with nothing in common are two lines: each is shown from its beginning.
  const [one, other] = rows(inlineDiff(`${'x'.repeat(1200)}\n`, `${'y'.repeat(1200)}\n`));
  assert.deepEqual([one?.marks, one?.skipped, other?.marks, other?.skipped], [undefined, undefined, undefined, undefined]);
});

test('where only so much of a line has room, it is the part with the change, and a few characters are not left out for their own sake', () => {
  const text = 'x'.repeat(100);
  assert.deepEqual(around('short', undefined, 40), [0, 5]);
  assert.deepEqual(around(text, undefined, 40), [0, 40], 'nothing is marked: the beginning');
  assert.deepEqual(around(text, [[50, 52]], 40), [40, 80], 'a quarter of the room stands before the change');
  assert.deepEqual(around(text, [[15, 16]], 40), [0, 40], 'near the beginning it is the beginning');
  assert.deepEqual(around(text, [[80, 82]], 40), [60, 100], 'near the end it is the end, and the room is used');
  assert.deepEqual(around(text, [[66, 67]], 40), [60, 100], 'four characters at the end are shown instead of counted');
  // A sign that is two halves is not cut between them, on either side.
  const signs = `${'x'.repeat(39)}\u{1f600}${'x'.repeat(39)}\u{1f600}${'x'.repeat(40)}`;
  assert.deepEqual(around(signs, [[50, 51]], 40), [41, 80]);
});

test('the pieces of a line between two places are its text between them, in the same colours', () => {
  const pieces = [{ text: 'const', kind: 'keyword' as const }, { text: ' a = ' }, { text: '12', kind: 'number' as const, marked: true as const }, { text: ';' }];
  assert.deepEqual(between(pieces, 3, 11), [{ text: 'st', kind: 'keyword' }, { text: ' a = ' }, { text: '1', kind: 'number', marked: true }]);
  assert.deepEqual(between(pieces, 0, 13), pieces);
  assert.deepEqual(between(pieces, 12, 12), []);
});

test('where lines that changed wrap, fewer rows fit the same room, and the first that changed is shown in any case', () => {
  const long = (word: string): string => Array.from({ length: 6 }, (_, index) => `${word} ${index} ${'x'.repeat(90)}`).join('\n');
  const diff = inlineDiff(`a\nb\nc\n${long('old')}\nd\n`, `a\nb\nc\n${long('new')}\nd\n`);
  assert.equal(rowCount(diff), 16);
  assert.equal(fitting(diff, 16, 1000), 16, 'no line wraps: a row is a line');
  // Three lines around, then rows of four lines each: 3 + 4 + 4 + 4 is 15, and the next would be too much.
  assert.equal(fitting(diff, 16, 25), 6);
  assert.equal(fitting(diff, 2, 25), 5, 'the first line that changed and the one after it');
  // A line that would take more lines than a row gets counts as that many.
  assert.equal(fitting(diff, 3 + 2 * LINES_OF_A_ROW, 5), 5);
  // A few lines more than the room are shown rather than hidden behind a button.
  assert.equal(fitting(diff, 3 + 12 * 4 + 1 - CLIP_SLACK, 25), 16);
  // A few lines over the room are taken to end after a place rather than inside it.
  const places = inlineDiff(`a\nb\nc\n${'old '.repeat(20)}\nd\ne\nf\ng\nh\ni\nj\nk\n`, `a\nb\nc\n${'new '.repeat(20)}\nd\ne\nf\ng\nh\ni\nJ\nk\n`);
  assert.equal(rows(places).map((row) => row.kind[0]).join(''), 'sssrassssssras');
  assert.equal(fitting(places, 10, 25), 8, 'three lines, two rows of four and the three lines after them: fourteen lines where ten have room');
  assert.equal(fitting(places, 7, 25), 5, 'more than a few lines over are not taken');
  // What is shown never ends before something that changed, though it would end more cleanly there.
  const few = clipped(diff, fitting(diff, 2, 25), 0);
  assert.deepEqual(rows(few).map((row) => row.kind), ['same', 'same', 'same', 'removed', 'removed']);
  assert.deepEqual(few.left, { rows: 11, added: 6, removed: 4 });
});

test('the rows of a place are coloured as the text they are of, line by line and with their marks', () => {
  const diff = inlineDiff('const a = 1; /* a note\n   that goes on */\nreturn a;\n', 'const a = 2; /* a note\n   that goes on */\nreturn a;\n');
  const all = rows(diff);
  const pieces = painted(all, 'ts');
  pieces.forEach((line, at) => assert.equal(line.map((piece) => piece.text).join(''), all[at]?.text, 'the pieces of a row are its text'));
  // The second line is inside a comment that began on the first, on either side.
  assert.deepEqual(pieces[2], [{ text: '   that goes on */', kind: 'comment' }]);
  assert.deepEqual(pieces[0]?.find((piece) => piece.marked), { text: '1', kind: 'number', marked: true });
  assert.deepEqual(pieces[1]?.find((piece) => piece.marked), { text: '2', kind: 'number', marked: true });
  assert.deepEqual(painted(rows(inlineDiff(undefined, 'a\n\nb\n')), ''), [[{ text: 'a' }], [], [{ text: 'b' }]]);
});

test('a mark that begins inside a word of the language cuts that piece in two', () => {
  const all = rows(inlineDiff('const s = "retry twice";\n', 'const s = "retry thrice";\n'));
  const pieces = painted(all, 'ts')[1] ?? [];
  assert.deepEqual(pieces.filter((piece) => piece.kind === 'string'), [{ text: '"retry ', kind: 'string' }, { text: 'thrice', kind: 'string', marked: true }, { text: '"', kind: 'string' }]);
});

test('the language of a file is read from its name', () => {
  assert.deepEqual(
    ['src/a.ts', 'C:\\w\\main.RS', 'web/page.htm', 'Dockerfile', 'deploy/Dockerfile.prod', 'Makefile', '.env.local', 'a/b.mts', 'README.md', 'LICENSE', 'x.constructor'].map(languageOf),
    ['ts', 'rs', 'html', 'dockerfile', 'dockerfile', 'makefile', 'env', 'ts', '', '', ''],
  );
});
