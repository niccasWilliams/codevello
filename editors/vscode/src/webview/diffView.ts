// The lines a step changed, drawn where the step is: what went and what came, each with
// its sign and its number, a few lines around every place, and the part of a line that
// differs set off. A table, so that a screen reader can walk it by line and by column.

import { languageOf } from '../shared/highlight';
import { around, between, clipped, type DiffRow, fitting, type InlineDiff, leftWords, LINES_OF_A_ROW, painted, type Piece, rowCount, spoken } from '../shared/inlineDiff';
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
  /**
   * The lines that changed are wrapped instead of moved sideways: where a change waits for
   * its answer, all of what it changes is read without a hand.
   */
  readonly wraps: boolean;
  /** How many characters a line of the view holds where it wraps, once that was measured. */
  readonly columns: number | undefined;
}

/** How much of what stands before a change stays in sight when the lines are moved to it. */
const LEAD_PX = 48;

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

/**
 * One line. `columns` is given where lines that changed wrap: such a line takes a few lines
 * of the view at most, the part with the change, and says how much stands before and after.
 */
function line(row: DiffRow, parts: readonly Piece[], columns: number | undefined): HTMLElement {
  const whole = row.kind === 'same' || columns === undefined || row.text.length <= LINES_OF_A_ROW * columns;
  // What is said of the rest takes about a line before the text and one after it.
  const [from, to] = whole ? [0, row.text.length] : around(row.text, row.marks, (LINES_OF_A_ROW - 2) * columns);
  const [before, after] = [(row.skipped ?? 0) + from, (row.cut ?? 0) + row.text.length - to];
  const code = h('span', { class: 'diff-code' });
  code.append(...(whole ? parts : between(parts, from, to)).map(piece));
  const said = SAID[row.kind];
  return h(
    'tr',
    { class: whole ? `diff-row ${row.kind}` : `diff-row ${row.kind} cut` },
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
      before > 0 && h('span', { class: 'diff-aside before' }, `${plural(before, 'character')} before \u2026`),
      code,
      after > 0 && h('span', { class: 'diff-aside' }, `\u2026 ${plural(after, 'more character')}`),
      row.open === true && h('span', { class: 'diff-aside' }, 'No line break at the end of the file'),
    ),
  );
}

/** The change as a block of lines. What does not fit is counted, and one press or the editor shows it. */
export function diffBlock(diff: InlineDiff, options: DiffOptions): HTMLElement {
  const block = h('div', { class: options.wraps ? 'diff wraps' : 'diff', 'data-state': diff.state });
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
  // Wrapped lines take more room than their number says: fewer of them are shown then.
  const measured = options.wraps ? options.columns : undefined;
  const rows = measured === undefined ? options.rows : fitting(diff, options.rows, measured);
  // The few rows more that are shown rather than hidden are counted in lines there.
  const slack = measured === undefined ? undefined : 0;
  const shown = options.all ? diff : clipped(diff, rows, slack);
  const lang = languageOf(options.label);
  const body = h('tbody');
  shown.hunks.forEach((hunk, index) => {
    if (index > 0 && hunk.above > 0) {
      body.appendChild(h('tr', { class: 'diff-gap' }, h('td', { colspan: '2' }, h('span', {}, `\u22ef ${plural(hunk.above, 'unchanged line')}`))));
    }
    const pieces = painted(hunk.rows, lang);
    hunk.rows.forEach((row, at) => body.appendChild(line(row, pieces[at] ?? [], measured)));
  });
  const table = h(
    'table',
    { class: 'diff-lines' },
    h('caption', { class: 'visually-hidden' }, spoken(diff)),
    h('thead', { class: 'visually-hidden' }, h('tr', {}, h('th', { scope: 'col' }, 'Line'), h('th', { scope: 'col' }, 'Text'))),
    body,
  );
  // A long line moves inside the block, and keys can move it there too. Where lines wrap, nothing moves.
  block.appendChild(h('div', { class: 'diff-scroll', tabindex: options.wraps ? undefined : '0', role: 'group', 'aria-label': `Changed lines of ${options.label}`, 'data-focus': 'diff-lines' }, table));
  const more = rowCount(diff) - rowCount(shown);
  if (shown.left === undefined && !options.all) {
    return block;
  }
  const foot = h('div', { class: 'diff-foot' });
  if (shown.left !== undefined) {
    foot.appendChild(h('span', { class: 'diff-left' }, leftWords(shown.left)));
  }
  if (more > 0 || (options.all && clipped(diff, rows, slack) !== diff)) {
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

/**
 * Moves the lines of a block sideways to the first part that changed, if that lies out of
 * sight: whoever opens a step sees what it changed without looking for it.
 */
export function showChange(block: Element): void {
  const lines = block.querySelector<HTMLElement>('.diff-scroll');
  let mark: Element | null = null;
  // Only the first place counts: further down, a line may well begin where nobody looks yet.
  for (let row = block.querySelector('.diff-row:not(.same)'); row?.matches('.diff-row:not(.same)') === true && mark === null; row = row.nextElementSibling) {
    mark = row.querySelector('.diff-mark');
  }
  if (lines === null || mark === null) {
    return;
  }
  const [room, at] = [lines.getBoundingClientRect(), mark.getBoundingClientRect()];
  const left = room.left + (lines.querySelector<HTMLElement>('.diff-gutter')?.offsetWidth ?? 0);
  if (at.right > room.right || at.left < left) {
    lines.scrollLeft += at.left - left - LEAD_PX;
  }
}

/** How many characters a line of a block that wraps holds, as it is laid out now. */
export function columnsOf(block: Element): number | undefined {
  const cell = block.querySelector<HTMLElement>('.diff-row:not(.same) > .diff-text');
  const pen = document.createElement('canvas').getContext('2d');
  if (cell === null || pen === null) {
    return undefined;
  }
  const style = getComputedStyle(cell);
  pen.font = `${style.fontSize} ${style.fontFamily}`;
  const wide = pen.measureText('0'.repeat(40)).width / 40;
  const room = cell.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  return wide > 0 && room > 0 ? Math.max(8, Math.floor(room / wide)) : undefined;
}
