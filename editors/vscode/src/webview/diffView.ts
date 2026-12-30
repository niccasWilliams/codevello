// The lines a step changed, drawn where the step is: what went and what came, each with
// its sign and its number, a few lines around every place, and the part of a line that
// differs set off. A table, so that a screen reader can walk it by line and by column.

import { languageOf } from '../shared/highlight';
import { clipped, type DiffRow, type InlineDiff, leftWords, painted, type Piece, rowCount, spoken } from '../shared/inlineDiff';
import { plural } from '../shared/format';
import { button, exact, h } from './dom';

export interface DiffOptions {
  /** The file, as the user knows it. */
  readonly label: string;
  /** How many rows are shown before more are asked for. */
  readonly rows: number;
  /** More were asked for. */
  readonly all: boolean;
  readonly toggle: () => void;
  /** Opens the editor's own comparison, which has every line. Missing where that cannot be opened. */
  readonly open: (() => void) | undefined;
}

/** The sign of a line, which says without a colour what happened to it. */
const SIGN: Readonly<Record<DiffRow['kind'], string>> = { same: '', added: '+', removed: '\u2212' };
/** The same in a word, for whoever hears the line: it follows the number, so it begins with a blank. */
const SAID: Readonly<Record<DiffRow['kind'], string>> = { same: '', added: ' added', removed: ' removed' };

function piece(part: Piece): Node {
  const classes = [part.kind === undefined ? '' : `tok-${part.kind}`, part.marked === true ? 'diff-mark' : ''].filter((name) => name !== '');
  // What a file holds is drawn exactly: a character that would hide in it is spelled out.
  const text = exact(part.text);
  if (classes.length === 0) {
    return text;
  }
  const span = h('span', { class: classes.join(' ') });
  span.appendChild(text);
  return span;
}

function line(row: DiffRow, parts: readonly Piece[]): HTMLElement {
  const code = h('span', { class: 'diff-code' });
  code.append(...parts.map(piece));
  const said = SAID[row.kind];
  return h(
    'tr',
    { class: `diff-row ${row.kind}` },
    h(
      'td',
      { class: 'diff-gutter' },
      // One column of numbers: a line that went has the number it had, which is said to whoever asks.
      h('span', { class: 'diff-no', title: row.kind === 'removed' ? `Line ${row.line} before the change` : undefined }, String(row.line)),
      h('span', { class: 'diff-sign' }, h('span', { 'aria-hidden': 'true' }, SIGN[row.kind]), said !== '' && h('span', { class: 'visually-hidden' }, said)),
    ),
    h(
      'td',
      { class: 'diff-text' },
      code,
      row.cut !== undefined && h('span', { class: 'diff-aside' }, `\u2026 ${plural(row.cut, 'more character')}`),
      row.open === true && h('span', { class: 'diff-aside' }, 'No line break at the end of the file'),
    ),
  );
}

/** The change as a block of lines. What does not fit is counted, and one press or the editor shows it. */
export function diffBlock(diff: InlineDiff, options: DiffOptions): HTMLElement {
  const block = h('div', { class: 'diff', 'data-state': diff.state });
  if (diff.state === 'same') {
    block.appendChild(h('p', { class: 'diff-word' }, 'The file holds what it held before.'));
    return block;
  }
  if (diff.state !== 'changed') {
    const empty = rowCount(diff) === 0;
    block.appendChild(h('p', { class: 'diff-word' }, diff.state === 'emptied' ? 'Nothing is left in the file' : empty ? 'New file, with nothing in it' : 'New file'));
    if (empty) {
      return block;
    }
  }
  const shown = options.all ? diff : clipped(diff, options.rows);
  const lang = languageOf(options.label);
  const body = h('tbody');
  shown.hunks.forEach((hunk, index) => {
    if (index > 0 && hunk.above > 0) {
      body.appendChild(h('tr', { class: 'diff-gap' }, h('td', { colspan: '2' }, h('span', {}, `\u22ef ${plural(hunk.above, 'unchanged line')}`))));
    }
    const pieces = painted(hunk.rows, lang);
    hunk.rows.forEach((row, at) => body.appendChild(line(row, pieces[at] ?? [])));
  });
  const table = h(
    'table',
    { class: 'diff-lines' },
    h('caption', { class: 'visually-hidden' }, spoken(diff)),
    h('thead', { class: 'visually-hidden' }, h('tr', {}, h('th', { scope: 'col' }, 'Line'), h('th', { scope: 'col' }, 'Text'))),
    body,
  );
  // A long line moves inside the block, and keys can move it there too.
  block.appendChild(h('div', { class: 'diff-scroll', tabindex: '0', role: 'group', 'aria-label': `Changed lines of ${options.label}`, 'data-focus': 'diff-lines' }, table));
  const more = rowCount(diff) - rowCount(shown);
  if (shown.left === undefined && !options.all) {
    return block;
  }
  const foot = h('div', { class: 'diff-foot' });
  if (shown.left !== undefined) {
    foot.appendChild(h('span', { class: 'diff-left' }, leftWords(shown.left)));
  }
  if (more > 0 || (options.all && clipped(diff, options.rows) !== diff)) {
    const label = options.all ? 'Show fewer lines' : diff.left === undefined ? 'Show all of it' : `Show ${plural(more, 'more line')}`;
    foot.appendChild(button(label, { class: 'link', 'aria-expanded': String(options.all), 'data-focus': 'diff-more' }, options.toggle));
  }
  if (options.open !== undefined && shown.left !== undefined) {
    foot.appendChild(button('Open diff', { class: 'link', 'data-focus': 'diff-open', title: 'Open the whole change in the editor' }, options.open));
  }
  if (foot.childElementCount > 0) {
    block.appendChild(foot);
  }
  return block;
}
